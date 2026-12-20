# DevTools — live, in-app performance introspection

`rstui-devtools` is the **live** counterpart to `cargo xtask bench` /
`cargo xtask perf` (the offline loop, see
[`docs/benchmarking.md`](benchmarking.md)). It is what you reach for when
you are *building an app on rstui* and want to see, inside the running
program, exactly where a frame's time and memory go — the Chrome
DevTools experience for a TUI.

It is an **opt-in leaf crate** ([ADR 0018](adr/0018-devtools-and-perf-tooling.md)):
it depends on `rstui-core`/`-widgets`/`-runtime`. The kitchen sink and
allocation benchmarks opt in. The shipped libraries keep
`unsafe_code = "forbid"`; the one audited allocator shim lives here, in
the crate you opt into.

```sh
cargo run -p rstui-devtools --example devtools_demo
```

renders all four tabs over a deterministic `TestBackend` (it doubles as a
snapshot smoke test). The kitchen sink wires the *live* overlay behind
`F12`.

## Interactive inspector

Run the [interactive example](../crates/rstui-devtools/examples/inspect.rs)
in a terminal. The optional file stores the selected tab, split percentage,
orientation and whether details are shown. Omit it for an in-memory session.
The example reads preferences on startup and saves edits after the terminal
has been restored. `Persisted<String>` reports a conflict if a second process
changed the file. The event log, filters and recording state stay in memory.

```sh
cargo run --release -p rstui-devtools --example inspect -- layout.json
```

**Events** shows a simulated feed of 100 diagnostics per tick, with a
20 ms tick interval. **Frames** shows live batches from the runtime
observer. Each row has a stable ID. Press Enter to pin the current
arrival and End to return to live updates. A filtered or expired selection
has no active target, so opening a source cannot accidentally use a new
record at the same screen position.

| Input | Result |
|---|---|
| Left, Right, Tab, Shift+Tab or tab click | Switch panels |
| Up, Down, Page Up, Page Down, Home, End or wheel | Move selection or scroll focused details |
| Row click or Enter | Select a specific record |
| `d` or click in fields | Focus details, then use `d` to return |
| `s`, `a`, `v` | Switch orientation, restore automatic sizing or toggle details |
| Drag divider, `+`, `-` | Resize the list |
| Space, `c` | Pause both histories or clear only the active one |
| `/`, type, Enter or Escape | Apply or cancel an event filter |
| `l` | Cycle the minimum event level |
| `o` or source click | Show a caller-supplied source location |
| `q` or Escape | Exit when outside the filter |

### Inspect widgets

Press F12 in the inspector example to see the filtered log as a live
table. Press it again to return to the inspector. **Table** reports the
source revision, projected row count, sort priority, visible columns and
selection. **Viewports** shows where pinned and scrolling rows and
columns land. Use either to verify the effect of filtering or resizing.

Enable `cache-stats` for hit and miss counters. Toggle to the grid a few
times and look under **Cache** for the Markdown heading's hit rate.

```sh
cargo run --release -p rstui-devtools --features cache-stats --example inspect
```

The [panel adapters](../crates/rstui-devtools/src/panels/mod.rs) borrow
model state. Use `TablePanel::new(&source, &model)` without reading
cell values. `VirtualTable::with_windows` passes the first row of the
page and both axis windows to a closure. Give `ViewportPanel::new` a
slice of named windows. Each `AxisWindow::bands()` range excludes its
end. Row indices are local to the page. Add the first row before mapping
to source data. Gaps and padding have no item ID.

`FormPanel::new(&form)` tracks fields by stable ID. It shows dirty and
touched flags, pending checks, errors and submission status. It cannot
see field values. Use `show_labels(true)` or `show_errors(true)` only when
that text is safe to display.

`RenderCache::current_stats()` returns a copy of counters for the active
scope, suitable for use as an `InspectorPanel`. Use `cache.stats()`
between draws. `reset_stats()` preserves warmed layouts and `clear()`
drops them. Each lookup counts once, even when a frame uses several
layouts. Explicit per-widget caches and plain text fast paths bypass
these counters. With the feature disabled the counters and their
updates are compiled out.

For a separate 400×120 check of each adapter, run

```sh
RSTUI_CHECK_FRAMES=1 cargo test --release -p rstui-devtools --features cache-stats --test panels -- --nocapture
```

### Inspect data services

Enable `rstui-devtools/data` in a developer build. The same `Inspector`
can borrow several services. Capture a single `Instant` in the view so
age and retry timings describe the same moment. The example assumes
a graph of string keys and route names that are safe to show.

```rust
use rstui_devtools::{Inspector, InspectorPanel, panels::{QueryPanel, RoutePanel}};

let queries = QueryPanel::graph(&graph, now)
    .labels(|key| key)
    .connection(&health);
let routes = RoutePanel::new(&router, |route| route);
let pace = pacer.stats();
let panels: &[&dyn InspectorPanel] = &[&queries, &routes, &pages, &pace, &sync];
frame.render_widget(Inspector::new(panels, &navigation), frame.area());
```

| Panel | What to look for |
|---|---|
| `QueryPanel::graph` | A star marks an explicit watch. Compare the dependency step with data freshness, pending workers, queued jobs, reachability and the next probe deadline. A failed refresh may still have data. |
| `QueryPanel::cache` | Supply a stable slice of keys. Inspecting a visible entry leaves its idle time and eviction priority alone. A missing key stays in its place. |
| `RoutePanel` | Compare the previous, current, next and pending route names with the guard, preload and history state. Use `RoutePanel::history` for a plain stack. |
| `PageLoader` | Check loading and error flags for the initial page and both edges, cursor availability and retained item counts. |
| `PacerStats` | Check queue depth, cooldowns, throttling, rejection, retries, cancellation and stale replies. |
| `SyncQueue` | Diagnose local checkpoint failures separately from delivery failures. Inspect outstanding edits, retry and discard state and whether it is safe to close. |

These panels never print stored values, cursors, error bodies, local
navigation state or mutation keys. Choose route and query labels that
exclude private parameters. With opaque cache keys, omit `labels` and
use the index. The [service checks](../crates/rstui-devtools/tests/panels.rs)
exercise 100,000 queries, 100,000 paged records and 10,000 offline edits.
Run the panel check above with `--all-features` to include them.

Use `StorePanel` to inspect a subscriber before it polls. Pass the
sources in the same order as the reducer. Each row compares the live
revision against the cursor, including replacements whose generation
happens to match. The panel reads the selected revisions without looking
at any stored values. An invalidated or new cursor shows "unobserved".

```rust
use rstui_data::{Store, Subscription};
use rstui_devtools::panels::StorePanel;

let mut pending = Store::new(0);
let updates = Subscription::from_current([pending.revision()]);
pending.set(1);
let now = [pending.revision()];
let panel = StorePanel::new(&["Pending"], &now, &updates);
assert!(updates.pending(&now));
```

For a multi-input derived result, pass `derived.inputs()` as the last
argument. A single-input selector also exposes `selector.inputs()`.
Only use display labels suitable for diagnostics.

### Inspect bindings and workers

Enable `rstui-devtools/keymap` to pass `&Keymaps` as a panel. It reads
the active profile with overrides, lists each context and shows which
bindings are eligible. A higher-priority binding can still win a chord.
The panel shows the pending prefix length and configured alternatives.
It never consumes a key event. Call `InspectorState::follow()` on profile
switches because registrations can move. For a custom view, use
`Keymaps::bindings()` to traverse entries or `Keymaps::binding(index)`
to jump to a visible one. Format each borrowed `BindingInfo` directly.
The first use after an override can rebuild the profile. See the
[input benchmark](benchmarking.md#input-and-request-handling) for the
cost of dispatch and matching asynchronous replies.

Enable `rstui-devtools/ai` for three worker views. To correlate an
interruption with an active run, match the **Worker** number across
the **Runs** and **Requests** panels.

```rust
use rstui_devtools::{Inspector, InspectorPanel, panels::RunPanel};

let slots = [("Review", &review), ("Search", &search)];
let panels: &[&dyn InspectorPanel] = &[&RunPanel::new(&slots), &forest, &queue];
frame.render_widget(Inspector::new(panels, &navigation), frame.area());
```

Keep the slot order stable. `AgentForest` respects collapsed branches and
shows IDs instead of names. `PendingQueue` exposes request kinds and form
status while keeping tool arguments, sign-in links and form text out of the
inspector. A worker number is local to this process. Keep the original
`RequestId` for dispatch. These views are read-only.

```sh
RSTUI_CHECK_FRAMES=1 cargo test --release -p rstui-devtools --all-features --test panels -- --nocapture
```

### Add a panel

A panel borrows the model. The inspector asks for one summary per visible
row and fields for the selected row. Titles come from a window of up to
256 neighboring tabs. `format_args!` writes into clipped rows without
allocating a string. Fetch a new snapshot in each update and view. Keep
panels in a stable order and give mutable datasets a stable `key` and
corresponding `locate`. The default mapping uses the row index.

```rust,ignore
use rstui_devtools::{InspectorPanel, InspectorRow, InspectorFields};
struct Workers<'a>(&'a [(&'a str, usize)]);

impl InspectorPanel for Workers<'_> {
    fn title(&self) -> &str { "Workers" }
    fn len(&self) -> usize { self.0.len() }
    fn row(&self, i: usize, row: &mut InspectorRow<'_>) {
        let (name, queued) = self.0[i];
        row.write(format_args!("{name}  {queued} queued"));
    }
    fn details(&self, i: usize, fields: &mut InspectorFields<'_>) {
        fields.field("Worker", self.0[i].0);
        fields.field("Queued", self.0[i].1);
    }
}
```

Build the same borrowed slice during input and drawing. Use
`state.handle(panels, area, &event)` in the reducer and
`Inspector::new(panels, &state)` as the widget. `Inspector::hit_test`
and `Inspector::visible` expose the geometry for a custom input scheme.
After the snapshot borrow ends, handle `InspectorAction` requests in
the application. The widget has no file, editor or clipboard access.
`Diagnostic::here()` captures a source path only on explicit opt-in.

`EventLog::with_capacity(n)` reserves storage for events and their filtered
indices. A new record checks only its own target and name. Filter changes
scan retained metadata once, independent of draws. Search ignores ASCII
case. A zero capacity disables recording. The log keeps static labels,
optional IDs, elapsed times, durations and source locations. Choose labels
that are safe to display. The [stress check](../scripts/components/inspector_actions.rs)
cycles a 100,000-record ring through 100,000 additional writes, filter
changes, navigation, hit tests and 1,000 redraws.

## The three pieces

### 1. Allocation tracking — one line

A global allocator shim over the system allocator that counts every
allocation/free and live/peak bytes with relaxed atomics. Install it once
in your **binary** (not a library):

```rust,ignore
#[global_allocator]
static GLOBAL: rstui_devtools::alloc::CountingAllocator =
    rstui_devtools::alloc::CountingAllocator::system();
```

Then anywhere, `rstui_devtools::alloc::snapshot()` reads the counters and
`snap.delta(&earlier)` gives the bytes/allocs a span of work cost.
Snapshotting only reads atomics — it never allocates — so it is safe to
call inside a frame observer. Without the allocator installed every count
is a static zero (the overlay's Memory tab just shows zeros — still
well-formed), so the allocator is genuinely optional.

### 2. `PerfMeter` — caller-owned per-frame history

`PerfMeter` is model state you own (the ADR-0012 §P1 `FpsMeter` /
`ScrollState` seam — *not* a retained widget tree), typically behind an
`Rc` so the frame observer can write it while your `view` reads it:

```rust,ignore
use std::rc::Rc;
use rstui_devtools::{PerfMeter, DevToolsAdapter};

let perf = Rc::new(PerfMeter::with_capacity(240)); // ring of the last 240 frames
let app  = MyApp::new(Rc::clone(&perf));           // app holds it, reads it in `view`
let mut observer = DevToolsAdapter::new(&perf);    // the runtime writes it

// Any runtime entrypoint has a `*_with_observer` twin (ADR 0018 §3); the
// zero-observer path is byte-identical and pays no timing cost.
rstui_runtime::run_threaded_with_observer(app, backend, &mut events, &mut observer)?;
// For a bounded pool use run_pooled_with_observer. With the async feature
// use run_async_with_observer(...).await inside a tokio runtime.
```

`DevToolsAdapter` implements `rstui_runtime::FrameObserver`; on every
loop iteration the runtime hands it a `FrameMetrics` (per-phase
`logic`/`view`/`flush` durations, the RT-01 `produced` flag, coalesced
event count, input→frame latency) and it pairs that with the
`CountingAllocator` heap delta into the meter.

Headless (tests): `rstui_runtime::Harness::last_frame()` exposes the same
`FrameMetrics`, so you can assert performance properties deterministically
without a terminal.

Read the history back through the scoped accessor (the borrow must not
outlive an `on_frame`):

```rust,ignore
perf.with_session(|s| {
    println!("{:.0} fps, frame p99 {:?}", s.fps(), s.phase(rstui_devtools::Phase::Total).p99);
});
```

#### Explore a long history

Use `PerfSession::phase(Phase::Total)` for exact duration statistics.
The median uses the lower middle sample, p95 and p99 use nearest rank.
The **Events** tab measures from the first decoded input. Each painted
input batch contributes one sample to each available distribution.

| Phase | Where the timer stops |
|---|---|
| `Phase::InputHandler` | The last handler and its immediate commands have finished. |
| `Phase::InputUpdate` | The final poll and any due tick have completed. State is ready to paint. |
| `Phase::InputLatency` | The backend has flushed the frame. |

Ignored motion, standalone ticks and worker replies cannot lower these
percentiles. The traces leave gaps for those iterations. The Frames
inspector shows the selected batch's times. Use `s.input_handler(index)`
for its handler time. This is `None` when the batch skipped painting,
had no input or came from a recording without a separate handler clock.
`s.totals().handler_frames` counts the available handler samples.

```rust,ignore
use rstui_devtools::Phase;

meter.with_session(|s| {
    if s.totals().handler_frames > 0 {
        println!("input p99 through handlers {:?}", s.phase(Phase::InputHandler).p99);
    }
    if s.totals().input_frames > 0 {
        let update = s.phase(Phase::InputUpdate);
        let frame = s.phase(Phase::InputLatency);
        println!("input p99 through update {:?}, through flush {:?}", update.p99, frame.p99);
    }
});
```

For a slow handler, inspect batch size, command work and the reducer.
A gap between handler completion and paint readiness for the same frame
points to polling or a due tick. Inspect a matching pair of timestamps because the two p99 values
can come from different batches.
When only the flush percentile is high, check the View and Flush costs
on those frames. The [pointer replay](benchmarking.md#pointer-latency-inside-the-runtime)
times presses, moves, crossings and drops separately. A
[PTY trace](benchmarking.md#input-to-matching-screen-update) also covers
time spent waiting for the process to receive the input.

#### Inspect individual input reports

In the [gallery](kitchen-sink.md#keybindings), drag a card between
Kanban columns, press F12 and select **3 · Events**. The lower table
groups the last 256 reports of each kind. A long drag can fill its own
window without evicting the press or release. On a small terminal the
overlay keeps the batch cards first. The per-kind statistics remain
available through the API.

```rust,ignore
use rstui::runtime::InputKind;
use rstui_devtools::{DevToolsAdapter, PerfMeter};

let meter = PerfMeter::with_capacity(240).with_input_history(256);
let mut observer = DevToolsAdapter::new(&meter);
rstui::run_with_observer(app, &mut observer)?;
if let Some(stats) = meter.input_stats(InputKind::Drag) {
    println!("{} motions, handler p99 {:?}", stats.reports, stats.handler.p99);
    if let Some(timing) = stats.to_flush {
        println!("{} motions sharing a flush, flush p99 {:?}", stats.with_frame, timing.p99);
    }
}
```

The **handler** clock starts at dispatch for each individual report. It
ends after that handler and its immediate commands. A bypassed repaint
still contributes a handler sample. **Flush** uses the same start and
includes later handlers in the same batch and the resulting draw.
Several reports can share one flush. A superseded motion can therefore
contribute a sample without ever appearing as a separate image. Use the
[continuous motion replay](benchmarking.md#continuous-pointer-motion)
to measure which positions reached the PTY.

`with_input_history` reserves the storage when the meter is built.
It stores durations and counts, omitting coordinates, keys and text.
Each input kind retains its own exact ranks. A window of 2–256 reports
keeps a [sorted copy of the samples](benchmarking.md#recording-individual-drag-reports)
alongside the original order. Larger windows use a balanced tree. Both
return the same nearest-rank percentiles, including after wraparound.
`clear()` empties the histories in place. `set_paused(true)` discards
any partial batch.
Without this option a meter tracks batches only. A custom observer
wrapping `DevToolsAdapter` must forward `on_input_start`,
`on_input_kind` and `on_input_batch` for the individual samples.

#### Match state changes to external input

[`InputTrace`](../crates/rstui-devtools/src/input_trace.rs) captures
the decoded input, last handler, paint-ready state and flush boundaries
on the same clock as a driver. Pass a function returning monotonic
nanoseconds. The [gallery example](../crates/rstui-kitchen-sink/examples/board_input.rs)
uses `rustix` on Unix and forwards to the existing performance meter.

With [threaded output](runtime.md#overlap-input-with-terminal-output)
the backend flush ends when it submits the frame. The driver uses
`_submit` in the CSV for this endpoint. The matching PTY measurement
still includes delivery. A delay in the previous frame's output can
include waiting for the one available worker slot.

```rust,ignore
let mut trace = rstui_devtools::InputTrace::new(4096, || {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as u128 * 1_000_000_000 + t.tv_nsec as u128
})
.with_classified_events(80_000)
.with_frame_times();
rstui::run_with_observer(app, &mut trace)?;
trace.write_csv(std::fs::File::create_new("input.csv")?)?;
```

With the SDK's `async` feature, use the same trace on the UI task.

```rust,ignore
// Optional on a fresh current-thread runtime with time enabled.
rstui::runtime::prepare_async_driver().await;
let app = rstui::run_async_with_inbox_and_observer(app, &mut inbox, &mut trace).await?;
```

For an app without a producer, use
`rstui::run_async_with_observer(app, &mut trace).await?`. The
[comparison commands](benchmarking.md#comparing-the-sync-and-async-loops)
drive both paths. `prepare_async_driver` yields once and waits one 1 ms
timer period plus scheduler overhead to initialize lazy driver state.
Skip it for an active runtime. It cannot warm every worker on a
multithreaded scheduler. Separately measure startup if the first
visible frame is part of the latency budget.

Allocate for the entire run, including warmup. Each record describes
one input batch, even when no repaint occurred. By default the trace stores
only counts and times. It stops at the reserved limit, increments `missed()`
for each later batch and rejects incomplete exports. CSV writing happens
after terminal teardown. Use the [paired PTY driver](benchmarking.md#input-batch-timing)
to check which visible change each batch produced.

Use `.with_classified_events(limit)` to pair each handler with its
event class. The CSV column `event_kinds` can contain `press drag release`
for a single frame or `resize-400x120` when a terminal changes size.
The trace omits key identities, modifiers, mouse coordinates and text.
The in-memory `event_kinds()` slice has the same order as `event_times()`.
If you wrap an observer, forward `on_input_kind` to preserve this detail.
The default hook forwards the timing to `on_input_update` once.

The classified trace also records when each report has been decoded,
just before dispatch. Forward `on_input_start(report, received)` if you
wrap this observer. The `received` instant is shared across the batch.
The first report starts at offset zero, and each additional report
costs one clock read. The `event_starts()` offsets align with
`event_times()`. The CSV column `event_starts_ns` holds the corresponding
absolute times. Subtract each start time from the matching completion
time to separate handler work from polling between events.

For just the timings, `.with_event_times(limit)` reserves one
slot per **report**. Each `event_updates_ns` field lists absolute
handler completion times, separated by spaces, in input order.
The last value equals `updated_ns` for the batch. The runtime calls
`FrameObserver::on_input_update(report, handled)` after each event using
the same timestamp as the burst time budget. This includes immediate
commands. The report number starts at one for each batch.
`event_times()` exposes these offsets from receipt of the first event,
in batch order. Check `missed_events()` before analyzing a trace in
memory. A full event buffer stops recording and prevents CSV export.

To count allocations as well, install [`CountingAllocator`](../crates/rstui-devtools/src/alloc.rs)
as the program's global allocator and call `.with_allocations()` after
`InputTrace::new`. This adds five CSV columns. `allocations`,
`allocated_bytes`, `deallocations` and `net_live_bytes` correspond to
the optional `InputBatch::allocations` field. `reallocations` counts
successful resizes, including shrinking and same-size requests.
`InputBatch::reallocations` is zero when tracing is disabled. Without the
counting allocator the counters have no data.

To enforce a zero-heap budget over a smaller region, sample
`rstui_devtools::alloc::HeapCounters` with the same global allocator.
A request that resizes a buffer in place still counts.

```rust,ignore
use rstui_devtools::alloc::HeapCounters;

let before = HeapCounters::read();
terminal.draw(|frame| app.view(frame))?;
let activity = HeapCounters::read().delta(&before);
assert!(activity.is_zero(), "{activity:?}");
```

The first interval begins at `FrameObserver::on_initial_frame`, after
the initial draw. Subsequent intervals start after each observer callback,
including ticks, messages and command completions. Each input sample
ends at the input callback, before clock calibration and CSV formatting.
It includes input polling and decoding as well as the update and paint.
Allocation totals are process-wide. Use an isolated application when
you need to attribute the cost to one action.

Read `trace.session_heap()` for the process totals from the initial
draw's callback through the last observed batch. This includes time
between input reports and frames driven solely by messages or ticks.
It returns `None` before the initial callback or without allocation
tracing. Later teardown and trace export do not change the reading.
See the [live chat replay](benchmarking.md#dragging-while-a-worker-delivers-chat-messages).

Call `.with_frame_times()` to include `previous_end_ns` and `view_ns`.
The former is the end of the previous observer callback, including a
tick or worker completion, translated onto the driver's clock. It is
zero when unavailable. The latter is time spent in the app's view.
Subtract it from `finished_ns - ready_ns` to get the rest of the
draw, including the backend and terminal size query. These fields
use the existing runtime measurements and one additional timestamp
per batch. The default CSV retains its eight columns.

Frame timing also adds `prior_cause`, `prior_start_ns`, `prior_ready_ns`,
`prior_view_start_ns`, `prior_view_end_ns` and `prior_finished_ns`.
They describe the last completed batch, including batches that had
no input. In memory, inspect `InputBatch::previous`. An empty value
appears as `none` and zeroes in CSV. When a repaint was skipped, both
view boundaries coincide with the end of logic. Forward
`FrameObserver::on_frame_times` to keep this context if you wrap an
observer. The hook runs just before the batch callback, using timestamps
that the observed runtime already takes.

The active FPS value includes skipped paints and excludes idle waits, so it describes loop
throughput. Count `totals().produced` over wall time to measure paints.
The Inspect tab also distinguishes input events, worker replies, queued messages and
periodic ticks from the [batch observer](runtime.md#observe-input-worker-results-and-ticks).
Read `totals().messages` to count live inbox deliveries over the retained window. Only batch counts are stored.

* At most 256 retained samples use a fixed scratch array. Larger windows
  reserve a rank index for each phase with the ring. Adding an observation takes
  logarithmic time. Reading a built-in percentile takes logarithmic time
  and reading counters takes constant time. The sparklines show the
  newest samples that fit, up to 512 per card.
* `aggregate` supports an arbitrary selection at the cost of sorting.
  On larger windows it reuses reserved scratch. Concurrent or reentrant
  queries can need a separate buffer. Use `aggregate_into` with a reserved
  vector per reader when that matters.
* `meter.set_paused(true)` freezes history. Resume with
  `meter.set_paused(false)` to start a fresh allocation interval.
  `meter.clear()` keeps the reserved storage and frame ID sequence.
  Use `s.position(frame_id)` to detect evicted selections, `s.get(i)` for
  a sample by chronological index and `s.cause(i)` for the event source.

The regression test checks all four tabs with up to 100,000 retained
samples. Each iteration records another observation and draws a full
400 × 120 frame to the test backend. Set the environment variable on a
quiet machine to enforce the mean and p99 timing limits as well.

```sh
RSTUI_CHECK_FRAMES=1 cargo test -p rstui-devtools --release --test history -- --nocapture
```

### 3. `DevTools` — the overlay

A pure projection of a borrowed `PerfMeter`, built only from existing
`rstui-widgets` primitives. The selected tab and whether it shows at all
are ordinary caller-owned state your `update` toggles from a hotkey —
never widget-driven (ADR 0012 §P1):

```rust,ignore
// in `view`, gated behind your own `show_devtools` bool:
if self.show_devtools {
    DevTools::new(&self.perf)
        .tab(self.devtools_tab)            // caller-owned 0..4
        .block(Block::bordered().title(" DevTools "))
        .render(area, frame.buffer_mut()); // drawn over your UI
}
```

## Reading the tabs

Four panes, mirroring a browser's (`rstui_devtools::overlay::TABS`):

| Tab | What it answers | Chrome analogy |
|---|---|---|
| **Performance** | Where does the frame go? Per-phase p50/p99 (`logic`≈Scripting, `view`≈Rendering, `flush`≈Painting), FPS, a frame-time history strip. | Performance |
| **Memory** | Is the app leaking per frame? Live/peak heap, window alloc bytes, allocs-vs-frees, and a **LEAK SUSPECT** verdict when net-live keeps growing with allocs > frees. | Memory |
| **Events** | Compare p50 and p99 through handlers, paint readiness and flush. See the slowest response, input and frame counts, largest batch and skipped repaints. | Input latency |
| **Inspect** | A one-glance session summary: frames recorded vs all-time, repainted/skipped, fps, every phase's p50/p99. | (summary) |

## Relationship to `cargo xtask perf`

They are complementary, not redundant:

- `cargo xtask perf` (offline) — deterministic, repeatable, diffs a
  checked-in baseline, regression-flags in CI-adjacent runs. Use it to
  *prove a change did/didn't regress a hot path* and to do a periodic
  review ([`docs/perf-review-2.md`](perf-review-2.md) is the worked
  example).
- `rstui-devtools` (live) — your *actual* app, *real* workload, *real*
  input, real allocations. Use it to *find* where a janky interaction or
  a per-frame leak is, in situ, before you can even write a bench for it.

Find it live with DevTools, lock it down with a bench + baseline.

## Why no VHS / snapshot gate

The bench harness is deliberately non-gating because timing is
environment-sensitive ([ADR 0005](adr/0005-benchmarking-and-profiling-strategy.md));
the same is true *squared* for a live overlay whose Memory/Events numbers
depend on the host allocator and scheduler. So DevTools is **not** in the
VHS pipeline: snapshotting wall-clock/allocation numbers would be
anti-deterministic. The `devtools_demo` example is the determinism story
instead — it feeds the meter *fixed* `FrameMetrics` over a `TestBackend`,
so its rendered tabs are reproducible and it doubles as a smoke test,
exactly the rstui example convention (cf. `fps_counter_demo`). The live
overlay is for a human watching a real session.

---

See [ADR 0018](adr/0018-devtools-and-perf-tooling.md) for the
architecture (why a separate crate, the scoped-`unsafe` allocator, the
additive `FrameObserver` runtime seam, the pure-projection overlay).
