//! An OpenTelemetry service overview — the SRE "single pane of glass": four
//! golden-signal [`StatPanel`]s (rate / errors / latency / saturation), a
//! request-vs-error [`LineChart`], a per-service health [`Heatmap`], and a
//! live error [`LogStream`]. The series animate from `tick`.
//! `←/→` selects a golden-signal tile, `↑/↓` changes the time range,
//! `Enter` drills into the selected signal.

use rstui_core::{Constraint, KeyCode, Layout, Position, Rect, Style};
use rstui_runtime::Frame;
use rstui_widgets::{
    AxisBounds, Block, BorderType, Heatmap, LineChart, LogLevel, LogPalette, LogStream, StatPanel,
    Trend,
};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

/// The four golden signals (Google SRE): label, unit, and whether a rising
/// value is good (so the trend colour reads correctly).
const SIGNALS: [(&str, &str, bool); 4] = [
    ("Request rate", "req/s", true),
    ("Error rate", "%", false),
    ("p99 latency", "ms", false),
    ("Saturation", "%", false),
];

/// The selectable time ranges.
const RANGES: [&str; 3] = ["15 min", "1 hour", "24 hours"];

/// The deterministic synthetic log pool the error stream draws from.
const POOL: [(LogLevel, &str, &str); 6] = [
    (
        LogLevel::Error,
        "checkout-api",
        "payment gateway timeout after 3000ms",
    ),
    (
        LogLevel::Warn,
        "checkout-api",
        "retry budget 60% consumed for orders.create",
    ),
    (
        LogLevel::Error,
        "inventory",
        "deadlock detected, transaction rolled back",
    ),
    (
        LogLevel::Warn,
        "edge-proxy",
        "upstream p99 over SLO (182ms > 150ms)",
    ),
    (
        LogLevel::Info,
        "checkout-api",
        "circuit breaker half-open: probing inventory",
    ),
    (
        LogLevel::Error,
        "auth",
        "token signing key rotation failed, using cached",
    ),
];

/// The observability overview's caller-owned state.
#[derive(Debug)]
pub(crate) struct State {
    /// The selected golden-signal tile.
    signal: usize,
    /// The selected time range.
    range: usize,
}

impl State {
    /// First signal selected, the one-hour range.
    pub(crate) fn new() -> Self {
        Self {
            signal: 0,
            range: 1,
        }
    }

    /// `←/→` pick a signal, `↑/↓` change range, `Enter` drills in.
    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        match code {
            KeyCode::Left => {
                if self.signal == 0 {
                    return ScreenOutcome::ignored();
                }
                self.signal -= 1;
            }
            KeyCode::Right => self.signal = (self.signal + 1).min(SIGNALS.len() - 1),
            KeyCode::Up => self.range = self.range.saturating_sub(1),
            KeyCode::Down => self.range = (self.range + 1).min(RANGES.len() - 1),
            KeyCode::Enter | KeyCode::Char(' ') => {
                return ScreenOutcome::with_toast(
                    crate::screens::ToastLevel::Info,
                    format!(
                        "Drill into {} ({})",
                        SIGNALS[self.signal].0, RANGES[self.range]
                    ),
                );
            }
            _ => return ScreenOutcome::ignored(),
        }
        ScreenOutcome::consumed()
    }

    /// Click a golden-signal tile to select it (mirrors the `view` tile row).
    pub(crate) fn on_click(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let [tiles, _, _] = Layout::vertical([
            Constraint::Length(7),
            Constraint::Length(12),
            Constraint::Fill(1),
        ])
        .areas(content);
        let cols = Layout::horizontal([Constraint::Fill(1); 4]).areas::<4>(tiles);
        for (i, c) in cols.iter().enumerate() {
            if c.contains(pos) {
                self.signal = i;
                return ScreenOutcome::with_toast(
                    crate::screens::ToastLevel::Info,
                    format!("Selected {}", SIGNALS[i].0),
                );
            }
        }
        ScreenOutcome::ignored()
    }

    /// Draw the overview. `tick` animates every series.
    pub(crate) fn view(&self, theme: &Theme, tick: u64, frame: &mut Frame<'_>, area: Rect) {
        let [tiles, mid, logs] = Layout::vertical([
            Constraint::Length(7),
            Constraint::Length(12),
            Constraint::Fill(1),
        ])
        .areas(area);

        // Golden-signal stat tiles.
        let cols = Layout::horizontal([Constraint::Fill(1); 4]).areas::<4>(tiles);
        for (i, ((label, unit, rising_good), cell)) in SIGNALS.iter().zip(cols.iter()).enumerate() {
            let focused = i == self.signal;
            rstui_widgets::RenderCache::with_scratch(|spark: &mut Vec<u64>| {
                spark.clear();
                spark.extend((0..cell.width.max(1)).map(|x| {
                    let t =
                        f64::from(x) * 0.4 + f64::from((tick % 60) as u32) * 0.2 + i as f64 * 1.7;
                    (t.sin() * 7.0 + 11.0) as u64
                }));
                let caption = rstui_core::format_inline!("last {}", RANGES[self.range]);
                let value = match i {
                    0 => rstui_core::format_inline!(
                        "{:.1}k",
                        11.0 + (f64::from((tick % 30) as u32)) / 10.0
                    ),
                    1 => rstui_core::format_inline!(
                        "{:.2}",
                        0.30 + f64::from((tick % 17) as u32) / 100.0
                    ),
                    2 => rstui_core::format_inline!("{}", 150 + (tick % 40)),
                    _ => rstui_core::format_inline!("{}", 60 + (tick % 25)),
                };
                let up = (tick / 3 + i as u64) % 2 == 0;
                let (trend, good) = if up {
                    (Trend::Up, *rising_good)
                } else {
                    (Trend::Down, !*rising_good)
                };
                let accent = if good { theme.ok } else { theme.err };
                let card = panel(theme, label, focused);
                let cin = card.inner(*cell);
                frame.render_widget(card, *cell);
                frame.render_widget(
                    StatPanel::plain(&value, &caption)
                        .value_style(Style::new().fg(theme.text))
                        .delta_str(unit)
                        .trend(trend)
                        .trend_style(Style::new().fg(accent))
                        .sparkline(spark)
                        .spark_style(Style::new().fg(if focused {
                            theme.accent
                        } else {
                            theme.dim
                        }))
                        .caption_style(theme.caption())
                        .style(theme.body()),
                    cin,
                );
            });
        }

        // Request/error line chart + per-service health heatmap.
        let [chart, heat] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Fill(1)]).areas(mid);
        const SPAN: usize = 60;
        let req: [(f64, f64); SPAN] = std::array::from_fn(|x| {
            let t = x as f64 * 0.2 + f64::from((tick % 50) as u32) * 0.1;
            (x as f64, t.sin() * 30.0 + 70.0)
        });
        let err: [(f64, f64); SPAN] = std::array::from_fn(|x| {
            let t = x as f64 * 0.3 + f64::from((tick % 50) as u32) * 0.1;
            (x as f64, (t.cos() * 6.0 + 8.0).max(0.0))
        });
        let series = [
            ("req/s", req.as_slice(), Style::new().fg(theme.accent)),
            ("err/s", err.as_slice(), Style::new().fg(theme.err)),
        ];
        let cblock = panel(theme, "Throughput vs errors", false);
        let cin = cblock.inner(chart);
        frame.render_widget(cblock, chart);
        LineChart::new(&[])
            .x_bounds(AxisBounds::new(0.0, SPAN as f64))
            .y_bounds(AxisBounds::new(0.0, 110.0))
            .axis_style(theme.caption())
            .style(theme.body())
            .render_series(cin, frame.buffer_mut(), series.into_iter());

        let services = ["edge", "auth", "checkout", "inventory", "search", "ledger"];
        let cells: [f64; 6 * 16] = std::array::from_fn(|n| {
            let row = n / 16;
            let t = (n % 16) as f64 * 0.5 + row as f64 + f64::from((tick % 40) as u32) * 0.15;
            (t.sin() * 0.5 + 0.5) * if row == 3 { 1.0 } else { 0.6 }
        });
        let hblock = panel(theme, "Service health", false);
        let hin = hblock.inner(heat);
        frame.render_widget(hblock, heat);
        frame.render_widget(
            Heatmap::new(&cells, 16)
                .min(Some(0.0))
                .max(Some(1.0))
                .row_labels(&services)
                .label_style(theme.caption())
                .low_color(theme.ok)
                .high_color(theme.err)
                .glyph_ramp(false)
                .style(theme.body()),
            hin,
        );

        // Live error stream.
        let lblock = panel(theme, "Recent errors & warnings", false);
        let lin = lblock.inner(logs);
        frame.render_widget(lblock, logs);
        LogStream::new(&[])
            .palette(LogPalette {
                trace: theme.dim,
                debug: theme.accent_alt,
                info: theme.ok,
                warn: theme.warn,
                error: theme.err,
            })
            .timestamp_style(theme.caption())
            .target_style(Style::new().fg(theme.accent_alt))
            .message_style(Style::new().fg(theme.text))
            .style(theme.body())
            .render_rows(lin, frame.buffer_mut(), usize::from(lin.height), |i| {
                let n = (tick as usize).saturating_sub(i);
                let (lvl, target, msg) = POOL[n % POOL.len()];
                let timestamp = rstui_core::format_inline!("12:{:02}:{:02}", (n / 60) % 60, n % 60);
                (lvl, timestamp, target, msg)
            });
    }
}

/// A rounded display panel; the title brightens when `focused`.
fn panel<'a>(theme: &Theme, title: &'a str, focused: bool) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .title_padded(title)
        .title_style(if focused {
            theme.accent_text()
        } else {
            theme.caption()
        })
        .border_style(if focused {
            theme.border_focused()
        } else {
            theme.border()
        })
        .style(theme.body())
}
