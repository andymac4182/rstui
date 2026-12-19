use super::*;
use rstui_core::{Buffer, Position, Rect, Widget};

fn form() -> FormModel {
    FormModel::new([
        FieldSpec::new(3, "Keep days", FieldKind::Integer { min: 1, max: 100 })
            .initial("4")
            .step(3)
            .required(),
        FieldSpec::new(1, "Name", FieldKind::Text)
            .required()
            .validate(|v| {
                if v.contains(' ') {
                    Err("No spaces")
                } else {
                    Ok(())
                }
            }),
        FieldSpec::new(2, "Repeat", FieldKind::Masked)
            .matches(1)
            .required(),
        FieldSpec::new(4, "Email", FieldKind::Toggle)
            .required()
            .step(3),
        FieldSpec::new(5, "Theme", FieldKind::choices(["Dark", "Light"])).step(3),
    ])
    .unwrap()
}
#[test]
fn keyboard_only_validation_navigation_and_retry() {
    use KeyCode::*;
    let mut f = form();
    assert_eq!(f.key(Enter), FormAction::Blocked(SubmitBlocked::Invalid(1)));
    assert!(f.state().field(1).unwrap().touched());
    assert!(f.set(1, "bad text"));
    assert_eq!(f.state().field(1).unwrap().error(), Some("No spaces"));
    assert!(f.set(1, "日"));
    assert_eq!(f.key(Tab), FormAction::Moved);
    assert_eq!(f.state().focused(), Some(2));
    assert_eq!(f.key(Char('日')), FormAction::Edited(2));
    assert_eq!(f.key(Enter), FormAction::Step(3));
    assert_eq!(f.key(BackTab), FormAction::Step(0));
    assert_eq!(f.key(Enter), FormAction::Step(3));
    assert_eq!(f.key(Backspace), FormAction::Edited(3));
    assert_eq!(f.key(Char('-')), FormAction::Edited(3));
    assert!(f.integer(3).is_none());
    assert_eq!(f.key(Enter), FormAction::Blocked(SubmitBlocked::Invalid(3)));
    f.set(3, "20");
    assert_eq!(f.integer(3), Some(20));
    f.key(Tab);
    assert_eq!(f.key(Char(' ')), FormAction::Edited(4));
    assert_eq!(f.checked(4), Some(true));
    f.key(Tab);
    f.key(Right);
    assert_eq!(f.value(5), Some("Dark"));
    f.key(Left);
    assert_eq!(f.value(5), Some("Light"));
    assert_eq!(f.key(Enter), FormAction::Submit);
    let ticket = f.begin_submit().unwrap();
    assert!(f.finish_submit(&ticket, Err("offline".into())));
    assert!(f.state().dirty());
    assert_eq!(f.state().submit_error(), Some("offline"));
    let retry = f.begin_submit().unwrap();
    assert!(f.finish_submit(&retry, Ok(())));
    assert!(!f.state().dirty());
    f.set(1, "New");
    assert!(matches!(f.begin_submit(), Err(SubmitBlocked::Invalid(2))));
    assert_eq!(f.step(), 0);
    assert_eq!(f.state().focused(), Some(2));
    f.reset();
    assert_eq!(f.value(1), Some("日"));
}

#[test]
fn later_edits_and_reversions_compare_with_the_accepted_snapshot() {
    let mut f =
        FormModel::new([FieldSpec::new(1, "Topic", FieldKind::Text).initial("before")]).unwrap();
    f.set(1, "sent");
    let job = f.begin_submit().unwrap();
    f.set(1, "before");
    assert!(f.finish_submit(&job, Ok(())));
    assert!(f.state().dirty());
    assert_eq!(f.value(1), Some("before"));
    f.reset();
    assert_eq!(f.value(1), Some("sent"));
    f.set(1, "later");
    let stale = f.begin_submit().unwrap();
    f.reset();
    assert!(!f.finish_submit(&stale, Ok(())));
    assert_eq!(f.value(1), Some("sent"));
}

#[test]
fn changed_confirmation_requires_a_new_remote_reply() {
    let mut f = FormModel::new([
        FieldSpec::new(1, "Project", FieldKind::Text).initial("one"),
        FieldSpec::new(2, "Confirm", FieldKind::Text)
            .initial("one")
            .matches(1)
            .remote(),
    ])
    .unwrap();
    let now = Instant::now();
    assert_eq!(f.advance(), Err(SubmitBlocked::Pending(2)));
    assert!(f.schedule(2, now));
    let old = f.take_due(now).unwrap();
    f.set(1, "two");
    assert!(!f.finish_validation(&old, Ok(())));
    assert!(!f.schedule(2, now));
    f.set(2, "two");
    assert!(f.schedule(2, now));
    let new = f.take_due(now).unwrap();
    assert!(f.finish_validation(&new, Ok(())));
    assert_eq!(f.advance(), Ok(false));
}

#[test]
fn malformed_definitions_fail_before_editing() {
    assert!(matches!(
        FormModel::new([FieldSpec::new(4, "X", FieldKind::Text).matches(42)]),
        Err(SchemaError::Dependency(4))
    ));
    assert!(matches!(
        FormModel::new([
            FieldSpec::new(2, "A", FieldKind::Text),
            FieldSpec::new(2, "B", FieldKind::Text)
        ]),
        Err(SchemaError::Duplicate(2))
    ));
    assert!(matches!(
        FormModel::new([FieldSpec::new(1, "Q", FieldKind::choices(["x", "x"]))]),
        Err(SchemaError::Definition(1))
    ));
    let mut empty = FormModel::new([]).unwrap();
    assert_eq!(empty.key(KeyCode::Tab), FormAction::Ignored);
    assert_eq!(empty.advance(), Ok(false));
}

#[test]
fn generated_controls_follow_focus_clip_and_mask() {
    let mut f = FormModel::new(
        (0..10_000).map(|i| FieldSpec::new(i, "Field", FieldKind::Masked).initial("secret")),
    )
    .unwrap();
    let area = Rect::new(3, 4, 400, 120);
    for id in [9999, 0, 9990, 1] {
        f.focus(id);
        let mut buf = Buffer::empty(area);
        let view = GeneratedForm::new(&f);
        assert_eq!(view.fields(area).count(), 60);
        let item = view.fields(area).find(|v| v.id == id).unwrap();
        assert_eq!(view.hit_test(area, item.control.position()), Some(id));
        assert_eq!(view.hit_test(area, item.feedback.position()), Some(id));
        assert_eq!(view.hit_test(area, Position::new(1, 1)), None);
        view.render(area, &mut buf);
        let row = buf.row_slice(item.control.y, item.control.x..item.control.right());
        assert!(!row.iter().any(|c| "secret".contains(c.symbol)));
        view.render(Rect::ZERO, &mut buf);
        view.render(Rect::new(65534, 65534, 20, 5), &mut buf);
    }
    let view = GeneratedForm::new(&f)
        .compact(true)
        .focused(false)
        .offset(200);
    assert_eq!(view.fields(area).next().unwrap().id, 200);
    assert_eq!(view.fields(area).count(), 120);
}

#[test]
fn hidden_branches_skip_feedback_focus_and_submission_but_preserve_drafts() {
    let mut form = FormModel::new([
        FieldSpec::new(70, "Network", FieldKind::Toggle),
        FieldSpec::new(10, "Protocol", FieldKind::choices(["Local", "Remote"]))
            .when_toggle(70, true)
            .initial("Local"),
        FieldSpec::new(42, "Address", FieldKind::Text)
            .required()
            .when_choice(10, 1),
        FieldSpec::new(80, "Folder", FieldKind::Text).when_choice(10, 0),
        FieldSpec::new(90, "Offline", FieldKind::Toggle).when_toggle(70, false),
        FieldSpec::new(20, "Footer", FieldKind::Text),
    ])
    .unwrap();
    let ids = |model: &FormModel| model.values().map(|(id, _)| id).collect::<Vec<_>>();
    assert_eq!(ids(&form), [70, 90, 20]);
    assert_eq!(form.active_count(), 3);
    assert!(!form.active(100));
    assert!(!form.focus(10));
    assert!(!form.reject(10, "irrelevant"));
    assert!(form.validate().is_ok());
    assert_eq!(form.key(KeyCode::Char(' ')), FormAction::Edited(70));
    assert_eq!(ids(&form), [70, 10, 80, 20]);
    assert!(form.focus(80));
    assert!(form.set(10, "Remote"));
    assert_eq!(form.state().focused(), Some(10));
    assert_eq!(ids(&form), [70, 10, 42, 20]);
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(42)));
    assert!(form.state().field(42).unwrap().touched());
    assert!(form.set(70, "false"));
    assert_eq!(form.state().focused(), Some(70));
    assert_eq!(form.state().first_error(), None);
    assert!(!form.state().field(42).unwrap().touched());
    assert!(form.set(42, "draft"));
    assert!(!form.state().dirty());
    assert_eq!(form.state().ready(), Err(SubmitBlocked::Pending(90)));
    assert!(form.validate().is_ok());
    assert!(form.state().ready().is_ok());
    let ticket = form.begin_submit().unwrap();
    assert!(form.finish_submit(&ticket, Ok(())));
    assert!(form.set(70, "true"));
    assert_eq!(form.value(42), Some("draft"));
    assert!(form.state().field(42).unwrap().dirty());
    form.reset();
    assert_eq!(ids(&form), [70, 90, 20]);
    assert_eq!(form.value(42), Some(""));
    assert_eq!(form.value(10), Some("Local"));
}

#[test]
fn a_closed_step_cancels_jobs_and_does_not_capture_navigation() {
    let mut form = FormModel::new([
        FieldSpec::new(1, "Server", FieldKind::Toggle),
        FieldSpec::new(2, "Region", FieldKind::Text)
            .remote()
            .step(3)
            .when_toggle(1, true),
        FieldSpec::new(3, "Account", FieldKind::Text).step(7),
        FieldSpec::new(4, "Notes", FieldKind::Text)
            .step(7)
            .when_toggle(1, true),
        FieldSpec::new(5, "Finish", FieldKind::Text).step(7),
    ])
    .unwrap();
    let now = Instant::now();
    assert!(!form.schedule(2, now));
    assert_eq!(form.key(KeyCode::Tab), FormAction::Step(7));
    assert_eq!(form.state().focused(), Some(3));
    assert_eq!(form.key(KeyCode::Tab), FormAction::Moved);
    assert_eq!(form.state().focused(), Some(5));
    assert_eq!(form.key(KeyCode::BackTab), FormAction::Moved);
    assert_eq!(form.key(KeyCode::BackTab), FormAction::Step(0));
    assert!(form.set(1, "true"));
    assert_eq!(form.key(KeyCode::Enter), FormAction::Step(3));
    assert!(form.schedule(2, now));
    let stale = form.take_due(now).unwrap();
    assert!(form.set(1, "false"));
    assert_eq!(form.step(), 0);
    assert_eq!(form.state().focused(), Some(1));
    assert!(form.validate().is_ok());
    assert!(form.set(1, "true"));
    assert!(!form.finish_validation(&stale, Ok(())));
    assert_eq!(form.validate(), Err(SubmitBlocked::Pending(2)));
    assert!(form.schedule(2, now));
    assert!(form.set(1, "false"));
    assert!(form.take_due(now).is_none());
    assert!(form.state().next_deadline().is_none());
    assert!(form.validate().is_ok());
}

#[test]
fn hidden_matching_source_invalidates_the_other_rule_and_inflight_save_is_stable() {
    let mut form = FormModel::new([
        FieldSpec::new(1, "Use secret", FieldKind::Toggle).initial("true"),
        FieldSpec::new(2, "Source", FieldKind::Masked).when_toggle(1, true),
        FieldSpec::new(3, "Copy", FieldKind::Masked).matches(2),
    ])
    .unwrap();
    form.set(2, "one");
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(3)));
    form.set(1, "false");
    assert!(form.validate().is_ok());
    form.set(1, "true");
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(3)));
    form.set(3, "one");
    let ticket = form.begin_submit().unwrap();
    form.set(1, "false");
    form.set(2, "two");
    assert!(form.finish_submit(&ticket, Ok(())));
    assert!(form.state().dirty());
    form.reset();
    assert_eq!(form.value(1), Some("true"));
    assert_eq!(form.value(2), Some("one"));
    assert!(form.active(2));
    assert!(form.validate().is_ok());
}

#[test]
fn reject_unknown_later_and_ill_typed_controllers() {
    for field in [
        FieldSpec::new(3, "Dependent", FieldKind::Text).when_toggle(0, true),
        FieldSpec::new(3, "Dependent", FieldKind::Text).when_toggle(3, false),
        FieldSpec::new(3, "Dependent", FieldKind::Text).when_choice(2, 2),
        FieldSpec::new(3, "Dependent", FieldKind::Text).when_choice(1, 0),
        FieldSpec::new(3, "Dependent", FieldKind::Text).when_toggle(2, true),
        FieldSpec::new(3, "Dependent", FieldKind::Text).when_toggle(4, true),
    ] {
        assert!(matches!(
            FormModel::new([
                FieldSpec::new(1, "Toggle", FieldKind::Toggle),
                FieldSpec::new(2, "Choice", FieldKind::choices(["A", "B"])),
                field,
                FieldSpec::new(4, "Later", FieldKind::Toggle)
            ]),
            Err(SchemaError::Dependency(3))
        ));
    }
}

#[test]
fn hidden_controls_are_absent_from_large_scrolled_windows_and_hit_tests() {
    let mut form = FormModel::new(
        std::iter::once(FieldSpec::new(0, "Show all", FieldKind::Toggle)).chain((1..=10_000).map(
            |i| {
                let field = FieldSpec::new(i, "Record", FieldKind::Text);
                if i % 2 == 0 {
                    field
                } else {
                    field.when_toggle(0, true)
                }
            },
        )),
    )
    .unwrap();
    let area = Rect::new(7, 5, 400, 120);
    for show_all in [false, true, false] {
        form.set(0, if show_all { "true" } else { "false" });
        assert!(form.focus(10_000));
        let view = GeneratedForm::new(&form);
        let visible: Vec<_> = view.fields(area).collect();
        assert_eq!(visible.len(), 60);
        assert_eq!(visible.last().unwrap().id, 10_000);
        for (index, field) in visible.iter().enumerate() {
            let stride = if show_all { 1 } else { 2 };
            assert_eq!(field.id, 10_000 - (59 - index as u64) * stride);
            assert_eq!(
                view.hit_test(area, Position::new(field.label.x, field.label.y)),
                Some(field.id)
            );
            assert_eq!(
                view.hit_test(area, Position::new(field.feedback.x, field.feedback.y)),
                Some(field.id)
            );
        }
        assert_eq!(form.key(KeyCode::BackTab), FormAction::Moved);
        assert_eq!(
            form.state().focused(),
            Some(if show_all { 9_999 } else { 9_998 })
        );
    }
}

#[test]
fn nested_visibility_is_iterative_and_reopens_with_stable_focus() {
    let count = 20_000;
    let mut form = FormModel::new((0..count).map(|i| {
        let field = FieldSpec::new(i, "Section", FieldKind::Toggle).initial("true");
        if i == 0 {
            field
        } else {
            field.when_toggle(i - 1, true)
        }
    }))
    .unwrap();
    assert!(form.focus(count - 1));
    assert!(form.set(1, "false"));
    assert_eq!(form.active_count(), 2);
    assert_eq!(form.state().focused(), Some(1));
    assert!(form.set(0, "false"));
    assert_eq!(form.state().focused(), Some(0));
    assert_eq!(form.active_count(), 1);
    assert!(form.set(0, "true"));
    assert_eq!(form.active_count(), 2);
    assert!(form.set(1, "true"));
    assert_eq!(form.active_count(), count as usize);
}

#[test]
fn a_section_of_linked_fields_invalidates_transitive_jobs_once() {
    let n = 10_000;
    let mut form = FormModel::new(
        std::iter::once(FieldSpec::new(0, "Checks", FieldKind::Toggle).initial("true"))
            .chain(
                (1..=n)
                    .map(|i| FieldSpec::new(i, "Dependent", FieldKind::Text).when_toggle(0, true)),
            )
            .chain([FieldSpec::new(n + 1, "Remote", FieldKind::Text).remote()]),
    )
    .unwrap();
    for i in 1..=n {
        assert!(form.link(i, i + 1));
    }
    assert!(form.link(n, 1));
    let now = Instant::now();
    assert!(form.schedule(n + 1, now));
    let job = form.take_due(now).unwrap();
    form.set(0, "false");
    assert!(!form.finish_validation(&job, Ok(())));
    assert_eq!(form.validate(), Err(SubmitBlocked::Pending(n + 1)));
    assert!(form.schedule(n + 1, now));
    let job = form.take_due(now).unwrap();
    assert!(form.finish_validation(&job, Ok(())));
    assert!(form.validate().is_ok());
    form.set(0, "true");
    assert_eq!(form.validate(), Err(SubmitBlocked::Pending(n + 1)));
    assert!(form.state.affected.is_empty());
    assert!(form.state.fields.iter().all(|f| !f.queued));
}

#[test]
fn an_in_flight_save_keeps_its_original_membership_and_values() {
    let mut form = FormModel::new([
        FieldSpec::new(1, "Show", FieldKind::Toggle),
        FieldSpec::new(2, "Draft", FieldKind::Text)
            .when_toggle(1, true)
            .initial("before"),
    ])
    .unwrap();
    form.set(1, "true");
    form.set(2, "submitted");
    let first = form.begin_submit().unwrap();
    form.set(1, "false");
    form.set(2, "draft");
    assert!(form.finish_submit(&first, Ok(())));
    assert!(form.state().dirty());
    let next = form.begin_submit().unwrap();
    form.set(1, "true");
    assert!(form.finish_submit(&next, Ok(())));
    assert!(form.state().field(2).unwrap().dirty());
    assert_eq!(form.value(2), Some("draft"));
    form.reset();
    assert!(!form.active(2));
    assert_eq!(form.value(2), Some("submitted"));
    assert!(!form.state().dirty());
}

#[test]
fn reservation_survives_saves_and_is_independent_of_character_limits() {
    let mut form = FormModel::new([
        FieldSpec::new(1, "Status", FieldKind::Text)
            .reserve_bytes(32)
            .length(1, 5)
            .initial("ok"),
        FieldSpec::new(2, "Team", FieldKind::Text)
            .initial("team")
            .reserve_bytes(16),
    ])
    .unwrap();
    for message in ["晴天", "short", "☀️"] {
        assert!(form.set(1, message));
        let saved = form.begin_submit().unwrap();
        assert!(form.finish_submit(&saved, Ok(())));
        for (field, capacity) in form.items.iter().zip([32, 16]) {
            assert!(field.submitted.capacity() >= capacity);
            assert!(field.spec.initial.capacity() >= capacity);
        }
    }
    assert!(form.set(1, "longer"));
    assert!(form.validate().is_err());
    assert!(form.set(2, "longer than the initial reservation"));
    assert_eq!(form.value(2), Some("longer than the initial reservation"));
    form.reset();
    assert_eq!(form.value(1), Some("☀️"));
}
