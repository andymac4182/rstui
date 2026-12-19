//! Atomic state changes for [JSON Patch](https://www.rfc-editor.org/rfc/rfc6902).
//!
//! Use this for synchronized state and persisted documents. Only
//! `""` addresses the root, `"/"` addresses its empty key, array indices
//! are canonical, and a failed operation undoes the whole batch.
//!
//! Keep an inverse for the touched fields instead of copying the document.
//! Eight edits fit inline. Existing scalar fields can be tested and
//! replaced without allocating. Inserted values are owned by the document.
//! A batch may introduce up to 262,144 values and 16 MiB of string content
//! (including copies). Paths and inserted subtrees are limited to depth 128.
//! Removing the entire document leaves JSON null in the caller's slot.

use serde_json::{Number, Value};

/// Decode a single JSON Pointer token for use inside the callback.
/// Unknown escapes remain literal in this low-level helper. The patch and
/// pointer readers reject them before decoding.
// Keep the common, unescaped token borrowed. Decode an escaped field on
// the stack unless it actually needs more than 128 bytes. Consume each
// escape exactly once, so "~01" decodes to "~1", never "/".
#[inline]
pub fn with_token<R>(token: &str, use_key: impl FnOnce(&str) -> R) -> R {
    if !token.as_bytes().contains(&b'~') {
        return use_key(token);
    }
    use std::fmt::Write;
    let mut text = rstui_core::format_inline!("");
    let mut chars = token.chars().peekable();
    while let Some(c) = chars.next() {
        let c = if c == '~' {
            match chars.peek() {
                Some('0') => {
                    chars.next();
                    '~'
                }
                Some('1') => {
                    chars.next();
                    '/'
                }
                _ => '~',
            }
        } else {
            c
        };
        text.write_char(c).expect("formatting a field name");
    }
    use_key(text.as_str())
}

/// Why an atomic update failed.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Missing field, invalid operation or wrong type.
    Operation,
    /// Invalid JSON Pointer, escape or array index.
    Pointer,
    /// Missing target, parent or source.
    Missing,
    /// Moving an object or array inside itself.
    Descendant,
    /// A test did not match the current document.
    Test,
    /// This update would exceed the input or growth limit.
    Limit,
}

/// The first rejected operation. No changes in the batch took effect.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct PatchError {
    /// Zero-based offset in the operations array.
    pub index: usize,
    /// Reason for rejection.
    pub problem: Problem,
}

impl std::fmt::Display for PatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "JSON Patch failed at operation {} ({:?})",
            self.index, self.problem
        )
    }
}
impl std::error::Error for PatchError {}

const MAX_DEPTH: usize = 128;

fn validate(path: &str) -> Result<usize, Problem> {
    if !path.is_empty() && !path.starts_with('/') {
        return Err(Problem::Pointer);
    }
    let mut count = 0;
    let mut bytes = path.bytes();
    while let Some(c) = bytes.next() {
        if c == b'~' && !matches!(bytes.next(), Some(b'0' | b'1')) {
            return Err(Problem::Pointer);
        }
        if c == b'/' {
            count += 1;
            if count > MAX_DEPTH {
                return Err(Problem::Limit);
            }
        }
    }
    Ok(count)
}
fn index(token: &str) -> Result<usize, Problem> {
    if token.starts_with('+') || token.len() > 1 && token.starts_with('0') {
        return Err(Problem::Pointer);
    }
    token.parse().map_err(|_| Problem::Pointer)
}

/// Read a strict [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901).
/// The returned value borrows its document.
pub fn read<'a>(mut doc: &'a Value, path: &str) -> Result<&'a Value, Problem> {
    validate(path)?;
    for token in path.split('/').skip(1) {
        doc = match doc {
            Value::Object(map) => with_token(token, |k| map.get(k)),
            Value::Array(items) => items.get(index(token)?),
            _ => None,
        }
        .ok_or(Problem::Missing)?;
    }
    Ok(doc)
}

fn descend<'a>(mut doc: &'a mut Value, path: &str) -> Result<&'a mut Value, Problem> {
    for token in path.split('/').skip(1) {
        doc = match doc {
            Value::Object(map) => with_token(token, |k| map.get_mut(k)),
            Value::Array(items) => items.get_mut(index(token)?),
            _ => None,
        }
        .ok_or(Problem::Missing)?;
    }
    Ok(doc)
}

/// Assign one value at a strict pointer, creating missing object parents.
/// Scalar parents and gaps in arrays are errors. At an array's final
/// position its length or `-` appends. Other indices replace existing
/// entries. This differs from a JSON Patch add, which shifts elements.
///
/// All checks precede the first write. Ownership of `value` transfers
/// to the document without copying it.
pub fn set(mut doc: &mut Value, path: &str, value: Value) -> Result<(), Problem> {
    let depth = validate(path)?;
    Growth::new().charge(&value, depth)?;
    let Some(rest) = path.strip_prefix('/') else {
        *doc = value;
        return Ok(());
    };
    let mut fields = rest.split('/').peekable();
    while let Some(token) = fields.next() {
        match doc {
            Value::Object(map) => {
                if with_token(token, |field| map.contains_key(field)) {
                    doc = with_token(token, |field| map.get_mut(field)).ok_or(Problem::Missing)?;
                } else {
                    let mut child = value;
                    for rest in fields.rev() {
                        child = Value::Object(serde_json::Map::from_iter([(
                            with_token(rest, str::to_owned),
                            child,
                        )]));
                    }
                    map.insert(with_token(token, str::to_owned), child);
                    return Ok(());
                }
            }
            Value::Array(items) => {
                let end = fields.peek().is_none();
                let at = if end && token == "-" {
                    items.len()
                } else {
                    index(token)?
                };
                if end && at == items.len() {
                    items.push(value);
                    return Ok(());
                }
                doc = items.get_mut(at).ok_or(Problem::Missing)?;
            }
            _ => return Err(Problem::Missing),
        }
    }
    *doc = value;
    Ok(())
}

/// Apply a [JSON Merge Patch](https://www.rfc-editor.org/rfc/rfc7396).
/// Null properties remove fields. Arrays and non-object values replace
/// the target as a unit. Validate input limits before any mutation.
pub fn merge(document: &mut Value, patch: &Value) -> Result<(), Problem> {
    Growth::new().charge(patch, 0)?;
    merge_inner(document, patch);
    Ok(())
}

fn merge_inner(document: &mut Value, patch: &Value) {
    let Value::Object(changes) = patch else {
        document.clone_from(patch);
        return;
    };
    if !document.is_object() {
        *document = Value::Object(serde_json::Map::new());
    }
    if let Value::Object(fields) = document {
        for (name, value) in changes {
            if value.is_null() {
                fields.remove(name);
            } else if let Some(slot) = fields.get_mut(name) {
                merge_inner(slot, value);
            } else {
                let mut child = Value::Null;
                merge_inner(&mut child, value);
                fields.insert(name.clone(), child);
            }
        }
    }
}
fn integral(number: &Number) -> Option<i128> {
    if let Some(value) = number.as_u64() {
        return Some(i128::from(value));
    }
    if let Some(value) = number.as_i64() {
        return Some(i128::from(value));
    }
    let float = number.as_f64()?;
    (float.fract() == 0.0).then_some(float as i128)
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            x == y || integral(x).is_some_and(|i| integral(y) == Some(i))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(l, r)| same(l, r))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, l)| y.get(k).is_some_and(|r| same(l, r)))
        }
        _ => a == b,
    }
}

// Bound both depth and copy amplification before cloning compound values.
struct Growth {
    values: usize,
    bytes: usize,
}
impl Growth {
    const fn new() -> Self {
        Self {
            values: 262_144,
            bytes: 16 * 1024 * 1024,
        }
    }

    fn charge(&mut self, value: &Value, depth: usize) -> Result<(), Problem> {
        if depth > MAX_DEPTH {
            return Err(Problem::Limit);
        }
        self.values = self.values.checked_sub(1).ok_or(Problem::Limit)?;
        match value {
            Value::String(s) => {
                self.bytes = self.bytes.checked_sub(s.len()).ok_or(Problem::Limit)?
            }
            Value::Array(items) => {
                for item in items {
                    self.charge(item, depth + 1)?;
                }
            }
            Value::Object(fields) => {
                for (k, item) in fields {
                    self.bytes = self.bytes.checked_sub(k.len()).ok_or(Problem::Limit)?;
                    self.charge(item, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

enum Edit {
    Add(Value),
    Replace(Value),
    Remove,
    // Only used to undo an array append at "-".
    Pop,
}

impl Edit {
    // Return an inverse that addresses the same path. All fallible checks
    // precede the write, including bounds checks on array insertions.
    fn run(&mut self, doc: &mut Value, path: &str) -> Result<Self, Problem> {
        if let Self::Replace(value) = self {
            let slot = descend(doc, path)?;
            return Ok(Self::Replace(std::mem::replace(slot, value.take())));
        }
        let Some((prefix, token)) = path.rsplit_once('/') else {
            let value = match self {
                Self::Add(v) => v.take(),
                _ => Value::Null,
            };
            return Ok(Self::Replace(std::mem::replace(doc, value)));
        };
        let parent = descend(doc, prefix)?;
        match (parent, self) {
            (Value::Object(map), Self::Add(value)) => Ok(with_token(token, |k| {
                if let Some(slot) = map.get_mut(k) {
                    Self::Replace(std::mem::replace(slot, value.take()))
                } else {
                    map.insert(k.to_owned(), value.take());
                    Self::Remove
                }
            })),
            (Value::Object(map), Self::Remove) => with_token(token, |k| map.remove(k))
                .map(Self::Add)
                .ok_or(Problem::Missing),
            (Value::Array(items), Self::Add(value)) if token == "-" => {
                items.push(value.take());
                Ok(Self::Pop)
            }
            (Value::Array(items), Self::Add(value)) => {
                let at = index(token)?;
                if at > items.len() {
                    return Err(Problem::Missing);
                }
                items.insert(at, value.take());
                Ok(Self::Remove)
            }
            (Value::Array(items), Self::Remove) => {
                let at = index(token)?;
                if at >= items.len() {
                    return Err(Problem::Missing);
                }
                Ok(Self::Add(items.remove(at)))
            }
            (Value::Array(items), Self::Pop) => items.pop().map(Self::Add).ok_or(Problem::Missing),
            _ => Err(Problem::Missing),
        }
    }
}

struct Undo<'a> {
    path: &'a str,
    inverse: Edit,
    // For a move, the destination owns the original value. Remove (or
    // exchange) it first, then insert it at the source's original index.
    origin: Option<&'a str>,
}
impl Undo<'_> {
    fn restore(mut self, doc: &mut Value) -> Result<(), Problem> {
        let redo = self.inverse.run(doc, self.path)?;
        if let Some(origin) = self.origin {
            let (Edit::Replace(item) | Edit::Add(item)) = redo else {
                return Err(Problem::Missing);
            };
            Edit::Add(item).run(doc, origin)?;
        }
        Ok(())
    }
}
struct Journal<'a> {
    inline: [Option<Undo<'a>>; 8],
    count: usize,
    overflow: Vec<Undo<'a>>,
    growth: Growth,
}

impl<'a> Journal<'a> {
    fn remember(&mut self, undo: Undo<'a>) {
        if self.count < self.inline.len() {
            self.inline[self.count] = Some(undo);
            self.count += 1;
        } else {
            self.overflow.push(undo);
        }
    }
    fn edit(&mut self, doc: &mut Value, path: &'a str, mut edit: Edit) -> Result<(), Problem> {
        let inverse = edit.run(doc, path)?;
        self.remember(Undo {
            path,
            inverse,
            origin: None,
        });
        Ok(())
    }
    fn transfer(
        &mut self,
        doc: &mut Value,
        from: &'a str,
        path: &'a str,
        depth: usize,
    ) -> Result<(), Problem> {
        let source_depth = validate(from)?;
        if path
            .strip_prefix(from)
            .is_some_and(|tail| tail.starts_with('/'))
        {
            return Err(Problem::Descendant);
        }
        if path == from {
            return read(doc, from).map(|_| ());
        }
        // Moving laterally or upward cannot increase depth. In that
        // common case even a large, nested group moves without a walk.
        if depth > source_depth {
            self.growth.charge(read(doc, from)?, depth)?;
        }
        let mut transfer = Edit::Remove.run(doc, from)?;
        // The destination is resolved in the document *after* removal.
        // A failed insertion leaves the value in transfer, so we can
        // restore it before unwinding the earlier operations.
        match transfer.run(doc, path) {
            Ok(inverse) => {
                self.remember(Undo {
                    path,
                    inverse,
                    origin: Some(from),
                });
                Ok(())
            }
            Err(error) => {
                transfer.run(doc, from)?;
                Err(error)
            }
        }
    }
    fn apply(&mut self, doc: &mut Value, op: &'a Value, prefix: &str) -> Result<(), Problem> {
        let verb = op
            .get("op")
            .and_then(Value::as_str)
            .ok_or(Problem::Operation)?;
        let path = op
            .get("path")
            .and_then(Value::as_str)
            .ok_or(Problem::Operation)?;
        let path = relative(path, prefix)?;
        let depth = validate(path)?;
        let value = || op.get("value").ok_or(Problem::Operation);
        match verb {
            "test" => {
                if same(read(doc, path)?, value()?) {
                    Ok(())
                } else {
                    Err(Problem::Test)
                }
            }
            "remove" => self.edit(doc, path, Edit::Remove),
            "replace" | "add" => {
                let incoming = value()?;
                self.growth.charge(incoming, depth)?;
                let edit = if verb == "add" {
                    Edit::Add(incoming.clone())
                } else {
                    Edit::Replace(incoming.clone())
                };
                self.edit(doc, path, edit)
            }
            "copy" | "move" => {
                let from = op
                    .get("from")
                    .and_then(Value::as_str)
                    .ok_or(Problem::Operation)?;
                let from = relative(from, prefix)?;
                if verb == "move" {
                    return self.transfer(doc, from, path, depth);
                }
                let source = read(doc, from)?;
                self.growth.charge(source, depth)?;
                self.edit(doc, path, Edit::Add(source.clone()))
            }
            _ => Err(Problem::Operation),
        }
    }
    fn undo(self, doc: &mut Value) {
        for undo in self
            .overflow
            .into_iter()
            .rev()
            .chain(self.inline.into_iter().rev().flatten())
        {
            // Each undo restores the exact parent and index which existed
            // immediately after the previous edit.
            let result = undo.restore(doc);
            debug_assert!(result.is_ok());
        }
    }
}

/// Atomically apply an ordered array of operations to `document`. The
/// decoded operations remain available to the caller. The error identifies
/// the first failed precondition, invalid pointer or unsupported operation.
pub fn apply(document: &mut Value, operations: &[Value]) -> Result<(), PatchError> {
    stage(document, operations, "").map(drop)
}

/// A rejected patch or a failure while validating or persisting its result.
#[derive(Debug)]
pub enum TransactionError<E> {
    /// No commit was attempted. An operation failed.
    Patch(PatchError),
    /// The supplied commit function rejected the new value.
    Commit(E),
}

impl<E: std::fmt::Display> std::fmt::Display for TransactionError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Patch(error) => error.fmt(f),
            Self::Commit(error) => error.fmt(f),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for TransactionError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Patch(error) => error,
            Self::Commit(error) => error,
        })
    }
}

/// Apply the batch and let the caller validate or save the candidate once.
/// Either kind of error restores the original in-memory document. This
/// does not roll back external effects performed by the supplied function.
pub fn transaction<T, E>(
    document: &mut Value,
    operations: &[Value],
    commit: impl FnOnce(&Value) -> Result<T, E>,
) -> Result<T, TransactionError<E>> {
    transaction_under(document, "", operations, commit)
}

fn relative<'a>(path: &'a str, prefix: &str) -> Result<&'a str, Problem> {
    path.strip_prefix(prefix)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        .ok_or(Problem::Pointer)
}

/// Like [`transaction`] for messages whose pointers include a common
/// prefix. For example, if `document` is the local data model, use
/// `"/data"` to apply a change at `"/data/selection"` to `"/selection"`.
/// Every path and source pointer must stay inside the supplied prefix.
/// This borrows the original operations and does not rewrite their keys.
pub fn transaction_under<'a, T, E>(
    document: &mut Value,
    prefix: &str,
    operations: impl IntoIterator<Item = &'a Value>,
    commit: impl FnOnce(&Value) -> Result<T, E>,
) -> Result<T, TransactionError<E>> {
    let undo = stage(document, operations, prefix).map_err(TransactionError::Patch)?;
    commit(document).map_err(|error| {
        undo.undo(document);
        TransactionError::Commit(error)
    })
}

fn stage<'a>(
    document: &mut Value,
    operations: impl IntoIterator<Item = &'a Value>,
    prefix: &str,
) -> Result<Journal<'a>, PatchError> {
    validate(prefix).map_err(|problem| PatchError { index: 0, problem })?;
    let mut journal = Journal {
        inline: std::array::from_fn(|_| None),
        count: 0,
        overflow: Vec::new(),
        growth: Growth::new(),
    };
    for (index, op) in operations.into_iter().enumerate() {
        if let Err(problem) = journal.apply(document, op, prefix) {
            journal.undo(document);
            return Err(PatchError { index, problem });
        }
    }
    Ok(journal)
}
