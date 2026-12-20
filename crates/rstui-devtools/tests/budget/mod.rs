//! Count whole draws in a standalone test executable. Cargo's
//! `harness = false` keeps unrelated process activity out of the sample.
//! All threads in the workload still contribute to the counters. Set
//! RSTUI_CHECK_FRAMES=1 to opt into strict release timing as well.
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

/// Include the first draw. Callers that want a warm cache prime it separately.
pub fn measure(name: &str, mut draw: impl FnMut(usize)) {
    let check = std::env::var_os("RSTUI_CHECK_FRAMES").is_some();
    let n: usize = if cfg!(debug_assertions) && !check {
        10
    } else {
        1_000
    };
    let mut times = Vec::with_capacity(n);
    let start = HeapCounters::read();
    for i in 0..n {
        let t = Instant::now();
        draw(i);
        times.push(t.elapsed());
    }
    let d = HeapCounters::read().delta(&start);
    assert!(d.is_zero(), "{name}: {d:?}");
    let first = times[0];
    times.sort_unstable();
    let avg = times.iter().sum::<Duration>() / n as u32;
    let p99 = times[(n * 99).div_ceil(100) - 1];
    println!(
        "{name:>14}  0 allocations, {:.1} FPS, mean {avg:?}, p99 {p99:?}, first {first:?}",
        1.0 / avg.as_secs_f64()
    );
    if check {
        assert!(
            avg < Duration::from_millis(1) && p99 <= Duration::from_millis(1),
            "{name}"
        );
    }
}
