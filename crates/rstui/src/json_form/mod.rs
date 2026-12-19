//! A terminal-friendly subset of JSON Schema for settings and elicitation.
//!
//! Compile once, edit by stable ID, and serialize directly from the form.
//! Schema compilation allocates. The view and validation borrow their inputs.
//!
//! ```
//! use rstui::{JsonForm, data::json::{json, to_value}, core::KeyCode};
//! let schema = json!({"type":"object", "properties":{
//!     "room":{"type":"string","enum":["support","build"]},
//!     "retries":{"type":"integer","minimum":0,"default":2}
//! }, "required":["room"]});
//! let mut form = JsonForm::new(&schema)?;
//! form.focus(form.fields("room").unwrap().start);
//! form.key(KeyCode::Right);
//! assert_eq!(to_value(form.answers()?)?, json!({"room":"support","retries":2}));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod decode;

use crate::{
    core::KeyCode,
    data::json::Value,
    widgets::{FormAction, FormModel, GeneratedForm, SchemaError, Submission, SubmitBlocked},
};
use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeMap},
};
use std::{fmt, ops::Range};

/// An invalid schema or starting value. Diagnostics omit answer values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonFormError {
    /// Invalid or unsupported object schema.
    Object(&'static str),
    /// A field cannot be represented faithfully.
    Property {
        /// Source property key.
        field: String,
        /// Explanation of the unsupported or inconsistent definition.
        reason: &'static str,
    },
    /// The underlying control definitions are inconsistent.
    Controls(SchemaError),
}
impl fmt::Display for JsonFormError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Object(message) => f.write_str(message),
            Self::Property { field, reason } => write!(f, "field {field:?} {reason}"),
            Self::Controls(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for JsonFormError {}

struct Property {
    name: String,
    first: u64,
    required: bool,
    kind: Kind,
}
enum Kind {
    Text,
    Integer,
    Number,
    Boolean,
    Select(Vec<String>),
    Multiple {
        values: Vec<String>,
        min: usize,
        max: usize,
        explicit: bool,
    },
}
impl Property {
    fn fields(&self) -> Range<u64> {
        let count = if let Kind::Multiple { values, .. } = &self.kind {
            values.len()
        } else {
            1
        };
        self.first..self.first + count as u64
    }
    fn selected<'a>(
        &'a self,
        model: &'a FormModel,
        values: &'a [String],
    ) -> impl Iterator<Item = &'a str> {
        self.fields().zip(values).filter_map(move |(id, value)| {
            (model.checked(id) == Some(true)).then_some(value.as_str())
        })
    }
}

/// A flat object with text, numbers, booleans and single or multiple string choices.
///
/// Use [Self::view] to draw or hit-test a window of controls. Only the
/// serialized answer contains the original property names and enum values.
/// `format` is a hint. Validate domain rules with the receiving service.
pub struct JsonForm {
    model: FormModel,
    properties: Vec<Property>,
}
impl JsonForm {
    /// Compile property definitions and use their defaults.
    pub fn new(schema: &Value) -> Result<Self, JsonFormError> {
        decode::compile(schema, None)
    }

    /// Load saved answers as the reset baseline. Missing keys use the
    /// schema defaults. Unknown keys and incompatible values are errors.
    pub fn from_values(schema: &Value, values: &Value) -> Result<Self, JsonFormError> {
        decode::compile(schema, Some(values))
    }

    /// Field IDs in schema order for this property. Each possible value
    /// of a multiple choice gets a separate toggle in declaration order.
    #[must_use]
    pub fn fields(&self, name: &str) -> Option<Range<u64>> {
        let i = self
            .properties
            .binary_search_by(|p| p.name.as_str().cmp(name))
            .ok()?;
        Some(self.properties[i].fields())
    }

    /// Access the state for feedback, focus, dirty flags or diagnostics.
    #[must_use]
    pub fn model(&self) -> &FormModel {
        &self.model
    }

    /// A virtualized view of the active controls.
    #[must_use]
    pub fn view(&self) -> GeneratedForm<'_> {
        GeneratedForm::new(&self.model)
    }

    /// Focus a field from a pointer event or error list.
    pub fn focus(&mut self, id: u64) -> bool {
        self.model.focus(id)
    }

    /// Change a raw control value. Single choices use the displayed label,
    /// booleans use `No` and `Yes`, and toggles use `false` and `true`.
    pub fn set(&mut self, id: u64, value: &str) -> bool {
        self.model.set(id, value)
    }

    /// Edit with the keyboard. A submit action includes group validation.
    pub fn key(&mut self, key: KeyCode) -> FormAction {
        match self.model.key(key) {
            FormAction::Submit => self
                .validate()
                .map_or_else(FormAction::Blocked, |()| FormAction::Submit),
            other => other,
        }
    }

    /// Restore the last successful submission or the original starting values.
    pub fn reset(&mut self) {
        self.model.reset()
    }

    /// Check every field and multi-selection limit. Focus the first failure.
    pub fn validate(&mut self) -> Result<(), SubmitBlocked> {
        self.model.validate()?;
        for property in &self.properties {
            let Kind::Multiple {
                values, min, max, ..
            } = &property.kind
            else {
                continue;
            };
            let n = property.selected(&self.model, values).count();
            let message = if n < *min && (n != 0 || property.required) {
                "Choose more options"
            } else if n > *max {
                "Choose fewer options"
            } else {
                continue;
            };
            self.model.reject(property.first, message);
            return Err(SubmitBlocked::Invalid(property.first));
        }
        Ok(())
    }

    /// Check and borrow the current result for `json::to_writer` or
    /// `json::to_value`. No intermediate object or list is built.
    pub fn answers(&mut self) -> Result<JsonAnswers<'_>, SubmitBlocked> {
        self.validate()?;
        Ok(JsonAnswers(self))
    }

    /// Snapshot an asynchronous save. Serialize the borrowed result
    /// before sending it to a worker. Edits may continue during the save.
    pub fn begin_submit(&mut self) -> Result<(Submission, JsonAnswers<'_>), SubmitBlocked> {
        if self.model.state().submitting() {
            return Err(SubmitBlocked::Busy);
        }
        self.validate()?;
        let ticket = self.model.begin_submit()?;
        Ok((ticket, JsonAnswers(self)))
    }

    /// Accept a matching response and keep later edits dirty.
    pub fn finish_submit(&mut self, ticket: &Submission, result: Result<(), String>) -> bool {
        self.model.finish_submit(ticket, result)
    }
}

/// A validated, borrowed JSON object. No `Debug` implementation prints answers.
pub struct JsonAnswers<'a>(&'a JsonForm);

impl Serialize for JsonAnswers<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let model = &self.0.model;
        let mut map = serializer.serialize_map(None)?;
        for property in &self.0.properties {
            let key = property.name.as_str();
            let id = property.first;
            let text = model
                .value(id)
                .ok_or_else(|| S::Error::custom("missing control"))?;
            if !property.required && text.is_empty() {
                continue;
            }
            match &property.kind {
                Kind::Text => map.serialize_entry(key, text)?,
                Kind::Integer => map.serialize_entry(
                    key,
                    &model
                        .integer(id)
                        .ok_or_else(|| S::Error::custom("invalid integer"))?,
                )?,
                Kind::Number => map.serialize_entry(
                    key,
                    &model
                        .number(id)
                        .ok_or_else(|| S::Error::custom("invalid number"))?,
                )?,
                Kind::Boolean => map.serialize_entry(key, &(model.selected(id) == Some(1)))?,
                Kind::Select(values) => {
                    let Some(value) = model.selected(id).and_then(|i| values.get(i)) else {
                        return Err(S::Error::custom("invalid option"));
                    };
                    map.serialize_entry(key, value)?;
                }
                Kind::Multiple {
                    values,
                    min,
                    explicit,
                    ..
                } => {
                    let mut selected = property.selected(model, values).peekable();
                    if property.required || (*explicit && *min == 0) || selected.peek().is_some() {
                        map.serialize_entry(key, &Selected(property, model, values))?;
                    }
                }
            }
        }
        map.end()
    }
}

struct Selected<'a>(&'a Property, &'a FormModel, &'a [String]);
impl Serialize for Selected<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.selected(self.1, self.2))
    }
}
