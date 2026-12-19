fn array_steady_updates() {
    use rstui_core::{Buffer, Rect, Widget};
    use rstui_widgets::{FieldKind, FieldSpec, FormArray, RepeatableForm};
    let mut rows = FormArray::from_rows((0..10_000).map(|i| {
        (
            i,
            "Target",
            [
                FieldSpec::new(1, "Alerts", FieldKind::Toggle),
                FieldSpec::new(2, "Channel", FieldKind::Text)
                    .initial("#ops")
                    .when_toggle(1, true),
            ],
        )
    }))
    .unwrap();
    let area = Rect::new(0, 0, 400, 120);
    let mut screen = Buffer::empty(area);
    let mut draw = |i: usize| {
        let pos = i * 89 % 10_000;
        rows.select(pos);
        let chosen = rows.selected().unwrap();
        rows.set(chosen, 1, "true");
        assert!(rows.dirty());
        rows.set(chosen, 1, "false");
        assert!(!rows.dirty());
        rows.set(chosen, 1, if i % 2 == 0 { "true" } else { "false" });
        rows.move_to(chosen, (pos + 8) % 10_000);
        let view = RepeatableForm::new(&rows);
        let (_, editor, window) = view.layout(area);
        assert_eq!(window.len(), 120);
        assert_eq!(view.hit_test(area, editor.position()).unwrap().item, chosen);
        screen.reset();
        view.render(area, &mut screen);
        std::hint::black_box(&screen);
        assert!(rows.move_to(chosen,pos));
        rows.set(chosen, 1, "false");
        assert!(!rows.dirty());
    };
    let start = snapshot();
    for i in 0..100 {
        draw(i);
    }
    check_allocations(
        start,
        "10,000 item field array selection, conditional edits, movement, pointer targets and full-screen draw",
    );
    let mut edits = FormArray::from_rows((0..64).map(|i| {
        (
            i,
            "Recipient",
            [
                FieldSpec::new(1, "Name", FieldKind::Text)
                    .reserve_bytes(32)
                    .initial("Lin")
                    .required(),
                FieldSpec::new(2, "Enabled", FieldKind::Toggle),
            ],
        )
    }))
    .unwrap();
    let start = snapshot();
    for i in 0..100 {
        let id = i % 64;
        edits.set(id, 1, "Mina");
        let submitted = edits.begin_submit().unwrap();
        edits.set(id, 1, "Lin");
        assert!(edits.finish_submit(&submitted, Ok(())));
        assert!(edits.dirty());
        let save = edits.begin_submit().unwrap();
        assert!(edits.finish_submit(&save, Ok(())));
        assert!(!edits.dirty());
    }
    check_allocations(
        start,
        "64 item field array validation, save and edits during submission",
    );
}
