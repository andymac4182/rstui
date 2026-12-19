//! Conditional replacement across file and database handles.
use rstui_data::{DataError, Document, JsonFile, Persisted};
use std::{fs, sync::Barrier, thread};

fn conflict(doc: &Document) {
    let (initial, create) = doc.load::<String>().unwrap();
    assert_eq!(initial, None);
    let saved = create.save("one").unwrap();
    assert!(matches!(create.save("overwrite"), Err(DataError::Conflict)));
    let (value, old) = doc.load::<String>().unwrap();
    assert_eq!(value.as_deref(), Some("one"));
    let _latest = saved.save("two").unwrap();
    assert!(matches!(old.save("three"), Err(DataError::Conflict)));
    let (value, frozen) = doc.clone().read_only().load::<String>().unwrap();
    assert_eq!(value.as_deref(), Some("two"));
    assert!(
        matches!(frozen.save("no"),Err(DataError::Io(e)) if e.kind()==std::io::ErrorKind::PermissionDenied)
    );
    assert_eq!(doc.load::<String>().unwrap().0.as_deref(), Some("two"));
}

#[test]
fn missing_existing_and_read_only() {
    let temp = tempfile::tempdir().unwrap();
    conflict(&Document::json(JsonFile::new(
        temp.path().join("a.json"),
        1,
    )));
    #[cfg(feature = "sqlite")]
    conflict(&Document::sqlite(temp.path().join("a.db"), "ui", "doc", 1).unwrap());
}

#[test]
fn two_in_process_writers_cannot_replace_each_others_edits() {
    let temp = tempfile::tempdir().unwrap();
    let doc = Document::json(JsonFile::new(temp.path().join("a.json"), 1));
    let gate = Barrier::new(2);
    for _ in 0..12 {
        let (current, stamp) = doc.load::<u64>().unwrap();
        let next = current.unwrap_or_default() + 1;
        thread::scope(|scope| {
            let a = scope.spawn(|| {
                gate.wait();
                stamp.save(&next)
            });
            let b = scope.spawn(|| {
                gate.wait();
                stamp.save(&(next + 1))
            });
            match (a.join().unwrap(), b.join().unwrap()) {
                (Ok(_), Err(DataError::Conflict)) | (Err(DataError::Conflict), Ok(_)) => {}
                other => panic!("one writer should lose: {other:?}"),
            }
        });
    }
}

#[test]
fn changed_corrupted_or_deleted_files_keep_the_draft_and_external_state() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("a.json");
    let file = JsonFile::new(&path, 1);
    for replacement in [
        Some("invalid"),
        Some(r#"{"version":1,"value":"other"}"#),
        None,
    ] {
        file.save("initial").unwrap();
        let mut doc = Persisted::json(file.clone(), String::new).unwrap();
        doc.set("draft".into());
        let job = doc.prepare().unwrap();
        if let Some(data) = replacement {
            fs::write(&path, data).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        assert!(matches!(doc.apply(job.write()), Err(DataError::Conflict)));
        assert!(doc.dirty() && !doc.saving());
        assert_eq!(doc.get(), "draft");
        assert_eq!(fs::read_to_string(&path).ok().as_deref(), replacement);
    }
}

fn migrate_prefs(v1: &Document, v2: &Document) {
    use rstui_data::{SaveStatus, json};

    let migrate = |found, raw: &json::value::RawValue| {
        if found != 1 {
            return Err(DataError::Version { expected: 2, found });
        }
        let id: u64 = json::from_str(raw.get())?;
        Ok(vec![id])
    };
    let open = || Persisted::load_with(v2, Vec::new, migrate).unwrap();
    assert_eq!((v1.version(), v2.version()), (1, 2));
    let mut missing = open();
    assert!(missing.get().is_empty());
    assert!(missing.prepare().is_none());
    let (_, create) = v1.load::<u64>().unwrap();
    let revision = create.save(&41).unwrap();

    assert!(matches!(
        v2.load::<Vec<u64>>(),
        Err(DataError::Version {
            expected: 2,
            found: 1
        })
    ));
    let (converted, stamp) = v2.clone().read_only().load_with(migrate).unwrap();
    assert_eq!(converted, Some(vec![41]));
    assert!(
        matches!(stamp.save(&[41]), Err(DataError::Io(error)) if error.kind()==std::io::ErrorKind::PermissionDenied)
    );

    let mut converted = open();
    assert!(converted.dirty());
    assert_eq!(converted.get(), &[41]);
    assert_eq!(v1.load::<u64>().unwrap().0, Some(41));
    let pending = converted.prepare().unwrap();
    let _external = revision.save(&42).unwrap();
    assert!(matches!(
        converted.apply(pending.write()),
        Err(DataError::Conflict)
    ));
    assert!(converted.dirty());
    assert_eq!(v1.load::<u64>().unwrap().0, Some(42));

    let mut working = open();
    assert_eq!(working.get(), &[42]);
    let first = working.prepare().unwrap();
    working.update(|ids| ids.push(73));
    assert_eq!(working.apply(first.write()).unwrap(), SaveStatus::Dirty);
    let last = working.prepare().unwrap();
    assert_eq!(working.apply(last.write()).unwrap(), SaveStatus::Clean);
    let reopened = open();
    assert_eq!(reopened.get(), &[42, 73]);
    assert!(!reopened.dirty());
    assert!(matches!(
        v1.load_with::<u64>(|found, _| Err(DataError::Version { expected: 1, found })),
        Err(DataError::Version {
            expected: 1,
            found: 2
        })
    ));
    assert_eq!(open().get(), &[42, 73]);
}

#[test]
fn file_migration_checks_the_original_bytes_and_coalesces_edits() {
    let temp = tempfile::tempdir().unwrap();
    let doc = |version| Document::json(JsonFile::new(temp.path().join("tabs.json"), version));
    migrate_prefs(&doc(1), &doc(2));
}

#[cfg(feature = "sqlite")]
#[test]
fn sqlite_migration_checks_the_original_revision_and_coalesces_edits() {
    let temp = tempfile::tempdir().unwrap();
    let doc =
        |version| Document::sqlite(temp.path().join("prefs.db"), "ui", "tabs", version).unwrap();
    migrate_prefs(&doc(1), &doc(2));
}
