//! Wait for Darwin TTY edges without a per-report handoff to the reader.
//! The worker never consumes bytes. The foreground checks the level
//! after registering its waker, then waits for an edge across cancelled
//! input futures. A background message alone needs no new syscall.

use crate::unix_input::{self, Reader, Signal, Timer};
use crossterm::event::Event;
use futures_util::task::AtomicWaker;
use std::io;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::thread::{self, JoinHandle};
use std::time::Instant;

#[derive(Debug, Default)]
struct Shared {
    task: AtomicWaker,
    notified: AtomicBool,
    closed: AtomicBool,
    error: Mutex<Option<io::Error>>,
    deadline: Mutex<Option<Instant>>,
}

impl Shared {
    fn run(&self, mut reader: Timer) {
        while !self.closed.load(Ordering::Acquire) {
            let deadline = *self.deadline.lock().unwrap();
            match reader.next_edge(deadline) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    *self.error.lock().unwrap() = Some(error);
                    break;
                }
                Ok(ready) if ready.closed => break,
                Ok(ready) => {
                    let expired = deadline.is_some_and(|d| Instant::now() >= d);
                    if expired {
                        let mut current = self.deadline.lock().unwrap();
                        if *current == deadline {
                            *current = None;
                        }
                    }
                    if expired || ready.input || ready.signal {
                        self.notified.store(true, Ordering::Release);
                        self.task.wake();
                    }
                }
            }
        }
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.task.wake();
        }
    }
}

#[derive(Debug)]
pub(super) struct Watch {
    _signal: Signal,
    reader: Reader,
    interrupt: mio::Waker,
    armed: Option<Instant>,
    waiting: bool,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Watch {
    pub(super) fn start() -> io::Result<Self> {
        let input = io::stdin();
        if !unix_input::enabled() {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Self::on_fd(&input)
    }

    fn on_fd(input: &impl AsFd) -> io::Result<Self> {
        let (signal, _writer, wake) = Signal::listen()?;
        let reader = Reader::new(input, &wake, false)?;
        let poller = Timer::new(input, &wake)?;
        let interrupt = poller.interrupt()?;
        let shared = Arc::new(Shared::default());
        let connection = shared.clone();
        let worker = thread::Builder::new()
            .name("rstui-events".into())
            .spawn(move || connection.run(poller))?;
        Ok(Self {
            _signal: signal,
            reader,
            interrupt,
            armed: None,
            waiting: false,
            shared,
            worker: Some(worker),
        })
    }

    pub(super) fn next(&mut self, cx: &mut Context<'_>) -> Poll<Option<io::Result<Event>>> {
        // Register even on a speculative poll. An input future can
        // be cancelled and recreated by a different task. Clear the
        // edge before checking the level to retain a concurrent wake.
        self.shared.task.register(cx.waker());
        let notified = self.shared.notified.swap(false, Ordering::Acquire);
        if self.waiting
            && !notified
            && !self.shared.closed.load(Ordering::Acquire)
            && self.armed.is_none_or(|d| Instant::now() < d)
        {
            return Poll::Pending;
        }
        self.waiting = false;
        let mut progress = false;
        if let Some(item) = self.reader.probe_edge(&mut progress) {
            return Poll::Ready(Some(item));
        }
        if self.shared.closed.load(Ordering::Acquire) {
            if let Some(error) = self.shared.error.lock().unwrap().take() {
                return Poll::Ready(Some(Err(error)));
            }
            // Closure can race the first probe, including the final bytes
            // in the same socket write. Drain them before reporting EOF.
            return Poll::Ready(self.reader.probe().or_else(|| self.reader.finish().map(Ok)));
        }
        let deadline = self.reader.deadline();
        if deadline != self.armed {
            self.armed = deadline;
            *self.shared.deadline.lock().unwrap() = deadline;
            if let Err(e) = self.interrupt.wake() {
                return Poll::Ready(Some(Err(e)));
            }
        }
        if progress {
            // One chunk per poll. A paste, discarded CSI or a split
            // report may leave bytes readable without another edge.
            cx.waker().wake_by_ref();
        } else {
            self.waiting = true;
        }
        Poll::Pending
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        // Release a cancelled future's task even when no descriptor fires.
        self.shared.task.take();
        let _ = self.interrupt.wake();
        if let Some(worker) = self.worker.take() {
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::task::{Wake, Waker};
    use std::time::Duration;

    struct Notify(SyncSender<()>);

    impl Wake for Notify {
        fn wake(self: Arc<Self>) {
            let _ = self.0.try_send(());
        }
    }

    fn task() -> (Waker, Receiver<()>) {
        let (tx, rx) = sync_channel(1);
        (Waker::from(Arc::new(Notify(tx))), rx)
    }

    fn event(watch: &mut Watch, waker: &Waker, wake: &Receiver<()>) -> Option<Event> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Poll::Ready(item) = watch.next(&mut Context::from_waker(waker)) {
                return item.transpose().unwrap();
            }
            wake.recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap();
        }
    }

    #[test]
    fn replace_cancelled_task_and_rearm_after_each_edge() {
        let (mut writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(&input).unwrap();
        let (old, stale) = task();
        let (active, wake) = task();
        assert!(watch.next(&mut Context::from_waker(&old)).is_pending());
        assert!(watch.next(&mut Context::from_waker(&active)).is_pending());
        for i in 0..256u16 {
            let key = b'a' + (i % 26) as u8;
            writer.write_all(&[key]).unwrap();
            // A new registration must not depend on another poll from
            // outside the task, even after a very fast successive write.
            wake.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(
                event(&mut watch, &active, &wake),
                Some(Event::Key(KeyEvent::new(
                    KeyCode::Char(key.into()),
                    KeyModifiers::NONE
                )))
            );
            assert!(watch.next(&mut Context::from_waker(&active)).is_pending());
        }
        assert!(stale.try_recv().is_err());
        drop(writer);
        assert_eq!(event(&mut watch, &active, &wake), None);
    }

    #[test]
    fn lone_escape_wakes_an_idle_task_and_leaves_the_next_key_intact() {
        let (mut writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(&input).unwrap();
        let (active, wake) = task();
        for _ in 0..8 {
            writer.write_all(b"\x1b").unwrap();
            let key = event(&mut watch, &active, &wake);
            assert_eq!(
                key,
                Some(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)))
            );
            writer.write_all(b"\x1b[24~").unwrap();
            let key = event(&mut watch, &active, &wake);
            assert_eq!(
                key,
                Some(Event::Key(KeyEvent::new(
                    KeyCode::F(12),
                    KeyModifiers::NONE
                )))
            );
        }
    }

    #[test]
    fn dropping_idle_watch_releases_the_task_without_waking_it() {
        let (_writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(&input).unwrap();
        let (active, wake) = task();
        assert!(watch.next(&mut Context::from_waker(&active)).is_pending());
        drop(active);
        drop(watch);
        assert_eq!(
            wake.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        );
    }

    #[test]
    fn one_write_can_cross_a_read_boundary_without_a_second_edge() {
        let (mut writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(&input).unwrap();
        let (active, wake) = task();
        assert!(watch.next(&mut Context::from_waker(&active)).is_pending());
        let body = "payload".repeat(900);
        writer.set_nonblocking(true).unwrap();
        // Keep the writer open. EOF must not be needed to finish the paste.
        writer
            .write_all(format!("\x1b[200~{body}\x1b[201~a").as_bytes())
            .unwrap();
        // Consume the initial edge before the first read.
        wake.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(event(&mut watch, &active, &wake), Some(Event::Paste(body)));
        assert_eq!(
            event(&mut watch, &active, &wake),
            Some(Event::Key(KeyEvent::new(
                KeyCode::Char('a'),
                KeyModifiers::NONE,
            )))
        );
    }

    #[test]
    fn final_paste_and_keys_survive_hangup_across_read_boundaries() {
        let (mut writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(&input).unwrap();
        let (active, wake) = task();
        let body = "payload".repeat(1024);
        writer.write_all(b"\x1b[200~").unwrap();
        writer.write_all(body.as_bytes()).unwrap();
        writer.write_all(b"\x1b[201~a\x1b[24~\x1b").unwrap();
        drop(writer);
        assert_eq!(event(&mut watch, &active, &wake), Some(Event::Paste(body)));
        for code in [KeyCode::Char('a'), KeyCode::F(12), KeyCode::Esc] {
            assert_eq!(
                event(&mut watch, &active, &wake),
                Some(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
            );
        }
        assert_eq!(event(&mut watch, &active, &wake), None);
        assert_eq!(event(&mut watch, &active, &wake), None);
    }
}
