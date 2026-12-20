//! Rectangular scrolling is opt-in. DEC left/right margins must work on
//! the entire path to the terminal. A TERM value alone cannot prove that.

use crate::scroll::{Row, Scroll};
use rstui_core::{Buffer, Cell, Position, Rect};
use std::io::{self, Write};

#[derive(Clone, Copy)]
pub(crate) enum Motion {
    Rows(Scroll),
    Pane(Pane),
}

impl Motion {
    pub(crate) fn write(self, out: &mut Vec<u8>) -> io::Result<()> {
        match self {
            Self::Rows(rows) => rows.write(out),
            Self::Pane(pane) => pane.write(out),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Pane {
    source: Rect,
    target: Rect,
    exposed: Rect,
}

impl Pane {
    pub(crate) fn detect(previous: &Buffer, current: &Buffer) -> Option<Self> {
        let (source, target) = current.reused_rows(previous)?;
        let area = current.area();
        let distance = source.y.abs_diff(target.y);
        // Only scroll an exact, substantial overlap. For tiny or large jumps
        // the cost of setting margins and refilling the gap can exceed a diff.
        if area.position() != Position::ORIGIN
            || source.width < 8
            || source.width == area.width
            || distance == 0
            || source.height < 3.max(distance.saturating_mul(2))
        {
            return None;
        }
        let y = if target.y < source.y {
            target.bottom()
        } else {
            source.y
        };
        Some(Self {
            source,
            target,
            exposed: Rect::new(source.x, y, source.width, distance),
        })
    }

    fn write(self, out: &mut Vec<u8>) -> io::Result<()> {
        let top = self.source.y.min(self.target.y);
        let bottom = self.source.bottom().max(self.target.bottom());
        let direction = if self.target.y < self.source.y {
            'S'
        } else {
            'T'
        };
        // DECLRMM, DECSLRM, DECSTBM, SU/SD, reset margins and leave
        // DECLRMM. The first correction is always absolutely positioned.
        write!(
            out,
            "\x1b[?69h\x1b[{};{}s\x1b[{};{}r\x1b[{}{direction}\x1b[r\x1b[0;0s\x1b[?69l",
            self.target.x + 1,
            self.target.right(),
            top + 1,
            bottom,
            self.exposed.height,
        )
    }

    pub(crate) fn changes<'a>(
        self,
        previous: &'a Buffer,
        current: &'a Buffer,
        unchanged: Rect,
    ) -> impl Iterator<Item = (Position, &'a Cell)> {
        self.rows(previous, current, unchanged)
            .flat_map(Row::changes)
    }

    pub(crate) fn rows<'a>(
        self,
        previous: &'a Buffer,
        current: &'a Buffer,
        unchanged: Rect,
    ) -> impl Iterator<Item = Row<'a>> {
        let width = usize::from(current.area().width);
        // The terminal moves just this pane. Elsewhere it still shows
        // the previous frame. On a retained background the damage map
        // can rule out large untouched margins on both sides.
        let mut relevant =
            if usize::from(self.source.width) * 2 < width && current.has_sparse_overlay(previous) {
                current.comparison_ranges(previous).map(Iterator::peekable)
            } else {
                None
            };
        current
            .cells()
            .chunks_exact(width)
            .enumerate()
            .flat_map(move |(i, row)| {
                let old = &previous.cells()[i * width..(i + 1) * width];
                let y = i as u16;
                let (first, end) = if let Some(ranges) = &mut relevant {
                    let start = i * width;
                    let mut left = width;
                    let mut right = 0;
                    while let Some(range) = ranges.next_if(|r| r.start < start + width) {
                        left = left.min(range.start - start);
                        right = range.end - start;
                    }
                    (left, right)
                } else {
                    (0, width)
                };
                let edge = (self.exposed.y..self.exposed.bottom()).contains(&y);
                let span = |rect: Rect| {
                    if (rect.y..rect.bottom()).contains(&y) {
                        (usize::from(rect.x), usize::from(rect.right()))
                    } else {
                        (width, width)
                    }
                };
                let moved = span(if edge { self.exposed } else { self.target });
                // The terminal cleared the open end, even where it intersects
                // an otherwise stationary panel. Always paint that whole edge.
                let fixed = if edge && unchanged.intersects(self.exposed) {
                    (width, width)
                } else {
                    span(unchanged)
                };
                let (a, b) = if moved.0 <= fixed.0 {
                    (moved, fixed)
                } else {
                    (fixed, moved)
                };
                let left = if edge && a == moved { a.0..a.1 } else { 0..0 };
                let right = if edge && b == moved { b.0..b.1 } else { 0..0 };
                [
                    (first..a.0.min(end), false),
                    (left, true),
                    (a.1.max(first)..b.0.min(end), false),
                    (right, true),
                    (a.1.max(b.1).max(first)..end, false),
                ]
                .into_iter()
                .filter(|(r, _)| !r.is_empty())
                .map(move |(r, exposed)| Row {
                    pos: Position::new(r.start as u16, y),
                    current: &row[r.clone()],
                    prior: &old[r],
                    exposed,
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CrosstermBackend;
    use rstui_core::{Backend, Color, Line, RowCache, Style};
    use std::rc::Rc;

    #[test]
    fn prefers_wider_copies_only_for_whole_row_scrolling() {
        let plain = CrosstermBackend::new(Vec::new());
        assert!(!plain.prefers_full_row_scroll());
        let rows = plain.with_scroll_regions(true);
        assert!(rows.prefers_full_row_scroll());
        assert!(!rows.with_column_margins(true).prefers_full_row_scroll());
    }

    #[test]
    fn retained_margins_skip_blank_cells_and_repair_both_edges() {
        use rstui_core::{Terminal, TestBackend, WidgetCache};
        let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
        let layer = WidgetCache::new();
        let cache = RowCache::default();
        let rows: Rc<[Line<'static>]> = (0..150)
            .map(|i| Line::from(format!("message {i}")).style(Style::new().fg(Color::Indexed(i))))
            .collect();
        let rect = Rect::new(24, 5, 50, 108);
        let mut draw = |offset, right| {
            term.draw(|frame| {
                layer.render_frame((), frame.area(), frame, |base| {
                    base.render_widget("room log", base.area());
                });
                let buf = frame.buffer_mut();
                assert!(cache.paint(&rows, offset, rect, buf, Cell::EMPTY));
                buf.set_cell((3, 9).into(), if right { '!' } else { '?' }, Style::new());
                buf.set_cell(
                    (380, 20).into(),
                    if right { 'y' } else { 'n' },
                    Style::new(),
                );
                buf.set_cell(
                    (120, 116).into(),
                    if right { 'Y' } else { 'N' },
                    Style::new(),
                );
            })
            .unwrap()
            .buffer
            .clone()
        };
        let before = draw(2, false);
        for offset in [0, 3, 5] {
            let after = draw(offset, true);
            assert!(after.has_sparse_overlay(&before));
            let pane = Pane::detect(&before, &after).unwrap();
            for pinned in [Rect::ZERO, Rect::new(88, 0, 24, 120)] {
                let n: usize = pane
                    .rows(&before, &after, pinned)
                    .map(|row| row.current.len())
                    .sum();
                assert!(n < 4000, "compared {n} cells in unchanged margins");
                let mut replay = before.clone();
                replay.blit(&before, pane.source, pane.target.position());
                replay.fill_region(pane.exposed, Cell::new('?'));
                for (pos, cell) in pane.changes(&before, &after, pinned) {
                    *replay.get_mut(pos).unwrap() = *cell;
                }
                assert_eq!(replay, after);
            }
        }
    }

    #[test]
    fn rectangular_moves_restore_both_margins_and_only_touch_the_moved_pane() {
        let rows: Rc<[Line<'static>]> = (0..80)
            .map(|i| Line::from(format!("line {i}")).style(Style::new().bg(Color::Indexed(i))))
            .collect();
        let cache = RowCache::default();
        let draw = |offset| {
            let mut frame = Buffer::filled(Rect::new(0, 0, 100, 32), Cell::new('.'));
            assert!(cache.paint(
                &rows,
                offset,
                Rect::new(12, 2, 40, 24),
                &mut frame,
                Cell::EMPTY
            ));
            frame
        };
        let before = draw(12);
        for delta in [-4i32, -1, 1, 4] {
            let mut after = draw((12 + delta) as usize);
            after.set_cell((80, 3).into(), '#', Style::new());
            let pane = Pane::detect(&before, &after).unwrap();
            for pinned in [
                Rect::ZERO,
                Rect::new(0, 2, 12, 28),
                Rect::new(52, 0, 20, 32),
            ] {
                let mut screen = before.clone();
                screen.blit(&before, pane.source, pane.target.position());
                for p in pane.exposed.positions() {
                    screen.set_cell(p, '?', Style::new());
                }
                for (p, c) in pane.changes(&before, &after, pinned) {
                    *screen.get_mut(p).unwrap() = *c;
                }
                assert_eq!(screen, after);
            }
            let mut backend = CrosstermBackend::new(Vec::new())
                .with_scroll_regions(true)
                .with_column_margins(true);
            backend.draw_diff(&before, &after).unwrap();
            let dir = if delta > 0 { 'S' } else { 'T' };
            let expected = format!(
                "\x1b[?2026h\x1b[?69h\x1b[13;52s\x1b[3;26r\x1b[{}{dir}\x1b[r\x1b[0;0s\x1b[?69l\x1b[",
                delta.abs()
            );
            assert!(backend.writer().starts_with(expected.as_bytes()));
            let mut plain = CrosstermBackend::new(Vec::new()).with_scroll_regions(true);
            plain.draw_diff(&before, &after).unwrap();
            assert!(!plain.writer().windows(6).any(|s| s == b"\x1b[?69h"));
            after.set_cell((12, 9).into(), '!', Style::new());
            assert!(Pane::detect(&before, &after).is_none());
        }
        assert!(Pane::detect(&before, &draw(12)).is_none());
        assert!(Pane::detect(&before, &draw(21)).is_none());
    }
}
