# Widget allocation audit

**All 171 widgets recorded zero allocations, reallocations and frees
during rendering.** This includes 17,040 complete terminal draws at
demo sizes and at 400×120, with and without the shared render cache. The previous
pass at `522a628` reached 118 of 132 widgets. The current pass covers those
132 and 39 additions. These are fixed-fixture results on an Apple M1 Pro.
See [full-screen measurements](benchmarking.md#full-screen-on-macos) for
throughput, output volume and instructions per frame.

| Profile | Widgets at zero | Render samples | Draw samples | Mean calls per draw | Mean bytes per draw |
|---|---:|---:|---:|---:|---:|
| Previous profile at `522a628` | 118 / 132 | 18,140 | 3,260 | 37.12 | 11,750 |
| Current without a shared render cache | 171 / 171 | 27,520 | 4,260 | 0.00 | 0 |
| Without a shared render cache, 400×120 | 171 / 171 | 65,620 | 4,260 | 0 | 0 |
| Warmed render cache, demo sizes | 171 / 171 | 27,520 | 4,260 | 0 | 0 |
| Warmed render cache, 400×120 | 171 / 171 | 65,620 | 4,260 | 0 | 0 |

Different cache paths call different numbers of child widgets. Each of
the current profiles runs 154 fixtures, including 153 that call
`Terminal::draw`. The original pass used 103 fixtures. Earlier still,
the original 103-fixture baseline averaged 426.52 calls and 43,837 bytes
per draw.

## Pointer queries

```sh
python3 -B scripts/components/run.py --pointers --check --full-screen
python3 -B scripts/components/run.py --pointers --check --check-frames \
  --repeats 1000 --rounds 10 --out target/targets-frames.csv \
  --summary target/targets-summary.csv
```

The [query list](../scripts/components/targets.py) names each method.
A separate release build borrows the same widget and layout just before
the fixture renders it. Ten rotating positions include the edges, first
few rows, center and points farther inside the viewport. The query
timer excludes generating the point, constructing the fixture and
rendering the widget. Only the point and the result cross a compiler
optimization barrier. The [prepared index fixture](../scripts/components/pointer_models.rs)
also checks document links and tasks, plot geometry, JSON UI buttons,
shortcuts and rows in a billion-item list. Its indexes are built before
the query timers start.

The allocation budget is zero with and without the shared render
cache, including releases and reallocations. Returning an owned URL,
committing an edit, inserting data or preparing an index may allocate.
The Markdown scroll check separately verifies both the event target and
all rendered cells against an independent layout. An attached
`MarkdownCache` keeps link locations for the same source, width, focus,
diagram settings and theme. The retained document API also avoids
comparing the source on each pointer move.

On an M1 Pro at 400×120, all 101 queries across 198 combinations of
method and fixture recorded zero heap traffic. This run used ten
rounds of 100 repeats. A fixture can call a method several times.
The table shows the highest mean and p99 across cases. It counts
individual samples over 1 ms, including time spent descheduled.

| Shared cache | Samples | Highest mean | Highest p99 | Over 1 ms |
|---|---:|---:|---:|---:|
| [Warm](component-targets.csv) | 385,000 | 1.931 µs | 5.709 µs | 0 |
| [Disabled](component-targets-cold.csv) | 385,000 | 10.183 µs | 72.250 µs | 0 |

These numbers describe the lookup itself. Use
[`cargo xtask bench --check-input`](benchmarking.md#input-to-matching-screen-update)
for waiting, decoding, the handler, redraw and terminal output.

## Reproduce

```sh
cargo fetch --locked
cargo xtask bench --check-allocations
```

This runs the [data app checks](../crates/rstui/benches/apps.rs), the
[Git review benchmark](../crates/rstui-git-review/benches/review.rs),
the [gallery](#composed-screens), inspector panels, [prepared documents](#count-the-first-draw-after-preparing-data) and two component probes for rendering and [pointer queries](#pointer-queries). The data app checks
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

The [nested form check](../scripts/components/json_nested.rs) exercises
long escaped pointers, toggled sections, failed and successful selection
checks, submission, JSON encoding into a reused buffer and a 400×120
redraw. Schema compilation and storage I/O are separate.

The [conditional form check](../scripts/components/conditional.rs) changes
the visibility of 10,000 required controls, restores focus, validates,
submits and draws a 400×120 form. It also moves and deletes 5,000 fields
from a 10,000-field cycle of validation dependencies and verifies rejection
of a late result. Both paths check allocation calls and bytes from the
first edit, after building the form.

The [editable grid](../scripts/components/data_table_states.rs) includes
checkboxes, switches and an open selection list with four options.
Two rows mix styled spans and borrowed values. On this fixture the
closed dropdown previously cost 8 allocations and 103 bytes per draw.
The open dropdown cost 13 allocations and 423 bytes. Both now use zero
allocations and zero growth bytes after the projection is ready.

The [clipboard check](../scripts/components/clipboard.rs) selects a
20-column, 120-row table from bottom right to top left. It verifies
that a size error preserves the previous selection, formats 2,400 fields
as quoted TSV, sends the result to an in-memory writer and stages a paste
back at the top left. It checks every value and destination. Both direct
OSC 52 and tmux output use preallocated storage from the first copy.

For 35,999 bytes of those field values on an M1 Pro, the old encoder and
payload formatting at `688be62` used 864,371 instructions per copy. The
[stack-buffered writer](../crates/rstui-crossterm/src/clipboard.rs) used
286,180 instructions and produced the same 48,008 bytes. Cycles fell
from 115,648 to 43,462. Those medians cover seven alternating trials
of 1,000 in-memory copies after 100 warmups. Neither the clipboard owner
nor a terminal emulator ran inside the measurement.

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

The [split diff check](../scripts/components/diff_scrolling.rs) scrolls
a 10,000-row prepared patch, selects an absolute display row, hit tests
the right side and verifies the hunk. It counts from the first draw.

The [prepared card check](../scripts/components/prepared_cards.rs)
scrolls 2,000 turns and a long tool result, selects individual messages
and scrolls Markdown. It starts on the first draw without a shared cache.

The [prepared diagram check](../scripts/components/diagram_layers.rs)
renders Mermaid, JSON Canvas, Structurizr and AI diagram layers into moving
400×120 windows without a shared render cache. It measures from the first
draw after preparation, including panning, link reveal and pointer tests.

The [pixel test](../scripts/components/canvas_pixels.rs) checks a
preallocated `CanvasPixels` at 400×120 and 335×103, including the first
draw without a shared cache. The test also checks mixed colors on the
[inline path](widgets/charts.md#canvas). The [dense canvas](../scripts/components/canvas_states.rs)
uses two scalar pixel calls per cell in each of two modes. It draws
96,000 pixels per 400×120 sample with independent colors or a single
ink. See [layer and row measurements](benchmarking.md#canvas-layers-and-pixel-rows).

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

The [inspector check](../scripts/components/inspector_actions.rs) adds
100,000 events to a bounded history while filtering, navigating and drawing
1,000 frames. No heap allocations occurred during those updates. In a
separate 400×120 timing run, the two extra inspector states averaged 42.0 µs
with p99 at 70.5 µs. All 604 widget and complete draw cases passed. The
slowest mean was 140.5 µs and the highest p99 was 429.5 µs. Of the
3,377,000 measured samples, 114 took longer than 1 ms.

The [panel test](../crates/rstui-devtools/tests/panels.rs) switches
the selection while inspecting a million-row table with 10,000 columns,
sliding viewport ranges, a form with 10,000 fields and the live render
cache. On the M1 Pro the four panels averaged 21.6–40.8 µs per complete
draw, including inspector construction and an in-memory terminal flush.
The highest p99 was 125 µs. All four used zero allocations over 1,000
draws each. See [the test command](devtools.md#inspect-widgets).

The [all-features run](devtools.md#inspect-bindings-and-workers) exercises
15 panel workloads. The first binding inspector repeatedly iterated over earlier
shortcuts to find visible rows. In a 10,000-binding profile with a focus
change every draw, it averaged 8.38 ms. After switching to direct indexing
it averaged 63.4 µs, with p99 at 88.4 µs. The run also covered 100,000
agents, 10,000 pending requests and a 100,000-key query graph. Across
1,000 draws per panel in that 13-panel test, the highest p99 was 140.3 µs. All 13 panels
recorded zero allocations.

[StorePanel](devtools.md#inspect-data-services)
also refreshes a 5,000-element projection of 10,000 rows and checks
subscriber notifications. In a separate release comparison of the
projection alone, allocating the output on every edit cost 5,000
allocations and 200 MB per 5,000 edits. Reusing two buffers cost zero
allocations. The median edit took 9.54 µs with new vectors and 7.75 µs
with reuse (median of five runs). The combined refresh and panel draw
took 29.7 µs per frame in a 1,000-frame run. All 15 current workloads
used zero allocations. The slowest averaged 67.2 µs. The highest p99
was 403.5 µs.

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
The [field array check](../scripts/components/array_steady.rs) jumps through 10,000 records, reorders the current item and tests conditional edits, mouse targets and rendering. A separate 64-record loop validates and commits edits made during an earlier save. Reserving 32 bytes per text control at setup eliminated 640 bytes of growth on the first longer edits.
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
both full-screen profiles. It gives every test terminal a 400×120 surface and
checks the actual buffer seen by every component. Widgets keep their
own layout within the terminal. Of 65,620 warmed renders, 64,460 ran
on the large surface. The other 1,160 used separate, smaller buffers.
All 4,260 draws in each full-screen profile used the large terminal.

[CI](../.github/workflows/ci.yml) runs the full-screen allocation check
on pushes to main and pull requests. A widget must appear in the budget
file exactly once and have actual full-screen samples. The budget is zero
for every widget and for terminal draws in both cache modes. Any allocation,
reallocation, byte growth or free in an individual fixture fails the check. Run the strict timing checks on
a quiet machine to include the CPU cost without shared-runner noise.
The combined `--check --check-frames` command compares the number
of samples for each fixture and widget in the 400×120 allocation and
timing passes for each cache mode, scaled to the requested repetitions. It checks nested calls and full draws.
Losing or double counting samples across rounds fails the run.

The driver writes `components.csv`, `components-cold.csv`,
`components-400x120.csv` and `components-400x120-cold.csv` under `target` or `CARGO_TARGET_DIR`. These
include timings, allocations, bytes, reallocations and frees by fixture, counts with child widget
work subtracted and the observed `samples_400x120` count.
A parent includes child calls, so adding widget totals double counts work.
The complete draw includes constructors inside the view. Any allocation
before either scope is outside these counters. The Apple Silicon timings
include probe overhead. Allocation checks are independent of the clock.

The [large chart check](../scripts/components/bar_draws.rs) draws 65,536
source entries in each orientation of the bar, waterfall, funnel and
violin widgets. The first draws with prepared data made no heap calls.
The [chart tests](../crates/rstui-widgets/tests/chart_bands.rs) compare
cropped output with the complete chart at the edge of the coordinate range.
The [flow check](../scripts/components/flow_charts.rs) exercises
64 nodes across the full range of column IDs, a 40-tile treemap and a
waterfall that temporarily exceeds `i64`. It checks 128 frames including
link changes, hit testing and the complete 400×120 draw after warmup.

The [pointer check](../scripts/components/bar_hits.rs) builds three
charts from borrowed data, resolves labels, segments, bars, donut wedges,
percentiles and grid padding, then renders the terminal 100 times without
allocating. The [dense checks](../scripts/components/distributions.rs)
use every cell for a reading in each heatmap and 100 large buckets in
the histogram. They include the first draw into a fresh terminal.
See the [CPU comparison](benchmarking.md#histograms-and-heatmaps).

At `d8a329c`, the full `Terminal::draw` measurements covered 1,600 repetitions in
16 rounds at 400×120. Data construction and terminal setup are outside
the measurement.

| Chart | Mean µs | p99 µs | Draws/s | Allocation calls |
|---|---:|---:|---:|---:|
| 48,000 shades | 111.31 | 327.54 | 8,984 | 0 |
| 48,000 RGB values | 207.84 | 695.71 | 4,811 | 0 |
| 100 histogram buckets | 39.84 | 111.33 | 25,100 | 0 |

An earlier 20-round run during heavy paging on the same Mac measured
p99 of 1.57 ms for shades and 1.94 ms for RGB. The 16-round run above
used the same executable and retained every sample. Both runs recorded
zero allocations. Wall-clock latency includes scheduling and paging.

### Date and time filters

The [date range demo](widgets/forms-and-data.md#daterangepicker) and
[additional states](../scripts/components/date_range_picker_states.rs)
cover an open calendar, a time list and whole-day selection. In a
400×120 run with 1,600 repetitions over 20 rounds, the picker itself
used zero allocations across 6,400 renders. The two fixtures averaged
2.56 µs and 2.41 µs. Both p99 values were below 12 µs. The dates, field
selection and underlying data are prepared before measuring the draws.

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
the percentile. Short system load spikes still count. The four
allocation profiles in a combined run remain separate. The default
is a single batch.

To compare the slowest workloads for each implementation, save a summary
alongside the detailed times.

```sh
python3 scripts/components/run.py --check --check-frames --repeats 2000 --rounds 80 \
    --summary target/component-frames.csv
```

This produces `component-frames.csv` with the shared cache and
`component-frames-cold.csv` without it. Each summary has a row for
each widget and one for `Terminal::draw`. It
picks the slowest mean, highest p99 and longest single call independently,
naming the fixture for each. The rate is the reciprocal of the slowest
mean. The sample count and number over 1 ms include all 400×120 samples
for that component. A few slow calls can occur in a passing run. The
summary is written only after the frame and allocation checks pass.

The separate `total_ns_400x120` and `p99_ns_400x120` columns record inclusive
time. Timing storage is reserved after warmup and cannot grow under the
allocator probe. Input parsing, initial allocation and an emulator presenting
frames are outside these timings. See the [PTY checks](benchmarking.md#full-screen-on-macos)
for output and pacing.

#### 400×120 results on Apple M1 Pro

The [cached](component-frames.csv) and [uncached](component-frames-cold.csv)
reports cover all 171 widgets and complete terminal draws at `6e02773` (macOS 27 arm64, Rust 1.100.1,
release). Each fixture ran 2,000 repetitions in 80 interleaved rounds.
All 635 cases passed in both cache modes, with zero allocations,
reallocations and frees during measurement. The uncached test disables
the shared render cache. Widgets using a prepared document or a
caller-owned data index still have their input prepared before timing.

| Scope | Cases | Samples | Slowest mean (µs) | Minimum rate/s | Highest p99 (µs) | Over 1 ms | Max (ms) |
|---|---:|---:|---:|---:|---:|---:|---:|
| Widget calls, cached | 482 | 6,446,000 | 138.54 | 7,217 | 197.92 | 4 | 1.78 |
| Terminal draws, cached | 153 | 426,000 | 76.93 | 12,999 | 107.54 | 3 | 34.94 |
| Widget calls, uncached | 482 | 6,446,000 | 140.66 | 7,109 | 234.25 | 15 | 7.58 |
| Terminal draws, uncached | 153 | 426,000 | 105.02 | 9,522 | 268.12 | 14 | 7.61 |

In both modes, `Canvas` in `additional-states` had the highest
widget mean and p99. The slowest complete draw by mean was
`polar_plot_demo` with the cache and `markdown_demo` without it.
Counts include nested widgets. A parent and child can both record
the same delay. Use the terminal rows for complete frame throughput.
The 1 ms checks apply to the mean and p99. The last two columns
include the longest individual stalls on this host.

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

### Delivery through the async inbox

```sh
RSTUI_CHECK_FRAMES=1 cargo test --release -p rstui --features async --test inbox_cost -- --nocapture
```

The [live inbox check](../crates/rstui/tests/inbox_cost.rs) first fills and
empties a 512-slot queue 1,000 times. It then sends 512,000 sequence numbers
through the async driver while scrolling Markdown on a 400×120 test backend.
It checks order in the reducer, counts accepted messages, and confirms
that none remain on quit. After at least 2,048 warmup messages the counter
covers both producer and consumer, including teardown of the driver, app and
inbox. The ring test and warmed stream both require zero allocations and
zero bytes.

On an Apple M1 Pro the warmed stream processed 8.44 million integers per
second across 1,992 measured frames. The p99 was 41 µs for active batch work
and 46 µs between frame completions, including time spent waiting for the
producer. The test uses a single Tokio thread and an in-memory backend.
Parsing a network payload, creating tasks, logging, terminal output and the
cost of waking threads across cores are outside this measurement. The
allocation check runs with `cargo xtask bench --check-allocations`. Set
`RSTUI_CHECK_FRAMES=1` on a quiet machine to check throughput and both p99s.

### Formatted events and scrollback

```sh
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui --bench apps --features async -- --live
```

The [live example](../crates/rstui/examples/live.rs) check uses the same
model, queue and 65,536-record history as the interactive app. Each of
2,560 unpaced frames enqueues 100 sequence numbers, drains them through the
reducer, formats the records, updates the history and draws the 400×120
screen. Every 64 frames the reader scrolls back, receives more data and
jumps to the latest event. The final frame must show all 256,000 deliveries
and the last record ID. The counter starts after construction and the
empty screen. It includes initial fill and eviction. The check passed with
zero allocations, 14,185 FPS and a p99 of 84 µs on the M1 Pro.

This exercise uses `try_send`, `try_recv` and a test backend. The timed
async test above covers scheduling. For an interactive terminal replay
run `python3 scripts/check-inbox.py`. It tests quit while paused and
checks that the app leaves the alternate screen.

## The remaining 14 from the previous pass

| Widgets | How to keep the warmed render allocation-free |
|---|---|
| `Canvas`, `ScatterPlot`, `RadarChart`, `Sankey` | Short plots use inline storage. Reuse scratch capacity for larger rasters and layers. |
| `NodeView` | Render borrowed declarative nodes and reuse layout and interaction buffers. |
| `Markdown`, `Diff` | Reuse parsed and styled rows. Scroll by offset. For long documents prepare a width-specific `MarkdownDocument` or `DiffDocument` once. |
| `Mermaid`, `Structurizr`, `JsonCanvas`, `Diagram` | Reuse layout and raster work with matching source, style and geometry. |
| `Conversation`, `Message`, `Tool` | Borrow message content and reuse prepared Markdown and structured text. Keep completed messages stable. |

All 171 widgets and the terminal draw recorded zero allocations at the
demo sizes and at 400×120, including the `--cold` profiles. That flag disables the shared
render cache. Some examples supply prepared state, so this check excludes
constructing data and allocating the terminal itself.

The [Markdown checks](../scripts/components/prepared.rs) also render both
demos directly at eight sizes with four scroll offsets, including a
position beyond the document. They compare glyphs, colors, modifiers,
row counts, link positions and targets with a prepared document. Use
`with_link_at` to inspect a URL during the callback without copying it
to a new string. `link_activation_at` returns an owned destination.

A [changing message](../crates/rstui-devtools/tests/prepared.rs) with
a reference link, tasks, a quote, a table and a flowchart took 51.1 µs
per frame on the M1 Pro at 400×120. This includes pointer lookup and a
complete memory-backend draw. The first of 1,000 frames took 62.4 µs.
The p99 was 81.9 µs, with zero allocations across all frames. For
[short documents](widgets/rich-rendering.md#markdown), the direct path
uses bounded inline storage with a heap fallback.

### Count the first draw after preparing data

The [prepared document test](../crates/rstui-devtools/tests/prepared.rs)
starts each case with a fresh 400×120 terminal. The prepared views run
without a shared render cache.
It counts the first draw and the next 999 frames in release mode. Each
draw must paint visible content. The measured work includes building the
borrowed view, moving its viewport, applying selection, diffing and writing
to `TestBackend`. Source parsing, layout preparation and allocating the
terminal buffers happen before counting.

All nine prepared cases passed with zero allocations across 9,000 complete
draws on the M1 Pro. The slowest first draw was the split diff at
196.3 µs. The slowest mean was the open tool result at 77.4 µs
(12,917 FPS). Its p99 was 141.5 µs. These timings include a check
that each resulting screen contains text.

| Input that needs parsing | Prepare when the input or layout changes | Draw each frame |
|---|---|---|
| Markdown | `Markdown::new(source).prepare(width)` | `doc.view(top)` |
| Unified or split diff | [`Diff::prepare(width)`](widgets/code.md#diffview) | `doc.view(top).highlight_row(selected, style)` |
| Mermaid, Structurizr, JSON Canvas, AI diagram | [`prepare(size)`](widgets/rich-rendering.md#diagramview) | `layer.view().offset(position)` |
| Conversation | [`Transcript::new(messages, width)`](agent-ui.md#scroll-a-prepared-conversation-or-tool-result) | `history.view(&scroll)` |
| Single message | Use the same transcript | `history.message(index)` |
| Tool result | `ToolDocument::new(&part, width)` | `doc.view().open(true).scroll_rows(top)` |

The test also covers two opaque scrolling paths. It reserves the viewport
with `RowCache::with_size` before counting and includes rasterization of the
first page in the first frame. See [row reuse](building-apps.md#reuse-rows-in-an-opaque-pane)
for Markdown and split or unified diffs.

The same test also switches between two patches of 600 body lines every
frame without preparing them. It scrolls in both directions and includes
row pairing, lexical Rust highlighting, inline change markers, drawing
and checking for visible content at 400×120. Unified and split views
averaged 5,226 and 4,283 FPS on the M1 Pro. Their p99 times were 476 and
261 µs. Both made zero allocations from the first draw through frame
1,000. See [direct diff rendering](widgets/code.md#diffview) for the
scratch limits and fallback paths.

The [JSON Canvas](widgets/rich-rendering.md#jsoncanvas) case changes a
node and an edge on every draw. It includes scanning raw JSON, scaling
boxes and connectors and painting a 400×120 terminal. On the M1 Pro the
1,000 draws averaged 11,332 FPS with a 196 µs p99 and zero allocations,
including the first draw.

The [Structurizr](widgets/rich-rendering.md#structurizr) case renames a web
application on alternate frames and switches between context and container
views every two frames. Two runs of 1,000 draws averaged 23,096 and 24,503
FPS. Each included parsing, layout and drawing with zero allocations.
The p99s were 56.5 and 59.4 µs. The first frames took 3.39 ms and
67.3 µs, so the percentile limit does not guarantee every draw finishes
in under a millisecond.

All 22 [Mermaid examples](../crates/rstui-widgets/examples/mermaid_demo.rs)
draw from source without heap calls in this check. Class and state diagrams
share node ranking and row placement. Sequence and ZenUML charts share
participant sizing and lifeline placement. Flowcharts borrow node and
edge text. `Mermaid::link_at` uses node positions to find a target
without rasterizing the chart or collecting every link. The caller can
still request owned data with `Mermaid::parse` and `link_regions`.

The [allocation check](../scripts/components/prepared.rs) draws each example
at eight sizes, from 1×2 through 400×120. It covers parsing, layout,
clipping, the tiny-screen fallback and drawing a borrowed flowchart model.
Larger sources can grow the temporary lists. The diagram surface uses
inline storage for up to 48,000 cells and 32 palette entries.

Inside Markdown fences, the [diagram renderer](../crates/rstui-widgets/src/markdown/ink.rs)
retains the painted cells and reconstructs one line at a time, including
blank lines between strokes. The first 1,024 marks and 400 cells of row
storage fit inline. Larger diagrams can grow those buffers. This avoids
allocating a 512-row terminal for every fence.

The [pointer check](../crates/rstui-devtools/tests/prepared.rs) alternates
a decision graph between two revisions. From the first frame, 1,000
source lookups and full draws at 400×120 took 15.2 µs on average and
17.7 µs at p99 with zero allocations. This measures the M1 Pro with
`TestBackend`. [PTY measurements](benchmarking.md#input-to-matching-screen-update)
also include input delivery and terminal output.

The [streaming checks](agent-ui.md#draw-an-answer-while-tokens-are-arriving)
draw 1,000 changing inputs per case. Constructing input data and terminal
buffers is outside the measurement. This counts body formatting, JSON
pretty-printing in the open tool, Markdown layout and the complete
`TestBackend` draw. All four reported zero allocations. The first row
primes the shared scratch storage once. The remaining three run without
a shared render cache.

| Changing input at 400×120 | First draw (µs) | Mean (µs) | p99 (µs) |
|---|---:|---:|---:|
| Streaming message after scratch setup | 3.08 | 1.33 | 1.46 |
| Single message | 2.38 | 1.40 | 1.63 |
| Moving window of 20 messages | 50.67 | 46.44 | 66.58 |
| Open tool, scrolling its JSON | 89.04 | 17.15 | 27.29 |

Run both the first-draw and inspector checks with allocation and timing
limits enabled. On a shared host, avoid overlapping these wall-clock
measurements with builds.

```sh
RSTUI_CHECK_FRAMES=1 cargo test --release -p rstui-devtools --all-features --test prepared --test panels -- --nocapture
```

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
| `AgentCard` | 40 | 40 | 0 | 0 | 0 | 0 | 1.10 |
| `AgentTree` | 40 | 40 | — | 0 | 0 | 0 | 3.32 |
| `Artifact` | 120 | 120 | 0 | 0 | 0 | 0 | 0.44 |
| `ChainOfThought` | 20 | 20 | 0 | 0 | 0 | 0 | 0.09 |
| `Checkpoint` | 20 | 20 | 0 | 0 | 0 | 0 | 0.31 |
| `Commit` | 40 | 40 | 0 | 0 | 0 | 0 | 0.92 |
| `Confirmation` | 180 | 180 | 0 | 0 | 0 | 0 | 0.13 |
| `ContextMeter` | 140 | 140 | 0 | 0 | 0 | 0 | 0.24 |
| `Conversation` | 340 | 340 | 90 | 0 | 0 | 0 | 0.58 |
| `Diagram` | 80 | 80 | 90 | 0 | 0 | 0 | 0.76 |
| `EnvVars` | 20 | 20 | 0 | 0 | 0 | 0 | 0.24 |
| `FileTree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.25 |
| `InlineCitation` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |
| `InlineCitationCard` | 20 | 20 | 0 | 0 | 0 | 0 | 0.37 |
| `MediaCard` | 100 | 100 | — | 0 | 0 | 0 | 0.69 |
| `Message` | 480 | 480 | 33 | 0 | 0 | 0 | 0.23 |
| `MessageBranch` | 20 | 20 | 0 | 0 | 0 | 0 | 0.15 |
| `ModelSelector` | 40 | 40 | 0 | 0 | 0 | 0 | 1.47 |
| `PackageInfo` | 40 | 40 | 0 | 0 | 0 | 0 | 1.00 |
| `PendingActions` | 60 | 60 | — | 0 | 0 | 0 | 1.35 |
| `Plan` | 20 | 20 | 0 | 0 | 0 | 0 | 0.46 |
| `PromptInput` | 360 | 360 | 0 | 0 | 0 | 0 | 0.36 |
| `Reasoning` | 20 | 20 | 0 | 0 | 0 | 0 | 0.33 |
| `RunStatus` | 140 | 140 | — | 0 | 0 | 0 | 0.24 |
| `SchemaView` | 40 | 40 | 0 | 0 | 0 | 0 | 0.40 |
| `Shimmer` | 140 | 140 | 0 | 0 | 0 | 0 | 0.11 |
| `Snippet` | 160 | 160 | 0 | 0 | 0 | 0 | 0.13 |
| `Sources` | 140 | 140 | 0 | 0 | 0 | 0 | 0.14 |
| `StackTrace` | 40 | 40 | 0 | 0 | 0 | 0 | 0.48 |
| `StreamMarkdown` | 20 | 20 | 0 | 0 | 0 | 0 | 1.20 |
| `Suggestions` | 20 | 20 | 0 | 0 | 0 | 0 | 0.14 |
| `Task` | 20 | 20 | 0 | 0 | 0 | 0 | 0.27 |
| `TerminalView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.19 |
| `TestResults` | 40 | 40 | 0 | 0 | 0 | 0 | 1.24 |
| `Tool` | 60 | 60 | 78 | 0 | 0 | 0 | 0.48 |
| `WebConsole` | 40 | 40 | 0 | 0 | 0 | 0 | 0.20 |

### rstui-code

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `CodeBlock` | 40 | 40 | — | 0 | 0 | 0 | 1.85 |
| `Diff` | 120 | 120 | 250 | 0 | 0 | 0 | 1.47 |
| `DiffView` | 20 | 20 | — | 0 | 0 | 0 | 1.16 |
| `Editor` | 480 | 480 | 0 | 0 | 0 | 0 | 0.44 |
| `LineNumberGutter` | 100 | 100 | 0 | 0 | 0 | 0 | 0.26 |

### rstui-core

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&str` | 3,920 | 37,040 | 0 | 0 | 0 | 0 | 0.03 |
| `Line` | 20 | 20 | 0 | 0 | 0 | 0 | 0.04 |
| `Option` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |
| `Span` | 340 | 3,640 | 0 | 0 | 0 | 0 | 0.03 |
| `String` | 20 | 20 | 0 | 0 | 0 | 0 | 0.10 |
| `Terminal::draw` | 4,260 | 4,260 | 987 | 0 | 0 | 0 | 1.95 |
| `Text` | 20 | 20 | 0 | 0 | 0 | 0 | 0.07 |

### rstui-devtools

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `DevTools` | 180 | 180 | 0 | 0 | 0 | 0 | 6.08 |
| `Inspector` | 120 | 120 | — | 0 | 0 | 0 | 3.89 |

### rstui-keymap

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&ShortcutPreferences` | 20 | 20 | — | 0 | 0 | 0 | 0.78 |
| `&ShortcutRecorder` | 80 | 80 | — | 0 | 0 | 0 | 0.13 |

### rstui-kitchen-sink

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `NodeView` | 40 | 40 | 17 | 0 | 0 | 0 | 0.61 |

### rstui-theme

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ThemePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 1.34 |

### rstui-widgets

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `Accordion` | 20 | 20 | 0 | 0 | 0 | 0 | 0.35 |
| `AgendaView` | 60 | 60 | 0 | 0 | 0 | 0 | 1.92 |
| `Alert` | 40 | 40 | 0 | 0 | 0 | 0 | 0.41 |
| `Align` | 20 | 20 | 0 | 0 | 0 | 0 | 0.15 |
| `Avatar` | 60 | 60 | 0 | 0 | 0 | 0 | 0.03 |
| `Badge` | 160 | 160 | 0 | 0 | 0 | 0 | 0.16 |
| `BarChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.40 |
| `Block` | 5,580 | 5,560 | 0 | 0 | 0 | 0 | 0.14 |
| `BoxPlot` | 40 | 40 | 0 | 0 | 0 | 0 | 0.67 |
| `Breadcrumb` | 80 | 80 | 0 | 0 | 0 | 0 | 0.26 |
| `BulletChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.58 |
| `Button` | 500 | 460 | 0 | 0 | 0 | 0 | 0.06 |
| `Calendar` | 320 | 320 | 0 | 0 | 0 | 0 | 0.56 |
| `CalendarHeatmap` | 40 | 40 | 0 | 0 | 0 | 0 | 1.99 |
| `Candlestick` | 40 | 40 | 0 | 0 | 0 | 0 | 0.93 |
| `Canvas` | 200 | 200 | 4 | 0 | 0 | 0 | 2.01 |
| `Card` | 160 | 160 | 0 | 0 | 0 | 0 | 0.36 |
| `ChannelList` | 20 | 20 | — | 0 | 0 | 0 | 1.05 |
| `Checkbox` | 340 | 340 | 0 | 0 | 0 | 0 | 0.07 |
| `ColumnMenu` | 40 | 40 | — | 0 | 0 | 0 | 0.46 |
| `Combobox` | 40 | 40 | — | 0 | 0 | 0 | 1.04 |
| `CommandPalette` | 20 | 20 | 0 | 0 | 0 | 0 | 0.74 |
| `DataTable` | 100 | 100 | 0 | 0 | 0 | 0 | 1.55 |
| `DateNavigator` | 20 | 20 | 0 | 0 | 0 | 0 | 0.46 |
| `DatePicker` | 180 | 180 | 0 | 0 | 0 | 0 | 0.46 |
| `DateRangePicker` | 80 | 80 | — | 0 | 0 | 0 | 1.56 |
| `DayView` | 60 | 60 | 0 | 0 | 0 | 0 | 2.62 |
| `DescriptionList` | 20 | 20 | 0 | 0 | 0 | 0 | 1.76 |
| `DiagramView` | 40 | 40 | — | 0 | 0 | 0 | 1.45 |
| `Divider` | 40 | 40 | 0 | 0 | 0 | 0 | 0.10 |
| `DocumentOutline` | 20 | 20 | — | 0 | 0 | 0 | 0.63 |
| `DocumentView` | 60 | 60 | — | 0 | 0 | 0 | 0.26 |
| `Drawer` | 20 | 20 | 0 | 0 | 0 | 0 | 0.26 |
| `ErrorSummary` | 40 | 40 | — | 0 | 0 | 0 | 0.18 |
| `EventCard` | 80 | 60 | 0 | 0 | 0 | 0 | 0.56 |
| `EventEditor` | 40 | 20 | 0 | 0 | 0 | 0 | 0.35 |
| `ExampleTabs` | 20 | 20 | — | 0 | 0 | 0 | 0.55 |
| `FacetMenu` | 20 | 20 | — | 0 | 0 | 0 | 0.69 |
| `FieldFeedback` | 460 | 1,300 | — | 0 | 0 | 0 | 0.03 |
| `FilterBar` | 80 | 80 | — | 0 | 0 | 0 | 0.30 |
| `FlameGraph` | 20 | 20 | 0 | 0 | 0 | 0 | 0.92 |
| `Flow` | 20 | 20 | 0 | 0 | 0 | 0 | 0.26 |
| `Form` | 20 | 20 | 0 | 0 | 0 | 0 | 0.42 |
| `FpsCounter` | 20 | 20 | 0 | 0 | 0 | 0 | 0.09 |
| `Funnel` | 100 | 100 | 0 | 0 | 0 | 0 | 1.06 |
| `Gantt` | 40 | 40 | 0 | 0 | 0 | 0 | 0.61 |
| `Gauge` | 300 | 300 | 0 | 0 | 0 | 0 | 0.19 |
| `GeneratedForm` | 100 | 100 | — | 0 | 0 | 0 | 1.22 |
| `Grid` | 20 | 20 | 0 | 0 | 0 | 0 | 0.29 |
| `Heatmap` | 80 | 80 | 0 | 0 | 0 | 0 | 3.03 |
| `HelpOverlay` | 20 | 20 | 0 | 0 | 0 | 0 | 1.07 |
| `Histogram` | 60 | 60 | 0 | 0 | 0 | 0 | 0.91 |
| `Input` | 960 | 1,820 | 0 | 0 | 0 | 0 | 0.06 |
| `JsonCanvas` | 100 | 60 | 117 | 0 | 0 | 0 | 1.38 |
| `Kbd` | 340 | 340 | 0 | 0 | 0 | 0 | 0.05 |
| `KeymapView` | 20 | 20 | 0 | 0 | 0 | 0 | 1.34 |
| `LineChart` | 20 | 20 | 0 | 0 | 0 | 0 | 2.18 |
| `List` | 140 | 140 | 0 | 0 | 0 | 0 | 0.24 |
| `LogStream` | 20 | 20 | 0 | 0 | 0 | 0 | 1.50 |
| `Markdown` | 500 | 500 | 986 | 0 | 0 | 0 | 0.47 |
| `MaskedInput` | 20 | 20 | 0 | 0 | 0 | 0 | 0.09 |
| `Menu` | 20 | 20 | 0 | 0 | 0 | 0 | 0.51 |
| `Mermaid` | 1,040 | 140 | 99 | 0 | 0 | 0 | 0.89 |
| `MessageFeed` | 20 | 20 | — | 0 | 0 | 0 | 1.47 |
| `Modal` | 140 | 140 | 0 | 0 | 0 | 0 | 0.31 |
| `MonthView` | 60 | 60 | 0 | 0 | 0 | 0 | 2.29 |
| `NumberInput` | 40 | 40 | — | 0 | 0 | 0 | 0.14 |
| `PageControls` | 40 | 40 | — | 0 | 0 | 0 | 0.29 |
| `Pagination` | 20 | 20 | 0 | 0 | 0 | 0 | 0.07 |
| `Paragraph` | 1,440 | 1,420 | 0 | 0 | 0 | 0 | 0.30 |
| `PieChart` | 40 | 40 | 0 | 0 | 0 | 0 | 1.11 |
| `Plot` | 220 | 220 | — | 0 | 0 | 0 | 9.16 |
| `PlotLegend` | 40 | 40 | — | 0 | 0 | 0 | 1.30 |
| `PolarPlot` | 60 | 60 | — | 0 | 0 | 0 | 2.60 |
| `Popover` | 40 | 40 | 0 | 0 | 0 | 0 | 0.12 |
| `RadarChart` | 20 | 20 | 4 | 0 | 0 | 0 | 5.95 |
| `Radio` | 80 | 80 | 0 | 0 | 0 | 0 | 0.05 |
| `RangeSlider` | 40 | 40 | — | 0 | 0 | 0 | 0.35 |
| `RepeatableForm` | 20 | 20 | — | 0 | 0 | 0 | 1.36 |
| `ResourceStatus` | 160 | 160 | — | 0 | 0 | 0 | 0.09 |
| `ResourceView` | 40 | 40 | — | 0 | 0 | 0 | 0.37 |
| `RouteOutlet` | 40 | 40 | — | 0 | 0 | 0 | 1.68 |
| `Sankey` | 20 | 20 | 1 | 0 | 0 | 0 | 1.53 |
| `ScatterPlot` | 40 | 40 | 5 | 0 | 0 | 0 | 2.27 |
| `ScrollView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.66 |
| `Scrollbar` | 60 | 20 | 0 | 0 | 0 | 0 | 0.08 |
| `Select` | 20 | 20 | 0 | 0 | 0 | 0 | 0.38 |
| `Sidebar` | 80 | 80 | 0 | 0 | 0 | 0 | 1.79 |
| `Skeleton` | 60 | 60 | 0 | 0 | 0 | 0 | 0.05 |
| `Slider` | 100 | 100 | 0 | 0 | 0 | 0 | 0.17 |
| `Sparkline` | 40 | 40 | 0 | 0 | 0 | 0 | 0.07 |
| `Spinner` | 180 | 180 | 0 | 0 | 0 | 0 | 0.02 |
| `SplitPane` | 140 | 140 | 0 | 0 | 0 | 0 | 0.15 |
| `StackedBarChart` | 60 | 60 | 0 | 0 | 0 | 0 | 0.63 |
| `StatPanel` | 640 | 640 | 0 | 0 | 0 | 0 | 0.28 |
| `StatusBar` | 20 | 20 | 0 | 0 | 0 | 0 | 0.19 |
| `Stepper` | 20 | 20 | 0 | 0 | 0 | 0 | 0.30 |
| `Structurizr` | 120 | 40 | 345 | 0 | 0 | 0 | 2.05 |
| `Switch` | 180 | 180 | 0 | 0 | 0 | 0 | 0.07 |
| `SyncStatus` | 120 | 120 | — | 0 | 0 | 0 | 0.75 |
| `Table` | 40 | 40 | 0 | 0 | 0 | 0 | 0.51 |
| `Tabs` | 420 | 420 | 0 | 0 | 0 | 0 | 0.20 |
| `TimePicker` | 140 | 140 | 0 | 0 | 0 | 0 | 0.17 |
| `Toast` | 20 | 20 | 0 | 0 | 0 | 0 | 1.35 |
| `Tooltip` | 40 | 40 | 0 | 0 | 0 | 0 | 0.31 |
| `TraceWaterfall` | 20 | 20 | 0 | 0 | 0 | 0 | 1.34 |
| `Tree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.57 |
| `Treemap` | 20 | 20 | 0 | 0 | 0 | 0 | 0.86 |
| `ViolinChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.90 |
| `VirtualGrid` | 40 | 40 | — | 0 | 0 | 0 | 3.60 |
| `VirtualList` | 40 | 40 | — | 0 | 0 | 0 | 1.27 |
| `VirtualMasonry` | 20 | 20 | — | 0 | 0 | 0 | 1.94 |
| `VirtualTable` | 120 | 120 | — | 0 | 0 | 0 | 3.28 |
| `WaffleChart` | 20 | 20 | — | 0 | 0 | 0 | 1.86 |
| `Waterfall` | 40 | 40 | 0 | 0 | 0 | 0 | 0.57 |
| `WeekView` | 60 | 60 | 0 | 0 | 0 | 0 | 6.11 |
| `WhichKey` | 20 | 20 | 0 | 0 | 0 | 0 | 0.94 |
| `YearView` | 20 | 20 | 0 | 0 | 0 | 0 | 7.42 |
