//! Columns · select, move or pin. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, Column, ColumnMenu, Columns, Pin};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(46, 7)).unwrap();
    let cols = Columns::new([
        Column::new(1, "Channel", 25).pinned(Pin::Start),
        Column::new(2, "Owner", 12),
        Column::new(3, "Muted", 8).visible(false),
        Column::new(4, "Messages", 10),
        Column::new(5, "Unread", 7).pinned(Pin::End),
    ])
    .unwrap();
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Columns · select, move or pin");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(ColumnMenu::new(&cols).window(0, Some(2)), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
