fn filters_updates() {
    use rstui_core::{Buffer, Rect, Widget};
    use rstui_widgets::{
        Column, FacetIndex, FacetMenu, FacetSelection, Facets, FilterBar, Predicate, SearchMode,
        TableControls, TableModel, TableQuery,
    };
    let tickets = facet_menu_demo::Tickets;
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut checked = FacetSelection::default();
    let mut counts = Facets::default();
    let mut rules = TableControls::default();
    let mut model = TableModel::new(
        &tickets,
        [Column::new(0, "Title", 10), Column::new(1, "Team", 24)],
    )
    .unwrap();
    rules.toggle_sort(2, true);
    rules.toggle_group(1);
    rules.toggle_group(0);
    for i in 0..12 {
        let start = snapshot();
        checked.toggle(Some("Infrastructure"));
        rules.move_group(0, 1).unwrap();
        let filters = [(1, Predicate::Facet(&checked))];
        let query = TableQuery {
            search: "re",
            search_columns: &[0],
            filters: &filters,
            sort: rules.sorts(),
        };
        model.project_search(&tickets, query, SearchMode::Ranked);
        counts.rebuild(&tickets, 1, &[0, 1], query, SearchMode::Ranked);
        FilterBar::new(&model.columns, &filters).render(area, &mut buf);
        FilterBar::grouping(&model.columns, rules.groups()).render(area, &mut buf);
        if i > 2 {
            check_allocations(start, "rank, reorder and recompute facets");
        }
    }
    let mut index = FacetIndex::new(&counts);
    for i in 0..8 {
        let start = snapshot();
        index.rebuild(&counts, if i % 2 == 0 { "e" } else { "" }, true);
        FacetMenu::new(index.rows(), &checked)
            .window(i, Some(i))
            .render(area, &mut buf);
        check_allocations(start, "change facet search and paint menu");
    }
}
