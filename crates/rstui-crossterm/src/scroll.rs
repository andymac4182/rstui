//! Estimate beneficial vertical moves, then verify every affected region.
//! Bad estimates can only cost bytes. They must never skip a correction.

use rstui_core::{Buffer, Cell, Position};
use std::io::Write;

/// Restrict automatic use to known families in a full-screen shell.
/// A custom writer opts in explicitly.
pub(crate) fn supported(term: &str) -> bool {
    matches!(
        term.split('-').next(),
        Some("xterm" | "screen" | "tmux" | "alacritty" | "foot" | "wezterm")
    )
}

/// Matching row slices after a terminal move. Exposed cells have no
/// trusted prior value, even if the old and new images agree.
pub(crate) struct Row<'a> {
    pub(crate) pos: Position,
    pub(crate) current: &'a [Cell],
    pub(crate) prior: &'a [Cell],
    pub(crate) exposed: bool,
}

impl<'a> Row<'a> {
    pub(crate) fn changes(self) -> impl Iterator<Item = (Position, &'a Cell)> {
        self.current
            .iter()
            .zip(self.prior)
            .enumerate()
            .filter_map(move |(i, (new, old))| {
                (self.exposed || new != old)
                    .then_some((Position::new(self.pos.x + i as u16, self.pos.y), new))
            })
    }
}

/// Inclusive, zero-based full-width row margins.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Scroll {
    top: u16,
    bottom: u16,
    up: bool,
    distance: u16,
}

#[derive(Default)]
struct Band {
    start: u16,
    score: i32,
    best: i32,
    first: u16,
    last: u16,
}

impl Band {
    // Maximum-sum contiguous band. Row y compares y and y+1. Including
    // both ends in the margins also accounts for the newly exposed row.
    fn push(&mut self, y: u16, saved: i32) {
        self.score += saved;
        if self.score <= 0 {
            self.start = y + 1;
            self.score = 0;
        } else if self.score > self.best {
            self.best = self.score;
            self.first = self.start;
            self.last = y + 1;
        }
    }
}

const STEP: usize = 16;

impl Scroll {
    // A proven move needs just one scan of the old cells. Estimate
    // savings inside the pane against the cost of repairing its sidebars.
    // Change the sample phase on each row to catch fixed-column counters.
    fn from_reuse(previous: &Buffer, current: &Buffer, width: usize) -> Option<Self> {
        let (source, target) = current.reused_rows(previous)?;
        let distance = source.y.abs_diff(target.y);
        if distance == 0
            || source.height < 4.max(distance.saturating_mul(2))
            || usize::from(source.width) * 2 < width
        {
            return None;
        }

        let pane = usize::from(target.x)..usize::from(target.right());
        let mut score = 0i32;
        let mut useful = 0;
        let cells = previous.cells();
        for row in 0..usize::from(target.height) {
            let from = (usize::from(source.y) + row) * width;
            let to = (usize::from(target.y) + row) * width;
            let a = &cells[from..from + width];
            let b = &cells[to..to + width];
            let mut saved = 0i32;
            let phase = (row * 5 + STEP / 2) % STEP;
            for x in (phase..width).step_by(STEP) {
                if a[x].symbol != b[x].symbol {
                    saved += if pane.contains(&x) { 1 } else { -1 };
                }
            }
            useful += i32::from(saved > 0);
            score += saved;
        }
        // Disjoint changes also cost cursor moves. Accept a smaller
        // glyph saving than for a move inferred only from samples.
        // Charge every newly exposed row. A three-line wheel step
        // should only move a band when the overlap pays for the refill.
        let divisor = if distance <= 3 { 6 } else { 4 };
        let refill = i32::from(distance) * (width / (divisor * STEP)) as i32;
        (useful >= 3 && score > refill + 3).then_some(Self {
            top: source.y.min(target.y),
            bottom: source.bottom().max(target.bottom()) - 1,
            up: target.y < source.y,
            distance,
        })
    }
    pub(crate) fn detect(previous: &Buffer, current: &Buffer) -> Option<Self> {
        let area = current.area();
        if area != previous.area()
            || area.x != 0
            || area.y != 0
            || area.width < 24
            || area.height < 6
        {
            return None;
        }
        let width = usize::from(area.width);
        if let Some(scroll) = Self::from_reuse(previous, current, width) {
            return Some(scroll);
        }
        // The sparse diff already skips the immutable background. Motion
        // detection would scan those same rows again on every pointer move.
        if current.has_sparse_overlay(previous) {
            return None;
        }
        let mut up = Band::default();
        let mut down = Band::default();
        // A changed sample matching a neighbour is one potential saving.
        // Moving an unchanged sample away from its match costs one. Equal
        // neighbours contribute nothing in either direction. Sample glyphs
        // only: actual glyphs AND attributes are compared in changes().
        for y in 0..area.height - 1 {
            let start = usize::from(y) * width;
            let a = &previous.cells()[start..start + width * 2];
            let b = &current.cells()[start..start + width * 2];
            let (mut u, mut d) = (0, 0);
            for x in (STEP / 2..width).step_by(STEP) {
                let above = a[x].symbol;
                let below = a[x + width].symbol;
                if above != below {
                    let hi = b[x].symbol;
                    let lo = b[x + width].symbol;
                    u += i32::from(hi == below) - i32::from(hi == above);
                    d += i32::from(lo == above) - i32::from(lo == below);
                }
            }
            up.push(y, u);
            down.push(y, d);
        }
        let scroll_up = up.best >= down.best;
        let band = if scroll_up { up } else { down };
        // A guessed move costs one refill plus comparisons and repairs at
        // both edges. Require three rows of sampled savings so short runs of
        // rules when switching panels don't trigger a full scroll. Proven
        // reuse above already accounts for the actual distance and overlap.
        (band.best > 3 * (width / STEP) as i32 + 6 && band.last - band.first >= 3).then_some(Self {
            top: band.first,
            bottom: band.last,
            up: scroll_up,
            distance: 1,
        })
    }

    pub(crate) fn write(self, out: &mut Vec<u8>) -> std::io::Result<()> {
        // DECSTBM, SU/SD and restore full margins. Both margin changes
        // home the cursor. The first subsequent cell always uses CUP.
        write!(out, "\x1b[{};{}r", self.top + 1, self.bottom + 1)?;
        out.extend_from_slice(b"\x1b[");
        if self.distance != 1 {
            write!(out, "{}", self.distance)?;
        }
        out.push(if self.up { b'S' } else { b'T' });
        out.extend_from_slice(b"\x1b[r");
        Ok(())
    }

    pub(crate) fn changes<'a>(
        self,
        previous: &'a Buffer,
        current: &'a Buffer,
    ) -> impl Iterator<Item = (Position, &'a Cell)> {
        self.rows(previous, current).flat_map(Row::changes)
    }

    pub(crate) fn rows<'a>(
        self,
        previous: &'a Buffer,
        current: &'a Buffer,
    ) -> impl Iterator<Item = Row<'a>> {
        let width = usize::from(current.area().width);
        let reused = current.reused_rows(previous);
        current
            .cells()
            .chunks_exact(width)
            .enumerate()
            .flat_map(move |(y, row)| {
                let y = y as u16;
                let inside = (self.top..=self.bottom).contains(&y);
                let exposed = inside
                    && if self.up {
                        self.bottom - y < self.distance
                    } else {
                        y - self.top < self.distance
                    };
                let from = if exposed || !inside {
                    y
                } else if self.up {
                    y + self.distance
                } else {
                    y - self.distance
                };
                let start = usize::from(from) * width;
                let old = &previous.cells()[start..start + width];
                // Repaint every exposed cell even if blank. This handles both
                // background-colour erase and terminals that use default blanks.
                // Skip only a proven match at the exact displacement the
                // terminal applied. Sampling is never evidence of equality.
                let (left, right) = reused
                    .and_then(|(src, dst)| {
                        (!exposed && y >= dst.y && y < dst.bottom() && from == src.y + (y - dst.y))
                            .then_some((usize::from(dst.x), usize::from(dst.right())))
                    })
                    .unwrap_or((width, width));
                [0..left, right..width]
                    .into_iter()
                    .filter(|span| !span.is_empty())
                    .map(move |span| Row {
                        pos: Position::new(span.start as u16, y),
                        current: &row[span.clone()],
                        prior: &old[span],
                        exposed,
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CrosstermBackend;
    use rstui_core::{Backend, Color, Modifier, Rect, Style};

    fn page() -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, 96, 20));
        for pos in buf.area().positions() {
            buf.set_cell(
                pos,
                char::from(b'a' + pos.y as u8),
                Style::new().fg(Color::Indexed(pos.y as u8)),
            );
        }
        buf
    }

    #[test]
    fn require_a_worthwhile_overlap_for_an_inferred_scroll() {
        let before = page();
        for up in [true, false] {
            for rows in [3, 8] {
                let mut after = before.clone();
                let from = 4 + u16::from(up);
                let to = 4 + u16::from(!up);
                after.blit(&before, Rect::new(0, from, 96, rows), Position::new(0, to));
                let expected = (rows == 8).then_some(Scroll {
                    top: 4,
                    bottom: 4 + rows,
                    up,
                    distance: 1,
                });
                assert_eq!(Scroll::detect(&before, &after), expected);
            }
        }
    }

    #[test]
    fn estimates_never_elide_changes_in_sidebars_styles_or_exposed_rows() {
        for up in [true, false] {
            let before = page();
            let mut after = before.clone();
            let src = Rect::new(17, if up { 4 } else { 3 }, 79, 13);
            let dst = Position::new(17, if up { 3 } else { 4 });
            after.blit(&before, src, dst);
            let edge = if up { 16 } else { 3 };
            after.clear_region(Rect::new(17, edge, 79, 1));
            after.set_cell(Position::new(4, 1), 'X', Style::new());
            after.set_cell(Position::new(80, 10), '!', Style::new());
            after.get_mut((75, 12).into()).unwrap().modifier = Modifier::BOLD;
            after.get_mut((76, 11).into()).unwrap().bg = Color::Rgb(1, 2, 3);

            let motion = Scroll::detect(&before, &after).unwrap();
            assert_eq!(
                motion,
                Scroll {
                    top: 3,
                    bottom: 16,
                    up,
                    distance: 1,
                }
            );
            // Emulate terminal margin scrolling, then apply only corrections.
            let mut surface = before.clone();
            surface.blit(
                &before,
                Rect::new(0, src.y, 96, 13),
                Position::new(0, dst.y),
            );
            for cell in surface.row_slice_mut(edge, 0..96) {
                *cell = Cell::new('?');
            }
            for (pos, cell) in motion.changes(&before, &after) {
                *surface.get_mut(pos).unwrap() = *cell;
            }
            assert_eq!(surface, after);

            let mut backend = CrosstermBackend::new(Vec::new()).with_scroll_regions(true);
            backend.draw_diff(&before, &after).unwrap();
            let bytes = backend.writer();
            let cmd = if up { 'S' } else { 'T' };
            let start = format!("\x1b[?2026h\x1b[4;17r\x1b[{cmd}\x1b[r\x1b[2;5H");
            assert!(bytes.starts_with(start.as_bytes()));
            assert!(bytes.ends_with(b"\x1b[?2026l"));
            let mut plain = CrosstermBackend::new(Vec::new());
            plain.draw_diff(&before, &after).unwrap();
            assert!(!plain.writer().windows(3).any(|w| w == b"\x1b[r"));
            assert!(bytes.len() < plain.writer().len());
        }
    }

    #[test]
    fn sparse_counters_between_probe_columns_use_the_cached_band() {
        use rstui_core::{Line, PreparedRows, RowCache};
        let bounds = Rect::new(0, 0, 400, 120);
        let pane = Rect::new(40, 2, 360, 116);
        let rows = PreparedRows::new(
            (0..128)
                .map(|n| Line::from(format!("Task-{n:02} code {n:02}")))
                .collect(),
        );
        let cache = RowCache::with_size(pane.size());
        let draw = |top, rail| {
            let mut buf = Buffer::empty(bounds);
            if rail {
                for y in 0..120 {
                    buf.fill_region(
                        Rect::new(0, y, 40, 1),
                        Cell::new(if y % 2 == 0 { 'A' } else { 'B' }),
                    );
                }
            }
            rows.render_opaque(&cache, top, pane, &mut buf, Cell::EMPTY);
            buf
        };
        for (start, end) in [(1, 2), (2, 1)] {
            let before = draw(start, false);
            let after = draw(end, false);
            let motion = Scroll::detect(&before, &after).unwrap();
            assert_eq!(
                motion,
                Scroll {
                    top: 2,
                    bottom: 117,
                    up: start < end,
                    distance: 1,
                }
            );
            let mut surface = before.clone();
            surface.blit(
                &before,
                Rect::new(0, 2 + u16::from(motion.up), 400, 115),
                Position::new(0, 2 + u16::from(!motion.up)),
            );
            surface
                .row_slice_mut(if motion.up { 117 } else { 2 }, 0..400)
                .fill(Cell::new('?'));
            for (pos, cell) in motion.changes(&before, &after) {
                *surface.get_mut(pos).unwrap() = *cell;
            }
            assert_eq!(surface, after);
        }
        assert!(Scroll::detect(&draw(2, false), &draw(2, false)).is_none());
        assert!(Scroll::detect(&draw(1, true), &draw(2, true)).is_none());
        assert!(Scroll::detect(&draw(128, false), &draw(129, false)).is_none());
    }

    #[test]
    fn wheel_and_batched_keys_repair_edges_styles_and_stationary_sidebars() {
        use rstui_core::{Line, PreparedRows, RowCache};
        let area = Rect::new(0, 0, 127, 55);
        let pane = Rect::new(16, 3, 108, 48);
        let rows = PreparedRows::new(
            (0..120)
                .map(|n| {
                    let c = char::from(b'A' + n % 26);
                    Line::from(c.to_string().repeat(108)).style(Style::new().fg(Color::Indexed(n)))
                })
                .collect(),
        );
        let cache = RowCache::with_size(pane.size());
        let render = |offset| {
            let mut buf = Buffer::empty(area);
            for y in 3..51 {
                buf.set_str(
                    Position::new(1, y),
                    if y % 2 == 1 { "odd" } else { "even" },
                    Style::new(),
                );
            }
            rows.render_opaque(&cache, offset, pane, &mut buf, Cell::EMPTY);
            buf
        };
        for distance in [2u16, 3, 6, 9, 14, 16] {
            for up in [false, true] {
                let (old, new) = if up { (0, distance) } else { (distance, 0) };
                let before = render(usize::from(old));
                let mut after = render(usize::from(new));
                after.get_mut((3, 27).into()).unwrap().modifier = Modifier::UNDERLINED;
                after.set_cell((25, 52).into(), '!', Style::new());
                let motion = Scroll::detect(&before, &after).expect("substantial proven overlap");
                assert_eq!(
                    motion,
                    Scroll {
                        top: 3,
                        bottom: 50,
                        up,
                        distance
                    }
                );
                let mut command = Vec::new();
                motion.write(&mut command).unwrap();
                let dir = if up { "S" } else { "T" };
                assert_eq!(
                    command,
                    format!("\x1b[4;51r\x1b[{distance}{dir}\x1b[r").as_bytes()
                );

                let mut surface = before.clone();
                surface.blit(
                    &before,
                    Rect::new(0, 3 + if up { distance } else { 0 }, 127, 48 - distance),
                    Position::new(0, 3 + if up { 0 } else { distance }),
                );
                let edge = if up { 51 - distance } else { 3 };
                surface.fill_region(Rect::new(0, edge, 127, distance), Cell::new('?'));
                for (pos, cell) in motion.changes(&before, &after) {
                    *surface.get_mut(pos).unwrap() = *cell;
                }
                assert_eq!(surface, after);
            }
        }
        assert!(Scroll::from_reuse(&render(0), &render(17), 127).is_none());
    }

    #[test]
    fn exact_row_reuse_handles_partial_bands_wrong_guesses_and_styles() {
        use rstui_core::{Line, RowCache};
        use std::rc::Rc;
        let rows: Rc<[Line<'static>]> = (0..40)
            .map(|n| {
                Line::from(format!("row {n:02} {}", "abc".repeat(26)))
                    .style(Style::new().bg(Color::Indexed(n)))
            })
            .collect();
        let cache = RowCache::default();
        let region = Rect::new(14, 3, 79, 14);
        let draw = |scroll| {
            let mut buf = page();
            assert!(cache.paint(&rows, scroll, region, &mut buf, Cell::EMPTY));
            buf
        };
        let before = draw(3);
        for offset in [1, 2, 3, 4, 5] {
            let mut after = draw(offset);
            after.set_cell((13, 10).into(), '!', Style::new());
            assert!(after.reused_rows(&before).is_some());
            for (top, bottom) in [(0, 19), (3, 16), (7, 12), (0, 6), (14, 19)] {
                for up in [true, false] {
                    let scroll = Scroll {
                        top,
                        bottom,
                        up,
                        distance: 1,
                    };
                    let mut surface = before.clone();
                    surface.blit(
                        &before,
                        Rect::new(0, top + u16::from(up), 96, bottom - top),
                        Position::new(0, top + u16::from(!up)),
                    );
                    surface
                        .row_slice_mut(if up { bottom } else { top }, 0..96)
                        .fill(Cell::new('?'));
                    for (pos, cell) in scroll.changes(&before, &after) {
                        *surface.get_mut(pos).unwrap() = *cell;
                    }
                    assert_eq!(surface, after);
                }
            }
        }
    }

    #[test]
    fn a_misleading_sample_still_restores_every_cell() {
        let old = page();
        let mut new = old.clone();
        // Only the sampled columns move. All other columns must be repaired.
        for y in 0..19 {
            for x in (8..96).step_by(16) {
                *new.get_mut((x, y).into()).unwrap() = *old.get((x, y + 1).into()).unwrap();
            }
        }
        let movement = Scroll::detect(&old, &new).unwrap();
        let mut surface = Buffer::empty(old.area());
        surface.blit(&old, Rect::new(0, 1, 96, 19), Position::ORIGIN);
        for (pos, cell) in movement.changes(&old, &new) {
            *surface.get_mut(pos).unwrap() = *cell;
        }
        assert_eq!(surface, new);
    }

    #[test]
    fn idle_sparse_small_resized_and_offset_surfaces_skip_margin_commands() {
        let old = page();
        let mut new = old.clone();
        let mut backend = CrosstermBackend::new(Vec::new()).with_scroll_regions(true);
        backend.draw_diff(&old, &old).unwrap();
        assert!(backend.writer().is_empty());
        new.set_cell((8, 3).into(), 'e', Style::new());
        assert!(Scroll::detect(&old, &new).is_none());
        for area in [
            Rect::new(0, 0, 0, 0),
            Rect::new(0, 0, 1, 1),
            Rect::new(1, 2, 96, 18),
        ] {
            let b = Buffer::empty(area);
            assert!(Scroll::detect(&old, &b).is_none());
            assert!(Scroll::detect(&b, &b).is_none());
        }
        assert!(supported("xterm-256color"));
        assert!(supported("tmux-256color"));
        for term in ["dumb", "unknown", "xterminal", "vt100", ""] {
            assert!(!supported(term));
        }
    }
}
