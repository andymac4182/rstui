//! Fragmented transports, replay, cancellation and atomic response batches.
#![cfg(feature = "ag-ui")]
use rstui_ai::{
    ConfirmationIntent, RunPhase, StreamState, ToolState, UiPart,
    ag_ui::{Error, Framing, Limits, Reply, Session},
};
use rstui_core::RequestId;
use serde_json::{Value, json};

fn started(run: &str) -> Value {
    json!({"type":"RUN_STARTED","threadId":"t","runId":run})
}
fn end(run: &str) -> Value {
    json!({"type":"RUN_FINISHED","threadId":"t","runId":run})
}
fn send(s: &mut Session, w: RequestId, v: &Value) -> Result<(), Error> {
    let mut bytes = serde_json::to_vec(v).unwrap();
    bytes.push(b'\n');
    s.feed(w, &bytes).map(drop)
}
fn begin() -> (Session, RequestId) {
    let mut s = Session::new("t");
    let w = s.start("one", Framing::Ndjson).unwrap();
    send(&mut s, w, &started("one")).unwrap();
    (s, w)
}
fn tool(s: &mut Session, w: RequestId, id: &str, parent: &str) {
    send(s,w,&json!({"type":"TOOL_CALL_START","toolCallId":id,"toolCallName":"preview","parentMessageId":parent})).unwrap();
    send(
        s,
        w,
        &json!({"type":"TOOL_CALL_ARGS","toolCallId":id,"delta":"{\"n\":1}"}),
    )
    .unwrap();
    send(s, w, &json!({"type":"TOOL_CALL_END","toolCallId":id})).unwrap();
}
fn interrupt(items: Value) -> Value {
    let mut finished = end("one");
    finished["outcome"] = json!({"type":"interrupt"});
    finished["outcome"]["interrupts"] = items;
    finished
}

#[test]
fn every_byte_split_and_crlf_multiline_sse_replay() {
    let stream=concat!(
        "\u{feff}: hello\r\n",
        "data: {\"type\":\"RUN_STARTED\",\r\n",
        "data: \"threadId\":\"t\",\"runId\":\"one\"}\r\n\r\n",
        "id: a\rdata: {\"type\":\"TEXT_MESSAGE_START\",\"messageId\":\"m\",\"role\":\"assistant\"}\r\r",
        "id:b\ndata:{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m\",\"delta\":\"β😄\"}\n\n",
        "id:b\ndata:{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m\",\"delta\":\"β😄\"}\n\n",
        "data:{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m\",\"delta\":\"!\"}\n\n",
        "data:{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m\",\"delta\":\"!\"}\n\n",
        "data:{\"type\":\"TEXT_MESSAGE_END\",\"messageId\":\"m\"}\n\n",
        "data:{\"type\":\"RUN_FINISHED\",\"threadId\":\"t\",\"runId\":\"one\",\"result\":42}\r\n\r\n",
        "data:[DONE]\n\n"
    ).as_bytes();
    for split in 0..=stream.len() {
        let mut s = Session::new("t");
        let worker = s.start("one", Framing::Sse).unwrap();
        let a = s.feed(worker, &stream[..split]).unwrap();
        let b = s.feed(worker, &stream[split..]).unwrap();
        s.finish(worker).unwrap();
        assert_eq!(a.applied + b.applied, 7);
        assert_eq!(s.messages()[0].text(), "β😄!!");
        assert_eq!(s.run().phase(), RunPhase::Complete);
        assert_eq!(s.result(), Some(&json!(42)));
        assert_eq!(s.last_event_id(), Some("b"));
    }
}

#[test]
fn chunk_expansion_quoted_input_parallel_calls_and_result_ids() {
    let (mut s, w) = begin();
    for event in [
        json!({"type":"TEXT_MESSAGE_CHUNK","messageId":"a","delta":"Hello"}),
        json!({"type":"TEXT_MESSAGE_CHUNK","delta":"\n界"}),
        json!({"type":"TEXT_MESSAGE_CHUNK","messageId":"b","delta":"World"}),
        json!({"type":"TOOL_CALL_START","toolCallId":"x","toolCallName":"left","parentMessageId":"a"}),
        json!({"type":"TOOL_CALL_START","toolCallId":"y","toolCallName":"right","parentMessageId":"a"}),
        json!({"type":"TOOL_CALL_ARGS","toolCallId":"y","delta":"{\"r\":"}),
        json!({"type":"TOOL_CALL_ARGS","toolCallId":"x","delta":"{\"l\":1}"}),
        json!({"type":"TOOL_CALL_ARGS","toolCallId":"y","delta":"2}"}),
        json!({"type":"TOOL_CALL_END","toolCallId":"y"}),
        json!({"type":"TOOL_CALL_END","toolCallId":"x"}),
        json!({"type":"TOOL_CALL_RESULT","toolCallId":"x","messageId":"rx","content":"ok"}),
        json!({"type":"TOOL_CALL_RESULT","toolCallId":"y","messageId":"ry","content":"rejected","error":"limit"}),
        json!({"type":"TOOL_CALL_CHUNK","toolCallId":"z","toolCallName":"both","delta":"{\"name\":"}),
        json!({"type":"TOOL_CALL_CHUNK","delta":"\"🗂️\"}"}),
        json!({"type":"TOOL_CALL_CHUNK","toolCallId":"other","toolCallName":"empty"}),
    ] {
        for b in format!("{event}\r\n").as_bytes() {
            s.feed(w, std::slice::from_ref(b)).unwrap();
        }
    }
    s.feed(w, &serde_json::to_vec(&end("one")).unwrap())
        .unwrap();
    s.finish(w).unwrap();
    assert_eq!(s.messages()[0].text(), "Hello\n界");
    assert!(matches!(
        s.messages()[1].parts[0],
        UiPart::Text {
            state: StreamState::Done,
            ..
        }
    ));
    assert_eq!(s.messages()[0].tool_parts().count(), 2);
    assert_eq!(s.tool("x").unwrap().input, Some(json!({"l":1})));
    assert_eq!(s.tool("x").unwrap().state, ToolState::OutputAvailable);
    assert_eq!(s.tool("y").unwrap().input, Some(json!({"r":2})));
    assert_eq!(s.tool("y").unwrap().state, ToolState::OutputError);
    assert_eq!(s.tool("z").unwrap().input, Some(json!({"name":"🗂️"})));
    assert_eq!(s.tool("other").unwrap().input, Some(json!({})));
}

#[test]
fn reconnect_isolates_old_worker_and_preserves_record_ids() {
    let (mut s, w) = begin();
    let a = json!({"eventId":"1","type":"TEXT_MESSAGE_CHUNK","messageId":"a","delta":"a"});
    send(&mut s, w, &a).unwrap();
    s.feed(w, b"{\"type\":").unwrap();
    assert!(s.disconnect(w));
    let fresh = s.reconnect(Framing::Ndjson).unwrap();
    assert_eq!(s.feed(w, &[255, 0, 1]), Err(Error::Stale));
    send(&mut s, fresh, &a).unwrap();
    send(
        &mut s,
        fresh,
        &json!({"type":"TEXT_MESSAGE_CHUNK","eventId":"2","delta":"a"}),
    )
    .unwrap();
    assert_eq!(s.run().phase(), RunPhase::Streaming);
    send(&mut s, fresh, &end("old")).unwrap();
    assert_eq!(s.run().current(), Some(fresh));
    assert_eq!(s.messages()[0].text(), "aa");
    assert_eq!(s.stop(), Some(fresh));
    assert_eq!(s.feed(fresh, b"late"), Err(Error::Stale));
    assert_eq!(s.start("one", Framing::Ndjson), Err(Error::Duplicate));
    let next = s.start("two", Framing::Ndjson).unwrap();
    send(&mut s, next, &started("two")).unwrap();
    send(
        &mut s,
        next,
        &json!({"type":"TEXT_MESSAGE_CHUNK","eventId":"1","messageId":"b","delta":"b"}),
    )
    .unwrap();
    assert_eq!(s.messages()[1].text(), "b");
}

#[test]
fn limits_incomplete_sse_bad_tool_and_remote_failure_are_terminal_or_reconnectable() {
    let mut s = Session::with_limits(
        "t",
        Limits {
            record_bytes: 128,
            text_bytes: 2,
            ..Limits::default()
        },
    );
    let w = s.start("one", Framing::Sse).unwrap();
    s.feed(w, format!("data: {}\n", started("one")).as_bytes())
        .unwrap();
    assert_eq!(s.finish(w), Err(Error::Incomplete));
    assert_eq!(s.run().phase(), RunPhase::Disconnected);
    let w = s.reconnect(Framing::Ndjson).unwrap();
    send(&mut s, w, &started("one")).unwrap();
    assert_eq!(
        send(
            &mut s,
            w,
            &json!({"type":"TEXT_MESSAGE_CHUNK","messageId":"m","delta":"abc"})
        ),
        Err(Error::Limit)
    );
    assert_eq!(s.run().phase(), RunPhase::Failed);
    let w = s.start("two", Framing::Ndjson).unwrap();
    assert_eq!(s.feed(w, &[b'a'; 129]), Err(Error::Limit));
    let w = s.start("three", Framing::Ndjson).unwrap();
    send(&mut s, w, &started("three")).unwrap();
    send(
        &mut s,
        w,
        &json!({"type":"TOOL_CALL_CHUNK","toolCallId":"a","toolCallName":"read","delta":"{"}),
    )
    .unwrap();
    assert_eq!(send(&mut s, w, &end("three")), Err(Error::Malformed));
    assert!(s.approvals().is_empty());
    assert_eq!(s.run().phase(), RunPhase::Failed);
    let w = s.start("four", Framing::Ndjson).unwrap();
    send(
        &mut s,
        w,
        &json!({"type":"RUN_ERROR","message":"Busy","code":"429"}),
    )
    .unwrap();
    assert_eq!(s.failure().unwrap()["message"], "Busy");
    assert_eq!(s.run().phase(), RunPhase::Failed);
}

#[test]
fn resume_is_all_or_none_denials_and_cancellations_are_distinct() {
    let (mut s, w) = begin();
    tool(&mut s, w, "x", "m");
    tool(&mut s, w, "y", "m");
    send(
        &mut s,
        w,
        &json!({"type":"STATE_SNAPSHOT","snapshot":{"cart":[2]}}),
    )
    .unwrap();
    send(&mut s,w,&interrupt(json!([
        {"id":"i","reason":"tool_call","toolCallId":"x","message":"Send?","expiresAt":"2099-01-01T00:00:00+10:00"},
        {"id":"j","reason":"tool_call","toolCallId":"y"},
        {"id":"k","reason":"input","responseSchema":{"type":"string"}}
    ]))).unwrap();
    assert_eq!(s.run().phase(), RunPhase::Paused);
    assert_eq!(s.start("other", Framing::Sse), Err(Error::Order));
    assert_eq!(s.approvals().len(), 2);
    let a = s.interrupts()[0].ticket();
    let b = s.interrupts()[1].ticket();
    let c = s.interrupts()[2].ticket();
    assert_eq!(s.approvals().item(0).unwrap().id, a);
    assert!(s.select_approval(1, b));
    let replies = [
        Reply::cancel(c),
        Reply::decide(b, ConfirmationIntent::Deny),
        Reply::decide(a, ConfirmationIntent::Approve),
    ];
    for (bad, reason) in [
        (vec![Reply::cancel(c)], Error::IncompleteReplies),
        (
            vec![Reply::cancel(a), Reply::cancel(b), Reply::cancel(b)],
            Error::Duplicate,
        ),
        (
            vec![
                Reply::cancel(a),
                Reply::cancel(b),
                Reply::cancel(RequestId::next()),
            ],
            Error::Stale,
        ),
        (
            vec![
                Reply::resolve(a, json!({"approved":false,"editedArgs":{}})),
                Reply::cancel(b),
                Reply::cancel(c),
            ],
            Error::Rejected,
        ),
    ] {
        assert_eq!(
            s.resume("two", Framing::Ndjson, &bad, |_, _| true)
                .unwrap_err(),
            reason
        );
    }
    assert_eq!(
        s.resume("two", Framing::Ndjson, &replies, |item, _| item.id() != "j")
            .unwrap_err(),
        Error::Rejected
    );
    assert_eq!(s.approvals().len(), 2);
    assert_eq!(s.tool("x").unwrap().state, ToolState::ApprovalRequested);
    let continuation = s
        .resume("two", Framing::Ndjson, &replies, |_, _| true)
        .unwrap();
    assert_eq!(continuation.input["threadId"], "t");
    assert_eq!(continuation.input["runId"], "two");
    assert_eq!(continuation.input["state"], json!({"cart":[2]}));
    assert_eq!(
        continuation.input["messages"][0]["toolCalls"][1]["function"]["arguments"],
        "{\"n\":1}"
    );
    assert_eq!(
        continuation.input["resume"],
        json!([
            {"interruptId":"i","status":"resolved","payload":{"approved":true}},
            {"interruptId":"j","status":"resolved","payload":{"approved":false}},
            {"interruptId":"k","status":"cancelled"}
        ])
    );
    assert_eq!(s.tool("x").unwrap().state, ToolState::ApprovalResponded);
    assert_eq!(s.tool("y").unwrap().state, ToolState::OutputDenied);
    assert!(s.approvals().is_empty());
    assert_eq!(s.feed(w, b"late"), Err(Error::Stale));
    assert_eq!(
        s.resume("three", Framing::Ndjson, &replies, |_, _| true)
            .unwrap_err(),
        Error::Order
    );
    let fresh = continuation.worker;
    send(&mut s, fresh, &started("two")).unwrap();
    send(
        &mut s,
        fresh,
        &json!({"type":"TOOL_CALL_RESULT","toolCallId":"x","messageId":"out","content":"Done"}),
    )
    .unwrap();
    send(&mut s, fresh, &end("two")).unwrap();
    assert_eq!(s.tool("x").unwrap().output, Some(json!("Done")));
    assert_eq!(s.run().phase(), RunPhase::Complete);
}

#[test]
fn invalid_expired_old_and_cancelled_approvals_never_complete_a_new_call() {
    let (mut s, w) = begin();
    tool(&mut s, w, "ok", "p");
    let bad = interrupt(
        json!([{"id":"same","reason":"tool_call","toolCallId":"ok"},{"id":"bad","reason":"tool_call","toolCallId":"missing"}]),
    );
    assert_eq!(send(&mut s, w, &bad), Err(Error::Unknown));
    assert!(s.approvals().is_empty());
    assert_eq!(s.tool("ok").unwrap().state, ToolState::InputAvailable);
    let next = s.start("two", Framing::Ndjson).unwrap();
    send(&mut s, next, &started("two")).unwrap();
    let mut stale = interrupt(json!([{"id":"same","reason":"tool_call","toolCallId":"ok"}]));
    stale["runId"] = json!("two");
    assert_eq!(send(&mut s, next, &stale), Err(Error::Unknown));
    let (mut s, w) = begin();
    send(
        &mut s,
        w,
        &interrupt(json!([{"id":"same","reason":"form","expiresAt":"2000-01-02T12:00:00Z"}])),
    )
    .unwrap();
    let answer = Reply::resolve(s.interrupts()[0].ticket(), json!("yes"));
    assert_eq!(
        s.resume(
            "two",
            Framing::Ndjson,
            std::slice::from_ref(&answer),
            |_, _| true
        )
        .unwrap_err(),
        Error::Expired
    );
    assert_eq!(s.stop(), Some(w));
    assert!(s.interrupts().is_empty());
    assert_eq!(
        s.resume("two", Framing::Ndjson, &[answer], |_, _| true)
            .unwrap_err(),
        Error::Order
    );
}

#[test]
fn snapshots_deltas_and_approval_history_keep_roles_separate() {
    let (mut s, w) = begin();
    for event in [
        json!({"type":"STATE_SNAPSHOT","snapshot":{"n":2}}),
        json!({"type":"STATE_DELTA","delta":[{"op":"replace","path":"/n","value":3}]}),
        json!({"type":"ACTIVITY_SNAPSHOT","activityType":"standard-ui","messageId":"panel","content":{"data":{"ok":false}}}),
        json!({"type":"ACTIVITY_SNAPSHOT","activityType":"standard-ui","replace":false,"messageId":"panel","content":{}}),
        json!({"type":"ACTIVITY_DELTA","activityType":"standard-ui","messageId":"panel","patch":[{"op":"replace","path":"/data/ok","value":true}]}),
        json!({"type":"REASONING_MESSAGE_CHUNK","messageId":"local","delta":"Checking"}),
        json!({"type":"MESSAGES_SNAPSHOT","messages":[
            {"role":"user","id":"q","content":[{"type":"text","text":"Hello"}]},
            {"role":"assistant","id":"a","toolCalls":[{"id":"x","type":"function","function":{"name":"list","arguments":"{}"}}]},
            {"role":"tool","id":"done","toolCallId":"x","content":"Listed"}
        ]}),
        interrupt(json!([{"id":"i","reason":"ask"}])),
    ] {
        send(&mut s, w, &event).unwrap();
    }
    assert_eq!(s.activity("panel").unwrap().content()["data"]["ok"], true);
    assert_eq!(s.messages().len(), 3);
    assert_eq!(s.tool("x").unwrap().state, ToolState::OutputAvailable);
    let reply = Reply::resolve(s.interrupts()[0].ticket(), json!("answer"));
    let next = s
        .resume("two", Framing::Ndjson, &[reply], |_, value| {
            value.is_string()
        })
        .unwrap();
    let rows = next.input["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["content"][0]["text"], "Hello");
    assert_eq!(rows[2]["toolCallId"], "x");
    assert_eq!(next.input["state"]["n"], 3);
    send(&mut s, next.worker, &started("two")).unwrap();
    let invalid = json!({"type":"ACTIVITY_DELTA","activityType":"standard-ui","messageId":"panel","patch":[
        {"op":"replace","path":"/data/ok","value":false},{"op":"remove","path":"/absent"}]});
    assert!(matches!(
        send(&mut s, next.worker, &invalid),
        Err(Error::Patch(_))
    ));
    assert_eq!(s.activity("panel").unwrap().content()["data"]["ok"], true);
}

#[test]
fn all_json_escapes_utf16_pairs_and_utf8_limits_match_the_reference_decoder() {
    let fixtures = [
        r#""\/\\\"\t\n\b\f\r\u0000\u0001\uD83D\uDE00""#,
        r#""雪 β😄\u2028\u2029""#,
        r#""a\nb\nc""#,
        r#""\\u007f""#,
    ];
    let (mut s, w) = begin();
    let mut expected = String::new();
    send(
        &mut s,
        w,
        &json!({"type":"TEXT_MESSAGE_START","messageId":"m"}),
    )
    .unwrap();
    s.reserve_message("m", 512).unwrap();
    for raw in fixtures {
        let row =
            format!("{{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m\",\"delta\":{raw}}}\n");
        expected.push_str(&serde_json::from_str::<String>(raw).unwrap());
        for bytes in row.as_bytes().chunks(3) {
            s.feed(w, bytes).unwrap();
        }
        assert_eq!(s.messages()[0].text(), expected);
    }
    // An unpaired surrogate cannot leave the prefix appended.
    assert_eq!(s.feed(w,b"{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m\",\"delta\":\"prefix\\uD822\"}\n"),Err(Error::Malformed));
    assert_eq!(s.messages()[0].text(), expected);
    let mut s = Session::with_limits(
        "t",
        Limits {
            text_bytes: 3,
            ..Default::default()
        },
    );
    let w = s.start("one", Framing::Ndjson).unwrap();
    send(&mut s, w, &started("one")).unwrap();
    send(
        &mut s,
        w,
        &json!({"type":"TEXT_MESSAGE_CHUNK","messageId":"m","delta":"a"}),
    )
    .unwrap();
    assert_eq!(s.reserve_message("m", 3), Err(Error::Limit));
    assert_eq!(
        send(
            &mut s,
            w,
            &json!({"type":"TEXT_MESSAGE_CHUNK","delta":"x\nb"})
        ),
        Err(Error::Limit)
    );
    assert_eq!(s.messages()[0].text(), "a");
}

#[test]
fn tool_cancellation_and_a_generic_question_with_tool_metadata() {
    let (mut s, w) = begin();
    tool(&mut s, w, "c", "p");
    send(
        &mut s,
        w,
        &interrupt(json!([
            {"id":"stop","reason":"tool_call","toolCallId":"c"},
            {"id":"contact","reason":"user_input","toolCallId":"c"}
        ])),
    )
    .unwrap();
    assert_eq!(s.approvals().len(), 1);
    let stop = Reply::cancel(s.interrupts()[0].ticket());
    let note = Reply::resolve(s.interrupts()[1].ticket(), json!("tomorrow"));
    let next = s
        .resume("two", Framing::Ndjson, &[stop, note], |_, value| {
            value.is_string()
        })
        .unwrap();
    assert_eq!(
        next.input["resume"][0],
        json!({"interruptId":"stop","status":"cancelled"})
    );
    assert_eq!(s.tool("c").unwrap().state, ToolState::OutputError);
    assert_eq!(
        s.tool("c").unwrap().error_text.as_deref(),
        Some("Cancelled")
    );
}

#[test]
fn duplicate_ids_only_suppress_records_in_the_configured_window() {
    for window in [0, 1, 2, 32] {
        let mut s = Session::with_limits(
            "t",
            Limits {
                replay: window,
                ..Default::default()
            },
        );
        let w = s.start("one", Framing::Ndjson).unwrap();
        send(&mut s, w, &started("one")).unwrap();
        send(
            &mut s,
            w,
            &json!({"type":"TEXT_MESSAGE_CHUNK","messageId":"m"}),
        )
        .unwrap();
        let mut expected = String::new();
        let mut recent = std::collections::VecDeque::new();
        for n in 0..1300 {
            let id = (n * 7 + n / 5) % 42;
            let record = json!({"type":"TEXT_MESSAGE_CHUNK","eventId":id.to_string(),"delta":"a"});
            send(&mut s, w, &record).unwrap();
            if !recent.contains(&id) {
                expected.push('a');
                recent.push_back(id);
                if recent.len() > window {
                    recent.pop_front();
                }
            }
        }
        assert_eq!(s.messages()[0].text(), expected);
    }
}

#[test]
fn expiration_requires_a_valid_timestamp_with_an_explicit_offset() {
    for (value, ok) in [
        ("2000-02-29T18:20:09.1234-07:00", true),
        ("2000-02-29t18:20:09z", true),
        ("2001-02-29T18:20:09Z", false),
        ("2000-02-29T18:20:09", false),
        ("2000-02-29T18:20Z", false),
        ("2000-02-29T18:20:09Z[UTC]", false),
        ("2000-02-29T18:20:09+1234", false),
        ("broken", false),
    ] {
        let (mut s, w) = begin();
        let event = interrupt(json!([{"id":"question","reason":"form","expiresAt":value}]));
        let result = send(&mut s, w, &event);
        if ok {
            result.unwrap();
            assert!(s.interrupts()[0].expired());
        } else {
            assert_eq!(result, Err(Error::Malformed), "{value}");
            assert!(s.interrupts().is_empty());
        }
    }
}
