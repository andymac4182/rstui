# TanStack coverage and missing terminal widgets

## What ships in this branch

Start with the [application guide](building-apps.md) for runnable examples.
The original research below compares the earlier revision with TanStack.
This table maps the proposed work to the APIs added since that review.

| Area | Available in rstui | Still application-specific or future work |
|---|---|---|
| Virtual and chat | [VirtualList, VirtualGrid and VirtualMasonry](widgets/overlays-and-control.md#virtuallist) support measured, pinned, reversed and multi-lane layouts. [MessageFeed and ChannelList](building-apps.md#keep-a-reader-anchored) add automatic wrapping, bounded two-ended history, unread dividers and room badges. The [AI transcript](agent-ui.md#scroll-a-prepared-conversation-or-tool-result) indexes prepared turns and supports scrollable message and tool detail panes. | Delivery, retention, unread and backpressure policy |
| Tables | [Ordered windows](building-apps.md#filter-a-sorted-event-log) bound table queries and facet counts. [RowRanges](building-apps.md#select-large-runs-of-records) marks large result sets without storing individual IDs. [`VirtualTable`, `TableModel` and `ColumnMenu`](../crates/rstui-widgets/src/virtual_table/mod.rs) support borrowed cells, stable IDs, projection, pins, ranges, TSV and paging. [`Columns`](../crates/rstui-widgets/src/virtual_table/columns.rs) controls visibility, sizing and order. [Grouped totals and saved settings](building-apps.md#group-and-save-a-table) support nested summaries. [Spanning headers, footers, merged cells, scoped selection](widgets/forms-and-data.md#merged-cells-and-editing) and [validated TSV paste and editing](building-apps.md#edit-and-paste-cells) use that same projection. [FilterBar and FacetMenu](building-apps.md#filter-and-rank-results) show ranked searches, self-excluding counts and editable group and sort priority. [TableTree](widgets/forms-and-data.md#child-rows-and-details) and [PageControls](building-apps.md#page-local-and-remote-results) support expandable records, detail rows and unknown totals. | Server queries, cursor format and app-specific validators |
| Input and forms | [DateRangePicker](widgets/forms-and-data.md#daterangepicker) combines date and time endpoints with preview and rollback. [`ComboState`](../crates/rstui-widgets/src/combobox.rs) supports multiselect and mixed checkboxes. [`FormState`](../crates/rstui-widgets/src/form_state.rs) tracks reorderable fields, async validation and submission. [Number](../crates/rstui-widgets/src/number_input.rs) and [range](../crates/rstui-widgets/src/range_slider.rs) inputs are available. [Linked validation and remote choices](building-apps.md#schedule-dependent-field-checks) support debounced checks, cancellation, repeatable groups and off-page tags. Ranges accept labeled ticks, colored segments and crossing policies. [GeneratedForm](building-apps.md#generate-a-settings-wizard) combines typed field rules, async validation and wizard navigation. [Conditional fields](widgets/forms-and-data.md#conditional-fields) switch branches and skip entire steps. [RepeatableForm](building-apps.md#edit-a-list-of-records) keeps validation, reorder and save state per record. [JsonForm](building-apps.md#build-a-form-from-json-schema) builds nested controls from JSON Schema, validates multi-selection limits and serializes borrowed answers. [Questionnaire](../crates/rstui/examples/questionnaire.rs) saves and restores them with JSON or SQLite. | Domain-specific validation and schema extensions |
| Documents and hotkeys | [`MarkdownDocument`](../crates/rstui-widgets/src/markdown/document.rs) indexes headings, links, source ranges and rows. [DocumentOutline, TextMarks and ReadingSession](building-apps.md#navigate-and-save-markdown) support annotation overlays, return history, resize and JSON snapshots. [DiagramView](widgets/rich-rendering.md#diagramview) supports panning, linked nodes and clipped selection. [DiffView](widgets/code.md#diffview) indexes files, hunks and old and new line targets. [Documentation extensions](building-apps.md#group-examples-and-navigate-footnotes) add footnotes, callouts, tasks, frontmatter, strike and grouped examples. [CodeBlock](building-apps.md#review-source-with-semantic-highlighting) supports semantic colors, embedded languages, focus, marks and copy actions. [`KeySequence`](../crates/rstui-keymap/src/sequence.rs) and [`ShortcutRecorder`](../crates/rstui-keymap/src/recorder.rs) support rebinding. [ShortcutPreferences](building-apps.md#edit-and-persist-shortcuts) adds context-specific overrides, alternatives, release-aware hints and saved configurations. [Indexed dispatch](keymaps.md#large-profiles) supports large command sets. | Selecting a clipboard provider and determining terminal key support |
| Query | [`ResourceCache`](../crates/rstui-data/src/resource.rs) handles freshness, cancellation, deduplication, retries and optimistic updates. [`PageLoader`](../crates/rstui-data/src/page_loader.rs) owns bounded bidirectional requests. [`ResourceStatus`](../crates/rstui-widgets/src/resource_status.rs) distinguishes partial failure from a cold load. [`QueryObserver` and the inbox inspector](building-apps.md#follow-a-resource-while-its-screen-is-active) cover polling, focus, reconnect and cache diagnostics. [PrefetchQueue](building-apps.md#limit-work-during-fast-scrolling) bounds read-ahead work. [QueryGraph and ResourceView](building-apps.md#load-related-data-in-parallel) coordinate dependent loads and retries. [Reachability](building-apps.md#detect-service-availability) detects failed connections, backs off and limits recovery attempts. [Scoped snapshots](building-apps.md#reopen-a-query-cache) keep freshness across restarts and serialize committed values by reference. [Indexed eviction](building-apps.md#limit-cache-growth) protects in-flight work and bounds replacement cost. | Service-specific probe selection, credentials and idempotency |
| DB and Store | [Incremental filtering and sorting](building-apps.md#keep-a-sorted-view-current), [`Store` and `Selector`](../crates/rstui-data/src/store.rs), [`Feed`](../crates/rstui-data/src/feed.rs), [one-to-many keyed joins](building-apps.md#join-records-by-key) and [`DurableOutbox`](building-apps.md#save-and-replay-offline-edits) handle local changes, derived values and offline replay. [Transactions and incremental totals](building-apps.md#apply-a-transaction-and-update-grouped-totals) support validated edits, lazy chained joins and filtered groups. [Subscriptions](building-apps.md#subscribe-to-several-sources) coalesce changes across several sources. [SyncQueue and SyncStatus](building-apps.md#inspect-offline-delivery-and-conflicts) handle offline checkpoints, retry timers, conflict review and confirmed discard. [Reusable reductions and diagnostics](building-apps.md#reuse-buffers-across-projections) keep values stable through failed updates. | Distributed conflict resolution and sync-provider protocols |
| Persistence and loading | [`Persisted`](../crates/rstui-data/src/persisted.rs) coalesces edits and supports [schema upgrades](building-apps.md#upgrade-existing-data). [JSON](../crates/rstui-data/src/storage.rs), [JSON Lines](../crates/rstui-data/src/json_lines.rs), [HTTP](../crates/rstui-data/src/http.rs), [SQLite](../crates/rstui-data/src/sqlite.rs) and [event history](../crates/rstui-data/src/sqlite/history.rs) supply adapters. [Atomic JSON changes](building-apps.md#apply-a-batch-of-json-changes) include tests, rollback and conditional saves. | Authentication, retention choices and app-specific conversion rules |
| Router and Pacer | [RouteStack, RouteLink, Router and RouteOutlet](building-apps.md#open-a-link-and-guard-navigation) support local links, nested screens, confirmation, redirects, preload tickets and history restoration. [Segmented tabs](widgets/core-set.md#tabs), [debounce, rate limits and batching](../crates/rstui-data/src/schedule.rs), [pooled commands and timers](../crates/rstui-runtime/src/run/pool.rs) and [Pacer](building-apps.md#limit-work-as-input-changes) for keyed queues, cancellation, bounded concurrency, retries and live counters | Route-specific parameter rules, access checks and choice of data to preload |
| Charts | [Plot](widgets/charts.md#plot) shares scales between layers, labels, facets and hit tests. It supports lines, points, signed and percentage stacks, bands, area fills, intervals, rules, error bars and trend lines. JSON and A2UI area charts render actual fills. [Live charts](building-apps.md#link-a-live-chart-and-table) link a virtual table, legend, pinned comparison, crosshair, zoom and brush. Indexed sampling retains per-column extrema. [WaffleChart](widgets/charts.md#wafflechart) and [additional plot marks](widgets/charts.md#swarm-plots-and-vectors) cover shares, variable radii, dodged swarms, ridgelines, segments and arrows. [PolarPlot and Sunburst](widgets/charts.md#polarplot) add radial layers and drill-down. [PlotField and MapProjection](widgets/charts.md#hex-bins-and-density-contours) support hex bins, sampled fields, contours and offline maps. [PlotMesh](widgets/charts.md#nearest-observations-and-triangulation) provides nearest-site lookup, Voronoi borders and Delaunay links. [ForceLayout](widgets/charts.md#network-layouts) arranges pinned and movable nodes. [Pie and donut wedges](widgets/charts.md#piechart), [bar categories](widgets/forms-and-data.md#barchart), [stacked or grouped segments](widgets/charts.md#stackedbarchart), [histogram markers](widgets/observability.md#histogram), [heatmap cells](widgets/observability.md#heatmap), [waterfall steps](widgets/charts.md#waterfall), [treemap tiles](widgets/charts.md#treemap) and [Sankey nodes](widgets/charts.md#sankey) have pointer targets. [Funnel](widgets/charts.md#funnel) provides both orientations, reversed layouts and per-stage hit testing. | Data sources, geographic boundaries and domain-specific interaction policies |
| AI | [RunStatus and MediaCard](widgets/agent-controls.md) handle worker replacement, retry, resume, reconnect, progress and transcript fallbacks. [AgentTree and PendingActions](agent-ui.md#review-several-agents) cover nested workers, history paging, approvals, question forms and sign-in intents. [Agent interfaces](agent-ui.md) include chat controls and [declarative surfaces](agent-ui.md#place-and-scroll-a-surface) with intrinsic sizing, alignment, nested scrolling and pointer targets. [Versioned A2UI activities](agent-ui.md#handle-versioned-a2ui-activities) support multiple surfaces, repeated controls and event replies. [Standard UI](agent-ui.md#render-standard-ui-activities) includes versioned snapshots, deltas, data bindings, rollback and action review. The [optional AG-UI adapter](agent-ui.md#consume-ag-ui-events) covers fragmented streams, tool results, replay and atomic interrupt responses. The [ACP v1 client](acp-client.md#restore-an-acp-session) stages session history and handles changing mode and model options, queued permissions and cancellation. The [ACP v2 preview](acp-client.md#connect-a-tanstack-agent) integrates TanStack AI sessions, tool approvals, form answers and HTTPS link review over stdio. | Provider calls, file access, playback and transport policy |
| Developer tools | [Runtime profiling](devtools.md), a fixed overlay and an [interactive panel workspace](devtools.md#interactive-inspector) with borrowed frame and event histories, stable selection, level and text filters, pause, clear, source links and saved layouts. [Built-in panels](devtools.md#inspect-widgets) show viewport ranges, table stages, validation and cache reuse. [Service panels](devtools.md#inspect-data-services) show route matches, request status, pagination, queue depth, input revisions and sync state. [Binding and agent panels](devtools.md#inspect-bindings-and-workers) cover contexts, active runs and pending requests. | Application-specific panels and source reveal policy |
| Application starters | [19 project templates](building-apps.md#start-a-new-application) include offline storage, queries, schema forms, charts, chat, shortcut recording and replay. Use `cargo xtask new --list` to browse. | Project naming, distribution and service configuration |
| Differential testing | [Harness replay](runtime.md#compare-a-widget-with-a-reference) compares cells, style, cursor, exit and mouse targets on seeded traces. The [virtual list example](../crates/rstui/examples/replay_list.rs) reduces matching failures to short reproductions. | Reference behavior, app-level checks and deterministic effect fixtures |

The goal is a reusable terminal application toolkit. The controls and services
have Rust interfaces. The audit does not claim TanStack API or wire compatibility.
Browser frameworks, package infrastructure and hosted backends are outside this scope.

## Original research

**First priority at the time of the review** was a shared index for variable-height
message feeds, channel pickers, spreadsheets and scrolling documents. Later sections
describe the gaps as they stood at the reviewed commit.

This is a design audit of [rstui 0.0.1](../Cargo.toml) on `perf/1000fps` at
`522a628`, dated 19 December 2026. It covers the 20 entries in the
[TanStack library catalog](https://tanstack.com/libraries) and separately
checks Ranger, the design system and adjacent tools. The comparison uses
public Rust APIs and worked examples. A screen demonstrates feasibility.
A reusable widget also needs a public input, state and interaction contract.

TanStack's [headless model](https://tanstack.com/table/latest/docs/overview)
leaves visual controls to the application. The proposed Rust names describe
terminal controls and APIs, including cases where TanStack itself supplies
only the underlying behavior.
Versions refer to the reviewed documentation, with prerelease projects marked
where listed. This review does not establish wire compatibility or benchmark
the proposed components.

## Suggested implementation order at the time of review

| Priority | Deliver together | First useful test |
|---|---|---|
| P0 | `VirtualAxis`, `VirtualList`, `VirtualGrid` and a feed built on them | Prepend history while a reader is scrolled up. Preserve the same message and intra-message offset. |
| P0 | Borrowed table windows, stable row and column IDs, spreadsheet selection and a column menu | Select a range across a viewport edge, sort, hide a column and verify hit testing. |
| P0 | `Combobox`, multi-select mode, mixed checkbox state and a shared option model | Search 10,000 channels or filter a column without constructing a widget for every option. |
| P1 | Field groups, repeatable fields, validation feedback, range input and the remaining grid controls | Reorder a field array during validation. Return errors to the right item. |
| P1 | Document navigation, annotated code blocks, shortcut recording and resource status | Navigate a long streaming transcript, change shortcuts and recover from a failed page fetch. |
| P2 | Composable chart layers, linked interactions, inspector panels and optional service adapters | Select chart points, locate those rows in a table and inspect only the affected state. |

Jump to [Virtual](#virtual-and-the-chat-workload), [Table](#table),
[Form](#form-and-shared-controls), [Markdown and Highlight](#markdown-and-highlight),
[Hotkeys](#hotkeys), [Charts](#charts), [data and navigation](#data-state-and-navigation),
[AI](#ai), [Devtools and tooling](#devtools-and-the-rest-of-the-stack)
or the [acceptance criteria](#acceptance-criteria-for-new-components).

## Virtual and the chat workload

[TanStack Virtual v3](https://tanstack.com/virtual/latest/docs/api/virtualizer)
supports estimates and measured sizes, stable keys, overscan, custom ranges,
horizontal layout, lanes, scrolling to items and anchoring to either end.
The [chat guide](https://tanstack.com/virtual/latest/docs/chat) gives the
critical behavior for a reader browsing history. Keep the same message on
screen when older posts arrive above it or new posts arrive below it.

| Existing path | Gap and proposed addition |
|---|---|
| [`ScrollState`](../crates/rstui-core/src/scroll.rs) has `usize` offsets, reveal, clamping and tail following. [`ScrollView`](../crates/rstui-widgets/src/scroll_view.rs) clips an already rendered buffer. | `VirtualAxis` maps logical offsets to indices and back. Use arithmetic for fixed sizes and indexed cumulative lengths for variable sizes. Store logical counts independently of `u16` screen coordinates. |
| [`List`](../crates/rstui-widgets/src/list.rs), [`Tree`](../crates/rstui-widgets/src/tree.rs) and `LogStream` support offsets. [`Grid`](../crates/rstui-widgets/src/grid.rs) splits space by constraints. | `VirtualList` yields borrowed item placements. `VirtualGrid` combines two axes. Expose start, center, end and nearest alignment, reverse layout, gaps, padding, overscan, extra sticky ranges and a later multi-lane mode. |
| [`ConversationCache`](../crates/rstui-ai/src/conversation_cache.rs) caches turn heights and can retain prepared rows. [`Conversation::content_rows`](../crates/rstui-ai/src/conversation.rs) saturates at `u16::MAX`. Rendering still walks the prefix to find its first visible message. | Give `Conversation` a measured index and a wide content-length accessor. Reuse this for a general `MessageFeed` with day dividers, unread marker, jump to latest, load older and retry rows. Preserve the top visible key and line offset across prepend, trim and width changes. |
| The [chat example](../crates/rstui-kitchen-sink/examples/chat/main.rs) simulates 10,000 channels, 50,000 messages/s and 64 retained posts per channel. | Extract a `ChannelList` recipe using the same virtual list, search and badge controls. Keep the producer, history limits, unread counts and backpressure policy in the app. Test evenly distributed traffic and one busy channel. |

A caller-owned axis could expose borrowed iteration and a separate update
phase. The reducer records measurements after a data or width change. The
view can use the same placements for drawing and hit testing.

```rust
// Proposed API. Logical distances are measured in terminal cells.
trait VirtualAxis {
    type Placement;
    type Align;

    fn measure(&mut self, index: usize, length: usize);
    fn visible(&self, offset: usize, extent: usize, overscan: usize)
        -> impl Iterator<Item = Self::Placement> + '_;
    fn offset_for(&self, index: usize, align: Self::Align, extent: usize) -> usize;
    fn item_at(&self, logical_offset: usize) -> Option<usize>;
}
```

Aim for constant-time fixed-size lookup and logarithmic measured lookup plus
work proportional to visible items. A prefix-sum tree handles point updates.
For frequent prepends, index blocks of items so prepending a page avoids
renumbering the entire history. If the anchor was evicted, choose the nearest
surviving item. Follow new posts only when already following.

## Table

Use [`DataTable`](../crates/rstui-widgets/src/data_table.rs) for interactive
work and keep [`Table`](../crates/rstui-widgets/src/table.rs) lightweight,
as specified by [ADR 0014](adr/0014-comprehensive-interactive-datatable.md).
The [v9 feature list](https://tanstack.com/table/latest/docs/guide/features)
has 17 opt-in features. The following rows group related features and add the
core header and row model. The actual `sort_keys` and `reorder_column` methods
supersede part of the module's original deferred-work note.

| Capability | rstui today | What to add |
|---|---|---|
| Row sorting | `DataTableState::set_sort_keys` and `push_sort` apply stable multi-key text ordering. `config` shows sort and group controls. | Typed values, numeric and date ordering, custom comparators, explicit missing-value order and clearable priority indicators. |
| Global filtering, column filtering, faceting | `set_filter` matches a case-insensitive substring across cells. | `FilterBar` with removable predicates, `FacetMenu` with counts, distinct values, range endpoints, null handling and optional [fuzzy ranking](https://tanstack.com/table/latest/docs/framework/react/guide/fuzzy-filtering). Compute counts with that facet's own filter removed. |
| Column grouping, row aggregation and expansion | One group key, count, ordering and collapse. `Tree` can show a separately flattened hierarchy. | Nested group paths, aggregates, subtotals, expandable child rows and detail panes. Add a group-by strip to the configuration panel, with keyboard reordering. |
| Column ordering, sizing and resizing | `DataColumn::width`, `DataRow::move_cell`, `reorder_column` and horizontal scrolling. | A column order vector over stable IDs, min/max constraints, resize handles, keyboard nudge, auto-fit and reset. Reordering should leave source records in place. |
| Column visibility, column pinning and row pinning | Header stays above the scrolling body. Offset and layout exist. | `ColumnMenu` for visibility, order and pinning. Keep top/bottom rows and left/right columns visible and clip the center pane independently. |
| Row selection and cell selection | One selected visual row. `cell_rect` and `hit` expose coordinates. Text, checkbox, switch and select editors already exist. | Keyed multi-row selection, inclusive cell ranges, an anchor and active cell, shift extension, a mixed-state gutter, and explicit select-all scope for page or result. Preserve selections by ID through reordering. |
| Cell spanning and header groups | One header band and single-cell geometry. | [Header groups](https://tanstack.com/table/latest/docs/guide/header-groups), footers and row/column spans. Every covered cell must hit the same owner. Define clipping at frozen boundaries. |
| Row pagination | [`Pagination`](../crates/rstui-widgets/src/pagination.rs) draws page controls. The app supplies its own page. | `PageState` with size, index, count or unknown total, next/previous availability and a page-size selector. Accept cursor-backed windows for remote data. |

**Data path.** `project` and `project_source` build a `Vec<VisualRow>`.
[`ProjectionCache`](../crates/rstui-widgets/src/projection_cache.rs) can
reuse the slice projection and requires invalidation on in-place edits.
The [million-row demo](../crates/rstui-kitchen-sink/src/screens/big_grid.rs)
uses `RowSource`, but `materialize_window` still constructs owned cells and
`DataTable::geometry` computes every column. Add a borrowed `CellSource`
interface for visible cells and an explicit data revision for cached stages.
Reuse buffers when reprojecting. An identity projection can map indices
directly.

Expose a local pipeline for filter, group, order, expand and page. Also
accept preprocessed server windows with the corresponding controls owned by
the app. [TanStack's processing guide](https://tanstack.com/table/latest/docs/guide/client-side-vs-server-side)
explains the correctness trap here. Sorting only the loaded page cannot
produce a globally sorted result. Test a changing 1,000,000 × 100 source,
a much wider source and a sparse remote page with an unknown total.

## Form and shared controls

[TanStack Form v1](https://tanstack.com/form/latest) manages values,
metadata and submission. [`Form::layout` and `FormField::help`](../crates/rstui-widgets/src/form.rs)
already place controls and feedback. [The forms screen](../crates/rstui-kitchen-sink/src/screens/forms.rs)
shows app-owned state. Keep the control layout independent of validation.

| Missing reusable behavior | Proposed controls and state |
|---|---|
| Searchable, optionally asynchronous single and multiple selection | Share a keyed option list between `Combobox` and `MultiSelect`. Support highlighted vs committed values, typeahead, clear, removable selections, disabled items, pending and empty results. [`Select`](../crates/rstui-widgets/src/select.rs) is single-choice. [`ModelSelector`](../crates/rstui-ai/src/model_selector.rs) specializes search for models. [JSON MultiSelect](../crates/rstui-jsonui/src/jsonrender/components.rs) renders buttons. |
| Field state and [validation](https://tanstack.com/form/latest/docs/framework/react/guides/validation) | `FormState` and `FieldMeta` track touched, dirty, validating, errors and submit status. Add `FieldFeedback` and a focusable `ErrorSummary`. Support change, blur, submit, synchronous rules, delayed async checks, server errors, reset and retry. Tag responses with the field's revision. |
| [Field arrays](https://tanstack.com/form/latest/docs/framework/react/guides/arrays) and [linked fields](https://tanstack.com/form/latest/docs/framework/react/guides/linked-fields) | `FieldGroup` and `RepeatableField` compose existing controls. Use stable item IDs through insert, move and delete. Keep cross-field dependencies and derived submit eligibility in the reducer. Compose wizard navigation from `Stepper` and `FocusRing`. |
| Numeric or set-valued filters | Extend [`Checkbox`](../crates/rstui-widgets/src/checkbox.rs) with mixed state. Add `NumberInput` over `TextEdit` for temporary invalid input and explicit commit. Combine existing date/time pickers for range endpoints. |
| Multi-handle ranges | [TanStack Ranger](https://github.com/TanStack/ranger) is a related public project outside the 20-entry catalog. [`Slider::range`](../crates/rstui-widgets/src/slider.rs) sets the bounds of one value. A `RangeSlider` needs separately focusable handles, custom ticks and steps, segment styling and a crossing policy. |

These controls are recommended for TUI applications. TanStack Form lets users
supply their own controls. Test duplicate labels, stale responses arriving out
of order, focus after deletion, min equal to max, coincident handles and
keyboard-only operation.

## Markdown and Highlight

The [Markdown syntax profile](https://tanstack.com/markdown/latest/docs/core-concepts/syntax-profile),
[documentation extensions](https://tanstack.com/markdown/latest/docs/guides/docs-preset)
and [streaming mode](https://tanstack.com/markdown/latest/docs/guides/ai-streaming)
make useful acceptance fixtures. The two parsers intentionally support different
subsets, so compare features and output expectations individually.

| Existing path | Proposed addition |
|---|---|
| [`Markdown`](../crates/rstui-widgets/src/markdown.rs) renders headings, tables, nested lists, quotes, links, images as alt text and code. It exposes link regions and focus. Its block parser is private. [`Outline`](../crates/rstui-code/src/outline.rs) can scan Markdown headings. | Expose an optional `MarkdownDocument` with stable duplicate-safe heading IDs, source ranges, a serializable representation and a width-specific line index. Compose `DocumentOutline` from `Tree` and add anchor navigation, footnote jumps and return history. |
| [`MarkdownCache`](../crates/rstui-widgets/src/markdown_cache.rs) supports repeated views. [`StreamMarkdownState`](../crates/rstui-ai/src/stream_markdown.rs) repairs incomplete input and caches blocks. | Add explicit frontmatter, task items, strikethrough, footnotes, callouts and grouped examples. Reuse `Alert`, `Checkbox` and `Tabs`. Keep parsing, reflow and streaming updates out of the scroll loop. Test partial fences, a link target completed later, duplicate headings and width changes. |
| Markdown fences have generic coloring. [`rstui-code`](../crates/rstui-code/src/lib.rs) has `Language`, `SyntaxStyles`, `Analyzer`, `Editor`, `Diff` and `LineNumberGutter`. The widget crate supplies [`Extmark`](../crates/rstui-widgets/src/extmark.rs). | For [Highlight](https://tanstack.com/highlight/latest/docs/overview), add a read-only `CodeBlock` with language and file metadata, embedded-language spans, line and character annotations, focus ranges and copy intent. Accept prepared semantic spans and map them to the active theme. Keep Tree-sitter optional for this use, following [ADR 0024](adr/0024-code-widget-crate-and-treesitter-exemption.md). |

## Hotkeys

[Hotkeys 1.0](https://tanstack.com/blog/announcing-tanstack-hotkeys-v1)
covers scope, rebinding, recording, sequences, conflicts and held-key hints.
[`rstui-keymap`](../crates/rstui-keymap/src/lib.rs) already has named
actions, `Capture::Text`, layered contexts, OS-aware labels, overrides,
conflicts, `Trigger::Key` and a two-chord `Trigger::Chain`.
`Kbd`, `WhichKey`, `KeymapView`, `CommandPalette` and `HelpOverlay` provide
the visual pieces. The [kitchen sink](../crates/rstui-kitchen-sink/src/lib.rs)
already captures a replacement binding.

Extract a reusable `ShortcutRecorder` showing the pending sequence,
conflicting bindings and clear, cancel and accept actions. Extend the matcher
with longer sequences, timeout rules and scope-aware prefix conflicts.
Track pressed keys only with reliable repeat and release events, clear
state on focus loss and offer a chord alternative when the terminal swallows
macOS shortcuts. See the [Crossterm keyboard configuration](../crates/rstui-crossterm/src/lifecycle.rs)
and [context rules](adr/0020-keymap-contexts.md).

## Charts

[Charts 1.0](https://tanstack.com/blog/tanstack-charts-1-0) composes data
layers with shared scales and interaction. Map the [mark and interaction reference](https://tanstack.com/charts/latest/docs/reference/index)
to the [existing chart family](widgets/charts.md) before adding standalone chart
types. Many [gallery examples](https://tanstack.com/charts/latest) can be
built from the same few layers.

| Family | Reuse | Missing rendering or interaction |
|---|---|---|
| Cartesian and statistical | `LineChart`, `ScatterPlot`, `BarChart`, [`StackedBarChart` with `StackMode::Grouped`](../crates/rstui-widgets/src/stacked_bar_chart.rs), `Histogram`, `BoxPlot`, `ViolinChart`, `Heatmap` and `Candlestick` | Filled and stacked areas, difference bands, interval and error bars, regression overlays, variable-radius points, dodge and swarm layouts, ridgelines and waffle marks. [`ChartKind::Area`](../crates/rstui-jsonui/src/tree.rs) currently uses the line renderer. |
| Hierarchy, polar and spatial | `Treemap`, `Sankey`, `PieChart::donut`, `RadarChart` and [`Canvas`](../crates/rstui-widgets/src/canvas.rs) | Sunburst, general radial axes and marks, force layouts, arrows and vectors, hex bins, density contours, Voronoi and Delaunay geometry, and projected maps. Treat maps and continuous geometry as optional, with textual alternatives at small sizes. |
| Composition | `Canvas` layers, `Grid`, chart-specific bounds and legends | `Plot` with shared linear, log, time, category and color scales. Add reusable axes, rules, text, annotations, facets, layered views and insets. Keep binning, aggregation and downsampling in prepared data. |
| Interaction | `Tooltip`, `RangeSlider` as proposed above, `DataTable` | Interactive `Legend`, nearest-point lookup, keyboard cursor, crosshair, pinned or grouped tooltip, range brush, zoom, pan and linked selections by ID. Test a live series while the user is inspecting historical data. |

Start with an area and line overlay, a linked table and one keyboard-driven
brush. Reduce dense series to visible columns while preserving extrema.
Only add motion where it conveys a change. Browser SVG, CSS and image export
belong to a separate renderer.

## Data, state and navigation

Use the existing [`App::update`](../crates/rstui-runtime/src/app.rs) and
[`Cmd`](../crates/rstui-runtime/src/cmd.rs) boundary. Keep transport, storage,
timers and retries in optional services. The widgets should work with
caller-owned snapshots whether the data comes from a file, a server or a test.

### Query

[Query v5](https://tanstack.com/query/latest/docs/framework/react/overview)
handles remote state, including [infinite queries](https://tanstack.com/query/latest/docs/framework/react/guides/infinite-queries)
and [invalidation](https://tanstack.com/query/latest/docs/framework/react/guides/query-invalidation).
[`rstui_core::Query`](../crates/rstui-core/src/search.rs) searches text.

* **Service.** Use `Cmd::perform` and `Cmd::batch` with a `ResourceCache<K, V>`
  for request deduplication, freshness, eviction, parallel or dependent loads,
  prefetch, [cancellation](https://tanstack.com/query/latest/docs/framework/react/guides/query-cancellation)
  and retry. Keep prior pages while fetching. Support optimistic writes with
  rollback, reconnect and optional persistence.
* **View.** Compose `ResourceView` from `Skeleton`, `Spinner`, `Alert` and
  `Button` for first load, empty, error and retry. Show a compact refresh
  indicator over stale content. Use the virtual list for additional pages.

### DB

[DB](https://tanstack.com/db/latest/docs/overview) has
[live queries](https://tanstack.com/db/latest/docs/guides/live-queries)
and [transactions](https://tanstack.com/db/latest/docs/guides/mutations).
Track its [1.0 release candidate](https://tanstack.com/blog/tanstack-db-1.0-rc1-going-all-in-on-oracles)
separately from released APIs. `RowSource` and `ProjectionCache` cover display.
[`DataModel`](../crates/rstui-jsonui/src/value.rs) handles JSON paths.

* **Service.** A keyed collection adapter should deliver insert, update,
  move and delete batches to the reducer. Leave indexing, joins, incremental
  aggregates, synchronization, transactions and offline replay to a data engine.
* **View.** Feed existing tables and charts. Add `SyncStatus` with pending
  changes, conflict details and retry or discard actions.

### Store

[Store, alpha](https://tanstack.com/store/latest) suggests optional selectors
with dependency revisions, derived values, batched changes and subscriptions.
Ordinary controls already accept caller state. Reuse
[`WidgetCache`](../crates/rstui-core/src/widget_cache.rs) and caller-owned
projections. Prove an unrelated update skips expensive projections.
A store inspector can reuse `Tree` and `DescriptionList`.

### Router

[Router v1](https://tanstack.com/router/latest) supports
[loaders](https://tanstack.com/router/latest/docs/guide/data-loading),
[navigation blocking](https://tanstack.com/router/latest/docs/guide/navigation-blocking)
and [scroll restoration](https://tanstack.com/router/latest/docs/guide/scroll-restoration).
Start with the kitchen sink's screen switching and [`FocusRing`](../crates/rstui-core/src/focus.rs).

* **Service.** `RouteStack<R>` should support typed destinations, nested
  layouts, validated parameters, history, context, guards, preloading,
  redirects and focus and scroll restoration.
* **View.** Use `Tabs`, `Sidebar`, `Breadcrumb` and `Link` for navigation.
  A `RouteOutlet` can reserve a region for the active view. Use `ResourceView`
  for pending, error and missing destinations and `Modal` for unsaved changes.
  Test a channel link with filters followed by back and forward.

### Pacer

[Pacer, beta](https://tanstack.com/pacer/latest/docs/overview) adds control
over scheduled work. `Cmd::tick`, `Cmd::every` and `Cmd::batch` already
schedule effects. [The run loop](../crates/rstui-runtime/src/run.rs) drives frames.

* **Service.** Add keyed debounce, throttle, rate limits, bounded queues,
  timed or size-based batching, cancellation and retries. Replace obsolete
  searches while retaining ordered chat events.
* **View.** Show queue depth and counts of pending, throttled and dropped
  items in `StatusBar` or an inspector.

Pacer controls how often **work** starts. Frame pacing controls how often the
application **draws**. An unpaced benchmark exposes peak throughput. For live
input, one draw can reflect many events. Batch ordered messages, coalesce
replaceable updates and redraw after the batch to reduce CPU and terminal
output. Verify each policy with a deterministic clock.

## AI

[TanStack AI 1.0](https://tanstack.com/blog/tanstack-ai-1-0) combines
[chat, tools, structured output and media](https://tanstack.com/ai/latest/docs/getting-started/overview).
Keep provider calls, agent loops, persistence, generation, transcription and
the experimental harness in the host.

* **Reuse the chat UI.** [`rstui-ai`](../crates/rstui-ai/src/lib.rs) already
  exports `Conversation`, `MessageBranch`, `PromptInput`, `ModelSelector`,
  `Tool`, `Confirmation`, `Sources`, `InlineCitation`, `Artifact`,
  `SchemaView`, `ContextMeter` and `Plan`. Compose a run status row with stop,
  reconnect, retry and resume actions. Add attachment progress, media metadata
  and a transcript fallback for audio. Keep playback and file opening explicit.
* **Connect the transport.** TanStack's [transports](https://tanstack.com/ai/latest/docs/transports/overview)
  deliver AG-UI events. The [local message model](../crates/rstui-ai/src/model.rs)
  targets Vercel AI SDK v6, and [the ACP client](acp-client.md) speaks a
  separate protocol. An optional adapter should correlate run, message,
  tool and approval IDs and deliver ordered deltas to the reducer. Replay
  fragmented responses, duplicate events, cancellation and late approvals.
* **Test the terminal integration.** The [harness CLI](https://tanstack.com/ai/latest/docs/harness/cli)
  supports custom screens. Its [session view](https://tanstack.com/ai/latest/docs/harness/custom-ui)
  suggests two reusable controls. An `AgentTree` could combine `Tree` and
  `AgentCard` to show running children and load earlier turns on expansion.
  A `PendingActions` list could route approvals, forms and sign-in links
  to `Confirmation`, `Form` and `Link`. For process integration,
  [TanStack's ACP server](https://tanstack.com/ai/latest/docs/harness/acp)
  describes ACP v2. The [rstui driver](../crates/rstui-acp-client/src/acp/driver.rs)
  requests `ProtocolVersion::LATEST`, which maps to v1 in the
  [locked schema 0.11.7](../Cargo.lock). Verify negotiation, permissions,
  question forms, session restore and cancellation before relying on this path.
* **Version the declarative UI bridge.** [TanStack's adapters](https://tanstack.com/ai/latest/docs/generative-ui/protocol-adapters)
  document A2UI 1.0 and v0.9, plus Standard UI. [`rstui-jsonui`](../crates/rstui-jsonui/src/lib.rs)
  supports json-render and [checks for A2UI v0.10](../crates/rstui-jsonui/src/a2ui/envelope.rs).
  Negotiate or translate the version explicitly. Verify fixtures and
  round-trip actions before claiming compatibility. Project supported
  payloads to `UiNode` and show unsupported surfaces as text. Browser-hosted
  [generative artifacts](https://tanstack.com/ai/latest/docs/generative-ui/index)
  need a separate runtime.

## Devtools and the rest of the stack

[Devtools, alpha](https://tanstack.com/devtools/latest/docs/overview)
offers an extensible [panel workspace](https://tanstack.com/devtools/latest/docs/plugin-workspace),
typed events, logs, settings and source inspection.
[`rstui-devtools`](../crates/rstui-devtools/src/lib.rs) already has
`FrameObserver` integration via `DevToolsAdapter`, allocation counters and
a bounded `PerfSession`. Its [overlay](../crates/rstui-devtools/src/overlay.rs)
has four fixed tabs for performance, memory, events and inspection.

Add an opt-in `InspectorPanel` interface with borrowed snapshots, a tab and
split layout, a bounded event log, event filtering, pause and clear. Reuse
`LogStream`, `Tree`, `DescriptionList`, `TraceWaterfall` and `SplitPane`.
Start with viewport ranges, table stages and cache hits. Add form errors,
bindings, route matches, request status, queue depth, sync state and AI runs
as their services land. Support an optional caller-provided source location.
Keep disabled instrumentation free of per-frame work and avoid logging
message bodies by default. [ADR 0018](adr/0018-devtools-and-perf-tooling.md)
already separates development tooling from application dependencies.

| Project | How it applies to rstui |
|---|---|
| [Start 1.0](https://tanstack.com/start/latest) | Server rendering, server functions, middleware, routes and deployment are web application concerns. A terminal client can call a Start API through `Cmd`. |
| [Redact v0](https://tanstack.com/redact/latest) | A browser runtime for React and hydration. rstui draws terminal cells. No controls to port. |
| [CLI, alpha](https://tanstack.com/cli/latest/docs/overview) | Scaffolding, templates, add-ons and package introspection suggest a Rust starter example or [`xtask`](../crates/xtask/src/) command. |
| [Config](https://tanstack.com/config/latest/docs/overview) | JavaScript package maintenance maps to Cargo workspace settings and [development checks](development.md). |
| [Intent, alpha](https://tanstack.com/intent/latest/docs/overview) | Package-versioned coding guidance maps to the [component reference](widgets/README.md), examples and maintainer instructions. |
| [Oracles, alpha](https://tanstack.com/oracles/latest/docs/overview) | Compare optimized rendering and hit tests against a simple implementation on generated event sequences using [`Harness`](../crates/rstui-runtime/src/harness.rs). Keep a minimized failing sequence as a regression test. |

### Adjacent projects and site controls

* The [site design system](https://tanstack.com/ds) is useful for checking
  control coverage. Buttons, badges, inputs, dropdowns, avatars, spinners,
  disclosure, breadcrumbs, panels and stats map to [existing widgets](../crates/rstui-widgets/src/lib.rs).
  Compose [dialogs](https://tanstack.com/ds/dialog) and [drawers](https://tanstack.com/ds/drawer)
  from `Modal`, `Drawer` and a focus scope. A compact [segmented switch](https://tanstack.com/ds/tabs)
  can reuse `Tabs` with arrow, Home and End navigation. Page headers, navbars
  and full-screen overlays can stay recipes. Branding, shadows and CSS tokens
  need no widget.
* [Source](https://tanstack.com/blog/tanstack-source-private-beta) is a
  private-beta Git forge. Reuse the [git review app](../crates/rstui-git-review/src/lib.rs),
  `Diff`, `TestResults` and logs for a potential client. Integration and CI
  are separate services. [TanChat](https://tanstack.com/chat-access) limits
  access, so this audit assumes no private feature set.
* [Application Starter](https://tanstack.com/application-starter),
  [Stats](https://tanstack.com/stats/npm) and the
  [Notebook authoring guide](https://tanstack.com/notebook/llms.txt)
  describe applications or site tools. Their relevant patterns are already
  covered by forms, charts, code and document views. The older
  [React Location](https://tanstack.com/router/latest/docs/installation/migrate-from-react-location)
  and [React Charts](https://tanstack.com/charts/latest/docs/guides/migrating)
  paths are grouped with Router and Charts. Third-party grids, theme kits,
  framework adapters and marketplace integrations are outside this inventory.

## Acceptance criteria for new components

Follow the [composition model](adr/0012-widget-composition-and-layout-model.md)
and [caller-owned cache rules](adr/0025-caller-owned-line-cache.md). These
are proposed gates for future work. The current probes cover the existing
fixtures only.

1. **Compare output.** Test keyboard and mouse hit regions against the same
   layout. Cover empty and 1-cell views, clipping, Unicode, resize, theme and
   focus changes. Compare cells and styles with a simple uncached reference
   after edits, reordering, page replacement and late arrivals.
2. **Bound the hot path.** Instrument visible item visits, formatted cells,
   retained pages and cache invalidations. Hold viewport size fixed while
   growing the source. A scroll should touch visible items, overscan, sticky
   items and index nodes. Require bounded memory over a sustained chat run.
3. **Measure allocations twice.** Check both `Widget::render` and the full frame,
   including update, construction, draw and flush. Target zero allocation calls and
   zero growth bytes after warmup at a fixed capacity, including scrolling
   and changing selection. Report cold setup, first measurements, cache
   misses, resizing, input growth and data ingestion separately.
4. **Exercise full-screen workloads.** For unpaced 400 × 120 Markdown
   scrolling, target a mean below 1 ms per frame and p99 at most 1 ms.
   Compare CPU instructions, bytes written and input latency for the same
   content and scroll sequence. Record headless and drained PTY results
   separately from terminal presentation. Include both chat traffic patterns
   and verify no missing or reordered accepted messages.

Run the existing examples individually from the repository root.

```sh
cargo run --release -p rstui-kitchen-sink --example chat
cargo run --release -p rstui-kitchen-sink
cargo run -p rstui-widgets --example data_table_demo
cargo run -p rstui-widgets --example form_demo
cargo run -p rstui-widgets --example markdown_links_demo
cargo run -p rstui-widgets --example line_chart_demo
cargo run -p rstui-widgets --example keymap_view_demo
cargo run -p rstui-ai --example stream_markdown_demo
cargo run -p rstui-jsonui --example a2ui_demo
cargo run -p rstui-runtime --example background_load
cargo run -p rstui-devtools --example devtools_demo
```

Use the [widget audit](component-performance.md) and [frame benchmark](benchmarking.md#frame-budgets)
to establish a local baseline before adding new fixtures. The final command
reads macOS CPU counters for the headless applications.

```sh
python3 scripts/components/run.py --check
RSTUI_BENCH_SIZE=400x120 cargo xtask bench --check-frames
python3 scripts/bench-pty.py --size 400x120 --runs 3
RSTUI_BENCH_SIZE=400x120 python3 scripts/bench-cpu.py
```
