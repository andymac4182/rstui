    {
        use rstui_devtools::{Inspector, InspectorPanel, InspectorState, panels::{FormPanel, TablePanel, ViewportPanel}};
        thread_local! {
            static FIELDS: rstui_widgets::FormState = {
                let mut form = rstui_widgets::FormState::new();
                for id in 0..10_000 {
                    form.register(id, "Field");
                    if id%13==0 {form.validate(id,Err("Incomplete".into()));}
                }
                form
            };
        }
        let grid = rstui_widgets::VirtualTable::new(&Events,&table)
            .offsets(400_000,35)
            .pinned_rows(1,1);
        grid.with_windows(area,|_,row_window,col_window|{
            FIELDS.with(|fields|{
                let windows=[("Rows",row_window),("Columns",col_window)];
                let panels: &[&dyn InspectorPanel] = &[
                    &ViewportPanel::new(&windows),
                    &TablePanel::new(&Events,&table),
                    &FormPanel::new(fields).show_labels(true).show_errors(true),
                ];
                let mut navigation = InspectorState::default();
                for (i, key) in [1,4,9_997].into_iter().enumerate() {
                    navigation.select_panel(i);
                    navigation.select(key);
                    paint!(Inspector::new(panels,&navigation));
                }
            });
        });
    }
