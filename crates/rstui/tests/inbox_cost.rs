//! Isolated allocation and timing check for ordered delivery and live Markdown.

use rstui::{
    CachedApp,
    core::{Event, Frame, Position, Rect, Style, TestBackend},
    runtime::{
        App, AsyncEventSource, Cmd, FrameCause, FrameMetrics, FrameObserver, MessageInbox,
        run_async_with_inbox_and_observer,
    },
    widgets::Markdown,
};
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use std::{
    convert::Infallible,
    num::NonZeroUsize,
    time::{Duration, Instant},
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::system();

struct Quiet;
impl AsyncEventSource for Quiet {
    type Error = Infallible;
    async fn next_event(&mut self) -> Result<Option<Event>, Infallible> {
        std::future::pending().await
    }
}

const ITEMS: usize = if cfg!(debug_assertions) {
    32_768
} else {
    512_000
};

struct Stream {
    accepted: usize,
    source: String,
}

impl App for Stream {
    type Message = usize;
    fn update(&mut self, seq: usize) -> Cmd<usize> {
        self.accepted += 1;
        assert_eq!(self.accepted, seq);
        if seq == ITEMS {
            Cmd::quit()
        } else {
            Cmd::none()
        }
    }

    fn view(&self, frame: &mut Frame<'_>) {
        assert_eq!(frame.area(), Rect::new(0, 0, 400, 120));
        let scroll = (self.accepted / 100) % 500;
        frame.render_widget(
            Markdown::new(self.source.as_str()).scroll(scroll as u16),
            frame.area(),
        );
        frame.buffer_mut().set_fmt(
            Position::new(352, 119),
            48,
            format_args!("Received {}", self.accepted),
            Style::new(),
        );
    }
}

struct Meter {
    start: Option<(Instant, HeapCounters, usize)>,
    samples: Vec<(Duration, Duration)>,
    previous: Instant,
    end: Option<HeapCounters>,
    messages: usize,
}

impl FrameObserver for Meter {
    fn on_frame(&mut self, _: &FrameMetrics) {
        panic!("missing batch cause");
    }
    fn on_batch(&mut self, cause: FrameCause, m: &FrameMetrics) {
        let FrameCause::Messages(n) = cause else {
            panic!("unexpected event")
        };
        self.messages += n as usize;
        let now = Instant::now();
        if self.start.is_some() {
            self.samples.push((m.total, now - self.previous));
        } else if self.messages >= 2048 {
            self.start = Some((now, HeapCounters::read(), self.messages));
        }
        // Stop before runtime and channel teardown. Still check for new
        // allocations through shutdown below.
        if self.messages == ITEMS {
            self.end = Some(HeapCounters::read());
        }
        self.previous = now;
    }
}

fn checkpoint(label: &str) {
    use std::io::Write;

    println!("cpu {label}");
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

// The CPU driver measures exactly 1,000 fill/drain cycles, starting
// after channel setup. Both paths deliver and check the same 512 IDs.
fn queue_cost(
    tx: &rstui::runtime::MessageSender<usize>,
    inbox: &mut MessageInbox<usize>,
    grouped: bool,
    counters: bool,
) -> Duration {
    if counters {
        checkpoint("start");
    }
    let before = HeapCounters::read();
    let started = Instant::now();
    for _ in 0..1000 {
        if grouped {
            for start in (0..512).step_by(16) {
                tx.try_send_batch(std::array::from_fn::<_, 16, _>(|i| start + i))
                    .unwrap();
            }
        } else {
            for n in 0..512 {
                tx.try_send(n).unwrap();
            }
        }
        for n in 0..512 {
            assert_eq!(inbox.try_recv().unwrap(), n);
        }
    }
    let elapsed = started.elapsed();
    let heap = HeapCounters::read().delta(&before);
    if counters {
        checkpoint("finish");
    }
    assert_eq!(heap, HeapCounters::default());
    elapsed
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::new(512).unwrap());
    let before = HeapCounters::read();
    // Exercise the very first empty wait and cancellation, before a
    // notification can be left over from sending to an empty queue.
    {
        let mut receive = std::pin::pin!(inbox.recv());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(receive.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(HeapCounters::read().delta(&before), HeapCounters::default());
    let mode = std::env::args().nth(1);
    if matches!(mode.as_deref(), Some("--send-single" | "--send-grouped")) {
        let elapsed = queue_cost(
            &tx,
            &mut inbox,
            mode.as_deref() == Some("--send-grouped"),
            std::env::var_os("RSTUI_BENCH_CPU").is_some(),
        );
        println!("1000 batches in {elapsed:?}, 512 messages per batch, zero heap calls");
        return;
    }
    let one = queue_cost(&tx, &mut inbox, false, false);
    let grouped = queue_cost(&tx, &mut inbox, true, false);
    let before = HeapCounters::read();
    tx.try_send_batch([1; 512]).unwrap();
    assert!(tx.try_send_batch([2, 3]).is_err());
    for _ in 0..512 {
        assert_eq!(inbox.try_recv(), Ok(1));
    }
    let ring = HeapCounters::read().delta(&before);
    assert_eq!(ring, HeapCounters::default());
    eprintln!(
        "512,000 ordered messages per run, single sends {one:?}, groups of 16 {grouped:?}, zero heap calls"
    );

    let screen = TestBackend::new(400, 120);
    let app = CachedApp::new(Stream {
        accepted: 0,
        source: "### Results\n\n- **Passed** checks\n- Inspect the `worker` result\n\n".repeat(300),
    });
    let mut meter = Meter {
        previous: Instant::now(),
        start: None,
        end: None,
        samples: Vec::with_capacity(ITEMS),
        messages: 0,
    };
    // Keep the last sender alive through the last draw. Otherwise completion
    // of this future frees its Arc<Producers> while messages are in flight.
    let producer = async {
        for seq in 1..=ITEMS {
            tx.send(seq).await.unwrap();
        }
    };
    let mut events = Quiet;
    let driver =
        run_async_with_inbox_and_observer(app, screen, &mut events, &mut inbox, &mut meter);
    let (done, ()) = tokio::join!(driver, producer);
    let (time, base, skip) = meter.start.unwrap();
    let accepted = done.unwrap().into_inner().accepted;
    assert!(inbox.is_empty());
    let close = HeapCounters::read();
    drop(tx);
    assert_eq!(
        HeapCounters::read().delta(&close),
        HeapCounters {
            deallocs: 1,
            ..Default::default()
        }
    );
    drop(inbox);
    let elapsed = time.elapsed();
    let shutdown = HeapCounters::read().delta(&base);
    assert_eq!(
        (shutdown.allocs, shutdown.reallocs, shutdown.bytes),
        (0, 0, 0)
    );
    let measured = meter.end.unwrap().delta(&base);
    assert_eq!(accepted, ITEMS);
    assert_eq!(meter.messages, ITEMS);
    let frames = meter.samples.len();
    let rank = frames - 1 - frames / 100;
    let p99 = meter.samples.select_nth_unstable_by_key(rank, |s| s.0).1.0;
    let interval = meter.samples.select_nth_unstable_by_key(rank, |s| s.1).1.1;
    let rate = frames as f64 / elapsed.as_secs_f64();
    let throughput = (ITEMS - skip) as f64 / elapsed.as_secs_f64();
    eprintln!(
        "live: {frames} frames, {rate:.0} FPS, {throughput:.0} messages/s, p99 work {p99:?}, p99 interval {interval:?}, {} calls, {} bytes",
        measured.allocs, measured.bytes
    );
    assert_eq!(measured, HeapCounters::default());
    if std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
        assert!(rate > 1000. && p99.max(interval) <= Duration::from_millis(1));
    }
}
