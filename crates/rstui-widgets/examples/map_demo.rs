//! Offline survey track crossing the date line, centered on the Pacific Ocean.
use rstui_core::{Color, Style, Terminal, TestBackend};
use rstui_widgets::{Block, MapProjection, Plot, PlotLayer, PlotMark, PlotScale, PlotTick};
fn main() {
    let mut terminal = Terminal::new(TestBackend::new(60, 15)).unwrap();
    let map = MapProjection::web_mercator().centered(180.);
    let path = [
        (151., -34.),
        (159., -22.),
        (175., -15.),
        (-176., -8.),
        (-167., 4.),
        (-158., 21.),
    ];
    let mut route = Vec::new();
    map.append(path, &mut route);
    let samples = path.map(|(x, y)| map.project(x, y).unwrap());
    let meridians = [
        PlotTick::new(-30., "150 E"),
        PlotTick::new(0., "180"),
        PlotTick::new(30., "150 W"),
    ];
    let parallel = |y, label| PlotTick::new(map.project(0., y).unwrap().1, label);
    let latitudes = [
        parallel(20., "20 N"),
        parallel(0., "0"),
        parallel(-20., "20 S"),
        parallel(-40., "40 S"),
    ];
    let layers = [
        PlotLayer::new(PlotMark::Segments(&route), Style::new().fg(Color::Cyan)),
        PlotLayer::new(PlotMark::Points(&samples), Style::new().fg(Color::Yellow)).symbol('●'),
        PlotLayer::new(PlotMark::Label(-26., -36., "start"), Style::new()),
        PlotLayer::new(PlotMark::Label(25., 22., "end"), Style::new()),
    ];
    let plot = Plot::new(PlotScale::linear(-42., 42.), PlotScale::linear(-49., 29.))
        .grid(Style::new().fg(Color::DarkGray))
        .ticks(&meridians, &latitudes)
        .layers(&layers);
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Pacific    survey route ");
            let rect = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(plot, rect);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
