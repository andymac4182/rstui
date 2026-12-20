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
    for _ in 0..1000 {
        for n in 0..512 {
            tx.try_send(n).unwrap();
        }
        for n in 0..512 {
            assert_eq!(inbox.try_recv().unwrap(), n);
        }
    }
    let ring = HeapCounters::read().delta(&before);
    assert_eq!(ring, HeapCounters::default());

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
