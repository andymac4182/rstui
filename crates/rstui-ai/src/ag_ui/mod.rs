//! [AG-UI](https://docs.ag-ui.com/concepts/events) events for the
//! existing [RunStatus](crate::RunStatus), [Conversation](crate::Conversation)
//! and [PendingActions](crate::PendingActions) controls.
//!
//! Own one [Session] per thread. Start a run on the reducer, send the
//! returned [RequestId] with every chunk, and call [Session::finish] at
//! EOF. A cancelled or superseded worker cannot affect a new run. The
//! caller owns HTTP, credentials, retries and tool execution. This module
//! only assembles messages and validated requests.
//!
//! For [TanStack AI](https://tanstack.com/ai/latest/docs/transports/overview),
//! choose the SSE or newline JSON framing used by the transport. Equal
//! adjacent text is significant. Only explicit SSE ids and the optional
//! `eventId` extension participate in the bounded replay window.

mod bytes;
mod interrupt;
mod transcript;
mod wire;

use crate::{
    PendingQueue, RunAction, RunEvent, RunPhase, RunState, ToolState, ToolUiPart, UiMessage,
};
use interrupt::Pause;
pub use interrupt::{Interrupt, Reply};
use rstui_core::RequestId;
use rstui_data::delta::{self, PatchError};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use wire::{Record, body, required};

/// A single connection's framing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    /// UTF-8 JSON, one object per line. Accept a final line without LF.
    #[default]
    Ndjson,
    /// Server-sent events. Multi-line data requires an empty terminator.
    Sse,
}

/// Limits on inbound records and retained collections. A session has
/// finite capacity. Roll to a new thread or load a shorter history at
/// a message boundary. No silent eviction of unresolved tool calls.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Encoded bytes in one event or line.
    pub record_bytes: usize,
    /// Decoded UTF-8 bytes per text or reasoning message.
    pub text_bytes: usize,
    /// Argument bytes per tool.
    pub argument_bytes: usize,
    /// Maximum messages including synthetic assistant tool parents.
    pub messages: usize,
    /// Tool calls retained across the thread.
    pub tools: usize,
    /// Concurrent activities.
    pub activities: usize,
    /// Number of distinct event ids kept across reconnects in this run.
    pub replay: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            record_bytes: 2 * 1024 * 1024,
            text_bytes: 8 * 1024 * 1024,
            argument_bytes: 1024 * 1024,
            messages: 100_000,
            tools: 16_384,
            activities: 1024,
            replay: 2048,
        }
    }
}

/// Record, lifecycle or approval error. A malformed stream closes its
/// attempt. An invalid resume leaves the original pause intact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The supplied worker or reply ticket was replaced.
    Stale,
    /// The current run does not permit this transition.
    Order,
    /// A wire id was reused for unrelated work.
    Duplicate,
    /// A message, activity or call was referenced before creation.
    Unknown,
    /// Bad JSON, wrong field type or absent required id.
    Malformed,
    /// Incomplete event or tool arguments at a terminal boundary.
    Incomplete,
    /// An unknown role, operation or event cannot be translated.
    Unsupported,
    /// Exceeded a framing, id or model limit.
    Limit,
    /// An update failed without changing the state or activity.
    Patch(PatchError),
    /// A resume must answer every pending interrupt.
    IncompleteReplies,
    /// At least one pending request is past its deadline.
    Expired,
    /// Invalid tool decision or answer rejected by the host.
    Rejected,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AG-UI event rejected ({self:?})")
    }
}
impl std::error::Error for Error {}

/// Work performed by one [Session::feed] call.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Received {
    /// Events accepted in wire order.
    pub applied: usize,
    /// Explicit replays and frames for another run.
    pub ignored: usize,
}

/// The most recent content of an AG-UI activity message.
#[derive(Debug, Clone)]
pub struct Activity {
    kind: String,
    content: Value,
    generation: RequestId,
}

impl Activity {
    /// The activityType discriminator.
    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }
    /// Complete content including applied patches.
    #[must_use]
    pub fn content(&self) -> &Value {
        &self.content
    }
    /// Compare across draws to avoid re-projecting unchanged content.
    #[must_use]
    pub fn generation(&self) -> RequestId {
        self.generation
    }
}

type Activities = BTreeMap<String, Activity>;
fn activity_snapshot(
    activities: &mut Activities,
    id: &str,
    row: &Value,
    limits: Limits,
) -> Result<(), Error> {
    if id.is_empty() {
        return Err(Error::Malformed);
    }
    if activities.contains_key(id) {
        if row["replace"] == false {
            return Ok(());
        }
    } else if activities.len() >= limits.activities {
        return Err(Error::Limit);
    }
    let kind = required(row, "activityType")?.to_owned();
    let content = row.get("content").ok_or(Error::Malformed)?.clone();
    activities.insert(
        id.into(),
        Activity {
            kind,
            content,
            generation: RequestId::next(),
        },
    );
    Ok(())
}

/// A validated continuation and the new worker allowed to deliver it.
#[derive(Debug)]
pub struct Continuation {
    /// Use this id on all reply chunks.
    pub worker: RequestId,
    /// AG-UI RunAgentInput with the thread, new run id, state, history
    /// and complete resume array. The host may add tools and context.
    pub input: Value,
}

/// Session state is deliberately separate from the transport. Dropping or
/// stopping a network task alone cannot identify late events.
pub struct Session {
    closed: Option<RequestId>,
    decoder: bytes::Decoder,
    model: Model,
}

struct Model {
    limits: Limits,
    thread: String,
    run_id: String,
    previous: HashSet<String>,
    run: RunState,
    started: bool,
    log: transcript::Log,
    state: Value,
    activities: Activities,
    pause: Pause,
    replay: wire::Replay,
    failure: Option<Value>,
    result: Option<Value>,
    extension: Option<Value>,
}

impl Session {
    /// New session with default limits.
    #[must_use]
    pub fn new(thread: impl Into<String>) -> Self {
        Self::with_limits(thread, Limits::default())
    }
    /// Set bounds before opening a connection.
    #[must_use]
    pub fn with_limits(thread: impl Into<String>, limits: Limits) -> Self {
        Self {
            closed: None,
            decoder: bytes::Decoder::new(Framing::Ndjson, limits.record_bytes),
            model: Model {
                limits,
                thread: thread.into(),
                run_id: String::new(),
                previous: HashSet::new(),
                run: RunState::default(),
                started: false,
                log: transcript::Log::default(),
                state: json!({}),
                activities: Activities::new(),
                pause: Pause::default(),
                replay: wire::Replay::default(),
                failure: None,
                result: None,
                extension: None,
            },
        }
    }
    /// Current run lifecycle, ready to pass to the status widget.
    #[must_use]
    pub fn run(&self) -> &RunState {
        &self.model.run
    }
    /// Thread used for every turn and continuation.
    #[must_use]
    pub fn thread_id(&self) -> &str {
        &self.model.thread
    }
    /// Current or last server run id.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.model.run_id
    }
    /// Conversation model, without copying text or tools.
    #[must_use]
    pub fn messages(&self) -> &[UiMessage] {
        &self.model.log.messages
    }
    /// Pre-size one live text or reasoning message. Use after the start
    /// record, before consuming many small deltas. This does not change
    /// the decoded text limit or allocate for other messages.
    pub fn reserve_message(&mut self, id: &str, additional: usize) -> Result<(), Error> {
        self.model
            .log
            .reserve_message(id, additional, self.model.limits.text_bytes)
    }

    /// Direct lookup of one tool in the thread.
    #[must_use]
    pub fn tool(&self, id: &str) -> Option<&ToolUiPart> {
        self.model.log.tool(id)
    }
    /// Latest application state after atomic deltas.
    #[must_use]
    pub fn state(&self) -> &Value {
        &self.model.state
    }
    /// Latest activity by message id.
    #[must_use]
    pub fn activity(&self, id: &str) -> Option<&Activity> {
        self.model.activities.get(id)
    }
    /// Iterate activity messages in id order.
    pub fn activities(&self) -> impl ExactSizeIterator<Item = (&str, &Activity)> {
        self.model.activities.iter().map(|(k, v)| (k.as_str(), v))
    }
    /// Tool approvals in chronological order, directly renderable by
    /// [PendingActions](crate::PendingActions). Use item ids for replies.
    #[must_use]
    pub fn approvals(&self) -> &PendingQueue {
        &self.model.pause.approvals
    }
    /// Select an item without approving or removing it.
    pub fn select_approval(&mut self, row: usize, ticket: RequestId) -> bool {
        self.model.pause.approvals.select(row, ticket)
    }
    /// All requests, including forms and custom questions.
    #[must_use]
    pub fn interrupts(&self) -> &[Interrupt] {
        &self.model.pause.items
    }
    /// Full terminal RUN_ERROR, when supplied.
    #[must_use]
    pub fn failure(&self) -> Option<&Value> {
        self.model.failure.as_ref()
    }
    /// Optional result from a successful terminal event.
    #[must_use]
    pub fn result(&self) -> Option<&Value> {
        self.model.result.as_ref()
    }
    /// Last unhandled event including custom extension data.
    #[must_use]
    pub fn extension(&self) -> Option<&Value> {
        self.model.extension.as_ref()
    }
    /// Last explicit event id retained for reconnection.
    #[must_use]
    pub fn last_event_id(&self) -> Option<&str> {
        self.model.replay.last()
    }

    /// Start a fresh run. The server must echo the supplied ids.
    pub fn start(&mut self, id: &str, framing: Framing) -> Result<RequestId, Error> {
        self.model.check_id(id)?;
        let worker = self.model.run.start().ok_or(Error::Order)?;
        self.reset(id, framing);
        Ok(worker)
    }
    fn reset(&mut self, id: &str, framing: Framing) {
        self.closed = None;
        self.model.log.next_turn();
        self.model.previous.insert(id.into());
        self.model.run_id.clear();
        self.model.run_id.push_str(id);
        self.model.started = false;
        self.model.result = None;
        self.model.failure = None;
        self.model.extension = None;
        self.model.replay.clear();
        self.decoder.reset(framing);
    }

    /// Consume arbitrary byte fragments. Check the worker before touching
    /// the decoder, so even a partial UTF-8 character from an old connection
    /// cannot corrupt a replacement stream.
    pub fn feed(&mut self, worker: RequestId, bytes: &[u8]) -> Result<Received, Error> {
        self.ingest(worker, bytes, false)
    }
    fn ingest(&mut self, worker: RequestId, bytes: &[u8], eof: bool) -> Result<Received, Error> {
        if self.closed == Some(worker) {
            return Ok(Received::default());
        }
        let model = &mut self.model;
        if model.run.current() != Some(worker) {
            return Err(Error::Stale);
        }
        let mut seen = Received::default();
        let result = self.decoder.feed(bytes, eof, |id, record| {
            if model.run.current() != Some(worker) {
                seen.ignored += 1;
                return Ok(());
            }
            if model.consume(worker, id, record)? {
                seen.applied += 1;
            } else {
                seen.ignored += 1;
            }
            Ok(())
        });
        if model.run.current().is_none() {
            // An SSE terminator may finish before the trailing LF or
            // [DONE] arrives. No later bytes may reopen this worker.
            self.closed = Some(worker);
            return Ok(seen);
        }
        if let Err(error) = result {
            if error == Error::Incomplete && eof {
                model.run.observe(worker, RunEvent::Disconnected);
            } else {
                model.fail(worker);
            }
            return Err(error);
        }
        Ok(seen)
    }

    /// End the connection. A final NDJSON record may lack a newline.
    /// Missing terminal events leave the run disconnected, never complete.
    pub fn finish(&mut self, worker: RequestId) -> Result<Received, Error> {
        let seen = self.ingest(worker, &[], true)?;
        if self.model.run.current() == Some(worker) {
            self.model.run.observe(worker, RunEvent::Disconnected);
            return Err(Error::Incomplete);
        }
        Ok(seen)
    }
    /// Drop an incomplete record after an I/O failure and keep completed
    /// records and replay ids available for reconnection.
    pub fn disconnect(&mut self, worker: RequestId) -> bool {
        self.model.run.observe(worker, RunEvent::Disconnected)
    }
    /// Reconnect the same run with a fresh worker. The event id cache
    /// survives the reconnect.
    pub fn reconnect(&mut self, framing: Framing) -> Result<RequestId, Error> {
        let worker = self
            .model
            .run
            .apply(RunAction::Reconnect)
            .ok_or(Error::Order)?;
        self.decoder.reset(framing);
        Ok(worker)
    }
    /// Stop an active, disconnected or paused run. Returns the worker to
    /// cancel. All stale replies become inert.
    pub fn stop(&mut self) -> Option<RequestId> {
        let id = self.model.run.apply(RunAction::Stop)?;
        self.closed = None;
        self.model.log.cancel();
        self.model.pause = Pause::default();
        Some(id)
    }

    /// Prepare all replies atomically. The host validates schema and policy
    /// for each resolved payload. Cancelled requests carry no payload.
    /// A validation error leaves the queue, run and all tool states intact.
    pub fn resume(
        &mut self,
        id: &str,
        framing: Framing,
        replies: &[Reply],
        validate: impl FnMut(&Interrupt, &Value) -> bool,
    ) -> Result<Continuation, Error> {
        let m = &mut self.model;
        if m.run.phase() != RunPhase::Paused {
            return Err(Error::Order);
        }
        m.check_id(id)?;
        let answers = m.pause.prepare(replies, validate)?;
        let input = json!({
            "threadId":m.thread,"runId":id,
            "messages":m.log.history(),"state":m.state,
            "resume":answers,"tools":[],"context":[],"forwardedProps":{}
        });
        let worker = m.run.apply(RunAction::Resume).ok_or(Error::Order)?;
        for (item, entry) in m
            .pause
            .items
            .iter()
            .zip(answers.as_array().expect("resume array"))
        {
            if let Some(call) = item.tool_call_id() {
                let tool = m.log.tool_mut(call).expect("validated interrupt binding");
                tool.state = if entry["status"] == "cancelled" {
                    tool.error_text = Some("Cancelled".into());
                    ToolState::OutputError
                } else if entry["payload"]["approved"] == true {
                    ToolState::ApprovalResponded
                } else {
                    ToolState::OutputDenied
                };
            }
        }
        m.pause = Pause::default();
        self.reset(id, framing);
        Ok(Continuation { worker, input })
    }
}

impl Model {
    fn check_id(&self, id: &str) -> Result<(), Error> {
        if id.is_empty() || self.thread.is_empty() {
            return Err(Error::Malformed);
        }
        if self.previous.contains(id) {
            return Err(Error::Duplicate);
        }
        Ok(())
    }
    fn fail(&mut self, worker: RequestId) {
        self.run.observe(worker, RunEvent::Failed);
        self.pause = Pause::default();
        self.log.cancel();
    }

    fn consume(
        &mut self,
        worker: RequestId,
        sse: Option<&str>,
        bytes: &[u8],
    ) -> Result<bool, Error> {
        if sse.is_some_and(|id| self.replay.contains(id)) {
            return Ok(false);
        }
        let r: Record<'_> = serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?;
        if !r.run_id.is_empty() && self.run_id != *r.run_id
            || !r.thread_id.is_empty() && self.thread != *r.thread_id
        {
            return Ok(false);
        }
        let id = sse.or_else(|| (!r.event_id.is_empty()).then_some(&*r.event_id));
        if id.is_some_and(|id| id.len() > 1024) {
            return Err(Error::Limit);
        }
        if id.is_some_and(|id| self.replay.contains(id)) {
            return Ok(false);
        }
        let kind = &*r.kind;
        if matches!(kind, "RUN_STARTED" | "RUN_FINISHED")
            && (r.thread_id.is_empty() || r.run_id.is_empty())
        {
            return Err(Error::Malformed);
        }
        if !self.started && !matches!(kind, "RUN_STARTED" | "RUN_ERROR") {
            return Err(Error::Order);
        }
        if self.started && self.run.phase() == RunPhase::Connecting {
            self.run.observe(worker, RunEvent::Streaming);
        }
        match kind {
            "RUN_STARTED" => {
                self.started = true;
                self.run.observe(worker, RunEvent::Streaming);
            }
            "RUN_FINISHED" => {
                let event = body(bytes)?;
                self.log.finish()?;
                match event
                    .get("outcome")
                    .map(|v| required(v, "type"))
                    .transpose()?
                {
                    Some("interrupt") => {
                        self.pause =
                            Pause::parse(worker, &mut self.log, &event["outcome"]["interrupts"])?;
                        self.run.observe(worker, RunEvent::Paused);
                    }
                    None | Some("success") => {
                        self.result = event.get("result").cloned();
                        self.run.observe(worker, RunEvent::Finished);
                    }
                    _ => return Err(Error::Unsupported),
                }
            }
            "RUN_ERROR" => {
                let event = body(bytes)?;
                required(&event, "message")?;
                self.failure = Some(event);
                self.fail(worker);
            }
            "TEXT_MESSAGE_START"
            | "TEXT_MESSAGE_CONTENT"
            | "TEXT_MESSAGE_END"
            | "TEXT_MESSAGE_CHUNK"
            | "REASONING_MESSAGE_START"
            | "REASONING_MESSAGE_CONTENT"
            | "REASONING_MESSAGE_END"
            | "REASONING_MESSAGE_CHUNK" => {
                self.log.text(&r, self.limits)?;
            }
            "TOOL_CALL_START" | "TOOL_CALL_ARGS" | "TOOL_CALL_END" | "TOOL_CALL_CHUNK" => {
                self.log.tool_event(&r, self.limits)?
            }
            "TOOL_CALL_RESULT" => {
                let event = body(bytes)?;
                self.log.result(
                    &r.tool_call_id,
                    &r.message_id,
                    event.get("content").ok_or(Error::Malformed)?,
                    event["error"].as_str(),
                )?;
            }
            "MESSAGES_SNAPSHOT" => {
                let event = body(bytes)?;
                let rows = event["messages"].as_array().ok_or(Error::Malformed)?;
                if let Some(activities) = self.log.snapshot(rows, self.limits)? {
                    self.activities = activities;
                }
            }
            "STATE_SNAPSHOT" => {
                self.state = body(bytes)?
                    .get_mut("snapshot")
                    .ok_or(Error::Malformed)?
                    .take()
            }
            "STATE_DELTA" => {
                let event = body(bytes)?;
                delta::apply(
                    &mut self.state,
                    event["delta"].as_array().ok_or(Error::Malformed)?,
                )
                .map_err(Error::Patch)?;
            }
            "ACTIVITY_SNAPSHOT" => activity_snapshot(
                &mut self.activities,
                &r.message_id,
                &body(bytes)?,
                self.limits,
            )?,
            "ACTIVITY_DELTA" => {
                let event = body(bytes)?;
                let current = self
                    .activities
                    .get_mut(&*r.message_id)
                    .ok_or(Error::Unknown)?;
                if required(&event, "activityType")? != current.kind {
                    return Err(Error::Order);
                }
                let edits = event["patch"].as_array().ok_or(Error::Malformed)?;
                delta::apply(&mut current.content, edits).map_err(Error::Patch)?;
                current.generation = RequestId::next();
            }
            "" => return Err(Error::Malformed),
            _ => self.extension = Some(body(bytes)?),
        }
        if let Some(id) = id {
            self.replay.insert(id, self.limits);
        }
        Ok(true)
    }
}
