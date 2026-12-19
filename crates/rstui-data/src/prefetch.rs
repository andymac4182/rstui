//! Keep speculative loads bounded while the viewport changes.
//!
//! ```
//! use rstui_data::{PrefetchQueue, ResourceCache, CachePolicy};
//! use std::time::Instant;
//! let mut rows = ResourceCache::<usize, String>::new(CachePolicy::default());
//! let mut next = PrefetchQueue::new(32, 2);
//! for key in 0..16 {
//!     next.enqueue(key).unwrap();
//! }
//! next.retain(|&key| key >= 10); // a scroll before dispatch
//! let now = Instant::now();
//! let a = next.request(&mut rows, now).unwrap().unwrap();
//! let b = next.request(&mut rows, now).unwrap().unwrap();
//! assert_eq!((*a.key(), *b.key()), (10, 11));
//! assert!(next.request(&mut rows, now).unwrap().is_none());
//! assert!(rows.apply(a.finish(Ok("loaded".into())), now));
//! assert_eq!(next.in_flight(), 1);
//! assert!(rows.apply(b.finish(Ok("loaded".into())), now));
//! ```

use crate::{Busy, Fetch, Request, ResourceCache};
use std::{collections::VecDeque, hash::Hash, sync::Arc, time::Instant};

/// Bounded FIFO for a small viewport and overscan window. The queue holds
/// keys until dispatch, so a scroll can remove queued work before creating
/// tasks, allocating cancellation state or starting I/O. Use one queue per
/// cache. Normal explicit loads can bypass this prefetch budget.
///
/// Both executing jobs and replies awaiting application count against the
/// limit. This keeps a fast worker from flooding the reducer. Cancelling a
/// cache entry signals its worker but the slot stays occupied until its
/// request or reply drops. Apply every reply, including late ones.
#[derive(Debug)]
pub struct PrefetchQueue<K> {
    waiting: VecDeque<K>,
    capacity: usize,
    limit: usize,
    // Only the queue can issue a lease, under &mut self. The move-only
    // Request carries exactly one strong reference into its Reply. Workers
    // can release their lease but cannot acquire or duplicate one.
    leases: Arc<()>,
}

impl<K> PrefetchQueue<K> {
    /// Reserve space for `capacity` waiting keys. A zero `limit` pauses
    /// dispatch without discarding queued keys.
    #[must_use]
    pub fn new(capacity: usize, limit: usize) -> Self {
        Self {
            waiting: VecDeque::with_capacity(capacity),
            capacity,
            limit,
            leases: Arc::new(()),
        }
    }

    /// Number of keys waiting to be checked, excluding active work.
    #[must_use]
    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    /// True if no keys remain in the waiting list.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Outstanding jobs including replies held by the reducer.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        Arc::strong_count(&self.leases) - 1
    }

    /// Adjust concurrency. Existing loads finish even if the limit falls.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// Remove waiting keys that are no longer near the viewport.
    pub fn retain(&mut self, keep: impl FnMut(&K) -> bool) {
        self.waiting.retain(keep);
    }

    /// Queue once. Returns `Ok(false)` for an existing waiting key and
    /// gives the key back on overflow. The duplicate check scans just the
    /// bounded waiting window. At dispatch the cache also shares live reads.
    pub fn enqueue(&mut self, key: K) -> Result<bool, K>
    where
        K: PartialEq,
    {
        if self.waiting.contains(&key) {
            return Ok(false);
        }
        if self.waiting.len() >= self.capacity {
            return Err(key);
        }
        self.waiting.push_back(key);
        Ok(true)
    }
}

impl<K: Clone + Eq + Hash> PrefetchQueue<K> {
    /// Start the next stale or missing load. Dispatch with [`Request::perform`]
    /// or [`Request::retrying`]. Call again after applying replies. A full
    /// cache returns [`Busy`] and leaves the front key available to retry.
    pub fn request<V, E>(
        &mut self,
        cache: &mut ResourceCache<K, V, E>,
        now: Instant,
    ) -> Result<Option<Request<K>>, Busy> {
        if self.in_flight() >= self.limit {
            return Ok(None);
        }
        while let Some(key) = self.waiting.front() {
            let work = cache.request_ref(key, now, Fetch::IfStale)?;
            self.waiting.pop_front();
            if let Some(mut job) = work {
                job.prefetch = Some(self.leases.clone());
                return Ok(Some(job));
            }
        }
        Ok(None)
    }
}
