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
