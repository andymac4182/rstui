fn sheet_updates() {
    use rstui_core::{Buffer, Rect, Widget};
    let area = Rect::new(0, 0, 400, 120);
    let mut actual = Buffer::empty(area);
    // Editing, decoding and copying reuse buffers, even with hidden
    // columns, multiline TSV values and redirected merged cell owners.
    {
        use rstui_widgets::{
            Column, TableEditor, TableLayout, TableModel, TablePaste, VirtualTable,
        };
        let source = sheet_demo::Schedule::default();
        let mut model =
            TableModel::new(&source, (0..5).map(|i| Column::new(i, "Shift", 14))).unwrap();
        model.columns.show(1, false);
        model.select(&source, 0, 1, false);
        let mut editor = TableEditor::default();
        let mut layout = TableLayout::default();
        layout.merge(0..2, 0..1).unwrap();
        let mut paste = TablePaste::with_capacity(4, 64);
        let mut output = String::with_capacity(64);
        for i in 0..8 {
            let start = snapshot();
            model.select(&source, i % 2, 1, false);
            let table = VirtualTable::new(&source, &model).layout(&layout);
            assert!(editor.begin(&table));
            editor.draft_mut().unwrap().insert_char('9');
            paste.stage(&table, "1\t2\n3\t4", 4, 64).unwrap();
            assert_eq!(paste.edits().len(), 4);
            output.clear();
            model.write_quoted_tsv(&source, &mut output).unwrap();
            table.editor(&editor).render(area, &mut actual);
            editor.cancel();
            if i > 1 {
                check_allocations(start, "table draft, paste, copy and render");
            }
        }
    }
}
