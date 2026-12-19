//! Virtual lists and grids. Callbacks only see items on screen.
//!
//! ```
//! use rstui_core::{Buffer, Rect, VirtualAxis, Widget};
//! use rstui_widgets::VirtualList;
//! let axis = VirtualAxis::uniform(1_000_000, 1);
//! let area = Rect::new(0, 0, 100, 20);
//! let mut buf = Buffer::empty(area);
//! let mut calls = 0;
//! VirtualList::new(&axis, |row, rect, buf| {
//!     calls += 1;
//!     "visible".render(rect, buf);
//! }).offset(800_000).render(area, &mut buf);
//! assert_eq!(calls, 20);
//! ```

mod lanes;
pub use lanes::{LaneLayout, VirtualMasonry};

use rstui_core::{Buffer, Placement, Position, Rect, VirtualAxis, Widget};

/// One contiguous part of a pinned viewport, using half-open intervals.
/// Map a screen cell to its source by adding the distance from the start
/// of `screen` to `content.start`, up to the end of `content`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxisBand {
    /// Cell offsets relative to the viewport, including any empty space.
    pub screen: std::ops::Range<usize>,
    /// Content cells, clipped to the axis. Includes padding and gaps.
    pub content: std::ops::Range<usize>,
    /// Items with at least one visible cell, or `0..0` for an empty band.
    pub items: std::ops::Range<usize>,
}

/// The same scrolled and pinned axis for layout and hit testing. Pins
/// select a number of items at each edge. The leading edge has priority
/// if both groups cannot fit. Pinned items remain part of the same index.
#[derive(Debug, Clone, Copy)]
pub struct AxisWindow<'a> {
    axis: &'a VirtualAxis,
    offset: usize,
    extent: usize,
    leading: usize,
    trailing: usize,
}

impl<'a> AxisWindow<'a> {
    /// Clamp the requested offset against content and viewport sizes.
    #[must_use]
    pub fn new(axis: &'a VirtualAxis, offset: usize, extent: usize) -> Self {
        Self {
            axis,
            offset: offset.min(axis.total().saturating_sub(extent)),
            extent,
            leading: 0,
            trailing: 0,
        }
    }
    /// Fix the first and last item groups in place. When everything fits,
    /// the natural item positions are preserved.
    #[must_use]
    pub fn pinned(mut self, first: usize, last: usize) -> Self {
        let total = self.axis.total();
        if total <= self.extent {
            return self;
        }
        self.leading = if first == 0 {
            0
        } else {
            self.axis.start(first).unwrap_or(total).min(self.extent)
        };
        let last = last.min(self.axis.len().saturating_sub(first));
        let tail = self.axis.start(self.axis.len() - last).unwrap_or(total);
        self.trailing = (total - tail).min(self.extent - self.leading);
        self
    }
    /// Number of cells left for scrolling items between pins.
    #[must_use]
    pub fn body_extent(self) -> usize {
        self.extent - self.leading - self.trailing
    }
    /// Current scroll offset, clamped to the axis.
    #[must_use]
    pub fn offset(self) -> usize {
        self.offset
    }
    /// Scroll an unpinned item into the body. Targeting a pinned item
    /// leaves the offset unchanged. Invalid indices return none.
    #[must_use]
    pub fn offset_for(self, index: usize, align: rstui_core::Reveal) -> Option<usize> {
        let start = self.axis.start(index)?;
        let total = self.axis.total();
        if start < self.leading || start >= total - self.trailing || self.body_extent() == 0 {
            return Some(self.offset);
        }
        let next =
            self.axis
                .offset_for(index, align, self.offset + self.leading, self.body_extent())?;
        Some(
            next.saturating_sub(self.leading)
                .min(total.saturating_sub(self.extent)),
        )
    }
    /// Source coordinate, including gaps, at a relative screen cell.
    #[must_use]
    pub fn logical(self, cell: usize) -> Option<usize> {
        if cell >= self.extent {
            return None;
        }
        let delta = if cell < self.leading {
            0
        } else if cell >= self.extent - self.trailing {
            self.axis.total() - self.extent
        } else {
            self.offset
        };
        let logical = delta + cell;
        (logical < self.axis.total()).then_some(logical)
    }
    /// Logical item at a relative screen cell. Padding and gaps miss.
    #[must_use]
    pub fn hit(self, cell: usize) -> Option<usize> {
        self.axis.item_at(self.logical(cell)?)
    }
    /// Leading pins, scrolling body and trailing pins. Empty bands are
    /// preserved. Use the item ranges for prefetch or inspection without
    /// enumerating every visible item.
    #[must_use]
    pub fn bands(self) -> [AxisBand; 3] {
        let total = self.axis.total();
        let tail = self.extent - self.trailing;
        let band = |screen: std::ops::Range<usize>, shift: usize| {
            let content = (screen.start + shift).min(total)..(screen.end + shift).min(total);
            let items = self.axis.range(content.start, content.len(), 0);
            AxisBand {
                screen,
                content,
                items,
            }
        };
        [
            band(0..self.leading, 0),
            band(self.leading..tail, self.offset),
            band(tail..self.extent, total.saturating_sub(self.extent)),
        ]
    }
    /// Candidate item intervals for the leading, scrolling and trailing
    /// segments. Include the preceding cell so a clipped interior gap of
    /// a merged span can still belong to the item on its left.
    pub(crate) fn intervals(self) -> [(usize, usize); 3] {
        let tail = self.extent - self.trailing;
        let band = |begin: usize, end: usize| {
            if begin >= end {
                return (0, 0);
            }
            let low = begin.saturating_sub(1);
            let indices = self.axis.range(low, end - low, 0);
            (indices.start, indices.end)
        };
        [
            band(0, self.leading),
            band(self.leading + self.offset, tail + self.offset),
            band(self.axis.total() - self.trailing, self.axis.total()),
        ]
    }

    /// Project a merged range of items, including interior gaps. Frozen
    /// panes clip independently. Each fragment retains the original item
    /// index and reports how much content was clipped before it.
    pub fn fragments(self, items: std::ops::Range<usize>) -> impl Iterator<Item = Placement> {
        let index = items.start;
        let start = self.axis.start(index).unwrap_or(usize::MAX);
        let end = items
            .end
            .min(self.axis.len())
            .checked_sub(1)
            .and_then(|i| Some(self.axis.start(i)?.saturating_add(self.axis.size(i)?)))
            .unwrap_or(0);
        let tail = self.extent - self.trailing;
        [
            (0, self.leading, 0),
            (self.leading, tail, self.offset),
            (
                tail,
                self.extent,
                self.axis.total().saturating_sub(self.extent),
            ),
        ]
        .into_iter()
        .filter_map(move |(lo, hi, delta)| {
            let a = start.max(lo + delta);
            let b = end.min(hi + delta);
            (a < b).then(|| Placement {
                index,
                start,
                size: end - start,
                offset: a - delta,
                skipped: a - start,
                visible: b - a,
            })
        })
    }
    /// Intersecting items in screen order, offsets relative to the viewport.
    pub fn visible(self) -> impl Iterator<Item = Placement> + Clone + 'a {
        self.visible_in(0, self.extent)
    }
    pub(crate) fn visible_in(
        self,
        from: usize,
        to: usize,
    ) -> impl Iterator<Item = Placement> + Clone + 'a {
        let tail = self.extent - self.trailing;
        let segment = move |lo: usize, hi: usize, delta: usize| {
            let begin = lo.max(from);
            let end = hi.min(to);
            self.axis
                .visible(begin.saturating_add(delta), end.saturating_sub(begin))
                .map(move |mut p| {
                    p.offset += begin;
                    p
                })
        };
        segment(0, self.leading, 0)
            .chain(segment(self.leading, tail, self.offset))
            .chain(segment(
                tail,
                self.extent,
                self.axis.total().saturating_sub(self.extent),
            ))
    }
}

/// Draw only the visible rows (or columns) of a large source. Use
/// [`Placement::skipped`] to start within a partially clipped item.
/// The callback must respect the supplied rectangle.
pub struct VirtualList<'a, F> {
    axis: &'a VirtualAxis,
    paint: F,
    offset: usize,
    first: usize,
    last: usize,
    horizontal: bool,
    reverse: bool,
}
impl<'a, F: FnMut(Placement, Rect, &mut Buffer)> VirtualList<'a, F> {
    /// Provide indexed sizes and a callback for each visible item.
    pub fn new(axis: &'a VirtualAxis, paint: F) -> Self {
        Self {
            axis,
            paint,
            offset: 0,
            first: 0,
            last: 0,
            horizontal: false,
            reverse: false,
        }
    }
    /// Scroll by this many content cells.
    #[must_use]
    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = offset;
        self
    }
    /// Pin a number of items at the start and end.
    #[must_use]
    pub fn pinned(mut self, first: usize, last: usize) -> Self {
        self.first = first;
        self.last = last;
        self
    }
    /// Lay out columns from left to right.
    #[must_use]
    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }
    /// Place item zero at the bottom (or right). Offset and pin counts
    /// still start at item zero. Text within each item reads normally.
    #[must_use]
    pub fn reversed(mut self) -> Self {
        self.reverse = true;
        self
    }

    fn window(&self, area: Rect) -> AxisWindow<'a> {
        let size = if self.horizontal {
            area.width
        } else {
            area.height
        };
        AxisWindow::new(self.axis, self.offset, size as usize).pinned(self.first, self.last)
    }
    /// Locate a source item under a screen coordinate.
    #[must_use]
    pub fn hit_test(&self, area: Rect, pos: Position) -> Option<usize> {
        if !area.contains(pos) {
            return None;
        }
        let cell = if self.horizontal {
            pos.x - area.x
        } else {
            pos.y - area.y
        };
        let window = self.window(area);
        window.hit(if self.reverse {
            window.extent - cell as usize - 1
        } else {
            cell as usize
        })
    }
}
impl<F> Widget for VirtualList<'_, F>
where
    F: FnMut(Placement, Rect, &mut Buffer),
{
    fn render(mut self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let (from, len) = if self.horizontal {
            (clip.x - area.x, clip.width)
        } else {
            (clip.y - area.y, clip.height)
        };
        let window = self.window(area);
        let start = if self.reverse {
            window.extent - usize::from(from) - usize::from(len)
        } else {
            usize::from(from)
        };
        for mut p in window.visible_in(start, start + usize::from(len)) {
            if self.reverse {
                p.offset = window.extent - p.offset - p.visible;
                p.skipped = p.size - p.skipped - p.visible;
            }
            let rect = if self.horizontal {
                Rect::new(
                    area.x + p.offset as u16,
                    clip.y,
                    p.visible as u16,
                    clip.height,
                )
            } else {
                Rect::new(
                    clip.x,
                    area.y + p.offset as u16,
                    clip.width,
                    p.visible as u16,
                )
            };
            (self.paint)(p, rect, buf);
        }
    }
}

/// A two-axis viewport. Fixed and measured rows and columns can be
/// combined. The callback receives row, column and the clipped cell rect.
pub struct VirtualGrid<'a, F> {
    rows: &'a VirtualAxis,
    cols: &'a VirtualAxis,
    paint: F,
    offset: (usize, usize),
    pins: [usize; 4],
}
impl<'a, F: FnMut(Placement, Placement, Rect, &mut Buffer)> VirtualGrid<'a, F> {
    /// The two axes are indexed independently. No data matrix is allocated.
    pub fn new(rows: &'a VirtualAxis, cols: &'a VirtualAxis, paint: F) -> Self {
        Self {
            rows,
            cols,
            paint,
            offset: (0, 0),
            pins: [0; 4],
        }
    }
    /// Vertical and horizontal scroll offsets in cells.
    #[must_use]
    pub fn offsets(mut self, vertical: usize, horizontal: usize) -> Self {
        self.offset = (vertical, horizontal);
        self
    }
    /// Pin item counts at the top, bottom, left and right edges.
    #[must_use]
    pub fn pinned(mut self, top: usize, bottom: usize, left: usize, right: usize) -> Self {
        self.pins = [top, bottom, left, right];
        self
    }
    fn windows(&self, area: Rect) -> (AxisWindow<'a>, AxisWindow<'a>) {
        let [top, bottom, left, right] = self.pins;
        (
            AxisWindow::new(self.rows, self.offset.0, area.height as usize).pinned(top, bottom),
            AxisWindow::new(self.cols, self.offset.1, area.width as usize).pinned(left, right),
        )
    }
    /// Row and column index under the pointer, with pins and gaps applied.
    #[must_use]
    pub fn hit_test(&self, area: Rect, pos: Position) -> Option<(usize, usize)> {
        if !area.contains(pos) {
            return None;
        }
        let (rows, cols) = self.windows(area);
        Some((
            rows.hit((pos.y - area.y) as usize)?,
            cols.hit((pos.x - area.x) as usize)?,
        ))
    }
}
impl<F> Widget for VirtualGrid<'_, F>
where
    F: FnMut(Placement, Placement, Rect, &mut Buffer),
{
    fn render(mut self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let (rows, cols) = self.windows(area);
        let left = (clip.x - area.x) as usize;
        let top = (clip.y - area.y) as usize;
        let columns = cols.visible_in(left, left + clip.width as usize);
        for row in rows.visible_in(top, top + clip.height as usize) {
            for col in columns.clone() {
                let rect = Rect::new(
                    area.x + col.offset as u16,
                    area.y + row.offset as u16,
                    col.visible as u16,
                    row.visible as u16,
                );
                (self.paint)(row, col, rect, buf);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bands_match_hits_and_placements_even_in_gaps_and_clipped_pins() {
        let axis = VirtualAxis::measured([1, 3, 7, 1, 4]).gap(2).padding(2, 4);
        for extent in 0..axis.total() + 3 {
            for offset in 0..axis.total() + 3 {
                for (start, end) in [(0, 0), (1, 2), (4, 2), (0, 8), (8, 0)] {
                    let window = AxisWindow::new(&axis, offset, extent).pinned(start, end);
                    let bands = window.bands();
                    assert_eq!(
                        bands
                            .iter()
                            .flat_map(|b| b.screen.clone())
                            .collect::<Vec<_>>(),
                        (0..extent).collect::<Vec<_>>()
                    );
                    for b in bands {
                        let mut hits = Vec::new();
                        for (i, cell) in b.screen.clone().enumerate() {
                            assert_eq!(
                                window.logical(cell),
                                (i < b.content.len()).then_some(b.content.start + i)
                            );
                            if let Some(id) = window.hit(cell) {
                                hits.push(id);
                            }
                        }
                        hits.dedup();
                        assert_eq!(hits, b.items.collect::<Vec<_>>());
                    }
                }
            }
        }
        let huge = VirtualAxis::uniform(usize::MAX, 1);
        let b = AxisWindow::new(&huge, usize::MAX, 120).pinned(1, 2).bands();
        assert_eq!(b[2].items, usize::MAX - 2..usize::MAX);
    }

    #[test]
    fn hit_matches_paint_for_all_cells_and_pins() {
        let axis = VirtualAxis::measured([1, 3, 4, 2, 9, 5])
            .gap(1)
            .padding(1, 2);
        for width in 0..=38 {
            for offset in [0, 2, 4, 9, 11, usize::MAX] {
                for pins in [(0, 0), (1, 2), (2, 1), (4, 4), (6, 0), (0, 6)] {
                    let window = AxisWindow::new(&axis, offset, width).pinned(pins.0, pins.1);
                    let mut cells = vec![None; width];
                    for p in window.visible() {
                        for cell in &mut cells[p.offset..p.offset + p.visible] {
                            assert!(cell.replace(p.index).is_none());
                        }
                    }
                    for (cell, owner) in cells.into_iter().enumerate() {
                        assert_eq!(window.hit(cell), owner);
                    }
                    assert_eq!(window.hit(width), None);
                }
            }
        }
    }

    #[test]
    fn million_square_grid_touches_only_a_clipped_window() {
        let axis = VirtualAxis::uniform(1_000_000, 1);
        let area = Rect::new(2, 3, 400, 120);
        let mut buffer = Buffer::empty(Rect::new(4, 4, 8, 7));
        let mut visible = 0;
        let grid = VirtualGrid::new(&axis, &axis, |row, col, r, buf| {
            assert!(buf.area().contains(Position::new(r.x, r.y)));
            assert_eq!(row.index, 500_000 + usize::from(r.y - 3));
            assert_eq!(col.index, 100_000 + usize::from(r.x - 2));
            visible += 1;
        })
        .pinned(1, 1, 2, 1)
        .offsets(500_000, 100_000);
        assert_eq!(grid.hit_test(area, Position::new(2, 3)), Some((0, 0)));
        assert_eq!(
            grid.hit_test(area, Position::new(401, 122)),
            Some((999_999, 999_999))
        );
        grid.render(area, &mut buffer);
        assert_eq!(visible, 56);
    }

    #[test]
    fn horizontal_list_accounts_for_partial_items_and_left_clip() {
        let axis = VirtualAxis::uniform(100, 5).gap(1);
        let area = Rect::new(3, 1, 9, 4);
        let mut buffer = Buffer::empty(Rect::new(4, 2, 8, 4));
        let mut parts = Vec::new();
        let view = VirtualList::new(&axis, |p, r, _| parts.push((p.index, p.skipped, r)))
            .horizontal()
            .offset(2);
        assert_eq!(view.hit_test(area, Position::new(6, 1)), None);
        assert_eq!(view.hit_test(area, Position::new(7, 1)), Some(1));
        view.render(area, &mut buffer);
        assert_eq!(
            parts,
            [(0, 3, Rect::new(4, 2, 2, 3)), (1, 0, Rect::new(7, 2, 5, 3))]
        );
    }

    #[test]
    fn reverse_clipping_preserves_reading_order_inside_items_and_hits() {
        let axis = VirtualAxis::measured([2, 7, 2, 3, 4]).gap(1);
        for offset in 0..=20 {
            let area = Rect::new(2, 4, 5, 12);
            let mut buf = Buffer::empty(Rect::new(3, 6, 2, 9));
            let list = VirtualList::new(&axis, |row, rect, buf| {
                for p in rect.positions() {
                    let line = row.skipped + usize::from(p.y - rect.y);
                    let n = (row.index * 10 + line) as u8;
                    buf.set_cell(p, char::from(b'!' + n), rstui_core::Style::new());
                }
            })
            .reversed()
            .pinned(1, 1)
            .offset(offset);
            let expected: Vec<_> = buf
                .area()
                .positions()
                .map(|p| list.hit_test(area, p))
                .collect();
            list.render(area, &mut buf);
            for (i, pos) in buf.area().positions().enumerate() {
                let symbol = buf.get(pos).unwrap().symbol;
                let val = (symbol as usize).checked_sub('!' as usize);
                assert_eq!(val.map(|n| n / 10), expected[i]);
                if let Some(n) = val {
                    let cell = 11 - usize::from(pos.y - area.y);
                    let logical = cell
                        + if cell < 3 {
                            0
                        } else if cell >= 8 {
                            axis.total() - 12
                        } else {
                            offset.min(axis.total() - 12)
                        };
                    let index = n / 10;
                    assert_eq!(
                        n % 10,
                        axis.size(index).unwrap() - 1 - (logical - axis.start(index).unwrap())
                    );
                }
            }
        }
    }
}
