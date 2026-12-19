//! Force layout of two services and their consumers. Pinned nodes stay at fixed coordinates.
use rstui_core::{Color, Style, Terminal, TestBackend};
use rstui_widgets::{Block, ForceLayout, Plot, PlotLayer, PlotMark, PlotScale};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(58, 16)).unwrap();
    let nodes = (0..12).map(|i| ForceLayout::seed(i, i as usize, 12));
    let links = (1..6)
        .map(|i| (0, i))
        .chain((7..12).map(|i| (6, i)))
        .chain([(0, 6)]);
    let mut graph = ForceLayout::new(nodes, links).unwrap();
    graph.pin(0, 0.25, 0.5);
    graph.pin(6, 0.75, 0.5);
    for _ in 0..150 {
        if graph.step() < 1e-5 {
            break;
        }
    }
    let scale = PlotScale::linear(-0.05, 1.05);
    let blue = Style::new().fg(Color::Cyan);
    let gold = Style::new().fg(Color::Yellow);
    let layers = [
        PlotLayer::new(PlotMark::Segments(graph.segments()), blue),
        PlotLayer::new(PlotMark::Points(graph.points()), gold).symbol('●'),
        PlotLayer::new(PlotMark::Label(0.26, 0.5, " API "), gold),
        PlotLayer::new(PlotMark::Label(0.76, 0.5, " Jobs "), gold),
    ];
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Subscribers by service ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(Plot::new(scale, scale).layers(&layers).axes(false), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
