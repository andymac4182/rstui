use super::*;
use crate::FieldKind;
use rstui_core::{Buffer, Position, Rect, Widget};

fn fields(name: &str) -> [FieldSpec; 2] {
    [
        FieldSpec::new(1, "Name", FieldKind::Text)
            .required()
            .initial(name),
        FieldSpec::new(2, "Run", FieldKind::Toggle),
    ]
}
fn rows() -> FormArray {
    FormArray::from_rows([
        (11, "First", fields("one")),
        (12, "Second", fields("two")),
        (13, "Third", fields("three")),
    ])
    .unwrap()
}

#[test]
fn insert_move_remove_and_reset_preserve_identity() {
    let mut a = rows();
    assert!(!a.dirty());
    assert!(a.focus(12, Some(2)));
    assert_eq!(
        a.insert(0, 11, "Duplicate", fields("x")),
        Err(ArrayError::Duplicate(11))
    );
    assert!(matches!(
        a.insert(
            0,
            31,
            "Bad",
            [
                FieldSpec::new(1, "A", FieldKind::Text),
                FieldSpec::new(1, "B", FieldKind::Toggle)
            ]
        ),
        Err(ArrayError::Schema(31, SchemaError::Duplicate(1)))
    ));
    assert!(!a.dirty());
    a.insert(1, 14, "Added", fields("added")).unwrap();
    assert_eq!(a.selected(), Some(12));
    assert!(a.move_to(12, usize::MAX));
    assert_eq!(a.ids(), [11, 14, 13, 12]);
    assert_eq!(a.selected(), Some(12));
    assert_eq!(a.key(KeyCode::Char(' ')), FormAction::Edited(2));
    assert_eq!(a.item(12).unwrap().checked(2), Some(true));
    assert!(a.remove(13));
    assert!(a.remove(12));
    assert_eq!(a.selected(), Some(14));
    assert!(a.item(12).is_none());
    assert_eq!(
        a.push(12, "Again", fields("x")),
        Err(ArrayError::Duplicate(12))
    );
    a.reset();
    assert_eq!(a.ids(), [11, 12, 13]);
    assert_eq!(a.item(12).unwrap().checked(2), Some(false));
    assert!(!a.dirty());
}

#[test]
fn overlapping_edits_during_a_success_use_the_correct_saved_baseline() {
    let mut a = rows();
    a.remove(12);
    a.set(11, 1, "save");
    a.push(20, "Outgoing", fields("twenty")).unwrap();
    let t = a.begin_submit().unwrap();
    assert_eq!(a.begin_submit().unwrap_err(), ArrayError::Busy);
    a.remove(20);
    a.set(11, 1, "newer");
    a.move_to(13, 0);
    a.insert(1, 21, "Incoming", fields("twenty one")).unwrap();
    assert!(a.finish_submit(&t, Ok(())));
    assert!(!a.finish_submit(&t, Err("late".into())));
    assert_eq!(a.ids(), [13, 21, 11]);
    assert_eq!(a.item(11).unwrap().value(1), Some("newer"));
    assert!(a.dirty());
    a.reset();
    assert_eq!(a.ids(), [11, 13, 20]);
    assert_eq!(a.item(11).unwrap().value(1), Some("save"));
    assert_eq!(a.item(20).unwrap().value(1), Some("twenty"));
    assert!(!a.dirty());
    a.push(12, "ID freed after success", fields("again"))
        .unwrap();
}

#[test]
fn blocked_save_focus_and_failed_save_retry() {
    let mut a = rows();
    a.set(12, 1, "");
    a.set(13, 1, "");
    assert_eq!(
        a.begin_submit().unwrap_err(),
        ArrayError::Blocked(12, SubmitBlocked::Invalid(1))
    );
    assert_eq!(a.selected(), Some(12));
    assert!(!a.item(11).unwrap().state().submitting());
    a.set(12, 1, "edited");
    a.remove(13);
    let bad = a.begin_submit().unwrap();
    assert!(a.finish_submit(&bad, Err("retry".into())));
    assert!(a.dirty());
    assert_eq!(a.submit_error(), Some("retry"));
    let old = a.begin_submit().unwrap();
    a.reset();
    assert!(!a.finish_submit(&old, Ok(())));
    assert_eq!(a.ids(), [11, 12, 13]);
    assert_eq!(a.item(12).unwrap().value(1), Some("two"));
    a.set(12, 1, "edited");
    let good = a.begin_submit().unwrap();
    assert!(a.finish_submit(&good, Ok(())));
    assert!(!a.dirty());
    assert_eq!(a.submit_error(), None);
}

#[test]
fn tickets_survive_moves_but_do_not_cross_items_or_deletion() {
    let now = Instant::now();
    let fields = || {
        [FieldSpec::new(1, "Handle", FieldKind::Text)
            .remote()
            .initial("name")]
    };
    let mut a = FormArray::new();
    a.push(1, "One", fields()).unwrap();
    a.push(2, "Two", fields()).unwrap();
    assert!(a.schedule(1, 1, now));
    assert!(a.schedule(2, 1, now));
    let check = a.take_due(1, now).unwrap();
    let dropped = a.take_due(2, now).unwrap();
    a.move_to(1, 1);
    assert!(!a.finish_validation(2, &check, Ok(())));
    assert!(a.finish_validation(1, &check, Ok(())));
    a.remove(2);
    a.push(2, "Changed", fields()).unwrap();
    assert!(!a.finish_validation(2, &dropped, Ok(())));
    assert_eq!(
        a.validate(),
        Err(ArrayError::Blocked(2, SubmitBlocked::Pending(1)))
    );
    assert_eq!(a.selected(), Some(2));
}

#[test]
fn navigation_and_hit_testing_are_consistent_in_long_lists_and_small_areas() {
    let mut a =
        FormArray::from_rows((0..1000).map(|i| (11 + i, "Archived", fields("abc")))).unwrap();
    assert!(a.select(700));
    assert_eq!(a.key(KeyCode::PageDown), FormAction::Moved);
    assert_eq!(a.selected(), Some(712));
    for area in [
        Rect::new(15, 8, 400, 120),
        Rect::new(1, 2, 32, 4),
        Rect::new(u16::MAX - 90, u16::MAX - 8, 90, 8),
        Rect::new(0, 0, 1, 1),
        Rect::default(),
    ] {
        let mut buf = Buffer::empty(area);
        let view = RepeatableForm::new(&a);
        let (labels, body, rows) = view.layout(area);
        view.render(area, &mut buf);
        for (index, y) in rows.clone().zip(labels.top()..labels.bottom()) {
            let p = Position::new(labels.x, y);
            let Some(ArrayHit { item, field: None }) = view.hit_test(area, p) else {
                panic!("expected item label")
            };
            assert_eq!(item, 11 + index as u64);
            assert_eq!(
                buf.get(p).unwrap().symbol,
                if item == 712 { '›' } else { ' ' }
            );
        }
        if !body.is_empty() {
            assert_eq!(
                view.hit_test(area, body.position()),
                Some(ArrayHit {
                    item: 712,
                    field: Some(1)
                })
            );
        }
        assert_eq!(
            view.hit_test(area, Position::new(area.right(), area.top())),
            None
        );
    }
    assert_eq!(a.key(KeyCode::PageUp), FormAction::Moved);
    assert_eq!(a.selected(), Some(711));
    assert!(a.reject(11, 1, "Already added"));
    assert_eq!(a.selected(), Some(11));
}

#[test]
fn empty_list_can_be_saved_and_late_callbacks_cannot_repopulate_it() {
    let mut a = rows();
    for id in [12, 13, 11] {
        assert!(a.remove(id));
    }
    assert!(a.is_empty());
    assert_eq!(a.selected(), None);
    assert_eq!(a.key(KeyCode::PageDown), FormAction::Ignored);
    let save = a.begin_submit().unwrap();
    assert!(a.finish_submit(&save, Ok(())));
    a.reset();
    assert!(!a.finish_submit(&save, Ok(())));
    assert!(a.is_empty());
    assert!(!a.dirty());
}

#[test]
fn generated_edits_and_late_replies_follow_a_value_copy_reference() {
    let mut form = FormArray::new();
    let mut live = Vec::<(u64, bool)>::new();
    let mut saved = live.clone();
    let mut pending = None;
    let mut state = 1_u64;
    let mut rand = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as usize
    };
    for id in 1..=5000 {
        let index = rand() % live.len().max(1);
        let target = rand() % (live.len() + 1);
        let focused = form.selected();
        match rand() % 12 {
            0..=2 if live.len() < 64 => {
                live.insert(target, (id, false));
                form.insert(target, id, "Row", fields("test")).unwrap();
                assert_eq!(form.selected(), focused.or(Some(id)));
            }
            3 | 4 if !live.is_empty() => {
                let (item, _) = live.remove(index);
                assert!(form.remove(item));
                if Some(item) != focused {
                    assert_eq!(form.selected(), focused);
                }
            }
            5 if !live.is_empty() => {
                let row = live.remove(index);
                live.insert(target.min(live.len()), row);
                form.move_to(row.0, target);
                assert_eq!(form.selected(), focused);
            }
            6 if !live.is_empty() => {
                assert!(form.select(index));
                assert_eq!(form.selected(), Some(live[index].0));
            }
            7 if !live.is_empty() => {
                let (key, flag) = &mut live[index];
                *flag = !*flag;
                assert!(form.set(*key, 2, if *flag { "true" } else { "false" }));
            }
            8 if pending.is_none() => pending = Some((form.begin_submit().unwrap(), live.clone())),
            9 | 10 => {
                if let Some((ticket, values)) = pending.take() {
                    let success = rand() % 2 == 0;
                    if success {
                        saved = values;
                    }
                    assert!(form.finish_submit(
                        &ticket,
                        if success { Ok(()) } else { Err("retry".into()) }
                    ));
                }
            }
            11 => {
                form.reset();
                live.clone_from(&saved);
                if let Some((ticket, _)) = pending.take() {
                    assert!(!form.finish_submit(&ticket, Ok(())));
                }
            }
            _ => {}
        }
        assert_eq!(form.submitting(), pending.is_some());
        assert_eq!(form.order_dirty, form.order != form.baseline);
        assert_eq!(
            form.dirty_items,
            form.items().filter(|(_, _, row)| row.state.dirty()).count()
        );
        assert_eq!(form.dirty(), live != saved, "at edit {id}");
        assert_eq!(form.selected().is_none(), live.is_empty());
        assert!(
            form.items()
                .map(|(id, _, row)| (id, row.checked(2).unwrap()))
                .eq(live.iter().copied())
        );
    }
}

#[test]
fn keyboard_toggles_hidden_drafts_and_old_save_replies_update_the_count() {
    let mut a = FormArray::from_rows((0..3).map(|id| {
        (
            id,
            "Target",
            [
                FieldSpec::new(1, "Alert", FieldKind::Toggle),
                FieldSpec::new(2, "Room", FieldKind::Text).when_toggle(1, true),
            ],
        )
    }))
    .unwrap();
    // Hidden drafts are retained, but do not mark a pristine row.
    assert!(a.set(1, 2, "#support"));
    assert!(!a.dirty());
    assert!(a.focus(1, Some(1)));
    a.key(KeyCode::Char(' '));
    assert!(a.dirty());
    assert_eq!(a.dirty_items, 1);
    a.key(KeyCode::Char(' '));
    assert!(!a.dirty());
    // The submitted toggle becomes clean even though the editor
    // changed again before the response arrived.
    a.key(KeyCode::Char(' '));
    let saved = a.begin_submit().unwrap();
    a.set(1, 2, "#other");
    a.set(2, 1, "true");
    assert!(a.finish_submit(&saved, Ok(())));
    assert_eq!(a.dirty_items, 2);
    a.set(2, 1, "false");
    a.set(1, 2, "#support");
    assert!(!a.dirty());
    // Hiding a dirty value and showing it again must restore its flag.
    a.set(1, 2, "#draft");
    a.set(1, 1, "false");
    assert_eq!(a.item(1).unwrap().state.dirty_active, 1);
    a.set(1, 1, "true");
    assert_eq!(a.item(1).unwrap().state.dirty_active, 1);
    a.reset();
    assert!(!a.dirty());
    assert!(a.move_to(1, 0));
    assert!(a.move_to(1, 1));
    assert!(!a.dirty());
    a.push(9, "Temporary", fields("draft")).unwrap();
    a.set(9, 2, "true");
    assert!(a.remove(9));
    assert!(!a.dirty());
}

#[test]
fn edits_count_only_live_members_of_reordered_groups() {
    let mut f = crate::FormState::new();
    for i in 0..100 {
        f.append(i % 3, i, "field");
    }
    f.mark_clean();
    for i in 0..100 {
        f.changed(i, true);
        f.changed(i, true);
    }
    assert_eq!(f.dirty_active, 100);
    f.move_group(2, 0);
    assert_eq!(f.remove_group(1), 33);
    f.remove(2);
    assert_eq!(f.dirty_active, 66);
    for i in 0..100 {
        f.changed(i, false);
    }
    assert_eq!(f.dirty_active, 0);
    assert!(f.dirty());
    f.reset();
    assert!(!f.dirty());
}
