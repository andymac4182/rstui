// One reading per terminal cell. Construct the data and the terminal
// outside the measured closure, then include the first full frame diff.
fn dense_heatmap<const GLYPHS: bool>() {
    use rstui_core::{Color, Terminal, TestBackend};
    use rstui_widgets::Heatmap;
    let (w, h) = rstui_core::probe::grid(80, 24);
    let values = (0..usize::from(w) * usize::from(h))
        .map(|i| ((53 * i + 17) % 1000) as f64)
        .collect::<Vec<_>>();
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal
        .draw(|f| {
            let chart = Heatmap::new(&values, usize::from(w))
                .glyph_ramp(GLYPHS)
                .low_color(Color::Rgb(12, 45, 63))
                .high_color(Color::Rgb(240, 51, 80));
            f.render_widget(chart, f.area());
        })
        .unwrap();
}

fn dense_histogram() {
    use rstui_core::{Color, Terminal, TestBackend};
    use rstui_widgets::{Histogram, HistogramBucket, Percentile};
    let (w, h) = rstui_core::probe::grid(80, 24);
    let buckets = (0..w / 4)
        .map(|i| HistogramBucket::new(u64::MAX / (u64::from(i % 4) + 1), i.to_string()))
        .collect::<Vec<_>>();
    let marks = [Percentile::new(0.5, "p50"), Percentile::new(0.99, "p99")];
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal
        .draw(|f| {
            let hist = Histogram::new(&buckets)
                .percentiles(&marks)
                .bar_style(rstui_core::Style::new().fg(Color::Green));
            f.render_widget(hist, f.area());
        })
        .unwrap();
}
