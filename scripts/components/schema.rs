fn schema_updates() {
    use rstui_core::{Buffer, Rect, Widget};
    use rstui_widgets::{FieldKind, FieldSpec, FormModel, GeneratedForm};
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut form = FormModel::new((0..10_000).map(|n| {
        FieldSpec::new(n, "Retention", FieldKind::Integer { min: 1, max: 365 }).initial("180")
    }))
    .unwrap();
    for i in 0..12 {
        let start = snapshot();
        let id = if i % 2 == 0 { 0 } else { 9999 };
        form.focus(id);
        form.set(id, "-");
        assert!(form.begin_submit().is_err());
        GeneratedForm::new(&form).render(area, &mut buf);
        form.set(id, if i % 4 < 2 { "180" } else { "365" });
        let token = form.begin_submit().unwrap();
        assert!(form.finish_submit(&token, Ok(())));
        GeneratedForm::new(&form)
            .compact(true)
            .render(area, &mut buf);
        if i >= 2 {
            check_allocations(
                start,
                "10,000 generated fields, invalid edits, submission and focus",
            );
        }
    }
}
