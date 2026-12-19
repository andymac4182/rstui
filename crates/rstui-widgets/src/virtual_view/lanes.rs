use rstui_core::{Buffer, Placement, Position, Rect, Reveal, VirtualAxis, Widget};

#[derive(Debug, Clone)]
struct Lane {
    rows: VirtualAxis,
    indices: Vec<usize>,
}

/// Caller-owned masonry layout. New cards enter the shortest lane, with ties
/// resolved left to right. Correcting a height never moves a card to another
/// lane. Feed new measurements through [`Self::measure`] in the reducer.
#[derive(Debug, Clone)]
pub struct LaneLayout {
    lanes: Vec<Lane>,
    positions: Vec<(usize, usize)>,
}

impl LaneLayout {
    /// Build equal-width vertical lanes with a fixed row gap. Zero lanes
    /// means one. Input sizes are measured in terminal rows.
    #[must_use]
    pub fn new(count: u16, gap: usize, heights: impl IntoIterator<Item = usize>) -> Self {
        let lanes = (0..count.max(1))
            .map(|_| Lane {
                rows: VirtualAxis::measured([]).gap(gap),
                indices: Vec::new(),
            })
            .collect();
        let mut layout = Self {
            lanes,
            positions: Vec::new(),
        };
        for height in heights {
            layout.push(height);
        }
        layout
    }

    /// Append to the shortest lane and return its zero-based lane number.
    pub fn push(&mut self, height: usize) -> usize {
        let (number, lane) = self
            .lanes
            .iter_mut()
            .enumerate()
            .min_by_key(|(_, l)| l.rows.total())
            .expect("at least one lane");
        lane.indices.push(self.positions.len());
        self.positions.push((number, lane.rows.len()));
        lane.rows.push(height);
        number
    }

    /// Change a single item's height in logarithmic time.
    pub fn measure(&mut self, index: usize, height: usize) -> bool {
        let Some(&(n, row)) = self.positions.get(index) else {
            return false;
        };
        self.lanes[n].rows.measure(row, height)
    }

    /// Content height of the tallest lane.
    #[must_use]
    pub fn total(&self) -> usize {
        self.lanes.iter().map(|l| l.rows.total()).max().unwrap_or(0)
    }

    /// Absolute position in lane coordinates, before applying an offset.
    #[must_use]
    pub fn locate(&self, index: usize) -> Option<(usize, usize)> {
        let &(lane, row) = self.positions.get(index)?;
        Some((lane, self.lanes[lane].rows.start(row)?))
    }

    /// Scroll all lanes together to reveal one item.
    #[must_use]
    pub fn offset_for(
        &self,
        index: usize,
        align: Reveal,
        offset: usize,
        extent: usize,
    ) -> Option<usize> {
        let &(lane, row) = self.positions.get(index)?;
        let axis = &self.lanes[lane].rows;
        let start = axis.start(row)?;
        let height = axis.size(row)?;
        let end = start.saturating_add(height);
        let target = match align {
            Reveal::Nearest if start >= offset && end <= offset.saturating_add(extent) => offset,
            Reveal::Nearest if start >= offset && height < extent => end.saturating_sub(extent),
            Reveal::End => end.saturating_sub(extent),
            Reveal::Center => start.saturating_add(height / 2).saturating_sub(extent / 2),
            _ => start,
        };
        Some(target.min(self.total().saturating_sub(extent)))
    }

    fn lane_at(&self, x: u16, width: u16) -> usize {
        (((u32::from(x) + 1) * self.lanes.len() as u32 - 1) / u32::from(width)) as usize
    }
}

/// A variable-height card grid. The callback sees the original item index,
/// the lane number and a clipped destination. Read [`Placement::skipped`]
/// to start inside a partially visible card.
pub struct VirtualMasonry<'a, F> {
    layout: &'a LaneLayout,
    paint: F,
    offset: usize,
}

impl<'a, F: FnMut(Placement, usize, Rect, &mut Buffer)> VirtualMasonry<'a, F> {
    /// Borrow the prepared layout for one frame.
    #[must_use]
    pub fn new(layout: &'a LaneLayout, paint: F) -> Self {
        Self {
            layout,
            paint,
            offset: 0,
        }
    }
    /// Set vertical offset in cells.
    #[must_use]
    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = offset;
        self
    }
    fn top(&self, area: Rect) -> usize {
        self.offset
            .min(self.layout.total().saturating_sub(area.height.into()))
    }
    /// Pointer target in source order. A gap or space below a short lane misses.
    #[must_use]
    pub fn hit_test(&self, area: Rect, pos: Position) -> Option<usize> {
        if !area.contains(pos) {
            return None;
        }
        let lane = &self.layout.lanes[self.layout.lane_at(pos.x - area.x, area.width)];
        let index = lane
            .rows
            .item_at(self.top(area) + usize::from(pos.y - area.y))?;
        lane.indices.get(index).copied()
    }
}

impl<F> Widget for VirtualMasonry<'_, F>
where
    F: FnMut(Placement, usize, Rect, &mut Buffer),
{
    fn render(mut self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let start = usize::from(clip.y - area.y);
        let offset = self.top(area) + start;
        let mut x = clip.x;
        while x < clip.right() {
            let n = self.layout.lane_at(x - area.x, area.width);
            let end = area.x
                + ((n as u32 + 1) * u32::from(area.width) / self.layout.lanes.len() as u32) as u16;
            let right = end.min(clip.right());
            let lane = &self.layout.lanes[n];
            for mut p in lane.rows.visible(offset, clip.height.into()) {
                p.index = lane.indices[p.index];
                p.offset += start;
                let rect = Rect::new(x, area.y + p.offset as u16, right - x, p.visible as u16);
                (self.paint)(p, n, rect, buf);
            }
            x = right;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hit_testing_agrees_with_clipped_and_narrow_lanes() {
        let mut layout = LaneLayout::new(5, 1, [1, 2, 3, 4, 2, 5, 6, 7, 1, 1, 1, 4, 1]);
        assert_eq!(layout.locate(5), Some((0, 2)));
        assert!(layout.measure(0, 4));
        assert_eq!(layout.locate(5), Some((0, 5)));
        assert_eq!(layout.push(30), 2);
        assert_eq!(
            layout.offset_for(13, Reveal::End, 0, 4),
            Some(layout.total() - 4)
        );
        for w in 0..=17 {
            for off in [0, 3, 6, usize::MAX] {
                let area = Rect::new(4, 2, w, 6);
                let mut b = Buffer::empty(Rect::new(5, 3, 10, 4));
                let view = VirtualMasonry::new(&layout, |item, _, r, buf| {
                    assert_eq!(r.intersection(buf.area()), r);
                    buf.fill_region(r, rstui_core::Cell::new((b'A' + item.index as u8) as char));
                })
                .offset(off);
                let expected: Vec<_> = b
                    .area()
                    .positions()
                    .map(|p| view.hit_test(area, p))
                    .collect();
                view.render(area, &mut b);
                for (cell, want) in b.cells().iter().zip(expected) {
                    assert_eq!(cell.symbol, want.map_or(' ', |i| (b'A' + i as u8) as char));
                }
            }
        }
    }
}
