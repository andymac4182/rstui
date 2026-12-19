//! Keyed records for live tables, feeds and search.
//!
//! ```
//! use rstui_data::{Collection, collection::Projection};
//! let mut rooms = Collection::default();
//! rooms.insert(4, "rust");
//! rooms.insert(1, "general");
//! let mut visible = Projection::default();
//! visible.refresh(&rooms, |_, _| true, |a,b| a.1.cmp(&b.1));
//! assert_eq!(visible.get(&rooms, 0), Some((&1, &"general")));
//! rooms.insert(1, "general chat");
//! assert!(visible.get(&rooms, 0).is_none()); // invalidated, refresh on update
//! ```

use crate::store::Revision;
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    cmp::Ordering,
    collections::{HashMap, VecDeque},
    hash::Hash,
};

mod join;
mod totals;
pub use join::JoinByKey;
pub use totals::{GroupTotals, Totals};
mod secondary;
mod transaction;
pub use secondary::SecondaryIndex;
pub use transaction::{EditJournal, WriteBatch};

/// A serializable edit for a local or remote change stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change<K, V> {
    /// Replace in place or append if new.
    Upsert(K, V),
    /// Delete by stable identity.
    Remove(K),
    /// Reposition an existing row, clamping to the last position.
    Move(K, usize),
}

/// Records in insertion order. Key lookup, row access and replacement are
/// constant-time on average. Removing or moving shifts the intervening rows.
/// Persistence stores only ordered key-value pairs, rebuilding the index on load.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Collection<K, V> {
    rows: Vec<(K, V)>,
    #[serde(skip)]
    index: HashMap<K, usize>,
    #[serde(skip)]
    revision: Revision,
    // One source index per generation while positions are stable. Dropping
    // history never invalidates the rows themselves or a current view.
    #[serde(skip)]
    changes: VecDeque<usize>,
}

impl<K, V> Default for Collection<K, V> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            index: HashMap::new(),
            revision: Revision::initial(),
            changes: VecDeque::new(),
        }
    }
}
impl<'de, K: Deserialize<'de> + Eq + Hash + Clone, V: Deserialize<'de>> Deserialize<'de>
    for Collection<K, V>
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let rows = Vec::<(K, V)>::deserialize(deserializer)?;
        let mut index = HashMap::with_capacity(rows.len());
        for (i, (key, _)) in rows.iter().enumerate() {
            if index.insert(key.clone(), i).is_some() {
                return Err(serde::de::Error::custom("duplicate row key"));
            }
        }
        Ok(Self {
            rows,
            index,
            revision: Revision::initial(),
            changes: VecDeque::new(),
        })
    }
}
impl<K: Eq + Hash + Clone, V> FromIterator<(K, V)> for Collection<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let iter = iter.into_iter();
        let mut rows = Self::with_capacity(iter.size_hint().0);
        for (key, value) in iter {
            rows.insert(key, value);
        }
        rows
    }
}
impl<K, V> Collection<K, V> {
    /// Reserve rows and keys for a known working set.
    #[must_use]
    pub fn with_capacity(n: usize) -> Self {
        Self {
            rows: Vec::with_capacity(n),
            index: HashMap::with_capacity(n),
            revision: Revision::initial(),
            changes: VecDeque::new(),
        }
    }
    /// Current row count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// Whether no records are retained.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// Borrow a contiguous data source for a virtualized view.
    #[must_use]
    pub fn rows(&self) -> &[(K, V)] {
        &self.rows
    }
    /// The identity and version of these rows.
    #[must_use]
    pub fn revision(&self) -> Revision {
        self.revision.clone()
    }
    /// Keep a bounded log of recent inserts and updates for incremental
    /// [`Projection::refresh`]. The log stores only indices. Each projection
    /// can consume it independently. Set the capacity to the largest batch
    /// between refreshes or zero to disable tracking (the default).
    ///
    /// A move, removal, clear, missed batch or change of capacity makes a
    /// lagging projection recompute from the current rows. The log is never
    /// persisted. Enable it again after loading a saved collection.
    pub fn track_changes(&mut self, capacity: usize) {
        if self.changes.capacity() != capacity {
            self.changes = VecDeque::with_capacity(capacity);
        }
    }

    fn record(&mut self, row: usize) {
        self.revision.advance();
        let capacity = self.changes.capacity();
        if capacity != 0 {
            if self.changes.len() == capacity {
                self.changes.pop_front();
            }
            self.changes.push_back(row);
        }
    }

    // Return the changed row positions, including duplicates. A structural
    // edit clears the log so a caller cannot use obsolete row positions.
    fn changes_since<'a>(
        &'a self,
        old: &Revision,
    ) -> Option<impl Iterator<Item = usize> + use<'a, K, V>> {
        let count = self.revision.changes_since(old)?;
        let from = self.changes.len().checked_sub(count)?;
        Some(self.changes.range(from..).copied())
    }

    /// Remove all rows, retaining capacity.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.index.clear();
        self.changes.clear();
        self.revision.advance()
    }
}
impl<K: Eq + Hash + Clone, V> Collection<K, V> {
    /// Locate an item after a move, sort or edit.
    #[must_use]
    pub fn position(&self, key: &K) -> Option<usize> {
        self.index.get(key).copied()
    }
    /// Look up by key.
    #[must_use]
    pub fn get(&self, key: &K) -> Option<&V> {
        Some(&self.rows[self.position(key)?].1)
    }
    /// Obtain mutable access, marking the collection changed.
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let pos = self.position(key)?;
        self.record(pos);
        Some(&mut self.rows[pos].1)
    }
    /// Append a new record or replace one in place. Returns the old value.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        if let Some(&i) = self.index.get(&key) {
            self.record(i);
            return Some(std::mem::replace(&mut self.rows[i].1, value));
        }
        self.record(self.rows.len());
        self.index.insert(key.clone(), self.rows.len());
        self.rows.push((key, value));
        None
    }
    fn reindex(&mut self, from: usize, to: usize) {
        for (i, (k, _)) in self.rows[from..to].iter().enumerate() {
            *self.index.get_mut(k).expect("indexed row") = from + i;
        }
    }
    /// Remove a row without disturbing display order.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let i = self.index.remove(key)?;
        self.revision.advance();
        self.changes.clear();
        let (_, old) = self.rows.remove(i);
        self.reindex(i, self.rows.len());
        Some(old)
    }
    /// Reorder one row. Returns whether its position changed.
    pub fn move_to(&mut self, key: &K, to: usize) -> bool {
        let Some(from) = self.position(key) else {
            return false;
        };
        let to = to.min(self.len() - 1);
        if from == to {
            return false;
        }
        self.revision.advance();
        self.changes.clear();
        self.relocate(from, to);
        true
    }
    fn relocate(&mut self, from: usize, to: usize) {
        // Only shift the affected interval. Removing and reinserting a
        // single row would move the entire trailing slice twice.
        if from < to {
            self.rows[from..=to].rotate_left(1);
        } else {
            self.rows[to..=from].rotate_right(1);
        }
        self.reindex(from.min(to), from.max(to) + 1);
    }
    /// Apply a batch in order. Refresh projections once at the end.
    pub fn apply(&mut self, changes: impl IntoIterator<Item = Change<K, V>>) {
        for change in changes {
            match change {
                Change::Upsert(k, v) => {
                    self.insert(k, v);
                }
                Change::Remove(k) => {
                    self.remove(&k);
                }
                Change::Move(k, to) => {
                    self.move_to(&k, to);
                }
            }
        }
    }
}

/// Reusable subset/order index. Sorting preserves source order on ties.
/// Invalidate explicitly when an external filter or sort specification changes.
#[derive(Debug, Default)]
pub struct Projection {
    source: Option<Revision>,
    order: Vec<usize>,
    marked: Vec<bool>,
    pending: Vec<usize>,
}
impl Projection {
    /// Refresh after data or query changes. Comparators receive the key and
    /// record together. Returns whether evaluation ran.
    ///
    /// With [`Collection::track_changes`], only updated rows need filtering
    /// and sorting when the batch fits the log. Filters and comparisons must
    /// be consistent for unchanged rows. Call [`Self::invalidate`] when
    /// changing any other input such as a search string or sort direction.
    pub fn refresh<K, V>(
        &mut self,
        source: &Collection<K, V>,
        mut include: impl FnMut(&K, &V) -> bool,
        mut compare: impl FnMut(&(K, V), &(K, V)) -> Ordering,
    ) -> bool {
        if self.current(source) {
            return false;
        }
        // Invalidate before calling user code so a panic cannot expose a
        // partial index on the next draw.
        let edits = self
            .source
            .take()
            .and_then(|old| source.changes_since(&old));
        let rows = source.rows();
        let by_row = |&i: &usize, &j: &usize| compare(&rows[i], &rows[j]).then(i.cmp(&j));
        if let Some(edits) = edits {
            self.marked.clear();
            self.marked.resize(rows.len(), false);
            self.pending.clear();
            for i in edits {
                if !std::mem::replace(&mut self.marked[i], true) && include(&rows[i].0, &rows[i].1)
                {
                    self.pending.push(i);
                }
            }
            self.order.retain(|&i| !self.marked[i]);
            self.merge(by_row);
        } else {
            self.order.clear();
            if source.changes.capacity() != 0 {
                // Reserve all scratch during the initial refresh. Filtering
                // can later reveal previously hidden rows without growth.
                self.order.reserve(rows.len());
                self.marked.clear();
                self.marked.reserve(rows.len());
                self.pending.clear();
                self.pending
                    .reserve(source.changes.capacity().min(rows.len()));
            }
            self.order.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, (k, v))| include(k, v).then_some(i)),
            );
            self.order.sort_unstable_by(by_row);
        }
        self.source = Some(source.revision());
        true
    }

    // The unchanged prefix and changed rows are each sorted. Fill from
    // the end so reads and writes can share the existing order allocation.
    fn merge(&mut self, mut compare: impl FnMut(&usize, &usize) -> Ordering) {
        if self.pending.is_empty() {
            return;
        }
        self.pending.sort_unstable_by(&mut compare);
        let (mut old, mut new) = (self.order.len(), self.pending.len());
        // New events in time-sorted lists often all belong at one edge.
        // Copy the unchanged range once without comparing every record.
        if old == 0 || compare(&self.order[old - 1], &self.pending[0]).is_lt() {
            self.order.extend_from_slice(&self.pending);
            return;
        }
        self.order.resize(old + new, 0);
        if compare(&self.pending[new - 1], &self.order[0]).is_lt() {
            self.order.copy_within(..old, new);
            self.order[..new].copy_from_slice(&self.pending);
            return;
        }
        while old > 0 && new > 0 {
            if compare(&self.order[old - 1], &self.pending[new - 1]).is_gt() {
                old -= 1;
                self.order[old + new] = self.order[old];
            } else {
                new -= 1;
                self.order[old + new] = self.pending[new];
            }
        }
        self.order[..new].copy_from_slice(&self.pending[..new]);
    }
    /// Signal a change to an external sort, filter or group setting.
    pub fn invalidate(&mut self) {
        self.source = None
    }
    /// Check whether this projection still refers to this exact collection state.
    #[must_use]
    pub fn current<K, V>(&self, source: &Collection<K, V>) -> bool {
        self.source.as_ref() == Some(&source.revision)
    }
    /// Borrow projected source row indices, or an empty slice if invalidated.
    #[must_use]
    pub fn indices<K, V>(&self, source: &Collection<K, V>) -> &[usize] {
        if self.current(source) {
            &self.order
        } else {
            &[]
        }
    }
    /// Map a visible index to the corresponding row. A stale projection
    /// cannot accidentally return a different record after a deletion.
    #[must_use]
    pub fn get<'a, K, V>(
        &self,
        source: &'a Collection<K, V>,
        position: usize,
    ) -> Option<(&'a K, &'a V)> {
        let i = *self.indices(source).get(position)?;
        let (k, v) = &source.rows[i];
        Some((k, v))
    }
    /// Locate a key in projected order when restoring a selection.
    #[must_use]
    pub fn position<K: Eq + Hash + Clone, V>(
        &self,
        source: &Collection<K, V>,
        key: &K,
    ) -> Option<usize> {
        let row = source.position(key)?;
        self.indices(source).iter().position(|&i| i == row)
    }
}
