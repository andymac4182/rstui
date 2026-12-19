//! Layered terminal plots. Prepare data in the reducer. Borrow layers
//! in the view or pass an iterator to [`Plot::render_layers`].
//!
//! ```
//! use rstui_core::{Buffer, Color, Rect, Style, Widget};
//! use rstui_widgets::{Plot, PlotLayer, PlotMark, PlotScale};
//! let points = [(0., 13.), (1., 21.), (2., 8.)];
//! let layers = [
//!     PlotLayer::new(PlotMark::Area(&points, 0.), Style::new().fg(Color::Blue)),
//!     PlotLayer::new(PlotMark::Line(&points), Style::new().fg(Color::Cyan)),
//! ];
//! let plot = Plot::new(PlotScale::linear(0., 2.), PlotScale::linear(0., 24.))
//!     .layers(&layers);
//! let mut buf = Buffer::empty(Rect::new(0,0,60,12));
//! let peak = plot.layout(buf.area()).position(1., 21.).unwrap();
//! plot.render(buf.area(), &mut buf);
//! assert_eq!(buf.get(peak).unwrap().symbol, '•');
//! ```

mod cloud;
mod cursor;
mod field;
mod force;
mod geo;
mod geometry;
mod legend;
mod marks;
mod mesh;
mod polar;
mod region;
mod scale;
mod series;
mod sunburst;
mod transform;

pub use cloud::{Dodge, DotLayout, PlotDot};
pub use cursor::{CrosshairStyle, PlotCursor};
pub use field::{FieldBand, FieldMode, PlotField};
pub use force::{ForceError, ForceLayout};
pub use geo::MapProjection;
pub use geometry::PlotArea;
pub use legend::{LegendAction, LegendItem, PlotLegend};
pub use marks::{BandPoint, PlotLayer, PlotMark, PlotVector};
pub use mesh::PlotMesh;
pub use polar::{PolarArea, PolarLayer, PolarMark, PolarPlot};
pub use scale::{PlotScale, ScaleKind};
pub use series::{PlotSample, SampleError, SampledLine, TimeSeries};
pub use sunburst::{SunError, SunNode, Sunburst};
pub use transform::{AreaMode, AreaStack, StackError, TrendLine};

use rstui_core::{Buffer, Position, Rect, Style, Widget};

/// A data-space tick with a preformatted label.
#[derive(Debug, Clone, Copy)]
pub struct PlotTick<'a> {
    /// Position in data coordinates.
    pub value: f64,
    /// Text for this tick. Keep it short in small facets.
    pub label: &'a str,
}
impl<'a> PlotTick<'a> {
    /// Create a custom tick.
    #[must_use]
    pub const fn new(value: f64, label: &'a str) -> Self {
        Self { value, label }
    }
}

/// An overlay of borrowed marks sharing scales and axes. Paint order is
/// layer order. Use [`Self::layout`] to convert between data and cells.
#[derive(Debug, Clone, Copy)]
pub struct Plot<'a> {
    x: PlotScale,
    y: PlotScale,
    layers: &'a [PlotLayer<'a>],
    xticks: &'a [PlotTick<'a>],
    yticks: &'a [PlotTick<'a>],
    axes: bool,
    axis_style: Style,
    grid: Option<Style>,
    style: Style,
}
impl<'a> Plot<'a> {
    /// A plot with labeled axes. Set domains once in the reducer to
    /// keep the same projection across multiple frames or panes.
    #[must_use]
    pub const fn new(x: PlotScale, y: PlotScale) -> Self {
        Self {
            x,
            y,
            layers: &[],
            xticks: &[],
            yticks: &[],
            axes: true,
            axis_style: Style::new(),
            grid: None,
            style: Style::new(),
        }
    }
    /// Retained layers. Constructing an array on the stack works too.
    #[must_use]
    pub fn layers(mut self, layers: &'a [PlotLayer<'a>]) -> Self {
        self.layers = layers;
        self
    }
    /// Hide axes for insets or sparklines.
    #[must_use]
    pub fn axes(mut self, show: bool) -> Self {
        self.axes = show;
        self
    }
    /// Use preformatted ticks in screen order (X left to right, Y top
    /// to bottom). Empty slices use default endpoint labels.
    #[must_use]
    pub fn ticks(mut self, x: &'a [PlotTick<'a>], y: &'a [PlotTick<'a>]) -> Self {
        self.xticks = x;
        self.yticks = y;
        self
    }
    /// Show grid lines below the data at labeled ticks.
    #[must_use]
    pub fn grid(mut self, style: Style) -> Self {
        self.grid = Some(style);
        self
    }
    /// Style the plotting surface and axes.
    #[must_use]
    pub fn styles(mut self, base: Style, axis: Style) -> Self {
        self.style = base;
        self.axis_style = axis;
        self
    }

    fn endpoints(scale: PlotScale) -> [f64; 2] {
        let [a, b] = scale.domain();
        if scale.kind() == ScaleKind::Category {
            [a.ceil(), b.floor()]
        } else {
            [a, b]
        }
    }

    /// Exact content projection, including the current tick gutter.
    /// Very small rectangles omit axes to preserve at least one data cell.
    #[must_use]
    pub fn layout(&self, area: Rect) -> PlotArea {
        if !self.axes || area.width < 3 || area.height < 2 {
            return PlotArea::new(area, self.x, self.y);
        }
        let max = usize::from(area.width - 2);
        let labels = if self.yticks.is_empty() {
            Self::endpoints(self.y)
                .into_iter()
                .map(|v| self.y.label(v).len())
                .max()
                .unwrap_or(0)
                .min(max)
        } else {
            self.yticks
                .iter()
                .filter(|tick| self.y.fraction(tick.value).is_some())
                .map(|t| t.label.chars().take(max).count())
                .max()
                .unwrap_or(0)
        };
        let gutter = labels as u16 + 1;
        PlotArea::new(
            Rect::new(
                area.x + gutter,
                area.y,
                area.width - gutter,
                area.height - 1,
            ),
            self.x,
            self.y,
        )
    }

    fn draw_axes(&self, area: Rect, plot: PlotArea, buf: &mut Buffer) {
        let r = plot.rect;
        if r.x == area.x {
            return;
        }
        let left = r.x - 1;
        let bottom = r.bottom();
        let ink = self.style.patch(self.axis_style);
        buf.paint_region(Rect::new(left, r.y, 1, r.height), '│', ink);
        buf.paint_region(Rect::new(r.x, bottom, r.width, 1), '─', ink);
        buf.set_cell(Position::new(left, bottom), '└', ink);

        let mut prior = None;
        let mut ytick = |value: f64, label: &str| {
            let Some(y) = plot.row(value) else {
                return;
            };
            if prior == Some(y) {
                return;
            }
            prior = Some(y);
            if let Some(style) = self.grid {
                buf.paint_region(Rect::new(r.x, y, r.width, 1), '┄', style);
            }
            let width = label.chars().take(usize::from(left - area.x)).count() as u16;
            crate::stamp_label(buf, label, ink, left - width, y, left);
            buf.set_cell(Position::new(left, y), '┤', ink);
        };
        if self.yticks.is_empty() {
            for value in Self::endpoints(self.y).into_iter().rev() {
                ytick(value, &self.y.label(value));
            }
        } else {
            for tick in self.yticks {
                ytick(tick.value, tick.label);
            }
        }
        let mut next = r.x;
        let mut xtick = |value: f64, label: &str| {
            let Some(x) = plot.column(value) else {
                return;
            };
            if let Some(style) = self.grid {
                buf.paint_region(Rect::new(x, r.y, 1, r.height), '┆', style);
            }
            let width = label.chars().take(usize::from(r.width)).count() as u16;
            let start = x.saturating_sub(width / 2).max(r.x).min(r.right() - width);
            if start >= next {
                crate::stamp_label(buf, label, ink, start, bottom, r.right());
                next = start.saturating_add(width).saturating_add(1);
            }
        };
        if self.xticks.is_empty() {
            for value in Self::endpoints(self.x) {
                xtick(value, &self.x.label(value));
            }
        } else {
            for tick in self.xticks {
                xtick(tick.value, tick.label);
            }
        }
    }
    /// Render a streaming projection of the model instead of stored layers.
    /// The iterator is consumed once. No series vector is collected.
    pub fn render_layers<'b>(
        &self,
        area: Rect,
        buf: &mut Buffer,
        layers: impl IntoIterator<Item = PlotLayer<'b>>,
    ) {
        if area.is_empty() {
            return;
        }
        let plot = self.layout(area);
        buf.set_style(area, self.style);
        self.draw_axes(area, plot, buf);
        for layer in layers {
            plot.paint(buf, layer);
        }
    }
}

impl Widget for Plot<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.render_layers(area, buf, self.layers.iter().copied());
    }
}

#[cfg(test)]
mod polar_tests;
#[cfg(test)]
mod tests;
