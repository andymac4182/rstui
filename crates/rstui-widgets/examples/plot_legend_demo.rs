//! Grouped values at a selected time with a muted series.
use rstui_core::{Color, Style, Terminal, TestBackend};
use rstui_widgets::{Block, LegendItem, PlotLegend};

fn main() {
    let items = [
        LegendItem::new(8, "API", Style::new().fg(Color::Cyan)).value("138 ms"),
        LegendItem::new(11, "Queue", Style::new().fg(Color::Yellow))
            .value("46 ms")
            .symbol('◆'),
        LegendItem::new(24, "Cache", Style::new())
            .value("3 ms")
            .visible(false),
        LegendItem::new(45, "Workers", Style::new().fg(Color::Magenta)).value("84 ms"),
    ];
    let mut terminal = Terminal::new(TestBackend::new(42, 6)).unwrap();
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Latency    14:06:21 ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(PlotLegend::new(&items).window(0, Some(1)), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
