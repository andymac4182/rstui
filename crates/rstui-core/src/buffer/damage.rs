//! Conservative coverage of cells that may differ from the base fill in a terminal frame.
//! One opaque panel may use a second fill. Outside the marked tiles the
//! base and optional panel describe every cell exactly. A large opaque
//! WidgetCache layer can replace these fills with its immutable raster.
//! Only the same fills or same layer permit skipping cells across frames.
//! A clear bit means that a tile still matches these fills. A set
//! bit makes no promise at all. Compare the union of both frames to include
//! erasures. Never use this metadata to infer equality for moved rows.

use super::{Buffer, Cell};
use crate::{Rect, Style};
use std::num::NonZeroUsize;
use std::ops::Range;

// Inline and independent of terminal dimensions. At 400×120 each bit
// covers eight columns on one row. Taller grids combine rows.
// Overestimation only costs comparisons. Each group can be skipped
// with a single bit test and contains a power of two bands.
const GROUP: usize = 4;
const ROWS: usize = u32::BITS as usize * GROUP;
const DISABLED: u8 = u8::MAX;
// After a large write, skip coverage bookkeeping until the next clear.
const DENSE: u8 = DISABLED - 1;

// Repeated horizontal rules can touch every tile of a calendar or
// timeline even when none of the rules actually moved. Describe one
// repeated run precisely. Unrelated writes still use the tile mask.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Rules {
    x: u16,
    width: u16,
    cell: Cell,
    rows: [u64; 2],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Damage {
    rows: [u64; ROWS],
    // Conservative index over groups of four bands. A clear bit
    // guarantees all four masks are empty. Clearing individual tiles
    // can leave a set bit, which only costs checking four extra masks.
    groups: u32,
    base: Cell,
    panel: Option<(Rect, Cell)>,
    layer: Option<NonZeroUsize>,
    // Outside marked tiles, cells of a copied layer have this patch.
    // Exact Style matters: Reset and leaving a channel unchanged can
    // look the same on a blank cell, but differ on the cached image.
    tint: Style,
    rules: Option<Rules>,
    x: u8,
    y: u8,
}

// The just-retired source, while an opaque cached pane is being rebuilt.
// Keep only metadata on the stack, with no second copy of the pixels.
pub(crate) struct LayerSnapshot {
    id: NonZeroUsize,
    damage: Damage,
}

impl Damage {
    pub(super) const OFF: Self = Self {
        rows: [0; ROWS],
        groups: 0,
        base: Cell::EMPTY,
        panel: None,
        layer: None,
        tint: Style::new(),
        rules: None,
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
            groups: 0,
            base: Cell::EMPTY,
            panel: None,
            layer: None,
            tint: Style::new(),
            rules: None,
            x: x.saturating_sub(6) as u8,
            y: y.saturating_sub(ROWS.ilog2()) as u8,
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
    // A freshly copied cache entry completely replaces its own rectangle.
    // Its identity covers the exact raster and placement, including style.
    // Treat every tile touching a margin as dirty, even if it was painted
    // *before* the copy. Later writes simply add to the mask. This proof
    // survives drawing a cursor, selection, modal or drag over the layer.
    pub(super) fn copied_layer(&mut self, area: Rect, clip: Rect, id: NonZeroUsize) {
        if !self.tracked() || clip.area() <= area.area() / 2 {
            return;
        }
        *self = Self::blank(area);
        self.layer = Some(id);
        self.mark_margins(area, clip);
    }

    fn mark_margins(&mut self, area: Rect, clip: Rect) {
        self.mark_outside(area, area, clip);
    }

    // Cover the four strips between nested rectangles. The inner
    // rectangle is known to be inside the outer one and nonempty.
    fn mark_outside(&mut self, area: Rect, outer: Rect, inner: Rect) {
        self.mark(
            area,
            Rect::new(outer.x, outer.y, outer.width, inner.y - outer.y),
        );
        self.mark(
            area,
            Rect::new(
                outer.x,
                inner.bottom(),
                outer.width,
                outer.bottom() - inner.bottom(),
            ),
        );
        self.mark(
            area,
            Rect::new(outer.x, inner.y, inner.x - outer.x, inner.height),
        );
        self.mark(
            area,
            Rect::new(
                inner.right(),
                inner.y,
                outer.right() - inner.right(),
                inner.height,
            ),
        );
    }

    // A genuinely opaque fill overwrites every earlier stroke. A tile
    // crossing the edge still has to be checked. Round both axes inward.
    fn covered(&mut self, area: Rect, clip: Rect) {
        let left = usize::from(clip.x - area.x).div_ceil(1 << self.x);
        let right = usize::from(clip.right() - area.x) >> self.x;
        let top = usize::from(clip.y - area.y).div_ceil(1 << self.y);
        let bottom = usize::from(clip.bottom() - area.y) >> self.y;
        if left < right && top < bottom {
            let mask = (u64::MAX << left) & (u64::MAX >> (64 - right));
            for row in &mut self.rows[top..bottom] {
                *row &= !mask;
            }
        }
    }

    pub(super) fn uniform(&self) -> Option<Cell> {
        (self.enabled()
            && self.layer.is_none()
            && self.rules.is_none()
            && self.panel.is_none()
            && self.rows == [0; ROWS])
            .then_some(self.base)
    }
    // A freshly cleared frame often starts with an opaque dialog. It
    // may already have exactly the requested fill, including its style.
    // Once any tiles are dirty, use the normal write path.
    #[inline]
    pub(super) fn matches_fill(&self, clip: Rect, cell: Cell) -> bool {
        if !self.enabled() || self.layer.is_some() || self.rules.is_some() || self.rows != [0; ROWS]
        {
            return false;
        }
        match self.panel {
            Some((panel, inside)) if panel.intersects(clip) => {
                inside == cell && panel.intersection(clip) == clip
            }
            _ => self.base == cell,
        }
    }

    // A nested opaque view may be clearing exactly the fill it just
    // inherited from its panel. Only later strokes, such as the border,
    // can require work. Keep every tile touching a clipped edge.
    pub(super) fn panel_spans(&self, area: Rect, clip: Rect, cell: Cell) -> Option<Spans> {
        let (panel, inside) = self.panel?;
        if !self.enabled()
            || self.rules.is_some()
            || inside != cell
            || clip.area() < 2048
            || panel.intersection(clip) != clip
        {
            return None;
        }
        let left = usize::from(clip.x - area.x) >> self.x;
        let right = usize::from(clip.right() - area.x).div_ceil(1 << self.x);
        let top = usize::from(clip.y - area.y) >> self.y;
        let bottom = usize::from(clip.bottom() - area.y).div_ceil(1 << self.y);
        let mask = (u64::MAX << left) & (u64::MAX >> (64 - right));
        let mut tiles = *self;
        let mut count = 0;
        for bits in &mut tiles.rows[top..bottom] {
            *bits &= mask;
            count += bits.count_ones();
        }
        if u64::from(count) << (self.x + self.y) >= u64::from(clip.area()) / 2 {
            return None;
        }
        Some(Spans {
            tiles,
            width: usize::from(area.width),
            height: usize::from(clip.bottom() - area.y),
            row: usize::from(clip.y - area.y),
            mask: 0,
            offset: 0,
        })
    }

    pub(super) fn clear_spans(self, area: Rect) -> Option<Spans> {
        if self.layer.is_none()
            && self.rules.is_none()
            && self.base == Cell::EMPTY
            && self.panel.is_none()
        {
            self.ranges(&self, area, 5)
        } else {
            None
        }
    }

    // A full-screen backdrop transforms every unmarked cell the same
    // way except for this panel. Keep all marks, even inside the panel.
    pub(super) fn backdrop(&self, area: Rect, panel: Rect, style: Style) -> Option<Self> {
        if !self.enabled() || self.rules.is_some() {
            return None;
        }
        let mut next = *self;
        if self.layer.is_some() {
            // The same cached pixels with the same tint are equal. Mark
            // the *hole* rather than all four bands of the backdrop.
            // More than one backdrop uses ordinary conservative marks.
            if self.tint != Style::new() || self.panel.is_some() {
                return None;
            }
            next.tint = style;
            // Even a very wide drawer can immediately replace the hole
            // with an opaque fill. Keep exact marks until that happens.
            if !panel.is_empty() {
                next.mark_tiles(area, panel);
            }
            return Some(next);
        }
        let inner = match self.panel {
            None => self.base,
            Some((r, cell)) if r == panel => cell,
            _ => return None,
        };
        next.base.apply_style(style);
        next.panel = (next.base != inner).then_some((panel, inner));
        Some(next)
    }

    // Only a uniform unmarked row can be described this way. A second
    // patch to the same row might depend on the first. Mark it instead.
    fn rule(&mut self, area: Rect, clip: Rect, glyph: char, style: Style) -> bool {
        let y = usize::from(clip.y - area.y);
        if y >= 128 {
            return false;
        }
        let mut cell = match self.panel {
            None => self.base,
            Some((panel, cell)) if panel.intersection(clip) == clip => cell,
            _ => return false,
        };
        cell.symbol = glyph;
        cell.apply_style(style);
        let rules = self.rules.get_or_insert(Rules {
            x: clip.x,
            width: clip.width,
            cell,
            rows: [0; 2],
        });
        let word = &mut rules.rows[y / 64];
        let bit = 1 << (y % 64);
        if rules.x != clip.x || rules.width != clip.width || rules.cell != cell || *word & bit != 0
        {
            return false;
        }
        *word |= bit;
        true
    }

    // Unmarked cells within a large rectangular patch all receive the
    // same transformation. Preserve earlier marks for text and borders.
    // Return true when the patch leaves the uniform part unchanged.
    pub(super) fn patch(
        &mut self,
        area: Rect,
        clip: Rect,
        symbol: Option<char>,
        style: crate::Style,
    ) -> bool {
        if !self.enabled() {
            return false;
        }
        if clip.height == 1
            && clip.width > area.width / 2
            && self.layer.is_none()
            && symbol.is_some_and(|ch| ch != ' ' && self.rule(area, clip, ch, style))
        {
            return false;
        }
        if self.layer.is_some() || self.rules.is_some() || clip.area() < area.area() / 8 {
            self.mark(area, clip);
            return false;
        }
        let change = |mut cell: Cell| {
            if let Some(ch) = symbol {
                cell.symbol = ch;
            }
            cell.apply_style(style);
            cell
        };
        if clip == area {
            let base = self.base;
            self.base = change(base);
            if let Some((rect, inside)) = self.panel {
                let next = change(inside);
                self.panel = (next != self.base).then_some((rect, next));
                return base == self.base && next == inside;
            }
            return base == self.base;
        }

        let inside = match self.panel {
            None => self.base,
            Some((panel, cell)) if panel.intersection(clip) == clip => cell,
            _ => {
                self.mark(area, clip);
                return false;
            }
        };
        let next = change(inside);
        if next == inside {
            return true;
        }
        if self.panel.is_some_and(|(panel, _)| panel != clip) {
            if clip.area() <= area.area() / 2 {
                self.mark(area, clip);
                return false;
            }
            // A second large fill nested inside an existing panel
            // (e.g. a weekly calendar grid). Keep the inner fill and
            // cover the old panel's fringe with ordinary marks.
            self.mark_margins(area, clip);
        }
        self.panel = (next != self.base).then_some((clip, next));
        false
    }

    // Keep large fills as a rectangle instead of marking many tiles.
    // A different second panel uses the ordinary conservative path.
    pub(super) fn fill(&mut self, area: Rect, clip: Rect, cell: Cell) {
        if !self.enabled() {
            return;
        }
        if self.layer.is_some() {
            if clip.area() >= area.area() / 32 && self.panel.is_none_or(|(panel, _)| panel == clip)
            {
                // An opaque panel over a cached picture owns its cells
                // even when its fill happens to match Cell::EMPTY.
                self.panel = Some((clip, cell));
                self.covered(area, clip);
            } else if self
                .panel
                .is_some_and(|(panel, inner)| inner == cell && panel.intersection(clip) == clip)
            {
                // A nested view such as a keymap can repaint the drawer's
                // interior without changing the surrounding base fill.
                self.covered(area, clip);
            } else {
                self.mark(area, clip);
            }
            return;
        }
        let track = self.rules.is_none()
            && match self.panel {
                Some((rect, _)) => rect == clip,
                None => clip.area() >= area.area() / 8,
            };
        if track {
            self.panel = (cell != self.base).then_some((clip, cell));
        } else if self.rules.is_some()
            || !self
                .panel
                .is_some_and(|(panel, inner)| inner == cell && panel.intersection(clip) == clip)
        {
            self.mark(area, clip);
        }
    }

    #[inline]
    fn mark_band(&mut self, band: usize, bits: u64) {
        self.groups |= 1 << (band / GROUP);
        self.rows[band] |= bits;
    }

    // Coordinates are relative to the backing grid and known in bounds.
    #[inline]
    pub(super) fn point(&mut self, x: u16, y: u16) {
        if self.enabled() {
            self.mark_band(usize::from(y >> self.y), 1 << (x >> self.x));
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
        self.mark_tiles(area, visible);
    }

    // Both callers supply a clipped, nonempty rectangle.
    #[inline]
    fn mark_tiles(&mut self, area: Rect, visible: Rect) {
        let first = (visible.x - area.x) >> self.x;
        let last = (visible.right() - 1 - area.x) >> self.x;
        let mask = (u64::MAX << first) & (u64::MAX >> (63 - last));
        let start = usize::from((visible.y - area.y) >> self.y);
        let end = usize::from((visible.bottom() - 1 - area.y) >> self.y);
        self.groups |=
            (u32::MAX << (start / GROUP)) & (u32::MAX >> (u32::BITS as usize - 1 - end / GROUP));
        for row in &mut self.rows[start..=end] {
            *row |= mask;
        }
    }

    #[inline]
    pub(super) fn row(&mut self, area: Rect, y: u16, start: u16, end: u16) {
        // Callers already clipped the nonempty span with row_indices.
        let first = (start.max(area.x) - area.x) >> self.x;
        let last = (end.min(area.right()) - 1 - area.x) >> self.x;
        let mask = (u64::MAX << first) & (u64::MAX >> (63 - last));
        self.mark_band(usize::from((y - area.y) >> self.y), mask);
    }

    // A thin overlay (a cursor or divider) is cheapest to emit cell
    // by cell. Wide overlays benefit from finding adjacent glyphs in
    // the row before mapping each cell to a position. Ignore the outer
    // bands, which include cached-layer margins on most frames.
    pub(super) fn sparse_layer(&self, height: u16) -> bool {
        if self.layer.is_none() || self.tint != Style::new() || self.panel.is_some() {
            return false;
        }
        if !self.enabled() {
            return true;
        }
        let last = usize::from(height.saturating_sub(1) >> self.y);
        !self.rows[1..last.max(1)].iter().any(|&bits| {
            let pairs = bits & (bits >> 1);
            pairs & (pairs >> 2) != 0
        })
    }

    // Dense frames cost less as a single contiguous span. Returning None
    // always selects the full scan, including mixed tracked/untracked pairs.
    pub(super) fn ranges(mut self, old: &Self, area: Rect, threshold: u32) -> Option<Spans> {
        if !self.enabled()
            || !old.enabled()
            || area.is_empty()
            || self.layer != old.layer
            || self.tint != old.tint
            || self.rules != old.rules
            || self.base != old.base
        {
            return None;
        }
        if self.panel != old.panel {
            match (self.panel, old.panel) {
                (Some((a, x)), Some((b, y))) if x == y => {
                    let overlap = a.intersection(b);
                    if overlap.is_empty() {
                        return None;
                    }
                    self.mark_outside(area, a, overlap);
                    self.mark_outside(area, b, overlap);
                }
                (Some((panel, _)), None) | (None, Some((panel, _))) => self.mark(area, panel),
                _ => return None,
            }
            if !self.enabled() {
                return None;
            }
        }
        debug_assert_eq!((self.x, self.y), (old.x, old.y));
        self.groups |= old.groups;
        let mut count = 0;
        let mut groups = self.groups;
        while groups != 0 {
            let first = groups.trailing_zeros() as usize * GROUP;
            groups &= groups - 1;
            for i in first..first + GROUP {
                self.rows[i] |= old.rows[i];
                count += self.rows[i].count_ones();
            }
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
    mask: u64,
    offset: usize,
}

// Consume the lowest contiguous run of set bits and return its
// untrimmed column range. All shifts are in 0..64 for nonzero masks.
#[inline]
fn take_run(mask: &mut u64, shift: u8) -> Range<usize> {
    let first = mask.trailing_zeros();
    let count = (*mask >> first).trailing_ones();
    *mask &= !(u64::MAX >> (64 - count) << first);
    (first as usize) << shift..((first + count) as usize) << shift
}

impl Spans {
    fn skip_empty(&mut self, band: usize) -> bool {
        let rest = self.tiles.groups >> (band / GROUP);
        if rest == 0 {
            return false;
        }
        let next = ((band / GROUP + rest.trailing_zeros() as usize) * GROUP).max(band + 1);
        self.row = next << self.tiles.y;
        true
    }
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
                if !self.skip_empty(band) {
                    return None;
                }
                continue;
            }
            self.row += 1;
        }
        let run = take_run(&mut self.mask, self.tiles.x);
        let start = run.start;
        let end = run.end.min(self.width);
        Some(self.offset + start..self.offset + end)
    }
}

impl Buffer {
    // Restore a retained background plus an opaque fill in one pass.
    // The back buffer may still hold an older position of the panel.
    // Intersecting clean tiles have exactly the right fill already.
    pub(crate) fn start_panel(&mut self, layer: &Self, panel: Rect, cell: Cell) -> bool {
        let Some(id) = layer.origin.map(|origin| origin.identity) else {
            return false;
        };
        if self.damage.layer != Some(id)
            || self.damage.panel.is_none()
            || !self.damage.enabled()
            || layer.area.width != self.area.width
            || self.area.intersection(layer.area) != layer.area
        {
            return false;
        }
        let area = self.area;
        let panel = area.intersection(panel);
        if panel.area() < 2048 {
            return false;
        }
        let mut target = Damage::blank(area);
        target.copied_layer(area, layer.area, id);
        target.fill(area, panel, cell);
        if target.panel.is_none() {
            return false;
        }
        let Some(spans) = target.ranges(&self.damage, area, 2) else {
            return false;
        };
        let stride = usize::from(area.width);
        let top = usize::from(layer.area.top() - area.top()) * stride;
        let bottom = top + layer.cells.len();
        let first = usize::from(panel.top() - area.top()) * stride;
        let last = usize::from(panel.bottom() - area.top()) * stride;
        let x = usize::from(panel.x - area.x);
        for run in spans {
            // A run never straddles a row. Equal strides mean its
            // source is either entirely in the layer or outside it.
            if (top..bottom).contains(&run.start) {
                self.cells[run.clone()]
                    .copy_from_slice(&layer.cells[run.start - top..run.end - top]);
            } else {
                self.cells[run.clone()].fill(Cell::EMPTY);
            }
            if (first..last).contains(&run.start) {
                let left = run.start / stride * stride + x;
                let begin = left.max(run.start);
                let end = (left + usize::from(panel.width)).min(run.end);
                if begin < end {
                    self.cells[begin..end].fill(cell);
                }
            }
        }
        self.damage = target;
        self.origin = None;
        true
    }

    pub(crate) fn has_layer(&self) -> bool {
        self.damage.enabled() && self.damage.layer.is_some()
    }

    // A closed layer matches at every clean tile. A frame assembled from
    // the same layer additionally needs the source's dirty tiles. Restore
    // those intersections and clear every cell outside the requested
    // rectangle. Return false without writes when a full copy costs less.
    pub(super) fn repair_layer(
        &mut self,
        source: &Self,
        clip: Rect,
        cached: Option<NonZeroUsize>,
    ) -> bool {
        if clip.area() <= self.area.area() / 2 || !self.has_layer() {
            return false;
        }
        let original;
        let other = if let Some(id) = cached {
            // The standalone cache stores original colors, even when
            // the last presentation painted a screen-wide backdrop.
            if self.damage.layer != Some(id)
                || self.damage.tint != Style::new()
                || source.area != clip
            {
                return false;
            }
            // A cached source has no overlay. Include the entire former
            // panel when restoring from it, including clean interior tiles.
            original = Damage {
                panel: None,
                ..self.damage
            };
            &original
        } else {
            if source.area != self.area {
                return false;
            }
            &source.damage
        };
        let Some(spans) = self.damage.ranges(other, self.area, 2) else {
            return false;
        };
        debug_assert_eq!(self.area.intersection(clip), clip);
        let width = usize::from(self.area.width);
        let left = usize::from(clip.x - self.area.x);
        let start = width * usize::from(clip.y - self.area.y);
        let end = start + width * usize::from(clip.height);
        if cached.is_none() || self.area == clip {
            // Equal strides. Copying marked margins here is harmless as
            // they are cleared below.
            for run in spans {
                self.cells[run.clone()].copy_from_slice(&source.cells[run]);
            }
        } else {
            // Every span fits in one row. Rebase its intersection to
            // the smaller cached surface's stride and starting point.
            for run in spans {
                if run.start < start || run.start >= end {
                    continue;
                }
                let y = (run.start - start) / width;
                let x0 = start + y * width + left;
                let first = run.start.max(x0);
                let last = run.end.min(x0 + usize::from(clip.width));
                if first < last {
                    let offset = y * usize::from(clip.width) + first - x0;
                    self.cells[first..last]
                        .copy_from_slice(&source.cells[offset..offset + (last - first)]);
                }
            }
        }
        self.clear_margins(clip);
        true
    }

    // A complete opaque copy only needs a reset outside the covered
    // rectangle. The caller installs a fresh layer identity and mask.
    pub(super) fn clear_margins(&mut self, clip: Rect) {
        let width = usize::from(self.area.width);
        let left = usize::from(clip.x - self.area.x);
        let right = left + usize::from(clip.width);
        let start = width * usize::from(clip.y - self.area.y);
        let end = start + width * usize::from(clip.height);
        super::fill_cells(&mut self.cells[..start], Cell::EMPTY);
        super::fill_cells(&mut self.cells[end..], Cell::EMPTY);
        if left != 0 || right != width {
            for row in self.cells[start..end].chunks_exact_mut(width) {
                super::fill_cells(&mut row[..left], Cell::EMPTY);
                super::fill_cells(&mut row[right..], Cell::EMPTY);
            }
        }
        self.origin = None;
    }

    /// Whether less than half the frame needs comparison after painting
    /// over a shared layer. Useful for choosing a sparse diff instead of
    /// scanning the screen for scroll operations. Always use an exact diff
    /// for drawing. A false result makes no claim about the changed cells.
    #[must_use]
    pub fn has_sparse_overlay(&self, previous: &Self) -> bool {
        self.area == previous.area
            && self.damage.layer.is_some()
            && self.damage.ranges(&previous.damage, self.area, 2).is_some()
    }

    // On large flat patches only the marked tiles need a per-cell
    // read. Unmarked runs resolve to a single new Cell. Copy a short
    // repeated seed there so the cost scales with the styled content.
    pub(super) fn patch_flat(
        &mut self,
        clip: Rect,
        symbol: Option<char>,
        style: crate::Style,
        preserved: bool,
    ) -> bool {
        let area = self.area;
        if !self.damage.enabled()
            || self.damage.layer.is_some()
            || self.damage.rules.is_some()
            || clip.width < 64
            || clip.area() < area.area() / 4
        {
            return false;
        }
        let fill = match self.damage.panel {
            Some((panel, cell)) if panel.intersection(clip) == clip => cell,
            None => self.damage.base,
            _ => return false,
        };
        let stride = usize::from(area.width);
        let first = usize::from(clip.y - area.y);
        let last = first + usize::from(clip.height);
        let left = usize::from(clip.x - area.x);
        let right = left + usize::from(clip.width);
        let x = self.damage.x;
        let y = self.damage.y;
        let inside = u64::MAX << (left >> x) & (u64::MAX >> (63 - ((right - 1) >> x)));
        let masks = &self.damage.rows[first >> y..=((last - 1) >> y)];
        let marked: u32 = masks.iter().map(|m| (m & inside).count_ones()).sum();
        if marked * 3 >= inside.count_ones() * masks.len() as u32 {
            return false;
        }
        let seed = [fill; 128];
        let copy_fill = |cells: &mut [Cell]| {
            if preserved {
                return;
            }
            for run in cells.chunks_mut(seed.len()) {
                run.copy_from_slice(&seed[..run.len()]);
            }
        };
        for (i, row) in self.cells[first * stride..last * stride]
            .chunks_exact_mut(stride)
            .enumerate()
        {
            let mut mask = self.damage.rows[(first + i) >> y] & inside;
            let mut cursor = left;
            while mask != 0 {
                let run = take_run(&mut mask, x);
                let start = run.start.max(left);
                let end = run.end.min(right);
                copy_fill(&mut row[cursor..start]);
                let marked = &mut row[start..end];
                if let Some(ch) = symbol {
                    Cell::paint_slice(marked, ch, style);
                } else {
                    Cell::style_slice(marked, style);
                }
                cursor = end;
            }
            copy_fill(&mut row[cursor..right]);
        }
        true
    }

    pub(crate) fn reset_frame(&mut self, area: Rect) {
        self.reset_area(area);
        self.damage = Damage::blank(area);
    }

    pub(crate) fn resize_frame(&mut self, area: Rect) {
        if self.damage.uniform() == Some(Cell::EMPTY) {
            self.reset_frame(area);
            return;
        }
        let overlap = self.area.intersection(area);
        self.resize(area);
        self.damage = Damage::blank(area);
        self.damage.mark(area, overlap);
    }

    // Treat the old pixels as a closed layer before applying incremental
    // updates. Its old identity defines equality only on untouched tiles.
    // finish_layer always assigns a new identity before publishing.
    pub(crate) fn begin_layer_update(&mut self) {
        if let Some(origin) = self.origin {
            self.damage
                .copied_layer(self.area, self.area, origin.identity);
        }
    }

    pub(crate) fn layer_snapshot(&self) -> Option<LayerSnapshot> {
        Some(LayerSnapshot {
            id: self.origin?.identity,
            damage: self.damage,
        })
    }

    // The previous frame may include a cursor, a drag preview, a selection
    // or a backdrop over the old cache. Keep all of its marks. If the old
    // and new sources share a background, the union of their marks proves
    // where they can differ. Translate that union from layer-local tiles
    // into terminal tiles, which can use a different origin and scale.
    pub(crate) fn advance_layer(&mut self, old: &LayerSnapshot, layer: &Self) {
        let Some(origin) = layer.origin else {
            return;
        };
        let clip = layer.area;
        if self.damage.layer != Some(old.id)
            || !self.damage.enabled()
            || self.area.intersection(clip) != clip
        {
            return;
        }
        let Some(spans) = layer.damage.ranges(&old.damage, clip, 1) else {
            return;
        };
        let ink = spans.tiles;
        self.damage.layer = Some(origin.identity);
        let height = 1usize << ink.y;
        // A full-width panel usually has the same horizontal grid
        // and a whole-band vertical offset. Merge those masks directly
        // instead of turning each run into a rectangle and back.
        let dy = usize::from(clip.y - self.area.y);
        if clip.x == self.area.x
            && ink.x == self.damage.x
            && ink.y == self.damage.y
            && dy % height == 0
        {
            let first = dy >> ink.y;
            let bands = usize::from(clip.height).div_ceil(height);
            for (i, &mask) in ink.rows[..bands].iter().enumerate() {
                if mask != 0 {
                    self.damage.mark_band(first + i, mask);
                }
            }
            return;
        }
        for (band, mut mask) in ink.rows.into_iter().enumerate() {
            if mask == 0 {
                continue;
            }
            let y = band * height;
            let h = height.min(usize::from(clip.height) - y);
            while mask != 0 {
                let run = take_run(&mut mask, ink.x);
                let width = run.end.min(usize::from(clip.width)) - run.start;
                let tile = Rect::new(
                    clip.x + run.start as u16,
                    clip.y + y as u16,
                    width as u16,
                    h as u16,
                );
                self.damage.mark(self.area, tile);
            }
        }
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
        if let Some(ranges) = new.comparison_ranges(old) {
            let mut end = 0;
            let mut reconstructed = old.clone();
            let width = usize::from(area.width);
            for span in ranges {
                assert!(span.start >= end && !span.is_empty());
                assert_eq!(span.start / width, (span.end - 1) / width);
                end = span.end;
                reconstructed.cells[span.clone()].copy_from_slice(&new.cells[span]);
            }
            assert_eq!(reconstructed.cells, new.cells);
        }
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
    fn single_line_margins_only_compare_their_own_rows_at_400_by_120() {
        let area = Rect::new(7, 19, 400, 120);
        let mut previous = Buffer::frame(area);
        let mut current = Buffer::frame(area);
        previous.row_slice_mut(19, 7..407).fill(Cell::new('a'));
        current.row_slice_mut(138, 7..407).fill(Cell::new('b'));
        let ranges = current
            .comparison_ranges(&previous)
            .unwrap()
            .collect::<Vec<_>>();
        assert_eq!(ranges, [0..400, 47_600..48_000]);
        verify_pair(&previous, &current);
    }

    #[test]
    fn disjoint_row_groups_keep_erasures_and_skip_empty_gaps() {
        for height in [120, 127, 128, 129, 255, 256, 257, 512] {
            let area = Rect::new(5, 12, 83, height);
            let mut previous = Buffer::frame(area);
            let mut current = Buffer::frame(area);
            let step = 1 << current.damage.y;
            // Alternating old and new writes, with isolated bands at
            // both ends and a mix of point, row and rectangle damage.
            for group in [0u16, 1, 3, 6, 11, 16, 21, 24, 27, 28, 30, 31] {
                let y = area.y + group * 4 * step;
                if y >= area.bottom() {
                    break;
                }
                let target = if group % 2 == 0 {
                    &mut current
                } else {
                    &mut previous
                };
                target.set_cell(Position::new(5, y), 'x', Style::new());
                let last = (y + 4 * step - 1).min(area.bottom() - 1);
                target.row_slice_mut(last, 83..88).fill(Cell::new('o'));
                target.paint_region(Rect::new(37, last, 6, 2), 'z', Style::new());
            }
            verify_pair(&previous, &current);
            verify_pair(&current, &previous);
        }
    }

    #[test]
    fn sparse_cached_rows_restore_dirty_panel_edges_and_keep_exact_diffs() {
        use crate::{Alignment, Line, PreparedRows, RowCache, Span};

        let screen = Rect::new(11, 9, 192, 62);
        let panel = Rect::new(15, 12, 182, 56);
        let pane = Rect::new(18, 14, 176, 52);
        let accent = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
        let mut base = Cell::new('.');
        base.bg = Color::Blue;
        let document = PreparedRows::new(
            (0..130)
                .map(|i| match i % 19 {
                    0 => Line::from("━".repeat(180)),
                    1 => Line::from("右界").alignment(Alignment::Right),
                    2 => Line::from(vec![Span::raw("界"), Span::styled("  ", accent)]),
                    3 => Line::from(""),
                    _ => Line::from(format!("row {i}")),
                })
                .collect(),
        );
        let cache = RowCache::with_size(pane.size());
        let mut old = Buffer::frame(screen);
        for view in [pane, Rect::new(4, 7, 176, 52), pane] {
            for top in [0, 1, 51, 52, 53, 52, 89, 129, 130, usize::MAX, 3] {
                let mut buf = Buffer::frame(screen);
                buf.fill_region(panel, base);
                // A border stroke outside the view must survive. A cursor
                // in the padding and a previous selection must disappear.
                buf.set_cell((16, 16).into(), '|', accent);
                buf.set_cell((191, 27).into(), 'X', accent);
                buf.set_style(Rect::new(90, 39, 71, 1), accent);
                let mut expected = buf.clone();
                let mut full = Buffer::filled(view, base);
                for (y, line) in document.lines().iter().skip(top).take(52).enumerate() {
                    let row = Rect::new(view.x, view.y + y as u16, view.width, 1);
                    line.render_with_style(row, &mut full, Style::new());
                }
                expected.copy_region(&full, view);
                document.render_opaque(&cache, top, view, &mut buf, base);
                assert_eq!(buf, expected, "view {view:?}, scroll {top}");
                if let Some((source, target)) = buf.reused_rows(&old) {
                    for (a, b) in source.positions().zip(target.positions()) {
                        assert_eq!(old.get(a), buf.get(b));
                    }
                }
                verify_pair(&old, &buf);
                old = buf;
            }
        }
    }

    #[test]
    fn comparison_rows_respect_empty_resized_and_overflowing_areas() {
        for area in [Rect::ZERO, Rect::new(3, 4, 0, 7), Rect::new(3, 4, 8, 0)] {
            let blank = Buffer::empty(area);
            assert_eq!(blank.comparison_ranges(&blank).unwrap().count(), 0);
        }
        let area = Rect::new(7, 4, 9, 3);
        let blank = Buffer::empty(area);
        let rows: Vec<_> = blank.comparison_ranges(&blank).unwrap().collect();
        assert_eq!(rows, [0..9, 9..18, 18..27]);
        for bad in [
            Rect {
                x: u16::MAX,
                y: 0,
                width: 1,
                height: 1,
            },
            Rect {
                x: 10,
                y: u16::MAX,
                width: 4,
                height: 1,
            },
        ] {
            let other = Buffer::empty(bad);
            assert!(other.comparison_ranges(&blank).is_none());
            assert!(other.comparison_ranges(&other).is_none());
        }
    }

    #[test]
    fn diff_resumes_inside_a_run_and_across_dense_and_sparse_bands() {
        let area = Rect::new(3, 5, 400, 120);
        for bands in [1, 8, 15] {
            let old = Buffer::frame(area);
            let mut next = Buffer::frame(area);
            for band in 0..bands {
                let y = area.y + band * 8;
                next.paint_region(Rect::new(area.x, y, area.width, 1), 'x', Style::new());
                next.set_cell(
                    Position::new(area.x + 11, y + 3),
                    ' ',
                    Style::new().bg(Color::Red),
                );
            }
            verify_pair(&old, &next);
            let mut diff = next.diff_iter(&old);
            assert_eq!(diff.nth(77).unwrap().0, Position::new(80, 5));
            assert_eq!(diff.nth(321).unwrap().0, Position::new(402, 5));
            assert_eq!(diff.next().unwrap().0, Position::new(14, 8));
            assert_eq!(diff.by_ref().count(), usize::from(bands - 1) * 401);
            assert!(diff.next().is_none());
            assert!(diff.next().is_none());
        }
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
    fn an_unchanged_copy_tracks_every_later_write_and_keeps_clones_distinct() {
        let area = Rect::new(15, 29, 400, 120);
        let central = Rect::new(39, 30, 376, 117);
        let mut last = Buffer::frame(area);
        last.paint_region(area, 'a', Style::new().bg(Color::Green));
        let mut held = last.clone();
        for step in 0..24u16 {
            let mut next = Buffer::frame(area);
            next.paint_region(area, '0', Style::new().fg(Color::Blue));
            let original = last.clone();
            next.reuse_region(&mut last, central, false);
            assert!(next.has_sparse_overlay(&last));
            assert!(!next.has_sparse_overlay(&original));
            assert_eq!(last, original);
            // Mark cells before, inside and after a moved preview. Changing
            // either side of a clone must never invalidate the other's proof.
            let x = central.x + (step * 149) % (central.width - 31);
            let y = central.y + (step * 17) % (central.height - 3);
            next.row_slice_mut(y, x..x + 24).fill(Cell::new('y'));
            next.set_style(Rect::new(x + 3, y + 1, 7, 1), Style::new().bg(Color::Red));
            next.get_mut(Position::new(x + 16, y + 2)).unwrap().symbol = '→';
            next.set_str(Position::new(area.x, area.y), "margin", Style::new());
            assert!(next.has_sparse_overlay(&last));
            verify_pair(&last, &next);
            verify_pair(&held, &next);
            verify_pair(&original, &next);
            let mut altered = last.clone();
            altered.clear_region(Rect::new(x, y + 2, 21, 1));
            verify_pair(&altered, &next);
            altered.paint_region(area, 'b', Style::new());
            assert!(!next.has_sparse_overlay(&altered));
            verify_pair(&altered, &next);
            if step % 9 == 0 {
                held = next.clone();
            }
            last = next;
        }
    }

    #[test]
    fn empty_narrow_shifted_and_untracked_copies_have_no_sparse_overlay_hint() {
        let area = Rect::new(0, 0, 400, 120);
        let mut current = Buffer::frame(area);
        let mut old = Buffer::frame(area);
        old.set_str(Position::new(41, 3), "abc", Style::new());
        for rect in [Rect::ZERO, Rect::new(1, 1, 200, 112)] {
            current.reuse_region(&mut old, rect, false);
            assert!(!current.has_sparse_overlay(&old));
            verify_pair(&old, &current);
        }
        current.copy_and_mark(
            &mut old,
            Rect::new(0, 1, 400, 119),
            Rect::new(0, 0, 400, 119),
        );
        assert!(!current.has_sparse_overlay(&old));
        verify_pair(&old, &current);
        let mut plain = Buffer::empty(area);
        current.reuse_region(&mut plain, area, false);
        assert!(!current.has_sparse_overlay(&plain));
        current.reuse_region(&mut old, area, false);
        assert!(current.has_sparse_overlay(&old));
        old.resize_frame(Rect::new(0, 0, 401, 120));
        assert!(!current.has_sparse_overlay(&old));
    }

    #[test]
    fn clipped_panels_restore_margins_and_preserve_marks_beside_a_nested_fill() {
        let area = Rect::new(11, 7, 512, 128);
        let layer_rect = Rect::new(11, 10, 512, 120);
        let mut layer = Buffer::frame(layer_rect);
        for y in layer_rect.top()..layer_rect.bottom() {
            layer.paint_region(
                Rect::new(11, y, 512, 1),
                '~',
                Style::new().fg(Color::Indexed(y as u8)),
            );
        }
        layer.finish_layer();
        let mut back = Buffer::frame(area);
        let fill = Cell {
            bg: Color::Magenta,
            ..Cell::EMPTY
        };
        let mut hits = 0;
        for i in 0..97u16 {
            let panel = Rect::new(9 + i * 3, 3 + i % 13, 525, 134 - i % 9);
            let mut expected = Buffer::empty(area);
            expected.copy_region(&layer, layer_rect);
            expected.fill_region(panel, fill);
            if back.start_panel(&layer, panel, fill) {
                hits += 1;
            } else {
                back.start_layer(&layer);
                back.fill_region(panel, fill);
            }
            assert_eq!(back, expected, "outer, {i}");
            let inner = Rect::new(panel.x + 4, panel.y + 8, 520 - i * 3, 86 + i % 7);
            for b in [&mut back, &mut expected] {
                let mark = Style::new().add_modifier(Modifier::REVERSED);
                for y in [inner.y - 1, inner.y, inner.bottom() - 1, inner.bottom()] {
                    b.set_str(Position::new(inner.x - 1, y), "####", mark);
                    b.set_str(Position::new(inner.right() - 2, y), "####", mark);
                }
                b.set_str(Position::new(12, 8), "margin", mark);
                b.fill_region(inner, fill);
            }
            assert_eq!(back, expected, "nested, {i}");
        }
        assert!(hits > 85, "moving panels lost the partial copy ({hits})");
    }

    #[test]
    fn wide_moving_panels_only_skip_tiles_wholly_covered_by_matching_fills() {
        let area = Rect::new(2, 3, 397, 117);
        let clip = Rect::new(3, 5, 390, 113);
        let mut cache = Buffer::empty(clip);
        cache.paint_region(clip, '~', Style::new().fg(Color::Blue));
        cache.finish_layer();
        let mut front = Buffer::frame(area);
        let mut back = Buffer::frame(area);
        let mut hints = 0;
        for i in 0..98u16 {
            let pane = Rect::new(
                area.x + (i * 3) % 113,
                area.y + i % 3,
                268 + i % 11,
                108 + i % 4,
            );
            let dim = Style::new().fg(Color::Gray).add_modifier(Modifier::DIM);
            let color = Style::new().bg(Color::Indexed((i / 13) as u8));
            let mut fill = Cell::new(' ');
            if i % 11 != 0 {
                fill.apply_style(color);
            }
            let mut expected = Buffer::empty(area);
            expected.copy_region(&cache, clip);
            back.start_layer(&cache);
            assert_eq!(back, expected, "failed to restore the layer on frame {i}");
            for b in [&mut back, &mut expected] {
                // Interior fills may discard these marks, but both edge
                // fragments must survive. Include cached and plain cells.
                b.set_str(Position::new(pane.x - 1, pane.y + 1), "old", color);
                b.set_str(Position::new(pane.right() - 2, pane.y + 6), "right", color);
                if i % 17 != 0 {
                    b.set_style_around(area, pane, dim);
                }
                if i % 19 != 0 {
                    b.fill_region(pane, fill);
                    b.set_cell(Position::new(pane.x + 30, pane.y + 20), '?', color);
                    b.fill_region(
                        Rect::new(pane.x + 1, pane.y + 1, pane.width - 2, pane.height - 2),
                        fill,
                    );
                }
                b.set_str(Position::new(pane.x + 8, pane.y + 2), "resize", color);
                if i % 9 == 2 {
                    b.fill_region(Rect::new(17, 44, 200, 39), Cell::new('x'));
                }
            }
            assert_eq!(back, expected);
            verify_pair(&front, &back);
            if back.has_sparse_overlay(&front) {
                hints += 1;
            }
            std::mem::swap(&mut front, &mut back);
        }
        assert!(hints >= 25, "large panels forced a full scan ({hints})");
    }

    #[test]
    fn repeated_rules_keep_styles_and_handle_partial_overwrites_and_row_limits() {
        let area = Rect::new(7, 11, 181, 139);
        let body = Rect::new(10, 12, 170, 136);
        let mut old = Buffer::frame(area);
        let mut matched = 0;
        for i in 0..26u16 {
            let mut frame = Buffer::frame(area);
            let mut plain = Buffer::empty(area);
            for b in [&mut frame, &mut plain] {
                let base = Style::new().fg(Color::Gray);
                let grid = base.fg(Color::Indexed((i / 5) as u8));
                b.set_style(body, base);
                b.set_str(
                    Position::new(24 + i, 12),
                    "early",
                    Style::new().bg(Color::Blue),
                );
                for y in (12..145).step_by(4) {
                    b.paint_region(Rect::new(15, y, 150, 1), '·', grid);
                }
                for y in [area.y + 63, area.y + 64, area.y + 127, area.y + 128] {
                    b.paint_region(Rect::new(15, y, 150, 1), '·', grid);
                }
                b.paint_region(Rect::new(15, 16, 150, 1), '─', Style::new().bg(Color::Red));
                b.paint_region(Rect::new(15, 16, 150, 1), '·', grid);
                b.paint_region(Rect::new(16, 21, 148, 1), '·', grid);
                b.set_str(
                    Position::new(109, 20 + i),
                    "late",
                    Style::new().fg(Color::Yellow),
                );
                match i % 12 {
                    6 => b.set_style(body, base),
                    7 => b.fill_region(body, Cell::EMPTY),
                    8 => b.set_style_around(area, body, grid),
                    9 => b.paint_region(body, ' ', base),
                    10 => b.set_style(area, grid),
                    11 => b.reset(),
                    _ => {}
                }
            }
            assert_eq!(frame, plain);
            verify_pair(&old, &frame);
            if frame.damage.ranges(&old.damage, area, 1).is_some() {
                matched += 1;
            }
            old = frame;
        }
        assert!(matched >= 7);
        let mut ruled = Buffer::frame(area);
        ruled.paint_region(Rect::new(area.x, area.y, 181, 1), '─', Style::new());
        ruled.fill_region(area, Cell::EMPTY);
        assert_eq!(ruled, Buffer::empty(area));
        ruled.paint_region(Rect::new(area.x, area.y, 181, 1), '─', Style::new());
        ruled.reset();
        assert_eq!(ruled, Buffer::empty(area));
    }

    #[test]
    fn cache_replacement_preserves_overlay_erasures_and_remaps_clipped_tiles() {
        // Layer and terminal grids can have different tile widths and
        // different origins. Their last tiles can be short in both axes.
        for (area, clip) in [
            (Rect::new(0, 0, 400, 120), Rect::new(0, 1, 400, 118)),
            (Rect::new(3, 2, 270, 70), Rect::new(8, 5, 253, 62)),
            (Rect::new(3, 4, 141, 67), Rect::new(14, 7, 128, 64)),
        ] {
            let panel = Rect::new(clip.x + 4, clip.y + 2, clip.width - 5, clip.height - 3);
            let nested = Rect::new(panel.x + 1, panel.y + 1, panel.width - 4, panel.height - 3);
            let selected = Rect::new(panel.x + 2, panel.y + 1, 12, 3);
            let mut source = Buffer::frame(clip);
            let mut full = Buffer::empty(clip);
            let mut front = Buffer::frame(area);
            let mut back = Buffer::frame(area);
            let mut hints = 0;
            for i in 0..40u16 {
                let old = source.layer_snapshot();
                let ink = Style::new()
                    .fg(Color::Rgb(1, 55, (i / 7) as u8))
                    .bg(Color::Blue);
                let text = Style::new().fg(Color::White).add_modifier(Modifier::BOLD);
                let pos = Position::new(
                    clip.x + (i * 73) % clip.width,
                    clip.y + (i * 31) % clip.height,
                );
                for b in [&mut source, &mut full] {
                    b.reset();
                    b.paint_region(panel, ' ', ink);
                    b.set_str(pos, "moving text", text);
                    b.set_style(nested, ink);
                    let last = Position::new(clip.right() - 1, clip.bottom() - 1);
                    if i % 2 == 0 {
                        b.set_cell(last, '@', text);
                    }
                    if i % 5 == 0 {
                        b.paint_region(selected, ' ', ink);
                    }
                }
                assert_eq!(source, full);
                source.finish_layer();
                let before = front.clone();
                if let Some(old) = old.as_ref() {
                    front.advance_layer(old, &source);
                }
                // Re-tagging for diff/repair must never change actual cells.
                assert_eq!(front, before);
                back.start_layer(&source);
                let mut reference = Buffer::empty(area);
                reference.copy_region(&full, clip);
                for b in [&mut back, &mut reference] {
                    if i % 6 < 3 {
                        b.set_style_around(area, selected, Style::new().fg(Color::Gray));
                    }
                    b.set_cell(Position::new(area.x, area.y), '#', ink);
                    if i % 4 == 1 {
                        b.set_style(selected, text);
                    }
                }
                assert_eq!(back, reference);
                verify_pair(&front, &back);
                if back.has_sparse_overlay(&front) {
                    hints += 1;
                }
                std::mem::swap(&mut front, &mut back);
            }
            assert!(hints > 8, "did not skip clean tiles at {area:?}");
        }
    }

    #[test]
    fn wide_and_sparse_overlays_on_the_same_layer_match_exact_changes() {
        let area = Rect::new(11, 7, 400, 120);
        let mut layer = Buffer::filled(area, Cell::new('.'));
        layer.finish_layer();
        let overlay = |band| {
            let mut frame = Buffer::frame(area);
            frame.copy_layer(&layer);
            frame.paint_region(Rect::new(11, 7, 400, 1), '═', Style::new());
            frame.paint_region(Rect::new(11, 126, 400, 1), '═', Style::new());
            frame.paint_region(band, '─', Style::new().fg(Color::Blue));
            frame
        };
        let thin = overlay(Rect::new(43, 22, 1, 70));
        let wide = overlay(Rect::new(29, 22, 300, 1));
        assert!(thin.comparison_ranges(&wide).is_none());
        assert!(wide.comparison_ranges(&thin).is_some());
        verify_pair(&thin, &wide);
        verify_pair(&wide, &thin);
    }

    #[test]
    fn moving_overlays_compare_both_positions_and_all_margins_of_the_same_layer() {
        let area = Rect::new(11, 7, 400, 120);
        let panel = Rect::new(33, 8, 371, 116);
        let mut layer = Buffer::filled(panel, Cell::new('█'));
        layer.finish_layer();
        let mut last = Buffer::frame(area);
        for i in 0..12 {
            let mut frame = Buffer::frame(area);
            let mut reference = Buffer::empty(area);
            if i == 6 {
                layer.set_style(panel, Style::new().fg(Color::Blue));
                layer.finish_layer();
            }
            for target in [&mut frame, &mut reference] {
                // Draw the chrome before copying the opaque panel.
                target.paint_region(area, char::from(b'A' + i), Style::new());
                target.copy_layer(&layer);
                let x = 51 + u16::from(i) * 19;
                let ghost = Rect::new(x, 33, 24, 3);
                if i % 3 != 2 {
                    target.clear_region(ghost);
                    target.set_str_clipped(ghost.position(), 24, "now", Style::new());
                }
                target.get_mut(Position::new(x, 110)).unwrap().symbol = '⤵';
                target.row_slice_mut(43, x..x + 2)[1].bg = Color::Red;
            }
            assert_eq!(frame, reference);
            if i != 0 {
                let sparse = frame.damage.ranges(&last.damage, area, 2);
                assert_eq!(sparse.is_some(), i != 6);
            }
            verify_pair(&last, &frame);
            last = frame;
        }
    }

    #[test]
    fn moving_dimmed_drawers_preserve_the_cached_image_and_exact_diffs() {
        let area = Rect::new(11, 7, 400, 120);
        let clip = Rect::new(21, 9, 383, 116);
        let mut seed = Cell::new('λ');
        seed.apply_style(
            Style::new()
                .fg(Color::Blue)
                .bg(Color::Black)
                .add_modifier(Modifier::BOLD),
        );
        let mut layer = Buffer::filled(clip, seed);
        layer.set_str(
            clip.position(),
            "cached text",
            Style::new().fg(Color::Yellow),
        );
        layer.finish_layer();
        let mut old = Buffer::frame(area);
        let mut frame = Buffer::frame(area);
        let dim = Style::new().fg(Color::Red);
        let reset = Style::new().fg(Color::Reset);
        // On an empty cell these two styles are indistinguishable.
        let remove = Style::new().remove_modifier(Modifier::BOLD);
        for (n, tint) in [dim, dim, dim, reset, remove, remove, Style::new(), dim, dim]
            .into_iter()
            .enumerate()
        {
            // The backing buffer still contains the frame from two
            // presentations ago. A tinted copy cannot serve as raw pixels.
            frame.start_layer(&layer);
            let mut reference = Buffer::empty(area);
            reference.copy_region(&layer, clip);
            assert_eq!(frame.cells(), reference.cells());
            let panel = Rect::new(
                area.right() - 38 - n as u16 * 3,
                area.y,
                38 + n as u16 * 3,
                area.height,
            );
            for target in [&mut frame, &mut reference] {
                target.set_cell(Position::new(27 + n as u16, 16), '→', Style::new());
                target.set_style_around(area, panel, tint);
                target.paint_region(panel, '░', Style::new().fg(Color::Green));
                if n == 8 {
                    target.set_style_around(area, Rect::new(120, 55, 40, 3), reset);
                }
            }
            assert_eq!(frame.cells(), reference.cells());
            if n < 8 {
                assert_eq!(frame.has_sparse_overlay(&old), matches!(n, 1 | 2 | 5));
            }
            verify_pair(&old, &frame);
            std::mem::swap(&mut frame, &mut old);
        }
    }

    #[test]
    fn a_large_opaque_copy_clears_only_its_margins_even_after_a_key_change() {
        let area = Rect::new(17, 9, 190, 70);
        let mut b = Buffer::frame(area);
        for dx in [0, 15, 1, 8, 0] {
            let rect = Rect::new(
                area.x + dx,
                area.y + dx / 3,
                area.width - 2 * dx,
                area.height - dx,
            );
            let mut layer = Buffer::filled(rect, Cell::new('☀'));
            layer.finish_layer();
            b.start_layer(&layer);
            let mut expected = Buffer::empty(area);
            expected.copy_region(&layer, rect);
            assert_eq!(b.cells(), expected.cells());
            b.paint_region(Rect::new(49, 31, 5, 3), 'A', Style::new());
            b.set_style_around(
                area,
                Rect::new(113, 31, 8, 3),
                Style::new().fg(Color::Magenta),
            );
        }
    }

    #[test]
    fn cached_content_is_never_treated_as_a_flat_fill() {
        let area = Rect::new(0, 0, 157, 69);
        let mut layer = Buffer::filled(area, Cell::new('★'));
        layer.finish_layer();
        let mut old = Buffer::frame(area);
        old.copy_layer(&layer);
        let mut current = old.clone();
        let mut reference = Buffer::empty(area);
        reference.copy_layer(&layer);
        for frame in [&mut current, &mut reference] {
            frame.clear_region(Rect::new(7, 13, 4, 5));
            frame.set_style(Rect::new(12, 19, 115, 31), Style::new().fg(Color::Blue));
            frame.paint_region(Rect::new(2, 6, 111, 15), '!', Style::new());
            frame.fill_region(Rect::new(23, 23, 120, 18), Cell::new('m'));
            frame.set_style_around(area, Rect::new(7, 9, 134, 55), Style::new().bg(Color::Red));
        }
        assert_eq!(current, reference);
        verify_pair(&old, &current);
        current.set_style(area, Style::new().fg(Color::Green));
        reference.set_style(area, Style::new().fg(Color::Green));
        assert_eq!(current, reference);
        verify_pair(&old, &current);
        current.clear_region(area);
        assert_eq!(current, Buffer::empty(area));
        verify_pair(&old, &current);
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
    fn repeated_fills_only_skip_untouched_cells_with_matching_attributes() {
        let area = Rect::new(8, 7, 400, 120);
        let panel = Rect::new(32, 10, 320, 106);
        let stamp = Cell {
            fg: Color::Blue,
            ..Cell::new('x')
        };
        let mut actual = Buffer::frame(area);
        let mut plain = Buffer::empty(area);
        for phase in 0..8 {
            for b in [&mut actual, &mut plain] {
                b.reset();
                if phase & 1 == 0 {
                    b.set_style_around(area, panel, Style::new().bg(Color::Red));
                }
                let fill = if phase & 2 == 0 { Cell::EMPTY } else { stamp };
                b.fill_region(panel, fill);
                b.fill_region(panel, fill);
                b.fill_region(Rect::new(40, 12, 290, 92), fill);
                b.set_cell(Position::new(42, 14), 'z', Style::new().bg(Color::Green));
                b.fill_region(panel, fill);
                if phase & 4 == 0 {
                    b.fill_region(Rect::new(0, 0, 340, 124), fill);
                }
                b.fill_region(Rect::new(316, 0, 90, 90), Cell::EMPTY);
                b.clear_region(panel);
            }
            assert_eq!(actual, plain);
            verify_pair(&Buffer::frame(area), &actual);
        }
    }

    #[test]
    fn styled_panels_preserve_sparse_diff_and_match_untracked_cells() {
        let area = Rect::new(5, 7, 400, 120);
        let panel = Rect::new(17, 19, 360, 94);
        let mut previous = Buffer::frame(area);
        let mut frame = Buffer::frame(area);
        for i in 0..40u16 {
            let mut plain = Buffer::empty(area);
            for b in [&mut frame, &mut plain] {
                b.reset();
                b.set_cell(
                    Position::new(25 + i, 23),
                    '字',
                    Style::new().fg(Color::Blue),
                );
                b.set_cell(
                    Position::new(11 + i, 12),
                    'x',
                    Style::new().bg(Color::Green),
                );
                b.set_style(panel, Style::new().bg(Color::Cyan));
                b.set_style(panel, Style::new().add_modifier(Modifier::BOLD));
                b.set_style(area, Style::new().fg(Color::Yellow));
                if i >= 10 {
                    b.paint_region(panel, '•', Style::new().fg(Color::Magenta));
                }
                if i >= 20 {
                    b.paint_region(
                        area,
                        '~',
                        Style::new().bg(Color::Blue).remove_modifier(Modifier::BOLD),
                    );
                }
                if i >= 30 {
                    b.set_style(Rect::new(21 + i, 15, 343, 92), Style::new().fg(Color::Red));
                }
            }
            assert_eq!(frame, plain);
            verify_pair(&previous, &frame);
            if i % 10 > 0 && i < 30 {
                assert!(frame.damage.ranges(&previous.damage, area, 2).is_some());
            }
            std::mem::swap(&mut previous, &mut frame);
        }
    }

    #[test]
    fn flat_patch_skips_only_known_equal_cells_across_clips_and_tile_edges() {
        for area in [
            Rect::new(3, 8, 64, 32),
            Rect::new(9, 3, 129, 67),
            Rect::new(5, 7, 400, 120),
            Rect::new(u16::MAX - 512, u16::MAX - 64, 512, 64),
        ] {
            let mut previous = Buffer::frame(area);
            let mut tracked = Buffer::frame(area);
            let mut plain = Buffer::empty(area);
            let mut seed = 55u64;
            let mut roll = || {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                (seed >> 32) as u16
            };
            for step in 0..48 {
                tracked.reset();
                plain.reset();
                let dx = roll() % (area.width / 5);
                let dy = roll() % (area.height / 5);
                let clip = match step % 4 {
                    0 => area,
                    1 => Rect::new(
                        area.x + dx,
                        area.y + dy,
                        area.width - dx - 3,
                        area.height - dy - 2,
                    ),
                    2 => Rect::new(0, 0, area.right() - dx, area.bottom() - dy),
                    _ => Rect::new(area.x + dx, area.y + dy, area.width, area.height),
                };
                let style = match step % 5 {
                    0 => Style::new().bg(Color::Blue),
                    1 => Style::new().fg(Color::Red),
                    2 => Style::new().add_modifier(Modifier::ITALIC),
                    3 => Style::new().remove_modifier(Modifier::BOLD),
                    _ => Style::new().fg(Color::Cyan).bg(Color::Black),
                };
                // Include the first and last bit of the mask, a complete
                // marked band and scattered points inside and outside.
                for b in [&mut tracked, &mut plain] {
                    let p = area.position();
                    b.set_cell(p, 'a', style);
                    b.set_cell(
                        Position::new(area.right() - 1, area.bottom() - 1),
                        'b',
                        Style::new(),
                    );
                    b.paint_region(
                        Rect::new(area.x, area.y + 2, area.width, 1),
                        '─',
                        Style::new().fg(Color::Yellow),
                    );
                    if step % 3 == 0 {
                        b.fill_region(clip, Cell::new('Ω'));
                    }
                }
                for _ in 0..step % 11 {
                    let p =
                        Position::new(area.x + roll() % area.width, area.y + roll() % area.height);
                    for b in [&mut tracked, &mut plain] {
                        b.set_cell(
                            p,
                            'ß',
                            Style::new().bg(Color::Green).add_modifier(Modifier::BOLD),
                        );
                    }
                }
                for b in [&mut tracked, &mut plain] {
                    if step % 2 == 0 {
                        b.paint_region(clip, '▓', style);
                    } else {
                        b.set_style(clip, style);
                    }
                    if step % 7 == 0 {
                        b.set_style(
                            area,
                            Style::new()
                                .remove_modifier(Modifier::BOLD)
                                .bg(Color::Magenta),
                        );
                    }
                }
                assert_eq!(tracked, plain);
                verify_pair(&previous, &tracked);
                std::mem::swap(&mut previous, &mut tracked);
            }
        }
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
