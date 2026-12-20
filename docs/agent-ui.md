# Agent-driven UI

rstui can display A2UI, json-render and Standard UI documents in the
terminal. The ACP client advertises A2UI v0.10 and json-render. A host
can route other supported formats through the versioned adapters.
See [ADR 0017](adr/0017-ai-app-widgets-and-declarative-agent-ui.md) for the original design.

## The two crates

| Crate | Responsibility |
|-------|----------------|
| [`rstui-ai`](#the-ai-app-widgets-in-rstui-ai) | The AI-app widget vocabulary: the AI-SDK message model, a streaming-markdown view, and the ai-elements widget set (tool cards, reasoning, conversation, prompt composer, …) |
| [`rstui-jsonui`](#the-declarative-engine-in-rstui-jsonui) | The declarative engine: parses **A2UI**, **Standard UI** and **json-render** documents and projects them to one `UiNode` tree rendered through `rstui-widgets`/`rstui-ai` |

Both are pure additive crates (`publish = false` while the API settles)
and obey every framework invariant — immediate-mode, no retained tree,
total on hostile/truncated input (ADR 0012/0017).

## The declarative engine in `rstui-jsonui`

One projection target, no retained tree. Each format parses to its own
document, then **projects** to a single `tree::UiNode` re-walked every
frame against a caller-owned `value::DataModel` — an agent UI is just
more caller-owned state in the existing pure-projection model. User
interaction surfaces as a pure `tree::HitMap` accessor, never a callback.

| Module | What it is |
|--------|------------|
| `value` | RFC-6901 JSON-Pointer data store (`get`/`set`/`remove`, relative-scope) for A2UI and json-render |
| `tree` | `UiNode` (the projection target) + the `render` walker + the `HitMap` hit accessor |
| `a2ui` | Google **A2UI v0.10**: the six-message envelope, the 18-component basic catalog, the `Dynamic*`/`formatString` binding resolver, `ChildList` templating, the action return channel |
| `jsonrender` | Vercel **json-render**: the flat `{root,elements,state}` map, the twelve-step `$`-expression resolver, the eight directives, the RFC-6902 patch-stream compiler, the standard component set |
| `standard` | [Standard UI](#render-standard-ui-activities) surface state, patches, actions and terminal projection |
| `capability` | The descriptors the client sends an agent so it targets exactly what this terminal renders (below) |

### Stream changes and update a model

Use `JsonRenderDoc::ingest_ref` for JSON Lines. Process the borrowed patch
slice before feeding the next chunk. Incomplete lines reuse the stream
buffer. Direct `apply_spec_patch` edits and streamed edits share one JSON
document. Call `finish_stream` to apply a final line without a newline.

`DataModel::get_scoped` reads paths within repeated items. `get_mut`
borrows an existing field. The built-in list actions change the array in
place. With `try_set`, an array index can replace an entry or append at
its current length. Sparse indices and attempts to create over 128 nested
levels in one call return false and leave the document untouched. The
lenient `set` API ignores those failures. Numeric keys in an existing object
remain object keys.

Projection creates owned UI data. The json-render adapter visits up to 5,000
elements per call by default. Use `jsonrender::project_with_limit` when a
larger document is expected. Repeated children consume that same budget.
A cycle substitutes a placeholder for the affected branch.

### Handle versioned A2UI activities

Use one `a2ui::SurfaceSet` per conversation. Pass a decoded envelope to
`apply`, or pass the activity type and content to `apply_activity` for
[TanStack AI](https://tanstack.com/ai/latest/docs/generative-ui/protocol-adapters).
A batch of surface operations commits together. One update to an existing
numeric or boolean field edits that field in place. Creating a surface,
projecting a changed tree, decoding JSON and staging multi-message batches
can allocate. Cache the projection across unrelated updates.

| Version | Terminal support |
| --- | --- |
| `v0.9`, `v0.9.1` | Basic catalog, optional named root, `path` bindings, `tabItems`, deletion by omitting `value` |
| `v0.10` | Existing catalog, `path` and `call` expressions, event replies with `wantResponse` |
| [`1.0`](https://a2ui.org/specification/v1.0-a2ui/) | Inline components and model, `@path`, built-in `@call` expressions, button `@checks`, null deletion and optional event `userMessage` |

The set accepts create, update components, update data and delete operations
for basic catalogs. Unknown operations, catalog identifiers and version
changes on active ids return `WireError`. Show a text fallback in that case.
External function RPC, custom catalogs and browser-only controls require a
separate host. The v0.10 capability descriptor stays specific to that client.

Use the latest `HitMap` id unchanged. In a repeated form the id includes the
row's scope. `text_binding` and `action_for` resolve writes to the right row.
`event_json` puts the original component id and version on the wire. Local
writes and URL intents return no event. Refresh the projection and hits after
a row is reordered or removed. A host still validates the submitted data.

`cargo run -p rstui-jsonui --example surfaces` renders two shipments and
prints the second one's event offline.

### Render Standard UI activities

Run `cargo run -p rstui-jsonui --example standard_ui` to apply a data
change, toggle a notification preference and inspect the resolved action.
The example runs offline. The host chooses which requests to deliver.

[TanStack AI](https://tanstack.com/ai/latest/docs/generative-ui/protocol-adapters)
uses a library adapter. The wire version in the
[Standard UI core protocol](https://www.npmjs.com/package/@standard_ui/core)
is `0.1`. The adapter follows the
[client store](https://www.npmjs.com/package/@standard_ui/client) and
[AG-UI activity format](https://www.npmjs.com/package/@standard_ui/ag-ui)
from version 0.7.1 of those packages.

1. Keep one `standard::SurfaceSet` per thread. Feed `apply` a message with
   `standardUI`, `type` and `surfaceId`. For a `standard-ui` activity use
   `snapshot` with the event's replace flag and `activity_delta` with
   the surface id and patch operations. Keep message ids separate from
   surface ids.
2. Project on a model change. Prepare a `HitMap` with `view.tree()` and
   reuse it across draws. `view.set_focus` and `view.scroll_to` update
   presentation without evaluating bindings again. Prepare the scroll
   wrapper once. Use `surface.current(&view)` to check freshness.
3. For a bound text field without a handler, call `surface.edit`.
   For other controls, use `surface.plan` with the current view and
   the id from the hit map. Inspect confirmations and proposed effects.
   Dropping the proposal leaves the model untouched. After approval,
   `commit` returns the effects. A stale proposal fails.
4. Check `needs_snapshot` after an incremental revision gap. Older or
   duplicate revisions are ignored. A full document with a newer
   revision or a replacement snapshot clears the gap. Starting a new
   stream from ready creates one checkpoint. Reverting an error or
   cancellation restores that checkpoint, keeping compatible local edits.
   An uncommitted surface disappears on revert.

The store accepts document replacements, [JSON Patch](building-apps.md#apply-a-batch-of-json-changes),
[Merge Patch](https://www.rfc-editor.org/rfc/rfc7396), data sets, status and
deletion. A patch cannot move values across the data and document roots.
A numeric activity update can reuse existing storage. Parsing, checkpoints,
projections, plans and owned output can allocate.

The terminal catalog includes rows, columns, lists, forms, cards, stacks,
scrolling, selected tabs, modal details displayed inline, text, Markdown,
buttons, links, choices, checkboxes, sliders, date and text inputs, media
labels and common charts. Children can repeat with named outer items.
Values support `$literal`, `$bind`, explicit `twoWay`, visibility, and
basic boolean, equality, required, length and numeric checks. The renderer
caps traversal at 5,000 visits with a depth limit of 48. Missing or
unsupported components produce placeholders.

Handlers support local set, push, remove, reset, conditional branches,
component validation, and host intents for emit, refresh, open and call.
Emit supports host, message, context, resume and tool-result delivery.
Full data snapshots require both the surface's sync option and explicit
local permission. Check requested parameters, URLs, ids and effects
before dispatch. Custom catalog code, subscriptions, watchers, arbitrary
function expressions and asynchronous handler continuations remain host
work. The adapter executes no remote code.

### Place and scroll a surface

Project a fresh `UiNode` when the inputs change. For a stable projection,
keep the result beside your model and call `HitMap::prepare(&node)` once.
During a draw, clear the hit map and call `node.render(area, buffer, &mut hits)`.
Use `hits.at(position)` for clicks or `hits.entries()` in visual order for
the focus ring. Loading a new document and resolving expressions can
allocate. Drawing an unchanged projection can reuse its storage, including
while changing scroll offsets. Use `RenderCache` for nested scroll windows
and large layouts.

- `measure_width()` reports preferred columns. `measure_height(width)`
  accounts for the space each item receives, line breaks inside styled
  spans and word wrapping across style changes.
- Rows and columns start at their natural sizes. Choose `Justify` to center
  the group, align to the end, distribute gaps or stretch the children.
  `Spacer` takes priority over alignment and absorbs remaining space.
  `CrossAlign` controls the perpendicular axis. Its default is stretch.
  The json-render adapter also handles reversed directions and removes
  hidden children from the layout.
- As a row shrinks, longer children give up columns first. A column clips
  at the bottom. Use `UiNode::Scroll` to reach the rest. Scrolling crops
  the painted surface and the matching hit rectangles together, including
  partially visible rows and nested viewports.

The [layout tests](../crates/rstui-jsonui/tests/layout.rs) compare cells,
styles and clickable IDs against a full document.

### Sending the catalog to the agent

Both formats require the client to *send the catalog*, not merely a
name:

- **A2UI** — `capability::client_capabilities()` advertises the canonical
  basic-catalog id **and ships the full self-contained inline catalog**
  (every component's JSON Schema + the 14 catalog functions + the theme,
  cross-file `$ref`s localized) in
  `a2uiClientCapabilities.v0.10.inlineCatalogs`. The schema is the
  vendored canonical upstream (`crates/rstui-jsonui/assets/a2ui/`).
- **json-render** — the catalog is generated from one declarative
  `declare_json_render_catalog!` table (`capability::json_render_catalog()`
  + `json_render_prompt()`); a CI drift-guard test locks the macro table
  to the renderer's actual coverage so they cannot diverge.

## The AI app widgets in `rstui-ai`

To AI apps what `rstui-widgets` is to general TUIs:

- `model` — the AI-SDK `UiMessage`/`UiPart`/`ToolUiPart` model (total,
  serde-tolerant of partial/unknown streamed parts).
- `stream_markdown` — a streaming-markdown view: a port of streamdown's
  `remend` incomplete-markdown repair + block cache over the existing
  `rstui_widgets::Markdown`/`Mermaid` (linear-time, runs every token).
- The ai-elements vocabulary, one widget per module — the `Tool`
  keystone (the seven-state call card), `Reasoning`, `Conversation`,
  `Message`, `PromptInput`, plus the supporting cards/chips — all pure
  projections with hit-test accessors and reducer-consumed intents.

### Render long labels and pick actions

Use `Buffer::set_fmt(position, width, format_args!("{name} · {status}"), style)`
for a clipped row of arbitrary length. The buffer writes each fragment in place.
`Block::title_parts`, `Badge::parts`, `Card::header_parts` and
`Card::footer_parts` take a borrowed slice of strings. Keep the slice alive
until the widget is rendered.

On a pointer event, `intent_at(position, area)` on `Artifact`, `Confirmation`,
`EnvVars`, `ModelSelector`, `PromptInput`, `StackTrace` and `Suggestions`
returns the visible action, including the original index after filtering or
scrolling. Use `action_targets`, `removal_targets` or `matched_indices` to walk
several results. The convenience methods returning `Vec` still allocate.
Model filtering includes the displayed ` / ` separator, lowercases Unicode
characters and matches both lowercase Greek sigmas.

### Stop, reconnect and resume a run

Drive [`RunState`](../crates/rstui-ai/src/run_status.rs) in the reducer.
`start()` returns a process-local `RequestId`. Attach it to every command
result and check it against `current()` before updating the transcript.
`observe` closes the current worker on disconnection, pause, failure or
completion. `apply(Stop)` returns the ID to cancel. `Retry`, `Reconnect` and
`Resume` each return a fresh ID. Keep provider session IDs, credentials,
replay cursors and checkpoints in the host. A paused run assumes that the
transport supplied a checkpoint.

Use `run.chat_status()` for the composer. Show `RunStatus::new(&run)` above
it, and pass mouse events to `intent_at`. Keyboard controls can use
`run.actions()` even when a pane is too narrow for a button.

### Review several agents

```sh
cargo run --release -p rstui-ai --example agents
```

In this local example, use the arrow keys to select a worker and Enter
to fetch older turns. Tab moves to the review queue. Use Y or N on a
tool request, Enter to edit or submit a version and Enter on the demo
account to simulate sign-in. Esc leaves editing, S stops the run, R
resets and Q exits. Nothing is sent to an agent or browser.

1. Build an [AgentForest](widgets/agent-controls.md#agenttree) from stable
   IDs and parent IDs. Invalid replacements leave the previous tree
   intact. Supply the first row from `reveal` to both draw and hit test.
   Call `apply` on an intent. If it returns a request, carry the ticket
   through a command. Prepend messages to that agent's transcript only
   when `finish` accepts it. On stop, call `cancel_history` and cancel
   the worker in the host.
2. Push approvals, forms and sign-in links into a
   [PendingQueue](widgets/agent-controls.md#pendingactions) with the run's
   worker ID. Route navigation to `key`, and opt in to `action_key` only
   while reviewing. Pass text input to the selected form when editing.
   Call `decide` once for a tool or `submit` and `finish_submit` with a
   form ticket. The queue checks item IDs even after cancellation or
   reordering. Call `cancel_run` when the owner stops or is replaced.
3. The app controls which request details the reviewer can inspect.
   Check the destination and the owner before opening a link or sending a
   reply. Call `signed_in` only after confirming success. The queue
   displays labels and leaves tool payloads and link destinations out
   of the list.

For [runtime inspection](devtools.md#inspect-bindings-and-workers),
enable `rstui-devtools/ai`. Match a pending interrupt to a worker using
its process-local ID. `AgentForest::position` uses the visible row
index. `PendingQueue::position` uses binary search across the retained
requests. Use the original tickets for responses.

### Consume AG-UI events

Enable `rstui-ai/ag-ui` in the workspace. Run the offline replay with
`cargo run -p rstui-ai --features ag-ui --example ag_ui` to see a
streamed tool call, a pending decision and a simulated denial.

Create an `ag_ui::Session` per thread. `start` takes a fresh run id and
`Framing::Sse` or `Framing::Ndjson`. Tag every worker response with
the returned `RequestId`. Pass raw byte slices to `feed` and call
`finish` at EOF. A connection can split an escape, a UTF-8 character
or a CRLF. An SSE event needs a blank terminator. The final NDJSON
record can omit the last newline.

The adapter handles [AG-UI lifecycle and message events](https://docs.ag-ui.com/concepts/events),
text and reasoning chunks, parallel tools, results, message snapshots,
state and activity changes. `Session::run`, `messages` and `approvals`
borrow the models used by `RunStatus`, `Conversation` and `PendingActions`.
Use `state` for shared data, and `activity` or `activities` to read
complete patched content. Compare `generation` before projecting again.
The last custom or unhandled event is available through `extension`.

* On an I/O failure call `disconnect` then `reconnect`. Keep the run id,
  use the new worker id, and use `last_event_id` when the producer supports
  replay. Explicit SSE ids and the optional string `eventId` extension
  are deduplicated within the configured window. Equal id-less deltas
  remain valid tokens. The default window is 2,048 records. The host
  must reconcile older or unnumbered replays from a fresh snapshot.
* `stop` returns the worker to cancel. Old chunks and pending approvals
  cannot be applied to a replacement run. Limits bound one event,
  text, arguments and the number of messages, activities and tools.
  Use shorter histories or a new session for longer conversations.
* At an [interrupt](https://docs.ag-ui.com/concepts/interrupts), collect
  one `Reply` per local ticket. Use `decide` for a tool approval,
  `resolve` for a structured value and `cancel` to abandon a request.
  [Denial](https://tanstack.com/ai/latest/docs/tools/tool-approval) sends a
  resolved payload containing `approved: false`. Cancellation omits
  the payload. A resume requires a fresh run id, all open tickets,
  unexpired requests and a host validation function. A failed check
  leaves the entire batch pending.
* The resulting `Continuation` contains a new worker id and a
  `RunAgentInput` with state, history and replies. Add your tools,
  context and transport properties before sending. Activity and reasoning
  messages stay local. The host owns schema checking, authentication,
  transmission, retry policy and tool execution. No provider is contacted
  by the adapter itself.

For high token rates, call `reserve_message` after the start event.
The allocation probe decodes escaped string fragments into a reserved
message and reuses the replay window. New turns, variable-size ids,
parsed JSON, model growth, snapshots and continuation requests can
allocate.

### Show attachments and audio

[`MediaCard`](widgets/agent-controls.md#mediacard) displays transfer progress
and optional dimensions, duration, byte size, playback position and
multiline text. Use `transcript_lines(&lines, offset)` to jump in a
pre-indexed recording. Unknown lengths omit the progress bar.

By default a ready card is read-only. Enable `allow_open(true)` only for a
file the user may open. Supply `playback(position, playing)` when the host
can play audio or video. Only the host handles the resulting intents.

```sh
cargo run -p rstui-ai --example run_status_demo
cargo run -p rstui-ai --example media_card_demo
```

### Indexed message history

Use [`Transcript`](../crates/rstui-ai/src/transcript.rs) for long conversations.
It owns the messages and prepared rows together. Construct it once at the
content width, draw `history.view(&scroll)` and use `content_len()` for a
`usize` row count. Pass the same scroll state and viewport extent to
`push`, `prepend`, `replace`, `trim_front` and `resize`. This preserves a
reading position or follows the tail. Preparation and changing data may
allocate. Scrolling a warmed transcript visits only the visible rows.

## In the ACP client

`rstui-acp-client` advertises the catalog and renders agent-sent UI:

- The ACP `initialize` client-capabilities `_meta` carries
  `a2uiClientCapabilities` (with the inline catalog), the json-render
  catalog + authoring prompt, and the Mermaid/Structurizr diagram DSL —
  so the agent knows it may reply with rich UI, and exactly which
  components, props and events are available.
- At turn end `acp::richui::segments` splits the **assembled** agent
  message into ordered pieces — markdown prose interleaved with **every**
  embedded fenced block — so the message renders like markdown *and* each
  ` ```json-render ` / ` ```a2ui ` / ` ```mermaid ` / ` ```structurizr ` /
  ` ```canvas ` block becomes an inline `Role::RichUi` entry (re-projected
  every frame through `rstui-jsonui` or the same `rstui-widgets` diagram
  widgets the kitchen-sink Rich Text screen uses). Per-chunk detection
  cannot see a streamed, prose-wrapped block (each chunk is an incomplete
  fragment) — splitting the assembled message at turn end is what makes a
  real agent's reply actually render. Total: a reply with no block stays
  ordinary markdown.
- Rendered blocks are **interactive**, not display-only. A mouse click
  on a rendered control is mapped back to its node by re-deriving the
  exact geometry the renderer drew (`acp::richui::click` /
  `ui::rich_hit` — pure, no stored layout). Each interactive
  `Role::RichUi` entry owns a **stateful** `acp::richui::RichDoc` (a
  live `A2uiSurface` / `JsonRenderDoc`, keyed by `Entry::rich`): a
  click `act`s on that owned doc, so a two-way control — a toggled
  checkbox, a switched tab, a json-render `setState` — **mutates the
  owned model and persists** across the every-frame re-projection,
  while a server `event` / `openUrl` round-trips to the agent (a new
  prompt turn) or opens the URL. The doc map is bounded by the live
  transcript (`cap_transcript` evicts dropped ids), so this stays
  within the pure-projection model — the owned state *is* the
  caller-owned state the projection reads, never a retained UI tree.
- An interactive doc **opens in a live pane on the right**, next to the
  chat (the shared pure `ui::body_split` — the pane takes priority over
  the read-only sidebar; it needs a wide enough terminal to keep a
  usable chat column). `Tab` moves keyboard focus from the composer
  into the pane; `Tab`/`⇧Tab`/`↑`/`↓` walk the focus ring (the
  `HitMap::entries()` draw order), a printable char / `Backspace` edits
  the focused text field with **spec-correct two-way write-back** (A2UI
  `text_binding` → the bound `{path}`; json-render's projected field id
  *is* the `$bindState` pointer), `Enter`/`Space` activates, `Esc`
  returns to the composer. A mouse click in the pane does the same. So
  a **form with a submit button** gathers the typed values and sends
  the exact spec envelope: A2UI `{version,action:{name,surfaceId,
  sourceComponentId,timestamp,context}}` with `context` resolved from
  the now-updated model; json-render a host `{action,params}` with
  params resolved from state. The loop **closes**: an agent follow-up
  for the same surface (an A2UI `updateDataModel`/`updateComponents`/
  `actionResponse` with no `createSurface`) folds into the open live
  doc (`RichDoc::merge_followup`) so the pane updates in place rather
  than stacking a duplicate.
- **Every form element is supported and submits**, in *both* formats,
  and each is advertised in the catalog/prompt the agent receives:
  - **json-render**: `Button` (`on.press` → a builtin runs locally,
    else a host `{action,params}` round-trips to the agent),
    `TextInput`, `Checkbox`/`Switch`/`Toggle` (two-way `$bindState`
    bool), `Slider`/`Range` (a `[−] value [+]` stepper, two-way
    `$bindState`, clamped `min..=max`), `Select`/`MultiSelect`,
    `ConfirmInput`, `Tabs`. (`Button`/`Checkbox`/`Slider` were
    advertised-but-unimplemented → a dead `[unsupported]`; now real.)
  - **A2UI**: `Button` (its `action.event` → the spec
    `{version,action:{…}}` envelope), `TextField`, `CheckBox`,
    `ChoicePicker`, `Slider` (was a read-only Gauge; now the same
    interactive two-way stepper), `DateTimeInput`, `Tabs`.
  Inputs write to the data model; a `Button`'s event/host-action is
  the submit, with the bound values resolved into its
  `context`/`params` — so a full form round-trips to the agent.
- **Charts/graphs are first-class** in both formats. `BarChart`,
  `LineChart`, `AreaChart`, `PieChart`, `Sparkline`, `ScatterPlot`,
  `Histogram`, `StackedBarChart`, `Heatmap` project to a real themed
  `UiNode::Chart` (backed 1:1 by the `rstui-widgets` chart suite) via
  the shared format-agnostic `rstui_jsonui::chart::build_chart`, so an
  A2UI surface and a json-render spec draw identical graphs from
  `data:[{label,value}]` or `series:[{name,color?,points:[[x,y]]}]`.
- **Colours are theme tokens.** A component/series `"color"` is a
  semantic token (`accent`/`success`/`warning`/`danger`/`info`/`muted`),
  a chart series (`chart1`…`chart5`, auto-cycled), `bullish`/`bearish`,
  or a raw `#rrggbb`/named fallback — resolved against the active theme
  via `rstui_jsonui::color` (`Palette`/`parse_token`). The ACP client
  maps its live theme (the dedicated `chart_*` tokens) into the doc and
  re-skins it on a theme change; `rstui-jsonui` itself stays
  theme-system-agnostic (the dep-free `Palette::ANSI` default).
- The **`/render`** slash command makes this work with **any** agent,
  not just one that reads the `initialize` `_meta`: it sends the
  json-render authoring instructions + the component catalog (the same
  `rstui_jsonui::capability::json_render_prompt()` the client
  advertises) as a normal prompt turn, so a generic LLM agent learns
  the format from the conversation. `/render <request>` also appends a
  concrete task (e.g. `/render a sales dashboard`) — the agent replies
  with a ` ```json-render ` document the client renders live.

See [ACP client](acp-client.md) for the full client.

## Try it: the kitchen-sink Agent UI screens

The kitchen sink has an **Agent UI** rail section with two screens —
**A2UI** and **json-render**. The agent's document is an editable
[`Editor`](widgets/core-set.md) code buffer on the left; its **live**
`rstui-jsonui` projection is on the right. Type to edit the JSON and the
right pane re-renders every frame; `PgUp`/`PgDn` switch the worked
examples (edits persist per example).

```sh
cargo run -p rstui-kitchen-sink          # then ':a2ui' or ':json-render'
```

It is headless-tested end to end in
`crates/rstui-kitchen-sink/tests/experiences.rs` (the split renders, the
data-binding resolves, a render-only glyph proves the right pane is a
live projection not a source echo, and editing the buffer re-projects to
the engine's placeholder) and gated by the real-binary
`vhs/e2e/agent-ui.{tape,expect}` (`cargo xtask record e2e --check`).

## Pan a prepared diagram

A `Diagram` can be prepared at a fixed size like `Mermaid`, `Structurizr`
or `JsonCanvas`. Keep the [prepared layer](widgets/rich-rendering.md#diagramview)
while its source, layout and theme stay the same. For a larger virtual
drawing, render a smaller viewport and update the offset in response to
arrow keys or scrolling. Rebuild to fit a resized window instead.

```rust
use rstui_ai::diagram::Diagram;
use rstui_core::{Buffer, Rect, Size, Widget};

let source = Diagram::new("graph LR\nA[Client] --> B[Server]\nclick B \"details\"");
let layer = source.prepare(Size::new(320, 80));
let area = Rect::new(8, 4, 64, 12);
let mut buf = Buffer::empty(area);
let view = layer.view();
if let Some(offset) = view.reveal_link(0, area) {
    view.offset(offset).render(area, &mut buf);
}
```

For a mouse click call `view.link_at(position, area)` on the same
offset view used for rendering. The result is an index into
`layer.links()`. Mermaid uses the flowchart's click targets. JSON Canvas
uses link node IDs as labels and URLs as destinations. Overlapping nodes
can leave several visible rectangles for one link. The application
decides whether and how to follow any destination.

## Draw an answer while tokens are arriving

`Message` and `Conversation` recognize streaming text, reasoning and tool
input. `Tool` also recognizes streaming input. For short bodies they
format captions and JSON into reusable inline storage and ask
[Markdown](widgets/rich-rendering.md#markdown) to draw the current text
without retaining a separate rendered document for every partial answer.
Set the part's state to `StreamState::Done` when the text is complete
to allow reuse of its layout. Use a transcript for large stable histories.
The inline limit of 2,048 bytes applies to the formatted body, including
headings and code fences. Short answers can contain links, tables,
nested lists, callouts and diagrams. Formatting or layout can allocate
for a larger answer or when a temporary list exceeds its inline capacity.
Use `Markdown::with_link_at` to inspect a clickable destination without
copying it into an owned URL.

## Scroll a prepared conversation or tool result

Keep a [Transcript](../crates/rstui-ai/src/transcript.rs) in the reducer.
Pass its borrowed `view(&scroll)` to the main window. To show just the
selected message in a second pane at the same width, ask for
`message(index)`. This uses the exact prepared turn even for the last
streaming message and repeated or absent message IDs. Its `scroll_rows`
offset applies to the message body. The role stays at the top.

```rust
use rstui_ai::{ToolDocument, Transcript};
use rstui_core::Frame;

fn detail(frame: &mut Frame<'_>, chat: &Transcript, selected: usize, top: usize) {
    if let Some(turn) = chat.message(selected) {
        frame.render_widget(turn.scroll_rows(top), frame.area());
    }
}

fn output(frame: &mut Frame<'_>, result: &ToolDocument<'_>, top: usize) {
    let offset = top.min(result.max_scroll(frame.area()));
    frame.render_widget(result.view().open(true).scroll_rows(offset), frame.area());
}
```

Build `ToolDocument::new(&part, width)` when the result arrives. Use
`ToolDocument::from_owned(part, width)` for an owned record. Supply the
outer width, including borders. On resize call `reflow` with the new
width. Changing the open state, title, tick or offset reuses the prepared
body. Replace the document when the content changes.

For a separate list of messages, `ConversationCache::sync_rows` updates
completed turns with nonempty IDs. Use `Message::row_count` for
long messages. Older height methods saturate at 65,535 terminal rows.
