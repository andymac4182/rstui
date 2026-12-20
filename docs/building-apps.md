# Build a full-screen app with data

Run the inbox from the workspace root. It generates 10,000 channels locally,
loads on a worker and keeps preferences across launches.

```sh
cargo run --release -p rstui --example inbox
```

Press **g** and type `team-8921` to jump to a channel. Use **Space** to
star it, **n** to edit a note and **Enter** to save. Press **q**, relaunch,
and check the note. **/** filters the rows, **s** sorts and **r** reloads.
Press **i** for the query inspector. It shows row counts, freshness, request
counters and cache status. Close it with **Esc** or **i**. The live app follows the terminal dimensions. On macOS, put the terminal
window in full screen before launching.

At 118 terminal columns the reading pane opens beside the table.
When the table itself has at least 128 columns, it shows a one-line
message preview between subject and owner. The preview borrows the first
line of the body for visible rows. Narrowing the window hides that column.
Private notes stay in the reading pane and editor.

[Watch the inbox walkthrough](media/inbox.gif) or [record it locally](recording.md#record-the-inbox-and-chat-examples).

| Start here | What it demonstrates |
|---|---|
| [Queries](../crates/rstui/examples/queries.rs) | Dependent file loads, parallel branches, cached results and retry |
| [Shortcuts](../crates/rstui/examples/shortcuts.rs) | Profile switching, scoped shortcuts, alternatives and background persistence |
| [Tally](../crates/rstui/examples/tally.rs) | One persisted value, edits during a write, retry and graceful exit |
| [Reader](../crates/rstui/examples/reader.rs) | Indexed Markdown, mouse and keyboard jumps, and resumable reading sessions |
| [Settings](../crates/rstui/examples/settings.rs) | A generated wizard with local validation, typed values and JSON saves |
| [Inbox](../crates/rstui/examples/inbox/main.rs) | Loading, selection by ID, virtual table, search, validation and optimistic writes |
| [History](../crates/rstui/examples/history/main.rs) | SQLite message storage, background loads, bounded paging, composing and retry |
| [Traffic](../crates/rstui/examples/traffic/main.rs) | Nested group totals, scrolling and saved table layouts |
| [Data flow](../crates/rstui/examples/data_flow.rs) | Bounded live updates, history, projections and replay after restart |
| [Campfire](../crates/rstui-kitchen-sink/examples/chat/main.rs) | High-throughput local Slack/IRC-style channels, message history and pinned panes |

## Start a new application

Run `cargo xtask new --list` to see all 19 project templates. Choose
a new directory in an existing parent. The generator refuses to overwrite
an existing path.

```sh
cargo xtask new ../team-inbox inbox
cd ../team-inbox
cargo test
cargo run --release
```

| Starter | Example command from the checkout | Included |
|---|---|---|
| `tally` (default) | `cargo xtask new ../my-counter` | Smallest app, JSON state and graceful quit |
| `settings` | `cargo xtask new ../my-preferences settings` | A two-step form with local storage and background saves |
| `inbox` | `cargo xtask new ../my-inbox inbox` | Load, filter, edit, refresh and use offline cache. Enable `http` or `sqlite` in the new project as needed. |
| `traffic` | `cargo xtask new ../my-report traffic` | A grouped 10,000-row report with persistent column preferences |
| `history` | `cargo xtask new ../my-history history` | SQLite storage, stable pagination and composer |
| `live` | `cargo xtask new ../my-stream live` | Async delivery, backpressure, pause, browse and resume with bounded scrollback |
| `chat` | `cargo xtask new ../team-chat chat` | Campfire with 10,000 simulated channels, search, pinned panes and the playback driver |
| `routes` | `cargo xtask new ../my-rooms routes` | Typed navigation, back and forward, draft confirmation and persistent query snapshots |
| `sync` | `cargo xtask new ../my-votes sync` | Durable offline changes and conflict handling against a simulated service |
| `queries` | `cargo xtask new ../my-loader queries` | Read a Cargo project with dependent and parallel requests |
| `pacer` | `cargo xtask new ../my-search pacer` | Three debounced inputs and cancellation |
| `questionnaire` | `cargo xtask new ../my-form questionnaire` | Schema-driven questions and reviewed JSON or SQLite answers |
| `reader` | `cargo xtask new ../my-reader reader` | Markdown links, outline, history and optional session file |
| `shortcuts` | `cargo xtask new ../my-keys shortcuts` | Record shortcuts, switch profiles and save preferences |
| `activity` | `cargo xtask new ../events activity` | Date ranges over a billion generated events |
| `telemetry` | `cargo xtask new ../monitor telemetry` | Live linked plot, legend and table |
| `network` | `cargo xtask new ../service-map network` | Drag, pin and inspect service dependencies |
| `data_flow` | `cargo xtask new ../worker data_flow` | Headless stream, sort, prefetch, save and replay |
| `replay_list` | `cargo xtask new ../oracle replay_list` | Headless differential replay against a reference list |

The template check compiles each generated app and its tests as a
standalone package. It also checks optional HTTP and SQLite builds.
Run it from the checkout after fetching dependencies.

```sh
cargo fetch --locked
cargo test --offline -p xtask compile_generated_projects -- --ignored --nocapture
```

Each starter copies the example's Rust sources and tests, creates an
independent Cargo workspace and links to this checkout. Keep the relative
path in `Cargo.toml` valid when moving projects. Apps using `AppDir::State` derive the
state directory from the package name. Each README lists the controls,
file options and any optional features. Generated projects have their own entry point.
For example, run `cargo run --release --features sqlite -- --sqlite` in a
generated inbox, or `cargo run --release -- --bench` in a history project.

For full-screen chat, run the interactive app in a maximized terminal.
The generated `chat` project uses the checkout's `rstui-devtools` for
allocation counting and includes a copy of the playback driver. These
commands run an unpaced workload without terminal output.

```sh
cargo xtask new ../team-chat chat
cd ../team-chat
cargo test
RSTUI_BENCH_SIZE=400x120 cargo run --release -- --check
RSTUI_BENCH_SIZE=400x120 cargo run --release -- --check --hot
RSTUI_BENCH_SIZE=400x120 cargo run --release -- --check --split
RSTUI_BENCH_SIZE=400x120 cargo run --release -- --check --pin
RSTUI_BENCH_SIZE=400x120 cargo run --release -- --soak --split
```

In the generated chat project, run
`cargo run --release --features async -- --inbox` for a
[background worker](benchmarking.md#dragging-while-a-worker-delivers-chat-messages)
that delivers posts independently of drawing.

Add `--soak` as the first argument in place of `--check` for
[five million verified deliveries](benchmarking.md#sustained-chat-delivery)
over 100,000 frames. Run `cargo run --release` without options for the
interactive app. See
[Campfire](kitchen-sink.md) for controls and the local simulation.

### Add the facade by hand

Use the local [facade crate](../crates/rstui/src/lib.rs) from an app beside
this checkout. Adjust the relative path if the two directories differ.

```toml
[dependencies]
rstui = { path = "../rstui/crates/rstui" }
```

```rust
use rstui::prelude::*;

struct Home;

impl App for Home {
    type Message = ();

    fn on_event(&self, event: Event) -> Option<()> {
        matches!(event, Event::Key(_)).then_some(())
    }

    fn update(&mut self, _: ()) -> Cmd<()> {
        Cmd::quit()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        frame.render_widget("Hello. Press a key to exit.", frame.area());
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    rstui::run(Home)?;
    Ok(())
}
```

The default install includes the terminal, runtime, widgets, local data,
themes and keymaps. Choose features in the app's dependency entry.

| Feature | Adds |
|---|---|
| `data` (default) | Background resources, live updates, selectors, JSON files, routes, pagination, offline edits and scheduling |
| `theme`, `keymap` (default) | Theme presets, action bindings, shortcut sequences and a recorder |
| `http` | Blocking HTTP/JSON client for worker commands, with TLS using native roots |
| `sqlite` | Bundled SQLite, transactions and revision checks |
| `code` | Editor, syntax analysis, diffs and gutters |
| `async` | Tokio drivers with cached widgets and a bounded inbox for live updates. `rstui::run` always uses the pooled shell |
| `full` | All features above |

Use `default-features = false` for only the terminal, runtime and widgets.
Applications can also depend on individual crates. See
[ADR 0027](adr/0027-terminal-app-services.md) for the boundaries.

## Connect an async producer

Try the [live build stream](../crates/rstui/examples/live.rs) with
`cargo run --release -p rstui --features async --example live`. The example
simulates 32 workers at a combined target of 10,000 records per second.
The producer waits when its 512-slot queue fills. The UI retains up to
65,536 records and measures only the visible rows. Press Space to pause
the source. Read older events with the arrows or mouse wheel, press End
to return to the tail and Space to resume. Already queued records can
still arrive after a pause. Press q to quit.

Enable `rstui/async` and run the UI on a Tokio runtime. Use
`rstui::run_async(app).await` for input, timers and commands. For a stream
of changes, use `rstui::run_async_with_inbox`. The app can stay idle
between arrivals without a tick. The following replaces `main` in the
`Home` example and uses `tokio` with its `rt`, `macros` and `time` features.

```rust
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (tx, mut inbox) = MessageInbox::channel(std::num::NonZeroUsize::MIN);
    let worker = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        let _ = tx.send(()).await;
    });
    // A key or the five-second timeout quits Home.
    let result = rstui::run_async_with_inbox(Home, &mut inbox).await;
    drop(inbox);
    worker.abort();
    result?;
    Ok(())
}
```

Await the driver directly or in a local task. Workers can run on other
threads. The [bounded inbox](runtime.md#wake-an-idle-app-with-new-messages)
applies backpressure and lets an entire burst share a repaint. If you need
every remaining record on quit, close the inbox, join the producers and
drain accepted messages before releasing it.

The facade keeps a render cache per app across awaits. A custom driver or
harness can wrap its model with [`CachedApp`](../crates/rstui/src/cached_app.rs)
for the same behavior. Only the model's `view` uses this storage. It can
retain source text, so clear it with `cache_mut().clear()` between screens
that need separate lifetimes.

## Persist a local document

```sh
cargo run -p rstui --example tally -- /tmp/example-tally.json
```

Press **+** or **-** to change the count. **q** waits for the latest save.
A failed write leaves the draft visible. **s** retries and **Esc** discards
the unsaved draft after an error.

[`Persisted<T>`](../crates/rstui-data/src/persisted.rs) is the short path
for a single document. Open it once at startup or inside a worker.
`Persisted::json(JsonFile::new(path, 1), || 0_i64)` initializes missing
data. Invalid documents return errors. The initial value stays in memory
until an edit is saved.

1. Use `get()` in the view. Use `set` or `update` in the reducer.
2. Return `state.save(Msg::Saved)`. Only one snapshot can be in flight.
   Consecutive edits replace the draft. The first edit during an in-flight
   write copies the value if the worker still holds it.
3. Pass the reply to `state.apply(reply)`. On `Dirty`, save again.
   On `Clean`, the latest value is on disk. Ignore `Obsolete` replies.
4. Handle errors explicitly. Keep the draft available, wait for confirmation
   before quitting and avoid automatically retrying a conflict.

Use `Persisted::sqlite(path, namespace, key, version, initial)` for the same
flow with optimistic concurrency. Work directly with the adapters for
multi-document transactions or a long-lived database connection.

| Adapter | Consistency and recovery |
|---|---|
| [`JsonFile`](../crates/rstui-data/src/storage.rs) | Versioned envelope. Encode into a sibling temporary file before replacing the original. Sync the file and, on Unix, its parent directory. One logical writer per path. A directory-sync error occurs **after** replacement. Re-read before retrying. |
| [`SqliteStore`](../crates/rstui-data/src/sqlite.rs) | Independent namespaces, sorted key pages and transactions. Use `Condition::Absent` for first creation or `Condition::Revision` for updates. A conflict preserves the other writer's version. Returning an error aborts a transaction. `open_read_only` skips schema initialization. |

The default limit is 8 MiB of encoded data per document, including its
version envelope. `with_limit` changes the limit on the adapters.
`load_with` and `get_with` accept explicit migration functions. Save the
converted value after validation. The stores contain plaintext. Keep secrets
out of preferences and filter private fields before persisting a cache.

### Apply a batch of JSON changes

`rstui::data::delta::apply` processes the six
[JSON Patch operations](https://www.rfc-editor.org/rfc/rfc6902)
against a decoded value. A failed test, invalid path or missing target
undoes the entire batch. Use `transaction` to validate the candidate
before accepting it. The journal records the changed fields and keeps
eight operations inline. Moving a group between array positions transfers
ownership of the group, including its nested strings.

```rust
use rstui::data::{delta, json::json};

let mut state = json!({"rev": 3, "tasks": ["Review", "Build"]});
let changes = [
    json!({"op": "test", "path": "/rev", "value": 3}),
    json!({"op": "move", "from": "/tasks/1", "path": "/tasks/0"}),
    json!({"op": "replace", "path": "/rev", "value": 4}),
];
delta::apply(&mut state, &changes).unwrap();
assert_eq!(state["tasks"][0], "Build");
```

To persist this change, load a `json::Value` and its `DocumentRevision`
on a worker. Call `revision.save_patch(&mut state, &changes)` in place of
`apply`. Keep the new revision on success. A failed save restores the
in-memory value. Reload on conflict and on a directory sync error, since
a file replacement can already be visible. JSON and SQLite use the same
API.

The [pointer rules](https://www.rfc-editor.org/rfc/rfc6901) distinguish
the root (`""`) from an empty key (`"/"`). Removing the root leaves null.
Depth is capped at 128 and a batch has a growth budget of 262,144 values
and 16 MiB of strings. Decoding, copying owned data, growing storage and
saving can allocate. The allocation suite checks a commit and a rollback
over 100,000 numbers and a movable group of 1,000 strings.

### Upgrade existing data

Both file and SQLite documents support `Persisted::load_with`. This example
changes a single selected tab in version 1 to a list of tabs in version 2.

```rust
use rstui::data::{DataError, Document, Persisted, json};

fn open_tabs(doc: &Document) -> Result<Persisted<Vec<u64>>, DataError> {
    Persisted::load_with(doc, Vec::new, |found, raw| match found {
        1 => Ok(vec![json::from_str(raw.get())?]),
        _ => Err(DataError::Version { expected: doc.version(), found }),
    })
}
```

Pass a document configured for version 2. Missing data uses the initializer
and current data decodes directly. Only a different version invokes the
callback. A successful conversion starts dirty without writing anything.
Validate it before calling `save`. The write checks the original revision,
so a competing edit causes a conflict. To manage the token yourself use
`Document::load_with`. See [the file and SQLite tests](../crates/rstui-data/tests/documents.rs).

## Navigate and save Markdown

Run the [reader](../crates/rstui/examples/reader.rs) on a local file or
start a resumable copy of the built-in guide.

```sh
cargo run --release -p rstui --example reader -- README.md
cargo run --release -p rstui --example reader -- --session guide.json
```

Use **[** and **]** to jump between sections, **Tab** to select a link
and **Enter** to follow a local fragment. **Left** returns to the previous
position and **Right** goes forward. Click a link or a heading in the
sidebar. The sidebar appears at 76 columns. External destinations appear
in the footer. The example never launches a browser.

Press **q** to exit. Only the second command writes a file. The JSON
[ReadingSession](../crates/rstui/src/reading_session.rs) contains the full
source and a bookmark. Treat it with the same care as the document itself.
Reopen it with the same command to resume at the new width.

In an app, prepare the document after a content, width or theme change.
`MarkdownDocument::blocks()` associates top-level byte ranges with ranges
of visual rows. Source slices preserve Unicode and CRLF. A bookmark holds
the original block start and an offset into the wrapped block. If the
block shrinks the offset clamps at its final row or spacer. Rebuild the
bookmark when replacing the document with a different revision.

```rust
let row = cursor.row(&doc);
let nav = DocumentOutline::new(&doc).follow(row);
frame.render_widget(nav, sidebar);
frame.render_widget(doc.view(row).marks(&annotations), body);
```

Prepare `TextMarks` for the active width, once per change. Use
`TextMark::line` for a highlighted row and `TextMark::new` for a range
of character cells. Marks patch in insertion order. Scrolling searches
the row index and visits only marks in the viewport.

### Reuse rows in an opaque pane

The [reader](../crates/rstui/examples/reader.rs) keeps one `RowCache` for its
body. Create it with `RowCache::with_size(body.size())` outside the draw
loop. In the view call
`doc.view(row).render_opaque(body, frame.buffer_mut(), &cache)`.
Use the same method for a [prepared patch](widgets/code.md#diffview).

Each cache holds at most 262,144 cells plus a row index. Larger panes
paint directly. The document owns its original styled lines, so replacing
the document takes effect on the next paint even when its size is unchanged.
For a custom viewer, `PreparedRows::new(lines)` takes a vector of owned
lines and exposes the same scrolling operation. A change in size may grow
the cache. Use `cache.clear()` to release its backing storage.

### Group examples and navigate footnotes

Pass the body of an example group to `Markdown::prepare_examples`.
The [ExampleTabs demo](../crates/rstui-widgets/examples/example_tabs_demo.rs)
uses the shallowest top-level headings. `ExampleMode::Level(2)` selects
second-level sections. `ExampleMode::Files` selects top-level code fences
with names such as `rust file="src/main.rs"` or `sh title=Setup`. Use
`ExampleHit` to distinguish tab selection, a link and a task marker.

The reader recognizes double-tilde strikethrough and blockquote labels
`[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` and `[!CAUTION]`.
A reference like `[^note]` resolves to a `[^note]: explanation`
definition in the same document. Use `cursor.follow` and `cursor.back`
to visit the definition and return.

Click a top-level list checkbox in the reader to toggle it. A session saves
the modified source on exit. Opening a Markdown path directly leaves the
original file untouched. Nested checkbox markers are display-only.
`Markdown::frontmatter` exposes a delimited YAML or TOML header and
simple top-level scalar entries. Pass the raw body to a format-specific
decoder for structured metadata. Keep the last complete document on
screen while loading a replacement. Rebuild the index when additional
input completes a fence or a footnote definition.

## Review source with semantic highlighting

Enable `rstui/code` or use `rstui-code` directly. Run
`cargo run -p rstui-code --example code_block_demo` for a review pane.

```rust
use rstui_code::{CodeBlock, CodeDocument, CodeHit, CopyCode, SyntaxKind, SemanticSpan};
use rstui_core::{Position, Rect};

let mut doc = CodeDocument::from_file("queue.rs", "fn next() {}\r\n");
doc.apply([SemanticSpan::new(3..7, SyntaxKind::Function)]);
let area = Rect::new(0, 0, 80, 10);
let pane = CodeBlock::new(&doc).file("queue.rs").focus(0..1);
if pane.hit_test(area, Position::new(79, 0)) == Some(CodeHit::Copy) {
    assert_eq!(pane.copy_text(area, CopyCode::Focus), "fn next() {}\r\n");
}
```

`CodeDocument::from_file` runs the lexical scanner at load time. With a
compiled grammar, `CodeDocument::new(source).parsed(TsLanguage::Rust)`
runs tree-sitter instead. For embedded languages, call `doc.embedded(range,
language)` before applying external spans. All source offsets count Unicode
scalars, including both characters in a CRLF. Lines and columns start at
zero. Convert byte and UTF-16 offsets from external tools first.

Use `syntax(&palette)`, `focus(rows)` and `marks(&annotations)` for the
three styling passes. Horizontal and vertical scrolling, changing palettes,
looking up a pointer target and borrowing text to copy do not parse the source.
The app can [copy the selection](#copy-a-selection) on demand. For streaming lines, use a
`LineLexer::with_capacity(max_line_characters)` and pass its returned
`LexState` to the next call. Consume the borrowed token slice before reusing
the lexer. Owning a document, decoding, parsing and growing storage can
allocate.

## Use your own inbox data

```sh
cat > /tmp/rstui-rooms.json <<'JSON'
[
  {"id": 7, "room": "#builds", "subject": "Release review", "owner": "Ari",
   "replies": 12, "body": "Review the latest test results."},
  {"id": 8, "room": "#ops", "subject": "Upcoming maintenance"}
]
JSON
cargo run --release -p rstui --example inbox -- \
  --source /tmp/rstui-rooms.json --state /tmp/rstui-rooms-prefs.json --refresh 15
cargo run --release -p rstui --features sqlite --example inbox -- \
  --sqlite --state /tmp/rstui-rooms.sqlite3 --source /tmp/rstui-rooms.json
```

IDs must be unique unsigned 64-bit numbers. The feed is read-only. The
[model](../crates/rstui/examples/inbox/model.rs) stores stars, notes and
the selected ID separately. Use a different state file for each unrelated
feed to avoid sharing preferences across matching IDs.

Use `--features http` and replace `--source PATH` with `--url URL` to read
the same JSON array via HTTP. The inbox applies a 15-second request timeout.
Use `--features http,sqlite` to combine both adapters.

For interactive files or HTTP feeds, `--refresh 15` checks for changes
every 15 seconds while browsing. The interval pauses on focus loss,
during an edit and while a request is active. Refocusing checks freshness.
No timer runs by default. A manual **r** refreshes immediately. A new
edit can supersede a background read. The document revision still
protects a competing write to preferences.

Within a session, a JSON array endpoint that supplies an ETag can
respond with HTTP 304. The inbox reuses the existing rows and index,
rereads local preferences and avoids rewriting the offline copy. The
validator stays in memory. File and JSON Lines feeds still decode a
complete response, then compare rows before replacing the index.

For newline-delimited feeds, name the file or URL path `.jsonl` or
`.ndjson` and put one JSON object on each line. The inbox reads up to
256 KiB per record and 8 MiB total. A failed reload leaves the last good
feed visible. [`JsonLines`](../crates/rstui-data/src/json_lines.rs) can
borrow fields from a reusable buffer. Move owned rows into a `Feed` for
live consumption. With HTTP, `HttpClient::get_json_lines` checks response
status and limits chunked bodies too. The configured timeout applies to
the whole request.

The [CLI](../crates/rstui/examples/inbox/cli.rs) uses `--state PATH` if
given. Otherwise it chooses `XDG_STATE_HOME`, then `LOCALAPPDATA`, then
`~/Library/Application Support` on macOS or `~/.local/state` on other
platforms. Look under `rstui/inbox.json` or `rstui/inbox.sqlite3`.
Create the parent directory before supplying a custom SQLite path.

## Open a feed offline

Opt into a separate cache if you want to reopen saved messages. Run the
first command once, wait for the live rows, then quit and run the second.

```sh
cargo run --release -p rstui --example inbox -- \
  --source /tmp/rstui-rooms.json --state /tmp/rstui-rooms-prefs.json \
  --cache /tmp/rstui-rooms-cache.json
cargo run --release -p rstui --example inbox -- \
  --offline /tmp/rstui-rooms-cache.json --state /tmp/rstui-rooms-prefs.json
```

With `--cache`, the app loads the saved rows first and refreshes them in
the background. A failed refresh leaves the cached rows available. Invalid
cache data produces a warning and the app leaves that file alone. With
`--offline`, the app reads only the saved feed. A star or note still goes to
the preferences file. Each feed needs its own cache path. The copy contains
the message fields, including bodies. Source URLs and preferences stay out
of the copy.

For your own app, [`AppDir`](../crates/rstui-data/src/paths.rs) resolves
`Config`, `Data`, `State` and `Cache`. Use `path("my-app")?` to resolve a
location and `ensure("my-app")?` to create it. On macOS the default state
directory is `~/Library/Application Support/my-app`, and disposable data
belongs under `~/Library/Caches/my-app`. Explicit absolute XDG paths win.

### Protect external edits

For a manual save, keep the revision next to the data in your model.
[`Document::load`](../crates/rstui-data/src/document.rs) returns
`(Option<T>, DocumentRevision)`. Call `revision.save(&value)` on a worker
and retain its new revision on success. A missing document gets a
create-only revision. `Document::read_only()` returns a handle whose
revisions reject writes.

A JSON revision retains one shared copy of the bounded source bytes. The
writer compares the current contents with those bytes before replacing
the file. Writers using this library in the same process serialize that
check and replacement. An external process can still race between them.
Use SQLite for concurrent writers. On `DataError::Conflict`, reload and
offer to reconcile the changes. The inbox keeps an external edit intact
and rolls back a failed optimistic save.

## Load and refresh resources

Keep a [`ResourceCache`](../crates/rstui-data/src/resource.rs) per data type.
A key identifies an entire request, including parameters that affect the
result. Start work in `init` or `update`. For example, this function loads
a JSON array of strings on a worker.

```rust
use rstui::{data::{Busy, storage::{read_json, DEFAULT_LIMIT}}, prelude::*};
use std::{fs::File, path::PathBuf, time::Instant};

type Files = ResourceCache<PathBuf, Vec<String>>;

enum Msg {
    Loaded(Reply<PathBuf, Vec<String>>),
}

fn load(files: &mut Files, path: PathBuf) -> Result<Cmd<Msg>, Busy> {
    files.load(
        path,
        Instant::now(),
        Fetch::IfStale,
        |path, _| read_json(File::open(path)?, DEFAULT_LIMIT),
        Msg::Loaded,
    )
}

fn receive(files: &mut Files, Msg::Loaded(reply): Msg) -> bool {
    files.apply(reply, Instant::now())
}
```

Only rebuild the projection when `apply` accepts the reply. In `view`, use
`files.read(&path, now)` to borrow a value. Display it while refreshing.
`ResourceStatus::new(rstui::phase(&resource))` can show a compact status
beside the data. Make a separate decision about what an empty result means.

| Situation | Operation |
|---|---|
| Navigate or prefetch | `Fetch::IfStale` shares a pending request or reuses a fresh value. |
| Reload | `Fetch::Refresh` also refreshes fresh results. `Fetch::Replace` supersedes an active read. |
| Change a filter | Key by the new filter or use `invalidate_where` for a family of requests. |
| Limit memory | Set `CachePolicy`, call `touch` for recently used entries and `prune` for idle ones. `Busy` lets the app defer work when no slot is free. |
| Retry | Use `request` and `Request::retrying` for idempotent work. Supply a retry cap, delays and a transient error predicate. |
| Cancel | `cancel` drops interest in the reply. Check the cancellation flag between chunks. Set real timeouts on blocking I/O. |
| Edit optimistically | `optimistic` shows a tentative value while a write runs. Apply its reply to confirm the server value or restore the last committed one. |
| Persist a query | Use [borrowed snapshots](#reopen-a-query-cache) to save selected results. Keep the account and query version in the scope. |

With `http`, create one [`HttpClient`](../crates/rstui-data/src/http.rs)
and reuse it on workers. `get_json` and `put_json` handle bounded JSON.
`get_if_changed` returns `Revalidated::Modified` with a new value and
optional ETag, or `Unchanged` on a validated 304. Scope each tag to the
same request and account as the cached value. Supply a custom blocking
client through `from_client` for additional transport settings.

An entry reuses its last completed request's cancellation storage when
the cache has exclusive ownership. A retained cancellation handle stays
cancelled forever. An overlapping request gets its own storage. In
`cargo bench -p rstui --bench apps`, 10,000 local refreshes paired with
10,000 optimistic writes and rollbacks dropped from 60,000 Rust allocations
and 3,200,000 bytes at `0d21386` to zero on the M1 Pro after priming the
entry. This measures cache bookkeeping with integer keys and values.
Owned strings, background closures, I/O and decoding have separate costs.

For a custom reducer, tag a job with [`RequestId::next()`](../crates/rstui-core/src/request_id.rs).
Keep the ID alongside the active job and compare it with the reply before
applying the result. IDs are process-local. Use an application record key
for durable operations. The app benchmark creates 10,000 stores and page
windows and performs 10,000 retries followed by acknowledgments with stale
reply checks. Using inline IDs dropped that loop from 50,000 allocations
and 800,000 requested bytes at `46aac24` to zero on the M1 Pro. The numeric
outbox queue was reserved by the first enqueue before measurement.

```sh
cargo bench -p rstui --bench apps -- --identities
```

### Limit cache growth

Set `CachePolicy::capacity` to bound the entry count. A normal `read`
borrows the current result. Use `touch` when activating a view, or
`request_ref` to record activity while checking freshness. At capacity,
the cache evicts an available entry with the oldest access time. A
pending read or unconfirmed write keeps its place. If every entry is
busy, retry after a completion. `prune` removes idle results in bulk.

The first fill reserves room for repeated replacements. From 64 entries
up, the cache also indexes the oldest eligible slot in each group of 16.
Eviction moves keys without cloning them. A normal replacement checks
a few groups and their ancestors in the index. Bulk pruning can rebuild
it. The [100,000-key benchmark](benchmarking.md#replacing-cached-results)
includes a check for zero allocations during turnover. Owned key and
value construction, worker launch and decoding are separate costs.

### Reopen a query cache

Run the routed chat demo twice with the same cache file. Use 1, 2 and 3
to open different rooms, `e` to start a draft, Esc to return to navigation
and `q` to leave. The next launch reuses recent channel results. The draft
and navigation state stay in memory. The demo saves on a normal exit.

```sh
cargo run -p rstui --release --example routes -- --cache rooms.json
```

A simple cache can store pairs. `snapshot_ref(|key, value| ...)` filters
committed results and borrows the keys and values for serialization.
Load them as `Vec<(K, V)>` and pass them to `restore` for an offline
preview that starts stale. `snapshot()` still provides an owned copy.

To preserve freshness, call `dehydrate` and `hydrate`. The age of each
entry includes time away. Entries that were stale when saved remain
stale. The cache applies the current freshness and inactivity limits,
keeps the most recently used results if capacity shrinks, and never
replaces local values or pending requests. `QueryGraph::hydrate` keeps
only registered keys and rechecks dependencies before trusting results.
Use `CacheSnapshot::retain` before hydration to validate app-specific
key or value restrictions.

```rust
use rstui::prelude::*;
use std::time::Duration;

fn reopen(document: &Document, results: &mut ResourceCache<u64, String>)
    -> Result<DocumentRevision, Box<dyn std::error::Error>>
{
    let (saved, revision) = document.load::<CacheSnapshot<u64, String>>()?;
    if let Some(snapshot) = saved {
        let outcome = results.hydrate(
            snapshot, "demo:v1", CacheTime::now(), Duration::from_secs(300),
        );
        if outcome == Hydration::WrongScope {
            return Err("Select this account's cache file".into());
        }
    }
    Ok(revision)
}
```

Use a separate document per account and select only data suitable for
local storage. The scope is a plain label, visible in the file. A scope
mismatch, a reversed wall clock or an expired snapshot leaves the live
cache untouched. Neither form saves unconfirmed writes or error details.
For JSON or SQLite storage outside the event loop, write the view with
`revision.save(&results.dehydrate("demo:v1", CacheTime::now(), include))`.
For a live app, encode into a reusable `Vec<u8>` with
`rstui::data::json::to_writer`. Send it to a worker and call
`revision.save_json(&bytes)`. Return the buffer with the result and
clear it before the next encode. Use the new revision on success and
reload on conflict.

The application benchmark checks 100 key-value encodes of 2,000 string
values and 100 scoped encodes of 1,000 filtered results. Both loops
allocate zero bytes with a reserved output buffer. Decoding, installing
new values, file I/O and SQLite work have separate costs.

### Follow a resource while its screen is active

Keep a [`QueryObserver`](../crates/rstui-data/src/observer.rs) alongside
the cache. `QueryObserver::new(key).every(Duration::from_secs(15))`
starts with a freshness check. Call `request(&mut cache, now)` in the
reducer and dispatch any job with `perform` or `retrying`.

In `view`, call `observer.read(&cache, now)`. After a request this
checks the observed key in place, avoiding a hash lookup while the row
stays in its slot. A moved or evicted row falls back to lookup by key.
The observer keeps neither a copy of the value nor a lock on the entry.
Reading the row leaves freshness, eviction order and counters unchanged.

- Return `observer.tick_rate()` from the app timer subscription. Call
  `tick()` on each timer event. Multiple ticks coalesce.
- Forward focus changes to `set_focused` and transport reachability to
  `set_online`. Disable a dependent query with `set_enabled(false)` until
  its parent data is available. Use `select` when parameters change.
- Call `request` after a state change or a write completion. Work blocked
  by capacity or an optimistic write stays pending. Hidden observers leave
  shared reads alone. Only the application can determine actual connectivity.
- Use `ResourceCache::request_ref` to avoid cloning a key on a hit.
  `inspect(now)` borrows each entry with its age, idle time and status.
  Inspection leaves eviction order intact. [The inbox](../crates/rstui/examples/inbox/view.rs)
  displays metadata without revealing request keys, notes, URLs or values
  in the inspector itself.

### Load related data in parallel

Run `cargo run -p rstui --example queries -- .` in a Cargo project. The
[project viewer](../crates/rstui/examples/queries.rs) resolves a directory,
loads README.md and Cargo.toml in parallel and totals their bytes only when
both succeed. A failed reload preserves the previous document. Press R to
retry. Each file is limited to 4 MiB.

Use [QueryGraph](../crates/rstui-data/src/query_graph.rs) for a finite set
of dependent resources. Supply all keys and directed pairs from each input
to its consumer. The graph checks for cycles and requires enough cache
slots for every registered key. For an open-ended stream of rows use
`PageLoader`, `Feed` or `ResourceCache` directly.

```rust
let mut queries = QueryGraph::<_, usize, DataError>::new(
    CachePolicy::default(),
    ["account", "rooms", "mentions"],
    [("account", "rooms"), ("account", "mentions")],
)?;
queries.set_limit(4);
queries.watch(&["rooms", "mentions"], now)?;
```

1. Drain `request(now)` and send each job through `Request::perform`
   or `retrying`. Pass owned inputs into the worker. Return every reply
   through `apply(reply, now)`, then drain again. A cancelled worker
   keeps its slot until its request or reply drops.
2. Render `queries.cache().read(key, now)` with
   [ResourceView](widgets/forms-and-data.md#resourceview). Use
   `step(key)` and `inputs(key)` to explain a blocked dependency.
3. `watch` changes the active set. `insert` publishes a live value.
   `invalidate` cancels obsolete reads through the dependent subtree,
   including hidden screens. A refresh failure keeps old values available
   for display and blocks dependent work. Call `revalidate` to recheck
   watched dependencies on retry, focus or a timer.

The graph reserves cache slots for all registered keys. Keep values behind
a pointer if reserving room for a large type would be expensive. Each
nonempty graph starts with one reusable cancellation signal. To start a
page of 16 requests together, set both the limit and the reservation before
loading.

```rust
queries.set_limit(16);
queries.reserve_requests(16);
```

The limit controls how many workers may hold requests or unapplied replies.
The reservation prepares cancellation storage. Plain `ResourceCache`
offers the same `reserve_requests` method for signals. Send late replies
through `apply` too. This returns the storage even when the reply is
rejected. Jobs dropped without a reply, worker handles held past completion,
larger bursts and keys that allocate on clone can require new storage.

Small changes walk the affected dependencies. Watching a new channel
checks its inputs and releases subscriptions that are no longer needed.
Changing a source invalidates all its descendants, including cached results
on hidden screens. A successful reply only releases direct dependents.
Broad changes use the full dependency order. Switching many queued jobs
can also require restoring their original priority.

With integer keys and values, `cargo bench -p rstui --bench apps`
checks 40,000 dependent query starts and completions after setup. It also
checks [16,384 queries](benchmarking.md#live-query-dependencies) with
serial and parallel first loads, stale replies and view changes. These
checks require zero allocations after reserving storage.

### Detect service availability

Keep one [Reachability](../crates/rstui-data/src/reachability.rs) per
provider. Call `start(now)` before dispatch. If it returns a ticket,
return the ticket and transport result together. Call `finish` in your
reducer, or `finish_http` with the `http` feature. A response such as 503
proves the server answered and can still justify retrying the request.
Classify cancellations and local errors with `Contact::Unknown`.

Propagate `online()` to observers or the graph. When offline, set a timer
for `deadline()`. On that timer, call `start` again. Use the ticket for
one idempotent check against the same service, independently of the paused
graph. Reschedule the timer even if an abandoned probe has just expired.
The monitor uses bounded exponential backoff, rejects stale tickets and
never polls third-party endpoints.

### Limit work during fast scrolling

[`PrefetchQueue`](../crates/rstui-data/src/prefetch.rs) holds the next
few visible keys without starting workers. The [data flow example](../crates/rstui/examples/data_flow.rs)
uses a queue of 32 keys, removes rows that moved out of view and
checks that at most three requests are outstanding.

1. Choose a waiting capacity and an in-flight limit. Add stable keys
   with `enqueue`. The queue returns a key when it is full and coalesces
   duplicates. Keep the window small because deduplication scans it.
2. On a scroll, use `retain` to keep only keys near the new viewport.
   `set_limit(0)` pauses dispatch. Adjust the limit again to resume.
3. Call `request(&mut cache, now)` until it returns `Ok(None)` or `Busy`.
   Dispatch jobs with `perform` or `retrying`. Fresh results and shared
   reads consume no new slots. A capacity error preserves the waiting key.
4. Apply replies to the same cache and refill the window. A cancelled job
   still occupies a slot until its request or reply drops. A completed
   response waiting in the event queue also counts against the limit.

## Keep a separate history per channel

Use [`ChannelHistory`](../crates/rstui-data/src/channel_history.rs)
when thousands of channels each need a fixed, independent retention
limit. Map external identifiers to dense indices once. A hot room can
evict only its own messages. The return value of `push` is the evicted
entry, which you can pass to a writer on another thread.

```rust
use rstui::data::ChannelHistory;
let mut rooms = ChannelHistory::new(10_000, 128);
rooms.push(17, "build requested");
rooms.push(9, "release ready");
rooms.push(17, "build finished");
let posts = rooms.channel(17);
assert_eq!(posts.back(), Some(&"build finished"));
let start = posts.len().saturating_sub(113);
for post in posts.iter().skip(start) {
    assert!(!post.is_empty());
}
```

Construction reserves the full value pool plus four bytes per slot and
two indices per channel. Values become resident as the app writes
them. The first wave across many channels fills adjacent slots. There
is no separate heap buffer per room. `pop_front`, `clear_channel` and
`clear` retain capacity. Payloads such as `String` still have their own
allocation costs. [Campfire](kitchen-sink.md#chat) uses fixed-size UTF-8
payloads and maps the visible window directly to a history iterator.

A history in memory is independent of transport backpressure and
durability. To retain all events after exit, send each event to
[the SQLite writer](#browse-persistent-chat-history) as it arrives.
Use [a bounded inbox](#stream-large-collections) between producers and
the reducer.

## Stream large collections

The [data flow example](../crates/rstui/examples/data_flow.rs) applies one
million updates over 10,000 channels. It first isolates allocation costs in
a preallocated queue and reducer, updating a sorted view on each batch.
It then measures delivery from a producer thread to the collection.

```sh
cargo run --release -p rstui --example data_flow
```

- Use [`Feed::channel`](../crates/rstui-data/src/feed.rs) for a bounded
  queue. `send` waits for space on a producer thread. `try_send` returns the
  undelivered item when full. Pick an explicit overflow policy.
- Drain a fixed budget per tick using `drain` or `apply_to`. When the
  producer finishes, keep draining through `FeedState::Closed`. Drop the
  receiver before joining a producer that could be waiting for capacity.
- [`Collection`](../crates/rstui-data/src/collection.rs) indexes rows by
  stable key. Batch upserts, moves and removals before refreshing a
  `Projection`. Invalidate it when a filter or comparator changes. Use
  `VirtualTable` or `VirtualList` to paint only the visible rows.
- [`Store` and `Selector`](../crates/rstui-data/src/store.rs) track revisions
  for derived values. Keep independent state in separate stores when their
  changes should invalidate different calculations.
- For paged history, initialize [`Pages`](../crates/rstui-data/src/pages.rs)
  with a page limit and `reset` to the first page. Capture the edge using
  `request(Direction::Before)` or `request(Direction::After)` from
  `rstui::data::pages`. Apply the reply against its request. Use
  `PageShift::restore(old_index, old_len)` to retain a visible item across
  prepends or detect its eviction. Store reverse cursors to revisit evicted pages.
- For edits while disconnected, use the [offline queue](#save-and-replay-offline-edits).

### Keep a sorted view current

Use `track_changes` before the first refresh. This reserves a ring of
source indices for recent edits. Each view can advance on its own schedule.

```rust
use rstui::prelude::*;
let mut channels: Collection<u32, u64> = (0..10_000).map(|id| (id, 0)).collect();
channels.track_changes(512);
let mut active = Projection::default();
let include = |_: &u32, last: &u64| *last != 0;
let newest = |a: &(u32, u64), b: &(u32, u64)| b.1.cmp(&a.1);
active.refresh(&channels, include, newest);
channels.apply([Change::Upsert(7, 401), Change::Upsert(3, 413)]);
active.refresh(&channels, include, newest);
assert_eq!(active.get(&channels, 0), Some((&3, &413)));
```

Set the log capacity to the number of changes you expect between refreshes.
An edit to the same key counts again but gets filtered only once per batch.
A refresh sorts the changed rows and merges them with the unchanged order.
It can still scan the visible indices. Ties keep their source order.
If the log wraps past a reader, a row moves or disappears, or the source
changes, the next refresh rebuilds the projection. Call `invalidate()`
when an external filter or ordering changes. A stale view returns no rows
until refreshed. Tracking is off by default and stays out of saved files.

On an M1 Pro the median of five runs updating 50 of 10,000 rows per tick
was 5.93 µs for a recent-activity view and 20.54 µs for a changing score.
Full sorts took 159.21 and 168.57 µs respectively. Each run used 1,000
ticks. Both paths recorded zero Rust allocations after warmup. This times
only the reducer and view index. Reproduce the comparison with
`cargo bench -p rstui --bench apps -- --projection`. The [tests](../crates/rstui-data/tests/projection.rs)
compare against fresh results across missed batches and mixed edits.

### Join records by key

For a single parent lookup, use `rooms.get(&post.room_id)`. For the other
direction, keep a [`SecondaryIndex`](../crates/rstui-data/src/collection/secondary.rs)
alongside the posts. It maintains a list of source positions for each key.
A room with no matches still appears in a left join. Use a composite key
to index the unread subset directly.

```rust
use rstui::prelude::*;

let rooms: Collection<_, _> = [(1, "general"), (2, "ops")].into_iter().collect();
let mut posts = Collection::default();
posts.track_changes(512);
posts.insert(20, (2, true, "deploy started"));
posts.insert(21, (2, true, "deploy finished"));
let mut unread = SecondaryIndex::default();
let group = |_: &i32, post: &(i32, bool, &str)| (post.0, post.1);
unread.refresh(&posts, group);

// After a batch in update, refresh once.
posts.get_mut(&20).unwrap().1 = false;
unread.refresh(&posts, group);

// In view, do this only for the visible rooms.
for &(room, name) in rooms.rows() {
    let mut matches = unread.rows(&posts, &(room, true));
    let count = matches.len();
    let preview = matches.next_back().map(|(_, post)| post.2);
    match name {
        "general" => assert_eq!((count, preview), (0, None)),
        "ops" => assert_eq!((count, preview), (1, Some("deploy finished"))),
        _ => unreachable!(),
    }
}
```

Counting matches and reading the last record take expected constant time.
The last record is the newest when the source is in chronological order.
For random access, `indices(&posts, &key)` returns a slice. Moves between
groups can shift entries within their two vectors. The index coalesces
repeat edits, uses the same bounded change log as `Projection` and safely
rebuilds after structural edits or missed batches. It retains compact keys
most efficiently. Keep large text in the source record. Use `invalidate()`
when the grouping rule changes. Empty or stale lookups return no rows.

The [app benchmark](../crates/rstui/benches/apps.rs) exercises 200,000
posts in 10,000 channels. Each of 2,000 batches changes 50 read flags,
refreshes the index and checks 120 counts and previews without a Rust
allocation after setup. The median on an M1 Pro was 17.43 µs per batch
across five runs, ranging from 8.42 to 26.81 µs. These times include
the changes, lookups and result checks. Run it with the projection
command above.

### Apply a transaction and update grouped totals

Keep a reusable [`EditJournal`](../crates/rstui-data/src/collection/transaction.rs)
in the reducer. Validate against the tentative rows and return `Err` to
cancel the whole edit. This restores keys, values, ordering and revision.
Existing projections remain valid after a rollback.

```rust
use rstui::prelude::*;

let mut seats: Collection<u64, (&str, i64)> =
    [(1, ("sales", 4)), (2, ("support", 6))].into_iter().collect();
seats.track_changes(32);
let mut log = EditJournal::with_capacity(32);
let mut totals = GroupTotals::default();
let by_team = |_: &u64, &(team, n): &(&'static str, i64)| Some((team, n));
totals.refresh(&seats, by_team);

let result = log.transaction(&mut seats, |tx| {
    tx.insert(1, ("sales", 8));
    let remaining = tx.get(&2).ok_or("missing team")?.1 - 4;
    if remaining < 0 { return Err("not enough seats"); }
    tx.insert(2, ("support", remaining));
    Ok(())
});
assert!(result.is_ok());
assert_eq!(totals.refresh(&seats, by_team), 2);
assert_eq!(totals.get(&seats, "support").unwrap().sum, 2);
```

[`GroupTotals`](../crates/rstui-data/src/collection/totals.rs) tracks the
count, exact signed sum and mean per key. Return `None` from the classifier
to omit a row. With change tracking, repeated writes to a row trigger one
classification per refresh. Moves, deletes and missed batches rebuild from
current rows. Call `invalidate` when a filter or grouping definition changes.
Use [`JoinByKey`](../crates/rstui-data/src/collection/join.rs) to chain
`join_many`, `inner_join` and `left_join` over the resulting visible rows.
These pull related records as you iterate. A slice or a `take` bounds work.

The journal covers one in-memory collection. Reserve for the number of
operations, including repeated keys. Records need no clone. Keys, new
groups and growing capacities may allocate. Persist the committed snapshot
separately. Send external effects only after validation succeeds.

The projection benchmark above also runs 2,000 batches against 200,000
orders. Each batch rolls back a write, commits 50 edits, updates totals and
a secondary index, checks subscriptions and reads 120 matches across three
collections. After warmup the measured code allocated zero bytes. On an M1
Pro, the median batch cost across five runs was 7.26 µs, ranging from
6.47 to 8.42 µs. This excludes drawing and persistence.

### Subscribe to several sources

Give each subscriber its own [`Subscription`](../crates/rstui-data/src/subscription.rs).
Pass the same sources in order at the end of each reducer batch. Polling
coalesces changes without queues, locks or callbacks. An initial poll reports
`Replaced` for each source. Use `Subscription::from_current` to skip it.

```rust
use rstui::prelude::*;

let mut rows = Store::new(vec![3, 5]);
let limit = Store::new(2);
let mut visible = Derived::default();
let mut redraw = Subscription::default();
for new_row in [7, 9] {
    rows.update(|v| v.push(new_row));
    let count = visible.refresh([rows.revision(), limit.revision()], || {
        rows.get().len().min(*limit.get())
    });
    // Only the initial result changes the displayed count.
    assert_eq!(redraw.poll([count.revision()]).is_some(), new_row == 7);
}
```

`Derived` recomputes on changed dependencies and publishes only a changed
result. Pass every relevant revision, including those of collections.
Call `invalidate` for untracked inputs. A stable revision can also serve
as the key for a cached view. Observe the source directly when you need
to hear about a write even if the derived value is equal.

### Reuse buffers across projections

Use `Derived::refresh_into` when a filter produces a vector, string or
other reusable value. The first successful refresh takes the scratch
value. Reserve the second buffer before entering the loop. The projection
must clear or overwrite the buffer each time it runs.

```rust
use rstui::prelude::*;

let mut rows = Store::new(vec![1, 2, 3]);
let mut visible = Derived::default();
let mut scratch = Vec::with_capacity(3);
let filter = |source: &Store<Vec<i32>>, out: &mut Vec<i32>| {
    out.clear();
    out.extend(source.get().iter().copied().filter(|n| *n > 1));
};
let initial = visible.refresh_into([rows.revision()], &mut scratch, |out| filter(&rows, out));
let saved = initial.revision();
scratch.reserve(3);
rows.update(|v| v[0] = 0);
let same = visible.refresh_into([rows.revision()], &mut scratch, |out| filter(&rows, out));
assert!(same.is_current(&saved));
assert_eq!(same.get(), &[2, 3]);
```

Changed results swap buffers. Equal results leave the published revision
and both buffers in place. For fallible transforms, use
`try_refresh_into`. On error the last good value and its input revisions
stay available. Retrying the same change runs the transform again.
Partial results may remain in the scratch space. For one value outside a
projection, `Store::swap_if_changed` provides the exchange directly.

`Subscription::change` previews one source without acknowledging the
batch. Pass `selector.inputs()` or `derived.inputs()` to the
[store inspector](devtools.md#inspect-data-services) to see which inputs
changed since a successful refresh.

## Save and replay offline edits

Use [`DurableOutbox`](../crates/rstui-data/src/outbox/durable.rs) with
a JSON or SQLite `Document`. It keeps one delivery in flight and only
offers edits in a confirmed checkpoint. Newer arrivals can keep filling
the queue while earlier edits are being saved or sent.

```rust
use rstui::prelude::*;

type Edits = DurableOutbox<u64, String>;

enum Msg {
    Saved(SaveReply),
    Delivered(DeliveryReply<(), DataError>),
}

fn next(
    edits: &mut Edits,
    online: bool,
    submit: impl FnOnce(u64, &str) -> Result<(), DataError> + Send + 'static,
) -> Cmd<Msg> {
    if edits.dirty() {
        return edits.save(Msg::Saved);
    }
    if online {
        return edits.deliver(move |job| submit(job.id, &job.value), Msg::Delivered);
    }
    Cmd::none()
}
```

Supply your own `submit` function. The [runtime test](../crates/rstui-data/tests/durable.rs)
shows the complete reducer and an in-process receiver. Use the following
sequence for an application that can go offline.

1. Open `Edits::load(&document, 128)` before drawing or on a worker.
   The saved capacity applies when reopening a queue. Call `next` at
   startup and when connectivity returns.
2. Call `edits.enqueue(id, value)`. Generate a stable unique operation ID.
   On a duplicate or full queue, `EnqueueError` returns the input to the
   caller. Keep it available and show the error. On success call `next`.
3. On `Saved`, pass the reply to `apply_save`. Request another save when
   the result is `Dirty`. Call `next` on `Clean`. A failed checkpoint pauses
   delivery. Resolve conflicts before retrying. A busy producer can also
   call `deliver` when `ready()` reports an already durable edit.
4. On `Delivered`, use `apply_delivery`. Ignore `None` from late attempts.
   On `Some(Ok(_))` checkpoint the receipt with `next`. On failure keep the
   edit and schedule a retry or show a conflict. To release an interrupted
   attempt use `cancel_delivery`. A request already sent can still succeed.
5. On exit stop dispatching, release interrupted attempts and wait for
   `!dirty() && !saving()`. Unsent durable edits are available at restart.

Use a single dispatcher and an idempotent receiver. A crash after remote
acceptance but before a local checkpoint can replay the same ID. For a
single atomic snapshot of application state and pending changes, embed
[`Outbox`](../crates/rstui-data/src/outbox.rs) in your document and control
the checkpoint sequence manually.

### Inspect offline delivery and conflicts

```sh
cargo run -p rstui --example sync -- ./votes
```

The [example](../crates/rstui/examples/sync.rs) writes `pending.json` and
`accepted.json` to that directory. It starts offline. Press **1** through
**3** to queue votes, **q** to exit, then reopen it. Press **c** to make
the next delivery report a conflict and **o** to connect to the local
receiver. **r** retries, **d** asks about discarding the first vote, **n**
keeps it and **y** confirms. The buttons accept clicks. A replay of the
same operation and value leaves the peer's total unchanged.

Use [`SyncQueue`](../crates/rstui-data/src/sync_queue.rs) for this policy
instead of managing `DurableOutbox` jobs directly.

1. Call `load` before rendering. Set service availability, then call
   `poll(now)` in the reducer on startup, after changes and after replies.
   It starts at most one job. Dispatch a returned `SyncWork` with
   `work.command(send, Msg::Reply)`, or run the typed job on your executor.
2. Apply the resulting `SyncReply` and schedule a timer for `deadline()`
   when present. Classify delivery failures as `Transient`, `Conflict`
   or `Rejected`. Only transient failures consume automatic retries.
3. Build a [`SyncStatus`](widgets/forms-and-data.md#syncstatus) with
   `sync_status(&queue, now, detail)`. Supply a safe, short explanation.
   Map an action to `retry()` or `request_discard()`. Pass the returned
   permit along with the user's decision. A stale permit cannot remove a
   later operation. Poll after confirming so the decision is saved.
4. Local write failures pause delivery. Check `checkpoint_failure()`.
   For `Reload`, preserve the in-memory edits and reconcile the current
   file separately. For `Retry`, address the error and call `retry()`.
5. On quit, go offline and keep handling completions until `can_close()`.
   Pending saved edits can resume after restart. In-flight requests require
   a bounded timeout. `cancel_delivery()` releases the local attempt.
   The remote operation can still complete.

The queue persists edits and attempt counts. On restart, backoff timers,
peer errors and pending confirmations reset. Use receiver-side idempotency
and application-specific reconciliation. The example uses two single-writer
JSON files and a simulated conflict. A production receiver owns its durable
operation IDs, retention policy and concurrency rules.

## Link a live chart and table

Run `cargo run -p rstui --example telemetry` to explore two streams
retaining 100,000 observations each. The [monitor](../crates/rstui/examples/telemetry.rs)
starts with 50,000 visible observations. It ingests 64 new pairs per
tick. On terminals at least 76 cells wide it also displays a virtual table.

- Select a table cell or click the plot to inspect the same observation.
  Drag or press Shift+Left or Shift+Right to brush a range. Enter zooms
  to it. Use +/- to change scale or Page Up and Page Down to pan.
- Space pins a value for comparison. Arrow keys move through observations.
  End resumes live follow. Press p to pause updates.
- Tab into the [legend](widgets/charts.md#plotlegend) to show, hide or
  isolate series. Press Tab again to go back to the chart.

### Keep peaks while sampling

Append finite `PlotSample` values to a bounded `TimeSeries` with strictly
increasing IDs and nondecreasing timestamps. The ID can also serve as a
`CellSource` row key. Project with `SampledLine::update_rows` at the
**inner** plot width. Its output is bounded by four samples per column
plus up to two boundary neighbors. The extrema index preserves short
spikes and ties use the earlier ID. Projection is independent of how
many samples the table paints. Allocate the ring, both index buffers
and the output vectors once. Reserve for the largest expected terminal
width to avoid growth when resizing.

For a producer that delivers batches, pass its borrowed slice to
`TimeSeries::push_batch` once per update. The series validates every
sample before writing, including the transition from the previous tail.
An error leaves the series and index untouched. A successful call returns
the number of observations displaced, including any from the front of a
batch longer than the ring. The [telemetry example](../crates/rstui/examples/telemetry.rs)
updates two series in groups of 64 before projecting either one.

```rust
let rows = cursor.window(&series);
if let Some(scale) = cursor.scale(&series) {
    let body = Plot::new(scale, y_scale).layout(area);
    line.update_rows(&series, rows, scale, body.rect.width);
}
```

Borrow `line.points()` for an area or line layer and pass `line.ids()`
to the associated selection code. Use `PlotCursor::paint` after rendering
to highlight the range and crosshair. Use `PlotLegend::placement` beside
the selected cell to show grouped values. A pin refers to the original
ID until eviction. An evicted selection clamps to the oldest retained row,
and brushing ends if either endpoint has left the ring.

## Edit a date and time range

[`DateRangePicker`](widgets/forms-and-data.md#daterangepicker) pairs two
date fields and optional lists of local times. Give it the month's length,
weekday of the first day (Sunday is 0) and first day number on the same
axis as your events. The table must be continuous. The example uses
day 1 for February 1, so March 1 is day 30 in the leap year 2028.

```rust
use rstui::prelude::*;

let months = [
    CalendarMonth::new(2028, 2, 29, 2, 1),
    CalendarMonth::new(2028, 3, 31, 3, 30),
];
let mut range = DateRangeState::new(months, 27..=30).unwrap();
assert!(range.set_times(21 * 60, 9 * 60, 15));
assert!(range.committed().contains(29, 0));
```

Keep the state between draws. Reserve 49 columns and one row for an
interval with times or use `DateRangePicker::new(&range).height(width)`
for a narrow form. Render it after the table so its open panel covers
the rows behind it.

* Call `range.key(key)` for the focused control. Arrows move by day,
  week or time step. Page Up and Page Down move by month or eight time
  steps. Enter opens or confirms a field. Tab accepts and moves focus.
  At the first or last field, a tab out returns false to the parent form.
* Call `DateRangePicker::new(&range).hit(area, screen, pos)` on a click.
  Give the result to `range.choose(hit)`. A panel can flip above its
  field. The returned day uses the same integer axis as the selection.
* Preview with `range.value()`. Moving an endpoint through the other one
  temporarily moves both. Escape restores both. Compare `range.committed()`
  before and after handling an event to run a query only on confirmation.

The interval includes both endpoints. A start of 21:00 and an end of
09:00 require a later end day. Each time must be a multiple of the
minute step since midnight. Convert local times to service timestamps
in your app so you can resolve daylight-saving transitions there.

## Filter a sorted event log

Run `cargo run --release -p rstui --example activity`. The
[activity viewer](../crates/rstui/examples/activity.rs) generates
1,036,800,000 events across February and March 2028. It stores date
and clock labels, 24 histogram bars and the month information. Row
numbers determine event IDs, times and channels. No event list is built.

Press End to go to the last event. Press **h** for the selected hour
or click an hourly bar on a wide screen. Press **r** to restore every
row. Press **f** to edit a date range, Page Down to change month,
Enter to apply, and Escape to leave the filter. Arrows navigate events
again. All times are local and minute boundaries are inclusive.

If your underlying `CellSource` already follows a `SortKey`, use two
binary searches to locate the matching rows. This example assumes
`CellValue::Date` uses an integer minute on a common time axis.

```rust
use rstui::prelude::*;

fn filter_time(source: &dyn CellSource, table: &mut TableModel, from: i64, through: i64) {
    let time = SortKey::new(3, SortDirection::Ascending);
    let rows = time.sorted_rows(source, CellValue::Date(from, ""), CellValue::Date(through, ""));
    table.project_window(source, rows, TableQuery::default(), SearchMode::Substring);
}
```

The endpoints use natural order even on a descending source. Both
duplicates at the boundaries and all values between them are included.
Use `Predicate::Between` for unsorted records. Sorting a display column
leaves the original source order alone. If a source defines its own
collation or missing-value order, the key must match it.

With no further operations, `TableModel` stores just the range.
Additional predicates, fuzzy ranking and sorting visit only rows in
the window. `Facets::rebuild_window` accepts `table.source_window()`
to count the same candidates while ignoring its own column filter.
The active cell and row selections keep original IDs. Select-all for
`RowScope::Results` honors the window, while `RowScope::Source` still
covers every record.

### Select large runs of records

In `activity`, press **a** to mark the current matches. Space
toggles a record. Click the checkbox heading or a row's checkbox to
do the same. The count includes hidden checks. For example, mark all
1,036,800,000 rows, filter to the last hour, uncheck its 420,000
records and restore the full table. 1,036,380,000 checks remain.

```rust
use rstui::prelude::*;

fn check_results(source: &dyn CellSource, model: &TableModel, marks: &mut RowRanges) {
    let scope = RowScope::Results;
    if let Some(state) = marks.row_check(source, model, scope) {
        marks.set_rows(source, model, scope, state != CheckState::Checked);
    }
}
```

Create `RowRanges::with_capacity(&source, 64)` once in application
state. This reserves space for 64 disjoint runs and grows as needed.
Use `VirtualTable::new(source, model).row_ranges(marks).gutter(state)`
with the current header state. `marks.ranges()` gives the original
half-open intervals, useful when passing a selection to a batch job.
An ordered window, page or the entire source takes one run when
selected in isolation. A filtered or sorted view can produce many
runs, with extra scratch space when the indices are out of order.

These ranges use source positions within a single revision. Sorting
the view and adjusting filters preserve them. When the underlying
source changes, increment its revision and call `marks.reset(source)`
to discard old checks. For checks that must survive source changes,
use the model's stable ID selection with `TableModel::set_rows`.

The example uses direct IDs so resolving selected records is constant
time. Implement `CellSource::row_index` for custom IDs to keep the same
property. See [table measurements](benchmarking.md#ordered-table-windows)
for the scan comparison and the allocation check.

## Group and save a table

```sh
cargo run --release -p rstui --example traffic
```

The [traffic app](../crates/rstui/examples/traffic/main.rs) groups 10,000
generated channels by region and team. Select a header with the arrow
keys and press **Enter** to fold or expand it. Totals cover all matching
records, including collapsed rows. The member total counts memberships
across channels. A person in two channels would count twice.

Drag a vertical divider in the header to preview a new width. Release
to keep it or press **Esc** to cancel. Resize and focus loss also
cancel the drag. Use **Left** or **Right** to select a column,
**+** or **-** to resize,
**[** or **]** to move within a pin group, **p** to cycle pinning,
**h** to hide a detail column and **s** to cycle its sort. Press **q**
to save, then run the command again. **r** restores the full layout.
Pass `-- --state PATH` for a separate preferences file.

1. Implement [`CellSource`](../crates/rstui/examples/traffic/source.rs)
   with stable row IDs. Update its revision when the dataset changes.
   Run `TableModel::project` on the input when filtering or sorting.
2. Call [`TableGroups::project`](../crates/rstui-widgets/src/virtual_table/groups.rs)
   with label columns, summaries and a function mapping each source row
   and level to a stable group ID. Include the parent path in a subgroup's
   identity. Keep group IDs disjoint from record IDs. Groups use the first
   record's label and keep their first-seen order.
3. Pass `groups.view(&source)` to a second display model with an empty
   query. Reproject that model after `toggle` or a data change. Use
   `VirtualTable::sort_indicators` to show the original sort and apply
   paging on the final display order. For server-side paging, compute
   global summaries on the server. Local summaries only see loaded rows.
4. Save [`TableSettings::capture(&model)`](../crates/rstui/src/table_settings.rs)
   for a regular table. For grouped or server-ordered data use
   `TableSettings::from_columns(&display.columns, &sort)`. Call `update`
   to reuse an existing snapshot. Store the result in `Persisted` with
   JSON or SQLite. The snapshot omits filters, row data and selections.
   Save `groups.collapsed()` separately if those IDs should survive.
5. On startup, call `settings.restore(&mut model.columns)` and use its
   returned sort keys in the input query. Removed IDs are ignored, new
   columns keep their defaults and widths respect current limits.

The group index uses space proportional to records, groups and summaries.
Filtering, sorting and regrouping run in the reducer. Collapsing uses the
existing totals. Drawing requests only the visible cells.

### Page local and remote results

For local data pass `PageState` to `VirtualTable::page` after projecting
all records. Sort and filter the full input before building a
[tree](widgets/forms-and-data.md#child-rows-and-details) or grouped result
so children stay with their parents.

For a remote result, give the table the loaded server window directly.
A second `.page()` on that slice would drop records. Send sort and search
keys with each request so they apply across pages. Start with
`PageState::new(size, None)` when the total is unknown. Feed
`page.received(total, has_more)` from each accepted response and render
[PageControls](widgets/navigation-and-layout.md#pagecontrols). Keep a
history of server cursors for back navigation. A change of page size
preserves the old page's first record in the new local range. For
cursor-only APIs, restart the query if their cursors depend on page size.

### Filter and rank results

Use [FilterBar](widgets/forms-and-data.md#filterbar) to display the columns
from `TableControls::groups` or `sorts` in priority order. Pass the updated
slices into `TableGroups::project` and `TableQuery` in the reducer.
`toggle_sort` cycles ascending, descending and cleared. Keep other columns
with its additive flag. Bind left and right to `move_sort` or `move_group`.
Each returns the new focus position.

Build [FacetMenu](widgets/forms-and-data.md#facetmenu) from the same query
as the table. Recompute its counts on source, filter and search changes.
For example, a team filter on column 1 can be combined with a search on
column 0. Each team count includes the search and ignores the team filter.

```rust
let filters = [(1, Predicate::Facet(&teams))];
let query = TableQuery {
    search: input,
    search_columns: &[0],
    filters: &filters,
    sort: controls.sorts(),
};
model.project_search(source, query, SearchMode::Ranked);
counts.rebuild(source, 1, model.columns.visible_ids(), query, SearchMode::Ranked);
let mut options = FacetIndex::default();
options.rebuild(&counts, "", true);
let menu = FacetMenu::new(options.rows(), &teams).window(top, focus);
```

Ranking scores each match once. Exact labels precede prefixes, followed by
substrings and ordered subsequences. ASCII comparisons ignore case. Each
matching rank uses the typed sort keys, then source order. Use
`SearchMode::Substring` to preserve the usual global filter behavior.
`FacetSelection` compares display labels and represents absent values
separately from empty strings. Filter by typed values with `Equal` or
`Between` when two records can have the same label. Indexing new labels
and growing a selection can allocate in the reducer. Drawing checks and
counts borrows the prepared slices.

## Edit and paste cells

The [staffing sheet](../crates/rstui-widgets/examples/sheet_demo.rs)
implements [`EditableCells`](../crates/rstui-widgets/src/virtual_table/edit.rs).
It validates every field into a temporary schedule, then replaces the model
and advances its revision in one step. For larger datasets, clone the
borrowed `CellEdits` iterator for a validation pass before writing, or use a
database transaction.

1. Select a cell by its position in the projected result. Start a
   `TableEditor` with `begin(&view)`, send editing keys to
   `draft_mut().unwrap().edit_key(key)` while active and pass the editor
   into `view.editor(&editor)`. Submit with `commit(&mut source)` or
   discard the draft with `cancel()`. A rejected commit leaves the draft intact.
2. For copying, write the selected rectangle into an existing string with
   `model.write_quoted_tsv`. This preserves quotes, embedded tabs, empty
   fields and line breaks. Use `write_tsv` for flattened labels.
3. On paste, call `TablePaste::stage(&view, text, max_cells, max_bytes)`.
   Inspect `edits()` to show a preview. A ragged rectangle, a page overrun,
   malformed quoting or a duplicate merged destination fails before any
   write. See [copying a selection](#copy-a-selection) for terminal integration.
4. Call `commit(&mut source)` on the staged paste, then reproject after
   a successful write. Both paths check the source revision and row count
   again at commit time. A source should give every data change a new
   revision, even if its length stays the same.

## Copy a selection

Handle a copy gesture in the app. For a [CodeBlock](widgets/code.md#codeblock)
selection, pass the borrowed result of `copy_text` directly to
`rstui::terminal::clipboard::Osc52::Direct.copy(text)`. This requires
no extra string for the encoded payload. For a table, reuse a
[`Clipboard`](../crates/rstui-crossterm/src/clipboard.rs) to limit the
size of a copy and keep the text available for local paste.

```rust
use rstui::terminal::clipboard::{Clipboard, Osc52};
use rstui::widgets::{CellSource, TableModel};

fn copy_cells(
    clip: &mut Clipboard,
    model: &TableModel,
    source: &dyn CellSource,
) -> Result<bool, Box<dyn std::error::Error>> {
    clip.try_write(|out| match model.write_quoted_tsv(source, out)? {
        0 => Err(std::fmt::Error),
        _ => Ok(()),
    })?;
    Ok(Osc52::Direct.copy(clip.text())?)
}
```

Construct `Clipboard::with_capacity(64 * 1024)` once in app state. It
reserves 64 KiB each for the last selection and the current attempt.
On a formatting error or overflow the old selection stays intact. Local
paste can read `clip.text()` even if the terminal ignores copy requests.
Receive text from the terminal through `Event::Paste`.

Send only on a user's copy action, between frames. `copy` skips empty
text and redirected output. `Ok(true)` means the request was flushed.
The terminal can still reject it or impose a smaller limit. Use
`Osc52::Tmux` only for a tmux session with passthrough enabled. Use
`write_to` with an in-memory writer for tests. Neither method launches a
process or reads the system clipboard.

## Browse persistent chat history

```sh
cargo run --release -p rstui --features sqlite --example history
cargo run --release -p rstui --features sqlite --example history -- --state /tmp/rstui-history.sqlite3
```

The [example](../crates/rstui/examples/history/main.rs) seeds three channels
once, in the same transaction as its initialization marker. The default
database is `history.sqlite3` in the app state directory. This is a local
demo. Entered messages stay in the database.

Use **Left** and **Right** to change channels and **Up**, **Down** or
**Page Up** and **Page Down** to scroll. **[** and **]** fetch adjacent
pages. **r** jumps to the latest page. Press **Enter** to write a message,
then **Enter** to commit or **Esc** to discard. **q** waits for an active
write before quitting. If a write fails, the draft remains available.

[The loader](../crates/rstui-data/src/page_loader.rs) accepts a cursor and
cancellation token on a worker. Pass the resulting `PageReply` to `apply`
in `update`. `PageTarget::First` refreshes the window while keeping existing
items visible. `Before` and `After` can run independently. Duplicate requests
produce an empty command. Call `clear` before switching channels to discard
late completions. The example keeps four pages of at most 128 messages each.
It uses `PageShift::restore` to keep the same message selected across prepends.
The byte limit also applies to each page. A short page can still have a cursor.

Choose the [SQLite history API](../crates/rstui-data/src/sqlite/history.rs)
that matches the task.

| Task | Method |
|---|---|
| Load the newest messages or follow exclusive cursors | `SqliteStore::history` returns rows in chronological order for either direction. |
| Persist a batch and its upstream checkpoint atomically | Within `transaction`, use `tx.append_history` and `tx.put`. Propagate errors to roll back both. |
| Import a sustained stream | Keep a `history_writer()` on a worker. Each `append` reuses a prepared statement and commits a separate batch. |
| Catch up from a saved position | Keep `tail_history(stream, version, after)` on a reader connection. Start at zero and `drain` a bounded number of rows at a time. Decode borrowed fields inside the handler. |
| Limit local history | `retain_history(stream, count)` keeps the newest entries of one stream. Zero clears it. |

Sequence numbers belong to the database and can have gaps within a channel.
A tail advances after each successful callback. Save its `position()` with
the consumer state. A crash between processing and saving can replay events.
Choose a retention window long enough for offline readers. Keep callbacks
short because they hold a read snapshot. SQLite may allocate internally.
The zero-allocation checks cover Rust allocations for the measured payloads.

### Keep a reader anchored

Use [`ChannelList`](widgets/overlays-and-control.md#channellist) with a
filtered index for rooms. Give each visible conversation a bounded
[`FeedHistory`](widgets/overlays-and-control.md#messagefeed). Your own
message type can implement `FeedEntry` and return a borrowed `MessageRow`.
Keep the stable ID and the delivery state in the record.

```rust
use rstui::prelude::{FeedHistory, MessageFeed, MessageRow};

let mut history = FeedHistory::new(10_000);
history.push(MessageRow::Post { heading: "Operations", text: "Deploy complete" });
history.prepare(360, 120);
let timeline = MessageFeed::new(&history);
```

Append a batch before preparing the new viewport. Insert older pages
with `prepend` from newest to oldest. Both methods return displaced
records, which you can move to persistent history. Call `prepare` again
after editing a record via `get_mut` or resizing the pane. Each item keeps
its last measured width so resize work stays close to the visible page.

Scroll with `scroll_by` and resume following with `latest`. For mouse input,
use `hit_test` against the same rectangle used to render, then handle
`FeedHit::Older`, `Retry` or `Latest` in the reducer. Capture the application
key from `get(index)` before scheduling work. The index can change on eviction.

## Generate a settings wizard

```sh
cargo run --release -p rstui --example settings -- /tmp/rstui-settings.json
```

Edit the channel, press Tab to change visibility with the arrow keys,
then Enter for the next step. Enter on the last step saves the settings.
Shift-Tab moves back, F2 restores the last saved snapshot and Esc exits.
Unsaved edits require a second Esc to discard.

The [example](../crates/rstui/examples/settings.rs) loads typed JSON data
into a [generated form](widgets/forms-and-data.md#generatedform) and writes
validated settings in a background command. The reducer can continue editing
during a save. A successful response sets the baseline to the submitted
values and preserves later edits. A failed response leaves the form editable.

Build `FieldSpec` definitions once. Group them by `step`, use `required`
or `validate` for local checks, and `matches` to compare with another field.
A remote rule needs `remote()` on the definition and a call to
`model.schedule(field_id, deadline)` when a check is desired. Start
requests with `take_due` and deliver responses with `finish_validation`.
Resolve `FormAction::Blocked(SubmitBlocked::Pending(id))` by scheduling
a still-needed check. Failed validations focus the relevant field.

Use [conditional fields](widgets/forms-and-data.md#conditional-fields) to
show options only when a preceding toggle or choice enables them. The
model keeps hidden drafts for reopening, ignores their errors and skips
empty steps. Use `values()` to iterate the active fields across steps.
A direct `value(id)` lookup can still return a hidden draft.

Use `integer` and `checked` for typed reads. `value` and `values` provide
raw strings, including masked content. Masking affects the rendered text
only. Map the fields that belong in the saved document explicitly.
The example uses four public settings. Initial construction, larger input
strings and serialization can allocate. Rendering borrows existing controls
and feedback. Render `ErrorSummary::new(model.state())` alongside a compact
form to include validation messages.

### Edit a list of records

Use [RepeatableForm](widgets/forms-and-data.md#repeatableform) when a
person can add, move and remove entire groups of fields. Each record has
a stable ID. Reuse the same local field IDs in each editor. The list can
also mix schemas. Use `FormArray::from_rows` to load the saved state,
or `new` for an empty list. Only a window of labels and the current editor
are rendered. Both `targets.dirty()` and `FormState::dirty()` run in
constant time, so status bars can check them on every frame. A hidden
draft participates again when its controls become visible. Moving,
inserting and removing records can still shift their display order.

```rust
use rstui::prelude::*;

let mut targets = FormArray::new();
for (id, label, room) in [(17, "Builds", "#ci"), (31, "Reviews", "#review")] {
    targets.push(id, label, [
        FieldSpec::new(1, "Channel", FieldKind::Text).required().initial(room).reserve_bytes(64),
        FieldSpec::new(2, "Notify", FieldKind::Toggle).initial("true"),
    ]).unwrap();
}
targets.move_to(31, 0);
let ticket = targets.begin_submit().unwrap();
// Encode items immediately while they still hold the submitted values.
assert_eq!(targets.items().next().unwrap().2.value(1), Some("#review"));
targets.set(17, 1, "#builds");
assert!(targets.finish_submit(&ticket, Ok(())));
assert!(targets.dirty());
targets.reset();
assert_eq!(targets.ids(), &[31, 17]);
assert_eq!(targets.item(17).unwrap().value(1), Some("#ci"));
```

Use `FieldSpec::reserve_bytes(64)` for a field that typically holds up to
64 UTF-8 bytes. This reserves the editor and both save buffers when the
form is built. The character limits in `length` are independent of the
storage reservation. Longer edits can grow the buffers.

Send keys to `targets.key(key)`. On `FormAction::Submit`, start a save
with `begin_submit`. It validates every record, focuses the first blocked
one and rejects overlapping saves. For a constraint across records, call
`reject(item, field, message)` before submission. For a remote check, pass
the item ID alongside the ticket from `take_due` to `finish_validation`.
Moving a record keeps the ticket valid. Deleting the record or changing
its input invalidates the ticket.

Write the values from `items()` in display order. A successful reply saves
the order and values present at submission time. Changes made while waiting
stay editable. The array retains deleted records from the saved version so
`reset` can restore them. Their IDs become reusable when the deletion is
saved. Reset invalidates late replies locally. An application may still
need to cancel or reconcile a write that already reached its service.

### Build a form from JSON Schema

`cargo run -p rstui --example questionnaire` opens a notification form.
Pass `-- ./questions.json` to load your own schema. Change fields with Tab
and Shift-Tab, cycle a choice with the arrow keys and toggle a check with
Space. Enter validates and opens a confirmation. Y exits and prints the
answers as JSON. N returns to editing and Esc cancels from the editor.
F2 resets to the values loaded at startup or the last successful reload.

To reopen saved answers, give the [questionnaire](../crates/rstui/examples/questionnaire.rs)
one of these storage paths. Omit the schema filename to use the built-in
notification example.

```sh
cargo run --release -p rstui --example questionnaire -- --answers prefs.json
cargo run --release -p rstui --features sqlite --example questionnaire -- form.json --sqlite answers.db
```

With storage selected, Y saves in a worker and quits on success. Answers
are omitted from stdout. Use JSON with a single writer or SQLite to
coordinate writers across processes. The JSON file uses versioned
`Document` storage. The SQLite example uses the `questionnaire` namespace
and `answers` key. Use a separate file for each schema. If the stored
revision changed, the local draft remains on screen. Press R then Y to
discard it and reload. A load failure keeps the draft.

`rstui::JsonForm` is part of the default `data` feature. Compile the schema
once, draw `form.view()` as a [GeneratedForm](widgets/forms-and-data.md#generatedform)
and forward keys to `form.key`. Look up a field by the original property
name. `fields` returns an ID range so checkboxes can share a property.

```rust
use rstui::{JsonForm, data::json::{json, to_writer}};

let mut form = JsonForm::new(&json!({
    "type": "object",
    "properties": {
        "budget": {"type": "number", "minimum": 0.0, "default": 1.25},
        "notify": {"type": "boolean"},
        "rooms": {
            "type": "array",
            "items": {"enum": ["build", "support"]},
            "minItems": 1
        }
    },
    "required": ["notify", "rooms"]
}))?;
form.set(form.fields("notify").unwrap().start, "No");
form.set(form.fields("rooms").unwrap().start, "true");
let mut payload = Vec::with_capacity(256);
to_writer(&mut payload, &form.answers()?)?;
```

The adapter supports a [JSON Schema](https://json-schema.org/draft/2020-12/json-schema-validation)
subset for objects with named properties. Use integer or finite number fields with inclusive
bounds, booleans, single-line strings with Unicode character limits, and
string choices with `enum` or titled `oneOf` constants. Arrays take fixed
string `items.enum` or `items.anyOf` constants. Each value can be checked
once. `minItems` and `maxItems` apply to the whole group. A required boolean
accepts an explicit No. Required text needs a nonblank value. Optional blank
controls are omitted. The adapter treats `format` as a hint and rejects
unsupported constraints such as patterns and references. Check the
result against application rules before acting on it.

An optional object gets an inclusion checkbox. Switching it off hides all
descendants, stops their validation and omits the object from the answer.
Switching it back on reveals the local drafts. Required objects group the
controls without a checkbox. Use JSON Pointers to find nested IDs.
Escape `~` as `~0` and `/` as `~1`. For example, with the built-in schema,

```rust
let include = form.presence("/email").unwrap();
form.set(include, "true");
let field = form.fields_at("/email/address").unwrap().start;
form.set(field, "ops@example.org");
```

A group range includes all descendants and the inclusion checkbox, when
present. An empty pointer returns the entire form range. The compiler
accepts up to 32 nested object levels and 65,536 properties and controls
each. Nested objects need at least one property.

Use `JsonForm::from_values` to fill missing keys from schema defaults.
Use `JsonForm::restore` to reopen a saved answer while preserving omitted
optional fields. To save asynchronously, serialize the
borrowed answers returned by `begin_submit` before sending bytes to a worker.
Pass its ticket and result to `finish_submit`. Later edits stay dirty. Reuse
the byte buffer with `clear` for repeated submissions. Compiling a form,
growing an edit and constructing an owned JSON document can allocate.

## Schedule dependent field checks

Register stable field IDs on [FormState](widgets/forms-and-data.md#fieldfeedback).
Use `append(group, id, label)` to add several controls to one repeatable
record. `move_group` keeps the field order inside the record and preserves
the focused ID. `remove_group` moves focus to a surviving neighbour.
If an individual edit has split a record, moving the group packs its
fields together. Removing a group invalidates outstanding linked checks
in one traversal, even when the links form a cycle. Both operations reuse
the existing index and preserve the relative order of other fields.

When the start date changes, a previously checked end date may be invalid.
Call `form.link(start, end)` once at setup. On edit, invalidate the old
response before scheduling another check.

```rust
form.changed(start, true);
form.schedule_validation(end, now + Duration::from_millis(150));
```

Set one timer for `form.next_deadline()`. Drain `form.take_due(now)`
when it fires and carry each returned ticket into the worker response.
`form.finish_validation(&ticket, result)` accepts only the active job.
A changed dependency cancels delayed and active checks transitively.
`ready()` reports the first submission blocker without revealing errors.
`reset()` cancels outstanding replies and clears edit flags. Restore the
values themselves in the application model.

For [remote choices](widgets/forms-and-data.md#combobox), send a
`combo.request()` ticket with the search text, then call
`combo.receive(ticket, choices)` or `combo.reject(ticket, error)`.
On a `FilterHit::Remove(index)` from `FilterBar::choices(&combo)`,
resolve the stable ID through `combo.selected_ids().get(index)` and
call `combo.remove(id)`. This also works for selected items from earlier
pages.

## Edit and persist shortcuts

Run `cargo run -p rstui --example shortcuts -- ./shortcuts.json`. The
[example](../crates/rstui/examples/shortcuts.rs) loads overrides from a
versioned JSON file and saves changes in the background. Esc waits for
pending writes before closing the app. An unreadable file or an invalid
binding leaves the original file alone.

Use arrows or click to select a row. Slash searches names, scopes and
keys. Enter replaces a shortcut. Space adds an alternative, useful when
macOS or a terminal intercepts the first chord. During recording Ctrl+V
quotes the next key. Delete proposes disabling the action. Enter accepts
a valid draft and Esc cancels. Backspace outside the recorder restores the
default. Tab shows customized rows. F2 switches keymaps.

Keep a `ShortcutPreferences` instance and render `&panel`. Supply the
current panel rectangle to `handle_event` and `hit_test`. The panel lists the
active scopes, so keep the application's contexts in place while it is
open and send keystrokes to the panel first. Refresh it after changing
contexts externally. Use `PreferenceChange::Saved` and
`PreferenceChange::Profile` to capture `ShortcutSettings` with the default
`keymap` and `data` features. Register custom actions first. The restore
validates every entry and replaces the map in one operation. A profile
uses the same overrides as other profiles wherever that action is present.

For a backend reporting release events, add `--releases` to display
held-key hints. In your own app use `HeldKeys::with_releases(limit)` and
forward all key events and focus changes. Use `Keymaps::dispatch_event`
for normal commands to clear partial sequences when focus changes.
`HeldKeys::default()` keeps tracking off for press-only terminals.

The view, selection changes, paging, filtering and draft capture reuse
storage. Committing an edit can rebuild labels and bindings, and saving
a snapshot owns its data.

## Navigation and scheduling

[`RouteStack`](../crates/rstui-data/src/route.rs) keeps a bounded history
of typed routes plus each screen's scroll, selection or focus. Update
`state_mut()` before leaving a screen. Use `try_push` for an unsaved-edit
guard or a redirect. `back` and `forward` restore the stored state. Retain
stable IDs and validate them against the current data when restoring.

Use a [`Debounce`](../crates/rstui-data/src/schedule.rs) for replaceable
search text, `RateLimit` for a request budget, and `Batcher` for ordered
updates with a size or time threshold. The reducer supplies the clock.
Schedule the next wakeup with `Cmd::tick` or an app tick subscription.

`rstui::run` starts up to four workers on demand. With no pending work or
ticks the shell can wait for input. Delayed commands share one deadline
queue. `rstui::run_pooled` accepts a different worker limit. Queued commands
can still grow without bound. Use a [prefetch queue](#limit-work-during-fast-scrolling)
for speculative reads and a bounded feed for high-rate producers. A long-running job or retry delay occupies a worker. Keep queued
jobs independent, and settle important writes before returning `Cmd::quit()`.

### Open a link and guard navigation

```bash
cargo run -p rstui --example routes -- '/rooms/2?unread=true'
```

The [channel browser](../crates/rstui/examples/routes.rs) loads the
selected room and preloads one adjacent room. Scroll down, Tab into the
filter, press Home to show all messages and use 1–3 to visit another room.
Use b and f to restore both scroll and focus. Press e to edit a temporary
draft and Esc to return to navigation. Changing screens now asks for
confirmation. The example discards a draft only after the new screen
opens. Quit with q.

Parse a [`RouteLink`](../crates/rstui-data/src/link.rs) once per input.
Use an exact array pattern such as `Some(["rooms", id])` with `path()`.
Read typed values with `parameter::<bool>("unread")`, validate allowed
names and check that the channel exists. A missing value yields
`Ok(None)`. Malformed escapes, duplicate decoded names, dot segments
and embedded path separators fail parsing. Use `set` and `Display` to
produce a canonical local link. Reuse the link and an output string in a
busy reducer.

1. Wrap the stack in a [`Router`](../crates/rstui-data/src/router.rs).
   Call `navigate` with Push, Replace, Back or Forward. The guard receives
   both screens and can capture shared context. Redirects pass through the
   same guard up to 16 times.
2. For `Navigation::Confirm`, show a `Modal`. Call `resume` with the
   prompt ticket and updated guard context, or `cancel` to keep the
   current screen. A confirmation cannot commit a load directly.
3. For `Navigation::Loading`, request the target's data. A fresh cache
   hit can commit immediately. Join pending requests by key, and check the
   target and ticket again before applying a result. Cancel failed loads
   and any pending navigation invalidated by edits or access changes.
   A newer action invalidates prior tickets. Use the loader's cancellation
   mechanism separately if a superseded read should stop.
4. Commit on success. Persist only `history()`. Restore via `Router::new`
   after validating saved routes and view state against current data.

[`RouteOutlet`](widgets/navigation-and-layout.md#routeoutlet) shares its
layout with click handling. Pass `content_area` to the body. The crumb and
section indices returned by `hit_test` still identify the original labels
after elision and scrolling. Route arrow keys to `key` while the switch
has focus.

### Limit work as input changes

Run `cargo run -p rstui --example pacer` to search three directories of
10,000 entries each. Type into a column, Tab to another, then Enter to
flush just that search. F2 pauses or resumes new work. The example uses
two workers, recycles a result vector per column and stops ticking when
nothing is due. The [source](../crates/rstui/examples/pacer.rs) also shows
how to render queue counters with `render_work_status`.

Use a [`Pacer`](../crates/rstui-data/src/pacer.rs) for replaceable effects.
Give each independent operation a stable key, a fixed capacity and a
concurrency limit. Pick `Pace::Debounce` with `max_wait` for typing,
`Pace::Throttle` for leading and trailing previews, or `Pace::Immediate`
to collapse updates behind an active worker. An optional shared
`RateLimit` caps starts across keys, including retries. The scheduler
retains at most one worker, one pending input and one deadline per key.

1. Call `push` with the latest input and a monotonic timestamp. At
   capacity, new keys return both arguments to the caller. Cooling and
   running keys count toward capacity.
2. Drain `poll(now)` in the reducer. Return `job.command(...)` effects,
   then set the next wakeup from `deadline(now)`. Recheck after each
   transition. A deadline of `None` needs no timer.
3. Return every worker's ticket even after cancellation. Only apply a
   result if `finish(ticket)` succeeds. For a transient failure, return
   the job through `retry(job, now)` instead. Superseded work cannot
   replace fresher data or schedule another retry.

The queue reserves memory once. Compact keys and inline inputs keep
steady-state scheduling allocation-free. Creating worker commands, owning
large payloads or cloning heap-backed keys can still allocate. Use
`Batcher`, a bounded `Feed` or a durable outbox for events where every
value matters. Frame pacing independently limits drawing frequency.

## Inspect a running app

The [interactive inspector](devtools.md#interactive-inspector) shows
rolling frame timings alongside a bounded event log. Enable
`rstui-devtools/data` for [service panels](devtools.md#inspect-data-services)
including query dependencies, route matches and sync recovery. Add an
`InspectorPanel` that borrows application state to display the selected
worker, request or viewport. Keep it behind an application feature
if only developers need it. The example accepts an optional path for
persisting workspace preferences.

```sh
cargo run --release -p rstui-devtools --example inspect -- layout.json
```

## Verify the app

```sh
cargo test -p rstui-data --all-features
cargo test -p rstui --all-features --examples
cargo run --release -p rstui --example inbox -- --headless
cargo bench -p rstui --bench apps --features sqlite
cargo run --release -p rstui --features sqlite --example history -- --bench
python3 scripts/check-inbox.py --sqlite --http
```

The HTTP tests use a loopback server. The interactive test verifies the
initial request, an unchanged response and a changed feed on the timer.
The history benchmark creates a
temporary database, writes 200,000 posts in 200 transactions across 10,000
streams, reopens it and verifies the busiest stream and each channel.
On an M1 Pro the median of five runs was 156,756 posts/s with batches
of 1,000. Reading back the busiest 10,000 posts took a median 161 µs per
page across 79 pages. Storage and transaction size affect both results.

Five release runs with the in-memory terminal on an M1 Pro gave the
following 400×120 rates. The workload column counts measured frames
per run. Rendering uses loaded data. Initial I/O and terminal output
are separate. Each measured run used zero Rust allocation calls.

| Example | Workload | Median fps | Range |
|---|---:|---:|---:|
| Inbox, JSON preferences | 1,000 | 2,772 | 1,619–3,648 |
| Inbox, SQLite preferences | 1,000 | 3,072 | 1,313–3,595 |
| Grouped traffic table | 1,000 | 3,037 | 1,076–3,338 |
| SQLite history scrolling | 512 | 4,439 | 3,514–4,503 |

The two inbox modes read the same in-memory rows during navigation.
Their overlapping ranges illustrate scheduling variability. Use the
separate history benchmark above to assess disk performance.

The app benchmark checks the examples with the workspace allocator. It
also measures scrolling a grouped table, changing its column layout,
inspecting the cache and opening the inbox diagnostics panel.
The PTY check sends keys to real processes
at 400×120, reopens their data and verifies the reconstructed screen. Both
use temporary stores. Headless inbox runs treat explicit state and cache
paths as read-only. Supplying a state path in headless mode requires an
existing file. See [testing](testing.md) and [performance](benchmarking.md).

## Arrange and inspect a service graph

```sh
cargo run --release -p rstui --example network
```

[Network](../crates/rstui/examples/network.rs) links eight services to
120 consumers. Tab and Shift+Tab move between nodes. Drag a node or use
the arrow keys to pin it, press **r** to release it, **v** to show
nearest-site regions, Space to start or pause motion and **q** to quit.

The reducer calls [ForceLayout](widgets/charts.md#network-layouts) on
ticks and stops requesting them when movement settles or after 240
steps. The view borrows the resulting points and links. With the overlay
enabled the reducer also prepares a [PlotMesh](widgets/charts.md#nearest-observations-and-triangulation)
so the whole plot becomes clickable. The point and link data can also
back an accessible text list keyed by the same node IDs.
