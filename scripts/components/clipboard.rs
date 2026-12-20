fn clipboard_updates() {
    use rstui_crossterm::clipboard::{Clipboard, Osc52};
    use rstui_widgets::{CellSource, CellValue, Column, TableModel, TablePaste, VirtualTable};

    const N: usize = 20 * 120;
    const LIMIT: usize = 64 * 1024;
    struct Sheet;
    impl CellSource for Sheet {
        fn row_count(&self) -> usize {
            120
        }
        fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
            CellValue::Text(value(row, column))
        }
    }
    fn value(row: usize, column: u64) -> &'static str {
        [
            "Alpha\t\"β\"\nreview",
            "",
            "Alice and the team",
            "Beta\r\n#2 🦊",
        ][(row + column as usize) % 4]
    }
    let mut table = TableModel::new(&Sheet, (0..20).map(|i| Column::new(i, "Team", 20))).unwrap();
    table.select(&Sheet, 119, 19, false);
    table.select(&Sheet, 0, 0, true);
    let mut paste = TablePaste::with_capacity(N, LIMIT);
    let mut clip = Clipboard::with_capacity(LIMIT);
    let mut small = Clipboard::with_capacity(150);
    small.set("previous").unwrap();
    let mut buf = Vec::with_capacity(LIMIT.div_ceil(3) * 4 + 32);
    let start = snapshot();
    for route in [Osc52::Direct, Osc52::Tmux] {
        assert!(
            small
                .try_write(|out| table.write_quoted_tsv(&Sheet, out))
                .is_err()
        );
        assert_eq!(small.text(), "previous");
        let count = clip
            .try_write(|out| table.write_quoted_tsv(&Sheet, out))
            .unwrap();
        assert_eq!(count, N);
        buf.clear();
        route.write_to(&mut buf, clip.text()).unwrap();
        assert!(buf.len() > 32 * 1024);
        let view = VirtualTable::new(&Sheet, &table);
        assert_eq!(paste.stage(&view, clip.text(), N, LIMIT).unwrap(), N);
        for (i, edit) in paste.edits().into_iter().enumerate() {
            assert_eq!(
                (edit.key.row, edit.key.column),
                ((i / 20) as u64, (i % 20) as u64)
            );
            assert_eq!(edit.value, value(i / 20, (i % 20) as u64));
        }
    }
    check_allocations(start, "2,400-cell quoted table, OSC 52 and paste");
}
