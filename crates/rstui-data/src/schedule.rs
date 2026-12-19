//! Deterministic input smoothing and backpressure. Pass a clock reading from
//! `update` and use a single application tick to drain ready work. These
//! primitives spawn no background threads or per-keystroke timers.

use std::{
    collections::{VecDeque, vec_deque},
    num::NonZeroUsize,
    time::{Duration, Instant},
};

/// Keep only the latest value until input has been quiet for the interval.
#[derive(Debug)]
pub struct Debounce<T> {
    interval: Duration,
    last: Option<(Instant, T)>,
}
impl<T> Debounce<T> {
    /// Start empty. A zero interval makes the next poll immediately ready.
    #[must_use]
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
        }
    }
    /// Replace a pending value and restart the quiet period.
    pub fn push(&mut self, value: T, now: Instant) {
        self.last = Some((now, value))
    }
    /// Time remaining, if there is a pending value.
    #[must_use]
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.last.as_ref().map(|(start, _)| {
            self.interval
                .saturating_sub(now.saturating_duration_since(*start))
        })
    }
    /// Take the newest value once the interval has elapsed.
    pub fn poll(&mut self, now: Instant) -> Option<T> {
        if self.remaining(now)?.is_zero() {
            self.take()
        } else {
            None
        }
    }
    /// Flush immediately or discard the pending value.
    pub fn take(&mut self) -> Option<T> {
        self.last.take().map(|(_, t)| t)
    }
}

/// Sliding-window limiter. Set the count to one to throttle key repeats.
#[derive(Debug)]
pub struct RateLimit {
    count: usize,
    window: Duration,
    issued: VecDeque<Instant>,
}
impl RateLimit {
    /// Permit at most `count` operations in each trailing window.
    #[must_use]
    pub fn new(count: NonZeroUsize, window: Duration) -> Self {
        Self {
            count: count.get(),
            window,
            issued: VecDeque::with_capacity(count.get()),
        }
    }
    /// Time before a new start would be accepted, without consuming a slot.
    #[must_use]
    pub fn remaining(&self, now: Instant) -> Duration {
        if self.issued.len() < self.count {
            Duration::ZERO
        } else {
            self.window
                .saturating_sub(now.saturating_duration_since(self.issued[0]))
        }
    }
    /// Consume a slot or return the delay until another becomes available.
    pub fn acquire(&mut self, now: Instant) -> Result<(), Duration> {
        while self
            .issued
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= self.window)
        {
            self.issued.pop_front();
        }
        if self.issued.len() >= self.count {
            return Err(self
                .window
                .saturating_sub(now.saturating_duration_since(self.issued[0])));
        }
        self.issued.push_back(now);
        Ok(())
    }
    /// Clear all reservations.
    pub fn reset(&mut self) {
        self.issued.clear()
    }
}

/// Bounded FIFO. Flush when the batch fills or the oldest item expires.
/// The queue reuses its storage across drains.
#[derive(Debug)]
pub struct Batcher<T> {
    capacity: usize,
    interval: Duration,
    queue: VecDeque<T>,
    since: Option<Instant>,
}
impl<T> Batcher<T> {
    /// Allocate room for one batch.
    #[must_use]
    pub fn new(capacity: NonZeroUsize, interval: Duration) -> Self {
        Self {
            capacity: capacity.get(),
            interval,
            queue: VecDeque::with_capacity(capacity.get()),
            since: None,
        }
    }
    /// Queue without dropping data. Returns the unaccepted item if full.
    pub fn push(&mut self, value: T, now: Instant) -> Result<(), T> {
        if self.queue.len() == self.capacity {
            return Err(value);
        }
        self.since.get_or_insert(now);
        self.queue.push_back(value);
        Ok(())
    }
    /// Time until a partial batch should flush. A full batch is ready
    /// immediately. An empty batch has no deadline.
    #[must_use]
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        let start = self.since?;
        if self.len() == self.capacity {
            Some(Duration::ZERO)
        } else {
            Some(
                self.interval
                    .saturating_sub(now.saturating_duration_since(start)),
            )
        }
    }
    /// Whether to process the batch on this tick.
    #[must_use]
    pub fn ready(&self, now: Instant) -> bool {
        self.remaining(now).is_some_and(|d| d.is_zero())
    }
    /// Items queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }
    /// Whether the queue is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
    /// Drain all items in arrival order, including when shutting down.
    pub fn drain(&mut self) -> vec_deque::Drain<'_, T> {
        self.since = None;
        self.queue.drain(..)
    }
}
