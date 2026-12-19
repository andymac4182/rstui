use super::{Collection, Revision};
use std::{borrow::Borrow, collections::HashMap, hash::Hash};

/// A one-to-many lookup over a [`Collection`] in source order.
///
/// Keep this in the model beside the source. Refresh after a batch in
/// `update`, then read borrowed matches in `view`. For a channel list,
/// `indices(&posts, channel).len()` gives the count in expected constant
/// time. Only look up message bodies for visible channels. No record is
/// copied and a lookup never scans unrelated groups.
///
/// ```
/// use rstui_data::{Collection, SecondaryIndex};
/// let rooms: Collection<_, _> = [(1, "general"), (2, "ops")].into_iter().collect();
/// let mut posts = Collection::default();
/// posts.track_changes(64);
/// posts.insert(31, (2, "deploy"));
/// posts.insert(32, (2, "done"));
/// let mut by_room = SecondaryIndex::default();
/// by_room.refresh(&posts, |_, post| post.0);
/// // A left join includes rooms with no posts.
/// let counts = rooms.rows().iter().map(|(id, name)| {
///     (*name, by_room.indices(&posts, id).len())
/// });
/// assert!(counts.eq([("general", 0), ("ops", 2)]));
/// assert_eq!(by_room.rows(&posts, &2).next_back().unwrap().1.1, "done");
/// ```
///
/// The index stores a group key and one row position per record, plus one
/// vector per group. Prefer compact IDs. New groups and larger groups can
/// allocate. Rebuild the index after loading a persisted collection.
#[derive(Debug)]
pub struct SecondaryIndex<G> {
    source: Option<Revision>,
    keys: Vec<G>,
    groups: HashMap<G, Vec<usize>>,
    pending: Vec<usize>,
    emptied: Vec<G>,
}

impl<G> Default for SecondaryIndex<G> {
    fn default() -> Self {
        Self {
            source: None,
            keys: Vec::new(),
            groups: HashMap::new(),
            pending: Vec::new(),
            emptied: Vec::new(),
        }
    }
}

impl<G: Eq + Hash + Clone> SecondaryIndex<G> {
    /// Update group membership. Returns false if already current.
    ///
    /// With [`Collection::track_changes`], edits to the same row are
    /// coalesced. Only changed rows are classified, and only a move between
    /// groups shifts positions inside the affected vectors. A missed batch,
    /// source reorder, removal, or replacement triggers a complete rebuild.
    /// Call [`Self::invalidate`] if the classification rule changes.
    pub fn refresh<K, V>(
        &mut self,
        source: &Collection<K, V>,
        mut group: impl FnMut(&K, &V) -> G,
    ) -> bool {
        if self.current(source) {
            return false;
        }
        // Invalidate before calling user code, including Hash and Eq.
        let edits = self
            .source
            .take()
            .and_then(|old| source.changes_since(&old));
        self.pending.clear();
        self.emptied.clear();
        if let Some(edits) = edits {
            self.pending.extend(edits);
            self.pending.sort_unstable();
            self.pending.dedup();
            for &i in &self.pending {
                let (key, value) = &source.rows[i];
                let next = group(key, value);
                if let Some(previous) = self.keys.get_mut(i) {
                    if *previous == next {
                        continue;
                    }
                    let old = std::mem::replace(previous, next);
                    let rows = self.groups.get_mut(&old).expect("indexed group");
                    rows.remove(rows.binary_search(&i).expect("indexed row"));
                    if rows.is_empty() {
                        self.emptied.push(old);
                    }
                } else {
                    // Sorting the batch above also puts new rows in append order.
                    debug_assert_eq!(i, self.keys.len());
                    self.keys.push(next);
                }
                let bucket = self.groups.entry(self.keys[i].clone()).or_default();
                let at = bucket.partition_point(|&row| row < i);
                bucket.insert(at, i);
            }
            // Keep capacity across swaps, then release vanished groups so
            // memory does not grow with the lifetime number of distinct IDs.
            for old in self.emptied.drain(..) {
                if self.groups.get(&old).is_some_and(Vec::is_empty) {
                    self.groups.remove(&old);
                }
            }
        } else {
            for rows in self.groups.values_mut() {
                rows.clear();
            }
            self.keys.clear();
            self.keys.reserve(source.len());
            let batch = source.changes.capacity().min(source.len());
            self.pending.reserve(batch);
            self.emptied.reserve(batch);
            for (i, (k, v)) in source.rows.iter().enumerate() {
                let id = group(k, v);
                self.groups.entry(id.clone()).or_default().push(i);
                self.keys.push(id);
            }
            self.groups.retain(|_, rows| !rows.is_empty());
        }
        self.source = Some(source.revision());
        true
    }

    /// Discard the cached classification, retaining capacity for a refresh.
    pub fn invalidate(&mut self) {
        self.source = None;
    }

    /// Whether the lookup describes exactly this collection and revision.
    #[must_use]
    pub fn current<K, V>(&self, source: &Collection<K, V>) -> bool {
        self.source.as_ref() == Some(&source.revision)
    }

    /// Source positions in this group. A stale or absent group is empty.
    #[must_use]
    pub fn indices<K, V, Q>(&self, source: &Collection<K, V>, group: &Q) -> &[usize]
    where
        G: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        if self.current(source) {
            self.groups.get(group).map_or(&[], Vec::as_slice)
        } else {
            &[]
        }
    }

    /// Borrow related records in source order, with direct access to either
    /// end and an exact count. Stale indices return an empty iterator.
    pub fn rows<'a, K, V, Q>(
        &'a self,
        source: &'a Collection<K, V>,
        group: &Q,
    ) -> impl DoubleEndedIterator<Item = (&'a K, &'a V)> + ExactSizeIterator + 'a + use<'a, K, V, Q, G>
    where
        G: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.indices(source, group).iter().map(|&i| {
            let (key, value) = &source.rows[i];
            (key, value)
        })
    }
}
