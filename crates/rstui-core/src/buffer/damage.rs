//! Conservative coverage of cells that may differ from the base fill in a terminal frame.
//! One opaque panel may use a second fill. Outside the marked tiles the
//! base and optional panel describe every cell exactly. Only equal fill
//! descriptions permit skipping cells in successive frames.
//! A clear bit means that a tile still matches these fills. A set
//! bit makes no promise at all. Compare the union of both frames to include
//! erasures. Never use this metadata to infer equality for moved rows.

use super::{Buffer, Cell};
use crate::Rect;
use std::ops::Range;

// Inline and independent of terminal dimensions. At 400×120 each bit
// covers 16 columns and 8 rows. Overestimation only costs comparisons.
const ROWS: usize = 16;
const DISABLED: u8 = u8::MAX;
// After a large write, skip coverage bookkeeping until the next clear.
const DENSE: u8 = DISABLED - 1;

#[derive(Clone, Copy, Debug)]
pub(super) struct Damage {
    rows: [u32; ROWS],
    base: Cell,
    panel: Option<(Rect, Cell)>,
    x: u8,
    y: u8,
}

impl Damage {
    pub(super) const OFF: Self = Self {
        rows: [0; ROWS],
        base: Cell::EMPTY,
        panel: None,
        x: DISABLED,
        y: DISABLED,
    };

    pub(super) fn blank(area: Rect) -> Self {
        if area.area() < 2048 {
            return Self::OFF;
        }
        let x = 16 - area.width.saturating_sub(1).leading_zeros();
        let y = 16 - area.height.saturating_sub(1).leading_zeros();
        Self {
            rows: [0; ROWS],
            base: Cell::EMPTY,
            panel: None,
            x: x.saturating_sub(5) as u8,
            y: y.saturating_sub(4) as u8,
        }
    }

    #[inline]
    pub(super) fn enabled(&self) -> bool {
        self.x < DENSE
    }

    #[inline]
    pub(super) fn tracked(&self) -> bool {
        self.x != DISABLED
    }

    pub(super) fn filled(&mut self, area: Rect, cell: Cell) {
        if self.tracked() {
            *self = Self::blank(area);
            self.base = cell;
        }
    }
    pub(super) fn uniform(&self) -> Option<Cell> {
        (self.enabled() && self.panel.is_none() && self.rows == [0; ROWS]).then_some(self.base)
    }
    pub(super) fn clear_spans(self, area: Rect) -> Option<Spans> {
        if self.base == Cell::EMPTY && self.panel.is_none() {
            self.ranges(&self, area, 5)
        } else {
            None
        }
    }

    // A full-screen backdrop transforms every unmarked cell the same
    // way except for this panel. Keep all marks, even inside the panel.
    pub(super) fn backdrop(&self, panel: Rect, style: crate::Style) -> Option<Self> {
        if !self.enabled() {
            return None;
        }
        let mut next = *self;
        let inner = match self.panel {
            None => self.base,
            Some((r, cell)) if r == panel => cell,
            _ => return None,
        };
        next.base.apply_style(style);
        next.panel = (next.base != inner).then_some((panel, inner));
        Some(next)
    }

    // Keep large fills as a rectangle instead of marking many tiles.
    // A different second panel uses the ordinary conservative path.
    pub(super) fn fill(&mut self, area: Rect, clip: Rect, cell: Cell) {
        if !self.enabled() {
            return;
        }
        let track = match self.panel {
            Some((rect, _)) => rect == clip,
            None => clip.area() >= area.area() / 8,
        };
        if track {
            self.panel = (cell != self.base).then_some((clip, cell));
        } else {
            self.mark(area, clip);
        }
    }

    // Coordinates are relative to the backing grid and known in bounds.
    #[inline]
    pub(super) fn point(&mut self, x: u16, y: u16) {
        if self.enabled() {
            self.rows[usize::from(y >> self.y)] |= 1 << (x >> self.x);
        }
    }

    #[inline]
    pub(super) fn mark(&mut self, area: Rect, rect: Rect) {
        if !self.enabled() {
            return;
        }
        let visible = area.intersection(rect);
        if visible.is_empty() {
            return;
        }
        if visible.area() >= area.area() / 2 {
            self.x = DENSE;
            return;
        }
        let first = (visible.x - area.x) >> self.x;
        let last = (visible.right() - 1 - area.x) >> self.x;
        let mask = (u32::MAX << first) & (u32::MAX >> (31 - last));
        let start = usize::from((visible.y - area.y) >> self.y);
        let end = usize::from((visible.bottom() - 1 - area.y) >> self.y);
        for row in &mut self.rows[start..=end] {
            *row |= mask;
        }
    }

    #[inline]
    pub(super) fn row(&mut self, area: Rect, y: u16, start: u16, end: u16) {
        // Callers already clipped the nonempty span with row_indices.
        let first = (start.max(area.x) - area.x) >> self.x;
        let last = (end.min(area.right()) - 1 - area.x) >> self.x;
        let mask = (u32::MAX << first) & (u32::MAX >> (31 - last));
        self.rows[usize::from((y - area.y) >> self.y)] |= mask;
    }

    // Dense frames cost less as a single contiguous span. Returning None
    // always selects the full scan, including mixed tracked/untracked pairs.
    pub(super) fn ranges(mut self, old: &Self, area: Rect, threshold: u32) -> Option<Spans> {
        if !self.enabled()
            || !old.enabled()
            || area.is_empty()
            || self.base != old.base
            || self.panel != old.panel
        {
            return None;
        }
        debug_assert_eq!((self.x, self.y), (old.x, old.y));
        let mut count = 0;
        for (new, &prev) in self.rows.iter_mut().zip(&old.rows) {
            *new |= prev;
            count += new.count_ones();
        }
        let cells = u64::from(count) << (self.x + self.y);
        if cells * u64::from(threshold) >= u64::from(area.area()) {
            return None;
        }
        Some(Spans {
            tiles: self,
            width: usize::from(area.width),
            height: usize::from(area.height),
            row: 0,
            mask: 0,
            offset: 0,
        })
    }
}

/// Consecutive runs in row-major order. Iteration skips empty bands.
pub(super) struct Spans {
    tiles: Damage,
    width: usize,
    height: usize,
    row: usize,
    mask: u32,
    offset: usize,
}

impl Iterator for Spans {
    type Item = Range<usize>;
    #[inline]
    fn next(&mut self) -> Option<Range<usize>> {
        while self.mask == 0 {
            if self.row >= self.height {
                return None;
            }
            let band = self.row >> self.tiles.y;
            self.mask = self.tiles.rows[band];
            self.offset = self.row * self.width;
            if self.mask == 0 {
                self.row = (band + 1) << self.tiles.y;
                continue;
            }
            self.row += 1;
        }
        let first = self.mask.trailing_zeros();
        let count = (self.mask >> first).trailing_ones();
        // Remove just this run. The shift is in 0..32 for any nonzero mask.
        self.mask &= !(u32::MAX >> (32 - count) << first);
        let start = (first as usize) << self.tiles.x;
        let end = (((first + count) as usize) << self.tiles.x).min(self.width);
        Some(self.offset + start..self.offset + end)
    }
}

impl Buffer {
    pub(crate) fn resize_frame(&mut self, area: Rect) {
        let overlap = self.area.intersection(area);
        self.resize(area);
        self.damage = Damage::blank(area);
        self.damage.mark(area, overlap);
    }

    pub(crate) fn frame(area: Rect) -> Self {
        let mut frame = Self::empty(area);
        frame.damage = Damage::blank(area);
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cell, Color, Modifier, Position, Style, Terminal, TestBackend};

    fn verify_pair(old: &Buffer, new: &Buffer) {
        let area = new.area();
        let reference: Vec<_> = area
            .positions()
            .filter_map(|pos| {
                let c = new.get(pos).unwrap();
                (old.area() != new.area() || old.get(pos) != Some(c)).then_some((pos, *c))
            })
            .collect();
        let actual: Vec<_> = new.diff_iter(old).map(|(p, c)| (p, *c)).collect();
        assert_eq!(actual, reference);
        if old.area() == new.area() {
            let mut display = old.clone();
            display.apply_diff(old, new, Rect::ZERO);
            assert_eq!(display, *new);
        }
        let mut cleared = new.clone();
        cleared.reset();
        assert!(cleared.cells().iter().all(|&c| c == Cell::EMPTY));
    }

    #[test]
    fn tile_coverage_includes_corners_full_runs_and_clipped_last_tiles() {
        for area in [
            Rect::new(13, 15, 400, 120),
            Rect::new(5, 9, 97, 48),
            Rect::new(0, 0, 65535, 1),
            Rect::new(0, 0, 1, 65535),
            Rect::new(310, 170, 64, 32),
            Rect::new(1, 1, 1000, 33),
        ] {
            let mut a = Buffer::frame(area);
            let mut b = Buffer::frame(area);
            a.set_cell(area.position(), 's', Style::new());
            let end = Position::new(area.right() - 1, area.bottom() - 1);
            a.set_cell(end, 't', Style::new());
            b.set_cell(Position::new(area.x, end.y), 'u', Style::new());
            b.set_cell(Position::new(end.x, area.y), 'v', Style::new());
            verify_pair(&a, &b);
            b.paint_region(Rect::new(area.x, end.y, area.width, 1), 'r', Style::new());
            verify_pair(&a, &b);
            a.paint_region(area, 'a', Style::new());
            verify_pair(&a, &b);
            verify_pair(&b, &Buffer::empty(area));
        }
    }

    #[test]
    fn every_write_path_matches_cell_by_cell_reference() {
        let area = Rect::new(17, 5, 400, 120);
        let mut frame = Buffer::frame(area);
        let mut old = Buffer::frame(area);
        let mut seed = 71_u32;
        let mut next = |cap: u16| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed % u32::from(cap)) as u16
        };
        let style = Style::new()
            .bg(Color::Indexed(127))
            .fg(Color::Rgb(3, 99, 255))
            .add_modifier(Modifier::BOLD);
        let stamp = Buffer::filled(Rect::new(0, 0, 12, 4), Cell::new('↗'));
        for n in 0..48 {
            frame.reset();
            for i in 0..n % 13 {
                let x = next(440);
                let y = next(130);
                let pos = Position::new(x, y);
                let r = Rect::new(x, y, next(36), next(6));
                match (i + n) % 9 {
                    0 => {
                        frame.set_str(pos, "a界ø", style);
                    }
                    1 => {
                        if let Some(c) = frame.get_mut(pos) {
                            c.fg = Color::Blue;
                        }
                    }
                    2 => frame.row_slice_mut(y, x..r.right()).fill(Cell::new('b')),
                    3 => frame.paint_region(r, 'c', style),
                    4 => frame.set_style(r, style),
                    5 => frame.fill_region(r, Cell::new('d')),
                    6 => frame.blit(&stamp, stamp.area(), pos),
                    7 => frame.set_cell(pos, 'e', style),
                    _ => frame.clear_region(r),
                }
            }
            verify_pair(&old, &frame);
            std::mem::swap(&mut old, &mut frame);
        }
        frame.reset_area(Rect::new(0, 0, 10, 10));
        verify_pair(&old, &frame);
        old.resize(Rect::new(0, 0, 40, 90));
        verify_pair(&old, &Buffer::frame(old.area()));
    }

    #[test]
    fn short_runs_on_wide_rows_do_not_mark_the_padded_columns() {
        let area = Rect::new(8, 2, 400, 120);
        let mut frame = Buffer::frame(area);
        let mut old = Buffer::frame(area);
        for y in area.top()..area.bottom() {
            let pos = Position::new(area.left(), y);
            let style = Style::new().fg(Color::Green);
            frame.set_runs(
                pos,
                area.width,
                2,
                [("🙂É中", style), (" ab", Style::new())],
            );
            old.set_str(pos, "中 ab", style);
        }
        assert_eq!(frame.damage.rows, old.damage.rows);
        verify_pair(&old, &frame);
        frame.reset();
        for y in area.top()..area.bottom() {
            let pos = Position::new(6, y);
            frame.set_str_clipped(pos, 6, "aδ😃zzz", Style::new().bg(Color::Blue));
        }
        verify_pair(&old, &frame);
    }

    #[test]
    fn repeated_overlays_match_cell_diffs_when_moved_restyled_nested_or_removed() {
        let area = Rect::new(17, 3, 400, 120);
        let mut previous = Buffer::frame(area);
        let mut next = Buffer::frame(area);
        let mut identical_layout = 0;
        let mut sparse = 0;
        for i in 0..96 {
            next.reset();
            let mut untracked = Buffer::empty(area);
            let panel = Rect::new(30 + ((i / 4) % 4) * 12, 5, 152, 113);
            let fill = Cell {
                fg: if i % 12 < 6 {
                    Color::Cyan
                } else {
                    Color::Yellow
                },
                ..Cell::new('é')
            };
            let shade = if i % 16 < 8 {
                Style::new().fg(Color::DarkGray)
            } else {
                Style::new().add_modifier(Modifier::DIM)
            };
            for frame in [&mut next, &mut untracked] {
                frame.set_cell(Position::new(28 + i % 20, 40), 'a', Style::new());
                if i % 13 != 0 {
                    if i % 8 != 0 {
                        frame.set_style_around(area, panel, shade);
                    }
                    if i % 15 != 1 {
                        frame.fill_region(panel, fill);
                    }
                    if i % 7 == 3 {
                        frame.fill_region(Rect::new(50, 10, 167, 47), Cell::new('f'));
                    }
                    if i % 5 == 0 {
                        frame.set_style_around(area, Rect::new(12, 8, 41, 112), shade);
                    }
                    frame.set_cell(Position::new(41 + i, 84), 'x', Style::new());
                }
            }
            assert_eq!(next, untracked);
            if previous.damage.panel == next.damage.panel && next.damage.panel.is_some() {
                identical_layout += 1;
                if next.damage.ranges(&previous.damage, area, 2).is_some() {
                    sparse += 1;
                }
            }
            verify_pair(&previous, &next);
            std::mem::swap(&mut previous, &mut next);
        }
        assert!(identical_layout > 0 && sparse > 0);
    }

    #[test]
    fn uniform_background_can_change_under_sparse_marks() {
        let area = Rect::new(3, 7, 400, 120);
        let mut prior = Buffer::frame(area);
        let mut current = Buffer::frame(area);
        for i in 0..9 {
            let mut expected = Buffer::empty(area);
            for buf in [&mut current, &mut expected] {
                buf.reset();
                if i < 7 {
                    let style = Style::new().bg(Color::Rgb(1, 2, 3));
                    buf.set_style(area, style);
                    buf.paint_region(
                        area,
                        '◦',
                        Style::new().fg(if i < 4 { Color::Cyan } else { Color::Blue }),
                    );
                }
                if i == 3 {
                    buf.fill_region(area, Cell::new('3'));
                }
                if i == 6 {
                    buf.clear_region(area);
                }
                let position = Position::new(37 * i, 15);
                buf.set_str(position, "α z", Style::new().add_modifier(Modifier::BOLD));
                if i == 2 {
                    buf.set_style(area, Style::new().fg(Color::Yellow));
                }
            }
            assert_eq!(current, expected);
            verify_pair(&prior, &current);
            std::mem::swap(&mut prior, &mut current);
        }
    }

    #[test]
    fn partial_reuse_then_erase_in_both_directions() {
        let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
        let panel = Rect::new(5, 7, 120, 33);
        for n in 0..10 {
            term.draw(|f| {
                if n % 3 == 1 {
                    assert!(f.reuse_region(panel));
                }
                if n % 3 == 0 {
                    f.buffer_mut().paint_region(panel, 'p', Style::new());
                }
                f.buffer_mut()
                    .set_str(Position::new(n * 37, 110), "•", Style::new());
            })
            .unwrap();
            let mut reference = Buffer::empty(term.area());
            if n % 3 != 2 {
                reference.paint_region(panel, 'p', Style::new());
            }
            reference.set_str(Position::new(n * 37, 110), "•", Style::new());
            assert_eq!(&reference, term.backend().buffer());
        }
    }
}
