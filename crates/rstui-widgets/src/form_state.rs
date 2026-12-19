//! Validation and submission for caller-owned, typed form data.
//!
//! ```
//! use rstui_widgets::FormState;
//! let mut fields = FormState::new();
//! fields.register(1, "Email");
//! fields.changed(1, true);
//! let job = fields.start_validation(1).unwrap();
//! // Carry job in a worker response. A later edit invalidates this response.
//! fields.finish_validation(&job, Err("Email is already used".into()));
//! assert!(fields.begin_submit().is_err());
//! assert_eq!(fields.first_error(), Some(1));
//! ```

use crate::Paragraph;
use rstui_core::RequestId;
use rstui_core::{Alignment, Buffer, Color, Modifier, Position, Rect, Style, Widget};
use std::collections::HashMap;
use std::{fmt, time::Instant};

/// State of a field. Keep the actual typed value in your model.
#[derive(Debug)]
pub struct FieldMeta {
    id: u64,
    label: String,
    group: Option<u64>,
    touched: bool,
    dirty: bool,
    error: Option<std::borrow::Cow<'static, str>>,
    validating: Option<RequestId>,
    due: Option<Instant>,
    needs_validation: bool,
    requires_check: bool,
    queued: bool,
    active: bool,
}
impl FieldMeta {
    /// Stable field ID independent of its current position.
    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }
    /// Accessible display name used by [`ErrorSummary`].
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }
    /// Optional group identifier, for example a repeatable row ID.
    #[must_use]
    pub fn group(&self) -> Option<u64> {
        self.group
    }
    /// Whether this field participates in navigation and submission.
    /// Inactive conditional fields retain their edits but have no live validation.
    #[must_use]
    pub fn active(&self) -> bool {
        self.active
    }
    /// The field has been blurred or submission attempted.
    #[must_use]
    pub fn touched(&self) -> bool {
        self.touched
    }
    /// The caller reports a difference from the last saved value.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.dirty
    }
    /// A validation response is pending.
    #[must_use]
    pub fn validating(&self) -> bool {
        self.validating.is_some() || self.due.is_some()
    }
    /// Validation was requested or a previously checked value changed.
    #[must_use]
    pub fn needs_validation(&self) -> bool {
        self.needs_validation
    }
    /// Most recent accepted validation failure.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    fn invalidate(&mut self) {
        self.validating = None;
        self.due = None;
        self.error = None;
        self.needs_validation = self.active && self.requires_check;
    }
    fn checked(&mut self, result: Result<(), String>) {
        self.requires_check = true;
        self.validating = None;
        self.due = None;
        self.needs_validation = false;
        self.error = result.err().map(std::borrow::Cow::Owned);
    }
}

/// Carry the validation ticket across an async request or a worker command.
#[derive(Debug, Clone)]
pub struct Validation {
    field: u64,
    identity: RequestId,
}
impl Validation {
    /// Field being checked.
    #[must_use]
    pub fn field(&self) -> u64 {
        self.field
    }
}

/// Corresponds to a single accepted submission.
#[derive(Debug, Clone)]
pub struct Submission(RequestId);

/// Why an attempted submission did not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitBlocked {
    /// Save already in progress.
    Busy,
    /// The field needs a check or its result has not arrived.
    Pending(u64),
    /// An accepted field error is present.
    Invalid(u64),
}
impl fmt::Display for SubmitBlocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("already submitting"),
            Self::Pending(id) => write!(f, "field {id} needs validation"),
            Self::Invalid(id) => write!(f, "field {id} has an error"),
        }
    }
}
impl std::error::Error for SubmitBlocked {}

/// Ordered fields, linked validation and a single pending submission.
/// IDs must be unique. Reordering fields preserves focus targets and
/// validation identities. Removing and recreating a field invalidates old jobs.
#[derive(Debug, Default)]
pub struct FormState {
    fields: Vec<FieldMeta>,
    positions: HashMap<u64, usize>,
    links: HashMap<u64, Vec<u64>>,
    affected: Vec<usize>,
    focus: Option<u64>,
    submitting: Option<Submission>,
    edited_during_save: bool,
    structure_dirty: bool,
    // Active fields only. Hidden drafts can reappear when a condition changes.
    dirty_active: usize,
    submit_error: Option<String>,
}

impl FormState {
    /// Start with an empty schema.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// Register an optional field. Use [`Self::require_validation`] for
    /// required checks before the first submission.
    pub fn register(&mut self, id: u64, label: impl Into<String>) -> bool {
        if self.field(id).is_some() {
            return false;
        }
        self.positions.insert(id, self.fields.len());
        self.focus.get_or_insert(id);
        self.fields.push(FieldMeta {
            id,
            label: label.into(),
            group: None,
            touched: false,
            dirty: false,
            error: None,
            validating: None,
            due: None,
            needs_validation: false,
            requires_check: false,
            queued: false,
            active: true,
        });
        self.was_edited();
        true
    }
    /// Add a field to a repeatable group. Unlike initial registration,
    /// this is a structural edit to the form.
    pub fn append(&mut self, group: u64, id: u64, label: impl Into<String>) -> bool {
        if !self.register(id, label) {
            return false;
        }
        self.fields.last_mut().expect("registered").group = Some(group);
        self.structure_dirty = true;
        true
    }
    /// Current display order.
    #[must_use]
    pub fn fields(&self) -> &[FieldMeta] {
        &self.fields
    }
    /// All fields in one repeatable group.
    pub fn group(&self, id: u64) -> impl Iterator<Item = &FieldMeta> {
        self.fields.iter().filter(move |f| f.group == Some(id))
    }
    /// Display position of a registered field in constant expected time.
    #[must_use]
    pub fn position(&self, id: u64) -> Option<usize> {
        self.positions.get(&id).copied()
    }
    /// Look up metadata by stable identity.
    #[must_use]
    pub fn field(&self, id: u64) -> Option<&FieldMeta> {
        self.fields.get(self.position(id)?)
    }
    fn field_mut(&mut self, id: u64) -> Option<&mut FieldMeta> {
        self.fields.get_mut(*self.positions.get(&id)?)
    }
    fn reindex_range(&mut self, range: std::ops::Range<usize>) {
        for i in range {
            *self
                .positions
                .get_mut(&self.fields[i].id)
                .expect("registered field") = i;
        }
    }
    fn was_edited(&mut self) {
        self.edited_during_save |= self.submitting.is_some();
        self.submit_error = None;
    }
    /// Move one field in display order. Links and tickets are preserved.
    pub fn move_to(&mut self, id: u64, position: usize) -> bool {
        let Some(i) = self.positions.get(&id).copied() else {
            return false;
        };
        let pos = position.min(self.fields.len() - 1);
        if pos == i {
            return false;
        }
        let field = self.fields.remove(i);
        self.fields.insert(pos, field);
        self.reindex_range(i.min(pos)..i.max(pos) + 1);
        self.was_edited();
        self.structure_dirty = true;
        true
    }
    /// Remove a field, invalidate dependents and drop its links.
    pub fn remove(&mut self, id: u64) -> bool {
        let Some(i) = self.positions.get(&id).copied() else {
            return false;
        };
        self.invalidate_linked(id);
        let removed = self.fields.remove(i);
        self.dirty_active -= usize::from(removed.active && removed.dirty);
        self.positions.remove(&id);
        self.reindex_range(i..self.fields.len());
        if self.focus == Some(id) {
            self.focus = self
                .fields
                .get(i)
                .or_else(|| self.fields.last())
                .map(FieldMeta::id);
        }
        self.links.remove(&id);
        self.links.retain(|_, edges| {
            edges.retain(|&target| target != id);
            !edges.is_empty()
        });
        self.structure_dirty = true;
        self.was_edited();
        true
    }
    /// Mark a field as requiring validation after any change.
    pub fn require_validation(&mut self, id: u64) -> bool {
        let Some(f) = self.field_mut(id) else {
            return false;
        };
        f.requires_check = true;
        f.invalidate();
        true
    }
    /// When `input` changes, require a fresh check of `dependent`.
    pub fn link(&mut self, input: u64, dependent: u64) -> bool {
        if input == dependent
            || self.field(input).is_none()
            || self
                .links
                .get(&input)
                .is_some_and(|v| v.contains(&dependent))
            || !self.require_validation(dependent)
        {
            return false;
        }
        // Invalidating one field can visit every linked record. Reserve
        // during schema changes so the first edit after linking is cheap.
        self.affected.reserve(self.fields.len());
        self.links.entry(input).or_default().push(dependent);
        true
    }
    fn invalidate_linked(&mut self, input: u64) {
        if self.links.contains_key(&input) {
            self.queue_dependents(self.positions[&input]);
            self.invalidate_queued();
        }
    }
    fn queue_dependents(&mut self, index: usize) {
        let field = &mut self.fields[index];
        if !field.queued {
            self.affected.push(index);
            field.queued = true;
        }
    }
    fn invalidate_queued(&mut self) {
        // Scan shared dependencies only once, even when a whole section
        // becomes hidden. The same work list clears the traversal marks.
        let mut next = 0;
        while next < self.affected.len() {
            let id = self.fields[self.affected[next]].id;
            next += 1;
            let Some(targets) = self.links.get(&id) else {
                continue;
            };
            for target in targets {
                let i = self.positions[target];
                let f = &mut self.fields[i];
                if !f.queued {
                    f.queued = true;
                    f.invalidate();
                    self.affected.push(i);
                }
            }
        }
        for index in self.affected.drain(..) {
            self.fields[index].queued = false;
        }
    }
    /// The currently focused field, if there are any fields.
    #[must_use]
    pub fn focused(&self) -> Option<u64> {
        self.focus
    }
    /// Focus an existing field by stable ID, touching the previous one.
    pub fn focus(&mut self, id: u64) -> bool {
        if self.field(id).is_none() {
            return false;
        }
        if let Some(old) = self.focus.replace(id) {
            if old != id {
                self.touch(old);
            }
        }
        true
    }
    /// Move focus in display order. Returns false at a boundary so focus
    /// can leave the form.
    pub fn move_focus(&mut self, by: isize) -> bool {
        let Some(i) = self.focus.and_then(|id| self.positions.get(&id).copied()) else {
            return false;
        };
        let Some(next) = i.checked_add_signed(by).and_then(|i| self.fields.get(i)) else {
            return false;
        };
        self.focus(next.id)
    }
    /// Move all fields with this group ID to a contiguous block starting
    /// at `position` in the resulting field order. Retain tickets and focus.
    pub fn move_group(&mut self, group: u64, position: usize) -> bool {
        let selected = |f: &FieldMeta| f.group == Some(group);
        let Some(first) = self.fields.iter().position(selected) else {
            return false;
        };
        let last = self
            .fields
            .iter()
            .rposition(selected)
            .expect("selected field");
        let n = self.fields[first..=last]
            .iter()
            .filter(|f| selected(f))
            .count();
        let at = position.min(self.fields.len() - n);
        if last - first + 1 == n {
            // A contiguous record moves with one rotation. Most form
            // builders take this path and only moved positions change.
            if first == at {
                return false;
            }
            let range = first.min(at)..first.max(at) + n;
            if at < first {
                self.fields[range.clone()].rotate_right(n);
            } else {
                self.fields[range.clone()].rotate_left(n);
            }
            self.reindex_range(range);
        } else {
            // An earlier per-field move may have split the record. Store
            // each destination directly in the existing ID index, then
            // apply the permutation in place. Preserve both relative orders.
            let range = first.min(at)..(last + 1).max(at + n);
            let mut target = at;
            let mut other = range.start;
            for field in &self.fields[range.clone()] {
                let slot = self.positions.get_mut(&field.id).expect("registered field");
                if selected(field) {
                    *slot = target;
                    target += 1;
                } else {
                    if other == at {
                        other += n;
                    }
                    *slot = other;
                    other += 1;
                }
            }
            for i in range {
                loop {
                    let destination = self.positions[&self.fields[i].id];
                    if i == destination {
                        break;
                    }
                    self.fields.swap(i, destination);
                }
            }
        }
        self.structure_dirty = true;
        self.was_edited();
        true
    }
    /// Remove a repeated group, moving focus to a surviving neighbour.
    /// Pending checks reached from several removed fields are invalidated
    /// in one traversal, including chains through other removed fields.
    pub fn remove_group(&mut self, group: u64) -> usize {
        let Some(first) = self.fields.iter().position(|f| f.group == Some(group)) else {
            return 0;
        };
        if !self.links.is_empty() {
            for i in first..self.fields.len() {
                let f = &self.fields[i];
                if f.group == Some(group) && self.links.contains_key(&f.id) {
                    self.queue_dependents(i);
                }
            }
            self.invalidate_queued();
        }
        let before = self.fields.len();
        let mut focus_at = None;
        let mut kept = 0;
        self.fields.retain(|field| {
            if field.group != Some(group) {
                kept += 1;
                true
            } else {
                if self.focus == Some(field.id) {
                    focus_at = Some(kept);
                }
                self.dirty_active -= usize::from(field.active && field.dirty);
                self.positions.remove(&field.id);
                false
            }
        });
        self.reindex_range(first..kept);
        if let Some(i) = focus_at {
            self.focus = self
                .fields
                .get(i)
                .or_else(|| self.fields.last())
                .map(FieldMeta::id);
        }
        self.links.retain(|source, edges| {
            if !self.positions.contains_key(source) {
                return false;
            }
            edges.retain(|id| self.positions.contains_key(id));
            !edges.is_empty()
        });
        self.structure_dirty = true;
        self.was_edited();
        before - kept
    }
    /// Record a value edit. Pass whether it differs from the saved value.
    /// This invalidates outstanding checks for this field and all reachable dependents.
    pub fn changed(&mut self, id: u64, dirty: bool) -> bool {
        let Some(i) = self.position(id) else {
            return false;
        };
        let f = &mut self.fields[i];
        if f.active {
            self.dirty_active = self.dirty_active - usize::from(f.dirty) + usize::from(dirty);
        }
        f.dirty = dirty;
        f.invalidate();
        self.invalidate_linked(id);
        self.was_edited();
        true
    }
    /// Reveal feedback after leaving a field.
    pub fn touch(&mut self, id: u64) {
        if let Some(f) = self.field_mut(id) {
            f.touched = true
        }
    }
    /// Apply synchronous validation, superseding any earlier job.
    pub fn validate(&mut self, id: u64, result: Result<(), String>) -> bool {
        let Some(f) = self.field_mut(id) else {
            return false;
        };
        f.checked(result);
        true
    }
    /// Replace this field's pending or active check with a deadline.
    /// Subsequent edits cancel it. Dispatch jobs returned by [`Self::take_due`].
    pub fn schedule_validation(&mut self, id: u64, deadline: Instant) -> bool {
        let Some(f) = self.field_mut(id) else {
            return false;
        };
        f.requires_check = true;
        f.invalidate();
        f.due = Some(deadline);
        true
    }
    /// Earliest pending check, suitable for scheduling a single timer.
    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.fields.iter().filter_map(|f| f.due).min()
    }
    /// Start one scheduled check. Call until no more jobs are ready.
    pub fn take_due(&mut self, now: Instant) -> Option<Validation> {
        let id = self
            .fields
            .iter()
            .find(|f| f.due.is_some_and(|t| t <= now))?
            .id;
        self.start_validation(id)
    }
    /// Cancel an outstanding request and keep the field pending revalidation.
    pub fn cancel_validation(&mut self, id: u64) -> bool {
        let Some(f) = self.field_mut(id).filter(|f| f.validating()) else {
            return false;
        };
        f.invalidate();
        true
    }
    /// Start a new check for this version of the field.
    pub fn start_validation(&mut self, id: u64) -> Option<Validation> {
        let f = self.field_mut(id)?;
        let identity = RequestId::next();
        f.requires_check = true;
        f.needs_validation = true;
        f.validating = Some(identity);
        f.due = None;
        f.error = None;
        Some(Validation {
            field: id,
            identity,
        })
    }
    /// Ignore stale, duplicated and removed-field responses.
    pub fn finish_validation(&mut self, job: &Validation, result: Result<(), String>) -> bool {
        let Some(f) = self.field_mut(job.field) else {
            return false;
        };
        if !f
            .validating
            .as_ref()
            .is_some_and(|token| *token == job.identity)
        {
            return false;
        }
        f.checked(result);
        true
    }
    /// First failing ID in the current order, suitable for focus routing.
    #[must_use]
    pub fn first_error(&self) -> Option<u64> {
        self.fields.iter().find(|f| f.error.is_some()).map(|f| f.id)
    }
    /// Whether an active value or the order of the form differs from its saved state.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.structure_dirty || self.dirty_active != 0
    }
    /// Whether a submission is in flight.
    #[must_use]
    pub fn submitting(&self) -> bool {
        self.submitting.is_some()
    }
    /// Last accepted save error.
    #[must_use]
    pub fn submit_error(&self) -> Option<&str> {
        self.submit_error.as_deref()
    }
    /// Inspect eligibility without marking any fields touched.
    pub fn ready(&self) -> Result<(), SubmitBlocked> {
        if self.submitting() {
            return Err(SubmitBlocked::Busy);
        }
        if let Some(id) = self.first_error() {
            return Err(SubmitBlocked::Invalid(id));
        }
        if let Some(field) = self.fields.iter().find(|f| f.needs_validation) {
            return Err(SubmitBlocked::Pending(field.id));
        }
        Ok(())
    }
    /// Forget pending work, errors and edit flags. Keep the registered
    /// structure and links. Restore actual values in the owning model.
    pub fn reset(&mut self) {
        self.submitting = None;
        self.edited_during_save = false;
        self.mark_clean();
        self.focus = self.fields.first().map(FieldMeta::id);
        for f in &mut self.fields {
            f.touched = false;
            f.invalidate();
        }
    }
    /// Reveal all feedback. Reject pending or invalid input and concurrent saves.
    pub fn begin_submit(&mut self) -> Result<Submission, SubmitBlocked> {
        if self.submitting() {
            return Err(SubmitBlocked::Busy);
        }
        for f in &mut self.fields {
            f.touched = f.active;
        }
        self.ready()?;
        Ok(self.start_submission())
    }
    // Both callers have rejected concurrent saves, checked every active
    // field and revealed all feedback.
    fn start_submission(&mut self) -> Submission {
        let ticket = Submission(RequestId::next());
        self.submitting = Some(ticket.clone());
        self.edited_during_save = false;
        self.submit_error = None;
        ticket
    }
    /// Accept a write result once. Edits made during the write stay dirty.
    pub fn finish_submit(&mut self, job: &Submission, result: Result<(), String>) -> bool {
        if !self.submitting.as_ref().is_some_and(|s| s.0 == job.0) {
            return false;
        }
        self.submitting = None;
        self.submit_error = result.err();
        if self.submit_error.is_none() && !self.edited_during_save {
            self.mark_clean();
        }
        true
    }
    /// Establish the current values and structure as the saved baseline.
    pub fn mark_clean(&mut self) {
        self.structure_dirty = false;
        self.dirty_active = 0;
        self.submit_error = None;
        for f in &mut self.fields {
            f.dirty = false;
        }
    }
}

/// Inline error, checking state or normal hint on one row.
#[derive(Debug, Clone, Copy)]
pub struct FieldFeedback<'a> {
    field: &'a FieldMeta,
    hint: &'a str,
}
impl<'a> FieldFeedback<'a> {
    /// Errors become visible after touch or an attempted submission.
    #[must_use]
    pub fn new(field: &'a FieldMeta) -> Self {
        Self { field, hint: "" }
    }
    /// Ordinary help text when no validation message is visible.
    #[must_use]
    pub fn hint(mut self, text: &'a str) -> Self {
        self.hint = text;
        self
    }
}
impl Widget for FieldFeedback<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let text = if self.field.validating() {
            ("Checking…", Style::new().fg(Color::Yellow))
        } else if let Some(error) = self.field.error().filter(|_| self.field.touched()) {
            (error, Style::new().fg(Color::Red))
        } else {
            (self.hint, Style::new().add_modifier(Modifier::DIM))
        };
        Paragraph::render_runs(std::iter::once(text), Alignment::Left, None, area, buf);
    }
}

/// Focusable list of accepted field errors in current form order.
#[derive(Debug, Clone, Copy)]
pub struct ErrorSummary<'a> {
    form: &'a FormState,
    offset: usize,
    active: Option<u64>,
}
impl<'a> ErrorSummary<'a> {
    /// List errors including untouched fields, for example after submission.
    #[must_use]
    pub fn new(form: &'a FormState) -> Self {
        Self {
            form,
            offset: 0,
            active: None,
        }
    }
    /// Set the first displayed error index and active field ID.
    #[must_use]
    pub fn window(mut self, offset: usize, active: Option<u64>) -> Self {
        self.offset = offset;
        self.active = active;
        self
    }
    fn entries(self) -> impl Iterator<Item = (&'a FieldMeta, &'a str)> {
        self.form
            .fields
            .iter()
            .filter_map(|f| Some((f, f.error()?)))
            .skip(self.offset)
    }
    /// Route the chosen error to its field by stable ID.
    #[must_use]
    pub fn hit(self, area: Rect, pos: Position) -> Option<u64> {
        if !area.contains(pos) {
            return None;
        }
        Some(self.entries().nth(usize::from(pos.y - area.y))?.0.id)
    }
}
impl Widget for ErrorSummary<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        for (y, (field, error)) in (area.y..area.bottom()).zip(self.entries()) {
            let mut style = Style::new().fg(Color::Red);
            if self.active == Some(field.id) {
                style = style.add_modifier(Modifier::REVERSED)
            }
            let label = style.add_modifier(Modifier::BOLD);
            let rect = Rect::new(area.x, y, area.width, 1);
            Paragraph::render_runs(
                [(field.label(), label), ("  ", style), (error, style)].into_iter(),
                Alignment::Left,
                None,
                rect,
                buf,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cross_field_and_repeated_field_validation_follows_id() {
        let mut f = FormState::new();
        f.register(4, "Server");
        f.append(2, 1, "User");
        f.append(2, 2, "Role");
        f.mark_clean();
        assert!(f.link(1, 2));
        assert!(matches!(f.begin_submit(), Err(SubmitBlocked::Pending(2))));
        let old = f.start_validation(2).unwrap();
        f.changed(1, true);
        assert!(!f.finish_validation(&old, Ok(())));
        let next = f.start_validation(2).unwrap();
        f.move_to(2, 0);
        assert!(f.finish_validation(&next, Err("Unavailable".into())));
        assert_eq!(f.group(2).next().unwrap().id(), 2);
        assert!(matches!(f.begin_submit(), Err(SubmitBlocked::Invalid(2))));
        assert_eq!(
            ErrorSummary::new(&f).hit(Rect::new(1, 1, 10, 3), Position::new(3, 1)),
            Some(2)
        );
        let late = f.start_validation(2).unwrap();
        assert!(f.remove(2));
        f.register(2, "Different field");
        assert!(!f.finish_validation(&late, Err("stale".into())));
        assert_eq!(f.first_error(), None);
    }

    #[test]
    fn edits_during_save_and_errors_cannot_clear_dirty_fields() {
        let mut f = FormState::new();
        f.register(1, "User");
        f.changed(1, true);
        let job = f.begin_submit().unwrap();
        assert!(matches!(f.begin_submit(), Err(SubmitBlocked::Busy)));
        f.changed(1, true);
        assert!(f.finish_submit(&job, Ok(())));
        assert!(f.dirty());
        let newer = f.begin_submit().unwrap();
        assert!(!f.finish_submit(&job, Ok(())));
        assert!(f.finish_submit(&newer, Err("offline".into())));
        assert_eq!(f.submit_error(), Some("offline"));
        assert!(f.dirty());
        let retry = f.begin_submit().unwrap();
        assert!(f.finish_submit(&retry, Ok(())));
        assert!(!f.dirty() && !f.submitting());
    }
}

#[cfg(test)]
mod interactions;

mod schema;
pub use schema::{
    ArrayError, ArrayHit, FieldKind, FieldPlacement, FieldSpec, FormAction, FormArray, FormModel,
    GeneratedForm, RepeatableForm, SchemaError,
};
