fn conditional_updates() {
    use rstui_core::{Buffer, Position, Rect, Widget};
    use rstui_widgets::{FieldKind, FieldSpec, FormModel, GeneratedForm};
    let mut form = FormModel::new(
        std::iter::once(FieldSpec::new(0, "Show checks", FieldKind::Toggle)).chain(
            (1..=10_000).map(|id| {
                FieldSpec::new(id, "Required", FieldKind::Toggle)
                    .required()
                    .when_toggle(0, true)
                    .initial("true")
            }),
        ),
    )
    .unwrap();
    let rect = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(rect);
    let mut draw = |i: usize| {
        let expanded = i % 2 == 0;
        assert!(form.set(0, if expanded { "true" } else { "false" }));
        if expanded {
            assert!(form.focus(10_000));
        }
        assert_eq!(form.active_count(), if expanded { 10_001 } else { 1 });
        assert_eq!(
            form.state().focused(),
            Some(if expanded { 10_000 } else { 0 })
        );
        let ticket = form.begin_submit().unwrap();
        assert!(form.finish_submit(&ticket, Ok(())));
        let view = GeneratedForm::new(&form);
        let hit = view.hit_test(rect, Position::new(200, 119));
        assert_eq!(hit, expanded.then_some(10_000));
        buf.reset();
        view.render(rect, &mut buf);
        std::hint::black_box(&buf);
    };
    let start = snapshot();
    for i in 0..100 {
        draw(i);
    }
    check_allocations(
        start,
        "toggle 10,000 required fields, restore focus, validate, submit and draw",
    );

    // Move a scattered group, then move the contiguous block. Removing
    // the group invalidates a check at the far end of a dependency cycle.
    use rstui_widgets::FormState;
    let mut state = FormState::new();
    for id in 0..10_000 {
        assert!(state.append(id % 2, id, "Entry"));
    }
    for id in 0..10_000 {
        assert!(state.link(id, (id + 1) % 10_000));
    }
    let ticket = state.start_validation(9999).unwrap();
    let start = snapshot();
    assert!(state.move_group(0, 2500));
    assert!(state.move_group(0, 5000));
    assert!(state.focus(8));
    assert_eq!(state.remove_group(0), 5000);
    assert_eq!(state.focused(), Some(9999));
    assert!(!state.finish_validation(&ticket, Ok(())));
    for (i, f) in state.fields().iter().enumerate() {
        assert_eq!(state.position(f.id()), Some(i));
        assert_eq!(f.id(), i as u64 * 2 + 1);
    }
    check_allocations(
        start,
        "move and delete 5,000 fields with cyclic validation links",
    );
}
