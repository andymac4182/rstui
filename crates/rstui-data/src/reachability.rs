//! Per-service availability inferred from real request outcomes.
//!
//! Keep one monitor per independent service. Pass its [`Reachability::online`]
//! result to [`crate::QueryObserver::set_online`] or
//! [`crate::QueryGraph::set_online`]. After a failure, schedule a timer
//! for [`Reachability::deadline`]. Use a cheap idempotent request for
//! the recovery attempt. The monitor never sends traffic on its own.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

/// Connectivity to a particular resource provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Start requests as usual.
    Online,
    /// Wait until the next attempt is due.
    Offline,
    /// One recovery attempt is in progress.
    Checking,
}

/// Transport evidence for a single attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contact {
    /// Received a response, including an HTTP error status.
    Reached,
    /// Could not establish contact or timed out.
    Unreachable,
    /// Cancelled operation or local error with no transport evidence.
    Unknown,
}

/// A single-use identity. Returning a ticket from an earlier connectivity
/// epoch or a different service cannot change the current state.
#[must_use = "report the request's transport outcome to its Reachability monitor"]
#[derive(Debug)]
pub struct ContactTicket {
    service: u64,
    sequence: u64,
}
impl ContactTicket {
    fn complete(self, monitor: &Reachability) -> Option<u64> {
        (self.service == monitor.service && self.sequence > monitor.accepted)
            .then_some(self.sequence)
    }
}
static NEXT_SERVICE: AtomicU64 = AtomicU64::new(1);

/// Passive availability detection, bounded exponential backoff and a
/// single recovery attempt. Call [`Self::start`] before a request and
/// [`Self::finish`] with its result in the reducer. A lost probe cannot
/// block the service indefinitely. A direct online/offline event can
/// override the state with [`Self::set_online`].
#[derive(Debug)]
pub struct Reachability {
    service: u64,
    next: u64,
    accepted: u64,
    state: ConnectionState,
    failures: u32,
    threshold: u32,
    initial: Duration,
    maximum: Duration,
    delay: Duration,
    timeout: Duration,
    deadline: Option<Instant>,
}

impl Default for Reachability {
    fn default() -> Self {
        Self::new(2, Duration::from_secs(1), Duration::from_secs(60))
    }
}
impl Reachability {
    /// Begin online. Wait for `threshold` consecutive failures (at least
    /// one), then double the delay between attempts up to `maximum`.
    #[must_use]
    pub fn new(threshold: u32, initial: Duration, maximum: Duration) -> Self {
        let initial = initial.min(maximum);
        Self {
            service: NEXT_SERVICE.fetch_add(1, Ordering::Relaxed),
            next: 0,
            accepted: 0,
            state: ConnectionState::Online,
            failures: 0,
            threshold: threshold.max(1),
            initial,
            maximum,
            delay: initial,
            timeout: Duration::from_secs(30),
            deadline: None,
        }
    }
    /// Set the recovery attempt deadline, normally a little longer than
    /// the transport timeout. Zero uses a one-millisecond minimum.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout.max(Duration::from_millis(1));
        self
    }
    /// Current service state.
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        self.state
    }
    /// Whether normal queries may start.
    #[must_use]
    pub fn online(&self) -> bool {
        self.state == ConnectionState::Online
    }
    /// Consecutive reported connection failures.
    #[must_use]
    pub fn failures(&self) -> u32 {
        self.failures
    }
    /// Next timer for a check or an abandoned probe. Out-of-range
    /// deadlines require a manual [`Self::set_online`] notification.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Apply an external connectivity notification and retire old tickets.
    pub fn set_online(&mut self, online: bool, now: Instant) {
        self.accepted = self.next;
        self.delay = self.initial;
        self.failures = 0;
        if online {
            self.state = ConnectionState::Online;
            self.deadline = None;
        } else {
            self.pause(now);
        }
    }

    /// Obtain permission for a normal request or one due recovery check.
    /// A second caller during a probe must wait for it or for its timeout.
    pub fn start(&mut self, now: Instant) -> Option<ContactTicket> {
        if !self.online() {
            if now < self.deadline? {
                return None;
            }
            if self.state == ConnectionState::Checking {
                self.failures = self.failures.saturating_add(1);
                self.accepted = self.next;
                self.pause(now);
                return None;
            }
            self.state = ConnectionState::Checking;
            self.deadline = now.checked_add(self.timeout);
        }
        self.next = self.next.checked_add(1)?;
        Some(ContactTicket {
            service: self.service,
            sequence: self.next,
        })
    }

    fn pause(&mut self, now: Instant) {
        self.state = ConnectionState::Offline;
        self.deadline = now.checked_add(self.delay);
        self.delay = self.delay.saturating_mul(2).min(self.maximum);
    }

    /// Report a result. Older completions cannot undo a newer decision.
    /// Returns false for an obsolete or foreign ticket.
    pub fn finish(&mut self, ticket: ContactTicket, result: Contact, now: Instant) -> bool {
        let Some(sequence) = ticket.complete(self) else {
            return false;
        };
        if result == Contact::Unknown && self.online() {
            return true;
        }
        self.accepted = sequence;
        match result {
            Contact::Reached => {
                self.failures = 0;
                self.state = ConnectionState::Online;
                self.deadline = None;
                self.delay = self.initial;
            }
            Contact::Unreachable => {
                self.failures = self.failures.saturating_add(1);
                if !self.online() || self.failures >= self.threshold {
                    self.pause(now)
                }
            }
            Contact::Unknown => self.pause(now),
        }
        true
    }

    /// Infer reachability from an HTTP result. An HTTP 503 is a reachable
    /// server reporting an application or service error. Use
    /// [`crate::DataError::transient_http`] for the separate retry decision.
    #[cfg(feature = "http")]
    pub fn finish_http<T>(
        &mut self,
        ticket: ContactTicket,
        response: &Result<T, crate::DataError>,
        now: Instant,
    ) -> bool {
        use crate::DataError;
        let contact = match response {
            Ok(_) | Err(DataError::Status(_)) => Contact::Reached,
            Err(DataError::Http(e)) if e.is_connect() || e.is_timeout() => Contact::Unreachable,
            _ => Contact::Unknown,
        };
        self.finish(ticket, contact, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn newest_response_wins_and_probe_locks_expire() {
        let t = Instant::now();
        let mut m = Reachability::new(2, SECOND, SECOND * 3).with_timeout(SECOND * 2);
        let mut other = Reachability::default();
        let first = m.start(t).unwrap();
        let second = m.start(t).unwrap();
        let foreign = other.start(t).unwrap();
        assert!(!m.finish(foreign, Contact::Unreachable, t));
        assert!(m.finish(second, Contact::Reached, t));
        assert!(!m.finish(first, Contact::Unreachable, t));
        for n in 1..=2 {
            let job = m.start(t).unwrap();
            assert!(m.finish(job, Contact::Unreachable, t));
            assert_eq!(m.failures(), n);
            assert_eq!(m.online(), n == 1);
        }
        assert_eq!(m.deadline(), Some(t + SECOND));
        assert!(m.start(t).is_none());
        let probe = m.start(t + SECOND).unwrap();
        assert_eq!(m.state(), ConnectionState::Checking);
        assert!(m.start(t + SECOND * 2).is_none());
        assert!(m.start(t + SECOND * 3).is_none());
        assert_eq!(m.deadline(), Some(t + SECOND * 5));
        assert!(!m.finish(probe, Contact::Reached, t + SECOND * 4));
        let next = m.start(t + SECOND * 5).unwrap();
        m.finish(next, Contact::Unreachable, t + SECOND * 5);
        assert_eq!(m.deadline(), Some(t + SECOND * 8));
        let next = m.start(t + SECOND * 8).unwrap();
        assert!(m.finish(next, Contact::Reached, t + SECOND * 8));
        assert!(m.online());
        assert_eq!(m.failures(), 0);
        assert_eq!(m.deadline(), None);
    }

    #[test]
    fn manual_state_changes_retire_existing_requests() {
        let mut m = Reachability::default();
        let t = Instant::now();
        let before = m.start(t).unwrap();
        m.set_online(false, t);
        assert!(!m.finish(before, Contact::Reached, t));
        assert!(!m.online());
        let probe = m.start(t + SECOND).unwrap();
        m.finish(probe, Contact::Unknown, t + SECOND);
        assert_eq!(m.state(), ConnectionState::Offline);
        m.set_online(true, t + SECOND);
        assert!(m.online());
    }
}
