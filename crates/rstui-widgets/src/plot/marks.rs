//! Composable plot marks. All data is borrowed for a single draw.
use super::{PlotArea, geometry::range};
use rstui_core::{Buffer, Position, Rect, Style};

/// Two vertical bounds at the same X. Bounds may cross.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandPoint {
    /// Data coordinate shared by the boundaries.
    pub x: f64,
    /// First boundary.
    pub low: f64,
    /// Second boundary.
    pub high: f64,
}
impl BandPoint {
    /// A point in a ribbon, stacked area or error interval.
    #[must_use]
    pub const fn new(x: f64, low: f64, high: f64) -> Self {
        Self { x, low, high }
    }
}

/// A data-space segment, with the optional arrow pointing toward `end`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotVector {
    /// Tail of the segment.
    pub start: (f64, f64),
    /// Head of the segment.
    pub end: (f64, f64),
}
impl PlotVector {
    /// Create a segment between two data points.
    #[must_use]
    pub const fn new(start: (f64, f64), end: (f64, f64)) -> Self {
        Self { start, end }
    }
    /// Create a vector from an origin and a displacement.
    #[must_use]
    pub fn offset(origin: (f64, f64), delta: (f64, f64)) -> Self {
        Self::new(origin, (origin.0 + delta.0, origin.1 + delta.1))
    }
    fn head(a: Position, b: Position) -> char {
        let dx = i32::from(b.x) - i32::from(a.x);
        let dy = 2 * (i32::from(b.y) - i32::from(a.y));
        if dx == 0 && dy == 0 {
            return '•';
        }
        if dx.abs() >= 2 * dy.abs() {
            return if dx > 0 { '→' } else { '←' };
        }
        if dy.abs() >= 2 * dx.abs() {
            return if dy > 0 { '↓' } else { '↑' };
        }
        match (dx > 0, dy > 0) {
            (true, true) => '↘',
            (true, false) => '↗',
            (false, true) => '↙',
            (false, false) => '↖',
        }
    }
}

/// Data geometry for one [`PlotLayer`]. Lines and areas follow slice order.
/// Non-finite coordinates and invalid log values break the path.
#[derive(Debug, Clone, Copy)]
pub enum PlotMark<'a> {
    /// Join adjacent points, including segments crossing the viewport.
    Line(&'a [(f64, f64)]),
    /// Paint only sample locations.
    Points(&'a [(f64, f64)]),
    /// Variable-radius or collision-resolved points from the same projection.
    Dots(&'a super::DotLayout),
    /// A scalar field of values, densities or hexagonal bin counts.
    Field(&'a super::PlotField),
    /// Nearest-site borders for a projected set of observations.
    Voronoi(&'a super::PlotMesh),
    /// Edges from the most recent triangulation of those sites.
    Delaunay(&'a super::PlotMesh),
    /// Independent clipped segments, e.g. edges in a graph.
    Segments(&'a [PlotVector]),
    /// Segments with directional arrowheads. A clipped head has no arrow.
    Arrows(&'a [PlotVector]),
    /// One density ridge. Y is `baseline + gain * observation`.
    Ridge(&'a [(f64, f64)], f64, f64),
    /// Fill to a data-space baseline. Use a positive baseline on log axes.
    Area(&'a [(f64, f64)], f64),
    /// Fill between interpolated lower and upper bounds at each column.
    Band(&'a [BandPoint]),
    /// Vertical intervals with one-cell end caps.
    ErrorBars(&'a [BandPoint]),
    /// Rectangular intervals, with a full bar width in X data units.
    Bars(&'a [BandPoint], f64),
    /// A vertical rule at this X.
    RuleX(f64),
    /// A horizontal rule at this Y.
    RuleY(f64),
    /// Style an inclusive data rectangle while retaining earlier glyphs.
    Region([f64; 2], [f64; 2]),
    /// Text beginning at the projected point, clipped at the plot edge.
    Label(f64, f64, &'a str),
}

/// One styled mark. Paint successive layers from back to front.
#[derive(Debug, Clone, Copy)]
pub struct PlotLayer<'a> {
    /// Borrowed geometry.
    pub mark: PlotMark<'a>,
    /// Glyph for line, point, rule and fill marks.
    pub symbol: char,
    /// Patch applied to painted cells.
    pub style: Style,
}
impl<'a> PlotLayer<'a> {
    /// A mark with its default symbol and the supplied style.
    #[must_use]
    pub fn new(mark: PlotMark<'a>, style: Style) -> Self {
        let symbol = match mark {
            PlotMark::Line(_) | PlotMark::Points(_) => '•',
            PlotMark::RuleX(_) | PlotMark::ErrorBars(_) => '│',
            PlotMark::RuleY(_) => '─',
            PlotMark::Area(..) | PlotMark::Band(_) | PlotMark::Ridge(..) => '░',
            PlotMark::Segments(_) | PlotMark::Arrows(_) => '·',
            _ => '█',
        };
        Self {
            mark,
            symbol,
            style,
        }
    }
    /// Override the default mark glyph.
    #[must_use]
    pub fn symbol(mut self, symbol: char) -> Self {
        self.symbol = symbol;
        self
    }
}

impl PlotArea {
    /// Paint one layer, also useful for custom facets and annotations.
    pub fn paint(self, buf: &mut Buffer, layer: PlotLayer<'_>) {
        let rect = self.rect;
        if rect.is_empty() {
            return;
        }
        let PlotLayer {
            mark,
            symbol,
            style,
        } = layer;
        match mark {
            PlotMark::RuleX(x) => {
                if let Some(col) = self.column(x) {
                    buf.paint_region(Rect::new(col, rect.y, 1, rect.height), symbol, style);
                }
            }
            PlotMark::RuleY(y) => {
                if let Some(row) = self.row(y) {
                    buf.paint_region(Rect::new(rect.x, row, rect.width, 1), symbol, style);
                }
            }
            PlotMark::Region(x, y) => {
                if let Some(area) = self.inset(x, y) {
                    buf.set_style(area, style);
                }
            }
            PlotMark::Label(x, y, text) => {
                if let Some(p) = self.position(x, y) {
                    crate::stamp_label(buf, text, style, p.x, p.y, rect.right());
                }
            }
            PlotMark::Voronoi(mesh) | PlotMark::Delaunay(mesh) => mesh.paint(
                self,
                buf,
                matches!(mark, PlotMark::Delaunay(_)),
                symbol,
                style,
            ),
            PlotMark::Field(field) => field.paint(self, buf, style),
            PlotMark::Dots(layout) => layout.paint(self, buf, symbol, style),
            PlotMark::Segments(segments) | PlotMark::Arrows(segments) => {
                let project = |(x, y)| self.x.project(x).zip(self.y.project(y));
                for line in segments {
                    let (Some(a), Some(b)) = (project(line.start), project(line.end)) else {
                        continue;
                    };
                    let Some((p, q)) = self.clip(a, b) else {
                        continue;
                    };
                    draw_line(buf, p, q, symbol, style);
                    if matches!(mark, PlotMark::Arrows(_))
                        && (0.0..=1.0).contains(&b.0)
                        && (0.0..=1.0).contains(&b.1)
                    {
                        buf.set_cell(q, PlotVector::head(p, q), style);
                    }
                }
            }
            PlotMark::Ridge(points, base, gain) => self.ribbon(
                buf,
                points
                    .iter()
                    .map(|&(x, v)| BandPoint::new(x, base, base + gain * v)),
                symbol,
                style,
            ),
            PlotMark::Points(points) => {
                for &(x, y) in points {
                    if let Some(pos) = self.position(x, y) {
                        buf.set_cell(pos, symbol, style);
                    }
                }
            }
            PlotMark::Line(points) => {
                let mut last = None;
                let mut painted = None;
                for &(x, y) in points {
                    let Some(b) = self.x.project(x).zip(self.y.project(y)) else {
                        last = None;
                        painted = None;
                        continue;
                    };
                    let prev = last.replace(b);
                    if (0.0..=1.0).contains(&b.0) && (0.0..=1.0).contains(&b.1) {
                        let q = Position::new(
                            rect.x + (b.0 * f64::from(rect.width - 1)).round() as u16,
                            rect.y + ((1. - b.1) * f64::from(rect.height - 1)).round() as u16,
                        );
                        if let Some(p) = painted.replace(q) {
                            // A dense series often shares one cell across many points.
                            if p != q {
                                draw_line(buf, p, q, symbol, style);
                            }
                            continue;
                        }
                        if prev.is_none() {
                            buf.set_cell(q, symbol, style);
                            continue;
                        }
                    } else {
                        painted = None;
                    }
                    if let Some((p, q)) = prev.and_then(|a| self.clip(a, b)) {
                        draw_line(buf, p, q, symbol, style);
                    }
                }
            }
            PlotMark::Area(points, zero) => self.ribbon(
                buf,
                points.iter().map(|&(x, y)| BandPoint::new(x, zero, y)),
                symbol,
                style,
            ),
            PlotMark::Band(band) => self.ribbon(buf, band.iter().copied(), symbol, style),
            PlotMark::Bars(points, width) => {
                if !width.is_finite() || width < 0. {
                    return;
                }
                for &p in points {
                    if let Some(area) =
                        self.inset([p.x - width * 0.5, p.x + width * 0.5], [p.low, p.high])
                    {
                        buf.paint_region(area, symbol, style);
                    }
                }
            }
            PlotMark::ErrorBars(points) => {
                for &p in points {
                    if let Some(area) = self.inset([p.x, p.x], [p.low, p.high]) {
                        buf.paint_region(area, symbol, style);
                        for value in [p.low, p.high] {
                            if let Some(y) = self.row(value) {
                                let left = area.x.saturating_sub(1).max(rect.x);
                                let right = area.x.saturating_add(2).min(rect.right());
                                buf.paint_region(Rect::new(left, y, right - left, 1), '─', style);
                            }
                        }
                    }
                }
            }
        }
    }

    // Clip the normalized segment to the unit square before stepping
    // integer cells. Even extremely distant points cost at most a viewport.
    pub(super) fn clip(self, a: (f64, f64), b: (f64, f64)) -> Option<(Position, Position)> {
        let mut lo = 0_f64;
        let mut hi = 1_f64;
        for (start, end) in [(a.0, b.0), (a.1, b.1)] {
            if start.max(end) < 0. || start.min(end) > 1. {
                return None;
            }
            let span = end - start;
            if !span.is_finite() {
                return None;
            }
            if span != 0. && (start.min(end) < 0. || start.max(end) > 1.) {
                let zero = -start / span;
                let one = (1. - start) / span;
                lo = lo.max(zero.min(one));
                hi = hi.min(zero.max(one));
                if lo > hi {
                    return None;
                }
            }
        }
        let r = self.rect;
        let cell = |t: f64| {
            let x = (a.0 + t * (b.0 - a.0)).clamp(0., 1.);
            let y = (a.1 + t * (b.1 - a.1)).clamp(0., 1.);
            Position::new(
                r.x + (x * f64::from(r.width - 1)).round() as u16,
                r.y + ((1. - y) * f64::from(r.height - 1)).round() as u16,
            )
        };
        Some((cell(lo), cell(hi)))
    }

    fn ribbon(
        self,
        buf: &mut Buffer,
        points: impl Iterator<Item = BandPoint>,
        symbol: char,
        style: Style,
    ) {
        let r = self.rect;
        let last = f64::from(r.width - 1);
        let mut previous: Option<(BandPoint, Option<u16>)> = None;
        // Adjacent observations commonly cover the same column. Union
        // overlapping row runs before touching the buffer. Keep disjoint
        // spans separate so an input gap never invents a filled row.
        // Keep the exact projected bounds until the column is complete.
        // Overlapping spans have overlapping rounded row ranges under the
        // same monotonic transform, even with reversed axes. This clips
        // and rounds only once per run of dense samples.
        let mut pending: Option<(u16, f64, f64)> = None;
        let mut paint = |(col, low, high): (u16, f64, f64)| {
            if let Some((top, bottom)) = range(1. - low, 1. - high, r.height) {
                buf.paint_region(
                    Rect::new(r.x + col, r.y + top, 1, bottom - top + 1),
                    symbol,
                    style,
                );
            }
        };
        let mut fill = |col: u16, first: f64, second: f64| {
            let low = first.min(second);
            let high = first.max(second);
            if let Some((x, a, b)) = pending.as_mut() {
                if *x == col && *a <= high && low <= *b {
                    *a = a.min(low);
                    *b = b.max(high);
                    return;
                }
                paint((*x, *a, *b));
            }
            pending = Some((col, low, high));
        };
        let center = |col: u16| {
            if r.width == 1 {
                0.5
            } else {
                f64::from(col) / last
            }
        };
        let interpolate = |a: BandPoint, b: BandPoint, at: f64| {
            let t = ((at - a.x) / (b.x - a.x)).clamp(0., 1.);
            (a.low * (1. - t) + b.low * t, a.high * (1. - t) + b.high * t)
        };
        for p in points {
            let (Some(x), Some(low), Some(high)) = (
                self.x.project(p.x),
                self.y.project(p.low),
                self.y.project(p.high),
            ) else {
                previous = None;
                continue;
            };
            let b = BandPoint::new(x, low, high);
            // Dense streams have several samples per column. A visible
            // endpoint is both the end of this segment and the beginning
            // of the next one. Round it once, before clipping any crossing.
            let column = (0.0..=1.0).contains(&x).then(|| (x * last).round() as u16);
            let Some((a, start)) = previous.replace((b, column)) else {
                if let Some(col) = column {
                    fill(col, low, high);
                }
                continue;
            };
            let (left, right) = if let (Some(p), Some(q)) = (start, column) {
                if p == q && x != a.x {
                    // A sample pair can cover only this column. Keep
                    // the crossing when the endpoints straddle its
                    // center, even for disconnected bands.
                    let at = center(p);
                    if (a.x < at && x > at) || (a.x > at && x < at) {
                        let (lo, hi) = interpolate(a, b, at);
                        fill(p, lo, hi);
                    }
                    fill(q, low, high);
                    continue;
                }
                (p.min(q), p.max(q))
            } else if let Some(range) = range(a.x, b.x, r.width) {
                range
            } else {
                continue;
            };
            let dx = b.x - a.x;
            if !dx.is_finite() {
                continue;
            }
            if dx == 0. {
                fill(
                    left,
                    a.low.min(a.high).min(low.min(high)),
                    a.low.max(a.high).max(low.max(high)),
                );
                continue;
            }
            for col in left..=right {
                let at = center(col);
                // Both endpoints are emitted separately, including peaks
                // that fall between terminal columns.
                if at <= a.x.min(b.x) || at >= a.x.max(b.x) {
                    continue;
                }
                let (lo, hi) = interpolate(a, b, at);
                fill(col, lo, hi);
            }
            // A sub-cell peak may sit between column centers.
            if let Some(col) = column {
                fill(col, low, high);
            }
        }
        if let Some(run) = pending {
            paint(run);
        }
    }
}

pub(super) fn draw_line(
    buf: &mut Buffer,
    from: Position,
    to: Position,
    symbol: char,
    style: Style,
) {
    if from == to {
        buf.set_cell(from, symbol, style);
        return;
    }
    if from.x == to.x || from.y == to.y {
        buf.paint_region(
            Rect::new(
                from.x.min(to.x),
                from.y.min(to.y),
                from.x.abs_diff(to.x).saturating_add(1),
                from.y.abs_diff(to.y).saturating_add(1),
            ),
            symbol,
            style,
        );
        return;
    }
    let dx = u32::from(from.x.abs_diff(to.x));
    let dy = u32::from(from.y.abs_diff(to.y));
    if dx >= 2 * dy {
        // A shallow Bresenham line advances one row after column k when
        // floor((k*dy + dx/2) / dx) changes. Invert this expression to
        // paint a full run with one clip and one damage update. Count from
        // the starting endpoint so half-cell ties keep their direction.
        let x = |i: u32| {
            if from.x < to.x {
                from.x + i as u16
            } else {
                from.x - i as u16
            }
        };
        let mut first = 0;
        for row in 0..=dy {
            let y = if from.y < to.y {
                from.y + row as u16
            } else {
                from.y - row as u16
            };
            let end = if row == dy {
                dx + 1
            } else {
                ((row + 1) * dx - dx / 2).div_ceil(dy)
            };
            let (a, b) = (x(first), x(end - 1));
            let cells = buf.row_slice_mut(y, a.min(b)..a.max(b).saturating_add(1));
            rstui_core::Cell::paint_slice(cells, symbol, style);
            first = end;
        }
        return;
    }
    line_cells(from, to, |pos| buf.set_cell(pos, symbol, style));
}

pub(super) fn line_cells(from: Position, to: Position, mut paint: impl FnMut(Position)) {
    let (mut x, mut y) = (i32::from(from.x), i32::from(from.y));
    let (x1, y1) = (i32::from(to.x), i32::from(to.y));
    let dx = (x1 - x).abs();
    let dy = -(y1 - y).abs();
    let sx = (x1 - x).signum();
    let sy = (y1 - y).signum();
    let mut error = dx + dy;
    loop {
        paint(Position::new(x as u16, y as u16));
        if x == x1 && y == y1 {
            break;
        }
        let e = error * 2;
        if e >= dy {
            error += dy;
            x += sx;
        }
        if e <= dx {
            error += dx;
            y += sy;
        }
    }
}
