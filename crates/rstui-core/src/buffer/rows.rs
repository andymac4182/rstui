//! Reuse of rendered rows across consecutive frames.
use std::cell::RefCell;
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Buffer, Cell, Position, Rect, Style};
use crate::Line;

// Created for new layouts and frame copies. Exhaustion disables the hint
// rather than recycling an identity that might survive in a cloned buffer.
fn next_identity() -> Option<NonZeroUsize> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let mut next = NEXT.load(Ordering::Relaxed);
    loop {
        let successor = next.checked_add(1)?;
        match NEXT.compare_exchange_weak(next, successor, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(id) => return NonZeroUsize::new(id),
            Err(observed) => next = observed,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Origin {
    identity: NonZeroUsize,
    scroll: usize,
    pub(super) area: Rect,
}

impl Buffer {
    #[inline]
    pub(super) fn invalidate(&mut self, area: Rect) {
        self.damage.mark(self.area, area);
        self.invalidate_origin(area);
    }

    #[inline]
    pub(super) fn invalidate_origin(&mut self, area: Rect) {
        if self.origin.is_some_and(|o| o.area.intersects(area)) {
            self.origin = None;
        }
    }

    // A completed opaque layer is immutable until the cache entry is
    // replaced. Give the whole raster a fresh identity, independent of
    // any nested renderers that may have marked subregions.
    pub(crate) fn finish_layer(&mut self) {
        self.origin = next_identity().map(|identity| Origin {
            identity,
            area: self.area,
            scroll: 0,
        });
    }

    pub(crate) fn copy_layer(&mut self, layer: &Self) {
        self.copy_region(layer, layer.area);
        // copy_region invalidated any overlapping old proof. Preserve
        // larger disjoint regions to avoid losing useful scroll hints.
        if self
            .origin
            .is_none_or(|o| o.area.area() < layer.area.area())
            && self.area.intersection(layer.area) == layer.area
        {
            self.origin = layer.origin;
        }
    }

    // A copy identifies one exact overlap without retaining either
    // buffer. Ignore clipped or horizontally translated rectangles. Mark vertical
    // moves so an ANSI row scroll can use the same proof as a cached page.
    pub(crate) fn copy_and_mark(&mut self, previous: &mut Self, source: Rect, target: Rect) {
        self.blit(previous, source, target.position());
        if source.x != target.x
            || source.size() != target.size()
            || source.intersection(previous.area) != source
            || target.intersection(self.area) != target
        {
            return;
        }
        if let Some(identity) = next_identity() {
            let old = Origin {
                identity,
                scroll: 0,
                area: source,
            };
            previous.origin = Some(old);
            self.origin = Some(Origin {
                area: target,
                ..old
            });
        }
    }

    /// Return a pair of rectangles (previous, current) with identical
    /// cells. A backend can translate this region and diff its margins.
    /// Missing metadata, resize, or a later overlapping write disables
    /// the shortcut. Ordinary cell diffs always include the complete grid.
    #[must_use]
    pub fn reused_rows(&self, previous: &Self) -> Option<(Rect, Rect)> {
        let old = previous.origin?;
        let new = self.origin?;
        if old.identity != new.identity || self.area != previous.area {
            return None;
        }
        if old.area != new.area {
            // An explicit region copy or an unchanged layout moved vertically.
            return (old.scroll == new.scroll
                && old.area.x == new.area.x
                && old.area.size() == new.area.size())
            .then_some((old.area, new.area));
        }
        let shift = old.scroll.abs_diff(new.scroll);
        if shift >= usize::from(new.area.height) {
            return None;
        }
        let mut upper = new.area;
        upper.height -= shift as u16;
        let mut lower = upper;
        lower.y += shift as u16;
        Some(if new.scroll > old.scroll {
            (lower, upper)
        } else {
            (upper, lower)
        })
    }
}

/// One viewport, indexed by document row modulo viewport height. A one-row
/// move rasterises just the exposed row. Every output cell still belongs to
/// the new frame, so overlays, backend diffs and hit testing remain ordinary.
#[derive(Debug)]
struct Window {
    layout: std::rc::Weak<[Line<'static>]>,
    cells: Buffer,
    base: Cell,
    tags: Vec<usize>,
    identity: Option<NonZeroUsize>,
}

/// Bounded raster cache for a scrolling opaque viewport of immutable lines.
///
/// Keep one cache per view. Reusing the same shared slice, width, height
/// and base cell allows moving one row to paint just the new line.
#[derive(Debug, Default)]
pub struct RowCache {
    window: RefCell<Option<Window>>,
}

impl RowCache {
    /// Release the raster and forget the source.
    pub fn clear(&self) {
        self.window.borrow_mut().take();
    }

    /// Paint the visible rows over `base`, replacing all cells in `area`.
    /// Returns false without writing when the requested viewport is empty
    /// or exceeds 262,144 cells. A caller can then paint directly instead.
    #[must_use]
    pub fn paint(
        &self,
        rows: &Rc<[Line<'static>]>,
        scroll: usize,
        area: Rect,
        buf: &mut Buffer,
        base: Cell,
    ) -> bool {
        const MAX_CELLS: usize = 262_144;
        let height = usize::from(area.height);
        if area.is_empty() || usize::from(area.width) * height > MAX_CELLS {
            return false;
        }
        let visible = area.intersection(buf.area());
        if visible.is_empty() {
            return true;
        }
        let bounds = Rect::new(0, 0, area.width, area.height);
        let mut slot = self.window.borrow_mut();
        let window = slot.get_or_insert_with(|| Window {
            layout: Rc::downgrade(rows),
            cells: Buffer::empty(bounds),
            base,
            tags: vec![usize::MAX; height],
            identity: next_identity(),
        });
        let owner = Rc::downgrade(rows);
        if window.cells.area() != bounds || window.base != base || !window.layout.ptr_eq(&owner) {
            if window.cells.area() != bounds {
                window.cells.reset_area(bounds);
                window.tags.resize(height, usize::MAX);
            }
            window.identity = next_identity();
            window.layout = owner;
            window.base = base;
            window.tags.fill(usize::MAX);
        }
        let first = scroll % height;
        for y in visible.top()..visible.bottom() {
            let delta = usize::from(y - area.top());
            let tag = scroll.saturating_add(delta).min(rows.len());
            // At most one wrap within a viewport.
            let mut slot = first + delta;
            if slot >= height {
                slot -= height;
            }
            if window.tags[slot] != tag {
                let row = Rect::new(0, slot as u16, area.width, 1);
                window.cells.row_slice_mut(row.y, 0..row.width).fill(base);
                if let Some(line) = rows.get(tag) {
                    line.render_with_style(row, &mut window.cells, Style::new());
                }
                window.tags[slot] = tag;
            }
        }
        let head = area.height - first as u16;
        buf.blit(
            &window.cells,
            Rect::new(0, first as u16, area.width, head),
            area.position(),
        );
        if first != 0 {
            buf.blit(
                &window.cells,
                Rect::new(0, 0, area.width, first as u16),
                Position::new(area.x, area.y.saturating_add(head)),
            );
        }
        if visible == area {
            buf.origin = window.identity.map(|identity| Origin {
                identity,
                scroll,
                area,
            });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, Modifier};

    const SCREEN: Rect = Rect::new(3, 2, 36, 12);
    const VIEW: Rect = Rect::new(7, 4, 28, 8);

    fn document() -> Rc<[Line<'static>]> {
        (0..25).map(|i| Line::from(format!("Row {i}"))).collect()
    }

    fn draw(cache: &RowCache, rows: &Rc<[Line<'static>]>, top: usize) -> Buffer {
        let mut buf = Buffer::filled(SCREEN, Cell::new('.'));
        assert!(cache.paint(rows, top, VIEW, &mut buf, Cell::EMPTY));
        buf
    }

    #[test]
    fn frame_copy_hint_only_survives_while_the_exact_rows_match() {
        let from = Rect::new(5, 3, 15, 7);
        let to = Rect::new(5, 2, 15, 7);
        let mut prev = Buffer::filled(SCREEN, Cell::new('a'));
        let mut next = Buffer::empty(SCREEN);
        next.copy_and_mark(&mut prev, from, to);
        assert_eq!(next.reused_rows(&prev), Some((from, to)));
        let snapshot = prev.clone();
        prev.clear_region(from);
        assert!(next.reused_rows(&prev).is_none());
        assert_eq!(next.reused_rows(&snapshot), Some((from, to)));
        next.set_cell(Position::new(5, 2), 'b', Style::new());
        assert!(next.reused_rows(&snapshot).is_none());
        let mut next = Buffer::empty(SCREEN);
        next.copy_and_mark(&mut prev, from, Rect::new(6, 2, 15, 7));
        assert!(next.reused_rows(&prev).is_none());
        next.copy_and_mark(&mut prev, from, Rect::new(5, 1, 15, 7));
        assert!(next.reused_rows(&prev).is_none());
    }

    #[test]
    fn moves_in_both_directions_and_beyond_end_match_full_redraw() {
        let cache = RowCache::default();
        let rows = document();
        let mut prev = draw(&cache, &rows, 0);
        let mut surface = prev.clone();
        for top in [
            0,
            1,
            2,
            1,
            0,
            7,
            8,
            15,
            23,
            25,
            28,
            usize::MAX,
            usize::MAX - 1,
            0,
        ] {
            let mut current = draw(&cache, &rows, top);
            current.set_cell(
                (3, 2).into(),
                if top == 0 { '0' } else { '!' },
                Style::new(),
            );
            let mut expected = current.clone();
            expected.clear_region(VIEW);
            for i in 0..VIEW.height {
                if let Some(line) = rows.get(top.saturating_add(usize::from(i))) {
                    line.render_with_style(
                        Rect::new(VIEW.x, VIEW.y + i, VIEW.width, 1),
                        &mut expected,
                        Style::new(),
                    );
                }
            }
            assert_eq!(current, expected);
            if let Some((source, target)) = current.reused_rows(&prev) {
                for (a, b) in source.positions().zip(target.positions()) {
                    assert_eq!(prev.get(a), current.get(b));
                }
            }
            surface.apply_diff(&prev, &current, Rect::ZERO);
            assert_eq!(surface, expected);
            prev = current;
        }
    }

    #[test]
    fn any_overlapping_write_forgets_the_proof() {
        let cache = RowCache::default();
        let rows = document();
        let prev = draw(&cache, &rows, 1);
        let mut next = draw(&cache, &rows, 2);
        next.set_cell((4, 4).into(), 'X', Style::new());
        next.set_style(Rect::new(3, 2, 36, 2), Style::new().fg(Color::Red));
        assert_eq!(
            next.reused_rows(&prev),
            Some((Rect::new(7, 5, 28, 7), Rect::new(7, 4, 28, 7)))
        );
        let changed = |edit: fn(&mut Buffer)| {
            let mut copy = next.clone();
            edit(&mut copy);
            assert!(copy.reused_rows(&prev).is_none());
            assert!(prev.reused_rows(&copy).is_none());
        };
        changed(|b| b.get_mut((7, 4).into()).unwrap().modifier = Modifier::BOLD);
        changed(|b| b.row_slice_mut(11, 34..39)[0].bg = Color::Blue);
        changed(|b| b.set_cell((8, 7).into(), '!', Style::new()));
        changed(|b| {
            b.set_str((5, 8).into(), "overlay", Style::new());
        });
        changed(|b| b.set_style(VIEW, Style::new().fg(Color::Red)));
        changed(|b| b.clear_region(VIEW));
        changed(|b| b.blit(&Buffer::empty(SCREEN), VIEW, VIEW.position()));
        changed(Buffer::reset);
        changed(|b| b.reset_area(SCREEN));
        changed(|b| {
            b.resize(VIEW);
            b.resize(SCREEN);
        });
        changed(|b| b.apply_diff(&Buffer::empty(SCREEN), &Buffer::empty(SCREEN), Rect::ZERO));
        assert!(next.reused_rows(&prev).is_some());
    }

    #[test]
    fn source_style_geometry_and_identity_must_match() {
        let cache = RowCache::default();
        let mut rows = document();
        let original = draw(&cache, &rows, 0);
        assert!(
            draw(&RowCache::default(), &rows, 1)
                .reused_rows(&original)
                .is_none()
        );
        // make_mut must detach the weak identity even if this is the
        // only remaining strong reference to these lines.
        Rc::make_mut(&mut rows)[1] = Line::from("New value");
        let after = draw(&cache, &rows, 1);
        assert!(after.reused_rows(&original).is_none());
        assert_eq!(after.get(VIEW.position()).unwrap().symbol, 'N');
        let mut next = Buffer::empty(SCREEN);
        assert!(cache.paint(&rows, 2, VIEW, &mut next, Cell::new('_')));
        assert!(next.reused_rows(&after).is_none());
        for area in [
            Rect::new(6, 4, 28, 8),
            Rect::new(7, 4, 27, 8),
            Rect::new(7, 4, 28, 6),
            Rect::new(1, 1, 28, 8),
        ] {
            assert!(cache.paint(&rows, 2, area, &mut next, Cell::EMPTY));
            assert!(next.reused_rows(&after).is_none());
        }
        cache.clear();
        assert!(draw(&cache, &rows, 2).reused_rows(&after).is_none());
        let untouched = next.clone();
        assert!(!cache.paint(
            &rows,
            0,
            Rect::new(0, 0, 1024, 1024),
            &mut next,
            Cell::EMPTY
        ));
        assert_eq!(next, untouched);
    }
}
