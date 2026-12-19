//! Review requests for several runs without mixing up their owners. The
//! queue is chronological. User intents include the request identity so
//! dismissing one item cannot accidentally approve the next one.
use crate::action_row::{Actions, Button};
use crate::{Confirmation, ConfirmationIntent, ToolState, ToolUiPart};
use rstui_core::{Buffer, Color, KeyCode, Modifier, Position, Rect, RequestId, Style, Widget};
use rstui_widgets::{FormModel, GeneratedForm, Link, Submission, SubmitBlocked};
use std::collections::{HashMap, HashSet, VecDeque};

/// Reviewable objects. Displaying a sign-in link never opens it.
pub enum PendingTask {
    /// A tool awaiting an explicit choice.
    Approval(ToolUiPart),
    /// A form with its own validation and submission state.
    Form {
        /// Short summary for the list.
        title: String,
        /// Editable answers.
        model: Box<FormModel>,
    },
    /// Sign-in target for a host that supports it.
    SignIn(Link<'static>),
}

impl PendingTask {
    /// Short description without tool inputs, form values or link destination.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Approval(tool) => &tool.tool_name,
            Self::Form { title, .. } => title,
            Self::SignIn(link) => &link.label,
        }
    }
    /// Request kind without any application-supplied text.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Approval(_) => "Approval",
            Self::Form { .. } => "Form",
            Self::SignIn(_) => "Sign in",
        }
    }
}

/// A single actionable request. The queue owns its model until completion.
pub struct PendingItem {
    /// Unique request, independent of the task's position.
    pub id: RequestId,
    /// Worker that created the request.
    pub owner: RequestId,
    /// Reason for the interruption.
    pub task: PendingTask,
}

/// Only the host sends answers or follows links after checking the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingIntent {
    /// Select this row if it still contains the same item.
    Select {
        /// Chronological queue index.
        row: usize,
        /// Item visible there when the action was taken.
        id: RequestId,
    },
    /// Explicit tool approval or denial.
    Decide(RequestId, ConfirmationIntent),
    /// Focus an input by stable field ID.
    Focus(RequestId, u64),
    /// Check a form before submitting it.
    Submit(RequestId),
    /// Request host review of a sign-in target.
    SignIn(RequestId),
}

/// Non-idempotent answers leave the queue once. This type is deliberately
/// not printable as it includes the original tool arguments.
pub struct ToolDecision {
    /// Worker to notify.
    pub owner: RequestId,
    /// Original call, now in the responded state.
    pub tool: ToolUiPart,
    /// Approval or denial.
    pub decision: ConfirmationIntent,
}

/// Chronological interrupts for several concurrent workers. Use the
/// worker ID from [`crate::RunState::current`]. On cancellation, disconnect
/// or completion, call [`Self::cancel_run`] before accepting further input.
#[derive(Default)]
pub struct PendingQueue {
    items: VecDeque<PendingItem>,
    approvals: HashMap<RequestId, HashSet<String>>,
    selected: usize,
}

impl PendingQueue {
    /// Append an item. Invalid approval states and duplicate outstanding
    /// tool call IDs on the same worker are rejected.
    #[must_use]
    pub fn push(&mut self, owner: RequestId, task: PendingTask) -> Option<RequestId> {
        if let PendingTask::Approval(tool) = &task {
            if tool.state != ToolState::ApprovalRequested || tool.tool_call_id.is_empty() {
                return None;
            }
            // Index only approvals. Sign-in and form requests need no secondary storage.
            let ids = self.approvals.entry(owner).or_default();
            if ids.contains(&tool.tool_call_id) {
                return None;
            }
            ids.insert(tool.tool_call_id.clone());
        }
        let id = RequestId::next();
        self.items.push_back(PendingItem { id, owner, task });
        Some(id)
    }
    /// Number of outstanding requests.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }
    /// No outstanding requests.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    /// Item at a queue index.
    #[must_use]
    pub fn item(&self, index: usize) -> Option<&PendingItem> {
        self.items.get(index)
    }
    /// Current index for a process-local request number. Can be used
    /// to restore a selection after cancellations. An answer still needs
    /// the exact [`RequestId`] and worker associated with the request.
    #[must_use]
    pub fn position(&self, number: u64) -> Option<usize> {
        // Tickets are issued by push in strictly increasing order.
        // Fulfillment and cancellation preserve the order of survivors.
        self.items
            .binary_search_by_key(&number, |item| item.id.get())
            .ok()
    }
    /// Current item.
    #[must_use]
    pub fn selected(&self) -> Option<&PendingItem> {
        self.item(self.selected)
    }
    /// Select only if this row still has the ticket seen by the user.
    pub fn select(&mut self, row: usize, id: RequestId) -> bool {
        if self.item(row).is_some_and(|item| item.id == id) {
            self.selected = row;
            true
        } else {
            false
        }
    }
    /// Discard every outstanding request for a cancelled or replaced worker.
    pub fn cancel_run(&mut self, owner: RequestId) -> usize {
        self.approvals.remove(&owner);
        let before = self.len();
        let selected = self.selected;
        let mut removed_before = 0;
        let mut i = 0;
        self.items.retain(|item| {
            let keep = item.owner != owner;
            if !keep && i < selected {
                removed_before += 1;
            }
            i += 1;
            keep
        });
        self.selected = (selected - removed_before).min(self.len().saturating_sub(1));
        before - self.len()
    }

    fn take(&mut self, index: usize) -> Option<PendingItem> {
        let item = self.items.remove(index)?;
        if let PendingTask::Approval(tool) = &item.task {
            if let Some(ids) = self.approvals.get_mut(&item.owner) {
                ids.remove(&tool.tool_call_id);
                if ids.is_empty() {
                    self.approvals.remove(&item.owner);
                }
            }
        }
        if index < self.selected || self.selected == self.len() {
            self.selected = self.selected.saturating_sub(1);
        }
        Some(item)
    }

    /// Consume the selected approval once. Nothing happens on a stale
    /// click or if the selected item requires a different kind of reply.
    #[must_use]
    pub fn decide(&mut self, id: RequestId, decision: ConfirmationIntent) -> Option<ToolDecision> {
        let item = self.selected()?;
        if item.id != id || !matches!(item.task, PendingTask::Approval(_)) {
            return None;
        }
        let item = self.take(self.selected)?;
        let PendingTask::Approval(mut tool) = item.task else {
            unreachable!()
        };
        tool.state = ToolState::ApprovalResponded;
        Some(ToolDecision {
            owner: item.owner,
            tool,
            decision,
        })
    }
    /// Borrow the selected form to route edits or collect validated values.
    pub fn form_mut(&mut self, id: RequestId) -> Option<&mut FormModel> {
        let item = self
            .items
            .get_mut(self.selected)
            .filter(|item| item.id == id)?;
        match &mut item.task {
            PendingTask::Form { model, .. } => Some(model),
            _ => None,
        }
    }
    /// Begin one validated submission. A stale click yields `Ok(None)`.
    ///
    /// # Errors
    /// Returns the validation or in-flight constraint from the form.
    pub fn submit(&mut self, id: RequestId) -> Result<Option<Submission>, SubmitBlocked> {
        self.form_mut(id).map(FormModel::begin_submit).transpose()
    }
    /// Consume a successful answer or leave the failed form editable.
    /// Replies can arrive after selection moves to another row.
    pub fn finish_submit(
        &mut self,
        id: RequestId,
        ticket: &Submission,
        result: Result<(), String>,
    ) -> bool {
        let Some(i) = self.position(id.get()) else {
            return false;
        };
        let PendingTask::Form { model, .. } = &mut self.items[i].task else {
            return false;
        };
        let ok = result.is_ok();
        if !model.finish_submit(ticket, result) {
            return false;
        }
        if ok {
            self.take(i);
        }
        true
    }
    /// Inspect the destination before the host decides whether to open it.
    /// This borrows the link and does not complete the request.
    #[must_use]
    pub fn sign_in(&self, id: RequestId) -> Option<&Link<'static>> {
        let item = self.selected().filter(|item| item.id == id)?;
        match &item.task {
            PendingTask::SignIn(link) => Some(link),
            _ => None,
        }
    }
    /// Remove a sign-in request only after the host has confirmed completion.
    pub fn signed_in(&mut self, id: RequestId) -> bool {
        let Some(i) = self.position(id.get()) else {
            return false;
        };
        if !matches!(self.items[i].task, PendingTask::SignIn(_)) {
            return false;
        }
        self.take(i);
        true
    }
}

#[derive(Clone, Copy)]
enum Review {
    Submit,
    SignIn,
}
impl Button for Review {
    fn label(self) -> &'static str {
        match self {
            Self::Submit => "Submit",
            Self::SignIn => "Sign in",
        }
    }
}

fn form_area(area: Rect) -> (Rect, Rect) {
    let controls = if area.height > 1 { 1 } else { 0 };
    let form = Rect::new(area.x, area.y, area.width, area.height - controls);
    (form, Rect::new(area.x, form.bottom(), area.width, controls))
}

/// A chronological inbox of actions and an optional review pane. The
/// selected request stays visible after resizes and cancellations.
#[derive(Clone, Copy)]
pub struct PendingActions<'a> {
    queue: &'a PendingQueue,
    offset: usize,
    detail: u16,
    style: Style,
    active: Style,
}

impl<'a> PendingActions<'a> {
    /// Show the queue and up to five rows of detail.
    pub fn new(queue: &'a PendingQueue) -> Self {
        Self {
            queue,
            offset: 0,
            detail: 5,
            style: Style::new(),
            active: Style::new().add_modifier(Modifier::REVERSED),
        }
    }
    /// Maximum detail height. Set to zero for a list-only pane.
    #[must_use]
    pub fn detail_rows(mut self, rows: u16) -> Self {
        self.detail = rows;
        self
    }
    /// Preferred first visible item, adjusted to keep selection in view.
    #[must_use]
    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = offset;
        self
    }
    /// Base style and selected row patch.
    #[must_use]
    pub fn styles(mut self, normal: Style, selected: Style) -> Self {
        self.style = normal;
        self.active = selected;
        self
    }
    /// First visible row, list area and detail area, in that order.
    #[must_use]
    pub fn layout(&self, area: Rect) -> (usize, Rect, Rect) {
        let limit = match self.queue.selected().map(|r| &r.task) {
            Some(PendingTask::Approval(_)) => 2,
            Some(PendingTask::SignIn(_)) => 1,
            Some(PendingTask::Form { .. }) => self.detail,
            None => 0,
        };
        let detail = self.detail.min(limit).min(area.height.saturating_sub(1));
        let n = usize::from(area.height - detail).min(self.queue.len());
        let first = self
            .offset
            .min(self.queue.len().saturating_sub(n))
            .min(self.queue.selected)
            .max(self.queue.selected.saturating_sub(n.saturating_sub(1)));
        let list = Rect::new(area.x, area.y, area.width, n as u16);
        (
            first,
            list,
            Rect::new(area.x, list.bottom(), area.width, detail),
        )
    }
    /// Navigation changes selection only. Explicit actions in the review
    /// pane are separate. Route input to the selected form when editing it.
    #[must_use]
    pub fn key(&self, key: KeyCode, area: Rect) -> Option<PendingIntent> {
        let current = self.queue.selected;
        let last = self.queue.len().checked_sub(1)?;
        let page = usize::from(self.layout(area).1.height).max(1);
        let row = match key {
            KeyCode::Up => current.saturating_sub(1),
            KeyCode::Down => current.saturating_add(1).min(last),
            KeyCode::PageUp => current.saturating_sub(page),
            KeyCode::PageDown => current.saturating_add(page).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            _ => return None,
        };
        Some(PendingIntent::Select {
            row,
            id: self.queue.item(row)?.id,
        })
    }
    /// Optional review shortcuts. Only route these while the inbox has
    /// focus. A tool requires both buttons to be visible before Y or N
    /// can answer. Enter requests a visible sign-in target and never approves.
    #[must_use]
    pub fn action_key(&self, key: KeyCode, area: Rect) -> Option<PendingIntent> {
        let item = self.queue.selected()?;
        let body = self.layout(area).2;
        match (&item.task, key) {
            (PendingTask::Approval(_), KeyCode::Char(c @ ('y' | 'n')))
                if Confirmation::actions_fit(body) =>
            {
                Some(PendingIntent::Decide(
                    item.id,
                    if c == 'y' {
                        ConfirmationIntent::Approve
                    } else {
                        ConfirmationIntent::Deny
                    },
                ))
            }
            (PendingTask::SignIn(_), KeyCode::Enter) if !body.is_empty() => {
                let actions = Actions::new(body, [Some(Review::SignIn)]);
                actions
                    .at(Position::new(body.right() - 1, body.y))
                    .map(|_| PendingIntent::SignIn(item.id))
            }
            _ => None,
        }
    }

    /// Resolve a row or enabled control. Recheck the ID before acting.
    #[must_use]
    pub fn intent_at(&self, pos: Position, area: Rect) -> Option<PendingIntent> {
        let (first, list, body) = self.layout(area);
        if list.contains(pos) {
            let row = first + usize::from(pos.y - list.y);
            return Some(PendingIntent::Select {
                row,
                id: self.queue.item(row)?.id,
            });
        }
        if !body.contains(pos) {
            return None;
        }
        let item = self.queue.selected()?;
        match &item.task {
            PendingTask::Approval(tool) => {
                if !Confirmation::actions_fit(body) {
                    return None;
                }
                Confirmation::new(tool, None)
                    .intent_at(pos, body)
                    .map(|choice| PendingIntent::Decide(item.id, choice))
            }
            PendingTask::Form { model, .. } => {
                let (form, buttons) = form_area(body);
                if model.state().submitting() {
                    return None;
                }
                if Actions::new(buttons, [Some(Review::Submit)])
                    .at(pos)
                    .is_some()
                {
                    return Some(PendingIntent::Submit(item.id));
                }
                GeneratedForm::new(model)
                    .compact(form.height == 1)
                    .hit_test(form, pos)
                    .map(|field| PendingIntent::Focus(item.id, field))
            }
            PendingTask::SignIn(_) => Actions::new(body, [Some(Review::SignIn)])
                .at(pos)
                .map(|_| PendingIntent::SignIn(item.id)),
        }
    }
}

impl Widget for PendingActions<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let (first, list, body) = self.layout(area);
        buf.set_style(area, self.style);
        for dy in 0..list.height {
            let i = first + usize::from(dy);
            let item = &self.queue.items[i];
            let row = Rect::new(area.x, area.y + dy, area.width, 1);
            let style = if i == self.queue.selected {
                buf.set_style(row, self.active);
                self.style.patch(self.active)
            } else {
                self.style
            };
            buf.set_fmt(
                row.position(),
                row.width,
                format_args!("{:<9}  {}", item.task.kind(), item.task.label()),
                style,
            );
        }
        if body.is_empty() {
            return;
        }
        let Some(item) = self.queue.selected() else {
            return;
        };
        match &item.task {
            PendingTask::Approval(tool) => {
                let height = if Confirmation::actions_fit(body) {
                    2
                } else {
                    1
                };
                Confirmation::new(tool, None)
                    .style(self.style)
                    .render(Rect::new(body.x, body.y, body.width, height), buf);
            }
            PendingTask::Form { model, .. } => {
                let (form, buttons) = form_area(body);
                GeneratedForm::new(model)
                    .compact(form.height == 1)
                    .render(form, buf);
                if !buttons.is_empty() {
                    if model.state().submitting() {
                        buf.set_fmt(
                            buttons.position(),
                            buttons.width,
                            format_args!("Sending…"),
                            self.style,
                        );
                    } else {
                        let actions = Actions::new(buttons, [Some(Review::Submit)]);
                        if let Some(error) = model.state().submit_error() {
                            buf.set_fmt(
                                actions.body.position(),
                                actions.body.width,
                                format_args!("{error}"),
                                self.style.fg(Color::Red),
                            );
                        }
                        actions.paint(buf, self.style);
                    }
                }
            }
            PendingTask::SignIn(link) => {
                let actions = Actions::new(body, [Some(Review::SignIn)]);
                buf.set_fmt(
                    actions.body.position(),
                    actions.body.width,
                    format_args!("{}", link.label),
                    self.style
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::UNDERLINED),
                );
                actions.paint(buf, self.style);
            }
        }
    }
}
