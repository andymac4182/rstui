//! Incremental order and membership must agree with a full refresh.
use rstui_data::{Change, Collection, Projection};

type Rows = Collection<usize, usize>;

fn refresh(view: &mut Projection, rows: &Rows) -> usize {
    let mut calls = 0;
    view.refresh(
        rows,
        |_, v| {
            calls += 1;
            *v % 3 != 0
        },
        |a, b| (a.1 % 7).cmp(&(b.1 % 7)),
    );
    calls
}

fn check(view: &Projection, rows: &Rows) {
    let mut rebuilt = Projection::default();
    assert_eq!(refresh(&mut rebuilt, rows), rows.len());
    assert!(view.current(rows));
    assert_eq!(view.indices(rows), rebuilt.indices(rows));
}

#[test]
fn batches_coalesce_edits_and_support_independent_readers() {
    let mut rows: Rows = (0..10000).map(|i| (i, i)).collect();
    rows.track_changes(4);
    let (mut fast, mut slow) = (Projection::default(), Projection::default());
    assert_eq!(refresh(&mut fast, &rows), 10000);
    assert_eq!(refresh(&mut slow, &rows), 10000);
    assert_eq!(refresh(&mut slow, &rows), 0);
    // The same key changes twice and crosses the filter boundary.
    rows.insert(0, 7);
    *rows.get_mut(&0).unwrap() = 11;
    rows.insert(1, 0);
    assert_eq!(refresh(&mut fast, &rows), 2);
    check(&fast, &rows);
    // An append can tie with many other keys. Preserve source order.
    rows.insert(10000, 11);
    assert_eq!(refresh(&mut fast, &rows), 1);
    assert_eq!(refresh(&mut slow, &rows), 3);
    check(&slow, &rows);
    for i in 0..10 {
        rows.insert(i, i * 3);
        assert_eq!(refresh(&mut fast, &rows), 1);
    }
    check(&fast, &rows);
    assert!(slow.indices(&rows).is_empty());
    assert_eq!(refresh(&mut slow, &rows), rows.len());
    check(&slow, &rows);
}

#[test]
fn structural_edits_tracking_resets_and_different_sources_rebuild() {
    let mut rows: Rows = (0..29).map(|i| (i, i)).collect();
    let mut view = Projection::default();
    rows.track_changes(8);
    refresh(&mut view, &rows);
    rows.insert(4, 7);
    rows.move_to(&2, 10);
    rows.insert(6, 13);
    assert_eq!(refresh(&mut view, &rows), rows.len());
    check(&view, &rows);
    rows.remove(&6);
    assert_eq!(refresh(&mut view, &rows), rows.len());
    rows.insert(1, 3);
    rows.track_changes(16);
    rows.insert(2, 8);
    assert_eq!(refresh(&mut view, &rows), rows.len());
    check(&view, &rows);
    rows.clear();
    rows.apply((0..19).map(|i| Change::Upsert(i, 1)));
    assert_eq!(refresh(&mut view, &rows), rows.len());
    view.invalidate();
    rows.insert(0, 3);
    assert_eq!(refresh(&mut view, &rows), rows.len());
    check(&view, &rows);
    // Even when the generations and row counts are very close, histories
    // of independent collections are never interchangeable.
    let mut other: Rows = serde_json::from_slice(&serde_json::to_vec(&rows).unwrap()).unwrap();
    other.track_changes(256);
    for i in 0..128 {
        other.insert(i % rows.len(), i);
    }
    assert_eq!(refresh(&mut view, &other), other.len());
    check(&view, &other);
    other.track_changes(0);
    other.insert(1, 4);
    assert_eq!(refresh(&mut view, &other), other.len());
}

#[test]
fn arbitrary_changes_match_stable_full_sort_and_recover_after_panic() {
    let mut rows = Rows::default();
    rows.track_changes(32);
    let mut view = Projection::default();
    refresh(&mut view, &rows);
    let mut seed = 0x1234_5678_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    for _ in 0..2000 {
        for _ in 0..(next() % 38) {
            let key = next() % 200;
            match next() % 75 {
                0 => {
                    rows.remove(&key);
                }
                1 => {
                    rows.move_to(&key, next() % 250);
                }
                2 => {
                    if let Some(value) = rows.get_mut(&key) {
                        *value = next();
                    }
                }
                _ => {
                    rows.insert(key, next());
                }
            }
        }
        refresh(&mut view, &rows);
        check(&view, &rows);
    }
    rows.insert(1, 42);
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        view.refresh(&rows, |_, _| panic!("interrupted"), |a, b| a.cmp(b));
    }));
    assert!(failure.is_err());
    assert!(!view.current(&rows));
    assert_eq!(refresh(&mut view, &rows), rows.len());
    check(&view, &rows);
}
