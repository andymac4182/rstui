use super::{Change, Collection};
use std::{hash::Hash, mem};

/// Reusable undo storage for all-or-nothing edits to a single collection.
///
/// Values need no `Clone` implementation. The journal holds just the replaced
/// or removed records and move positions. Reserve for the largest batch to
/// avoid allocations in repeated transactions with compact keys.
///
/// ```
/// use rstui_data::{Collection, EditJournal};
/// let mut rows: Collection<_, _> = [(1, 50), (2, 10)].into_iter().collect();
/// let mut log = EditJournal::with_capacity(2);
/// let result = log.transaction(&mut rows, |tx| {
///     tx.insert(1, 0);
///     tx.insert(2, 60);
///     if tx.get(&2) == Some(&60) { return Err("over limit"); }
///     Ok(())
/// });
/// assert_eq!(result, Err("over limit"));
/// assert_eq!(rows.rows(), &[(1, 50), (2, 10)]);
/// ```
#[derive(Debug)]
pub struct EditJournal<K, V> {
    entries: Vec<Undo<K, V>>,
}

#[derive(Debug)]
enum Undo<K, V> {
    Append(usize),
    Replace(usize, V),
    Remove(usize, (K, V), K),
    Move { from: usize, to: usize },
}

impl<K, V> Default for EditJournal<K, V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<K: Eq + Hash + Clone, V> EditJournal<K, V> {
    /// Reserve slots for this many distinct operations, including repeated keys.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
        }
    }

    /// Read your writes within a closure. Publish changes only on success.
    /// Returning an error or unwinding from the closure restores values,
    /// ordering, key lookup, revision and the prior incremental change log.
    /// This only covers collection operations. External effects and mutations
    /// through interior mutability are outside the transaction.
    pub fn transaction<T, E>(
        &mut self,
        rows: &mut Collection<K, V>,
        edit: impl FnOnce(&mut WriteBatch<'_, K, V>) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut batch = WriteBatch {
            rows,
            entries: &mut self.entries,
        };
        let result = edit(&mut batch)?;
        batch.commit();
        Ok(result)
    }
}

/// Temporary view of a transaction. Obtained from [`EditJournal::transaction`].
/// All writes are reversible until the enclosing closure returns success.
#[derive(Debug)]
pub struct WriteBatch<'a, K: Eq + Hash + Clone, V> {
    rows: &'a mut Collection<K, V>,
    entries: &'a mut Vec<Undo<K, V>>,
}

impl<K: Eq + Hash + Clone, V> WriteBatch<'_, K, V> {
    /// Borrow the tentative records in current order.
    #[must_use]
    pub fn rows(&self) -> &[(K, V)] {
        self.rows.rows()
    }

    /// Look up an earlier write or an unchanged record.
    #[must_use]
    pub fn get(&self, key: &K) -> Option<&V> {
        self.rows.get(key)
    }

    /// Replace or append a record. Returns true for a new key.
    pub fn insert(&mut self, key: K, value: V) -> bool {
        if let Some(i) = self.rows.position(&key) {
            let old = mem::replace(&mut self.rows.rows[i].1, value);
            self.entries.push(Undo::Replace(i, old));
            false
        } else {
            let i = self.rows.len();
            self.rows.index.insert(key.clone(), i);
            self.rows.rows.push((key, value));
            self.entries.push(Undo::Append(i));
            true
        }
    }

    /// Delete a record, preserving the order of its neighbors.
    pub fn remove(&mut self, key: &K) -> bool {
        let Some((k, i)) = self.rows.index.remove_entry(key) else {
            return false;
        };
        let row = self.rows.rows.remove(i);
        self.entries.push(Undo::Remove(i, row, k));
        self.rows.reindex(i, self.rows.len());
        true
    }

    /// Move an existing record. A destination past the end means last.
    pub fn move_to(&mut self, key: &K, to: usize) -> bool {
        let Some(from) = self.rows.position(key) else {
            return false;
        };
        let to = to.min(self.rows.len() - 1);
        if from == to {
            return false;
        }
        self.entries.push(Undo::Move { from, to });
        self.rows.relocate(from, to);
        true
    }

    /// Apply one typed feed edit. A missing remove or move is a no-op.
    pub fn apply(&mut self, change: Change<K, V>) {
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

    fn commit(&mut self) {
        for entry in self.entries.iter() {
            match *entry {
                Undo::Append(i) | Undo::Replace(i, _) => self.rows.record(i),
                Undo::Remove(..) | Undo::Move { .. } => {
                    // Row positions changed. Every older index must rebuild.
                    self.rows.changes.clear();
                    self.rows.revision.advance();
                }
            }
        }
        self.entries.clear();
    }
}

impl<K: Eq + Hash + Clone, V> Drop for WriteBatch<'_, K, V> {
    fn drop(&mut self) {
        while let Some(undo) = self.entries.pop() {
            match undo {
                Undo::Append(_) => {
                    let (key, _) = self.rows.rows.pop().expect("journaled append");
                    self.rows.index.remove(&key);
                }
                Undo::Replace(i, old) => self.rows.rows[i].1 = old,
                Undo::Remove(i, row, key) => {
                    self.rows.rows.insert(i, row);
                    self.rows.index.insert(key, i);
                    self.rows.reindex(i + 1, self.rows.len());
                }
                Undo::Move { from, to } => self.rows.relocate(to, from),
            }
        }
    }
}
