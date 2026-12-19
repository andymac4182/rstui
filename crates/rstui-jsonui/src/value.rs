//! The RFC-6901 JSON-Pointer data store both formats bind against.
//!
//! A2UI addresses its per-surface data model by JSON Pointer with
//! relative-scope resolution (a `ChildList` template instance scopes
//! relative paths to its array index); json-render addresses its state by
//! JSON Pointer too. This module is the shared, **total** store: every
//! operation is panic-free and creates intermediate containers on write
//! exactly as both reference engines do (a numeric next segment makes an
//! array, otherwise an object). The caller owns the [`DataModel`] (ADR
//! 0012) and mutates it only in the reducer.

use serde_json::Value;

fn tokens(pointer: &str) -> impl DoubleEndedIterator<Item = &str> {
    let rest = pointer.strip_prefix('/').unwrap_or(pointer);
    (!rest.is_empty())
        .then_some(rest)
        .into_iter()
        .flat_map(|path| path.split('/'))
}

// Keep the common, unescaped token borrowed. Decode an escaped field on
// the stack unless it actually needs more than 128 bytes. Consume each
// escape exactly once, so "~01" decodes to "~1", never "/".
#[inline]
fn key<R>(token: &str, use_key: impl FnOnce(&str) -> R) -> R {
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

pub(crate) fn lookup<'a>(mut value: &'a Value, pointer: &str) -> Option<&'a Value> {
    for token in tokens(pointer) {
        value = match value {
            Value::Object(map) => key(token, |field| map.get(field))?,
            Value::Array(items) => items.get(token.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(value)
}

fn descend<'a, 'p>(
    mut value: &'a mut Value,
    path: impl Iterator<Item = &'p str>,
) -> Option<&'a mut Value> {
    for token in path {
        value = match value {
            Value::Object(map) => key(token, |field| map.get_mut(field))?,
            Value::Array(items) => items.get_mut(token.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(value)
}

/// Split a JSON Pointer into owned, unescaped fields. `""` and `"/"` both
/// address the document root here. For read-only access use [`DataModel::get`]
/// to avoid creating this vector.
#[must_use]
pub fn parse_pointer(pointer: &str) -> Vec<String> {
    tokens(pointer)
        .map(|token| key(token, str::to_owned))
        .collect()
}

/// Resolves a possibly-relative path against a scope path to an absolute
/// JSON Pointer (the A2UI rule: a leading `/` is absolute; `""`/`.` is the
/// scope itself; anything else is `scope/relative`).
#[must_use]
pub fn resolve_scope(scope: &str, path: &str) -> String {
    if path.starts_with('/') {
        return path.to_owned();
    }
    if path.is_empty() || path == "." {
        return scope.to_owned();
    }
    if scope.is_empty() || scope == "/" {
        format!("/{path}")
    } else {
        format!("{scope}/{path}")
    }
}

// Assemble a missing subtree from the leaf up. Invalid array indices
// cannot leave partial fields behind or request huge runs of nulls.
fn new_branch(fields: impl DoubleEndedIterator<Item = String>, mut value: Value) -> Option<Value> {
    for (depth, field) in fields.rev().enumerate() {
        if depth >= 128 {
            return None;
        }
        value = match field.parse::<usize>() {
            Ok(0) => Value::Array(vec![value]),
            Ok(_) => return None,
            Err(_) => Value::Object(serde_json::Map::from_iter([(field, value)])),
        };
    }
    Some(value)
}

/// A caller-owned JSON document addressed by JSON Pointer.
///
/// Cloning is cheap-ish (a `serde_json::Value` deep clone) and expected:
/// the reducer mutates one `DataModel`; `view` re-projects from it every
/// frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataModel {
    root: Value,
}

impl DataModel {
    /// An empty object data model.
    #[must_use]
    pub fn new() -> Self {
        Self {
            root: Value::Object(serde_json::Map::new()),
        }
    }

    /// Wraps an existing JSON value as the document root (used to seed
    /// from A2UI `updateDataModel` / json-render `spec.state`).
    #[must_use]
    pub fn from_root(root: Value) -> Self {
        Self { root }
    }

    /// The whole document (for `sendDataModel` / debug).
    #[must_use]
    pub fn root(&self) -> &Value {
        &self.root
    }

    /// Reads the value at an absolute JSON Pointer, or `None` if any
    /// segment is missing. Never panics.
    #[must_use]
    pub fn get(&self, pointer: &str) -> Option<&Value> {
        lookup(&self.root, pointer)
    }

    /// Mutably borrow an existing value without rebuilding any of its
    /// containing arrays or objects. Missing paths return `None`.
    pub fn get_mut(&mut self, pointer: &str) -> Option<&mut Value> {
        descend(&mut self.root, tokens(pointer))
    }

    /// Reads the value at a path resolved against `scope` (the A2UI
    /// relative-binding case).
    #[must_use]
    pub fn get_scoped(&self, scope: &str, path: &str) -> Option<&Value> {
        if path.starts_with('/') {
            return self.get(path);
        }
        let target = self.get(scope)?;
        if path == "." {
            return Some(target);
        }
        lookup(target, path)
    }

    /// Replace a value or add a missing field. Use [`Self::try_set`] to
    /// detect invalid indices or excessive implicit nesting.
    pub fn set(&mut self, pointer: &str, value: Value) {
        let _ = self.try_set(pointer, value);
    }

    /// Upsert a value. Object keys can be numeric. Arrays permit replacement
    /// or a contiguous append, including for intermediate steps. A numeric
    /// segment in a new branch starts an array. The root pointers are `""`
    /// and `"/"`. Builds at most 128 new nested containers per call.
    /// A rejected path leaves the old document unchanged.
    #[must_use]
    pub fn try_set(&mut self, pointer: &str, value: Value) -> bool {
        if let Some(existing) = self.get_mut(pointer) {
            *existing = value;
            return true;
        }
        // Only the path that creates keys owns strings. Walk already
        // present objects first so a numeric field never replaces the map.
        let mut path = parse_pointer(pointer).into_iter();
        let mut target = &mut self.root;
        while let Some(field) = path.next() {
            if let Value::Object(map) = target {
                if map.contains_key(&field) {
                    target = map.get_mut(&field).expect("existing field");
                    continue;
                }
                let Some(child) = new_branch(path, value) else {
                    return false;
                };
                map.insert(field, child);
                return true;
            }
            if let Value::Array(items) = target {
                let Ok(index) = field.parse::<usize>() else {
                    return false;
                };
                if index < items.len() {
                    target = &mut items[index];
                    continue;
                }
                if index != items.len() {
                    return false;
                }
                let Some(child) = new_branch(path, value) else {
                    return false;
                };
                items.push(child);
                return true;
            }
            // A scalar can be replaced by an implicit container.
            let Some(branch) = new_branch(std::iter::once(field).chain(path), value) else {
                return false;
            };
            *target = branch;
            return true;
        }
        false
    }

    /// Deletes the key/element at an absolute JSON Pointer (the A2UI
    /// "value omitted ⇒ delete" semantics). Missing path ⇒ no-op.
    pub fn remove(&mut self, pointer: &str) {
        let mut parents = tokens(pointer);
        let Some(last) = parents.next_back() else {
            self.root = Value::Object(serde_json::Map::new());
            return;
        };
        let Some(current) = descend(&mut self.root, parents) else {
            return;
        };
        match current {
            Value::Object(map) => {
                key(last, |field| map.remove(field));
            }
            Value::Array(items) => {
                if let Ok(index) = last.parse::<usize>() {
                    if index < items.len() {
                        items.remove(index);
                    }
                }
            }
            _ => {}
        }
    }

    /// Reads a bound value as display text the way both engines coerce it
    /// (string verbatim; number/bool stringified; null/absent ⇒ `""`;
    /// object/array ⇒ compact JSON).
    #[must_use]
    pub fn get_text(&self, pointer: &str) -> String {
        match self.get(pointer) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(Value::Bool(flag)) => flag.to_string(),
            Some(Value::Number(number)) => number.to_string(),
            Some(other) => other.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pointer_parse_and_scope() {
        assert_eq!(parse_pointer("/a/b"), vec!["a", "b"]);
        assert!(parse_pointer("/").is_empty());
        assert_eq!(parse_pointer("/x~1y/~0z"), vec!["x/y", "~z"]);
        assert_eq!(resolve_scope("/users/0", "name"), "/users/0/name");
        assert_eq!(resolve_scope("/users/0", "/abs"), "/abs");
        assert_eq!(resolve_scope("/s", "."), "/s");
    }

    #[test]
    fn set_creates_containers_and_get_reads_back() {
        let mut model = DataModel::new();
        model.set("/user/name", json!("Ada"));
        model.set("/user/tags/0", json!("a"));
        model.set("/user/tags/1", json!("b"));
        assert_eq!(model.get("/user/name"), Some(&json!("Ada")));
        assert_eq!(model.get("/user/tags/1"), Some(&json!("b")));
        assert!(model.get("/user/tags/9").is_none());
        assert_eq!(model.get_text("/user/name"), "Ada");
        assert_eq!(model.get_text("/missing"), "");
        assert_eq!(model.get_scoped("/user", "name"), Some(&json!("Ada")));
    }

    #[test]
    fn remove_and_root_replace_are_total() {
        let mut model = DataModel::from_root(json!({ "a": { "b": 1 }, "list": [10, 20] }));
        model.remove("/a/b");
        assert!(model.get("/a/b").is_none());
        model.remove("/list/0");
        assert_eq!(model.get("/list/0"), Some(&json!(20)));
        model.remove("/does/not/exist"); // no-op, no panic
        model.set("", json!("replaced"));
        assert_eq!(model.root(), &json!("replaced"));
        model.set("/x", json!(1)); // descend into primitive root → recreates
        assert_eq!(model.get("/x"), Some(&json!(1)));
    }
}
