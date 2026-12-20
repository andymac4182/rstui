//! Watch the same Unix TTY as crossterm, without reading from it.
//!
//! Only the UI thread decodes events. It can drain buffered reports without
//! a round trip to the worker. When the parser runs dry, the worker waits
//! for the descriptor or a resize. Only an ambiguous Escape
//! adds a timeout. There is no periodic wakeup.
//! We also use the resize socket to interrupt poll when the source drops.
use std::io::{self, IsTerminal, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use crate::unix_input::Timer;
use crate::unix_input::{self, Reader, Signal};
use crossterm::event::{self, Event};

#[derive(Debug)]
enum State {
    Starting,
    Idle,
    Waiting(Waker, Option<Instant>),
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
    signal: Option<Signal>,
    worker: Option<JoinHandle<()>>,
    waiting: bool,
    draining: bool,
    ended: bool,
    direct: Option<Reader>,
}

impl Watch {
    pub(super) fn start() -> io::Result<Self> {
        let stdin = io::stdin();
        if !stdin.is_terminal() {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let direct = unix_input::enabled();
        if !direct {
            // Install crossterm's handler before our resize notification.
            // No reads from stdin compete with its parser in this mode.
            event::poll(Duration::ZERO)?;
        }
        Self::on_fd(stdin, direct)
    }

    fn on_fd(stdin: impl AsFd + Send + 'static, native: bool) -> io::Result<Self> {
        let (signal, interrupt, wake) = Signal::listen()?;
        let direct = native
            .then(|| Reader::new(&stdin, &wake, false))
            .transpose()?;
        let request = Arc::new(Request {
            state: Mutex::new(State::Starting),
            changed: Condvar::new(),
        });
        let mut watch = Self {
            request: request.clone(),
            interrupt,
            signal: Some(signal),
            worker: None,
            waiting: false,
            draining: false,
            ended: false,
            direct,
        };
        watch.worker = Some(
            thread::Builder::new()
                .name("rstui-tty".into())
                .spawn(move || request.run(&stdin, &wake, native))?,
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
        self.poll_with(cx, |reader| {
            if let Some(reader) = reader {
                return reader.probe();
            }
            match event::poll(Duration::ZERO) {
                Ok(true) => Some(event::read()),
                Ok(false) => None,
                Err(e) => Some(Err(e)),
            }
        })
    }

    // Hangup and readable data can arrive together. Give the foreground
    // reader the last word on EOF. Once exhausted, never probe it again.
    fn drain_closed(&mut self) -> Poll<Option<io::Result<Event>>> {
        let next = self
            .direct
            .as_mut()
            .and_then(|reader| reader.probe().or_else(|| reader.finish().map(Ok)));
        if !matches!(next, Some(Ok(_))) {
            self.direct = None;
        }
        Poll::Ready(next)
    }

    fn poll_with(
        &mut self,
        cx: &mut Context<'_>,
        mut probe: impl FnMut(&mut Option<Reader>) -> Option<io::Result<Event>>,
    ) -> Poll<Option<io::Result<Event>>> {
        if self.ended {
            return self.drain_closed();
        }
        // A tick or a result can wake the UI before the descriptor worker
        // gets a turn. A successful probe keeps the worker armed. Drain all
        // events from that read, even if the descriptor has since closed.
        if self.draining {
            if let Some(result) = probe(&mut self.direct) {
                return Poll::Ready(Some(result));
            }
        }
        if self.waiting {
            let mut state = self.request.state.lock().unwrap();
            if let State::Waiting(task, deadline) = &mut *state {
                let armed = deadline.is_some();
                // The same wait can outlive several cancelled select arms.
                // Register before checking so a concurrent wake is never lost.
                task.clone_from(cx.waker());
                drop(state);
                if !std::mem::take(&mut self.draining) {
                    if let Some(result) = probe(&mut self.direct) {
                        self.draining = result.is_ok();
                        return Poll::Ready(Some(result));
                    }
                }
                if !armed && self.direct.as_ref().and_then(Reader::deadline).is_some() {
                    // The UI consumed a split ESC during an outstanding
                    // indefinite wait. Interrupt it so the next wait
                    // includes the fragment deadline. A full pipe has
                    // already signaled the worker.
                    loop {
                        match self.interrupt.write(&[0]) {
                            Ok(_) => break,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                            Err(e) => return Poll::Ready(Some(Err(e))),
                        }
                    }
                }
                return Poll::Pending;
            }
            let State::Ready(result) = std::mem::replace(&mut *state, State::Idle) else {
                return Poll::Ready(None);
            };
            drop(state);
            self.waiting = false;
            self.draining = false;
            match result {
                Err(error) => return Poll::Ready(Some(Err(error))),
                Ok(false) => {
                    self.ended = true;
                    return self.drain_closed();
                }
                Ok(true) => {}
            }
        }
        if let Some(result) = probe(&mut self.direct) {
            return Poll::Ready(Some(result));
        }
        // Both the tty and the socket are level-triggered. A report that
        // raced the empty poll remains readable when the worker wakes.
        self.arm(cx.waker());
        Poll::Pending
    }

    fn arm(&mut self, waker: &Waker) {
        self.waiting = true;
        *self.request.state.lock().unwrap() = State::Waiting(
            waker.clone(),
            self.direct.as_ref().and_then(Reader::deadline),
        );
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
        drop(self.signal.take());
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
    fn run(&self, stdin: &impl AsFd, wake: &UnixStream, native: bool) {
        #[cfg(target_os = "macos")]
        let mut timer = Timer::new(stdin, wake).ok();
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
            let State::Waiting(_, until) = *guard else {
                return;
            };
            drop(guard);
            #[cfg(target_os = "macos")]
            let until = until.map(|end| {
                if timer.as_mut().is_some_and(|clock| clock.wait_until(end)) {
                    Instant::now()
                } else {
                    end
                }
            });
            let result = wait(stdin, wake, until, native);
            let mut state = self.state.lock().unwrap();
            let State::Waiting(task, _) = std::mem::replace(&mut *state, State::Ready(result))
            else {
                return;
            };
            drop(state);
            task.wake();
            guard = self.state.lock().unwrap();
        }
    }
}

fn wait(
    input: &impl AsFd,
    mut wake: &UnixStream,
    until: Option<Instant>,
    native: bool,
) -> io::Result<bool> {
    let state = unix_input::ready(input, wake, until, false)?;
    if state.closed {
        return Ok(false);
    }
    if !native && state.signal {
        // Only the compatibility reader has a separate crossterm resize
        // subscription. Otherwise leave the socket for the UI to drain.
        loop {
            match wake.read(&mut [0; 128]) {
                Ok(n) => return Ok(n != 0),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(true)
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
        let mut watch = Watch::on_fd(input.try_clone().unwrap(), false).unwrap();
        let (old, a) = channel();
        let (next, b) = channel();
        watch.arm(&Waker::from(Arc::new(Notify(old))));
        let new_task = Waker::from(Arc::new(Notify(next)));
        let mut cx = Context::from_waker(&new_task);
        for _ in 0..64 {
            assert!(watch.poll_with(&mut cx, |_| None).is_pending());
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
        let mut watch = Watch::on_fd(input, false).unwrap();
        let (tx, rx) = channel();
        let task = Waker::from(Arc::new(Notify(tx)));
        let mut cx = Context::from_waker(&task);
        // The fd stays idle. Simulate a reader finding buffered input
        // on the next select after another branch won.
        assert!(watch.poll_with(&mut cx, |_| None).is_pending());
        for event in [Event::FocusGained, Event::Resize(400, 120)] {
            let value = watch.poll_with(&mut cx, |_| Some(Ok(event.clone())));
            assert!(matches!(value, Poll::Ready(Some(Ok(e))) if e == event));
        }
        let mut calls = 0;
        assert!(
            watch
                .poll_with(&mut cx, |_| {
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
                .poll_with(&mut cx, |_| Some(Ok(Event::FocusGained)))
                .is_ready()
        );
        drop(writer);
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            watch.poll_with(&mut cx, |_| Some(Ok(Event::FocusLost))),
            Poll::Ready(Some(Ok(Event::FocusLost)))
        ));
        assert!(matches!(
            watch.poll_with(&mut cx, |_| None),
            Poll::Ready(None)
        ));
    }

    #[test]
    fn a_speculative_escape_interrupts_an_idle_wait_and_wakes_the_current_task() {
        let (_writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(input, true).unwrap();
        let (first, a) = channel();
        let (next, b) = channel();
        let first = Waker::from(Arc::new(Notify(first)));
        let next = Waker::from(Arc::new(Notify(next)));
        watch.arm(&first);
        let mut cx = Context::from_waker(&next);
        assert!(
            watch
                .poll_with(&mut cx, |reader| {
                    reader.as_mut().unwrap().start_escape();
                    None
                })
                .is_pending()
        );
        b.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(a.try_recv().is_err());
        // Either the timeout has already passed or the next wait must
        // include the deadline after draining the interrupt.
        if watch.next(&mut cx).is_pending() {
            b.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(
                watch.next(&mut cx),
                Poll::Ready(Some(Ok(Event::Key(_))))
            ));
        }
    }

    #[test]
    fn a_closed_terminal_drains_the_partial_escape_before_eof() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(input, true).unwrap();
        let (sender, wake) = channel();
        let task = Waker::from(Arc::new(Notify(sender)));
        let mut cx = Context::from_waker(&task);
        watch.direct.as_mut().unwrap().start_escape();
        watch.arm(&task);
        drop(writer);
        wake.recv_timeout(Duration::from_secs(5)).unwrap();
        let expected = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(matches!(watch.next(&mut cx),Poll::Ready(Some(Ok(e))) if e==expected));
        assert!(matches!(watch.next(&mut cx), Poll::Ready(None)));
    }

    #[test]
    fn closing_during_a_read_keeps_kernel_buffered_reports_before_eof() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (mut writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(input, true).unwrap();
        let (sender, wake) = channel();
        let task = Waker::from(Arc::new(Notify(sender)));
        let mut cx = Context::from_waker(&task);

        // The peer can exit after sending the final keystrokes but
        // before the wait worker gets scheduled. IN and HUP can coexist.
        // Cross the 4 KiB read boundary without filling a macOS socket.
        writer
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let text = "hello".repeat(1000);
        writer.write_all(b"\x1b[200~").unwrap();
        writer.write_all(text.as_bytes()).unwrap();
        writer.write_all(b"\x1b[201~a\x1b[24~\x1b").unwrap();
        drop(writer);
        watch.arm(&task);
        wake.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(watch.next(&mut cx),Poll::Ready(Some(Ok(Event::Paste(s)))) if s==text));
        for code in [KeyCode::Char('a'), KeyCode::F(12), KeyCode::Esc] {
            let expected = Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
            assert!(
                matches!(watch.next(&mut cx),Poll::Ready(Some(Ok(e))) if e==expected),
                "{expected:?}"
            );
        }
        assert!(matches!(watch.next(&mut cx), Poll::Ready(None)));
        assert!(matches!(watch.next(&mut cx), Poll::Ready(None)));
    }

    #[test]
    fn closed_terminal_ends_the_pending_wait() {
        let (writer, input) = UnixStream::pair().unwrap();
        let mut watch = Watch::on_fd(input, false).unwrap();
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
