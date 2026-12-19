//! Explicit A2UI wire versions for hosts receiving multiple surfaces.
//!
//! [A2UI 1.0](https://a2ui.org/specification/v1.0-a2ui/) uses prefixed
//! bindings and can create a populated surface in one message.
//! [TanStack AI](https://tanstack.com/ai/latest/docs/generative-ui/protocol-adapters)
//! also sends v0.9 activities with a named root. Normalize only component
//! definitions. User data is never traversed as an expression.
//!
//! The single-surface [`A2uiSurface::apply_str`] parser remains v0.10-only.
//! Use [`SurfaceSet::apply`] or [`SurfaceSet::apply_activity`] for a checked
//! version boundary. These entry points implement surface operations and
//! event replies, not function RPC or arbitrary remote catalogs.

use super::{A2uiSurface, Component, ComponentMap, binding, target_parts};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// TanStack's activity name for A2UI surface operations.
pub const ACTIVITY_TYPE: &str = "a2ui-surface";

/// The exact spelling received on the wire. Replies keep this spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Version {
    /// A2UI v0.9 and TanStack's optional named root.
    V09,
    /// The v0.9.1 spelling of the previous generation.
    V091,
    /// The crate's existing v0.10 catalog and envelope.
    #[default]
    V010,
    /// A2UI 1.0, including inline components and data.
    V1,
}

impl Version {
    /// Parse a supported protocol identifier without guessing a fallback.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "v0.9" => Self::V09,
            "v0.9.1" => Self::V091,
            "v0.10" => Self::V010,
            "1.0" => Self::V1,
            _ => return None,
        })
    }

    /// Version for an action envelope.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V09 => "v0.9",
            Self::V091 => "v0.9.1",
            Self::V010 => "v0.10",
            Self::V1 => "1.0",
        }
    }

    /// Default terminal-compatible basic catalog for this version.
    #[must_use]
    pub const fn catalog(self) -> &'static str {
        match self {
            Self::V09 | Self::V091 => {
                "https://a2ui.org/specification/v0_9/catalogs/basic/catalog.json"
            }
            Self::V010 => crate::capability::A2UI_CATALOG_ID,
            Self::V1 => "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json",
        }
    }

    fn accepts(self, catalog: &str) -> bool {
        catalog == self.catalog()
            || catalog == "basic"
            || matches!(self, Self::V09 | Self::V091)
                && catalog == "https://a2ui.org/specification/v0_9/basic_catalog.json"
    }
}

/// A rejected surface message. The current surface stays intact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    /// Missing or malformed fields, duplicate components or ambiguous operation.
    Malformed,
    /// The version is missing or unsupported.
    Version,
    /// The active surface uses another version. Delete it before switching.
    VersionMismatch,
    /// Unknown catalog. No remote schema or code is loaded.
    Catalog,
    /// This adapter does not handle this operation or activity.
    Unsupported,
    /// An update or deletion arrived without an active surface.
    MissingSurface,
    /// The update cannot be applied at the supplied pointer.
    Path,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Malformed => "malformed A2UI surface message",
            Self::Version => "unrecognized A2UI version",
            Self::VersionMismatch => "A2UI version changed on an active surface",
            Self::Catalog => "unsupported A2UI catalog",
            Self::Unsupported => "unsupported A2UI operation",
            Self::MissingSurface => "inactive A2UI surface",
            Self::Path => "invalid A2UI update path",
        })
    }
}
impl std::error::Error for WireError {}

use WireError as Error;

fn required<'a>(value: &'a Value, key: &str) -> Result<&'a str, Error> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(Error::Malformed)
}

struct Op<'a> {
    version: Version,
    id: &'a str,
    kind: &'a str,
    body: &'a Value,
}

impl<'a> Op<'a> {
    fn parse(value: &'a Value) -> Result<Self, Error> {
        let version = value
            .get("version")
            .and_then(Value::as_str)
            .and_then(Version::parse)
            .ok_or(Error::Version)?;
        let fields = value.as_object().ok_or(Error::Malformed)?;
        if fields.len() != 2 {
            return Err(Error::Malformed);
        }
        let (kind, body) = fields
            .iter()
            .find(|(k, _)| k.as_str() != "version")
            .ok_or(Error::Malformed)?;
        match kind.as_str() {
            "createSurface" | "deleteSurface" | "updateComponents" | "updateDataModel" => {}
            _ => return Err(Error::Unsupported),
        }
        Ok(Self {
            version,
            id: required(body, "surfaceId")?,
            kind,
            body,
        })
    }

    fn create(&self) -> Result<A2uiSurface, Error> {
        let version = self.version;
        let catalog = match self.body.get("catalogId") {
            None if version == Version::V1 => version.catalog(),
            Some(Value::String(id)) if version.accepts(id) => id,
            _ => return Err(Error::Catalog),
        };
        let mut surface = A2uiSurface {
            version,
            surface_id: Some(self.id.to_owned()),
            catalog_id: Some(catalog.to_owned()),
            theme: self.body.get("theme").cloned(),
            send_data_model: match self.body.get("sendDataModel") {
                None => false,
                Some(Value::Bool(flag)) => *flag,
                _ => return Err(Error::Malformed),
            },
            model: crate::value::DataModel::new(),
            ..A2uiSurface::default()
        };
        if self.body.get("root").is_some() {
            let root = required(self.body, "root")?;
            if !matches!(version, Version::V09 | Version::V091) && root != "root" {
                return Err(Error::Malformed);
            }
            surface.root_id = Some(root.to_owned());
        }
        if self.body.get("components").is_some() || self.body.get("dataModel").is_some() {
            if version != Version::V1 {
                return Err(Error::Malformed);
            }
            if let Some(data) = self.body.get("dataModel") {
                if !data.is_object() {
                    return Err(Error::Malformed);
                }
                surface.model = crate::value::DataModel::from_root(data.clone());
            }
            if let Some(components) = self.body.get("components") {
                surface
                    .components
                    .extend(definitions(version, components, true)?);
            }
        }
        Ok(surface)
    }

    fn update(&self, surface: &mut A2uiSurface) -> Result<(), Error> {
        if self.kind == "updateComponents" {
            let raw = self.body.get("components").ok_or(Error::Malformed)?;
            let incoming = definitions(self.version, raw, false)?;
            surface.components.extend(incoming);
            return Ok(());
        }
        let path = match self.body.get("path") {
            None => "",
            Some(Value::String(path)) if path.is_empty() || path.starts_with('/') => path,
            _ => return Err(Error::Path),
        };
        match (self.version, self.body.get("value")) {
            (Version::V1, None) => return Err(Error::Malformed),
            (Version::V1, Some(Value::Null)) | (_, None) => surface.model.remove(path),
            (_, Some(value)) => {
                if !surface.model.try_set(path, value.clone()) {
                    return Err(Error::Path);
                }
            }
        }
        Ok(())
    }
}

fn rename(fields: &mut Map<String, Value>, from: &str, to: &str) -> Result<(), Error> {
    if let Some(value) = fields.remove(from) {
        if fields.insert(to.to_owned(), value).is_some() {
            return Err(Error::Malformed);
        }
    }
    Ok(())
}

// Only translate the positions where the catalog expects expressions.
// In particular, a context key named "@path" is a field name, and
// expressions stored *in the data model* are never executed.
fn expression(value: &mut Value, depth: usize) -> Result<(), Error> {
    let Some(map) = value.as_object_mut() else {
        return Ok(());
    };
    if depth >= 64 {
        return Err(Error::Malformed);
    }
    if map.contains_key("@path") {
        if map.len() != 1 || !map["@path"].is_string() {
            return Err(Error::Malformed);
        }
        rename(map, "@path", "path")?;
    } else if map.contains_key("@call") {
        if !map["@call"].is_string() {
            return Err(Error::Malformed);
        }
        if let Some(catalog) = map.get("catalogId") {
            if !catalog.as_str().is_some_and(|id| Version::V1.accepts(id)) {
                return Err(Error::Catalog);
            }
        }
        rename(map, "@call", "call")?;
        let booleans = matches!(map["call"].as_str(), Some("and" | "or"));
        if let Some(args) = map.get_mut("args") {
            if booleans {
                if let Some(Value::Array(items)) = args.get_mut("values") {
                    for arg in items {
                        expression(arg, depth + 1)?;
                    }
                }
            }
            for arg in args.as_object_mut().ok_or(Error::Malformed)?.values_mut() {
                expression(arg, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn normalize(version: Version, component: &mut Component) -> Result<(), Error> {
    let props = component
        .properties
        .as_object_mut()
        .ok_or(Error::Malformed)?;
    if let Some(catalog) = props.get("@catalogId") {
        if !catalog.as_str().is_some_and(|id| version.accepts(id)) {
            return Err(Error::Catalog);
        }
    }
    match component.kind.as_str() {
        "Tabs" => rename(props, "tabItems", "tabs")?,
        "Slider" => {
            rename(props, "minValue", "min")?;
            rename(props, "maxValue", "max")?;
        }
        _ => {}
    }
    if version != Version::V1 {
        return Ok(());
    }
    rename(props, "@checks", "checks")?;
    for (key, raw) in props {
        match key.as_str() {
            "action" => {
                if let Some(event) = raw.get_mut("event") {
                    if let Some(context) = event.get_mut("context") {
                        for value in context
                            .as_object_mut()
                            .ok_or(Error::Malformed)?
                            .values_mut()
                        {
                            expression(value, 0)?;
                        }
                    }
                    if let Some(message) = event.get_mut("userMessage") {
                        expression(message, 0)?;
                    }
                }
                if let Some(call) = raw.get_mut("functionCall") {
                    expression(call, 0)?;
                }
            }
            "checks" => {
                for rule in raw.as_array_mut().ok_or(Error::Malformed)? {
                    expression(rule.get_mut("condition").ok_or(Error::Malformed)?, 0)?;
                }
            }
            "tabs" | "options" => {
                if let Some(entries) = raw.as_array_mut() {
                    for entry in entries {
                        for label in ["title", "label"] {
                            if let Some(value) = entry.get_mut(label) {
                                expression(value, 0)?;
                            }
                        }
                    }
                }
            }
            k if k.starts_with('@') => {}
            _ => expression(raw, 0)?,
        }
    }
    Ok(())
}

fn definitions(version: Version, raw: &Value, allow_empty: bool) -> Result<ComponentMap, Error> {
    let entries = raw.as_array().ok_or(Error::Malformed)?;
    if !allow_empty && entries.is_empty() {
        return Err(Error::Malformed);
    }
    let mut result = ComponentMap::with_capacity(entries.len());
    for entry in entries {
        let id = required(entry, "id")?;
        required(entry, "component")?;
        let mut component = Component::from_entry(entry);
        normalize(version, &mut component)?;
        if result.insert(id.to_owned(), component).is_some() {
            return Err(Error::Malformed);
        }
    }
    Ok(result)
}

impl A2uiSurface {
    /// Resolve an event from the current, possibly repeated, control. Use the
    /// opaque hit id from the latest projection. Changes to fields, navigation
    /// and opening a URL are local intents and have no wire envelope.
    #[must_use]
    pub fn event_json(&self, node_id: &str, timestamp: &str) -> Option<Value> {
        let mut envelope = self
            .action_for(node_id)?
            .to_client_json(self.surface_id()?, timestamp)?;
        envelope["version"] = Value::from(self.version.as_str());
        let action = envelope.get_mut("action")?.as_object_mut()?;
        if self.version != Version::V010 {
            action.remove("wantResponse");
        }
        if self.version == Version::V1 {
            let (id, scope) = target_parts(node_id)?;
            if let Some(message) = self
                .components
                .get(id)?
                .prop("action")?
                .get("event")?
                .get("userMessage")
            {
                let value = binding::resolve(message, &self.model, scope);
                if value.is_string() {
                    action.insert("userMessage".to_owned(), value);
                }
            }
        }
        Some(envelope)
    }
}

/// A thread's independent A2UI surfaces, indexed by wire id. Own one
/// set per conversation. Apply messages during updates and keep the
/// projected `UiNode` until data, focus or other presentation state changes.
#[derive(Clone, Debug, Default)]
pub struct SurfaceSet {
    surfaces: BTreeMap<String, A2uiSurface>,
}

impl SurfaceSet {
    /// Start with no active surfaces.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of active surfaces including incomplete ones.
    #[must_use]
    pub fn len(&self) -> usize {
        self.surfaces.len()
    }

    /// True before creation and after all surfaces have been deleted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.surfaces.is_empty()
    }

    /// Inspect or project a surface.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&A2uiSurface> {
        self.surfaces.get(id)
    }

    /// Edit this surface's data, selection, palette or interaction state.
    /// Route server operations through the set to preserve surface ids.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut A2uiSurface> {
        self.surfaces.get_mut(id)
    }

    /// Visit all surfaces in id order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &A2uiSurface)> {
        self.surfaces.iter().map(|(id, s)| (id.as_str(), s))
    }

    /// Apply one message. Component batches are completely checked before
    /// updating the map. Data edits do not clone unrelated components.
    pub fn apply(&mut self, value: &Value) -> Result<(), WireError> {
        self.apply_op(&Op::parse(value)?)
    }

    fn apply_op(&mut self, op: &Op<'_>) -> Result<(), Error> {
        let current = self.surfaces.get_mut(op.id);
        if current.as_ref().is_some_and(|s| s.version != op.version) {
            return Err(Error::VersionMismatch);
        }
        match op.kind {
            "createSurface" => {
                let mut next = op.create()?;
                if let Some(old) = current {
                    next.palette = std::mem::take(&mut old.palette);
                    *old = next;
                } else {
                    self.surfaces.insert(op.id.to_owned(), next);
                }
            }
            "deleteSurface" => {
                self.surfaces.remove(op.id).ok_or(Error::MissingSurface)?;
            }
            _ => op.update(current.ok_or(Error::MissingSurface)?)?,
        }
        Ok(())
    }

    /// Apply the content of a TanStack `a2ui-surface` activity atomically.
    /// Accept a single operation, an array, or an operations wrapper.
    /// If an operation fails, the entire batch is discarded.
    pub fn apply_activity(
        &mut self,
        activity_type: &str,
        content: &Value,
    ) -> Result<(), WireError> {
        if activity_type != ACTIVITY_TYPE {
            return Err(Error::Unsupported);
        }
        let parsed;
        let content = if let Some(text) = content.as_str() {
            parsed = serde_json::from_str(text).map_err(|_| Error::Malformed)?;
            &parsed
        } else {
            content
        };
        let mut wrappers = ["a2ui_operations", "operations", "messages"]
            .iter()
            .filter_map(|k| content.get(*k));
        let entries = if let Some(raw) = wrappers.next() {
            if wrappers.next().is_some() || content.get("version").is_some() {
                return Err(Error::Malformed);
            }
            raw.as_array().ok_or(Error::Malformed)?
        } else if let Some(items) = content.as_array() {
            items
        } else {
            return self.apply(content);
        };
        if let [one] = entries.as_slice() {
            return self.apply(one);
        }
        let mut touched = std::collections::BTreeSet::new();
        let mut staged = Self::new();
        for entry in entries {
            let op = Op::parse(entry)?;
            if touched.insert(op.id) {
                if let Some(existing) = self.surfaces.get(op.id) {
                    staged.surfaces.insert(op.id.to_owned(), existing.clone());
                }
            }
            staged.apply_op(&op)?;
        }
        for id in touched {
            self.surfaces.remove(id);
        }
        self.surfaces.append(&mut staged.surfaces);
        Ok(())
    }
}
