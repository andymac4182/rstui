//! Exercise public observers, including paints with no terminal input.
use super::*;
use crate::Cmd;
use rstui_core::{Event, KeyEvent, TestBackend, TestEventSource};

#[derive(Default)]
struct Trace(Vec<(FrameCause, FrameMetrics)>);

impl FrameObserver for Trace {
    fn on_frame(&mut self, _: &FrameMetrics) {
        panic!("batch cause missing");
    }

    fn on_batch(&mut self, cause: FrameCause, metrics: &FrameMetrics) {
        assert_eq!(metrics.frame, self.0.len() as u64);
        assert_eq!(metrics.logic + metrics.view + metrics.flush, metrics.total);
        if let FrameCause::Input(n) = cause {
            assert_eq!(n, metrics.events_coalesced);
            assert_eq!(metrics.input_latency, metrics.total);
        } else {
            assert_eq!(metrics.events_coalesced, 0);
            assert!(metrics.input_latency.is_zero());
        }
        if !metrics.produced {
            assert!(metrics.view.is_zero() && metrics.flush.is_zero());
        }
        self.0.push((cause, *metrics));
    }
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
