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
    if extra.first().is_some_and(|arg| arg == "--check-input") {
        let Some(writer) = InputWriter::parse(&extra[1..]) else {
            eprintln!(
                "usage: cargo xtask bench --check-input [--output-thread [--coalesce-output]]"
            );
            return ExitCode::FAILURE;
        };
        return check_input(root, writer);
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
        if pointer(root, None) != ExitCode::SUCCESS {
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
fn pointer(root: &Path, timed: Option<InputWriter>) -> ExitCode {
    let mut status = ExitCode::SUCCESS;
    for gestures in [false, true] {
        let mut cmd = Command::new(cargo_bin());
        cmd.current_dir(root).args([
            "bench",
            "--package",
            "rstui-kitchen-sink",
            "--bench",
            "pointer",
        ]);
        if let Some(writer) = timed {
            let name = if gestures { "gestures" } else { "board" };
            let path = input_dir(root, writer)
                .with_file_name(format!("{}-{name}.csv", writer.directory()));
            cmd.env("RSTUI_CHECK_FRAMES", "1")
                .env("RSTUI_POINTER_CSV", path);
        }
        if gestures {
            cmd.args(["--", "--gestures"]);
        }
        if execute(&mut cmd) != ExitCode::SUCCESS {
            status = ExitCode::FAILURE;
        }
    }
    status
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputWriter {
    Direct,
    Thread,
    Coalescing,
}

impl InputWriter {
    fn parse(flags: &[String]) -> Option<Self> {
        if flags.is_empty() {
            Some(Self::Direct)
        } else if flags == ["--output-thread"] {
            Some(Self::Thread)
        } else if flags == ["--output-thread", "--coalesce-output"] {
            Some(Self::Coalescing)
        } else {
            None
        }
    }

    fn directory(self) -> &'static str {
        match self {
            Self::Direct => "input",
            Self::Thread => "input-threaded",
            Self::Coalescing => "input-coalesced",
        }
    }

    // The direct writer waits for the device, so deliberately pausing
    // the reader would measure the imposed stall against the 1 ms limit.
    // The threaded suite includes both a deeper queue and a coalesced
    // drop. The coalescing suite uses exactly one slot throughout.
    fn flags(self, file: &str) -> Option<&'static [&'static str]> {
        match (self, file) {
            (
                Self::Coalescing,
                "backpressure-live.csv" | "backpressure-regrab.csv" | "backpressure-key.csv",
            ) => Some(&["--output-thread", "--coalesce-output", "--hold-live"]),
            (Self::Coalescing, "inbox-backpressure.csv" | "inbox-regrab.csv" | "inbox-key.csv") => {
                Some(&["--output-thread", "--coalesce-output", "--inbox"])
            }
            (
                _,
                "backpressure-live.csv"
                | "inbox-backpressure.csv"
                | "backpressure-key.csv"
                | "backpressure-regrab.csv"
                | "inbox-key.csv"
                | "inbox-regrab.csv",
            ) => None,
            (Self::Direct, _) if file.starts_with("backpressure") => None,
            (Self::Direct, _) => Some(&[]),
            (Self::Thread, "backpressure-motion.csv") => {
                Some(&["--output-thread", "--output-frames", "9"])
            }
            (Self::Coalescing, _) | (Self::Thread, "backpressure-drop.csv") => {
                Some(&["--output-thread", "--coalesce-output"])
            }
            (Self::Thread, _) => Some(&["--output-thread"]),
        }
    }
}

fn input_dir(root: &Path, writer: InputWriter) -> std::path::PathBuf {
    root.join(std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into()))
        .join(writer.directory())
}

fn check_input(root: &Path, writer: InputWriter) -> ExitCode {
    if !cfg!(unix) {
        eprintln!("The input replay requires a POSIX pseudo-terminal and Python 3.");
        return ExitCode::FAILURE;
    }
    let dir = input_dir(root, writer);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("Failed to prepare {} for input traces: {e}", dir.display());
        return ExitCode::FAILURE;
    }

    // Retain measurements from the other paths even if a timing check
    // fails. Scheduling delays can affect any one case independently.
    let mut status = pointer(root, Some(writer));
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

    const DROP_DURING_PAUSE: &[&str] = &[
        "--count",
        "100",
        "--hold-output-ms",
        "12",
        "--hold-moves",
        "8",
        "--hold-drop",
    ];

    let mut traces = Vec::new();
    let mut complete = true;
    const REGRAB_DURING_PAUSE: &[&str] = &[
        "--count",
        "100",
        "--hold-output-ms",
        "18",
        "--hold-moves",
        "8",
        "--hold-drop",
        "--hold-regrab",
    ];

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
                ][..],
            ),
            ("backpressure-drop.csv", DROP_DURING_PAUSE),
            ("backpressure-live.csv", DROP_DURING_PAUSE),
            ("inbox-backpressure.csv", DROP_DURING_PAUSE),
            ("backpressure-regrab.csv", REGRAB_DURING_PAUSE),
            ("inbox-regrab.csv", REGRAB_DURING_PAUSE),
            ("backpressure-key.csv", REGRAB_DURING_PAUSE),
            ("inbox-key.csv", REGRAB_DURING_PAUSE),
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
            let Some(flags) = writer.flags(file) else {
                continue;
            };
            // Worker delivery uses the async driver only.
            if driver.is_empty() && file.starts_with("inbox") {
                continue;
            }
            // Keep trace names unambiguous in combined CSV reports.
            let mode = if writer == InputWriter::Coalescing {
                "coalesced-"
            } else {
                ""
            };
            let path = dir.join(format!("{mode}{prefix}{file}"));
            eprintln!(
                "Checking input through state update at 400x120. Saving {}",
                path.display()
            );
            let outcome = Command::new("python3")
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
                .arg(&path)
                .args(flags)
                .args(driver)
                .args(options)
                .args(file.ends_with("-key.csv").then_some("--hold-key"))
                .status();
            match outcome {
                Ok(code) if code.success() => {}
                // bench-input exits with 3 only after writing a complete
                // trace that exceeded a timing limit. Retain those samples.
                Ok(code) if code.code() == Some(3) => status = ExitCode::FAILURE,
                other => {
                    eprintln!("Incomplete input replay for {} ({other:?})", path.display());
                    complete = false;
                    status = ExitCode::FAILURE;
                }
            }
            traces.push(path);
        }
    }
    let report = dir.with_file_name(format!("{}-summary.csv", writer.directory()));
    let late = dir.with_file_name(format!("{}-late.csv", writer.directory()));
    // Pass only this invocation's files. A failed launch could leave an
    // old trace in place. Never include it in a fresh summary.
    if !complete {
        eprintln!(
            "Incomplete input traces. Did not refresh {} or {}",
            report.display(),
            late.display()
        );
    } else if execute(
        Command::new("python3")
            .current_dir(root)
            .args(["-B", "scripts/input_report.py", "--csv"])
            .arg(report)
            .arg("--late-csv")
            .arg(late)
            .args(traces),
    ) != ExitCode::SUCCESS
    {
        status = ExitCode::FAILURE;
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

#[cfg(test)]
mod tests {
    use super::InputWriter;

    #[test]
    fn single_slot_replays_include_stalls_and_never_expand_the_queue() {
        let coalesce = "--coalesce-output".to_owned();
        let thread = "--output-thread".to_owned();
        assert_eq!(InputWriter::parse(std::slice::from_ref(&coalesce)), None);
        let writer = InputWriter::parse(&[thread, coalesce]).unwrap();
        assert_eq!(writer.directory(), "input-coalesced");
        for file in [
            "actions.csv",
            "backpressure.csv",
            "backpressure-motion.csv",
            "backpressure-drop.csv",
            "calendar.csv",
            "inbox-motion.csv",
        ] {
            assert_eq!(
                writer.flags(file).unwrap(),
                ["--output-thread", "--coalesce-output"]
            );
        }
    }

    #[test]
    fn blocked_live_traffic_uses_one_output_slot() {
        for (file, source) in [
            ("backpressure-live.csv", "--hold-live"),
            ("inbox-backpressure.csv", "--inbox"),
            ("backpressure-regrab.csv", "--hold-live"),
            ("backpressure-key.csv", "--hold-live"),
            ("inbox-regrab.csv", "--inbox"),
            ("inbox-key.csv", "--inbox"),
        ] {
            assert_eq!(InputWriter::Direct.flags(file), None);
            assert_eq!(InputWriter::Thread.flags(file), None);
            assert_eq!(
                InputWriter::Coalescing.flags(file).unwrap(),
                ["--output-thread", "--coalesce-output", source]
            );
        }
    }

    #[test]
    fn ordinary_profiles_keep_their_distinct_stall_checks() {
        let direct = InputWriter::parse(&[]).unwrap();
        assert_eq!(direct.flags("motion.csv"), Some(&[][..]));
        assert_eq!(direct.flags("backpressure-drop.csv"), None);
        let thread = InputWriter::parse(&["--output-thread".to_owned()]).unwrap();
        assert_eq!(thread.flags("motion.csv").unwrap(), ["--output-thread"]);
        assert_eq!(
            thread.flags("backpressure-motion.csv").unwrap(),
            ["--output-thread", "--output-frames", "9"]
        );
        assert_eq!(
            thread.flags("backpressure-drop.csv").unwrap(),
            ["--output-thread", "--coalesce-output"]
        );
    }
}
