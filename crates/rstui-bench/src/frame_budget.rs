//! On-demand, release-only frame targets. Keep timing out of `xtask ci`.

use std::process::ExitCode;

use crate::measure::{Bench, Stats, humanize};
use crate::scenarios::SCENARIOS;

const FRAMES: &[&str] = &[
    "runtime/frame/idle",
    "runtime/frame/changed",
    "runtime/frame/markdown",
    "runtime/input/mouse_move",
];

fn passes(s: &Stats) -> bool {
    // A single allocation, reallocation or free fails even across thousands of frames.
    s.mean_ns < 1_000_000 && s.p99_ns <= 1_000_000 && s.heap.is_zero()
}

pub(crate) fn check(bench: &Bench) -> ExitCode {
    println!(
        "{}×{} headless frames, {} samples after {} warmup. Mean < 1 ms and p99 ≤ 1 ms, zero allocations, reallocations and frees after warmup.",
        crate::screen::size().width,
        crate::screen::size().height,
        bench.iters,
        bench.warmup
    );
    let mut ok = true;
    for &name in FRAMES {
        let Some((_, run)) = SCENARIOS.iter().find(|(key, _)| *key == name) else {
            eprintln!("Missing benchmark {name}");
            return ExitCode::FAILURE;
        };
        let s = run(bench);
        let pass = passes(&s);
        ok &= pass;
        let samples = f64::from(s.samples);
        println!(
            "{} {name:<26} mean {:>10}  p99 {:>10}  allocs/frame {:.3}  bytes/frame {:.1}  resizes {}  frees {}",
            if pass { "PASS" } else { "FAIL" },
            humanize(s.mean_ns),
            humanize(s.p99_ns),
            s.heap.allocs as f64 / samples,
            s.heap.bytes as f64 / samples,
            s.heap.reallocs,
            s.heap.deallocs,
        );
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_both_latency_limits_and_zero_allocations() {
        let mut s = Stats {
            samples: 10,
            min_ns: 1,
            median_ns: 1,
            mean_ns: 999_999,
            p99_ns: 1_000_000,
            heap: Default::default(),
        };
        assert!(passes(&s));
        s.heap.allocs += 1;
        assert!(!passes(&s));
        s.heap.allocs = 0;
        s.heap.bytes = 1;
        assert!(!passes(&s));
        s.heap.bytes = 0;
        s.heap.reallocs = 1;
        assert!(!passes(&s));
        s.heap.reallocs = 0;
        s.heap.deallocs = 1;
        assert!(!passes(&s));
        s.heap.deallocs = 0;
        s.p99_ns += 1;
        assert!(!passes(&s));
        s.p99_ns -= 1;
        s.mean_ns += 1;
        assert!(!passes(&s));
    }
}
