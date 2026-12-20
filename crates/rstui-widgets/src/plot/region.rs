//! Compress prepared cell ownership into row runs shared by painting and picking.
use rstui_core::{Position, Rect};

#[derive(Debug, Clone, Default)]
pub(super) struct RegionMap {
    runs: Vec<(Rect, usize)>,
    rows: Vec<std::ops::Range<usize>>,
}

impl RegionMap {
    pub fn clear(&mut self) {
        self.runs.clear();
        self.rows.clear();
    }

    pub fn prepare(&mut self, rect: Rect, mut owner: impl FnMut(Position) -> Option<usize>) {
        self.clear();
        for y in rect.y..rect.bottom() {
            let begin = self.runs.len();
            let mut start = rect.x;
            let mut used = None;
            for x in rect.x..rect.right() {
                let current = owner(Position::new(x, y));
                if current != used {
                    if let Some(id) = used {
                        self.runs.push((Rect::new(start, y, x - start, 1), id));
                    }
                    start = x;
                    used = current;
                }
            }
            if let Some(id) = used {
                self.runs
                    .push((Rect::new(start, y, rect.right() - start, 1), id));
            }
            if begin < self.runs.len() {
                self.rows.push(begin..self.runs.len());
            }
        }
    }

    // Already ordered single-row runs. Merge adjacent pieces produced by
    // neighboring intervals before painting or hit testing.
    pub(super) fn push_strip(&mut self, rect: Rect, id: usize) {
        if rect.is_empty() {
            return;
        }
        debug_assert_eq!(rect.height, 1);
        let start = self.runs.len();
        if let Some((last, owner)) = self.runs.last_mut().filter(|(r, _)| r.y == rect.y) {
            debug_assert!(last.right() <= rect.x);
            if *owner == id && last.right() == rect.x {
                last.width += rect.width;
                return;
            }
            self.rows.last_mut().unwrap().end = start + 1;
        } else {
            self.rows.push(start..start + 1);
        }
        self.runs.push((rect, id));
    }

    pub fn hit_test(&self, p: Position) -> Option<usize> {
        let i = self.runs.partition_point(|(r, _)| (r.y, r.x) <= (p.y, p.x));
        let &(r, id) = self.runs.get(i.checked_sub(1)?)?;
        r.contains(p).then_some(id)
    }

    /// Clip and mark damage once per occupied row. Sparse subruns retain
    /// their own glyphs and styles. A clipped target uses the same layout.
    pub fn paint(
        &self,
        buf: &mut rstui_core::Buffer,
        ink: impl Fn(usize) -> (char, rstui_core::Style),
    ) {
        let left = buf.area().x;
        for range in &self.rows {
            let row = &self.runs[range.clone()];
            let first = row[0].0;
            let end = row[row.len() - 1].0.right();
            let cells = buf.row_slice_mut(first.y, first.x..end);
            if cells.is_empty() {
                continue;
            }
            let base = left.max(first.x);
            for &(rect, i) in row {
                let x = usize::from(rect.x.saturating_sub(base));
                let end = usize::from(rect.right().saturating_sub(base)).min(cells.len());
                if x >= end {
                    continue;
                }
                let (glyph, style) = ink(i);
                rstui_core::Cell::paint_slice(&mut cells[x..end], glyph, style);
            }
        }
    }

    #[cfg(test)]
    pub fn runs(&self) -> &[(Rect, usize)] {
        &self.runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Buffer, Cell, Color, Modifier, Style};
    #[test]
    fn batched_paint_matches_per_run_clipping_and_style_patches() {
        let ink = |i| match i {
            0 => ('x', Style::new()),
            1 => ('░', Style::new().fg(Color::Cyan)),
            _ => (
                'a',
                Style::new()
                    .bg(Color::Yellow)
                    .remove_modifier(Modifier::BOLD)
                    .add_modifier(Modifier::ITALIC),
            ),
        };
        let size = Rect::new(5, 7, 130, 27);
        let mut map = RegionMap::default();
        for scale in [1, 2, 4, 12] {
            map.prepare(size, |p| {
                let i = usize::from((p.x / scale + p.y * 7) % 5);
                (i < 3).then_some(i)
            });
            for rect in [
                size,
                Rect::ZERO,
                Rect::new(0, 8, 32, 50),
                Rect::new(33, 17, 70, 2),
                Rect::new(52, 1, 109, 45),
                Rect::new(150, 10, 2, 10),
            ] {
                let mut dst = Buffer::empty(rect);
                let mut initial = Cell::EMPTY;
                initial.fg = Color::Red;
                initial.modifier = Modifier::BOLD;
                dst.fill_region(rect, initial);
                let mut reference = dst.clone();
                for &(r, i) in map.runs() {
                    let (ch, style) = ink(i);
                    reference.paint_region(r, ch, style);
                }
                map.paint(&mut dst, ink);
                assert_eq!(dst, reference);
            }
        }
    }
}
