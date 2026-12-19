//! Declarative form controls with an explicit reducer and stable field IDs.
//!
//! ```
//! use rstui_widgets::{FieldKind, FieldSpec, FormModel, GeneratedForm};
//! use rstui_core::{Buffer, Rect, Widget};
//! let mut form=FormModel::new([
//!     FieldSpec::new(1,"Channel",FieldKind::Text).required(),
//!     FieldSpec::new(2,"History",FieldKind::Integer{min:1,max:365}).initial("14"),
//!     FieldSpec::new(3,"Notify",FieldKind::Toggle).step(1),
//! ])?;
//! assert!(form.set(1,"rust"));
//! assert!(form.advance().unwrap());
//! let mut buf=Buffer::empty(Rect::new(0,0,400,120));
//! GeneratedForm::new(&form).render(buf.area(),&mut buf);
//! # Ok::<(),rstui_widgets::SchemaError>(())
//! ```

mod view;
pub use view::{FieldPlacement, GeneratedForm};

use super::{FormState, Submission, SubmitBlocked, Validation};
use rstui_core::{KeyCode, TextEdit};
use std::{fmt, ops::Range, time::Instant};

/// The presentation and local validation rule for a field.
#[derive(Debug)]
pub enum FieldKind {
    /// One line of editable text.
    Text,
    /// Mask the value in the renderer. Contents remain ordinary text in memory.
    Masked,
    /// Accept intermediate edits. Enforce the inclusive range on validation.
    Integer {
        /// Smallest accepted value.
        min: i64,
        /// Largest accepted value.
        max: i64,
    },
    /// A checkbox. A required checkbox must be checked.
    Toggle,
    /// Fixed nonempty choices. Use [`crate::Combobox`] for remote sets.
    Choice(Vec<String>),
}
impl FieldKind {
    /// Construct a fixed choice from a list of labels.
    #[must_use]
    pub fn choices(values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::Choice(values.into_iter().map(Into::into).collect())
    }
}

type Validator = fn(&str) -> Result<(), &'static str>;

/// Build the schema once. Step numbers define order and need not be consecutive.
/// A validator returns a static message or success. Use asynchronous validation
/// for checks that cannot run synchronously in the reducer.
pub struct FieldSpec {
    id: u64,
    label: String,
    kind: FieldKind,
    step: usize,
    required: bool,
    initial: String,
    hint: String,
    matches: Option<u64>,
    validate: Option<Validator>,
    remote: bool,
}
impl FieldSpec {
    /// A new optional control on the first step.
    #[must_use]
    pub fn new(id: u64, label: impl Into<String>, kind: FieldKind) -> Self {
        Self {
            id,
            label: label.into(),
            kind,
            step: 0,
            required: false,
            initial: String::new(),
            hint: String::new(),
            matches: None,
            validate: None,
            remote: false,
        }
    }
    /// Choose the wizard step, in ascending order.
    #[must_use]
    pub fn step(mut self, number: usize) -> Self {
        self.step = number;
        self
    }
    /// Require a nonblank value or a checked toggle.
    #[must_use]
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }
    /// Starting value and reset baseline. Use "true" or "false" for a toggle.
    #[must_use]
    pub fn initial(mut self, value: impl Into<String>) -> Self {
        self.initial = value.into();
        self
    }
    /// One line of help, replaced by a visible error or loading message.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }
    /// Confirm a value from this or an earlier step.
    #[must_use]
    pub fn matches(mut self, other: u64) -> Self {
        self.matches = Some(other);
        self
    }
    /// Also require a successful worker reply for this revision.
    #[must_use]
    pub fn remote(mut self) -> Self {
        self.remote = true;
        self
    }
    /// Extra synchronous check after the built-in rules.
    #[must_use]
    pub fn validate(mut self, validate: fn(&str) -> Result<(), &'static str>) -> Self {
        self.validate = Some(validate);
        self
    }
}

/// Invalid field definition. The ID is that of the field to correct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaError {
    /// A field ID occurs twice.
    Duplicate(u64),
    /// A linked field is absent, identical to the field or on a later step.
    Dependency(u64),
    /// Empty or duplicate menu entries, invalid integer bounds or an invalid initial toggle.
    Definition(u64),
}
impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Duplicate(id) => write!(f, "duplicate field {id}"),
            Self::Dependency(id) => write!(f, "invalid dependency for field {id}"),
            Self::Definition(id) => write!(f, "invalid definition for field {id}"),
        }
    }
}
impl std::error::Error for SchemaError {}

/// Keyboard interaction with the generated form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormAction {
    /// Pass the key to another component.
    Ignored,
    /// Cursor or focused field changed.
    Moved,
    /// Field contents changed. Optionally schedule a remote check.
    Edited(u64),
    /// Moved to another wizard step.
    Step(usize),
    /// User requested submission. Validate with [`FormModel::begin_submit`].
    Submit,
    /// A validation error or pending check prevented a step change.
    Blocked(SubmitBlocked),
}

struct Item {
    spec: FieldSpec,
    edit: TextEdit,
    submitted: String,
}

/// An editable schema with one [`FormState`] for validation and submission.
/// Initial values and edits belong to the application. This type deliberately
/// omits `Debug` to avoid including masked inputs in diagnostic output.
pub struct FormModel {
    state: FormState,
    items: Vec<Item>,
    step: usize,
}

impl FormModel {
    /// Check definitions, register fields and group them by step while
    /// preserving declaration order within each step.
    pub fn new(fields: impl IntoIterator<Item = FieldSpec>) -> Result<Self, SchemaError> {
        let mut state = FormState::new();
        let mut items: Vec<_> = fields
            .into_iter()
            .map(|mut spec| {
                if matches!(spec.kind, FieldKind::Toggle) && spec.initial.is_empty() {
                    spec.initial.push_str("false");
                }
                Item {
                    submitted: String::with_capacity(spec.initial.len()),
                    edit: TextEdit::from_value(spec.initial.clone()),
                    spec,
                }
            })
            .collect();
        items.sort_by_key(|item| item.spec.step);
        state.positions.reserve(items.len());
        state.fields.reserve(items.len());
        for item in &mut items {
            let spec = &mut item.spec;
            if state.positions.contains_key(&spec.id) {
                return Err(SchemaError::Duplicate(spec.id));
            }
            let valid = match &spec.kind {
                FieldKind::Integer { min, max } => min <= max,
                FieldKind::Choice(values) => {
                    !values.is_empty()
                        && values
                            .iter()
                            .enumerate()
                            .all(|(i, v)| !v.trim().is_empty() && !values[..i].contains(v))
                }
                FieldKind::Toggle => matches!(spec.initial.as_str(), "true" | "false"),
                _ => true,
            };
            if !valid {
                return Err(SchemaError::Definition(spec.id));
            }
            state.register(spec.id, std::mem::take(&mut spec.label));
            state.require_validation(spec.id);
        }
        for item in &items {
            let spec = &item.spec;
            if let Some(other) = spec.matches {
                if state
                    .positions
                    .get(&other)
                    .is_none_or(|&j| items[j].spec.step > spec.step)
                    || !state.link(other, spec.id)
                {
                    return Err(SchemaError::Dependency(spec.id));
                }
            }
        }
        let step = items.first().map_or(0, |item| item.spec.step);
        Ok(Self { items, state, step })
    }
    /// Borrow the current feedback, focus and dirty flags.
    #[must_use]
    pub fn state(&self) -> &FormState {
        &self.state
    }
    /// Active step number.
    #[must_use]
    pub fn step(&self) -> usize {
        self.step
    }
    fn visible(&self) -> Range<usize> {
        self.items.partition_point(|i| i.spec.step < self.step)
            ..self.items.partition_point(|i| i.spec.step <= self.step)
    }
    /// Lookup the raw value, including an unfinished numeric edit.
    #[must_use]
    pub fn value(&self, id: u64) -> Option<&str> {
        Some(self.items[*self.state.positions.get(&id)?].edit.value())
    }
    /// Parse a numeric field, returning nothing for an incomplete edit or
    /// a value outside its bounds.
    #[must_use]
    pub fn integer(&self, id: u64) -> Option<i64> {
        let item = &self.items[*self.state.positions.get(&id)?];
        let FieldKind::Integer { min, max } = &item.spec.kind else {
            return None;
        };
        item.edit
            .value()
            .parse()
            .ok()
            .filter(|n| (*min..=*max).contains(n))
    }
    /// Value of a toggle field.
    #[must_use]
    pub fn checked(&self, id: u64) -> Option<bool> {
        let item = &self.items[*self.state.positions.get(&id)?];
        matches!(item.spec.kind, FieldKind::Toggle).then(|| item.edit.value() == "true")
    }
    /// Raw form values, including masked values. Filter private fields
    /// before sending a payload to a logger or persistent store.
    pub fn values(&self) -> impl Iterator<Item = (u64, &str)> + '_ {
        self.items
            .iter()
            .map(|item| (item.spec.id, item.edit.value()))
    }
    /// Restore the last saved values and cancel delayed jobs.
    pub fn reset(&mut self) {
        self.state.reset();
        self.step = self.items.first().map_or(0, |item| item.spec.step);
        for item in &mut self.items {
            item.edit.clear();
            item.edit.insert_str(&item.spec.initial);
        }
    }
    /// Accept raw text, including temporarily invalid numbers. Choices
    /// and toggles require legal labels. Returns true on a value change.
    pub fn set(&mut self, id: u64, value: &str) -> bool {
        let Some(&i) = self.state.positions.get(&id) else {
            return false;
        };
        let item = &mut self.items[i];
        if item.edit.value() == value || value.chars().any(char::is_control) {
            return false;
        }
        match &item.spec.kind {
            FieldKind::Toggle if !matches!(value, "true" | "false") => return false,
            FieldKind::Choice(values)
                if !value.is_empty() && !values.iter().any(|s| s == value) =>
            {
                return false;
            }
            _ => {}
        }
        item.edit.clear();
        item.edit.insert_str(value);
        self.changed(i);
        true
    }
    fn changed(&mut self, i: usize) {
        let item = &self.items[i];
        self.state
            .changed(item.spec.id, item.edit.value() != item.spec.initial);
        self.check(i);
    }
    fn local_error(&self, i: usize) -> Option<&'static str> {
        let item = &self.items[i];
        let spec = &item.spec;
        let text = item.edit.value();
        if spec.required
            && (text.trim().is_empty() || matches!(spec.kind, FieldKind::Toggle) && text != "true")
        {
            return Some("Required");
        }
        if spec
            .matches
            .is_some_and(|other| self.value(other) != Some(text))
        {
            return Some("Values do not match");
        }
        match &spec.kind {
            FieldKind::Integer { min, max } if !text.is_empty() => {
                if !text
                    .parse::<i64>()
                    .is_ok_and(|n| (*min..=*max).contains(&n))
                {
                    return Some("Enter a whole number in range");
                }
            }
            FieldKind::Choice(values) if !text.is_empty() && !values.iter().any(|s| s == text) => {
                return Some("Choose an available option");
            }
            _ => {}
        }
        spec.validate.and_then(|f| f(text).err())
    }
    fn check(&mut self, i: usize) {
        let meta = &self.state.fields[i];
        if !meta.needs_validation() || meta.validating() {
            return;
        }
        let error = self.local_error(i);
        if error.is_some() || !self.items[i].spec.remote {
            let meta = &mut self.state.fields[i];
            meta.needs_validation = false;
            meta.error = error.map(std::borrow::Cow::Borrowed);
        }
    }
    /// Schedule the remote rule if local checks pass. Use
    /// `state().next_deadline()` to arm the next timer.
    pub fn schedule(&mut self, id: u64, deadline: Instant) -> bool {
        let Some(&i) = self.state.positions.get(&id) else {
            return false;
        };
        if !self.items[i].spec.remote {
            return false;
        }
        self.state.fields[i].invalidate();
        self.check(i);
        if self.state.fields[i].error.is_some() {
            return false;
        }
        self.state.schedule_validation(id, deadline)
    }
    /// Start one check ready at this instant.
    pub fn take_due(&mut self, now: Instant) -> Option<Validation> {
        self.state.take_due(now)
    }
    /// Complete one pending check. Old results are ignored.
    pub fn finish_validation(&mut self, job: &Validation, result: Result<(), String>) -> bool {
        self.state.finish_validation(job, result)
    }

    /// Focus a field on any step. Use this to follow an error summary.
    pub fn focus(&mut self, id: u64) -> bool {
        let Some(&i) = self.state.positions.get(&id) else {
            return false;
        };
        if let Some(old) = self.focused_index() {
            self.check(old);
        }
        self.step = self.items[i].spec.step;
        self.state.focus(id)
    }
    fn focused_index(&self) -> Option<usize> {
        self.state.positions.get(&self.state.focused()?).copied()
    }
    fn validate_range(&mut self, range: Range<usize>) -> Result<(), SubmitBlocked> {
        for i in range.clone() {
            self.check(i);
            self.state.fields[i].touched = true;
        }
        let fields = &self.state.fields[range];
        let failure = fields
            .iter()
            .find(|m| m.error.is_some())
            .map(|m| (m.id, SubmitBlocked::Invalid(m.id)))
            .or_else(|| {
                fields
                    .iter()
                    .find(|m| m.needs_validation)
                    .map(|m| (m.id, SubmitBlocked::Pending(m.id)))
            });
        if let Some((id, blocked)) = failure {
            self.focus(id);
            return Err(blocked);
        }
        Ok(())
    }
    /// Validate this step and move to the next. Returns false at the
    /// last step. A failed or pending check moves focus to the blocker.
    pub fn advance(&mut self) -> Result<bool, SubmitBlocked> {
        let range = self.visible();
        let next = range.end;
        self.validate_range(range)?;
        let Some(item) = self.items.get(next) else {
            return Ok(false);
        };
        Ok(self.focus(item.spec.id))
    }
    /// Return to the previous step without requiring validation.
    pub fn previous(&mut self) -> bool {
        let Some(i) = self.visible().start.checked_sub(1) else {
            return false;
        };
        let step = self.items[i].spec.step;
        let first = self.items.partition_point(|it| it.spec.step < step);
        self.focus(self.items[first].spec.id)
    }
    /// Run local checks on all steps before issuing a submission ticket.
    pub fn begin_submit(&mut self) -> Result<Submission, SubmitBlocked> {
        if self.state.submitting() {
            return Err(SubmitBlocked::Busy);
        }
        self.validate_range(0..self.items.len())?;
        let ticket = self.state.begin_submit()?;
        for item in &mut self.items {
            item.submitted.clear();
            item.submitted.push_str(item.edit.value());
        }
        Ok(ticket)
    }
    /// Accept one response. Reset returns to the last successfully saved
    /// snapshot. Any later edits still differ from that baseline.
    pub fn finish_submit(&mut self, ticket: &Submission, result: Result<(), String>) -> bool {
        if !self.state.finish_submit(ticket, result) {
            return false;
        }
        if self.state.submit_error().is_none() {
            for (meta, item) in self.state.fields.iter_mut().zip(&mut self.items) {
                std::mem::swap(&mut item.spec.initial, &mut item.submitted);
                meta.dirty = item.edit.value() != item.spec.initial;
            }
        }
        true
    }

    /// Tab and BackTab change fields. Enter advances or requests a save.
    /// Use Space for a toggle, Left and Right for a choice and Delete to
    /// clear a choice. Arrow keys also edit text normally.
    pub fn key(&mut self, key: KeyCode) -> FormAction {
        use KeyCode::*;
        let Some(i) = self.focused_index() else {
            return FormAction::Ignored;
        };
        let id = self.items[i].spec.id;
        let range = self.visible();
        match key {
            BackTab if i > range.start => {
                self.focus(self.items[i - 1].spec.id);
                return FormAction::Moved;
            }
            BackTab => {
                return if self.previous() {
                    FormAction::Step(self.step)
                } else {
                    FormAction::Ignored
                };
            }
            Tab if i + 1 < range.end => {
                self.focus(self.items[i + 1].spec.id);
                return FormAction::Moved;
            }
            Enter | Tab => {
                return match self.advance() {
                    Err(error) => FormAction::Blocked(error),
                    Ok(true) => FormAction::Step(self.step),
                    Ok(false) if key == Enter => FormAction::Submit,
                    Ok(false) => FormAction::Ignored,
                };
            }
            _ => {}
        }
        let item = &mut self.items[i];
        match &item.spec.kind {
            FieldKind::Toggle => {
                if key != Char(' ') {
                    return FormAction::Ignored;
                }
                let value = if item.edit.value() == "true" {
                    "false"
                } else {
                    "true"
                };
                item.edit.clear();
                item.edit.insert_str(value);
            }
            FieldKind::Choice(choices) => {
                let current = choices.iter().position(|s| s == item.edit.value());
                let next = match key {
                    Home => Some(0),
                    End => Some(choices.len() - 1),
                    Right | Down | Char(' ') => {
                        Some(current.map_or(0, |i| (i + 1) % choices.len()))
                    }
                    Left | Up => Some(
                        current
                            .and_then(|n| n.checked_sub(1))
                            .unwrap_or(choices.len() - 1),
                    ),
                    Delete | Backspace => None,
                    _ => return FormAction::Ignored,
                };
                let text = next.map_or("", |n| choices[n].as_str());
                if item.edit.value() == text {
                    return FormAction::Moved;
                }
                item.edit.clear();
                item.edit.insert_str(text);
            }
            _ => {
                if !item.edit.edit_key(key) {
                    return if matches!(key, Home | End | Left | Right) {
                        FormAction::Moved
                    } else {
                        FormAction::Ignored
                    };
                }
            }
        }
        self.changed(i);
        FormAction::Edited(id)
    }
}
#[cfg(test)]
mod tests;
