//! Message counters · one million channels. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, CellSource, CellValue, Column, Pin, TableModel, VirtualTable};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(58, 12)).unwrap();
    struct Traffic;
    impl CellSource for Traffic {
        fn row_count(&self) -> usize {
            1_000_000
        }
        fn cell(&self, row: usize, col: u64) -> CellValue<'_> {
            match col {
                1 => CellValue::Integer(row as i64),
                2 => CellValue::Text(["support", "sales", "design", "release"][row % 4]),
                3 => CellValue::Integer(((row * 721) % 4321) as i64),
                _ => CellValue::Integer(((row * 19) % 51) as i64),
            }
        }
    }
    let mut table = TableModel::new(
        &Traffic,
        [
            Column::new(1, "Channel ID", 14).pinned(Pin::Start),
            Column::new(2, "Team", 15),
            Column::new(3, "Messages", 16),
            Column::new(4, "Unread", 11),
        ],
    )
    .unwrap();
    table.select(&Traffic, 123_458, 2, false);
    table.select(&Traffic, 123_460, 3, true);
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Message counters · one million channels");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(
                VirtualTable::new(&Traffic, &table).offsets(123_456, 0),
                area,
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
