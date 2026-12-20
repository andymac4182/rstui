//! Reuse of rendered rows across consecutive frames.
use std::cell::RefCell;
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Buffer, Cell, Position, Rect, Style};
use crate::{Line, Size};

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
    pub(super) identity: NonZeroUsize,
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

    // Called only when the layer is the first paint of a new frame.
    pub(crate) fn start_layer(&mut self, layer: &Self) {
        if let Some(origin) = layer.origin {
            if layer.area.area() > self.area.area() / 2
                && self.area.intersection(layer.area) == layer.area
                && self.damage.tracked()
            {
                if !self.repair_layer(layer, layer.area, Some(origin.identity)) {
                    self.copy_region(layer, layer.area);
                    self.clear_margins(layer.area);
                }
                self.damage
                    .copied_layer(self.area, layer.area, origin.identity);
                self.origin = Some(origin);
                return;
            }
        }
        self.reset();
        self.copy_layer(layer);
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
            if let Some(origin) = layer.origin {
                self.damage
                    .copied_layer(self.area, layer.area, origin.identity);
            }
        }
    }

    // The destination is in bounds and the next operation overwrites
    // all of it. Avoid clearing a large rectangle just before the copy.
    pub(crate) fn reset_for_copy(&mut self, target: Rect) {
        if target.area() <= self.area.area() / 2 {
            self.reset();
            return;
        }
        self.clear_margins(target);
        if self.damage.tracked() {
            self.damage = super::Damage::blank(self.area);
        }
    }

    // Both sides start from identical cells inside this rectangle, even
    // if the rest of the frame was drawn first. Mark the margins and
    // subsequent writes on either side. The fresh identity must stay
    // distinct from cached layers and earlier copies in cloned buffers.
    pub(crate) fn reuse_region(&mut self, previous: &mut Self, area: Rect, first: bool) {
        let identity = if area.area() > self.area.area() / 2
            && self.damage.tracked()
            && previous.damage.tracked()
        {
            next_identity()
        } else {
            None
        };
        if !(first && identity.is_some() && self.repair_layer(previous, area, None)) {
            if first {
                self.reset_for_copy(area);
            }
            self.copy_region(previous, area);
        }
        if let Some(identity) = identity {
            previous.damage.copied_layer(previous.area, area, identity);
            self.damage.copied_layer(self.area, area, identity);
            // A subsequent write outside the copy keeps it completely
            // unchanged. Overlapping writes invalidate this stronger
            // hint, leaving the conservative tiles for overlays.
            let same = Some(Origin {
                identity,
                area,
                scroll: 0,
            });
            self.origin = same;
            previous.origin = same;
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

/// Fixed, owned display rows with an identity for use by [`RowCache`].
///
/// Takes the original vector without copying it. The rows cannot change
/// while the same identity is in use. A cache needs only the identity,
/// so it can be reused after the document is replaced or dropped.
#[derive(Debug)]
pub struct PreparedRows {
    lines: Vec<Line<'static>>,
    identity: Option<NonZeroUsize>,
}

impl PreparedRows {
    /// Take ownership of styled lines without allocating a second copy.
    #[must_use]
    pub fn new(lines: Vec<Line<'static>>) -> Self {
        Self {
            lines,
            identity: next_identity(),
        }
    }

    /// Borrow the original styled lines for selection, search or rendering.
    #[must_use]
    pub fn lines(&self) -> &[Line<'static>] {
        &self.lines
    }

    /// Replace `area` with the visible rows over `base`. The cache retains
    /// a single viewport. A move by one row only rasterizes the new line.
    /// Oversized views paint directly without growing the cache.
    pub fn render_opaque(
        &self,
        cache: &RowCache,
        scroll: usize,
        area: Rect,
        buf: &mut Buffer,
        base: Cell,
    ) {
        if let Some(id) = self.identity {
            if cache.paint_rows(Owner::Prepared(id), &self.lines, scroll, area, buf, base) {
                return;
            }
        }
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        buf.fill_region(clip, base);
        for y in clip.top()..clip.bottom() {
            let index = scroll.saturating_add(usize::from(y - area.y));
            let Some(line) = self.lines.get(index) else {
                break;
            };
            line.render_with_style(Rect::new(area.x, y, area.width, 1), buf, Style::new());
        }
    }
}

// The weak pointer protects an Rc allocation against address reuse.
// Owned documents get a fresh ID once, without an additional allocation.
#[derive(Debug)]
enum Owner {
    Shared(std::rc::Weak<[Line<'static>]>),
    Prepared(NonZeroUsize),
}

impl Owner {
    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Shared(a), Self::Shared(b)) => a.ptr_eq(b),
            (Self::Prepared(a), Self::Prepared(b)) => a == b,
            _ => false,
        }
    }
}

const MAX_CELLS: usize = 262_144;

/// One viewport, indexed by document row modulo viewport height. A one-row
/// move rasterises just the exposed row. Every output cell still belongs to
/// the new frame, so overlays, backend diffs and hit testing remain ordinary.
#[derive(Debug, Clone, Copy)]
struct CachedRow {
    index: usize,
    width: u16,
}

impl CachedRow {
    const EMPTY: Self = Self {
        index: usize::MAX,
        width: 0,
    };
}

#[derive(Debug)]
struct Window {
    layout: Option<Owner>,
    cells: Buffer,
    base: Cell,
    tags: Vec<CachedRow>,
    identity: Option<NonZeroUsize>,
}

impl Window {
    fn blank(bounds: Rect) -> Self {
        Self {
            layout: None,
            cells: Buffer::empty(bounds),
            base: Cell::EMPTY,
            tags: vec![CachedRow::EMPTY; usize::from(bounds.height)],
            identity: None,
        }
    }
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
    /// Allocate the viewport now so the first paint at this size does
    /// not allocate. Empty and oversized views fall back to direct output.
    #[must_use]
    pub fn with_size(size: Size) -> Self {
        let bounds = Rect::from_size(size);
        let window = (!bounds.is_empty() && bounds.area() as usize <= MAX_CELLS)
            .then(|| Window::blank(bounds));
        Self {
            window: RefCell::new(window),
        }
    }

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
        self.paint_rows(
            Owner::Shared(Rc::downgrade(rows)),
            rows,
            scroll,
            area,
            buf,
            base,
        )
    }

    fn paint_rows(
        &self,
        owner: Owner,
        rows: &[Line<'static>],
        scroll: usize,
        area: Rect,
        buf: &mut Buffer,
        base: Cell,
    ) -> bool {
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
        let window = slot.get_or_insert_with(|| Window::blank(bounds));
        if window.cells.area() != bounds
            || window.base != base
            || !window
                .layout
                .as_ref()
                .is_some_and(|prev| prev.matches(&owner))
        {
            if window.cells.area() != bounds {
                window.cells.reset_area(bounds);
                window.tags.resize(height, CachedRow::EMPTY);
            }
            window.identity = next_identity();
            window.layout = Some(owner);
            window.base = base;
            window.tags.fill(CachedRow::EMPTY);
        }
        // Count the non-padding prefix of each row. The last painted cell
        // includes attributes on spaces and wide glyph continuations.
        let mut width = 0;
        let mut used_cells = 0;
        let first = scroll % height;
        for y in visible.top()..visible.bottom() {
            let delta = usize::from(y - area.top());
            let tag = scroll.saturating_add(delta).min(rows.len());
            // At most one wrap within a viewport.
            let mut slot = first + delta;
            if slot >= height {
                slot -= height;
            }
            if window.tags[slot].index != tag {
                let row = Rect::new(0, slot as u16, area.width, 1);
                window.cells.row_slice_mut(row.y, 0..row.width).fill(base);
                if let Some(line) = rows.get(tag) {
                    line.render_with_style(row, &mut window.cells, Style::new());
                }
                let used = window
                    .cells
                    .row_slice(row.y, 0..row.width)
                    .iter()
                    .rposition(|c| *c != base)
                    .map_or(0, |last| (last + 1) as u16);
                window.tags[slot] = CachedRow {
                    index: tag,
                    width: used,
                };
            }
            width = width.max(window.tags[slot].width);
            used_cells += u32::from(window.tags[slot].width);
        }
        // A single full-width rule or aligned heading can otherwise force
        // a copy of the whole viewport. Only restore sparse rows when the
        // destination already has the base fill or needs a small repair.
        let blank = buf.origin.is_none() && buf.damage.matches_fill(visible, base);
        let copy_width = if blank { width } else { area.width };
        let copy_cells = u32::from(copy_width) * u32::from(area.height);
        if visible == area
            && copy_cells >= 4096
            && used_cells * 2 < copy_cells
            && (blank || buf.repair_panel(area, base))
        {
            for (delta, y) in (area.top()..area.bottom()).enumerate() {
                let mut slot = first + delta;
                if slot >= height {
                    slot -= height;
                }
                let used = window.tags[slot].width;
                if used > 0 {
                    buf.row_slice_mut(y, area.x..area.x + used)
                        .copy_from_slice(window.cells.row_slice(slot as u16, 0..used));
                }
            }
        } else {
            let head = area.height - first as u16;
            buf.blit(
                &window.cells,
                Rect::new(0, first as u16, copy_width, head),
                area.position(),
            );
            if first != 0 {
                buf.blit(
                    &window.cells,
                    Rect::new(0, 0, copy_width, first as u16),
                    Position::new(area.x, area.y.saturating_add(head)),
                );
            }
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
    fn owned_rows_keep_the_viewport_but_never_an_unrelated_scroll_hint() {
        fn check_traits<T: Send + Sync>() {}
        check_traits::<PreparedRows>();
        let make =
            |s: &str| PreparedRows::new((0..24).map(|i| Line::from(format!("{s} {i}"))).collect());
        let a = make("first");
        let b = make("second");
        let cache = RowCache::with_size(VIEW.size());
        let mut old = Buffer::empty(SCREEN);
        let mut new = Buffer::empty(SCREEN);
        a.render_opaque(&cache, 7, VIEW, &mut old, Cell::EMPTY);
        a.render_opaque(&cache, 8, VIEW, &mut new, Cell::EMPTY);
        let (src, dst) = new.reused_rows(&old).unwrap();
        assert_eq!(
            (src.y, dst.y, src.height),
            (VIEW.y + 1, VIEW.y, VIEW.height - 1)
        );
        b.render_opaque(&cache, 8, VIEW, &mut new, Cell::EMPTY);
        assert!(new.reused_rows(&old).is_none());
        assert_eq!(new.get(VIEW.position()).unwrap().symbol, 's');
        let other = draw(&cache, &document(), 8);
        assert!(new.reused_rows(&other).is_none());
        a.render_opaque(&cache, 7, VIEW, &mut new, Cell::EMPTY);
        assert!(new.reused_rows(&old).is_none());
        assert_eq!(old, new);
        let mut base = Cell::new('~');
        base.bg = Color::Red;
        a.render_opaque(&cache, 7, VIEW, &mut new, base);
        assert!(new.reused_rows(&old).is_none());
        assert_eq!(new.get(VIEW.position()).unwrap().bg, Color::Red);
    }

    #[test]
    fn oversized_or_unidentified_layouts_use_the_clipped_direct_path() {
        let full = Rect::new(2, 3, 1024, 400);
        let cache = RowCache::with_size(full.size());
        let mut doc =
            PreparedRows::new((0..20).map(|i| Line::from(format!("line {i} •"))).collect());
        let mut base = Cell::new('~');
        base.fg = Color::Blue;
        for area in [full, VIEW] {
            let clip = Rect::new(area.x + 2, area.y + 1, 17, 5);
            if area == VIEW {
                doc.identity = None;
            }
            for top in [0, 15, usize::MAX] {
                let mut actual = Buffer::empty(clip);
                doc.render_opaque(&cache, top, area, &mut actual, base);
                let mut expected = Buffer::filled(clip, base);
                for (y, line) in (area.y..area.bottom()).zip(doc.lines().iter().skip(top)) {
                    line.render_with_style(
                        Rect::new(area.x, y, area.width, 1),
                        &mut expected,
                        Style::new(),
                    );
                }
                assert_eq!(actual, expected);
                assert!(cache.window.borrow().is_none());
            }
        }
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
    fn padding_and_style_survive_moves_repaints_and_sparse_transfers() {
        use crate::{Alignment, Span};
        let screen = Rect::new(0, 0, 400, 120);
        let pane = Rect::new(7, 2, 390, 116);
        let cache = RowCache::with_size(pane.size());
        let colors = Style::new().bg(Color::Blue).add_modifier(Modifier::BOLD);
        let mut lines = vec![
            Line::from("full row").style(colors),
            Line::from("right").alignment(Alignment::Right),
            Line::from(vec![Span::raw("title"), Span::styled("  ", colors)]),
            Line::from("·界").alignment(Alignment::Center),
            Line::from("X".repeat(500)),
        ];
        lines.extend((0..256).map(|n| Line::from(format!("item {n}"))));
        let rows = PreparedRows::new(lines);
        let mut display = Buffer::empty(screen);
        let mut prev = Buffer::frame(screen);
        for (i, top) in [
            0,
            1,
            4,
            5,
            6,
            7,
            6,
            30,
            40,
            39,
            3,
            2,
            3,
            4,
            5,
            261,
            262,
            260,
            usize::MAX,
            5,
        ]
        .into_iter()
        .enumerate()
        {
            let mut current = Buffer::frame(screen);
            let mut expected = Buffer::empty(screen);
            if i == 4 || i == 8 {
                current.set_cell((390, 14).into(), '!', colors);
            } else if i == 7 {
                current.fill_region(screen, Cell::new('?'));
                expected.fill_region(screen, Cell::new('?'));
            }
            let mut base = Cell::EMPTY;
            if (9..14).contains(&i) {
                base.apply_style(colors);
            }
            rows.render_opaque(&cache, top, pane, &mut current, base);
            expected.fill_region(pane, base);
            for (y, line) in rows
                .lines()
                .iter()
                .skip(top)
                .take(usize::from(pane.height))
                .enumerate()
            {
                line.render_with_style(
                    Rect::new(pane.x, pane.y + y as u16, pane.width, 1),
                    &mut expected,
                    Style::new(),
                );
            }
            assert_eq!(current, expected, "paint {i}");
            display.apply_diff(&prev, &current, Rect::ZERO);
            assert_eq!(display, expected, "present {i}");
            let mut check = prev.clone();
            for (pos, c) in current.diff_iter(&prev) {
                *check.get_mut(pos).unwrap() = *c;
            }
            assert_eq!(check, expected, "ANSI {i}");
            prev.reset();
            assert_eq!(prev, Buffer::empty(screen));
            prev = current;
        }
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
