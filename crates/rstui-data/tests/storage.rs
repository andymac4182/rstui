//! Persistence integration tests use private temporary directories.
use rstui_data::{DataError, JsonFile, storage::read_json};

#[test]
fn missing_migration_and_failed_save_preserve_previous_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let old = JsonFile::new(tmp.path().join("nested/state.json"), 1);
    assert_eq!(old.load::<i32>().unwrap(), None);
    old.save(&47).unwrap();
    let new = JsonFile::new(old.path(), 2);
    assert!(matches!(
        new.load::<String>(),
        Err(DataError::Version {
            expected: 2,
            found: 1
        })
    ));
    let migrated = new
        .load_with(|v, raw| {
            assert_eq!(v, 1);
            Ok(serde_json::from_str::<i32>(raw.get())?.to_string())
        })
        .unwrap();
    assert_eq!(migrated.as_deref(), Some("47"));
    assert_eq!(old.load::<i32>().unwrap(), Some(47));
    assert!(matches!(
        new.clone().with_limit(8).save(&"oversize"),
        Err(DataError::TooLarge { limit: 8 })
    ));
    assert!(matches!(
        new.clone().with_limit(8).load::<u8>(),
        Err(DataError::TooLarge { .. })
    ));
    assert_eq!(old.load::<i32>().unwrap(), Some(47));
    new.save("replaced").unwrap();
    assert_eq!(new.load::<String>().unwrap().as_deref(), Some("replaced"));
    // A leftover temporary file after a crash is irrelevant to readers.
    std::fs::write(new.path().with_extension("tmp"), b"{").unwrap();
    assert_eq!(new.load::<String>().unwrap().as_deref(), Some("replaced"));
    std::fs::write(new.path(), b"{").unwrap();
    assert!(matches!(new.load::<String>(), Err(DataError::Json(_))));
}

#[test]
fn exact_bound_and_typed_document_numbers() {
    assert_eq!(read_json::<i64>(&b"-44"[..], 3).unwrap(), -44);
    assert!(matches!(
        read_json::<i64>(&b"-44 "[..], 3),
        Err(DataError::TooLarge { limit: 3 })
    ));
    let tmp = tempfile::tempdir().unwrap();
    let file = JsonFile::new(tmp.path().join("state"), 4);
    file.save(&u128::MAX).unwrap();
    let n = std::fs::metadata(file.path()).unwrap().len() as usize;
    assert_eq!(
        file.clone().with_limit(n).load::<u128>().unwrap(),
        Some(u128::MAX)
    );
    file.clone().with_limit(n).save(&u128::MAX).unwrap();
    assert!(matches!(
        file.with_limit(n - 1).save(&u128::MAX),
        Err(DataError::TooLarge { .. })
    ));
}

#[test]
fn serialization_errors_never_replace_a_file() {
    use std::collections::BTreeMap;
    let dir = tempfile::tempdir().unwrap();
    let file = JsonFile::new(dir.path().join("saved"), 1);
    file.save("original").unwrap();
    let invalid_key = BTreeMap::from([((1, 2), "cannot be a JSON map key")]);
    assert!(matches!(file.save(&invalid_key), Err(DataError::Json(_))));
    assert_eq!(file.load::<String>().unwrap().as_deref(), Some("original"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(feature = "sqlite")]
mod sqlite {
    use super::*;
    use rstui_data::sqlite::{Condition::*, SqliteStore};

    #[test]
    fn reopen_conflicts_rollback_and_no_revision_reuse() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("docs.db");
        let mut db = SqliteStore::open(&path).unwrap();
        let rev = db.put("rooms", "rust", 1, &[12, 44], Absent).unwrap();
        let mut other = SqliteStore::open(&path).unwrap();
        assert_eq!(
            other
                .get::<Vec<i32>>("rooms", "rust", 1)
                .unwrap()
                .unwrap()
                .revision,
            rev
        );
        let next = db.put("rooms", "rust", 1, &[45], Revision(rev)).unwrap();
        let err = other.transaction(|batch| {
            batch.put("settings", "dark", 1, &true, Absent)?;
            assert!(batch.get::<bool>("settings", "dark", 1)?.unwrap().value);
            batch.put("rooms", "rust", 1, &[88], Revision(rev))?;
            Ok(())
        });
        assert!(matches!(err, Err(DataError::Conflict)));
        assert!(db.get::<bool>("settings", "dark", 1).unwrap().is_none());
        assert!(matches!(
            other.delete("rooms", "rust", Revision(rev)),
            Err(DataError::Conflict)
        ));
        assert!(db.delete("rooms", "rust", Revision(next)).unwrap());
        let last = db.put("rooms", "rust", 1, &[90], Absent).unwrap();
        assert!(last > next);
        assert!(matches!(
            other.put("rooms", "rust", 1, &[50], Revision(next)),
            Err(DataError::Conflict)
        ));
        drop(other);
        drop(db);
        let db = SqliteStore::open(&path).unwrap();
        assert_eq!(
            db.get::<Vec<i32>>("rooms", "rust", 1)
                .unwrap()
                .unwrap()
                .value,
            [90]
        );
    }

    #[test]
    fn namespaced_pagination_and_migration_obey_limits() {
        let mut db = SqliteStore::memory().unwrap();
        for name in ["z", "a", "b"] {
            db.put("one", name, 3, &55, Any).unwrap();
        }
        db.put("two", "a", 1, "other", Absent).unwrap();
        assert_eq!(db.keys("one", None, 2).unwrap(), ["a", "b"]);
        assert_eq!(db.keys("one", Some("b"), 10).unwrap(), ["z"]);
        assert_eq!(
            db.get::<String>("two", "a", 1).unwrap().unwrap().value,
            "other"
        );
        assert!(matches!(
            db.get::<i32>("one", "a", 4),
            Err(DataError::Version { .. })
        ));
        let upgraded = db
            .get_with("one", "a", 4, |_, raw| Ok(raw.get().to_owned()))
            .unwrap()
            .unwrap();
        assert_eq!(upgraded.value, "55");
        let mut db = db.with_limit(10);
        assert!(matches!(
            db.get::<i32>("one", "a", 3),
            Err(DataError::TooLarge { .. })
        ));
        assert!(matches!(
            db.put("one", "a", 3, &90, Any),
            Err(DataError::TooLarge { .. })
        ));
        assert_eq!(
            db.with_limit(100)
                .get::<i32>("one", "a", 3)
                .unwrap()
                .unwrap()
                .value,
            55
        );
    }
}

#[cfg(feature = "sqlite")]
#[test]
fn read_only_inspection_never_creates_or_modifies_a_database() {
    use rstui_data::sqlite::{Condition, SqliteStore};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    assert!(SqliteStore::open_read_only(&path).is_err());
    assert!(!path.exists());
    let revision = SqliteStore::open(&path)
        .unwrap()
        .put("ui", "cursor", 1, &7, Condition::Absent)
        .unwrap();
    let original = std::fs::read(&path).unwrap();
    let mut readonly = SqliteStore::open_read_only(&path).unwrap();
    let record = readonly.get::<i32>("ui", "cursor", 1).unwrap().unwrap();
    assert_eq!((record.value, record.revision), (7, revision));
    assert!(readonly.delete("ui", "cursor", Condition::Any).is_err());
    assert!(
        readonly
            .put("ui", "other", 1, &8, Condition::Absent)
            .is_err()
    );
    drop(readonly);
    assert_eq!(original, std::fs::read(&path).unwrap());
}
