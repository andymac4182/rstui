//! Mutable connection state. All SDK callbacks finish synchronously before
//! processing the next notification.
use super::projection;
use super::{AcpEvent, acp, queue::Queue};
use crate::acp::{ModeOption, ModelOption};
use agent_client_protocol::{Result, schema::MaybeUndefined};
use std::sync::mpsc::Sender;

pub(super) struct State {
    tx: Sender<AcpEvent>,
    pub requests: Queue,
    id: Option<acp::SessionId>,
    generation: u64,
    sequence: u64,
    usage: (Option<u64>, u64),
    turn: Option<Turn>,
    model: Option<acp::SessionConfigId>,
    mode: Option<acp::SessionConfigId>,
}

struct Turn {
    ticket: u64,
    started: bool,
    cancelling: bool,
}

impl State {
    pub fn new(tx: Sender<AcpEvent>) -> Self {
        Self {
            requests: Queue::new(tx.clone()),
            tx,
            id: None,
            generation: 0,
            sequence: 0,
            usage: (None, 0),
            turn: None,
            model: None,
            mode: None,
        }
    }
    fn send(&self, event: AcpEvent) {
        let _ = self.tx.send(event);
    }
    pub fn activate(
        &mut self,
        id: acp::SessionId,
        settings: Vec<acp::SessionConfigOption>,
        commands: Vec<acp::AvailableCommand>,
    ) {
        self.requests.clear();
        self.generation = self.generation.wrapping_add(1);
        self.usage = (None, 0);
        let name = id.0.to_string();
        if self.id.replace(id).is_none() {
            self.send(AcpEvent::SessionStarted(name))
        } else {
            self.send(AcpEvent::SessionRestored {
                id: name,
                history: Vec::new(),
            });
        }
        self.commands(commands);
        self.config(settings);
    }
    pub fn current(&self) -> acp::SessionId {
        self.id
            .clone()
            .expect("command loop starts after session/new")
    }
    pub fn can_resume(&self, id: &acp::SessionId) -> bool {
        if self.turn.is_some() {
            self.send(AcpEvent::ResumeFailed("a turn is still running".into()));
            false
        } else if self.id.as_ref() == Some(id) {
            self.send(AcpEvent::ResumeFailed("already in this session".into()));
            false
        } else {
            true
        }
    }
    pub fn start(&mut self) -> Option<u64> {
        if self.turn.is_some() {
            self.send(AcpEvent::Status("a turn is already running".into()));
            return None;
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.turn = Some(Turn {
            ticket: self.sequence,
            started: false,
            cancelling: false,
        });
        Some(self.sequence)
    }
    pub fn review_session(&mut self) -> Option<acp::SessionId> {
        let active = self.turn.as_mut()?;
        if active.cancelling {
            return None;
        }
        active.started = true;
        self.id.clone()
    }
    pub fn acknowledge(&mut self, ticket: u64, result: Result<acp::PromptResponse>) {
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.ticket == ticket) else {
            return;
        };
        match result {
            Ok(_) => turn.started = true,
            Err(err) => self.finish(AcpEvent::Error(err.to_string())),
        }
    }
    pub fn cancel(&mut self) -> bool {
        if let Some(turn) = self.turn.as_mut() {
            if !turn.cancelling {
                turn.cancelling = true;
                self.requests.clear();
                return true;
            }
        }
        false
    }
    fn finish(&mut self, event: AcpEvent) {
        self.requests.clear();
        self.turn = None;
        self.send(event);
    }
    fn activity(&mut self, state: acp::StateUpdate) {
        use acp::{StateUpdate, StopReason};
        let Some(turn) = &mut self.turn else { return };
        match state {
            StateUpdate::Idle(idle) => {
                if !turn.started && idle.stop_reason.is_none() {
                    return;
                }
                let reason = match idle.stop_reason {
                    Some(StopReason::Error(reason)) => {
                        let message = reason
                            .error
                            .map_or_else(|| "agent turn failed".into(), |e| e.message.to_string());
                        return self.finish(AcpEvent::Error(message));
                    }
                    Some(reason) => format!("{reason:?}"),
                    None => "Idle".into(),
                };
                self.finish(AcpEvent::TurnEnded(reason));
            }
            StateUpdate::Running(_) => turn.started = true,
            StateUpdate::RequiresAction(_) => {
                turn.started = true;
                self.send(AcpEvent::Status("awaiting user action".into()));
            }
            _ => self.send(AcpEvent::Status("agent state unknown".into())),
        }
    }
    fn commands(&self, commands: Vec<acp::AvailableCommand>) {
        self.send(AcpEvent::AvailableCommands(
            commands
                .into_iter()
                .filter_map(|item| match item {
                    acp::AvailableCommand::Command(item) => Some((item.name, item.description)),
                    acp::AvailableCommand::Skill(item) => Some((item.name, item.description)),
                    _ => None,
                })
                .collect(),
        ));
    }

    fn fragment(&self, chunk: acp::ContentChunk, thought: bool) {
        if let acp::ContentBlock::Text(block) = chunk.content {
            self.send(AcpEvent::Fragment {
                id: chunk.message_id.0,
                text: block.text,
                thought,
                replace: false,
            });
        }
    }
    fn snapshot(
        &self,
        id: acp::MessageId,
        content: MaybeUndefined<Vec<acp::ContentBlock>>,
        thought: bool,
    ) {
        if let MaybeUndefined::Value(parts) = content {
            let mut text = String::new();
            for part in parts {
                if let acp::ContentBlock::Text(block) = part {
                    text.push_str(&block.text);
                }
            }
            self.send(AcpEvent::Fragment {
                id: id.0,
                text,
                thought,
                replace: true,
            });
        }
    }

    pub fn update(&mut self, notification: acp::UpdateSessionNotification) {
        use acp::SessionUpdate as Update;
        if self.id.as_ref() != Some(&notification.session_id) {
            return;
        }
        match notification.update {
            Update::StateUpdate(state) => self.activity(state),
            Update::ConfigOptionUpdate(settings) => self.config(settings.config_options),
            Update::AvailableCommandsUpdate(commands) => self.commands(commands.available_commands),
            Update::UsageUpdate(usage) => {
                let previous = self.usage;
                if !usage.used.is_undefined() {
                    self.usage.0 = usage.used.take();
                }
                if !usage.size.is_undefined() {
                    self.usage.1 = usage.size.take().unwrap_or(0);
                }
                if previous != self.usage {
                    self.send(match self.usage {
                        (Some(used), size) => AcpEvent::Usage { used, size },
                        _ => AcpEvent::UsageCleared,
                    });
                }
            }
            _ if self.turn.as_ref().is_none_or(|t| t.cancelling) => {}
            Update::UserMessage(_) | Update::UserMessageChunk(_) => {} // local echo
            Update::AgentMessageChunk(chunk) => self.fragment(chunk, false),
            Update::AgentThoughtChunk(chunk) => self.fragment(chunk, true),
            Update::AgentMessage(message) => {
                self.snapshot(message.message_id, message.content, false)
            }
            Update::AgentThought(message) => {
                self.snapshot(message.message_id, message.content, true)
            }
            Update::PlanRemoved(_) => self.send(AcpEvent::Plan(Vec::new())),
            Update::PlanUpdate(change) => match change.plan {
                acp::PlanUpdateContent::Items(plan) => {
                    self.send(AcpEvent::Plan(
                        plan.entries.into_iter().map(projection::plan).collect(),
                    ));
                }
                acp::PlanUpdateContent::Markdown(plan) => {
                    self.send(AcpEvent::AgentText(plan.content))
                }
                _ => {}
            },
            Update::ToolCallUpdate(change) => {
                self.send(AcpEvent::ToolCallUpdate(projection::tool(change)))
            }
            _ => {}
        }
    }

    fn config(&mut self, options: Vec<acp::SessionConfigOption>) {
        use acp::{
            SessionConfigKind, SessionConfigOptionCategory as Category,
            SessionConfigSelectOptions as List,
        };
        self.model = None;
        self.mode = None;
        self.send(AcpEvent::SettingsReset);
        for option in options {
            let SessionConfigKind::Select(select) = option.kind else {
                continue;
            };
            let model = match option.category {
                Some(Category::Mode) => false,
                Some(Category::Model) => true,
                None if option.config_id.0.as_ref() == "model" => true,
                None if option.config_id.0.as_ref() == "mode" => false,
                _ => continue,
            };
            let choices = match select.options {
                List::Ungrouped(items) => items,
                List::Grouped(groups) => groups.into_iter().flat_map(|g| g.options).collect(),
                _ => continue,
            };
            let current = select.current_value.0.to_string();
            if model && self.model.is_none() {
                self.model = Some(option.config_id);
                self.send(AcpEvent::Models {
                    current,
                    available: choices
                        .into_iter()
                        .map(|c| ModelOption {
                            id: c.value.0.to_string(),
                            name: c.name,
                            description: c.description.unwrap_or_default(),
                        })
                        .collect(),
                })
            } else if !model && self.mode.is_none() {
                self.mode = Some(option.config_id);
                self.send(AcpEvent::Modes {
                    current,
                    available: choices
                        .into_iter()
                        .map(|c| ModeOption {
                            id: c.value.0.to_string(),
                            name: c.name,
                            description: c.description.unwrap_or_default(),
                        })
                        .collect(),
                })
            }
        }
    }
    pub fn select(
        &self,
        model: bool,
        value: String,
    ) -> Option<(acp::SetSessionConfigOptionRequest, u64)> {
        let config = if model {
            self.model.as_ref()
        } else {
            self.mode.as_ref()
        }?;
        Some((
            acp::SetSessionConfigOptionRequest::new(
                self.current(),
                config.clone(),
                acp::SessionConfigOptionValue::id(acp::SessionConfigValueId::new(value)),
            ),
            self.generation,
        ))
    }
    pub fn selection(
        &mut self,
        generation: u64,
        result: Result<acp::SetSessionConfigOptionResponse>,
    ) {
        if self.generation != generation {
            return;
        }
        match result {
            Ok(reply) => self.config(reply.config_options),
            Err(err) => self.send(AcpEvent::Status(format!("setting failed: {err}"))),
        }
    }
}
