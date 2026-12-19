//! A terminal adapter for [Standard UI](https://standard-ui.dev/spec/0.1/schema.json)
//! documents and [TanStack's protocol adapters](https://tanstack.com/ai/latest/docs/generative-ui/protocol-adapters).
//!
//! Use one [SurfaceSet] per thread. Apply a standalone message, an
//! activity snapshot or its ordered patch on the update path. [Projection]
//! owns the resolved [UiNode](crate::tree::UiNode) and the hit targets for
//! that revision. Prepare a [HitMap](crate::tree::HitMap) after projecting
//! changes and reuse both across draws.
//!
//! The adapter never fetches a catalog, runs custom code, contacts a
//! provider or opens a URL. [ActionPlan] exposes host effects for review.
//! The built-in vocabulary is documented in `docs/agent-ui.md`.

use crate::delta::{self, PatchError, TransactionError};
use rstui_core::RequestId;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

mod actions;
mod expression;
mod present;
pub use actions::{ActionPlan, Effect};
pub use present::{Control, Projection};

/// The protocol version, separate from the adapter library's major version.
pub const VERSION: &str = "0.1";
/// Activity content to route to this adapter.
pub const ACTIVITY_TYPE: &str = "standard-ui";

/// Current presentation phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Adapt progressively arriving fragments.
    Streaming,
    /// Surface is ready for interaction.
    Ready,
    /// The latest run reported a failure.
    Error,
    /// The latest run was cancelled.
    Cancelled,
}
impl Status {
    fn parse(value: &Value) -> Result<Self, Error> {
        match value.as_str() {
            Some("streaming") => Ok(Self::Streaming),
            Some("ready") => Ok(Self::Ready),
            Some("error") => Ok(Self::Error),
            Some("cancelled") => Ok(Self::Cancelled),
            _ => Err(Error::Malformed),
        }
    }
    /// Whether further edits are disallowed.
    #[must_use]
    pub fn ended(self) -> bool {
        matches!(self, Self::Error | Self::Cancelled)
    }

    /// Spelling carried on the wire.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::Ready => "ready",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Result for an accepted message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// A new projection is needed.
    Changed,
    /// Duplicate or old revision. Keep the existing projection.
    Unchanged,
    /// This id no longer has content.
    Removed,
    /// A failed stream restored the previous ready document.
    Reverted,
}

/// Protocol or interaction error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Message is missing its version or uses another version.
    Version,
    /// Incorrect shape or ambiguous operation.
    Malformed,
    /// Unknown operation or unsupported handler. Display a text fallback.
    Unsupported,
    /// A surface with that id already exists.
    Duplicate,
    /// No such surface.
    Missing,
    /// Failed or cancelled surfaces no longer accept edits.
    Ended,
    /// Invalid update pointer, document or growth limit.
    Data(delta::Problem),
    /// The patch was rolled back.
    Patch(PatchError),
    /// A projection or action belongs to another revision.
    Stale,
    /// Inactive, hidden or unbound target.
    Inactive,
    /// An action needs explicit user confirmation.
    Confirmation,
    /// A validation check failed.
    Validation,
    /// Recursive template, expression or action limit reached.
    Limit,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Standard UI rejected the request ({self:?})")
    }
}
impl std::error::Error for Error {}
impl From<delta::Problem> for Error {
    fn from(value: delta::Problem) -> Self {
        Self::Data(value)
    }
}

fn required<'a>(value: &'a Value, key: &str) -> Result<&'a str, Error> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(Error::Malformed)
}
fn empty() -> Value {
    Value::Object(Map::new())
}
fn object(value: &Value) -> Result<(), Error> {
    if value.is_object() {
        Ok(())
    } else {
        Err(Error::Malformed)
    }
}
fn field_or_empty(source: &Value, name: &str) -> Result<Value, Error> {
    if let Some(value) = source.get(name) {
        object(value)?;
        Ok(value.clone())
    } else {
        Ok(empty())
    }
}
fn one<'a>(message: &Value, keys: &[&'a str]) -> Result<&'a str, Error> {
    let mut names = keys.iter().filter(|name| message.get(**name).is_some());
    let field = *names.next().ok_or(Error::Malformed)?;
    if names.next().is_some() {
        return Err(Error::Malformed);
    }
    Ok(field)
}

fn patch_object(value: &mut Value, patch: &Value) -> Result<(), Error> {
    delta::transaction(value, patch.as_array().ok_or(Error::Malformed)?, object).map_err(|err| {
        match err {
            TransactionError::Patch(p) => Error::Patch(p),
            TransactionError::Commit(problem) => problem,
        }
    })
}

fn set_data(data: &mut Value, path: &str, value: Value) -> Result<(), Error> {
    if path.is_empty() {
        object(&value)?;
    }
    delta::set(data, path, value)?;
    Ok(())
}

fn rev(message: &Value) -> Result<Option<u64>, Error> {
    message
        .get("rev")
        .map(|value| value.as_u64().ok_or(Error::Malformed))
        .transpose()
}

#[derive(Clone, Debug)]
struct Content {
    document: Value,
    data: Value,
}

/// A surface is a document plus the caller's current data. Its revision
/// number tracks document updates. The process-local generation also
/// changes on edits, status changes and surface replacement.
#[derive(Clone, Debug)]
pub struct Surface {
    id: String,
    version: RequestId,
    current: Content,
    checkpoint: Option<Content>,
    selections: BTreeMap<String, usize>,
    options: Value,
    status: Status,
    revision: u64,
    needs_snapshot: bool,
    progress: Option<Value>,
}

impl Surface {
    fn new(id: &str, source: &Value) -> Result<Self, Error> {
        let document = field_or_empty(source, "document")?;
        let mut data = field_or_empty(source, "data")?;
        defaults(&document, &mut data);
        Ok(Self {
            id: id.to_owned(),
            version: RequestId::next(),
            status: Status::Streaming,
            revision: 0,
            needs_snapshot: false,
            progress: None,
            options: field_or_empty(source, "options")?,
            current: Content { document, data },
            checkpoint: None,
            selections: BTreeMap::new(),
        })
    }

    /// Wire identifier.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
    /// Last applied document revision.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// A revision was missed. A full document repairs this gap.
    #[must_use]
    pub fn needs_snapshot(&self) -> bool {
        self.needs_snapshot
    }
    /// Current lifecycle phase.
    #[must_use]
    pub fn status(&self) -> Status {
        self.status
    }
    /// Optional producer progress including a total, value and label.
    #[must_use]
    pub fn progress(&self) -> Option<&Value> {
        self.progress.as_ref()
    }
    /// Current core document. It may be incomplete while streaming.
    #[must_use]
    pub fn document(&self) -> &Value {
        &self.current.document
    }
    /// Current data model.
    #[must_use]
    pub fn data(&self) -> &Value {
        &self.current.data
    }

    /// A local write. Mirror user edits into the last ready checkpoint
    /// where possible so reverting an interrupted run preserves them.
    pub fn write(&mut self, path: &str, value: Value) -> Result<(), Error> {
        if self.status.ended() {
            return Err(Error::Ended);
        }
        let kept = self.checkpoint.as_ref().map(|_| value.clone());
        set_data(&mut self.current.data, path, value)?;
        if let (Some(old), Some(kept)) = (&mut self.checkpoint, kept) {
            let _ = set_data(&mut old.data, path, kept);
        }
        self.version = RequestId::next();
        Ok(())
    }

    fn update_document(&mut self, message: &Value) -> Result<Change, Error> {
        let field = one(message, &["document", "patch", "merge"])?;
        let incoming = rev(message)?;
        if incoming.is_some_and(|r| r <= self.revision) {
            return Ok(Change::Unchanged);
        }
        let source = &message[field];
        let doc = &mut self.current.document;
        match field {
            "document" => {
                object(source)?;
                doc.clone_from(source);
            }
            "merge" => {
                object(source)?;
                delta::merge(doc, source)?;
            }
            _ => patch_object(doc, source)?,
        }
        self.advance(incoming, field == "document");
        Ok(Change::Changed)
    }
    fn advance(&mut self, incoming: Option<u64>, full: bool) {
        defaults(&self.current.document, &mut self.current.data);
        if full {
            self.selections.clear();
            self.needs_snapshot = false;
        } else if incoming.is_some_and(|r| r > self.revision.saturating_add(1)) {
            self.needs_snapshot = true;
        }
        if let Some(r) = incoming {
            self.revision = r;
        }
    }
    fn update_data(&mut self, message: &Value) -> Result<Change, Error> {
        let data = &mut self.current.data;
        if one(message, &["set", "patch"])? == "set" {
            let set = &message["set"];
            let path = set
                .get("path")
                .and_then(Value::as_str)
                .ok_or(Error::Malformed)?;
            set_data(
                data,
                path,
                set.get("value").ok_or(Error::Malformed)?.clone(),
            )?;
        } else {
            patch_object(data, &message["patch"])?;
        }
        Ok(Change::Changed)
    }

    fn set_status(&mut self, message: &Value) -> Result<Change, Error> {
        let status = Status::parse(&message["status"])?;
        let revert = match message.get("revert") {
            None => false,
            Some(Value::Bool(value)) => *value,
            _ => return Err(Error::Malformed),
        };
        let progress = message.get("progress");
        if let Some(p) = progress {
            if p.get("value").and_then(Value::as_f64).is_none() {
                return Err(Error::Malformed);
            }
        }
        // Take one checkpoint per new stream. The normal ready state
        // incurs no document copy on edits.
        if status == Status::Streaming && self.status == Status::Ready {
            self.checkpoint = Some(self.current.clone());
        }
        let previous = self.status;
        self.status = status;
        self.progress = progress.cloned();
        if status == Status::Ready {
            self.checkpoint = None;
        }
        if status.ended() {
            let checkpoint = self.checkpoint.take();
            if revert {
                if let Some(old) = checkpoint {
                    self.current = old;
                } else if previous != Status::Ready {
                    return Ok(Change::Removed);
                }
                return Ok(Change::Reverted);
            }
        }
        Ok(Change::Changed)
    }

    fn receive(&mut self, kind: &str, message: &Value) -> Result<Change, Error> {
        if self.status.ended() {
            return Err(Error::Ended);
        }
        let change = match kind {
            "surface.update" => self.update_document(message)?,
            "surface.data" => self.update_data(message)?,
            "surface.status" => self.set_status(message)?,
            _ => return Err(Error::Unsupported),
        };
        if change != Change::Unchanged {
            self.version = RequestId::next();
        }
        Ok(change)
    }
}

fn defaults(document: &Value, data: &mut Value) {
    if let (Some(values), Some(fields)) = (
        document.get("data").and_then(Value::as_object),
        data.as_object_mut(),
    ) {
        for (key, value) in values {
            if !fields.contains_key(key) {
                fields.insert(key.clone(), value.clone());
            }
        }
    }
}

/// A thread's surfaces in stable id order.
#[derive(Debug, Default, Clone)]
pub struct SurfaceSet {
    surfaces: BTreeMap<String, Surface>,
}

impl SurfaceSet {
    /// Empty store for a new thread.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Get an active surface by wire id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Surface> {
        self.surfaces.get(id)
    }

    /// Edit a local field or commit a checked action plan.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Surface> {
        self.surfaces.get_mut(id)
    }

    /// All surfaces including incomplete and reverted documents.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Surface> {
        self.surfaces.values()
    }

    /// Apply a standalone protocol message carrying its own version.
    pub fn apply(&mut self, message: &Value) -> Result<Change, Error> {
        if message.get("standardUI").and_then(Value::as_str) != Some(VERSION) {
            return Err(Error::Version);
        }
        let id = required(message, "surfaceId")?;
        let kind = required(message, "type")?;
        if kind == "surface.create" {
            if self.surfaces.contains_key(id) {
                return Err(Error::Duplicate);
            }
            self.surfaces
                .insert(id.to_owned(), Surface::new(id, message)?);
            return Ok(Change::Changed);
        }
        self.receive(id, kind, message)
    }

    fn receive(&mut self, id: &str, kind: &str, message: &Value) -> Result<Change, Error> {
        let surface = self.surfaces.get_mut(id).ok_or(Error::Missing)?;
        let change = if kind == "surface.delete" {
            Change::Removed
        } else {
            surface.receive(kind, message)?
        };
        if change == Change::Removed {
            self.surfaces.remove(id);
        }
        Ok(change)
    }

    /// Load `ACTIVITY_SNAPSHOT` content. Honor the event's `replace` flag
    /// (default true). A closed or withdrawn activity removes its surface.
    pub fn snapshot(
        &mut self,
        activity_type: &str,
        content: &Value,
        replace: bool,
    ) -> Result<Change, Error> {
        if activity_type != ACTIVITY_TYPE {
            return Err(Error::Unsupported);
        }
        if content.get("standardUI").and_then(Value::as_str) != Some(VERSION) {
            return Err(Error::Version);
        }
        let id = required(content, "surfaceId")?;
        if !replace && self.surfaces.contains_key(id) {
            return Ok(Change::Unchanged);
        }
        if content.get("status").and_then(Value::as_str) == Some("closed") {
            self.surfaces.remove(id);
            return Ok(Change::Removed);
        }
        let mut surface = Surface::new(id, content)?;
        surface.revision = rev(content)?.unwrap_or_default();
        if let Some(status) = content.get("status") {
            let parsed = Status::parse(status)?;
            if parsed.ended()
                && content.get("revert") == Some(&Value::Bool(true))
                && content.get("document").is_none()
            {
                self.surfaces.remove(id);
                return Ok(Change::Removed);
            }
            surface.status = parsed;
        }
        surface.progress = content.get("progress").cloned();
        self.surfaces.insert(id.to_owned(), surface);
        Ok(Change::Changed)
    }

    /// Apply the operations from one `ACTIVITY_DELTA`. The caller keeps
    /// the mapping from AG-UI message id to surface id. Route only
    /// `standard-ui` events here. Cross-document moves are rejected.
    pub fn activity_delta(&mut self, id: &str, ops: &[Value]) -> Result<Change, Error> {
        let mut message = Map::new();
        let mut data = 0;
        let mut document = 0;
        let mut incoming = None;
        let mut whole = false;
        for op in ops {
            let path = required(op, "path")?;
            let verb = required(op, "op")?;
            if under(path, "/data") {
                data += 1;
            } else if under(path, "/document") {
                document += 1;
                whole = path == "/document" && matches!(verb, "add" | "replace");
            } else if path == "/rev" && matches!(verb, "replace" | "add") {
                incoming = Some(op["value"].as_u64().ok_or(Error::Malformed)?);
            } else if matches!(path, "/status" | "/progress" | "/revert") {
                let name = &path[1..];
                if verb == "remove" && matches!(name, "progress" | "revert") {
                    message.remove(name);
                } else if matches!(verb, "add" | "replace") {
                    message.insert(
                        name.to_owned(),
                        op.get("value").ok_or(Error::Malformed)?.clone(),
                    );
                } else {
                    return Err(Error::Unsupported);
                }
            } else if path != "/meta" && !under(path, "/issues") && !under(path, "/results") {
                return Err(Error::Unsupported);
            }
        }
        if let Some(status) = message.get("status") {
            let kind = if status.as_str() == Some("closed") {
                "surface.delete"
            } else {
                // Document and data replacements accompanying a revert
                // describe the remote transcript. Preserve local edits.
                if data + document > 0
                    && !(message.get("revert") == Some(&Value::Bool(true))
                        && Status::parse(status)?.ended())
                {
                    return Err(Error::Malformed);
                }
                "surface.status"
            };
            return self.receive(id, kind, &Value::Object(message));
        }
        if data > 0 && (document > 0 || incoming.is_some()) {
            return Err(Error::Malformed);
        }
        if data + document == 0 && incoming.is_none() {
            return Ok(Change::Unchanged);
        }
        let surface = self.surfaces.get_mut(id).ok_or(Error::Missing)?;
        if surface.status.ended() {
            return Err(Error::Ended);
        }
        if incoming.is_some_and(|rev| rev <= surface.revision) {
            return Ok(Change::Unchanged);
        }
        let (target, prefix) = if data > 0 {
            (&mut surface.current.data, "/data")
        } else {
            (&mut surface.current.document, "/document")
        };
        let edits = ops
            .iter()
            .filter(|op| op["path"].as_str().is_some_and(|path| under(path, prefix)));
        delta::transaction_under(target, prefix, edits, object).map_err(|e| match e {
            TransactionError::Patch(p) => Error::Patch(p),
            TransactionError::Commit(e) => e,
        })?;
        if data == 0 {
            surface.advance(incoming, whole && document == 1);
        }
        surface.version = RequestId::next();
        Ok(Change::Changed)
    }
}

fn under(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|s| s.is_empty() || s.starts_with('/'))
}
