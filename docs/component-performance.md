# Widget allocation audit

**All 156 widgets used zero Rust allocations and zero growth bytes after
warmup, at both the demo sizes and 400×120.** This includes 7,560 complete
terminal draws across the two warmed profiles. The previous
pass at `522a628` reached 118 of 132 widgets. The current pass covers those
132 and 24 additions. These are fixed-fixture results on an Apple M1 Pro.
See [full-screen measurements](benchmarking.md#full-screen-on-macos) for
throughput, output volume and instructions per frame.

| Profile | Widgets at zero | Render samples | Draw samples | Mean calls per draw | Mean bytes per draw |
|---|---:|---:|---:|---:|---:|
| Previous profile at `522a628` | 118 / 132 | 18,140 | 3,260 | 37.12 | 11,750 |
| Current without a shared render cache | 147 / 156 | 22,440 | 3,780 | 17.25 | 8,351 |
| Warmed render cache, demo sizes | 156 / 156 | 22,400 | 3,780 | 0 | 0 |
| Warmed render cache, 400×120 | 156 / 156 | 58,820 | 3,780 | 0 | 0 |

Different cache paths call different numbers of child widgets. Each of
the current profiles runs 130 fixtures, including 129 that call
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
own layout within the terminal. Of 58,820 measured renders, 57,680 ran
on the large surface. The other 1,140 used separate, smaller buffers.
All 3,780 draws used the large terminal.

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
| `AgentCard` | 20 | 20 | 0 | 0 | 0 | 0 | 1.47 |
| `Artifact` | 100 | 100 | 0 | 0 | 0 | 0 | 0.72 |
| `ChainOfThought` | 20 | 20 | 0 | 0 | 0 | 0 | 0.08 |
| `Checkpoint` | 20 | 20 | 0 | 0 | 0 | 0 | 0.32 |
| `Commit` | 20 | 20 | 0 | 0 | 0 | 0 | 1.34 |
| `Confirmation` | 140 | 140 | 0 | 0 | 0 | 0 | 0.17 |
| `ContextMeter` | 140 | 140 | 0 | 0 | 0 | 0 | 0.27 |
| `Conversation` | 340 | 340 | 90 | 78 | 0 | 0 | 1.00 |
| `Diagram` | 80 | 80 | 90 | 90 | 0 | 0 | 1.28 |
| `EnvVars` | 20 | 20 | 0 | 0 | 0 | 0 | 0.25 |
| `FileTree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.28 |
| `InlineCitation` | 20 | 20 | 0 | 0 | 0 | 0 | 0.14 |
| `InlineCitationCard` | 20 | 20 | 0 | 0 | 0 | 0 | 0.84 |
| `Message` | 480 | 480 | 33 | 28 | 0 | 0 | 0.38 |
| `MessageBranch` | 20 | 20 | 0 | 0 | 0 | 0 | 0.18 |
| `ModelSelector` | 20 | 20 | 0 | 0 | 0 | 0 | 1.16 |
| `PackageInfo` | 20 | 20 | 0 | 0 | 0 | 0 | 1.02 |
| `Plan` | 20 | 20 | 0 | 0 | 0 | 0 | 0.94 |
| `PromptInput` | 340 | 340 | 0 | 0 | 0 | 0 | 1.50 |
| `Reasoning` | 20 | 20 | 0 | 0 | 0 | 0 | 0.34 |
| `SchemaView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.34 |
| `Shimmer` | 140 | 140 | 0 | 0 | 0 | 0 | 0.11 |
| `Snippet` | 140 | 140 | 0 | 0 | 0 | 0 | 0.10 |
| `Sources` | 140 | 140 | 0 | 0 | 0 | 0 | 0.16 |
| `StackTrace` | 20 | 20 | 0 | 0 | 0 | 0 | 0.38 |
| `StreamMarkdown` | 20 | 20 | 0 | 0 | 0 | 0 | 1.39 |
| `Suggestions` | 20 | 20 | 0 | 0 | 0 | 0 | 0.11 |
| `Task` | 20 | 20 | 0 | 0 | 0 | 0 | 0.27 |
| `TerminalView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.19 |
| `TestResults` | 20 | 20 | 0 | 0 | 0 | 0 | 0.92 |
| `Tool` | 60 | 60 | 78 | 72 | 0 | 0 | 3.20 |
| `WebConsole` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |

### rstui-code

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `CodeBlock` | 40 | 40 | — | 0 | 0 | 0 | 2.53 |
| `Diff` | 120 | 120 | 250 | 168 | 0 | 0 | 3.09 |
| `Editor` | 420 | 420 | 0 | 0 | 0 | 0 | 0.68 |
| `LineNumberGutter` | 100 | 100 | 0 | 0 | 0 | 0 | 0.44 |

### rstui-core

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&str` | 3,600 | 36,720 | 0 | 0 | 0 | 0 | 0.04 |
| `Line` | 20 | 20 | 0 | 0 | 0 | 0 | 0.05 |
| `Option` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |
| `Span` | 340 | 3,640 | 0 | 0 | 0 | 0 | 0.04 |
| `String` | 20 | 20 | 0 | 0 | 0 | 0 | 0.10 |
| `Terminal::draw` | 3,780 | 3,780 | 987 | 950 | 0 | 0 | 3.80 |
| `Text` | 20 | 20 | 0 | 0 | 0 | 0 | 0.07 |

### rstui-devtools

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `DevTools` | 100 | 100 | 0 | 0 | 0 | 0 | 12.17 |

### rstui-keymap

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&ShortcutPreferences` | 20 | 20 | — | 0 | 0 | 0 | 1.14 |
| `&ShortcutRecorder` | 80 | 80 | — | 0 | 0 | 0 | 0.30 |

### rstui-kitchen-sink

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `NodeView` | 40 | 40 | 17 | 0 | 0 | 0 | 0.75 |

### rstui-theme

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ThemePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 2.33 |

### rstui-widgets

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `Accordion` | 20 | 20 | 0 | 0 | 0 | 0 | 0.91 |
| `AgendaView` | 60 | 60 | 0 | 0 | 0 | 0 | 4.75 |
| `Alert` | 40 | 40 | 0 | 0 | 0 | 0 | 0.93 |
| `Align` | 20 | 20 | 0 | 0 | 0 | 0 | 0.27 |
| `Avatar` | 60 | 60 | 0 | 0 | 0 | 0 | 0.03 |
| `Badge` | 100 | 100 | 0 | 0 | 0 | 0 | 0.08 |
| `BarChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.61 |
| `Block` | 4,940 | 4,920 | 0 | 0 | 0 | 0 | 0.60 |
| `BoxPlot` | 40 | 40 | 0 | 0 | 0 | 0 | 1.00 |
| `Breadcrumb` | 40 | 40 | 0 | 0 | 0 | 0 | 0.22 |
| `BulletChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.77 |
| `Button` | 500 | 460 | 0 | 0 | 0 | 0 | 0.28 |
| `Calendar` | 280 | 280 | 0 | 0 | 0 | 0 | 1.98 |
| `CalendarHeatmap` | 40 | 40 | 0 | 0 | 0 | 0 | 1.12 |
| `Candlestick` | 40 | 40 | 0 | 0 | 0 | 0 | 2.91 |
| `Canvas` | 160 | 160 | 4 | 0 | 0 | 0 | 3.96 |
| `Card` | 100 | 100 | 0 | 0 | 0 | 0 | 0.65 |
| `ChannelList` | 20 | 20 | — | 0 | 0 | 0 | 1.19 |
| `Checkbox` | 120 | 120 | 0 | 0 | 0 | 0 | 0.14 |
| `ColumnMenu` | 40 | 40 | — | 0 | 0 | 0 | 0.69 |
| `Combobox` | 40 | 40 | — | 0 | 0 | 0 | 1.85 |
| `CommandPalette` | 20 | 20 | 0 | 0 | 0 | 0 | 1.47 |
| `DataTable` | 40 | 40 | 0 | 0 | 0 | 0 | 1.01 |
| `DateNavigator` | 20 | 20 | 0 | 0 | 0 | 0 | 0.60 |
| `DatePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 1.23 |
| `DayView` | 60 | 60 | 0 | 0 | 0 | 0 | 3.76 |
| `DescriptionList` | 20 | 20 | 0 | 0 | 0 | 0 | 2.03 |
| `Divider` | 40 | 40 | 0 | 0 | 0 | 0 | 0.12 |
| `DocumentOutline` | 20 | 20 | — | 0 | 0 | 0 | 0.66 |
| `DocumentView` | 60 | 60 | — | 0 | 0 | 0 | 0.41 |
| `Drawer` | 20 | 20 | 0 | 0 | 0 | 0 | 0.83 |
| `ErrorSummary` | 40 | 40 | — | 0 | 0 | 0 | 0.35 |
| `EventCard` | 80 | 60 | 0 | 0 | 0 | 0 | 1.76 |
| `EventEditor` | 40 | 20 | 0 | 0 | 0 | 0 | 0.34 |
| `ExampleTabs` | 20 | 20 | — | 0 | 0 | 0 | 0.88 |
| `FacetMenu` | 20 | 20 | — | 0 | 0 | 0 | 0.74 |
| `FieldFeedback` | 120 | 120 | — | 0 | 0 | 0 | 0.12 |
| `FilterBar` | 80 | 80 | — | 0 | 0 | 0 | 0.30 |
| `FlameGraph` | 20 | 20 | 0 | 0 | 0 | 0 | 1.48 |
| `Flow` | 20 | 20 | 0 | 0 | 0 | 0 | 0.35 |
| `Form` | 20 | 20 | 0 | 0 | 0 | 0 | 0.66 |
| `FpsCounter` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |
| `Funnel` | 40 | 40 | 0 | 0 | 0 | 0 | 1.94 |
| `Gantt` | 40 | 40 | 0 | 0 | 0 | 0 | 1.01 |
| `Gauge` | 220 | 220 | 0 | 0 | 0 | 0 | 0.27 |
| `GeneratedForm` | 20 | 20 | — | 0 | 0 | 0 | 1.23 |
| `Grid` | 20 | 20 | 0 | 0 | 0 | 0 | 0.73 |
| `Heatmap` | 40 | 40 | 0 | 0 | 0 | 0 | 1.86 |
| `HelpOverlay` | 20 | 20 | 0 | 0 | 0 | 0 | 1.38 |
| `Histogram` | 40 | 40 | 0 | 0 | 0 | 0 | 0.80 |
| `Input` | 700 | 720 | 0 | 0 | 0 | 0 | 0.13 |
| `JsonCanvas` | 100 | 60 | 117 | 117 | 0 | 0 | 1.37 |
| `Kbd` | 340 | 340 | 0 | 0 | 0 | 0 | 0.04 |
| `KeymapView` | 20 | 20 | 0 | 0 | 0 | 0 | 3.04 |
| `LineChart` | 20 | 20 | 0 | 0 | 0 | 0 | 2.75 |
| `List` | 140 | 140 | 0 | 0 | 0 | 0 | 0.34 |
| `LogStream` | 20 | 20 | 0 | 0 | 0 | 0 | 3.67 |
| `Markdown` | 500 | 500 | 986 | 950 | 0 | 0 | 0.73 |
| `MaskedInput` | 20 | 20 | 0 | 0 | 0 | 0 | 0.11 |
| `Menu` | 20 | 20 | 0 | 0 | 0 | 0 | 0.72 |
| `Mermaid` | 1,040 | 140 | 99 | 99 | 0 | 0 | 0.93 |
| `MessageFeed` | 20 | 20 | — | 0 | 0 | 0 | 2.19 |
| `Modal` | 140 | 140 | 0 | 0 | 0 | 0 | 0.75 |
| `MonthView` | 60 | 60 | 0 | 0 | 0 | 0 | 8.66 |
| `NumberInput` | 40 | 40 | — | 0 | 0 | 0 | 0.18 |
| `PageControls` | 40 | 40 | — | 0 | 0 | 0 | 0.45 |
| `Pagination` | 20 | 20 | 0 | 0 | 0 | 0 | 0.06 |
| `Paragraph` | 1,220 | 1,220 | 0 | 0 | 0 | 0 | 0.65 |
| `PieChart` | 40 | 40 | 0 | 0 | 0 | 0 | 2.89 |
| `Popover` | 40 | 40 | 0 | 0 | 0 | 0 | 0.35 |
| `RadarChart` | 20 | 20 | 4 | 0 | 0 | 0 | 17.70 |
| `Radio` | 80 | 80 | 0 | 0 | 0 | 0 | 0.08 |
| `RangeSlider` | 40 | 40 | — | 0 | 0 | 0 | 0.41 |
| `ResourceStatus` | 160 | 160 | — | 0 | 0 | 0 | 0.27 |
| `ResourceView` | 40 | 40 | — | 0 | 0 | 0 | 1.27 |
| `Sankey` | 20 | 20 | 1 | 0 | 0 | 0 | 4.19 |
| `ScatterPlot` | 40 | 40 | 5 | 0 | 0 | 0 | 11.77 |
| `ScrollView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.96 |
| `Scrollbar` | 60 | 20 | 0 | 0 | 0 | 0 | 0.09 |
| `Select` | 20 | 20 | 0 | 0 | 0 | 0 | 1.74 |
| `Sidebar` | 80 | 80 | 0 | 0 | 0 | 0 | 3.00 |
| `Skeleton` | 60 | 60 | 0 | 0 | 0 | 0 | 0.44 |
| `Slider` | 100 | 100 | 0 | 0 | 0 | 0 | 0.21 |
| `Sparkline` | 40 | 40 | 0 | 0 | 0 | 0 | 0.17 |
| `Spinner` | 180 | 180 | 0 | 0 | 0 | 0 | 0.02 |
| `SplitPane` | 20 | 20 | 0 | 0 | 0 | 0 | 0.65 |
| `StackedBarChart` | 60 | 60 | 0 | 0 | 0 | 0 | 0.93 |
| `StatPanel` | 400 | 400 | 0 | 0 | 0 | 0 | 0.79 |
| `StatusBar` | 20 | 20 | 0 | 0 | 0 | 0 | 0.22 |
| `Stepper` | 20 | 20 | 0 | 0 | 0 | 0 | 0.57 |
| `Structurizr` | 120 | 40 | 345 | 345 | 0 | 0 | 3.35 |
| `Switch` | 100 | 100 | 0 | 0 | 0 | 0 | 0.09 |
| `Table` | 40 | 40 | 0 | 0 | 0 | 0 | 1.88 |
| `Tabs` | 140 | 140 | 0 | 0 | 0 | 0 | 0.41 |
| `TimePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 0.93 |
| `Toast` | 20 | 20 | 0 | 0 | 0 | 0 | 3.56 |
| `Tooltip` | 40 | 40 | 0 | 0 | 0 | 0 | 1.29 |
| `TraceWaterfall` | 20 | 20 | 0 | 0 | 0 | 0 | 5.19 |
| `Tree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.89 |
| `Treemap` | 20 | 20 | 0 | 0 | 0 | 0 | 4.54 |
| `ViolinChart` | 40 | 40 | 0 | 0 | 0 | 0 | 1.32 |
| `VirtualGrid` | 40 | 40 | — | 0 | 0 | 0 | 3.42 |
| `VirtualList` | 40 | 40 | — | 0 | 0 | 0 | 2.03 |
| `VirtualMasonry` | 20 | 20 | — | 0 | 0 | 0 | 4.12 |
| `VirtualTable` | 100 | 100 | — | 0 | 0 | 0 | 5.27 |
| `Waterfall` | 40 | 40 | 0 | 0 | 0 | 0 | 0.96 |
| `WeekView` | 60 | 60 | 0 | 0 | 0 | 0 | 6.88 |
| `WhichKey` | 20 | 20 | 0 | 0 | 0 | 0 | 1.21 |
| `YearView` | 20 | 20 | 0 | 0 | 0 | 0 | 30.31 |
