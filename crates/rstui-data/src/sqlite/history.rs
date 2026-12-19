//! Cursor-paged event history. Sequence numbers are unique within a database
//! and may contain gaps inside a stream.

use super::{SqliteStore, WriteBatch, row_body};
use crate::{
    DataError, Page,
    storage::{encode_into, event_value},
};
use rusqlite::{CachedStatement, Connection, Statement, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::num::NonZeroUsize;

/// An exclusive position in a stream. Keep it with its stream name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryCursor {
    /// Fetch older entries ending before this sequence.
    Before(i64),
    /// Fetch newer entries starting after this sequence.
    After(i64),
}

/// One persisted message and its stable database sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry<T> {
    /// Stable sequence in insertion order.
    pub sequence: i64,
    /// Decoded message or event.
    pub value: T,
}

impl<'a> HistoryEntry<&'a RawValue> {
    /// Deserialize the current event. The payload may borrow strings from
    /// the row until the visitor returns. Use owned fields to keep it.
    pub fn decode<T: Deserialize<'a>>(&self) -> Result<T, DataError> {
        Ok(serde_json::from_str(self.value.get())?)
    }
}

/// A bounded, resumable reader. The prepared statement is retained between
/// polls. SQLite holds a read snapshot only while a drain is in progress.
pub struct HistoryTail<'a> {
    statement: Statement<'a>,
    stream: &'a str,
    version: u32,
    after: i64,
    limit: usize,
}

impl HistoryTail<'_> {
    /// Sequence of the last successfully handled row, or the initial cursor.
    #[must_use]
    pub fn position(&self) -> i64 {
        self.after
    }

    /// Visit up to `count` rows, oldest first, within the encoded byte
    /// budget. A short batch can also mean the byte limit was reached.
    /// Returning an error leaves that row pending for the next drain.
    /// Keep the visitor short so a blocked consumer cannot pin a read
    /// snapshot. Save [`Self::position`] with the consumer state to resume.
    pub fn drain(
        &mut self,
        count: usize,
        mut visit: impl FnMut(HistoryEntry<&RawValue>) -> Result<(), DataError>,
    ) -> Result<usize, DataError> {
        if count == 0 {
            return Ok(0);
        }
        let mut rows = self.statement.query(params![
            self.stream,
            self.after,
            i64::try_from(self.limit).unwrap_or(i64::MAX),
            i64::try_from(count).unwrap_or(i64::MAX)
        ])?;
        let mut left = self.limit;
        let mut handled = 0;
        while let Some(row) = rows.next()? {
            let bytes = row_body(row, self.limit)?;
            if bytes.len() > left {
                break;
            }
            left -= bytes.len();
            let sequence = row.get(0)?;
            visit(HistoryEntry {
                sequence,
                value: event_value(bytes, self.version)?,
            })?;
            self.after = sequence;
            handled += 1;
        }
        Ok(handled)
    }
}

const FORWARD: &str = "SELECT sequence, CASE WHEN length(body)<=?3 THEN body END
                 FROM rstui_history WHERE stream=?1 AND sequence>?2
                 ORDER BY sequence ASC LIMIT ?4";

const INSERT: &str = "INSERT INTO rstui_history(stream,body) VALUES(?1,?2)";

/// Prepared statement for a dedicated ingest worker. A call to
/// [`Self::append`] is one complete transaction. No write lock is held
/// between calls. The Rust serialization buffer grows to the largest row.
pub struct HistoryWriter<'a> {
    conn: &'a Connection,
    statement: CachedStatement<'a>,
    scratch: &'a mut Vec<u8>,
    limit: usize,
}

impl HistoryWriter<'_> {
    /// Commit one batch, rolling back the whole batch on any error.
    pub fn append<S: AsRef<str>, T: Serialize>(
        &mut self,
        version: u32,
        events: impl IntoIterator<Item = (S, T)>,
    ) -> Result<usize, DataError> {
        // The writer exclusively borrows the store. The shared connection
        // reference lets the statement survive across transaction boundaries.
        let tx = Transaction::new_unchecked(self.conn, TransactionBehavior::Immediate)?;
        let written = insert(
            &mut self.statement,
            self.scratch,
            self.limit,
            version,
            events,
        )?;
        tx.commit()?;
        Ok(written)
    }
}

fn insert<S: AsRef<str>, T: Serialize>(
    stmt: &mut Statement<'_>,
    buffer: &mut Vec<u8>,
    limit: usize,
    version: u32,
    events: impl IntoIterator<Item = (S, T)>,
) -> Result<usize, DataError> {
    let mut written = 0;
    for (stream, value) in events {
        encode_into(buffer, &value, version, limit)?;
        written += stmt.execute(params![stream.as_ref(), buffer.as_slice()])?;
    }
    Ok(written)
}

impl SqliteStore {
    /// Follow an event stream from an exclusive sequence. Pass zero to read
    /// from the start. Use a separate writer connection for live updates.
    /// If the source was trimmed, reading resumes at the first retained row
    /// after the cursor. Sequences can have gaps between channels.
    ///
    /// ```
    /// use rstui_data::SqliteStore;
    /// let mut db = SqliteStore::memory()?;
    /// db.append_history(1, [("events", "started"),("events", "done")])?;
    /// let mut tail = db.tail_history("events", 1, 0)?;
    /// let count = tail.drain(10, |entry| {
    ///     let name: &str = entry.decode()?;
    ///     assert!(!name.is_empty());
    ///     Ok(())
    /// })?;
    /// assert_eq!(count, 2);
    /// assert_eq!(tail.position(), 2);
    /// # Ok::<(),rstui_data::DataError>(())
    /// ```
    pub fn tail_history<'a>(
        &'a self,
        stream: &'a str,
        version: u32,
        after: i64,
    ) -> Result<HistoryTail<'a>, DataError> {
        Ok(HistoryTail {
            statement: self.conn.prepare(FORWARD)?,
            stream,
            version,
            after,
            limit: self.limit,
        })
    }

    /// Prepare once to append many separate batches. Drop the writer before
    /// using other methods on this store. For atomic checkpoints alongside
    /// the events, use [`Self::transaction`] and [`WriteBatch::append_history`].
    ///
    /// ```
    /// use rstui_data::SqliteStore;
    /// let mut db = SqliteStore::memory()?;
    /// let mut writer = db.history_writer()?;
    /// for i in 0..4 {
    ///     writer.append(1, [("activity", i)])?;
    /// }
    /// # Ok::<(), rstui_data::DataError>(())
    /// ```
    pub fn history_writer(&mut self) -> Result<HistoryWriter<'_>, DataError> {
        Ok(HistoryWriter {
            conn: &self.conn,
            statement: self.conn.prepare_cached(INSERT)?,
            scratch: &mut self.scratch,
            limit: self.limit,
        })
    }

    /// Append a batch of (stream, value) pairs atomically. One statement and
    /// one serialization buffer serve the entire batch. Returns the row count.
    pub fn append_history<S: AsRef<str>, T: Serialize>(
        &mut self,
        version: u32,
        events: impl IntoIterator<Item = (S, T)>,
    ) -> Result<usize, DataError> {
        self.transaction(|tx| tx.append_history(version, events))
    }

    /// Read the latest page or follow a cursor. Results are in chronological
    /// order in both directions. A page is bounded by both the row count and
    /// the store's encoded byte limit. A single oversized row is an error.
    /// Use a fresh latest-page request to see newly appended events.
    ///
    /// ```
    /// use rstui_data::SqliteStore;
    /// let mut db = SqliteStore::memory()?;
    /// db.append_history(1, [("ops","ready"),("builds","test"),("ops","running")])?;
    /// let one = 1.try_into().unwrap();
    /// let newest = db.history::<String>("ops",1,None,one)?;
    /// assert_eq!(newest.items[0].value,"running");
    /// let older = db.history::<String>("ops",1,newest.previous,one)?;
    /// assert_eq!(older.items[0].value,"ready");
    /// # Ok::<(), rstui_data::DataError>(())
    /// ```
    pub fn history<T: DeserializeOwned>(
        &self,
        stream: &str,
        version: u32,
        cursor: Option<HistoryCursor>,
        count: NonZeroUsize,
    ) -> Result<Page<HistoryEntry<T>, HistoryCursor>, DataError> {
        let (sql, bound, reverse) = match cursor {
            Some(HistoryCursor::After(seq)) => (FORWARD, seq, false),
            earlier => (
                "SELECT sequence, CASE WHEN length(body)<=?3 THEN body END
                 FROM rstui_history WHERE stream=?1 AND sequence<=?2
                 ORDER BY sequence DESC LIMIT ?4",
                match earlier {
                    Some(HistoryCursor::Before(seq)) => seq.saturating_sub(1),
                    _ => i64::MAX,
                },
                true,
            ),
        };
        // Keep the boundary tests on the same snapshot as the page. Both
        // seeks use (stream, sequence), independent of the history depth.
        let tx = self.conn.unchecked_transaction()?;
        let mut items = Vec::new();
        {
            let mut query = tx.prepare_cached(sql)?;
            let mut rows = query.query(params![
                stream,
                bound,
                i64::try_from(self.limit).unwrap_or(i64::MAX),
                i64::try_from(count.get()).unwrap_or(i64::MAX)
            ])?;
            let mut left = self.limit;
            while let Some(row) = rows.next()? {
                let bytes = row_body(row, self.limit)?;
                if bytes.len() > left {
                    break;
                }
                left -= bytes.len();
                let value = serde_json::from_str(event_value(bytes, version)?.get())?;
                items.push(HistoryEntry {
                    sequence: row.get(0)?,
                    value,
                });
            }
        }
        if reverse {
            items.reverse();
        }
        let mut previous = None;
        let mut next = None;
        if let (Some(first), Some(last)) = (items.first(), items.last()) {
            let (older, newer): (bool, bool) = tx
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM rstui_history WHERE stream=?1 AND sequence<?2),
                        EXISTS(SELECT 1 FROM rstui_history WHERE stream=?1 AND sequence>?3)",
                )?
                .query_row(params![stream, first.sequence, last.sequence], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            previous = older.then_some(HistoryCursor::Before(first.sequence));
            next = newer.then_some(HistoryCursor::After(last.sequence));
        }
        tx.commit()?;
        Ok(Page {
            items,
            previous,
            next,
        })
    }

    /// Keep only the newest `count` events of one stream. Zero clears it.
    /// Returns the number removed. Other streams and documents are untouched.
    pub fn retain_history(&mut self, stream: &str, count: usize) -> Result<usize, DataError> {
        self.transaction(|tx| tx.retain_history(stream, count))
    }
}

impl WriteBatch<'_> {
    /// Append events in this transaction, for example alongside a checkpoint
    /// written with [`Self::put`]. Propagate errors to roll the batch back.
    pub fn append_history<S: AsRef<str>, T: Serialize>(
        &mut self,
        version: u32,
        events: impl IntoIterator<Item = (S, T)>,
    ) -> Result<usize, DataError> {
        let mut stmt = self.tx.prepare(INSERT)?;
        insert(&mut stmt, self.scratch, self.limit, version, events)
    }

    /// Trim one stream inside the current transaction.
    pub fn retain_history(&mut self, stream: &str, count: usize) -> Result<usize, DataError> {
        Ok(self
            .tx
            .prepare_cached(
                "DELETE FROM rstui_history WHERE stream=?1 AND sequence<=(
                 SELECT sequence FROM rstui_history WHERE stream=?1
                 ORDER BY sequence DESC LIMIT 1 OFFSET ?2)",
            )?
            .execute(params![stream, i64::try_from(count).unwrap_or(i64::MAX)])?)
    }
}
