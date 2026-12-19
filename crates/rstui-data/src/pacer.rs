//! Bounded scheduling of replaceable keyed effects.
//!
//! Call [`Pacer::push`] in the reducer, drain ready jobs with [`Pacer::poll`],
//! then schedule a single wake-up for [`Pacer::deadline`]. Supply monotonically
//! increasing clock readings. This scheduler never spawns or sleeps. It owns
//! at most one pending value, one outstanding worker and one timer per key.
//! Use [`crate::Batcher`] for ordered events that must never be coalesced.
//!
//! ```
//! use rstui_data::{Pace, Pacer};
//! use std::{num::NonZeroUsize, time::{Instant, Duration}};
//! let now = Instant::now();
//! let wait = Duration::from_millis(50);
//! let mut jobs = Pacer::new(NonZeroUsize::new(8).unwrap(), Pace::Debounce(wait));
//! jobs.push(1, "ru", now).unwrap();
//! assert_eq!(jobs.push(1, "rust", now).unwrap(), Some("ru"));
//! assert!(jobs.poll(now).is_none());
//! let job = jobs.poll(now + wait).unwrap();
//! assert_eq!(*job.value(), "rust");
//! // Accept the reply only if the query has not been superseded.
//! assert!(jobs.finish(job.ticket()));
//! ```

use crate::{RateLimit, Retry};
use rstui_runtime::{Cmd, RequestId};
use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    num::NonZeroUsize,
    time::{Duration, Instant},
};

/// When the latest value of an independent key becomes eligible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Ready at once. A newer pending value still replaces an older one.
    Immediate,
    /// Wait for a quiet period after the latest submission.
    Debounce(Duration),
    /// Run the leading value immediately and the latest trailing value
    /// after the interval measured from the previous start.
    Throttle(Duration),
}

/// Current load and lifetime counters. Counters saturate at their maximum.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PacerStats {
    /// Values awaiting a start, including replacements behind a running job.
    pub pending: usize,
    /// Outstanding jobs, including cancelled workers awaiting completion.
    pub running: usize,
    /// Keys still within their throttle interval.
    pub cooling: usize,
    /// Inputs that replaced a pending or in-progress value.
    pub coalesced: u64,
    /// Submissions deferred by a per-key throttle.
    pub throttled: u64,
    /// Polls blocked by the shared sliding window.
    pub rate_limited: u64,
    /// New keys rejected at capacity. Their values return to the caller.
    pub rejected: u64,
    /// Successful dispatches, including repeat attempts.
    pub started: u64,
    /// Cancelled keys.
    pub cancelled: u64,
    /// Retries scheduled after transient failures.
    pub retries: u64,
    /// Completions ignored by this scheduler.
    pub stale: u64,
}

/// A single-use worker identity. Carry it back even for a cancelled job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkTicket {
    slot: usize,
    id: RequestId,
}

/// A ready value removed from the queue for execution.
#[derive(Debug)]
#[must_use = "return the ticket to the scheduler when the worker finishes"]
pub struct PacedJob<K, T> {
    key: K,
    value: T,
    attempt: u8,
    ticket: WorkTicket,
}

impl<K, T> PacedJob<K, T> {
    /// Which group this value belongs to.
    pub fn key(&self) -> &K {
        &self.key
    }
    /// Borrow the latest input.
    pub fn value(&self) -> &T {
        &self.value
    }
    /// Initial attempt is zero.
    #[must_use]
    pub fn attempt(&self) -> u8 {
        self.attempt
    }
    /// Identity for [`Pacer::finish`].
    #[must_use]
    pub fn ticket(&self) -> WorkTicket {
        self.ticket
    }
    /// Transfer the input to a worker that will never retry this job.
    pub fn into_parts(self) -> (WorkTicket, K, T) {
        (self.ticket, self.key, self.value)
    }
    /// Run one bounded operation. Return this job alongside its output
    /// so the reducer can choose between retrying and finishing.
    pub fn command<R, M: 'static>(
        self,
        work: impl FnOnce(&K, &T) -> R + Send + 'static,
        reply: impl FnOnce(Self, R) -> M + Send + 'static,
    ) -> Cmd<M>
    where
        K: Send + 'static,
        T: Send + 'static,
    {
        Cmd::perform(move || {
            let result = work(&self.key, &self.value);
            reply(self, result)
        })
    }
}

/// Result of returning an unsuccessful job for retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryState {
    /// The same input has been queued with backoff.
    Scheduled,
    /// The retry budget ran out. Report the error to the caller.
    Exhausted,
    /// The result belongs to a cancelled, replaced or different job.
    Obsolete,
}

// Keep overflowed timestamps after all representable times. They can
// still be cancelled, or explicitly flushed for debounced work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Due {
    At(Instant),
    Never,
}
impl Due {
    fn after(now: Instant, delay: Duration) -> Self {
        now.checked_add(delay).map_or(Self::Never, Self::At)
    }
}

#[derive(Debug)]
struct Waiting<T> {
    value: T,
    first: Instant,
    due: Due,
    sequence: u64,
    attempt: u8,
}

#[derive(Debug)]
struct Entry<K, T> {
    key: K,
    waiting: Option<Waiting<T>>,
    worker: Option<WorkTicket>,
    cancelled: bool,
    cooldown: Option<Due>,
    heap_index: Option<usize>,
}

/// A bounded priority queue for keyed UI work. Each distinct active,
/// waiting or throttled key consumes one slot. A key holds its cooldown
/// after completion to prevent a fresh submission bypassing the throttle.
///
/// Deadlines use an indexed binary heap. Replacing or cancelling a value
/// updates the existing node in logarithmic time, leaving no stale timers.
/// Prefer compact keys since a key is cloned on insertion and dispatch.
#[derive(Debug)]
pub struct Pacer<K, T> {
    pace: Pace,
    capacity: usize,
    limit: usize,
    max_wait: Option<Duration>,
    rate: Option<RateLimit>,
    retry: Retry,
    paused: bool,
    sequence: u64,
    index: HashMap<K, usize>,
    slots: Vec<Option<Entry<K, T>>>,
    free: Vec<usize>,
    heap: Vec<usize>,
    cooling: VecDeque<usize>,
    stats: PacerStats,
}

impl<K: Eq + Hash + Clone, T> Pacer<K, T> {
    /// Reserve slots for at most `capacity` distinct keys.
    #[must_use]
    pub fn new(capacity: NonZeroUsize, pace: Pace) -> Self {
        let capacity = capacity.get();
        Self {
            pace,
            capacity,
            limit: capacity,
            max_wait: None,
            rate: None,
            retry: Retry::default(),
            paused: false,
            sequence: 0,
            // Keep occupancy under half for in-place tombstone reclamation
            // in long-running queues that see many short-lived keys.
            index: HashMap::with_capacity(capacity.saturating_mul(2)),
            slots: Vec::with_capacity(capacity),
            free: Vec::with_capacity(capacity),
            heap: Vec::with_capacity(capacity),
            cooling: VecDeque::with_capacity(if matches!(pace, Pace::Throttle(_)) {
                capacity
            } else {
                0
            }),
            stats: PacerStats::default(),
        }
    }

    /// Limit concurrent jobs independently of the number of keys.
    #[must_use]
    pub fn concurrency(mut self, limit: NonZeroUsize) -> Self {
        self.limit = limit.get().min(self.capacity);
        self
    }

    /// For debounce, make the latest value eligible by this time after
    /// the first queued submission, even when input never becomes quiet.
    #[must_use]
    pub fn max_wait(mut self, delay: Duration) -> Self {
        self.max_wait = Some(delay);
        self
    }

    /// Use one sliding window for starts across all keys, including retries.
    #[must_use]
    pub fn rate_limit(mut self, rate: RateLimit) -> Self {
        self.rate = Some(rate);
        self
    }

    /// Set the schedule used by [`Self::retry`]. Default is no retries.
    #[must_use]
    pub fn with_retry(mut self, retry: Retry) -> Self {
        self.retry = retry;
        self
    }

    /// Stop dispatching while continuing to coalesce input.
    pub fn set_paused(&mut self, pause: bool) {
        self.paused = pause;
    }

    /// Snapshot counters. Cooldowns are reclaimed on the next push or poll.
    #[must_use]
    pub fn stats(&self) -> PacerStats {
        self.stats
    }

    /// Whether any values are pending or workers are in flight.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.stats.pending == 0 && self.stats.running == 0
    }

    /// Total number of active, pending or throttled keys that can be tracked.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    fn slot(&self, i: usize) -> &Entry<K, T> {
        self.slots[i].as_ref().expect("live slot")
    }
    fn slot_mut(&mut self, i: usize) -> &mut Entry<K, T> {
        self.slots[i].as_mut().expect("live slot")
    }
    fn priority(&self, pos: usize) -> (Due, u64) {
        let w = self.slot(self.heap[pos]).waiting.as_ref().expect("queued");
        (w.due, w.sequence)
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.heap.swap(a, b);
        self.slot_mut(self.heap[a]).heap_index = Some(a);
        self.slot_mut(self.heap[b]).heap_index = Some(b);
    }
    fn repair(&mut self, mut i: usize) {
        while i > 0 {
            let parent = (i - 1) / 2;
            if self.priority(parent) <= self.priority(i) {
                break;
            }
            self.swap(i, parent);
            i = parent;
        }
        loop {
            let mut child = i * 2 + 1;
            if child >= self.heap.len() {
                return;
            }
            if child + 1 < self.heap.len() && self.priority(child + 1) < self.priority(child) {
                child += 1;
            }
            if self.priority(i) <= self.priority(child) {
                return;
            }
            self.swap(i, child);
            i = child;
        }
    }

    fn unschedule(&mut self, i: usize) {
        if let Some(old) = self.slot_mut(i).heap_index.take() {
            self.heap.swap_remove(old);
            if old < self.heap.len() {
                self.slot_mut(self.heap[old]).heap_index = Some(old);
                self.repair(old);
            }
        }
    }

    // Keep at most one heap node per key. A replacement held behind
    // an active worker enters the heap on completion.
    fn schedule(&mut self, i: usize) {
        if self.slot(i).worker.is_some() {
            return;
        }
        if self.slot(i).waiting.is_none() {
            if self.slot(i).cooldown.is_none() {
                let slot = self.slots[i].take().expect("retired slot");
                self.index.remove(&slot.key);
                self.free.push(i);
            }
            return;
        }
        let pos = if let Some(p) = self.slot(i).heap_index {
            p
        } else {
            let p = self.heap.len();
            self.slot_mut(i).heap_index = Some(p);
            self.heap.push(i);
            p
        };
        self.repair(pos);
    }

    fn expire(&mut self, now: Instant) {
        // One constant throttle interval means start order is expiry order.
        while let Some(&i) = self.cooling.front() {
            if self.slot(i).cooldown.is_some_and(|due| due > Due::At(now)) {
                break;
            }
            self.cooling.pop_front();
            self.stats.cooling -= 1;
            self.slot_mut(i).cooldown = None;
            if self.slot(i).waiting.is_none() {
                self.schedule(i);
            }
        }
    }

    fn next_sequence(&mut self) -> u64 {
        let n = self.sequence;
        self.sequence = n.checked_add(1).expect("scheduler sequence exhausted");
        n
    }
}

impl<K: Eq + Hash + Clone, T> Pacer<K, T> {
    /// Enqueue or replace the latest value. Returns the previous waiting value.
    /// At capacity a new key returns both inputs untouched. Existing keys
    /// can still be updated. A newer value makes an older worker obsolete.
    pub fn push(&mut self, key: K, value: T, now: Instant) -> Result<Option<T>, (K, T)> {
        self.expire(now);
        let i = if let Some(&i) = self.index.get(&key) {
            i
        } else {
            if self.index.len() >= self.capacity {
                self.stats.rejected = self.stats.rejected.saturating_add(1);
                return Err((key, value));
            }
            let i = self.free.pop().unwrap_or_else(|| {
                self.slots.push(None);
                self.slots.len() - 1
            });
            self.index.insert(key.clone(), i);
            self.slots[i] = Some(Entry {
                key,
                waiting: None,
                worker: None,
                cancelled: false,
                cooldown: None,
                heap_index: None,
            });
            i
        };
        let slot = self.slot(i);
        let first = slot
            .waiting
            .as_ref()
            .filter(|w| w.attempt == 0)
            .map_or(now, |w| w.first);
        let due = match self.pace {
            Pace::Immediate => Due::At(now),
            Pace::Debounce(delay) => {
                let quiet = Due::after(now, delay);
                self.max_wait
                    .map_or(quiet, |max| quiet.min(Due::after(first, max)))
            }
            Pace::Throttle(_) => slot.cooldown.unwrap_or(Due::At(now)),
        };
        if slot.waiting.is_some() || (slot.worker.is_some() && !slot.cancelled) {
            self.stats.coalesced = self.stats.coalesced.saturating_add(1);
        }
        if self.slot(i).cooldown.is_some() {
            self.stats.throttled = self.stats.throttled.saturating_add(1);
        }
        let sequence = self.next_sequence();
        let old = self.slot_mut(i).waiting.replace(Waiting {
            value,
            first,
            due,
            sequence,
            attempt: 0,
        });
        if old.is_none() {
            self.stats.pending += 1;
        }
        self.schedule(i);
        Ok(old.map(|w| w.value))
    }

    /// Make a pending value eligible now. Global limits, per-key throttling
    /// and any in-flight worker for this key still apply.
    pub fn flush(&mut self, key: &K, now: Instant) -> bool {
        let Some(&i) = self.index.get(key) else {
            return false;
        };
        let entry = self.slot_mut(i);
        let Some(wait) = entry.waiting.as_mut() else {
            return false;
        };
        wait.due = entry.cooldown.unwrap_or(Due::At(now)).max(Due::At(now));
        self.schedule(i);
        true
    }

    /// Remove a queued value and ignore an active worker's result. This
    /// does not terminate a worker. Return its ticket when the worker exits
    /// to release its concurrency slot. A throttle interval still applies.
    pub fn cancel(&mut self, key: &K) -> bool {
        let Some(&i) = self.index.get(key) else {
            return false;
        };
        self.unschedule(i);
        let slot = self.slot_mut(i);
        let had_worker = slot.worker.is_some() && !slot.cancelled;
        slot.cancelled = slot.worker.is_some();
        if slot.waiting.take().is_some() {
            self.stats.pending -= 1;
        } else if !had_worker {
            return false;
        }
        self.stats.cancelled = self.stats.cancelled.saturating_add(1);
        self.schedule(i);
        true
    }

    /// Earliest wake-up for queued work. When the queue is paused, empty,
    /// at its worker limit or entirely behind busy keys, await an external
    /// event or completion instead. Recheck after every state transition.
    #[must_use]
    pub fn deadline(&self, now: Instant) -> Option<Instant> {
        if self.paused || self.stats.running >= self.limit {
            return None;
        }
        let &i = self.heap.first()?;
        let Due::At(at) = self.slot(i).waiting.as_ref()?.due else {
            return None;
        };
        let delay = self
            .rate
            .as_ref()
            .map_or(Duration::ZERO, |rate| rate.remaining(now));
        Some(at.max(now.checked_add(delay)?))
    }

    /// Take the earliest eligible value. Equal deadlines use submission
    /// order. A caller may drain several jobs with the same clock reading.
    pub fn poll(&mut self, now: Instant) -> Option<PacedJob<K, T>> {
        self.expire(now);
        if self.paused || self.stats.running >= self.limit {
            return None;
        }
        let &i = self.heap.first()?;
        if self.priority(0).0 > Due::At(now) {
            return None;
        }
        if self
            .rate
            .as_mut()
            .is_some_and(|rate| rate.acquire(now).is_err())
        {
            self.stats.rate_limited = self.stats.rate_limited.saturating_add(1);
            return None;
        }
        let key = self.slot(i).key.clone();
        self.unschedule(i);
        let ticket = WorkTicket {
            slot: i,
            id: RequestId::next(),
        };
        let w = self.slot_mut(i).waiting.take().expect("ready");
        self.stats.pending -= 1;
        self.stats.running += 1;
        self.stats.started = self.stats.started.saturating_add(1);
        self.slot_mut(i).worker = Some(ticket);
        if let Pace::Throttle(interval) = self.pace {
            if !interval.is_zero() {
                self.slot_mut(i).cooldown = Some(Due::after(now, interval));
                self.cooling.push_back(i);
                self.stats.cooling += 1;
            }
        }
        Some(PacedJob {
            key,
            value: w.value,
            attempt: w.attempt,
            ticket,
        })
    }

    fn release(&mut self, ticket: WorkTicket) -> bool {
        let i = ticket.slot;
        if let Some(Some(entry)) = self.slots.get_mut(i) {
            if entry.worker == Some(ticket) {
                self.stats.running -= 1;
                entry.worker = None;
                let cancelled = std::mem::take(&mut entry.cancelled);
                if !cancelled && entry.waiting.is_none() {
                    return true;
                }
                self.schedule(i);
            }
        }
        self.stats.stale = self.stats.stale.saturating_add(1);
        false
    }

    /// Release a worker. Only apply the result to the model if this returns
    /// true. Duplicate and foreign completions cannot release another job.
    #[must_use]
    pub fn finish(&mut self, ticket: WorkTicket) -> bool {
        if !self.release(ticket) {
            return false;
        }
        self.schedule(ticket.slot);
        true
    }

    /// Return the original input after a transient failure. A fresher value
    /// always wins. Backoff never shortens a throttle interval.
    #[must_use]
    pub fn retry(&mut self, job: PacedJob<K, T>, now: Instant) -> RetryState {
        self.expire(now);
        let i = job.ticket.slot;
        if !self.release(job.ticket) {
            return RetryState::Obsolete;
        }
        let Some(delay) = self.retry.delay(job.attempt) else {
            self.schedule(i);
            return RetryState::Exhausted;
        };
        let sequence = self.next_sequence();
        let backoff = Due::after(now, delay);
        let due = self.slot(i).cooldown.map_or(backoff, |d| backoff.max(d));
        self.slot_mut(i).waiting = Some(Waiting {
            first: now,
            due,
            sequence,
            value: job.value,
            attempt: job.attempt + 1,
        });
        self.stats.pending += 1;
        self.stats.retries = self.stats.retries.saturating_add(1);
        self.schedule(i);
        RetryState::Scheduled
    }
}
