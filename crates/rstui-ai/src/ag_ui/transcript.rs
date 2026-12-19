//! Indexed message and tool assembly. Keep part positions instead of
//! scanning the visible conversation for every incoming token.
use super::{
    Error, Limits,
    wire::{Record, required},
};
use crate::{Role, StreamState, ToolState, ToolUiPart, UiMessage, UiPart};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Part {
    message: usize,
    part: usize,
}
struct Tool {
    turn: usize,
    at: Part,
    result: Option<String>,
}

#[derive(Default)]
pub(super) struct Log {
    turn: usize,
    pub messages: Vec<UiMessage>,
    ids: HashMap<String, usize>,
    tools: HashMap<String, Tool>,
    // Parallel metadata preserves roles without changing the shared
    // display model and keeps source messages available for replay.
    originals: Vec<Option<Value>>,
    reasoning: Vec<bool>,
    text_chunk: Option<Part>,
    thought_chunk: Option<Part>,
    tool_chunk: Option<Part>,
}

fn role(name: &str) -> Result<Role, Error> {
    match name {
        "" | "assistant" | "reasoning" => Ok(Role::Assistant),
        "user" => Ok(Role::User),
        "developer" | "system" => Ok(Role::System),
        _ => Err(Error::Unsupported),
    }
}

fn part_mut(messages: &mut [UiMessage], at: Part) -> &mut UiPart {
    &mut messages[at.message].parts[at.part]
}
fn stream(part: &mut UiPart) -> Result<(&mut String, &mut StreamState), Error> {
    match part {
        UiPart::Text { text, state } | UiPart::Reasoning { text, state } => Ok((text, state)),
        _ => Err(Error::Order),
    }
}
impl Log {
    pub fn next_turn(&mut self) {
        self.turn += 1;
    }
    pub fn current_tool(&self, id: &str) -> Option<&ToolUiPart> {
        if self.tools.get(id)?.turn != self.turn {
            return None;
        }
        self.tool(id)
    }
    pub fn tool(&self, id: &str) -> Option<&ToolUiPart> {
        let p = self.tools.get(id)?.at;
        if let UiPart::Tool(tool) = &self.messages[p.message].parts[p.part] {
            Some(tool)
        } else {
            None
        }
    }
    pub fn tool_mut(&mut self, id: &str) -> Result<&mut ToolUiPart, Error> {
        let p = self.tools.get(id).ok_or(Error::Unknown)?.at;
        if let UiPart::Tool(tool) = part_mut(&mut self.messages, p) {
            Ok(tool)
        } else {
            Err(Error::Order)
        }
    }
    fn add(
        &mut self,
        id: &str,
        role: Role,
        reasoning: bool,
        limits: Limits,
    ) -> Result<usize, Error> {
        if id.is_empty() {
            return Err(Error::Malformed);
        }
        if self.ids.contains_key(id) {
            return Err(Error::Duplicate);
        }
        let index = self.messages.len();
        if index >= limits.messages {
            return Err(Error::Limit);
        }
        self.ids.insert(id.into(), index);
        self.messages.push(UiMessage {
            id: id.into(),
            role,
            ..UiMessage::default()
        });
        self.originals.push(None);
        self.reasoning.push(reasoning);
        Ok(index)
    }
    pub fn reserve_message(
        &mut self,
        id: &str,
        additional: usize,
        limit: usize,
    ) -> Result<(), Error> {
        let msg = *self.ids.get(id).ok_or(Error::Unknown)?;
        let at = self.at(id, self.reasoning[msg])?;
        let (text, state) = stream(part_mut(&mut self.messages, at))?;
        if *state != StreamState::Streaming {
            return Err(Error::Order);
        }
        if additional > limit.saturating_sub(text.len()) {
            return Err(Error::Limit);
        }
        text.try_reserve(additional).map_err(|_| Error::Limit)
    }

    fn at(&self, id: &str, reasoning: bool) -> Result<Part, Error> {
        let message = *self.ids.get(id).ok_or(Error::Unknown)?;
        let part = self.messages[message]
            .parts
            .iter()
            .position(|part| {
                matches!(
                    (part, reasoning),
                    (UiPart::Reasoning { .. }, true) | (UiPart::Text { .. }, false)
                )
            })
            .ok_or(Error::Order)?;
        Ok(Part { message, part })
    }
    fn start_text(
        &mut self,
        r: &Record<'_>,
        reasoning: bool,
        limits: Limits,
    ) -> Result<Part, Error> {
        let id = &*r.message_id;
        let sender = role(&r.role)?;
        let msg = if let Some(index) = self.ids.get(id).copied() {
            if self.messages[index].role != sender || self.reasoning[index] != reasoning {
                return Err(Error::Duplicate);
            }
            if let Ok(at) = self.at(id, reasoning) {
                if *stream(part_mut(&mut self.messages, at))?.1 == StreamState::Streaming {
                    return Ok(at);
                }
                return Err(Error::Duplicate);
            }
            index
        } else {
            self.add(id, sender, reasoning, limits)?
        };
        let parts = &mut self.messages[msg].parts;
        let at = Part {
            message: msg,
            part: parts.len(),
        };
        let state = StreamState::Streaming;
        let text = String::new();
        parts.push(if reasoning {
            UiPart::Reasoning { text, state }
        } else {
            UiPart::Text { text, state }
        });
        self.originals[msg] = None;
        Ok(at)
    }

    pub fn text(&mut self, r: &Record<'_>, limits: Limits) -> Result<(), Error> {
        let reasoning = r.kind.starts_with("REASONING_");
        let kind = r.kind.strip_prefix("REASONING_").unwrap_or(&r.kind);
        let last = if reasoning {
            self.thought_chunk
        } else {
            self.text_chunk
        };
        let at = match kind {
            "TEXT_MESSAGE_START" | "MESSAGE_START" => {
                self.start_text(r, reasoning, limits)?;
                return Ok(());
            }
            "TEXT_MESSAGE_CONTENT" | "MESSAGE_CONTENT" => self.at(&r.message_id, reasoning)?,
            "TEXT_MESSAGE_END" | "MESSAGE_END" => {
                let at = self.at(&r.message_id, reasoning)?;
                *stream(part_mut(&mut self.messages, at))?.1 = StreamState::Done;
                if last.is_some_and(|p| p.message == at.message) {
                    if reasoning {
                        self.thought_chunk = None;
                    } else {
                        self.text_chunk = None;
                    }
                }
                return Ok(());
            }
            "TEXT_MESSAGE_CHUNK" | "MESSAGE_CHUNK" => {
                let at = match last {
                    Some(prev)
                        if r.message_id.is_empty()
                            || self.messages[prev.message].id == *r.message_id =>
                    {
                        prev
                    }
                    _ => {
                        if let Some(prev) = last {
                            *stream(part_mut(&mut self.messages, prev))?.1 = StreamState::Done;
                        }
                        let at = self.start_text(r, reasoning, limits)?;
                        if reasoning {
                            self.thought_chunk = Some(at);
                        } else {
                            self.text_chunk = Some(at);
                        }
                        at
                    }
                };
                if r.delta.is_none() {
                    return Ok(());
                }
                at
            }
            _ => return Err(Error::Unsupported),
        };
        let (text, state) = stream(part_mut(&mut self.messages, at))?;
        if *state != StreamState::Streaming {
            return Err(Error::Order);
        }
        r.append(text, limits.text_bytes)
    }

    fn begin_tool(
        &mut self,
        id: &str,
        name: &str,
        parent: &str,
        limits: Limits,
    ) -> Result<Part, Error> {
        if id.is_empty() || name.is_empty() {
            return Err(Error::Malformed);
        }
        if let Some(existing) = self.tools.get(id) {
            let tool = self.tool(id).ok_or(Error::Unknown)?;
            if tool.tool_name == name
                && tool.state == ToolState::InputStreaming
                && (parent.is_empty() || self.messages[existing.at.message].id == parent)
            {
                return Ok(existing.at);
            }
            return Err(Error::Duplicate);
        }
        if self.tools.len() >= limits.tools {
            return Err(Error::Limit);
        }
        let message = if parent.is_empty() {
            // Never associate an unparented call with a previous turn.
            self.add(&format!("tool-{id}"), Role::Assistant, false, limits)?
        } else if let Some(&index) = self.ids.get(parent) {
            if self.messages[index].role != Role::Assistant || self.reasoning[index] {
                return Err(Error::Order);
            }
            index
        } else {
            self.add(parent, Role::Assistant, false, limits)?
        };
        let parts = &mut self.messages[message].parts;
        let at = Part {
            message,
            part: parts.len(),
        };
        parts.push(UiPart::Tool(ToolUiPart {
            tool_name: name.into(),
            tool_call_id: id.into(),
            state: ToolState::InputStreaming,
            input: Some(Value::String(String::new())),
            output: None,
            error_text: None,
        }));
        self.tools.insert(
            id.into(),
            Tool {
                at,
                result: None,
                turn: self.turn,
            },
        );
        self.originals[message] = None;
        Ok(at)
    }
    fn finish_tool(&mut self, at: Part) -> Result<(), Error> {
        let UiPart::Tool(tool) = part_mut(&mut self.messages, at) else {
            return Err(Error::Order);
        };
        if tool.state == ToolState::InputAvailable {
            return Ok(());
        }
        if tool.state != ToolState::InputStreaming {
            return Err(Error::Order);
        }
        let raw = tool
            .input
            .as_ref()
            .and_then(Value::as_str)
            .ok_or(Error::Order)?;
        let args = if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str::<Value>(raw).map_err(|_| Error::Malformed)?
        };
        if !args.is_object() {
            return Err(Error::Malformed);
        }
        tool.input = Some(args);
        tool.state = ToolState::InputAvailable;
        Ok(())
    }

    pub fn tool_event(&mut self, r: &Record<'_>, limits: Limits) -> Result<(), Error> {
        let id = &*r.tool_call_id;
        let at = match &*r.kind {
            "TOOL_CALL_START" => {
                self.begin_tool(id, &r.tool_call_name, &r.parent_message_id, limits)?;
                return Ok(());
            }
            "TOOL_CALL_ARGS" => self.tools.get(id).ok_or(Error::Unknown)?.at,
            "TOOL_CALL_END" => {
                let at = self.tools.get(id).ok_or(Error::Unknown)?.at;
                self.finish_tool(at)?;
                if self
                    .tool_chunk
                    .is_some_and(|p| p.message == at.message && p.part == at.part)
                {
                    self.tool_chunk = None;
                }
                return Ok(());
            }
            "TOOL_CALL_CHUNK" => {
                let prev = self.tool_chunk;
                let same = prev.filter(|p| {
                    id.is_empty()
                        || self.tools.get(id).is_some_and(|slot| {
                            slot.at.message == p.message && slot.at.part == p.part
                        })
                });
                let at = if let Some(at) = same {
                    let UiPart::Tool(tool) = &self.messages[at.message].parts[at.part] else {
                        return Err(Error::Order);
                    };
                    if !r.tool_call_name.is_empty() && tool.tool_name != *r.tool_call_name {
                        return Err(Error::Duplicate);
                    }
                    at
                } else {
                    if let Some(old) = prev {
                        self.finish_tool(old)?;
                    }
                    let at =
                        self.begin_tool(id, &r.tool_call_name, &r.parent_message_id, limits)?;
                    self.tool_chunk = Some(at);
                    at
                };
                if r.delta.is_none() {
                    return Ok(());
                }
                at
            }
            _ => return Err(Error::Unsupported),
        };
        let UiPart::Tool(tool) = part_mut(&mut self.messages, at) else {
            return Err(Error::Order);
        };
        if tool.state != ToolState::InputStreaming {
            return Err(Error::Order);
        }
        let Some(Value::String(args)) = &mut tool.input else {
            return Err(Error::Order);
        };
        r.append(args, limits.argument_bytes)
    }
    pub fn result(
        &mut self,
        id: &str,
        message: &str,
        content: &Value,
        error: Option<&str>,
    ) -> Result<(), Error> {
        if message.is_empty() {
            return Err(Error::Malformed);
        }
        let slot = self.tools.get(id).ok_or(Error::Unknown)?;
        let at = slot.at;
        if let Some(result) = &slot.result {
            let tool = self.tool(id).ok_or(Error::Order)?;
            return if result == message
                && tool.output.as_ref() == Some(content)
                && tool.error_text.as_deref() == error
            {
                Ok(())
            } else {
                Err(Error::Duplicate)
            };
        }
        if self
            .tool_chunk
            .is_some_and(|p| p.message == at.message && p.part == at.part)
        {
            self.finish_tool(at)?;
            self.tool_chunk = None;
        }
        let tool = self.tool_mut(id)?;
        if !matches!(
            tool.state,
            ToolState::InputAvailable | ToolState::ApprovalResponded | ToolState::OutputDenied
        ) {
            return Err(Error::Order);
        }
        tool.output = Some(content.clone());
        tool.error_text = error.map(str::to_owned);
        if tool.state != ToolState::OutputDenied {
            tool.state = if error.is_some() {
                ToolState::OutputError
            } else {
                ToolState::OutputAvailable
            };
        }
        self.tools.get_mut(id).expect("known tool").result = Some(message.to_owned());
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), Error> {
        if let Some(at) = self.tool_chunk.take() {
            self.finish_tool(at)?;
        }
        self.finish_text();
        if self
            .messages
            .iter()
            .flat_map(UiMessage::tool_parts)
            .any(|tool| tool.state == ToolState::InputStreaming)
        {
            return Err(Error::Incomplete);
        }
        Ok(())
    }

    fn finish_text(&mut self) {
        for part in self.messages.iter_mut().flat_map(|m| &mut m.parts) {
            if let Ok((_, state)) = stream(part) {
                *state = StreamState::Done;
            }
        }
        self.text_chunk = None;
        self.thought_chunk = None;
    }
    pub fn cancel(&mut self) {
        self.finish_text();
        self.tool_chunk = None;
        for part in self.messages.iter_mut().flat_map(|m| &mut m.parts) {
            if let UiPart::Tool(tool) = part {
                if matches!(
                    tool.state,
                    ToolState::InputStreaming | ToolState::ApprovalRequested
                ) {
                    tool.state = ToolState::OutputError;
                    tool.error_text = Some("Interrupted".into());
                }
            }
        }
    }
}

impl Log {
    /// Prepare a complete replacement without mutating the existing log.
    /// Activity and reasoning collections replace their roles only when
    /// one or more messages with that role are actually present.
    pub fn snapshot(
        &mut self,
        source: &[Value],
        limits: Limits,
    ) -> Result<Option<super::Activities>, Error> {
        let mut next = Self {
            turn: self.turn,
            ..Self::default()
        };
        let mut activities = super::Activities::new();
        let mut seen = std::collections::HashSet::new();
        let mut thoughts = false;
        for row in source {
            let id = required(row, "id")?;
            if !seen.insert(id) {
                return Err(Error::Duplicate);
            }
            let sender = required(row, "role")?;
            match sender {
                "activity" => {
                    super::activity_snapshot(&mut activities, id, row, limits)?;
                    continue;
                }
                "tool" => {
                    next.result(
                        required(row, "toolCallId")?,
                        id,
                        row.get("content").ok_or(Error::Malformed)?,
                        row["error"].as_str(),
                    )?;
                    continue;
                }
                _ => {}
            }
            let reasoning = sender == "reasoning";
            thoughts |= reasoning;
            let index = next.add(id, role(sender)?, reasoning, limits)?;
            let message = &mut next.messages[index];
            message.metadata = row.get("metadata").cloned();
            let mut size = 0usize;
            let mut part = |value: &Value| -> Result<(), Error> {
                if let Some(text) = value.as_str().or_else(|| value["text"].as_str()) {
                    size = size.saturating_add(text.len());
                    if size > limits.text_bytes {
                        return Err(Error::Limit);
                    }
                    let text = text.to_owned();
                    let state = StreamState::Done;
                    message.parts.push(if reasoning {
                        UiPart::Reasoning { text, state }
                    } else {
                        UiPart::Text { text, state }
                    });
                } else if let Some(url) = value["url"].as_str() {
                    message.parts.push(UiPart::File {
                        media_type: value["mimeType"]
                            .as_str()
                            .unwrap_or("application/octet-stream")
                            .to_owned(),
                        filename: value["filename"].as_str().map(str::to_owned),
                        url: url.to_owned(),
                    });
                } else {
                    message.parts.push(UiPart::Unknown(value.clone()));
                }
                Ok(())
            };
            if let Some(value) = row.get("content") {
                match value {
                    Value::Array(parts) => {
                        for raw in parts {
                            part(raw)?;
                        }
                    }
                    Value::String(_) => part(value)?,
                    Value::Null => {}
                    _ => return Err(Error::Malformed),
                }
            }
            if let Some(calls) = row.get("toolCalls") {
                for call in calls.as_array().ok_or(Error::Malformed)? {
                    let function = &call["function"];
                    let call_id = required(call, "id")?;
                    let at = next.begin_tool(call_id, required(function, "name")?, id, limits)?;
                    let args = function["arguments"].as_str().ok_or(Error::Malformed)?;
                    if args.len() > limits.argument_bytes {
                        return Err(Error::Limit);
                    }
                    next.tool_mut(call_id)?.input = Some(Value::from(args));
                    next.finish_tool(at)?;
                }
            }
            next.originals[index] = Some(row.clone());
        }
        if !thoughts {
            for (i, msg) in self.messages.iter().enumerate() {
                if self.reasoning[i] {
                    let dst = next.add(&msg.id, Role::Assistant, true, limits)?;
                    next.messages[dst] = msg.clone();
                }
            }
            next.finish_text();
        }
        *self = next;
        Ok((!activities.is_empty()).then_some(activities))
    }

    pub fn history(&self) -> Vec<Value> {
        let mut history = Vec::with_capacity(self.messages.len());
        for (index, msg) in self.messages.iter().enumerate() {
            if self.reasoning[index] {
                continue;
            }
            let mut output = if let Some(original) = &self.originals[index] {
                original.clone()
            } else {
                let mut entry = json!({"id":msg.id,"role":msg.role.as_wire(),"content":msg.text()});
                let calls=msg.tool_parts().filter(|tool|tool.input.as_ref().is_some_and(Value::is_object))
                    .map(|tool|json!({"id":tool.tool_call_id,"type":"function","function":{
                        "name":tool.tool_name,"arguments":tool.input.as_ref().map(Value::to_string).unwrap_or_default()
                    }})).collect::<Vec<_>>();
                if !calls.is_empty() {
                    entry["toolCalls"] = Value::Array(calls);
                }
                entry
            };
            if let Some(meta) = &msg.metadata {
                output["metadata"] = meta.clone();
            }
            history.push(output);
            for tool in msg.tool_parts() {
                if let (Some(result), Some(content)) = (
                    self.tools
                        .get(&tool.tool_call_id)
                        .and_then(|t| t.result.as_ref()),
                    &tool.output,
                ) {
                    let mut row = json!({"role":"tool","id":result,"toolCallId":tool.tool_call_id,"content":content});
                    if let Some(error) = &tool.error_text {
                        row["error"] = Value::from(error.as_str());
                    }
                    history.push(row);
                }
            }
        }
        history
    }
}
