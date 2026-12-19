//! Turn lifecycle, cancellation and recovery. Keep the opaque request ID on
//! every worker reply. A cancelled or replaced worker cannot revive a turn.
//!
//! ```
//! use rstui_ai::{RunState, RunEvent, RunAction, RunPhase};
//! let mut turn = RunState::default();
//! let first = turn.start().unwrap();
//! assert!(turn.observe(first, RunEvent::Disconnected));
//! let second = turn.apply(RunAction::Reconnect).unwrap();
//! assert!(!turn.observe(first, RunEvent::Finished));
//! assert!(turn.observe(second, RunEvent::Streaming));
//! assert_eq!(turn.phase(), RunPhase::Streaming);
//! ```
use crate::action_row::{Actions, Button};
use crate::{ChatStatus, TokenUsage};
use rstui_core::{Buffer, Color, Position, Rect, RequestId, Style, Widget};
use std::time::Duration;

/// Lifecycle exposed to the view. Suspended turns accept no worker updates.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunPhase {
    /// No turn yet.
    #[default]
    Idle,
    /// Awaiting a reply.
    Connecting,
    /// Tokens or tool results are arriving.
    Streaming,
    /// Waiting for a decision while still connected.
    Waiting,
    /// A checkpoint is available for an explicit resume.
    Paused,
    /// The transport closed before the turn ended.
    Disconnected,
    /// Stopped locally.
    Stopped,
    /// Last attempt failed.
    Failed,
    /// A final response arrived.
    Complete,
}

impl RunPhase {
    /// Short display title.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Ready",
            Self::Connecting => "Connecting",
            Self::Streaming => "Streaming",
            Self::Waiting => "Needs input",
            Self::Paused => "Paused",
            Self::Disconnected => "Disconnected",
            Self::Stopped => "Stopped",
            Self::Failed => "Failed",
            Self::Complete => "Complete",
        }
    }
    pub(crate) fn tint(self) -> Color {
        match self {
            RunPhase::Idle | RunPhase::Stopped => Color::DarkGray,
            RunPhase::Waiting | RunPhase::Disconnected | RunPhase::Paused => Color::Yellow,
            RunPhase::Complete => Color::Green,
            RunPhase::Failed => Color::Red,
            RunPhase::Connecting | RunPhase::Streaming => Color::Cyan,
        }
    }

    fn live(self) -> bool {
        matches!(self, Self::Connecting | Self::Streaming | Self::Waiting)
    }
    fn suspended(self) -> bool {
        matches!(self, Self::Paused | Self::Disconnected)
    }
}

/// Normalized updates reported by the transport for one worker attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEvent {
    /// Received output, including continuation after input.
    Streaming,
    /// Waiting for an answer or approval.
    Waiting,
    /// The provider persisted a checkpoint. Resume starts another worker.
    Paused,
    /// The transport dropped. Reconnection must be explicit.
    Disconnected,
    /// Attempt failed.
    Failed,
    /// All output is final.
    Finished,
}

/// Intents for a reducer. The view does no I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAction {
    /// Stop the live or suspended request.
    Stop,
    /// Continue a disconnected turn using the host's replay cursor.
    Reconnect,
    /// Try a failed or stopped turn from the beginning.
    Retry,
    /// Resume a turn from a provider checkpoint.
    Resume,
}

impl Button for RunAction {
    fn label(self) -> &'static str {
        match self {
            Self::Stop => "Stop",
            Self::Reconnect => "Reconnect",
            Self::Retry => "Retry",
            Self::Resume => "Resume",
        }
    }
}

/// The reducer's state for one turn. Durable session IDs, replay cursors and
/// error messages belong to the transport.
#[derive(Debug, Default)]
pub struct RunState {
    phase: RunPhase,
    last: Option<RequestId>,
    attempts: u32,
}

impl RunState {
    /// Begin a new turn when idle or after a terminal result.
    #[must_use]
    pub fn start(&mut self) -> Option<RequestId> {
        if self.phase.live() || self.phase.suspended() {
            return None;
        }
        self.attempts = 0;
        Some(self.connect())
    }

    fn connect(&mut self) -> RequestId {
        let id = RequestId::next();
        self.last = Some(id);
        self.phase = RunPhase::Connecting;
        self.attempts = self.attempts.saturating_add(1);
        id
    }

    /// The worker allowed to submit updates right now.
    #[must_use]
    pub fn current(&self) -> Option<RequestId> {
        if self.phase.live() { self.last } else { None }
    }

    /// Ignore delayed, duplicate terminal or cancelled events. Check
    /// `current()` before applying any associated payload to the model.
    pub fn observe(&mut self, id: RequestId, event: RunEvent) -> bool {
        if self.current() != Some(id) {
            return false;
        }
        self.phase = match event {
            RunEvent::Streaming => RunPhase::Streaming,
            RunEvent::Waiting => RunPhase::Waiting,
            RunEvent::Disconnected => RunPhase::Disconnected,
            RunEvent::Paused => RunPhase::Paused,
            RunEvent::Finished => RunPhase::Complete,
            RunEvent::Failed => RunPhase::Failed,
        };
        true
    }

    /// Stop returns the ID to cancel. Other actions return the new worker
    /// ID. Invalid actions are ignored. Send the action to the transport
    /// only after this returns `Some`.
    #[must_use]
    pub fn apply(&mut self, action: RunAction) -> Option<RequestId> {
        if !self.actions().contains(&Some(action)) {
            return None;
        }
        if action == RunAction::Stop {
            self.phase = RunPhase::Stopped;
            self.last.take()
        } else {
            Some(self.connect())
        }
    }

    /// Available actions in priority order. A narrow row can hide a button.
    #[must_use]
    pub fn actions(&self) -> [Option<RunAction>; 2] {
        use RunAction::{Reconnect, Resume, Retry, Stop};
        match self.phase {
            RunPhase::Disconnected => [Some(Reconnect), Some(Stop)],
            RunPhase::Paused => [Some(Resume), Some(Stop)],
            RunPhase::Stopped | RunPhase::Failed => [Some(Retry), None],
            RunPhase::Connecting | RunPhase::Streaming | RunPhase::Waiting => [Some(Stop), None],
            RunPhase::Complete | RunPhase::Idle => [None, None],
        }
    }

    /// Status to use with [`crate::PromptInput`]. Suspended turns retain
    /// the stop affordance until explicitly continued or stopped.
    #[must_use]
    pub fn chat_status(&self) -> ChatStatus {
        match self.phase {
            RunPhase::Connecting => ChatStatus::Submitted,
            RunPhase::Streaming | RunPhase::Waiting | RunPhase::Disconnected | RunPhase::Paused => {
                ChatStatus::Streaming
            }
            RunPhase::Failed => ChatStatus::Error,
            _ => ChatStatus::Ready,
        }
    }

    /// Current state.
    #[must_use]
    pub fn phase(&self) -> RunPhase {
        self.phase
    }
    /// Worker starts for this turn, including reconnections.
    #[must_use]
    pub fn attempts(&self) -> u32 {
        self.attempts
    }
}

/// A single row of live turn state and context-sensitive controls.
#[derive(Debug, Clone, Copy)]
pub struct RunStatus<'a> {
    run: &'a RunState,
    detail: &'a str,
    usage: Option<TokenUsage>,
    elapsed: Option<Duration>,
    style: Style,
}

impl<'a> RunStatus<'a> {
    /// Borrow a turn. The same data drives rendering and hit tests.
    pub fn new(run: &'a RunState) -> Self {
        Self {
            run,
            detail: "",
            usage: None,
            elapsed: None,
            style: Style::new(),
        }
    }
    /// Optional explanatory text or error.
    #[must_use]
    pub fn detail(mut self, detail: &'a str) -> Self {
        self.detail = detail;
        self
    }
    /// Optional token counts.
    #[must_use]
    pub fn usage(mut self, usage: TokenUsage) -> Self {
        self.usage = Some(usage);
        self
    }
    /// Optional caller-measured wall time.
    #[must_use]
    pub fn elapsed(mut self, elapsed: Duration) -> Self {
        self.elapsed = Some(elapsed);
        self
    }
    /// Base row style.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }
    /// Action under the pointer, if the entire button fits.
    #[must_use]
    pub fn intent_at(&self, point: Position, area: Rect) -> Option<RunAction> {
        Actions::new(area, self.run.actions()).at(point)
    }
}

impl Widget for RunStatus<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let actions = Actions::new(area, self.run.actions());
        let body = actions.body;
        buf.set_style(Rect::new(area.x, area.y, area.width, 1), self.style);
        let phase = self.run.phase();
        let mut at = body.position();
        let mut draw = |args: std::fmt::Arguments<'_>, style| {
            at = buf.set_fmt(at, body.right().saturating_sub(at.x), args, style);
        };
        draw(
            format_args!("{}", phase.label()),
            self.style.fg(phase.tint()),
        );
        if self.run.attempts() > 1 {
            draw(format_args!(" #{}", self.run.attempts()), self.style);
        }
        if let Some(elapsed) = self.elapsed {
            let s = elapsed.as_secs();
            draw(format_args!(" · {}:{:02}", s / 60, s % 60), self.style);
        }
        if let Some(usage) = self.usage {
            draw(format_args!(" · {} tokens", usage.total()), self.style);
        }
        if !self.detail.is_empty() {
            draw(format_args!(" · {}", self.detail), self.style);
        }
        actions.paint(buf, self.style);
    }
}
