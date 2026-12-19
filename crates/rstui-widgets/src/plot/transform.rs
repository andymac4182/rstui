//! Reusable chart transforms. Run these when data changes, outside the view.
use super::BandPoint;

/// Vertical units for a stack. Each sign accumulates away from zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaMode {
    /// Preserve measurement units.
    Value,
    /// Normalize the positive and negative sides independently to 100%.
    Percent,
}

/// A malformed collection of aligned series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackError {
    /// All layers must have the same number of samples at the same increasing X coordinates.
    Alignment,
    /// A coordinate or running sum is non-finite.
    NonFinite,
}
impl std::fmt::Display for StackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Alignment => "series must share an increasing X domain",
            Self::NonFinite => "invalid coordinate or stack overflow",
        })
    }
}
impl std::error::Error for StackError {}

/// Prepare aligned series as contiguous [`BandPoint`] slices. Capacity is
/// retained across updates. Rejected updates preserve the previous stack.
#[derive(Debug, Clone, Default)]
pub struct AreaStack {
    points: Vec<BandPoint>,
    series: usize,
    width: usize,
    bounds: [f64; 2],
}
impl AreaStack {
    /// Rebuild signed layers. Use [`Self::band`] with [`super::PlotMark::Band`].
    pub fn update(&mut self, series: &[&[(f64, f64)]], mode: AreaMode) -> Result<(), StackError> {
        let width = series.first().map_or(0, |s| s.len());
        if series.iter().any(|s| s.len() != width) {
            return Err(StackError::Alignment);
        }
        let mut bounds = [0_f64, 0_f64];
        for col in 0..width {
            let x = series[0][col].0;
            if col != 0 && x <= series[0][col - 1].0 {
                return Err(StackError::Alignment);
            }
            let mut sums = [0_f64; 2];
            for row in series {
                let (t, v) = row[col];
                if !v.is_finite() || !t.is_finite() {
                    return Err(StackError::NonFinite);
                }
                if t != x {
                    return Err(StackError::Alignment);
                }
                let total = &mut sums[usize::from(v >= 0.)];
                *total += v;
                if !total.is_finite() {
                    return Err(StackError::NonFinite);
                }
            }
            bounds[0] = bounds[0].min(sums[0]);
            bounds[1] = bounds[1].max(sums[1]);
        }
        self.series = series.len();
        self.width = width;
        self.points
            .resize(width * series.len(), BandPoint::new(0., 0., 0.));
        self.bounds = match mode {
            AreaMode::Value => bounds,
            AreaMode::Percent => bounds.map(|v| if v == 0. { 0. } else { v.signum() * 100. }),
        };
        for col in 0..width {
            let mut sums = [0.; 2];
            for (i, row) in series.iter().enumerate() {
                let (x, y) = row[col];
                let edge = &mut sums[usize::from(y >= 0.)];
                let start = *edge;
                *edge += y;
                self.points[i * width + col] =
                    BandPoint::new(x, start.min(*edge), start.max(*edge));
            }
            if mode == AreaMode::Percent {
                for i in 0..series.len() {
                    let point = &mut self.points[i * width + col];
                    let total = sums[usize::from(point.low >= 0.)].abs();
                    if total != 0. {
                        point.low = point.low / total * 100.;
                        point.high = point.high / total * 100.;
                    }
                }
            }
        }
        Ok(())
    }
    /// A layer in input order.
    #[must_use]
    pub fn band(&self, series: usize) -> Option<&[BandPoint]> {
        (series < self.series).then(|| &self.points[series * self.width..(series + 1) * self.width])
    }
    /// Extent across all layers, including zero.
    #[must_use]
    pub fn bounds(&self) -> [f64; 2] {
        self.bounds
    }
    /// Number of layers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.series
    }
    /// True when no series were supplied.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.series == 0
    }
}

/// A least-squares regression line through the finite points of a series.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrendLine {
    center: (f64, f64),
    slope: f64,
    endpoints: [(f64, f64); 2],
}
impl TrendLine {
    /// Fit with a centered, single-pass covariance update. Degenerate X
    /// or an unrepresentable slope produces no line. Invalid samples are skipped.
    #[must_use]
    pub fn fit(points: &[(f64, f64)]) -> Option<Self> {
        let (mut xmin, mut xmax) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut n, mut mx, mut my, mut xx, mut xy) = (0., 0., 0., 0., 0.);
        for &(x, y) in points {
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            n += 1.;
            let dx = x - mx;
            mx += dx / n;
            my += (y - my) / n;
            xx += dx * (x - mx);
            xy += dx * (y - my);
            xmin = xmin.min(x);
            xmax = xmax.max(x);
        }
        if n < 2. || xx <= 0. || !xx.is_finite() {
            return None;
        }
        let slope = xy / xx;
        let endpoints = [xmin, xmax].map(|x| (x, my + slope * (x - mx)));
        endpoints.iter().all(|p| p.1.is_finite()).then_some(Self {
            center: (mx, my),
            slope,
            endpoints,
        })
    }
    /// Data units of Y per unit of X.
    #[must_use]
    pub fn slope(self) -> f64 {
        self.slope
    }
    /// Interpolate or extrapolate a value on the fitted line.
    #[must_use]
    pub fn predict(self, x: f64) -> f64 {
        self.center.1 + self.slope * (x - self.center.0)
    }
    /// Minimum and maximum sample X with their predicted Y for a line layer.
    #[must_use]
    pub fn points(&self) -> &[(f64, f64); 2] {
        &self.endpoints
    }
}
