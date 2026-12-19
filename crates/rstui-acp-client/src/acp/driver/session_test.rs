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
