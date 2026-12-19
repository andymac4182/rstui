    {
        use rstui_widgets::{DataColumn,DataRow,DataTable,DataTableState,data_table::project};
        let columns = [DataColumn::new("Service"),DataColumn::new("Zone"),DataColumn::new("λ".repeat(300))];
        let rows = [DataRow::new(["Search","West","1"]).group("West")];
        let mut state=DataTableState::default();
        state.set_group_by(Some(1));
        state.toggle_sort(0);
        let visual=project(&columns,&rows,&state);
        paint!(DataTable::new(&columns,&rows,&visual,&state).config(true));
    }
