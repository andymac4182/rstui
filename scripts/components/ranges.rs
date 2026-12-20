fn ranges_updates() {
    use rstui_core::{Terminal, TestBackend};
    use rstui_widgets::{
        CellSource, CellValue, CheckState, Column, RowRanges, RowScope, SearchMode, SortDirection,
        SortKey, TableModel, TableQuery, VirtualTable,
    };
    struct Log;
    impl CellSource for Log {
        fn row_count(&self) -> usize {
            1_000_000_000
        }
        fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
            match column {
                1 => CellValue::Integer(row as i64),
                _ => CellValue::Text(if row % 2 == 0 { "even" } else { "odd" }),
            }
        }
    }
    let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut checks = RowRanges::with_capacity(&Log, 2);
    let mut model = TableModel::new(
        &Log,
        [Column::new(1, "ID", 13), Column::new(2, "Label", 10)],
    )
    .unwrap();
    let key = SortKey::new(1, SortDirection::Ascending);
    let selected = RowScope::Results;
    let draw = |term: &mut Terminal<TestBackend>, checks: &RowRanges, model: &TableModel| {
        let status = checks.row_check(&Log, model, selected).unwrap();
        let table = VirtualTable::new(&Log, model)
            .row_ranges(checks)
            .gutter(status);
        term.draw(|f| f.render_widget(table, f.area())).unwrap();
        status
    };
    let start = snapshot();
    for i in 0..100 {
        let lo = 700_000_000 + i * 10_000;
        let rows = key.sorted_rows(&Log, CellValue::Integer(lo), CellValue::Integer(lo + 9999));
        model.project_window(&Log, rows, TableQuery::default(), SearchMode::Substring);
        checks.set_rows(&Log, &model, RowScope::Source, true);
        assert_eq!(checks.toggle(&Log, (lo + 42) as u64), Some(false));
        assert_eq!(draw(&mut term, &checks, &model), CheckState::Mixed);
        assert_eq!(checks.set_rows(&Log, &model, selected, false), Some(9999));
        assert_eq!(draw(&mut term, &checks, &model), CheckState::Unchecked);
        assert_eq!(checks.len(), 999_990_000);
    }
    check_allocations(
        start,
        "select a billion, split and clear a window and draw from the first frame",
    );

    let sort = [SortKey::new(1, SortDirection::Descending)];
    let query = TableQuery {
        search: "even",
        search_columns: &[2],
        sort: &sort,
        ..TableQuery::default()
    };
    model.project_window(&Log, model.source_window(), query, SearchMode::Substring);
    assert_eq!(model.len(), 5000);
    for i in 0..10 {
        let start = snapshot();
        for flag in [true, false] {
            assert_eq!(checks.set_rows(&Log, &model, selected, flag), Some(5000));
            assert_eq!(
                draw(&mut term, &checks, &model) == CheckState::Checked,
                flag
            );
        }
        if i > 1 {
            check_allocations(
                start,
                "merge scattered checks in a descending projection and draw",
            );
        }
    }
}
