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
