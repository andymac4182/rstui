//! Replay drag gestures through the event loop at 400×120.
//! `cargo bench -p rstui-kitchen-sink --bench pointer`
//! Add `-- --gestures` for column drags, resizes and calendar moves.
//! The external PTY check in scripts/bench-input.py also includes transport.
//! Use `-- --move-headers` for the state change alone on 100,000 rows.
#[path = "pointer/columns.rs"]
mod columns;
#[path = "pointer/gesture.rs"]
mod gesture;
#[path = "pointer/samples.rs"]
mod samples;

use gesture::Gesture;
use rstui_core::{
    Backend, Event, EventSource, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, Position,
    Size, TestBackend,
};
use rstui_crossterm::CrosstermBackend;
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use rstui_kitchen_sink::{KitchenSink, Msg};
use rstui_runtime::{App, Cmd, Frame, FrameMetrics, FrameObserver, run_with_observer};
use rstui_widgets::RenderCache;
use std::{
    cell::Cell,
    convert::Infallible,
    io::{self, Read, Write},
    time::{Duration, Instant},
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::system();

const WARMUP: usize = 20;
const CYCLES: usize = 1000;
const EVENTS: usize = 36; // down, move, cross, 32 queued moves, up
const NAMES: [&str; 5] = ["press", "move", "cross", "burst", "drop"];
const TITLE: &str = "Audit widget catalog";

fn event(index: usize) -> MouseEvent {
    let cycle = index / EVENTS;
    let (from, to) = if cycle % 2 == 0 { (25, 119) } else { (119, 25) };
    let (kind, x, y) = match index % EVENTS {
        0 => (
            MouseEventKind::Down(MouseButton::Left),
            from,
            if cycle == 0 { 6 } else { 12 },
        ),
        1 => (MouseEventKind::Drag(MouseButton::Left), from + 10, 25),
        2..=34 => {
            let offset = (index % EVENTS - 2) as u16;
            (
                MouseEventKind::Drag(MouseButton::Left),
                to + 10 + offset,
                32 + offset,
            )
        }
        _ => (MouseEventKind::Up(MouseButton::Left), to + 42, 64),
    };
    MouseEvent::new(kind, Position::new(x, y), KeyModifiers::NONE)
}

/// Count the actual bytes written. Retaining all output would distort
/// both the allocation and latency measurements.
#[derive(Default)]
struct Wire(Cell<usize>);

impl Write for &Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.set(self.0.get() + bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn checkpoint(marker: &str) {
    println!("cpu {marker}");
    io::stdout().flush().unwrap();
    io::stdin().read_exact(&mut [0]).unwrap();
}

#[derive(Default)]
struct Trace {
    gesture: Gesture,
    sent: Cell<usize>,
    started: Cell<Option<Instant>>,
    updated: Cell<Duration>,
}

struct Input<'a>(&'a Trace);

impl EventSource for Input<'_> {
    type Error = Infallible;
    fn poll_event(&mut self, wait: Option<Duration>) -> Result<Option<Event>, Self::Error> {
        let i = self.0.sent.get();
        let gesture = self.0.gesture;
        if i == (WARMUP + CYCLES) * gesture.events() {
            return Ok(None);
        }
        // Stop the nonblocking drain between actions. A queued burst
        // stays available across any runtime coalescing deadline.
        if gesture != Gesture::Board || !(4..=34).contains(&(i % EVENTS)) {
            if wait == Some(Duration::ZERO) {
                return Ok(None);
            }
            self.0.started.set(Some(Instant::now()));
        }
        self.0.sent.set(i + 1);
        Ok(Some(Event::Mouse(gesture.event(i))))
    }
}

// Disable unrelated clock ticks. Measure the reducer before rendering.
struct Replay<'a>(KitchenSink, &'a Trace);
impl App for Replay<'_> {
    type Message = Msg;
    fn on_event(&self, event: Event) -> Option<Msg> {
        self.0.on_event(event)
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        let command = self.0.update(msg);
        self.1.updated.set(self.1.started.get().unwrap().elapsed());
        command
    }
    fn view(&self, frame: &mut Frame<'_>) {
        self.0.view(frame);
        let Some(i) = self.1.sent.get().checked_sub(1) else {
            return;
        };
        if self.1.gesture != Gesture::Board {
            self.1.gesture.check(i, frame.buffer_mut());
            return;
        }
        let Position { x, y } = event(i).position;
        let (x, y) = if i % EVENTS == 35 {
            (x - 42, 12)
        } else {
            (x + 1, y + 1)
        };
        assert!(
            frame
                .buffer_mut()
                .row_slice(y, x..x + TITLE.len() as u16)
                .iter()
                .map(|c| c.symbol)
                .eq(TITLE.chars()),
            "missing card at input {i}"
        );
    }
}

#[derive(Clone, Copy)]
struct Timing {
    sample: usize,
    frames: usize,
    logic: Duration,
    before_view: Duration,

    update: Duration,
    view: Duration,
    flush: Duration,
    total: Duration,
    bytes: usize,
}
struct Observer<'a> {
    wire: &'a Wire,
    counters: bool,
    trace: &'a Trace,
    samples: [Vec<Timing>; 5],
    start: HeapCounters,
    end: HeapCounters,
    frames: usize,
    logic: Duration,
    before_view: Duration,
    view: Duration,
    flush: Duration,
    events: usize,
}
impl FrameObserver for Observer<'_> {
    fn on_frame_times(&mut self, start: Instant, view: Option<Instant>) {
        self.before_view += view.expect("a gesture must draw").duration_since(start);
    }

    fn on_frame(&mut self, metrics: &FrameMetrics) {
        self.events += metrics.events_coalesced as usize;
        assert_eq!(self.events, self.trace.sent.get());
        assert!(metrics.produced);
        self.frames += 1;
        self.logic += metrics.logic;
        self.view += metrics.view;
        self.flush += metrics.flush;
        let events = self.trace.gesture.events();
        let stage = match (self.events - 1) % events {
            2 if self.trace.gesture != Gesture::Board => 4,
            i @ 0..=2 => i,
            34 => 3,
            35 => 4,
            _ => return,
        };
        let bytes = self.wire.0.replace(0);
        if self.events > WARMUP * events {
            self.samples[stage].push(Timing {
                bytes,
                sample: (self.events - 1) / events + 1 - WARMUP,
                frames: self.frames,
                logic: self.logic,
                before_view: self.before_view,
                update: self.trace.updated.get(),
                view: self.view,
                flush: self.flush,
                total: self.trace.started.get().unwrap().elapsed(),
            });
        }
        self.frames = 0;
        self.logic = Duration::ZERO;
        self.before_view = Duration::ZERO;
        self.view = Duration::ZERO;
        self.flush = Duration::ZERO;
        if self.events == WARMUP * events {
            if self.counters {
                checkpoint("start");
            }
            self.start = HeapCounters::read();
        }
        if self.events == (WARMUP + CYCLES) * events {
            self.end = HeapCounters::read();
            if self.counters {
                checkpoint("finish");
            }
        }
    }
}

fn trial<B: Backend>(
    gesture: Gesture,
    label: &str,
    backend: B,
    wire: &Wire,
    counters: bool,
    samples: &mut samples::Samples,
) -> bool {
    let mut app = KitchenSink::new(Size::new(400, 120));
    gesture.open(&mut app);
    let events = gesture.events();
    let trace = Trace {
        gesture,
        ..Trace::default()
    };
    let mut observer = Observer {
        wire,
        counters,
        trace: &trace,
        samples: std::array::from_fn(|_| Vec::with_capacity(CYCLES)),
        start: HeapCounters::default(),
        end: HeapCounters::default(),
        frames: 0,
        logic: Duration::ZERO,
        before_view: Duration::ZERO,
        view: Duration::ZERO,
        flush: Duration::ZERO,
        events: 0,
    };
    RenderCache::new().scope(|| {
        run_with_observer(
            Replay(app, &trace),
            backend,
            &mut Input(&trace),
            &mut observer,
        )
        .unwrap();
    });
    let delta = observer.end.delta(&observer.start);
    assert_eq!(observer.events, (WARMUP + CYCLES) * events);
    if counters {
        let ns = observer
            .samples
            .iter()
            .flatten()
            .map(|row| row.total.as_nanos())
            .sum::<u128>();
        println!("{CYCLES} transfers in {ns} ns");
    }
    println!(
        "{gesture:?} {label} 400x120: {CYCLES} drops, {} inputs, {} allocations, {} deallocations, {} reallocations, {} bytes",
        events * CYCLES,
        delta.allocs,
        delta.deallocs,
        delta.reallocs,
        delta.bytes
    );
    let mut passed = delta.is_zero();
    for (stage, mut rows) in NAMES.into_iter().zip(observer.samples) {
        if gesture != Gesture::Board && matches!(stage, "cross" | "burst") {
            assert!(rows.is_empty());
            continue;
        }
        assert_eq!(rows.len(), CYCLES);
        samples.write(gesture, label, stage, &rows);
        let mut report = |field: fn(&Timing) -> Duration| {
            rows.sort_unstable_by_key(field);
            let p50 = field(&rows[(CYCLES - 1) / 2]).as_nanos() as f64 / 1000.;
            let p99 = field(&rows[(CYCLES * 99).div_ceil(100) - 1]).as_nanos() as f64 / 1000.;
            (p50, p99)
        };
        let (update, update_tail) = report(|t| t.update);
        let (view, _) = report(|t| t.view);
        let (flush, _) = report(|t| t.flush);
        let (total, p99) = report(|t| t.total);
        let mean =
            rows.iter().map(|t| t.total.as_nanos()).sum::<u128>() as f64 / CYCLES as f64 / 1000.;
        let bytes = rows.iter().map(|row| row.bytes).sum::<usize>() / CYCLES;
        println!(
            "{stage:5} us: update p50 {update:.3} p99 {update_tail:.3}, view {view:.2}, flush {flush:.2}, total mean {mean:.2} p50 {total:.2} p99 {p99:.2}, bytes {bytes}"
        );
        samples::report_late(&rows);
        if std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
            passed &= mean < 1000. && p99 <= 1000.;
        }
    }
    passed
}

fn main() {
    let wire = Wire::default();
    let counters = std::env::var_os("RSTUI_BENCH_CPU").is_some();
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let has = |flag: &str| args.iter().any(|s| s == flag);
    if has("--move-headers") || has("--move-cells") {
        columns::measure(has("--move-cells"), counters);
        return;
    }
    let gestures = has("--gestures");
    let filter_backend = has("--memory") || has("--ansi") || has("--xterm");
    let filter_motion = Gesture::ALL.iter().any(|(name, _)| has(name));
    if gestures && !counters && !filter_backend && !filter_motion {
        columns::measure(false, false);
    }
    let mut ran = false;
    let mut samples = samples::Samples::new();
    let mut passed = true;
    for (mode, label) in [
        ("--memory", "Memory"),
        ("--ansi", "ANSI"),
        ("--xterm", "Xterm"),
    ] {
        if filter_backend && !has(mode) {
            continue;
        }
        let scenarios = if gestures {
            &Gesture::ALL[..]
        } else {
            &[("board", Gesture::Board)]
        };
        for &(name, gesture) in scenarios {
            if filter_motion && !has(name) {
                continue;
            }
            assert!(
                !counters || !ran,
                "CPU sampling requires exactly one backend and one gesture"
            );
            ran = true;
            passed &= if mode == "--memory" {
                trial(
                    gesture,
                    label,
                    TestBackend::new(400, 120),
                    &wire,
                    counters,
                    &mut samples,
                )
            } else {
                trial(
                    gesture,
                    label,
                    CrosstermBackend::new(&wire)
                        .with_scroll_regions(mode == "--xterm")
                        .with_fixed_size(Size::new(400, 120)),
                    &wire,
                    counters,
                    &mut samples,
                )
            };
        }
    }
    assert!(
        ran && passed,
        "pointer allocation or timing budget exceeded"
    );
}
