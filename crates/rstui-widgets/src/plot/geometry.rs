//! Plot coordinates shared by painting, hit testing and linked selections.
use super::PlotScale;
use rstui_core::{Position, Rect};

/// Project data to terminal cells and invert visible cells back into data.
/// X increases rightwards and Y upwards, unless a domain is reversed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotArea {
    /// Cell bounds after reserving space for labels and axes.
    pub rect: Rect,
    /// Horizontal scale.
    pub x: PlotScale,
    /// Vertical scale.
    pub y: PlotScale,
}
impl PlotArea {
    /// Use a rectangle with no additional margins.
    #[must_use]
    pub fn new(rect: Rect, x: PlotScale, y: PlotScale) -> Self {
        Self { rect, x, y }
    }
    /// Column at a visible data value.
    #[must_use]
    pub fn column(self, x: f64) -> Option<u16> {
        let width = self.rect.width.checked_sub(1)?;
        Some(
            self.rect
                .x
                .saturating_add((self.x.fraction(x)? * f64::from(width)).round() as u16),
        )
    }
    /// Row at a visible data value.
    #[must_use]
    pub fn row(self, y: f64) -> Option<u16> {
        let height = self.rect.height.checked_sub(1)?;
        Some(
            self.rect
                .y
                .saturating_add(((1. - self.y.fraction(y)?) * f64::from(height)).round() as u16),
        )
    }
    /// Cell nearest a visible point.
    #[must_use]
    pub fn position(self, x: f64, y: f64) -> Option<Position> {
        Some(Position::new(self.column(x)?, self.row(y)?))
    }
    /// Value under a cell. A one-cell dimension reads the center of the domain.
    #[must_use]
    pub fn value_at(self, pos: Position) -> Option<(f64, f64)> {
        if !self.rect.contains(pos) {
            return None;
        }
        let unit = |offset: u16, len: u16| {
            if len == 1 {
                0.5
            } else {
                f64::from(offset) / f64::from(len - 1)
            }
        };
        Some((
            self.x.value(unit(pos.x - self.rect.x, self.rect.width))?,
            self.y
                .value(1. - unit(pos.y - self.rect.y, self.rect.height))?,
        ))
    }
    /// A grid of facets sharing both scales. Boundaries are proportional
    /// so odd terminal sizes cover every cell exactly once.
    #[must_use]
    pub fn facet(self, row: u16, col: u16, rows: u16, cols: u16) -> Option<Self> {
        if row >= rows || col >= cols {
            return None;
        }
        let start = |i: u16, n: u16, w: u16| (u32::from(i) * u32::from(w) / u32::from(n)) as u16;
        let x = start(col, cols, self.rect.width);
        let y = start(row, rows, self.rect.height);
        let w = start(col + 1, cols, self.rect.width) - x;
        let h = start(row + 1, rows, self.rect.height) - y;
        Some(Self {
            rect: Rect::new(
                self.rect.x.saturating_add(x),
                self.rect.y.saturating_add(y),
                w,
                h,
            ),
            ..self
        })
    }
    /// Inset in data coordinates, clipped to the parent. Values outside
    /// either scale's mathematical domain have no projection.
    #[must_use]
    pub fn inset(self, x: [f64; 2], y: [f64; 2]) -> Option<Rect> {
        let (left, right) = range(
            self.x.project(x[0])?,
            self.x.project(x[1])?,
            self.rect.width,
        )?;
        let (top, bottom) = range(
            1. - self.y.project(y[0])?,
            1. - self.y.project(y[1])?,
            self.rect.height,
        )?;
        Some(Rect::new(
            self.rect.x.saturating_add(left),
            self.rect.y.saturating_add(top),
            right - left + 1,
            bottom - top + 1,
        ))
    }
}
#[inline]
pub(super) fn range(a: f64, b: f64, len: u16) -> Option<(u16, u16)> {
    let last = f64::from(len.checked_sub(1)?);
    let lo = a.min(b).max(0.);
    let hi = a.max(b).min(1.);
    (lo <= hi).then(|| ((lo * last).round() as u16, (hi * last).round() as u16))
}
