//! Keyed stale-while-refresh resources, cooperative cancellation and rollback.
//!
//! ```
//! use rstui_data::{ResourceCache, CachePolicy, Fetch};
//! use std::time::Instant;
//! let now = Instant::now();
//! let mut users = ResourceCache::<u64, String, String>::new(CachePolicy::default());
//! let first = users.request(7, now, Fetch::IfStale).unwrap().unwrap();
//! assert!(users.request(7, now, Fetch::IfStale).unwrap().is_none());
//! assert!(users.read(&7, now).loading());
//! assert!(users.apply(first.finish(Ok("Ada".to_owned())), now));
//! assert_eq!(users.read(&7, now).value.map(String::as_str), Some("Ada"));
//! ```

mod eviction;
mod snapshot;
pub use snapshot::{CacheSnapshot, CacheTime, Hydration};

use indexmap::IndexMap;
use rstui_runtime::Cmd;
use std::borrow::Cow;
use std::hash::Hash;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Bound the working set and decide when to refresh or evict idle data.
#[derive(Debug, Clone, Copy)]
pub struct CachePolicy {
    /// Hard entry limit, including in-flight keys. Zero rejects new work.
    pub capacity: usize,
    /// Time after a successful response before lazy refresh.
    pub fresh_for: Duration,
    /// Idle period before an explicit [`ResourceCache::prune`] removes a key.
    pub retain_for: Duration,
}

impl Default for CachePolicy {
    fn default() -> Self {
        Self {
            capacity: 128,
            fresh_for: Duration::from_secs(30),
            retain_for: Duration::from_secs(300),
        }
    }
}

/// How to treat a fresh value or a request already in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// Load only if missing or stale.
    IfStale,
    /// Refresh even fresh data. Share any request already in progress.
    Refresh,
    /// Cancel an earlier read and start again. Never supersedes a pending write.
    Replace,
}

/// All slots are busy, the cache is disabled or this key has an uncommitted write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("resource capacity exhausted or write in progress")
    }
}
impl std::error::Error for Busy {}

/// Lightweight cumulative counters for a diagnostics view.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    /// Fresh reads that avoided a load.
    pub hits: u64,
    /// Loads actually started.
    pub loads: u64,
    /// Requests coalesced into existing work.
    pub shared: u64,
    /// Discarded late replies.
    pub discarded: u64,
    /// Capacity and idle evictions.
    pub evictions: u64,
}

/// Retry schedule. Retry zero is the first retry after the initial attempt.
#[derive(Debug, Default, Clone, Copy)]
pub struct Retry {
    /// Number of additional attempts allowed.
    pub retries: u8,
    /// First delay, doubled each time.
    pub initial: Duration,
    /// Maximum delay per retry.
    pub max: Duration,
}

impl Retry {
    /// Returns the next delay, or none when the schedule is exhausted.
    #[must_use]
    pub fn delay(self, retry: u8) -> Option<Duration> {
        if retry >= self.retries {
            return None;
        }
        let mut delay = self.initial.min(self.max);
        for _ in 0..retry {
            delay = delay.saturating_mul(2).min(self.max);
            if delay == self.max {
                break;
            }
        }
        Some(delay)
    }
}

#[derive(Debug, Default)]
struct Signal {
    stopped: Mutex<bool>,
    wake: Condvar,
}

/// A worker can check this between operations. Cancellation also interrupts
/// retry backoff. In-progress I/O needs its own timeout.
#[derive(Debug, Clone)]
pub struct Cancellation(Arc<Signal>);

impl Cancellation {
    /// True once this job has been superseded, cancelled or dropped by its cache.
    #[must_use]
    pub fn cancelled(&self) -> bool {
        *self.0.stopped.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stop(&self) {
        *self.0.stopped.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.0.wake.notify_all();
    }

    fn wait(&self, delay: Duration) {
        if !delay.is_zero() {
            let lock = self.0.stopped.lock().unwrap_or_else(|e| e.into_inner());
            drop(
                self.0
                    .wake
                    .wait_timeout_while(lock, delay, |stopped| !*stopped),
            );
        }
    }
}

// Recycle by peak concurrent requests, independent of the number of keys.
// Keep the serial case inline. The pool never hands a retained worker
// handle a live signal from a later request, even on a different key.
#[derive(Debug, Default)]
struct Signals {
    first: Option<Cancellation>,
    rest: Vec<Cancellation>,
}

impl Signals {
    fn take(&mut self) -> Cancellation {
        self.first
            .take()
            .or_else(|| self.rest.pop())
            .unwrap_or_else(|| Cancellation(Arc::default()))
    }

    fn give(&mut self, mut token: Cancellation, limit: usize) {
        if self.len() >= limit {
            return;
        }
        // A worker may keep a clone for as long as it likes. In that case
        // the signal must stay cancelled. Never reset another owner's flag.
        if let Some(signal) = Arc::get_mut(&mut token.0) {
            *signal.stopped.get_mut().unwrap_or_else(|e| e.into_inner()) = false;
            if self.first.is_none() {
                self.first = Some(token);
            } else {
                self.rest.push(token);
            }
        }
    }

    fn len(&self) -> usize {
        usize::from(self.first.is_some()) + self.rest.len()
    }

    fn reserve(&mut self, count: usize) {
        self.rest.reserve(count.saturating_sub(1 + self.rest.len()));
        while self.len() < count {
            let token = Cancellation(Arc::default());
            // Exercise lazy platform mutex and condition variable setup now.
            token.stop();
            self.give(token, count);
        }
    }
}

#[derive(Debug)]
struct Pending<V> {
    token: Cancellation,
    // Some(None) is an optimistic creation. None is an ordinary read.
    rollback: Option<Option<V>>,
}

impl<V> Drop for Pending<V> {
    fn drop(&mut self) {
        self.token.stop();
    }
}

/// A unique job. Dispatch it with [`Self::perform`] or pass [`Self::finish`]
/// back to the cache from your own executor.
#[must_use = "dispatch this job or cancel the outstanding cache entry"]
#[derive(Debug)]
pub struct Request<K> {
    key: K,
    token: Cancellation,
    // Move the slot from the job into the reply. Only PrefetchQueue issues one.
    pub(crate) prefetch: Option<Arc<()>>,
}

/// A worker response tagged with its original request identity.
#[derive(Debug)]
pub struct Reply<K, V, E = crate::DataError> {
    job: Request<K>,
    outcome: Option<Result<V, E>>,
}

impl<K, V, E> Reply<K, V, E> {
    /// The requested key, even for a cancelled operation.
    #[must_use]
    pub fn key(&self) -> &K {
        &self.job.key
    }
}

impl<K> Request<K> {
    /// The requested cache key.
    #[must_use]
    pub fn key(&self) -> &K {
        &self.key
    }

    /// Capture this handle when running with a custom executor.
    #[must_use]
    pub fn cancellation(&self) -> &Cancellation {
        &self.token
    }

    /// Package an externally obtained result for [`ResourceCache::apply`].
    #[must_use]
    pub fn finish<V, E>(self, result: Result<V, E>) -> Reply<K, V, E> {
        Reply {
            job: self,
            outcome: Some(result),
        }
    }
}

impl<K: Send + 'static> Request<K> {
    /// Execute a load or mutation once on the runtime's command executor.
    pub fn perform<V: Send + 'static, E: Send + 'static, M: 'static>(
        self,
        work: impl FnOnce(&K, &Cancellation) -> Result<V, E> + Send + 'static,
        message: impl FnOnce(Reply<K, V, E>) -> M + Send + 'static,
    ) -> Cmd<M> {
        Cmd::perform(move || {
            let outcome = (!self.token.cancelled()).then(|| work(&self.key, &self.token));
            message(Reply { job: self, outcome })
        })
    }

    /// Retry transient failures. Use for idempotent operations. Waiting
    /// occurs inside the worker. Use zero delays for inline harness tests.
    pub fn retrying<V: Send + 'static, E: Send + 'static, M: 'static>(
        self,
        policy: Retry,
        transient: impl Fn(&E) -> bool + Send + 'static,
        mut work: impl FnMut(&K, &Cancellation) -> Result<V, E> + Send + 'static,
        message: impl FnOnce(Reply<K, V, E>) -> M + Send + 'static,
    ) -> Cmd<M> {
        Cmd::perform(move || {
            let mut attempt = 0;
            let outcome = loop {
                if self.token.cancelled() {
                    break None;
                }
                let result = work(&self.key, &self.token);
                let delay = match &result {
                    Err(error) if transient(error) => policy.delay(attempt),
                    _ => None,
                };
                let Some(delay) = delay else {
                    break Some(result);
                };
                attempt += 1;
                self.token.wait(delay);
            };
            message(Reply { job: self, outcome })
        })
    }
}

// A saved result may be older than the new machine's entire uptime.
// Retain the duration before this run separately from its monotonic clock.
// Ordinary cache activity uses a zero offset.
#[derive(Clone, Copy, Debug)]
struct Stamp {
    at: Instant,
    prior_ns: u64,
}

impl Stamp {
    fn new(at: Instant) -> Self {
        Self { at, prior_ns: 0 }
    }

    fn restored(now: Instant, age: Duration) -> Self {
        match now.checked_sub(age) {
            Some(at) => Self::new(at),
            None => Self {
                at: now,
                prior_ns: snapshot::nanos(age),
            },
        }
    }

    fn compare(self, other: Self) -> std::cmp::Ordering {
        if self.prior_ns == 0 && other.prior_ns == 0 {
            return self.at.cmp(&other.at);
        }
        let now = self.at.max(other.at);
        other.age(now).cmp(&self.age(now))
    }

    #[inline]
    fn age(self, now: Instant) -> Duration {
        let elapsed = now.saturating_duration_since(self.at);
        if self.prior_ns == 0 {
            elapsed
        } else {
            Duration::from_nanos(self.prior_ns).saturating_add(elapsed)
        }
    }
}

#[derive(Debug)]
struct Entry<V, E> {
    value: Option<V>,
    error: Option<E>,
    pending: Option<Pending<V>>,
    updated: Option<Stamp>,
    used: Stamp,
}

impl<V, E> Entry<V, E> {
    fn empty(now: Instant) -> Self {
        Self {
            value: None,
            error: None,
            pending: None,
            updated: None,
            used: Stamp::new(now),
        }
    }
    #[inline]
    fn stale(&self, now: Instant, ttl: Duration) -> bool {
        self.updated.is_none_or(|then| then.age(now) >= ttl)
    }
    fn resource(&self, now: Instant, ttl: Duration) -> Resource<'_, V, E> {
        Resource {
            value: self.value.as_ref(),
            error: self.error.as_ref(),
            pending: self.pending.is_some(),
            saving: self.saving(),
            stale: self.stale(now, ttl),
        }
    }
    fn cancel(&mut self) -> bool {
        let Some(mut p) = self.pending.take() else {
            return false;
        };
        if let Some(previous) = p.rollback.take() {
            self.value = previous
        }
        true
    }
    fn committed(&self) -> Option<&V> {
        self.pending
            .as_ref()
            .and_then(|p| p.rollback.as_ref())
            .unwrap_or(&self.value)
            .as_ref()
    }

    fn saving(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.rollback.is_some())
    }
}

/// Borrowed display state. A refresh failure can coexist with usable data.
#[derive(Debug)]
pub struct Resource<'a, V, E> {
    /// Most recent visible value, including an optimistic update.
    pub value: Option<&'a V>,
    /// Most recent error, cleared on a new attempt.
    pub error: Option<&'a E>,
    /// A read or write is still running.
    pub pending: bool,
    /// A write is awaiting confirmation.
    pub saving: bool,
    /// Data is absent, invalidated or past its freshness period.
    pub stale: bool,
}

impl<V, E> Resource<'_, V, E> {
    /// A first load with no displayable value.
    #[must_use]
    pub fn loading(&self) -> bool {
        self.pending && self.value.is_none()
    }
    /// A background read with prior data still on screen.
    #[must_use]
    pub fn refreshing(&self) -> bool {
        self.pending && !self.saving && self.value.is_some()
    }
}

/// One borrowed diagnostic row. Report only fields appropriate for the
/// current audience. Keys, errors and values can contain private data.
#[derive(Debug)]
pub struct QueryInfo<'a, K, V, E> {
    /// Request key.
    pub key: &'a K,
    /// Same display state as [`ResourceCache::read`].
    pub resource: Resource<'a, V, E>,
    /// Time since the last successful update. Absent after invalidation,
    /// failure or restoration of a stale snapshot.
    pub age: Option<Duration>,
    /// Time since the last use for eviction purposes.
    pub idle: Duration,
}

// A pending write defers the trigger. A shared read consumes it.
pub(crate) enum Observed<K> {
    Deferred,
    Accepted(Option<Request<K>>),
}

/// One typed bounded cache. Reads in the view borrow values and never
/// allocate. The reducer owns request, cancellation and reply ordering.
/// At capacity, insertion skips in-flight entries and evicts a least
/// recently used available entry, or returns [`Busy`] if all are busy.
/// The first fill builds an index for caches with 64 or more slots.
/// Replacing a value or touching a key then updates at most a constant
/// number of blocks and their paths in a binary tree of block minima.
#[derive(Debug)]
pub struct ResourceCache<K, V, E = crate::DataError> {
    policy: CachePolicy,
    entries: IndexMap<K, Entry<V, E>>,
    oldest: Vec<usize>,
    prepared: bool,
    fixed_keys: bool,
    signals: Signals,
    stats: CacheStats,
}

impl<K: Eq + Hash + Clone, V, E> ResourceCache<K, V, E> {
    /// Create a cache with no in-flight jobs or values.
    #[must_use]
    pub fn new(policy: CachePolicy) -> Self {
        Self {
            policy,
            entries: IndexMap::new(),
            oldest: Vec::new(),
            prepared: false,
            fixed_keys: false,
            signals: Signals::default(),
            stats: CacheStats::default(),
        }
    }

    // A query graph validates its complete key set at construction. Reserve
    // exactly those slots and skip the eviction tournament, even when the
    // graph uses the last slot. No unregistered key can enter this cache.
    pub(crate) fn for_graph(policy: CachePolicy, keys: usize) -> Self {
        debug_assert!(keys <= policy.capacity);
        let mut cache = Self {
            entries: IndexMap::with_capacity(keys),
            fixed_keys: true,
            ..Self::new(policy)
        };
        cache.reserve_requests(keys.min(1));
        cache
    }

    /// Prepare cancellation signals for up to `count` concurrent jobs,
    /// bounded by the cache capacity. This does not start work or reserve
    /// key or value storage. Call before issuing the initial requests.
    ///
    /// Return replies through [`Self::apply`], even if late, to reuse
    /// their signals. Discarding a job without a reply, retaining a cloned
    /// cancellation handle or exceeding the prepared count can allocate.
    pub fn reserve_requests(&mut self, count: usize) {
        self.signals.reserve(count.min(self.policy.capacity));
    }

    /// Number of entries, including pending and failed requests.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// Whether any state is retained.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// Cumulative cache activity.
    #[must_use]
    pub fn stats(&self) -> CacheStats {
        self.stats
    }

    /// Inspect without changing recency. Use [`Self::touch`] when activating a view.
    #[must_use]
    #[inline]
    pub fn read(&self, key: &K, now: Instant) -> Resource<'_, V, E> {
        self.resource(self.entries.get(key), now)
    }

    #[inline]
    fn resource<'a>(&self, entry: Option<&'a Entry<V, E>>, now: Instant) -> Resource<'a, V, E> {
        entry.map_or(
            Resource {
                value: None,
                error: None,
                pending: false,
                saving: false,
                stale: true,
            },
            |entry| entry.resource(now, self.policy.fresh_for),
        )
    }

    // A key can move after swap removal, pruning or restoration. Every
    // shortcut must verify it, even for a cloned observer or a new cache.
    #[inline]
    fn locate(&self, key: &K, hint: Option<usize>) -> Option<usize> {
        if let Some(i) = hint {
            if self
                .entries
                .get_index(i)
                .is_some_and(|(current, _)| current == key)
            {
                return Some(i);
            }
        }
        self.entries.get_index_of(key)
    }

    #[inline]
    pub(crate) fn read_observed(
        &self,
        key: &K,
        hint: Option<usize>,
        now: Instant,
    ) -> Resource<'_, V, E> {
        self.resource(self.locate(key, hint).map(|i| &self.entries[i]), now)
    }

    /// Inspect one key in constant expected time. This does not update
    /// recency or hit counts. The returned key belongs to this cache.
    #[must_use]
    pub fn info(&self, key: &K, now: Instant) -> Option<QueryInfo<'_, K, V, E>> {
        let (key, entry) = self.entries.get_key_value(key)?;
        Some(self.entry_info(key, entry, now))
    }

    fn entry_info<'a>(
        &self,
        key: &'a K,
        entry: &'a Entry<V, E>,
        now: Instant,
    ) -> QueryInfo<'a, K, V, E> {
        QueryInfo {
            key,
            resource: entry.resource(now, self.policy.fresh_for),
            age: entry.updated.map(|then| then.age(now)),
            idle: entry.used.age(now),
        }
    }

    /// Inspect the working set without touching recency, rehashing keys or
    /// allocating a snapshot. Iteration order is unspecified.
    pub fn inspect(&self, now: Instant) -> impl ExactSizeIterator<Item = QueryInfo<'_, K, V, E>> {
        self.entries
            .iter()
            .map(move |(key, entry)| self.entry_info(key, entry, now))
    }

    /// Mark a key as recently used for capacity and idle eviction.
    pub fn touch(&mut self, key: &K, now: Instant) {
        if let Some((i, _, slot)) = self.entries.get_full_mut(key) {
            let later = now >= slot.used.at;
            slot.used = Stamp::new(now);
            if later {
                self.touched(i);
            } else {
                self.replay(i);
            }
        }
    }

    // Finish each reservation with replay once the final pending state
    // is known. A hit borrows the original key and performs one lookup.
    #[inline]
    fn reserve(&mut self, key: Cow<'_, K>, now: Instant) -> Result<(usize, bool), Busy> {
        let slot = self.entries.get_index_of(key.as_ref());
        self.reserve_at(key, now, slot)
    }

    #[inline]
    fn reserve_at(
        &mut self,
        key: Cow<'_, K>,
        now: Instant,
        slot: Option<usize>,
    ) -> Result<(usize, bool), Busy> {
        if let Some(i) = slot {
            let entry = &mut self.entries[i];
            let later = now >= entry.used.at;
            entry.used = Stamp::new(now);
            return Ok((i, later));
        }
        if self.entries.len() >= self.policy.capacity {
            self.evict()?;
        }
        Ok((
            self.entries
                .insert_full(key.into_owned(), Entry::empty(now))
                .0,
            false,
        ))
    }

    /// Start or coalesce a request. `Ok(None)` requires no command.
    /// A new request can also prefetch data before its view is visible.
    pub fn request(
        &mut self,
        key: K,
        now: Instant,
        mode: Fetch,
    ) -> Result<Option<Request<K>>, Busy> {
        self.start(Cow::Owned(key), now, mode)
    }

    /// A borrowed-key variant of [`Self::request`]. A fresh hit or a
    /// shared pending read avoids cloning strings and composite keys.
    #[inline]
    pub fn request_ref(
        &mut self,
        key: &K,
        now: Instant,
        mode: Fetch,
    ) -> Result<Option<Request<K>>, Busy> {
        self.start(Cow::Borrowed(key), now, mode)
    }

    #[inline]
    fn start(
        &mut self,
        key: Cow<'_, K>,
        now: Instant,
        mode: Fetch,
    ) -> Result<Option<Request<K>>, Busy> {
        let slot = self.reserve(Cow::Borrowed(key.as_ref()), now)?;
        Ok(self.start_at(key, now, mode, slot))
    }

    #[inline]
    pub(crate) fn observe(
        &mut self,
        key: &K,
        hint: &mut Option<usize>,
        now: Instant,
        mode: Fetch,
    ) -> Result<Observed<K>, Busy> {
        let slot = self.locate(key, *hint);
        if slot.is_some_and(|i| self.entries[i].saving()) {
            return Ok(Observed::Deferred);
        }
        let reserved = self.reserve_at(Cow::Borrowed(key), now, slot)?;
        *hint = Some(reserved.0);
        Ok(Observed::Accepted(self.start_at(
            Cow::Borrowed(key),
            now,
            mode,
            reserved,
        )))
    }

    #[inline]
    fn start_at(
        &mut self,
        key: Cow<'_, K>,
        now: Instant,
        mode: Fetch,
        (i, later): (usize, bool),
    ) -> Option<Request<K>> {
        let ttl = self.policy.fresh_for;
        let entry = &mut self.entries[i];
        let result = if entry.pending.is_some() && (mode != Fetch::Replace || entry.saving()) {
            self.stats.shared += 1;
            None
        } else if mode == Fetch::IfStale && !entry.stale(now, ttl) {
            self.stats.hits += 1;
            None
        } else {
            let token = self.signals.take();
            entry.error = None;
            entry.pending = Some(Pending {
                token: token.clone(),
                rollback: None,
            });
            self.stats.loads += 1;
            Some(Request {
                key: key.into_owned(),
                token,
                prefetch: None,
            })
        };
        if later {
            self.touched(i);
        } else {
            self.replay(i);
        }
        result
    }

    /// Start a worker command or return an empty command on a hit.
    pub fn load<M: 'static>(
        &mut self,
        key: K,
        now: Instant,
        mode: Fetch,
        work: impl FnOnce(&K, &Cancellation) -> Result<V, E> + Send + 'static,
        message: impl FnOnce(Reply<K, V, E>) -> M + Send + 'static,
    ) -> Result<Cmd<M>, Busy>
    where
        K: Send + 'static,
        V: Send + 'static,
        E: Send + 'static,
    {
        Ok(match self.request(key, now, mode)? {
            Some(job) => job.perform(work, message),
            None => Cmd::none(),
        })
    }

    /// Display a tentative value immediately. Feed the resulting job's
    /// canonical value or error back through [`Self::apply`]. A failed write
    /// restores the previous value. Writes for the same key are serialized.
    pub fn optimistic(&mut self, key: K, value: V, now: Instant) -> Result<Request<K>, Busy> {
        let (i, _) = self.reserve(Cow::Borrowed(&key), now)?;
        let entry = &mut self.entries[i];
        if entry.saving() {
            self.replay(i);
            return Err(Busy);
        }
        let token = self.signals.take();
        entry.error = None;
        entry.pending = Some(Pending {
            token: token.clone(),
            rollback: Some(entry.value.replace(value)),
        });
        self.replay(i);
        Ok(Request {
            key,
            token,
            prefetch: None,
        })
    }

    /// Accept only the current job's reply. Older completions cannot
    /// resurrect evicted keys, even if the same key has since been reloaded.
    pub fn apply(&mut self, reply: Reply<K, V, E>, now: Instant) -> bool {
        let Reply { job, outcome } = reply;
        let Some((i, _, entry)) = self.entries.get_full_mut(&job.key).filter(|(_, _, e)| {
            e.pending
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(&pending.token.0, &job.token.0))
        }) else {
            self.signals.give(job.token, self.policy.capacity);
            self.stats.discarded += 1;
            return false;
        };
        entry.used = Stamp::new(now);
        match outcome {
            Some(Ok(value)) => {
                entry.pending = None;
                entry.value = Some(value);
                entry.updated = Some(Stamp::new(now));
                entry.error = None;
            }
            Some(Err(error)) => {
                entry.cancel();
                entry.error = Some(error);
                entry.updated = None;
            }
            None => {
                entry.cancel();
            }
        }
        self.signals.give(job.token, self.policy.capacity);
        self.replay(i);
        true
    }

    /// Supply data from another source, such as a subscription. Replaces
    /// pending reads and leaves uncommitted writes alone.
    pub fn insert(&mut self, key: K, value: V, now: Instant) -> Result<(), Busy> {
        let (i, _) = self.reserve(Cow::Owned(key), now)?;
        let slot = &mut self.entries[i];
        if slot.saving() {
            self.replay(i);
            return Err(Busy);
        }
        *slot = Entry {
            value: Some(value),
            updated: Some(Stamp::new(now)),
            ..Entry::empty(now)
        };
        self.replay(i);
        Ok(())
    }

    /// Cancel a read or roll back an optimistic write. The worker may
    /// finish an external side effect. Refresh to reconcile after cancellation.
    pub fn cancel(&mut self, key: &K) -> bool {
        let Some((i, _, entry)) = self.entries.get_full_mut(key) else {
            return false;
        };
        let cancelled = entry.cancel();
        if cancelled {
            self.replay(i);
        }
        cancelled
    }

    /// Mark a key stale and reject late reads. Pending writes keep their order.
    pub fn invalidate(&mut self, key: &K) {
        if let Some((i, _, e)) = self.entries.get_full_mut(key) {
            if !e.saving() {
                e.cancel();
            }
            e.updated = None;
            self.replay(i);
        }
    }

    /// Invalidate a family of keys, such as all pages of one search.
    pub fn invalidate_where(&mut self, mut matches: impl FnMut(&K) -> bool) {
        for (k, e) in &mut self.entries {
            if matches(k) {
                if !e.saving() {
                    e.cancel();
                }
                e.updated = None;
            }
        }
        self.rebuild();
    }

    /// Transfer an available value out of this cache. Pending jobs,
    /// missing values and errors without data stay in place.
    pub fn take(&mut self, key: &K) -> Option<V> {
        let (i, _, entry) = self.entries.get_full(key)?;
        if entry.pending.is_some() || entry.value.is_none() {
            return None;
        }
        self.discard(i).value
    }

    /// Evict a specific key and stop any pending work.
    pub fn remove(&mut self, key: &K) -> bool {
        let Some(i) = self.entries.get_index_of(key) else {
            return false;
        };
        self.discard(i);
        true
    }

    /// Drop all values and cancel all work.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.oldest.clear()
    }

    /// Evict idle entries, excluding in-flight work. Returns the eviction count.
    pub fn prune(&mut self, now: Instant) -> usize {
        let n = self.len();
        self.entries
            .retain(|_, e| e.pending.is_some() || e.used.age(now) < self.policy.retain_for);
        let removed = n - self.len();
        if removed > 0 {
            self.rebuild();
        }
        self.stats.evictions += removed as u64;
        removed
    }

    /// Iterate committed values for persistence. Tentative edits, errors
    /// and cancellation state are excluded.
    pub fn committed(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries
            .iter()
            .filter_map(|(key, e)| e.committed().map(|v| (key, v)))
    }

    /// Clone confirmed entries for a background persistence command. Store
    /// the resulting sequence as a document and feed the decoded pairs to
    /// [`Self::restore`]. Take this snapshot on edits, outside the view.
    #[must_use]
    pub fn snapshot(&self) -> Vec<(K, V)>
    where
        V: Clone,
    {
        self.committed()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Fill empty slots from disk, leaving live values and jobs intact.
    /// Restored values start stale so an online view can revalidate.
    pub fn restore(&mut self, values: impl IntoIterator<Item = (K, V)>, now: Instant) -> usize {
        let mut count = 0;
        for (key, value) in values {
            if self.len() >= self.policy.capacity {
                break;
            }
            if let indexmap::map::Entry::Vacant(slot) = self.entries.entry(key) {
                let i = slot.index();
                slot.insert(Entry {
                    value: Some(value),
                    ..Entry::empty(now)
                });
                self.replay(i);
                count += 1;
            }
        }
        count
    }
}
