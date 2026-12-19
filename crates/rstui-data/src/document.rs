//! A document and the revision an edit was based on.
//!
//! Load and save on a worker. Keep the returned revision with the app's
//! values. For coalescing reducer edits, see [`crate::Persisted`].
//!
//! ```
//! use rstui_data::{Document, JsonFile, DataError};
//! # let dir = tempfile::tempdir()?;
//! let doc = Document::json(JsonFile::new(dir.path().join("layout.json"), 1));
//! let (layout, observed) = doc.load::<u16>()?;
//! let next = observed.save(&(layout.unwrap_or(20) + 1))?;
//! assert!(matches!(observed.save(&42), Err(DataError::Conflict)));
//! let _newest = next.save(&24)?;
//! # Ok::<(), DataError>(())
//! ```

use crate::{DataError, JsonFile, storage::FileCondition};
use serde::{Serialize, de::DeserializeOwned};
use std::{fmt, io, sync::Arc};

#[derive(Debug)]
enum Target {
    Json(JsonFile),
    #[cfg(feature = "sqlite")]
    Sqlite {
        path: std::path::PathBuf,
        namespace: String,
        key: String,
        version: u32,
    },
}

/// A shareable storage location. Creating a handle performs no I/O.
#[derive(Debug, Clone)]
pub struct Document {
    target: Arc<Target>,
    read_only: bool,
}

impl Document {
    /// A single-writer file. Before replacing an existing file the worker
    /// compares its bytes with those read. Two writers in this process
    /// using this API cannot silently overwrite divergent changes.
    /// For coordination across processes, use the SQLite adapter.
    #[must_use]
    pub fn json(file: JsonFile) -> Self {
        Self {
            target: Arc::new(Target::Json(file)),
            read_only: false,
        }
    }

    /// A SQLite document. Each command opens a connection on its worker.
    /// A conditional write checks the revision in the same transaction.
    #[cfg(feature = "sqlite")]
    pub fn sqlite(
        path: impl Into<std::path::PathBuf>,
        namespace: impl Into<String>,
        key: impl Into<String>,
        version: u32,
    ) -> Result<Self, DataError> {
        let path = path.into();
        if path.as_os_str().is_empty() || path.as_os_str() == ":memory:" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a persistent SQLite file is required",
            )
            .into());
        }
        Ok(Self {
            target: Arc::new(Target::Sqlite {
                path,
                namespace: namespace.into(),
                key: key.into(),
                version,
            }),
            read_only: false,
        })
    }

    /// Open existing data without creating a database. A revision returned
    /// through this handle rejects every write.
    #[must_use]
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Whether this handle permits reads only.
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// The schema version used for new writes.
    #[must_use]
    pub fn version(&self) -> u32 {
        match self.target.as_ref() {
            Target::Json(file) => file.version(),
            #[cfg(feature = "sqlite")]
            Target::Sqlite { version, .. } => *version,
        }
    }

    /// Load an optional value and a token for the next write. A missing
    /// value produces a create-only token. Malformed data is an error.
    pub fn load<T: DeserializeOwned>(&self) -> Result<(Option<T>, DocumentRevision), DataError> {
        self.load_with(|found, _| {
            Err(DataError::Version {
                expected: self.version(),
                found,
            })
        })
    }

    /// Decode the current schema directly. For a different version, call
    /// the migration with the stored version and raw JSON value. Reject
    /// unknown versions explicitly. This operation does not write back.
    /// The returned revision checks the original document before replacing it.
    pub fn load_with<T: DeserializeOwned>(
        &self,
        migrate: impl FnOnce(u32, &serde_json::value::RawValue) -> Result<T, DataError>,
    ) -> Result<(Option<T>, DocumentRevision), DataError> {
        let (value, stamp) = match self.target.as_ref() {
            Target::Json(file) => {
                let bytes = file.read_bytes()?;
                let value = bytes
                    .as_deref()
                    .map(|bytes| crate::storage::decode(bytes, file.version(), migrate))
                    .transpose()?;
                (value, Stamp::Json(bytes.map(Arc::new)))
            }
            #[cfg(feature = "sqlite")]
            Target::Sqlite {
                path,
                namespace,
                key,
                version,
            } => {
                let db = if self.read_only {
                    crate::SqliteStore::open_read_only(path)?
                } else {
                    crate::SqliteStore::open(path)?
                };
                match db.get_with(namespace, key, *version, migrate)? {
                    Some(record) => (Some(record.value), Stamp::Sqlite(Some(record.revision))),
                    None => (None, Stamp::Sqlite(None)),
                }
            }
        };
        Ok((
            value,
            DocumentRevision {
                document: self.clone(),
                stamp,
            },
        ))
    }
}

#[derive(Clone)]
enum Stamp {
    Json(Option<Arc<Vec<u8>>>),
    #[cfg(feature = "sqlite")]
    Sqlite(Option<i64>),
}

/// A revision tied to its original document. JSON retains one shared copy
/// of the bounded, encoded file to detect outside edits and corruption.
#[derive(Clone)]
pub struct DocumentRevision {
    document: Document,
    stamp: Stamp,
}

impl fmt::Debug for DocumentRevision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocumentRevision").finish_non_exhaustive()
    }
}

impl DocumentRevision {
    /// Apply a JSON Patch to the matching in-memory document and conditionally
    /// save the result once. Call on a worker. On any error the in-memory
    /// value is restored. Reload on a conflict or [`DataError::DirectorySync`],
    /// which can occur after a file replacement became visible.
    pub fn save_patch(
        &self,
        document: &mut serde_json::Value,
        operations: &[serde_json::Value],
    ) -> Result<Self, crate::delta::TransactionError<DataError>> {
        crate::delta::transaction(document, operations, |next| self.save(next))
    }

    /// Conditionally save one encoded JSON value without constructing a
    /// second object tree. This method checks the entire input before
    /// replacing the document. The usual schema version and conflict checks
    /// still apply. Send the byte buffer back from a worker to reuse it.
    pub fn save_json(&self, encoded: &[u8]) -> Result<Self, DataError> {
        let value: &serde_json::value::RawValue = serde_json::from_slice(encoded)?;
        self.save(value)
    }

    /// Write only if the stored state still matches this observation.
    /// Keep the returned token on success. On [`DataError::Conflict`],
    /// load again and let the app resolve the conflicting edits.
    pub fn save<T: Serialize + ?Sized>(&self, value: &T) -> Result<Self, DataError> {
        if self.document.read_only {
            return Err(
                io::Error::new(io::ErrorKind::PermissionDenied, "document is read-only").into(),
            );
        }
        let stamp = match (self.document.target.as_ref(), &self.stamp) {
            (Target::Json(file), Stamp::Json(bytes)) => Stamp::Json(Some(Arc::new(file.commit(
                value,
                FileCondition::Unchanged(bytes.as_ref().map(|v| v.as_slice())),
            )?))),
            #[cfg(feature = "sqlite")]
            (
                Target::Sqlite {
                    path,
                    namespace,
                    key,
                    version,
                },
                Stamp::Sqlite(revision),
            ) => {
                use crate::sqlite::Condition;
                let condition = revision.map_or(Condition::Absent, Condition::Revision);
                let mut db = crate::SqliteStore::open(path)?;
                Stamp::Sqlite(Some(db.put(namespace, key, *version, value, condition)?))
            }
            #[cfg(feature = "sqlite")]
            _ => unreachable!("a token is bound to a single backend"),
        };
        Ok(Self {
            document: self.document.clone(),
            stamp,
        })
    }
}
