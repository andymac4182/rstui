//! Same measurements grouped by hexagonal bin, and smoothed into density contours.
use rstui_core::{Color, Rect, Style, Terminal, TestBackend};
use rstui_widgets::{Block, FieldBand, FieldMode, Plot, PlotField, PlotLayer, PlotMark, PlotScale};
fn main() {
    let mut terminal = Terminal::new(TestBackend::new(62, 16)).unwrap();
    let outer = terminal.backend().buffer().area();
    let left = Rect::new(0, 0, outer.width / 2, outer.height);
    let right = Rect::new(left.width, 0, outer.width - left.width, outer.height);
    let hex = Block::bordered().title_str(" Counts by bin ");
    let contour = Block::bordered().title_str(" Density ");
    let l = hex.inner(left);
    let r = contour.inner(right);
    let chart = Plot::new(PlotScale::linear(-2., 2.), PlotScale::linear(-2., 2.)).axes(false);
    let mut bins = PlotField::default();
    let mut rings = PlotField::default();
    let points = || {
        (0..10000).map(|i| {
            let a = f64::from(i) * 2.399963;
            let d = f64::from(i) / 5000.;
            let offset = if i % 3 == 0 { 0.84 } else { -0.72 };
            (
                offset + d.powi(2) * 0.26 * a.cos(),
                -offset + d.powi(2) * 0.27 * a.sin(),
            )
        })
    };
    bins.hex_bins(chart.layout(l), points(), 5);
    rings.density(chart.layout(r), points(), 2);
    let palette = |a, b, c| {
        [
            FieldBand::new(a, '░', Style::new().fg(Color::Blue)),
            FieldBand::new(b, '▒', Style::new().fg(Color::Cyan)),
            FieldBand::new(c, '█', Style::new().fg(Color::Yellow)),
        ]
    };
    assert!(bins.palette(&palette(1., 150., 900.), FieldMode::Filled));
    assert!(rings.palette(&palette(5., 35., 75.), FieldMode::Contours));
    let lhs = [PlotLayer::new(PlotMark::Field(&bins), Style::new())];
    let rhs = [PlotLayer::new(PlotMark::Field(&rings), Style::new())];
    terminal
        .draw(|frame| {
            frame.render_widget(hex, left);
            frame.render_widget(chart.layers(&lhs), l);
            frame.render_widget(contour, right);
            frame.render_widget(chart.layers(&rhs), r);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
