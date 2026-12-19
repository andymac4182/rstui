fn tree_rows_updates() {
    use rstui_core::{Buffer, Rect, Widget};
    use rstui_widgets::{Column, TableModel, TableQuery, TableTree, VirtualTable};
    let source = tree_table_demo::Plan;
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let columns = [Column::new(0, "Name", 42), Column::new(1, "Status", 16)];
    let input = TableModel::new(&source, columns.clone()).unwrap();
    let mut display = TableModel::new(&source, columns).unwrap();
    let mut tree = TableTree::default();
    for i in 0..10 {
        let start = snapshot();
        tree.project(&source, &input, false).unwrap();
        tree.toggle_detail(2).unwrap();
        tree.toggle(6).unwrap();
        let rows = tree.view(&source);
        display.project(&rows, TableQuery::default());
        VirtualTable::new(&rows, &display)
            .tree_column(0)
            .render(area, &mut buf);
        if i >= 2 {
            check_allocations(start, "tree rebuild, disclosure, details and painting");
        }
    }
}
