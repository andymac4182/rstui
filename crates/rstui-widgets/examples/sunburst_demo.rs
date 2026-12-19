//! Two levels of storage use. Select a node with Sunburst::hit_test and prepare with its ID to zoom.
use rstui_core::{Color, Rect, Style, Terminal, TestBackend};
use rstui_widgets::{Block, PlotScale, PolarLayer, PolarMark, PolarPlot, SunNode, Sunburst};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(58, 17)).unwrap();
    let disk = PlotScale::linear(0., 1.);
    let plot = PolarPlot::new(disk, disk).hole(0.2);
    let files = Style::new().fg(Color::Cyan);
    let builds = Style::new().fg(Color::Yellow);
    let rows = [
        SunNode::new(0, 0, 0, files),
        SunNode::new(1, 1, 34, files).symbol('▓'),
        SunNode::new(2, 1, 26, files).symbol('▒'),
        SunNode::new(3, 0, 0, builds).symbol('░'),
        SunNode::new(4, 1, 25, builds).symbol('+'),
        SunNode::new(5, 1, 15, builds).symbol('='),
    ];
    let outer = terminal.backend().buffer().area();
    let block = Block::bordered().title_str(" Storage   100 GB ");
    let body = block.inner(outer);
    let rect = Rect::new(body.x, body.y, body.width.saturating_sub(23), body.height);
    let mut tree = Sunburst::default();
    tree.prepare(plot.layout(rect), rows, None).unwrap();
    let layers = [PolarLayer::new(
        PolarMark::Sunburst(&tree, None),
        Style::new(),
    )];
    terminal
        .draw(|frame| {
            frame.render_widget(block, outer);
            frame.render_widget(plot.layers(&layers), rect);
            for (i, line) in [
                "█  Files      60 GB",
                "   ▓  Photos  34",
                "   ▒  Music   26",
                "",
                "░  Builds     40 GB",
                "   +  Cache   25",
                "   =  Logs    15",
            ]
            .into_iter()
            .enumerate()
            {
                frame.render_widget(
                    line,
                    Rect::new(rect.right() + 1, body.y + 4 + i as u16, 22, 1),
                );
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
