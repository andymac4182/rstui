//! Cell-based pointer resizing for tables, grids and drawers.
//!
//! Capture once on pointer down. Each move is relative to that original
//! press. Intermediate reports can be folded, dropped by the terminal or
//! repeated without accumulating rounding error. On release, apply the
//! final position even if the terminal sent no motion events. Discard the
//! capture on focus loss or layout change.

use rstui_core::{Direction, Position, Rect};

/// Press-time geometry of a moving divider. Stores only terminal cells,
/// with no reference back to the table, drawer or layout.
///
/// ```
/// use rstui_core::{Constraint, Position, Rect};
/// use rstui_widgets::Grid;
///
/// let area = Rect::new(2, 4, 41, 10);
/// let mut columns = [Constraint::Length(12), Constraint::Fill(1)];
/// let rows = [Constraint::Fill(1)];
/// let grid = Grid::from_slices(&rows, &columns).column_spacing(1);
/// let (left, drag) = grid.column_resize_at(area, Position::new(14, 6)).unwrap();
/// let (a, b) = drag.sizes_at(Position::new(19, 6));
/// columns[left] = Constraint::Length(a);
/// columns[left + 1] = Constraint::Length(b);
/// assert_eq!((a, b), (17, 23));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResizeDrag {
    direction: Direction,
    anchor: u16,
    initial: u16,
    span: u16,
    reverse: bool,
    min: u16,
    max: u16,
}

impl ResizeDrag {
    fn project(direction: Direction, pos: Position) -> u16 {
        match direction {
            Direction::Horizontal => pos.x,
            Direction::Vertical => pos.y,
        }
    }

    pub(crate) fn edge(
        direction: Direction,
        pos: Position,
        initial: u16,
        span: u16,
        reverse: bool,
    ) -> Self {
        Self {
            direction,
            anchor: Self::project(direction, pos),
            initial,
            span,
            reverse,
            min: 0,
            max: span,
        }
    }

    /// Pick a gap between two visible tracks. Adjacent tracks with no
    /// spacing use the last cell of the first track as the grab point.
    pub(crate) fn between(
        direction: Direction,
        tracks: &[Rect],
        pos: Position,
    ) -> Option<(usize, Self)> {
        let axis = |rect: Rect| match direction {
            Direction::Horizontal => (rect.x, rect.width, rect.right()),
            Direction::Vertical => (rect.y, rect.height, rect.bottom()),
        };
        let pointer = Self::project(direction, pos);
        for (i, pair) in tracks.windows(2).enumerate() {
            let (_, before, end) = axis(pair[0]);
            let (next, after, _) = axis(pair[1]);
            if before == 0 || after == 0 || next < end {
                continue;
            }
            let start = if end == next {
                end.saturating_sub(1)
            } else {
                end
            };
            if (start..next).contains(&pointer) {
                let span = before.saturating_add(after);
                return Some((
                    i,
                    Self::edge(direction, pos, before, span, false).limits(1, span - 1),
                ));
            }
        }
        None
    }

    /// Set the lower and upper bounds for the moving part. Clip both to
    /// the available space, giving the minimum precedence. The default
    /// for a pair of tracks leaves at least one cell in each.
    #[must_use]
    pub fn limits(mut self, min: u16, max: u16) -> Self {
        self.min = min.min(self.span);
        self.max = max.clamp(self.min, self.span);
        self
    }

    /// Axis along which this divider moves.
    #[must_use]
    pub fn direction(self) -> Direction {
        self.direction
    }

    /// Size before dragging, useful for undoing a cancelled gesture.
    #[must_use]
    pub fn initial(self) -> u16 {
        self.initial
    }

    /// Width or height at the new pointer location, in terminal cells.
    /// A drawer attached to the right or bottom grows toward the origin.
    #[must_use]
    pub fn size_at(self, pos: Position) -> u16 {
        let change = i32::from(Self::project(self.direction, pos)) - i32::from(self.anchor);
        let size = i32::from(self.initial) + if self.reverse { -change } else { change };
        size.clamp(i32::from(self.min), i32::from(self.max)) as u16
    }

    /// New sizes of two adjacent tracks. Their combined size is invariant.
    /// The gap belongs to neither track.
    #[must_use]
    pub fn sizes_at(self, pos: Position) -> (u16, u16) {
        let size = self.size_at(pos);
        (size, self.span - size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Block, DataColumn, DataTable, DataTableState, Drawer, DrawerSide, Grid, Row, Table,
    };
    use rstui_core::Constraint::{Fill, Length};

    #[test]
    fn drawer_grabs_only_the_moving_edge_and_clips_in_both_directions() {
        use DrawerSide::{Bottom, Left, Right, Top};
        let area = Rect::new(11, 20, 35, 24);
        for (side, start, grow, shrink, height) in [
            (Left, (20, 30), (22, 60), (16, 20), false),
            (Right, (36, 30), (34, 0), (40, 10), false),
            (Top, (40, 29), (2, 31), (19, 25), true),
            (Bottom, (30, 34), (1, 32), (42, 38), true),
        ] {
            let pos = Position::new(start.0, start.1);
            let drawer = Drawer::new()
                .side(side)
                .open(true)
                .size(Length(10))
                .block(Block::bordered());
            let drag = drawer.resize_at(area, pos).unwrap();
            assert_eq!(drag.direction() == Direction::Vertical, height);
            assert_eq!(drag.initial(), 10);
            assert_eq!(drag.size_at(pos), 10);
            assert_eq!(drag.size_at(Position::new(grow.0, grow.1)), 12);
            assert_eq!(drag.size_at(Position::new(shrink.0, shrink.1)), 6);
            let (min, max) = if matches!(side, Left | Top) {
                (Position::new(0, 0), Position::new(u16::MAX, u16::MAX))
            } else {
                (Position::new(u16::MAX, u16::MAX), Position::new(0, 0))
            };
            assert_eq!(drag.size_at(min), 0);
            assert_eq!(drag.size_at(max), if height { 24 } else { 35 });
            assert_eq!(drag.limits(4, 14).size_at(min), 4);
            assert_eq!(drag.limits(4, 14).size_at(max), 14);
            assert_eq!(drag.limits(4, 1).size_at(pos), 4);
            for point in area.positions() {
                let on_edge = drawer.panel(area).contains(point)
                    && if height {
                        point.y == pos.y
                    } else {
                        point.x == pos.x
                    };
                assert_eq!(drawer.resize_at(area, point).is_some(), on_edge);
            }
            assert!(drawer.open(false).resize_at(area, pos).is_none());
        }
    }

    #[test]
    fn grid_drag_preserves_the_gap_and_replays_from_the_original_geometry() {
        let area = Rect::new(3, 7, 43, 24);
        for gap in 0..5 {
            let grid = Grid::new([Length(8), Fill(1)], [Length(11), Fill(1)])
                .spacing(gap)
                .block(Block::bordered());
            let a = grid.cell(area, 0, 0).unwrap();
            let b = grid.cell(area, 1, 1).unwrap();
            for p in area.positions() {
                let col = grid.column_resize_at(area, p);
                let row = grid.row_resize_at(area, p);
                let start_x = a.right() - u16::from(gap == 0);
                let start_y = a.bottom() - u16::from(gap == 0);
                assert_eq!(
                    col.is_some(),
                    grid.inner(area).contains(p) && (start_x..b.x).contains(&p.x)
                );
                assert_eq!(
                    row.is_some(),
                    grid.inner(area).contains(p) && (start_y..b.y).contains(&p.y)
                );
                if let Some((i, drag)) = col {
                    assert_eq!(i, 0);
                    assert_eq!(drag.sizes_at(Position::new(0, 0)), (1, 40 - gap));
                    assert_eq!(drag.sizes_at(Position::new(p.x + 4, 0)), (15, b.width - 4));
                    assert_eq!(drag.sizes_at(p), (a.width, b.width));
                }
                if let Some((i, drag)) = row {
                    assert_eq!(i, 0);
                    assert_eq!(drag.sizes_at(Position::new(0, u16::MAX)), (21 - gap, 1));
                    assert_eq!(drag.sizes_at(Position::new(0, p.y + 2)), (10, b.height - 2));
                    assert_eq!(drag.sizes_at(p), (a.height, b.height));
                }
            }
        }
        let tiny = Grid::new([Fill(1)], [Length(0), Fill(1)]);
        assert!(tiny.column_resize_at(area, area.position()).is_none());
        assert!(tiny.row_resize_at(Rect::ZERO, area.position()).is_none());
    }

    #[test]
    fn table_headers_share_handles_with_scrolled_data_tables() {
        let area = Rect::new(8, 11, 30, 6);
        let widths = [Length(5), Length(7), Length(10)];
        let table = Table::new([], widths)
            .column_spacing(2)
            .block(Block::bordered());
        let at = Position::new(14, 12);
        assert_eq!(table.column_resize_at(area, at), None);
        let table = table.header(Row::new(["a", "b", "c"]));
        let (i, drag) = table.column_resize_at(area, at).unwrap();
        assert_eq!(i, 0);
        assert_eq!(drag.sizes_at(at), (5, 7));
        assert_eq!(drag.sizes_at(Position::new(16, 10)), (7, 5));
        let mut state = DataTableState::new();
        let columns = widths.map(|width| DataColumn::new("x").width(width));
        let data = DataTable::new(&columns, &[], &[], &state)
            .column_spacing(2)
            .block(Block::bordered());
        for pos in area.positions() {
            assert_eq!(
                table.column_resize_at(area, pos),
                data.column_resize_at(area, pos)
            );
        }
        assert_eq!(data.config(true).column_resize_at(area, at), None);
        state.scroll_columns_by(1, 3, 1);
        let data = DataTable::new(&columns, &[], &[], &state)
            .column_spacing(2)
            .block(Block::bordered());
        let (i, drag) = data.column_resize_at(area, Position::new(16, 12)).unwrap();
        assert_eq!(i, 1);
        // The solver gives two unused cells to the last fixed track.
        assert_eq!(data.header_rect(area, 2).unwrap().width, 12);
        assert_eq!(drag.sizes_at(Position::new(16, 12)), (7, 12));
        assert_eq!(data.column_resize_at(area, Position::new(9, 12)), None);
    }
}
