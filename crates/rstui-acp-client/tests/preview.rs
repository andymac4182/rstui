//! Optional interoperability check against the real TanStack ACP agent adapter.
//! The fixture has no model, network, account or agent tools. See docs/acp-client.md.

use rstui_acp_client::acp::{
    AcpEvent, DriverCmd, Elicitation, PermissionChoice, Protocol, Review, spawn_with_protocol,
};
use serde_json::{Value, json};
use std::{sync::mpsc::TryRecvError, time::Duration};

#[tokio::test]
#[ignore = "requires the pinned Node fixture in RSTUI_TANSTACK_AGENT"]
async fn tanstack_adapter_round_trip() {
    let agent = std::env::var("RSTUI_TANSTACK_AGENT").expect("path to tanstack.mjs");
    let handle = spawn_with_protocol(
        format!("node \"{agent}\""),
        std::env::current_dir().unwrap(),
        Protocol::V2Preview,
    );
    tokio::time::timeout(Duration::from_secs(15), async {
        let mut seen = Vec::new();
        let mut resumed = Value::Null;
        loop {
            let event = handle.events.lock().unwrap().try_recv();
            match event {
                Ok(AcpEvent::SessionStarted(_)) => handle.send(DriverCmd::ListSessions),
                Ok(AcpEvent::RemoteSessions(list)) => {
                    assert_eq!(list[0].title.as_deref(), Some("Earlier work"));
                    handle.send(DriverCmd::LoadSession(list[0].id.clone()));
                }
                Ok(AcpEvent::SessionRestored { id, .. }) => {
                    assert_eq!(id, "earlier");
                    handle.send(DriverCmd::Prompt("go".into()));
                }
                Ok(AcpEvent::Permission { id, options, .. }) => {
                    seen.push("approval");
                    assert!(options.iter().any(|o| o.option_id == "reject"));
                    handle.send(DriverCmd::Permission {
                        id,
                        choice: PermissionChoice::Selected("reject".into()),
                    });
                }
                Ok(AcpEvent::Elicitation { id, prompt, .. }) => {
                    let choice = match prompt {
                        Elicitation::Form(schema) => {
                            seen.push("form");
                            let mut form = rstui::JsonForm::new(&schema).unwrap();
                            assert!(form.validate().is_err());
                            form.key(rstui_core::KeyCode::Char('v'));
                            form.key(rstui_core::KeyCode::Char('1'));
                            let flag = form.fields_at("/verify").unwrap().start;
                            let target = form.fields_at("/targets").unwrap().start;
                            assert!(form.validate().is_err());
                            assert!(form.set(flag, "No"));
                            assert!(form.validate().is_err());
                            assert!(form.set(target, "true"));
                            Review::Answers(serde_json::to_value(form.answers().unwrap()).unwrap())
                        }
                        Elicitation::Url { origin, .. } => {
                            seen.push("url");
                            assert_eq!(origin, "https://example.invalid");
                            Review::Decline
                        }
                    };
                    handle.send(DriverCmd::Review { id, choice });
                }
                Ok(AcpEvent::Fragment { text, .. }) if text == "hello" => seen.push("hello"),
                Ok(AcpEvent::Fragment { text, .. }) => {
                    resumed = serde_json::from_str(&text).unwrap()
                }
                Ok(AcpEvent::TurnEnded(_)) => break,
                Ok(
                    AcpEvent::Error(err)
                    | AcpEvent::Disconnected(err)
                    | AcpEvent::ResumeFailed(err),
                ) => panic!("{err}"),
                Ok(AcpEvent::Stderr(msg) | AcpEvent::Status(msg)) => eprintln!("{msg}"),
                Ok(_) => {}
                Err(TryRecvError::Empty) => tokio::time::sleep(Duration::from_millis(1)).await,
                Err(err) => panic!("{err}"),
            }
        }
        assert_eq!(seen, ["hello", "approval", "form", "url"]);
        assert_eq!(resumed[0], "earlier");
        assert_eq!(resumed[1]["payload"], false);
        assert_eq!(
            resumed[2]["payload"],
            json!({"tag":"v1","verify":false,"targets":["dev"]})
        );
        assert_eq!(resumed[3]["status"], "cancelled");
        handle.send(DriverCmd::Shutdown);
        loop {
            let event = handle.events.lock().unwrap().try_recv();
            match event {
                Ok(AcpEvent::Disconnected(_)) | Err(TryRecvError::Disconnected) => break,
                Ok(AcpEvent::Error(err)) => panic!("{err}"),
                _ => tokio::task::yield_now().await,
            }
        }
    })
    .await
    .expect("TanStack transport stalled");
}

#[test]
fn version_selection_is_explicit() {
    use rstui_acp_client::Config;
    assert_eq!(
        Config::from_args(["--cmd".into(), "server".into()]).protocol,
        Protocol::V1
    );
    let config = Config::from_args(["--cmd".into(), "server".into(), "--acp-v2".into()]);
    assert_eq!(config.agent_command.as_deref(), Some("server"));
    assert_eq!(config.protocol, Protocol::V2Preview);
}
