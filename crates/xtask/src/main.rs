//! `cargo xtask` — rstui workspace automation (the cargo-xtask convention,
//! endorsed by ADR 0003 §7 as the home for project-specific gates that
//! don't fit clippy or rustdoc).
//!
//! Tasks:
//!
//! - `new` creates a standalone app from a tested example.
//! - `ci` — run the whole project gate sequence (fmt, naming, clippy,
//!   rustdoc, test) with one command, fail-fast, exactly as CI runs it.
//!   This is the fast loop every contributor and agent stream runs before a
//!   commit; see `docs/development.md`.
//! - `lint-names` — the vague-generic-naming guardrail from the
//!   iteration-19 steering note; see `docs/conventions/naming.md`.
//! - `bench` — build and run the `rstui-bench` hot-path benchmarks in
//!   release. Deliberately *not* a `ci` gate so the fast loop stays fast
//!   (ADR 0005); see `docs/benchmarking.md`.
//! - `perf` — the repeatable perf review (ADR 0018): run the benches and
//!   diff against the checked-in `docs/perf-baseline.json`, flagging
//!   regressions. Also *not* a `ci` gate (ADR 0005).
//! - `record` — regenerate the documentation media with VHS (widget GIFs,
//!   the `gallery` hero, the kitchen sink at four resolutions, the e2e
//!   smoke). Also *not* a `ci` gate (needs the VHS toolchain); see
//!   `docs/recording.md`.
//!
//! Run via `cargo xtask <task>` (the alias is in `.cargo/config.toml`) or
//! `cargo run -p xtask -- <task>`.

mod bench;
mod ci;
mod merge_check;
mod naming;
mod perf;
mod publish_check;
mod record;
mod starter;
// Release-readiness drift guards: `#[test]`s only, so compiled solely under
// test (no runtime task, no dead code in the shipped binary).
#[cfg(test)]
mod release;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
Usage: cargo xtask <TASK>

Tasks:
  new --list   List available application templates.
  new DIR [TEMPLATE]
               Create a standalone app from a tested example in a new
               directory. Defaults to tally. See docs/building-apps.md.
  ci [--full]  Run every project gate (fmt, lint-names, clippy, doc, test)
               fail-fast, exactly as CI's check job. `--full` also runs
               the separate legs (publish-check; cargo-deny/-machete if
               installed) to reproduce all of CI. See docs/development.md.
  lint-names   Fail if any crate name, source path, module, or public
               item uses a banned vague generic name. The default task.
               See docs/conventions/naming.md.
  bench [F]    Build and run the rstui-bench hot-path benchmarks in
               release (F = scenario substring filter). NOT a ci gate —
               the fast loop stays fast. See docs/benchmarking.md.
               --alloc adds counts, --check-frames checks 1 ms and zero
               warmed-up allocations including the kitchen sink and chat.
               --check-allocations tests app and widget allocation budgets
               without timing gates (requires Python 3).
               --check-input checks 1 ms p99 from PTY write to update
               and zero heap operations at 400x120 (Unix and Python 3).
               Append --output-thread to include slow-reader checks
               and store the results in target/input-threaded.
               Append --output-thread --coalesce-output for a single
               output slot throughout. See target/input-coalesced.
  perf [F] [--save|--check]
               Repeatable perf review (ADR 0018): run the benches in
               release and diff vs docs/perf-baseline.json. --save
               (re)writes the baseline; --check exits non-zero on a
               regression past RSTUI_PERF_THRESHOLD% (default 10). NOT a
               ci gate (ADR 0005). See docs/benchmarking.md.
  merge-check  Preflight before the serialized merge-back: on a stream
               branch, clean tree, rebased on origin/main, every gate
               green. GO/NO-GO; never pushes. See docs/merging.md.
  publish-check  `cargo package` every publishable crate as one set —
               release-packaging smoke test. NOT a ci gate (packaging,
               not building). See docs/development.md.
  record [T] [--check]
               Regenerate documentation media with VHS. T = all (default)
               | widgets | gallery | kitchen-sink | e2e | themes.
               `e2e --check` / `themes --check` fail on a missing marker
               (`themes [name]` filters to matching themes). NOT a ci gate
               (needs the VHS toolchain). See docs/recording.md.
  help         Show this message.";

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("new") => starter::run(
            &workspace_root(),
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("ci") => {
            let full = std::env::args().any(|a| a == "--full");
            ci::run(&workspace_root(), full)
        }
        Some("bench") => {
            let extra: Vec<String> = std::env::args().skip(2).collect();
            bench::run(&workspace_root(), &extra)
        }
        Some("perf") => {
            let extra: Vec<String> = std::env::args().skip(2).collect();
            perf::run(&workspace_root(), &extra)
        }
        Some("merge-check") => merge_check::run(&workspace_root()),
        Some("publish-check") => publish_check::run(&workspace_root()),
        Some("record") => {
            let extra: Vec<String> = std::env::args().skip(2).collect();
            record::run(&workspace_root(), &extra)
        }
        Some("lint-names") | None => lint_names(),
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("xtask: unknown task `{other}`\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `<root>/crates/xtask` → `<root>`. `CARGO_MANIFEST_DIR` is embedded at
/// compile time, so this resolves identically from any working directory
/// (CI checkout, local, nested cwd).
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("xtask is at <root>/crates/xtask")
        .to_path_buf()
}

fn lint_names() -> ExitCode {
    if naming::check_and_report(&workspace_root()) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
