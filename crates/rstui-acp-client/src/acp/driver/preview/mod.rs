//! Opt-in ACP v2 Preview. A prompt response acknowledges an accepted
//! message. Only the session's idle update completes its turn.
mod projection;
mod queue;
mod state;
use state::State;

use super::super::{AcpEvent, DriverCmd, RemoteSession};
use agent_client_protocol::{
    Agent, Client, Result,
    schema::ProtocolVersion,
    v2::{ConnectionTo, InitializeOutcome, schema as acp},
};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, mpsc::Sender},
    time::Duration,
};

type Shared = Arc<Mutex<State>>;
fn lock(state: &Shared) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) async fn session(
    transport: impl agent_client_protocol::ConnectTo<Client>,
    cwd: PathBuf,
    mut commands: tokio::sync::mpsc::UnboundedReceiver<DriverCmd>,
    tx: Sender<AcpEvent>,
    timeout: Duration,
) -> Result<()> {
    let state = Arc::new(Mutex::new(State::new(tx.clone())));
    let updates = state.clone();
    let permissions = state.clone();
    let elicitations = state.clone();
    let cancelled = state.clone();
    Client
        .v2()
        .on_receive_notification(
            async move |n: acp::UpdateSessionNotification, _| {
                lock(&updates).update(n);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_notification(
            async move |n: acp::CancelRequestNotification, _| {
                lock(&cancelled).requests.withdraw(&n.request_id)
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |r: acp::RequestPermissionRequest, reply, _| {
                let mut current = lock(&permissions);
                let active = current.review_session();
                current.requests.permission(active.as_ref(), r, reply)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |r: acp::CreateElicitationRequest, reply, _| {
                let mut current = lock(&elicitations);
                let active = current.review_session();
                current.requests.elicit(active.as_ref(), r, reply)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, move |conn: ConnectionTo<Agent>| async move {
            let request = acp::InitializeRequest::new(
                ProtocolVersion::V2,
                acp::Implementation::new("rstui", env!("CARGO_PKG_VERSION")),
            )
            .capabilities(
                acp::ClientCapabilities::new().elicitation(
                    acp::ElicitationCapabilities::new()
                        .form(acp::ElicitationFormCapabilities::new())
                        .url(acp::ElicitationUrlCapabilities::new()),
                ),
            );
            let initialized =
                tokio::time::timeout(timeout, conn.send_initialize(request).block_task()).await;
            let Ok(outcome) = initialized else {
                let _ = tx.send(AcpEvent::Error("ACP v2 initialize timed out".into()));
                return Ok(());
            };
            let InitializeOutcome::Initialized(response) = outcome? else {
                let _ = tx.send(AcpEvent::Error(
                    "Agent selected a lower version. Reconnect without --acp-v2.".into(),
                ));
                return Ok(());
            };
            let _ = tx.send(AcpEvent::Connected(format!(
                "{} · ACP v2",
                response.info.name
            )));
            let cwd = acp::AbsolutePath::new(cwd);
            let request = acp::NewSessionRequest::new(cwd.clone());
            let Ok(created) =
                tokio::time::timeout(timeout, conn.send_request(request).block_task()).await
            else {
                let _ = tx.send(AcpEvent::Error("ACP v2 session/new timed out".into()));
                return Ok(());
            };
            let created = created?;
            lock(&state).activate(
                created.session_id,
                created.config_options,
                created.available_commands,
            );
            let _ = tx.send(AcpEvent::Status("session ready".into()));

            while let Some(command) = commands.recv().await {
                let id = lock(&state).current();
                match command {
                    DriverCmd::Prompt(text) => {
                        let Some(ticket) = lock(&state).start() else {
                            continue;
                        };
                        let request = acp::PromptRequest::new(
                            id,
                            vec![acp::ContentBlock::Text(acp::TextContent::new(text))],
                        );
                        let ack = state.clone();
                        conn.prepare_request(request).on_receiving_result(
                            move |result| async move {
                                lock(&ack).acknowledge(ticket, result);
                                Ok(())
                            },
                        )?;
                    }
                    DriverCmd::Cancel => {
                        if lock(&state).cancel() {
                            conn.send_notification(acp::CancelSessionNotification::new(id))?;
                        }
                    }
                    DriverCmd::Permission { id, choice } => {
                        lock(&state).requests.choose(id, choice)?
                    }
                    DriverCmd::Review { id, choice } => lock(&state).requests.review(id, choice)?,
                    DriverCmd::ListSessions => {
                        let list = conn.clone();
                        let folder = cwd.clone();
                        let target = tx.clone();
                        conn.spawn(async move {
                            let result =
                                tokio::time::timeout(timeout, sessions(&list, &folder)).await;
                            let event = match result {
                                Ok(Ok(items)) => AcpEvent::RemoteSessions(items),
                                Ok(Err(err)) => {
                                    AcpEvent::Status(format!("session/list failed: {err}"))
                                }
                                Err(_) => AcpEvent::Status("session/list timed out".into()),
                            };
                            let _ = target.send(event);
                            Ok(())
                        })?;
                    }
                    DriverCmd::LoadSession(next) => {
                        let next = acp::SessionId::new(next);
                        if !lock(&state).can_resume(&next) {
                            continue;
                        }
                        let request = acp::ResumeSessionRequest::new(next.clone(), cwd.clone());
                        let resumed =
                            tokio::time::timeout(timeout, conn.send_request(request).block_task())
                                .await;
                        match resumed {
                            Ok(Ok(response)) => {
                                lock(&state).activate(
                                    next,
                                    response.config_options,
                                    response.available_commands,
                                );
                                conn.send_request(acp::CloseSessionRequest::new(id))
                                    .detach();
                            }
                            Ok(Err(err)) => {
                                let _ = tx.send(AcpEvent::ResumeFailed(err.to_string()));
                            }
                            Err(_) => {
                                let _ = tx.send(AcpEvent::ResumeFailed(
                                    "session/resume timed out".into(),
                                ));
                            }
                        }
                    }
                    DriverCmd::SetModel(value) => select(&conn, &state, true, value)?,
                    DriverCmd::SetMode(value) => select(&conn, &state, false, value)?,
                    DriverCmd::Authenticate(_) => {}
                    DriverCmd::Shutdown => break,
                }
            }
            let (id, cancel) = {
                let mut current = lock(&state);
                (current.current(), current.cancel())
            };
            if cancel {
                conn.send_notification(acp::CancelSessionNotification::new(id.clone()))?;
            }
            // Let the writer flush the final request before dropping the connection.
            // A hung or departing child must not keep the UI running.
            let close = conn
                .send_request(acp::CloseSessionRequest::new(id))
                .block_task();
            let _ = tokio::time::timeout(timeout.min(Duration::from_millis(500)), close).await;
            Ok(())
        })
        .await
}

async fn sessions(
    conn: &ConnectionTo<Agent>,
    cwd: &acp::AbsolutePath,
) -> Result<Vec<RemoteSession>> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = None;
    for _ in 0..16 {
        let request = acp::ListSessionsRequest::new()
            .cwd(cwd.clone())
            .cursor(cursor);
        let page = conn.send_request(request).block_task().await?;
        for item in page.sessions {
            if item.cwd != *cwd || !seen.insert(item.session_id.clone()) {
                continue;
            }
            items.push(RemoteSession {
                id: item.session_id.0.to_string(),
                title: item.title,
            });
            if items.len() >= crate::sessions::SESSIONS_MAX {
                return Ok(items);
            }
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(items)
}

fn select(conn: &ConnectionTo<Agent>, state: &Shared, model: bool, value: String) -> Result<()> {
    let Some((request, generation)) = lock(state).select(model, value) else {
        return Ok(());
    };
    let state = state.clone();
    conn.prepare_request(request)
        .on_receiving_result(move |result| async move {
            lock(&state).selection(generation, result);
            Ok(())
        })
}
