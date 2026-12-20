//! One isolated process for the process-wide allocation counters.
//! Run with `cargo test --release -p rstui-devtools --test history -- --nocapture`.

use rstui_core::{Terminal, TestBackend};
use rstui_devtools::{
    DevTools, DevToolsAdapter, PerfMeter, Phase,
    alloc::{CountingAllocator, snapshot},
    overlay::TABS,
};
use rstui_runtime::{FrameCause, FrameMetrics, FrameObserver};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

fn sample(i: u64) -> FrameMetrics {
    let nanos = (i.wrapping_mul(0x985c_8f5e_a223_a011) >> 32) % 900_000;
    FrameMetrics {
        frame: i,
        logic: Duration::from_nanos(nanos / 7),
        view: Duration::from_nanos(nanos / 2),
        flush: Duration::from_nanos(nanos / 3),
        total: Duration::from_nanos(nanos),
        produced: i % 7 != 0,
        events_coalesced: (i % 15) as u32,
        input_latency: Duration::from_nanos(nanos),
    }
}

fn main() {
    let check = std::env::var_os("RSTUI_CHECK_FRAMES").is_some();
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    individual_input(&mut terminal, check);
    // A session can grow these labels past 128 bytes even when no
    // allocations occur during the rendering of the overlay itself.
    let mut history = rstui_devtools::PerfSession::with_capacity(1024);
    for i in 0..1024 {
        history.record(rstui_devtools::FrameSample {
            total: Duration::from_secs(900_000_000 + i),
            alloc: rstui_devtools::alloc::AllocDelta {
                bytes: 2_000_000_000,
                allocs: 1_000_000,
                deallocs: 10_000,
                net_live: 1_600_000_000,
            },
            ..Default::default()
        });
    }
    let replay = PerfMeter::from_session(history);
    for tab in 0..4 {
        let mut draw = || {
            terminal
                .draw(|f| f.render_widget(DevTools::new(&replay).tab(tab), f.area()))
                .unwrap();
        };
        draw();
        let start = snapshot();
        draw();
        let delta = snapshot().delta(&start);
        assert_eq!(
            (delta.allocs, delta.bytes),
            (0, 0),
            "long labels on tab {tab}"
        );
    }
    for size in [240, 257, 10_000, 100_000] {
        let meter = PerfMeter::with_capacity(size);
        let mut adapter = DevToolsAdapter::new(&meter);
        let mut sequence = 0;
        let mut record = || {
            let metrics = sample(sequence);
            if metrics.events_coalesced == 0 {
                adapter.on_batch(FrameCause::Tick, &metrics);
            } else {
                adapter.on_input_batch(Instant::now(), metrics.logic / 2, &metrics);
            }
            sequence += 1;
        };
        let start = snapshot();
        let now = Instant::now();
        for _ in 0..size {
            record();
        }
        let elapsed = now.elapsed();
        let d = snapshot().delta(&start);
        assert_eq!((d.allocs, d.bytes), (0, 0));
        println!(
            "{size} samples, {:.2} µs per recorded frame",
            elapsed.as_secs_f64() * 1e6 / size as f64
        );
        for (tab, label) in TABS.iter().enumerate() {
            let mut paint = || {
                record();
                terminal
                    .draw(|f| f.render_widget(DevTools::new(&meter).tab(tab), f.area()))
                    .unwrap();
            };
            paint();
            let iterations = if cfg!(debug_assertions) && !check {
                20
            } else {
                1000
            };
            let mut times = Vec::with_capacity(iterations);
            let start = snapshot();
            for _ in 0..iterations {
                let now = Instant::now();
                paint();
                times.push(now.elapsed());
            }
            let d = snapshot().delta(&start);
            assert_eq!((d.allocs, d.bytes), (0, 0), "{label} at {size}");
            times.sort_unstable();
            let mean = times.iter().sum::<Duration>() / iterations as u32;
            let p99 = times[(iterations * 99).div_ceil(100) - 1];
            println!(
                "  {label:<12} 0 allocations, {:.1} FPS, mean {mean:?}, p99 {p99:?}",
                1.0 / mean.as_secs_f64()
            );
            if check {
                assert!(mean < Duration::from_millis(1) && p99 <= Duration::from_millis(1));
            }
        }
        meter.set_paused(true);
        let before = meter.with_session(|s| s.total_frames());
        record();
        assert_eq!(meter.with_session(|s| s.total_frames()), before);
        meter.set_paused(false);
        let start = snapshot();
        meter.with_session(|s| {
            assert_eq!(s.phase(Phase::Total), s.aggregate(|f| f.total));
            let handlers = s.samples().filter(|f| f.input_to_frame().is_some()).count();
            assert!(handlers > 0);
            assert_eq!(s.totals().handler_frames, handlers);
            for (index, frame) in s.samples().enumerate() {
                assert_eq!(
                    s.input_handler(index),
                    frame.input_to_update().map(|t| t / 2)
                );
            }
            assert_eq!(s.len(), size);
            assert!(s.position(0).is_none());
        });
        let pre_clear = snapshot();
        meter.clear();
        let cleared = snapshot();
        record();
        meter.with_session(|s| {
            assert_eq!(s.len(), 1);
            assert_eq!(s.position(before), Some(0));
        });
        let d = snapshot().delta(&start);
        assert_eq!(
            (d.allocs, d.bytes),
            (0, 0),
            "query {:?}, clear {:?}, rest {:?}",
            pre_clear.delta(&start),
            cleared.delta(&pre_clear),
            snapshot().delta(&cleared)
        );
    }
}

// Include the first dispatch, ring wrap, redraw, query, pause and
// clear. A move and a drop can be coalesced into the same frame.
fn individual_input(terminal: &mut Terminal<TestBackend>, check: bool) {
    use rstui_devtools::alloc::HeapCounters;
    use rstui_runtime::InputKind;
    let meter = PerfMeter::with_capacity(257).with_input_history(256);
    let mut adapter = DevToolsAdapter::new(&meter);
    let kinds = [
        InputKind::Press,
        InputKind::Drag,
        InputKind::Drag,
        InputKind::Release,
        InputKind::Scroll,
        InputKind::Key,
        InputKind::Paste,
        InputKind::Resize(rstui_core::Size::new(400, 120)),
        InputKind::Move,
        InputKind::Focus,
        InputKind::Unknown,
    ];
    let repeats: usize = if cfg!(debug_assertions) && !check {
        32
    } else {
        1600
    };
    let mut times = Vec::with_capacity(repeats);
    let mut inputs = Duration::ZERO;
    let start = HeapCounters::read();
    for i in 0..repeats {
        let now = Instant::now();
        for (j, &kind) in kinds.iter().enumerate() {
            let n = j as u32 + 1;
            adapter.on_input_start(n, now);
            adapter.on_input_kind(n, kind, now.elapsed());
        }
        let handled = now.elapsed();
        let metrics = FrameMetrics {
            logic: handled,
            flush: Duration::from_micros(7),
            view: Duration::from_micros(3),
            total: handled + Duration::from_micros(10),
            produced: true,
            input_latency: handled + Duration::from_micros(10),
            events_coalesced: kinds.len() as u32,
            frame: i as u64,
        };
        adapter.on_input_batch(now, handled, &metrics);
        inputs += now.elapsed();
        terminal
            .draw(|f| f.render_widget(DevTools::new(&meter).tab(2), f.area()))
            .unwrap();
        times.push(now.elapsed());
    }
    let moves = meter.input_stats(InputKind::Drag).unwrap();
    assert_eq!(moves.reports, (repeats * 2).min(256));
    assert_eq!(moves.with_frame, moves.reports);
    assert!(moves.to_flush.unwrap().max >= moves.handler.max);
    assert_eq!(
        meter.input_stats(InputKind::Release).unwrap().reports,
        repeats.min(256)
    );
    meter.set_paused(true);
    meter.clear();
    meter.set_paused(false);
    assert!(meter.input_stats(InputKind::Drag).is_none());
    let heap = HeapCounters::read().delta(&start);
    assert!(heap.is_zero(), "{heap:?}");
    times.sort_unstable();
    let mean = times.iter().sum::<Duration>() / repeats as u32;
    let p99 = times[(repeats * 99).div_ceil(100) - 1];
    println!(
        "Individual inputs: {} reports, 0 heap calls, {:?}/batch, {:.1} FPS including Events, mean {mean:?}, p99 {p99:?}",
        repeats * kinds.len(),
        inputs / repeats as u32,
        1.0 / mean.as_secs_f64()
    );
    if check {
        assert!(mean < Duration::from_millis(1) && p99 <= Duration::from_millis(1));
    }
}
