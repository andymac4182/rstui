//! Bounded worker concurrency with timers owned by the event loop.
//! A timer only joins the worker queue once its deadline arrives.

use super::{COMMAND_POLL_INTERVAL, CommandExecutor, until_next_multiple};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};
use std::num::NonZeroUsize;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

// Keep the original command box all the way to the worker. A worker
// owns its result sender for its lifetime.
type Job<M> = Box<dyn FnOnce() -> M + Send + 'static>;

struct Timer<M> {
    deadline: Instant,
    work: Job<M>,
}

impl<M> PartialEq for Timer<M> {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline
    }
}
impl<M> Eq for Timer<M> {}
impl<M> PartialOrd for Timer<M> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl<M> Ord for Timer<M> {
    fn cmp(&self, other: &Self) -> Ordering {
        other.deadline.cmp(&self.deadline)
    }
}

struct Queue<M> {
    jobs: VecDeque<Job<M>>,
    closed: bool,
}

struct Workers<M> {
    queue: Mutex<Queue<M>>,
    ready: Condvar,
}

impl<M> Workers<M> {
    fn run(&self, sender: &mpsc::Sender<thread::Result<M>>) {
        loop {
            let work = {
                let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
                let mut queue = self
                    .ready
                    .wait_while(queue, |q| q.jobs.is_empty() && !q.closed)
                    .unwrap_or_else(|e| e.into_inner());
                let Some(work) = queue.jobs.pop_front() else {
                    return;
                };
                work
            };
            let _ = sender.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
        }
    }
}

pub(super) struct PooledCommandExecutor<M> {
    sender: mpsc::Sender<thread::Result<M>>,
    workers: Arc<Workers<M>>,
    limit: NonZeroUsize,
    started: usize,
    pending: usize,
    timers: BinaryHeap<Timer<M>>,
}

impl<M: Send + 'static> PooledCommandExecutor<M> {
    pub(super) fn new(sender: mpsc::Sender<thread::Result<M>>, limit: NonZeroUsize) -> Self {
        Self {
            sender,
            workers: Arc::new(Workers {
                queue: Mutex::new(Queue {
                    jobs: VecDeque::new(),
                    closed: false,
                }),
                ready: Condvar::new(),
            }),
            limit,
            started: 0,
            pending: 0,
            timers: BinaryHeap::new(),
        }
    }

    fn submit(&mut self, work: Job<M>) {
        if self.started < self.limit.get() && self.pending >= self.started {
            let workers = self.workers.clone();
            let sender = self.sender.clone();
            thread::Builder::new()
                .name(format!("rstui-cmd-pool-{}", self.started))
                .spawn(move || workers.run(&sender))
                .expect("failed to start a command worker");
            self.started += 1;
        }
        self.pending += 1;
        self.workers
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .jobs
            .push_back(work);
        self.workers.ready.notify_one();
    }
}

impl<M: Send + 'static> CommandExecutor<M> for PooledCommandExecutor<M> {
    fn perform(&mut self, work: Job<M>) -> Option<M> {
        self.submit(work);
        None
    }

    fn timer(&mut self, delay: Duration, aligned: bool, work: Job<M>) -> Option<M> {
        let wait = if aligned {
            until_next_multiple(delay)
        } else {
            delay
        };
        if wait.is_zero() {
            self.submit(work);
        } else {
            // Avoid platform Instant overflow even for a nonsensical delay.
            let now = Instant::now();
            let deadline = now
                .checked_add(wait)
                .unwrap_or_else(|| now + Duration::from_secs(u32::MAX.into()));
            self.timers.push(Timer { deadline, work });
        }
        None
    }

    fn poll_delay(&mut self) -> Option<Duration> {
        // Only this thread ever arms timers. When idle it is safe to wait
        // for input or the earliest deadline, with no periodic wakeup.
        let mut delay = (self.pending != 0).then_some(COMMAND_POLL_INTERVAL);
        if self.timers.is_empty() {
            return delay;
        }
        let now = Instant::now();
        while let Some(next) = self.timers.peek() {
            if next.deadline > now {
                let wait = (next.deadline - now).min(Duration::from_secs(3600));
                return Some(delay.map_or(wait, |d| d.min(wait)));
            }
            let job = self.timers.pop().expect("peeked timer").work;
            self.submit(job);
            delay = Some(COMMAND_POLL_INTERVAL);
        }
        delay
    }

    fn received(&mut self) {
        self.pending -= 1;
    }
}

impl<M> Drop for PooledCommandExecutor<M> {
    fn drop(&mut self) {
        // Timers drop with the executor. Already submitted work drains
        // without blocking terminal restoration on a long-running task.
        self.workers
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .closed = true;
        self.workers.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, Cmd, run_pooled};
    use rstui_core::{Event, EventSource, Frame, TestBackend, TestEventSource};
    use std::convert::Infallible;

    #[test]
    fn ten_thousand_timers_share_the_event_loop_and_drop_on_shutdown() {
        let (tx, rx) = mpsc::channel();
        let mut pool = PooledCommandExecutor::new(tx, NonZeroUsize::MIN);
        let token = Arc::new(());
        for n in 0..10_000 {
            let hold = token.clone();
            pool.timer(
                Duration::from_secs(3600),
                false,
                Box::new(move || {
                    drop(hold);
                    n
                }),
            );
        }
        pool.timer(Duration::MAX, false, Box::new(|| 1));
        assert!(pool.poll_delay().unwrap() > Duration::from_secs(60));
        assert_eq!(pool.started, 0);
        assert_eq!(pool.timers.len(), 10_001);
        pool.perform(Box::new(|| 42));
        assert_eq!(pool.started, 1);
        assert_eq!(pool.poll_delay(), Some(COMMAND_POLL_INTERVAL));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap(),
            42
        );
        pool.received();
        assert!(pool.poll_delay().unwrap() > Duration::from_secs(60));
        drop(pool);
        assert_eq!(Arc::strong_count(&token), 1);
    }

    #[test]
    fn shutdown_drains_submitted_work_without_waiting_for_the_worker() {
        let (tx, rx) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        let mut pool = PooledCommandExecutor::new(tx, NonZeroUsize::MIN);
        pool.perform(Box::new(move || {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            0
        }));
        for i in 1..100 {
            pool.perform(Box::new(move || i));
        }
        assert_eq!(pool.started, 1);
        drop(pool);
        go.send(()).unwrap();
        for expected in 0..100 {
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap(),
                expected
            );
        }
    }

    struct Load(usize);
    impl App for Load {
        type Message = usize;
        fn init(&mut self) -> Cmd<usize> {
            Cmd::perform(|| 1)
        }
        fn update(&mut self, n: usize) -> Cmd<usize> {
            self.0 += n;
            Cmd::none()
        }
        fn view(&self, _: &mut Frame<'_>) {}
    }
    #[test]
    fn an_idle_loop_blocks_after_the_last_result() {
        struct Input;
        impl EventSource for Input {
            type Error = Infallible;
            fn poll_event(
                &mut self,
                timeout: Option<Duration>,
            ) -> Result<Option<Event>, Self::Error> {
                if let Some(wait) = timeout {
                    assert_eq!(wait, COMMAND_POLL_INTERVAL);
                    thread::yield_now();
                }
                Ok(None)
            }
        }
        let app = run_pooled(
            Load(0),
            TestBackend::new(1, 1),
            &mut Input,
            NonZeroUsize::MIN,
        )
        .unwrap();
        assert_eq!(app.0, 1);
    }

    #[test]
    #[should_panic(expected = "command failed")]
    fn worker_panics_reach_the_owner_instead_of_losing_a_result() {
        struct Fail;
        impl App for Fail {
            type Message = ();
            fn init(&mut self) -> Cmd<()> {
                Cmd::perform(|| panic!("command failed"))
            }
            fn update(&mut self, (): ()) -> Cmd<()> {
                Cmd::none()
            }
            fn view(&self, _: &mut Frame<'_>) {}
        }
        let _ = run_pooled(
            Fail,
            TestBackend::new(1, 1),
            &mut TestEventSource::new(),
            NonZeroUsize::MIN,
        );
    }
}
