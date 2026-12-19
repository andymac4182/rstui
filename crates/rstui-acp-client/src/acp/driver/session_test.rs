//! Exercise the actual ACP connection and JSON-RPC framing without a process.

use super::*;
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};

#[tokio::test]
async fn selects_a_model_over_stdio_and_receives_streamed_text() {
    let (agent_io, client_io) = tokio::io::duplex(8192);
    let (read, write) = tokio::io::split(client_io);
    let transport = agent_client_protocol::ByteStreams::new(write.compat_write(), read.compat());
    let (commands, rx) = tokio::sync::mpsc::unbounded_channel();
    let (events, replies) = std::sync::mpsc::channel();
    let client = session(transport, "fixture", std::env::temp_dir(), rx, events);
    let agent = async {
        let (read, mut write) = tokio::io::split(agent_io);
        let mut lines = BufReader::new(read).lines();
        commands.send(DriverCmd::SetModel("beta".into())).unwrap();
        commands.send(DriverCmd::Prompt("hello".into())).unwrap();
        for method in [
            "initialize",
            "session/new",
            "session/set_config_option",
            "session/prompt",
        ] {
            let line = lines
                .next_line()
                .await
                .unwrap()
                .expect("client disconnected early");
            let req: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req["method"], method);
            let result = match method {
                "initialize" => json!({"protocolVersion":1, "agentCapabilities":{}}),
                "session/new" => json!({"sessionId":"one","configOptions":[{
                    "id":"deployment","name":"Engine","category":"model","type":"select",
                    "currentValue":"alpha","options":[{"value":"beta","name":"Beta"}]
                }]}),
                "session/set_config_option" => {
                    assert_eq!(req["params"]["configId"], "deployment");
                    assert_eq!(req["params"]["value"], "beta");
                    json!({"configOptions":[]})
                }
                _ => {
                    assert_eq!(req["params"]["sessionId"], "one");
                    let update = json!({"jsonrpc":"2.0","method":"session/update","params":{
                        "sessionId":"one","update":{"sessionUpdate":"agent_message_chunk",
                        "content":{"type":"text","text":"world"}}}});
                    write
                        .write_all(format!("{update}\n").as_bytes())
                        .await
                        .unwrap();
                    json!({"stopReason":"end_turn"})
                }
            };
            let resp = json!({"jsonrpc":"2.0","id":req["id"],"result":result});
            write
                .write_all(format!("{resp}\n").as_bytes())
                .await
                .unwrap();
        }
        let (mut selected, mut streamed, mut done) = (false, false, false);
        while !(selected && streamed && done) {
            match replies.try_recv() {
                Ok(AcpEvent::ModelSelected(model)) => selected = model == "beta",
                Ok(AcpEvent::AgentText(text)) => streamed = text == "world",
                Ok(AcpEvent::TurnEnded(_)) => done = true,
                Ok(AcpEvent::Error(err)) => panic!("{err}"),
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => tokio::task::yield_now().await,
                Err(_) => panic!("connection closed early"),
            }
        }
        commands.send(DriverCmd::Shutdown).unwrap();
        let _ = lines.next_line().await.unwrap();
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        let (result, ()) = tokio::join!(client, agent);
        result.unwrap();
    })
    .await
    .expect("client or agent stalled");
}

struct Peer {
    incoming: tokio::io::Lines<BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>>,
    outgoing: tokio::io::WriteHalf<tokio::io::DuplexStream>,
    commands: tokio::sync::mpsc::UnboundedSender<DriverCmd>,
    events: std::sync::mpsc::Receiver<AcpEvent>,
}

impl Peer {
    fn send(&self, command: DriverCmd) {
        self.commands.send(command).unwrap();
    }

    async fn event(&self) -> AcpEvent {
        loop {
            match self.events.try_recv() {
                Ok(value) => return value,
                Err(std::sync::mpsc::TryRecvError::Empty) => tokio::task::yield_now().await,
                Err(err) => panic!("{err}"),
            }
        }
    }

    async fn read(&mut self) -> Value {
        let line = self
            .incoming
            .next_line()
            .await
            .unwrap()
            .expect("unexpected EOF");
        serde_json::from_str(&line).unwrap()
    }

    async fn expect(&mut self, method: &str) -> Value {
        let request = self.read().await;
        assert_eq!(request["method"], method, "{request}");
        request
    }

    async fn write(&mut self, value: Value) {
        self.outgoing
            .write_all(format!("{value}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn reply(&mut self, request: &Value, result: Value) {
        self.write(json!({"jsonrpc":"2.0","id":request["id"],"result":result}))
            .await;
    }

    async fn update(&mut self, session: &str, update: Value) {
        self.write(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":update}})).await;
    }

    async fn text(&mut self, session: &str, role: &str, text: &str) {
        self.update(session,json!({"sessionUpdate":format!("{role}_message_chunk"),"content":{"type":"text","text":text}})).await;
    }

    async fn request(&mut self, id: u64, session: &str) {
        self.write(json!({"jsonrpc":"2.0","method":"session/request_permission","id":id,"params":{
            "sessionId":session,"toolCall":{"toolCallId":format!("tool-{id}"),"title":format!("command {id}")},
            "options":[{"optionId":"no","name":"No","kind":"reject_once"},{"optionId":"yes","name":"Yes","kind":"allow_once"}]
        }})).await;
    }

    async fn start(&mut self, load: bool) {
        let init = self.expect("initialize").await;
        assert_eq!(init["params"]["protocolVersion"], 1);
        self.reply(
            &init,
            json!({"protocolVersion":1,"agentCapabilities":{"loadSession":load}}),
        )
        .await;
        let new = self.expect("session/new").await;
        self.update("first",json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"inspect","description":"inspect"}]})).await;
        self.reply(
            &new,
            json!({"sessionId":"first","configOptions":[config("model","first-engine","a")]}),
        )
        .await;
        let mut saw_command = false;
        loop {
            match self.event().await {
                AcpEvent::AvailableCommands(items) => saw_command = items[0].0 == "inspect",
                AcpEvent::Models { current, .. } if current == "a" => break,
                AcpEvent::Error(err) => panic!("{err}"),
                _ => {}
            }
        }
        assert!(saw_command);
    }

    async fn close(mut self) {
        self.send(DriverCmd::Shutdown);
        assert!(self.incoming.next_line().await.unwrap().is_none());
    }
}

fn config(category: &str, id: &str, value: &str) -> Value {
    json!({"id":id,"name":id,"category":category,"type":"select","currentValue":value,
        "options":[{"name":"Alpha","value":"a"},{"name":"Beta","value":"b"}]})
}

mod v2;

async fn exercise<F: std::future::Future<Output = ()>>(agent: impl FnOnce(Peer) -> F) {
    exercise_protocol(Protocol::V1, agent).await;
}

async fn exercise_protocol<F: std::future::Future<Output = ()>>(
    protocol: Protocol,
    agent: impl FnOnce(Peer) -> F,
) {
    let (server, client) = tokio::io::duplex(8192);
    let (reader, outgoing) = tokio::io::split(server);
    let (read, write) = tokio::io::split(client);
    let transport = agent_client_protocol::ByteStreams::new(write.compat_write(), read.compat());
    let (commands, rx) = tokio::sync::mpsc::unbounded_channel();
    let (events, replies) = std::sync::mpsc::channel();
    let client = async {
        let dir = std::env::temp_dir();
        let result = match protocol {
            Protocol::V1 => session(transport, "fixture", dir, rx, events.clone()).await,
            Protocol::V2Preview => {
                preview::session(transport, dir, rx, events.clone(), Duration::from_secs(3)).await
            }
        };
        if let Err(err) = result {
            events.send(AcpEvent::Error(err.to_string())).unwrap();
        }
    };
    let peer = Peer {
        incoming: BufReader::new(reader).lines(),
        outgoing,
        commands,
        events: replies,
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(client, agent(peer));
    })
    .await
    .expect("duplex fixture stalled");
}

#[tokio::test]
async fn loads_one_history_then_switches_prompt_cancel_and_dynamic_config_ids() {
    async fn check(mut agent: Peer) {
        agent.start(true).await;
        agent.send(DriverCmd::LoadSession("saved".into()));
        let req = agent.expect("session/load").await;
        assert_eq!(req["params"]["sessionId"], "saved");
        agent.text("saved", "user", "Hello").await;
        agent.text("saved", "agent", "Good").await;
        agent.text("other", "agent", "poison").await;
        agent.text("saved", "agent", " day").await;
        agent
            .reply(
                &req,
                json!({"configOptions":[config("mode","role","a"),config("model","engine","b")],
          "modes":{"currentModeId":"old","availableModes":[]}}),
            )
            .await;
        let AcpEvent::SessionRestored { id, history } = agent.event().await else {
            panic!()
        };
        assert_eq!(id, "saved");
        assert!(
            matches!(history.as_slice(),[AcpEvent::UserText(q),AcpEvent::AgentText(a)] if q=="Hello" && a=="Good day")
        );
        assert!(matches!(agent.event().await, AcpEvent::SettingsReset));
        assert!(matches!(agent.event().await,AcpEvent::Models{current,..} if current=="b"));
        assert!(matches!(agent.event().await,AcpEvent::Modes{current,..} if current=="a"));
        agent.send(DriverCmd::SetMode("b".into()));
        let req = agent.expect("session/set_config_option").await;
        assert_eq!(
            req["params"],
            json!({"sessionId":"saved","configId":"role","value":"b"})
        );
        agent
            .reply(
                &req,
                json!({"configOptions":[config("mode","role","b"),config("model","gpu","b")]}),
            )
            .await;
        agent.update("saved",json!({"sessionUpdate":"config_option_update","configOptions":[config("model","node","a")]})).await;
        assert!(matches!(agent.event().await, AcpEvent::SettingsReset));
        assert!(matches!(agent.event().await,AcpEvent::Models{current,..} if current=="b"));
        assert!(matches!(agent.event().await,AcpEvent::Modes{current,..} if current=="b"));
        assert!(matches!(agent.event().await, AcpEvent::SettingsReset));
        assert!(matches!(agent.event().await,AcpEvent::Models{current,..} if current=="a"));
        agent.send(DriverCmd::SetModel("b".into()));
        let req = agent.expect("session/set_config_option").await;
        assert_eq!(
            req["params"],
            json!({"sessionId":"saved","configId":"node","value":"b"})
        );
        agent.reply(&req, json!({"configOptions":[]})).await;
        assert!(matches!(agent.event().await,AcpEvent::ModelSelected(current) if current=="b"));
        agent.send(DriverCmd::Prompt("go".into()));
        let prompt = agent.expect("session/prompt").await;
        assert_eq!(prompt["params"]["sessionId"], "saved");
        agent.text("first", "agent", "late").await;
        agent.text("saved", "agent", "live").await;
        assert!(matches!(agent.event().await,AcpEvent::AgentText(t) if t=="live"));
        agent.send(DriverCmd::LoadSession("busy".into()));
        assert!(matches!(agent.event().await, AcpEvent::ResumeFailed(_)));
        agent.send(DriverCmd::Cancel);
        let cancel = agent.expect("session/cancel").await;
        assert_eq!(cancel["params"]["sessionId"], "saved");
        agent.text("saved", "agent", "late").await;
        agent
            .reply(&prompt, json!({"stopReason":"cancelled"}))
            .await;
        assert!(matches!(agent.event().await, AcpEvent::TurnEnded(_)));
        agent.close().await;
    }
    exercise(check).await;
}

#[tokio::test]
async fn unsupported_or_failed_load_preserves_the_live_session() {
    for can_load in [false, true] {
        async fn check(mut agent: Peer, can_load: bool) {
            agent.start(can_load).await;
            agent.send(DriverCmd::LoadSession("bad".into()));
            if can_load {
                let req = agent.expect("session/load").await;
                agent.text("bad", "user", "partial").await;
                agent.write(json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32602,"message":"missing"}})).await;
            }
            assert!(matches!(agent.event().await, AcpEvent::ResumeFailed(_)));
            agent.send(DriverCmd::Prompt("again".into()));
            let prompt = agent.expect("session/prompt").await;
            assert_eq!(prompt["params"]["sessionId"], "first");
            agent.text("bad", "agent", "stale").await;
            agent.text("first", "agent", "valid").await;
            agent.reply(&prompt, json!({"stopReason":"end_turn"})).await;
            assert!(matches!(agent.event().await,AcpEvent::AgentText(t) if t=="valid"));
            assert!(matches!(agent.event().await, AcpEvent::TurnEnded(_)));
            agent.close().await;
        }
        exercise(|agent| check(agent, can_load)).await;
    }
}

#[tokio::test]
async fn permissions_do_not_block_notifications_and_cancel_resolves_every_ticket() {
    use super::super::PermissionChoice;
    async fn check(mut agent: Peer) {
        agent.start(true).await;
        agent.send(DriverCmd::Prompt("go".into()));
        let prompt = agent.expect("session/prompt").await;
        agent.request(101, "first").await;
        agent.request(102, "first").await;
        agent.request(103, "other").await;
        agent.text("first", "agent", "streaming").await;
        let AcpEvent::Permission { id, title, .. } = agent.event().await else {
            panic!()
        };
        assert_eq!(title, "command 101");
        assert!(matches!(agent.event().await,AcpEvent::AgentText(t) if t=="streaming"));
        let wrong = agent.read().await;
        assert_eq!(wrong["id"], 103);
        assert_eq!(wrong["result"]["outcome"]["outcome"], "cancelled");
        agent.send(DriverCmd::Permission {
            id,
            choice: PermissionChoice::Selected("no".into()),
        });
        let denied = agent.read().await;
        assert_eq!(denied["id"], 101);
        assert_eq!(denied["result"]["outcome"]["optionId"], "no");
        let AcpEvent::Permission {
            id: second, title, ..
        } = agent.event().await
        else {
            panic!()
        };
        assert_ne!(id, second);
        assert_eq!(title, "command 102");
        agent.send(DriverCmd::Permission {
            id,
            choice: PermissionChoice::Selected("yes".into()),
        });
        agent.request(104, "first").await;
        agent.text("first", "agent", "ready").await;
        assert!(matches!(agent.event().await,AcpEvent::AgentText(t) if t=="ready"));
        agent.send(DriverCmd::Cancel);
        for number in [102, 104] {
            let cancelled = agent.read().await;
            assert_eq!(cancelled["id"], number);
            assert_eq!(cancelled["result"]["outcome"]["outcome"], "cancelled");
        }
        agent.expect("session/cancel").await;
        assert!(matches!(agent.event().await, AcpEvent::PermissionsCleared));
        agent
            .reply(&prompt, json!({"stopReason":"cancelled"}))
            .await;
        assert!(matches!(agent.event().await, AcpEvent::TurnEnded(_)));
        agent.close().await;
    }
    exercise(check).await;
}

#[tokio::test]
async fn wrong_version_never_creates_a_session() {
    async fn check(mut agent: Peer) {
        let init = agent.expect("initialize").await;
        agent
            .reply(&init, json!({"protocolVersion":2,"agentCapabilities":{}}))
            .await;
        assert!(matches!(agent.event().await,AcpEvent::Error(t) if t.contains("version")));
        assert!(agent.incoming.next_line().await.unwrap().is_none());
    }
    exercise(check).await;
}
