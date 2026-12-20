# Kitchen sink

`rstui-kitchen-sink` is an interactive full-screen showcase of the
[composition model](composition.md) with keyboard and mouse control,
theming, overlays, charts and animation. For a working app with a
virtual table and persistence, see the [inbox](building-apps.md).

```sh
cargo run  -p rstui-kitchen-sink     # live, on your terminal
cargo test -p rstui-kitchen-sink     # the same app, driven headless
```

![Kitchen sink](media/kitchen-sink-120x40.gif)

> Regenerate this and the other resolutions with `cargo xtask record
> kitchen-sink` (see [Recording](recording.md)).

## Chat

Campfire is a local, Slack-style chat example with 10,000 channels. It
generates and routes 50,000 messages per second across the workspace.
It runs offline. Replies stay in memory for the life of the session.
The default simulates traffic on UI ticks. To receive individual posts
while the UI is busy, run
`cargo run --release -p rstui-kitchen-sink --features async --example chat -- --inbox`.
A [producer thread](../crates/rstui-kitchen-sink/examples/chat/inbox.rs)
feeds the async event loop. When several posts are due together, the worker
uses [one send for 16 posts](runtime.md#wake-an-idle-app-with-new-messages)
and sends any remainder immediately. Space pauses the producer while the UI
finishes any queued work. On exit, the example prints the accepted
and processed counts, the backlog and how often it retried a full queue.

```sh
cargo run --release -p rstui-kitchen-sink --example chat
```

| Input | Action |
|---|---|
| `↑` / `↓` or `k` / `j` | Open the previous or next channel |
| `/`, then type | Filter channels, use arrows to preview, press Enter to open |
| `Tab` | Jump to the next unread channel |
| Click a channel | Open it, including from a filtered list |
| Drag a channel | At 180+ columns, release over the right half of the message area to pin. Press Esc to cancel. |
| `p` | Pin or unpin the active channel. At 180+ columns, open a second room to see both. |
| `Enter` or `i` | Write a local reply, then press Enter to send |
| `Esc` | Cancel search or composition, or quit from the channel list |
| `PgUp` / `PgDn`, mouse wheel | Move through retained history |
| `End` | Follow new messages |
| `Space` | Pause or resume traffic |
| `q` in the channel list, or `Ctrl+C` | Quit |

Try `/team-9999` to jump to the last channel. At 72 columns or wider the
channel list and message pane appear side by side. The minimum is 42×9.
For a full-screen Mac workspace, press `p` in `#general`, then type
`/team-9999` and press Enter. The pinned conversation follows new posts
on the right while you write or scroll on the left. Narrowing the window
hides the second pane until there is space again.

The [reducer](../crates/rstui-kitchen-sink/examples/chat/main.rs) indexes
channels by ID. [`ChannelHistory`](building-apps.md#keep-a-separate-history-per-channel)
retains 128 recent messages independently for each room. Posts contain
up to 110 UTF-8 bytes. A 64-bit build reserves about 146 MiB for
1,280,000 posts and 4.9 MiB for their slot indexes. It writes the
payloads in arrival order. Evenly distributed activity can now fill the
first few posts in every room without touching a page for each one.
At 400×120 a pane displays 113 messages. A normal 1 ms tick delivers
50. Catch-up is limited to 256 messages per tick so a delayed producer
leaves time for input. The reducer carries fractional and outstanding
messages into the next tick.
Search runs when the query changes. The [view](../crates/rstui-kitchen-sink/examples/chat/view.rs)
draws only the visible channels and messages. When the preview, latest
post and scroll offset are unchanged, it reuses the transcript from the
last frame. The channel list, input and counters still update.

When a wide room scrolls, the view can retain the blank margin beyond
the longest message. The [renderer](benchmarking.md#scrolling-a-chat-pane-during-a-drag)
also restores the cells under the drag label. Terminals that scroll
whole rows can reuse a longer match. On a terminal that supports
[column margins](benchmarking.md#scrolling-inside-one-pane), set
`RSTUI_COLUMN_SCROLL=1` to scroll just the moving part of one pane.

When you pick up a channel the footer shows where to drop it. Move
two cells to start dragging. The label follows the pointer and changes
to **PIN** over the target. The [pointer handler](../crates/rstui-kitchen-sink/examples/chat/pointer.rs)
keeps the room ID throughout the gesture. Resize, focus loss or release
outside the target cancels the drag. While composing, a mouse press on
a channel leaves your draft alone.

Run the same app with `-- --bench` for a 400×120 memory benchmark,
`-- --unpaced` for terminal throughput or `-- --paced` for a 1 ms
terminal timer. The finite runs use 50 messages per update with every
channel full. Add `--hot` after the mode to deliver a post to the open
channel every frame, e.g. `-- --unpaced --hot`. Use `-- --unpaced --split` for the same load with
`#general` pinned beside `#team-9999` on a wide display. Use
`-- --check --split` for the allocation and timing check.
For a continuous sequence of channel drags and clicks during message
delivery, run `-- --unpaced --pin` or `-- --check --pin` on a wide grid.
Use `--pin-hot` in place of `--pin` to drag across scrolling messages.
Each batch then delivers one of its 50 posts to the open channel.
Headless playback needs at least 180×24, terminal playback at least 180×9.
The [PTY replay](benchmarking.md#input-to-matching-screen-update) checks
the result of each step against the decoded screen.
Run `-- --soak --split` for
[a longer history check](benchmarking.md#sustained-chat-delivery)
with five million messages, verifying ordering after repeated eviction.
[Benchmarking](benchmarking.md#frame-budgets) explains
which work the counters include.

To capture the walkthrough, build the release example and run
`vhs vhs/chat.tape` from the workspace root with the
[recording toolchain](recording.md). The output is `target/vhs/chat.gif`.

## Measure scrolling

The `frame_rate` example opens Rich Text → Markdown and alternates 32
down and 32 up steps. It keeps the navigation rail and status bars visible.
The Markdown panel owns its background and uses `.opaque(true)` with a
caller-owned cache. The visible area moves by one line per step. The
outer shell fills each panel once and still draws the header and footer.
The example requests a 1 ms tick. The interactive tour keeps its own cadence.
Press any key to end a terminal run early.

```sh
cargo run --release -p rstui-kitchen-sink --example frame_rate
cargo run --release -p rstui-kitchen-sink --example frame_rate -- --unpaced
cargo run --release -p rstui-kitchen-sink --example frame_rate -- --headless
```

The first two modes and the interactive examples use all available cells
in your terminal and respond to resizing. On macOS, enter full screen in
your terminal and use `python3 scripts/bench-pty.py --size current` to
reproduce its grid. Headless [frame checks](benchmarking.md#frame-budgets)
default to 400×120. Use `RSTUI_BENCH_SIZE=284x92` for the older grid.

## It is just an `App`

The model owns the active screen, sidebar cursor, focused pane, overlay,
theme, animation clock and each screen's interactive state. The runtime
maps events to messages and calls `update`. Its timer drives `Msg::Tick`.
The live terminal and headless `Harness` run the same reducer and view.

The [shell](../crates/rstui-kitchen-sink/src/lib.rs) paints a header,
navigation rail, content, footer and overlays. A panel with stable
content can reuse a [cached frame](core-reference.md#caching-an-opaque-panel).
The chat typing indicator, music visualizer and animated analytics charts
paint over the cached parts each tick. A live table or log paints the
visible records directly.

## Screens

Use number keys for the first nine screens. Open the command palette
with `:` from the sidebar. An exact label takes priority over partial
matches in other screen titles. For example, typing `calendar` and pressing
Enter opens Calendar even though Data Display mentions calendars.

| # | Screen | Widgets it shows |
|---|--------|------------------|
| 1 | Welcome | the global keymap + styled `Paragraph` |
| 2 | Forms & Input | `Input`, `Editor`, `Checkbox`, `Radio`, `Switch`, `Slider`, `Button`, `Form` |
| 3 | Navigation | `List`, `Table`, `Tree`, `Menu`, `Tabs`, `Pagination`, `Stepper` |
| 4 | Data Display | `BarChart`, `Gauge`, `Calendar`, `Diff`, `DescriptionList`, `Accordion` |
| 5 | Feedback | `Alert`, `Badge`, `Spinner`, `Skeleton`, `Tooltip`, `Popover` |
| 6 | Containers | `Block`, `Card`, `Grid`, `SplitPane`, `Divider`, `Align`, `ScrollView`, `Scrollbar` |
| 7 | Rich Text | `Paragraph`, `Markdown` (its §10 **embeds** a `Mermaid` flowchart + a `Structurizr` C4 model inline via `Markdown::diagrams`), `Mermaid`, `Structurizr` (C4), `JsonCanvas` (explicit placement) |
| 8 | Colour Lab | ANSI / 256-indexed / RGB truecolor / modifiers |
| 9 | Data Grid | Sort, filter, group, scroll, edit cells and [move columns](widgets/forms-and-data.md#moving-columns) |
| 10 | Big Grid | `VirtualGrid` generates visible cells in a 1,000,000 × 100 grid. Try `End` and `PgUp`. |
| 11 | Chat | Channels, threads and a composer. Use [Campfire](#chat) for high traffic. |
| 12 | Mail | Mailboxes, messages and a reading pane |
| 13 | Files | Tree navigation, file listing and preview |
| 14 | Dashboard | Indicators, charts and an activity feed |
| 15 | Music Player | Playlist, seek controls and a live visualizer |
| 16 | Code Editor | Editor tabs, text buffer and problems |
| 17 | Settings | Categories and live preferences |
| 18 | Sign In | Input fields and validation |
| 19 | Kanban Board | Move cards between columns by keyboard or drag |
| 20 | Calendar | Day, week, month, year and agenda views with an event editor |
| 21 | Live Logs | Filter a rolling history of 600 records. `PgUp` pauses the tail and `End` rejoins it. |
| 22 | Observability | Service metrics, charts and errors |
| 23 | Metrics | Time series, distribution and heatmap |
| 24 | Traces | Waterfall, flame graph and attributes |
| 25 | Analytics | Scatter, radar, box, candlestick, treemap and Sankey charts |
| 26 | A2UI | Edit an agent UI document alongside its rendered output |
| 27 | json-render | Edit a flat specification alongside its rendered output |

The global shell (`chrome.rs`) draws a header, a `Sidebar` rail, a
`StatusBar` footer and an overlay stack (`HelpOverlay`, `CommandPalette`,
`Drawer`, quit `Modal` and `Toast` queue). The header reserves room for the
live frame rate, theme and animation tick. On compact grids it uses the
screen's short label when there is room. Below 48 columns it hides the
meter so the title can stay readable.

## The Calendar experience

The `EXPERIENCES` rail also carries a full scheduling app, composed from the
whole [calendar-app family](widgets/calendar-app.md):

| Screen | Widgets it shows |
|--------|------------------|
| Calendar | `DateNavigator` toolbar over `DayView`/`WeekView`/`MonthView`/`YearView`/`AgendaView`; `EventCard` detail modal; `EventEditor` dialog with real `Input`/`Switch`/`TimePicker`/`DatePicker`/`Select`/`Editor` controls |

Reach it from the `Experiences` rail group, the command palette
(`:calendar`), or the sidebar. It is `is_text_entry` (the editor dialog owns
every char key), so `Ctrl/⌘+K` opens the command palette from it. The seed is
deterministic — ~12 May-2026 events, a fixed "now" 11:30 and "today" the
14th, no wall clock and no RNG — and the widgets do **no date math** (the
screen does only static-table day-of-month arithmetic).

In Day view, drag **Team standup** out of its overlap with **Design
review**. The other appointment now fills the column. On a single drop
the [day grid](widgets/calendar-app.md#moving-an-appointment-in-a-cached-day)
updates the occupied rows and the vacated slot. When more than one drop
shares a frame, the gallery redraws the panel.

| Key(s) | Action |
|--------|--------|
| `d` `w` `m` `y` `a` | Switch view — Day / Week / Month / Year / Agenda |
| `←` `→`, or `[` `]` | Page the period (Day ±1, Week ±7; clamped) |
| `t` | Jump to today |
| `↑` `↓` | Move the selection through the period's events (Month/Year: the day ±7) |
| `n` | Create a new event (opens the editor) |
| `e` | Edit the selected event |
| `Enter` | Open the selected event's detail card |
| `x` / `Delete` | Delete the selected event |
| detail modal | `Esc`/`Enter` close · `e` edit · `x`/`Delete` delete |
| editor modal | `Tab`/`↑↓` move focus · type into the focused field · `Space` toggles all-day / cycles the calendar · `←/→` nudge the focused time/date/category · `Enter` on Save commits · `Esc` cancels |
| mouse | Press an event and drag to reschedule it (preserving its duration) · click the toolbar for a `NavTarget` · click an event opens its detail · click empty grid selects the day (Week/Day: seeds a new event there) · wheel scrolls Agenda / steps the day |

## The observability suite

A third rail section — an OpenTelemetry-style metrics / traces / logs
dashboard built from the [observability widgets](widgets/observability.md):

| Screen | Widgets it shows |
|--------|------------------|
| Observability | `StatPanel` (golden signals), `LineChart`, `Heatmap`, `LogStream` |
| Metrics | `LineChart` (p50/p95/p99), `Histogram` + percentile markers, `Heatmap` |
| Traces | `TraceWaterfall` ⇄ `FlameGraph` (toggle with `f`), `Table` of span attributes |

Reach them from the `Observability` rail group, the command palette
(`:observability` / `:metrics` / `:traces`), or the sidebar. They are
arrow-driven; the series animate from the shared animation `tick`.

Having no number hotkey, they are out of reach of the digit-bound
`render_e2e` suite, so they carry their own app-scale coverage:
`crates/rstui-kitchen-sink/tests/data_viz_e2e.rs` (headless `Harness` —
palette-navigates to each, asserts the widget content renders, coloured,
total under resize/ticks) plus the `vhs/e2e/kitchen-sink-dataviz.{tape,expect}`
real-binary gate run by `cargo xtask record e2e --check`.

## The chart catalog

A fourth rail section — the exploratory (non-dashboard) chart types from the
[charts widgets](widgets/charts.md), in one selectable `2×3` grid:

| Screen | Widgets it shows |
|--------|------------------|
| Analytics | `ScatterPlot`, `RadarChart`, `BoxPlot`, `Candlestick`, `Treemap`, `Sankey` |

Reach it from the `Chart catalog` rail group, the command palette
(`:analytics`), or the sidebar. `←/→/↑/↓` move the highlight, `Enter` names
the focused chart; the scatter and candlestick series animate from the
shared `tick`. Like the observability suite it has no number hotkey, so it
carries its app-scale coverage in the same `data_viz_e2e.rs` suite. The
business-dashboard chart widgets themselves live on the `Dashboard`
experience screen.

## The agent-UI suite

A fifth rail section — render an agent's declarative UI document, via
[`rstui-jsonui`](agent-ui.md):

| Screen | What it shows |
|--------|---------------|
| A2UI | A Google **A2UI v0.10** document an agent sent — editable on the left, its live projection on the right |
| json-render | A Vercel **json-render** flat spec an agent sent — editable on the left, its live projection on the right |

Reach them from the `Agent UI` rail group, the command palette
(`:a2ui` / `:json-render`), or the sidebar. The left pane is the real
[`Editor`](widgets/core-set.md) code-editor widget over a caller-owned
`TextArea`; the right pane re-parses that buffer and re-projects it
**every frame**, so editing the JSON live-updates the rendered UI —
the same pure projection the [ACP client](acp-client.md) uses for
agent-driven UI (ADR 0017). `PgUp`/`PgDn` switch the three worked
examples per format (edits persist per example); typing edits the
buffer. Being editor screens they are `is_text_entry` (they own every
char key, so `:` types into the buffer) — `Ctrl/⌘+K` opens the command
palette from *any* screen including these (it is bound in the keymap's
`Capture::Text` context, ADR 0020, so you are never trapped in an
editor). They have app-scale coverage in
`crates/rstui-kitchen-sink/tests/experiences.rs` plus the real-binary
`vhs/e2e/agent-ui.{tape,expect}` gate (`cargo xtask record e2e --check`).

## Keybindings

| Key(s) | Action |
|--------|--------|
| `1`–`9` | Jump straight to a screen |
| `Tab` | Switch between sidebar and content. Inside the calendar editor, move to the next field. |
| `↑ ↓ ← →` | Navigate (sidebar selection or per-widget) |
| `Enter` / `Space` | Activate / toggle / confirm |
| `f` | Traces screen: toggle the span waterfall ⇄ flame graph |
| `s` `o` `c` `/` `e` `G` | Data Grid: sort · group · collapse · filter · edit cell · `G` opens the modal group/sort config panel (`[` `]` pick the active column) |
| Data Grid mouse | Drag a header to reorder columns or a gap to resize them. An open edit follows its field. Press Enter to save. |
| `:` | Filter commands, then press `Enter` to jump. Use `Ctrl+K` or `⌘K` in a text-entry screen. |
| `?` | Help overlay — the **live** keymap (reverse-looked-up, follows remaps) |
| `g`, or `?`→`k` | Settings drawer. Drag the left edge to resize it. Escape during the drag restores its width. The keymap manager uses the shared [`KeymapView`](widgets/overlays-and-control.md#keymapview) widget (capture-to-rebind, disable, theme). `?`→`k` is the universal gateway, the same two keystrokes in every rstui app |
| `F2` | Cycle keymap: Default → Vim → opencode-style Leader |
| `F12`, then `3` | Open [DevTools input history](devtools.md#inspect-individual-input-reports) for presses, motion and releases. Use `1`–`4` or `Tab` to switch tabs and `F12` or `Esc` to return. |
| `q` / `Esc` | Quit (opens a confirm modal; `y`/`Enter` confirms) |
| typing | Into focused inputs; filters the palette |
| mouse / scroll | Click hit-testing; wheel/PageUp-Down scrolling; **drag-and-drop** on the Kanban board (press a card, drag it to another column — see the reusable pointer-gesture recipe in [composition.md](composition.md#mouse-clicks-drags-and-reusable-pointer-gestures)) |

Every shell binding is a semantic `Action` resolved through the shared
[`rstui-keymap`](keymaps.md) engine (ADR 0015), and the drawer's keymap
manager is the shared
[`KeymapView`](widgets/overlays-and-control.md#keymapview) widget — the
exact same widget git-review and acp-client use, a pure projection of the
live keymap. So the bindings above are the *Default* keymap; switching
keymaps or remapping in the drawer changes them and the help/footer follow
automatically. The displayed chords are
per-OS (`⌘` on macOS, `Ctrl` elsewhere). `RSTUI_KEYMAP=Vim` picks a map
at launch, or point it at a keymap config file to remap actions — no
rebuild, no drawer needed, mirroring `RSTUI_THEME`
(see [Keymaps](keymaps.md#end-user-a-config-file-no-app-ui-no-rebuild)).

## Resolution adaptive

The model owns `size` (updated on `Event::Resize`) and the layout is
recomputed every frame from the current area. Every widget clips or no-ops on
oversized/tiny/zero areas — there are no panics at any size. That is why one
identical walkthrough script renders correctly at every resolution:

```sh
cargo xtask record kitchen-sink
# -> docs/media/kitchen-sink-{80x24,120x40,160x50,200x60}.gif (+ .mp4)
```

## Headless tests

`crates/rstui-kitchen-sink/tests/kitchen_sink.rs` drives the same app through
`Harness` and asserts on snapshots — it boots on Welcome with chrome rendered,
every number key lands on the right screen, the palette filters, the drawer
toggles, `q`→`y` quits, ticks + resize keep it running. The
[VHS e2e smoke](recording.md#the-end-to-end-regression-gate) complements these
by driving the *real* crossterm binary through the same kind of script.

Run `cargo bench -p rstui-kitchen-sink --bench gallery` for the
[400×120 allocation checks](component-performance.md#composed-screens).
The rendering tests visit the whole palette and compare replayed panels
with blank-terminal repaints after input, focus changes and theme swaps.

See also: [Architecture](architecture.md) · [Component library](widgets/README.md)
· [`docs/composition.md`](composition.md).
