//! V2 preview invariants on a real framed ACP connection.
use super::{AcpEvent, DriverCmd, Peer, Protocol, Value, exercise_protocol, json};
use crate::acp::{Elicitation, PermissionChoice, Review};

async fn exercise<F: std::future::Future<Output = ()>>(agent: impl FnOnce(Peer) -> F) {
    exercise_protocol(Protocol::V2Preview, agent).await
}

impl Peer {
    async fn start_preview(&mut self) {
        let init = self.expect("initialize").await;
        assert_eq!(init["params"]["protocolVersion"], 2);
        let support = &init["params"]["capabilities"]["elicitation"];
        assert!(support["url"].is_object() && support["form"].is_object());
        self.reply(
            &init,
            json!({"protocolVersion":2,"info":{"name":"test","version":"0"}}),
        )
        .await;
        let new = self.expect("session/new").await;
        self.reply(&new, json!({"sessionId":"first"})).await;
        loop {
            match self.event().await {
                AcpEvent::Status(s) if s == "session ready" => break,
                AcpEvent::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
    }

    async fn prompt_preview(&mut self, session: &str) {
        self.send(DriverCmd::Prompt("hello".into()));
        let prompt = self.expect("session/prompt").await;
        assert_eq!(prompt["params"]["sessionId"], session);
        self.reply(&prompt, json!({"messageId":"user-1"})).await;
        self.update(
            session,
            json!({"sessionUpdate":"state_update","state":"running"}),
        )
        .await;
    }

    async fn idle(&mut self, session: &str) {
        self.update(
            session,
            json!({"sessionUpdate":"state_update","state":"idle","stopReason":"end_turn"}),
        )
        .await;
        assert!(matches!(self.event().await, AcpEvent::TurnEnded(_)));
    }

    async fn finish_preview(mut self, session: &str) {
        self.send(DriverCmd::Shutdown);
        let request = self.expect("session/close").await;
        assert_eq!(request["params"]["sessionId"], session);
        self.reply(&request, json!({})).await;
        assert!(self.incoming.next_line().await.unwrap().is_none());
    }

    async fn ask(&mut self, id: u64, session: &str) {
        self.write(json!({"jsonrpc":"2.0","id":id,"method":"session/request_permission","params":{
            "sessionId":session,"title":"Allow build","subject":{"type":"tool_call","toolCall":{"toolCallId":"build"}},
            "options":[{"optionId":"yes","name":"Allow","kind":"allow_once"}]}})).await;
    }

    async fn form(&mut self, id: u64) {
        self.write(json!({"jsonrpc":"2.0","id":id,"method":"elicitation/create","params":{
            "sessionId":"first","mode":"form","message":"Tag",
            "requestedSchema":{"type":"object","properties":{"tag":{"type":"string"}},"required":["tag"]}}})).await;
    }

    async fn link(&mut self, id: u64, url: &str) {
        self.write(json!({"jsonrpc":"2.0","id":id,"method":"elicitation/create","params":{
            "sessionId":"first","mode":"url","message":"Connect","elicitationId":"sign-in","url":url}})).await;
    }

    async fn result(&mut self, id: u64) -> Value {
        let event = self.read().await;
        assert_eq!(event["id"], id, "{event}");
        event["result"].clone()
    }
}

#[tokio::test]
async fn lower_version_requires_an_explicit_reconnect() {
    exercise(|mut agent| async move {
        let init = agent.expect("initialize").await;
        agent
            .reply(&init, json!({"protocolVersion":1,"agentCapabilities":{}}))
            .await;
        let event = agent.event().await;
        assert!(
            matches!(event,AcpEvent::Error(ref err) if err.contains("lower version")),
            "{event:?}"
        );
        assert!(agent.incoming.next_line().await.unwrap().is_none());
    })
    .await;
}

#[tokio::test]
async fn ack_does_not_finish_a_turn_and_an_idle_state_does() {
    exercise(|mut agent| async move {
        agent.start_preview().await;
        agent.prompt_preview("first").await;
        let update = json!({"sessionUpdate":"agent_message_chunk","messageId":"out-1","content":{"type":"text","text":"early"}});
        agent.update("other",update.clone()).await;
        agent.update("first",update).await;
        agent.update("first",json!({"sessionUpdate":"agent_message","messageId":"out-1","content":[{"type":"text","text":"full"}]})).await;
        assert!(matches!(agent.event().await,AcpEvent::Fragment {id,text,replace:false,..} if &*id=="out-1" && text=="early"));
        assert!(matches!(agent.event().await,AcpEvent::Fragment {id,text,replace:true,..} if &*id=="out-1" && text=="full"));
        agent.idle("first").await;
        agent.finish_preview("first").await;
    }).await;
}

#[tokio::test]
async fn one_question_at_a_time_with_ticket_checks_and_withdrawal() {
    exercise(|mut agent| async move {
        agent.start_preview().await;
        agent.prompt_preview("first").await;
        agent.ask(40, "other").await;
        assert_eq!(agent.result(40).await["outcome"]["outcome"], "cancelled");
        agent.ask(41, "first").await;
        agent.form(42).await;
        agent.link(43, "https://example.invalid/callback").await;
        let AcpEvent::Permission { id, .. } = agent.event().await else {
            panic!("missing permission")
        };
        agent.send(DriverCmd::Review {
            id,
            choice: Review::Decline,
        });
        agent.send(DriverCmd::Permission {
            id,
            choice: PermissionChoice::Selected("absent".into()),
        });
        assert_eq!(agent.result(41).await["outcome"]["outcome"], "cancelled");
        let AcpEvent::Elicitation {
            id,
            prompt: Elicitation::Form(_),
            ..
        } = agent.event().await
        else {
            panic!("missing form")
        };
        agent
            .write(json!({"jsonrpc":"2.0","method":"$/cancel_request","params":{"requestId":42}}))
            .await;
        assert_eq!(agent.result(42).await["action"], "cancel");
        assert!(matches!(agent.event().await, AcpEvent::PermissionsCleared));
        agent.send(DriverCmd::Review {
            id,
            choice: Review::Cancel,
        });
        let AcpEvent::Elicitation {
            id,
            prompt: Elicitation::Url { origin, .. },
            ..
        } = agent.event().await
        else {
            panic!("missing link")
        };
        assert_eq!(origin, "https://example.invalid");
        agent.send(DriverCmd::Review {
            id,
            choice: Review::AcceptUrl,
        });
        assert_eq!(agent.result(43).await, json!({"action":"accept"}));
        agent.idle("first").await;
        agent.finish_preview("first").await;
    })
    .await;
}

#[tokio::test]
async fn cancel_resolves_the_entire_queue_and_drops_late_content() {
    exercise(|mut agent| async move {
        agent.start_preview().await;
        agent.prompt_preview("first").await;
        agent.form(50).await;
        agent.ask(51,"first").await;
        agent.update("first",json!({"sessionUpdate":"state_update","state":"requires_action"})).await;
        assert!(matches!(agent.event().await,AcpEvent::Elicitation{..}));
        assert!(matches!(agent.event().await,AcpEvent::Status(_)));
        agent.send(DriverCmd::Cancel);
        assert!(matches!(agent.event().await,AcpEvent::PermissionsCleared));
        assert_eq!(agent.result(50).await["action"],"cancel");
        assert_eq!(agent.result(51).await["outcome"]["outcome"],"cancelled");
        agent.expect("session/cancel").await;
        agent.update("first",json!({"sessionUpdate":"agent_message_chunk","messageId":"out","content":{"type":"text","text":"late"}})).await;
        agent.form(52).await;
        assert_eq!(agent.result(52).await["action"],"cancel");
        agent.idle("first").await;
        agent.finish_preview("first").await;
    }).await;
}

#[tokio::test]
async fn invalid_inputs_are_protocol_errors() {
    exercise(|mut agent| async move {
        agent.start_preview().await;
        agent.prompt_preview("first").await;
        for target in [
            "file:///tmp",
            "http://example.invalid",
            "https://name@example.invalid/path",
        ] {
            agent.link(53, target).await;
            assert_eq!(agent.read().await["error"]["code"], -32602);
        }
        agent
            .write(
                json!({"jsonrpc":"2.0","id":54,"method":"elicitation/create","params":{
                "sessionId":"first","mode":"form","message":"Tag",
                "requestedSchema":{"type":"object","properties":{
                    "release":{"type":"object","properties":{"tag":{"type":"string"}}}
                }}}}),
            )
            .await;
        assert_eq!(agent.read().await["error"]["code"], -32602);
        for value in [
            json!({"tag":{"nested":true}}),
            json!({"tag":[1]}),
            json!({"tag":null}),
        ] {
            agent.form(54).await;
            let AcpEvent::Elicitation { id, .. } = agent.event().await else {
                panic!("missing form")
            };
            agent.send(DriverCmd::Review {
                id,
                choice: Review::Answers(value),
            });
            assert_eq!(agent.read().await["error"]["code"], -32602);
        }
        agent.form(54).await;
        let AcpEvent::Elicitation { id, .. } = agent.event().await else {
            panic!("missing form")
        };
        agent.send(DriverCmd::Review {
            id,
            choice: Review::Invalid,
        });
        assert_eq!(agent.read().await["error"]["code"], -32602);
        agent.idle("first").await;
        agent.finish_preview("first").await;
    })
    .await;
}

#[tokio::test]
async fn typed_partial_updates_keep_usage_and_move_patch_text() {
    exercise(|mut agent| async move {
        agent.start_preview().await;
        agent.prompt_preview("first").await;
        agent.update("first", json!({"sessionUpdate":"usage_update","used":17,"size":99})).await;
        assert!(matches!(agent.event().await, AcpEvent::Usage{used:17,size:99}));
        agent.update("first", json!({"sessionUpdate":"usage_update","size":120})).await;
        assert!(matches!(agent.event().await, AcpEvent::Usage{used:17,size:120}));
        agent.update("first", json!({"sessionUpdate":"usage_update","used":null})).await;
        assert!(matches!(agent.event().await, AcpEvent::UsageCleared));
        agent.update("first", json!({"sessionUpdate":"tool_call_update","toolCallId":"call","title":"Edit",
            "status":"paused","rawInput":{"name":"dir\nfile"},"content":[{"type":"diff",
            "changes":[{"operation":"add","path":"/dir/file"}],"patch":{"format":"git_patch","text":"+file"}}]})).await;
        let AcpEvent::ToolCallUpdate(patch) = agent.event().await else { panic!("missing tool update") };
        assert_eq!(patch.input.as_deref(),Some("name=dir file"));
        assert_eq!(patch.status,Some(crate::acp::ToolStatus::Paused));
        assert!(matches!(&patch.body.unwrap()[..],[crate::acp::ToolBody::Diff{path,text}] if path=="/dir/file" && text=="+file"));
        agent.update("first", json!({"sessionUpdate":"tool_call_update","toolCallId":"call","status":"cancelled","rawInput":null})).await;
        let AcpEvent::ToolCallUpdate(patch) = agent.event().await else { panic!("missing tool update") };
        assert_eq!(patch.input.as_deref(),Some(""));
        assert!(patch.body.is_none());
        assert_eq!(patch.status,Some(crate::acp::ToolStatus::Cancelled));
        agent.idle("first").await;
        agent.finish_preview("first").await;
    }).await;
}

#[tokio::test]
async fn paginated_list_is_scoped_and_a_rejected_resume_keeps_the_session() {
    exercise(|mut agent| async move {
        agent.start_preview().await;
        agent.send(DriverCmd::ListSessions);
        let page = agent.expect("session/list").await;
        let dir=&page["params"]["cwd"];
        let item=json!({"sessionId":"old","cwd":dir,"title":"Earlier"});
        agent.reply(&page,json!({"sessions":[item,{"sessionId":"wrong","cwd":"/unrelated"}],"nextCursor":"another"})).await;
        let page=agent.expect("session/list").await;
        assert_eq!(page["params"]["cursor"],"another");
        agent.reply(&page,json!({"sessions":[item]})).await;
        let AcpEvent::RemoteSessions(items)=agent.event().await else { panic!("missing list") };
        assert_eq!(items.len(),1);
        assert_eq!(items[0].id,"old");
        agent.send(DriverCmd::LoadSession("old".into()));
        let load=agent.expect("session/resume").await;
        agent.write(json!({"jsonrpc":"2.0","id":load["id"],"error":{"code":-32602,"message":"gone"}})).await;
        assert!(matches!(agent.event().await,AcpEvent::ResumeFailed(err) if err.contains("gone")));
        agent.prompt_preview("first").await;
        agent.idle("first").await;
        agent.finish_preview("first").await;
    }).await;
}
