//! Nested navigation and a section switch over a channel timeline.
use rstui_core::{Line, Style, Stylize, Terminal, TestBackend};
use rstui_widgets::{Block, Paragraph, RouteOutlet};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(54, 10)).unwrap();
    let path = ["Northwind", "Channels", "#builds"].map(Line::raw);
    let tabs = ["All", "Unread", "Mentions"].map(Line::raw);
    let rows = "\n  09:12   Em      Preview ready on macOS\n  09:18   Kim     Review requested\n  09:23   Sam     Four checks passed";
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str(" Messages ");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            let outlet = RouteOutlet::new(&path, Paragraph::plain(rows))
                .sections(&tabs, 1)
                .styles(
                    Style::new(),
                    Style::new().cyan().bold(),
                    Style::new().cyan().reversed(),
                );
            frame.render_widget(outlet, area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
