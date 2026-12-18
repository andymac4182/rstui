# Widget allocation audit

On the Apple M1 Pro, **118 of 132** widget implementations used **zero
allocation calls and zero growth bytes** in the measured render bodies,
up from **59** before the widget pass. A total of 18,140 widget invocations
were measured. All 132 implementations were exercised. No measured widget
or terminal draw exceeded 1 ms in this run. Scheduler stalls can change
the timing results.

The same 163 terminal draws per repetition averaged **426.52 → 37.12**
heap calls (11.5× fewer) and **43,837 → 11,750** allocated bytes (3.7× fewer).
The most expensive individual case, `markdown_demo`, fell from 62,374 to
986 calls per Markdown render. Empty diagram rows are now cropped before
building styled text. These figures cover the example workloads, including
fresh input and cold layout. See [full-screen benchmarks](benchmarking.md#frame-budgets)
for complete timed applications and instructions per frame.

## Reproduce

```sh
cargo fetch --locked
python3 scripts/components/run.py --check
```

The driver makes a temporary source copy under `target/components`,
inserts measurement scopes at `Widget::render` and `Terminal::draw`,
and builds an offline release binary. It runs the repository's headless
demos and a [supplement](../scripts/components/fixtures.rs) for components
without standalone examples. A missing widget or mismatched instrumentation
fails the run. Each of 103 fixtures warms once, then runs 20 times at its
own geometry with its existing assertions. The profile excludes any code
outside those scopes. In particular, a constructor can allocate before
`render`. The terminal scope includes construction inside the view.
Nested widget calls count toward their parent, so do not add widget rows.

The [budgets](../scripts/components/budgets.csv) limit the worst number
of successful allocations per draw for each component. A zero budget
also rejects buffer growth. `target/components.csv` records per-fixture
totals, time above 1 ms, and calls and bytes excluding child widgets.
The probe uses the same allocator semantics as the frame tests.
Elapsed times include nested instrumentation and have no CI threshold.
The pre-pass figures use ten repetitions of the same fixture set after
the initial frame optimizations. They are an intermediate baseline.
Some nested invocation counts changed as widgets began borrowing labels
and drawing spans directly. The separate full-screen comparison uses
the original repository revision.

## Remaining allocations

| Components | Source of cost | Reuse strategy |
|---|---|---|
| `Structurizr`, `Mermaid`, `JsonCanvas`, `Diagram` | New source is parsed, laid out and rasterized. | Keep opaque panels in a caller-owned `WidgetCache`. Invalidate on source, view or theme changes. |
| `Markdown`, `Diff` | New document, layout width, or style options require owned lines. | Use `MarkdownCache` and `DiffCache`. Read `line_count` or `row_count` and render directly. `lines` produces an owned copy. |
| `Message`, `Conversation`, `Tool` | Multipart messages, streaming Markdown, and expanded JSON cards build content and parse it. | Use `ConversationCache::sync_rows` for completed messages. Retain an opaque tool card only while the content and visual state are unchanged. |
| `Canvas`, `ScatterPlot`, `RadarChart`, `Sankey` | Pixel grids, layers and labels for a fresh raster. | Cache static plots by data revision, bounds, marker and theme. Changing plots still need scratch storage. |
| `NodeView` | The sample projects a declarative tree with a fresh hit map. | Keep the projected nodes and hit map in the host when the document is unchanged. |

The [prepared checks](../scripts/components/prepared.rs) compare complete
cell buffers, including colours and modifiers, against independent direct
renders at 284×92. They enforce zero post-warmup allocation calls and bytes
on Mermaid, Structurizr and JSON Canvas replay, moving Markdown and diff
viewports, and repeated transcript sync and scroll. The transcript uses
stable completed IDs and a short plain streaming tail. `sync_rows` stores
a copy of completed parts and formatted rows, so bound the transcript.
Use `sync` to retain just the heights. New entries, resizes, edits, cache
misses, long formatted strings, and large scratch inputs can still allocate.

## Per-widget measurements

Calls and bytes are inclusive means per render. Peak is the maximum number
of calls in one render. Time is the current inclusive mean in microseconds.
A zero applies only to the exercised inputs. For example, a short inline
label can exceed its storage on a different input.

### rstui-ai

| Widget | Samples | Calls before | Calls now | Peak | Bytes now | µs now |
|---|---:|---:|---:|---:|---:|---:|
| `AgentCard` | 20 | 8.00 | 0 | 0 | 0 | 2.84 |
| `Artifact` | 100 | 0 | 0 | 0 | 0 | 0.66 |
| `ChainOfThought` | 20 | 3.00 | 0 | 0 | 0 | 0.20 |
| `Checkpoint` | 20 | 0 | 0 | 0 | 0 | 0.48 |
| `Commit` | 20 | 5.00 | 0 | 0 | 0 | 2.10 |
| `Confirmation` | 140 | 1.00 | 0 | 0 | 0 | 0.16 |
| `ContextMeter` | 140 | 1.00 | 0 | 0 | 0 | 0.23 |
| `Conversation` | 340 | 108.41 | 35.65 | 90 | 5,720 | 3.53 |
| `Diagram` | 80 | 72.25 | 72.25 | 90 | 12,710 | 6.15 |
| `EnvVars` | 20 | 6.00 | 0 | 0 | 0 | 0.48 |
| `FileTree` | 20 | 5.00 | 0 | 0 | 0 | 0.94 |
| `InlineCitation` | 20 | 1.00 | 0 | 0 | 0 | 0.55 |
| `InlineCitationCard` | 20 | 0 | 0 | 0 | 0 | 1.30 |
| `Message` | 480 | 27.00 | 12.62 | 33 | 2,026 | 1.32 |
| `MessageBranch` | 20 | 2.00 | 0 | 0 | 0 | 0.24 |
| `ModelSelector` | 20 | 7.00 | 0 | 0 | 0 | 1.67 |
| `PackageInfo` | 20 | 3.00 | 0 | 0 | 0 | 1.36 |
| `Plan` | 20 | 9.00 | 0 | 0 | 0 | 1.73 |
| `PromptInput` | 340 | 2.53 | 0 | 0 | 0 | 0.66 |
| `Reasoning` | 20 | 23.00 | 0 | 0 | 0 | 1.04 |
| `SchemaView` | 20 | 3.00 | 0 | 0 | 0 | 0.69 |
| `Shimmer` | 140 | 0 | 0 | 0 | 0 | 0.09 |
| `Snippet` | 140 | 0 | 0 | 0 | 0 | 0.09 |
| `Sources` | 140 | 1.00 | 0 | 0 | 0 | 0.14 |
| `StackTrace` | 20 | 4.00 | 0 | 0 | 0 | 0.77 |
| `StreamMarkdown` | 20 | 31.00 | 0 | 0 | 0 | 1.28 |
| `Suggestions` | 20 | 1.00 | 0 | 0 | 0 | 0.22 |
| `Task` | 20 | 7.00 | 0 | 0 | 0 | 0.62 |
| `TerminalView` | 20 | 1.00 | 0 | 0 | 0 | 0.48 |
| `TestResults` | 20 | 4.00 | 0 | 0 | 0 | 2.29 |
| `Tool` | 60 | 34.33 | 26.00 | 78 | 2,469 | 3.09 |
| `WebConsole` | 20 | 0 | 0 | 0 | 0 | 0.37 |

### rstui-code

| Widget | Samples | Calls before | Calls now | Peak | Bytes now | µs now |
|---|---:|---:|---:|---:|---:|---:|
| `Diff` | 120 | 153.50 | 153.50 | 250 | 12,215 | 16.59 |
| `Editor` | 420 | 3.33 | 0 | 0 | 0 | 0.43 |
| `LineNumberGutter` | 60 | 0 | 0 | 0 | 0 | 0.38 |

### rstui-core

| Widget | Samples | Calls before | Calls now | Peak | Bytes now | µs now |
|---|---:|---:|---:|---:|---:|---:|
| `&str` | 940 | 0 | 0 | 0 | 0 | 0.03 |
| `Line` | 160 | 0 | 0 | 0 | 0 | 0.11 |
| `Option` | 20 | 0 | 0 | 0 | 0 | 0.25 |
| `Span` | 20 | 1.00 | 0 | 0 | 0 | 0.45 |
| `String` | 20 | 0 | 0 | 0 | 0 | 0.08 |
| `Text` | 40 | 0 | 0 | 0 | 0 | 0.53 |

### rstui-devtools

| Widget | Samples | Calls before | Calls now | Peak | Bytes now | µs now |
|---|---:|---:|---:|---:|---:|---:|
| `DevTools` | 100 | 37.20 | 0 | 0 | 0 | 5.57 |

### rstui-kitchen-sink

| Widget | Samples | Calls before | Calls now | Peak | Bytes now | µs now |
|---|---:|---:|---:|---:|---:|---:|
| `NodeView` | 40 | 17.00 | 17.00 | 17 | 611 | 2.67 |

### rstui-theme

| Widget | Samples | Calls before | Calls now | Peak | Bytes now | µs now |
|---|---:|---:|---:|---:|---:|---:|
| `ThemePicker` | 20 | 145.00 | 0 | 0 | 0 | 1.42 |

### rstui-widgets

| Widget | Samples | Calls before | Calls now | Peak | Bytes now | µs now |
|---|---:|---:|---:|---:|---:|---:|
| `Accordion` | 20 | 1.00 | 0 | 0 | 0 | 0.60 |
| `AgendaView` | 20 | 25.00 | 0 | 0 | 0 | 2.17 |
| `Alert` | 40 | 0 | 0 | 0 | 0 | 0.90 |
| `Align` | 20 | 0 | 0 | 0 | 0 | 0.29 |
| `Avatar` | 60 | 0 | 0 | 0 | 0 | 0.03 |
| `Badge` | 100 | 0 | 0 | 0 | 0 | 0.10 |
| `BarChart` | 40 | 0 | 0 | 0 | 0 | 0.67 |
| `Block` | 4,300 | 0 | 0 | 0 | 0 | 0.40 |
| `BoxPlot` | 40 | 0 | 0 | 0 | 0 | 1.04 |
| `Breadcrumb` | 40 | 0 | 0 | 0 | 0 | 0.22 |
| `BulletChart` | 40 | 0 | 0 | 0 | 0 | 2.92 |
| `Button` | 500 | 0 | 0 | 0 | 0 | 0.07 |
| `Calendar` | 280 | 1.00 | 0 | 0 | 0 | 0.66 |
| `CalendarHeatmap` | 40 | 0 | 0 | 0 | 0 | 0.99 |
| `Candlestick` | 40 | 3.00 | 0 | 0 | 0 | 1.39 |
| `Canvas` | 160 | 4.25 | 2.38 | 4 | 19,902 | 6.99 |
| `Card` | 100 | 0 | 0 | 0 | 0 | 0.66 |
| `Checkbox` | 80 | 0 | 0 | 0 | 0 | 0.10 |
| `CommandPalette` | 20 | 5.00 | 0 | 0 | 0 | 1.14 |
| `DataTable` | 40 | 3.00 | 0 | 0 | 0 | 0.89 |
| `DateNavigator` | 20 | 4.00 | 0 | 0 | 0 | 0.41 |
| `DatePicker` | 20 | 2.00 | 0 | 0 | 0 | 1.11 |
| `DayView` | 20 | 16.00 | 0 | 0 | 0 | 2.55 |
| `DescriptionList` | 20 | 3.00 | 0 | 0 | 0 | 2.33 |
| `Divider` | 40 | 0 | 0 | 0 | 0 | 0.10 |
| `Drawer` | 20 | 0 | 0 | 0 | 0 | 0.63 |
| `EventCard` | 40 | 8.00 | 0 | 0 | 0 | 1.01 |
| `EventEditor` | 40 | 3.00 | 0 | 0 | 0 | 0.35 |
| `FlameGraph` | 20 | 0 | 0 | 0 | 0 | 1.21 |
| `Flow` | 20 | 1.00 | 0 | 0 | 0 | 0.34 |
| `Form` | 20 | 2.00 | 0 | 0 | 0 | 0.62 |
| `FpsCounter` | 20 | 2.00 | 0 | 0 | 0 | 0.09 |
| `Funnel` | 40 | 6.00 | 0 | 0 | 0 | 1.49 |
| `Gantt` | 40 | 0 | 0 | 0 | 0 | 0.97 |
| `Gauge` | 220 | 0 | 0 | 0 | 0 | 0.23 |
| `Grid` | 20 | 0 | 0 | 0 | 0 | 0.44 |
| `Heatmap` | 40 | 0 | 0 | 0 | 0 | 1.63 |
| `HelpOverlay` | 20 | 4.00 | 0 | 0 | 0 | 1.14 |
| `Histogram` | 40 | 2.00 | 0 | 0 | 0 | 0.71 |
| `Input` | 560 | 0 | 0 | 0 | 0 | 0.05 |
| `JsonCanvas` | 100 | 99.40 | 99.40 | 117 | 24,398 | 9.92 |
| `Kbd` | 340 | 0 | 0 | 0 | 0 | 0.04 |
| `KeymapView` | 20 | 6.00 | 0 | 0 | 0 | 2.31 |
| `LineChart` | 20 | 10.00 | 0 | 0 | 0 | 3.07 |
| `List` | 360 | 0 | 0 | 0 | 0 | 0.47 |
| `LogStream` | 20 | 0 | 0 | 0 | 0 | 2.98 |
| `Markdown` | 580 | 1,998.91 | 71.83 | 986 | 46,605 | 10.26 |
| `MaskedInput` | 20 | 0 | 0 | 0 | 0 | 0.10 |
| `Menu` | 20 | 12.00 | 0 | 0 | 0 | 0.73 |
| `Mermaid` | 1,060 | 37.19 | 37.19 | 99 | 11,519 | 5.12 |
| `Modal` | 140 | 0 | 0 | 0 | 0 | 0.67 |
| `MonthView` | 20 | 16.00 | 0 | 0 | 0 | 1.95 |
| `Pagination` | 20 | 1.00 | 0 | 0 | 0 | 0.06 |
| `Paragraph` | 1,700 | 0 | 0 | 0 | 0 | 0.47 |
| `PieChart` | 40 | 3.00 | 0 | 0 | 0 | 3.62 |
| `Popover` | 40 | 0 | 0 | 0 | 0 | 0.30 |
| `RadarChart` | 20 | 5.00 | 4.00 | 4 | 84,640 | 30.69 |
| `Radio` | 80 | 0 | 0 | 0 | 0 | 0.07 |
| `Sankey` | 20 | 11.00 | 1.00 | 1 | 4,992 | 5.09 |
| `ScatterPlot` | 40 | 15.00 | 4.50 | 5 | 25,792 | 8.58 |
| `ScrollView` | 20 | 0 | 0 | 0 | 0 | 0.96 |
| `Scrollbar` | 60 | 0 | 0 | 0 | 0 | 0.10 |
| `Select` | 20 | 0 | 0 | 0 | 0 | 0.65 |
| `Sidebar` | 80 | 0 | 0 | 0 | 0 | 1.98 |
| `Skeleton` | 40 | 0 | 0 | 0 | 0 | 0.29 |
| `Slider` | 100 | 0 | 0 | 0 | 0 | 0.20 |
| `Sparkline` | 40 | 0 | 0 | 0 | 0 | 0.15 |
| `Spinner` | 180 | 0 | 0 | 0 | 0 | 0.02 |
| `SplitPane` | 20 | 0 | 0 | 0 | 0 | 0.63 |
| `StackedBarChart` | 60 | 0 | 0 | 0 | 0 | 0.96 |
| `StatPanel` | 400 | 0 | 0 | 0 | 0 | 0.52 |
| `StatusBar` | 20 | 0 | 0 | 0 | 0 | 0.59 |
| `Stepper` | 20 | 0 | 0 | 0 | 0 | 0.57 |
| `Structurizr` | 140 | 254.43 | 254.43 | 345 | 51,924 | 26.21 |
| `Switch` | 100 | 0 | 0 | 0 | 0 | 0.10 |
| `Table` | 40 | 1.00 | 0 | 0 | 0 | 0.75 |
| `Tabs` | 120 | 0 | 0 | 0 | 0 | 0.23 |
| `TimePicker` | 20 | 41.00 | 0 | 0 | 0 | 0.89 |
| `Toast` | 20 | 14.00 | 0 | 0 | 0 | 2.28 |
| `Tooltip` | 40 | 0 | 0 | 0 | 0 | 0.47 |
| `TraceWaterfall` | 20 | 10.00 | 0 | 0 | 0 | 1.73 |
| `Tree` | 20 | 0 | 0 | 0 | 0 | 0.89 |
| `Treemap` | 20 | 9.00 | 0 | 0 | 0 | 0.99 |
| `ViolinChart` | 40 | 0 | 0 | 0 | 0 | 1.44 |
| `Waterfall` | 40 | 1.00 | 0 | 0 | 0 | 1.06 |
| `WeekView` | 20 | 23.00 | 0 | 0 | 0 | 4.59 |
| `WhichKey` | 20 | 17.00 | 0 | 0 | 0 | 1.27 |
| `YearView` | 20 | 14.00 | 0 | 0 | 0 | 8.93 |
