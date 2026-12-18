//! [`FpsCounter`] — a live render-rate readout, so any app can make its
//! frame performance visible with one line.
//!
//! # A pure projection of a caller-owned [`FpsMeter`]
//!
//! [`Spinner`](crate::Spinner) is a pure projection of a caller-owned
//! animation *tick*; `FpsCounter` is a pure projection of a caller-owned
//! *render-rate meter*. The widget holds no state and never reads a clock at
//! render: it borrows an [`FpsMeter`] the app owns (a model field, exactly
//! like `ScrollState` or a [`Spinner`](crate::Spinner) tick) and displays
//! its current reading.
//!
//! [`FpsMeter`] *is* allowed to sample the wall clock — it is caller-owned
//! state, and sampling it once per painted frame is the interior-mutable
//! caller-owned-state pattern ADR 0012 §P1 blesses (the same one the
//! kitchen-sink uses to record geometry/selection during `view`). For a
//! true one-liner, [`FpsCounter::render`] samples the borrowed meter for
//! you, so the whole feature is:
//!
//! ```
//! use rstui_widgets::{FpsCounter, FpsMeter};
//! use rstui_core::{Buffer, Rect, Widget};
//!
//! struct App { fps: FpsMeter }                 // own one in your model
//! # let app = App { fps: FpsMeter::new() };
//! # let mut buf = Buffer::empty(Rect::new(0, 0, 12, 1));
//! // …then once per frame, in view:
//! FpsCounter::new(&app.fps).render(Rect::new(0, 0, 12, 1), &mut buf);
//! ```
//!
//! The meter groups fast frames into samples spanning at least four
//! milliseconds. It reports the placeholder `"--- fps"` until the first
//! complete sample and can display rates above 999 fps.

use rstui_core::{Buffer, Position, Rect, Style, Widget};
use std::cell::Cell;
use std::time::Instant;

/// Caller-owned render-rate state: an exponential moving average of the
/// interval between painted frames.
///
/// Keep one in your model and let [`FpsCounter`] sample and display it, or
/// call [`record`](Self::record) yourself once per frame and read
/// [`fps`](Self::fps) / [`label`](Self::label) directly. Interior mutability
/// (`Cell`) so it can be sampled through the `&self` of a pure `view` — the
/// ADR 0012 §P1 caller-owned-state pattern, never a render-time animation
/// the widget drives itself.
#[derive(Debug, Default)]
pub struct FpsMeter {
    /// Beginning of the current sampling window.
    last: Cell<Option<Instant>>,
    intervals: Cell<u32>,
    /// EMA of the inter-frame interval, in seconds (`0.0` = no usable sample).
    ema: Cell<f32>,
}

impl FpsMeter {
    /// A meter with no samples yet (renders the `"--- fps"` placeholder).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one painted frame. Fast frames contribute to the next sample
    /// instead of being discarded when their interval is under 4 ms.
    pub fn record(&self) {
        self.record_at(Instant::now());
    }

    fn record_at(&self, now: Instant) {
        if let Some(start) = self.last.get() {
            let n = self.intervals.get().saturating_add(1);
            let elapsed = now.duration_since(start);
            if elapsed < std::time::Duration::from_millis(4) {
                self.intervals.set(n);
                return;
            }
            let dt = elapsed.as_secs_f32() / n as f32;
            let cur = self.ema.get();
            self.ema.set(if cur == 0.0 {
                dt
            } else {
                cur + 0.2 * (dt - cur)
            });
            self.intervals.set(0);
        }
        self.last.set(Some(now));
    }

    /// The current rate in frames per second, or `None` until there is a
    /// usable live sample (e.g. under the synchronous test harness).
    #[must_use]
    pub fn fps(&self) -> Option<f32> {
        let ema = self.ema.get();
        (ema > 0.0).then(|| 1.0 / ema)
    }

    /// An ASCII label with at least three digits of space, or `"--- fps"`
    /// before the first complete sample. Use `Display` to reuse a buffer.
    #[must_use]
    pub fn label(&self) -> String {
        self.to_string()
    }
}

impl std::fmt::Display for FpsMeter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.fps() {
            Some(rate) => write!(f, "{:>3.0} fps", rate.round()),
            None => f.write_str("--- fps"),
        }
    }
}

/// A one-line widget that samples and displays a borrowed [`FpsMeter`].
///
/// A pure projection: it owns nothing, mutates only the caller's meter
/// (sampling it, the §P1 pattern) and the [`Buffer`]. Place it anywhere a
/// status line has room — it writes a single left-aligned run and clips to
/// `area` (total: a no-op at zero size, never a panic).
#[derive(Debug)]
pub struct FpsCounter<'a> {
    meter: &'a FpsMeter,
    style: Style,
    prefix: &'a str,
}

impl<'a> FpsCounter<'a> {
    /// A counter projecting `meter`, default style, no prefix.
    #[must_use]
    pub fn new(meter: &'a FpsMeter) -> Self {
        Self {
            meter,
            style: Style::new(),
            prefix: "",
        }
    }

    /// Sets the text style of the readout.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Sets a literal prefix drawn before the rate (e.g. `"⟳ "`), for a
    /// labelled readout without a separate [`Layout`](rstui_core::Layout)
    /// split.
    #[must_use]
    pub fn prefix(mut self, prefix: &'a str) -> Self {
        self.prefix = prefix;
        self
    }
}

impl Widget for FpsCounter<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        // Sampling the caller's meter is the once-per-frame record; doing it
        // here makes the widget a true one-liner. A no-op at zero size — the
        // "a pure projection must be total" rule (no panic, ever).
        self.meter.record();
        if area.is_empty() {
            return;
        }
        let text = rstui_core::format_inline!("{}{}", self.prefix, self.meter);
        buf.set_str(Position::new(area.x, area.y), &text, self.style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_until_a_real_cadence_then_a_rate() {
        let m = FpsMeter::new();
        assert_eq!(m.fps(), None);
        assert_eq!(m.label(), "--- fps");
        // Two sub-4ms samples (the synchronous-test signature) stay None,
        // so a single-shot snapshot is deterministic.
        let start = Instant::now();
        m.record_at(start);
        m.record_at(start);
        assert_eq!(m.label(), "--- fps");
        // A synthesized real cadence reads back as a plausible rate.
        m.ema.set(1.0 / 60.0);
        assert_eq!(m.fps().map(f32::round), Some(60.0));
        assert_eq!(m.label(), " 60 fps");
    }

    #[test]
    fn kilohertz_frames_count_toward_the_rate() {
        let meter = FpsMeter::new();
        let start = Instant::now();
        for i in 0..=4 {
            meter.record_at(start + std::time::Duration::from_millis(i));
        }
        assert_eq!(meter.label(), "1000 fps");
    }

    #[test]
    fn renders_into_a_buffer_and_is_total() {
        let m = FpsMeter::new();
        // Zero-size: a total no-op, no panic.
        let mut empty = Buffer::empty(Rect::new(0, 0, 0, 0));
        FpsCounter::new(&m).render(Rect::new(0, 0, 0, 0), &mut empty);

        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 1));
        FpsCounter::new(&m)
            .prefix("⟳ ")
            .render(Rect::new(0, 0, 12, 1), &mut buf);
        let row: String = (0..12)
            .map(|x| buf.get(Position::new(x, 0)).unwrap().symbol)
            .collect();
        assert!(row.starts_with("⟳ --- fps"), "got {row:?}");
    }
}
