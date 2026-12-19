//! Double-ended, preallocated item measurements for virtual feeds.

use super::{Measurements, Sizes, VirtualAxis, narrow};

/// The tree always has a fixed capacity. Vacant slots have weight zero.
/// Unwrap a logical prefix into at most two physical tree ranges.
#[derive(Clone, Debug)]
pub(super) struct Window {
    pub(super) tree: Measurements,
    first: usize,
    pub(super) len: usize,
}

impl Window {
    fn capacity(&self) -> usize {
        self.tree.sizes.len()
    }
    fn slot(&self, index: usize) -> usize {
        let index = self.first + index;
        if index >= self.capacity() {
            index - self.capacity()
        } else {
            index
        }
    }
    pub(super) fn size(&self, index: usize) -> Option<usize> {
        (index < self.len).then(|| self.tree.sizes[self.slot(index)])
    }
    pub(super) fn set(&mut self, index: usize, size: usize) -> bool {
        index < self.len && self.tree.set(self.slot(index), size)
    }
    pub(super) fn append(&mut self, size: usize, front: bool) -> bool {
        if self.len == self.capacity() {
            return false;
        }
        if front {
            self.first = self.first.checked_sub(1).unwrap_or(self.capacity() - 1);
        }
        self.tree
            .set(self.slot(if front { 0 } else { self.len }), size);
        self.len += 1;
        true
    }
    fn pop(&mut self, front: bool) -> Option<usize> {
        let index = self.len.checked_sub(1)?;
        let slot = if front { self.first } else { self.slot(index) };
        let size = self.tree.sizes[slot];
        self.tree.set(slot, 0);
        if front {
            self.first = self.slot(1);
        }
        self.len = index;
        Some(size)
    }
    pub(super) fn prefix(&self, count: usize) -> usize {
        let start = self.tree.prefix(self.first);
        let end = self.first + count;
        narrow(if end <= self.capacity() {
            self.tree.prefix(end) - start
        } else {
            self.tree.total - start + self.tree.prefix(end - self.capacity())
        })
    }
    pub(super) fn before(&self, cell: usize, gap: usize) -> usize {
        let to_start = self.tree.prefix(self.first) + self.first as u128 * gap as u128;
        let to_end = self.tree.total + self.capacity() as u128 * gap as u128;
        let pos = to_start + cell as u128;
        let index = if pos < to_end {
            self.tree.before(pos, gap) - self.first
        } else {
            self.capacity() - self.first + self.tree.before(pos - to_end, gap)
        };
        index.min(self.len)
    }
}

impl VirtualAxis {
    /// An empty variable-size axis with room for exactly `capacity` items.
    /// Prepending, appending, removing and updating cost O(log capacity)
    /// without moving other items or growing storage. A full axis refuses
    /// inserts until the caller removes an item. Zero capacity is valid.
    #[must_use]
    pub fn bounded(capacity: usize) -> Self {
        Self {
            sizes: Sizes::Window(Window {
                tree: Measurements::new(vec![0; capacity]),
                first: 0,
                len: 0,
            }),
            ..Self::uniform(0, 1)
        }
    }

    /// Insert at the start of a [bounded axis](Self::bounded).
    /// Other axes and a full window return false without modification.
    pub fn push_front(&mut self, size: usize) -> bool {
        match &mut self.sizes {
            Sizes::Window(w) => w.append(size.max(1), true),
            _ => false,
        }
    }

    /// Remove the first measurement from a bounded axis.
    pub fn pop_front(&mut self) -> Option<usize> {
        match &mut self.sizes {
            Sizes::Window(w) => w.pop(true),
            _ => None,
        }
    }

    /// Remove the last measurement from a bounded axis.
    pub fn pop_back(&mut self) -> Option<usize> {
        match &mut self.sizes {
            Sizes::Window(w) => w.pop(false),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn shifting_a_window_agrees_with_rebuilding_from_scratch() {
        for cap in [0, 1, 3, 16, 65] {
            for gap in [0, 1, 3] {
                let mut w = VirtualAxis::bounded(cap).gap(gap).padding(2, 3);
                let mut sizes = VecDeque::new();
                for i in 1..900 {
                    let size = i * 13 % 9 + 1;
                    match (i * 73 / 13) % 8 {
                        0 | 1 => assert_eq!(w.pop_front(), sizes.pop_front()),
                        2 => assert_eq!(w.pop_back(), sizes.pop_back()),
                        3 if !sizes.is_empty() => {
                            let j = i % sizes.len();
                            assert_eq!(w.measure(j, size), sizes[j] != size);
                            sizes[j] = size;
                        }
                        op => {
                            let front = op % 2 == 0;
                            let added = if front {
                                w.push_front(size)
                            } else {
                                w.push(size)
                            };
                            assert_eq!(added, sizes.len() < cap);
                            if added && front {
                                sizes.push_front(size);
                            } else if added {
                                sizes.push_back(size);
                            }
                        }
                    }
                    let fresh = VirtualAxis::measured(sizes.iter().copied())
                        .gap(gap)
                        .padding(2, 3);
                    assert_eq!(w.len(), fresh.len());
                    assert_eq!(w.total(), fresh.total());
                    let x = i * 17 % (fresh.total() + 3);
                    assert_eq!(w.item_at(x), fresh.item_at(x));
                    assert_eq!(w.range(x, 15, 1), fresh.range(x, 15, 1));
                    assert!(w.visible(x, 20).eq(fresh.visible(x, 20)));
                }
            }
        }
    }

    #[test]
    fn oversized_prefixes_shrink_back_to_exact_sizes() {
        let mut w = VirtualAxis::bounded(3);
        assert!(w.push(10));
        assert!(w.push_front(usize::MAX));
        assert_eq!(w.item_at(usize::MAX - 1), Some(0));
        assert!(w.measure(0, 1));
        assert_eq!(w.item_at(2), Some(1));
        assert_eq!(w.pop_front(), Some(1));
        assert_eq!(w.start(0), Some(0));
    }
}
