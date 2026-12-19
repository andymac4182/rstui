//! Reversible edits, indexed reductions, joins and state subscriptions.
use rstui_data::{
    Change, Collection, Derived, EditJournal, GroupTotals, JoinByKey, SecondaryIndex,
    SourceChange::{Replaced, Unchanged, Updated},
    Store, Subscription, Totals,
};
use std::{collections::HashMap, panic::AssertUnwindSafe};

#[test]
fn subscribers_are_independent_and_only_changed_outputs_propagate() {
    let mut names = Store::new(vec![2, 8]);
    let mut cap = Store::new(12);
    let mut other = Store::new(0);
    let mut count = Derived::default();
    let mut subscriber = Subscription::default();
    let mut runs = 0;
    let mut poll = |names: &Store<Vec<usize>>, cap: &Store<usize>| {
        let result = count.refresh([names.revision(), cap.revision()], || {
            runs += 1;
            names.get().len().min(*cap.get())
        });
        subscriber.poll([result.revision()])
    };
    let mut immediate = Subscription::from_current([names.revision(), cap.revision()]);
    let mut slow = immediate.clone();
    assert_eq!(poll(&names, &cap), Some([Replaced]));
    other.update(|n| *n += 1);
    assert_eq!(poll(&names, &cap), None);
    names.update(|v| {
        v[1] += 1;
        v[0] += 2;
    });
    assert_eq!(poll(&names, &cap), None);
    assert_eq!(
        immediate.poll([names.revision(), cap.revision()]),
        Some([Updated(1), Unchanged])
    );
    cap.set(1);
    cap.set(1);
    assert_eq!(poll(&names, &cap), Some([Updated(1)]));
    assert_eq!(
        immediate.poll([names.revision(), cap.revision()]),
        Some([Unchanged, Updated(1)])
    );
    assert_eq!(
        slow.poll([names.revision(), cap.revision()]),
        Some([Updated(1), Updated(1)])
    );
    let new = Store::new(1);
    assert_eq!(
        slow.poll([names.revision(), new.revision()]),
        Some([Unchanged, Replaced])
    );
    slow.invalidate();
    assert_eq!(
        slow.poll([names.revision(), new.revision()]),
        Some([Replaced, Replaced])
    );
    assert_eq!(runs, 3);
    count.invalidate();
    assert_eq!(
        *count
            .refresh([names.revision(), cap.revision()], || 7)
            .get(),
        7
    );
}

#[test]
fn panic_in_a_derivation_does_not_consume_a_revision() {
    let mut state = Store::new(1u16);
    let mut output = Derived::default();
    output.refresh([state.revision()], || 1);
    state.set(2);
    let failed = std::panic::catch_unwind(AssertUnwindSafe(|| {
        output.refresh([state.revision()], || panic!("cancelled"));
    }));
    assert!(failed.is_err());
    assert_eq!(*output.cached().unwrap().get(), 1);
    assert_eq!(*output.refresh([state.revision()], || 2).get(), 2);
}

#[test]
fn independent_views_retain_change_logs_after_an_aborted_batch() {
    #[derive(Debug, PartialEq)]
    struct Row(i64);
    let mut rows: Collection<_, _> = (0..30).map(|key| (key, Row(1))).collect();
    rows.track_changes(4);
    let mut totals = GroupTotals::default();
    let classify = |_: &i32, row: &Row| Some((0, row.0));
    totals.refresh(&rows, classify);
    rows.insert(2, Row(3));
    let original = rows.revision();
    let mut journal = EditJournal::default();
    let rejected = journal.transaction(&mut rows, |batch| {
        assert!(batch.remove(&0));
        assert!(batch.move_to(&4, usize::MAX));
        assert!(batch.insert(0, Row(2)));
        assert!(!batch.insert(2, Row(1)));
        assert_eq!(batch.get(&2), Some(&Row(1)));
        assert_eq!(batch.rows()[0].0, 1);
        Err::<(), _>("rejected")
    });
    assert_eq!(rejected, Err("rejected"));
    assert_eq!(rows.revision(), original);
    assert_eq!(totals.refresh(&rows, classify), 1);
    assert_eq!(totals.get(&rows, &0), Some(Totals { count: 30, sum: 32 }));
    let failed = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let _: Result<(), ()> = journal.transaction(&mut rows, |batch| {
            batch.apply(Change::Remove(2));
            batch.insert(7, Row(12));
            batch.move_to(&28, 0);
            panic!("aborted")
        });
    }));
    assert!(failed.is_err());
    assert_eq!(rows.revision(), original);
    assert!(totals.current(&rows));
    for k in 0..30 {
        assert_eq!(rows.position(&k), Some(k as usize));
        assert_eq!(rows.get(&k).unwrap().0, if k == 2 { 3 } else { 1 });
    }
    journal
        .transaction(&mut rows, |tx| {
            tx.insert(1, Row(10));
            tx.insert(1, Row(15));
            tx.insert(30, Row(-4));
            Ok::<_, ()>(())
        })
        .unwrap();
    assert_eq!(totals.refresh(&rows, classify), 2);
    assert_eq!(totals.get(&rows, &0), Some(Totals { count: 31, sum: 42 }));
}

#[test]
fn random_commits_and_rollbacks_match_ordered_batches_and_full_totals() {
    let mut rows = Collection::with_capacity(128);
    rows.track_changes(16);
    let mut journal = EditJournal::with_capacity(32);
    let mut totals = GroupTotals::default();
    let mut reference = Collection::default();
    let classify = |_: &u32, &value: &i64| (value % 3 != 0).then_some((value % 11, value));
    let mut seed = 13u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 9
    };
    for _ in 0..3000 {
        let old = rows.revision();
        let changes: Vec<_> = (0..random() % 32)
            .map(|_| {
                let k = random() % 100;
                match random() % 10 {
                    0 => Change::Remove(k),
                    1 => Change::Move(k, (random() % 117) as usize),
                    _ => Change::Upsert(k, i64::from(random()) - 502999),
                }
            })
            .collect();
        let keep = random() % 2 == 1;
        let result = journal.transaction(&mut rows, |batch| {
            for edit in changes.iter().cloned() {
                batch.apply(edit);
            }
            keep.then_some(()).ok_or(())
        });
        if result.is_ok() {
            reference.apply(changes);
        } else {
            assert_eq!(rows.revision(), old);
        }
        assert_eq!(rows.rows(), reference.rows());
        for (i, (key, value)) in rows.rows().iter().enumerate() {
            assert_eq!(rows.position(key), Some(i));
            assert_eq!(rows.get(key), Some(value));
        }
        totals.refresh(&rows, classify);
        let mut expected: HashMap<_, Totals> = HashMap::new();
        for (k, v) in reference.rows() {
            if let Some((g, x)) = classify(k, v) {
                let sum = expected.entry(g).or_default();
                sum.count += 1;
                sum.sum += i128::from(x);
            }
        }
        assert_eq!(totals.groups(&rows), Some(&expected));
    }
}

#[test]
fn wide_sums_filter_changes_and_missed_batches() {
    let mut rows: Collection<_, _> = (0..5).map(|i| (i, i64::MAX)).collect();
    rows.track_changes(2);
    let mut totals = GroupTotals::default();
    let positive = |_: &i32, &n: &i64| (n > 0).then_some(("paid", n));
    assert_eq!(totals.refresh(&rows, positive), 5);
    assert_eq!(
        totals.get(&rows, "paid").unwrap().sum,
        i128::from(i64::MAX) * 5
    );
    assert_eq!(totals.refresh(&rows, positive), 0);
    rows.insert(0, -1);
    assert_eq!(totals.get(&rows, "paid"), None);
    assert_eq!(totals.refresh(&rows, positive), 1);
    for i in 1..5 {
        rows.insert(i, -1);
    }
    assert_eq!(totals.refresh(&rows, positive), 5);
    assert_eq!(totals.groups(&rows).unwrap().len(), 0);
    totals.invalidate();
    assert_eq!(totals.refresh(&rows, |_, &n| Some(("paid", n))), 5);
    assert_eq!(totals.get(&rows, "paid").unwrap().mean(), Some(-1.0));
    rows.clear();
    totals.refresh(&rows, positive);
    assert_eq!(totals.groups(&rows).unwrap().len(), 0);
    assert!(Totals::default().mean().is_none());
}

#[test]
fn related_records_are_lazy_ordered_and_ignore_stale_indices() {
    let rooms: Collection<_, _> = [(1, "one"), (2, "two"), (3, "three")].into_iter().collect();
    let mut posts: Collection<_, _> = [(7, (2, 9)), (8, (2, 6)), (4, (1, 6))]
        .into_iter()
        .collect();
    let people: Collection<_, _> = [(6, "Grace")].into_iter().collect();
    let mut by_room = SecondaryIndex::default();
    by_room.refresh(&posts, |_, post| post.0);
    let mut lookups = 0;
    {
        let mut visible = rooms
            .rows()
            .iter()
            .skip(1)
            .take(1)
            .join_many(&by_room, &posts, |room| {
                lookups += 1;
                &room.0
            })
            .left_join(&people, |(_, (_, post))| post.1)
            .map(|((_, (key, _)), name)| (*key, name.copied()));
        assert_eq!(visible.next(), Some((7, None)));
        assert_eq!(visible.next(), Some((8, Some("Grace"))));
        assert!(visible.next().is_none());
    }
    assert_eq!(lookups, 1);
    posts.remove(&8);
    assert_eq!(
        rooms
            .rows()
            .iter()
            .join_many(&by_room, &posts, |room| room.0)
            .count(),
        0
    );
    let authors = posts.rows().iter().inner_join(&people, |row| row.1.1);
    assert!(authors.map(|(_, author)| *author).eq(["Grace"]));
}
