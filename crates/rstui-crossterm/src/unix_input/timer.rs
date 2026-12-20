use std::{
    io,
    os::{fd::AsFd, unix::net::UnixStream},
    time::{Duration, Instant},
};

// Darwin poll(2) rounds nonzero timeouts up to whole milliseconds.
// Use a separate kqueue for the sub-millisecond lookahead only. Leave
// EOF, resize and ordinary indefinite waits with the level-triggered
// reader. Both descriptors stay open for the lifetime of their poller.
pub(crate) struct Timer {
    poller: mio::Poll,
    events: mio::Events,
    _inputs: [std::os::fd::OwnedFd; 2],
}

impl Timer {
    pub(crate) fn new(input: &impl AsFd, wake: &UnixStream) -> io::Result<Self> {
        use std::os::fd::AsRawFd;
        let poller = mio::Poll::new()?;
        let inputs = [
            input.as_fd().try_clone_to_owned()?,
            wake.as_fd().try_clone_to_owned()?,
        ];
        for (i, fd) in inputs.iter().enumerate() {
            poller.registry().register(
                &mut mio::unix::SourceFd(&fd.as_raw_fd()),
                mio::Token(i),
                mio::Interest::READABLE,
            )?;
        }
        Ok(Self {
            poller,
            events: mio::Events::with_capacity(2),
            _inputs: inputs,
        })
    }

    pub(crate) fn wait_until(&mut self, end: Instant) -> bool {
        // A long relative wait has more wakeup slack. Recompute the
        // remaining time at most once. Both waits are interruptible.
        let left = end.saturating_duration_since(Instant::now());
        const MARGIN: Duration = Duration::from_micros(175);
        if left > 2 * MARGIN {
            if self
                .poller
                .poll(&mut self.events, Some(left - MARGIN))
                .is_err()
            {
                return false;
            }
            if !self.events.is_empty() || Instant::now() >= end {
                return true;
            }
        }
        self.poller
            .poll(
                &mut self.events,
                Some(end.saturating_duration_since(Instant::now())),
            )
            .is_ok()
    }
}
