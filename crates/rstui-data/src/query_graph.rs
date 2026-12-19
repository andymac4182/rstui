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
    ready: VecDeque<usize>,
    online: bool,
    limit: usize,
    leases: Arc<()>,
}

impl<K: Eq + Hash + Clone, V, E> QueryGraph<K, V, E> {
    /// Define all keys and directed `(input, dependent)` edges. Duplicate
    /// edges are harmless. Set capacity at least as large as the key set.
    /// The default concurrency limit is the number of keys.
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
            cache: ResourceCache::new(policy),
            index,
            limit: nodes.len(),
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
        for node in &mut self.nodes {
            node.watched = false;
        }
        for key in keys {
            self.nodes[self.index[key]].watched = true;
        }
        self.revalidate(now);
        Ok(())
    }
    /// Mark one key and all descendants stale. Reject late replies and
    /// enqueue the watched portion of the affected subgraph.
    pub fn invalidate(&mut self, key: &K, now: Instant) -> bool {
        let Some(&i) = self.index.get(key) else {
            return false;
        };
        self.nodes[i].invalid = true;
        self.plan(now, None, false);
        true
    }
    /// Supply a live update, replace an in-flight read, and invalidate
    /// descendants. Use only for values whose inputs are already satisfied.
    pub fn insert(&mut self, key: K, value: V, now: Instant) -> Result<(), QueryGraphError> {
        let i = *self.index.get(&key).ok_or(QueryGraphError::Unknown)?;
        for &p in &self.nodes[i].parents {
            let parent = &self.nodes[p];
            if parent.step != QueryStep::Ready
                && (parent.step != QueryStep::Idle || self.cache.read(&parent.key, now).stale)
            {
                return Err(QueryGraphError::Inputs);
            }
        }
        self.cache
            .insert(key, value, now)
            .map_err(|_| QueryGraphError::Capacity)?;
        for n in 0..self.nodes[i].children.len() {
            let j = self.nodes[i].children[n];
            self.nodes[j].invalid = true;
        }
        self.plan(now, Some(i), false);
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
        self.plan(now, None, true)
    }

    fn plan(&mut self, now: Instant, inserted: Option<usize>, recheck: bool) {
        self.ready.clear();
        for n in &mut self.nodes {
            n.needed = n.watched
        }
        for &i in self.order.iter().rev() {
            if self.nodes[i].needed {
                for n in 0..self.nodes[i].parents.len() {
                    let j = self.nodes[i].parents[n];
                    self.nodes[j].needed = true;
                }
            }
        }
        // The invalid flag flows from a changed input to all descendants,
        // even if the descendant was hidden when its input changed.
        for &i in &self.order {
            let node = &self.nodes[i];
            let invalid = node.invalid || node.parents.iter().any(|&p| self.nodes[p].invalid);
            let waiting = node
                .parents
                .iter()
                .filter(|&&p| self.nodes[p].step != QueryStep::Ready)
                .count();
            let node = &mut self.nodes[i];
            if invalid {
                self.cache.invalidate(&node.key)
            }
            node.invalid = invalid;
            if !node.needed {
                if node.step == QueryStep::Loading {
                    self.cache.cancel(&node.key);
                }
                node.step = QueryStep::Idle;
                continue;
            }
            let resource = self.cache.read(&node.key, now);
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
        for n in &mut self.nodes {
            n.invalid = false
        }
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
        let mut job = self
            .cache
            .request_ref(&node.key, now, Fetch::Refresh)
            .ok()??;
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
        let resource = self.cache.read(&self.nodes[i].key, now);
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
                }
            }
        }
        true
    }
}
