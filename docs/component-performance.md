# Widget allocation audit

**All 166 widgets used zero Rust allocations and zero growth bytes after
warmup, at both the demo sizes and 400×120.** This includes 8,200 complete
terminal draws across the two warmed profiles. The previous
pass at `522a628` reached 118 of 132 widgets. The current pass covers those
132 and 34 additions. These are fixed-fixture results on an Apple M1 Pro.
See [full-screen measurements](benchmarking.md#full-screen-on-macos) for
throughput, output volume and instructions per frame.

| Profile | Widgets at zero | Render samples | Draw samples | Mean calls per draw | Mean bytes per draw |
|---|---:|---:|---:|---:|---:|
| Previous profile at `522a628` | 118 / 132 | 18,140 | 3,260 | 37.12 | 11,750 |
| Current without a shared render cache | 157 / 166 | 26,320 | 4,100 | 15.90 | 7,699 |
| Warmed render cache, demo sizes | 166 / 166 | 26,280 | 4,100 | 0 | 0 |
| Warmed render cache, 400×120 | 166 / 166 | 64,380 | 4,100 | 0 | 0 |

Different cache paths call different numbers of child widgets. Each of
the current profiles runs 146 fixtures, including 145 that call
`Terminal::draw`. The original pass used 103 fixtures. Earlier still,
the original 103-fixture baseline averaged 426.52 calls and 43,837 bytes
per draw.

## Reproduce

```sh
cargo fetch --locked
cargo xtask bench --check-allocations
```

This runs the [data app checks](../crates/rstui/benches/apps.rs), the
[Git review benchmark](../crates/rstui-git-review/benches/review.rs),
the [gallery](#composed-screens) and `python3 scripts/components/run.py --check`. The data app checks
include 1,000 grouped frames at 400×120 and repeated changes to pins,
order, widths and expanded groups. Sorting and regrouping 10,000 rows
also run under the counter after warming all three sort states. The
[stream benchmark](building-apps.md#keep-a-sorted-view-current) checks
both full and incremental sorts with changing membership, [keyed lookups](building-apps.md#join-records-by-key)
over 200,000 messages, then one
million updates with 1,954 refreshes of the recent-activity index.

The [changing feed check](../scripts/components/timeline.rs) also measures
insertion and eviction at both ends of a 10,000-entry history, width
changes, scrolling, labels for 10,000 rooms and the complete 400×120
draw. The borrowed posts use storage reserved before the counter starts.

The [editable grid](../scripts/components/data_table_states.rs) includes
checkboxes, switches and an open selection list with four options.
Two rows mix styled spans and borrowed values. On this fixture the
closed dropdown previously cost 8 allocations and 103 bytes per draw.
The open dropdown cost 13 allocations and 423 bytes. Both now use zero
allocations and zero growth bytes after the projection is ready.

The [model update check](../scripts/components/state_paths.rs) appends and
removes a scalar from a 10,000-item array, updates an escaped property, reads
it in a scope and feeds a duplicate patch in five-byte fragments. On an M1
Pro, 1,000 iterations at `482e9da` allocated 61,000 times for a cumulative
961,875,000 bytes. The same release driver using the current implementation
measured zero calls and bytes after one warmup. Median time over five runs
fell from 53.6 µs to 0.55 µs per iteration. New keys, array growth, new
patch history and escaped keys longer than the 128-byte inline buffer can
still require storage.

The [declarative surface](../scripts/components/surface.rs) measures and
draws 512 rows inside two scroll windows. It varies width, offset and
interactive ID lengths over 100 frames with the same prepared hit map.

The [Canvas check](../scripts/components/canvas_labels.rs) changes 3,600
borrowed labels in each of 100 frames. It measures drawing and reusing
the text storage after two warmup frames. Larger sets use the same
bounded scratch pool as other charts.

The [agent workload](../scripts/components/agent_controls.rs) jumps between
100,000 agents and 10,000 interrupt requests on a 400×120 buffer. Each
of 1,000 iterations starts and completes a page request, updates a
status, tests input and draws both views. Preparing the index, review
models and queue takes place before measurement.

The [sync example benchmark](../crates/rstui/benches/apps.rs) exercises
1,000 conflicts, confirmations, retries and status draws on a 400×120
terminal. The initial checkpoint happens before measurement.

The [sliding drawer check](../scripts/components/steady.rs) opens a panel
from one to 400 columns, drawing and formatting the full Unicode snapshot
into a reused string at each width. See [instructions per frame](benchmarking.md#opaque-panels-and-screen-snapshots).

The [run control check](../scripts/components/run_actions.rs) performs 1,001 disconnect, reconnect and stop cycles and repaints a changing upload above a transcript scrolled to line 99,880. Each worker receives its own ID.

The [AI card cases](../scripts/components/ai_cards_states.rs) include
attachments, actions, Unicode filters, long names and descriptions, titled
blocks and file paths. The [table case](../scripts/components/data_table_states.rs)
opens the group and sort panel. At `d3e065c` the 400×120 cases peaked at
10 allocations per render for that panel, 6 for `PromptInput`, 4 each for
`Artifact` and `ModelSelector` and 2 for `StackTrace`. The current budget for
each is zero. The [click check](../scripts/components/ai_actions.rs) also
resolves 60,000 actions without building hit lists.

A 500-repeat M1 Pro run including these cases measured 577 full-screen
fixture/component pairs. The slowest mean was 150.5 µs and the worst p99
was 244.0 µs. In a concurrent workspace build, eight complete draws missed
the 1 ms p99 target. Another run saw the misses shift to different fixtures.
Run timing checks on an otherwise idle machine. The allocation limits apply
regardless of concurrent work.

The [editor cases](../scripts/components/editor_states.rs) include scrolling
past 10,000 lines and drawing a screen with syntax colors. On the M1 Pro,
the A2UI editor and preview averaged 79.7 µs per complete 400×120 draw,
with p99 at 152.3 µs. The run used 1,000 repetitions in 16 interleaved
rounds and 3,366,000 samples. All 597 measured pairs cleared the mean
and p99 limits. Across those samples, 229 individual timings exceeded
1 ms. See [CPU counters](benchmarking.md#long-rows-editing-and-syntax-highlighting)
for a comparison with the earlier renderer.

The [network check](../scripts/components/force.rs) holds 2,048 nodes, moves an anchor, steps the simulation and paints the nodes and links. The [app benchmark](../crates/rstui/benches/apps.rs) also toggles nearest-region drawing for the interactive network.

The [mesh check](../scripts/components/mesh.rs) projects 8,192 observations, then checks repeated Voronoi and Delaunay draws and 48,000 pointer lookups.

The [spatial check](../scripts/components/field.rs) bins and smooths 16,384 observations, splits a moving path, changes the palette and redraws both layers using the same buffers after warmup.

The [calendar check](../scripts/components/calendar.rs) scrolls through
100,000 events and exercises 1,024 overlapping bookings in both day and
week panels with the render cache warmed. Labels exceed the viewport width.

The [sheet check](../scripts/components/sheet.rs) includes draft edits, TSV decoding, copy, merged cells and painting.
The [grouped examples check](../scripts/components/examples.rs) selects panels and resolves tab, task and link hits in 1,024 sections.

The [document check](../scripts/components/outline.rs) jumps across 10,000 headings, paints annotations and exercises pointer lookup and history.

The [schema check](../scripts/components/schema.rs) exercises invalid inputs, full validation, save snapshots and distant focus changes in a 10,000-field model.
The [forms check](../scripts/components/form_inputs.rs) repeats delayed validation and submission, page replacement, tag painting and handle crossing after warmup.
The [tree check](../scripts/components/tree_rows.rs) rebuilds a hierarchy and changes branch and detail visibility.
The [filter check](../scripts/components/filters.rs) repeats a ranked query, changes group order, recomputes existing facet counts and searches the menu. New distinct labels may allocate during indexing.

The Python driver copies
the sources under `target/components`, instruments each `Widget::render`
and `Terminal::draw`, and builds a release probe offline. The probe
warms each fixture once, resets counters, then measures 20 repetitions.
It includes the examples, [direct renders](../scripts/components/fixtures.rs)
and [additional states](../scripts/components/extra.rs). A missing
implementation, missing budget or regression fails the command.

Use `python3 scripts/components/run.py --full-screen --check` for just
the large profile. It gives every test terminal a 400×120 surface and
checks the actual buffer seen by every component. Widgets keep their
own layout within the terminal. Of 64,380 measured renders, 63,220 ran
on the large surface. The other 1,160 used separate, smaller buffers.
All 4,100 draws used the large terminal.

The driver writes `components.csv`, `components-cold.csv` and
`components-400x120.csv` under `target` or `CARGO_TARGET_DIR`. These
include timings, calls and bytes by fixture, counts with child widget
work subtracted and the observed `samples_400x120` count.
A parent includes child calls, so adding widget totals double counts work.
The complete draw includes constructors inside the view. Any allocation
before either scope is outside these counters. The Apple Silicon timings
include probe overhead. Allocation checks are independent of the clock.

### Frame limits for each widget

Run `python3 scripts/components/run.py --check-frames` on an idle host.
This warms the cache, checks allocation budgets and measures 100 repetitions
of every fixture on 400×120 terminals. Each fixture and widget pair, plus
each complete draw, must have a mean **below** 1 ms and a nearest-rank p99
**at most** 1 ms. A pair with fewer than 100 large-surface samples fails.
The command still requires coverage for every implementation. It excludes
samples on smaller intermediate buffers from the timing calculation.

For longer runs, add `--repeats 1000 --rounds 10`. This runs every
fixture in ten batches of 100 measured repetitions each, reversing
the order between passes. Each batch has one warmup. The probe pools
every raw sample for the same fixture and component before selecting
the percentile. Short system load spikes still count. The three
allocation profiles in a combined run remain separate. The default
is a single batch.

The separate `total_ns_400x120` and `p99_ns_400x120` columns record inclusive
time. Timing storage is reserved after warmup and cannot grow under the
allocator probe. Input parsing, initial allocation and an emulator presenting
frames are outside these timings. See the [PTY checks](benchmarking.md#full-screen-on-macos)
for output and pacing.

## Composed screens

`cargo bench -p rstui-kitchen-sink --bench gallery` runs the
[complete gallery](../crates/rstui-kitchen-sink/benches/gallery.rs) inside
`RenderCache` on a 400×120 `TestBackend`. Each scenario warms four frames
and measures another 32. All 1,184 measured frames across 37 scenarios
used zero Rust allocations and zero growth bytes.

* All 27 screens advance the timer. Big Grid also pages through a million
  rows and moves between columns. Live Logs rolls its filtered window.
* Nine overlays include a palette search that types, navigates and erases
  a query. Other overlays redraw in place with their opening state held.
* The text selection scenario drags across more than 80 rows, updating
  both the highlight and the clipped text a copy would return.

The benchmark verifies each screen and checks overlay markers outside the
measured region. Setup, opening overlays, changing themes, growing an
input buffer beyond its capacity and transferring clipboard data can
allocate. For the cost of emitting ANSI, see [the terminal tests](benchmarking.md#full-screen-on-macos).

## The remaining 14 from the previous pass

| Widgets | How to keep the warmed render allocation-free |
|---|---|
| `Canvas`, `ScatterPlot`, `RadarChart`, `Sankey` | Short plots use inline storage. Reuse scratch capacity for larger rasters and layers. |
| `NodeView` | Render borrowed declarative nodes and reuse layout and interaction buffers. |
| `Markdown`, `Diff` | Reuse parsed and styled rows. Scroll by offset. For long documents prepare a width-specific `MarkdownDocument` once. |
| `Mermaid`, `Structurizr`, `JsonCanvas`, `Diagram` | Reuse layout and raster work with matching source, style and geometry. |
| `Conversation`, `Message`, `Tool` | Borrow message content and reuse prepared Markdown and structured text. Keep completed messages stable. |

The first five also reached zero in the fixtures without the shared cache.
The other nine still allocate on the direct path. The `--cold` label means
the driver disables that shared cache. An individual fixture can still
supply prepared state, so this profile does not measure application startup.

## Use the fast paths

[`rstui::run`](../crates/rstui/src/lib.rs) installs one
[`RenderCache`](../crates/rstui-widgets/src/render_cache.rs) per application.
For a custom synchronous loop, keep the cache outside the loop and call
`cache.scope(|| draw())`. In an async application scope just the synchronous
draw. Clear or drop the cache to release retained sources and buffers.
Use `Markdown::opaque(true)` only on a surface the document owns completely.
See [ADR 0028](adr/0028-reusable-render-storage.md) for the storage limits
and scroll correctness rules.

[Prepared tests](../scripts/components/prepared.rs) compare replayed cells
and styles with direct renders. They include row counts and scrolling
over a 14,006-row patch in unified and split layouts. [Changing-input checks](../scripts/components/steady.rs)
cover different content, positions, widths and backgrounds. [Large-input
checks](../scripts/components/indexed.rs) jump across 12,000 messages and
17,000 Markdown sections at 400×120, including row offsets above 65,535.
These checks run separately from the per-widget samples.

Parsing new input, growing scratch space, oversize labels, resizes and
evictions can allocate. The allocator counts Rust heap operations. Native
SQLite memory, other processes, disk writes and display work are separate.
See [building apps](building-apps.md#verify-the-app) for data benchmarks.

## Per-widget measurements

The two sample columns show counts at demo dimensions and on actual
400×120 buffers. Both warm profiles have a peak of zero and zero bytes
for every row. The previous and no-cache peaks and the inclusive mean
time per warm call refer to the demo dimensions. A dash marks a new widget.

### rstui-ai

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `AgentCard` | 40 | 40 | 0 | 0 | 0 | 0 | 1.35 |
| `AgentTree` | 40 | 40 | — | 0 | 0 | 0 | 4.27 |
| `Artifact` | 120 | 120 | 0 | 0 | 0 | 0 | 0.63 |
| `ChainOfThought` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |
| `Checkpoint` | 20 | 20 | 0 | 0 | 0 | 0 | 0.38 |
| `Commit` | 40 | 40 | 0 | 0 | 0 | 0 | 1.12 |
| `Confirmation` | 180 | 180 | 0 | 0 | 0 | 0 | 0.18 |
| `ContextMeter` | 140 | 140 | 0 | 0 | 0 | 0 | 0.27 |
| `Conversation` | 340 | 340 | 90 | 78 | 0 | 0 | 0.60 |
| `Diagram` | 80 | 80 | 90 | 90 | 0 | 0 | 0.69 |
| `EnvVars` | 20 | 20 | 0 | 0 | 0 | 0 | 0.27 |
| `FileTree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.28 |
| `InlineCitation` | 20 | 20 | 0 | 0 | 0 | 0 | 0.16 |
| `InlineCitationCard` | 20 | 20 | 0 | 0 | 0 | 0 | 0.41 |
| `MediaCard` | 100 | 100 | — | 0 | 0 | 0 | 0.85 |
| `Message` | 480 | 480 | 33 | 28 | 0 | 0 | 0.24 |
| `MessageBranch` | 20 | 20 | 0 | 0 | 0 | 0 | 0.15 |
| `ModelSelector` | 40 | 40 | 0 | 0 | 0 | 0 | 2.11 |
| `PackageInfo` | 40 | 40 | 0 | 0 | 0 | 0 | 1.70 |
| `PendingActions` | 60 | 60 | — | 0 | 0 | 0 | 1.75 |
| `Plan` | 20 | 20 | 0 | 0 | 0 | 0 | 0.51 |
| `PromptInput` | 360 | 360 | 0 | 0 | 0 | 0 | 0.40 |
| `Reasoning` | 20 | 20 | 0 | 0 | 0 | 0 | 0.42 |
| `RunStatus` | 140 | 140 | — | 0 | 0 | 0 | 0.47 |
| `SchemaView` | 40 | 40 | 0 | 0 | 0 | 0 | 0.57 |
| `Shimmer` | 140 | 140 | 0 | 0 | 0 | 0 | 0.11 |
| `Snippet` | 160 | 160 | 0 | 0 | 0 | 0 | 0.18 |
| `Sources` | 140 | 140 | 0 | 0 | 0 | 0 | 0.16 |
| `StackTrace` | 40 | 40 | 0 | 0 | 0 | 0 | 0.78 |
| `StreamMarkdown` | 20 | 20 | 0 | 0 | 0 | 0 | 1.35 |
| `Suggestions` | 20 | 20 | 0 | 0 | 0 | 0 | 0.14 |
| `Task` | 20 | 20 | 0 | 0 | 0 | 0 | 0.32 |
| `TerminalView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.23 |
| `TestResults` | 40 | 40 | 0 | 0 | 0 | 0 | 2.11 |
| `Tool` | 60 | 60 | 78 | 72 | 0 | 0 | 0.51 |
| `WebConsole` | 40 | 40 | 0 | 0 | 0 | 0 | 0.28 |

### rstui-code

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `CodeBlock` | 40 | 40 | — | 0 | 0 | 0 | 2.52 |
| `Diff` | 120 | 120 | 250 | 168 | 0 | 0 | 1.68 |
| `Editor` | 480 | 480 | 0 | 0 | 0 | 0 | 0.61 |
| `LineNumberGutter` | 100 | 100 | 0 | 0 | 0 | 0 | 0.36 |

### rstui-core

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&str` | 3,920 | 37,040 | 0 | 0 | 0 | 0 | 0.03 |
| `Line` | 20 | 20 | 0 | 0 | 0 | 0 | 0.04 |
| `Option` | 20 | 20 | 0 | 0 | 0 | 0 | 0.11 |
| `Span` | 340 | 3,640 | 0 | 0 | 0 | 0 | 0.04 |
| `String` | 20 | 20 | 0 | 0 | 0 | 0 | 0.10 |
| `Terminal::draw` | 4,100 | 4,100 | 987 | 950 | 0 | 0 | 2.09 |
| `Text` | 20 | 20 | 0 | 0 | 0 | 0 | 0.07 |

### rstui-devtools

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `DevTools` | 180 | 180 | 0 | 0 | 0 | 0 | 9.03 |

### rstui-keymap

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&ShortcutPreferences` | 20 | 20 | — | 0 | 0 | 0 | 1.10 |
| `&ShortcutRecorder` | 80 | 80 | — | 0 | 0 | 0 | 0.24 |

### rstui-kitchen-sink

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `NodeView` | 40 | 40 | 17 | 0 | 0 | 0 | 0.81 |

### rstui-theme

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ThemePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 1.96 |

### rstui-widgets

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `Accordion` | 20 | 20 | 0 | 0 | 0 | 0 | 0.49 |
| `AgendaView` | 60 | 60 | 0 | 0 | 0 | 0 | 2.68 |
| `Alert` | 40 | 40 | 0 | 0 | 0 | 0 | 0.50 |
| `Align` | 20 | 20 | 0 | 0 | 0 | 0 | 0.14 |
| `Avatar` | 60 | 60 | 0 | 0 | 0 | 0 | 0.04 |
| `Badge` | 160 | 160 | 0 | 0 | 0 | 0 | 0.25 |
| `BarChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.48 |
| `Block` | 5,500 | 5,480 | 0 | 0 | 0 | 0 | 0.16 |
| `BoxPlot` | 40 | 40 | 0 | 0 | 0 | 0 | 0.60 |
| `Breadcrumb` | 80 | 80 | 0 | 0 | 0 | 0 | 0.46 |
| `BulletChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.59 |
| `Button` | 500 | 460 | 0 | 0 | 0 | 0 | 0.08 |
| `Calendar` | 280 | 280 | 0 | 0 | 0 | 0 | 0.84 |
| `CalendarHeatmap` | 40 | 40 | 0 | 0 | 0 | 0 | 2.09 |
| `Candlestick` | 40 | 40 | 0 | 0 | 0 | 0 | 0.93 |
| `Canvas` | 160 | 160 | 4 | 0 | 0 | 0 | 1.80 |
| `Card` | 160 | 160 | 0 | 0 | 0 | 0 | 0.40 |
| `ChannelList` | 20 | 20 | — | 0 | 0 | 0 | 1.14 |
| `Checkbox` | 320 | 320 | 0 | 0 | 0 | 0 | 0.12 |
| `ColumnMenu` | 40 | 40 | — | 0 | 0 | 0 | 0.60 |
| `Combobox` | 40 | 40 | — | 0 | 0 | 0 | 1.47 |
| `CommandPalette` | 20 | 20 | 0 | 0 | 0 | 0 | 0.86 |
| `DataTable` | 100 | 100 | 0 | 0 | 0 | 0 | 2.35 |
| `DateNavigator` | 20 | 20 | 0 | 0 | 0 | 0 | 0.48 |
| `DatePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 1.12 |
| `DayView` | 60 | 60 | 0 | 0 | 0 | 0 | 3.79 |
| `DescriptionList` | 20 | 20 | 0 | 0 | 0 | 0 | 2.08 |
| `Divider` | 40 | 40 | 0 | 0 | 0 | 0 | 0.11 |
| `DocumentOutline` | 20 | 20 | — | 0 | 0 | 0 | 0.68 |
| `DocumentView` | 60 | 60 | — | 0 | 0 | 0 | 0.37 |
| `Drawer` | 20 | 20 | 0 | 0 | 0 | 0 | 0.38 |
| `ErrorSummary` | 40 | 40 | — | 0 | 0 | 0 | 0.23 |
| `EventCard` | 80 | 60 | 0 | 0 | 0 | 0 | 1.03 |
| `EventEditor` | 40 | 20 | 0 | 0 | 0 | 0 | 0.34 |
| `ExampleTabs` | 20 | 20 | — | 0 | 0 | 0 | 0.76 |
| `FacetMenu` | 20 | 20 | — | 0 | 0 | 0 | 0.79 |
| `FieldFeedback` | 380 | 1,220 | — | 0 | 0 | 0 | 0.05 |
| `FilterBar` | 80 | 80 | — | 0 | 0 | 0 | 0.34 |
| `FlameGraph` | 20 | 20 | 0 | 0 | 0 | 0 | 0.92 |
| `Flow` | 20 | 20 | 0 | 0 | 0 | 0 | 0.31 |
| `Form` | 20 | 20 | 0 | 0 | 0 | 0 | 0.41 |
| `FpsCounter` | 20 | 20 | 0 | 0 | 0 | 0 | 0.08 |
| `Funnel` | 40 | 40 | 0 | 0 | 0 | 0 | 1.41 |
| `Gantt` | 40 | 40 | 0 | 0 | 0 | 0 | 0.67 |
| `Gauge` | 300 | 300 | 0 | 0 | 0 | 0 | 0.24 |
| `GeneratedForm` | 80 | 80 | — | 0 | 0 | 0 | 2.05 |
| `Grid` | 20 | 20 | 0 | 0 | 0 | 0 | 0.30 |
| `Heatmap` | 40 | 40 | 0 | 0 | 0 | 0 | 1.55 |
| `HelpOverlay` | 20 | 20 | 0 | 0 | 0 | 0 | 1.06 |
| `Histogram` | 40 | 40 | 0 | 0 | 0 | 0 | 0.63 |
| `Input` | 920 | 1,780 | 0 | 0 | 0 | 0 | 0.08 |
| `JsonCanvas` | 100 | 60 | 117 | 117 | 0 | 0 | 1.25 |
| `Kbd` | 340 | 340 | 0 | 0 | 0 | 0 | 0.04 |
| `KeymapView` | 20 | 20 | 0 | 0 | 0 | 0 | 1.74 |
| `LineChart` | 20 | 20 | 0 | 0 | 0 | 0 | 3.37 |
| `List` | 140 | 140 | 0 | 0 | 0 | 0 | 0.34 |
| `LogStream` | 20 | 20 | 0 | 0 | 0 | 0 | 1.61 |
| `Markdown` | 500 | 500 | 986 | 950 | 0 | 0 | 0.56 |
| `MaskedInput` | 20 | 20 | 0 | 0 | 0 | 0 | 0.14 |
| `Menu` | 20 | 20 | 0 | 0 | 0 | 0 | 0.67 |
| `Mermaid` | 1,040 | 140 | 99 | 99 | 0 | 0 | 0.84 |
| `MessageFeed` | 20 | 20 | — | 0 | 0 | 0 | 2.49 |
| `Modal` | 140 | 140 | 0 | 0 | 0 | 0 | 0.34 |
| `MonthView` | 60 | 60 | 0 | 0 | 0 | 0 | 3.45 |
| `NumberInput` | 40 | 40 | — | 0 | 0 | 0 | 0.20 |
| `PageControls` | 40 | 40 | — | 0 | 0 | 0 | 0.44 |
| `Pagination` | 20 | 20 | 0 | 0 | 0 | 0 | 0.07 |
| `Paragraph` | 1,440 | 1,420 | 0 | 0 | 0 | 0 | 0.39 |
| `PieChart` | 40 | 40 | 0 | 0 | 0 | 0 | 2.44 |
| `Plot` | 220 | 220 | — | 0 | 0 | 0 | 13.16 |
| `PlotLegend` | 40 | 40 | — | 0 | 0 | 0 | 1.77 |
| `PolarPlot` | 60 | 60 | — | 0 | 0 | 0 | 2.96 |
| `Popover` | 40 | 40 | 0 | 0 | 0 | 0 | 0.11 |
| `RadarChart` | 20 | 20 | 4 | 0 | 0 | 0 | 6.30 |
| `Radio` | 80 | 80 | 0 | 0 | 0 | 0 | 0.06 |
| `RangeSlider` | 40 | 40 | — | 0 | 0 | 0 | 0.62 |
| `ResourceStatus` | 160 | 160 | — | 0 | 0 | 0 | 0.15 |
| `ResourceView` | 40 | 40 | — | 0 | 0 | 0 | 0.68 |
| `RouteOutlet` | 40 | 40 | — | 0 | 0 | 0 | 3.51 |
| `Sankey` | 20 | 20 | 1 | 0 | 0 | 0 | 2.33 |
| `ScatterPlot` | 40 | 40 | 5 | 0 | 0 | 0 | 3.11 |
| `ScrollView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.68 |
| `Scrollbar` | 60 | 20 | 0 | 0 | 0 | 0 | 0.09 |
| `Select` | 20 | 20 | 0 | 0 | 0 | 0 | 0.42 |
| `Sidebar` | 80 | 80 | 0 | 0 | 0 | 0 | 2.59 |
| `Skeleton` | 60 | 60 | 0 | 0 | 0 | 0 | 0.37 |
| `Slider` | 100 | 100 | 0 | 0 | 0 | 0 | 0.18 |
| `Sparkline` | 40 | 40 | 0 | 0 | 0 | 0 | 0.09 |
| `Spinner` | 180 | 180 | 0 | 0 | 0 | 0 | 0.02 |
| `SplitPane` | 20 | 20 | 0 | 0 | 0 | 0 | 0.35 |
| `StackedBarChart` | 60 | 60 | 0 | 0 | 0 | 0 | 0.69 |
| `StatPanel` | 640 | 640 | 0 | 0 | 0 | 0 | 0.32 |
| `StatusBar` | 20 | 20 | 0 | 0 | 0 | 0 | 0.20 |
| `Stepper` | 20 | 20 | 0 | 0 | 0 | 0 | 0.56 |
| `Structurizr` | 120 | 40 | 345 | 345 | 0 | 0 | 2.11 |
| `Switch` | 180 | 180 | 0 | 0 | 0 | 0 | 0.09 |
| `SyncStatus` | 120 | 120 | — | 0 | 0 | 0 | 0.93 |
| `Table` | 40 | 40 | 0 | 0 | 0 | 0 | 0.44 |
| `Tabs` | 300 | 300 | 0 | 0 | 0 | 0 | 0.37 |
| `TimePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 0.41 |
| `Toast` | 20 | 20 | 0 | 0 | 0 | 0 | 1.50 |
| `Tooltip` | 40 | 40 | 0 | 0 | 0 | 0 | 0.28 |
| `TraceWaterfall` | 20 | 20 | 0 | 0 | 0 | 0 | 1.34 |
| `Tree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.60 |
| `Treemap` | 20 | 20 | 0 | 0 | 0 | 0 | 0.73 |
| `ViolinChart` | 40 | 40 | 0 | 0 | 0 | 0 | 1.16 |
| `VirtualGrid` | 40 | 40 | — | 0 | 0 | 0 | 3.50 |
| `VirtualList` | 40 | 40 | — | 0 | 0 | 0 | 1.56 |
| `VirtualMasonry` | 20 | 20 | — | 0 | 0 | 0 | 2.25 |
| `VirtualTable` | 120 | 120 | — | 0 | 0 | 0 | 4.72 |
| `WaffleChart` | 20 | 20 | — | 0 | 0 | 0 | 1.53 |
| `Waterfall` | 40 | 40 | 0 | 0 | 0 | 0 | 0.85 |
| `WeekView` | 60 | 60 | 0 | 0 | 0 | 0 | 7.61 |
| `WhichKey` | 20 | 20 | 0 | 0 | 0 | 0 | 1.07 |
| `YearView` | 20 | 20 | 0 | 0 | 0 | 0 | 11.37 |
