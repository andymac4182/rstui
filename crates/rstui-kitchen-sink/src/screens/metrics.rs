//! A metrics explorer: a multi-series latency [`LineChart`] (`p50`/`p95`/`p99`
//! over time), a latency-distribution [`Histogram`] with `p50`/`p95`/`p99`
//! [`Percentile`] markers, and a latency-over-time [`Heatmap`]. The series
//! animate from `tick`. `←/→` (or `Tab`) changes the time range, `↑/↓`
//! selects the highlighted percentile series, `Enter` exports.

use rstui_core::{Constraint, KeyCode, Layout, Line, Rect, Span, Style};
use rstui_runtime::Frame;
use rstui_widgets::{
    AxisBounds, Block, BorderType, Heatmap, Histogram, HistogramBucket, LineChart, Percentile,
};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

/// The percentile series, in legend order.
const SERIES: [&str; 3] = ["p50", "p95", "p99"];

/// The selectable time ranges.
const RANGES: [&str; 4] = ["5 min", "1 hour", "6 hours", "24 hours"];

/// The latency-distribution bucket boundaries (ms), shared by the histogram.
const BUCKETS: [&str; 8] = ["10", "25", "50", "75", "100", "150", "250", "500"];

/// The metrics explorer's caller-owned state.
#[derive(Debug)]
pub(crate) struct State {
    /// The highlighted percentile series.
    series: usize,
    /// The selected time range.
    range: usize,
    // Bucket and marker labels are stable across sampling ticks.
    buckets: std::cell::RefCell<[HistogramBucket<'static>; BUCKETS.len()]>,
    percentiles: std::cell::RefCell<[Percentile<'static>; 3]>,
}

impl State {
    /// p99 highlighted, the one-hour range.
    pub(crate) fn new() -> Self {
        Self {
            series: 2,
            range: 1,
            buckets: BUCKETS
                .map(|b| HistogramBucket::new(0, format!("≤{b}")))
                .into(),
            percentiles: [
                Percentile::new(0.5, "p50"),
                Percentile::new(0.95, "p95"),
                Percentile::new(0.99, "p99"),
            ]
            .into(),
        }
    }

    /// `↑/↓` pick a series, `←/→`/`Tab` change range, `Enter` exports.
    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        match code {
            KeyCode::Up => self.series = self.series.saturating_sub(1),
            KeyCode::Down => self.series = (self.series + 1).min(SERIES.len() - 1),
            KeyCode::Left => {
                if self.range == 0 {
                    return ScreenOutcome::ignored();
                }
                self.range -= 1;
            }
            KeyCode::Right | KeyCode::Tab => {
                self.range = (self.range + 1).min(RANGES.len() - 1);
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                return ScreenOutcome::with_toast(
                    crate::screens::ToastLevel::Success,
                    format!(
                        "Exported {} ({}) to CSV",
                        SERIES[self.series], RANGES[self.range]
                    ),
                );
            }
            _ => return ScreenOutcome::ignored(),
        }
        ScreenOutcome::consumed()
    }

    /// Draw the explorer. `tick` animates every series.
    pub(crate) fn view(&self, theme: &Theme, tick: u64, frame: &mut Frame<'_>, area: Rect) {
        let [bar, main] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);

        // Range strip.
        let mut widths = [Constraint::Length(8); RANGES.len() + 1];
        for (width, range) in widths[1..].iter_mut().zip(RANGES) {
            *width = Constraint::Length(range.len() as u16 + 2);
        }
        let cols = Layout::horizontal(widths).areas::<{ RANGES.len() + 1 }>(bar);
        Line::render_spans(
            &[Span::raw(" range: ")],
            cols[0],
            frame.buffer_mut(),
            theme.caption(),
        );
        for (i, range) in RANGES.iter().enumerate() {
            let style = if i == self.range {
                theme.selection()
            } else {
                theme.caption()
            };
            let label = rstui_core::format_inline!(" {range} ");
            Line::render_spans(
                &[Span::raw(label.as_str())],
                cols[i + 1],
                frame.buffer_mut(),
                style,
            );
        }

        let [chart, side] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Fill(1)]).areas(main);

        // Multi-series latency line chart.
        const SPAN: usize = 80;
        let scale = [1.0_f64, 1.8, 2.7];
        let phase = f64::from((tick % 60) as u32) * 0.1;
        let mut pts = [[(0.0, 0.0); SPAN]; 3];
        for x in 0..SPAN {
            let latency = (x as f64 * 0.18 + phase).sin() * 18.0 + 60.0;
            for (s, line) in pts.iter_mut().enumerate() {
                line[x] = (x as f64, latency * scale[s] + s as f64 * 6.0);
            }
        }
        let colors = [theme.ok, theme.warn, theme.err];
        let series = pts.iter().enumerate().map(|(i, points)| {
            let marker = if i == self.series { '●' } else { '·' };
            (
                SERIES[i],
                points.as_slice(),
                Style::new().fg(colors[i]),
                marker,
            )
        });
        let title = rstui_core::format_inline!("Latency · {}", RANGES[self.range]);
        let cblock = panel(theme, &title);
        let cin = cblock.inner(chart);
        frame.render_widget(cblock, chart);
        LineChart::new(&[])
            .x_bounds(AxisBounds::new(0.0, SPAN as f64))
            .y_bounds(AxisBounds::new(0.0, 360.0))
            .axis_style(theme.caption())
            .style(theme.body())
            .render_marked_series(cin, frame.buffer_mut(), series);

        let [hist, heat] =
            Layout::vertical([Constraint::Percentage(52), Constraint::Fill(1)]).areas(side);

        // Latency distribution with percentile markers.
        let mut buckets = self.buckets.borrow_mut();
        for (i, bucket) in buckets.iter_mut().enumerate() {
            let bell = 1.0 - ((i as f64 - 3.0) / 3.5).powi(2);
            bucket.count = (bell.max(0.05) * 90.0) as u64 + (tick % 7);
        }
        let mut pcts = self.percentiles.borrow_mut();
        for (p, color) in pcts.iter_mut().zip(colors) {
            p.style = Style::new().fg(color);
        }
        let hblock = panel(theme, "Distribution");
        let hin = hblock.inner(hist);
        frame.render_widget(hblock, hist);
        frame.render_widget(
            Histogram::new(buckets.as_slice())
                .bar_width(3)
                .bar_gap(1)
                .percentiles(pcts.as_slice())
                .bar_style(Style::new().fg(theme.accent))
                .label_style(theme.caption())
                .style(theme.body()),
            hin,
        );

        // Latency heatmap (bucket × time).
        const COLUMNS: usize = 24;
        let wave: [f64; COLUMNS] = std::array::from_fn(|c| {
            let t = c as f64 * 0.4 + f64::from((tick % 30) as u32) * 0.2;
            t.sin() * 0.4 + 0.6
        });
        let cells: [f64; BUCKETS.len() * COLUMNS] = std::array::from_fn(|n| {
            let r = n / COLUMNS;
            let bell = 1.0 - ((r as f64 - 3.0) / 4.0).powi(2);
            bell.max(0.0) * wave[n % COLUMNS]
        });
        let hmblock = panel(theme, "Latency heatmap");
        let hmin = hmblock.inner(heat);
        frame.render_widget(hmblock, heat);
        frame.render_widget(
            Heatmap::new(&cells, COLUMNS)
                .min(Some(0.0))
                .max(Some(1.0))
                .glyph_ramp(true)
                .style(Style::new().fg(theme.accent).bg(theme.surface)),
            hmin,
        );
    }
}

/// A rounded display panel.
fn panel<'a>(theme: &Theme, title: &'a str) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .title_padded(title)
        .title_style(theme.caption())
        .border_style(theme.border())
        .style(theme.body())
}
