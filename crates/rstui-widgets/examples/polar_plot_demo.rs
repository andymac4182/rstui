//! Wind speeds recorded in each direction. North is up and bearings increase clockwise.
use rstui_core::{Color, Rect, Style, Terminal, TestBackend};
use rstui_widgets::{Block, PlotScale, PlotTick, PolarLayer, PolarMark, PolarPlot};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(54, 17)).unwrap();
    let data = [
        (0., 8.),
        (45., 14.),
        (90., 12.),
        (135., 6.),
        (180., 5.),
        (225., 8.),
        (270., 6.),
        (315., 4.),
        (360., 8.),
    ];
    let axes = [
        PlotTick::new(0., "N"),
        PlotTick::new(90., "E"),
        PlotTick::new(180., "S"),
        PlotTick::new(270., "W"),
    ];
    let rings = [
        PlotTick::new(5., ""),
        PlotTick::new(10., ""),
        PlotTick::new(15., ""),
    ];
    let layers = [
        PolarLayer::new(PolarMark::Line(&data), Style::new().fg(Color::Cyan)),
        PolarLayer::new(PolarMark::Points(&data), Style::new().fg(Color::Yellow)),
    ];
    let plot = PolarPlot::new(PlotScale::linear(0., 360.), PlotScale::linear(0., 16.))
        .ticks(&axes, &rings)
        .styles(Style::new(), Style::new().fg(Color::DarkGray))
        .layers(&layers);
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Ridge station   wind by bearing ");
            let body = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            let w = body.width.saturating_sub(18);
            frame.render_widget(plot, Rect::new(body.x, body.y, w, body.height));
            for (i, line) in [
                "Peak   14 m/s",
                "       NE",
                " ",
                "Rings   5 m/s",
                "       10 m/s",
                "       15 m/s",
            ]
            .into_iter()
            .enumerate()
            {
                frame.render_widget(
                    line,
                    Rect::new(body.x + w + 1, body.y + 5 + i as u16, 17, 1),
                );
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
