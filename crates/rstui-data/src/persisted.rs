//! Coalesced saves for a reducer-owned document.
//!
//! Open once at startup or in a worker. After edits call [`Persisted::save`].
//! On a successful reply, call it again if [`SaveStatus::Dirty`]. Extra
//! edits coalesce while one snapshot is being written. Keep the document
//! alive through its last reply before quitting.
//!
//! ```
//! use rstui_data::{JsonFile, Persisted, SaveStatus};
//! # let dir = tempfile::tempdir()?;
//! let file = JsonFile::new(dir.path().join("count.json"), 1);
//! let mut count = Persisted::json(file.clone(), || 0_u64)?;
//! count.update(|v| *v += 1);
//! let work = count.prepare().unwrap();
//! count.update(|v| *v += 2);
//! assert!(count.prepare().is_none());
//! assert_eq!(count.apply(work.write())?, SaveStatus::Dirty);
//! let latest = count.prepare().unwrap();
//! assert_eq!(count.apply(latest.write())?, SaveStatus::Clean);
//! assert_eq!(file.load::<u64>()?, Some(3));
//! # Ok::<(), rstui_data::DataError>(())
//! ```

use crate::{DataError, Document, DocumentRevision, JsonFile, Store, store::Revision};
use rstui_runtime::Cmd;
use serde::{Serialize, de::DeserializeOwned};
use std::sync::Arc;

/// A document with at most one writer and one editable value. The worker
/// borrows a snapshot via `Arc`. Only concurrent edits need to clone the data.
#[derive(Debug)]
pub struct Persisted<T> {
    current: Store<Arc<T>>,
    committed: Option<Revision>,
    writing: Option<Revision>,
    disk_revision: DocumentRevision,
}

/// Immutable work for an application-managed executor. Use
/// [`Persisted::save`] instead for the built-in command runtime.
#[derive(Debug)]
#[must_use = "write the snapshot and return its reply to the owning document"]
pub struct SaveRequest<T> {
    data: Arc<T>,
    revision: Revision,
    disk_revision: DocumentRevision,
}

/// Result of writing a snapshot. Feed it to [`Persisted::apply`].
#[derive(Debug)]
#[must_use = "apply the reply to the owning document"]
pub struct SaveReply {
    revision: Revision,
    result: Result<DocumentRevision, DataError>,
}

/// State after acknowledging a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveStatus {
    /// The latest version has been written.
    Clean,
    /// Edits arrived during a write. Schedule the latest snapshot.
    Dirty,
    /// The reply belongs to an old or different document.
    Obsolete,
}

impl<T: DeserializeOwned> Persisted<T> {
    /// Load a single-writer JSON document. Missing data uses `initial`
    /// without writing until the first edit. Invalid data returns an error.
    pub fn json(file: JsonFile, initial: impl FnOnce() -> T) -> Result<Self, DataError> {
        Self::load(&Document::json(file), initial)
    }

    /// Load a versioned SQLite document. Its next write checks the observed
    /// revision, including the absence of a key. On conflict the caller can
    /// present a comparison and reopen or merge deliberately. Use a file
    /// path since each worker opens its own connection.
    #[cfg(feature = "sqlite")]
    pub fn sqlite(
        path: impl Into<std::path::PathBuf>,
        namespace: impl Into<String>,
        key: impl Into<String>,
        version: u32,
        initial: impl FnOnce() -> T,
    ) -> Result<Self, DataError> {
        Self::load(&Document::sqlite(path, namespace, key, version)?, initial)
    }

    /// Load any supported document with conflict detection.
    pub fn load(document: &Document, initial: impl FnOnce() -> T) -> Result<Self, DataError> {
        Self::load_with(document, initial, |found, _| {
            Err(DataError::Version {
                expected: document.version(),
                found,
            })
        })
    }

    /// Open an existing document with an explicit schema migration. A
    /// converted value starts dirty. Call [`Self::save`] or [`Self::prepare`]
    /// to write it back conditionally. Missing documents and values already
    /// at the requested version start clean.
    ///
    /// ```
    /// use rstui_data::{DataError, Document, JsonFile, Persisted, json};
    /// # let dir = tempfile::tempdir()?;
    /// let path = dir.path().join("layout.json");
    /// JsonFile::new(&path, 1).save(&42)?;
    /// let doc = Document::json(JsonFile::new(&path, 2));
    /// let mut tabs = Persisted::load_with(&doc, Vec::<u64>::new, |found, raw| {
    ///     match found {
    ///         1 => Ok(vec![json::from_str(raw.get())?]),
    ///         _ => Err(DataError::Version { expected: 2, found }),
    ///     }
    /// })?;
    /// assert_eq!(tabs.get(), &[42]);
    /// let change = tabs.prepare().unwrap();
    /// tabs.apply(change.write())?;
    /// assert!(!tabs.dirty());
    /// # Ok::<(), DataError>(())
    /// ```
    pub fn load_with(
        document: &Document,
        initial: impl FnOnce() -> T,
        migrate: impl FnOnce(u32, &serde_json::value::RawValue) -> Result<T, DataError>,
    ) -> Result<Self, DataError> {
        let mut migrated = false;
        let (value, disk_revision) = document.load_with(|found, raw| {
            migrated = true;
            migrate(found, raw)
        })?;
        let current = Store::new(Arc::new(value.unwrap_or_else(initial)));
        Ok(Self {
            committed: (!migrated).then(|| current.revision()),
            current,
            writing: None,
            disk_revision,
        })
    }
}

impl<T> Persisted<T> {
    /// Borrow the latest draft for rendering.
    #[must_use]
    pub fn get(&self) -> &T {
        self.current.get()
    }

    /// Mutate the draft, marking it dirty even if the closure does nothing.
    pub fn update<R>(&mut self, edit: impl FnOnce(&mut T) -> R) -> R
    where
        T: Clone,
    {
        self.current.update(|v| edit(Arc::make_mut(v)))
    }
    /// Replace changed data without copying the old value.
    pub fn set(&mut self, value: T) -> bool
    where
        T: PartialEq,
    {
        if self.get() == &value {
            return false;
        }
        self.current.update(|v| *v = Arc::new(value));
        true
    }
    /// The current value has not been confirmed durable.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.committed
            .as_ref()
            .is_none_or(|saved| !self.current.is_current(saved))
    }
    /// True while awaiting the write result.
    #[must_use]
    pub fn saving(&self) -> bool {
        self.writing.is_some()
    }

    /// Start a snapshot if dirty and idle. Later edits stay in the draft.
    pub fn prepare(&mut self) -> Option<SaveRequest<T>> {
        if self.saving() || !self.dirty() {
            return None;
        }
        let revision = self.current.revision();
        self.writing = Some(revision.clone());
        Some(SaveRequest {
            data: self.current.get().clone(),
            revision,
            disk_revision: self.disk_revision.clone(),
        })
    }

    /// Start one background write or return an empty command. Call again
    /// after a [`SaveStatus::Dirty`] reply to flush any coalesced edits.
    pub fn save<M: 'static>(
        &mut self,
        message: impl FnOnce(SaveReply) -> M + Send + 'static,
    ) -> Cmd<M>
    where
        T: Serialize + Send + Sync + 'static,
    {
        match self.prepare() {
            Some(request) => Cmd::perform(move || message(request.write())),
            None => Cmd::none(),
        }
    }

    /// Acknowledge only the current operation. Failure leaves the draft
    /// dirty and retryable. Resolve revision conflicts before retrying.
    pub fn apply(&mut self, reply: SaveReply) -> Result<SaveStatus, DataError> {
        if self.writing.as_ref() != Some(&reply.revision) {
            return Ok(SaveStatus::Obsolete);
        }
        self.writing = None;
        self.disk_revision = reply.result?;
        self.committed = Some(reply.revision);
        Ok(if self.dirty() {
            SaveStatus::Dirty
        } else {
            SaveStatus::Clean
        })
    }
}

impl<T: Serialize> SaveRequest<T> {
    /// Perform blocking I/O on the calling thread.
    pub fn write(self) -> SaveReply {
        let result = self.disk_revision.save(self.data.as_ref());
        SaveReply {
            revision: self.revision,
            result,
        }
    }
}
