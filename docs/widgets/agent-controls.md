# Agent controls

Use these controls from the workspace crate `rstui-ai`. See the
[agent UI guide](../agent-ui.md) for integration and examples.
[Back to the component library](README.md).

---

## RunStatus

![RunStatus demo](media/run_status_demo.gif)

Show progress and whole action buttons in a single row. A stale worker cannot update a cancelled, failed or replaced attempt.

- **Companion types** `RunState`, `RunPhase`, `RunEvent`, `RunAction`, `TokenUsage` and `RequestId`.
- **State model** The reducer starts a worker and checks its ID on replies. The host handles the transport and elapsed time.

```rust
RunState::default()
.start() -> Option<RequestId>
.observe(id, event) -> bool
.apply(action) -> Option<RequestId>
.chat_status() -> ChatStatus
RunStatus::new(&run).detail(&str).elapsed(Duration).usage(TokenUsage)
.intent_at(position, area) -> Option<RunAction>
```

**Demo** `cargo run -p rstui-ai --example run_status_demo`

---

## MediaCard

![MediaCard demo](media/media_card_demo.gif)

Display transfer progress, byte counts, dimensions and optional playback controls. Show a transcript or image description on a terminal with no media support.

- **Companion types** `MediaKind`, `MediaTransfer` and `MediaAction`.
- **State model** Borrowed metadata and text. File opening and playback require explicit opt-in. The app receives intents and decides how to handle them.

```rust
MediaCard::new(name, mime).bytes(len).transfer(MediaTransfer::Uploading(done))
.dimensions(width, height).duration(duration)
.playback(position, playing).allow_open(true)
.transcript(&str) // or .transcript_lines(&lines, offset)
.intent_at(position, area) -> Option<MediaAction>
```

**Demo** `cargo run -p rstui-ai --example media_card_demo`

---

## AgentTree

![AgentTree demo](media/agent_tree_demo.gif)

Navigate running agents, expand a branch and load earlier transcript pages. The widget visits only visible rows, even for deeply nested work.

- **Companion types** `AgentNode`, `AgentForest`, `AgentIntent`, `HistoryRequest` and `HistoryOutcome`.
- **State model** The forest indexes stable IDs. The reducer accepts only the active history request for each agent.

```rust
AgentForest::new(nodes) -> Result<AgentForest, TreeError>
.apply(intent) -> Option<HistoryRequest>
.finish(request, outcome) -> bool
.cancel_history() -> usize
.reveal(offset, height) -> usize
AgentTree::new(&forest).offset(first)
.intent_at(position, area) -> Option<AgentIntent>
.key(code, area) -> Option<AgentIntent>
```

**Demo** `cargo run -p rstui-ai --example agent_tree_demo`

---

## PendingActions

![PendingActions demo](media/pending_actions_demo.gif)

Review outstanding approvals, validated forms and sign-in requests in chronological order. A stale selection cannot approve the next tool in the list.

- **Companion types** `PendingQueue`, `PendingTask`, `PendingItem`, `PendingIntent`, `ToolDecision` and `FormModel`.
- **State model** The queue owns each request until completion or cancellation. The app checks the owner and sends replies.

```rust
PendingQueue::default()
.push(owner, task) -> Option<RequestId>
.decide(id, choice) -> Option<ToolDecision>
.submit(id) -> Result<Option<Submission>, SubmitBlocked>
.cancel_run(owner) -> usize
PendingActions::new(&queue).offset(first).detail_rows(rows)
.intent_at(position, area) -> Option<PendingIntent>
.key(code, area) -> Option<PendingIntent>
.action_key(code, area) -> Option<PendingIntent>
```

**Demo** `cargo run -p rstui-ai --example pending_actions_demo`

For a transcript, detail pane or long tool output, see
[scroll a prepared conversation or tool result](../agent-ui.md#scroll-a-prepared-conversation-or-tool-result).
