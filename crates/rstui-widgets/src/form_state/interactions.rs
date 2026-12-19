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

#[test]
fn repeated_group_moves_and_removals_match_a_stable_reference() {
    let mut seed = 0x724fu32;
    let mut pick = |max: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as usize % max
    };
    for count in 1..64 {
        let mut state = FormState::new();
        let mut fields = Vec::new();
        for i in 0..count {
            let group = pick(6) as u64;
            let id = (i as u64) * 173 + 1;
            assert!(state.append(group, id, "row"));
            fields.push((id, group));
        }
        let mut focus = Some(fields[pick(count)].0);
        state.focus(focus.unwrap());
        for action in 0..106 {
            let group = pick(8) as u64;
            let previous = fields.clone();
            if action >= 100 {
                let mut reference = FormState::new();
                for &(id, g) in &fields {
                    reference.append(g, id, "row");
                }
                if let Some(id) = focus {
                    reference.focus(id);
                }
                for &(id, g) in &fields {
                    if g == group {
                        reference.remove(id);
                    }
                }
                fields.retain(|&(_, g)| g != group);
                assert_eq!(state.remove_group(group), previous.len() - fields.len());
                focus = reference.focused();
            } else if action % 3 == 0 {
                let src = pick(count);
                let dst = pick(count);
                let item = fields.remove(src);
                fields.insert(dst, item);
                assert_eq!(state.move_to(item.0, dst), src != dst);
            } else {
                let pos = pick(count + 20);
                let moved: Vec<_> = previous
                    .iter()
                    .copied()
                    .filter(|&(_, g)| g == group)
                    .collect();
                fields.retain(|&(_, g)| g != group);
                let pos = pos.min(fields.len());
                fields.splice(pos..pos, moved);
                assert_eq!(state.move_group(group, pos), fields != previous);
            }
            assert_eq!(state.focused(), focus);
            assert_eq!(state.fields().len(), fields.len());
            for (i, &(id, g)) in fields.iter().enumerate() {
                assert_eq!(state.position(id), Some(i));
                assert_eq!(state.fields()[i].id(), id);
                assert_eq!(state.fields()[i].group(), Some(g));
            }
        }
    }
}

#[test]
fn removing_a_group_rejects_late_checks_but_keeps_unrelated_tickets() {
    let mut form = FormState::new();
    for (id, group) in [(1, 7), (2, 1), (3, 7), (4, 1), (5, 2), (6, 1)] {
        form.append(group, id, "value");
    }
    for (input, target) in [(1, 3), (3, 1), (3, 4), (4, 5)] {
        assert!(form.link(input, target));
    }
    form.focus(3);
    let original = form.start_validation(3).unwrap();
    let dependent = form.start_validation(5).unwrap();
    let retained = form.start_validation(2).unwrap();
    assert!(form.move_group(7, 2));
    assert_eq!(form.focused(), Some(3));
    assert_eq!(form.remove_group(7), 2);
    assert_eq!(form.focused(), Some(5));
    assert!(!form.finish_validation(&dependent, Ok(())));
    assert!(form.finish_validation(&retained, Ok(())));
    form.append(8, 3, "fresh");
    assert!(!form.finish_validation(&original, Ok(())));
    assert!(form.link(3, 4));
}
