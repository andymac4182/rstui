//! The analytical chart catalog: the seven exploratory chart types that are
//! not business-dashboard tiles — a [`ScatterPlot`] cloud, a [`RadarChart`]
//! spider, a [`BoxPlot`] distribution, a [`Candlestick`] OHLC series, a
//! [`Treemap`], a [`Sankey`] flow, and a [`ViolinChart`] density — in a
//! selectable `2×4` grid. `←/→/↑/↓` move the highlight, `Enter` names the
//! focused chart.

use rstui_core::{Color, Constraint, KeyCode, Layout, Position, Rect, Style};
use rstui_runtime::Frame;
use rstui_widgets::canvas::Marker;
use rstui_widgets::scatter_plot::Series;
use rstui_widgets::{
    Block, BorderType, BoxPlot, BoxPlotOrientation, BoxStats, Candle, Candlestick, RadarAxis,
    RadarChart, RadarSeries, Sankey, SankeyLink, SankeyNode, ScatterPlot, Treemap, TreemapTile,
    Violin, ViolinChart,
};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

/// Grid columns (the grid is two rows of [`COLS`]).
const COLS: usize = 4;

/// The seven panels, in grid order (row-major, [`COLS`] per row).
const PANELS: [&str; 7] = [
    "Scatter",
    "Radar",
    "Box plot",
    "Candlestick",
    "Treemap",
    "Sankey",
    "Violin",
];

/// The catalog's caller-owned state: which of the seven panels is highlighted.
#[derive(Debug)]
pub(crate) struct State {
    sel: usize,
}

impl State {
    /// First panel selected.
    pub(crate) fn new() -> Self {
        Self { sel: 0 }
    }

    /// `←/→` step within a row, `↑/↓` jump a row (the grid is [`COLS`] wide),
    /// `Enter` names the focused chart.
    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        match code {
            KeyCode::Left => self.sel = self.sel.saturating_sub(1),
            KeyCode::Right => self.sel = (self.sel + 1).min(PANELS.len() - 1),
            KeyCode::Up => self.sel = self.sel.saturating_sub(COLS),
            KeyCode::Down => self.sel = (self.sel + COLS).min(PANELS.len() - 1),
            KeyCode::Enter | KeyCode::Char(' ') => {
                return ScreenOutcome::with_toast(
                    crate::screens::ToastLevel::Info,
                    format!("{} chart", PANELS[self.sel]),
                );
            }
            _ => return ScreenOutcome::ignored(),
        }
        ScreenOutcome::consumed()
    }

    /// Click a panel to highlight it. Geometry mirrors [`view`] exactly: a
    /// two-row grid, [`COLS`] equal columns per row.
    pub(crate) fn on_click(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let rows = Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).split(content);
        for (r, row) in rows.iter().enumerate() {
            let cols = Layout::horizontal([Constraint::Fill(1); COLS]).split(*row);
            for (c, cell) in cols.iter().enumerate() {
                let idx = r * COLS + c;
                if idx < PANELS.len() && cell.contains(pos) {
                    self.sel = idx;
                    return ScreenOutcome::with_toast(
                        crate::screens::ToastLevel::Info,
                        format!("{} chart", PANELS[idx]),
                    );
                }
            }
        }
        ScreenOutcome::ignored()
    }

    fn cells(area: Rect) -> [Rect; 2 * COLS] {
        let rows = Layout::vertical([Constraint::Fill(1); 2]).areas::<2>(area);
        let mut cells = [Rect::ZERO; 2 * COLS];
        for (chunk, row) in cells.chunks_exact_mut(COLS).zip(rows) {
            chunk.copy_from_slice(
                &Layout::horizontal([Constraint::Fill(1); COLS]).areas::<COLS>(row),
            );
        }
        cells
    }

    /// Update the two time-dependent charts over the prepared panel.
    pub(crate) fn animate(&self, theme: &Theme, tick: u64, frame: &mut Frame<'_>, area: Rect) {
        let cells = Self::cells(area);
        let pane = |i: usize| panel(theme, PANELS[i], i == self.sel);
        let t = f64::from((tick % 60) as u32) * 0.1;

        // 0 — ScatterPlot: two correlated point clouds.
        let cloud_a: [(f64, f64); 60] = std::array::from_fn(|k| {
            let x = k as f64;
            (x, x * 0.8 + 12.0 * ((x * 0.4 + t).sin()))
        });
        let cloud_b: [(f64, f64); 40] = std::array::from_fn(|k| {
            let x = (k as f64) * 1.5;
            (x, 70.0 - x * 0.5 + 8.0 * ((x * 0.3).cos()))
        });
        frame.render_widget(
            ScatterPlot::from_slice(&[
                Series::new(&cloud_a, theme.accent).marker(Marker::Braille),
                Series::new(&cloud_b, Color::Magenta).marker(Marker::Braille),
            ])
            .block(pane(0))
            .style(theme.body()),
            cells[0],
        );

        // 3 — Candlestick: an animated OHLC walk.
        let candles: [Candle; 24] = std::array::from_fn(|k| {
            let b = 40.0 + 9.0 * ((k as f64) * 0.5 + t).sin();
            let o = b;
            let c = b + 3.0 * ((k as f64) * 0.9).cos();
            Candle::new(o, b.max(c) + 2.5, b.min(c) - 2.5, c)
        });
        frame.render_widget(
            Candlestick::from_slice(&candles)
                .block(pane(3))
                .style(theme.body())
                .bullish_style(Style::new().fg(Color::Green))
                .bearish_style(Style::new().fg(Color::Red)),
            cells[3],
        );
    }

    /// The other five charts depend only on theme, geometry and focus.
    pub(crate) fn view(&self, theme: &Theme, frame: &mut Frame<'_>, area: Rect) {
        let cells = Self::cells(area);
        let pane = |i: usize| panel(theme, PANELS[i], i == self.sel);
        // 1 — RadarChart: two profiles over five axes.
        let axes = [
            RadarAxis::new(10.0, "Speed"),
            RadarAxis::new(10.0, "Power"),
            RadarAxis::new(10.0, "Range"),
            RadarAxis::new(10.0, "Cost"),
            RadarAxis::new(10.0, "UX"),
        ];
        let prof_a = [8.0, 6.0, 7.0, 4.0, 9.0];
        let prof_b = [5.0, 9.0, 4.0, 8.0, 6.0];
        let series = [
            RadarSeries::new(&prof_a, theme.accent),
            RadarSeries::new(&prof_b, Color::Yellow),
        ];
        frame.render_widget(
            RadarChart::new(&axes, &series)
                .rings(4)
                .block(pane(1))
                .style(theme.body())
                .grid_style(theme.caption()),
            cells[1],
        );

        // 2 — BoxPlot: three distributions on a shared scale.
        frame.render_widget(
            BoxPlot::new([
                BoxStats::new("API", 8.0, 22.0, 31.0, 44.0, 60.0).outliers(vec![3.0, 71.0]),
                BoxStats::new("DB", 12.0, 26.0, 34.0, 49.0, 66.0).outliers(vec![78.0]),
                BoxStats::new("Cache", 2.0, 6.0, 9.0, 14.0, 22.0).outliers(vec![]),
            ])
            .orientation(BoxPlotOrientation::Horizontal)
            .block(pane(2))
            .style(theme.body())
            .box_style(Style::new().fg(theme.accent))
            .median_style(Style::new().fg(Color::Yellow))
            .outlier_style(Style::new().fg(Color::Red)),
            cells[2],
        );

        // 4 — Treemap: weighted categories.
        frame.render_widget(
            Treemap::new([
                TreemapTile::new(46, Color::Blue, "Compute"),
                TreemapTile::new(28, Color::Cyan, "Storage"),
                TreemapTile::new(17, Color::Magenta, "Network"),
                TreemapTile::new(9, Color::Yellow, "Other"),
            ])
            .padding(1)
            .block(pane(4))
            .style(theme.body())
            .label_style(theme.caption()),
            cells[4],
        );

        // 5 — Sankey: a three-column flow.
        let nodes = [
            SankeyNode::new(0, "Visits"),
            SankeyNode::new(1, "Signup"),
            SankeyNode::new(1, "Bounce"),
            SankeyNode::new(2, "Paid"),
            SankeyNode::new(2, "Churn"),
        ];
        let links = [
            SankeyLink::new(0, 1, 60),
            SankeyLink::new(0, 2, 40),
            SankeyLink::new(1, 3, 38),
            SankeyLink::new(1, 4, 22),
        ];
        frame.render_widget(
            Sankey::new(&nodes, &links)
                .block(pane(5))
                .style(theme.body())
                .node_style(Style::new().fg(theme.accent))
                .link_style(theme.caption())
                .label_style(theme.caption()),
            cells[5],
        );

        // 6 — ViolinChart: two latency densities (caller-computed profiles).
        let bump = |mu: f64, spread: f64| -> Vec<f64> {
            (0..24)
                .map(|k| {
                    let z = (f64::from(k) - mu) / spread;
                    (-(z * z) / 2.0).exp()
                })
                .collect()
        };
        frame.render_widget(
            ViolinChart::new([
                Violin::new("api", bump(8.0, 3.0)).median(8.0),
                Violin::new("db", bump(14.0, 5.0)).median(14.0),
            ])
            .bounds(Some([0.0, 23.0]))
            .block(pane(6))
            .style(theme.body())
            .violin_style(Style::new().fg(theme.accent))
            .median_style(Style::new().fg(Color::Yellow))
            .label_style(theme.caption()),
            cells[6],
        );
    }
}

/// A rounded display panel; the focused one takes the accent border.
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
