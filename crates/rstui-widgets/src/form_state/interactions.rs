use super::*;
use std::time::Duration;

#[test]
fn transitive_changes_coalesce_jobs_and_tolerate_cycles() {
    let mut form = FormState::new();
    for id in 0..4 {
        form.register(id, "field");
    }
    for (a, b) in [(0, 1), (1, 2), (2, 0), (0, 2)] {
        assert!(form.link(a, b));
    }
    for id in 0..4 {
        form.validate(id, Ok(()));
    }
    let stale = form.start_validation(2).unwrap();
    let now = Instant::now();
    form.schedule_validation(1, now);
    form.changed(0, true);
    assert!(form.next_deadline().is_none());
    assert!(!form.finish_validation(&stale, Ok(())));
    assert!(form.fields()[..3].iter().all(FieldMeta::needs_validation));
    assert!(!form.field(3).unwrap().needs_validation());
    form.schedule_validation(1, now);
    let due = now + Duration::from_millis(125);
    form.schedule_validation(1, due);
    form.schedule_validation(2, due);
    assert_eq!(form.next_deadline(), Some(due));
    assert!(form.take_due(now).is_none());
    let a = form.take_due(due).unwrap();
    let b = form.take_due(due).unwrap();
    assert_eq!((a.field(), b.field()), (1, 2));
    assert!(form.take_due(due).is_none());
    assert!(form.cancel_validation(1));
    assert!(!form.finish_validation(&a, Ok(())));
    assert!(form.finish_validation(&b, Ok(())));
    assert!(!form.finish_validation(&b, Err("duplicate".into())));
}
#[test]
fn repeated_groups_move_together_and_focus_survives_removal() {
    let mut f = FormState::new();
    f.register(1, "Department");
    f.append(10, 2, "Name");
    f.append(20, 3, "Name");
    f.append(10, 4, "Notes");
    f.append(20, 5, "Notes");
    let job = f.start_validation(4).unwrap();
    assert!(f.focus(4));
    assert!(f.move_group(10, usize::MAX));
    assert_eq!(
        f.fields().iter().map(FieldMeta::id).collect::<Vec<_>>(),
        [1, 3, 5, 2, 4]
    );
    assert_eq!(f.focused(), Some(4));
    assert!(f.finish_validation(&job, Ok(())));
    assert_eq!(f.remove_group(10), 2);
    assert_eq!(f.focused(), Some(5));
    assert!(!f.move_focus(1));
    assert!(f.move_focus(-1));
    assert_eq!(f.focused(), Some(3));
    assert!(f.field(5).unwrap().touched());
    let job = f.begin_submit().unwrap();
    f.reset();
    assert!(!f.finish_submit(&job, Err("late".into())));
    assert_eq!(f.focused(), Some(1));
    assert!(!f.dirty());
    assert_eq!(f.ready(), Ok(()));
}
#[test]
fn callbacks_cannot_cross_forms_or_survive_reset() {
    let mut a = FormState::new();
    let mut b = FormState::new();
    a.register(42, "A");
    b.register(42, "B");
    let first = a.start_validation(42).unwrap();
    let second = b.start_validation(42).unwrap();
    assert!(!b.finish_validation(&first, Ok(())));
    assert!(b.finish_validation(&second, Ok(())));
    a.reset();
    assert!(!a.finish_validation(&first, Ok(())));
    assert_eq!(a.ready(), Err(SubmitBlocked::Pending(42)));
}
