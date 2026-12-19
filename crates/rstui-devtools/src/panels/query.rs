use crate::{InspectorFields, InspectorPanel, InspectorRow};
use rstui_data::{QueryGraph, QueryStep, Reachability, Resource, ResourceCache};
use std::{hash::Hash, time::Instant};

enum Keys<'a, K, V, E> {
    Graph(&'a QueryGraph<K, V, E>),
    List(&'a [K]),
}

/// Status and timing for visible keys, including dependencies that have
/// not loaded yet. No payloads or error text are printed. A key appears
/// only if the app supplies a safe label.
///
/// ```
/// use rstui_data::{CachePolicy, QueryGraph};
/// use rstui_devtools::{InspectorPanel, panels::QueryPanel};
/// use std::time::Instant;
///
/// let now = Instant::now();
/// let mut graph = QueryGraph::<_, u64>::new(CachePolicy::default(),
///     ["account", "messages"], [("account", "messages")])?;
/// graph.watch(&["messages"], now)?;
/// let queries = QueryPanel::graph(&graph, now).labels(|key| key);
/// let panels: &[&dyn InspectorPanel] = &[&queries];
/// assert_eq!(panels[0].len(), 2);
/// assert_eq!(graph.queued(), 1);
/// # Ok::<(), rstui_data::QueryGraphError>(())
/// ```
pub struct QueryPanel<'a, K, V, E = rstui_data::DataError> {
    keys: Keys<'a, K, V, E>,
    cache: &'a ResourceCache<K, V, E>,
    label: Option<fn(&K) -> &str>,
    connection: Option<&'a Reachability>,
    now: Instant,
}

impl<'a, K: Eq + Hash + Clone, V, E> QueryPanel<'a, K, V, E> {
    /// Inspect a scheduler in registration order. Includes watch state,
    /// input count, ready queue depth and occupied worker slots.
    #[must_use]
    pub fn graph(graph: &'a QueryGraph<K, V, E>, now: Instant) -> Self {
        Self {
            keys: Keys::Graph(graph),
            cache: graph.cache(),
            label: None,
            connection: None,
            now,
        }
    }

    /// Inspect a cache without a scheduler. Keep the supplied keys in
    /// stable order across draws, including when evicting a cached value.
    /// Each visible row makes one lookup, independent of the scroll offset.
    #[must_use]
    pub fn cache(cache: &'a ResourceCache<K, V, E>, keys: &'a [K], now: Instant) -> Self {
        Self {
            keys: Keys::List(keys),
            cache,
            label: None,
            connection: None,
            now,
        }
    }

    /// Show transport health separately from the scheduler's online
    /// switch. This never starts a probe or changes a deadline.
    #[must_use]
    pub fn connection(mut self, health: &'a Reachability) -> Self {
        self.connection = Some(health);
        self
    }

    /// Display an application-defined name alongside the registration
    /// index. Prefer a query kind over a URL or user-specific key.
    #[must_use]
    pub fn labels(mut self, f: fn(&K) -> &str) -> Self {
        self.label = Some(f);
        self
    }

    fn entry(&self, index: usize) -> (&K, Option<(bool, QueryStep)>) {
        match self.keys {
            Keys::Graph(graph) => {
                let (key, watched, step) = graph.inspect().nth(index).expect("valid query index");
                (key, Some((watched, step)))
            }
            Keys::List(keys) => (&keys[index], None),
        }
    }
}

fn status<V, E>(r: &Resource<'_, V, E>) -> &'static str {
    if r.saving {
        "saving"
    } else if r.loading() {
        "loading"
    } else if r.refreshing() {
        "refreshing"
    } else if r.error.is_some() {
        "failed"
    } else if r.value.is_none() {
        "empty"
    } else if r.stale {
        "stale"
    } else {
        "fresh"
    }
}

impl<K: Eq + Hash + Clone, V, E> InspectorPanel for QueryPanel<'_, K, V, E> {
    fn title(&self) -> &str {
        "Queries"
    }
    fn len(&self) -> usize {
        match self.keys {
            Keys::Graph(graph) => graph.inspect().len(),
            Keys::List(keys) => keys.len(),
        }
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let (key, entry) = self.entry(index);
        row.write(format_args!("#{index} "));
        if let Some((watched, step)) = entry {
            let marker = if watched { "*" } else { " " };
            row.write(format_args!("{marker}{step:?}  "));
        }
        row.write(status(&self.cache.read(key, self.now)));
        if let Some(label) = self.label {
            row.write(format_args!("  {}", label(key)));
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let (key, entry) = self.entry(index);
        fields.field("Index", index);
        if let Some(label) = self.label {
            fields.field("Name", label(key));
        }
        if let (Keys::Graph(graph), Some((watched, step))) = (&self.keys, entry) {
            fields.field("Step", format_args!("{step:?}"));
            fields.field("Watched", watched);
            fields.field("Inputs", graph.inputs(key).len());
            fields.field("Online", graph.online());
            fields.field("Queued", graph.queued());
            fields.field("In flight", graph.in_flight());
            fields.field("Worker limit", graph.limit());
        }
        if let Some(health) = self.connection {
            fields.field("Transport", format_args!("{:?}", health.state()));
            fields.field("Failures", health.failures());
            if let Some(deadline) = health.deadline() {
                let ms = deadline.saturating_duration_since(self.now).as_millis();
                fields.field("Probe due", format_args!("{ms} ms"));
            }
        }
        if let Some(info) = self.cache.info(key, self.now) {
            fields.field("State", status(&info.resource));
            fields.field("Has data", info.resource.value.is_some());
            fields.field("Has error", info.resource.error.is_some());
            fields.field("Stale", info.resource.stale);
            if let Some(age) = info.age {
                fields.field("Age", format_args!("{} ms", age.as_millis()));
            }
            fields.field("Idle", format_args!("{} ms", info.idle.as_millis()));
        } else {
            fields.field("State", "not cached");
        }
        let stats = self.cache.stats();
        fields.field("Cache entries", self.cache.len());
        fields.field("Fresh hits", stats.hits);
        fields.field("Loads", stats.loads);
        fields.field("Coalesced", stats.shared);
        fields.field("Late replies", stats.discarded);
        fields.field("Evicted", stats.evictions);
    }
}
