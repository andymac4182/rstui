use super::{Collection, Revision};
use std::{borrow::Borrow, collections::HashMap, hash::Hash, mem};

/// Exact count and signed sum of records in a group. An `i128` sum has
/// room for every `i64` in an addressable collection, including negative
/// deltas, durations, balances and fixed-point quantities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    /// Contributing records.
    pub count: usize,
    /// Sum of their values, before any rounding.
    pub sum: i128,
}

impl Totals {
    /// Average as a floating point value. Empty groups have no mean.
    #[must_use]
    pub fn mean(self) -> Option<f64> {
        (self.count != 0).then(|| self.sum as f64 / self.count as f64)
    }
}

/// Incrementally aggregate filtered records by key.
///
/// Call [`Collection::track_changes`] before the first batch, then refresh
/// after each batch. Repeated edits to one record run the classifier once.
/// Reordering, removing, replacing the source, or falling behind the change
/// log triggers a full rebuild. Storage is one contribution per input row
/// plus a hash table of currently populated groups. Prefer compact keys.
///
/// ```
/// use rstui_data::{Collection, GroupTotals};
/// let mut orders = Collection::default();
/// orders.track_changes(32);
/// orders.insert(1, ("EUR", 270, true));
/// orders.insert(2, ("EUR", 100, false));
/// let mut sales = GroupTotals::default();
/// sales.refresh(&orders, |_, &(currency, cents, paid)| paid.then_some((currency, cents)));
/// let eur = sales.get(&orders, "EUR").unwrap();
/// assert_eq!((eur.count, eur.sum), (1, 270));
/// ```
#[derive(Debug)]
pub struct GroupTotals<G> {
    source: Option<Revision>,
    contributions: Vec<Option<(G, i64)>>,
    groups: HashMap<G, Totals>,
    pending: Vec<usize>,
}

impl<G> Default for GroupTotals<G> {
    fn default() -> Self {
        Self {
            source: None,
            contributions: Vec::new(),
            groups: HashMap::new(),
            pending: Vec::new(),
        }
    }
}

impl<G: Eq + Hash + Clone> GroupTotals<G> {
    /// Refresh from the current rows. Return the number of distinct source
    /// rows classified. A classifier returns `None` to omit a row.
    pub fn refresh<K, V>(
        &mut self,
        source: &Collection<K, V>,
        mut classify: impl FnMut(&K, &V) -> Option<(G, i64)>,
    ) -> usize {
        if self.current(source) {
            return 0;
        }
        let edits = self
            .source
            .take()
            .and_then(|old| source.changes_since(&old));
        self.pending.clear();
        let count = if let Some(edits) = edits {
            self.pending.extend(edits);
            self.pending.sort_unstable();
            self.pending.dedup();
            self.contributions.resize_with(source.len(), || None);
            for &i in &self.pending {
                let (key, value) = &source.rows[i];
                let next = classify(key, value);
                let old = mem::replace(&mut self.contributions[i], next);
                if let Some((group, previous)) = old {
                    let total = self.groups.get_mut(&group).expect("previous contribution");
                    if let Some((next_group, next_value)) = &self.contributions[i] {
                        if *next_group == group {
                            total.sum += i128::from(*next_value) - i128::from(previous);
                            continue;
                        }
                    }
                    total.count -= 1;
                    total.sum -= i128::from(previous);
                    if total.count == 0 {
                        self.groups.remove(&group);
                    }
                }
                Self::add(&mut self.groups, &self.contributions[i]);
            }
            self.pending.len()
        } else {
            self.groups.clear();
            self.contributions.clear();
            self.contributions.reserve(source.len());
            for (key, value) in source.rows() {
                let next = classify(key, value);
                Self::add(&mut self.groups, &next);
                self.contributions.push(next);
            }
            source.len()
        };
        self.source = Some(source.revision());
        count
    }

    fn add(groups: &mut HashMap<G, Totals>, entry: &Option<(G, i64)>) {
        if let Some((group, value)) = entry {
            let total = if let Some(t) = groups.get_mut(group) {
                t
            } else {
                groups.entry(group.clone()).or_default()
            };
            total.count += 1;
            total.sum += i128::from(*value);
        }
    }

    /// Reclassify all records on the next refresh, for example after changing a filter.
    pub fn invalidate(&mut self) {
        self.source = None;
    }

    /// Whether totals reflect this collection's exact revision.
    #[must_use]
    pub fn current<K, V>(&self, source: &Collection<K, V>) -> bool {
        self.source.as_ref() == Some(&source.revision)
    }

    /// Look up a group without cloning its key. Absent or stale groups return `None`.
    #[must_use]
    pub fn get<K, V, Q>(&self, source: &Collection<K, V>, key: &Q) -> Option<Totals>
    where
        Q: Eq + Hash + ?Sized,
        G: Borrow<Q>,
    {
        self.groups(source)?.get(key).copied()
    }

    /// Borrow all populated groups when current. Hash table iteration is unordered.
    #[must_use]
    pub fn groups<K, V>(&self, source: &Collection<K, V>) -> Option<&HashMap<G, Totals>> {
        self.current(source).then_some(&self.groups)
    }
}
