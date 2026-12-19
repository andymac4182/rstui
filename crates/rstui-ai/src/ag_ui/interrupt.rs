//! Bound and generic [AG-UI interruptions](https://docs.ag-ui.com/concepts/interrupts).
use super::{Error, transcript::Log, wire::required};
use crate::{ConfirmationIntent, PendingQueue, PendingTask, ToolState};
use jiff::Timestamp;
use rstui_core::RequestId;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

// Keep the wire grammar limited to RFC 3339. Jiff also accepts basic
// dates, shorter times and zone annotations from Temporal.
fn expiration(value: &str) -> Result<Timestamp, Error> {
    let bytes = value.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(Error::Malformed);
    }
    let mut rest = &bytes[19..];
    if let [b'.', digits @ ..] = rest {
        let fraction = digits.iter().take_while(|c| c.is_ascii_digit()).count();
        if fraction == 0 {
            return Err(Error::Malformed);
        }
        rest = &digits[fraction..];
    }
    if !matches!(rest, [b'z' | b'Z'] | [b'+' | b'-', _, _, b':', _, _]) {
        return Err(Error::Malformed);
    }
    value.parse().map_err(|_| Error::Malformed)
}

/// A request is scoped to the paused run, including when a later
/// interrupt reuses the same server id.
#[derive(Debug)]
pub struct Interrupt {
    ticket: RequestId,
    descriptor: Value,
    deadline: Option<Timestamp>,
}

impl Interrupt {
    /// Local identity used by [Reply] and the approval queue.
    #[must_use]
    pub fn ticket(&self) -> RequestId {
        self.ticket
    }
    /// Wire correlation id.
    #[must_use]
    pub fn id(&self) -> &str {
        self.descriptor["id"].as_str().unwrap_or_default()
    }
    /// Wire routing hint.
    #[must_use]
    pub fn reason(&self) -> &str {
        self.descriptor["reason"].as_str().unwrap_or_default()
    }
    /// Tool id, when the interrupt is a tool-call decision.
    #[must_use]
    pub fn tool_call_id(&self) -> Option<&str> {
        if self.reason() == "tool_call" {
            self.descriptor["toolCallId"].as_str()
        } else {
            None
        }
    }
    /// Original descriptor, including schema, prompt, metadata and attribution.
    #[must_use]
    pub fn descriptor(&self) -> &Value {
        &self.descriptor
    }
    /// Check the declared expiration against the current clock. Also
    /// checked at submission so a long-running dialog cannot bypass it.
    #[must_use]
    pub fn expired(&self) -> bool {
        self.deadline.is_some_and(|when| Timestamp::now() >= when)
    }
}

/// An explicit answer or cancellation for one pending interrupt.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    ticket: RequestId,
    payload: Option<Value>,
}

impl Reply {
    /// Resolve a tool approval. Denial is a resolved answer with
    /// `approved: false`.
    #[must_use]
    pub fn decide(ticket: RequestId, intent: ConfirmationIntent) -> Self {
        Self::resolve(
            ticket,
            json!({"approved":intent==ConfirmationIntent::Approve}),
        )
    }
    /// Supply the full response payload for a form or custom approval.
    #[must_use]
    pub fn resolve(ticket: RequestId, payload: Value) -> Self {
        Self {
            ticket,
            payload: Some(payload),
        }
    }
    /// Abandon a request without sending any payload.
    #[must_use]
    pub fn cancel(ticket: RequestId) -> Self {
        Self {
            ticket,
            payload: None,
        }
    }
    /// Identity of the request being answered.
    #[must_use]
    pub fn ticket(&self) -> RequestId {
        self.ticket
    }
    /// The payload is absent for cancellation.
    #[must_use]
    pub fn payload(&self) -> Option<&Value> {
        self.payload.as_ref()
    }
}

#[derive(Default)]
pub(super) struct Pause {
    pub items: Vec<Interrupt>,
    pub approvals: PendingQueue,
}

impl Pause {
    pub fn parse(owner: RequestId, log: &mut Log, raw: &Value) -> Result<Self, Error> {
        let entries = raw
            .as_array()
            .filter(|items| !items.is_empty())
            .ok_or(Error::Malformed)?;
        let mut ids = HashSet::new();
        let mut calls = HashSet::new();
        let mut pause = Self::default();
        for item in entries {
            let id = required(item, "id")?;
            let reason = required(item, "reason")?;
            if !ids.insert(id) {
                return Err(Error::Duplicate);
            }
            let deadline = item
                .get("expiresAt")
                .map(|value| expiration(value.as_str().ok_or(Error::Malformed)?))
                .transpose()?;
            let ticket = if reason == "tool_call" {
                let call = required(item, "toolCallId")?;
                if !calls.insert(call) {
                    return Err(Error::Duplicate);
                }
                let mut tool = log.current_tool(call).ok_or(Error::Unknown)?.clone();
                if tool.state != ToolState::InputAvailable {
                    return Err(Error::Order);
                }
                tool.state = ToolState::ApprovalRequested;
                pause
                    .approvals
                    .push(owner, PendingTask::Approval(tool))
                    .ok_or(Error::Duplicate)?
            } else {
                RequestId::next()
            };
            pause.items.push(Interrupt {
                ticket,
                descriptor: item.clone(),
                deadline,
            });
        }
        // No visible tool changes until every binding has been checked.
        for item in &pause.items {
            if let Some(id) = item.tool_call_id() {
                log.tool_mut(id)?.state = ToolState::ApprovalRequested;
            }
        }
        Ok(pause)
    }

    pub fn prepare(
        &self,
        replies: &[Reply],
        mut validate: impl FnMut(&Interrupt, &Value) -> bool,
    ) -> Result<Value, Error> {
        if replies.len() != self.items.len() || replies.is_empty() {
            return Err(Error::IncompleteReplies);
        }
        let by_ticket: HashMap<_, _> = replies.iter().map(|reply| (reply.ticket, reply)).collect();
        if by_ticket.len() != replies.len() {
            return Err(Error::Duplicate);
        }
        let mut resume = Vec::with_capacity(replies.len());
        for item in &self.items {
            let reply = by_ticket.get(&item.ticket).ok_or(Error::Stale)?;
            if item.expired() {
                return Err(Error::Expired);
            }
            let mut entry = json!({"interruptId":item.id()});
            if let Some(answer) = reply.payload() {
                if item.tool_call_id().is_some() {
                    let approved = answer
                        .get("approved")
                        .and_then(Value::as_bool)
                        .ok_or(Error::Rejected)?;
                    if !approved && answer.get("editedArgs").is_some() {
                        return Err(Error::Rejected);
                    }
                }
                if !validate(item, answer) {
                    return Err(Error::Rejected);
                }
                entry["status"] = Value::from("resolved");
                entry["payload"] = answer.clone();
            } else {
                entry["status"] = Value::from("cancelled");
            }
            resume.push(entry);
        }
        if self.items.iter().any(Interrupt::expired) {
            return Err(Error::Expired);
        }
        Ok(Value::Array(resume))
    }
}
