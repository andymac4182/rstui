//! [`Canvas`] — a free-form Cartesian plotting surface, the keystone every
//! "draw arbitrary points/lines in data space" chart is built on (the line
//! chart's series, the scatter plot's cloud, a sparkline's bigger sibling).
//!
//! # The sub-cell idea, taken all the way
//!
//! [`Gauge`](crate::Gauge) and [`Sparkline`](crate::Sparkline) buy *one* axis
//! of sub-cell precision from the eighth-block ramp. A plot needs *both* axes,
//! so `Canvas` resolves a [`Marker`] sub-grid inside every cell and collapses
//! it to a single Unicode scalar at stamp time:
//!
//! - [`Marker::Braille`] — `2×4` dots per cell via the Unicode Braille block
//!   (`U+2800`..=`U+28FF`); the finest, the default.
//! - [`Marker::HalfBlock`] — `1×2` via `▀`/`▄`/`█`, and the only marker that
//!   can show *two* colours in one cell (`▀` with a distinct `fg`/`bg`).
//! - [`Marker::Dot`] / [`Marker::Block`] — `1×1`, a `•` or a `█` per set cell.
//!
//! Each glyph is a single scalar, so it maps 1:1 onto a
//! [`Cell`](rstui_core::Buffer) with no grapheme machinery — the same reasoning
//! [`Block`] borders and the gauge ramp use.
//!
//! # A pure projection, like every other widget
//!
//! `Canvas` owns no state. The [`paint`](Canvas::paint) closure is handed a
//! [`Context`] and draws caller-owned data through it (`ctx.draw(&Points {
//! .. })`); the reducer owns *what* the data is and the closure only reads it,
//! exactly the [`Sparkline`](crate::Sparkline) `&[u64]` discipline one
//! dimension up. Dots are stamped into the buffer as they are drawn.
//! A layer tracks one bit per visible Braille cell or per half block.
//! Only occupied half-block cells need to be resolved when the layer ends.
//! [`CanvasPixels`] lets you reserve all pixel storage up front.
//!
//! # Layers and labels
//!
//! [`Context::layer`] commits a layer and clears its coverage so later
//! colours can replace it. [`Context::print`] and [`Context::print_str`]
//! stamp labels above all layers. Use [`Context::print_line`] to borrow an
//! existing styled line and [`Context::print_runs`] for an iterator of labels.
//!
//! # Total, never a panic
//!
//! Per the [`Gauge`](crate::Gauge) rule a pure projection is *total*: an empty
//! area, a degenerate (zero-span) bound, a non-finite or out-of-bounds
//! coordinate, and a print past the edge are all safe clips/no-ops — never a
//! panic. An optional framing [`Block`] follows the container-widget
//! convention.

use rstui_core::{Buffer, Color, Line, Position, Rect, Style, Widget};

use crate::block::Block;

mod pixels;
pub use pixels::CanvasPixels;
use pixels::{resolve, resolve_mono};

/// The Braille dot bit for sub-cell column `0..2` × row `0..4`, added to
/// [`BRAILLE_BASE`] to form the glyph (the standard Unicode Braille layout).
const BRAILLE: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// `U+2800 BRAILLE PATTERN BLANK` — the base every dot pattern offsets from.
const BRAILLE_BASE: u32 = 0x2800;

/// The sub-cell grid a [`Canvas`] resolves inside every terminal cell before
/// collapsing it to one Unicode scalar.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Marker {
    /// `2×4` dots per cell via the Unicode Braille block — the finest
    /// resolution and the default.
    #[default]
    Braille,
    /// `1×2` per cell via `▀`/`▄`/`█`; the only marker that can carry two
    /// colours in one cell (a `▀` whose `fg` and `bg` differ).
    HalfBlock,
    /// `1×1` — a `•` in any cell touched by a shape.
    Dot,
    /// `1×1` — a solid `█` in any cell touched by a shape.
    Block,
}

impl Marker {
    /// The `(per_cell_x, per_cell_y)` sub-cell resolution of this marker.
    const fn density(self) -> (u16, u16) {
        match self {
            Marker::Braille => (2, 4),
            Marker::HalfBlock => (1, 2),
            Marker::Dot | Marker::Block => (1, 1),
        }
    }
}

/// A shape a [`Context`] can [`draw`](Context::draw) — the extension point for
/// caller-defined geometry, with [`Points`], [`CanvasLine`] and
/// [`Rectangle`] provided.
pub trait Shape {
    /// Plot this shape by calling [`Painter::paint`] for each data-space point
    /// it covers (out-of-bounds points are dropped by the painter).
    fn draw(&self, painter: &mut Painter);
}

/// A scatter of data-space `(x, y)` coordinates in one [`Color`].
#[derive(Debug, Clone)]
pub struct Points<'a> {
    /// The coordinates to plot, in data space (the caller owns the slice).
    pub coords: &'a [(f64, f64)],
    /// The colour every point is painted with.
    pub color: Color,
}

impl Shape for Points<'_> {
    fn draw(&self, painter: &mut Painter) {
        for &(x, y) in self.coords {
            painter.paint(x, y, self.color);
        }
    }
}

/// A straight segment between two data-space points (Bresenham-rasterised in
/// sub-cell space). Named `CanvasLine` so it never collides with the text
/// [`Line`].
#[derive(Debug, Clone, Copy)]
pub struct CanvasLine {
    /// First endpoint `x`, in data space.
    pub x1: f64,
    /// First endpoint `y`, in data space.
    pub y1: f64,
    /// Second endpoint `x`, in data space.
    pub x2: f64,
    /// Second endpoint `y`, in data space.
    pub y2: f64,
    /// The colour the segment is painted with.
    pub color: Color,
}

impl Shape for CanvasLine {
    fn draw(&self, painter: &mut Painter) {
        // Rasterise in sub-cell pixel space so the line is gap-free at any
        // slope; out-of-bounds endpoints still anchor the visible part.
        let Some((x1, y1)) = painter.to_pixel(self.x1, self.y1) else {
            return;
        };
        let Some((x2, y2)) = painter.to_pixel(self.x2, self.y2) else {
            return;
        };
        // Shallow left-to-right ribbons have long runs on a single
        // pixel row. Resolve each run with one mask per touched word.
        if painter.ink.is_some() && x2 >= x1 && x2 - x1 >= 2 * y1.abs_diff(y2) {
            painter.ribbon(x1, y1, x2, y2);
            return;
        }
        if painter.marker == Marker::Braille {
            painter.braille_line(x1, y1, x2, y2, self.color);
            return;
        }
        raster_line(x1, y1, x2, y2, |x, y| painter.paint_pixel(x, y, self.color));
    }
}

/// Walk the exact same pixels for every marker. Integer ties go in the
/// direction of the second endpoint, including for reversed segments.
#[inline]
fn raster_line(x1: usize, y1: usize, x2: usize, y2: usize, mut visit: impl FnMut(usize, usize)) {
    let (mut x1, mut y1) = (x1 as i64, y1 as i64);
    let (x2, y2) = (x2 as i64, y2 as i64);
    let dx = (x2 - x1).abs();
    let dy = -(y2 - y1).abs();
    let sx = if x1 < x2 { 1 } else { -1 };
    let sy = if y1 < y2 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        visit(x1 as usize, y1 as usize);
        if x1 == x2 && y1 == y2 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x1 += sx;
        }
        if e2 <= dx {
            err += dx;
            y1 += sy;
        }
    }
}

/// An axis-aligned rectangle outline anchored at its lower-left data-space
/// corner.
#[derive(Debug, Clone, Copy)]
pub struct Rectangle {
    /// Lower-left corner `x`, in data space.
    pub x: f64,
    /// Lower-left corner `y`, in data space.
    pub y: f64,
    /// Width in data units.
    pub width: f64,
    /// Height in data units.
    pub height: f64,
    /// The colour the outline is painted with.
    pub color: Color,
}

impl Shape for Rectangle {
    fn draw(&self, painter: &mut Painter) {
        let (x, y, w, h) = (self.x, self.y, self.width, self.height);
        for seg in [
            CanvasLine {
                x1: x,
                y1: y,
                x2: x + w,
                y2: y,
                color: self.color,
            },
            CanvasLine {
                x1: x,
                y1: y + h,
                x2: x + w,
                y2: y + h,
                color: self.color,
            },
            CanvasLine {
                x1: x,
                y1: y,
                x2: x,
                y2: y + h,
                color: self.color,
            },
            CanvasLine {
                x1: x + w,
                y1: y,
                x2: x + w,
                y2: y + h,
                color: self.color,
            },
        ] {
            seg.draw(painter);
        }
    }
}

// Dots that come before this one in screen order. The first visible
// dot sets the cell colour, regardless of the order shapes were drawn.
const EARLIER: [[u32; 2]; 4] = [[0, 1], [9, 11], [27, 31], [63, 127]];

/// The data-space → sub-cell-pixel transform handed to each [`Shape::draw`].
///
/// A shape calls [`paint`](Self::paint) with data coordinates; the painter maps
/// them through the [`Canvas`] bounds and drops anything non-finite or
/// out-of-bounds (the totality rule), so a shape never has to clip itself.
#[derive(Debug)]
pub struct Painter<'a> {
    buf: &'a mut Buffer,
    inner: Rect,
    visible: Rect,
    marker: Marker,
    ink: Option<Color>,
    background: Style,
    width: usize,
    height: usize,
    // Braille needs one bit per cell. Half blocks need two. Single-ink
    // layers interleave them. Mixed layers use independent masks for the
    // top and bottom halves of each 64 cells so a pair of pixel writes
    // can update both words in parallel.
    touched: &'a mut [[u64; 2]],
    // Only mixed-color half blocks need to remember pixel colors.
    halves: &'a mut [[Color; 2]],
    x_bounds: [f64; 2],
    y_bounds: [f64; 2],
}

impl Painter<'_> {
    /// Maps a data-space `(x, y)` to a sub-cell pixel, or `None` if it is
    /// non-finite or outside the [`Canvas`] bounds.
    pub fn to_pixel(&self, x: f64, y: f64) -> Option<(usize, usize)> {
        if !x.is_finite() || !y.is_finite() || self.width == 0 || self.height == 0 {
            return None;
        }
        let [x0, x1] = self.x_bounds;
        let [y0, y1] = self.y_bounds;
        let (lo_x, hi_x) = (x0.min(x1), x0.max(x1));
        let (lo_y, hi_y) = (y0.min(y1), y0.max(y1));
        if x < lo_x || x > hi_x || y < lo_y || y > hi_y {
            return None;
        }
        let span_x = hi_x - lo_x;
        let span_y = hi_y - lo_y;
        let fx = if span_x == 0.0 {
            0.0
        } else {
            (x - lo_x) / span_x
        };
        let fy = if span_y == 0.0 {
            0.0
        } else {
            (y - lo_y) / span_y
        };
        let px = (fx * (self.width as f64 - 1.0)).round();
        // Screen y grows downward; data y grows upward — flip it.
        let py = ((1.0 - fy) * (self.height as f64 - 1.0)).round();
        Some((px as usize, py as usize))
    }

    /// Paints the data-space point `(x, y)` `color`; a no-op if it is
    /// non-finite or out of bounds.
    pub fn paint(&mut self, x: f64, y: f64, color: Color) {
        if let Some((px, py)) = self.to_pixel(x, y) {
            self.paint_pixel(px, py, color);
        }
    }

    /// Paints sub-cell pixel `(px, py)` directly (used by rasterising shapes
    /// that already work in pixel space); a no-op if out of range.
    // Keep the marker branch visible to loops painting several pixels.
    #[inline(always)]
    pub fn paint_pixel(&mut self, px: usize, py: usize, color: Color) {
        if self.marker == Marker::HalfBlock {
            // The intersection starts at or after the inner origin.
            // Empty intersections fail a bounds check below.
            let x = px.wrapping_sub(usize::from(self.visible.x - self.inner.x));
            let y = (py / 2).wrapping_sub(usize::from(self.visible.y - self.inner.y));
            let width = usize::from(self.visible.width);
            if x < width && y < usize::from(self.visible.height) {
                let index = y * width + x;
                if self.ink.is_none() {
                    self.touched[index / 64][py % 2] |= 1u64 << (index % 64);
                    self.halves[index][py % 2] = color;
                } else {
                    self.touched.as_flattened_mut()[index / 32] |=
                        1u64 << ((index % 32) * 2 + py % 2);
                }
            }
            return;
        }
        self.paint_coloured(px, py, color);
    }

    /// Paint a horizontal row of borrowed colors, starting at pixel `(px, py)`
    /// in the selected marker's grid. Equivalent to consecutive calls to
    /// [`Self::paint_pixel`]. Half blocks clip the row once and write whole
    /// coverage words. An offscreen suffix is never visited.
    pub fn paint_row(&mut self, px: usize, py: usize, colors: &[Color]) {
        if colors.is_empty() || self.visible.is_empty() || py >= self.height || px >= self.width {
            return;
        }
        let (dx, dy) = self.marker.density();
        let left = usize::from(self.visible.x - self.inner.x) * usize::from(dx);
        let width = usize::from(self.visible.width) * usize::from(dx);
        let top = usize::from(self.visible.y - self.inner.y) * usize::from(dy);
        if py < top || py - top >= usize::from(self.visible.height) * usize::from(dy) {
            return;
        }
        let x = px.max(left);
        let end = px.saturating_add(colors.len()).min(left + width);
        if x >= end {
            return;
        }
        let visible = &colors[x - px..end - px];
        if self.marker == Marker::HalfBlock {
            let start = (py - top) / 2 * width + (x - left);
            let last = start + visible.len() - 1;
            if self.ink.is_some() {
                self.mark_half(start, last, py % 2);
            } else {
                let mut i = start;
                while i <= last {
                    let n = (64 - i % 64).min(last - i + 1);
                    self.touched[i / 64][py % 2] |= (u64::MAX >> (64 - n)) << (i % 64);
                    i += n;
                }
                for (pair, &color) in self.halves[start..=last].iter_mut().zip(visible) {
                    pair[py % 2] = color;
                }
            }
        } else {
            for (i, &color) in visible.iter().enumerate() {
                self.paint_coloured(x + i, py, color);
            }
        }
    }

    // Both endpoints are inclusive and already clipped to the visible grid.
    #[inline]
    fn mark_half(&mut self, a: usize, b: usize, half: usize) {
        let words = self.touched.as_flattened_mut();
        let mask = 0x5555_5555_5555_5555u64 << half;
        let first = mask & (u64::MAX << ((a % 32) * 2));
        let last = mask & (u64::MAX >> (62 - (b % 32) * 2));
        let (i, j) = (a / 32, b / 32);
        if i == j {
            words[i] |= first & last;
        } else {
            words[i] |= first;
            for word in &mut words[i + 1..j] {
                *word |= mask;
            }
            words[j] |= last;
        }
    }

    fn ribbon(&mut self, x1: usize, y1: usize, x2: usize, y2: usize) {
        if self.visible.is_empty() {
            return;
        }
        let left = usize::from(self.visible.x - self.inner.x);
        let top = usize::from(self.visible.y - self.inner.y);
        let width = usize::from(self.visible.width);
        let height = usize::from(self.visible.height);
        let dx = x2 - x1;
        let dy = y1.abs_diff(y2);
        let mut start = x1;
        for k in 0..=dy {
            let y = if y1 < y2 { y1 + k } else { y1 - k };
            // Bresenham assigns x to floor((x*dy + dx/2)/dx).
            // Invert that tie rule to locate the next row's first x.
            let end = if k == dy {
                x2 + 1
            } else {
                x1 + ((k + 1) * dx - dx / 2).div_ceil(dy)
            };
            let lo = start.max(left);
            let hi = end.min(left + width);
            start = end;
            let row = (y / 2).wrapping_sub(top);
            if row >= height || lo >= hi {
                continue;
            }
            let a = row * width + (lo - left);
            let b = row * width + (hi - left) - 1;
            self.mark_half(a, b, y % 2);
        }
    }

    /// Both coordinates are monotone along a line. All the dots for one
    /// cell arrive together, so we can do one clipped lookup, one ownership
    /// check and one glyph write per cell. Earlier dots always win the color
    /// tie, even when the path goes from right to left or from bottom to top.
    fn braille_line(&mut self, x1: usize, y1: usize, x2: usize, y2: usize, color: Color) {
        if self.visible.is_empty() {
            return;
        }
        let (mut cx, mut cy) = (x1 / 2, y1 / 4);
        let mut dots = 0;
        let mut before = u32::MAX;
        raster_line(x1, y1, x2, y2, |x, y| {
            if x / 2 != cx || y / 4 != cy {
                self.braille_cell(cx, cy, dots, before, color);
                (cx, cy) = (x / 2, y / 4);
                dots = 0;
                before = u32::MAX;
            }
            dots |= BRAILLE[y % 4][x % 2];
            // The sets of dots earlier in screen order are nested.
            before &= EARLIER[y % 4][x % 2];
        });
        self.braille_cell(cx, cy, dots, before, color);
    }

    #[inline]
    fn braille_cell(&mut self, x: usize, y: usize, dots: u32, before: u32, color: Color) {
        let pos = Position::new(
            self.inner.x.saturating_add(x as u16),
            self.inner.y.saturating_add(y as u16),
        );
        let Some(cell) = self.buf.get_mut(pos) else {
            return;
        };
        let index = usize::from(pos.y - self.visible.y) * usize::from(self.visible.width)
            + usize::from(pos.x - self.visible.x);
        let touched = &mut self.touched.as_flattened_mut()[index / 64];
        let bit = 1u64 << (index % 64);
        let old = if *touched & bit == 0 {
            *touched |= bit;
            0
        } else {
            cell.symbol as u32 - BRAILLE_BASE
        };
        // The background and modifiers are common to every Braille layer.
        if old & before == 0 {
            cell.fg = color;
        }
        cell.symbol = char::from_u32(BRAILLE_BASE + (old | dots)).unwrap_or(' ');
    }

    // Inlining both marker paths lets LLVM move the marker and clip
    // tests out of shape loops, including user-defined Shapes.
    #[inline(always)]
    fn paint_coloured(&mut self, px: usize, py: usize, color: Color) {
        if px >= self.width || py >= self.height {
            return;
        }
        if self.marker == Marker::Braille {
            let (y, x) = (py % 4, px % 2);
            self.braille_cell(px / 2, py / 4, BRAILLE[y][x], EARLIER[y][x], color);
            return;
        }
        let (dx, dy) = self.marker.density();
        let pos = Position::new(
            self.inner.x.saturating_add((px / usize::from(dx)) as u16),
            self.inner.y.saturating_add((py / usize::from(dy)) as u16),
        );
        if let Some(cell) = self.buf.get_mut(pos) {
            cell.symbol = match self.marker {
                Marker::Dot => '•',
                _ => '█',
            };
            cell.fg = color;
        }
    }

    fn commit(&mut self) {
        if let Some(ink) = self.ink {
            resolve_mono(self.buf, self.visible, self.touched.as_flattened(), ink);
        } else if !self.halves.is_empty() {
            resolve(
                self.buf,
                self.visible,
                self.touched,
                self.halves,
                self.background.bg,
            );
        }
    }
}

// Flatten the visible pieces of labels before returning from the paint
// callback. A temporary string, borrowed line or stack array of spans can
// then disappear immediately. Replay preserves label order and applies the
// original style patches to whichever layer ended up underneath each glyph.
#[derive(Debug, Default, Clone, Copy)]
struct LabelRun {
    position: Position,
    style: Style,
    end: usize,
}

#[derive(Debug, Default)]
struct Labels {
    runs: crate::scratch::Scratch<LabelRun>,
    text: crate::scratch::Inline<u8, 256>,
}

impl Labels {
    fn paint(&self, buf: &mut Buffer) {
        let text = std::str::from_utf8(&self.text).expect("complete label characters");
        let mut start = 0;
        for run in self.runs.iter() {
            buf.set_str(run.position, &text[start..run.end], run.style);
            start = run.end;
        }
    }
}

/// The drawing surface handed to the [`Canvas::paint`] closure.
///
/// [`draw`](Self::draw) plots a [`Shape`]. [`layer`](Self::layer) commits the
/// current pixels so later colours never blend into earlier ones. Labels
/// always sit above the last layer, even if issued before it.
#[derive(Debug)]
pub struct Context<'a> {
    painter: Painter<'a>,
    labels: Labels,
}

impl Context<'_> {
    /// Plots a shape into the current layer.
    pub fn draw<S: Shape>(&mut self, shape: &S) {
        shape.draw(&mut self.painter);
    }

    /// Commits the current layer so a later shape can replace a cell
    /// without blending its dots or colours with earlier shapes.
    pub fn layer(&mut self) {
        self.painter.commit();
        self.painter.touched.fill([0; 2]);
    }

    /// Anchors a rich line at data coordinates. Use [`Self::print_str`]
    /// for plain labels or [`Self::print_line`] to borrow a prepared line.
    pub fn print<'a>(&mut self, x: f64, y: f64, line: impl Into<Line<'a>>) {
        self.print_line(x, y, &line.into());
    }

    /// Anchors plain text. The text may be local to this paint callback.
    pub fn print_str(&mut self, x: f64, y: f64, text: &str) {
        self.print_runs(x, y, [(text, Style::new())]);
    }

    /// Borrow a styled line without cloning it or its spans.
    pub fn print_line(&mut self, x: f64, y: f64, line: &Line<'_>) {
        self.print_runs(
            x,
            y,
            line.spans
                .iter()
                .map(|span| (span.content.as_ref(), line.style.patch(span.style))),
        );
    }

    /// Queue borrowed label runs on the top layer. Short labels fit in
    /// inline storage. Larger sets reuse the active [`crate::RenderCache`].
    pub fn print_runs<'a>(
        &mut self,
        x: f64,
        y: f64,
        runs: impl IntoIterator<Item = (&'a str, Style)>,
    ) {
        let Some((px, py)) = self.painter.to_pixel(x, y) else {
            return;
        };
        let (dx, dy) = self.painter.marker.density();
        let inner = self.painter.inner;
        let mut pos = Position::new(
            inner.x.saturating_add((px / usize::from(dx)) as u16),
            inner.y.saturating_add((py / usize::from(dy)) as u16),
        );
        let visible = self.painter.visible;
        if pos.y < visible.y || pos.y >= visible.bottom() || pos.x >= visible.right() {
            return;
        }
        for (mut text, style) in runs {
            if pos.x < visible.x {
                let mut chars = text.chars();
                while pos.x < visible.x && chars.next().is_some() {
                    pos.x += 1;
                }
                text = chars.as_str();
            }
            if text.is_empty() {
                continue;
            }
            let width = usize::from(visible.right() - pos.x);
            let prefix = &text.as_bytes()[..text.len().min(width)];
            let (bytes, cells) = if prefix.is_ascii() {
                (prefix, prefix.len())
            } else {
                let mut chars = text.chars();
                let mut n = 0;
                while n < width && chars.next().is_some() {
                    n += 1;
                }
                (&text.as_bytes()[..text.len() - chars.as_str().len()], n)
            };
            self.labels.text.extend_from_slice(bytes);
            self.labels.runs.push(LabelRun {
                position: pos,
                style: self.painter.background.patch(style),
                end: self.labels.text.len(),
            });
            pos.x += cells as u16;
            if pos.x >= visible.right() {
                break;
            }
        }
    }
}

/// A Cartesian plotting surface: a [`paint`](Self::paint) closure draws
/// caller-owned data through a [`Context`] in data space, resolved at
/// [`marker`](Self::marker) sub-cell precision and stamped into an optional
/// framing [`Block`].
///
/// `Canvas` owns no state — the closure reads caller-owned data, the same pure
/// projection [`Sparkline`](crate::Sparkline) uses one dimension up.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Color, Position, Rect, Widget};
/// use rstui_widgets::canvas::{Canvas, Marker, Points};
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 5, 3));
/// Canvas::default()
///     .x_bounds([0.0, 1.0])
///     .y_bounds([0.0, 1.0])
///     .marker(Marker::Block)
///     .paint(|ctx| {
///         ctx.draw(&Points { coords: &[(0.0, 0.0)], color: Color::Red });
///     })
///     .render(buf.area(), &mut buf);
///
/// // (0,0) in data space is the bottom-left cell (screen y is flipped).
/// assert_eq!(buf.get(Position::new(0, 2)).unwrap().symbol, '█');
/// ```
pub struct Canvas<'a, F> {
    block: Option<Block<'a>>,
    x_bounds: [f64; 2],
    y_bounds: [f64; 2],
    marker: Marker,
    ink: Option<Color>,
    pixels: Option<&'a mut CanvasPixels>,
    background: Style,
    painter: Option<F>,
}

impl<F> std::fmt::Debug for Canvas<'_, F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Canvas")
            .field("block", &self.block)
            .field("x_bounds", &self.x_bounds)
            .field("y_bounds", &self.y_bounds)
            .field("marker", &self.marker)
            .field("ink", &self.ink)
            .field("pixels", &self.pixels.is_some())
            .field("background", &self.background)
            .field("painter", &self.painter.as_ref().map(|_| "<closure>"))
            .finish()
    }
}

impl<F> Default for Canvas<'_, F> {
    fn default() -> Self {
        Self {
            block: None,
            x_bounds: [0.0, 0.0],
            y_bounds: [0.0, 0.0],
            marker: Marker::Braille,
            ink: None,
            pixels: None,
            background: Style::default(),
            painter: None,
        }
    }
}

impl<'a, F> Canvas<'a, F>
where
    F: FnOnce(&mut Context),
{
    /// Frames the canvas in `block`; the surface fills [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the inclusive `[min, max]` data-space x-range mapped across the
    /// content width (a zero-span range pins everything to the left edge).
    #[must_use]
    pub fn x_bounds(mut self, bounds: [f64; 2]) -> Self {
        self.x_bounds = bounds;
        self
    }

    /// Sets the inclusive `[min, max]` data-space y-range mapped across the
    /// content height (a zero-span range pins everything to the bottom edge).
    #[must_use]
    pub fn y_bounds(mut self, bounds: [f64; 2]) -> Self {
        self.y_bounds = bounds;
        self
    }

    /// Sets the sub-cell [`Marker`] resolution (default [`Marker::Braille`])
    /// and selects the colors specified by the individual shapes.
    #[must_use]
    pub fn marker(mut self, marker: Marker) -> Self {
        self.marker = marker;
        self.ink = None;
        self
    }

    /// Supply reusable storage for pixels, including large, mixed-color
    /// half-block plots. This takes priority over [`crate::RenderCache`].
    /// Labels and the painter's own data have separate storage.
    #[must_use]
    pub fn pixels(mut self, pixels: &'a mut CanvasPixels) -> Self {
        self.pixels = Some(pixels);
        self
    }

    /// Use half blocks with the same foreground for all shapes. This saves
    /// the color array, leaving two bits per visible cell. Labels keep their
    /// own styles. A subsequent [`Self::marker`] restores per-shape colors.
    #[must_use]
    pub fn single_ink(mut self, color: Color) -> Self {
        self.ink = Some(color);
        self.marker = Marker::HalfBlock;
        self
    }

    /// Sets the base [`Style`]; it fills the content area so a background
    /// covers the whole pane beneath the plotted glyphs.
    #[must_use]
    pub fn background(mut self, style: Style) -> Self {
        self.background = style;
        self
    }

    /// Sets the closure that draws caller-owned data through the [`Context`].
    /// It runs once per `render` (immediate mode — no retained scene).
    #[must_use]
    pub fn paint(mut self, painter: F) -> Self {
        self.painter = Some(painter);
        self
    }
}

impl<F> Widget for Canvas<'_, F>
where
    F: FnOnce(&mut Context),
{
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let Canvas {
            block,
            x_bounds,
            y_bounds,
            marker,
            ink,
            pixels,
            background,
            painter,
        } = self;

        let inner = match &block {
            Some(b) => b.inner(area),
            None => area,
        };
        if let Some(b) = block {
            b.render(area, buf);
        }
        if inner.is_empty() {
            return;
        }
        buf.set_style(inner, background);

        let Some(painter) = painter else {
            return;
        };
        let (dx, dy) = marker.density();
        let px_w = inner.width as usize * dx as usize;
        let px_h = inner.height as usize * dy as usize;

        // The painter is called exactly once even if completely clipped.
        // Index scratch by the intersection, never by off-screen dimensions.
        let visible = inner.intersection(buf.area());
        let cells = usize::from(visible.width) * usize::from(visible.height);
        let words = match marker {
            Marker::HalfBlock => cells.div_ceil(64),
            Marker::Braille => cells.div_ceil(128),
            _ => 0,
        };
        let halves_len = if ink.is_none() && marker == Marker::HalfBlock {
            cells
        } else {
            0
        };
        let render = |touched: &mut [[u64; 2]], halves: &mut [[Color; 2]]| {
            let mut ctx = Context {
                painter: Painter {
                    buf,
                    inner,
                    visible,
                    marker,
                    ink,
                    background,
                    width: px_w,
                    height: px_h,
                    touched,
                    halves,
                    x_bounds,
                    y_bounds,
                },
                labels: Labels::default(),
            };
            painter(&mut ctx);
            // A new draw initializes the mask before using it. Only an
            // explicit layer transition needs to clear it within a draw.
            ctx.painter.commit();
            ctx.labels.paint(ctx.painter.buf);
        };
        if words == 0 {
            render(&mut [], &mut []);
        } else if words <= 1024 && halves_len == 0 {
            // Braille and single-ink plots need only the coverage mask.
            let mut bits = [[0u64; 2]; 1024];
            render(&mut bits[..words], &mut []);
        } else if halves_len > 0 && halves_len <= 1024 {
            CanvasPixels::local::<1024, 16>(words, halves_len, render);
        } else if let Some(pixels) = pixels {
            pixels.draw(words, halves_len, render);
        } else if halves_len > 0 && halves_len <= 48_000 && !crate::RenderCache::active() {
            CanvasPixels::uncached(words, halves_len, render);
        } else {
            crate::RenderCache::with_scratch(|scratch: &mut CanvasPixels| {
                scratch.draw(words, halves_len, render);
                scratch.limit_retained_size();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines<F: FnOnce(&mut Context)>(c: Canvas<'_, F>, w: u16, h: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        c.render(buf.area(), &mut buf);
        let mut out = String::new();
        for y in 0..h {
            for x in 0..w {
                out.push(buf.get(Position::new(x, y)).unwrap().symbol);
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn horizontal_runs_match_stepping_across_word_and_half_row_boundaries() {
        let area = Rect::new(7, 5, 104, 17);
        for dx in [0, 1, 4, 5, 31, 32, 33, 63, 64, 73, 97] {
            for dy in -16..=16 {
                for start in [0, 1, 5] {
                    let draw = |mono: bool| {
                        let mut buf = Buffer::empty(Rect::new(9, 7, 97, 14));
                        let ink = Color::Magenta;
                        let c = Canvas::default()
                            .marker(Marker::HalfBlock)
                            .x_bounds([0., 103.])
                            .y_bounds([0., 33.])
                            .paint(|ctx| {
                                ctx.draw(&CanvasLine {
                                    x1: f64::from(start),
                                    x2: f64::from(start + dx),
                                    y1: 16.,
                                    y2: f64::from(16 + dy),
                                    color: ink,
                                })
                            });
                        let c = if mono { c.single_ink(ink) } else { c };
                        c.render(area, &mut buf);
                        buf
                    };
                    assert_eq!(
                        draw(true),
                        draw(false),
                        "{start} + {dx} cells, {dy} half rows"
                    );
                }
            }
        }
    }

    #[test]
    fn single_ink_is_identical_to_two_colour_half_blocks() {
        for (w, h) in [(1, 1), (2, 4), (31, 9), (33, 11), (400, 120), (512, 130)] {
            let area = Rect::new(3, 7, w, h);
            for clip in [area, Rect::new(7, 9, 63, 61), Rect::new(0, 0, 1, 1)] {
                let paint = |mono: bool| {
                    let mut buf = Buffer::filled(clip, rstui_core::Cell::new('x'));
                    let color = Color::Blue;
                    let chart = Canvas::default()
                        .marker(Marker::HalfBlock)
                        .background(Style::new().bg(Color::Green))
                        .x_bounds([0., 100.])
                        .y_bounds([0., 100.])
                        .paint(|ctx| {
                            for layer in 0..2 {
                                for x in (0..=usize::from(w)).step_by(2 + layer) {
                                    for y in (0..=2 * usize::from(h)).step_by(1 + x % 3) {
                                        ctx.painter.paint_pixel(x, y, color);
                                    }
                                }
                                ctx.draw(&CanvasLine {
                                    x1: 0.,
                                    y1: 11.,
                                    x2: 100.,
                                    y2: 11.,
                                    color,
                                });
                                ctx.draw(&CanvasLine {
                                    x1: 99.,
                                    y1: 0.,
                                    x2: 0.,
                                    y2: 100.,
                                    color,
                                });
                                ctx.layer();
                            }
                        });
                    let chart = if mono { chart.single_ink(color) } else { chart };
                    chart.render(area, &mut buf);
                    buf
                };
                assert_eq!(paint(true), paint(false));
            }
        }
    }

    #[test]
    fn braille_lines_match_individual_dots_with_overdraw_layers_and_clipping() {
        for (w, h) in [(1, 1), (2, 9), (13, 3), (64, 8), (41, 17), (91, 47)] {
            let area = Rect::new(4, 7, w, h);
            let xmax = usize::from(w) * 2 - 1;
            let ymax = usize::from(h) * 4 - 1;
            for clip in [
                area,
                Rect::new(5, 10, 51, 14),
                Rect::new(0, 0, 8, 12),
                Rect::new(0, 0, 1, 1),
            ] {
                for batch in 0..12 {
                    let draw = |by_line: bool| {
                        let mut buf = Buffer::filled(clip, rstui_core::Cell::new('.'));
                        let mut seed = (batch as u64) + 1;
                        let mut pick = |max: usize| {
                            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                            (seed >> 32) as usize % (max + 1)
                        };
                        Canvas::default()
                            .marker(Marker::Braille)
                            .background(
                                Style::new()
                                    .bg(Color::Blue)
                                    .add_modifier(rstui_core::Modifier::BOLD),
                            )
                            .x_bounds([0., xmax as f64])
                            .y_bounds([0., ymax as f64])
                            .paint(|ctx| {
                                for n in 0..75 {
                                    let (x, y) = (pick(xmax), pick(ymax));
                                    let (x2, y2) = match n % 7 {
                                        0 => (x, y),
                                        1 => (x, pick(ymax)),
                                        2 => (pick(xmax), y),
                                        _ => (pick(xmax), pick(ymax)),
                                    };
                                    let color = Color::Indexed(n % 13);
                                    if by_line {
                                        ctx.draw(&CanvasLine {
                                            x1: x as f64,
                                            y1: (ymax - y) as f64,
                                            x2: x2 as f64,
                                            y2: (ymax - y2) as f64,
                                            color,
                                        });
                                    } else {
                                        raster_line(x, y, x2, y2, |xx, yy| {
                                            ctx.painter.paint_pixel(xx, yy, color)
                                        });
                                    }
                                    if n % 27 == 11 {
                                        ctx.layer();
                                    }
                                    ctx.painter.paint_pixel(x, y, Color::Red);
                                }
                            })
                            .render(area, &mut buf);
                        buf
                    };
                    let (expected, actual) = (draw(false), draw(true));
                    for (i, (a, b)) in expected.cells().iter().zip(actual.cells()).enumerate() {
                        assert_eq!(a, b, "batch {batch}, {area:?} within {clip:?}, cell {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_braille_pattern_uses_screen_order_and_last_write_per_dot() {
        let rect = Rect::new(1, 2, 1, 1);
        for mask in 0..=255u32 {
            let mut buf = Buffer::filled(rect, rstui_core::Cell::new('⣿'));
            Canvas::default()
                .paint(|ctx| {
                    for dot in (0..8).rev() {
                        if mask & (1 << dot) != 0 {
                            ctx.painter.paint_pixel(dot % 2, dot / 2, Color::Red);
                            ctx.painter
                                .paint_pixel(dot % 2, dot / 2, Color::Indexed(dot as u8));
                        }
                    }
                })
                .render(rect, &mut buf);
            let cell = buf.cells()[0];
            if mask == 0 {
                assert_eq!(cell, rstui_core::Cell::new('⣿'));
            } else {
                let mut pattern = 0;
                for i in 0..8 {
                    if mask & (1 << i) != 0 {
                        pattern |= BRAILLE[i / 2][i % 2];
                    }
                }
                assert_eq!(cell.symbol as u32, BRAILLE_BASE + pattern);
                assert_eq!(cell.fg, Color::Indexed(mask.trailing_zeros() as u8));
            }
        }
    }

    #[test]
    fn labels_borrow_ephemeral_sources_survive_spills_and_clip_after_layers() {
        use rstui_core::{Modifier, Span};
        let first = Line::from(vec![
            Span::raw("αβ"),
            Span::styled("🦀z", Style::new().fg(Color::Red)),
        ])
        .style(Style::new().add_modifier(Modifier::BOLD));
        let area = Rect::new(5, 2, 32, 34);
        let mut buf = Buffer::empty(Rect::new(6, 2, 12, 34));
        Canvas::default()
            .x_bounds([0., 31.])
            .y_bounds([0., 33.])
            .marker(Marker::Block)
            .background(Style::new().bg(Color::Blue))
            .paint(|ctx| {
                for idx in 0..34 {
                    let temp = format!("{}  01234567890123456789", idx % 10);
                    ctx.print_str(0., f64::from(idx), &temp);
                }
                ctx.print_line(0., 33., &first);
                ctx.print_runs(
                    3.,
                    33.,
                    [
                        ("α", Style::new().add_modifier(Modifier::ITALIC)),
                        ("β", Style::new().fg(Color::Cyan)),
                    ],
                );
                ctx.print_str(f64::NAN, 0., "never");
                ctx.layer();
                ctx.draw(&CanvasLine {
                    x1: 0.,
                    x2: 31.,
                    y1: 33.,
                    y2: 33.,
                    color: Color::Yellow,
                });
            })
            .render(area, &mut buf);
        let cell = |x| buf.get(Position::new(x, 2)).unwrap();
        assert_eq!(cell(6).symbol, 'β');
        assert_eq!(cell(7).symbol, '🦀');
        assert_eq!(cell(7).fg, Color::Red);
        assert_eq!(cell(7).bg, Color::Blue);
        assert_eq!(cell(8).symbol, 'α');
        assert_eq!(cell(8).fg, Color::Red);
        assert!(cell(8).modifier.contains(Modifier::BOLD));
        assert!(cell(8).modifier.contains(Modifier::ITALIC));
        assert_eq!(cell(9).symbol, 'β');
        assert_eq!(cell(9).fg, Color::Cyan);
        for y in 3..area.bottom() {
            let text: String = buf.row_slice(y, 6..18).iter().map(|c| c.symbol).collect();
            assert_eq!(text, "  0123456789");
        }
    }

    #[test]
    fn later_layers_keep_transparency_and_labels_win_even_in_a_clipped_window() {
        let mut buf = Buffer::empty(Rect::new(10, 0, 4, 1));
        Canvas::default()
            .marker(Marker::HalfBlock)
            .x_bounds([0., 13.])
            .y_bounds([0., 1.])
            .background(Style::new().bg(Color::Magenta))
            .paint(|ctx| {
                for i in 0..10 {
                    ctx.print_str(i as f64, 1., "x");
                }
                ctx.print_str(13., 1., "✓");
                for i in 0..14 {
                    ctx.painter.paint_pixel(i, 0, Color::Green);
                    ctx.painter.paint_pixel(i, 1, Color::Red);
                }
                ctx.layer();
                ctx.painter.paint_pixel(11, 1, Color::Yellow);
                ctx.painter.paint_pixel(11, 0, Color::Blue);
                ctx.painter.paint_pixel(11, 1, Color::Blue);
                ctx.painter.paint_pixel(12, 0, Color::Blue);
            })
            .render(Rect::new(0, 0, 14, 1), &mut buf);
        let row = buf.cells();
        assert_eq!(
            (row[0].symbol, row[0].fg, row[0].bg),
            ('▀', Color::Green, Color::Red)
        );
        assert_eq!(
            (row[1].symbol, row[1].fg, row[1].bg),
            ('█', Color::Blue, Color::Magenta)
        );
        assert_eq!(
            (row[2].symbol, row[2].fg, row[2].bg),
            ('▀', Color::Blue, Color::Magenta)
        );
        assert_eq!(row[3].symbol, '✓');
    }

    #[test]
    fn block_marker_plots_a_point_in_flipped_screen_space() {
        // Data (0,0) is bottom-left; (1,1) is top-right.
        let c = Canvas::default()
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .marker(Marker::Block)
            .paint(|ctx| {
                ctx.draw(&Points {
                    coords: &[(0.0, 0.0), (1.0, 1.0)],
                    color: Color::Red,
                });
            });
        assert_eq!(lines(c, 3, 3), "  █\n   \n█  \n");
    }

    #[test]
    fn a_braille_line_is_gap_free() {
        let c = Canvas::default()
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .marker(Marker::Braille)
            .paint(|ctx| {
                ctx.draw(&CanvasLine {
                    x1: 0.0,
                    y1: 0.0,
                    x2: 1.0,
                    y2: 1.0,
                    color: Color::Green,
                });
            });
        // Every cell on the diagonal carries a Braille glyph (>= U+2800).
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 4));
        c.render(buf.area(), &mut buf);
        let diag = (0..4).all(|i| {
            let g = buf.get(Position::new(i, 3 - i)).unwrap().symbol;
            (g as u32) >= BRAILLE_BASE && (g as u32) <= BRAILLE_BASE + 0xFF
        });
        assert!(diag, "the diagonal should be an unbroken Braille run");
    }

    #[test]
    fn half_block_carries_two_colours_in_one_cell() {
        let c = Canvas::default()
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .marker(Marker::HalfBlock)
            .paint(|ctx| {
                // Top and bottom sub-pixel of the same cell, different colours.
                ctx.draw(&Points {
                    coords: &[(0.0, 1.0)],
                    color: Color::Red,
                });
                ctx.draw(&Points {
                    coords: &[(0.0, 0.0)],
                    color: Color::Blue,
                });
            });
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        c.render(buf.area(), &mut buf);
        let cell = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(cell.symbol, '▀');
        assert_eq!(cell.fg, Color::Red); // top
        assert_eq!(cell.bg, Color::Blue); // bottom
    }

    #[test]
    fn a_block_frames_the_surface_in_the_inner_area() {
        let c = Canvas::default()
            .block(Block::bordered())
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .marker(Marker::Block)
            .paint(|ctx| {
                ctx.draw(&Points {
                    coords: &[(0.0, 0.0)],
                    color: Color::Red,
                });
            });
        assert_eq!(lines(c, 3, 3), "┌─┐\n│█│\n└─┘\n");
    }

    #[test]
    fn a_later_layer_overpaints_an_earlier_cell() {
        let c = Canvas::default()
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .marker(Marker::Block)
            .paint(|ctx| {
                ctx.draw(&Points {
                    coords: &[(0.0, 0.0)],
                    color: Color::Red,
                });
                ctx.layer();
                ctx.draw(&Points {
                    coords: &[(0.0, 0.0)],
                    color: Color::Blue,
                });
            });
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        c.render(buf.area(), &mut buf);
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().fg, Color::Blue);
    }

    #[test]
    fn print_anchors_a_label_at_data_coordinates() {
        let c = Canvas::default()
            .x_bounds([0.0, 10.0])
            .y_bounds([0.0, 10.0])
            .marker(Marker::Block)
            .paint(|ctx| {
                ctx.print(0.0, 10.0, "hi");
            });
        // Top-left in screen space (data y=10 is the top).
        assert_eq!(lines(c, 4, 2), "hi  \n    \n");
    }

    #[test]
    fn out_of_bounds_and_non_finite_points_are_dropped() {
        let c = Canvas::default()
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .marker(Marker::Block)
            .paint(|ctx| {
                ctx.draw(&Points {
                    coords: &[(2.0, 2.0), (f64::NAN, 0.0), (-1.0, 0.5)],
                    color: Color::Red,
                });
            });
        assert_eq!(lines(c, 2, 2), "  \n  \n");
    }

    #[test]
    fn a_zero_span_bound_pins_without_a_panic() {
        let c = Canvas::default()
            .x_bounds([5.0, 5.0])
            .y_bounds([5.0, 5.0])
            .marker(Marker::Block)
            .paint(|ctx| {
                ctx.draw(&Points {
                    coords: &[(5.0, 5.0)],
                    color: Color::Red,
                });
            });
        // Pinned to the bottom-left cell, no divide-by-zero panic.
        assert_eq!(lines(c, 2, 2), "  \n█ \n");
    }

    #[test]
    fn no_painter_just_fills_the_background() {
        let c: Canvas<'_, fn(&mut Context)> = Canvas::default()
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .background(Style::new().bg(Color::Blue));
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 2));
        c.render(buf.area(), &mut buf);
        for y in 0..2 {
            for x in 0..2 {
                assert_eq!(buf.get(Position::new(x, y)).unwrap().bg, Color::Blue);
            }
        }
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        Canvas::default()
            .x_bounds([0.0, 1.0])
            .y_bounds([0.0, 1.0])
            .paint(|ctx| {
                ctx.draw(&Points {
                    coords: &[(0.5, 0.5)],
                    color: Color::Red,
                })
            })
            .render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
    }
}
