//! Translate screen visibility, network availability and timer events
//! into deduplicated requests. The app owns the observer and the cache.
//!
//! ```
//! use rstui_data::{CachePolicy, QueryObserver, ResourceCache};
//! use std::time::{Duration, Instant};
//! let mut cache = ResourceCache::<u32, String>::new(CachePolicy::default());
//! let mut watch = QueryObserver::new(7).every(Duration::from_secs(60));
//! let now = Instant::now();
//! let first = watch.request(&mut cache, now).unwrap().unwrap();
//! assert!(cache.apply(first.finish(Ok("current".into())), now));
//! assert_eq!(watch.read(&cache, now).value.map(String::as_str), Some("current"));
//! watch.set_focused(false);
//! assert_eq!(watch.tick_rate(), None);
//! watch.set_focused(true);
//! assert!(watch.request(&mut cache, now).unwrap().is_none()); // still fresh
//! watch.tick();
//! assert!(watch.request(&mut cache, now).unwrap().is_some());
//! ```

use crate::{Busy, Fetch, Request, Resource, ResourceCache, resource::Observed};
use std::{
    hash::Hash,
    time::{Duration, Instant},
};

/// One active resource. Mount, focus, resuming a dependency and reconnect
/// check freshness. An explicit refresh or interval tick can also refresh
/// a fresh value. Multiple triggers coalesce. No timers or threads are
/// created here. Use [`Self::tick_rate`] in the app's timer subscription.
///
/// After a trigger, call [`Self::request`] in the reducer and pass work to
/// the usual [`Request::perform`] or [`Request::retrying`] path. Recheck
/// after applying pending results. A hidden view does not cancel shared
/// work that may still be needed elsewhere.
#[derive(Debug, Clone)]
pub struct QueryObserver<K> {
    key: K,
    slot: Option<usize>,
    period: Option<Duration>,
    enabled: bool,
    focused: bool,
    online: bool,
    pending: Option<Fetch>,
}

impl<K> QueryObserver<K> {
    /// Observe this key, requesting an initial load if stale.
    pub fn new(key: K) -> Self {
        Self {
            key,
            slot: None,
            period: None,
            enabled: true,
            focused: true,
            online: true,
            pending: Some(Fetch::IfStale),
        }
    }

    /// Request periodic refresh. Zero disables the timer.
    #[must_use]
    pub fn every(mut self, period: Duration) -> Self {
        self.period = (!period.is_zero()).then_some(period);
        self
    }

    /// Identity of the observed resource.
    pub fn key(&self) -> &K {
        &self.key
    }

    /// Switch parameters or views. The previous entry keeps its own lifetime.
    pub fn select(&mut self, key: K)
    where
        K: PartialEq,
    {
        if key != self.key {
            self.key = key;
            self.slot = None;
            self.pending = Some(Fetch::IfStale);
        }
    }

    /// Disable while a required parent value is missing, a form is being
    /// edited or this route is inactive. Resume with a freshness check.
    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled && !self.enabled {
            self.pending.get_or_insert(Fetch::IfStale);
        }
        self.enabled = enabled;
    }

    /// Map terminal focus changes here.
    pub fn set_focused(&mut self, focused: bool) {
        if focused && !self.focused {
            self.pending.get_or_insert(Fetch::IfStale);
        }
        self.focused = focused;
    }

    /// Apply a reachability change from the caller's transport.
    pub fn set_online(&mut self, online: bool) {
        if online && !self.online {
            self.pending.get_or_insert(Fetch::IfStale);
        }
        self.online = online;
    }

    /// Whether the observer can start work.
    #[must_use]
    pub fn active(&self) -> bool {
        self.enabled && self.focused && self.online
    }

    /// Current subscription interval. Returns none while inactive.
    #[must_use]
    pub fn tick_rate(&self) -> Option<Duration> {
        if self.active() { self.period } else { None }
    }

    /// Notify this observer of one interval tick. Ignore late timer events
    /// while hidden or offline, with no catch-up burst on resume.
    pub fn tick(&mut self) {
        if self.tick_rate().is_some() {
            self.refresh();
        }
    }

    /// Queue a refresh, even when offline. A subsequent focus event does
    /// not downgrade a requested refresh to a freshness check.
    pub fn refresh(&mut self) {
        self.pending = Some(Fetch::Refresh);
    }
}

impl<K: Clone + Eq + Hash> QueryObserver<K> {
    /// Read the latest value without touching the eviction order. After a
    /// request, repeated draws can reuse the position of the observed key.
    /// A moved or absent key falls back to a normal lookup. No value or
    /// error is copied into the observer.
    #[inline]
    #[must_use]
    pub fn read<'a, V, E>(
        &self,
        cache: &'a ResourceCache<K, V, E>,
        now: Instant,
    ) -> Resource<'a, V, E> {
        cache.read_observed(&self.key, self.slot, now)
    }

    /// Consume pending triggers only when able to make progress. An active
    /// read is shared. A write or full cache defers this trigger until the
    /// next call. An idle call does not clone the key or access the cache.
    pub fn request<V, E>(
        &mut self,
        cache: &mut ResourceCache<K, V, E>,
        now: Instant,
    ) -> Result<Option<Request<K>>, Busy> {
        let Some(mode) = self.pending else {
            return Ok(None);
        };
        if !self.active() {
            return Ok(None);
        }
        match cache.observe(&self.key, &mut self.slot, now, mode)? {
            Observed::Deferred => Ok(None),
            Observed::Accepted(work) => {
                self.pending = None;
                Ok(work)
            }
        }
    }
}
