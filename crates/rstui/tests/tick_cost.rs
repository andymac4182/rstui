//! Switching between idle and animation must not reallocate a Tokio
//! timer. Keep this process isolated for the global allocator snapshot.
#![cfg(feature = "async")]

use rstui::{
    core::{Event, Frame, TestBackend},
    runtime::{
        App, AsyncEventSource, Cmd, FrameMetrics, FrameObserver, prepare_async_driver,
        run_async_with_observer,
    },
};
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use std::{convert::Infallible, task::Poll, time::Duration};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::system();

const EVENTS: usize = 2000;

struct Input {
    pause: bool,
}

impl AsyncEventSource for Input {
    type Error = Infallible;

    async fn next_event(&mut self) -> Result<Option<Event>, Infallible> {
        std::future::poll_fn(|cx| {
            if std::mem::take(&mut self.pause) {
                // End the ready burst. Keep this transition even when
                // the pending future is cancelled by the other arm.
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                self.pause = true;
                Poll::Ready(Ok(Some(Event::FocusGained)))
            }
        })
        .await
    }
}

struct Toggles(usize);

impl App for Toggles {
    type Message = ();

    fn tick_rate(&self) -> Option<Duration> {
        match self.0 % 3 {
            0 => None,
            1 => Some(Duration::from_secs(32)),
            _ => Some(Duration::from_secs(64)),
        }
    }

    fn on_event(&self, _: Event) -> Option<()> {
        Some(())
    }

    fn update(&mut self, (): ()) -> Cmd<()> {
        self.0 += 1;
        if self.0 == EVENTS {
            Cmd::quit()
        } else {
            Cmd::none()
        }
    }

    fn view(&self, _: &mut Frame<'_>) {}
}

#[derive(Default)]
struct Counter {
    start: HeapCounters,
    frames: usize,
}

impl FrameObserver for Counter {
    fn on_initial_frame(&mut self) {
        self.start = HeapCounters::read();
    }

    fn on_frame(&mut self, metrics: &FrameMetrics) {
        assert_eq!(metrics.events_coalesced, 1);
        self.frames += 1;
        assert_eq!(
            HeapCounters::read().delta(&self.start),
            HeapCounters::default()
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn changing_tick_rate_keeps_the_timer_inline() {
    prepare_async_driver().await;
    let warm = HeapCounters::read();
    // Sustained input can exhaust an entire coalescing budget and
    // explicitly yield back to Tokio before any timer fires.
    tokio::task::yield_now().await;
    assert_eq!(HeapCounters::read().delta(&warm), HeapCounters::default());
    let mut counter = Counter::default();
    let result = run_async_with_observer(
        Toggles(0),
        TestBackend::new(4, 1),
        &mut Input { pause: false },
        &mut counter,
    )
    .await
    .unwrap();
    assert_eq!(result.0, EVENTS);
    assert_eq!(counter.frames, EVENTS);
}
