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
