//! Cursor and durability guarantees for SQLite event streams.
#![cfg(feature = "sqlite")]

use rstui_data::{
    DataError,
    HistoryCursor::{After, Before},
    SqliteStore,
    sqlite::Condition,
};
use std::num::NonZeroUsize;

fn rows(count: usize) -> NonZeroUsize {
    count.try_into().unwrap()
}

#[test]
fn interleaved_streams_page_both_ways_across_gaps_and_appends() -> Result<(), DataError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("messages.db");
    let mut db = SqliteStore::open(&path)?;
    let reader = SqliteStore::open_read_only(&path)?;
    assert_eq!(
        db.append_history(
            1,
            (1..=10).map(|n| (if n % 2 == 1 { "chat" } else { "log" }, n))
        )?,
        10
    );
    let latest = reader.history::<u32>("chat", 1, None, rows(2))?;
    assert_eq!(
        latest.items.iter().map(|i| i.value).collect::<Vec<_>>(),
        [7, 9]
    );
    assert_eq!(latest.previous, Some(Before(7)));
    assert_eq!(latest.next, None);
    db.append_history(1, [("chat", 11), ("log", 12)])?;
    let older = reader.history::<u32>("chat", 1, latest.previous, rows(2))?;
    assert_eq!(older.previous, Some(Before(3)));
    assert_eq!(older.next, Some(After(5)));
    let start = reader.history::<u32>("chat", 1, older.previous, rows(2))?;
    assert_eq!(start.previous, None);
    assert_eq!(start.items.len(), 1);
    assert_eq!(start.items[0].value, 1);
    let forward = reader.history::<u32>("chat", 1, older.next, rows(2))?;
    assert_eq!(forward.items, latest.items);
    assert_eq!(forward.next, Some(After(9)));
    assert_eq!(
        reader
            .history::<u32>("chat", 1, forward.next, rows(2))?
            .items[0]
            .value,
        11
    );
    assert!(
        reader
            .history::<u32>("unknown", 1, None, rows(1))?
            .items
            .is_empty()
    );
    Ok(())
}

#[test]
fn retain_only_affects_one_stream_and_never_reuses_committed_ids() -> Result<(), DataError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("events.db");
    let mut db = SqliteStore::open(&path)?;
    db.append_history(1, [("b", 5), ("a", 1), ("a", 2), ("a", 3)])?;
    let last = db.history::<i32>("a", 1, None, rows(1))?;
    assert_eq!(db.retain_history("a", 8)?, 0);
    assert_eq!(db.retain_history("a", 1)?, 2);
    let expired = db.history::<i32>("a", 1, last.previous, rows(2))?;
    assert!(expired.items.is_empty());
    assert_eq!(expired.previous, None);
    assert_eq!(db.retain_history("a", 0)?, 1);
    db.append_history(1, [("a", 4)])?;
    drop(db);
    let mut reader = SqliteStore::open_read_only(&path)?;
    let after = reader.history::<i32>("a", 1, Some(After(last.items[0].sequence)), rows(3))?;
    assert_eq!(after.items.len(), 1);
    assert_eq!(after.items[0].value, 4);
    assert_eq!(
        reader.history::<i32>("b", 1, None, rows(3))?.items[0].value,
        5
    );
    assert!(reader.append_history(1, [("a", 5)]).is_err());
    assert!(reader.retain_history("b", 0).is_err());
    Ok(())
}

#[test]
fn checkpoint_trim_and_append_share_a_transaction() -> Result<(), DataError> {
    let mut db = SqliteStore::memory()?;
    db.transaction(|tx| {
        tx.append_history(1, [("a", 1), ("b", 2)])?;
        tx.put("checkpoint", "from", 1, &2, Condition::Absent)?;
        Ok(())
    })?;
    let update = db.transaction(|tx| {
        tx.retain_history("a", 0)?;
        tx.append_history(1, [("b", 3)])?;
        tx.put("checkpoint", "from", 1, &3, Condition::Absent)
    });
    assert!(matches!(update, Err(DataError::Conflict)));
    assert_eq!(db.get::<u32>("checkpoint", "from", 1)?.unwrap().value, 2);
    assert_eq!(db.history::<u32>("a", 1, None, rows(1))?.items[0].value, 1);
    assert_eq!(db.history::<u32>("b", 1, None, rows(2))?.items.len(), 1);
    Ok(())
}

#[test]
fn byte_budget_limits_each_page_without_skipping_messages() -> Result<(), DataError> {
    let mut db = SqliteStore::memory()?.with_limit(40);
    let too_long = "x".repeat(1024);
    assert!(matches!(
        db.append_history(1, [("a", "ok"), ("b", too_long.as_str())]),
        Err(DataError::TooLarge { limit: 40 })
    ));
    assert!(
        db.history::<String>("a", 1, None, rows(1))?
            .items
            .is_empty()
    );
    db.append_history(1, [("a", "first"), ("a", "second"), ("a", "third")])?;
    let tail = db.history::<String>("a", 1, None, rows(9))?;
    assert_eq!(tail.items.len(), 1);
    assert_eq!(tail.items[0].value, "third");
    let mid = db.history::<String>("a", 1, tail.previous, rows(9))?;
    assert_eq!(mid.items[0].value, "second");
    assert_eq!(db.history::<String>("a", 1, mid.next, rows(9))?, tail);
    assert!(matches!(
        db.history::<String>("a", 2, None, rows(1)),
        Err(DataError::Version {
            expected: 2,
            found: 1
        })
    ));
    let small = db.with_limit(8);
    assert!(matches!(
        small.history::<String>("a", 1, None, rows(1)),
        Err(DataError::TooLarge { limit: 8 })
    ));
    Ok(())
}

#[test]
fn prepared_writer_rolls_back_one_batch_then_recovers() -> Result<(), DataError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("writer.db");
    let mut db = SqliteStore::open(&path)?.with_limit(64);
    let mut other = SqliteStore::open(&path)?;
    {
        let mut writer = db.history_writer()?;
        assert_eq!(writer.append(1, [("test", "first")])?, 1);
        let oversized = "x".repeat(64);
        assert!(matches!(
            writer.append(1, [("test", "rollback"), ("test", oversized.as_str())]),
            Err(DataError::TooLarge { .. })
        ));
        // A long-lived prepared writer does not pin a transaction.
        other.append_history(1, [("test", "second")])?;
        writer.append(1, [("test", "third")])?;
    }
    let data = db.history::<String>("test", 1, None, rows(8))?;
    assert_eq!(data.items.len(), 2);
    assert_eq!(data.items[0].value, "second");
    assert_eq!(data.items[1].value, "third");
    let all = other.history::<String>("test", 1, None, rows(8))?;
    assert_eq!(all.items.len(), 3);
    assert_eq!(all.items[0].value, "first");
    Ok(())
}

#[test]
fn tail_acknowledges_only_accepted_events_and_sees_later_commits() -> Result<(), DataError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("tail.db");
    let mut writer = SqliteStore::open(&path)?;
    writer.append_history(1, [("a", "one"), ("b", "two"), ("a", "three")])?;
    let reader = SqliteStore::open_read_only(&path)?;
    let mut tail = reader.tail_history("a", 1, 0)?;
    assert_eq!(tail.drain(0, |_| panic!())?, 0);
    let result = tail.drain(32, |entry| {
        let text: &str = entry.decode()?;
        if text == "three" {
            return Err(DataError::Conflict);
        }
        assert_eq!(text, "one");
        Ok(())
    });
    assert!(matches!(result, Err(DataError::Conflict)));
    assert_eq!(tail.position(), 1);
    assert_eq!(
        tail.drain(1, |v| {
            assert_eq!(v.decode::<&str>()?, "three");
            Ok(())
        })?,
        1
    );
    assert_eq!(tail.position(), 3);
    assert_eq!(tail.drain(32, |_| panic!())?, 0);
    writer.append_history(1, [("a", "four")])?;
    assert_eq!(
        tail.drain(32, |v| {
            assert_eq!(v.sequence, 4);
            Ok(())
        })?,
        1
    );
    let mut resumed = reader.tail_history("a", 1, tail.position())?;
    writer.append_history(2, [("a", "five")])?;
    assert!(matches!(
        resumed.drain(1, |_| panic!()),
        Err(DataError::Version {
            expected: 1,
            found: 2
        })
    ));
    assert_eq!(resumed.position(), 4);
    Ok(())
}

#[test]
fn tail_honors_combined_byte_limit() -> Result<(), DataError> {
    let mut db = SqliteStore::memory()?.with_limit(40);
    db.append_history(1, [("a", 1), ("a", 2)])?;
    let mut tail = db.tail_history("a", 1, 0)?;
    for i in [1, 2] {
        assert_eq!(
            tail.drain(4, |v| {
                assert_eq!(v.decode::<u32>()?, i);
                Ok(())
            })?,
            1
        );
    }
    assert_eq!(tail.drain(4, |_| panic!())?, 0);
    Ok(())
}
