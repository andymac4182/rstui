//! Session ownership and ordered approval dispatch. No lock is held across
//! an await, and the SDK dispatch loop never waits for a keyboard response.

use super::super::PermissionChoice;
use super::{AcpEvent, describe_permission, models, summarize_update};
use agent_client_protocol::v1::{
    Responder,
    schema::{
        RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
        SelectedPermissionOutcome, SessionConfigId, SessionConfigOption, SessionId,
        SessionNotification, SessionUpdate,
    },
};
use std::collections::VecDeque;
use std::sync::mpsc::Sender;

type Reply = Responder<RequestPermissionResponse>;
struct Permission {
    id: u64,
    request: RequestPermissionRequest,
    reply: Reply,
}

impl Permission {
    fn resolve(self, choice: PermissionChoice) -> agent_client_protocol::Result<()> {
        let selected = match choice {
            PermissionChoice::Selected(value) => self
                .request
                .options
                .into_iter()
                .find(|option| option.option_id.0.as_ref() == value),
            PermissionChoice::Cancelled => None,
        };
        let outcome = selected.map_or(RequestPermissionOutcome::Cancelled, |option| {
            RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(option.option_id))
        });
        self.reply.respond(RequestPermissionResponse::new(outcome))
    }
}

const MAX_BYTES: usize = 32 * 1024 * 1024;
#[derive(Default)]
struct ReplayBytes(usize);

impl std::io::Write for ReplayBytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        if self.0 > MAX_BYTES {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Replay {
    target: Option<SessionId>,
    events: Vec<AcpEvent>,
    settings: Option<models::Settings>,
    overflow: bool,
    bytes: ReplayBytes,
}

impl Replay {
    fn push(&mut self, update: SessionUpdate) {
        if self.overflow {
            return;
        }
        // Count canonical JSON bytes without copying or re-parsing the input.
        // This path runs only during session/new or session/load.
        if serde_json::to_writer(&mut self.bytes, &update).is_err() {
            self.overflow = true;
            return;
        }
        if let SessionUpdate::ConfigOptionUpdate(change) = update {
            self.settings = Some(models::Settings::from_options(change.config_options));
            return;
        }
        // A full restore is one reducer message. Keep its staging area bounded
        // and coalesce text fragments before the UI sees them.
        for event in summarize_update(update, true) {
            let append = match (self.events.last_mut(), &event) {
                (Some(AcpEvent::AgentText(a)), AcpEvent::AgentText(b))
                | (Some(AcpEvent::UserText(a)), AcpEvent::UserText(b))
                | (Some(AcpEvent::Thought(a)), AcpEvent::Thought(b)) => Some((a, b)),
                _ => None,
            };
            if let Some((to, fragment)) = append {
                to.push_str(fragment);
            } else if self.events.len() < 16_384 {
                self.events.push(event);
            } else {
                self.overflow = true;
                return;
            }
        }
    }
}

#[derive(Default, PartialEq, Eq)]
enum Turn {
    #[default]
    Idle,
    Active,
    Cancelling,
}

pub(super) struct Routing {
    tx: Sender<AcpEvent>,
    active: Option<SessionId>,
    generation: u64,
    loading: Option<Replay>,
    turn: Turn,
    model: Option<SessionConfigId>,
    mode: Option<SessionConfigId>,
    next: u64,
    requests: VecDeque<Permission>,
}

impl Routing {
    pub fn new(tx: Sender<AcpEvent>) -> Self {
        Self {
            tx,
            active: None,
            generation: 0,
            loading: Some(Replay::default()),
            turn: Turn::Idle,
            model: None,
            mode: None,
            next: 1,
            requests: VecDeque::new(),
        }
    }

    pub fn send(&self, event: AcpEvent) {
        let _ = self.tx.send(event);
    }

    pub fn update(&mut self, notification: SessionNotification) {
        let SessionNotification {
            session_id, update, ..
        } = notification;
        if let Some(replay) = self.loading.as_mut() {
            // A new session can announce its commands before the new-session
            // response gives us its ID. Check the ID again on activation.
            if replay.target.get_or_insert_with(|| session_id.clone()) == &session_id {
                replay.push(update);
                return;
            }
        }
        if self.active.as_ref() != Some(&session_id) {
            return;
        }
        match update {
            SessionUpdate::ConfigOptionUpdate(change) => self.configure(change.config_options),
            SessionUpdate::CurrentModeUpdate(_) if self.mode.is_some() => {}
            SessionUpdate::AgentMessageChunk(_) | SessionUpdate::AgentThoughtChunk(_)
                if self.turn != Turn::Active => {}
            other => {
                for event in summarize_update(other, false) {
                    self.send(event);
                }
            }
        }
    }

    /// Set up the transaction before sending session/load. The old session
    /// remains usable if the agent fails after sending partial history.
    pub fn load(&mut self, id: &SessionId, supported: bool) -> bool {
        let reason = if !supported {
            "this agent does not support session/load"
        } else if self.turn != Turn::Idle || self.loading.is_some() {
            "wait for the current turn to finish"
        } else if self.active.as_ref() == Some(id) {
            "already in this session"
        } else {
            self.loading = Some(Replay {
                target: Some(id.clone()),
                ..Replay::default()
            });
            return true;
        };
        self.failed(reason.to_owned());
        false
    }

    pub fn failed(&mut self, reason: String) {
        self.loading = None;
        self.send(AcpEvent::ResumeFailed(reason));
    }

    pub fn activate(&mut self, session: models::Session) {
        let replay = self
            .loading
            .take()
            .filter(|r| r.target.as_ref() == Some(&session.id))
            .unwrap_or_default();
        if replay.overflow && self.active.is_some() {
            self.failed("session history exceeds the restore limit".into());
            return;
        }
        let id = session.id.0.to_string();
        self.generation = self.generation.wrapping_add(1);
        let restored = self.active.replace(session.id).is_some();
        if restored {
            self.send(AcpEvent::SessionRestored {
                id,
                history: replay.events,
            });
        } else {
            self.send(AcpEvent::SessionStarted(id));
            if !replay.overflow {
                for event in replay.events {
                    self.send(event);
                }
            }
            self.send(AcpEvent::Status("session ready".into()));
        }
        // The result is newer than replayed settings. Agents sometimes only
        // advertise a category in a preceding config_option_update.
        let mut settings = session.settings;
        if let Some(earlier) = replay.settings {
            if settings.mode.event.is_none() {
                settings.mode = earlier.mode;
            }
            if settings.model.event.is_none() {
                settings.model = earlier.model;
            }
        }
        self.replace(settings);
    }

    pub fn current(&self) -> SessionId {
        self.active
            .clone()
            .expect("session created before command loop")
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn config(&self, model: bool) -> Option<SessionConfigId> {
        if model {
            self.model.clone()
        } else {
            self.mode.clone()
        }
    }

    pub fn configure(&mut self, options: Vec<SessionConfigOption>) {
        self.replace(models::Settings::from_options(options));
    }

    fn replace(&mut self, settings: models::Settings) {
        self.model = settings.model.id;
        self.mode = settings.mode.id;
        self.send(AcpEvent::SettingsReset);
        for event in [settings.model.event, settings.mode.event]
            .into_iter()
            .flatten()
        {
            self.send(event);
        }
    }

    pub fn begin(&mut self) -> bool {
        if self.turn != Turn::Idle {
            self.send(AcpEvent::Status("a turn is already running".into()));
            return false;
        }
        self.turn = Turn::Active;
        true
    }

    pub fn finish(&mut self, event: AcpEvent) {
        self.turn = Turn::Idle;
        self.dismiss();
        self.send(event);
    }

    pub fn cancel(&mut self) -> bool {
        if self.turn != Turn::Active {
            return false;
        }
        self.turn = Turn::Cancelling;
        self.dismiss();
        true
    }

    fn dismiss(&mut self) {
        if !self.requests.is_empty() {
            self.send(AcpEvent::PermissionsCleared);
        }
        for permission in self.requests.drain(..) {
            let _ = permission.resolve(PermissionChoice::Cancelled);
        }
    }

    fn show_front(&self) {
        if let Some(front) = self.requests.front() {
            let (title, options) = describe_permission(&front.request);
            self.send(AcpEvent::Permission {
                id: front.id,
                title,
                options,
            });
        }
    }

    pub fn request(
        &mut self,
        request: RequestPermissionRequest,
        reply: Reply,
    ) -> agent_client_protocol::Result<()> {
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        let permission = Permission { id, request, reply };
        if self.turn != Turn::Active
            || self.active.as_ref() != Some(&permission.request.session_id)
            || permission.request.options.is_empty()
            || self.requests.len() >= 128
        {
            return permission.resolve(PermissionChoice::Cancelled);
        }
        self.requests.push_back(permission);
        if self.requests.len() == 1 {
            self.show_front()
        }
        Ok(())
    }

    pub fn answer(
        &mut self,
        id: u64,
        choice: PermissionChoice,
    ) -> agent_client_protocol::Result<()> {
        if self.requests.front().is_some_and(|front| front.id == id) {
            if let Some(pending) = self.requests.pop_front() {
                pending.resolve(choice)?;
            }
            self.show_front();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replay_limit_keeps_the_active_id_and_drops_partial_events() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut route = Routing::new(tx);
        let id = SessionId::new("prior");
        route.activate(models::decode(json!({"sessionId":"live"}), None).unwrap());
        for _ in rx.try_iter() {}
        assert!(route.load(&id, true));
        route.loading.as_mut().unwrap().bytes.0 = MAX_BYTES - 1;
        route.update(serde_json::from_value(json!({
            "sessionId":"prior",
            "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"too late"}}
        })).unwrap());
        route.activate(models::decode(json!({}), Some(&id)).unwrap());
        assert_eq!(route.current().0.as_ref(), "live");
        assert!(matches!(rx.try_recv(), Ok(AcpEvent::ResumeFailed(_))));
        assert!(rx.try_recv().is_err());
    }
}
