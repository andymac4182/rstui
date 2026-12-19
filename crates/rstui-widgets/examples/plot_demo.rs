//! Daily demand. A confidence band and observations share time and load scales.
use rstui_core::{Color, Style, Terminal, TestBackend};
use rstui_widgets::{BandPoint, Block, Plot, PlotLayer, PlotMark, PlotScale, PlotTick};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(56, 15)).unwrap();
    let readings = [
        (0., 28.),
        (1., 43.),
        (2., 39.),
        (3., 68.),
        (4., 81.),
        (5., 63.),
        (6., 72.),
    ];
    let band = readings.map(|(x, y)| BandPoint::new(x, y - 13., y + 11.));
    let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let x: [_; 7] = std::array::from_fn(|i| PlotTick::new(i as f64, days[i]));
    let y = [
        PlotTick::new(100., "100%"),
        PlotTick::new(75., "75%"),
        PlotTick::new(50., "50%"),
        PlotTick::new(25., "25%"),
        PlotTick::new(0., "0%"),
    ];
    let layers = [
        PlotLayer::new(PlotMark::Band(&band), Style::new().fg(Color::Blue)),
        PlotLayer::new(PlotMark::Line(&readings), Style::new().fg(Color::Cyan)).symbol('·'),
        PlotLayer::new(PlotMark::Points(&readings), Style::new().fg(Color::White)).symbol('●'),
        PlotLayer::new(
            PlotMark::Label(4.2, 94., "Peak 81%"),
            Style::new().fg(Color::Yellow),
        ),
    ];
    let chart = Plot::new(PlotScale::linear(0., 6.), PlotScale::linear(0., 100.))
        .ticks(&x, &y)
        .layers(&layers);
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Demand   ● observed   ░ forecast range ");
            let inner = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(chart, inner);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
