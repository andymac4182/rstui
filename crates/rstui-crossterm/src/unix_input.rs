//! Low-latency reader for Unix terminals in raw mode.
mod decode;
mod keys;
mod mouse;

#[cfg(test)]
mod tests;

#[cfg(target_os = "macos")]
mod timer;
#[cfg(target_os = "macos")]
pub(crate) use timer::Timer;

use crossterm::event::Event;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use signal_hook::{SigId, consts::SIGWINCH, low_level};
use std::{
    io::{self, IsTerminal, Read},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    time::{Duration, Instant},
};

// Bound the configured delay so addition to Instant cannot overflow.
// Explicit zero means dispatch a standalone Escape immediately.
fn escape_delay(value: Option<&str>) -> Duration {
    value
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|n| *n <= 1_000_000)
        .map_or(decode::ESC_GRACE, Duration::from_micros)
}

pub(crate) fn enabled() -> bool {
    io::stdin().is_terminal()
        && crossterm::terminal::is_raw_mode_enabled().unwrap_or(false)
        && std::env::var_os("RSTUI_CROSSTERM_INPUT").as_deref() != Some(std::ffi::OsStr::new("1"))
}

/// The writer interrupts an async wait on shutdown. A full nonblocking
/// socket already has a pending notification.
#[derive(Debug)]
pub(crate) struct Signal(SigId);

impl Signal {
    pub(crate) fn listen() -> io::Result<(Self, UnixStream, UnixStream)> {
        let (tx, rx) = UnixStream::pair()?;
        tx.set_nonblocking(true)?;
        rx.set_nonblocking(true)?;
        let id = low_level::pipe::register(SIGWINCH, tx.try_clone()?)?;
        Ok((Self(id), tx, rx))
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        low_level::unregister(self.0);
    }
}

#[derive(Debug)]
pub(crate) struct Blocking {
    _signal: Signal,
    reader: Reader,
}

impl Blocking {
    pub(crate) fn start() -> io::Result<Self> {
        let (signal, _tx, rx) = Signal::listen()?;
        let reader = Reader::new(&io::stdin(), &rx, true)?;
        Ok(Self {
            reader,
            _signal: signal,
        })
    }

    pub(crate) fn read(&mut self, timeout: Option<Duration>) -> io::Result<Option<Event>> {
        self.reader.read(timeout)
    }
}

/// A single foreground reader, even when a background task also waits
/// for descriptor readiness. Do not set O_NONBLOCK on the shared tty.
pub(crate) struct Reader {
    input: OwnedFd,
    wake: UnixStream,
    decoder: Box<decode::Decoder>,
    #[cfg(target_os = "macos")]
    timer: Option<Timer>,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader").finish_non_exhaustive()
    }
}

impl Reader {
    pub(crate) fn new(input: &impl AsFd, wake: &UnixStream, blocking: bool) -> io::Result<Self> {
        #[cfg(not(target_os = "macos"))]
        let _ = blocking;
        Ok(Self {
            input: input.as_fd().try_clone_to_owned()?,
            wake: wake.try_clone()?,
            decoder: {
                let mut decoder = Box::<decode::Decoder>::default();
                decoder.grace = escape_delay(std::env::var("RSTUI_ESC_DELAY_US").ok().as_deref());
                decoder
            },
            #[cfg(target_os = "macos")]
            timer: if blocking {
                Timer::new(input, wake).ok()
            } else {
                None
            },
        })
    }

    #[cfg(all(test, feature = "async"))]
    pub(crate) fn start_escape(&mut self) {
        self.decoder.spare()[0] = 27;
        self.decoder.advance(1);
        assert!(self.decoder.pop().is_none());
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.decoder.deadline()
    }

    pub(crate) fn finish(&mut self) -> Option<Event> {
        self.decoder.pop().or_else(|| self.decoder.escape())
    }

    #[cfg(feature = "async")]
    pub(crate) fn probe(&mut self) -> Option<io::Result<Event>> {
        self.read(Some(Duration::ZERO)).transpose()
    }

    fn read(&mut self, timeout: Option<Duration>) -> io::Result<Option<Event>> {
        self.read_with_progress(timeout, &mut false)
    }

    // Edge-triggered readers may stop probing only after an empty
    // level check. A read can consume bytes without completing a report.
    #[cfg(all(target_os = "macos", feature = "async"))]
    pub(crate) fn probe_edge(&mut self, progress: &mut bool) -> Option<io::Result<Event>> {
        self.read_with_progress(Some(Duration::ZERO), progress)
            .transpose()
    }

    fn read_with_progress(
        &mut self,
        timeout: Option<Duration>,
        progress: &mut bool,
    ) -> io::Result<Option<Event>> {
        if let Some(item) = self.decoder.pop() {
            return Ok(Some(item));
        }
        let probe = timeout == Some(Duration::ZERO);
        let end = timeout
            .filter(|t| !t.is_zero())
            .and_then(|d| Instant::now().checked_add(d));
        loop {
            let until = match (end, self.deadline()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let state = self.wait(until, probe)?;
            if state.signal {
                let mut resize = false;
                // Interrupts use zero. signal-hook writes a nonzero byte
                // for SIGWINCH. Drain a burst before querying the size.
                let mut buf = [0u8; 128];
                loop {
                    match self.wake.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            resize |= buf[..n].iter().any(|b| *b != 0);
                            if n < buf.len() {
                                break;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) => return Err(e),
                    }
                }
                if resize && !state.closed {
                    let size = rustix::termios::tcgetwinsize(&self.input)?;
                    return Ok(Some(Event::Resize(size.ws_col, size.ws_row)));
                }
            }
            if state.input {
                match rustix::io::read(&self.input, self.decoder.spare()) {
                    Ok(0) => return Ok(self.finish()),
                    Err(rustix::io::Errno::IO) if state.closed => return Ok(self.finish()),
                    Ok(n) => {
                        self.decoder.advance(n);
                        if let Some(event) = self.decoder.pop() {
                            return Ok(Some(event));
                        }
                    }
                    Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => continue,
                    Err(e) => return Err(e.into()),
                }
            } else if state.closed {
                return Ok(self.finish());
            }
            if state.closed {
                // The last chunk can contain part of a large paste.
                // There will be no more wakeups after this hangup.
                continue;
            }
            // A timeout or an earlier read can be stale after a context
            // switch. Do one final level check *after* the deadline.
            // In particular, Escape may have ended a full input buffer.
            if self.deadline().is_some_and(|until| Instant::now() >= until) {
                if ready(&self.input, &self.wake, None, true)?.input {
                    continue;
                }
                return Ok(self.decoder.escape());
            }
            if probe || end.is_some_and(|until| Instant::now() >= until) {
                *progress = state.input || state.signal;
                return Ok(None);
            }
        }
    }

    fn wait(&mut self, until: Option<Instant>, probe: bool) -> io::Result<Ready> {
        #[cfg(target_os = "macos")]
        if !probe {
            if let (Some(end), Some(timer)) = (until, &mut self.timer) {
                if end.saturating_duration_since(Instant::now()) < Duration::from_millis(1) {
                    // A previous read can leave a level pending without
                    // another kqueue edge. Check it before sleeping.
                    let initial = ready(&self.input, &self.wake, None, true)?;
                    if initial.input || initial.signal || initial.closed {
                        return Ok(initial);
                    }
                    if timer.wait_until(end) {
                        return ready(&self.input, &self.wake, None, true);
                    }
                }
            }
        }
        ready(&self.input, &self.wake, until, probe)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Ready {
    pub(crate) input: bool,
    pub(crate) signal: bool,
    pub(crate) closed: bool,
}

pub(crate) fn ready(
    input: &impl AsFd,
    wake: &UnixStream,
    until: Option<Instant>,
    probe: bool,
) -> io::Result<Ready> {
    loop {
        let timeout = if probe {
            Some(Timespec::default())
        } else {
            until.map(|end| {
                Timespec::try_from(end.saturating_duration_since(Instant::now())).unwrap()
            })
        };
        let mut fds = [
            PollFd::new(input, PollFlags::IN),
            PollFd::new(wake, PollFlags::IN),
        ];
        match poll(&mut fds, timeout.as_ref()) {
            Ok(0) => return Ok(Ready::default()),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        let closed = fds.iter().any(|fd| fd.revents().contains(PollFlags::HUP));
        if !closed
            && fds
                .iter()
                .any(|fd| fd.revents().intersects(PollFlags::ERR | PollFlags::NVAL))
        {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        return Ok(Ready {
            input: fds[0].revents().contains(PollFlags::IN),
            signal: fds[1].revents().contains(PollFlags::IN),
            closed,
        });
    }
}
