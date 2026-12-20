//! Exercise public observers, including paints with no terminal input.
use super::*;
use crate::Cmd;
use rstui_core::{Event, KeyEvent, TestBackend, TestEventSource};

#[derive(Default)]
struct Trace(
    Vec<(FrameCause, FrameMetrics)>,
    bool,
    Vec<Duration>,
    Option<(Instant, Option<Instant>)>,
);

impl FrameObserver for Trace {
    fn on_initial_frame(&mut self) {
        assert!(!self.1 && self.0.is_empty());
        self.1 = true;
    }

    fn on_frame(&mut self, _: &FrameMetrics) {
        panic!("batch cause missing");
    }

    fn on_frame_times(&mut self, started: Instant, view_started: Option<Instant>) {
        assert!(self.3.replace((started, view_started)).is_none());
    }

    fn on_input_update(&mut self, report: u32, handled: Duration) {
        assert!(self.1);
        assert_eq!(report as usize, self.2.len() + 1);
        assert!(self.2.last().is_none_or(|&prev| prev <= handled));
        self.2.push(handled);
    }

    fn on_input_batch(&mut self, _: Instant, handled: Duration, metrics: &FrameMetrics) {
        assert_eq!(self.2.len(), metrics.events_coalesced as usize);
        assert_eq!(self.2.last(), Some(&handled));
        assert!(handled <= metrics.logic);
        self.2.clear();
        self.on_batch(FrameCause::Input(metrics.events_coalesced), metrics);
    }

    fn on_batch(&mut self, cause: FrameCause, metrics: &FrameMetrics) {
        assert!(self.1);
        assert!(self.2.is_empty());
        let (start, view) = self.3.take().expect("timing precedes batch");
        assert_eq!(view.is_some(), metrics.produced);
        if let Some(view) = view {
            let offset = view.duration_since(start);
            assert!(offset >= metrics.logic);
            assert!(offset + metrics.view <= metrics.total);
        }
        assert_eq!(metrics.frame, self.0.len() as u64);
        assert_eq!(metrics.logic + metrics.view + metrics.flush, metrics.total);
        if let FrameCause::Input(n) = cause {
            assert_eq!(n, metrics.events_coalesced);
            assert_eq!(metrics.input_latency, metrics.total);
            assert_eq!(
                metrics.input_to_update(),
                metrics.produced.then_some(metrics.logic)
            );
            assert_eq!(
                metrics.input_to_frame(),
                metrics.produced.then_some(metrics.total)
            );
        } else {
            assert_eq!(metrics.events_coalesced, 0);
            assert!(metrics.input_latency.is_zero());
            assert_eq!(metrics.input_to_update(), None);
            assert_eq!(metrics.input_to_frame(), None);
        }
        if !metrics.produced {
            assert!(metrics.view.is_zero() && metrics.flush.is_zero());
        }
        self.0.push((cause, *metrics));
    }
}

#[test]
fn a_large_worker_burst_after_a_paint_gets_a_short_first_turn() {
    #[derive(Default)]
    struct Live(usize);
    impl App for Live {
        type Message = usize;
        fn on_event(&self, _: Event) -> Option<usize> {
            Some(0)
        }
        fn update(&mut self, seq: usize) -> Cmd<usize> {
            assert_eq!(seq, self.0);
            self.0 += 1;
            if seq == 2048 {
                Cmd::quit()
            } else {
                Cmd::none()
            }
        }
        fn view(&self, _: &mut rstui_core::Frame<'_>) {}
    }
    struct Input(Option<mpsc::Sender<thread::Result<usize>>>);
    impl EventSource for Input {
        type Error = std::convert::Infallible;
        fn poll_event(&mut self, _: Option<Duration>) -> Result<Option<Event>, Self::Error> {
            let Some(tx) = self.0.take() else {
                return Ok(None);
            };
            for n in 1..=2048 {
                tx.send(Ok(n)).unwrap();
            }
            Ok(Some(Event::from(KeyEvent::char('d'))))
        }
    }
    let (tx, rx) = mpsc::channel();
    let mut trace = Trace::default();
    let done = run_core(
        Live::default(),
        TestBackend::new(2, 1),
        &mut Input(Some(tx)),
        &mut InlineExecutor,
        Some(&rx),
        Some(&mut trace),
    )
    .unwrap();
    assert_eq!(done.0, 2049);
    assert_eq!(trace.0[0].0, FrameCause::Input(1));
    assert!(matches!(trace.0[1].0, FrameCause::Commands(1..=64)));
    assert_eq!(result_budget(false), (COALESCE_LIMIT, COALESCE_TIME_BUDGET));
    assert_eq!(result_budget(true), (64, Duration::from_micros(125)));
}

struct Jobs(usize);
impl App for Jobs {
    type Message = ();
    fn init(&mut self) -> Cmd<()> {
        Cmd::batch((0..self.0).map(|_| Cmd::perform(|| ())))
    }
    fn update(&mut self, (): ()) -> Cmd<()> {
        self.0 -= 1;
        if self.0 == 0 {
            Cmd::quit()
        } else {
            Cmd::none()
        }
    }
    fn view(&self, _: &mut rstui_core::Frame<'_>) {}
}

#[test]
fn worker_batches_count_every_result_including_the_quit_paint() {
    for pooled in [false, true] {
        let mut input = TestEventSource::new();
        let mut trace = Trace::default();
        let backend = TestBackend::new(4, 1);
        let jobs = Jobs(8);
        let done = if pooled {
            run_pooled_with_observer(jobs, backend, &mut input, NonZeroUsize::MIN, &mut trace)
        } else {
            run_threaded_with_observer(jobs, backend, &mut input, &mut trace)
        }
        .unwrap();
        assert_eq!(done.0, 0);
        let n = trace
            .0
            .iter()
            .map(|(cause, m)| {
                assert!(m.produced);
                let FrameCause::Commands(count) = cause else {
                    panic!("{cause:?}")
                };
                *count
            })
            .sum::<u32>();
        assert_eq!(n, 8);
    }
}

#[test]
fn simple_observer_still_receives_skipped_input() {
    #[derive(Default)]
    struct Count(u32);
    impl FrameObserver for Count {
        fn on_frame(&mut self, m: &FrameMetrics) {
            assert!(!m.produced);
            assert!(m.events_coalesced as usize <= COALESCE_LIMIT);
            assert_eq!(m.input_to_update(), None);
            assert_eq!(m.input_to_frame(), None);
            self.0 += m.events_coalesced;
        }
    }
    let events = (0..2048).map(|_| Event::from(KeyEvent::char('a')));
    let mut input = TestEventSource::with_events(events);
    let mut count = Count::default();
    run_with_observer(Jobs(0), TestBackend::new(4, 1), &mut input, &mut count).unwrap();
    assert_eq!(count.0, 2048);
}

#[cfg(feature = "async")]
struct Flood(usize);

#[cfg(feature = "async")]
impl AsyncEventSource for Flood {
    type Error = std::convert::Infallible;
    async fn next_event(&mut self) -> Result<Option<Event>, Self::Error> {
        self.0 += 1;
        // Stop at a finite bound even if polling loses fairness.
        Ok((self.0 < COALESCE_LIMIT * 512).then(|| Event::from(KeyEvent::char('a'))))
    }
}

#[cfg(feature = "async")]
#[tokio::test(start_paused = true)]
async fn ready_pointer_gets_a_turn_between_background_batches() {
    // Keep each chosen source continuously ready. A completed sleep
    // models a fresh deadline on every turn, even with paused time.
    for mask in 0u8..8 {
        let mut priority = Priority::default();
        let mut events = Flood(0);
        let mut exec = TokioCommandExecutor {
            handle: tokio::runtime::Handle::current(),
            front: None,
            replies: None,
        };
        let (tx, mut inbox) = crate::MessageInbox::channel(NonZeroUsize::new(8).unwrap());
        let mut timer =
            std::pin::pin!((mask & 4 != 0).then(|| tokio::time::sleep(Duration::from_millis(1))));
        tokio::time::advance(Duration::from_secs(1)).await;
        for n in 0..8 {
            if mask & 1 != 0 {
                exec.sender().send(n).unwrap();
            }
            if mask & 2 != 0 {
                tx.try_send(n).unwrap();
            }
        }
        let expected: Vec<_> = [1, 2, 4]
            .into_iter()
            .filter(|source| mask & source != 0)
            .collect();
        let mut index = 0;
        for turn in 0..12 {
            let wake = wait_for_work(
                &mut priority,
                &mut events,
                &mut exec,
                (mask & 2 != 0).then_some(&mut inbox),
                timer.as_mut().as_pin_mut(),
                std::future::ready(()),
            )
            .await;
            if mask == 0 || turn % 2 == 0 {
                assert!(
                    matches!(wake, Wake::Input(Ok(Some(_)))),
                    "mask {mask} turn {turn}"
                );
            } else {
                let source = match wake {
                    Wake::Batch(_, BatchSource::Commands) => 1,
                    Wake::Batch(_, BatchSource::Inbox) => 2,
                    Wake::Tick => 4,
                    Wake::Input(_) => panic!("starved background mask {mask} on turn {turn}"),
                };
                assert_eq!(
                    source,
                    expected[index % expected.len()],
                    "mask {mask} turn {turn}"
                );
                index += 1;
            }
        }
    }
}

#[cfg(feature = "async")]
#[tokio::test(start_paused = true)]
async fn idle_background_never_arms_a_writer_wakeup() {
    let mut priority = Priority {
        background_first: true,
        next: Background::Command,
    };
    let mut input = Flood(0);
    let mut exec = TokioCommandExecutor::<u8> {
        handle: tokio::runtime::Handle::current(),
        front: None,
        replies: None,
    };
    let (_tx, mut inbox) = crate::MessageInbox::channel(NonZeroUsize::new(1).unwrap());
    let mut timer = std::pin::pin!(tokio::time::sleep(Duration::from_secs(1)));
    for mask in 1..8 {
        if mask & 4 != 0 {
            drop(exec.sender());
        }
        let wake = wait_for_work(
            &mut priority,
            &mut input,
            &mut exec,
            (mask & 2 != 0).then_some(&mut inbox),
            (mask & 1 != 0).then_some(timer.as_mut()),
            std::future::poll_fn(|_| panic!("no background work is ready")),
        )
        .await;
        assert!(matches!(wake, Wake::Input(Ok(Some(_)))));
    }
}

#[cfg(feature = "async")]
#[tokio::test(start_paused = true)]
async fn a_cancelled_paint_keeps_the_first_reply_ahead_of_new_commands() {
    let mut priority = Priority {
        background_first: true,
        next: Background::Command,
    };
    let mut input = Flood(0);
    let mut exec = TokioCommandExecutor {
        handle: tokio::runtime::Handle::current(),
        front: None,
        replies: None,
    };
    let sender = exec.sender();
    for value in 1..=4 {
        sender.send(value).unwrap();
        let wake = wait_for_work(
            &mut priority,
            &mut input,
            &mut exec,
            None,
            None,
            std::future::pending(),
        )
        .await;
        assert!(matches!(wake, Wake::Input(Ok(Some(_)))));
    }
    let wake = wait_for_work(
        &mut priority,
        &mut input,
        &mut exec,
        None,
        None,
        std::future::ready(()),
    )
    .await;
    assert!(matches!(wake, Wake::Batch(1, BatchSource::Commands)));
    assert_eq!(exec.try_recv(), Some(2));
    assert_eq!(exec.try_recv(), Some(3));
    assert_eq!(exec.try_recv(), Some(4));
    assert_eq!(exec.try_recv(), None);
}

#[cfg(feature = "async")]
#[tokio::test(start_paused = true)]
async fn blocked_output_keeps_background_work_queued_and_the_pointer_live() {
    let mut priority = Priority {
        background_first: true,
        next: Background::Inbox,
    };
    let mut input = Flood(0);
    let mut exec = TokioCommandExecutor {
        handle: tokio::runtime::Handle::current(),
        front: None,
        replies: None,
    };
    exec.sender().send(41).unwrap();
    let (tx, mut inbox) = crate::MessageInbox::channel(NonZeroUsize::new(1).unwrap());
    tx.try_send(42).unwrap();
    let mut timer = std::pin::pin!(tokio::time::sleep(Duration::from_millis(1)));
    tokio::time::advance(Duration::from_millis(2)).await;

    // A ready message, command and tick have priority, but each would
    // force the next paint to wait for the previous output.
    for _ in 0..4 {
        let wake = wait_for_work(
            &mut priority,
            &mut input,
            &mut exec,
            Some(&mut inbox),
            Some(timer.as_mut()),
            std::future::pending(),
        )
        .await;
        assert!(matches!(wake, Wake::Input(Ok(Some(_)))));
    }
    assert_eq!(input.0, 4);
    assert_eq!(inbox.len(), 1);
    assert!(
        tx.try_send(43).is_err(),
        "the producer must still see a full queue"
    );

    // A cancelled wait must not consume a message or lose the deadline.
    // Resume the normal input/background alternation in priority order.
    for turn in 0..5 {
        let wake = wait_for_work(
            &mut priority,
            &mut input,
            &mut exec,
            Some(&mut inbox),
            Some(timer.as_mut()),
            std::future::ready(()),
        )
        .await;
        assert!(matches!(
            (turn, wake),
            (0, Wake::Batch(42, BatchSource::Inbox))
                | (1 | 3, Wake::Input(Ok(Some(_))))
                | (2, Wake::Tick)
                | (4, Wake::Batch(41, BatchSource::Commands))
        ));
    }
}

#[cfg(feature = "async")]
#[tokio::test(start_paused = true)]
async fn continuously_ready_input_cannot_starve_timers_or_commands() {
    #[derive(Default)]
    struct Progress {
        result: bool,
        tick: bool,
    }
    impl App for Progress {
        type Message = bool;
        fn init(&mut self) -> Cmd<bool> {
            Cmd::tick(Duration::from_millis(2), || false)
        }
        fn tick_rate(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }
        fn on_tick(&self) -> Option<bool> {
            Some(true)
        }
        fn update(&mut self, tick: bool) -> Cmd<bool> {
            self.result |= !tick;
            self.tick |= tick;
            if self.result && self.tick {
                Cmd::quit()
            } else {
                Cmd::none()
            }
        }
        fn view(&self, _: &mut rstui_core::Frame<'_>) {}
    }
    let clock = tokio::spawn(async {
        for _ in 0..64 {
            tokio::time::advance(Duration::from_millis(1)).await;
        }
    });
    let mut input = Flood(0);
    let mut trace = Trace::default();
    let app = run_async_with_observer(
        Progress::default(),
        TestBackend::new(4, 1),
        &mut input,
        &mut trace,
    )
    .await
    .unwrap();
    clock.await.unwrap();
    assert!(app.result && app.tick);
    assert!(matches!(trace.0.first(),Some((FrameCause::Input(_),m)) if !m.produced));
    assert!(
        trace
            .0
            .iter()
            .any(|(cause, _)| *cause == FrameCause::Commands(1))
    );
    assert!(trace.0.iter().any(|(cause, _)| *cause == FrameCause::Tick));
    assert!(input.0 < COALESCE_LIMIT * 512);
    // The unobserved future must remain spawnable on a worker.
    fn assert_send(_: impl Send) {}
    assert_send(run_async(
        Progress::default(),
        TestBackend::new(4, 1),
        &mut input,
    ));
}

#[cfg(feature = "async")]
#[tokio::test(start_paused = true)]
async fn inbox_and_keyboard_flood_allow_command_and_tick_progress() {
    #[derive(Default)]
    struct AppState {
        tick: bool,
        reply: bool,
        received: usize,
        input: usize,
    }
    enum Msg {
        Tick,
        Reply,
        Key,
        Data(usize),
    }
    impl App for AppState {
        type Message = Msg;
        fn init(&mut self) -> Cmd<Msg> {
            Cmd::tick(Duration::from_millis(2), || Msg::Reply)
        }
        fn tick_rate(&self) -> Option<Duration> {
            Some(Duration::from_millis(1))
        }
        fn on_tick(&self) -> Option<Msg> {
            Some(Msg::Tick)
        }
        fn on_event(&self, _: Event) -> Option<Msg> {
            Some(Msg::Key)
        }
        fn update(&mut self, message: Msg) -> Cmd<Msg> {
            match message {
                Msg::Tick => self.tick = true,
                Msg::Reply => self.reply = true,
                Msg::Key => self.input += 1,
                Msg::Data(expected) => {
                    assert_eq!(self.received, expected);
                    self.received += 1;
                }
            }
            if self.tick && self.reply && self.received > 0 && self.input > 0 {
                Cmd::quit()
            } else {
                Cmd::none()
            }
        }
        fn view(&self, _: &mut rstui_core::Frame<'_>) {}
    }

    let capacity = COALESCE_LIMIT * 64;
    let (tx, mut inbox) = crate::MessageInbox::channel(NonZeroUsize::new(capacity).unwrap());
    for message in 0..capacity {
        assert!(tx.try_send(Msg::Data(message)).is_ok());
    }
    let clock = tokio::spawn(async {
        for _ in 0..64 {
            tokio::time::advance(Duration::from_millis(1)).await;
        }
    });
    let mut input = Flood(0);
    let mut trace = Trace::default();
    let app = run_async_with_inbox_and_observer(
        AppState::default(),
        TestBackend::new(4, 1),
        &mut input,
        &mut inbox,
        &mut trace,
    )
    .await
    .unwrap();
    clock.await.unwrap();
    assert!(app.reply && app.tick && app.input > 0 && app.received > 0);
    assert!(matches!(trace.0[0].0, FrameCause::Input(_)));
    assert!(
        trace
            .0
            .iter()
            .any(|(cause, _)| *cause == FrameCause::Commands(1))
    );
    assert!(trace.0.iter().any(|(cause, _)| *cause == FrameCause::Tick));
    assert!(
        trace
            .0
            .iter()
            .any(|(cause, _)| matches!(cause, FrameCause::Messages(_)))
    );
    assert_eq!(inbox.len() + app.received, capacity);
    assert!(!inbox.is_empty());
    assert!(matches!(inbox.try_recv(),Ok(Msg::Data(n)) if n==app.received));

    fn assert_send(_: impl Send) {}
    assert_send(run_async_with_inbox(
        AppState::default(),
        TestBackend::new(1, 1),
        &mut input,
        &mut inbox,
    ));
}
