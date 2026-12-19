//! Hierarchy with an open detail row and a collapsed project.
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{
    Block, CellSource, CellValue, Column, RowLink, TableModel, TableTree, TreeSource, VirtualTable,
};

pub(crate) struct Plan;
impl CellSource for Plan {
    fn row_count(&self) -> usize {
        8
    }
    fn cell(&self, row: usize, col: u64) -> CellValue<'_> {
        match col {
            0 => CellValue::Text(
                [
                    "Desktop release",
                    "Core",
                    "Scrolling",
                    "Input",
                    "Examples",
                    "Chat",
                    "Server release",
                    "Indexing",
                ][row],
            ),
            1 => CellValue::Text(
                [
                    "In progress",
                    "Ready",
                    "Ready",
                    "Ready",
                    "Testing",
                    "Testing",
                    "Waiting",
                    "Waiting",
                ][row],
            ),
            2 => CellValue::Text(["Lou", "Sam", "Jo", "Ari", "Bo", "Nora", "Pat", "Al"][row]),
            _ => CellValue::Empty,
        }
    }
}
impl TreeSource for Plan {
    fn link(&self, row: usize) -> RowLink {
        let parent = match row {
            1 | 4 => Some(0),
            2 | 3 => Some(1),
            5 => Some(4),
            7 => Some(6),
            _ => None,
        };
        RowLink {
            parent,
            detail: (row == 2).then_some(1002),
        }
    }
    fn detail(&self, _: usize, col: u64) -> CellValue<'_> {
        if col == 0 {
            CellValue::Text("Passes at 400×120")
        } else {
            CellValue::Empty
        }
    }
}
fn main() {
    let columns = [
        Column::new(0, "Work", 28),
        Column::new(1, "Status", 14),
        Column::new(2, "Owner", 10),
    ];
    let input = TableModel::new(&Plan, columns.clone()).unwrap();
    let mut tree = TableTree::default();
    tree.restore([6], [2]);
    tree.project(&Plan, &input, false).unwrap();
    let rows = tree.view(&Plan);
    let model = TableModel::new(&rows, columns).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(56, 11)).unwrap();
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str(" Milestones ");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(VirtualTable::new(&rows, &model).tree_column(0), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
