//! Repeatable form rows with independent local field IDs.
use super::{FieldSpec, FormAction, FormModel, SchemaError, Submission, SubmitBlocked, Validation};
use rstui_core::{KeyCode, RequestId};
use std::{collections::HashMap, fmt, time::Instant};

mod view;
pub use view::{ArrayHit, RepeatableForm};

/// Why a structural edit or submission could not proceed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayError {
    /// An ID is already in use, including an item retained for reset.
    Duplicate(u64),
    /// A field definition failed validation.
    Schema(u64, SchemaError),
    /// An item has invalid or pending fields. Its editor has focus.
    Blocked(u64, SubmitBlocked),
    /// A previous save is still in flight.
    Busy,
}

impl fmt::Display for ArrayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Duplicate(id) => write!(f, "duplicate form item {id}"),
            Self::Schema(id, error) => write!(f, "invalid schema for item {id} ({error})"),
            Self::Blocked(id, error) => write!(f, "cannot submit item {id} ({error})"),
            Self::Busy => f.write_str("already saving form items"),
        }
    }
}
impl std::error::Error for ArrayError {}

struct Row {
    label: String,
    form: FormModel,
    active: bool,
    saved: bool,
    ticket: Option<Submission>,
}

/// A list of independently editable [FormModel]s. Item IDs stay stable
/// through insertion and movement. Field IDs are scoped to an item. The
/// renderer borrows only the visible labels and the selected editor.
///
/// ```
/// use rstui_widgets::{FormArray, FieldKind, FieldSpec};
/// let mut rows = FormArray::new();
/// for id in [31, 32] {
///     rows.push(id, "Member", [FieldSpec::new(1,"Name",FieldKind::Text).required()])?;
/// }
/// rows.set(31, 1, "Iris");
/// rows.set(32, 1, "Kai");
/// rows.move_to(31, 1);
/// let save=rows.begin_submit()?;
/// let first=rows.items().next().unwrap();
/// assert_eq!(first.2.value(1),Some("Kai"));
/// assert!(rows.finish_submit(&save, Ok(())));
/// # Ok::<(),rstui_widgets::ArrayError>(())
/// ```
#[derive(Default)]
pub struct FormArray {
    rows: HashMap<u64, Row>,
    order: Vec<u64>,
    selected: usize,
    order_dirty: bool,
    dirty_items: usize,
    baseline: Vec<u64>,
    submitted: Vec<u64>,
    saving: Option<Submission>,
    error: Option<String>,
}

impl FormArray {
    /// Start an empty list. Use [Self::from_rows] to set the saved baseline.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Load saved rows in display order. Internally each item has its own
    /// form, so linked validation and wizard steps stay local to the row.
    pub fn from_rows<S: Into<String>, F: IntoIterator<Item = FieldSpec>>(
        rows: impl IntoIterator<Item = (u64, S, F)>,
    ) -> Result<Self, ArrayError> {
        let mut model = Self::new();
        let rows = rows.into_iter();
        let (count, _) = rows.size_hint();
        model.rows.reserve(count);
        model.order.reserve(count);
        model.baseline.reserve(count);
        model.submitted.reserve(count);
        for (id, label, fields) in rows {
            model.push(id, label, fields)?;
        }
        model.baseline.clone_from(&model.order);
        model.order_dirty = false;
        for row in model.rows.values_mut() {
            row.saved = true
        }
        Ok(model)
    }

    /// Number of live rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.order.len()
    }
    /// Whether there is an item to edit.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Live item IDs, in display and submission order.
    #[must_use]
    pub fn ids(&self) -> &[u64] {
        &self.order
    }
    /// Borrow the ID, label and editor for each live item in display order.
    pub fn items(&self) -> impl ExactSizeIterator<Item = (u64, &str, &FormModel)> {
        self.order.iter().map(|id| {
            let row = &self.rows[id];
            (*id, row.label.as_str(), &row.form)
        })
    }
    /// Borrow a live editor. Deleted items are inaccessible, including to
    /// late validation responses.
    #[must_use]
    pub fn item(&self, id: u64) -> Option<&FormModel> {
        self.rows.get(&id).filter(|r| r.active).map(|r| &r.form)
    }
    fn edit(&mut self, id: u64) -> Option<&mut FormModel> {
        self.rows
            .get_mut(&id)
            .filter(|r| r.active)
            .map(|r| &mut r.form)
    }
    /// ID of the current editor.
    #[must_use]
    pub fn selected(&self) -> Option<u64> {
        self.order.get(self.selected).copied()
    }
    /// Select a live item by index. Return false for an out-of-range index.
    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.len() {
            return false;
        }
        self.selected = index;
        true
    }
    // Navigation, pointer updates and dragging usually operate on the
    // current item. Avoid scanning the order for every step of a drag.
    fn index_of(&self, id: u64) -> Option<usize> {
        if self.selected() == Some(id) {
            Some(self.selected)
        } else {
            self.order.iter().position(|&key| key == id)
        }
    }

    /// Focus an item, optionally selecting one of its visible fields.
    pub fn focus(&mut self, id: u64, field: Option<u64>) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if let Some(field) = field {
            if !self.edit(id).is_some_and(|model| model.focus(field)) {
                return false;
            }
        }
        self.selected = i;
        true
    }

    /// Append a new item. The first item gets focus.
    pub fn push(
        &mut self,
        id: u64,
        label: impl Into<String>,
        fields: impl IntoIterator<Item = FieldSpec>,
    ) -> Result<(), ArrayError> {
        self.insert(self.len(), id, label, fields)
    }
    /// Insert before an index, clamping to the end. A failed insertion
    /// leaves data, ordering and focus unchanged.
    pub fn insert(
        &mut self,
        index: usize,
        id: u64,
        label: impl Into<String>,
        fields: impl IntoIterator<Item = FieldSpec>,
    ) -> Result<(), ArrayError> {
        if self.rows.contains_key(&id) {
            return Err(ArrayError::Duplicate(id));
        }
        let form = FormModel::new(fields).map_err(|e| ArrayError::Schema(id, e))?;
        let index = index.min(self.len());
        if !self.is_empty() && index <= self.selected {
            self.selected += 1;
        }
        self.rows.insert(
            id,
            Row {
                label: label.into(),
                form,
                active: true,
                saved: false,
                ticket: None,
            },
        );
        self.order.insert(index, id);
        self.order_dirty = true;
        // Both vectors can become the next write buffer after a swap.
        for buf in [&mut self.baseline, &mut self.submitted] {
            buf.reserve(self.order.len().saturating_sub(buf.len()));
        }
        Ok(())
    }
    /// Move an item to a final index, clamping to the end. Only IDs move.
    /// Focus and pending validation stay with the item.
    pub fn move_to(&mut self, id: u64, index: usize) -> bool {
        let Some(old) = self.index_of(id) else {
            return false;
        };
        let new = index.min(self.len() - 1);
        if new == old {
            return false;
        }
        if new > old {
            self.order[old..=new].rotate_left(1);
            if self.selected > old && self.selected <= new {
                self.selected -= 1;
            } else if self.selected == old {
                self.selected = new;
            }
        } else {
            self.order[new..=old].rotate_right(1);
            if self.selected >= new && self.selected < old {
                self.selected += 1;
            } else if self.selected == old {
                self.selected = new;
            }
        }
        // A move can undo a previous move. Only compare the whole
        // sequence when this item returned to its original position.
        self.order_dirty = self.baseline.get(new) != Some(&id) || self.order != self.baseline;
        true
    }
    /// Delete an item, selecting its successor or the previous last item.
    /// A saved item is retained for reset until a successful submission
    /// confirms the deletion. Until then its ID cannot be reused.
    pub fn remove(&mut self, id: u64) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        self.order.remove(i);
        self.order_dirty = self.order != self.baseline;
        if self.selected > i || self.selected == self.len() {
            self.selected = self.selected.saturating_sub(1);
        }
        let row = self.rows.get_mut(&id).unwrap();
        self.dirty_items -= usize::from(row.form.state.dirty());
        if row.saved || row.ticket.is_some() {
            row.active = false;
        } else {
            self.rows.remove(&id);
        }
        true
    }

    // A key event and a programmatic edit can both hide dirty fields or
    // restore a saved value. Count the resulting editor once either way.
    fn change<T>(&mut self, id: u64, apply: impl FnOnce(&mut FormModel) -> T) -> Option<T> {
        let model = self.edit(id)?;
        let before = model.state.dirty();
        let result = apply(model);
        let after = model.state.dirty();
        self.dirty_items = self.dirty_items - usize::from(before) + usize::from(after);
        Some(result)
    }

    /// Edit one field in a live row.
    pub fn set(&mut self, id: u64, field: u64, value: &str) -> bool {
        self.change(id, |form| form.set(field, value))
            .unwrap_or(false)
    }
    /// Page Up and Page Down switch rows. Remaining keys go to the
    /// selected form. On [FormAction::Submit] call [Self::begin_submit]
    /// to check every row before sending an update.
    pub fn key(&mut self, key: KeyCode) -> FormAction {
        let Some(id) = self.selected() else {
            return FormAction::Ignored;
        };
        let next = match key {
            KeyCode::PageUp => self.selected.saturating_sub(1),
            KeyCode::PageDown => (self.selected + 1).min(self.len() - 1),
            _ => return self.change(id, |form| form.key(key)).unwrap(),
        };
        if next == self.selected {
            return FormAction::Ignored;
        }
        self.selected = next;
        FormAction::Moved
    }
    /// Connect two local field IDs so editing the input invalidates the
    /// dependent field's check. External dependencies stay in the reducer.
    pub fn link(&mut self, id: u64, input: u64, dependent: u64) -> bool {
        self.edit(id)
            .is_some_and(|form| form.link(input, dependent))
    }
    /// Schedule a remote field check for one item.
    pub fn schedule(&mut self, id: u64, field: u64, deadline: Instant) -> bool {
        self.edit(id)
            .is_some_and(|form| form.schedule(field, deadline))
    }
    /// Take one due validation from the requested item. Include the item
    /// ID with the worker result as the same field can occur in many rows.
    pub fn take_due(&mut self, id: u64, now: Instant) -> Option<Validation> {
        self.edit(id)?.take_due(now)
    }
    /// Apply a remote check only to a live, unchanged field.
    pub fn finish_validation(
        &mut self,
        id: u64,
        job: &Validation,
        result: Result<(), String>,
    ) -> bool {
        self.edit(id)
            .is_some_and(|m| m.finish_validation(job, result))
    }
    /// Show a cross-item error and focus its field. The app owns the rule.
    pub fn reject(&mut self, id: u64, field: u64, message: &'static str) -> bool {
        self.edit(id).is_some_and(|m| m.reject(field, message)) && self.focus(id, None)
    }
    /// Check order and active values against the last save in constant time.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.order_dirty || self.dirty_items != 0
    }
    /// Whether a save is awaiting a response.
    #[must_use]
    pub fn submitting(&self) -> bool {
        self.saving.is_some()
    }
    /// Error from the last failed submission.
    #[must_use]
    pub fn submit_error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    /// Validate every row. Select the first blocked row in display order.
    pub fn validate(&mut self) -> Result<(), ArrayError> {
        let mut failure = None;
        for (i, &id) in self.order.iter().enumerate() {
            if let Err(e) = self.rows.get_mut(&id).unwrap().form.validate() {
                failure.get_or_insert((i, ArrayError::Blocked(id, e)));
            }
        }
        if let Some((i, e)) = failure {
            self.selected = i;
            Err(e)
        } else {
            Ok(())
        }
    }
    /// Validate all editors before starting a single save. Read [Self::items]
    /// immediately to encode the submitted order and values.
    pub fn begin_submit(&mut self) -> Result<Submission, ArrayError> {
        if self.submitting() {
            return Err(ArrayError::Busy);
        }
        self.validate()?;
        self.submitted.clone_from(&self.order);
        for id in &self.submitted {
            let row = self.rows.get_mut(id).unwrap();
            row.ticket = Some(row.form.begin_validated());
        }
        let ticket = Submission(RequestId::next());
        self.saving = Some(ticket.clone());
        self.error = None;
        Ok(ticket)
    }

    /// Only accept the matching response once. On success the saved
    /// baseline becomes the submitted version, preserving later edits,
    /// insertions, moves and deletions as unsaved changes.
    pub fn finish_submit(&mut self, ticket: &Submission, result: Result<(), String>) -> bool {
        if !self.saving.as_ref().is_some_and(|s| s.0 == ticket.0) {
            return false;
        }
        self.saving = None;
        self.error = result.err();
        let success = self.error.is_none();
        self.dirty_items = 0;
        self.rows.retain(|_, row| {
            if success {
                row.saved = row.ticket.is_some();
            }
            if let Some(child) = row.ticket.take() {
                if success {
                    let accepted = row.form.finish_submit(&child, Ok(()));
                    debug_assert!(accepted);
                } else {
                    // The error belongs to the whole list. Keep the prior
                    // baseline without cloning the error for each editor.
                    row.form.state.submitting = None;
                    row.form.state.edited_during_save = false;
                }
            }
            self.dirty_items += usize::from(row.active && row.form.state.dirty());
            row.active || row.saved
        });
        if success {
            std::mem::swap(&mut self.baseline, &mut self.submitted);
            self.order_dirty = self.order != self.baseline;
        }
        self.submitted.clear();
        true
    }

    /// Restore the last saved order and values. Discard unsaved additions
    /// and invalidate validation and submission tickets. This only resets
    /// the local state. It cannot stop a write already sent to a service.
    pub fn reset(&mut self) {
        let selected = self.selected();
        self.saving = None;
        self.error = None;
        self.order.clone_from(&self.baseline);
        self.order_dirty = false;
        self.dirty_items = 0;
        self.submitted.clear();
        self.rows.retain(|_, row| {
            if row.saved {
                row.active = true;
                row.ticket = None;
                row.form.reset();
            }
            row.saved
        });
        self.selected = selected
            .and_then(|id| self.order.iter().position(|v| *v == id))
            .unwrap_or(0);
    }
}
#[cfg(test)]
mod tests;
