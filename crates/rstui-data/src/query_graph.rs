//! Dependency-aware loading for resources with stable keys.
//!
//! ```
//! use rstui_data::{CachePolicy, QueryGraph};
//! use std::time::Instant;
//! let now = Instant::now();
//! // Edges go from input to consumer. Independent branches can run in parallel.
//! let mut graph = QueryGraph::<_, u32, ()>::new(CachePolicy::default(),
//!     ["account", "channels", "mentions"],
//!     [("account", "channels"), ("account", "mentions")])?;
//! graph.watch(&["channels", "mentions"], now)?;
//! let first = graph.request(now).unwrap();
//! assert_eq!(*first.key(), "account");
//! assert!(graph.request(now).is_none());
//! assert!(graph.apply(first.finish(Ok(17)), now));
//! let left = graph.request(now).unwrap();
//! let right = graph.request(now).unwrap();
//! assert_eq!(graph.cache().read(&"account", now).value, Some(&17));
//! assert!(graph.apply(left.finish(Ok(12)), now));
//! assert!(graph.apply(right.finish(Ok(3)), now));
//! assert!(graph.invalidate(&"account", now));
//! assert!(graph.cache().read(&"channels", now).stale);
//! # Ok::<(),rstui_data::QueryGraphError>(())
//! ```

use crate::resource::Observed;
use crate::{CachePolicy, Fetch, Reply, Request, ResourceCache};
use std::{
    collections::{HashMap, VecDeque},
    fmt,
    hash::Hash,
    sync::Arc,
    time::Instant,
};

/// Invalid graph definition or unknown key. Construction checks every edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryGraphError {
    /// Every key needs a cache slot so dependencies cannot evict one another.
    Capacity,
    /// Two declared resources share a key.
    Duplicate,
    /// An input has no current result for this update.
    Inputs,
    /// A referenced key is missing.
    Unknown,
    /// A resource depends on itself, directly or transitively.
    Cycle,
}
impl fmt::Display for QueryGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Capacity => "more query keys than cache slots",
            Self::Inputs => "query inputs are not ready",
            Self::Duplicate => "duplicate query key",
            Self::Unknown => "unregistered query key",
            Self::Cycle => "cycle in query dependencies",
        })
    }
}
impl std::error::Error for QueryGraphError {}

/// Loading progress for a key in the current selection. A stale value
/// retained by the cache may be displayed in any state.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum QueryStep {
    /// No watched query currently requires this key.
    #[default]
    Idle,
    /// Depends on at least one pending or failed resource.
    Waiting,
    /// Eligible for the next online worker slot.
    Queued,
    /// A worker owns this request.
    Loading,
    /// A usable result for this round, regardless of the next freshness check.
    Ready,
    /// The latest read failed. Check the cache for details.
    Failed,
}

#[derive(Debug)]
struct Node<K> {
    key: K,
    parents: Vec<usize>,
    children: Vec<usize>,
    rank: usize,
    slot: Option<usize>,
    watched: bool,
    needed: bool,
    invalid: bool,
    step: QueryStep,
    waiting: usize,
}

/// A finite directed acyclic graph for one screen or a group of related
/// queries. Use an enum for different response shapes. The graph owns a
/// bounded [`ResourceCache`] and exposes it read-only. Reuse [`Request::perform`]
/// and [`Request::retrying`] for transport. A request never starts until
/// its parents have current, successful values. Failures block descendants
/// until a new refresh. Switching targets cancels only unneeded reads.
#[derive(Debug)]
pub struct QueryGraph<K, V, E = crate::DataError> {
    cache: ResourceCache<K, V, E>,
    index: HashMap<K, usize>,
    nodes: Vec<Node<K>>,
    order: Vec<usize>,
    active: Vec<usize>,
    affected: Vec<usize>,
    ready: VecDeque<usize>,
    ready_unordered: bool,
    online: bool,
    limit: usize,
    leases: Arc<()>,
}

impl<K: Eq + Hash + Clone, V, E> QueryGraph<K, V, E> {
    /// Define all keys and directed `(input, dependent)` edges. Duplicate
    /// edges are harmless. Set capacity at least as large as the key set.
    /// The default concurrency limit is the number of keys. Construction
    /// reserves a cache entry for each registered key, including hidden
    /// queries. Large values can be stored behind a pointer.
    pub fn new(
        policy: CachePolicy,
        keys: impl IntoIterator<Item = K>,
        edges: impl IntoIterator<Item = (K, K)>,
    ) -> Result<Self, QueryGraphError> {
        let mut index = HashMap::new();
        let mut nodes = Vec::new();
        for key in keys {
            if index.insert(key.clone(), nodes.len()).is_some() {
                return Err(QueryGraphError::Duplicate);
            }
            if nodes.len() >= policy.capacity {
                return Err(QueryGraphError::Capacity);
            }
            nodes.push(Node {
                key,
                parents: Vec::new(),
                children: Vec::new(),
                rank: 0,
                slot: None,
                watched: false,
                needed: false,
                invalid: false,
                step: QueryStep::Idle,
                waiting: 0,
            });
        }
        for (a, b) in edges {
            let i = *index.get(&a).ok_or(QueryGraphError::Unknown)?;
            let j = *index.get(&b).ok_or(QueryGraphError::Unknown)?;
            nodes[i].children.push(j);
        }
        // Sort by registration order and deduplicate before counting
        // incoming edges. Kahn's traversal also handles deep chains.
        for i in 0..nodes.len() {
            nodes[i].children.sort_unstable();
            nodes[i].children.dedup();
            for n in 0..nodes[i].children.len() {
                let j = nodes[i].children[n];
                nodes[j].parents.push(i);
            }
        }
        let mut ready = VecDeque::with_capacity(nodes.len());
        let mut order = Vec::with_capacity(nodes.len());
        for (i, node) in nodes.iter_mut().enumerate() {
            node.waiting = node.parents.len();
            if node.waiting == 0 {
                ready.push_back(i)
            }
        }
        while let Some(i) = ready.pop_front() {
            nodes[i].rank = order.len();
            order.push(i);
            for n in 0..nodes[i].children.len() {
                let j = nodes[i].children[n];
                nodes[j].waiting -= 1;
                if nodes[j].waiting == 0 {
                    ready.push_back(j)
                }
            }
        }
        if order.len() != nodes.len() {
            return Err(QueryGraphError::Cycle);
        }
        Ok(Self {
            cache: ResourceCache::for_graph(policy, nodes.len()),
            index,
            limit: nodes.len(),
            active: Vec::with_capacity(nodes.len()),
            affected: Vec::with_capacity(nodes.len()),
            ready_unordered: false,
            nodes,
            order,
            ready,
            online: true,
            leases: Arc::new(()),
        })
    }
    /// Borrow data and inspect the cache without changing recency or scheduling.
    #[must_use]
    pub fn cache(&self) -> &ResourceCache<K, V, E> {
        &self.cache
    }
    /// Current scheduling state, distinct from displayable cache data.
    #[must_use]
    pub fn step(&self, key: &K) -> Option<QueryStep> {
        self.index.get(key).map(|&i| self.nodes[i].step)
    }
    /// Iterate in registration order with the explicit watch flag and state.
    pub fn inspect(&self) -> impl ExactSizeIterator<Item = (&K, bool, QueryStep)> {
        self.nodes.iter().map(|n| (&n.key, n.watched, n.step))
    }
    /// Direct input keys. An unknown key has no inputs. Reading the
    /// count does not traverse the dependency edges.
    pub fn inputs(&self, key: &K) -> impl ExactSizeIterator<Item = &K> {
        let parents = self
            .index
            .get(key)
            .map_or(&[][..], |&i| self.nodes[i].parents.as_slice());
        parents.iter().map(|&p| &self.nodes[p].key)
    }
    /// Whether new requests can start when worker slots are free.
    #[must_use]
    pub fn online(&self) -> bool {
        self.online
    }
    /// Queries waiting for an online worker slot, excluding queries
    /// that still need a successful dependency.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.ready.len()
    }
    /// Worker slots available to this graph, including occupied slots.
    #[must_use]
    pub fn limit(&self) -> usize {
        self.limit
    }
    /// Outstanding requests including cancelled jobs and queued replies.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        Arc::strong_count(&self.leases) - 1
    }
    /// Prepare cancellation storage for concurrent requests without changing
    /// the concurrency limit. One serial request is prepared at construction
    /// for a non-empty graph. See [`ResourceCache::reserve_requests`].
    pub fn reserve_requests(&mut self, count: usize) {
        self.cache.reserve_requests(count.min(self.nodes.len()));
    }

    /// Lower or raise the worker limit. Zero pauses new requests.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit
    }
    /// Pause new work when offline. Recheck watched dependencies on reconnect.
    /// Existing jobs can finish and their replies should still be delivered.
    pub fn set_online(&mut self, online: bool, now: Instant) {
        if self.online == online {
            return;
        }
        self.online = online;
        if online {
            self.revalidate(now)
        }
    }
    /// Replace the set of desired query results and check their freshness.
    /// Unknown keys reject the whole change. An empty slice stops observing.
    pub fn watch(&mut self, keys: &[K], now: Instant) -> Result<(), QueryGraphError> {
        if keys.iter().any(|k| !self.index.contains_key(k)) {
            return Err(QueryGraphError::Unknown);
        }
        // A channel switch often changes just a few keys out of thousands.
        // Walk their inputs instead of clearing every subscription.
        for &i in &self.active {
            self.nodes[i].watched = false;
            self.nodes[i].needed = false;
        }
        self.affected.clear();
        for key in keys {
            let i = self.index[key];
            self.nodes[i].watched = true;
            self.include(i);
        }
        let mut next = 0;
        while next < self.affected.len() {
            if self.affected.len() > self.nodes.len() / 4 {
                self.select_all_inputs(now);
                return Ok(());
            }
            let i = self.affected[next];
            next += 1;
            for n in 0..self.nodes[i].parents.len() {
                self.include(self.nodes[i].parents[n]);
            }
        }
        for k in 0..self.active.len() {
            let i = self.active[k];
            if !self.nodes[i].needed {
                self.deactivate(i);
            }
        }
        self.affected.sort_unstable_by_key(|&i| self.nodes[i].rank);
        std::mem::swap(&mut self.affected, &mut self.active);
        self.revalidate(now);
        Ok(())
    }

    fn include(&mut self, i: usize) {
        if !self.nodes[i].needed {
            self.nodes[i].needed = true;
            self.affected.push(i);
        }
    }

    fn deactivate(&mut self, i: usize) {
        let node = &mut self.nodes[i];
        if node.step == QueryStep::Loading {
            self.cache.cancel(&node.key);
        }
        node.step = QueryStep::Idle;
    }

    // Large selections can use the existing topological order directly.
    fn select_all_inputs(&mut self, now: Instant) {
        self.active.clear();
        for n in &mut self.nodes {
            n.needed = n.watched;
        }
        for &i in self.order.iter().rev() {
            if self.nodes[i].needed {
                self.active.push(i);
                for n in 0..self.nodes[i].parents.len() {
                    let j = self.nodes[i].parents[n];
                    self.nodes[j].needed = true;
                }
            }
        }
        self.active.reverse();
        self.plan(now, None, true);
    }

    /// Mark one key and all descendants stale. Reject late replies and
    /// enqueue the watched portion of the affected subgraph.
    pub fn invalidate(&mut self, key: &K, now: Instant) -> bool {
        let Some(&i) = self.index.get(key) else {
            return false;
        };
        self.change(i, now, false);
        true
    }
    /// Supply a live update, replace an in-flight read, and invalidate
    /// descendants. Use only for values whose inputs are already satisfied.
    pub fn insert(&mut self, key: K, value: V, now: Instant) -> Result<(), QueryGraphError> {
        let i = *self.index.get(&key).ok_or(QueryGraphError::Unknown)?;
        for &p in &self.nodes[i].parents {
            let parent = &self.nodes[p];
            if parent.step != QueryStep::Ready
                && (parent.step != QueryStep::Idle
                    || self
                        .cache
                        .read_observed(&parent.key, parent.slot, now)
                        .stale)
            {
                return Err(QueryGraphError::Inputs);
            }
        }
        self.cache
            .insert(key, value, now)
            .map_err(|_| QueryGraphError::Capacity)?;
        // Updating an already resolved leaf cannot enable or cancel work.
        // Keep the same queue priority as a full plan after worker releases.
        if self.nodes[i].children.is_empty()
            && matches!(self.nodes[i].step, QueryStep::Idle | QueryStep::Ready)
            && (!self.ready_unordered || self.ready.len() <= 1)
        {
            return Ok(());
        }
        self.change(i, now, true);
        Ok(())
    }

    /// Restore registered cached values as stale display data. Unknown keys,
    /// existing entries and pending jobs are left alone.
    pub fn restore(&mut self, values: impl IntoIterator<Item = (K, V)>, now: Instant) -> usize {
        self.cache.restore(
            values
                .into_iter()
                .filter(|(k, _)| self.index.contains_key(k)),
            now,
        )
    }
    /// Load only registered queries from a scoped snapshot. Show these
    /// values as stale while dependencies are checked again. Never satisfy
    /// a dependent request from an unverified combination of saved inputs.
    /// Existing jobs, values and failures are preserved.
    pub fn hydrate(
        &mut self,
        snapshot: crate::CacheSnapshot<K, V>,
        scope: &str,
        at: crate::CacheTime,
        max_age: std::time::Duration,
    ) -> crate::Hydration {
        self.cache.hydrate_where(
            snapshot,
            scope,
            at,
            max_age,
            |k| self.index.contains_key(k),
            true,
        )
    }

    /// Recheck watched keys, retrying failed queries. This is the place
    /// for an app's timer or focus event. Finishing a dependency does not
    /// start a new freshness check, even for a zero TTL.
    pub fn revalidate(&mut self, now: Instant) {
        if self.active.len() > self.nodes.len() / 4 {
            self.plan(now, None, true);
            return;
        }

        self.ready.clear();
        self.ready_unordered = false;
        self.affected.clear();
        for n in 0..self.active.len() {
            let i = self.active[n];
            self.plan_one(i, now, None, true);
            if self.nodes[i].invalid {
                self.affected.push(i);
            }
        }
        // Active descendants have already seen their parents' state. A
        // stale input also invalidates cached results on hidden screens.
        // None of their descendants can be active by definition.
        let mut next = 0;
        while next < self.affected.len() {
            let i = self.affected[next];
            next += 1;
            for n in 0..self.nodes[i].children.len() {
                let j = self.nodes[i].children[n];
                let child = &mut self.nodes[j];
                if !child.invalid {
                    debug_assert!(!child.needed);
                    self.cache.invalidate(&child.key);
                    child.invalid = true;
                    self.affected.push(j);
                }
            }
        }
        for &i in &self.affected {
            self.nodes[i].invalid = false;
        }
    }

    // A single write leaves the subscription set unchanged. Mark the
    // dependent subgraph once, including hidden descendants. Reuse the
    // invalid bits as visit marks, even when two paths meet in a diamond.
    fn change(&mut self, root: usize, now: Instant, supplied: bool) {
        let inserted = supplied.then_some(root);
        self.affected.clear();
        self.affected.push(root);
        self.nodes[root].invalid = !supplied;
        let mut next = 0;
        while next < self.affected.len() {
            let i = self.affected[next];
            next += 1;
            for n in 0..self.nodes[i].children.len() {
                let j = self.nodes[i].children[n];
                if !self.nodes[j].invalid {
                    self.nodes[j].invalid = true;
                    self.affected.push(j);
                }
            }
            // For a broad change use the existing linear pass instead of
            // sorting the whole graph. All direct children have been marked.
            if self.affected.len() > self.nodes.len() / 4 {
                self.plan(now, inserted, false);
                return;
            }
        }

        // Preserve the same parent-before-child order as a complete plan.
        // Supplied values replace any queued read of the root itself.
        if self
            .affected
            .iter()
            .any(|&i| self.nodes[i].step == QueryStep::Queued)
        {
            self.ready.retain(|&i| i != root && !self.nodes[i].invalid);
        }
        self.affected.sort_unstable_by_key(|&i| self.nodes[i].rank);
        let queued = self.ready.len();
        for n in 0..self.affected.len() {
            self.plan_one(self.affected[n], now, inserted, false);
        }
        for &i in &self.affected {
            self.nodes[i].invalid = false;
        }
        // Worker completions append in arrival order. Replanning restores
        // the same topological priority for unrelated jobs too.
        if queued != 0 && (self.ready_unordered || self.ready.len() != queued) {
            self.ready
                .make_contiguous()
                .sort_unstable_by_key(|&i| self.nodes[i].rank);
        }
        self.ready_unordered = false;
    }

    fn plan(&mut self, now: Instant, inserted: Option<usize>, recheck: bool) {
        self.ready_unordered = false;
        self.ready.clear();
        // The invalid flag flows from a changed input to all descendants,
        // even if the descendant was hidden when its input changed.
        for n in 0..self.order.len() {
            self.plan_one(self.order[n], now, inserted, recheck);
        }
        for n in &mut self.nodes {
            n.invalid = false
        }
    }

    #[inline]
    fn plan_one(&mut self, i: usize, now: Instant, inserted: Option<usize>, recheck: bool) {
        let node = &self.nodes[i];
        let mut invalid = node.invalid;
        let mut waiting = 0;
        for &p in &node.parents {
            let parent = &self.nodes[p];
            invalid |= parent.invalid;
            waiting += usize::from(parent.step != QueryStep::Ready);
        }
        let node = &mut self.nodes[i];
        if invalid {
            self.cache.invalidate(&node.key)
        }
        node.invalid = invalid;
        if !node.needed {
            self.deactivate(i);
            return;
        }
        let resource = self.cache.read_observed(&node.key, node.slot, now);
        let changed = invalid
            || matches!(node.step, QueryStep::Queued | QueryStep::Waiting)
            || (recheck && resource.stale);
        let ready = resource.value.is_some()
            && resource.error.is_none()
            && (!changed || inserted == Some(i));
        node.waiting = waiting;
        node.step = if waiting > 0 {
            QueryStep::Waiting
        } else if resource.pending {
            QueryStep::Loading
        } else if !changed && resource.error.is_some() {
            QueryStep::Failed
        } else if ready {
            QueryStep::Ready
        } else {
            self.ready.push_back(i);
            QueryStep::Queued
        };
        // Queued inputs must invalidate downstream reads before launch.
        node.invalid = node.step != QueryStep::Ready;
    }

    /// Start the next runnable job, in registration order among siblings.
    /// Drain until this returns none, then dispatch each job and call
    /// [`Self::apply`] for every completion, including cancelled requests.
    #[must_use]
    pub fn request(&mut self, now: Instant) -> Option<Request<K>> {
        if !self.online || self.in_flight() >= self.limit {
            return None;
        }
        let &i = self.ready.front()?;
        let node = &mut self.nodes[i];
        // Only registered keys can be loaded and the cache fits all of
        // them. The scheduler has exclusive access to writes and reads.
        let Observed::Accepted(Some(mut job)) = self
            .cache
            .observe(&node.key, &mut node.slot, now, Fetch::Refresh)
            .ok()?
        else {
            return None;
        };
        job.prefetch = Some(self.leases.clone());
        self.ready.pop_front();
        node.step = QueryStep::Loading;
        Some(job)
    }
    /// Accept a current job exactly once. A successful completion releases
    /// only its direct dependents, in time proportional to that edge list.
    /// A failed completion leaves downstream work waiting until retried.
    pub fn apply(&mut self, reply: Reply<K, V, E>, now: Instant) -> bool {
        let Some(&i) = self.index.get(reply.key()) else {
            return false;
        };
        if !self.cache.apply(reply, now) {
            return false;
        }
        let resource = self
            .cache
            .read_observed(&self.nodes[i].key, self.nodes[i].slot, now);
        if resource.value.is_none() || resource.error.is_some() {
            self.nodes[i].step = QueryStep::Failed;
            return true;
        }
        self.nodes[i].step = QueryStep::Ready;
        for n in 0..self.nodes[i].children.len() {
            let j = self.nodes[i].children[n];
            let child = &mut self.nodes[j];
            if child.step == QueryStep::Waiting {
                child.waiting -= 1;
                if child.waiting == 0 {
                    child.step = QueryStep::Queued;
                    self.ready.push_back(j);
                    self.ready_unordered = true;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
