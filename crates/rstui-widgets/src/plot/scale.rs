//! Shared scale transforms for data, ticks, hit tests and color.
use rstui_core::{Color, InlineText, format_inline};

/// Coordinate encoding for a [`PlotScale`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleKind {
    /// Equally spaced numbers.
    Linear,
    /// Equally spaced ratios, positive domain only.
    Log,
    /// Seconds. Supply custom tick labels for locale or time zone formatting.
    Time,
    /// Integer category indices at the centers of equal-width bands.
    Category,
}

/// A directed data domain. Reversing endpoints reverses the axis. The
/// forward transform maps the first endpoint to zero and the last to one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotScale {
    kind: ScaleKind,
    start: f64,
    end: f64,
    origin: f64,
    span: f64,
    half: bool,
}
impl PlotScale {
    /// Linear scale. Equal endpoints expand around the data value.
    /// Non-finite bounds fall back to 0 through 1.
    #[must_use]
    pub fn linear(start: f64, end: f64) -> Self {
        let (start, end) = if !start.is_finite() || !end.is_finite() {
            (0., 1.)
        } else if start == end {
            let pad = (start.abs() * 0.01).max(0.5);
            ((start - pad).max(-f64::MAX), (end + pad).min(f64::MAX))
        } else {
            (start, end)
        };
        let half = !(end - start).is_finite();
        let (origin, span) = if half {
            (start * 0.5, end * 0.5 - start * 0.5)
        } else {
            (start, end - start)
        };
        Self {
            kind: ScaleKind::Linear,
            start,
            end,
            origin,
            span,
            half,
        }
    }
    /// Seconds on a linear scale. The default labels show elapsed time.
    #[must_use]
    pub fn time(start: f64, end: f64) -> Self {
        Self {
            kind: ScaleKind::Time,
            ..Self::linear(start, end)
        }
    }
    /// Logarithmic scale with distinct, representable, positive bounds.
    #[must_use]
    pub fn log(start: f64, end: f64) -> Option<Self> {
        let origin = start.ln();
        let span = end.ln() - origin;
        (origin.is_finite() && span.is_finite() && span != 0.).then_some(Self {
            kind: ScaleKind::Log,
            start,
            end,
            origin,
            span,
            half: false,
        })
    }
    /// Position categories 0 through `count - 1` in equal bands.
    /// Empty input still reserves one band.
    #[must_use]
    pub fn categories(count: usize) -> Self {
        Self {
            kind: ScaleKind::Category,
            ..Self::linear(-0.5, count.max(1) as f64 - 0.5)
        }
    }
    /// Type of encoding.
    #[must_use]
    pub fn kind(self) -> ScaleKind {
        self.kind
    }
    /// Ordered start and end, before transforming.
    #[must_use]
    pub fn domain(self) -> [f64; 2] {
        [self.start, self.end]
    }

    // Preserve out-of-bounds endpoints for clipping crossing segments.
    #[inline]
    pub(super) fn project(self, value: f64) -> Option<f64> {
        // Linear transforms and ln both preserve non-finiteness here.
        // One check after projection covers invalid inputs, log-domain
        // errors and overflow of an otherwise finite sample.
        let v = match self.kind {
            ScaleKind::Log => value.ln(),
            _ if self.half => value * 0.5,
            _ => value,
        };
        let t = (v - self.origin) / self.span;
        t.is_finite().then_some(t)
    }
    /// Return the relative position of a visible value.
    #[must_use]
    pub fn fraction(self, value: f64) -> Option<f64> {
        self.project(value).filter(|t| (0.0..=1.0).contains(t))
    }
    /// Inverse at a relative position in the visible interval. On a
    /// categorical axis, round this continuous value for the nearest index.
    #[must_use]
    pub fn value(self, t: f64) -> Option<f64> {
        if !(0.0..=1.0).contains(&t) {
            return None;
        }
        if t == 0. {
            return Some(self.start);
        }
        if t == 1. {
            return Some(self.end);
        }
        let v = if self.kind == ScaleKind::Log {
            (self.origin + t * self.span).exp()
        } else if self.half {
            self.start * (1. - t) + self.end * t
        } else {
            self.origin + t * self.span
        };
        v.is_finite().then_some(v)
    }
    /// Interpolate two RGB stops, clamping values outside the scale.
    /// Values invalid for the transform have no color.
    #[must_use]
    pub fn color(self, value: f64, low: [u8; 3], high: [u8; 3]) -> Option<Color> {
        let t = self.project(value)?.clamp(0., 1.);
        let channel =
            |i: usize| (f64::from(low[i]) * (1. - t) + f64::from(high[i]) * t).round() as u8;
        Some(Color::Rgb(channel(0), channel(1), channel(2)))
    }
    pub(super) fn label(self, value: f64) -> InlineText {
        if self.kind == ScaleKind::Time && value.abs() < 1e10 && value.fract() == 0. {
            let s = value.abs() as u64;
            let sign = if value < 0. { "-" } else { "" };
            return format_inline!("{sign}{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
        }
        if value.abs() > 1e8 || (value != 0. && value.abs() < 0.01) {
            format_inline!("{value:.2e}")
        } else if value.fract() == 0. {
            format_inline!("{value:.0}")
        } else {
            format_inline!("{value:.2}")
        }
    }
}
