//! Cache only the glyphs and style patches a diagram paints. Never retain
//! or overwrite unrelated content under a transparent diagram, even when
//! the background scrolls or the clip changes.

use std::cell::RefCell;
use std::collections::VecDeque;

use rstui_core::{Buffer, Position, Rect, Size, Style};

use crate::RenderCache;

const MAX_ENTRIES: usize = 96;
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(crate) trait Target {
    fn set_cell(&mut self, pos: Position, ch: char, style: Style);

    fn set_str(&mut self, mut pos: Position, text: &str, style: Style) {
        for ch in text.chars() {
            self.set_cell(pos, ch, style);
            pos.x = pos.x.saturating_add(1);
        }
    }
}

impl Target for Buffer {
    fn set_cell(&mut self, pos: Position, ch: char, style: Style) {
        Buffer::set_cell(self, pos, ch, style);
    }
}

struct Stroke {
    pos: Position,
    last: u16,
    ch: char,
    style: Style,
}

impl Target for Vec<Stroke> {
    fn set_cell(&mut self, pos: Position, ch: char, style: Style) {
        self.push(Stroke {
            pos,
            last: pos.x,
            ch,
            style,
        });
    }
}

/// A diagram's strokes in content coordinates. Stable ordering preserves
/// the order of style patches when two writes land in the same cell.
pub(crate) struct Raster {
    pub(crate) size: Size,
    strokes: Vec<Stroke>,
}

impl Raster {
    pub(crate) fn record(size: Size, draw: impl FnOnce(Rect, &mut dyn Target)) -> Self {
        let mut strokes = Vec::new();
        if !size.is_empty() {
            draw(Rect::from_size(size), &mut strokes);
            let key = |s: &Stroke| (s.pos.y, s.pos.x);
            if !strokes.is_sorted_by_key(key) {
                strokes.sort_by_key(key);
            }
            // Repeated writes in one cell keep the last symbol and patch
            // its predecessors' styles. Only then can matching adjacent
            // cells be merged without hiding an overlapping stroke.
            strokes.dedup_by(|next, kept| {
                if next.pos != kept.pos {
                    return false;
                }
                kept.ch = next.ch;
                kept.style = kept.style.patch(next.style);
                true
            });
            strokes.dedup_by(|next, kept| {
                if next.pos.y != kept.pos.y
                    || next.pos.x != kept.last.saturating_add(1)
                    || next.ch != kept.ch
                    || next.style != kept.style
                {
                    return false;
                }
                kept.last = next.last;
                true
            });
            if strokes.len() < strokes.capacity() / 2 {
                strokes.shrink_to_fit();
            }
        }
        Self { size, strokes }
    }

    /// Copy only the visible rows. Unpainted cells still show whatever
    /// the application painted under this frame, including new backgrounds.
    pub(crate) fn replay(&self, area: Rect, offset: Position, buf: &mut Buffer) {
        let dest = area.intersection(buf.area());
        if dest.is_empty() {
            return;
        }
        let left = offset.x.saturating_add(dest.x - area.x);
        let top = offset.y.saturating_add(dest.y - area.y);
        let right = left.saturating_add(dest.width).min(self.size.width);
        let bottom = top.saturating_add(dest.height).min(self.size.height);
        if left >= right || top >= bottom {
            return;
        }

        let first = self.strokes.partition_point(|s| s.pos.y < top);
        let mut rest = &self.strokes[first..];
        while let Some(stroke) = rest.first() {
            let y = stroke.pos.y;
            if y >= bottom {
                break;
            }
            let count = rest.partition_point(|s| s.pos.y == y);
            let (row, tail) = rest.split_at(count);
            rest = tail;
            let start = row.partition_point(|s| s.last < left);
            let stop = row.partition_point(|s| s.pos.x < right);
            if start == stop {
                continue;
            }
            let x = row[start].pos.x.max(left);
            let from = dest.x + (x - left);
            let end = dest.x + (row[stop - 1].last.min(right - 1) - left) + 1;
            let cells = buf.row_slice_mut(dest.y + (y - top), from..end);
            for s in &row[start..stop] {
                if s.last == s.pos.x {
                    let cell = &mut cells[usize::from(s.pos.x - x)];
                    cell.symbol = s.ch;
                    cell.apply_style(s.style);
                } else {
                    let lo = usize::from(s.pos.x.saturating_sub(x));
                    let hi = usize::from(s.last.min(right - 1) - x);
                    rstui_core::Cell::paint_slice(&mut cells[lo..=hi], s.ch, s.style);
                }
            }
        }
    }
}

struct Entry<P, K> {
    source: Box<str>,
    parsed: Option<P>,
    options: K,
    raster: Raster,
    bytes: usize,
}

struct Rasters<P, K> {
    entries: VecDeque<Entry<P, K>>,
    bytes: usize,
}

impl<P, K> Default for Rasters<P, K> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
        }
    }
}

pub(crate) fn render<P: Clone + Eq + 'static, K: Eq + 'static>(
    source: &str,
    parsed: Option<&P>,
    options: K,
    inner: Rect,
    buf: &mut Buffer,
    draw: impl FnOnce(Rect, &mut dyn Target),
) {
    let visible = inner.intersection(buf.area());
    if visible.is_empty() {
        return;
    }
    let Some(cache) = RenderCache::resource::<RefCell<Rasters<P, K>>>() else {
        return draw(inner, buf);
    };
    // Layout is independent of clipping. A partially visible panel can
    // later expose a different part without needing to parse again.
    if inner.area() as usize > MAX_BYTES / size_of::<Stroke>() || source.len() > MAX_BYTES {
        #[cfg(feature = "cache-stats")]
        RenderCache::record(|stats| &mut stats.diagrams, false);
        return draw(inner, buf);
    }
    for saved in cache.borrow().entries.iter().rev() {
        if saved.raster.size == inner.size()
            && saved.options == options
            && saved.source.as_ref() == source
            && saved.parsed.as_ref() == parsed
        {
            #[cfg(feature = "cache-stats")]
            RenderCache::record(|stats| &mut stats.diagrams, true);
            return saved.raster.replay(inner, Position::new(0, 0), buf);
        }
    }
    let raster = Raster::record(inner.size(), draw);
    #[cfg(feature = "cache-stats")]
    RenderCache::record(|stats| &mut stats.diagrams, false);
    raster.replay(inner, Position::new(0, 0), buf);
    let bytes =
        raster.strokes.capacity() * size_of::<Stroke>() + source.len() + size_of::<Entry<P, K>>();
    if bytes > MAX_BYTES {
        return;
    }
    let mut cache = cache.borrow_mut();
    while cache.entries.len() >= MAX_ENTRIES || cache.bytes + bytes > MAX_BYTES {
        let Some(old) = cache.entries.pop_front() else {
            break;
        };
        cache.bytes -= old.bytes;
    }
    cache.entries.push_back(Entry {
        source: source.into(),
        parsed: parsed.cloned(),
        options,
        raster,
        bytes,
    });
    cache.bytes += bytes;
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Cell, Color, Modifier};

    #[test]
    fn runs_combine_overlays_and_clip_both_ends() {
        let base = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let overlay = Style::new().bg(Color::Blue).remove_modifier(Modifier::BOLD);
        let mut under = Cell::new('.');
        under.apply_style(Style::new().fg(Color::Red).add_modifier(Modifier::ITALIC));
        let raster = Raster::record(Size::new(128, 3), |_, out| {
            for x in (0..128).rev() {
                out.set_cell(Position::new(x, 1), 'a', base);
                out.set_cell(Position::new(x, 0), '─', base);
            }
            for x in 17..100 {
                out.set_cell(Position::new(x, 1), 'b', overlay);
            }
        });
        assert_eq!(raster.strokes.len(), 4);
        assert!(raster.strokes.capacity() < 128);
        for start in [0, 15, 17, 52, 99, 100, 126, 128, u16::MAX] {
            let mut actual = Buffer::filled(Rect::new(5, 7, 32, 3), under);
            let area = Rect::new(3, 7, 32, 3);
            raster.replay(area, Position::new(start, 0), &mut actual);
            for pos in actual.area().positions() {
                let x = start.saturating_add(pos.x - area.x);
                let mut expected = under;
                if area.contains(pos) && pos.y < 9 && x < 128 {
                    expected.symbol = if pos.y == 7 { '─' } else { 'a' };
                    expected.apply_style(base);
                    if pos.y == 8 && (17..100).contains(&x) {
                        expected.symbol = 'b';
                        expected.apply_style(overlay);
                    }
                }
                assert_eq!(
                    actual.get(pos),
                    Some(&expected),
                    "{pos:?} at offset {start}"
                );
            }
        }
    }
}
