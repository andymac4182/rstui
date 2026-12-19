//! Calendar · frozen row and column. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, VirtualGrid};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(57, 9)).unwrap();
    use rstui_core::{VirtualAxis, Widget};
    let rows = VirtualAxis::uniform(1_000_000, 1);
    let cols = VirtualAxis::measured([10, 9, 9, 9, 9, 9]);
    let days = ["Time", "Mon", "Tue", "Wed", "Thu", "Fri"];
    let hours = ["08:00", "09:00", "10:00", "11:00", "12:00", "13:00"];
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Calendar · frozen row and column");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            let grid = VirtualGrid::new(&rows, &cols, |row, col, rect, buf| {
                let slot = (row.index + 5) % 6;
                let label = if row.index == 0 {
                    days[col.index]
                } else if col.index == 0 {
                    hours[slot]
                } else if slot == 4 {
                    "Lunch"
                } else if (slot + col.index) % 3 == 0 {
                    "Sync"
                } else {
                    "·"
                };
                label.render(rect, buf);
            })
            .pinned(1, 0, 1, 0)
            .offsets(120_000, 0);
            frame.render_widget(grid, area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
