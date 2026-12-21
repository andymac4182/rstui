//! A ready pointer contends with a permanently backlogged inbox and ticks.
//! The clock starts at enqueue, before the event loop chooses its next source.

#[path = "pointer_cost/idle.rs"]
mod idle;

use rstui::{
    CachedApp,
    core::{
        Event, Frame, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, Position, Rect, Style,
        TestBackend,
    },
    runtime::{
        App, AsyncEventSource, Cmd, FrameCause, FrameMetrics, FrameObserver, MessageInbox,
        MessageSender, run_async_with_inbox_and_observer,
    },
    widgets::Markdown,
};
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use std::{
    convert::Infallible,
    num::NonZeroUsize,
    sync::Mutex,
    time::{Duration, Instant},
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::system();

const WARMUP: usize = 32;
const REPORTS: usize = if cfg!(debug_assertions) { 96 } else { 4096 };

fn document() -> String {
    "### Builds\n\n- **Ready** for testing\n- Review output\n\n".repeat(300)
}

struct Trace {
    ready: bool,
    queued: Instant,
    read: Duration,
    updated: Duration,
}

impl Trace {
    fn shared(ready: bool) -> Mutex<Self> {
        Mutex::new(Self {
            queued: Instant::now(),
            read: Duration::ZERO,
            updated: Duration::ZERO,
            ready,
        })
    }
}

struct Pointer<'a> {
    trace: &'a Mutex<Trace>,
    count: usize,
}
impl AsyncEventSource for Pointer<'_> {
    type Error = Infallible;
    async fn next_event(&mut self) -> Result<Option<Event>, Infallible> {
        let ready = {
            let mut trace = self.trace.lock().unwrap();
            if trace.ready {
                trace.read = trace.queued.elapsed();
            }
            std::mem::take(&mut trace.ready)
        };
        if !ready {
            // One report arrives per pointer frame. The observer queues the
            // next one synchronously, before the next call to select.
            return std::future::pending().await;
        }
        let x = 10 + (self.count % 360) as u16;
        self.count += 1;
        Ok(Some(Event::Mouse(MouseEvent::new(
            MouseEventKind::Drag(MouseButton::Left),
            Position::new(x, 60),
            KeyModifiers::NONE,
        ))))
    }
}

#[derive(Debug)]
enum Msg {
    Drag(Position),
    Data(usize),
}

struct Live<'a> {
    trace: &'a Mutex<Trace>,
    tx: MessageSender<Msg>,
    text: String,
    received: usize,
    drags: usize,
    cursor: Position,
}

impl App for Live<'_> {
    type Message = Msg;
    fn tick_rate(&self) -> Option<Duration> {
        Some(Duration::from_millis(1))
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        let Event::Mouse(mouse) = event else {
            return None;
        };
        Some(Msg::Drag(mouse.position))
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Drag(at) => {
                assert_eq!(at.x as usize, 10 + self.drags % 360);
                self.cursor = at;
                self.drags += 1;
                let mut trace = self.trace.lock().unwrap();
                trace.updated = trace.queued.elapsed();
                if self.drags == WARMUP + REPORTS {
                    return Cmd::quit();
                }
            }
            Msg::Data(seq) => {
                assert_eq!(self.received, seq);
                self.received += 1;
                // A deterministic saturated stream, including producer cost.
                self.tx.try_send(Msg::Data(self.received)).unwrap();
            }
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        paint(frame, &self.text, self.received, Some(self.cursor));
    }
}

fn paint(frame: &mut Frame<'_>, text: &str, received: usize, cursor: Option<Position>) {
    assert_eq!(frame.area(), Rect::new(0, 0, 400, 120));
    let scroll = (received / 1024) % 500;
    frame.render_widget(Markdown::new(text).scroll(scroll as u16), frame.area());
    let buf = frame.buffer_mut();
    buf.set_fmt(
        Position::new(350, 0),
        50,
        format_args!("Received {received}"),
        Style::new(),
    );
    if let Some(at) = cursor {
        buf.set_str_clipped(at, 9, "Moving…", Style::new());
    }
}

#[derive(Clone, Copy)]
struct Sample {
    queue: Duration,
    update: Duration,
    total: Duration,
}

struct Meter<'a> {
    trace: &'a Mutex<Trace>,
    samples: Vec<Sample>,
    base: HeapCounters,
    end: Option<HeapCounters>,
    previous: usize,
    worst: usize,
    input: usize,
    data: usize,
    ticks: usize,
}

impl FrameObserver for Meter<'_> {
    fn on_frame(&mut self, _: &FrameMetrics) {
        panic!("missing cause")
    }
    fn on_batch(&mut self, cause: FrameCause, m: &FrameMetrics) {
        match cause {
            FrameCause::Messages(n) => {
                // A new drag is ready as soon as each input frame completes.
                assert!(n <= 64, "background budget overrun: {n}");
                self.data += n as usize;
            }
            FrameCause::Tick => self.ticks += 1,
            FrameCause::Input(1) => {
                let mut trace = self.trace.lock().unwrap();
                let total = trace.queued.elapsed();
                assert!(m.produced && m.input_to_frame().unwrap() <= total);
                self.input += 1;
                if self.input > WARMUP {
                    self.worst = self.worst.max(self.previous);
                    self.samples.push(Sample {
                        queue: trace.read,
                        update: trace.updated,
                        total,
                    });
                } else if self.input == WARMUP {
                    self.base = HeapCounters::read();
                }
                if self.input == WARMUP + REPORTS {
                    self.end = Some(HeapCounters::read());
                }
                self.previous = 0;
                trace.queued = Instant::now();
                trace.ready = true;
                return;
            }
            _ => panic!("unexpected cause {cause:?}"),
        }
        self.previous += 1;
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let trace = Trace::shared(true);
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::MIN);
    tx.try_send(Msg::Data(0)).unwrap();
    let app = CachedApp::new(Live {
        trace: &trace,
        tx,
        text: document(),
        received: 0,
        drags: 0,
        cursor: Position::new(10, 60),
    });
    let mut events = Pointer {
        trace: &trace,
        count: 0,
    };
    let mut meter = Meter {
        trace: &trace,
        samples: Vec::with_capacity(REPORTS),
        base: HeapCounters::read(),
        end: None,
        previous: 0,
        worst: 0,
        input: 0,
        data: 0,
        ticks: 0,
    };
    let done = run_async_with_inbox_and_observer(
        app,
        TestBackend::new(400, 120),
        &mut events,
        &mut inbox,
        &mut meter,
    )
    .await
    .unwrap()
    .into_inner();
    // Terminal and runtime buffers are freed after the final draw.
    let shutdown = HeapCounters::read().delta(&meter.base);
    assert_eq!(
        (shutdown.allocs, shutdown.reallocs, shutdown.bytes),
        (0, 0, 0)
    );
    let cost = meter.end.unwrap().delta(&meter.base);
    assert_eq!(meter.samples.len(), REPORTS);
    assert_eq!(events.count, done.drags);
    assert_eq!(meter.input, done.drags);
    assert_eq!(meter.data, done.received);
    assert!(meter.data > 0);
    assert!(matches!(inbox.try_recv(), Ok(Msg::Data(n)) if n == done.received));
    eprintln!(
        "queued pointer: {REPORTS} reports at 400x120, {} data items and {} ticks including warmup, at most {} intervening batches, {} calls, {} bytes",
        meter.data, meter.ticks, meter.worst, cost.allocs, cost.bytes
    );
    report(&mut meter.samples);
    assert!(meter.worst <= 1);
    assert_eq!(cost, HeapCounters::default());
    idle::run().await;
}

fn report(samples: &mut [Sample]) {
    assert_eq!(samples.len(), REPORTS);
    let mut report = |label: &str, field: fn(&Sample) -> Duration| {
        samples.sort_unstable_by_key(field);
        let mean = samples.iter().map(field).sum::<Duration>() / REPORTS as u32;
        let median = field(&samples[(REPORTS - 1) / 2]);
        let tail = field(&samples[(REPORTS * 99).div_ceil(100) - 1]);
        eprintln!("{label}: mean {mean:?}, p50 {median:?}, p99 {tail:?}");
        (mean, tail)
    };
    report("queue", |s| s.queue);
    report("update", |s| s.update);
    let (mean, tail) = report("frame", |s| s.total);
    if std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
        assert!(mean < Duration::from_millis(1) && tail <= Duration::from_millis(1));
    }
}
