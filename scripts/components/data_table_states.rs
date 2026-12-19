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
    {
        use rstui_core::{Constraint,Line,Span,Style,Color};
        use rstui_widgets::{DataColumn,DataRow,DataTable,DataTableState,CellField,CellSelectState,data_table::project};
        let columns=[
            DataColumn::new("Role").width(Constraint::Length(12)).field(CellField::select(["dev","ops","qa","pm"])),
            DataColumn::new("Review").width(Constraint::Length(10)).field(CellField::Checkbox),
            DataColumn::new("Run").width(Constraint::Length(10)).field(CellField::Switch),
        ];
        let rows=[
            DataRow::new([
                Line::raw("ops"),
                Line::from(vec![Span::raw(" y"),Span::styled("eS ",Style::new().fg(Color::Cyan))]),
                Line::raw("on"),
            ]),
            DataRow::text(["qa","N"," X "]),
        ];
        let mut state=DataTableState::new();
        state.begin_edit(0,0);
        let mut dropdown=CellSelectState::new();
        dropdown.open(Some(1));
        let visual=project(&columns,&rows,&state);
        paint!(DataTable::new(&columns,&rows,&visual,&state).cell_select(&dropdown));
        paint!(DataTable::new(&columns,&rows,&visual,&state));
    }
