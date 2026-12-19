//! [`Funnel`] shows the value at each stage of a process and its conversion
//! rate relative to stage zero. For example, show visits, sign-ups, trials
//! and subscriptions. By default the stages run from top to bottom and
//! the width represents the value. Use [`Funnel::horizontal`] to place the
//! stages side by side with their heights representing the values.
//!
//! # A pure projection, like every other widget
//!
//! `Funnel` owns no state. It is a list of caller-built [`FunnelStage`]s (a
//! label [`Line`] plus a `u64` value); the reducer decides what the stages are
//! (it derives the counts from the model) and the widget only projects them.
//! That keeps it deterministically headless-testable and composes with the Elm
//! `view(&self)` model exactly like [`List`](crate::List) and
//! [`BarChart`](crate::BarChart).
//!
//! # Rounding and clipping
//!
//! Bands are centered to a whole cell with a fractional edge, rounded
//! to the nearest eighth. The first stage sets the scale with a minimum
//! denominator of one. A stage can exceed 100% but its band cannot extend
//! outside the chart. Lower indices take priority when space is limited.
//! [`Funnel::reversed`] changes the direction. [`Funnel::hit_test`] follows
//! the same layout including [`Block`] borders and empty stages.

use crate::widget_data::Items;
use rstui_core::{Buffer, Line, Position, Rect, Style, Widget};

use crate::block::Block;

use crate::bar_fill;
#[cfg(test)]
use crate::bar_fill::HORIZONTAL_EIGHTHS;

/// One stage of a [`Funnel`]: a label [`Line`] and its `u64` value.
///
/// Build the label from anything a [`Line`] is built from (`&str`, `String`,
/// [`Span`](rstui_core::Span), [`Line`], `Vec<Span>`); style it through the
/// [`Line`] it wraps.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FunnelStage<'a> {
    label: Line<'a>,
    value: u64,
}

impl<'a> FunnelStage<'a> {
    /// A funnel stage of magnitude `value` labelled `label` (anything
    /// convertible to a [`Line`]).
    pub fn new(value: u64, label: impl Into<Line<'a>>) -> Self {
        Self {
            label: label.into(),
            value,
        }
    }
}

/// A conversion funnel: vertically stacked, horizontally centred bands with
/// sub-cell precision and an optional framing [`Block`].
///
/// By default, stages are drawn top to bottom, one row each (the rows are split evenly
/// when there is height to spare). Each band's width is its value scaled
/// against the **first** stage's value (the widest band, full content width);
/// a band is centred with one fractional eighth-block boundary cell on its
/// right edge. Each row overlays the stage label and its value, plus — when
/// [`percent`](Self::percent) is set (the default) — its conversion
/// percentage of the first stage. Styling is a base [`Style`] (filling the
/// area) with a [`bar_style`](Self::bar_style) for the band glyphs and a
/// [`label_style`](Self::label_style) for the overlaid text, beneath each
/// label's own [`Line`]/[`Span`](rstui_core::Span) styles.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Position, Rect, Widget};
/// use rstui_widgets::{Funnel, FunnelStage};
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 8, 2));
/// Funnel::new([FunnelStage::new(8, ""), FunnelStage::new(4, "")])
///     .percent(false)
///     .render(buf.area(), &mut buf);
///
/// // The top stage spans the full width; the second is half as wide and
/// // centred, so its row starts with a blank margin.
/// assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, '█');
/// assert_eq!(buf.get(Position::new(7, 0)).unwrap().symbol, '█');
/// assert_eq!(buf.get(Position::new(0, 1)).unwrap().symbol, ' ');
/// assert_eq!(buf.get(Position::new(2, 1)).unwrap().symbol, '█');
/// ```
#[derive(Debug, Clone)]
pub struct Funnel<'a> {
    stages: Items<'a, FunnelStage<'a>>,
    percent: bool,
    reversed: bool,
    horizontal: bool,
    block: Option<Block<'a>>,
    style: Style,
    bar_style: Style,
    label_style: Style,
}

impl Default for Funnel<'_> {
    fn default() -> Self {
        Self {
            stages: Items::default(),
            percent: true,
            horizontal: false,
            reversed: false,
            block: None,
            style: Style::default(),
            bar_style: Style::default(),
            label_style: Style::default(),
        }
    }
}

impl<'a> Funnel<'a> {
    /// A funnel of `stages` (the first stage is the widest band), with the
    /// conversion percentage shown and no frame.
    pub fn new<I>(stages: I) -> Self
    where
        I: IntoIterator<Item = FunnelStage<'a>>,
    {
        Self {
            stages: Items::Owned(stages.into_iter().collect()),
            ..Self::default()
        }
    }

    /// Borrow prepared stages without collecting or cloning them on each draw.
    #[must_use]
    pub fn from_slice(stages: &'a [FunnelStage<'a>]) -> Self {
        Self {
            stages: Items::Borrowed(stages),
            ..Self::default()
        }
    }

    /// Sets whether each row shows its conversion percentage of the first
    /// stage (default `true`).
    #[must_use]
    pub fn percent(mut self, percent: bool) -> Self {
        self.percent = percent;
        self
    }

    /// Frames the funnel in `block`; bands render into
    /// [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`]; it also fills the content area so a background
    /// covers the whole pane.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Sets the [`Style`] the band glyphs are drawn with, over the base.
    #[must_use]
    pub fn bar_style(mut self, style: Style) -> Self {
        self.bar_style = style;
        self
    }

    /// Sets the base [`Style`] for the overlaid label/value text, beneath each
    /// label's own [`Line`]/[`Span`](rstui_core::Span) styles.
    #[must_use]
    pub fn label_style(mut self, style: Style) -> Self {
        self.label_style = style;
        self
    }
}

/// The number of eighths a `value` fills of a `cells`-wide axis against
/// `top` (rounded to the nearest eighth; `top` is already `>= 1`). A `value`
/// above `top` is clamped so the result never exceeds `cells * 8`.
fn eighths(value: u64, top: u64, cells: u16) -> u64 {
    let clamped = u128::from(value.min(top));
    let total = u128::from(cells) * 8;
    ((clamped * total + u128::from(top) / 2) / u128::from(top)) as u64
}

/// Stamps `line` left-to-right from `x0` on row `y`, clipped at `right`, with
/// `base` beneath the line→span cascade. A space advances without stamping so
/// the band shows through the gap (the [`Badge`](crate::Badge) "paint only
/// your own glyphs" reasoning) rather than being blanked.
fn stamp_line(buf: &mut Buffer, line: &Line, base: Style, x0: u16, y: u16, right: u16) {
    let line_base = base.patch(line.style);
    let mut x = x0;
    'line: for span in &line.spans {
        let style = line_base.patch(span.style);
        for ch in span.content.chars() {
            if x >= right {
                break 'line;
            }
            if ch != ' ' {
                buf.set_cell(Position::new(x, y), ch, style);
            }
            x = x.saturating_add(1);
        }
    }
}

/// Stamps a plain `text` run left-to-right from `x0` on row `y`, clipped at
/// `right`, in `style`; a space advances without stamping so the band shows
/// through (same reasoning as [`stamp_line`]).
fn stamp_overlay(buf: &mut Buffer, text: &str, style: Style, x0: u16, y: u16, right: u16) {
    let mut x = x0;
    for ch in text.chars() {
        if x >= right {
            break;
        }
        if ch != ' ' {
            buf.set_cell(Position::new(x, y), ch, style);
        }
        x = x.saturating_add(1);
    }
}

/// A stage occupies one band. Leading stages receive any extra cells. Clip
/// counts before dividing so arbitrary source lengths fit a terminal axis.
#[derive(Clone, Copy)]
struct Bands {
    inner: Rect,
    horizontal: bool,
    reversed: bool,
    count: usize,
}

impl Bands {
    fn extent(self) -> usize {
        usize::from(if self.horizontal {
            self.inner.width
        } else {
            self.inner.height
        })
    }
    fn sizes(self) -> (usize, usize) {
        (self.extent() / self.count, self.extent() % self.count)
    }
    fn index(self, point: Position) -> Option<usize> {
        if self.count == 0 || !self.inner.contains(point) {
            return None;
        }
        let mut cell = usize::from(if self.horizontal {
            point.x - self.inner.x
        } else {
            point.y - self.inner.y
        });
        if self.reversed {
            cell = self.extent() - 1 - cell;
        }
        let (small, extra) = self.sizes();
        let split = extra * (small + 1);
        Some(if cell < split {
            cell / (small + 1)
        } else {
            extra + (cell - split) / small
        })
    }
    fn band(self, index: usize) -> Option<Rect> {
        if index >= self.count {
            return None;
        }
        let (small, extra) = self.sizes();
        let len = small + usize::from(index < extra);
        let start = small * index + index.min(extra);
        let offset = if self.reversed {
            self.extent() - start - len
        } else {
            start
        } as u16;
        let mut area = self.inner;
        if self.horizontal {
            area.x += offset;
            area.width = len as u16;
        } else {
            area.y += offset;
            area.height = len as u16;
        }
        Some(area)
    }
}

impl Funnel<'_> {
    fn bands(&self, area: Rect) -> Bands {
        let mut inner = self.block.as_ref().map_or(area, |b| b.inner(area));
        inner.width = inner.right() - inner.x;
        inner.height = inner.bottom() - inner.y;
        let mut bands = Bands {
            inner,
            horizontal: self.horizontal,
            reversed: self.reversed,
            count: 0,
        };
        if !inner.is_empty() {
            bands.count = self.stages.len().min(bands.extent());
        }
        bands
    }

    /// Place stage zero at the left. Stages occupy adjacent columns,
    /// with heights scaled to the first value. Text remains horizontal.
    #[must_use]
    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }

    /// Start at the bottom, or the right for a horizontal funnel.
    /// Stage zero remains the reference for percentages and band sizes.
    #[must_use]
    pub fn reversed(mut self) -> Self {
        self.reversed = true;
        self
    }

    /// Rectangle of a visible stage including label and empty margins.
    /// Earlier stages take priority if space runs out.
    #[must_use]
    pub fn stage_area(&self, area: Rect, index: usize) -> Option<Rect> {
        self.bands(area).band(index)
    }

    /// Return the source index at a position in the inner plot. Each
    /// stage owns its whole band, including margins and zero values.
    #[must_use]
    pub fn hit_test(&self, area: Rect, point: Position) -> Option<usize> {
        self.bands(area).index(point)
    }
}

impl Widget for Funnel<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let bands = self.bands(area);
        if let Some(b) = self.block {
            b.render(area, buf);
        }
        let visible = bands.inner.intersection(buf.area());
        if visible.is_empty() {
            return;
        }
        buf.set_style(visible, self.style);
        if bands.count == 0 {
            return;
        }
        let a = bands.index(Position::new(visible.x, visible.y)).unwrap();
        let b = bands
            .index(Position::new(visible.right() - 1, visible.bottom() - 1))
            .unwrap();
        let top = self.stages[0].value.max(1);
        let fill = self.style.patch(self.bar_style);
        let text = self.style.patch(self.label_style);
        for i in a.min(b)..=a.max(b) {
            let band = bands.band(i).unwrap();
            let stage = &self.stages[i];
            let span = if bands.horizontal {
                band.height
            } else {
                band.width
            };
            let e = eighths(stage.value, top, span);
            let full = (e / 8) as u16;
            let rem = (e % 8) as u16;
            let margin = (span - full - u16::from(rem != 0)) / 2;
            if bands.horizontal {
                bar_fill::vertical(buf, band, margin, margin + full, rem, fill);
            } else {
                bar_fill::horizontal(buf, band, margin, margin + full, rem, fill);
            }

            let y = band.y + band.height / 2;
            if y < visible.y || y >= visible.bottom() {
                continue;
            }
            let label_w = stage.label.width().min(usize::from(band.width)) as u16;
            // Use a wide product even when the percentage exceeds 100%.
            let pct = if self.percent {
                rstui_core::format_inline!(" {}%", u128::from(stage.value) * 100 / u128::from(top))
            } else {
                rstui_core::format_inline!("")
            };
            let value = rstui_core::format_inline!("{}{pct}", stage.value);
            let label_and_gap = label_w.saturating_add(u16::from(label_w > 0));
            let width = label_and_gap.saturating_add(value.len() as u16);
            let x = band.x + band.width.saturating_sub(width) / 2;
            stamp_line(buf, &stage.label, text, x, y, band.right());
            stamp_overlay(
                buf,
                &value,
                text,
                x.saturating_add(label_and_gap),
                y,
                band.right(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Color, Modifier};

    /// Renders `widget` into a fresh `width`×`height` buffer and returns the
    /// glyphs as one newline-terminated line per row.
    fn lines<W: Widget>(widget: W, width: u16, height: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area(), &mut buf);
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push(buf.get(Position::new(x, y)).unwrap().symbol);
            }
            out.push('\n');
        }
        out
    }

    /// Renders `widget` into a fresh `width`×`height` buffer and hands the
    /// buffer back for per-cell assertions (the value text overlays the
    /// band, so cell checks read more clearly than a clobbered row string).
    fn render_buf<W: Widget>(widget: W, width: u16, height: u16) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area(), &mut buf);
        buf
    }

    fn sym(buf: &Buffer, x: u16, y: u16) -> char {
        buf.get(Position::new(x, y)).unwrap().symbol
    }

    /// `true` if `c` is a band glyph (a full or fractional horizontal block).
    fn is_band(c: char) -> bool {
        c == '█' || HORIZONTAL_EIGHTHS.contains(&c)
    }

    #[test]
    fn each_band_narrows_against_the_first_stage() {
        // top=8 → the first band is full width 8; the second (value 4) is 4
        // cells, centred (margin (8-4)/2 = 2). The value text overlays the
        // band centred, spaces showing the band through.
        let buf = render_buf(
            Funnel::new([FunnelStage::new(8, ""), FunnelStage::new(4, "")]).percent(false),
            8,
            2,
        );
        // Row 0: full band across all eight columns (the '8' overlays x=3).
        for x in 0..8 {
            assert!(is_band(sym(&buf, x, 0)) || sym(&buf, x, 0) == '8');
        }
        // Row 1: a 4-wide band centred in columns 2..6, blank margins.
        assert_eq!(sym(&buf, 0, 1), ' ');
        assert_eq!(sym(&buf, 1, 1), ' ');
        assert!(is_band(sym(&buf, 2, 1)));
        assert!(is_band(sym(&buf, 5, 1)));
        assert_eq!(sym(&buf, 6, 1), ' ');
        assert_eq!(sym(&buf, 7, 1), ' ');
    }

    #[test]
    fn a_fractional_band_uses_a_sub_cell_right_edge() {
        // width 4, top=3. Stage 1 (=top) is full width. Stage 2 value 1 →
        // 1/3 of 4 cells = 1.33 → one full cell + a 3/8 right edge (`▍`),
        // centred (margin (4-2)/2 = 1). The value '1' overlays the full
        // cell, leaving the fractional `▍` cell visible at x=2.
        let buf = render_buf(
            Funnel::new([FunnelStage::new(3, ""), FunnelStage::new(1, "")]).percent(false),
            4,
            2,
        );
        assert_eq!(sym(&buf, 2, 1), '▍');
        assert_eq!(sym(&buf, 0, 1), ' '); // left margin is blank
        assert_eq!(sym(&buf, 3, 1), ' '); // past the fractional edge
    }

    #[test]
    fn an_all_zero_funnel_degenerates_to_no_bands() {
        // The reference floors to 1, but every value is 0 → 0 eighths → no
        // band glyph anywhere; only the '0' value text shows.
        let out = lines(
            Funnel::new([FunnelStage::new(0, ""), FunnelStage::new(0, "")]).percent(false),
            4,
            2,
        );
        assert!(!out.chars().any(is_band), "no band glyph: {out:?}");
        assert!(out.contains('0'));
    }

    #[test]
    fn a_single_stage_spans_the_full_width() {
        // value 42 = top → the band fills the whole width; '42' overlays it.
        let buf = render_buf(Funnel::new([FunnelStage::new(42, "")]).percent(false), 4, 1);
        assert_eq!(sym(&buf, 0, 0), '█');
        assert_eq!(sym(&buf, 3, 0), '█');
        assert_eq!(sym(&buf, 1, 0), '4');
        assert_eq!(sym(&buf, 2, 0), '2');
    }

    #[test]
    fn the_first_stage_is_always_full_even_if_not_the_largest() {
        // The reference is the *first* stage, not the max; a later larger
        // value clamps to the full width (never a panic).
        let buf = render_buf(
            Funnel::new([FunnelStage::new(4, ""), FunnelStage::new(99, "")]).percent(false),
            4,
            2,
        );
        for x in 0..4 {
            assert!(is_band(sym(&buf, x, 0)) || sym(&buf, x, 0).is_ascii_digit());
            assert!(is_band(sym(&buf, x, 1)) || sym(&buf, x, 1).is_ascii_digit());
        }
        // The clamped second stage is still full width (its edges are band).
        assert_eq!(sym(&buf, 0, 1), '█');
        assert_eq!(sym(&buf, 3, 1), '█');
    }

    #[test]
    fn the_label_value_and_percentage_overlay_the_band() {
        // Default percent=true. top=100. Stage A: label "A", value "100",
        // pct " 100%" → text "A 100 100%" centred (text_w=10, tx=1).
        let buf = render_buf(
            Funnel::new([FunnelStage::new(100, "A"), FunnelStage::new(50, "B")]),
            12,
            2,
        );
        assert_eq!(sym(&buf, 1, 0), 'A');
        assert_eq!(sym(&buf, 3, 0), '1');
        assert_eq!(sym(&buf, 4, 0), '0');
        assert_eq!(sym(&buf, 5, 0), '0');
        assert_eq!(sym(&buf, 10, 0), '%');
        // Stage B: "B", "50", " 50%" → "B 50 50%" centred (text_w=8, tx=2).
        assert_eq!(sym(&buf, 2, 1), 'B');
        assert_eq!(sym(&buf, 4, 1), '5');
        assert_eq!(sym(&buf, 5, 1), '0');
        assert_eq!(sym(&buf, 7, 1), '5');
        assert_eq!(sym(&buf, 9, 1), '%');
    }

    #[test]
    fn percent_false_drops_the_percentage() {
        let out = lines(
            Funnel::new([FunnelStage::new(100, "A")]).percent(false),
            12,
            1,
        );
        assert!(out.contains('A'));
        assert!(out.contains('1') && out.contains('0'));
        assert!(!out.contains('%'));
    }

    #[test]
    fn rows_spread_across_a_tall_area() {
        // 2 stages, 4 rows → 2 rows each; each band fills its 2-row group so
        // they stack into the funnel silhouette (the value overlays the
        // group's middle row, x=0).
        let buf = render_buf(
            Funnel::new([FunnelStage::new(8, ""), FunnelStage::new(8, "")]).percent(false),
            2,
            4,
        );
        for y in 0..4 {
            // Column 1 is always band (the value '8' only ever lands at x=0).
            assert_eq!(sym(&buf, 1, y), '█', "row {y} col 1");
        }
        assert_eq!(sym(&buf, 0, 1), '8'); // first band's value, middle row
        assert_eq!(sym(&buf, 0, 3), '8'); // second band's value, middle row
    }

    #[test]
    fn a_block_frames_the_funnel_in_the_inner_area() {
        // 5×3 → inner 3×1; the full band fills it, '8' overlays the centre.
        let f = Funnel::new([FunnelStage::new(8, "")])
            .percent(false)
            .block(Block::bordered());
        assert_eq!(lines(f, 5, 3), "┌───┐\n│█8█│\n└───┘\n");
    }

    #[test]
    fn a_block_too_small_for_an_inner_area_draws_no_bands() {
        let f = Funnel::new([FunnelStage::new(8, "x")]).block(Block::bordered());
        assert_eq!(lines(f, 2, 2), "┌┐\n└┘\n");
    }

    #[test]
    fn no_stages_with_a_block_still_renders_the_block() {
        let f = Funnel::new(Vec::<FunnelStage>::new()).block(Block::bordered());
        assert_eq!(lines(f, 3, 3), "┌─┐\n│ │\n└─┘\n");
    }

    #[test]
    fn style_cascades_base_then_bar_and_label_styles() {
        let f = Funnel::new([FunnelStage::new(8, "L")])
            .percent(false)
            .style(Style::new().bg(Color::Blue))
            .bar_style(Style::new().fg(Color::Green))
            .label_style(Style::new().add_modifier(Modifier::BOLD));
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        f.render(buf.area(), &mut buf);

        // A band cell not under the text keeps the bar fg over the base bg.
        let band = buf.get(Position::new(3, 0)).unwrap();
        assert_eq!(band.symbol, '█');
        assert_eq!(band.fg, Color::Green);
        assert_eq!(band.bg, Color::Blue);

        // The label glyph cascades base + label_style over the band.
        let l = buf
            .cells()
            .iter()
            .find(|c| c.symbol == 'L')
            .expect("the label is drawn");
        assert!(l.modifier.contains(Modifier::BOLD));
        assert_eq!(l.bg, Color::Blue);
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        Funnel::new([FunnelStage::new(5, "x")]).render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
    }

    #[test]
    fn a_tiny_area_clips_without_panicking() {
        // More stages than rows → the tail clips; must not panic.
        let f = Funnel::new([
            FunnelStage::new(9, "a"),
            FunnelStage::new(5, "b"),
            FunnelStage::new(1, "c"),
        ]);
        let _ = lines(f, 1, 1);
        let f = Funnel::new([FunnelStage::new(4, "a")]).block(Block::bordered());
        let _ = lines(f, 1, 1);
    }

    #[test]
    fn every_position_belongs_to_its_rendered_stage_in_both_directions() {
        let data = [
            FunnelStage::new(10, "A"),
            FunnelStage::new(7, "B"),
            FunnelStage::new(3, "C"),
            FunnelStage::new(0, "D"),
        ];
        for horizontal in [false, true] {
            for reverse in [false, true] {
                for dimension in 0..20 {
                    let area = if horizontal {
                        Rect::new(7, 9, dimension, 14)
                    } else {
                        Rect::new(7, 9, 30, dimension)
                    };
                    let mut plot = Funnel::from_slice(&data)
                        .block(Block::bordered())
                        .percent(false);
                    if horizontal {
                        plot = plot.horizontal()
                    }
                    if reverse {
                        plot = plot.reversed()
                    }
                    let mut buf = Buffer::empty(Rect::new(5, 8, 36, 25));
                    plot.clone().render(area, &mut buf);
                    let inner = Block::bordered().inner(area);
                    let extent = if horizontal {
                        inner.width
                    } else {
                        inner.height
                    };
                    let mut occupied = 0;
                    for n in 0..=data.len() {
                        let Some(band) = plot.stage_area(area, n) else {
                            assert!(n >= data.len().min(usize::from(extent)) || inner.is_empty());
                            continue;
                        };
                        occupied += band.area();
                        let label = char::from(b'A' + n as u8);
                        let y = band.y + band.height / 2;
                        assert!(
                            buf.row_slice(y, band.x..band.right())
                                .iter()
                                .any(|cell| cell.symbol == label)
                        );
                        for y in band.y..band.bottom() {
                            for x in band.x..band.right() {
                                assert_eq!(plot.hit_test(area, Position::new(x, y)), Some(n));
                            }
                        }
                    }
                    assert_eq!(occupied, inner.area());
                    assert_eq!(plot.hit_test(area, Position::new(area.x, area.y)), None);
                    if !inner.is_empty() {
                        let start = if reverse {
                            Position::new(inner.right() - 1, inner.bottom() - 1)
                        } else {
                            Position::new(inner.x, inner.y)
                        };
                        assert_eq!(plot.hit_test(area, start), Some(0));
                    }
                }
            }
        }
    }

    #[test]
    fn percentage_uses_the_full_integer_range_and_long_labels_stay_clipped() {
        let data = [
            FunnelStage::new(u64::MAX, "First"),
            FunnelStage::new(u64::MAX / 2, "Second"),
        ];
        let rendered = lines(Funnel::from_slice(&data), 60, 2);
        assert!(rendered.contains("100%"));
        assert!(rendered.contains("49%"));
        let label = "z".repeat(65_536);
        assert_eq!(
            lines(Funnel::new([FunnelStage::new(1, label)]), 5, 1),
            "zzzzz\n"
        );
    }

    #[test]
    fn horizontal_stages_keep_a_fractional_top_edge() {
        let data = [FunnelStage::new(8, ""), FunnelStage::new(3, "")];
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 4));
        Funnel::from_slice(&data)
            .horizontal()
            .render(buf.area(), &mut buf);
        assert_eq!(buf.get(Position::new(10, 1)).unwrap().symbol, '▄');
        assert_eq!(buf.get(Position::new(10, 3)).unwrap().symbol, ' ');
    }
}
