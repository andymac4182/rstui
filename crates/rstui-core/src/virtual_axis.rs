//! Cell-based indexing for long lists and two-dimensional grids.
//!
//! ```
//! use rstui_core::{VirtualAxis, Reveal};
//! let mut rows = VirtualAxis::measured([2, 1, 5]);
//! assert_eq!(rows.item_at(4), Some(2));
//! assert_eq!(rows.offset_for(2, Reveal::End, 0, 3), Some(5));
//! let first = rows.visible(5, 3).next().unwrap();
//! assert_eq!((first.index, first.skipped, first.visible), (2, 2, 3));
//! rows.measure(0, 5);
//! assert_eq!(rows.start(2), Some(6));
//! ```

mod window;

use crate::ScrollState;
use std::ops::Range;

/// How to reveal a logical item in a scroll viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reveal {
    /// Move the smallest distance needed to show the item.
    #[default]
    Nearest,
    /// Place the first cell at the leading edge.
    Start,
    /// Center the item.
    Center,
    /// Place the last cell at the trailing edge.
    End,
}

/// Intersection between one item and the viewport. All distances are
/// along one axis. Fields are logical cell counts, independent of `u16`
/// screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Index in the source.
    pub index: usize,
    /// Absolute starting cell in scrollable content.
    pub start: usize,
    /// Full item size before clipping.
    pub size: usize,
    /// First visible cell, relative to the viewport.
    pub offset: usize,
    /// Leading content cells clipped by the viewport.
    pub skipped: usize,
    /// Number of cells to paint.
    pub visible: usize,
}

/// Captured reading position. Restore after inserting history, changing
/// measurements, sorting, filtering or resuming a feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewAnchor<K> {
    /// Keep following new content.
    Tail,
    /// No visible item, for example an empty list.
    Offset(usize),
    /// A stable key and a relative position within or before that item.
    Item {
        /// Application-supplied stable identity.
        key: K,
        /// Index to use if that identity disappears.
        index: usize,
        /// Offset into the item (clamped if it shrinks).
        skipped: usize,
        /// Leading gap visible before the item.
        leading: usize,
    },
}

// One-based binary indexed tree. The extra precision keeps huge offsets
// reversible on shrink. Its sums never include padding or inter-item gaps.
#[derive(Debug, Clone)]
struct Measurements {
    sizes: Vec<usize>,
    sums: Vec<u128>,
    total: u128,
}

fn low_bit(n: usize) -> usize {
    n & n.wrapping_neg()
}
fn narrow(n: u128) -> usize {
    n.min(usize::MAX as u128) as usize
}

impl Measurements {
    fn new(sizes: Vec<usize>) -> Self {
        let mut out = Self {
            sizes,
            sums: Vec::new(),
            total: 0,
        };
        out.rebuild();
        out
    }
    fn rebuild(&mut self) {
        self.total = 0;
        self.sums.clear();
        self.sums.resize(self.sizes.len() + 1, 0);
        for (i, &size) in self.sizes.iter().enumerate() {
            self.total += size as u128;
            let n = i + 1;
            self.sums[n] += size as u128;
            let parent = n + low_bit(n);
            if parent < self.sums.len() {
                self.sums[parent] += self.sums[n]
            }
        }
    }
    fn prefix(&self, mut count: usize) -> u128 {
        let mut sum = 0;
        while count != 0 {
            sum += self.sums[count];
            count -= low_bit(count)
        }
        sum
    }
    fn set(&mut self, index: usize, size: usize) -> bool {
        let Some(old) = self.sizes.get_mut(index) else {
            return false;
        };
        if *old == size {
            return false;
        }
        let before = std::mem::replace(old, size) as u128;
        let after = size as u128;
        self.total = self.total - before + after;
        let mut n = index + 1;
        while n < self.sums.len() {
            self.sums[n] = self.sums[n] - before + after;
            n += low_bit(n);
        }
        true
    }
    fn push(&mut self, size: usize) {
        let n = self.sizes.len() + 1;
        let start = self.prefix(n - low_bit(n));
        self.total += size as u128;
        self.sizes.push(size);
        self.sums.push(self.total - start);
    }
    // Largest number of complete strides (item and following gap).
    fn before(&self, cell: u128, gap: usize) -> usize {
        let mut step = self.sizes.len().next_power_of_two();
        let mut n = 0;
        let mut remaining = cell;
        while step > 0 {
            let next = n + step;
            if next < self.sums.len() {
                let cost = self.sums[next] + step as u128 * gap as u128;
                if cost <= remaining {
                    remaining -= cost;
                    n = next;
                }
            }
            step >>= 1;
        }
        n
    }
}

#[derive(Debug, Clone)]
enum Sizes {
    Uniform { count: usize, size: usize },
    Measured(Measurements),
    Window(window::Window),
}

/// A horizontal or vertical virtualizer. A uniform axis needs no allocation
/// and answers lookups in constant time. A measured axis builds in linear
/// time, updates one length or looks up an offset in logarithmic time, and
/// iterates the visible items in a single pass. Sizes are at least one cell.
/// Filter hidden items out of the source. Arithmetic saturates at `usize::MAX`.
#[derive(Debug, Clone)]
pub struct VirtualAxis {
    sizes: Sizes,
    gap: usize,
    leading: usize,
    trailing: usize,
}
impl VirtualAxis {
    /// Fixed-size rows or columns, including arbitrarily large logical lists.
    #[must_use]
    pub fn uniform(count: usize, size: usize) -> Self {
        Self {
            sizes: Sizes::Uniform {
                count,
                size: size.max(1),
            },
            gap: 0,
            leading: 0,
            trailing: 0,
        }
    }
    /// Variable-sized entries. Use initial estimates for unknown sizes.
    #[must_use]
    pub fn measured(sizes: impl IntoIterator<Item = usize>) -> Self {
        let sizes = sizes.into_iter().map(|n| n.max(1)).collect();
        Self {
            sizes: Sizes::Measured(Measurements::new(sizes)),
            ..Self::uniform(0, 1)
        }
    }
    /// Replace the measured values in linear time, retaining existing
    /// measured storage, gaps and padding. Zero sizes occupy one cell.
    /// Useful when filtering or reordering a view in the reducer.
    /// A bounded window becomes an ordinary growable measured axis.
    pub fn replace_sizes(&mut self, sizes: impl IntoIterator<Item = usize>) {
        let values = sizes.into_iter().map(|n| n.max(1));
        if let Sizes::Measured(current) = &mut self.sizes {
            current.sizes.clear();
            current.sizes.extend(values);
            current.rebuild();
        } else {
            self.sizes = Sizes::Measured(Measurements::new(values.collect()));
        }
    }

    /// Fixed space between entries. No gap follows the last one.
    #[must_use]
    pub fn gap(mut self, cells: usize) -> Self {
        self.gap = cells;
        self
    }
    /// Add space before and after all items.
    #[must_use]
    pub fn padding(mut self, leading: usize, trailing: usize) -> Self {
        self.leading = leading;
        self.trailing = trailing;
        self
    }
    /// Number of items.
    #[must_use]
    pub fn len(&self) -> usize {
        match &self.sizes {
            Sizes::Uniform { count, .. } => *count,
            Sizes::Measured(m) => m.sizes.len(),
            Sizes::Window(w) => w.len,
        }
    }
    /// Whether this axis is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Scrollable extent including padding, spacing and off-screen items.
    #[must_use]
    pub fn total(&self) -> usize {
        let size = match &self.sizes {
            Sizes::Uniform { count, size } => count.saturating_mul(*size),
            Sizes::Measured(m) => narrow(m.total),
            Sizes::Window(w) => narrow(w.tree.total),
        };
        size.saturating_add(self.leading)
            .saturating_add(self.trailing)
            .saturating_add(self.len().saturating_sub(1).saturating_mul(self.gap))
    }
    /// Resolve the length of a single item.
    #[must_use]
    pub fn size(&self, index: usize) -> Option<usize> {
        match &self.sizes {
            Sizes::Uniform { count, size } => (index < *count).then_some(*size),
            Sizes::Measured(m) => m.sizes.get(index).copied(),
            Sizes::Window(w) => w.size(index),
        }
    }
    /// Point update on a measured axis. Returns false for a uniform axis,
    /// an invalid index, or a length that did not change.
    pub fn measure(&mut self, index: usize, size: usize) -> bool {
        match &mut self.sizes {
            Sizes::Uniform { .. } => false,
            Sizes::Measured(m) => m.set(index, size.max(1)),
            Sizes::Window(w) => w.set(index, size.max(1)),
        }
    }
    /// Append a measured item or extend a uniform axis of the same size.
    /// Returns false on a size mismatch or a full uniform or bounded axis.
    pub fn push(&mut self, size: usize) -> bool {
        let size = size.max(1);
        match &mut self.sizes {
            Sizes::Uniform { count, size: old } => {
                if *old != size || *count == usize::MAX {
                    return false;
                }
                *count += 1;
            }
            Sizes::Measured(m) => m.push(size),
            Sizes::Window(w) => return w.append(size, false),
        }
        true
    }
    /// Absolute starting offset in content cells, including leading padding.
    #[must_use]
    pub fn start(&self, index: usize) -> Option<usize> {
        if index >= self.len() {
            return None;
        }
        let prefix = match &self.sizes {
            Sizes::Uniform { size, .. } => index.saturating_mul(*size),
            Sizes::Measured(m) => narrow(m.prefix(index)),
            Sizes::Window(w) => w.prefix(index),
        };
        Some(
            self.leading
                .saturating_add(prefix)
                .saturating_add(index.saturating_mul(self.gap)),
        )
    }
    fn candidate(&self, cell: usize) -> usize {
        let inner = cell.saturating_sub(self.leading);
        match &self.sizes {
            Sizes::Uniform { count, size } => size
                .checked_add(self.gap)
                .map_or(0, |step| (inner / step).min(*count)),
            Sizes::Measured(m) => m.before(inner as u128, self.gap),
            Sizes::Window(w) => w.before(inner, self.gap),
        }
    }
    /// Hit test an absolute content cell. Spacing and padding have no owner.
    #[must_use]
    pub fn item_at(&self, cell: usize) -> Option<usize> {
        if cell >= self.total() {
            return None;
        }
        let index = self.candidate(cell);
        let start = self.start(index)?;
        (cell.checked_sub(start)? < self.size(index)?).then_some(index)
    }
    /// Compute the scroll offset for an item. The result stays within
    /// the content and respects the current offset for nearest alignment.
    #[must_use]
    pub fn offset_for(
        &self,
        index: usize,
        align: Reveal,
        current: usize,
        extent: usize,
    ) -> Option<usize> {
        let start = self.start(index)?;
        let size = self.size(index)?;
        let end = start.saturating_add(size);
        let offset = match align {
            Reveal::Start => start,
            Reveal::Center => start.saturating_add(size / 2).saturating_sub(extent / 2),
            Reveal::End => end.saturating_sub(extent),
            Reveal::Nearest if start < current || size >= extent => start,
            Reveal::Nearest if end > current.saturating_add(extent) => end.saturating_sub(extent),
            Reveal::Nearest => current,
        };
        Some(offset.min(self.total().saturating_sub(extent)))
    }
    /// Visible placements only, with no allocation or prefix scan. The
    /// caller can pass the same offset to [`Self::item_at`] for pointer input.
    pub fn visible(&self, offset: usize, extent: usize) -> Placements<'_> {
        let index = self.candidate(offset);
        Placements {
            axis: self,
            index,
            start: self.start(index).unwrap_or(usize::MAX),
            offset,
            end: offset.saturating_add(extent),
        }
    }
    /// Range suitable for prefetch. Overscan is an item count on each side.
    #[must_use]
    pub fn range(&self, offset: usize, extent: usize, overscan: usize) -> Range<usize> {
        let Some(first) = self.visible(offset, extent).next() else {
            return 0..0;
        };
        let end = offset.saturating_add(extent);
        let last = self.candidate(end - 1);
        first.index.saturating_sub(overscan)
            ..last
                .saturating_add(1)
                .saturating_add(overscan)
                .min(self.len())
    }

    /// Refine visible estimates plus an item-count overscan in the reducer.
    /// Preserve the first visible row and line or the follower's tail. As
    /// shorter rows reveal neighbours, measure only the newly exposed
    /// indices. Each requested index is visited at most once in this call.
    /// Return `None` from the callback for an already-current measurement.
    /// A uniform axis does not measure any rows. Returns the number changed.
    ///
    /// ```
    /// use rstui_core::{ScrollState, VirtualAxis};
    /// let mut rows = VirtualAxis::measured([4; 100]);
    /// let mut scroll = ScrollState::new();
    /// rows.measure_window(&mut scroll, 12, 2, |_| Some(1));
    /// assert_eq!(rows.visible(scroll.offset(), 12).count(), 12);
    /// assert_eq!(rows.item_at(scroll.offset()), Some(88));
    /// ```
    pub fn measure_window(
        &mut self,
        scroll: &mut ScrollState,
        extent: usize,
        overscan: usize,
        mut measure: impl FnMut(usize) -> Option<usize>,
    ) -> usize {
        scroll.on_content_change(self.total(), extent);
        if extent == 0 || matches!(self.sizes, Sizes::Uniform { .. }) {
            return 0;
        }
        let anchor = self.anchor(scroll, extent, |i| i);
        let mut done = self.len()..self.len();
        let mut changed = 0;
        loop {
            let range = self.range(scroll.offset(), extent, overscan);
            if range.is_empty() || (done.start <= range.start && done.end >= range.end) {
                return changed;
            }
            let prior = changed;
            for i in
                (range.start..range.end.min(done.start)).chain(range.start.max(done.end)..range.end)
            {
                if let Some(size) = measure(i) {
                    changed += usize::from(self.measure(i, size));
                }
            }
            if changed == prior {
                return changed;
            }
            if done.is_empty() {
                done = range;
            } else {
                done = done.start.min(range.start)..done.end.max(range.end);
            }
            self.restore(scroll, extent, &anchor, |&i| Some(i));
        }
    }

    /// Capture the first visible key or tail intent before changing the data.
    #[must_use]
    pub fn anchor<K>(
        &self,
        scroll: &ScrollState,
        extent: usize,
        key: impl FnOnce(usize) -> K,
    ) -> ViewAnchor<K> {
        if scroll.following() {
            return ViewAnchor::Tail;
        }
        let Some(first) = self.visible(scroll.offset(), extent).next() else {
            return ViewAnchor::Offset(scroll.offset());
        };
        ViewAnchor::Item {
            key: key(first.index),
            index: first.index,
            skipped: first.skipped,
            leading: first.offset,
        }
    }
    /// Reconcile a previous anchor against the new index. The lookup receives
    /// a stable key. If the key disappeared, keep the nearest row by index.
    pub fn restore<K>(
        &self,
        scroll: &mut ScrollState,
        extent: usize,
        anchor: &ViewAnchor<K>,
        locate: impl FnOnce(&K) -> Option<usize>,
    ) {
        let offset = match anchor {
            ViewAnchor::Tail => {
                scroll.scroll_to_end(self.total(), extent);
                return;
            }
            ViewAnchor::Offset(n) => *n,
            ViewAnchor::Item {
                key,
                index,
                skipped,
                leading,
            } => {
                let i = locate(key)
                    .filter(|&n| n < self.len())
                    .unwrap_or(*index)
                    .min(self.len().saturating_sub(1));
                let skip = (*skipped).min(self.size(i).unwrap_or(1) - 1);
                self.start(i)
                    .unwrap_or_default()
                    .saturating_add(skip)
                    .saturating_sub(*leading)
            }
        };
        scroll.set_offset(offset);
        scroll.clamp(self.total(), extent);
    }
}

/// A borrowed, restartable traversal of a clipped interval.
#[derive(Debug, Clone)]
pub struct Placements<'a> {
    axis: &'a VirtualAxis,
    index: usize,
    start: usize,
    offset: usize,
    end: usize,
}
impl Iterator for Placements<'_> {
    type Item = Placement;
    fn next(&mut self) -> Option<Self::Item> {
        while self.start < self.end && self.offset < self.end {
            let index = self.index;
            let start = self.start;
            let size = self.axis.size(index)?;
            self.index += 1;
            let end = start.saturating_add(size);
            self.start = end.saturating_add(self.axis.gap);
            if end <= self.offset {
                continue;
            }
            return Some(Placement {
                index,
                start,
                size,
                skipped: self.offset.saturating_sub(start),
                offset: start.saturating_sub(self.offset),
                visible: end.min(self.end) - start.max(self.offset),
            });
        }
        None
    }
}
impl std::iter::FusedIterator for Placements<'_> {}

#[cfg(test)]
mod tests {
    use super::*;
    fn compare(axis: &VirtualAxis, sizes: &[usize]) {
        let mut flat = vec![None; axis.leading];
        for (i, &size) in sizes.iter().enumerate() {
            if i > 0 {
                flat.extend(std::iter::repeat_n(None, axis.gap))
            }
            assert_eq!(axis.start(i), Some(flat.len()));
            flat.extend(std::iter::repeat_n(Some(i), size));
        }
        flat.extend(std::iter::repeat_n(None, axis.trailing));
        assert_eq!(axis.total(), flat.len());
        for off in 0..flat.len() + 3 {
            assert_eq!(axis.item_at(off), flat.get(off).copied().flatten());
            for extent in [0, 1, 3, 12, 50] {
                let mut seen = vec![None; extent];
                let mut first = None;
                let mut last = None;
                for p in axis.visible(off, extent) {
                    assert_eq!(p.start + p.skipped, off + p.offset);
                    assert_eq!(p.size, sizes[p.index]);
                    assert!(p.visible > 0 && p.visible + p.skipped <= p.size);
                    seen[p.offset..p.offset + p.visible].fill(Some(p.index));
                    first.get_or_insert(p.index);
                    last = Some(p.index);
                }
                for (n, &i) in seen.iter().enumerate() {
                    assert_eq!(i, flat.get(off + n).copied().flatten());
                }
                let expected = match (first, last) {
                    (Some(a), Some(b)) => a.saturating_sub(2)..(b + 3).min(sizes.len()),
                    _ => 0..0,
                };
                assert_eq!(axis.range(off, extent, 2), expected);
            }
        }
    }

    #[test]
    fn replace_measurements_preserves_axis_settings_and_capacity() {
        let mut axis = VirtualAxis::uniform(100, 3).padding(1, 4).gap(2);
        axis.replace_sizes([3, 0, 5, 4]);
        compare(&axis, &[3, 1, 5, 4]);
        let capacity = |a: &VirtualAxis| match &a.sizes {
            Sizes::Measured(m) => (m.sizes.capacity(), m.sums.capacity()),
            _ => panic!("expected measurements"),
        };
        let reserved = capacity(&axis);
        for sizes in [&[1, 2, 3][..], &[], &[2, 1, 6, 3]] {
            axis.replace_sizes(sizes.iter().copied());
            compare(&axis, sizes);
            assert_eq!(capacity(&axis), reserved);
        }
        assert!(axis.measure(1, 3));
        assert!(axis.push(2));
        compare(&axis, &[2, 3, 6, 3, 2]);
    }

    #[test]
    fn measurements_insertions_and_gaps_match_flat_cells() {
        for gap in [0, 1, 3] {
            let mut axis = VirtualAxis::measured([]).gap(gap).padding(2, 4);
            let mut sizes = Vec::new();
            compare(&axis, &sizes);
            for i in 0..35 {
                let size = (i * 31 % 7) + 1;
                sizes.push(size);
                assert!(axis.push(size));
                if i % 7 == 0 {
                    compare(&axis, &sizes)
                }
            }
            for i in (0..35).step_by(3) {
                sizes[i] = i % 5 + 1;
                axis.measure(i, sizes[i]);
                compare(&axis, &sizes);
            }
            compare(
                &VirtualAxis::uniform(17, 3).gap(gap).padding(1, 3),
                &[3; 17],
            );
        }
    }

    #[test]
    fn very_large_extents_and_empty_views_are_total() {
        let mut axis = VirtualAxis::uniform(usize::MAX, 1);
        assert_eq!(
            axis.visible(usize::MAX - 1, 5).next().unwrap().index,
            usize::MAX - 1
        );
        assert_eq!(axis.item_at(usize::MAX), None);
        assert_eq!(axis.range(usize::MAX, 2, 3), 0..0);
        assert!(!axis.push(1));
        assert!(!axis.measure(1, 8));
        let mut huge = VirtualAxis::measured([usize::MAX, 12]);
        assert_eq!(huge.total(), usize::MAX);
        assert_eq!(huge.item_at(usize::MAX - 1), Some(0));
        assert!(huge.measure(0, 20));
        assert_eq!(huge.total(), 32);
        assert_eq!(huge.item_at(31), Some(1));
        assert_eq!(huge.offset_for(4, Reveal::Start, 0, 2), None);
        assert_eq!(huge.offset_for(1, Reveal::Center, 20, 8), Some(22));
        assert_eq!(huge.offset_for(0, Reveal::End, 0, 8), Some(12));
    }

    #[test]
    fn history_prepend_and_resize_preserve_reader_until_tail_is_requested() {
        let mut scroll = ScrollState::default();
        scroll.set_offset(22);
        let old = VirtualAxis::uniform(100_000, 5);
        let anchor = old.anchor(&scroll, 15, |i| i + 500);
        let mut new = VirtualAxis::measured(std::iter::repeat_n(5, 100_002));
        new.restore(&mut scroll, 15, &anchor, |&key| Some(key - 498));
        assert_eq!(scroll.offset(), 32);
        new.measure(0, 8);
        new.measure(6, 2);
        new.restore(&mut scroll, 15, &anchor, |&key| Some(key - 498));
        assert_eq!(scroll.offset(), 34);
        assert!(!scroll.following());
        new.restore(&mut scroll, 15, &anchor, |_| None);
        assert_eq!(scroll.offset(), 25);
        scroll.scroll_to_end(new.total(), 15);
        let end = new.anchor(&scroll, 15, |i| i);
        new.push(11);
        new.restore(&mut scroll, 17, &end, |_| panic!());
        assert_eq!(scroll.offset() + 17, new.total());
        assert!(scroll.following());
    }

    #[test]
    fn refining_estimates_keeps_the_same_content_and_measures_each_row_once() {
        for off in [None, Some(802), Some(0), Some(995), Some(usize::MAX)] {
            let mut axis = VirtualAxis::measured([10; 100]);
            let mut scroll = ScrollState::new();
            if let Some(n) = off {
                scroll.set_offset(n);
            }
            let mut seen = [false; 100];
            axis.measure_window(&mut scroll, 20, 2, |i| {
                assert!(!seen[i]);
                seen[i] = true;
                Some(if i == 80 { 8 } else { 1 })
            });
            for row in axis.range(scroll.offset(), 20, 2) {
                assert!(seen[row]);
            }
            assert!(seen.into_iter().filter(|seen| *seen).count() <= 30);
            if off == Some(802) {
                let p = axis.visible(scroll.offset(), 20).next().unwrap();
                assert_eq!((p.index, p.skipped), (80, 2));
            }
            if off.is_none() {
                assert_eq!(scroll.offset() + 20, axis.total());
                assert!(scroll.following());
            }
        }
        let mut empty = VirtualAxis::bounded(0);
        assert_eq!(
            empty.measure_window(&mut ScrollState::new(), 3, 1, |_| unreachable!()),
            0
        );
    }
}
