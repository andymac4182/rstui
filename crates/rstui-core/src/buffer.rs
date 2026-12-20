//! The cell grid that widgets draw into and renderers diff against.
//!
//! [`Buffer`] is an immediate-mode surface: a flat, row-major grid of
//! [`Cell`]s covering some [`Rect`]. Widgets mutate cells directly; a backend
//! later turns the buffer (or just its [`Buffer::diff`] against the previous
//! frame) into terminal escape sequences.
//!
//! For this first slice a cell holds a single [`char`]. Grapheme clusters and
//! double-width (CJK / emoji) handling are deliberately deferred — they change
//! how *many* cells a symbol occupies, which is a renderer concern layered on
//! top of this grid rather than a property of the grid itself.

use crate::geometry::{Position, Rect};
use crate::style::{Color, Modifier, Style};

mod damage;
use damage::Damage;
pub(crate) use damage::LayerSnapshot;
mod rows;
use rows::Origin;
pub use rows::{PreparedRows, RowCache};

/// A single addressable terminal cell: one symbol plus its styling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The glyph drawn in this cell.
    pub symbol: char,
    /// Foreground color.
    pub fg: Color,
    /// Background color.
    pub bg: Color,
    /// Active text attributes.
    pub modifier: Modifier,
}

// The visible bytes have already been checked. Select the common style
// paths once per run, leaving the existing background and modifiers intact.
#[inline]
fn write_ascii(cells: &mut [Cell], text: &[u8], style: Style) {
    debug_assert!(text.is_ascii());
    debug_assert_eq!(text.len(), cells.len());
    if style.bg.is_none() && style.add_modifier.is_empty() && style.sub_modifier.is_empty() {
        if let Some(fg) = style.fg {
            for (cell, &ch) in cells.iter_mut().zip(text) {
                cell.symbol = char::from(ch);
                cell.fg = fg;
            }
        } else {
            for (cell, &ch) in cells.iter_mut().zip(text) {
                cell.symbol = char::from(ch);
            }
        }
    } else {
        for (cell, &ch) in cells.iter_mut().zip(text) {
            cell.symbol = char::from(ch);
            cell.apply_style(style);
        }
    }
}

impl Cell {
    /// Set a common symbol and patch the style of each cell. This preserves
    /// unspecified attributes and works with [`Buffer::row_slice_mut`].
    #[inline]
    pub fn paint_slice(cells: &mut [Self], symbol: char, style: Style) {
        Self::paint_cells(cells.iter_mut(), symbol, style);
    }

    #[inline]
    fn paint_cells<'a>(cells: impl Iterator<Item = &'a mut Self>, symbol: char, style: Style) {
        let plain =
            style.bg.is_none() && style.add_modifier.is_empty() && style.sub_modifier.is_empty();
        if plain {
            if let Some(fg) = style.fg {
                for cell in cells {
                    cell.symbol = symbol;
                    cell.fg = fg;
                }
            } else {
                for cell in cells {
                    cell.symbol = symbol;
                }
            }
        } else {
            for cell in cells {
                cell.symbol = symbol;
                cell.apply_style(style);
            }
        }
    }

    // Fixed-size groups let the compiler unroll the common color
    // writes without assuming a particular layout for Cell or Color.
    #[inline]
    fn patch_colors(cells: &mut [Self], apply: impl Fn(&mut Self)) {
        let mut groups = cells.chunks_exact_mut(4);
        for group in &mut groups {
            for cell in group {
                apply(cell);
            }
        }
        let rest = groups.into_remainder();
        for cell in rest {
            apply(cell);
        }
    }

    #[inline]
    fn style_slice(cells: &mut [Self], style: Style) {
        // Avoid reading unchanged colors and attributes on common
        // full-row patches, including the foreground of a dim backdrop.
        let plain = style.add_modifier.is_empty() && style.sub_modifier.is_empty();
        match (style.fg, style.bg) {
            (Some(fg), Some(bg)) if plain => Self::patch_colors(cells, |cell| {
                cell.fg = fg;
                cell.bg = bg;
            }),
            (Some(fg), None) if plain => Self::patch_colors(cells, |cell| cell.fg = fg),
            (None, Some(bg)) if plain => Self::patch_colors(cells, |cell| cell.bg = bg),
            (None, None) => {
                for cell in cells {
                    cell.modifier = cell
                        .modifier
                        .difference(style.sub_modifier)
                        .union(style.add_modifier);
                }
            }
            _ => {
                for cell in cells {
                    cell.apply_style(style);
                }
            }
        }
    }

    /// A blank cell: a space with reset colors and no attributes.
    pub const EMPTY: Self = Self {
        symbol: ' ',
        fg: Color::Reset,
        bg: Color::Reset,
        modifier: Modifier::EMPTY,
    };

    /// Creates a cell displaying `symbol` with default styling.
    #[must_use]
    pub const fn new(symbol: char) -> Self {
        Self {
            symbol,
            ..Self::EMPTY
        }
    }

    /// Applies a [`Style`] patch to this cell.
    ///
    /// Set colors override; unset colors are left as-is. Modifier add/remove
    /// sets are applied so attributes can be both turned on and cleared.
    #[inline]
    pub fn apply_style(&mut self, style: Style) -> &mut Self {
        if let Some(fg) = style.fg {
            self.fg = fg;
        }
        if let Some(bg) = style.bg {
            self.bg = bg;
        }
        self.modifier = self
            .modifier
            .difference(style.sub_modifier)
            .union(style.add_modifier);
        self
    }

    /// Returns this cell's styling as a fully-specified [`Style`].
    #[must_use]
    pub fn style(&self) -> Style {
        Style {
            fg: Some(self.fg),
            bg: Some(self.bg),
            add_modifier: self.modifier,
            sub_modifier: Modifier::EMPTY,
        }
    }

    /// Resets the cell back to [`Cell::EMPTY`].
    pub fn reset(&mut self) {
        *self = Self::EMPTY;
    }
}

impl Default for Cell {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// A row-major grid of [`Cell`]s covering [`Buffer::area`].
///
/// Coordinates passed to the accessors are absolute screen coordinates, not
/// relative to the buffer's origin; anything outside the area is treated as
/// out of bounds rather than panicking.
#[derive(Debug, Clone)]
pub struct Buffer {
    area: Rect,
    cells: Vec<Cell>,
    // A proof of cell equality for one opaque viewport. Kept private so
    // no presenter can incorrectly promise that a row is still intact.
    origin: Option<Origin>,
    damage: Damage,
}

impl PartialEq for Buffer {
    fn eq(&self, other: &Self) -> bool {
        self.area == other.area && self.cells == other.cells
    }
}

impl Eq for Buffer {}

// On a large surface a block copy avoids storing each enum field
// individually. Keep the seed small enough for short rows.
fn fill_cells(cells: &mut [Cell], value: Cell) {
    let mut filled = cells.len().min(64);
    cells[..filled].fill(value);
    while filled < cells.len() {
        let (head, tail) = cells.split_at_mut(filled);
        let len = filled.min(tail.len());
        tail[..len].copy_from_slice(&head[..len]);
        filled += len;
    }
}

impl Buffer {
    /// Creates a buffer covering `area`, every cell blank.
    #[must_use]
    pub fn empty(area: Rect) -> Self {
        Self::filled(area, Cell::EMPTY)
    }

    /// Creates a buffer covering `area`, every cell a clone of `cell`.
    #[must_use]
    pub fn filled(area: Rect, cell: Cell) -> Self {
        let len = area.area() as usize;
        Self {
            area,
            cells: vec![cell; len],
            origin: None,
            damage: Damage::OFF,
        }
    }

    /// The region this buffer covers.
    #[must_use]
    pub fn area(&self) -> Rect {
        self.area
    }

    /// The backing cells in row-major order.
    #[must_use]
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// The flat index of `position`, or `None` if it lies outside the area.
    #[must_use]
    pub fn index_of(&self, position: Position) -> Option<usize> {
        if !self.area.contains(position) {
            return None;
        }
        let col = (position.x - self.area.x) as usize;
        let row = (position.y - self.area.y) as usize;
        Some(row * self.area.width as usize + col)
    }

    /// A shared reference to the cell at `position`, if it is in bounds.
    #[must_use]
    pub fn get(&self, position: Position) -> Option<&Cell> {
        self.index_of(position).map(|i| &self.cells[i])
    }

    /// A mutable reference to the cell at `position`, if it is in bounds.
    #[must_use]
    pub fn get_mut(&mut self, position: Position) -> Option<&mut Cell> {
        if self.origin.is_some_and(|o| o.area.contains(position)) {
            self.origin = None;
        }
        let i = self.index_of(position)?;
        self.damage
            .point(position.x - self.area.x, position.y - self.area.y);
        Some(&mut self.cells[i])
    }

    /// The in-bounds portion of an absolute row span, clipped to this buffer.
    #[must_use]
    pub fn row_slice(&self, y: u16, x_range: core::ops::Range<u16>) -> &[Cell] {
        &self.cells[self.row_indices(y, x_range)]
    }

    /// A mutable slice over the in-bounds part of row `y` within `x_range`.
    ///
    /// The slice covers the cells whose absolute coordinates are `(x, y)`
    /// for `x` in `x_range`, clipped to this buffer's area; it is empty
    /// (rather than panicking) when the row is off-screen or the requested
    /// span lies wholly outside the area. The cells of one row are
    /// contiguous in the backing store, so this resolves a *single* flat
    /// index for the row and slices it — the bulk-write counterpart to
    /// [`get_mut`](Self::get_mut)'s per-cell `index_of`. [`Rect::rows`]
    /// pairs each row with the span to pass here.
    #[must_use]
    pub fn row_slice_mut(&mut self, y: u16, x_range: core::ops::Range<u16>) -> &mut [Cell] {
        let range = self.row_indices(y, x_range.clone());
        if !range.is_empty() {
            if self.origin.is_some_and(|o| {
                y >= o.area.y
                    && y < o.area.bottom()
                    && x_range.start < o.area.right()
                    && x_range.end > o.area.x
            }) {
                self.origin = None;
            }
            if self.damage.enabled() {
                self.damage.row(self.area, y, x_range.start, x_range.end);
            }
        }
        &mut self.cells[range]
    }

    fn row_indices(&self, y: u16, x_range: core::ops::Range<u16>) -> core::ops::Range<usize> {
        // Clip the requested span to the row's columns, mirroring the
        // half-open bounds `index_of`/`Rect::contains` enforce per cell.
        if y < self.area.top() || y >= self.area.bottom() {
            return 0..0;
        }
        let lo = x_range.start.max(self.area.left());
        let hi = x_range.end.min(self.area.right());
        if lo >= hi {
            return 0..0;
        }
        let row = (y - self.area.y) as usize;
        let base = row * self.area.width as usize;
        let start = base + (lo - self.area.x) as usize;
        let end = base + (hi - self.area.x) as usize;
        start..end
    }

    /// Write borrowed runs into a single row without creating spans. Skip
    /// `offset` source characters, then clip to both `width` and the buffer.
    /// Each run patches the style already in the cell. Short runs leave
    /// the remaining columns unchanged.
    ///
    /// ```
    /// use rstui_core::{Buffer,Color,Position,Rect,Style};
    /// let mut buf=Buffer::empty(Rect::new(2,0,4,1));
    /// buf.set_runs(Position::new(1,0),4,1,[("aΔc",Style::new()),("def",Style::new().fg(Color::Red))]);
    /// assert_eq!(buf.get(Position::new(2,0)).unwrap().symbol,'c');
    /// assert_eq!(buf.get(Position::new(3,0)).unwrap().fg,Color::Red);
    /// assert_eq!(buf.get(Position::new(5,0)).unwrap().symbol,' ');
    /// ```
    #[inline]
    pub fn set_runs<'a>(
        &mut self,
        position: Position,
        width: u16,
        offset: usize,
        runs: impl IntoIterator<Item = (&'a str, Style)>,
    ) {
        let mut x = position.x.max(self.area.left());
        let right = position.x.saturating_add(width).min(self.area.right());
        if x >= right || position.y < self.area.top() || position.y >= self.area.bottom() {
            return;
        }
        let mut skip = offset.saturating_add(usize::from(x - position.x));
        for (mut text, style) in runs {
            if skip > 0 {
                let n = skip.min(text.len());
                if text.as_bytes()[..n].is_ascii() {
                    text = &text[n..];
                    skip -= n;
                } else {
                    let mut rest = text.chars();
                    while skip > 0 && rest.next().is_some() {
                        skip -= 1;
                    }
                    text = rest.as_str();
                }
            }
            // Bound each dirty span by the length of its run. Short labels on a
            // wide surface must not invalidate an entire cached row.
            x = self
                .set_str_until(Position::new(x, position.y), text, style, right)
                .x;
            if x >= right {
                break;
            }
        }
    }

    /// Write a formatted label directly into a clipped row. Like
    /// [`Self::set_str`], each character occupies one cell. The label
    /// uses at most `width` columns and never wraps. Returns the next
    /// column. No intermediate string is stored. Custom formatting
    /// implementations may perform their own allocations.
    ///
    /// ```
    /// use rstui_core::{Buffer, Position, Rect, Style};
    /// let mut buf=Buffer::empty(Rect::new(0,0,16,1));
    /// let p=buf.set_fmt(Position::new(0,0), 8, format_args!("{} / {}", 4, 25), Style::new());
    /// assert_eq!(p,Position::new(6,0));
    /// ```
    pub fn set_fmt(
        &mut self,
        position: Position,
        width: u16,
        text: core::fmt::Arguments<'_>,
        style: Style,
    ) -> Position {
        struct Writer<'a> {
            buf: &'a mut Buffer,
            pos: Position,
            right: u16,
            style: Style,
        }
        impl core::fmt::Write for Writer<'_> {
            fn write_str(&mut self, s: &str) -> core::fmt::Result {
                if self.pos.x < self.right {
                    self.pos = self.buf.set_str_until(self.pos, s, self.style, self.right);
                }
                Ok(())
            }
        }
        let right = self.area.right().min(position.x.saturating_add(width));
        if position.x >= right {
            return position;
        }
        if let Some(s) = text.as_str() {
            return self.set_str_until(position, s, style, right);
        }
        let mut writer = Writer {
            buf: self,
            pos: position,
            right,
            style,
        };
        core::fmt::write(&mut writer, text).expect("formatting a buffer label failed");
        writer.pos
    }

    /// Writes `text` starting at `position`, clipped to the buffer.
    ///
    /// Writing stops at the right edge of the buffer's area (no wrapping in
    /// this slice). Returns the position one cell past the last glyph written,
    /// which is convenient for laying out runs of text.
    pub fn set_str(&mut self, position: Position, text: &str, style: Style) -> Position {
        self.set_str_until(position, text, style, self.area.right())
    }

    /// Write one styled string into at most `width` columns. Return the
    /// logical end of the run even when the drawing surface clips part
    /// of it. This preserves the alignment of later runs in a viewport.
    ///
    /// ```
    /// use rstui_core::{Buffer,Position,Rect,Style};
    /// let mut buf=Buffer::empty(Rect::new(2,0,3,1));
    /// let next=buf.set_str_clipped(Position::new(0,0),6,"ABCDEF!",Style::new());
    /// assert_eq!(next.x,6);
    /// assert_eq!(buf.cells()[0].symbol,'C');
    /// ```
    pub fn set_str_clipped(
        &mut self,
        position: Position,
        width: u16,
        text: &str,
        style: Style,
    ) -> Position {
        self.set_str_until(position, text, style, position.x.saturating_add(width))
    }

    fn set_str_until(
        &mut self,
        position: Position,
        text: &str,
        style: Style,
        right: u16,
    ) -> Position {
        if position.x >= right || text.is_empty() {
            return position;
        }
        let max = usize::from(right - position.x).min(text.len());
        let prefix = &text.as_bytes()[..max];
        let end = position.x + max as u16;
        let skip = usize::from(self.area.left().saturating_sub(position.x));
        let cells = self.row_slice_mut(position.y, position.x..end);
        if prefix.is_ascii() {
            if !cells.is_empty() {
                write_ascii(cells, &prefix[skip..skip + cells.len()], style);
            }
            return Position::new(end, position.y);
        }
        // Account for clipped glyphs too. The returned column always
        // advances, including when the whole row is outside this buffer.
        let mut drawn = 0;
        let mut cells = cells.iter_mut();
        for ch in text.chars().take(max) {
            if drawn >= skip {
                if let Some(cell) = cells.next() {
                    cell.symbol = ch;
                    cell.apply_style(style);
                }
            }
            drawn += 1;
        }
        Position::new(position.x + drawn as u16, position.y)
    }

    /// Writes `symbol` at `position` and patches its [`Style`], skipping an
    /// out-of-bounds `position`.
    ///
    /// The single-cell sibling of [`set_str`](Self::set_str): the one
    /// bounds-safe path a [`Widget`](crate::Widget) stamps an individual glyph
    /// through. Writing past the edge is silently ignored, so a widget clips
    /// simply by drawing out of bounds. This is the public cell-stamping
    /// contract third-party widget crates build on, exactly as the first-party
    /// `rstui-widgets` crate does.
    #[inline]
    pub fn set_cell(&mut self, position: Position, symbol: char, style: Style) {
        if let Some(cell) = self.get_mut(position) {
            cell.symbol = symbol;
            cell.apply_style(style);
        }
    }

    /// Stamp the same glyph and style patch throughout a rectangle.
    /// Like [`Self::set_cell`], this preserves every unspecified attribute.
    /// Clip and invalidate once for all rows.
    pub fn paint_region(&mut self, area: Rect, symbol: char, style: Style) {
        let clip = area.intersection(self.area);
        if clip.is_empty() {
            return;
        }
        if clip == self.area {
            if let Some(mut cell) = self.damage.uniform() {
                cell.symbol = symbol;
                cell.apply_style(style);
                self.fill_region(clip, cell);
                return;
            }
        }
        self.invalidate_origin(clip);
        let preserved = self.damage.patch(self.area, clip, Some(symbol), style);
        if self.patch_flat(clip, Some(symbol), style, preserved) {
            return;
        }
        let stride = usize::from(self.area.width);
        let start = usize::from(clip.y - self.area.y) * stride;
        let x = usize::from(clip.x - self.area.x);
        if clip.width == 1 {
            // A rule or a filled plot column can cross hundreds of rows.
            // Resolve the shared style once and walk the same offset in
            // each row without repeating the horizontal clip.
            let stop = start + usize::from(clip.height) * stride;
            let cells = self.cells[start + x..stop].iter_mut().step_by(stride);
            Cell::paint_cells(cells, symbol, style);
            return;
        }
        let end = x + usize::from(clip.width);
        for row in self.cells[start..]
            .chunks_exact_mut(stride)
            .take(usize::from(clip.height))
        {
            Cell::paint_slice(&mut row[x..end], symbol, style);
        }
    }

    /// Applies `style` to every cell in `area` that overlaps this buffer.
    pub fn set_style(&mut self, area: Rect, style: Style) {
        if style == Style::new() {
            return;
        }
        // The overlap is already clipped to the buffer, so every row span is
        // fully in bounds: one flat index per row, then a slice walk —
        // instead of the per-cell `index_of` the `positions()` loop paid.
        let clipped = area.intersection(self.area);
        if clipped.is_empty() {
            return;
        }
        if clipped == self.area {
            if let Some(mut cell) = self.damage.uniform() {
                cell.apply_style(style);
                self.fill_region(clipped, cell);
                return;
            }
        }
        self.invalidate_origin(clipped);
        let preserved = self.damage.patch(self.area, clipped, None, style);
        if self.patch_flat(clipped, None, style, preserved) {
            return;
        }
        let stride = usize::from(self.area.width);
        let start = usize::from(clipped.y - self.area.y) * stride;
        let x = usize::from(clipped.x - self.area.x);
        let rows = self.cells[start..]
            .chunks_exact_mut(stride)
            .take(usize::from(clipped.height));
        for row in rows {
            let cells = &mut row[x..x + usize::from(clipped.width)];
            Cell::style_slice(cells, style);
        }
    }

    /// Patch `area` outside `covered`, preserving the underlying glyphs.
    /// An opaque overlay can skip styling the cells it will replace.
    pub fn set_style_around(&mut self, area: Rect, covered: Rect, style: Style) {
        if style == Style::new() {
            return;
        }
        let area = self.area.intersection(area);
        if area.is_empty() {
            return;
        }
        let inner = area.intersection(covered);
        if inner.is_empty() {
            self.set_style(area, style);
            return;
        }
        if inner == area {
            return;
        }
        let backdrop = if area == self.area {
            self.damage.backdrop(area, inner, style)
        } else {
            None
        };
        let uniform = self.damage.uniform().map(|mut cell| {
            cell.apply_style(style);
            cell
        });
        for band in [
            Rect::new(area.x, area.y, area.width, inner.y - area.y),
            Rect::new(
                area.x,
                inner.bottom(),
                area.width,
                area.bottom() - inner.bottom(),
            ),
            Rect::new(area.x, inner.y, inner.x - area.x, inner.height),
            Rect::new(
                inner.right(),
                inner.y,
                area.right() - inner.right(),
                inner.height,
            ),
        ] {
            if band.is_empty() {
                continue;
            }
            if let Some(cell) = uniform {
                self.fill_region(band, cell);
            } else {
                self.set_style(band, style);
            }
        }
        if let Some(coverage) = backdrop {
            self.damage = coverage;
        }
    }

    /// Resets every cell overlapping `area` back to [`Cell::EMPTY`].
    ///
    /// The region-scoped sibling of [`reset`](Self::reset) (which clears the
    /// whole buffer). This is the **opaque-overlay** primitive. A
    /// [`Style`] is a *patch*: [`set_style`](Self::set_style)
    /// can set a colour but cannot return one to the terminal default, so a
    /// style alone cannot make a floating region truly opaque over arbitrary
    /// background content. A widget that floats over unrelated content (a
    /// modal, popup, dropdown, autocomplete) calls this to take exclusive
    /// ownership of its area before drawing, so nothing underneath bleeds
    /// through the gaps. Cells outside the buffer are ignored, so it is total
    /// for any `area`.
    pub fn clear_region(&mut self, area: Rect) {
        self.fill_region(area, Cell::EMPTY);
    }

    /// Replace every cell in the clipped rectangle, including the glyph
    /// and all its attributes. For a partial style patch use [`Self::set_style`].
    pub fn fill_region(&mut self, area: Rect, cell: Cell) {
        let clip = area.intersection(self.area);
        if clip.is_empty() {
            return;
        }
        if self.origin.is_none() && self.damage.matches_fill(clip, cell) {
            return;
        }
        if clip == self.area {
            self.origin = None;
            self.damage.filled(self.area, cell);
            fill_cells(&mut self.cells, cell);
            return;
        }
        if self.repair_panel(clip, cell) {
            return;
        }
        self.damage.fill(self.area, clip, cell);
        self.invalidate_origin(clip);
        let width = usize::from(clip.width);
        let stride = usize::from(self.area.width);
        let start = usize::from(clip.y - self.area.y) * stride;
        let count = usize::from(clip.height) * stride;
        let rows = &mut self.cells[start..start + count];
        if width == stride {
            fill_cells(rows, cell);
        } else {
            let x = usize::from(clip.x - self.area.x);
            let (head, rest) = rows.split_at_mut(stride);
            let seed = &mut head[x..x + width];
            seed.fill(cell);
            for row in rest.chunks_exact_mut(stride) {
                row[x..x + width].copy_from_slice(seed);
            }
        }
    }

    // Recover a large nested fill by touching only dirty tiles. The
    // caller must pass a nonempty rectangle fully inside the buffer.
    fn repair_panel(&mut self, clip: Rect, cell: Cell) -> bool {
        if let Some(spans) = self.damage.panel_spans(self.area, clip, cell) {
            let stride = usize::from(self.area.width);
            let left = usize::from(clip.left() - self.area.left());
            for run in spans {
                // Every span fits in one row and intersects the clip.
                let x = run.start / stride * stride + left;
                let first = x.max(run.start);
                let last = (x + usize::from(clip.width)).min(run.end);
                self.cells[first..last].fill(cell);
            }
            self.damage.fill(self.area, clip, cell);
            self.invalidate_origin(clip);
            return true;
        }
        false
    }

    /// Resets every cell to [`Cell::EMPTY`] without changing the area.
    pub fn reset(&mut self) {
        self.origin = None;
        if let Some(spans) = self.damage.clear_spans(self.area) {
            for span in spans {
                fill_cells(&mut self.cells[span], Cell::EMPTY);
            }
        } else {
            fill_cells(&mut self.cells, Cell::EMPTY);
        }
        if self.damage.tracked() {
            self.damage = Damage::blank(self.area);
        }
    }

    /// Reuse this buffer for a new rectangle, discarding all content.
    /// Use this when there is no overlap to preserve. The buffer keeps
    /// its capacity for later draws.
    pub fn reset_area(&mut self, area: Rect) {
        self.area = area;
        self.origin = None;
        if self.damage.tracked() {
            self.damage = Damage::blank(self.area);
        }
        let n = area.area() as usize;
        self.cells.truncate(n);
        fill_cells(&mut self.cells, Cell::EMPTY);
        self.cells.resize(n, Cell::EMPTY);
    }

    /// Resizes the buffer to cover `area`, preserving overlapping cells.
    ///
    /// Cells that fall outside the new area are dropped; newly exposed cells
    /// are blank. Changing stride or origin reuses the backing storage
    /// whenever the new area fits the existing capacity.
    pub fn resize(&mut self, area: Rect) {
        if area == self.area {
            return;
        }
        let old = self.area;
        let overlap = area.intersection(old);
        self.damage = Damage::OFF;
        if overlap.is_empty() {
            self.reset_area(area);
            return;
        }
        let len = area.area() as usize;
        if len > self.cells.len() {
            self.cells.resize(len, Cell::EMPTY);
        }

        let offset = |a: Rect| {
            usize::from(overlap.y - a.y) * usize::from(a.width) + usize::from(overlap.x - a.x)
        };
        let (src, dest) = (offset(old), offset(area));
        let width = usize::from(overlap.width);
        let rows = usize::from(overlap.height);
        // A stride change can move some rows left and others right.
        // Left movers cannot overwrite a later source. Right movers
        // cannot overwrite an earlier one. Since destinations preserve
        // row order, the two groups cannot clobber each other's sources.
        if old.width != area.width || src != dest {
            for i in 0..rows {
                let a = src + i * usize::from(old.width);
                let b = dest + i * usize::from(area.width);
                if b < a {
                    self.cells.copy_within(a..a + width, b);
                }
            }
            for i in (0..rows).rev() {
                let a = src + i * usize::from(old.width);
                let b = dest + i * usize::from(area.width);
                if b > a {
                    self.cells.copy_within(a..a + width, b);
                }
            }
        }
        self.cells.truncate(len);
        self.area = area;
        self.clear_margins(overlap);
    }

    /// The cells that differ from `previous`, as absolute positions.
    ///
    /// This is the unit of work a backend flushes each frame, and the single
    /// hottest per-frame operation. A full scan examines every cell. Terminal
    /// frames with a common base fill can skip untouched tiles. Both buffers
    /// store their cells in the same
    /// row-major order over [`Buffer::area`], so the two flat `cells` slices
    /// are walked in lockstep and the changed cell's [`Position`] is recovered
    /// from its linear index. This avoids the per-cell `Rect::contains` bounds
    /// re-check + multiply that `Position`-at-a-time iteration would pay twice
    /// per cell (once for each buffer) on a scan whose indices are in bounds by
    /// construction. When the two buffers cover different areas every cell is
    /// reported, since a resize invalidates the whole surface.
    #[must_use]
    pub fn diff<'a>(&'a self, previous: &Buffer) -> Vec<(Position, &'a Cell)> {
        self.diff_iter(previous).collect()
    }

    /// Candidate ranges for a row-oriented backend comparing this buffer
    /// with the last frame. Index both [`Self::cells`] slices with each range
    /// and compare the cells. A range may include unchanged cells, but never
    /// crosses a row boundary. Ranges are disjoint and in display order.
    ///
    /// Returns `None` when exact cell iteration is preferred, for
    /// example for sparse overlays, resizes or unrepresentable edges.
    /// The backend should then use [`Self::diff_iter`].
    pub fn comparison_ranges(
        &self,
        previous: &Self,
    ) -> Option<impl Iterator<Item = std::ops::Range<usize>>> {
        let area = self.area;
        if area != previous.area || self.damage.sparse_layer(area.height) {
            return None;
        }
        area.x.checked_add(area.width)?;
        area.y.checked_add(area.height)?;
        let mut spans = self.damage.ranges(&previous.damage, area, 1);
        let width = usize::from(area.width);
        let end = self.cells.len();
        let mut offset = 0;
        Some(std::iter::from_fn(move || {
            if let Some(tiles) = &mut spans {
                return tiles.next();
            }
            if offset == end {
                return None;
            }
            let start = offset;
            offset += width;
            Some(start..offset)
        }))
    }

    /// Streams the same changes as [`Self::diff`] without allocating.
    /// A different area invalidates the whole surface.
    pub fn diff_iter<'a>(
        &'a self,
        previous: &Buffer,
    ) -> impl Iterator<Item = (Position, &'a Cell)> {
        let position = self.position_mapper();
        let same = self.area == previous.area;
        // An exact ANSI diff compares glyphs, colors and modifiers.
        // Avoid scanning clean tiles even when more than half the screen
        // is marked. Copying into a memory backend has a different cutoff.
        let mut spans = if same {
            self.damage.ranges(&previous.damage, self.area, 1)
        } else {
            None
        };
        let mut run = if spans.is_some() {
            0..0
        } else {
            0..self.cells.len()
        };
        std::iter::from_fn(move || {
            loop {
                if !same {
                    let i = run.next()?;
                    return Some((position(i), &self.cells[i]));
                }
                // Skip equal cells in one contiguous scan. On the next call
                // resume directly after the last change, even within a tile.
                let new = &self.cells[run.clone()];
                let old = &previous.cells[run.clone()];
                if let Some(n) = new.iter().zip(old).position(|(a, b)| a != b) {
                    let i = run.start + n;
                    run.start = i + 1;
                    return Some((position(i), &new[n]));
                }
                let Some(next) = spans.as_mut().and_then(Iterator::next) else {
                    run = 0..0;
                    return None;
                };
                run = next;
            }
        })
    }

    /// Copies a rectangle of cells from another buffer, preserving styles.
    /// The source rectangle's top left maps to `dest`. Both buffers clip
    /// the copy without shifting the visible cells.
    pub fn blit(&mut self, other: &Self, source: Rect, dest: Position) {
        let src = source.intersection(other.area);
        if src.is_empty() {
            return;
        }
        let target = Rect::new(
            dest.x.saturating_add(src.x - source.x),
            dest.y.saturating_add(src.y - source.y),
            src.width,
            src.height,
        );
        let visible = target.intersection(self.area);
        if visible.is_empty() {
            return;
        }
        self.invalidate(visible);
        let stride = usize::from(self.area.width);
        let start =
            usize::from(visible.y - self.area.y) * stride + usize::from(visible.x - self.area.x);
        let src_stride = usize::from(other.area.width);
        let x = src.x - other.area.x + (visible.x - target.x);
        let y = src.y - other.area.y + (visible.y - target.y);
        let from = usize::from(y) * src_stride + usize::from(x);
        let width = usize::from(visible.width);
        for row in 0..usize::from(visible.height) {
            let dst = start + row * stride;
            let src = from + row * src_stride;
            self.cells[dst..dst + width].copy_from_slice(&other.cells[src..src + width]);
        }
    }

    /// Present to an identically positioned memory surface displaying the
    /// previous frame. The display supports span copies, so transfer affected
    /// runs directly. Streamed backends still receive exact cell changes.
    pub(crate) fn apply_diff(&mut self, previous: &Self, current: &Self, unchanged: Rect) {
        debug_assert_eq!(previous.area, current.area);
        debug_assert_eq!(self.area, current.area);
        self.origin = None;
        // A destination may be an arbitrary surface. Drawing through this
        // internal bulk path has no per-cell writes to track.
        self.damage = Damage::OFF;
        let area = self.area;
        // Sparse copies can cost less than a rectangular scroll. Account
        // for both frames so old marks in newly empty columns are erased.
        if unchanged.is_empty() {
            if let Some(spans) = current.damage.ranges(&previous.damage, area, 2) {
                for span in spans {
                    self.cells[span.clone()].copy_from_slice(&current.cells[span]);
                }
                return;
            }
        }
        let mut regions = [unchanged, Rect::ZERO];
        if let Some((source, target)) = current.reused_rows(previous) {
            // A memory display can issue a rectangular scroll while a
            // neighbouring pane stays in place. Exclude both from the diff.
            if source != target {
                self.blit(previous, source, target.position());
            }
            regions[1] = target;
        }
        let mut transfer = |range: std::ops::Range<usize>| {
            self.cells[range.clone()].copy_from_slice(&current.cells[range]);
        };
        if regions.iter().all(|r| r.is_empty()) {
            transfer(0..current.cells.len());
            return;
        }
        if regions[1].x < regions[0].x {
            regions.swap(0, 1);
        }
        let mut offset = 0;
        for y in area.top()..area.bottom() {
            let mut x = area.left();
            let index = |col| offset + usize::from(col - area.left());
            for region in regions {
                if y >= region.top() && y < region.bottom() {
                    if x < region.left() {
                        transfer(index(x)..index(region.left()));
                    }
                    x = x.max(region.right());
                }
            }
            if x < area.right() {
                transfer(index(x)..index(area.right()));
            }
            offset += usize::from(area.width);
        }
    }

    pub(crate) fn copy_region(&mut self, other: &Self, area: Rect) {
        self.blit(other, area, Position::new(area.x, area.y));
    }

    pub(crate) fn changes_outside<'a>(
        &'a self,
        previous: &Buffer,
        reused: Rect,
    ) -> impl Iterator<Item = (Position, &'a Cell)> {
        let area = self.area;
        let width = usize::from(area.width);
        self.cells
            .chunks_exact(width)
            .zip(previous.cells.chunks_exact(width))
            .enumerate()
            .flat_map(move |(i, (row, old))| {
                let y = area.y + i as u16;
                let (left, right) = if y >= reused.top() && y < reused.bottom() {
                    (
                        usize::from(reused.x - area.x),
                        usize::from(reused.right() - area.x),
                    )
                } else {
                    (width, width)
                };
                (0..left)
                    .chain(right..width)
                    .filter(move |&x| row[x] != old[x])
                    .map(move |x| (Position::new(area.x + x as u16, y), &row[x]))
            })
    }

    fn position_mapper(&self) -> impl Fn(usize) -> Position {
        // Zero width implies no cells, so the mapper is never called.
        let w = self.area.width as usize;
        let (ox, oy) = (self.area.x, self.area.y);
        move |i| Position::new(ox + (i % w) as u16, oy + (i / w) as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_runs_match_scalar_writes_across_clipped_unicode_and_styles() {
        let runs = [
            ("ab", Style::new()),
            ("", Style::new().fg(Color::Red)),
            ("Δé1", Style::new().fg(Color::Cyan)),
            (
                "styled text",
                Style::new()
                    .bg(Color::Green)
                    .remove_modifier(Modifier::ITALIC),
            ),
            ("🦀🚲 xyz", Style::new().add_modifier(Modifier::BOLD)),
        ];
        let area = Rect::new(3, 6, 18, 2);
        let mut base = Cell::new('.');
        base.apply_style(
            Style::new()
                .fg(Color::Red)
                .bg(Color::Blue)
                .add_modifier(Modifier::ITALIC),
        );
        for x in [0, 2, 3, 6, 16, 20, 21, 27, 65535] {
            for y in [5, 6, 7, 9] {
                for width in [0, 1, 3, 8, 17, 19, 256, u16::MAX] {
                    for offset in [0, 1, 3, 4, 7, 11, 16, 20, 40, usize::MAX] {
                        let mut actual = Buffer::filled(area, base);
                        let mut expected = actual.clone();
                        actual.set_runs(Position::new(x, y), width, offset, runs);
                        for (i, (c, style)) in runs
                            .iter()
                            .flat_map(|(s, t)| s.chars().map(move |c| (c, *t)))
                            .skip(offset)
                            .take(usize::from(width))
                            .enumerate()
                        {
                            expected.set_cell(
                                Position::new(x.saturating_add(i as u16), y),
                                c,
                                style,
                            );
                        }
                        assert_eq!(
                            actual, expected,
                            "x {x} y {y} width {width} offset {offset}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn writing_clipped_strings_preserves_style_and_advances_offscreen() {
        let origin = Rect::new(3, 6, 18, 2);
        for text in [
            "",
            "a",
            "ASCII only",
            "🦀x尾",
            "abcdefghijklmnopqrstuvwxyz012345ό",
            "A 𐄀 xy🙂z",
        ] {
            for x in [0u16, 1, 2, 3, 6, 20, 21, 22, u16::MAX] {
                for y in [5, 6, 7, 9] {
                    for style in [
                        Style::new(),
                        Style::new().fg(Color::Green),
                        Style::new().bg(Color::Blue).add_modifier(Modifier::BOLD),
                    ] {
                        let mut actual = Buffer::empty(origin);
                        let mut expected = actual.clone();
                        let end = actual.set_str(Position::new(x, y), text, style);
                        let mut next = x;
                        for ch in text.chars() {
                            if next >= origin.right() {
                                break;
                            }
                            expected.set_cell(Position::new(next, y), ch, style);
                            next += 1;
                        }
                        assert_eq!(actual, expected);
                        assert_eq!(end, Position::new(next, y));
                    }
                }
            }
        }
    }

    #[test]
    fn empty_buffer_has_blank_cells() {
        let buf = Buffer::empty(Rect::new(0, 0, 3, 2));
        assert_eq!(buf.cells().len(), 6);
        assert!(buf.cells().iter().all(|c| *c == Cell::EMPTY));
    }

    #[test]
    fn index_of_respects_buffer_origin_and_bounds() {
        let buf = Buffer::empty(Rect::new(10, 5, 4, 3));
        assert_eq!(buf.index_of(Position::new(10, 5)), Some(0));
        assert_eq!(buf.index_of(Position::new(13, 7)), Some(11));
        assert_eq!(buf.index_of(Position::new(9, 5)), None);
        assert_eq!(buf.index_of(Position::new(14, 5)), None);
    }

    #[test]
    fn set_str_clips_at_right_edge() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        let end = buf.set_str(Position::new(2, 0), "hello", Style::new());
        assert_eq!(end, Position::new(4, 0));
        assert_eq!(buf.get(Position::new(2, 0)).unwrap().symbol, 'h');
        assert_eq!(buf.get(Position::new(3, 0)).unwrap().symbol, 'e');
        // 'l', 'l', 'o' fell off the edge.
        assert_eq!(buf.get(Position::new(4, 0)), None);
    }

    #[test]
    fn set_str_applies_style() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 1));
        let style = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
        buf.set_str(Position::new(0, 0), "hi", style);
        let cell = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(cell.fg, Color::Red);
        assert!(cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn format_rows_match_the_clipped_text_even_across_multibyte_fragments() {
        for x in 0..13 {
            for width in 0..18 {
                let area = Rect::new(5, 4, 10, 3);
                let mut actual = Buffer::empty(area);
                let mut reference = actual.clone();
                let pos = Position::new(x, 5);
                let style = Style::new().add_modifier(Modifier::BOLD);
                let (a, b) = ("ééé", 42);
                let text = format!("[{a}]  λ{b} + more")
                    .chars()
                    .take(width as usize)
                    .collect::<String>();
                let end = actual.set_fmt(pos, width, format_args!("[{a}]  λ{b} + more"), style);
                assert_eq!(end, reference.set_str(pos, &text, style));
                assert_eq!(actual, reference);
            }
        }
    }

    #[test]
    fn style_around_matches_cell_patches_for_any_clipped_overlap() {
        let area = Rect::new(5, 4, 17, 9);
        let source = Cell {
            symbol: 'β',
            fg: Color::Blue,
            bg: Color::Yellow,
            modifier: Modifier::BOLD,
        };
        let mixed = Style::new()
            .fg(Color::Red)
            .bg(Color::Reset)
            .remove_modifier(Modifier::BOLD)
            .add_modifier(Modifier::DIM);
        for varied in [false, true] {
            let mut seed = Buffer::filled(area, source);
            if varied {
                for p in area.positions().step_by(3) {
                    seed.set_cell(p, 'x', Style::new().fg(Color::Green));
                }
            }
            for style in [
                Style::new(),
                Style::new().fg(Color::Cyan),
                Style::new().bg(Color::Reset),
                Style::new().fg(Color::Reset).bg(Color::Black),
                Style::new()
                    .remove_modifier(Modifier::BOLD)
                    .add_modifier(Modifier::DIM),
                mixed,
            ] {
                for outer in [
                    Rect::new(6, 5, 9, 4),
                    Rect::new(0, 0, 40, 30),
                    Rect::ZERO,
                    area,
                ] {
                    for x in [0, 4, 5, 8, 14, 25] {
                        for cover in [
                            Rect::new(x, 0, 10, 10),
                            Rect::new(x, 6, 5, 4),
                            Rect::new(x, 0, 33, 21),
                            Rect::ZERO,
                        ] {
                            let mut actual = seed.clone();
                            let mut reference = seed.clone();
                            actual.set_style_around(outer, cover, style);
                            for pos in area.positions() {
                                if outer.contains(pos) && !cover.contains(pos) {
                                    reference.get_mut(pos).unwrap().apply_style(style);
                                }
                            }
                            assert_eq!(actual, reference);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn color_patches_preserve_neighbors_glyphs_and_attributes_for_every_remainder() {
        let initial: [Cell; 407] = std::array::from_fn(|i| Cell {
            symbol: if i % 2 == 0 { 'ß' } else { 'λ' },
            fg: Color::Indexed(i as u8),
            bg: Color::Rgb(3, (i * 7) as u8, 173),
            modifier: if i % 3 == 0 {
                Modifier::BOLD
            } else {
                Modifier::ITALIC
            },
        });
        for style in [
            Style::new().fg(Color::Reset),
            Style::new().bg(Color::Cyan),
            Style::new().fg(Color::Indexed(7)).bg(Color::Rgb(1, 5, 3)),
            Style::new()
                .bg(Color::Red)
                .remove_modifier(Modifier::ITALIC),
        ] {
            for start in 0..4 {
                for len in (0..20).chain([31, 32, 33, 126, 127, 128, 399, 400]) {
                    let mut expected = initial;
                    for cell in &mut expected[start..start + len] {
                        cell.apply_style(style);
                    }
                    let mut actual = initial;
                    Cell::style_slice(&mut actual[start..start + len], style);
                    assert_eq!(
                        actual, expected,
                        "start={start}, len={len}, style={style:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn paint_and_style_slices_match_individual_style_patches() {
        let mut colored = Cell::new('y');
        colored.fg = Color::Blue;
        colored.bg = Color::Red;
        colored.modifier = Modifier::BOLD;
        for patch in [
            Style::new(),
            Style::new().fg(Color::Yellow),
            Style::new().bg(Color::Green),
            Style::new().fg(Color::Reset).bg(Color::Yellow),
            Style::new()
                .fg(Color::Green)
                .remove_modifier(Modifier::BOLD),
            Style::new().bg(Color::Blue).add_modifier(Modifier::ITALIC),
            Style::new()
                .add_modifier(Modifier::ITALIC)
                .remove_modifier(Modifier::BOLD),
        ] {
            let mut cells = [colored, Cell::EMPTY, Cell::new('z'), colored];
            let mut expected = cells;
            let mut styled = cells;
            for cell in &mut expected[1..] {
                cell.apply_style(patch);
            }
            Cell::style_slice(&mut styled[1..], patch);
            assert_eq!(styled, expected);
            for cell in &mut expected[1..] {
                cell.symbol = '@';
            }
            Cell::paint_slice(&mut cells[1..], '@', patch);
            assert_eq!(cells, expected);
        }
    }

    #[test]
    fn set_cell_writes_one_glyph_and_skips_out_of_bounds() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        let style = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
        buf.set_cell(Position::new(1, 0), 'Z', style);
        let cell = buf.get(Position::new(1, 0)).unwrap();
        assert_eq!(cell.symbol, 'Z');
        assert_eq!(cell.fg, Color::Red);
        assert!(cell.modifier.contains(Modifier::BOLD));

        // Out of bounds: silently ignored, the buffer is untouched.
        buf.set_cell(Position::new(9, 9), 'X', Style::new());
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, ' ');
    }

    #[test]
    fn paint_region_matches_repeated_cell_patches_on_clipped_styled_rows() {
        let rect = Rect::new(7, 4, 12, 15);
        for style in [
            Style::new(),
            Style::new().fg(Color::Blue),
            Style::new()
                .bg(Color::Cyan)
                .remove_modifier(Modifier::BOLD)
                .add_modifier(Modifier::DIM),
        ] {
            let mut buf = Buffer::empty(rect);
            buf.set_style(
                rect,
                Style::new()
                    .fg(Color::Red)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            );
            buf.set_cell(Position::new(8, 9), '?', Style::new().bg(Color::Magenta));
            let mut expected = buf.clone();
            for patch in [
                Rect::new(8, 0, 1, 99),
                Rect::new(18, 8, 10, 107),
                Rect::new(6, 2, 2, 16),
                Rect::new(18, 18, 1, 1),
                Rect::new(1, 8, 17, 107),
                Rect::new(70, 4, 10, 1),
                Rect::new(7, 2, 40, 4),
                Rect::ZERO,
            ] {
                buf.paint_region(patch, '░', style);
                for pos in patch.positions() {
                    expected.set_cell(pos, '░', style);
                }
                assert_eq!(expected, buf);
            }
        }
    }

    #[test]
    fn set_style_only_touches_the_overlap() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 4));
        buf.set_style(Rect::new(1, 1, 100, 100), Style::new().bg(Color::Blue));
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().bg, Color::Reset);
        assert_eq!(buf.get(Position::new(1, 1)).unwrap().bg, Color::Blue);
        assert_eq!(buf.get(Position::new(3, 3)).unwrap().bg, Color::Blue);
    }

    #[test]
    fn clear_region_resets_only_the_overlap_back_to_empty() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 4));
        let styled = Style::new().fg(Color::Red).bg(Color::Blue);
        // Paint the whole buffer with content and colour.
        for p in buf.area().positions() {
            buf.set_cell(p, 'x', styled);
        }

        // Clear an inner 2x2 box (also given an out-of-bounds extent to prove
        // it is total — only the overlap is touched).
        buf.clear_region(Rect::new(1, 1, 100, 100));

        // The box is back to EMPTY: blank glyph, reset colours.
        for y in 1..4 {
            for x in 1..4 {
                assert_eq!(*buf.get(Position::new(x, y)).unwrap(), Cell::EMPTY);
            }
        }
        // Cells outside the cleared box are untouched.
        let kept = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(kept.symbol, 'x');
        assert_eq!(kept.fg, Color::Red);
        assert_eq!(kept.bg, Color::Blue);

        // A region entirely outside the buffer is a total no-op.
        buf.clear_region(Rect::new(50, 50, 4, 4));
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 'x');
    }

    #[test]
    fn resizing_in_place_preserves_exact_cells_even_when_row_moves_cross() {
        let areas = (0..3)
            .flat_map(|y| {
                (0..3).flat_map(move |x| {
                    (0..=5).flat_map(move |w| (0..=5).map(move |h| Rect::new(x, y, w, h)))
                })
            })
            .collect::<Vec<_>>();
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 5));
        let storage = buf.cells.as_ptr();
        for &from in &areas {
            let mut old = Buffer::empty(from);
            for pos in from.positions() {
                old.set_cell(
                    pos,
                    char::from(b'a' + pos.x as u8),
                    Style::new()
                        .bg(Color::Indexed(pos.y as u8))
                        .add_modifier(Modifier::BOLD),
                );
            }
            for &to in &areas {
                buf.reset_area(from);
                buf.cells.copy_from_slice(old.cells());
                buf.resize(to);
                assert_eq!(buf.cells.as_ptr(), storage, "{from:?} to {to:?}");
                assert_eq!(buf.area(), to);
                for pos in to.positions() {
                    assert_eq!(
                        buf.get(pos).copied(),
                        Some(old.get(pos).copied().unwrap_or(Cell::EMPTY)),
                        "{from:?} to {to:?} at {pos:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn resize_preserves_overlapping_cells() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 3));
        buf.set_str(Position::new(0, 0), "X", Style::new());
        buf.resize(Rect::new(0, 0, 5, 5));
        assert_eq!(buf.area(), Rect::new(0, 0, 5, 5));
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 'X');
        assert_eq!(buf.get(Position::new(4, 4)).unwrap().symbol, ' ');
    }

    #[test]
    fn blit_clips_both_origins_without_moving_content() {
        let mut src = Buffer::empty(Rect::new(5, 5, 5, 3));
        src.set_str(Position::new(5, 6), "ABCDE", Style::new().bg(Color::Red));
        let mut dst = Buffer::filled(Rect::new(3, 3, 5, 2), Cell::new('.'));
        dst.blit(&src, Rect::new(4, 4, 10, 3), Position::new(1, 1));
        assert_eq!(
            dst.cells().iter().map(|c| c.symbol).collect::<String>(),
            "BCDE......"
        );
        assert_eq!(dst.cells()[0].bg, Color::Red);
        let before = dst.clone();
        dst.blit(&src, src.area(), Position::new(u16::MAX, 0));
        assert_eq!(dst, before);
    }

    #[test]
    fn diff_reports_only_changed_cells() {
        let previous = Buffer::empty(Rect::new(0, 0, 3, 1));
        let mut current = previous.clone();
        current.set_str(Position::new(1, 0), "A", Style::new());

        let changes = current.diff(&previous);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0, Position::new(1, 0));
        assert_eq!(changes[0].1.symbol, 'A');
    }

    #[test]
    fn streamed_changes_keep_absolute_row_order_and_include_erased_cells() {
        let mut prev = Buffer::empty(Rect::new(5, 8, 3, 2));
        prev.set_cell(Position::new(6, 8), 'x', Style::new());
        let mut now = Buffer::empty(prev.area());
        now.set_cell(Position::new(5, 9), ' ', Style::new().bg(Color::Blue));
        let changes = now.diff_iter(&prev).collect::<Vec<_>>();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0], (Position::new(6, 8), &Cell::EMPTY));
        assert_eq!(changes[1].0, Position::new(5, 9));
        assert_eq!(changes[1].1.bg, Color::Blue);
        assert_eq!(now.diff(&prev), changes);
    }

    #[test]
    fn diff_redraws_everything_after_a_resize() {
        let previous = Buffer::empty(Rect::new(0, 0, 2, 2));
        let current = Buffer::empty(Rect::new(0, 0, 3, 3));
        assert_eq!(current.diff(&previous).len(), 9);
    }

    // --- Row-slice primitive + the bulk paths it backs (CR-08/03/06/04).
    // These pin the exact totality/clipping semantics the rewrite must keep
    // identical to the old per-cell `index_of` loops.

    #[test]
    fn row_slice_mut_clips_to_the_row_and_is_total_off_screen() {
        let mut buf = Buffer::empty(Rect::new(10, 5, 4, 3)); // cols 10..14
        // A span wider than the row clips to the row's columns.
        assert_eq!(buf.row_slice_mut(5, 0..100).len(), 4);
        // Partial overlap clips on both sides.
        assert_eq!(buf.row_slice_mut(6, 12..50).len(), 2);
        assert_eq!(buf.row_slice_mut(6, 0..12).len(), 2);
        // Off-screen row / disjoint span / empty span: empty, no panic.
        assert!(buf.row_slice_mut(4, 10..14).is_empty());
        assert!(buf.row_slice_mut(8, 10..14).is_empty());
        assert!(buf.row_slice_mut(5, 0..10).is_empty());
        assert!(buf.row_slice_mut(5, 14..20).is_empty());
        assert!(buf.row_slice_mut(5, 11..11).is_empty());
        // The slice aliases exactly the cells `get_mut` would reach.
        buf.row_slice_mut(7, 11..13)
            .iter_mut()
            .for_each(|c| c.symbol = 'q');
        assert_eq!(buf.get(Position::new(10, 7)).unwrap().symbol, ' ');
        assert_eq!(buf.get(Position::new(11, 7)).unwrap().symbol, 'q');
        assert_eq!(buf.get(Position::new(12, 7)).unwrap().symbol, 'q');
        assert_eq!(buf.get(Position::new(13, 7)).unwrap().symbol, ' ');
    }

    #[test]
    fn set_str_off_screen_row_writes_nothing_but_still_advances_x() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 2));
        // Row 9 is off-screen: no cell is touched, but the returned x is the
        // same saturating advance (capped at right) as the in-bounds path.
        let end = buf.set_str(Position::new(2, 9), "hello", Style::new());
        assert_eq!(end, Position::new(7, 9));
        assert!(buf.cells().iter().all(|c| *c == Cell::EMPTY));
        // Start column already past the right edge: x unchanged, no writes.
        let end = buf.set_str(Position::new(8, 0), "hi", Style::new());
        assert_eq!(end, Position::new(8, 0));
        assert!(buf.cells().iter().all(|c| *c == Cell::EMPTY));
    }

    #[test]
    fn set_str_starting_left_of_a_nonzero_origin_buffer() {
        // Buffer covers columns 5..10 on row 3. Writing from x=3 must put
        // glyph N at column 3+N: the first two glyphs fall off the left and
        // are dropped, the rest land starting at column 5.
        let mut buf = Buffer::empty(Rect::new(5, 3, 5, 1));
        let end = buf.set_str(Position::new(3, 3), "ABCDEFGHIJ", Style::new());
        // x advances one per glyph until it hits right (10), then stops.
        assert_eq!(end, Position::new(10, 3));
        assert_eq!(buf.get(Position::new(5, 3)).unwrap().symbol, 'C');
        assert_eq!(buf.get(Position::new(6, 3)).unwrap().symbol, 'D');
        assert_eq!(buf.get(Position::new(9, 3)).unwrap().symbol, 'G');
    }

    #[test]
    fn set_str_handles_multibyte_glyphs_per_char_not_per_byte() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        let end = buf.set_str(Position::new(0, 0), "áé—x", Style::new());
        assert_eq!(end, Position::new(4, 0));
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 'á');
        assert_eq!(buf.get(Position::new(1, 0)).unwrap().symbol, 'é');
        assert_eq!(buf.get(Position::new(2, 0)).unwrap().symbol, '—');
        assert_eq!(buf.get(Position::new(3, 0)).unwrap().symbol, 'x');
    }

    #[test]
    fn set_style_and_clear_region_respect_a_nonzero_origin_overlap() {
        let mut buf = Buffer::empty(Rect::new(4, 2, 6, 4)); // cols 4..10, rows 2..6
        // A region overhanging every edge only touches the in-bounds part.
        buf.set_style(Rect::new(0, 0, 100, 100), Style::new().bg(Color::Blue));
        assert_eq!(buf.get(Position::new(4, 2)).unwrap().bg, Color::Blue);
        assert_eq!(buf.get(Position::new(9, 5)).unwrap().bg, Color::Blue);

        let styled = Style::new().fg(Color::Red).bg(Color::Green);
        for p in buf.area().positions() {
            buf.set_cell(p, 'x', styled);
        }
        buf.clear_region(Rect::new(6, 3, 100, 100));
        for y in 3..6 {
            for x in 6..10 {
                assert_eq!(*buf.get(Position::new(x, y)).unwrap(), Cell::EMPTY);
            }
        }
        // Outside the cleared box but inside the buffer: untouched.
        let kept = buf.get(Position::new(4, 2)).unwrap();
        assert_eq!(
            (kept.symbol, kept.fg, kept.bg),
            ('x', Color::Red, Color::Green)
        );
        // A region wholly outside the buffer is a total no-op.
        buf.clear_region(Rect::new(50, 50, 4, 4));
        assert_eq!(buf.get(Position::new(4, 2)).unwrap().symbol, 'x');
    }

    #[test]
    fn resize_shrink_keeps_only_the_overlap_at_a_nonzero_origin() {
        let mut buf = Buffer::empty(Rect::new(2, 2, 4, 4));
        buf.set_str(Position::new(2, 2), "TL", Style::new());
        buf.set_str(Position::new(4, 5), "BR", Style::new());
        // Shrink to a sub-rectangle that drops the bottom row entirely.
        buf.resize(Rect::new(2, 2, 3, 3));
        assert_eq!(buf.area(), Rect::new(2, 2, 3, 3));
        assert_eq!(buf.get(Position::new(2, 2)).unwrap().symbol, 'T');
        assert_eq!(buf.get(Position::new(3, 2)).unwrap().symbol, 'L');
        // Row 5 / column 5 are gone; the surviving newly-uncovered-free
        // cells are blank and the dropped content is unreachable.
        assert_eq!(buf.get(Position::new(4, 4)).unwrap().symbol, ' ');
        assert_eq!(buf.get(Position::new(4, 5)), None);
    }
}
