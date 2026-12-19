//! Run a multi-turn ACP client over the agent's stdio. A single
//! connection forwards commands and streams notifications to the reducer.

mod models;
mod preview;
mod routing;
#[cfg(test)]
mod session_test;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    AuthMethodId, AuthenticateRequest, ClientCapabilities, ContentBlock, ContentChunk,
    InitializeRequest, LoadSessionRequest, NewSessionRequest, PromptRequest,
    RequestPermissionRequest, SessionConfigOptionValue, SessionConfigValueId, SessionId,
    SessionModeId, SessionNotification, SessionUpdate, SetSessionConfigOptionRequest,
    SetSessionModeRequest, TextContent,
};
use agent_client_protocol::{Agent, Client, v1::ConnectionTo};
use tokio::io::AsyncBufReadExt;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use super::events::{AcpEvent, DriverCmd, DriverHandle, PermissionOption, WireDir};

/// Choose the wire protocol explicitly. The v2 preview changes prompt
/// completion, session restore and elicitation semantics.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// Stable ACP v1.
    #[default]
    V1,
    /// ACP v2 preview as implemented by the locked SDK.
    V2Preview,
}

/// Spawns the driver for `command` (a `prog arg arg…` string) with `cwd` as
/// the session working directory, returning the reducer-side handle.
///
/// Spawning the agent, initializing, and creating the session all happen on
/// the returned task; their progress and any failure arrive as
/// [`AcpEvent`]s, so a missing `npx`/agent never panics — it surfaces in the
/// UI as a disconnect the user can recover from by picking another agent.
#[must_use]
pub fn spawn_driver(command: String, cwd: PathBuf) -> DriverHandle {
    spawn_with_protocol(command, cwd, Protocol::V1)
}

/// Start a connection using the supplied protocol version.
#[must_use]
pub fn spawn_with_protocol(command: String, cwd: PathBuf, protocol: Protocol) -> DriverHandle {
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<DriverCmd>();
    let (ev_tx, ev_rx) = std::sync::mpsc::channel::<AcpEvent>();
    let handle = DriverHandle {
        cmd_tx,
        events: Arc::new(Mutex::new(ev_rx)),
    };

    // Spawn only when a tokio runtime is present. The production path always
    // has one (`run_async`); a headless `Harness` test does not — there the
    // driver is inert (an immediate disconnect) instead of panicking, so the
    // rest of the reducer (composer, autocomplete, screens) stays testable.
    match tokio::runtime::Handle::try_current() {
        Ok(rt) => {
            rt.spawn(async move {
                if let Err(err) = run(command, cwd, cmd_rx, ev_tx.clone(), protocol).await {
                    let _ = ev_tx.send(AcpEvent::Error(err));
                }
                let _ = ev_tx.send(AcpEvent::Disconnected("agent connection closed".to_owned()));
            });
        }
        Err(_) => {
            let _ = ev_tx.send(AcpEvent::Disconnected(
                "no async runtime (headless)".to_owned(),
            ));
        }
    }

    handle
}

async fn run(
    command: String,
    cwd: PathBuf,
    cmd_rx: tokio::sync::mpsc::UnboundedReceiver<DriverCmd>,
    ev_tx: std::sync::mpsc::Sender<AcpEvent>,
    protocol: Protocol,
) -> Result<(), String> {
    let _ = ev_tx.send(AcpEvent::Status(format!("spawning `{command}`…")));

    let argv = shell_split(&command);
    let (program, args) = argv.split_first().ok_or("empty agent command")?;

    let mut child = tokio::process::Command::new(program)
        .args(args)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn `{program}`: {e}"))?;

    let child_stdin = child.stdin.take().ok_or("agent stdin unavailable")?;
    let child_stdout = child.stdout.take().ok_or("agent stdout unavailable")?;
    if let Some(stderr) = child.stderr.take() {
        let tx = ev_tx.clone();
        tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                // Stderr feeds both the diagnostic /log and the wire console.
                let _ = tx.send(AcpEvent::Wire {
                    dir: WireDir::Stderr,
                    text: line.clone(),
                });
                let _ = tx.send(AcpEvent::Stderr(line));
            }
        });
    }

    let result = match protocol {
        Protocol::V1 => {
            let write = super::wire::TeeWrite::new(child_stdin, ev_tx.clone());
            let read = super::wire::TeeRead::new(child_stdout, ev_tx.clone());
            let transport =
                agent_client_protocol::ByteStreams::new(write.compat_write(), read.compat());
            session(transport, &command, cwd, cmd_rx, ev_tx).await
        }
        Protocol::V2Preview => {
            // Keep form answers and sign-in URLs out of the raw wire console.
            let transport = agent_client_protocol::ByteStreams::new(
                child_stdin.compat_write(),
                child_stdout.compat(),
            );
            let limit = Duration::from_secs(connect_timeout_secs(
                std::env::var("RSTUI_ACP_CONNECT_TIMEOUT").ok().as_deref(),
            ));
            preview::session(transport, cwd, cmd_rx, ev_tx, limit).await
        }
    };
    let _ = child.kill().await;
    result.map_err(|err| err.to_string())
}

async fn session(
    transport: impl agent_client_protocol::ConnectTo<Client>,
    command: &str,
    cwd: PathBuf,
    mut cmd_rx: tokio::sync::mpsc::UnboundedReceiver<DriverCmd>,
    ev_tx: std::sync::mpsc::Sender<AcpEvent>,
) -> agent_client_protocol::Result<()> {
    let routes = Arc::new(Mutex::new(routing::Routing::new(ev_tx.clone())));
    let notifications = routes.clone();
    let permissions = routes.clone();
    let loop_tx = ev_tx;

    // A non-ACP / stdout-polluting custom command would otherwise hang the
    // JSON-RPC handshake forever (no reply ever parses). Bound it so the
    // user gets an actionable error instead of an eternal "spawning…".
    let handshake = Duration::from_secs(connect_timeout_secs(
        std::env::var("RSTUI_ACP_CONNECT_TIMEOUT").ok().as_deref(),
    ));
    let stuck_msg = |stage: &str| {
        format!(
            "no ACP `{stage}` reply from `{command}` within {}s — is it an \
             ACP server speaking JSON-RPC 2.0 over stdio? Anything else on \
             its stdout (logs, banners, npx/npm output) hangs the handshake. \
             Open the log (/log) for its stderr.",
            handshake.as_secs()
        )
    };
    // Built eagerly into owned Strings so the (`'static`, spawned) connect
    // closure can move them without borrowing the local `command`.
    let init_stuck = stuck_msg("initialize");
    let session_stuck = stuck_msg("session/new");

    Client
        .v1()
        .on_receive_notification(
            async move |notification: SessionNotification, _cx| {
                notifications
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .update(notification);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: RequestPermissionRequest, responder, _connection| {
                permissions
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .request(request, responder)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, |connection: ConnectionTo<Agent>| async move {
            // ADR 0017: advertise (in the ACP client capabilities `_meta`)
            // that this terminal client can render A2UI / json-render, so
            // an agent may reply with a declarative UI document. A2UI
            // negotiates via this metadata (`a2uiClientCapabilities`).
            let init_fut = connection
                .send_request(
                    InitializeRequest::new(ProtocolVersion::V1).client_capabilities(
                        ClientCapabilities::new().meta(super::richui::render_capability_meta()),
                    ),
                )
                .block_task();
            let init = match tokio::time::timeout(handshake, init_fut).await {
                Ok(Ok(i)) => i,
                Ok(Err(e)) => return Err(e),
                Err(_elapsed) => {
                    let _ = loop_tx.send(AcpEvent::Error(init_stuck));
                    return Ok(());
                }
            };
            if init.protocol_version != ProtocolVersion::V1 {
                let _ = loop_tx.send(AcpEvent::Error(format!(
                    "unsupported ACP version {:?} (requested v1)",
                    init.protocol_version
                )));
                return Ok(());
            }
            let _ = loop_tx.send(AcpEvent::Connected(format!("{:?}", init.agent_info)));

            // Create the session, running the ACP `authenticate` handshake
            // first if the agent rejects us and advertises auth methods
            // (Codex sign-in). Agents that auth out-of-band (env/API key)
            // simply succeed on the first try and never hit this.
            let new_session = 'session: loop {
                let sess_fut = connection
                    .send_request(agent_client_protocol::UntypedMessage::new(
                        "session/new",
                        NewSessionRequest::new(cwd.clone()),
                    )?)
                    .block_task();
                let attempt = match tokio::time::timeout(handshake, sess_fut).await {
                    Ok(r) => r,
                    Err(_elapsed) => {
                        let _ = loop_tx.send(AcpEvent::Error(session_stuck.clone()));
                        return Ok(());
                    }
                };
                match attempt {
                    Ok(s) => break 'session s,
                    Err(e) => {
                        if init.auth_methods.is_empty() {
                            return Err(e);
                        }
                        let methods: Vec<super::events::AuthOption> = init
                            .auth_methods
                            .iter()
                            .map(|m| super::events::AuthOption {
                                id: m.id().0.to_string(),
                                name: m.name().to_owned(),
                                description: m.description().unwrap_or_default().to_owned(),
                            })
                            .collect();
                        let _ = loop_tx.send(AcpEvent::AuthRequired(methods));
                        // Wait for the user's choice; ignore unrelated
                        // commands until authenticated (no session yet).
                        loop {
                            match cmd_rx.recv().await {
                                Some(DriverCmd::Authenticate(id)) => {
                                    match connection
                                        .send_request(AuthenticateRequest::new(AuthMethodId::new(
                                            id,
                                        )))
                                        .block_task()
                                        .await
                                    {
                                        Ok(_) => break, // retry session/new
                                        Err(ae) => {
                                            let _ = loop_tx.send(AcpEvent::Error(ae.to_string()));
                                            let methods: Vec<super::events::AuthOption> = init
                                                .auth_methods
                                                .iter()
                                                .map(|m| super::events::AuthOption {
                                                    id: m.id().0.to_string(),
                                                    name: m.name().to_owned(),
                                                    description: m
                                                        .description()
                                                        .unwrap_or_default()
                                                        .to_owned(),
                                                })
                                                .collect();
                                            let _ = loop_tx.send(AcpEvent::AuthRequired(methods));
                                        }
                                    }
                                }
                                Some(DriverCmd::Shutdown) | None => return Ok(()),
                                _ => {}
                            }
                        }
                    }
                }
            };
            let session = models::decode(new_session, None)?;
            let route = || {
                routes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            };
            route().activate(session);
            let can_load = init.agent_capabilities.load_session;

            while let Some(cmd) = cmd_rx.recv().await {
                let sid = route().current();
                match cmd {
                    DriverCmd::Prompt(text) => {
                        if !route().begin() {
                            continue;
                        }
                        let done = routes.clone();
                        let request = PromptRequest::new(
                            sid,
                            vec![ContentBlock::Text(TextContent::new(text))],
                        );
                        // Install the callback before publishing. The SDK keeps
                        // response order with preceding and following updates.
                        connection.prepare_request(request).on_receiving_result(
                            move |result| async move {
                                let event = match result {
                                    Ok(resp) => {
                                        AcpEvent::TurnEnded(format!("{:?}", resp.stop_reason))
                                    }
                                    Err(err) => AcpEvent::Error(err.to_string()),
                                };
                                done.lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .finish(event);
                                Ok(())
                            },
                        )?;
                    }
                    DriverCmd::Cancel => {
                        if route().cancel() {
                            connection.send_notification(
                                agent_client_protocol::v1::schema::CancelNotification::new(sid),
                            )?;
                        }
                    }
                    DriverCmd::SetModel(value) => select(&connection, &routes, true, value)?,
                    DriverCmd::SetMode(value) => select(&connection, &routes, false, value)?,
                    DriverCmd::LoadSession(id) => {
                        let id = SessionId::new(id);
                        if !route().load(&id, can_load) {
                            continue;
                        }
                        let request = agent_client_protocol::UntypedMessage::new(
                            "session/load",
                            LoadSessionRequest::new(id.clone(), cwd.clone()),
                        )?;
                        let response = connection.send_request(request).block_task();
                        match tokio::time::timeout(handshake, response).await {
                            Ok(Ok(raw)) => match models::decode(raw, Some(&id)) {
                                Ok(session) => route().activate(session),
                                Err(err) => route().failed(err.to_string()),
                            },
                            Ok(Err(err)) => route().failed(err.to_string()),
                            Err(_) => route().failed("session/load timed out".into()),
                        }
                    }
                    DriverCmd::Permission { id, choice } => route().answer(id, choice)?,
                    DriverCmd::Authenticate(_)
                    | DriverCmd::Review { .. }
                    | DriverCmd::ListSessions => {}
                    DriverCmd::Shutdown => break,
                }
            }
            route().cancel();
            Ok(())
        })
        .await
}

fn select(
    connection: &ConnectionTo<Agent>,
    routes: &Arc<Mutex<routing::Routing>>,
    model: bool,
    value: String,
) -> agent_client_protocol::Result<()> {
    use agent_client_protocol::UntypedMessage;
    let (sid, generation, config) = {
        let route = routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (route.current(), route.generation(), route.config(model))
    };
    let request = if let Some(config_id) = config {
        let choice = SessionConfigOptionValue::value_id(SessionConfigValueId::new(value.clone()));
        UntypedMessage::new(
            "session/set_config_option",
            SetSessionConfigOptionRequest::new(sid, config_id, choice),
        )?
    } else if model {
        UntypedMessage::new(
            "session/set_model",
            serde_json::json!({"sessionId":sid,"modelId":value}),
        )?
    } else {
        UntypedMessage::new(
            "session/set_mode",
            SetSessionModeRequest::new(sid, SessionModeId::new(value.clone())),
        )?
    };
    let selected = routes.clone();
    connection
        .prepare_request(request)
        .on_receiving_result(move |result| async move {
            let mut state = selected
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.generation() != generation {
                return Ok(());
            }
            match result {
                Ok(mut raw) => {
                    let options = raw
                        .get_mut("configOptions")
                        .map(|v| serde_json::from_value::<Vec<_>>(v.take()))
                        .transpose();
                    match options {
                        Ok(Some(options)) if !options.is_empty() => state.configure(options),
                        Ok(_) => state.send(if model {
                            AcpEvent::ModelSelected(value)
                        } else {
                            AcpEvent::ModeChanged(value)
                        }),
                        Err(err) => state.send(AcpEvent::Status(format!(
                            "invalid settings response: {err}"
                        ))),
                    }
                }
                Err(err) => state.send(AcpEvent::Status(format!("setting failed: {err}"))),
            }
            Ok(())
        })
}

/// Read the displayed title and choices directly from a typed permission request.
fn describe_permission(request: &RequestPermissionRequest) -> (String, Vec<PermissionOption>) {
    // DRV-2: read the typed ACP request directly instead of round-
    // tripping the whole thing through `serde_json::to_value` every
    // permission prompt. Byte-identical to the JSON walk it replaces,
    // because the JSON keys the old code relied on *are* these typed
    // fields:
    //  * `ToolCallUpdate.fields` is `#[serde(flatten)]`, so JSON
    //    `toolCall.title` IS `tool_call.fields.title` and
    //    `toolCall.rawInput` IS `tool_call.fields.raw_input`. The old
    //    code ran the picked value through `value_to_text`; for a present
    //    title that value is a JSON string and `value_to_text` of a
    //    string is the string itself, so a present title maps through
    //    unchanged, and the rawInput fallback still goes through
    //    `value_to_text` on the *same* `serde_json::Value`.
    //  * `RequestPermissionRequest` has no top-level `title`, so the old
    //    `.or(value["title"])` arm was always `None` for real data — the
    //    default still covers the title-absent case.
    //  * `PermissionOptionId(pub Arc<str>)` is a transparent newtype:
    //    `serde_json` flattens it to its inner string, exactly what
    //    `opt["optionId"].as_str()` yielded; `optionId` and `name` are
    //    always present (non-`Option`, camelCase), so the old
    //    `.or(opt["option_id"])` / `.or(opt["label"])` / `filter_map`
    //    arms were dead for real SDK data.
    // Schema-resilience (the old comment's concern) is preserved: the
    // only still-untyped value — `rawInput`, arbitrary JSON — is still
    // resolved by `value_to_text`, never by a fixed struct shape.
    let fields = &request.tool_call.fields;
    let title = fields
        .title
        .clone()
        .or_else(|| fields.raw_input.as_ref().and_then(value_to_text))
        .unwrap_or_else(|| "The agent is requesting permission".to_owned());

    let options = request
        .options
        .iter()
        .map(|o| PermissionOption {
            option_id: o.option_id.0.as_ref().to_owned(),
            label: o.name.clone(),
        })
        .collect();

    (title, options)
}

/// Turns one `session/update` notification into transcript events, extracting
/// text from the JSON form so it is robust to schema variant renames.
/// Classifies one agent text block: a self-contained A2UI / json-render
/// document becomes an [`AcpEvent::RichUi`] (rendered as a rich
/// transcript entry); anything else is ordinary [`AcpEvent::AgentText`].
/// Detection is conservative and total, so a streamed prose chunk (never
/// a complete JSON doc) is unaffected.
fn agent_text_event(text: String) -> AcpEvent {
    match super::richui::detect(&text) {
        Some(payload) => AcpEvent::RichUi(payload),
        None => AcpEvent::AgentText(text),
    }
}

fn summarize_update(update: SessionUpdate, replay: bool) -> impl Iterator<Item = AcpEvent> {
    // Move the wire string through to the reducer. Most notifications produce
    // one event, so reserve a second inline slot for the unknown-kind fallback.
    let pair = match update {
        SessionUpdate::AgentMessageChunk(ContentChunk {
            content: ContentBlock::Text(TextContent { text, .. }),
            ..
        }) => [Some(agent_text_event(text)), None],
        SessionUpdate::AgentThoughtChunk(ContentChunk {
            content: ContentBlock::Text(TextContent { text, .. }),
            ..
        }) => [Some(AcpEvent::Thought(text)), None],
        SessionUpdate::UserMessageChunk(ContentChunk {
            content: ContentBlock::Text(TextContent { text, .. }),
            ..
        }) if replay => [Some(AcpEvent::UserText(text)), None],
        SessionUpdate::UserMessageChunk(_) => [None, None],
        other => serde_json::to_value(other)
            .ok()
            .map_or([None, None], |value| other_events(&value)),
    };
    pair.into_iter().flatten()
}

fn other_events(value: &serde_json::Value) -> [Option<AcpEvent>; 2] {
    let obj = match value.as_object() {
        Some(o) => o,
        None => return [Some(AcpEvent::Status(value.to_string())), None],
    };
    let kind = obj
        .get("sessionUpdate")
        .and_then(|v| v.as_str())
        .unwrap_or("update");
    let content_text = || obj.get("content").and_then(value_to_text);

    let first = match kind {
        "agent_message_chunk" => content_text().map(agent_text_event),
        "agent_thought_chunk" => content_text().map(AcpEvent::Thought),
        "user_message_chunk" => None,
        "tool_call" => {
            let id = obj
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            Some(AcpEvent::ToolCall(super::events::ToolCallInfo {
                id,
                title: obj
                    .get("title")
                    .and_then(value_to_text)
                    .unwrap_or_else(|| "tool".to_owned()),
                kind: super::events::ToolKind::parse(
                    obj.get("kind").and_then(|v| v.as_str()).unwrap_or(""),
                ),
                status: super::events::ToolStatus::parse(
                    obj.get("status").and_then(|v| v.as_str()).unwrap_or(""),
                ),
                input: compact_input(obj.get("rawInput")),
                body: tool_bodies(obj.get("content")),
            }))
        }
        "tool_call_update" => {
            let id = obj
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            Some(AcpEvent::ToolCallUpdate(super::events::ToolCallPatch {
                id,
                title: obj.get("title").and_then(value_to_text),
                kind: obj
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .map(super::events::ToolKind::parse),
                status: obj
                    .get("status")
                    .and_then(|v| v.as_str())
                    .map(super::events::ToolStatus::parse),
                input: obj.get("rawInput").map(|v| compact_input(Some(v))),
                body: obj.get("content").map(|c| tool_bodies(Some(c))),
            }))
        }
        "available_commands_update" => {
            let cmds = obj
                .get("availableCommands")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| {
                            let name = c.get("name").and_then(|v| v.as_str())?.to_owned();
                            let desc = c
                                .get("description")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned();
                            Some((name, desc))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(AcpEvent::AvailableCommands(cmds))
        }
        "plan" => {
            let entries = obj
                .get("entries")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|e| {
                            let content = e
                                .get("content")
                                .and_then(|c| c.as_str())
                                .unwrap_or("")
                                .to_owned();
                            let status = super::events::TodoStatus::parse(
                                e.get("status").and_then(|s| s.as_str()).unwrap_or(""),
                            );
                            let priority = e
                                .get("priority")
                                .and_then(|p| p.as_str())
                                .unwrap_or("")
                                .to_owned();
                            super::events::TodoEntry {
                                content,
                                status,
                                priority,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(AcpEvent::Plan(entries))
        }
        "usage_update" => {
            let used = obj.get("used").and_then(serde_json::Value::as_u64);
            let size = obj.get("size").and_then(serde_json::Value::as_u64);
            // Only surface a usage event when the agent actually sent the
            // numbers; a malformed update should not zero the display.
            match (used, size) {
                (Some(used), size) => Some(AcpEvent::Usage {
                    used,
                    size: size.unwrap_or(0),
                }),
                _ => None,
            }
        }
        "current_mode_update" => obj
            .get("currentModeId")
            .and_then(|v| v.as_str())
            .map(|id| AcpEvent::ModeChanged(id.to_owned())),
        other => {
            return [
                content_text().map(AcpEvent::AgentText),
                Some(AcpEvent::Status(format!("update: {other}"))),
            ];
        }
    };
    [first, None]
}

/// Best-effort text extraction from an ACP content value: a string, a
/// `{type:text,text}` block, an array of blocks, or `{text}`.
fn value_to_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(items) => {
            let joined = items
                .iter()
                .filter_map(value_to_text)
                .collect::<Vec<_>>()
                .join("");
            (!joined.is_empty()).then_some(joined)
        }
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::String(t)) = map.get("text") {
                return Some(t.clone());
            }
            if let Some(content) = map.get("content") {
                return value_to_text(content);
            }
            match map.get("type").and_then(|v| v.as_str()) {
                Some("image") => Some("[image]".to_owned()),
                Some("audio") => Some("[audio]".to_owned()),
                Some("resource" | "resource_link") => Some("[resource]".to_owned()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Compacts a tool's `rawInput` object into `key=value, …` (scalars only,
/// truncated) — the opencode `[k=v]` affordance.
fn compact_input(value: Option<&serde_json::Value>) -> String {
    let Some(serde_json::Value::Object(map)) = value else {
        return String::new();
    };
    use serde_json::Value;
    use std::fmt::Write as _;
    let mut output = String::new();
    for (i, (name, value)) in map
        .iter()
        .filter(|(_, v)| matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_)))
        .take(6)
        .enumerate()
    {
        if i != 0 {
            output.push_str(", ");
        }
        output.push_str(name);
        output.push('=');
        match value {
            Value::String(value) => {
                let mut chars = value.chars();
                output.extend(
                    chars
                        .by_ref()
                        .take(40)
                        .map(|c| if c == '\n' { ' ' } else { c }),
                );
                if chars.next().is_some() {
                    output.push('…');
                }
            }
            Value::Number(n) => {
                let _ = write!(output, "{n}");
            }
            Value::Bool(v) => output.push_str(if *v { "true" } else { "false" }),
            _ => unreachable!(),
        }
    }
    output
}

/// Parses an ACP tool-call `content` array into renderable bodies, turning
/// `diff` blocks into a unified-ish text the UI colours per line.
fn tool_bodies(value: Option<&serde_json::Value>) -> Vec<super::events::ToolBody> {
    use super::events::ToolBody;
    let Some(serde_json::Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        match item.get("type").and_then(|v| v.as_str()) {
            Some("diff") => {
                let path = item
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                let old = item.get("oldText").and_then(|v| v.as_str()).unwrap_or("");
                let new = item.get("newText").and_then(|v| v.as_str()).unwrap_or("");
                out.push(ToolBody::Diff {
                    path,
                    text: render_diff(old, new),
                });
            }
            Some("terminal") => out.push(ToolBody::Text("[terminal]".to_owned())),
            _ => {
                if let Some(t) = value_to_text(item) {
                    out.push(ToolBody::Text(t));
                }
            }
        }
    }
    out
}

/// A minimal, deterministic line-wise unified diff (no LCS — full old block
/// as deletions then the new block as additions; the UI colours `+`/`-`).
fn render_diff(old: &str, new: &str) -> String {
    let mut output = String::with_capacity(old.len().saturating_add(new.len()));
    for (prefix, text) in [('-', old), ('+', new)] {
        for line in text.lines() {
            if !output.is_empty() {
                output.push('\n');
            }
            output.push(prefix);
            output.push_str(line);
        }
    }
    output
}

/// Splits an agent command into argv with POSIX-ish quoting: single quotes
/// are literal, double quotes allow `\"` / `\\`, an unquoted `\` escapes the
/// next char, runs of whitespace separate tokens. Hand-rolled (no shell, no
/// dep — the workspace forbids casual deps) so a custom command with spaced
/// paths or quoted args (`--cmd 'python "/p with space/s.py" --flag'`) is
/// not silently mangled the way a bare `split_whitespace` does.
#[must_use]
fn shell_split(input: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut has = false; // a token has started (so "" / '' yields an empty arg)
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '\'' => {
                has = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    cur.push(q);
                }
            }
            '"' => {
                has = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => {
                            if let Some(&n) = chars.peek() {
                                if n == '"' || n == '\\' {
                                    cur.push(n);
                                    chars.next();
                                    continue;
                                }
                            }
                            cur.push('\\');
                        }
                        _ => cur.push(q),
                    }
                }
            }
            '\\' => {
                has = true;
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            _ => {
                has = true;
                cur.push(c);
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// The ACP handshake timeout in seconds: `RSTUI_ACP_CONNECT_TIMEOUT` if it
/// is a positive integer, else 30. Split from the env read so the parse is
/// unit-testable without the process env.
#[must_use]
fn connect_timeout_secs(env: Option<&str>) -> u64 {
    env.and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(30)
}

#[cfg(test)]
mod drv2_tests {
    use super::*;
    use agent_client_protocol::v1::schema::{
        PermissionOption as SacpOption, PermissionOptionId, PermissionOptionKind, SessionId,
        ToolCallId, ToolCallUpdate, ToolCallUpdateFields,
    };

    /// `events::PermissionOption` is not `PartialEq`; compare the two
    /// results by their observable fields.
    fn proj(r: &(String, Vec<PermissionOption>)) -> (String, Vec<(String, String)>) {
        (
            r.0.clone(),
            r.1.iter()
                .map(|o| (o.option_id.clone(), o.label.clone()))
                .collect(),
        )
    }

    /// The exact pre-DRV-2 `serde_json` walk, kept verbatim as the oracle:
    /// the typed `describe_permission` must equal it byte-for-byte.
    fn describe_permission_via_json(
        request: &RequestPermissionRequest,
    ) -> (String, Vec<PermissionOption>) {
        let value = serde_json::to_value(request).unwrap_or(serde_json::Value::Null);
        let title = value
            .get("toolCall")
            .and_then(|tc| tc.get("title").or_else(|| tc.get("rawInput")))
            .and_then(value_to_text)
            .or_else(|| value.get("title").and_then(value_to_text))
            .unwrap_or_else(|| "The agent is requesting permission".to_owned());
        let options = value
            .get("options")
            .and_then(|o| o.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|opt| {
                        let option_id = opt
                            .get("optionId")
                            .or_else(|| opt.get("option_id"))
                            .and_then(|v| v.as_str())?
                            .to_owned();
                        let label = opt
                            .get("name")
                            .or_else(|| opt.get("label"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(&option_id)
                            .to_owned();
                        Some(PermissionOption { option_id, label })
                    })
                    .collect()
            })
            .unwrap_or_default();
        (title, options)
    }

    fn opt(id: &str, name: &str) -> SacpOption {
        SacpOption::new(
            PermissionOptionId::new(id),
            name,
            PermissionOptionKind::AllowOnce,
        )
    }

    fn req(fields: ToolCallUpdateFields, opts: Vec<SacpOption>) -> RequestPermissionRequest {
        RequestPermissionRequest::new(
            SessionId::new("sess-1"),
            ToolCallUpdate::new(ToolCallId::new("tc-1"), fields),
            opts,
        )
    }

    /// DRV-2 gate (the PG-2/CM-3 exactness discipline): the typed
    /// extraction must be byte-identical to the JSON walk it replaced,
    /// across title-present, rawInput-fallback, neither (→ default),
    /// empty-title (NOT default), rawInput-not-text (→ default), and
    /// zero/many options.
    #[test]
    fn typed_describe_permission_is_byte_identical_to_the_json_walk() {
        let cases = [
            req(
                ToolCallUpdateFields::new().title(Some("Run the test suite".to_owned())),
                vec![opt("allow", "Allow"), opt("deny", "Deny")],
            ),
            req(
                ToolCallUpdateFields::new()
                    .raw_input(Some(serde_json::json!({ "command": "ls -la" }))),
                vec![opt("o1", "Only one")],
            ),
            req(ToolCallUpdateFields::new(), vec![]),
            req(
                ToolCallUpdateFields::new().title(Some(String::new())),
                vec![opt("x", "X")],
            ),
            req(
                ToolCallUpdateFields::new().raw_input(Some(serde_json::json!(42))),
                vec![],
            ),
        ];
        for (i, r) in cases.iter().enumerate() {
            assert_eq!(
                proj(&describe_permission(r)),
                proj(&describe_permission_via_json(r)),
                "case {i}: typed describe_permission diverged from the JSON walk"
            );
        }
    }

    #[test]
    fn shell_split_handles_quotes_escapes_and_whitespace() {
        assert_eq!(shell_split("a b c"), ["a", "b", "c"]);
        assert_eq!(shell_split("   spaced   out  "), ["spaced", "out"]);
        assert_eq!(shell_split(""), Vec::<String>::new());
        // A spaced path inside double quotes stays one arg.
        assert_eq!(
            shell_split(r#"python "/p with space/s.py" --flag"#),
            ["python", "/p with space/s.py", "--flag"]
        );
        // Single quotes are literal (no escape processing inside).
        assert_eq!(shell_split(r#"sh -c 'echo a b'"#), ["sh", "-c", "echo a b"]);
        // Backslash escapes a space outside quotes; \" inside double quotes.
        assert_eq!(shell_split(r"a\ b"), ["a b"]);
        assert_eq!(shell_split(r#""a\"b""#), [r#"a"b"#]);
        // An empty quoted string is a real (empty) argument.
        assert_eq!(shell_split(r#"x "" y"#), ["x", "", "y"]);
    }

    #[test]
    fn connect_timeout_defaults_and_parses() {
        assert_eq!(connect_timeout_secs(None), 30);
        assert_eq!(connect_timeout_secs(Some("")), 30);
        assert_eq!(connect_timeout_secs(Some("0")), 30, "0 is not allowed");
        assert_eq!(connect_timeout_secs(Some("nonsense")), 30);
        assert_eq!(connect_timeout_secs(Some(" 45 ")), 45);
    }
}
