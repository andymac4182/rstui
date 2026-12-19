    let mut spans = rstui_widgets::TableLayout::default();
    spans.header(0,0..3,"Pinned and scrolling").unwrap();
    spans.header(0,3..100,"Counters").unwrap();
    spans.merge(400_002..400_005, 5..9).unwrap();
    spans.footer(0,0..5,"Total").unwrap();
    let mut edit = rstui_widgets::TableEditor::default();
    let view = rstui_widgets::VirtualTable::new(&Events, &table)
        .offsets(400_000, 35).pinned_rows(1, 1)
        .layout(&spans).gutter(rstui_widgets::CheckState::Mixed);
    assert!(edit.begin(&view));
    paint!(view.editor(&edit));
    // Stress the visible column projection with a dense numeric grid.
    let mut narrow = rstui_widgets::TableModel::new(
        &Events,
        (0..1024).map(|i| rstui_widgets::Column::new(i, "N", 2)),
    ).unwrap();
    narrow.columns.pin(0, rstui_widgets::Pin::Start);
    narrow.select(&Events, 400_002, 5, false);
    narrow.select(&Events, 400_015, 12, true);
    paint!(
        rstui_widgets::VirtualTable::new(&Events, &narrow)
            .offsets(400_000, 35)
            .pinned_rows(1, 1)
    );
