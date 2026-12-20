//! Maintain the oldest eligible entry in each block of densely packed
//! records. A small binary tournament over these winners identifies the
//! next victim. Only indices are retained. The original keys and values
//! stay in the map. No index is needed until the first time a cache fills.

use super::{Busy, Entry, ResourceCache};
use std::hash::Hash;

const NONE: usize = usize::MAX;
// A block of 16 keeps the winner table below two bytes per filled
// slot on a 64-bit target while limiting the scan on each replacement.
const BLOCK: usize = 16;
const INDEX_MIN: usize = 64;

impl<K: Eq + Hash + Clone, V, E> ResourceCache<K, V, E> {
    // Left-most oldest, ignoring work in progress. Also used for small caches.
    #[inline]
    fn oldest_in(&self, start: usize, end: usize) -> usize {
        if start >= end {
            return NONE;
        }
        self.entries.as_slice()[start..end]
            .values()
            .enumerate()
            .filter(|(_, e)| e.pending.is_none())
            .min_by(|(_, l), (_, r)| l.used.compare(r.used))
            .map_or(NONE, |(i, _)| start + i)
    }

    fn earlier(&self, left: usize, right: usize) -> usize {
        if right == NONE {
            return left;
        }
        if left == NONE
            || self.entries[right]
                .used
                .compare(self.entries[left].used)
                .is_lt()
        {
            right
        } else {
            left
        }
    }

    pub(super) fn rebuild(&mut self) {
        let n = self.entries.len();
        if self.fixed_keys
            || n < INDEX_MIN
            || n < self.policy.capacity / 2
            || (self.oldest.is_empty() && n < self.policy.capacity)
        {
            self.oldest.clear();
            return;
        }
        let base = self.policy.capacity.div_ceil(BLOCK).next_power_of_two();
        self.oldest.resize(2 * base, NONE);
        for i in 0..base {
            self.oldest[base + i] = self.oldest_in(i * BLOCK, n.min((i + 1) * BLOCK));
        }
        for node in (1..base).rev() {
            self.oldest[node] = self.earlier(self.oldest[node * 2], self.oldest[node * 2 + 1]);
        }
    }

    // A later time cannot turn a losing slot into a winner. Call this
    // when the timestamp only increased and no pending work completed.
    #[inline]
    pub(super) fn touched(&mut self, index: usize) {
        if !self.oldest.is_empty() && self.oldest[self.oldest.len() / 2 + index / BLOCK] == index {
            self.replay(index);
        }
    }

    // The previous winner can remain the winner with a different time.
    // Replay its ancestors until a *different* unchanged winner survives.
    pub(super) fn replay(&mut self, index: usize) {
        if self.oldest.is_empty() {
            if self.entries.len() == self.policy.capacity && !self.fixed_keys {
                if !self.prepared {
                    // Leave room in the hashed index for tombstones during
                    // sustained replacement. Keep the packed payload at its
                    // current capacity plus one instead of doubling it.
                    self.entries
                        .reserve_exact(self.entries.capacity() + 1 - self.entries.len());
                    self.prepared = true;
                }
                if self.policy.capacity >= INDEX_MIN {
                    self.rebuild();
                }
            }
            return;
        }
        let mut node = self.oldest.len() / 2 + index / BLOCK;
        let start = index / BLOCK * BLOCK;
        let mut next = self.oldest_in(start, self.entries.len().min(start + BLOCK));
        loop {
            if next != index && self.oldest[node] == next {
                break;
            }
            self.oldest[node] = next;
            node /= 2;
            if node == 0 {
                break;
            }
            next = self.earlier(self.oldest[node * 2], self.oldest[node * 2 + 1]);
        }
    }

    pub(super) fn discard(&mut self, index: usize) -> Entry<V, E> {
        let (_, entry) = self
            .entries
            .swap_remove_index(index)
            .expect("live cache index");
        let last = self.entries.len();
        if !self.oldest.is_empty() {
            // Repair the removed tail first. A node outside this path
            // cannot refer to the now invalid last slot.
            self.replay(last);
            if index != last {
                self.replay(index);
            }
        }
        entry
    }

    pub(super) fn evict(&mut self) -> Result<(), Busy> {
        let i = self
            .oldest
            .get(1)
            .copied()
            .unwrap_or_else(|| self.oldest_in(0, self.entries.len()));
        if i == NONE {
            return Err(Busy);
        }
        self.discard(i);
        self.stats.evictions += 1;
        Ok(())
    }
}
