//! Polar projections and borrowed mark layers sharing the same scales.
use super::{PlotScale, PlotTick, Sunburst, marks::draw_line};
use rstui_core::{Buffer, Position, Rect, Style, Widget};
use std::f64::consts::TAU;

/// A clockwise radial projection, adjusted for terminal cells that are
/// twice as high as they are wide. Obtain it with [`PolarPlot::layout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PolarArea {
    rect: Rect,
    cx: f64,
    cy: f64,
    radius: f64,
    hole: f64,
    start: f64,
    sweep: f64,
    angle: PlotScale,
    radial: PlotScale,
}
impl PolarArea {
    /// Bounding cells, including the empty corners around the disk.
    #[must_use]
    pub fn rect(self) -> Rect {
        self.rect
    }
    /// Project a pair of values. Out-of-domain samples break a line.
    #[must_use]
    pub fn position(self, angle: f64, radius: f64) -> Option<Position> {
        if self.rect.is_empty() {
            return None;
        }
        Some(self.point(self.angle.fraction(angle)?, self.radial.fraction(radius)?))
    }

    fn point(self, a: f64, r: f64) -> Position {
        let (sin, cos) = ((self.start + a * self.sweep) * TAU).sin_cos();
        let distance = self.radius * (self.hole + r * (1. - self.hole));
        Position::new(
            (self.cx + sin * distance).round() as u16,
            (self.cy - cos * distance * 0.5).round() as u16,
        )
    }

    pub(super) fn fractions(self, pos: Position) -> Option<(f64, f64)> {
        if !self.rect.contains(pos) || self.radius == 0. {
            return None;
        }
        let x = f64::from(pos.x) - self.cx;
        let y = (self.cy - f64::from(pos.y)) * 2.;
        let r = (x * x + y * y).sqrt() / self.radius;
        if r < self.hole || r > 1. {
            return None;
        }
        let t = if r == 0. {
            0.
        } else {
            let turn = x.atan2(y) / TAU;
            let delta = (turn - self.start) * self.sweep.signum();
            let offset = delta.rem_euclid(1.);
            let offset = if offset >= 1. - 2. * f64::EPSILON {
                0.
            } else {
                offset
            };
            if offset > self.sweep.abs() + f64::EPSILON {
                return None;
            }
            (offset / self.sweep.abs()).min(1.)
        };
        Some((t, (r - self.hole) / (1. - self.hole)))
    }

    /// Values at the center of a cell. Returns `None` for the hole, for
    /// an empty disk or outside the sweep. The start of a complete turn
    /// and the center of the disk resolve to the first angular value.
    #[must_use]
    pub fn value_at(self, pos: Position) -> Option<(f64, f64)> {
        let (a, r) = self.fractions(pos)?;
        Some((self.angle.value(a)?, self.radial.value(r)?))
    }

    fn arc(self, buf: &mut Buffer, range: [f64; 2], r: f64, ch: char, style: Style) {
        let len = self.radius
            * (self.hole + r * (1. - self.hole))
            * TAU
            * ((range[1] - range[0]) * self.sweep).abs();
        // Limit path length to the number of terminal cells on the arc.
        let steps = (len.ceil() as usize).max(1);
        let mut p = self.point(range[0], r);
        for i in 1..=steps {
            let a = if i == steps {
                range[1]
            } else {
                range[0] + (range[1] - range[0]) * i as f64 / steps as f64
            };
            let q = self.point(a, r);
            if p != q || steps == 1 {
                draw_line(buf, p, q, ch, style);
            }
            p = q;
        }
    }
}

/// Borrowed mark in (angle, radius) data coordinates.
#[derive(Debug, Clone, Copy)]
pub enum PolarMark<'a> {
    /// Independent observations.
    Points(&'a [(f64, f64)]),
    /// Adjacent observations connected by straight segments. Repeat
    /// the first point at the end for a closed polygon.
    Line(&'a [(f64, f64)]),
    /// One spoke per observation, connected to the specified baseline.
    Spokes(&'a [(f64, f64)], f64),
    /// Part of a ring between two angular values at a fixed radius.
    Arc([f64; 2], f64),
    /// A centered label clipped to the chart.
    Label(f64, f64, &'a str),
    /// A prepared radial hierarchy. The layer style highlights the
    /// optional selected ID.
    Sunburst(&'a Sunburst, Option<u64>),
}

/// A mark and its ink. Layers paint in order.
#[derive(Debug, Clone, Copy)]
pub struct PolarLayer<'a> {
    mark: PolarMark<'a>,
    style: Style,
    symbol: char,
}
impl<'a> PolarLayer<'a> {
    /// Assign a style to a mark.
    #[must_use]
    pub const fn new(mark: PolarMark<'a>, style: Style) -> Self {
        Self {
            mark,
            style,
            symbol: if matches!(mark, PolarMark::Points(_)) {
                '●'
            } else {
                '•'
            },
        }
    }
    /// Glyph for points or lines.
    #[must_use]
    pub const fn symbol(mut self, ch: char) -> Self {
        self.symbol = ch;
        self
    }
    fn paint(self, area: PolarArea, buf: &mut Buffer) {
        let Self {
            mark,
            style,
            symbol,
        } = self;
        match mark {
            PolarMark::Points(points) | PolarMark::Line(points) => {
                let mut last = None;
                for &(a, r) in points {
                    let next = area.position(a, r);
                    if let Some(q) = next {
                        if let Some(p) = last {
                            draw_line(buf, p, q, symbol, style);
                        } else {
                            buf.set_cell(q, symbol, style);
                        }
                    }
                    if matches!(mark, PolarMark::Line(_)) {
                        last = next;
                    }
                }
            }
            PolarMark::Spokes(points, base) => {
                let Some(origin) = area.radial.fraction(base) else {
                    return;
                };
                for &(a, r) in points {
                    if let (Some(t), Some(f)) = (area.angle.fraction(a), area.radial.fraction(r)) {
                        draw_line(buf, area.point(t, origin), area.point(t, f), symbol, style);
                    }
                }
            }
            PolarMark::Arc([start, end], value) => {
                if let (Some(a), Some(b), Some(r)) = (
                    area.angle.fraction(start),
                    area.angle.fraction(end),
                    area.radial.fraction(value),
                ) {
                    area.arc(buf, [a, b], r, symbol, style);
                }
            }
            PolarMark::Label(a, r, text) => {
                if let Some(p) = area.position(a, r) {
                    label(buf, area.rect, p, text, style);
                }
            }
            PolarMark::Sunburst(tree, focus) => tree.paint(area, buf, focus, style),
        }
    }
}

fn label(buf: &mut Buffer, area: Rect, p: Position, text: &str, style: Style) {
    let w = text.chars().take(usize::from(area.width)).count() as u16;
    let x =
        p.x.saturating_sub(w / 2)
            .clamp(area.x, area.right().saturating_sub(w).max(area.x));
    crate::stamp_label(buf, text, style, x, p.y, area.right());
}

/// Polar layers sharing angular and radial scales. Angles start at twelve
/// o'clock and increase clockwise. Domains can be reversed independently.
#[derive(Debug, Clone, Copy)]
pub struct PolarPlot<'a> {
    angle: PlotScale,
    radial: PlotScale,
    start: f64,
    sweep: f64,
    hole: f64,
    layers: &'a [PolarLayer<'a>],
    aticks: &'a [PlotTick<'a>],
    rticks: &'a [PlotTick<'a>],
    axis_style: Style,
    grid_style: Style,
}
impl<'a> PolarPlot<'a> {
    /// Full turn with no hole, ticks or layers.
    #[must_use]
    pub const fn new(angle: PlotScale, radial: PlotScale) -> Self {
        Self {
            angle,
            radial,
            start: 0.,
            sweep: 1.,
            hole: 0.,
            layers: &[],
            aticks: &[],
            rticks: &[],
            axis_style: Style::new(),
            grid_style: Style::new(),
        }
    }
    /// Rotate and optionally shorten the angular span, in turns. A
    /// negative span runs counterclockwise. Ignore non-finite arguments
    /// or a zero span. Spans above one full turn clamp to one turn.
    #[must_use]
    pub fn sweep(mut self, start: f64, span: f64) -> Self {
        if start.is_finite() && span.is_finite() && span != 0. {
            self.start = start.rem_euclid(1.);
            self.sweep = span.clamp(-1., 1.);
        }
        self
    }
    /// Reserve the center of the circle, as a fraction of the radius.
    /// Ignore fractions outside [0, 1).
    #[must_use]
    pub fn hole(mut self, fraction: f64) -> Self {
        if (0.0..1.0).contains(&fraction) {
            self.hole = fraction;
        }
        self
    }
    /// Labeled spokes and rings. Pass empty labels for grid lines alone.
    #[must_use]
    pub fn ticks(mut self, angles: &'a [PlotTick<'a>], radii: &'a [PlotTick<'a>]) -> Self {
        self.aticks = angles;
        self.rticks = radii;
        self
    }
    /// Text and grid styles.
    #[must_use]
    pub const fn styles(mut self, labels: Style, grid: Style) -> Self {
        self.axis_style = labels;
        self.grid_style = grid;
        self
    }
    /// Marks drawn over the grid and below the tick labels.
    #[must_use]
    pub const fn layers(mut self, layers: &'a [PolarLayer<'a>]) -> Self {
        self.layers = layers;
        self
    }
    /// Project points, prepare a hierarchy or interpret mouse events.
    #[must_use]
    pub fn layout(self, rect: Rect) -> PolarArea {
        let width = f64::from(rect.width.saturating_sub(1));
        let height = f64::from(rect.height.saturating_sub(1));
        PolarArea {
            rect,
            cx: f64::from(rect.x) + width * 0.5,
            cy: f64::from(rect.y) + height * 0.5,
            radius: (width * 0.5).min(height),
            hole: self.hole,
            start: self.start,
            sweep: self.sweep,
            angle: self.angle,
            radial: self.radial,
        }
    }
}
impl Widget for PolarPlot<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let plot = self.layout(area);
        for tick in self.rticks {
            if let Some(r) = self.radial.fraction(tick.value) {
                plot.arc(buf, [0., 1.], r, '·', self.grid_style);
            }
        }
        for tick in self.aticks {
            if let Some(a) = self.angle.fraction(tick.value) {
                draw_line(
                    buf,
                    plot.point(a, 0.),
                    plot.point(a, 1.),
                    '·',
                    self.grid_style,
                );
            }
        }
        for &layer in self.layers {
            layer.paint(plot, buf);
        }
        for tick in self.rticks {
            if let Some(r) = self.radial.fraction(tick.value) {
                label(buf, area, plot.point(0., r), tick.label, self.axis_style);
            }
        }
        for tick in self.aticks {
            if let Some(a) = self.angle.fraction(tick.value) {
                label(buf, area, plot.point(a, 1.), tick.label, self.axis_style);
            }
        }
    }
}
