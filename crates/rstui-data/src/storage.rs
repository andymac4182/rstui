//! Typed JSON documents with explicit versions and atomic replacement.
//!
//! ```
//! use rstui_data::JsonFile;
//! # let temp = tempfile::tempdir()?;
//! let state = JsonFile::new(temp.path().join("settings.json"), 1);
//! assert_eq!(state.load::<Vec<String>>()?, None);
//! state.save(&["work", "home"])?;
//! assert_eq!(state.load::<Vec<String>>()?.unwrap(), ["work", "home"]);
//! # Ok::<(), rstui_data::DataError>(())
//! ```

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Distinguishes missing documents (returned as `Ok(None)`) from data loss,
/// incompatible schema, contention and transport errors.
#[derive(Debug)]
#[non_exhaustive]
pub enum DataError {
    /// The document could not be read, written or committed.
    Io(io::Error),
    /// A value failed to encode or decode.
    Json(serde_json::Error),
    /// The on-disk schema needs an explicit upgrade.
    Version {
        /// Application's schema.
        expected: u32,
        /// Stored schema.
        found: u32,
    },
    /// Input or output exceeded its configured limit.
    TooLarge {
        /// Maximum encoded size, in bytes.
        limit: usize,
    },
    /// A revision condition was no longer true. Reload before retrying.
    Conflict,
    /// The replacement has been installed but syncing its directory failed.
    /// Re-read before retrying. Crash durability is uncertain.
    DirectorySync(io::Error),
    /// SQLite operation failed.
    #[cfg(feature = "sqlite")]
    Sqlite(rusqlite::Error),
    /// HTTP operation failed. The request URL is omitted.
    #[cfg(feature = "http")]
    Http(reqwest::Error),
    /// HTTP returned an unexpected status.
    #[cfg(feature = "http")]
    Status(u16),
    /// The provided conditional request header is invalid.
    #[cfg(feature = "http")]
    InvalidTag,
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "storage I/O failed ({e})"),
            Self::Json(e) => write!(f, "invalid JSON document ({e})"),
            Self::Version { expected, found } => {
                write!(f, "document schema {found}, expected {expected}")
            }
            Self::TooLarge { limit } => write!(f, "document exceeds {limit} bytes"),
            Self::Conflict => f.write_str("document changed since it was read"),
            Self::DirectorySync(e) => {
                write!(f, "document replaced but directory sync failed ({e})")
            }
            #[cfg(feature = "sqlite")]
            Self::Sqlite(e) => write!(f, "SQLite failed ({e})"),
            #[cfg(feature = "http")]
            Self::Http(e) => write!(f, "HTTP request failed ({e})"),
            #[cfg(feature = "http")]
            Self::Status(code) => write!(f, "HTTP status {code}"),
            #[cfg(feature = "http")]
            Self::InvalidTag => f.write_str("invalid HTTP entity tag"),
        }
    }
}

impl std::error::Error for DataError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) | Self::DirectorySync(e) => Some(e),
            Self::Json(e) => Some(e),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(e) => Some(e),
            #[cfg(feature = "http")]
            Self::Http(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for DataError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<serde_json::Error> for DataError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

/// Default input and output bound per document or response (8 MiB).
pub const DEFAULT_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) fn bounded_read(input: impl Read, limit: usize) -> Result<Vec<u8>, DataError> {
    let mut bytes = Vec::new();
    input
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(DataError::TooLarge { limit });
    }
    Ok(bytes)
}

/// Load ordinary unversioned JSON from a bounded reader, such as a file or pipe.
/// For state written by this library use [`JsonFile::load`].
pub fn read_json<T: DeserializeOwned>(reader: impl Read, limit: usize) -> Result<T, DataError> {
    Ok(serde_json::from_slice(&bounded_read(reader, limit)?)?)
}

#[derive(Serialize)]
struct Document<'a, T: ?Sized> {
    version: u32,
    value: &'a T,
}
#[derive(Deserialize)]
struct RawDocument<'a> {
    version: u32,
    #[serde(borrow)]
    value: &'a RawValue,
}

struct Limited<'a> {
    bytes: &'a mut Vec<u8>,
    limit: usize,
    full: bool,
}
impl Write for Limited<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            self.full = true;
            return Err(io::Error::other("maximum document size exceeded"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn encode<T: Serialize + ?Sized>(
    value: &T,
    version: u32,
    limit: usize,
) -> Result<Vec<u8>, DataError> {
    encode_json(&Document { version, value }, limit)
}

pub(crate) fn encode_json<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<Vec<u8>, DataError> {
    let mut bytes = Vec::new();
    write_json(&mut bytes, value, limit)?;
    Ok(bytes)
}

#[cfg(feature = "sqlite")]
pub(crate) fn encode_into<T: Serialize + ?Sized>(
    bytes: &mut Vec<u8>,
    value: &T,
    version: u32,
    limit: usize,
) -> Result<(), DataError> {
    write_json(bytes, &Document { version, value }, limit)
}

fn write_json<T: Serialize + ?Sized>(
    bytes: &mut Vec<u8>,
    value: &T,
    limit: usize,
) -> Result<(), DataError> {
    bytes.clear();
    let mut out = Limited {
        bytes,
        limit,
        full: false,
    };
    let result = serde_json::to_writer(&mut out, value);
    if out.full {
        return Err(DataError::TooLarge { limit });
    }
    result?;
    Ok(())
}

pub(crate) fn decode<T: DeserializeOwned>(
    bytes: &[u8],
    expected: u32,
    migrate: impl FnOnce(u32, &RawValue) -> Result<T, DataError>,
) -> Result<T, DataError> {
    let raw: RawDocument<'_> = serde_json::from_slice(bytes)?;
    if raw.version != expected {
        return migrate(raw.version, raw.value);
    }
    Ok(serde_json::from_str(raw.value.get())?)
}

#[cfg(feature = "sqlite")]
pub(crate) fn event_value(bytes: &[u8], expected: u32) -> Result<&RawValue, DataError> {
    let raw: RawDocument<'_> = serde_json::from_slice(bytes)?;
    if raw.version != expected {
        return Err(DataError::Version {
            expected,
            found: raw.version,
        });
    }
    Ok(raw.value)
}

/// Single-writer JSON state with an explicit schema and a size limit.
/// Clone the path into a worker. Serialize writes to each path in the app.
/// For conditional updates across writers, use the SQLite feature.
#[derive(Debug, Clone)]
pub struct JsonFile {
    path: PathBuf,
    version: u32,
    limit: usize,
}

pub(crate) enum FileCondition<'a> {
    Any,
    Unchanged(Option<&'a [u8]>),
}

impl JsonFile {
    /// Open lazily. No filesystem work is done here.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, version: u32) -> Self {
        Self {
            path: path.into(),
            version,
            limit: DEFAULT_LIMIT,
        }
    }
    /// Set the cap on the entire encoded document, including its envelope.
    #[must_use]
    pub fn with_limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }
    /// Expected schema version for reads and writes.
    #[must_use]
    pub fn version(&self) -> u32 {
        self.version
    }
    /// Backing path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Return `None` only for a missing file.
    pub fn load<T: DeserializeOwned>(&self) -> Result<Option<T>, DataError> {
        self.load_with(|found, _| {
            Err(DataError::Version {
                expected: self.version,
                found,
            })
        })
    }

    /// Decode the current format directly or migrate a different version
    /// in memory. The caller chooses if and when to save the new format.
    pub fn load_with<T: DeserializeOwned>(
        &self,
        migrate: impl FnOnce(u32, &RawValue) -> Result<T, DataError>,
    ) -> Result<Option<T>, DataError> {
        let Some(bytes) = self.read_bytes()? else {
            return Ok(None);
        };
        decode(&bytes, self.version, migrate).map(Some)
    }

    pub(crate) fn read_bytes(&self) -> Result<Option<Vec<u8>>, DataError> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        bounded_read(file, self.limit).map(Some)
    }

    /// Encode first, write and sync a sibling temporary file, then atomically
    /// replace the destination. On Unix, also sync the containing directory.
    /// Errors prior to replacement leave the last committed file intact.
    pub fn save<T: Serialize + ?Sized>(&self, value: &T) -> Result<(), DataError> {
        self.commit(value, FileCondition::Any).map(drop)
    }

    pub(crate) fn commit<T: Serialize + ?Sized>(
        &self,
        value: &T,
        check: FileCondition<'_>,
    ) -> Result<Vec<u8>, DataError> {
        let bytes = encode(value, self.version, self.limit)?;
        let dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        // Serialize this process's check/rename pairs. Do the encoding,
        // user-defined serialization, temporary write and sync outside it.
        // The conditional create also protects against another process
        // creating the destination. Use SQLite for cross-process updates.
        static COMMIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let guard = COMMIT.lock().unwrap_or_else(|e| e.into_inner());
        match check {
            FileCondition::Unchanged(None) => {
                temp.persist_noclobber(&self.path).map_err(|e| {
                    if e.error.kind() == io::ErrorKind::AlreadyExists {
                        DataError::Conflict
                    } else {
                        DataError::Io(e.error)
                    }
                })?;
            }
            expected => {
                if let FileCondition::Unchanged(Some(old)) = expected {
                    if self.read_bytes()?.as_deref() != Some(old) {
                        return Err(DataError::Conflict);
                    }
                }
                temp.persist(&self.path).map_err(|e| e.error)?;
            }
        }
        drop(guard);
        #[cfg(unix)]
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(DataError::DirectorySync)?;
        Ok(bytes)
    }
}
