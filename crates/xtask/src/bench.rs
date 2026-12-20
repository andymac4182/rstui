//! `cargo xtask bench` — build and run the `rstui-bench` hot-path benchmark
//! crate in **release**, forwarding any extra arguments through to it.
//!
//! This is the deliberate *slow loop*. ADR 0005 keeps benchmarks out of
//! `xtask ci` so the gate loop every agent stream runs before every commit
//! stays fast; an agent reaches for this only when changing a hot path. The
//! wrapper exists so "run the benchmarks" is one command that is *always* a
//! release build (a debug build would report meaningless numbers) and is
//! pinned to the same toolchain that launched `xtask` (the `cargo_bin` helper
//! shared with the `ci` module).

use std::path::Path;
use std::process::{Command, ExitCode};

use crate::ci::cargo_bin;

/// Build and run `rstui-bench` in release from `root`, forwarding `extra`
/// (a scenario substring filter, `--list`, `--help`, …) to the binary.
/// Stdio is inherited so the table streams live. `--quiet` suppresses cargo's
/// compile chatter so the first thing printed is the benchmark header.
pub(crate) fn run(root: &Path, extra: &[String]) -> ExitCode {
    let cargo = cargo_bin();
    if extra == ["--check-input"] || extra == ["--check-input", "--output-thread"] {
        return check_input(root, extra.len() == 2);
    }
    if extra == ["--check-allocations"] {
        // Keep deterministic allocation limits separate from wall-time
        // thresholds, which depend on the machine running the suite.
        let apps = execute(Command::new(&cargo).current_dir(root).args([
            "bench",
            "--package",
            "rstui",
            "--bench",
            "apps",
            "--features",
            "sqlite,async",
        ]));
        if apps != ExitCode::SUCCESS {
            return apps;
        }
        for (package, bench) in [
            ("rstui-git-review", "review"),
            ("rstui-kitchen-sink", "gallery"),
        ] {
            let result = execute(Command::new(&cargo).current_dir(root).args([
                "bench",
                "--package",
                package,
                "--bench",
                bench,
            ]));
            if result != ExitCode::SUCCESS {
                return result;
            }
        }
        if pointer(root, false) != ExitCode::SUCCESS {
            return ExitCode::FAILURE;
        }
        // Both processes count allocations independently after reserving
        // their receive buffers. This checks payloads and order as well.
        let echo = execute(Command::new(&cargo).current_dir(root).args([
            "run",
            "--release",
            "--package",
            "rstui-acp-shm",
            "--example",
            "shm_rtt",
        ]));
        if echo != ExitCode::SUCCESS {
            return echo;
        }

        // Isolated test processes count complete terminal draws. The
        // prepared path includes the first draw with no shared cache.
        let test = execute(Command::new(&cargo).current_dir(root).args([
            "test",
            "--release",
            "--package",
            "rstui-devtools",
            "--all-features",
            "--test",
            "prepared",
            "--test",
            "heap",
            "--test",
            "viewport",
            "--test",
            "panels",
            "--",
            "--nocapture",
        ]));
        if test != ExitCode::SUCCESS {
            return test;
        }
        // Test the live queue and a cached 400x120 app through shutdown.
        let live = execute(Command::new(&cargo).current_dir(root).args([
            "test",
            "--release",
            "--package",
            "rstui",
            "--features",
            "async",
            "--test",
            "inbox_cost",
            "--test",
            "panel_cost",
            "--test",
            "pointer_cost",
            "--",
            "--nocapture",
        ]));
        if live != ExitCode::SUCCESS {
            return live;
        }
        // A separate build keeps hit tests from warming the render
        // cache or entering any widget's measured interval.
        for extra in [&[][..], &["--pointers"][..]] {
            let result = execute(
                Command::new("python3")
                    .current_dir(root)
                    .args(["-B", "scripts/components/run.py", "--check"])
                    .args(extra),
            );
            if result != ExitCode::SUCCESS {
                return result;
            }
        }
        return ExitCode::SUCCESS;
    }
    let mut cmd = Command::new(&cargo);
    cmd.current_dir(root)
        .args(["run", "--quiet", "--release", "--package", "rstui-bench"]);
    if extra
        .iter()
        .any(|a| a == "--alloc" || a == "--check-frames")
    {
        cmd.args(["--features", "alloc"]);
    }
    cmd.arg("--").args(extra);
    // The real application uses the terminal stack and its own global
    // allocator. Run it separately so normal benchmarks stay lightweight.
    let mut status = execute(&mut cmd);
    if extra != ["--check-frames"] {
        return status;
    }
    let wide = std::env::var("RSTUI_BENCH_SIZE")
        .ok()
        .and_then(|size| size.split_once('x')?.0.parse::<u16>().ok())
        .unwrap_or(400)
        >= 180;
    for (example, mode) in [
        ("frame_rate", None),
        ("chat", None),
        ("chat", Some("--hot")),
        ("chat", Some("--split")),
        ("chat", Some("--pin")),
        ("chat", Some("--pin-hot")),
    ] {
        if matches!(mode, Some("--split" | "--pin" | "--pin-hot")) && !wide {
            continue;
        }
        let mut check = Command::new(&cargo);
        check.current_dir(root).args([
            "run",
            "--quiet",
            "--release",
            "--package",
            "rstui-kitchen-sink",
            "--example",
            example,
            "--",
            "--check",
        ]);
        if let Some(flag) = mode {
            check.arg(flag);
        }
        let result = execute(&mut check);
        if result != ExitCode::SUCCESS {
            status = result;
        }
    }
    status
}

// Both pointer suites exercise complete runtime loops. Keep allocator
// checks deterministic while allowing a separate wall-time gate.
fn pointer(root: &Path, timed: bool) -> ExitCode {
    for gestures in [false, true] {
        let mut cmd = Command::new(cargo_bin());
        cmd.current_dir(root).args([
            "bench",
            "--package",
            "rstui-kitchen-sink",
            "--bench",
            "pointer",
        ]);
        if timed {
            cmd.env("RSTUI_CHECK_FRAMES", "1");
        }
        if gestures {
            cmd.args(["--", "--gestures"]);
        }
        if execute(&mut cmd) != ExitCode::SUCCESS {
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn check_input(root: &Path, threaded: bool) -> ExitCode {
    if !cfg!(unix) {
        eprintln!("The input replay requires a POSIX pseudo-terminal and Python 3.");
        return ExitCode::FAILURE;
    }
    let dir = root
        .join(std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into()))
        .join(if threaded { "input-threaded" } else { "input" });
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("Failed to prepare {} for input traces: {e}", dir.display());
        return ExitCode::FAILURE;
    }

    // Retain measurements from the other paths even if a timing check
    // fails. Scheduling delays can affect any one case independently.
    let mut status = pointer(root, true);
    if execute(
        Command::new(cargo_bin())
            .current_dir(root)
            .env("RSTUI_CHECK_FRAMES", "1")
            .args([
                "test",
                "--release",
                "--package",
                "rstui",
                "--features",
                "async",
                "--test",
                "pointer_cost",
                "--",
                "--nocapture",
            ]),
    ) != ExitCode::SUCCESS
    {
        status = ExitCode::FAILURE;
    }

    for (prefix, driver) in [("", &[][..]), ("async-", &["--async"][..])] {
        for (file, options) in [
            ("actions.csv", &["--count", "420", "--check-resize"][..]),
            ("events.csv", &["--only", "events"][..]),
            (
                "backpressure.csv",
                &["--count", "200", "--hold-output-ms", "4"][..],
            ),
            (
                "backpressure-motion.csv",
                &[
                    "--count",
                    "100",
                    "--hold-output-ms",
                    "12",
                    "--hold-moves",
                    "8",
                    "--output-frames",
                    "9",
                ][..],
            ),
            (
                "backpressure-drop.csv",
                &[
                    "--count",
                    "100",
                    "--hold-output-ms",
                    "12",
                    "--hold-moves",
                    "8",
                    "--hold-drop",
                    "--coalesce-output",
                ][..],
            ),
            ("motion.csv", &["--count", "2000", "--drag-hz", "1000"][..]),
            (
                "table.csv",
                &["--count", "2000", "--drag-hz", "1000", "--only", "table"][..],
            ),
            (
                "calendar.csv",
                &["--count", "2000", "--drag-hz", "1000", "--only", "calendar"][..],
            ),
            (
                "drawer.csv",
                &["--count", "2000", "--drag-hz", "1000", "--only", "drawer"][..],
            ),
            (
                "inbox.csv",
                &["--count", "420", "--inbox", "--only", "pin"][..],
            ),
            (
                "inbox-motion.csv",
                &[
                    "--count",
                    "2000",
                    "--drag-hz",
                    "1000",
                    "--inbox",
                    "--only",
                    "pin",
                ][..],
            ),
        ] {
            // The direct backend deliberately waits for a complete
            // terminal write, so the forced stalls exceed its target.
            if !threaded && file.starts_with("backpressure") {
                continue;
            }
            // Worker delivery uses the async driver only.
            if driver.is_empty() && file.starts_with("inbox") {
                continue;
            }
            let path = dir.join(format!("{prefix}{file}"));
            eprintln!(
                "Checking input through state update at 400x120. Saving {}",
                path.display()
            );
            if execute(
                Command::new("python3")
                    .current_dir(root)
                    .args([
                        "-B",
                        "scripts/bench-input.py",
                        "--check-allocations",
                        "--summary",
                        "--p99-update-ms",
                        "1",
                        "--csv",
                    ])
                    .arg(path)
                    .args(threaded.then_some("--output-thread"))
                    .args(driver)
                    .args(options),
            ) != ExitCode::SUCCESS
            {
                status = ExitCode::FAILURE;
            }
        }
    }
    status
}

fn execute(cmd: &mut Command) -> ExitCode {
    match cmd.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!(
                "xtask bench: could not launch {:?}: {err}",
                cmd.get_program()
            );
            ExitCode::FAILURE
        }
    }
}
