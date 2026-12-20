//! The shared deterministic character grid every diagram widget lays itself
//! out on before a single centred, clipped blit to the [`Buffer`].
//!
//! This is the common drawing component reused across the diagram widgets so
//! they do not each reinvent box/line/text rasterisation: every non-flowchart
//! [`Mermaid`](crate::Mermaid) renderer (the flowchart renderer keeps its own
//! `Canvas`/`CellRole` per-node skin cascade the others do not need) and the
//! [`Structurizr`](crate::Structurizr) C4 renderer build onto this
//! [`Surface`] — a flat `(char, Style)` grid with integer-only primitives, so
//! each renderer is plain arithmetic and the result is one snapshot-testable
//! image. Out-of-bounds writes are silently dropped, so a layout that
//! overflows its computed size degrades to a clip rather than a panic — the
//! same leniency the parsers use. Crate-internal (`pub(crate)`), not a
//! public API surface.
//!
//! [`Buffer`]: rstui_core::Buffer

#[cfg(test)]
use rstui_core::Buffer;
use rstui_core::{Position, Rect, Style};

/// The corner/edge glyph family a [`Surface::rect`] is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoxStyle {
    /// Square corners — the default node/entity box.
    Square,
    /// Rounded corners — a softer container or a "round" node.
    Round,
    /// Doubled lines — emphasis (a start/stop state, a highlighted block).
    Double,
    /// Heavy lines — a strong border (a selected/critical element).
    Heavy,
    /// Square corners with dotted edges — a C4 boundary / soft container.
    Dashed,
}

impl BoxStyle {
    /// `(top_left, top_right, bottom_left, bottom_right, horizontal,
    /// vertical)` for this family.
    const fn glyphs(self) -> (char, char, char, char, char, char) {
        match self {
            Self::Square => ('┌', '┐', '└', '┘', '─', '│'),
            Self::Round => ('╭', '╮', '╰', '╯', '─', '│'),
            Self::Double => ('╔', '╗', '╚', '╝', '═', '║'),
            Self::Heavy => ('┏', '┓', '┗', '┛', '━', '┃'),
            Self::Dashed => ('┌', '┐', '└', '┘', '╌', '╎'),
        }
    }
}

/// A local character grid, blank until painted. Each packed cell holds
/// one Unicode scalar and the index of a style in the drawing's palette.
/// Rare large drawings and drawings with many different styles use the
/// full representation. No global scratch, retained data or unsafe code.
pub(crate) struct Surface<'a> {
    w: i32,
    h: i32,
    cells: Cells<'a>,
    palette: [Style; 32],
    used: usize,
    last: usize,
}

enum Cells<'a> {
    Packed(&'a mut [u32]),
    Full(Vec<(char, Style)>),
}

const GLYPH_BITS: u32 = 21;
const GLYPH_MASK: u32 = (1 << GLYPH_BITS) - 1;
const BLANK: (char, Style) = (' ', Style::new());

fn unpack(code: u32, palette: &[Style]) -> (char, Style) {
    // XOR with a space makes a blank with default style all zeroes.
    let glyph = ((code & GLYPH_MASK) ^ u32::from(' '))
        .try_into()
        .unwrap_or(' ');
    (glyph, palette[(code >> GLYPH_BITS) as usize])
}

// Separate stack frames keep the largest array out of small diagrams and
// avoid reserving it in every branch of the renderer. Only called when
// we know the grid will fit. A reference cannot outlive this one draw.
#[inline(never)]
fn local<const N: usize>(len: usize, draw: &mut dyn FnMut(&mut [u32])) {
    let mut words = [0u32; N];
    draw(&mut words[..len]);
}

/// A fresh zeroed grid for one draw. Large viewports can choose a
/// different cell representation when inline storage is unavailable.
pub(crate) fn with_grid(len: usize, draw: impl FnOnce(Option<&mut [u32]>)) {
    if len > 48_000 {
        draw(None);
        return;
    }
    let mut draw = Some(draw);
    let mut once = |grid: &mut [u32]| draw.take().expect("one drawing per grid")(Some(grid));
    match len {
        ..=512 => local::<512>(len, &mut once),
        513..=2048 => local::<2048>(len, &mut once),
        2049..=8192 => local::<8192>(len, &mut once),
        _ => local::<48_000>(len, &mut once),
    }
}

impl Surface<'_> {
    pub(crate) fn with(w: i32, h: i32, draw: impl FnOnce(Surface<'_>)) {
        let (w, h) = (w.max(0), h.max(0));
        let len = (w as usize).saturating_mul(h as usize);
        with_grid(len, |grid| {
            let cells = match grid {
                Some(words) => Cells::Packed(words),
                None => Cells::Full(vec![BLANK; len]),
            };
            draw(Surface::from_cells(w, h, cells))
        });
    }
}

impl<'a> Surface<'a> {
    fn from_cells(w: i32, h: i32, cells: Cells<'a>) -> Self {
        Self {
            w,
            h,
            cells,
            palette: [Style::new(); 32],
            used: 1,
            last: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn new(w: i32, h: i32) -> Self {
        let (w, h) = (w.max(0), h.max(0));
        Self::from_cells(w, h, Cells::Full(vec![BLANK; w as usize * h as usize]))
    }

    fn get(&self, i: usize) -> (char, Style) {
        match &self.cells {
            Cells::Packed(words) => unpack(words[i], &self.palette),
            Cells::Full(cells) => cells[i],
        }
    }

    #[cold]
    fn expand(&mut self) {
        if let Cells::Packed(words) = &self.cells {
            self.cells = Cells::Full(
                words
                    .iter()
                    .map(|word| unpack(*word, &self.palette))
                    .collect(),
            );
        }
    }

    /// The grid width in cells.
    pub(crate) const fn width(&self) -> i32 {
        self.w
    }

    /// The grid height in cells.
    pub(crate) const fn height(&self) -> i32 {
        self.h
    }

    /// Paints `ch` at `(x, y)` with `style`; out-of-bounds is a no-op.
    pub(crate) fn set(&mut self, x: i32, y: i32, ch: char, style: Style) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let i = y as usize * self.w as usize + x as usize;
        if let Cells::Packed(words) = &mut self.cells {
            if self.palette[self.last] != style {
                if let Some(id) = self.palette[..self.used].iter().position(|s| *s == style) {
                    self.last = id;
                } else if self.used < self.palette.len() {
                    self.palette[self.used] = style;
                    self.last = self.used;
                    self.used += 1;
                } else {
                    self.expand();
                    self.set(x, y, ch, style);
                    return;
                }
            }
            words[i] = (self.last as u32) << GLYPH_BITS | (u32::from(ch) ^ u32::from(' '));
        } else if let Cells::Full(cells) = &mut self.cells {
            cells[i] = (ch, style);
        }
    }

    /// The glyph already at `(x, y)`, or a space if out of bounds — used by
    /// line joins and by snapshot tests.
    pub(crate) fn glyph(&self, x: i32, y: i32) -> char {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return ' ';
        }
        self.get(y as usize * self.w as usize + x as usize).0
    }

    /// Paints `text` left-to-right from `(x, y)` with `style` (by `char`, so a
    /// multibyte glyph occupies one cell — terminal-cell, not byte, advance).
    pub(crate) fn text(&mut self, x: i32, y: i32, text: &str, style: Style) {
        for (i, ch) in text.chars().enumerate() {
            self.set(x + i as i32, y, ch, style);
        }
    }

    /// Paints at most `max` chars of `text` from `(x, y)`, appending `…` when
    /// it was truncated. `max <= 0` paints nothing.
    pub(crate) fn text_clipped(&mut self, x: i32, y: i32, text: &str, max: i32, style: Style) {
        if max <= 0 {
            return;
        }
        let n = text.chars().count() as i32;
        if n <= max {
            self.text(x, y, text, style);
        } else if max == 1 {
            self.set(x, y, '…', style);
        } else {
            let keep = (max - 1) as usize;
            for (i, glyph) in text.chars().take(keep).enumerate() {
                self.set(x + i as i32, y, glyph, style);
            }
            self.set(x + keep as i32, y, '…', style);
        }
    }

    /// Draw a label made from several borrowed parts with a single
    /// ellipsis budget across the whole label.
    pub(crate) fn fragments(&mut self, x: i32, y: i32, parts: &[&str], max: i32, style: Style) {
        if max <= 0 {
            return;
        }
        let mut chars = parts.iter().flat_map(|part| part.chars());
        for i in 0..max {
            let Some(ch) = chars.next() else {
                break;
            };
            self.set(
                x + i,
                y,
                if i + 1 == max && chars.next().is_some() {
                    '…'
                } else {
                    ch
                },
                style,
            );
        }
    }

    /// Centres `text` within `[x, x + width)` on row `y`, clipping with `…`.
    pub(crate) fn text_centered(&mut self, x: i32, y: i32, width: i32, text: &str, style: Style) {
        let n = text.chars().count() as i32;
        if n >= width {
            self.text_clipped(x, y, text, width, style);
        } else {
            self.text(x + (width - n) / 2, y, text, style);
        }
    }

    /// A horizontal run of `ch`, `len` cells from `(x, y)`.
    pub(crate) fn hline(&mut self, x: i32, y: i32, len: i32, ch: char, style: Style) {
        for i in 0..len {
            self.set(x + i, y, ch, style);
        }
    }

    /// A vertical run of `ch`, `len` cells from `(x, y)`.
    pub(crate) fn vline(&mut self, x: i32, y: i32, len: i32, ch: char, style: Style) {
        for i in 0..len {
            self.set(x, y + i, ch, style);
        }
    }

    /// Fills the `w`×`h` rectangle at `(x, y)` with `ch`.
    pub(crate) fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, ch: char, style: Style) {
        for cy in y.max(0)..y.saturating_add(h).min(self.h) {
            for cx in x.max(0)..x.saturating_add(w).min(self.w) {
                self.set(cx, cy, ch, style);
            }
        }
    }

    /// Draws a `w`×`h` box outline at `(x, y)` in the chosen [`BoxStyle`].
    /// `w < 2 || h < 2` is a no-op (too small for a border).
    pub(crate) fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, kind: BoxStyle, style: Style) {
        if w < 2 || h < 2 {
            return;
        }
        let (tl, tr, bl, br, hz, vt) = kind.glyphs();
        let (x1, y1) = (x.saturating_add(w - 1), y.saturating_add(h - 1));
        for cx in x.max(0)..=x1.min(self.w - 1) {
            self.set(cx, y, hz, style);
            self.set(cx, y1, hz, style);
        }
        for cy in y.max(0)..=y1.min(self.h - 1) {
            self.set(x, cy, vt, style);
            self.set(x1, cy, vt, style);
        }
        self.set(x, y, tl, style);
        self.set(x1, y, tr, style);
        self.set(x, y1, bl, style);
        self.set(x1, y1, br, style);
    }

    /// Draws a box and centres a single-line `label` on its middle row,
    /// filling the interior so a `bg` style covers the whole box.
    ///
    /// The arguments are the irreducible geometry of a labelled box (rect,
    /// shape, text, two styles); a parameter struct would only move the same
    /// fields behind a name every one of the ~20 call sites must still
    /// populate, so the lint is allowed here rather than obscuring the
    /// primitive.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn labeled_box(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        kind: BoxStyle,
        label: &str,
        border: Style,
        text: Style,
    ) {
        self.fill(x + 1, y + 1, (w - 2).max(0), (h - 2).max(0), ' ', text);
        self.rect(x, y, w, h, kind, border);
        self.text_centered(x + 1, y + h / 2, (w - 2).max(0), label, text);
    }

    /// Blits the surface into `area`, centred when smaller and clipped when
    /// larger, skipping blank cells so `base` shows through. Each painted
    /// cell's style is layered over `base` exactly like the flowchart blit, so
    /// an unset colour falls through to the surrounding theme.
    pub(crate) fn blit(&self, area: Rect, buf: &mut dyn crate::raster_cache::Target, base: Style) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        let off_x = ((area.width as i32 - self.w) / 2).max(0);
        let off_y = ((area.height as i32 - self.h) / 2).max(0);
        let cols = self.w.min(i32::from(area.right() - area.x) - off_x).max(0) as usize;
        let rows = self.h.min(i32::from(area.bottom() - area.y) - off_y).max(0) as usize;
        if cols == 0 || rows == 0 {
            return;
        }
        let origin = Position::new(area.x + off_x as u16, area.y + off_y as u16);
        let stride = self.w as usize;
        let mut emit = |x: usize, y: usize, ch: char, style: Style| {
            buf.set_cell(
                Position::new(origin.x + x as u16, origin.y + y as u16),
                ch,
                style,
            );
        };
        match &self.cells {
            Cells::Packed(cells) => {
                // Usually just a few styles. Patch them once for all cells.
                let mut styles = self.palette;
                for st in &mut styles[..self.used] {
                    *st = base.patch(*st);
                }
                for (y, row) in cells.chunks_exact(stride).take(rows).enumerate() {
                    for (x, &code) in row[..cols].iter().enumerate() {
                        if code != 0 {
                            let (ch, style) = unpack(code, &styles);
                            emit(x, y, ch, style);
                        }
                    }
                }
            }
            Cells::Full(cells) => {
                for (y, row) in cells.chunks_exact(stride).take(rows).enumerate() {
                    for (x, &(ch, style)) in row[..cols].iter().enumerate() {
                        if (ch, style) != BLANK {
                            emit(x, y, ch, base.patch(style));
                        }
                    }
                }
            }
        }
    }
}

/// The surface glyphs as one newline-terminated string per row — the shared
/// snapshot helper this module's tests and every sibling diagram module's
/// tests assert against (reached as `super::draw::dump`). Defined ahead of
/// the test module so it is not an item after `mod tests`.
#[cfg(test)]
pub(crate) fn dump(s: &Surface) -> String {
    let mut out = String::new();
    for y in 0..s.h {
        for x in 0..s.w {
            out.push(s.glyph(x, y));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_and_full_grids_match_after_clipping_overwrites_and_palette_overflow() {
        use rstui_core::Color;
        for &(w, h) in &[
            (-1, 2),
            (7, 3),
            (64, 32),
            (90, 40),
            (127, 96),
            (400, 120),
            (401, 120),
        ] {
            Surface::with(w, h, |mut s| {
                assert_eq!(matches!(&s.cells, Cells::Packed(_)), w * h <= 48_000);
                let mut full = Surface::new(w, h);
                let area = Rect::new(3, 4, 134, 76);
                let mut a = Buffer::empty(area);
                let mut b = a.clone();
                let base = Style::new().bg(Color::Blue);
                for colors in [8u8, 40] {
                    for i in 0..1673 {
                        let x = i * 313 % w.max(1);
                        let y = i * 43 % h;
                        let symbol = [' ', 'a', '文', '\0', '\u{10ffff}'][i as usize % 5];
                        let style = Style::new().fg(Color::Indexed((i % i32::from(colors)) as u8));
                        full.set(x, y, symbol, style);
                        s.set(x, y, symbol, style);
                        assert_eq!(s.glyph(x, y), full.glyph(x, y));
                    }
                    for grid in [&mut s, &mut full] {
                        grid.text_clipped(1, 0, "hello, 世界", 4, base);
                        grid.set(1, 1, ' ', Style::new());
                        grid.set(2, 0, ' ', base);
                    }
                    if colors == 40 && w > 0 {
                        assert!(matches!(&s.cells, Cells::Full(_)));
                    }
                    s.blit(area, &mut a, base);
                    full.blit(area, &mut b, base);
                    assert_eq!(a.cells(), b.cells());
                }
            });
        }
    }

    #[test]
    fn rect_draws_corners_and_centered_label() {
        let mut s = Surface::new(7, 3);
        s.labeled_box(
            0,
            0,
            7,
            3,
            BoxStyle::Square,
            "hi",
            Style::new(),
            Style::new(),
        );
        assert_eq!(dump(&s), "┌─────┐\n│ hi  │\n└─────┘\n");
    }

    #[test]
    fn text_clipped_appends_ellipsis() {
        let mut s = Surface::new(5, 1);
        s.text_clipped(0, 0, "abcdef", 5, Style::new());
        assert_eq!(dump(&s), "abcd…\n");
    }

    #[test]
    fn out_of_bounds_writes_are_dropped_not_panics() {
        let mut s = Surface::new(2, 2);
        s.set(-1, 0, 'x', Style::new());
        s.set(99, 99, 'x', Style::new());
        s.text(1, 1, "overflow", Style::new());
        assert_eq!(dump(&s), "  \n o\n");
    }

    #[test]
    fn blit_centers_and_skips_blanks() {
        let mut s = Surface::new(2, 1);
        s.text(0, 0, "AB", Style::new());
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 1));
        s.blit(buf.area(), &mut buf, Style::new());
        let row: String = (0..6)
            .map(|x| buf.get(Position::new(x, 0)).unwrap().symbol)
            .collect();
        assert_eq!(row, "  AB  ");
    }
}
