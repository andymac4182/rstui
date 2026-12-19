# Widget allocation audit

**All 144 widgets used zero Rust allocations and zero growth bytes after
warmup, at both the demo sizes and 400×120.** This includes 7,000 complete
terminal draws across the two warmed profiles. The previous
pass at `522a628` reached 118 of 132 widgets. The current pass covers those
132 and 12 additions. These are fixed-fixture results on an Apple M1 Pro.
See [full-screen measurements](benchmarking.md#full-screen-on-macos) for
throughput, output volume and instructions per frame.

| Profile | Widgets at zero | Render samples | Draw samples | Mean calls per draw | Mean bytes per draw |
|---|---:|---:|---:|---:|---:|
| Previous profile at `522a628` | 118 / 132 | 18,140 | 3,260 | 37.12 | 11,750 |
| Current without a shared render cache | 135 / 144 | 20,380 | 3,500 | 18.95 | 9,007 |
| Warmed render cache, demo sizes | 144 / 144 | 20,340 | 3,500 | 0 | 0 |
| Warmed render cache, 400×120 | 144 / 144 | 53,440 | 3,500 | 0 | 0 |

Different cache paths call different numbers of child widgets. Each of
the current profiles runs 116 fixtures, including 115 that call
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
own layout within the terminal. Of 53,440 measured renders, 52,300 ran
on the large surface. The other 1,140 used separate, smaller buffers.
All 3,500 draws used the large terminal.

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
| `AgentCard` | 20 | 20 | 0 | 0 | 0 | 0 | 1.29 |
| `Artifact` | 100 | 100 | 0 | 0 | 0 | 0 | 0.63 |
| `ChainOfThought` | 20 | 20 | 0 | 0 | 0 | 0 | 0.06 |
| `Checkpoint` | 20 | 20 | 0 | 0 | 0 | 0 | 0.29 |
| `Commit` | 20 | 20 | 0 | 0 | 0 | 0 | 1.19 |
| `Confirmation` | 140 | 140 | 0 | 0 | 0 | 0 | 0.17 |
| `ContextMeter` | 140 | 140 | 0 | 0 | 0 | 0 | 0.24 |
| `Conversation` | 340 | 340 | 90 | 78 | 0 | 0 | 0.49 |
| `Diagram` | 80 | 80 | 90 | 90 | 0 | 0 | 0.74 |
| `EnvVars` | 20 | 20 | 0 | 0 | 0 | 0 | 0.21 |
| `FileTree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.20 |
| `InlineCitation` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |
| `InlineCitationCard` | 20 | 20 | 0 | 0 | 0 | 0 | 0.75 |
| `Message` | 480 | 480 | 33 | 28 | 0 | 0 | 0.20 |
| `MessageBranch` | 20 | 20 | 0 | 0 | 0 | 0 | 0.15 |
| `ModelSelector` | 20 | 20 | 0 | 0 | 0 | 0 | 0.98 |
| `PackageInfo` | 20 | 20 | 0 | 0 | 0 | 0 | 0.94 |
| `Plan` | 20 | 20 | 0 | 0 | 0 | 0 | 0.86 |
| `PromptInput` | 340 | 340 | 0 | 0 | 0 | 0 | 0.65 |
| `Reasoning` | 20 | 20 | 0 | 0 | 0 | 0 | 0.31 |
| `SchemaView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.30 |
| `Shimmer` | 140 | 140 | 0 | 0 | 0 | 0 | 0.11 |
| `Snippet` | 140 | 140 | 0 | 0 | 0 | 0 | 0.09 |
| `Sources` | 140 | 140 | 0 | 0 | 0 | 0 | 0.14 |
| `StackTrace` | 20 | 20 | 0 | 0 | 0 | 0 | 0.33 |
| `StreamMarkdown` | 20 | 20 | 0 | 0 | 0 | 0 | 1.19 |
| `Suggestions` | 20 | 20 | 0 | 0 | 0 | 0 | 0.10 |
| `Task` | 20 | 20 | 0 | 0 | 0 | 0 | 0.21 |
| `TerminalView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.17 |
| `TestResults` | 20 | 20 | 0 | 0 | 0 | 0 | 0.80 |
| `Tool` | 60 | 60 | 78 | 74 | 0 | 0 | 0.78 |
| `WebConsole` | 20 | 20 | 0 | 0 | 0 | 0 | 0.07 |

### rstui-code

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `Diff` | 120 | 120 | 250 | 168 | 0 | 0 | 2.34 |
| `Editor` | 420 | 420 | 0 | 0 | 0 | 0 | 0.50 |
| `LineNumberGutter` | 60 | 60 | 0 | 0 | 0 | 0 | 0.29 |

### rstui-core

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&str` | 3,600 | 36,720 | 0 | 0 | 0 | 0 | 0.02 |
| `Line` | 20 | 20 | 0 | 0 | 0 | 0 | 0.04 |
| `Option` | 20 | 20 | 0 | 0 | 0 | 0 | 0.10 |
| `Span` | 20 | 20 | 0 | 0 | 0 | 0 | 0.03 |
| `String` | 20 | 20 | 0 | 0 | 0 | 0 | 0.08 |
| `Terminal::draw` | 3,500 | 3,500 | 987 | 964 | 0 | 0 | 3.54 |
| `Text` | 20 | 20 | 0 | 0 | 0 | 0 | 0.05 |

### rstui-devtools

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `DevTools` | 100 | 100 | 0 | 0 | 0 | 0 | 6.21 |

### rstui-keymap

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `&ShortcutRecorder` | 60 | 60 | — | 0 | 0 | 0 | 0.09 |

### rstui-kitchen-sink

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `NodeView` | 40 | 40 | 17 | 0 | 0 | 0 | 0.63 |

### rstui-theme

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ThemePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 2.32 |

### rstui-widgets

| Component | Samples | 400×120 | Previous peak | No shared cache | Warm peak | Warm bytes | Warm µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| `Accordion` | 20 | 20 | 0 | 0 | 0 | 0 | 0.65 |
| `AgendaView` | 20 | 20 | 0 | 0 | 0 | 0 | 2.04 |
| `Alert` | 40 | 40 | 0 | 0 | 0 | 0 | 0.92 |
| `Align` | 20 | 20 | 0 | 0 | 0 | 0 | 0.27 |
| `Avatar` | 60 | 60 | 0 | 0 | 0 | 0 | 0.03 |
| `Badge` | 100 | 100 | 0 | 0 | 0 | 0 | 0.08 |
| `BarChart` | 40 | 40 | 0 | 0 | 0 | 0 | 0.53 |
| `Block` | 4,460 | 4,440 | 0 | 0 | 0 | 0 | 0.41 |
| `BoxPlot` | 40 | 40 | 0 | 0 | 0 | 0 | 0.94 |
| `Breadcrumb` | 40 | 40 | 0 | 0 | 0 | 0 | 0.25 |
| `BulletChart` | 40 | 40 | 0 | 0 | 0 | 0 | 2.90 |
| `Button` | 500 | 460 | 0 | 0 | 0 | 0 | 0.07 |
| `Calendar` | 280 | 280 | 0 | 0 | 0 | 0 | 0.67 |
| `CalendarHeatmap` | 40 | 40 | 0 | 0 | 0 | 0 | 0.89 |
| `Candlestick` | 40 | 40 | 0 | 0 | 0 | 0 | 1.20 |
| `Canvas` | 160 | 160 | 4 | 0 | 0 | 0 | 2.71 |
| `Card` | 100 | 100 | 0 | 0 | 0 | 0 | 0.59 |
| `Checkbox` | 100 | 100 | 0 | 0 | 0 | 0 | 0.10 |
| `ColumnMenu` | 40 | 40 | — | 0 | 0 | 0 | 0.58 |
| `Combobox` | 40 | 40 | — | 0 | 0 | 0 | 0.97 |
| `CommandPalette` | 20 | 20 | 0 | 0 | 0 | 0 | 1.33 |
| `DataTable` | 40 | 40 | 0 | 0 | 0 | 0 | 1.05 |
| `DateNavigator` | 20 | 20 | 0 | 0 | 0 | 0 | 0.75 |
| `DatePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 1.24 |
| `DayView` | 20 | 20 | 0 | 0 | 0 | 0 | 2.92 |
| `DescriptionList` | 20 | 20 | 0 | 0 | 0 | 0 | 2.18 |
| `Divider` | 40 | 40 | 0 | 0 | 0 | 0 | 0.11 |
| `DocumentView` | 40 | 40 | — | 0 | 0 | 0 | 0.13 |
| `Drawer` | 20 | 20 | 0 | 0 | 0 | 0 | 0.81 |
| `ErrorSummary` | 40 | 40 | — | 0 | 0 | 0 | 0.20 |
| `EventCard` | 40 | 20 | 0 | 0 | 0 | 0 | 1.19 |
| `EventEditor` | 40 | 20 | 0 | 0 | 0 | 0 | 0.38 |
| `FieldFeedback` | 40 | 40 | — | 0 | 0 | 0 | 0.08 |
| `FlameGraph` | 20 | 20 | 0 | 0 | 0 | 0 | 1.25 |
| `Flow` | 20 | 20 | 0 | 0 | 0 | 0 | 0.32 |
| `Form` | 20 | 20 | 0 | 0 | 0 | 0 | 0.64 |
| `FpsCounter` | 20 | 20 | 0 | 0 | 0 | 0 | 0.10 |
| `Funnel` | 40 | 40 | 0 | 0 | 0 | 0 | 1.50 |
| `Gantt` | 40 | 40 | 0 | 0 | 0 | 0 | 0.89 |
| `Gauge` | 220 | 220 | 0 | 0 | 0 | 0 | 0.23 |
| `Grid` | 20 | 20 | 0 | 0 | 0 | 0 | 0.65 |
| `Heatmap` | 40 | 40 | 0 | 0 | 0 | 0 | 1.81 |
| `HelpOverlay` | 20 | 20 | 0 | 0 | 0 | 0 | 1.31 |
| `Histogram` | 40 | 40 | 0 | 0 | 0 | 0 | 0.73 |
| `Input` | 640 | 640 | 0 | 0 | 0 | 0 | 0.07 |
| `JsonCanvas` | 100 | 60 | 117 | 117 | 0 | 0 | 1.20 |
| `Kbd` | 340 | 340 | 0 | 0 | 0 | 0 | 0.04 |
| `KeymapView` | 20 | 20 | 0 | 0 | 0 | 0 | 2.90 |
| `LineChart` | 20 | 20 | 0 | 0 | 0 | 0 | 2.50 |
| `List` | 120 | 120 | 0 | 0 | 0 | 0 | 0.28 |
| `LogStream` | 20 | 20 | 0 | 0 | 0 | 0 | 3.29 |
| `Markdown` | 500 | 500 | 986 | 964 | 0 | 0 | 0.50 |
| `MaskedInput` | 20 | 20 | 0 | 0 | 0 | 0 | 0.12 |
| `Menu` | 20 | 20 | 0 | 0 | 0 | 0 | 0.78 |
| `Mermaid` | 1,040 | 140 | 99 | 99 | 0 | 0 | 0.83 |
| `Modal` | 140 | 140 | 0 | 0 | 0 | 0 | 0.70 |
| `MonthView` | 20 | 20 | 0 | 0 | 0 | 0 | 1.82 |
| `NumberInput` | 40 | 40 | — | 0 | 0 | 0 | 0.10 |
| `Pagination` | 20 | 20 | 0 | 0 | 0 | 0 | 0.08 |
| `Paragraph` | 920 | 920 | 0 | 0 | 0 | 0 | 0.69 |
| `PieChart` | 40 | 40 | 0 | 0 | 0 | 0 | 3.73 |
| `Popover` | 40 | 40 | 0 | 0 | 0 | 0 | 0.35 |
| `RadarChart` | 20 | 20 | 4 | 0 | 0 | 0 | 11.23 |
| `Radio` | 80 | 80 | 0 | 0 | 0 | 0 | 0.07 |
| `RangeSlider` | 40 | 40 | — | 0 | 0 | 0 | 0.33 |
| `ResourceStatus` | 120 | 120 | — | 0 | 0 | 0 | 0.14 |
| `Sankey` | 20 | 20 | 1 | 0 | 0 | 0 | 4.96 |
| `ScatterPlot` | 40 | 40 | 5 | 0 | 0 | 0 | 3.26 |
| `ScrollView` | 20 | 20 | 0 | 0 | 0 | 0 | 0.95 |
| `Scrollbar` | 60 | 20 | 0 | 0 | 0 | 0 | 0.09 |
| `Select` | 20 | 20 | 0 | 0 | 0 | 0 | 0.55 |
| `Sidebar` | 80 | 80 | 0 | 0 | 0 | 0 | 2.09 |
| `Skeleton` | 40 | 40 | 0 | 0 | 0 | 0 | 0.28 |
| `Slider` | 100 | 100 | 0 | 0 | 0 | 0 | 0.19 |
| `Sparkline` | 40 | 40 | 0 | 0 | 0 | 0 | 0.16 |
| `Spinner` | 180 | 180 | 0 | 0 | 0 | 0 | 0.02 |
| `SplitPane` | 20 | 20 | 0 | 0 | 0 | 0 | 0.60 |
| `StackedBarChart` | 60 | 60 | 0 | 0 | 0 | 0 | 0.83 |
| `StatPanel` | 400 | 400 | 0 | 0 | 0 | 0 | 0.54 |
| `StatusBar` | 20 | 20 | 0 | 0 | 0 | 0 | 0.19 |
| `Stepper` | 20 | 20 | 0 | 0 | 0 | 0 | 0.53 |
| `Structurizr` | 120 | 40 | 345 | 345 | 0 | 0 | 2.05 |
| `Switch` | 100 | 100 | 0 | 0 | 0 | 0 | 0.08 |
| `Table` | 40 | 40 | 0 | 0 | 0 | 0 | 0.58 |
| `Tabs` | 120 | 120 | 0 | 0 | 0 | 0 | 0.25 |
| `TimePicker` | 20 | 20 | 0 | 0 | 0 | 0 | 0.92 |
| `Toast` | 20 | 20 | 0 | 0 | 0 | 0 | 2.35 |
| `Tooltip` | 40 | 40 | 0 | 0 | 0 | 0 | 0.45 |
| `TraceWaterfall` | 20 | 20 | 0 | 0 | 0 | 0 | 2.02 |
| `Tree` | 20 | 20 | 0 | 0 | 0 | 0 | 0.70 |
| `Treemap` | 20 | 20 | 0 | 0 | 0 | 0 | 1.05 |
| `ViolinChart` | 40 | 40 | 0 | 0 | 0 | 0 | 1.20 |
| `VirtualGrid` | 40 | 40 | — | 0 | 0 | 0 | 2.99 |
| `VirtualList` | 40 | 40 | — | 0 | 0 | 0 | 0.91 |
| `VirtualTable` | 40 | 40 | — | 0 | 0 | 0 | 4.97 |
| `Waterfall` | 40 | 40 | 0 | 0 | 0 | 0 | 0.85 |
| `WeekView` | 20 | 20 | 0 | 0 | 0 | 0 | 4.23 |
| `WhichKey` | 20 | 20 | 0 | 0 | 0 | 0 | 1.13 |
| `YearView` | 20 | 20 | 0 | 0 | 0 | 0 | 8.90 |
