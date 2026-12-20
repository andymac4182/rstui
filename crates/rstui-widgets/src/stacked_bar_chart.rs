//! [`StackedBarChart`] — multi-series labelled bars, **stacked** or
//! **grouped**, horizontal or vertical, the composition-comparison primitive a
//! dashboard pins when one bar per category is not enough (revenue by region
//! split by product, latency by endpoint split by percentile bucket, error
//! budget burn by service).
//!
//! # A pure projection, like every other widget
//!
//! `StackedBarChart` owns no state. It is a list of caller-built
//! [`StackedBar`]s (a label [`Line`] plus a `Vec` of `(value, Color)`
//! segments) and an optional ceiling; the reducer decides what the categories
//! and series are and the widget only projects them. That keeps it
//! deterministically headless-testable and composes with the Elm
//! `view(&self)` model exactly like [`List`](crate::List) and
//! [`BarChart`](crate::BarChart) — it is the deliberately-deferred additive
//! [`BarChart`](crate::BarChart) called out in that widget's docs, shipped as
//! its own type rather than smuggled in as a mode.
//!
//! # Sub-cell precision, reusing the [`BarChart`](crate::BarChart) idea
//!
//! Each segment's end rarely lands on a whole cell, so — exactly like
//! [`BarChart`](crate::BarChart) and [`Gauge`](crate::Gauge) — the boundary
//! cell is drawn with the eighth-block glyph nearest the true fraction (the
//! *vertical* ramp `▁…█` for vertical bars, the *horizontal* ramp `▏…█` for
//! horizontal ones), not rounded to a whole cell. Each glyph is one Unicode
//! scalar, so it maps 1:1 onto a [`Cell`](rstui_core::Buffer) with no grapheme
//! machinery — the same reasoning the gauge ramp and [`Block`] borders use. In
//! [`StackMode::Stacked`] segments accumulate along the bar axis, each in its
//! own [`Color`]; in [`StackMode::Grouped`] the segments are adjacent thin
//! sub-bars sharing the category slot, the classic clustered chart.
//!
//! # Total, never a panic
//!
//! Per the [`Gauge`](crate::Gauge) rule a pure projection is *total*: an empty
//! area, no bars, a bar with no segments, an all-zero series (an empty chart),
//! a stack sum above the ceiling (clamped), and an area too narrow/short for
//! the bars or labels are all safe clips/no-ops — never a panic; the scale
//! ceiling never drops below `1` so there is no division by zero. An optional
//! framing [`Block`] follows the container-widget convention.

use crate::widget_data::Items;
use rstui_core::{Buffer, Color, Line, Position, Rect, Style, Widget};

use crate::block::Block;
use crate::{
    bar_chart::{BarChartDirection, BarHit},
    bar_fill,
};

/// How a [`StackedBarChart`]'s segments share a category slot.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StackMode {
    /// Segments **accumulate** along the bar axis, each drawn in its own
    /// colour on top of the previous (the default — a composition bar).
    #[default]
    Stacked,
    /// Segments are **adjacent thin sub-bars** within the category slot (a
    /// clustered/grouped chart), each scaled independently.
    Grouped,
}

/// One category of a [`StackedBarChart`]: a label [`Line`] and its ordered
/// `(value, `[`Color`]`)` segments (bottom/left first).
///
/// Build the label from anything a [`Line`] is built from (`&str`, `String`,
/// [`Span`](rstui_core::Span), [`Line`], `Vec<Span>`); style it through the
/// [`Line`] it wraps. Each segment carries its own [`Color`] so a stack reads
/// as distinct bands.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StackedBar<'a> {
    /// The category's label.
    pub label: Line<'a>,
    /// The ordered segments: `(value, colour)`, the first at the bar's
    /// baseline (bottom for vertical, left for horizontal).
    pub segments: Vec<(u64, Color)>,
}

impl<'a> StackedBar<'a> {
    /// A category labelled `label` with ordered `(value, colour)` `segments`
    /// (the first at the bar's baseline).
    pub fn new(label: impl Into<Line<'a>>, segments: Vec<(u64, Color)>) -> Self {
        Self {
            label: label.into(),
            segments,
        }
    }
}

/// A row/column of multi-series labelled bars — stacked or grouped — with
/// sub-cell precision and an optional framing [`Block`].
///
/// Bars are placed in [`bar_width`](Self::bar_width)-wide slots separated by
/// [`bar_gap`](Self::bar_gap). In [`StackMode::Stacked`] each bar's segments
/// accumulate and the scale is the per-bar segment **sum** against
/// [`max`](Self::max) (the largest sum when unset); in
/// [`StackMode::Grouped`] each segment is an independent thin sub-bar scaled
/// against the largest single segment when unset. Styling is a base
/// [`Style`] (filling the area) with each segment's own [`Color`] for its
/// band and a [`label_style`](Self::label_style) beneath each label's own
/// [`Line`]/[`Span`](rstui_core::Span) styles.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Color, Position, Rect, Widget};
/// use rstui_widgets::{StackedBar, StackedBarChart};
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 1, 5));
/// StackedBarChart::new([StackedBar::new(
///     "a",
///     vec![(2, Color::Red), (2, Color::Blue)],
/// )])
/// .max(Some(4))
/// .bar_gap(0)
/// .render(buf.area(), &mut buf);
///
/// // 4 bar rows + 1 label row; the stack fills all four, the lower half red.
/// assert_eq!(buf.get(Position::new(0, 4)).unwrap().symbol, 'a'); // label
/// assert_eq!(buf.get(Position::new(0, 3)).unwrap().fg, Color::Red);
/// assert_eq!(buf.get(Position::new(0, 0)).unwrap().fg, Color::Blue);
/// ```
#[derive(Debug, Clone)]
pub struct StackedBarChart<'a> {
    bars: Items<'a, StackedBar<'a>>,
    mode: StackMode,
    direction: BarChartDirection,
    max: Option<u64>,
    bar_width: u16,
    bar_gap: u16,
    block: Option<Block<'a>>,
    style: Style,
    label_style: Style,
}

impl Default for StackedBarChart<'_> {
    fn default() -> Self {
        Self {
            bars: Items::default(),
            mode: StackMode::Stacked,
            direction: BarChartDirection::Vertical,
            max: None,
            // One-cell bars with a one-cell gap: the sensible default that
            // never visually merges adjacent categories (BarChart's reasoning).
            bar_width: 1,
            bar_gap: 1,
            block: None,
            style: Style::default(),
            label_style: Style::default(),
        }
    }
}

impl<'a> StackedBarChart<'a> {
    /// A vertical, stacked chart of `bars`, auto-scaled, with one-cell bars and
    /// gaps and no frame.
    pub fn new<I>(bars: I) -> Self
    where
        I: IntoIterator<Item = StackedBar<'a>>,
    {
        Self {
            bars: Items::Owned(bars.into_iter().collect()),
            ..Self::default()
        }
    }

    /// Borrow prepared bars without collecting or cloning them on each draw.
    #[must_use]
    pub fn from_slice(bars: &'a [StackedBar<'a>]) -> Self {
        Self {
            bars: Items::Borrowed(bars),
            ..Self::default()
        }
    }

    /// Sets whether segments stack or are grouped into adjacent sub-bars.
    #[must_use]
    pub fn mode(mut self, mode: StackMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets whether bars grow up (vertical) or right (horizontal).
    #[must_use]
    pub fn direction(mut self, direction: BarChartDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Sets the value mapped to a full-length bar, or `None` to auto-scale.
    ///
    /// Stacked auto-scales to the largest per-bar segment **sum**; grouped to
    /// the largest single segment. A value above the ceiling is clamped (never
    /// a panic — the [`Gauge`](crate::Gauge) totality rule).
    #[must_use]
    pub fn max(mut self, max: Option<u64>) -> Self {
        self.max = max;
        self
    }

    /// Sets the thickness of each category slot (columns when vertical, rows
    /// when horizontal). Clamped to at least `1` at render time.
    #[must_use]
    pub fn bar_width(mut self, bar_width: u16) -> Self {
        self.bar_width = bar_width;
        self
    }

    /// Sets the blank gap between adjacent category slots (default `1`).
    #[must_use]
    pub fn bar_gap(mut self, bar_gap: u16) -> Self {
        self.bar_gap = bar_gap;
        self
    }

    /// Frames the chart in `block`; bars render into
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

    /// Sets the base [`Style`] for labels, beneath each label's own
    /// [`Line`]/[`Span`](rstui_core::Span) styles.
    #[must_use]
    pub fn label_style(mut self, style: Style) -> Self {
        self.label_style = style;
        self
    }
}

impl StackedBarChart<'_> {
    fn bands(&self, inner: Rect) -> bar_fill::Bands {
        bar_fill::Bands::new(
            inner,
            self.direction,
            self.bar_width,
            self.bar_gap,
            self.bars.iter().map(|bar| bar.label.width()),
        )
    }

    fn ceiling(&self) -> u128 {
        self.max
            .map(u128::from)
            .or_else(|| match self.mode {
                StackMode::Stacked => self
                    .bars
                    .iter()
                    .map(|b| {
                        b.segments
                            .iter()
                            .map(|&(count, _)| u128::from(count))
                            .sum::<u128>()
                    })
                    .max(),
                StackMode::Grouped => self
                    .bars
                    .iter()
                    .flat_map(|b| b.segments.iter().map(|s| u128::from(s.0)))
                    .max(),
            })
            .unwrap_or_default()
            .max(1)
    }

    /// Return the label or the segment that painted this cell. At a
    /// fractional stack boundary, the last visible color owns the cell.
    /// Padding within a label slot selects its category. Borders, gaps
    /// and unfilled bar cells return `None`.
    #[must_use]
    pub fn hit_test(&self, area: Rect, point: Position) -> Option<BarHit> {
        let inner = crate::chart_math::inner(area, self.block.as_ref());
        let (index, band) = self.bands(inner).at(point)?;
        let bar = self.bars.get(index)?;
        if band.is_label(point) {
            return Some(BarHit::Label(index));
        }
        let mut found = None;
        visit(
            self.mode,
            band,
            bar,
            self.ceiling(),
            |piece, lo, hi, segment, _| {
                if piece.covers(point, lo, hi) {
                    found = Some(BarHit::Segment {
                        bar: index,
                        segment,
                    });
                }
            },
        );
        found
    }
}

// Each segment and its range in eighths, in paint order. A sub-cell
// boundary may affect the same terminal cell as the next segment.
fn visit(
    mode: StackMode,
    band: bar_fill::Band,
    bar: &StackedBar<'_>,
    ceiling: u128,
    mut draw: impl FnMut(bar_fill::Band, u64, u64, usize, Color),
) {
    match mode {
        StackMode::Stacked => {
            let mut acc = 0u128;
            let mut lo = 0;
            for (i, &(value, color)) in bar.segments.iter().enumerate() {
                acc += u128::from(value);
                let hi = band.eighths(acc, ceiling);
                if hi > lo {
                    draw(band, lo, hi, i, color);
                    lo = hi;
                }
                if acc >= ceiling {
                    break;
                }
            }
        }
        StackMode::Grouped => {
            for (i, &(value, color)) in bar.segments.iter().enumerate() {
                let Some(piece) = band.member(i, bar.segments.len()) else {
                    break;
                };
                let hi = band.eighths(value, ceiling);
                if hi > 0 {
                    draw(piece, 0, hi, i, color);
                }
            }
        }
    }
}

impl Widget for StackedBarChart<'_> {
    fn render(mut self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let inner = crate::chart_math::inner(area, self.block.as_ref());
        if let Some(b) = self.block.take() {
            b.render(area, buf);
        }
        if inner.intersection(buf.area()).is_empty() {
            return;
        }
        buf.set_style(inner, self.style);
        if self.bars.is_empty() {
            return;
        }

        let bands = self.bands(inner);
        let ceiling = self.ceiling();
        let labels = self.style.patch(self.label_style);
        for (index, bar) in self.bars.iter().enumerate() {
            let Some(band) = bands.band(index) else {
                break;
            };
            visit(self.mode, band, bar, ceiling, |piece, lo, hi, _, color| {
                piece.paint(buf, lo, hi, self.style.fg(color));
            });
            band.label(buf, &bar.label, labels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Modifier, Span};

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

    #[test]
    fn stacked_vertical_segments_accumulate_up_the_bar() {
        let chart = StackedBarChart::new([StackedBar::new(
            "a",
            vec![(2, Color::Red), (2, Color::Blue)],
        )])
        .max(Some(4))
        .bar_gap(0);
        // 4 bar rows + label row. Sum 4 → full bar; lower 2 red, upper 2 blue.
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 5));
        chart.render(buf.area(), &mut buf);
        assert_eq!(buf.get(Position::new(0, 4)).unwrap().symbol, 'a');
        for y in 0..2 {
            assert_eq!(buf.get(Position::new(0, y)).unwrap().fg, Color::Blue);
        }
        for y in 2..4 {
            assert_eq!(buf.get(Position::new(0, y)).unwrap().fg, Color::Red);
        }
        assert_eq!(buf.get(Position::new(0, 3)).unwrap().symbol, '█');
    }

    #[test]
    fn stacked_auto_scales_to_the_largest_segment_sum() {
        let chart = StackedBarChart::new([
            StackedBar::new("a", vec![(1, Color::Red), (1, Color::Blue)]),
            StackedBar::new("b", vec![(2, Color::Red), (2, Color::Blue)]),
        ])
        .bar_gap(0);
        // Largest sum = 4 (b). b full (4 rows), a half (2 rows).
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 5));
        chart.render(buf.area(), &mut buf);
        // b column full to the top.
        assert_eq!(buf.get(Position::new(1, 0)).unwrap().symbol, '█');
        // a column only the bottom half is filled.
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, ' ');
        assert_eq!(buf.get(Position::new(0, 3)).unwrap().symbol, '█');
        assert_eq!(buf.get(Position::new(0, 4)).unwrap().symbol, 'a');
    }

    #[test]
    fn a_fractional_segment_uses_a_sub_cell_glyph() {
        // One segment value 1, ceiling 2, 1 bar row → 0.5 row → ▄.
        let chart =
            StackedBarChart::new([StackedBar::new("x", vec![(1, Color::Red)])]).max(Some(2));
        assert_eq!(lines(chart, 1, 2), "▄\nx\n");
    }

    #[test]
    fn grouped_segments_are_adjacent_sub_bars() {
        let chart = StackedBarChart::new([StackedBar::new(
            "ab",
            vec![(4, Color::Red), (2, Color::Blue)],
        )])
        .mode(StackMode::Grouped)
        .max(Some(4))
        .bar_width(2)
        .bar_gap(0);
        // 4 bar rows + label. Slot width 2 → two 1-wide sub-bars: red 4/4
        // (full), blue 2/4 (half).
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 5));
        chart.render(buf.area(), &mut buf);
        // Sub-bar 0 (red) full height.
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().fg, Color::Red);
        assert_eq!(buf.get(Position::new(0, 3)).unwrap().symbol, '█');
        // Sub-bar 1 (blue) half height: top empty, bottom filled.
        assert_eq!(buf.get(Position::new(1, 0)).unwrap().symbol, ' ');
        assert_eq!(buf.get(Position::new(1, 3)).unwrap().fg, Color::Blue);
    }

    #[test]
    fn grouped_auto_scales_to_the_largest_single_segment() {
        let chart = StackedBarChart::new([StackedBar::new(
            "ab",
            vec![(8, Color::Red), (4, Color::Blue)],
        )])
        .mode(StackMode::Grouped)
        .bar_width(2)
        .bar_gap(0);
        // Largest single = 8. Two bar rows: red full, blue half.
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 3));
        chart.render(buf.area(), &mut buf);
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, '█');
        assert_eq!(buf.get(Position::new(1, 0)).unwrap().symbol, ' ');
        assert_eq!(buf.get(Position::new(1, 1)).unwrap().symbol, '█');
    }

    #[test]
    fn horizontal_stacked_grows_rightward_with_a_left_label_column() {
        let chart = StackedBarChart::new([StackedBar::new(
            "a",
            vec![(2, Color::Red), (2, Color::Blue)],
        )])
        .direction(BarChartDirection::Horizontal)
        .max(Some(4))
        .bar_gap(0);
        // label_w = min(1, 6/2) = 1; 5-col bar. Sum 4 over ceiling 4 → 5 cols
        // full; first ~2.5 red, rest blue.
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 1));
        chart.render(buf.area(), &mut buf);
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 'a');
        assert_eq!(buf.get(Position::new(1, 0)).unwrap().fg, Color::Red);
        assert_eq!(buf.get(Position::new(5, 0)).unwrap().fg, Color::Blue);
    }

    #[test]
    fn a_stack_sum_above_the_ceiling_clamps_to_a_full_bar() {
        let chart = StackedBarChart::new([StackedBar::new(
            "x",
            vec![(999, Color::Red), (999, Color::Blue)],
        )])
        .max(Some(8))
        .bar_gap(0);
        // First segment alone clamps the bar to full; nothing panics.
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 2));
        chart.render(buf.area(), &mut buf);
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, '█');
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().fg, Color::Red);
    }

    #[test]
    fn an_all_zero_series_draws_no_bars() {
        let chart = StackedBarChart::new([
            StackedBar::new("a", vec![(0, Color::Red)]),
            StackedBar::new("b", vec![(0, Color::Blue)]),
        ])
        .bar_gap(0);
        assert_eq!(lines(chart, 2, 2), "  \nab\n");
    }

    #[test]
    fn a_bar_with_no_segments_is_just_its_label() {
        let chart = StackedBarChart::new([StackedBar::new("a", Vec::new())]).bar_gap(0);
        assert_eq!(lines(chart, 1, 2), " \na\n");
    }

    #[test]
    fn the_bar_gap_separates_categories() {
        let chart = StackedBarChart::new([
            StackedBar::new("a", vec![(4, Color::Red)]),
            StackedBar::new("b", vec![(4, Color::Red)]),
        ])
        .max(Some(4))
        .bar_gap(1);
        assert_eq!(lines(chart, 3, 2), "█ █\na b\n");
    }

    #[test]
    fn a_block_frames_the_chart_in_the_inner_area() {
        let chart = StackedBarChart::new([StackedBar::new("x", vec![(4, Color::Red)])])
            .max(Some(4))
            .block(Block::bordered());
        // inner 1×1 → only the bar row fits (no label row), one full block.
        assert_eq!(lines(chart, 3, 3), "┌─┐\n│█│\n└─┘\n");
    }

    #[test]
    fn no_bars_with_a_block_still_renders_the_block() {
        let chart = StackedBarChart::new(Vec::<StackedBar>::new()).block(Block::bordered());
        assert_eq!(lines(chart, 3, 3), "┌─┐\n│ │\n└─┘\n");
    }

    #[test]
    fn style_cascades_base_then_label_style_and_segment_colour() {
        let bar = StackedBar::new(
            Line::from(Span::styled("L", Style::new().fg(Color::Yellow))),
            vec![(4, Color::Green)],
        );
        let chart = StackedBarChart::new([bar])
            .max(Some(4))
            .bar_gap(0)
            .style(Style::new().bg(Color::Blue))
            .label_style(Style::new().add_modifier(Modifier::BOLD));
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 2));
        chart.render(buf.area(), &mut buf);

        let g = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(g.symbol, '█');
        assert_eq!(g.fg, Color::Green); // the segment's own colour
        assert_eq!(g.bg, Color::Blue); // base fill cascades

        let l = buf.get(Position::new(0, 1)).unwrap();
        assert_eq!(l.symbol, 'L');
        assert_eq!(l.fg, Color::Yellow); // span fg wins
        assert!(l.modifier.contains(Modifier::BOLD)); // label_style cascades
        assert_eq!(l.bg, Color::Blue);
    }

    #[test]
    fn a_narrow_area_clips_the_bars() {
        let chart = StackedBarChart::new([
            StackedBar::new("a", vec![(4, Color::Red)]),
            StackedBar::new("b", vec![(4, Color::Red)]),
            StackedBar::new("c", vec![(4, Color::Red)]),
        ])
        .max(Some(4))
        .bar_gap(0);
        // Width 2 fits only a, b; c is clipped, no panic.
        assert_eq!(lines(chart, 2, 2), "██\nab\n");
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        StackedBarChart::new([StackedBar::new("x", vec![(5, Color::Red)])])
            .render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
    }
}
