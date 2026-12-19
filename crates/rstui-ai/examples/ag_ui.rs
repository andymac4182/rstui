//! Decode a fragmented tool approval into live controls. This offline
//! replay simulates pressing N and prints the payload for the next run.
//! `cargo run -p rstui-ai --features ag-ui --example ag_ui`
use rstui_ai::{
    Conversation, PendingActions, PendingIntent, RunStatus,
    ag_ui::{Framing, Reply, Session},
};
use rstui_core::{KeyCode, Rect, ScrollState, Terminal, TestBackend};
use rstui_widgets::Block;

const STREAM: &str = r#"{"type":"RUN_STARTED","threadId":"dispatch","runId":"draft"}
{"type":"TEXT_MESSAGE_CHUNK","messageId":"note","delta":"Drafted a summary for the **engineering** channel."}
{"type":"TOOL_CALL_CHUNK","toolCallId":"share","toolCallName":"post_message","parentMessageId":"note","delta":"{\"channel\":\"engineering\"}"}
{"type":"RUN_FINISHED","threadId":"dispatch","runId":"draft","outcome":{"type":"interrupt","interrupts":[{"id":"share-now","reason":"tool_call","toolCallId":"share","message":"Send the summary?"}]}}
"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = Session::new("dispatch");
    let worker = session.start("draft", Framing::Ndjson)?;
    for chunk in STREAM.as_bytes().chunks(13) {
        session.feed(worker, chunk)?;
    }
    session.finish(worker)?;
    let mut terminal = Terminal::new(TestBackend::new(68, 14))?;
    let scroll = ScrollState::new();
    let pending = PendingActions::new(session.approvals()).detail_rows(3);
    let controls = Rect::new(2, 8, 64, 5);
    terminal.draw(|frame| {
        frame.render_widget(
            Block::bordered().title_str(" Outbox   /   Draft "),
            frame.area(),
        );
        frame.render_widget(
            RunStatus::new(session.run()).detail("Review delivery"),
            Rect::new(2, 1, 64, 1),
        );
        frame.render_widget(
            Conversation::new(session.messages(), &scroll),
            Rect::new(2, 3, 64, 5),
        );
        frame.render_widget(pending, controls);
    })?;
    print!("{}", terminal.backend());
    let Some(PendingIntent::Decide(ticket, intent)) =
        pending.action_key(KeyCode::Char('n'), controls)
    else {
        return Err("missing decision".into());
    };
    let reply = Reply::decide(ticket, intent);
    let next = session.resume("reviewed", Framing::Ndjson, &[reply], |item, value| {
        item.id() == "share-now" && value["approved"].is_boolean()
    })?;
    assert_eq!(next.input["resume"][0]["payload"]["approved"], false);
    println!("{}", serde_json::to_string_pretty(&next.input["resume"])?);
    Ok(())
}
