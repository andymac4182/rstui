//! A small editable sheet with a validated paste and a pending edit.
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{
    Block, CellEdits, CellSource, CellValue, Column, EditableCells, Pin, RowScope, TableEditor,
    TableLayout, TableModel, TablePaste, TableQuery, VirtualTable,
};

#[derive(Default)]
pub(crate) struct Schedule {
    revision: u64,
    loads: [[u32; 3]; 6],
}

impl CellSource for Schedule {
    fn row_count(&self) -> usize {
        self.loads.len()
    }
    fn revision(&self) -> u64 {
        self.revision
    }
    fn cell(&self, row: usize, col: u64) -> CellValue<'_> {
        match col {
            0 => CellValue::Text(["Americas", "", "Europe", "", "Pacific", ""][row]),
            1 => CellValue::Text(["Austin", "Seattle", "Dublin", "Berlin", "Tokyo", "Sydney"][row]),
            i => CellValue::Integer(self.loads[row][i as usize - 2].into()),
        }
    }
}

impl EditableCells for Schedule {
    type Error = &'static str;
    fn apply(&mut self, edits: CellEdits<'_>) -> Result<(), Self::Error> {
        let mut next = self.loads;
        for edit in edits {
            let col = edit.key.column;
            if !(2..5).contains(&col) {
                return Err("site names are read-only");
            }
            let value = edit.value.parse().map_err(|_| "expected an integer")?;
            next[edit.key.row as usize][col as usize - 2] = value;
        }
        self.loads = next;
        self.revision += 1;
        Ok(())
    }
}

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(60, 11)).unwrap();
    let mut source = Schedule::default();
    let mut model = TableModel::new(
        &source,
        [
            Column::new(0, "Region", 12).pinned(Pin::Start),
            Column::new(1, "Office", 12),
            Column::new(2, "09:00", 9),
            Column::new(3, "13:00", 9),
            Column::new(4, "17:00", 9),
        ],
    )
    .unwrap();
    model.select(&source, 0, 2, false);
    let mut paste = TablePaste::with_capacity(18, 128);
    paste
        .stage(
            &VirtualTable::new(&source, &model),
            "1\t2\t1\n3\t4\t3\n2\t5\t2\n2\t4\t4\n3\t5\t2\n1\t3\t2",
            18,
            128,
        )
        .unwrap();
    paste.commit(&mut source).unwrap();
    model.project(&source, TableQuery::default());
    model.toggle_row(0);
    model.toggle_row(1);
    let check = model.row_check(&source, RowScope::Results).unwrap();
    let mut layout = TableLayout::default();
    layout.header(0, 0..2, "Offices").unwrap();
    layout.header(0, 2..5, "Staff per shift").unwrap();
    for i in [0, 2, 4] {
        layout.merge(i..i + 2, 0..1).unwrap();
    }
    layout.footer(0, 0..2, "6 offices").unwrap();
    layout.footer(0, 2..5, "Editing local draft").unwrap();
    model.select(&source, 2, 3, false);
    let mut editor = TableEditor::default();
    let view = VirtualTable::new(&source, &model)
        .layout(&layout)
        .gutter(check);
    editor.begin(&view);
    editor.draft_mut().unwrap().set_value("12");
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str(" Staffing   /   Wednesday ");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(view.editor(&editor), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
