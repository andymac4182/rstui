//! Watch the same Unix TTY as crossterm, without reading from it.
//!
//! Only the UI thread decodes events. It can drain buffered reports without
//! a round trip to the worker. When the parser runs dry, the worker waits
//! indefinitely for the descriptor or a resize. There is no periodic wakeup.
//! We also use the resize socket to interrupt poll when the source drops.
use std::io::{self, IsTerminal, Read};
use std::net::Shutdown;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossterm::event::{self, Event};
use rustix::event::{PollFd, PollFlags, poll};
use signal_hook::{SigId, consts::SIGWINCH, low_level};

#[derive(Debug)]
enum State {
    Starting,
    Idle,
    Waiting(Waker),
    Ready(io::Result<bool>),
    Closed,
}

#[derive(Debug)]
struct Request {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug)]
pub(super) struct Watch {
    request: Arc<Request>,
    interrupt: UnixStream,
    signal: SigId,
    worker: Option<JoinHandle<()>>,
    waiting: bool,
    draining: bool,
}

impl Watch {
    pub(super) fn start() -> io::Result<Self> {
        let stdin = io::stdin();
        if !stdin.is_terminal() {
            return Err(io::ErrorKind::Unsupported.into());
        }
        // Install crossterm's resize handler before our notification. Poll
        // leaves any pending key in its parser until the UI calls read.
        event::poll(Duration::ZERO)?;
        Self::on_fd(stdin)
    }

    fn on_fd(stdin: impl AsFd + Send + 'static) -> io::Result<Self> {
        let (interrupt, wake) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        let signal = low_level::pipe::register(SIGWINCH, interrupt.try_clone()?)?;
        let request = Arc::new(Request {
            state: Mutex::new(State::Starting),
            changed: Condvar::new(),
        });
        let mut watch = Self {
            request: request.clone(),
            interrupt,
            signal,
            worker: None,
            waiting: false,
            draining: false,
        };
        watch.worker = Some(
            thread::Builder::new()
                .name("rstui-tty".into())
                .spawn(move || request.run(&stdin, &wake))?,
        );
        // The worker and its condition variable are initialized before a
        // frame is observed, including when input is already available.
        let guard = watch.request.state.lock().unwrap();
        drop(
            watch
                .request
                .changed
                .wait_while(guard, |s| matches!(s, State::Starting))
                .unwrap(),
        );
        Ok(watch)
    }

    pub(super) fn next(&mut self, cx: &mut Context<'_>) -> Poll<Option<io::Result<Event>>> {
        self.poll_with(cx, || match event::poll(Duration::ZERO) {
            Ok(true) => Some(event::read()),
            Ok(false) => None,
            Err(error) => Some(Err(error)),
        })
    }

    fn poll_with(
        &mut self,
        cx: &mut Context<'_>,
        mut probe: impl FnMut() -> Option<io::Result<Event>>,
    ) -> Poll<Option<io::Result<Event>>> {
        // A tick or a result can wake the UI before the descriptor worker
        // gets a turn. A successful probe keeps the worker armed. Drain all
        // events from that read, even if the descriptor has since closed.
        if self.draining {
            if let Some(result) = probe() {
                return Poll::Ready(Some(result));
            }
        }
        if self.waiting {
            let mut state = self.request.state.lock().unwrap();
            if let State::Waiting(task) = &mut *state {
                // The same wait can outlive several cancelled select arms.
                // Register before checking so a concurrent wake is never lost.
                task.clone_from(cx.waker());
                drop(state);
                if !std::mem::take(&mut self.draining) {
                    if let Some(result) = probe() {
                        self.draining = result.is_ok();
                        return Poll::Ready(Some(result));
                    }
                }
                return Poll::Pending;
            }
            let State::Ready(result) = std::mem::replace(&mut *state, State::Idle) else {
                return Poll::Ready(None);
            };
            self.waiting = false;
            self.draining = false;
            match result {
                Err(error) => return Poll::Ready(Some(Err(error))),
                Ok(false) => return Poll::Ready(None),
                Ok(true) => {}
            }
        }
        if let Some(result) = probe() {
            return Poll::Ready(Some(result));
        }
        // Both the tty and the socket are level-triggered. A report that
        // raced the empty poll remains readable when the worker wakes.
        self.arm(cx.waker());
        Poll::Pending
    }

    fn arm(&mut self, waker: &Waker) {
        self.waiting = true;
        *self.request.state.lock().unwrap() = State::Waiting(waker.clone());
        self.request.changed.notify_one();
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        *self
            .request
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = State::Closed;
        self.request.changed.notify_one();
        low_level::unregister(self.signal);
        let _ = self.interrupt.shutdown(Shutdown::Write);
        if let Some(worker) = self.worker.take() {
            // A custom task waker can drop its last handle inline.
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

impl Request {
    fn run(&self, stdin: &impl AsFd, wake: &UnixStream) {
        let mut guard = self.state.lock().unwrap();
        if matches!(*guard, State::Starting) {
            *guard = State::Idle;
            self.changed.notify_one();
        }
        loop {
            guard = self
                .changed
                .wait_while(guard, |s| matches!(s, State::Idle | State::Ready(_)))
                .unwrap();
            if matches!(*guard, State::Closed) {
                return;
            }
            drop(guard);
            let result = wait(stdin, wake);
            let mut state = self.state.lock().unwrap();
            let State::Waiting(task) = std::mem::replace(&mut *state, State::Ready(result)) else {
                return;
            };
            drop(state);
            task.wake();
            guard = self.state.lock().unwrap();
        }
    }
}

fn wait(input: &impl AsFd, mut wake: &UnixStream) -> io::Result<bool> {
    loop {
        let mut fds = [
            PollFd::new(input, PollFlags::IN),
            PollFd::new(wake, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        if fds.iter().any(|fd| fd.revents().contains(PollFlags::HUP)) {
            return Ok(false);
        }
        if fds
            .iter()
            .any(|fd| fd.revents().intersects(PollFlags::ERR | PollFlags::NVAL))
        {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if fds[1].revents().contains(PollFlags::IN) {
            match wake.read(&mut [0; 128]) {
                Ok(n) => return Ok(n > 0),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            }
        }
        if fds[0].revents().contains(PollFlags::IN) {
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::mpsc::{Sender, channel};
    use std::task::Wake;

    struct Notify(Sender<()>);
    impl Wake for Notify {
        fn wake(self: Arc<Self>) {
            self.0.send(()).unwrap();
        }
    }

    #[test]
    fn pending_input_survives_a_cancelled_read_and_only_wakes_the_new_task() {
        let (mut writer, mut input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(input.try_clone().unwrap()).unwrap();
        let (old, a) = channel();
        let (next, b) = channel();
        watch.arm(&Waker::from(Arc::new(Notify(old))));
        let new_task = Waker::from(Arc::new(Notify(next)));
        let mut cx = Context::from_waker(&new_task);
        for _ in 0..64 {
            assert!(watch.poll_with(&mut cx, || None).is_pending());
        }
        writer.write_all(b"x").unwrap();
        b.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(a.try_recv().is_err());
        // The worker only reports readiness. The foreground parser
        // still owns every byte, including the one that woke it.
        let mut byte = [0];
        input.read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"x");
        assert!(matches!(
            *watch.request.state.lock().unwrap(),
            State::Ready(Ok(true))
        ));
        watch.arm(&new_task);
        watch.interrupt.write_all(b"r").unwrap();
        b.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            *watch.request.state.lock().unwrap(),
            State::Ready(Ok(true))
        ));
        // Stop during an outstanding wait on a terminal with no more input.
        watch.arm(Waker::noop());
        drop(watch);
    }

    #[test]
    fn a_background_wake_picks_up_a_burst_without_waiting_for_the_worker() {
        let (writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(input).unwrap();
        let (tx, rx) = channel();
        let task = Waker::from(Arc::new(Notify(tx)));
        let mut cx = Context::from_waker(&task);
        // The fd stays idle. Simulate a reader finding buffered input
        // on the next select after another branch won.
        assert!(watch.poll_with(&mut cx, || None).is_pending());
        for event in [Event::FocusGained, Event::Resize(400, 120)] {
            let value = watch.poll_with(&mut cx, || Some(Ok(event.clone())));
            assert!(matches!(value, Poll::Ready(Some(Ok(e))) if e == event));
        }
        let mut calls = 0;
        assert!(
            watch
                .poll_with(&mut cx, || {
                    calls += 1;
                    None
                })
                .is_pending()
        );
        assert_eq!(calls, 1);
        assert!(rx.try_recv().is_err());
        // A successful foreground read must not swallow EOF or abandon
        // the other reports that the parser already took from the tty.
        assert!(
            watch
                .poll_with(&mut cx, || Some(Ok(Event::FocusGained)))
                .is_ready()
        );
        drop(writer);
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            watch.poll_with(&mut cx, || Some(Ok(Event::FocusLost))),
            Poll::Ready(Some(Ok(Event::FocusLost)))
        ));
        assert!(matches!(
            watch.poll_with(&mut cx, || None),
            Poll::Ready(None)
        ));
    }

    #[test]
    fn closed_terminal_ends_the_pending_wait() {
        let (writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(input).unwrap();
        let (sender, wake) = channel();
        watch.arm(&Waker::from(Arc::new(Notify(sender))));
        drop(writer);
        wake.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            watch.next(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(None)
        ));
    }
}
