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
            ("rstui-kitchen-sink", "pointer"),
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
            "pointer_cost",
            "--",
            "--nocapture",
        ]));
        if live != ExitCode::SUCCESS {
            return live;
        }
        return execute(
            Command::new("python3")
                .current_dir(root)
                .args(["scripts/components/run.py", "--check"]),
        );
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
    ] {
        if matches!(mode, Some("--split" | "--pin")) && !wide {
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

fn execute(cmd: &mut Command) -> ExitCode {
    match cmd.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("xtask bench: could not launch cargo: {err}");
            ExitCode::FAILURE
        }
    }
}
