//! Transactional SQLite key-value documents for local application state.
//!
//! Open on a worker. Keep a connection there or use separate connections
//! with revision checks. A transaction closure can update several documents
//! atomically, including documents in different namespaces.
//!
//! ```
//! use rstui_data::sqlite::{SqliteStore, Condition};
//! let mut store = SqliteStore::memory()?;
//! let rev = store.put("ui", "zoom", 1, &3, Condition::Absent)?;
//! store.put("ui", "zoom", 1, &5, Condition::Revision(rev))?;
//! assert_eq!(store.get::<u32>("ui", "zoom", 1)?.unwrap().value, 5);
//! # Ok::<(), rstui_data::DataError>(())
//! ```

mod history;
pub use history::{HistoryCursor, HistoryEntry, HistoryTail, HistoryWriter};

use crate::{
    DataError,
    storage::{DEFAULT_LIMIT, decode, encode_into},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::{path::Path, time::Duration};

impl From<rusqlite::Error> for DataError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

/// Compare against the last observed document before changing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    /// No precondition.
    Any,
    /// The key must be empty.
    Absent,
    /// Must still exist with this exact revision.
    Revision(i64),
}

/// A successful read includes a revision for the next conditional write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record<T> {
    /// Monotonic document revision within the database.
    pub revision: i64,
    /// Decoded application value.
    pub value: T,
}

/// Versioned documents and append-only streams. Manages the
/// `rstui_documents` and `rstui_history` tables, plus their indexes.
pub struct SqliteStore {
    conn: Connection,
    limit: usize,
    // Retain capacity across successful writes. Never print user payloads.
    scratch: Vec<u8>,
}

impl std::fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStore")
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

impl SqliteStore {
    /// Open or create a database. Its parent directory must exist.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DataError> {
        Self::from_connection(Connection::open(path)?)
    }
    /// Open an existing database for inspection. This never initializes
    /// the schema or creates the database. SQLite rejects writes, and reads
    /// fail if this is not an initialized rstui document store.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self, DataError> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        Ok(Self {
            conn,
            limit: DEFAULT_LIMIT,
            scratch: Vec::new(),
        })
    }
    /// Open an isolated temporary database.
    pub fn memory() -> Result<Self, DataError> {
        Self::from_connection(Connection::open_in_memory()?)
    }
    /// Adopt a connection, initialize the schema and set a five second busy timeout.
    pub fn from_connection(conn: Connection) -> Result<Self, DataError> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS rstui_documents (
            revision INTEGER PRIMARY KEY AUTOINCREMENT,
            namespace TEXT NOT NULL,
            name TEXT NOT NULL,
            body BLOB NOT NULL,
            UNIQUE(namespace, name)
        );
        CREATE TABLE IF NOT EXISTS rstui_history (
            sequence INTEGER PRIMARY KEY AUTOINCREMENT,
            stream TEXT NOT NULL,
            body BLOB NOT NULL
        );
        CREATE INDEX IF NOT EXISTS rstui_history_stream_sequence
            ON rstui_history(stream, sequence);",
        )?;
        Ok(Self {
            conn,
            limit: DEFAULT_LIMIT,
            scratch: Vec::new(),
        })
    }
    /// Set the maximum encoded size of a document, individual event or
    /// returned history page. Appending a batch checks each event separately.
    #[must_use]
    pub fn with_limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }
    /// Read a single key. Missing keys return `None`.
    pub fn get<T: DeserializeOwned>(
        &self,
        namespace: &str,
        key: &str,
        version: u32,
    ) -> Result<Option<Record<T>>, DataError> {
        self.get_with(namespace, key, version, |found, _| {
            Err(DataError::Version {
                expected: version,
                found,
            })
        })
    }
    /// Read or explicitly migrate an older document in memory.
    pub fn get_with<T: DeserializeOwned>(
        &self,
        namespace: &str,
        key: &str,
        version: u32,
        migrate: impl FnOnce(u32, &RawValue) -> Result<T, DataError>,
    ) -> Result<Option<Record<T>>, DataError> {
        read(&self.conn, self.limit, namespace, key, version, migrate)
    }
    /// Write or replace a document. The result is its new revision.
    pub fn put<T: Serialize + ?Sized>(
        &mut self,
        namespace: &str,
        key: &str,
        version: u32,
        value: &T,
        condition: Condition,
    ) -> Result<i64, DataError> {
        self.transaction(|tx| tx.put(namespace, key, version, value, condition))
    }
    /// Remove a key. Returns whether a document existed.
    pub fn delete(
        &mut self,
        namespace: &str,
        key: &str,
        condition: Condition,
    ) -> Result<bool, DataError> {
        self.transaction(|tx| tx.delete(namespace, key, condition))
    }
    /// Read a bounded, sorted page of keys after an optional exclusive cursor.
    pub fn keys(
        &self,
        namespace: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>, DataError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT name FROM rstui_documents WHERE namespace=?1
             AND (?2 IS NULL OR name>?2) ORDER BY name LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![namespace, after, i64::try_from(limit).unwrap_or(i64::MAX)],
            |row| row.get(0),
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Acquire a write transaction before checking revisions. Returning any
    /// error rolls back all changes made by the closure.
    pub fn transaction<R>(
        &mut self,
        op: impl FnOnce(&mut WriteBatch<'_>) -> Result<R, DataError>,
    ) -> Result<R, DataError> {
        let mut batch = WriteBatch {
            scratch: &mut self.scratch,
            tx: self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?,
            limit: self.limit,
        };
        let result = op(&mut batch)?;
        batch.tx.commit()?;
        Ok(result)
    }
}

/// Access to documents inside [`SqliteStore::transaction`].
pub struct WriteBatch<'a> {
    tx: Transaction<'a>,
    scratch: &'a mut Vec<u8>,
    limit: usize,
}
impl WriteBatch<'_> {
    /// Read the current value, including earlier writes in this transaction.
    pub fn get<T: DeserializeOwned>(
        &self,
        namespace: &str,
        key: &str,
        version: u32,
    ) -> Result<Option<Record<T>>, DataError> {
        read(&self.tx, self.limit, namespace, key, version, |found, _| {
            Err(DataError::Version {
                expected: version,
                found,
            })
        })
    }
    fn check(&self, namespace: &str, key: &str, condition: Condition) -> Result<(), DataError> {
        let expected = match condition {
            Condition::Any => return Ok(()),
            Condition::Absent => None,
            Condition::Revision(rev) => Some(rev),
        };
        let revision = self
            .tx
            .query_row(
                "SELECT revision FROM rstui_documents WHERE namespace=? AND name=?",
                (namespace, key),
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        if expected != revision {
            return Err(DataError::Conflict);
        }
        Ok(())
    }
    /// Write a document or signal a conflict. Revisions are never reused
    /// after a committed delete, even when a key is recreated.
    pub fn put<T: Serialize + ?Sized>(
        &mut self,
        namespace: &str,
        key: &str,
        version: u32,
        value: &T,
        condition: Condition,
    ) -> Result<i64, DataError> {
        self.check(namespace, key, condition)?;
        encode_into(self.scratch, value, version, self.limit)?;
        self.tx.execute(
            "INSERT OR REPLACE INTO rstui_documents (namespace,name,body) VALUES (?,?,?)",
            params![namespace, key, self.scratch.as_slice()],
        )?;
        Ok(self.tx.last_insert_rowid())
    }
    /// Delete a document or signal a conflict.
    pub fn delete(
        &mut self,
        namespace: &str,
        key: &str,
        condition: Condition,
    ) -> Result<bool, DataError> {
        self.check(namespace, key, condition)?;
        Ok(self.tx.execute(
            "DELETE FROM rstui_documents WHERE namespace=? AND name=?",
            (namespace, key),
        )? > 0)
    }
}

fn read<T: DeserializeOwned>(
    conn: &Connection,
    limit: usize,
    namespace: &str,
    key: &str,
    version: u32,
    migrate: impl FnOnce(u32, &RawValue) -> Result<T, DataError>,
) -> Result<Option<Record<T>>, DataError> {
    // Avoid materializing an oversize blob in Rust or in the SQLite result.
    let mut stmt = conn.prepare_cached(
        "SELECT revision, CASE WHEN length(body)<=?3 THEN body END
        FROM rstui_documents WHERE namespace=?1 AND name=?2",
    )?;
    let mut rows = stmt.query(params![
        namespace,
        key,
        i64::try_from(limit).unwrap_or(i64::MAX)
    ])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let revision = row.get::<_, i64>(0)?;
    Ok(Some(Record {
        revision,
        value: decode(row_body(row, limit)?, version, migrate)?,
    }))
}

fn row_body<'a>(row: &'a rusqlite::Row<'_>, limit: usize) -> Result<&'a [u8], DataError> {
    let raw = row.get_ref(1)?;
    raw.as_blob_or_null()
        .map_err(|_| rusqlite::Error::InvalidColumnType(1, "body".into(), raw.data_type()))?
        .ok_or(DataError::TooLarge { limit })
}
