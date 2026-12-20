//! Exercises [`Heatmap`] both ways: a framed glyph-ramp heatmap of synthetic
//! latency-over-time data and a colour-lerp one below it, sharing the same
//! caller-owned flat grid.
//!
//! The grid is plain caller-owned state — what an app's model holds and a
//! reducer recomputes; [`Heatmap`] only reads it (the pure projection
//! [`List`]/[`Gauge`] use). Running over a [`TestBackend`] keeps it TTY-free,
//! so it doubles as a deterministic snapshot smoke test:
//!
//! ```text
//! cargo run -p rstui-widgets --example heatmap_demo
//! ```

use rstui_core::{Color, Constraint, Layout, Style, Terminal, TestBackend};
use rstui_widgets::{Block, Heatmap};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(53, 18)).expect("TestBackend is infallible");

    // 24 columns (hours) × 6 rows (latency buckets): a synthetic
    // latency-over-time matrix an app's model would own, row-major.
    const COLS: usize = 24;
    const ROWS: usize = 6;
    let grid: Vec<f64> = (0..ROWS)
        .flat_map(|r| {
            (0..COLS).map(move |c| {
                // A diurnal bump over time, hotter in the upper buckets.
                let time = (c as f64 / COLS as f64) * std::f64::consts::TAU;
                let bucket = (ROWS - r) as f64;
                (time.sin() * 0.5 + 0.5) * bucket * 10.0
            })
        })
        .collect();

    let rows = ["p99", "p95", "p90", "p75", "p50", "p25"];
    let mut cols = [""; COLS];
    for (hour, label) in ["00", "06", "12", "18"].into_iter().enumerate() {
        cols[hour * 6] = label;
    }

    terminal
        .draw(|frame| {
            let [glyphs, colour] = Layout::vertical([Constraint::Length(9), Constraint::Length(9)])
                .areas(frame.area());

            // The shade-ramp reading, auto-scaled, with row/column gutters.
            frame.render_widget(
                Heatmap::new(&grid, COLS)
                    .row_labels(&rows)
                    .cell_width(2)
                    .col_labels(&cols)
                    .label_style(Style::new().fg(Color::Gray))
                    .block(Block::bordered().title_str("latency in ms by hour")),
                glyphs,
            );

            // The Grafana colour-block reading: a green→red background lerp on
            // blank cells, capped so the hottest hour saturates.
            frame.render_widget(
                Heatmap::new(&grid, COLS)
                    .min(Some(0.0))
                    .max(Some(60.0))
                    .glyph_ramp(false)
                    .low_color(Color::Rgb(16, 64, 16))
                    .high_color(Color::Rgb(220, 32, 32))
                    .row_labels(&rows)
                    .cell_width(2)
                    .col_labels(&cols)
                    .label_style(Style::new().fg(Color::Gray))
                    .block(Block::bordered().title_str("latency from 0 to 60 ms")),
                colour,
            );
        })
        .expect("TestBackend is infallible");

    rstui_crossterm::print_snapshot(terminal.backend().buffer()).expect("write preview");
}
