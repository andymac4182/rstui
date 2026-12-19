//! Channel history · one million rows. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, VirtualList};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(54, 10)).unwrap();
    use rstui_core::{VirtualAxis, Widget};
    use std::fmt::Write;
    let mut label = String::with_capacity(48);
    let rows = VirtualAxis::uniform(1_000_000, 1);
    let messages = [
        "Releases",
        "Projects",
        "General",
        "Builds",
        "Announcements",
        "Reviews",
        "Search",
        "Settings",
    ];
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Channel history · one million rows");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            let list = VirtualList::new(&rows, |row, rect, buf| {
                label.clear();
                write!(
                    &mut label,
                    "{:>7}    {}",
                    row.index + 1,
                    messages[row.index % messages.len()]
                )
                .unwrap();
                label.as_str().render(rect, buf);
            })
            .pinned(1, 1)
            .offset(812_356);
            frame.render_widget(list, area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
