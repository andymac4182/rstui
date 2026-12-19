//! Compare queue times. Keep the time at each X coordinate and spread coincident dots vertically.
use rstui_core::{Color, Style, Terminal, TestBackend};
use rstui_widgets::{
    Block, Dodge, DotLayout, Plot, PlotDot, PlotLayer, PlotMark, PlotScale, PlotTick, PlotVector,
};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(58, 15)).unwrap();
    let x = [
        PlotTick::new(0., "0 ms"),
        PlotTick::new(50., "50 ms"),
        PlotTick::new(100., "100 ms"),
    ];
    let y = [PlotTick::new(3., "API"), PlotTick::new(1., "Jobs")];
    let plot = Plot::new(PlotScale::linear(0., 100.), PlotScale::linear(0., 4.)).ticks(&x, &y);
    let outer = terminal.backend().buffer().area();
    let block = Block::bordered().title_str(" Queue delay   per worker ");
    let body = block.inner(outer);
    let mut cloud = DotLayout::default();
    let positions = [
        11., 20., 21., 24., 26., 26., 27., 31., 32., 39., 44., 50., 67., 75., 90.,
    ];
    let points = positions.iter().enumerate().flat_map(|(i, &x)| {
        [
            PlotDot::new(i as u64, x, 3., 0),
            PlotDot::new(100 + i as u64, 50. + x * 0.3, 1., 0),
        ]
    });
    cloud.prepare(plot.layout(body), points, Dodge::Vertical);
    let arrows = [PlotVector::new((81., 3.8), (90., 3.2))];
    let layers = [
        PlotLayer::new(PlotMark::Dots(&cloud), Style::new().fg(Color::Cyan)).symbol('●'),
        PlotLayer::new(
            PlotMark::Label(58., 3.8, "slowest"),
            Style::new().fg(Color::Yellow),
        ),
        PlotLayer::new(PlotMark::Arrows(&arrows), Style::new().fg(Color::Yellow)),
    ];
    terminal
        .draw(|frame| {
            frame.render_widget(block, outer);
            frame.render_widget(plot.layers(&layers), body);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
