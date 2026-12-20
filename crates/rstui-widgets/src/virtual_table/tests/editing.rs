use super::*;

#[derive(Default)]
struct Sheet {
    version: u64,
    cells: [[String; 3]; 3],
}
impl CellSource for Sheet {
    fn row_count(&self) -> usize {
        3
    }
    fn revision(&self) -> u64 {
        self.version
    }
    fn row_id(&self, index: usize) -> u64 {
        90 + index as u64
    }
    fn cell(&self, r: usize, col: u64) -> CellValue<'_> {
        CellValue::Text(&self.cells[r][col as usize])
    }
}
impl EditableCells for Sheet {
    type Error = &'static str;
    fn apply(&mut self, updates: CellEdits<'_>) -> Result<(), Self::Error> {
        if updates.clone().any(|entry| entry.value == "invalid") {
            return Err("invalid field");
        }
        for change in updates {
            self.cells[change.key.row as usize - 90][change.key.column as usize] =
                change.value.to_owned();
        }
        self.version += 1;
        Ok(())
    }
}
fn sheet_model(s: &Sheet) -> TableModel {
    let mut model = TableModel::new(s, (0..3).map(|id| Column::new(id, "Item", 7))).unwrap();
    model.select(s, 0, 0, false);
    model
}

#[test]
fn paste_validates_geometry_and_quoting_before_writing() {
    let mut sheet = Sheet::default();
    let m = sheet_model(&sheet);
    let mut paste = TablePaste::with_capacity(10, 120);
    for (input, why) in [
        ("a\tb\nc", PasteError::Ragged),
        ("\"one", PasteError::Quoting),
        ("\"one\"x", PasteError::Quoting),
        ("1\t2\t3\t4", PasteError::Outside),
        ("a\nb\nc\nd", PasteError::Outside),
    ] {
        let grid = VirtualTable::new(&sheet, &m);
        assert_eq!(paste.stage(&grid, "ok", 1, 2), Ok(1));
        assert_eq!(paste.stage(&grid, input, 12, 100), Err(why));
        assert_eq!(paste.edits().len(), 0);
        assert_eq!(paste.commit(&mut sheet), Err(EditError::Inactive));
    }
    let grid = VirtualTable::new(&sheet, &m);
    assert_eq!(
        paste.stage(&grid, "foo\tbar", 1, 100),
        Err(PasteError::Limit)
    );
    assert_eq!(paste.stage(&grid, "🍋", 5, 3), Err(PasteError::Limit));
    assert_eq!(paste.stage(&grid, "ok\tinvalid", 2, 100), Ok(2));
    assert_eq!(
        paste.commit(&mut sheet),
        Err(EditError::Rejected("invalid field"))
    );
    assert_eq!(paste.edits().len(), 2);
    assert_eq!(sheet.version, 0);
    assert!(sheet.cells[0][0].is_empty());
    sheet.version += 1;
    assert_eq!(paste.commit(&mut sheet), Err(EditError::Stale));
}

#[test]
fn clipboard_round_trip_handles_unicode_newlines_quotes_hidden_columns_and_empty_fields() {
    let mut sheet = Sheet::default();
    let mut m = sheet_model(&sheet);
    m.columns.show(1, false);
    m.columns.move_to(2, 0);
    m.select(&sheet, 0, 0, false);
    let mut paste = TablePaste::default();
    let text = "\"a\tb\"\t\"\"\"café\"\"\"\r\n\"三\r\nfour\"\t\r\n";
    assert_eq!(
        paste.stage(&VirtualTable::new(&sheet, &m), text, 4, 80),
        Ok(4)
    );
    assert_eq!(paste.commit(&mut sheet), Ok(4));
    assert_eq!(sheet.cells[0][2], "a\tb");
    assert_eq!(sheet.cells[0][0], "\"café\"");
    assert_eq!(sheet.cells[1][2], "三\r\nfour");
    assert_eq!(sheet.cells[0][1], "");
    m.project(&sheet, TableQuery::default());
    m.select(&sheet, 1, 1, true);
    let mut out = String::new();
    assert_eq!(m.write_quoted_tsv(&sheet, &mut out).unwrap(), 4);
    m.select(&sheet, 0, 0, false);
    paste
        .stage(&VirtualTable::new(&sheet, &m), &out, 4, 80)
        .unwrap();
    let copy: Vec<_> = paste.edits().map(|c| c.value).collect();
    assert_eq!(copy, ["a\tb", "\"café\"", "三\r\nfour", ""]);
}

#[test]
fn merged_navigation_prevents_double_writes_and_commits_to_stable_owner() {
    let mut sheet = Sheet::default();
    sheet.cells[0][0] = "start".into();
    let mut m = sheet_model(&sheet);
    let mut spans = TableLayout::default();
    spans.merge(0..2, 0..2).unwrap();
    spans.step(&mut m, &sheet, 1, 0, false);
    assert_eq!(m.active(), Some((2, 0)));
    spans.step(&mut m, &sheet, -1, 0, false);
    assert_eq!(m.active(), Some((0, 0)));
    spans.step(&mut m, &sheet, 0, 1, false);
    assert_eq!(m.active(), Some((0, 2)));
    m.select(&sheet, 1, 1, false);
    let table = VirtualTable::new(&sheet, &m).layout(&spans);
    let mut editor = TableEditor::default();
    assert!(editor.begin(&table));
    assert_eq!(editor.key(), Some(CellKey::new(90, 0)));
    assert_eq!(editor.draft().unwrap().value(), "start");
    editor.draft_mut().unwrap().set_value("invalid");
    assert_eq!(
        editor.commit(&mut sheet),
        Err(EditError::Rejected("invalid field"))
    );
    assert_eq!(editor.draft().unwrap().value(), "invalid");
    editor.draft_mut().unwrap().set_value("edited");
    let mut buf = Buffer::empty(Rect::new(0, 0, 24, 5));
    VirtualTable::new(&sheet, &m)
        .layout(&spans)
        .editor(&editor)
        .render(buf.area(), &mut buf);
    assert_eq!(buf.get(Position::new(0, 1)).unwrap().symbol, 'e');
    editor.commit(&mut sheet).unwrap();
    assert_eq!(sheet.cells[0][0], "edited");
    assert!(editor.key().is_none());
    m.project(&sheet, TableQuery::default());
    m.select(&sheet, 0, 0, false);
    let mut paste = TablePaste::default();
    let table = VirtualTable::new(&sheet, &m).layout(&spans);
    assert_eq!(
        paste.stage(&table, "A\tB", 2, 10),
        Err(PasteError::Duplicate(CellKey::new(90, 0)))
    );
    assert!(editor.begin(&table));
    sheet.version += 1;
    assert_eq!(editor.commit(&mut sheet), Err(EditError::Stale));
    editor.cancel();
    assert_eq!(editor.commit(&mut sheet), Err(EditError::Inactive));
}

/// Compare both export modes to a character-at-a-time implementation,
/// including adjacent separators, literal quotes, and multibyte boundaries.
#[test]
fn copy_fields_preserves_all_text_between_delimiters() {
    let mut sheet = Sheet::default();
    let model = sheet_model(&sheet);
    let parts = [
        "", "éñ", "水", "\r\n", "\"", "\t", "🙂\"'", "a\u{301}", "\"\t\n",
    ];
    let mut out = String::new();
    for a in parts {
        for b in parts {
            for c in parts {
                let value = format!("{a}{b}{c}");
                sheet.cells[0][0].clone_from(&value);
                out.clear();
                assert_eq!(model.write_tsv(&sheet, &mut out), Ok(1));
                assert_eq!(out, value.replace(['\t', '\n', '\r'], " "));
                out.clear();
                assert_eq!(model.write_quoted_tsv(&sheet, &mut out), Ok(1));
                let encoded = if value.is_empty() || value.contains(['"', '\t', '\n', '\r']) {
                    format!("\"{}\"", value.replace('"', "\"\""))
                } else {
                    value
                };
                assert_eq!(out, encoded);
            }
        }
    }
}
