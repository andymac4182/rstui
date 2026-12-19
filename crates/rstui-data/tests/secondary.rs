//! Compare borrowed relations with a scan, including structural edits.
use rstui_data::{Collection, SecondaryIndex};

#[test]
fn coalesces_one_batch_and_rebuilds_after_missed_or_structural_changes() {
    let mut rows: Collection<_, _> = [(3, "ops"), (1, "design"), (2, "ops")]
        .into_iter()
        .collect();
    rows.track_changes(4);
    let mut index = SecondaryIndex::default();
    let refresh = |index: &mut SecondaryIndex<String>, rows: &Collection<i32, &str>| {
        let mut calls = 0;
        index.refresh(rows, |_, value| {
            calls += 1;
            value.to_string()
        });
        calls
    };
    assert_eq!(refresh(&mut index, &rows), 3);
    assert_eq!(refresh(&mut index, &rows), 0);
    assert_eq!(index.indices(&rows, "ops"), [0, 2]);
    rows.insert(1, "ops");
    rows.insert(4, "archive");
    rows.insert(1, "archive");
    assert!(index.indices(&rows, "ops").is_empty());
    assert_eq!(refresh(&mut index, &rows), 2);
    assert_eq!(index.indices(&rows, "archive"), [1, 3]);
    assert!(index.indices(&rows, "design").is_empty());
    for _ in 0..5 {
        rows.insert(1, "ops");
    }
    assert_eq!(refresh(&mut index, &rows), 4);
    assert_eq!(index.indices(&rows, "ops"), [0, 1, 2]);
    rows.move_to(&4, 0);
    rows.remove(&2);
    rows.insert(3, "archive");
    assert_eq!(refresh(&mut index, &rows), 3);
    assert!(
        index
            .rows(&rows, "archive")
            .rev()
            .map(|(&k, _)| k)
            .eq([3, 4])
    );
    rows.clear();
    assert_eq!(refresh(&mut index, &rows), 0);
    assert!(index.current(&rows));
    assert!(index.indices(&rows, "ops").is_empty());
    let other = [(10, "archive")].into_iter().collect();
    assert!(!index.current(&other));
    assert_eq!(refresh(&mut index, &other), 1);
    index.invalidate();
    assert!(index.rows(&other, "archive").next().is_none());
    assert_eq!(refresh(&mut index, &other), 1);
}

#[test]
fn failed_classification_cannot_publish_partially_updated_positions() {
    let mut rows: Collection<_, _> = [(1, 1), (2, 2)].into_iter().collect();
    rows.track_changes(4);
    let mut index = SecondaryIndex::default();
    index.refresh(&rows, |_, &v| v);
    rows.insert(1, 2);
    rows.insert(2, 3);
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        index.refresh(&rows, |&k, &v| {
            assert_ne!(k, 2);
            v
        });
    }));
    assert!(failure.is_err());
    assert!(!index.current(&rows));
    assert!(index.indices(&rows, &2).is_empty());
    index.refresh(&rows, |_, &v| v);
    assert_eq!(index.indices(&rows, &2), [0]);
    assert_eq!(index.indices(&rows, &3), [1]);
}

#[test]
fn readers_at_different_rates_match_scanning_the_source() {
    let mut seed = 2026_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    let mut rows = Collection::default();
    rows.track_changes(16);
    let mut readers = [SecondaryIndex::default(), SecondaryIndex::default()];
    for tick in 0..2000 {
        for _ in 0..next() % 12 {
            let id = next() % 200;
            match next() % 40 {
                0 => {
                    rows.move_to(&id, next() % 200);
                }
                1 => {
                    rows.remove(&id);
                }
                _ => {
                    rows.insert(id, next() % 13);
                }
            }
        }
        for (i, index) in readers.iter_mut().enumerate() {
            if i == 1 && tick % 7 != 0 {
                continue;
            }
            index.refresh(&rows, |_, &id| id);
            for group in 0..13 {
                let actual = index.rows(&rows, &group);
                assert_eq!(actual.len(), index.indices(&rows, &group).len());
                let expected = rows
                    .rows()
                    .iter()
                    .filter(|(_, g)| *g == group)
                    .map(|(k, v)| (k, v));
                assert!(
                    actual.eq(expected),
                    "reader {i}, batch {tick}, group {group}"
                );
            }
        }
    }
}
