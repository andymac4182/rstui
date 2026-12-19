//! Nearest-site cells and Delaunay links between the same service locations.
use rstui_core::{Color, Rect, Style, Terminal, TestBackend};
use rstui_widgets::{Block, Plot, PlotDot, PlotLayer, PlotMark, PlotMesh, PlotScale};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(62, 15)).unwrap();
    let outer = terminal.backend().buffer().area();
    let left = Rect::new(0, 0, outer.width / 2, outer.height);
    let right = Rect::new(left.width, 0, outer.width - left.width, outer.height);
    let cells = Block::bordered().title_str(" Nearest station ");
    let edges = Block::bordered().title_str(" Neighbor links ");
    let l = cells.inner(left);
    let r = edges.inner(right);
    let chart = Plot::new(PlotScale::linear(0., 28.), PlotScale::linear(0., 12.)).axes(false);
    let stations = [
        (4., 10.),
        (12., 9.),
        (22., 11.),
        (24., 4.),
        (17., 6.),
        (5., 2.),
        (15., 1.),
        (9., 6.),
    ];
    let points = || {
        stations
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| PlotDot::new(i as u64, x, y, 0))
    };
    let (mut regions, mut graph) = (PlotMesh::default(), PlotMesh::default());
    regions.prepare(chart.layout(l), points());
    graph.prepare(chart.layout(r), points());
    graph.triangulate();
    let sites =
        PlotLayer::new(PlotMark::Points(&stations), Style::new().fg(Color::Yellow)).symbol('●');
    let lhs = [
        PlotLayer::new(PlotMark::Voronoi(&regions), Style::new().fg(Color::Cyan)).symbol('·'),
        sites,
    ];
    let rhs = [
        PlotLayer::new(PlotMark::Delaunay(&graph), Style::new().fg(Color::Blue)).symbol('·'),
        sites,
    ];
    terminal
        .draw(|frame| {
            frame.render_widget(cells, left);
            frame.render_widget(chart.layers(&lhs), l);
            frame.render_widget(edges, right);
            frame.render_widget(chart.layers(&rhs), r);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
