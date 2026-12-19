//! Document lifetime, backpressure, failures and concurrent edits.
use rstui_data::{DataError, JsonFile, Persisted, SaveStatus};

#[test]
fn thousands_of_overlapping_edits_need_only_two_writes() {
    let temp = tempfile::tempdir().unwrap();
    let file = JsonFile::new(temp.path().join("count.json"), 1);
    let mut doc = Persisted::json(file.clone(), || 0_u64).unwrap();
    assert!(!doc.set(0));
    assert!(doc.prepare().is_none());
    doc.update(|x| *x += 1);
    let first = doc.prepare().unwrap();
    for n in 2..=10_000 {
        assert!(doc.set(n));
        assert!(doc.prepare().is_none());
    }
    assert_eq!(doc.apply(first.write()).unwrap(), SaveStatus::Dirty);
    assert_eq!(file.load::<u64>().unwrap(), Some(1));
    let last = doc.prepare().unwrap();
    assert_eq!(doc.apply(last.write()).unwrap(), SaveStatus::Clean);
    assert!(!doc.dirty());
    assert!(!doc.saving());
    assert_eq!(*Persisted::json(file, || 0_u64).unwrap().get(), 10_000);
}

#[test]
fn failures_keep_the_draft_and_old_disk_value_until_a_successful_retry() {
    let temp = tempfile::tempdir().unwrap();
    let file = JsonFile::new(temp.path().join("text"), 2).with_limit(64);
    file.save("old").unwrap();
    let mut draft = Persisted::json(file.clone(), String::new).unwrap();
    draft.set("x".repeat(65));
    let work = draft.prepare().unwrap();
    assert!(matches!(
        draft.apply(work.write()),
        Err(DataError::TooLarge { limit: 64 })
    ));
    assert!(draft.dirty() && !draft.saving());
    assert_eq!(draft.get().len(), 65);
    assert_eq!(file.load::<String>().unwrap().unwrap(), "old");
    draft.set("new".into());
    let work = draft.prepare().unwrap();
    assert_eq!(draft.apply(work.write()).unwrap(), SaveStatus::Clean);
    assert_eq!(file.load::<String>().unwrap().unwrap(), "new");
}

#[test]
fn old_acknowledgment_cannot_mark_reopened_document_clean() {
    let temp = tempfile::tempdir().unwrap();
    let file = JsonFile::new(temp.path().join("text"), 1);
    let mut first = Persisted::json(file.clone(), || 7).unwrap();
    first.set(8);
    let delayed = first.prepare().unwrap().write();
    drop(first);
    let mut reopened = Persisted::json(file, || 0).unwrap();
    reopened.set(9);
    let new = reopened.prepare().unwrap();
    assert_eq!(reopened.apply(delayed).unwrap(), SaveStatus::Obsolete);
    assert!(reopened.dirty() && reopened.saving());
    assert_eq!(reopened.apply(new.write()).unwrap(), SaveStatus::Clean);
}

#[cfg(feature = "sqlite")]
#[test]
fn independent_writers_require_a_fresh_revision() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("prefs.db");
    let open = || Persisted::sqlite(&path, "a", "key", 1, || 0_i64).unwrap();
    let mut first = open();
    let mut competing = open();
    first.set(1);
    competing.set(2);
    let work = first.prepare().unwrap();
    assert_eq!(first.apply(work.write()).unwrap(), SaveStatus::Clean);
    let work = competing.prepare().unwrap();
    assert!(matches!(
        competing.apply(work.write()),
        Err(DataError::Conflict)
    ));
    assert!(competing.dirty());
    assert_eq!(*competing.get(), 2);
    let mut old = open();
    old.set(42);
    first.set(3);
    let work = first.prepare().unwrap();
    assert_eq!(first.apply(work.write()).unwrap(), SaveStatus::Clean);
    let work = old.prepare().unwrap();
    assert!(matches!(old.apply(work.write()), Err(DataError::Conflict)));
    assert_eq!(*open().get(), 3);
    assert!(Persisted::sqlite(":memory:", "a", "key", 1, || 0).is_err());
}
