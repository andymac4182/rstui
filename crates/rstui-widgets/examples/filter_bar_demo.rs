//! Removable search chips, nested grouping and secondary sort priorities.
use rstui_core::{Rect, Terminal, TestBackend};
use rstui_widgets::{Block, CellValue, Column, Columns, FilterBar, Predicate, TableControls};

fn main() {
    let columns = Columns::new([
        Column::new(1, "Team", 20),
        Column::new(2, "Status", 12),
        Column::new(3, "Age", 8),
        Column::new(4, "Owner", 16),
    ])
    .unwrap();
    let filters = [
        (2, Predicate::Equal(CellValue::Text("Open"))),
        (
            3,
            Predicate::Between(CellValue::Integer(1), CellValue::Integer(7)),
        ),
        (4, Predicate::Missing(false)),
    ];
    let mut controls = TableControls::default();
    controls.toggle_group(1);
    controls.toggle_group(4);
    controls.toggle_sort(3, true);
    controls.toggle_sort(3, true);
    controls.toggle_sort(1, true);
    let mut terminal = Terminal::new(TestBackend::new(60, 9)).unwrap();
    terminal
        .draw(|frame| {
            for (row, (title, strip)) in [
                (" Filters ", FilterBar::new(&columns, &filters)),
                (
                    " Group by ",
                    FilterBar::grouping(&columns, controls.groups()),
                ),
                (" Sort by ", FilterBar::sorting(&columns, controls.sorts())),
            ]
            .into_iter()
            .enumerate()
            {
                let panel = Block::bordered().title_str(title);
                let rect = Rect::new(0, row as u16 * 3, frame.area().width, 3);
                let area = panel.inner(rect);
                frame.render_widget(panel, rect);
                frame.render_widget(strip.window(0, (row == 1).then_some(1)), area);
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
