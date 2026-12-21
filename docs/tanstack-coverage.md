# TanStack coverage for terminal applications

The [original review](tanstack-research.md) compared rstui at `522a628`
with the [TanStack catalog](https://tanstack.com/libraries). This guide
maps the terminal features from that review to working Rust APIs and
checks. The names describe the role each library plays in a terminal
app. Only the explicitly versioned protocol adapters target wire compatibility.

Start with the [application guide](building-apps.md) or run one of these
examples from the workspace root.

```sh
cargo xtask new --list
cargo run --release -p rstui --example inbox
cargo run --release -p rstui --features async --example live
cargo run --release -p rstui-kitchen-sink --example chat
```

## What ships in rstui

| Feature | App responsibilities |
|---|---|
| [Virtual and chat](#virtual-and-chat) | Delivery guarantees, storage limits and unread policy |
| [Tables](#tables) | Server queries, cursor format and app-specific validators |
| [Input and forms](#input-and-forms) | Domain-specific validation and schema extensions |
| [Documents and hotkeys](#documents-and-hotkeys) | Copy and paste gestures, clipboard policy and terminal key support |
| [Query](#query) | Service-specific probe selection, credentials and idempotency |
| [DB and Store](#db-and-store) | Distributed conflict resolution and sync-provider protocols |
| [Persistence and loading](#persistence-and-loading) | Authentication, retention choices and app-specific conversion rules |
| [Router and Pacer](#router-and-pacer) | Route-specific parameter rules, access checks and choice of data to preload |
| [Charts](#charts) | Data sources, geographic boundaries and domain-specific interaction policies |
| [AI](#ai) | Provider calls, file access, playback and transport policy |
| [Developer tools](#developer-tools) | Application-specific panels and source reveal policy |
| [Application starters](#application-starters) | Project naming, distribution and service configuration |
| [Differential testing](#differential-testing) | Reference behavior, app-level checks and deterministic effect fixtures |

## How to verify coverage

Run `cargo xtask ci` for workspace tests and
`cargo xtask bench --check-allocations` for release-mode allocation
checks. Run `cargo xtask bench --check-input` on a quiet machine for
the 400×120 [sync and async pointer tests](benchmarking.md#input-to-matching-screen-update).
They check input-to-update latency and count heap calls through redraw.
The examples and tests below exercise changes to state, input
handling and persistence.

| What to try | Where to check it |
|---|---|
| Handle a drag while a producer publishes a burst | [Pointer latency under load](benchmarking.md#queued-input-under-load), [input after an idle wait](benchmarking.md#input-after-an-idle-wait) and [the single-consumer inbox](../crates/rstui-runtime/src/message_inbox.rs) |
| Pick up a card, resize a drawer or move an appointment | [Pointer capture](../crates/rstui-widgets/src/drag.rs), [resize handles](../crates/rstui-widgets/src/resize.rs), [timed appointments](benchmarking.md#refreshing-timed-appointments), [gesture replays](benchmarking.md#dragging-appointments-and-table-columns) and [continuous motion](benchmarking.md#continuous-pointer-motion) |
| Measure the time from a key or pointer report to a state change and the matching repaint | [Input timestamps](benchmarking.md#input-to-matching-screen-update), [observer](devtools.md#match-state-changes-to-external-input), [recording overhead](benchmarking.md#recording-individual-drag-reports) and [busy inbox](benchmarking.md#queued-input-under-load) |
| Read older messages, prepend history, resize and return to the tail | [Anchored history and channel updates](../scripts/components/timeline.rs) and [chat replay](../crates/rstui-kitchen-sink/examples/chat/tests.rs), including the [five-million-message soak](benchmarking.md#sustained-chat-delivery) |
| Wake an idle app, pause a producer and exit under backpressure | [Live stream](building-apps.md#connect-an-async-producer), [ordered delivery](../crates/rstui/tests/inbox_cost.rs) and [shutdown tests](../crates/rstui-runtime/tests/inbox.rs) |
| Select records in a billion-row event log, change a time range and count the selected records | [Activity archive](../crates/rstui/examples/activity.rs) and [terminal replay](../scripts/check-inbox.py) |
| Hide a column, edit merged cells, paste quoted values, then filter and group a table | [Sheet](../scripts/components/sheet.rs), [facet filters](../scripts/components/filters.rs), [tree rows](../scripts/components/tree_rows.rs) and [interactive table queries](benchmarking.md#interactive-table-queries) |
| Copy 2,400 table cells, handle a size error and stage a paste | [Clipboard](building-apps.md#copy-a-selection) and [allocation checks](../scripts/components/clipboard.rs) |
| Reorder records during validation, change dependent fields and save a form | [Repeatable fields](../scripts/components/array_steady.rs), [conditional groups](../scripts/components/conditional.rs) and [nested schema forms](../scripts/components/json_nested.rs) |
| Jump between document headings, change an example and record a shortcut | [Outline](../scripts/components/outline.rs), [code examples](../scripts/components/examples.rs) and [profiles](../scripts/components/shortcut_preferences.rs) |
| Inspect a historical point while new data arrives, brush a range and locate the selection in a table | [Telemetry](building-apps.md#link-a-live-chart-and-table), [plot tests](../crates/rstui-widgets/src/plot/tests.rs) and [live replay](benchmarking.md#live-telemetry-with-a-linked-table) |
| Cancel a dependent load, evict old queries and reopen a snapshot | [Dependencies](../crates/rstui-data/tests/query_graph.rs), [incremental updates](benchmarking.md#live-query-dependencies), [eviction](../crates/rstui-data/tests/eviction.rs) and [snapshot restore](../crates/rstui-data/tests/snapshot.rs) |
| Switch routes, reject obsolete jobs, update a sorted view and replay an offline edit | [Navigation](../crates/rstui-data/tests/router.rs), [scheduling](../crates/rstui-data/tests/pacer.rs), [live views](../crates/rstui-data/tests/live.rs) and [sync](../crates/rstui-data/tests/sync_queue.rs) |
| Replay a fragmented agent response and handle a request for user input | [AG-UI](../crates/rstui-ai/tests/ag_ui.rs), [ACP preview](../crates/rstui-acp-client/tests/preview.rs) and [protocol boundaries](acp-client.md) |
| Check the first draw of a prepared document, open inspector panels and minimize a failing event trace | [First draws](../crates/rstui-devtools/tests/prepared.rs), [panels](../crates/rstui-devtools/tests/panels.rs) and [differential tests](../crates/rstui-runtime/tests/differential.rs) |

The [allocation audit](component-performance.md) separates preparing
data from drawing it. Use a quiet machine for the [frame and PTY
measurements](benchmarking.md#frame-budgets). The PTY tests include
ANSI generation and writes. A terminal emulator and a physical display
can present fewer frames.

## Terminal APIs by area

### Virtual and chat

* [VirtualList, VirtualGrid and VirtualMasonry](widgets/overlays-and-control.md#virtuallist) support measured, pinned, reversed and multi-lane layouts.
* [MessageFeed and ChannelList](building-apps.md#keep-a-reader-anchored) add automatic wrapping, bounded two-ended history, unread dividers and room badges.
* The [AI transcript](agent-ui.md#scroll-a-prepared-conversation-or-tool-result) indexes prepared turns and supports scrollable message and tool detail panes.
* [MessageInbox](runtime.md#wake-an-idle-app-with-new-messages) wakes the app when producers have work and bounds the queue.
* The [live stream](building-apps.md#connect-an-async-producer) exercises pausing and resuming under backpressure.
* [ChannelHistory](building-apps.md#keep-a-separate-history-per-channel) shares a reserved pool across thousands of bounded histories.
* The [chat example](kitchen-sink.md) supports pinning by drag and drop during [worker delivery](benchmarking.md#dragging-while-a-worker-delivers-chat-messages).

### Tables

* [Ordered windows](building-apps.md#filter-a-sorted-event-log) bound table queries and facet counts.
* [RowRanges](building-apps.md#select-large-runs-of-records) marks large result sets without storing individual IDs.
* [`VirtualTable`, `TableModel` and `ColumnMenu`](../crates/rstui-widgets/src/virtual_table/mod.rs) support borrowed cells, stable IDs, projection, pins, ranges, TSV and paging.
* [`Columns`](../crates/rstui-widgets/src/virtual_table/columns.rs) controls visibility, sizing and order.
* [Grouped totals and saved settings](building-apps.md#group-and-save-a-table) support nested summaries.
* [Spanning headers, footers, merged cells, scoped selection](widgets/forms-and-data.md#merged-cells-and-editing) and [validated TSV paste and editing](building-apps.md#edit-and-paste-cells) use that same projection.
* [FilterBar and FacetMenu](building-apps.md#filter-and-rank-results) show ranked searches, self-excluding counts and editable group and sort priority.
* [TableTree](widgets/forms-and-data.md#child-rows-and-details) and [PageControls](building-apps.md#page-local-and-remote-results) support expandable records, detail rows and unknown totals.
* [DataTableState::move_column](widgets/forms-and-data.md#moving-columns) keeps source records in place when the user drags a header. Sort keys, grouping and edits follow the field.

### Input and forms

* [DateRangePicker](widgets/forms-and-data.md#daterangepicker) combines date and time endpoints with preview and rollback.
* [`ComboState`](../crates/rstui-widgets/src/combobox.rs) supports searchable single and multiple selection.
* [Checkbox](widgets/core-set.md#checkbox) includes a mixed state.
* [`FormState`](../crates/rstui-widgets/src/form_state.rs) tracks reorderable fields, async validation and submission.
* [Number](../crates/rstui-widgets/src/number_input.rs) and [range](../crates/rstui-widgets/src/range_slider.rs) inputs are available.
* [Linked validation and remote choices](building-apps.md#schedule-dependent-field-checks) support debounced checks, cancellation, repeatable groups and off-page tags. Ranges accept labeled ticks, colored segments and crossing policies.
* [GeneratedForm](building-apps.md#generate-a-settings-wizard) combines typed field rules, async validation and wizard navigation.
* [Conditional fields](widgets/forms-and-data.md#conditional-fields) switch branches and skip entire steps.
* [RepeatableForm](building-apps.md#edit-a-list-of-records) keeps validation, reorder and save state per record.
* [JsonForm](building-apps.md#build-a-form-from-json-schema) builds nested controls from JSON Schema, validates multi-selection limits and serializes borrowed answers.
* [Questionnaire](../crates/rstui/examples/questionnaire.rs) saves and restores answers with JSON or SQLite.

### Documents and hotkeys

* [`MarkdownDocument`](../crates/rstui-widgets/src/markdown/document.rs) indexes headings, links, source ranges and rows.
* [DocumentOutline, TextMarks and ReadingSession](building-apps.md#navigate-and-save-markdown) support annotation overlays, return history, resize and JSON snapshots.
* [DiagramView](widgets/rich-rendering.md#diagramview) supports panning, linked nodes and clipped selection.
* [DiffView](widgets/code.md#diffview) indexes files, hunks and old and new line targets.
* [Documentation extensions](building-apps.md#group-examples-and-navigate-footnotes) add footnotes, callouts, tasks, frontmatter, strike and grouped examples.
* [CodeBlock](building-apps.md#review-source-with-semantic-highlighting) supports semantic colors, embedded languages, focus, marks and copy actions.
* [`KeySequence`](../crates/rstui-keymap/src/sequence.rs) and [`ShortcutRecorder`](../crates/rstui-keymap/src/recorder.rs) support rebinding.
* [ShortcutPreferences](building-apps.md#edit-and-persist-shortcuts) adds context-specific overrides, alternatives, release-aware hints and saved configurations.
* [Indexed dispatch](keymaps.md#large-profiles) supports large command sets.
* [Clipboard and Osc52](building-apps.md#copy-a-selection) support bounded local copies and optional terminal and tmux output.

### Query

* [`ResourceCache`](../crates/rstui-data/src/resource.rs) handles freshness, cancellation, deduplication, retries and optimistic updates.
* [`PageLoader`](../crates/rstui-data/src/page_loader.rs) owns bounded bidirectional requests.
* [`ResourceStatus`](../crates/rstui-widgets/src/resource_status.rs) distinguishes partial failure from a cold load.
* [`QueryObserver` and the inbox inspector](building-apps.md#follow-a-resource-while-its-screen-is-active) cover polling, focus, reconnect and cache diagnostics.
* [PrefetchQueue](building-apps.md#limit-work-during-fast-scrolling) bounds read-ahead work.
* [QueryGraph and ResourceView](building-apps.md#load-related-data-in-parallel) coordinate dependent loads and retries.
* [Incremental scheduling](benchmarking.md#live-query-dependencies) limits work to affected branches and recycles cancellation signals.
* [Reachability](building-apps.md#detect-service-availability) detects failed connections, backs off and limits recovery attempts.
* [Scoped snapshots](building-apps.md#reopen-a-query-cache) keep freshness across restarts and serialize committed values by reference.
* [Indexed eviction](building-apps.md#limit-cache-growth) protects in-flight work and bounds replacement cost.

### DB and Store

* [Incremental filtering and sorting](building-apps.md#keep-a-sorted-view-current), [`Store` and `Selector`](../crates/rstui-data/src/store.rs), [`Feed`](../crates/rstui-data/src/feed.rs), [one-to-many keyed joins](building-apps.md#join-records-by-key) and [`DurableOutbox`](building-apps.md#save-and-replay-offline-edits) handle local changes, derived values and offline replay.
* [Transactions and incremental totals](building-apps.md#apply-a-transaction-and-update-grouped-totals) support validated edits, lazy chained joins and filtered groups.
* [Subscriptions](building-apps.md#subscribe-to-several-sources) coalesce changes across several sources.
* [SyncQueue and SyncStatus](building-apps.md#inspect-offline-delivery-and-conflicts) handle offline checkpoints, retry timers, conflict review and confirmed discard.
* [Reusable reductions and diagnostics](building-apps.md#reuse-buffers-across-projections) keep values stable through failed updates.

### Persistence and loading

* [`Persisted`](../crates/rstui-data/src/persisted.rs) coalesces edits and supports [schema upgrades](building-apps.md#upgrade-existing-data).
* [JSON](../crates/rstui-data/src/storage.rs), [JSON Lines](../crates/rstui-data/src/json_lines.rs), [HTTP](../crates/rstui-data/src/http.rs), [SQLite](../crates/rstui-data/src/sqlite.rs) and [event history](../crates/rstui-data/src/sqlite/history.rs) supply adapters.
* [Atomic JSON changes](building-apps.md#apply-a-batch-of-json-changes) include tests, rollback and conditional saves.

### Router and Pacer

* [RouteStack, RouteLink, Router and RouteOutlet](building-apps.md#open-a-link-and-guard-navigation) support local links, nested screens, confirmation, redirects, preload tickets and history restoration.
* [Segmented tabs](widgets/core-set.md#tabs) support keyboard navigation.
* [Scheduling](../crates/rstui-data/src/schedule.rs) covers debounce, rate limits and batching.
* The [worker pool](../crates/rstui-runtime/src/run/pool.rs) handles commands and timers.
* [Pacer](building-apps.md#limit-work-as-input-changes) supports keyed queues, cancellation, bounded concurrency, retries and live counters.

### Charts

* [Plot](widgets/charts.md#plot) shares scales between layers, labels, facets and hit tests. It supports lines, points, signed and percentage stacks, bands, area fills, intervals, rules, error bars and trend lines. JSON and A2UI area charts render actual fills.
* [Live charts](building-apps.md#link-a-live-chart-and-table) link a virtual table, legend, pinned comparison, crosshair, zoom and brush. Indexed sampling retains per-column extrema.
* [WaffleChart](widgets/charts.md#wafflechart) and [additional plot marks](widgets/charts.md#swarm-plots-and-vectors) cover shares, variable radii, dodged swarms, ridgelines, segments and arrows.
* [PolarPlot and Sunburst](widgets/charts.md#polarplot) add radial layers and drill-down.
* [PlotField and MapProjection](widgets/charts.md#hex-bins-and-density-contours) support hex bins, sampled fields, contours and offline maps.
* [PlotMesh](widgets/charts.md#nearest-observations-and-triangulation) provides nearest-site lookup, Voronoi borders and Delaunay links.
* [ForceLayout](widgets/charts.md#network-layouts) arranges pinned and movable nodes.
* The [service graph](benchmarking.md#moving-service-graph) combines simulation, links and Voronoi boundaries.
* [Pie and donut wedges](widgets/charts.md#piechart), [bar categories](widgets/forms-and-data.md#barchart), [stacked or grouped segments](widgets/charts.md#stackedbarchart), [histogram markers](widgets/observability.md#histogram), [heatmap cells](widgets/observability.md#heatmap), [waterfall steps](widgets/charts.md#waterfall), [treemap tiles](widgets/charts.md#treemap) and [Sankey nodes](widgets/charts.md#sankey) have pointer targets.
* [Funnel](widgets/charts.md#funnel) provides both orientations, reversed layouts and per-stage hit testing.

### AI

* [RunStatus and MediaCard](widgets/agent-controls.md) handle worker replacement, retry, resume, reconnect, progress and transcript fallbacks.
* [AgentTree and PendingActions](agent-ui.md#review-several-agents) cover nested workers, history paging, approvals, question forms and sign-in intents.
* [Agent interfaces](agent-ui.md) include chat controls and [declarative surfaces](agent-ui.md#place-and-scroll-a-surface) with intrinsic sizing, alignment, nested scrolling and pointer targets.
* [Versioned A2UI activities](agent-ui.md#handle-versioned-a2ui-activities) support multiple surfaces, repeated controls and event replies.
* [Standard UI](agent-ui.md#render-standard-ui-activities) includes versioned snapshots, deltas, data bindings, rollback and action review.
* The [optional AG-UI adapter](agent-ui.md#consume-ag-ui-events) covers fragmented streams, tool results, replay and atomic interrupt responses.
* The [ACP v1 client](acp-client.md#restore-an-acp-session) stages session history and handles changing mode and model options, queued permissions and cancellation.
* The [ACP v2 preview](acp-client.md#connect-a-tanstack-agent) integrates TanStack AI sessions, tool approvals, form answers and HTTPS link review over stdio.
* [ACP elicitation](https://agentclientprotocol.com/protocol/v2/elicitation) accepts flat inputs and string lists. For nested objects use [JsonForm](building-apps.md#build-a-form-from-json-schema) in the application.

### Developer tools

* [Runtime profiling](devtools.md), a fixed overlay and an [interactive panel workspace](devtools.md#interactive-inspector) with borrowed frame and event histories, stable selection, level and text filters, pause, clear, source links and saved layouts.
* [Built-in panels](devtools.md#inspect-widgets) show viewport ranges, table stages, validation and cache reuse.
* [Service panels](devtools.md#inspect-data-services) show route matches, request status, pagination, queue depth, input revisions and sync state.
* [Binding and agent panels](devtools.md#inspect-bindings-and-workers) cover contexts, active runs and pending requests.
* The [Events view](devtools.md#inspect-individual-input-reports) shows live median and p99 latency for each input kind.
* [Traces](benchmarking.md#where-a-single-report-waited) separate time in the previous frame, earlier inputs, delivery and the event handler.

### Application starters

* [19 project templates](building-apps.md#start-a-new-application) include offline storage, queries, schema forms, charts, chat, async streams, shortcut recording and replay. Use `cargo xtask new --list` to browse.

### Differential testing

* [Harness replay](runtime.md#compare-a-widget-with-a-reference) compares cells, style, cursor, exit and mouse targets on seeded traces.
* The [virtual list example](../crates/rstui/examples/replay_list.rs) reduces matching failures to short reproductions.

## Scope of the comparison

TanStack's [headless table model](https://tanstack.com/table/latest/docs/overview)
leaves the visual controls to its users. rstui supplies both interaction
state and terminal views. The toolkit can talk to services, persist data,
restore a workspace and run local tasks. Authentication decisions,
provider integrations and distributed conflict policy belong to each app.

The [original inventory](tanstack-research.md#devtools-and-the-rest-of-the-stack)
also covers browser rendering, hydration, deployment, package infrastructure
and hosted services. Those have no terminal widget to port. Cargo, xtask
and the starter templates cover project setup and maintenance. Applications
can connect to external services using the provided adapters and commands.

## Original research

The [19 December design audit](tanstack-research.md) preserves the
original priorities, design alternatives and sources. Its descriptions
of missing features refer to `522a628`. Use the sections above to check
current support.
