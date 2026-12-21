# Composing an rstui application

rstui is **immediate-mode and pure-projection**: there is no retained
widget tree. You compose an app by owning all state in one model,
splitting the screen with `Layout`, and rendering pure widgets into the
resulting rectangles. This is the documented, enforced model
([ADR 0012](adr/0012-widget-composition-and-layout-model.md)); the
executable proof is `cargo run -p rstui-widgets --example gallery` (a
dynamic full-screen app exercising every widget — also a headless
snapshot test).

## The one rule

> **The model owns state. `view` reads it and never mutates. `update`
> is the only place state changes.**

Every widget is a *projection* of caller-owned state. `List` does not
own its selection; you do. `Editor` does not own its text; you hold a
`rstui_core::TextArea` and edit it in `update`. A widget handed a
`Buffer` at render time physically cannot mutate your model — that is
the property the whole framework is built on.

## The four moves

### 1. Split the screen with `Layout`

`rstui_core::Layout` divides a `Rect` into contiguous regions by
`Constraint` (`Length`/`Min`/`Max`/`Percentage`/`Ratio`/`Fill`).
Compose splits recursively for any 2-D layout; reach for `Grid`
(row×column tiling), `SplitPane` (a divider + two panes), or `Align`
(centre/align a sized child) when they read better.

```rust
fn view(&self, frame: &mut Frame) {
    let area = frame.area();
    // App shell: body fills, status bar pinned to the bottom row.
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
    // Body: sidebar | content.
    let cols = Layout::horizontal([Constraint::Length(28), Constraint::Min(0)]).split(rows[0]);
    frame.render_widget(self.sidebar_widget(), cols[0]);
    frame.render_widget(self.content_widget(), cols[1]);
    frame.render_widget(self.status_bar_widget(), rows[1]);
}
```

### 2. Render pure widgets, fed your model

Build the widget from model state every frame. It is cheap; the
`Terminal` diffs frames so only changed cells are written.

```rust
List::new(&self.items)
    .selected(Some(self.selected))   // caller-owned
    .offset(self.scroll.offset())    // caller-owned
    .highlight_style(theme.selection)
```

### 3. Nest with `Rect` accessors

Container/overlay widgets expose **pure geometry accessors** that
return the rectangle their children occupy — you render those children
yourself. This is how composition nests without a tree:

| Accessor | Returns |
|---|---|
| `Block::inner(area)` | the framed content rect |
| `SplitPane::split(area)` | `(left, right)` pane rects |
| `Grid::cell(area, r, c)` | one cell rect |
| `Form::layout(area)` | per-field control rects |
| `Modal::area(area)` / `inner` | the centred dialog / its content |
| `Select::panel(area)` | the open dropdown rect |
| `Popover::placement(anchor, area)` | the flipped popover rect |
| `Accordion::layout(area)` | each open section's body rect |
| `ScrollView::viewport(area)` | the visible content slice |

```rust
let card = Card::new().title("Profile");
let body = card.inner(area);          // pure — no render yet
frame.render_widget(card, area);      // draw the frame
frame.render_widget(self.profile_form(), body); // render into it
```

### 4. Focus and overlays are model state

Hold a `rstui_core::FocusRing` in your model. `update` moves focus on
`Tab`/click; `view` reads `ring.is_focused(id)` and passes
`.focused(bool)` into each control. A modal/command-palette pushes a
**focus scope** (`ring.push_scope(..)`) on open and pops it on close —
focus is trapped and restored with no framework machinery. Overlays
(`Modal`, `Drawer`, `Toast`, `Popover`, `Menu`, `CommandPalette`) are
**opaque**: they `clear_region` their rect so background content cannot
bleed through. "Is a dialog open" is just a field in your model; render
it last, over the body.

```rust
// update():
Msg::OpenPalette => { self.palette_open = true;
                      self.focus.push_scope(self.palette_ids()); }
Msg::ClosePalette => { self.palette_open = false; self.focus.pop_scope(); }
// view(): draw body, then if self.palette_open render the palette over it.
```

## A dynamic, full-screen app

Drive the app with the runtime's public `run`/`App` loop (the same one
the headless `Harness` tests use, so the app is TTY-free testable):

```rust
struct Gallery { /* all state: selections, TextArea, FocusRing, tick, open flags … */ }
impl App for Gallery {
    type Message = Msg;
    fn on_event(&self, ev: &Event) -> Option<Msg> { /* pure: map input → intent */ }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> { /* sole mutation; return a tick Cmd for animation */ }
    fn view(&self, frame: &mut Frame) { /* the four moves above */ }
}
```

"Dynamic" is just reducer-owned state changing over time: a `tick`
field advanced by a timer `Cmd` animates `Spinner`/`Skeleton`/
`Sparkline`; typed keys edit a `TextEdit`/`TextArea`; arrows move
`List`/`Tree`/`Table` selection and a `ScrollState`; a key toggles
`Switch`/opens a `Drawer`. The widget never animates itself — it
projects the tick.

## Scrolling, streaming, long content

Keep a caller-owned `rstui_core::scroll::ScrollState` per scrollable
region (see [ADR 0012 §P0](adr/0012-widget-composition-and-layout-model.md)).
In `update`, after content grows call `on_content_change(len, viewport)`
for sticky-bottom-while-streaming (a chat transcript), `show(child_y,
child_h, viewport, len)` to scroll an item into view, `scroll_by(..)`
for wheel/keys. `ScrollView` is a pure clip of a pre-built content
buffer at that offset plus scrollbars — it owns nothing. For very long
transcripts, build only the visible item range into the content buffer
(caller-side windowing) — the pure-projection answer to virtualization.

### Scrollbars are caller-composed (the `DataTable` worked reference)

No widget draws its own scrollbar — a `Scrollbar` is a pure projection of
the *same* caller-owned scroll numbers the content widget reads, rendered
by the caller over an edge strip (the `logs.rs` discipline). `DataTable`
virtualizes both axes — vertical rows (the projection window) and, since
DT-OPT-3, a horizontal **column window** (`DataTableState::col_offset`;
off-window columns hit the `cell_w == 0` early-out, which *is* the column
virtualization) — and exposes both as metrics: `vertical()` / `offset()`
and `horizontal()` / `col_offset()`. Compose a vertical
`Scrollbar::new(ScrollbarOrientation::VerticalRight)` fed
`content_length(visual.len())` / `viewport_length(body_rows)` /
`position(state.offset())` and a `HorizontalBottom` one fed the column
count / `position(state.col_offset())` over the bottom edge. The worked
reference is `crates/rstui-kitchen-sink/src/screens/data_grid.rs` (←→
scrolls the column window; both scrollbars overlay the rounded border).
For a re-sort/scroll that re-derives the projection with unchanged
inputs, read it through a `ProjectionCache` (`project_cached`, the same
caller-owned-cache seam as below — DT-OPT-1).

### Moving a drawer over a stable screen

Use [`WidgetCache::render_with_panel`](../crates/rstui-core/src/widget_cache.rs)
to draw an opaque drawer over a cached background. This has the same
effect as `render_frame` followed by `fill_region`. Keep the drawer's
geometry out of the background key. Paint its controls afterward.
The fill replaces every attribute, even for a space.

```rust
use rstui_core::{Cell, Frame, Rect, WidgetCache};

fn draw(frame: &mut Frame<'_>, cache: &WidgetCache<u64>, revision: u64,
        requested: u16) {
    let area = frame.area();
    let width = requested.min(area.width);
    let drawer = Rect::new(area.right() - width, area.y, width, area.height);
    cache.render_with_panel(revision, area, frame, drawer, Cell::EMPTY, |layer| {
        layer.render_widget("Workspace", layer.area());
    });
    frame.render_widget("Settings", drawer);
}
```

Start with the full-width background so the terminal can reuse the
unchanged parts of both surfaces. The drawer clips to the frame,
independently of the background. A previously cached cursor is replayed.
Set a new cursor on the outer frame when focus moves to the drawer.
See the [gallery](../crates/rstui-kitchen-sink/src/lib.rs) and the
[drawer benchmark](benchmarking.md#reducing-work-while-moving-the-drawer).

### Redrawing changed rows

Use `WidgetCache::render_incremental` for an opaque dashboard where
only a few rows change between draws. Give the cache a cheap key for
the entire panel. On a hit the closure is skipped. A changed key with
the same bounds gives the closure the last painted key and all its
cells. After a clear or a geometry change, the panel starts empty.

```rust
use rstui_core::{Frame, Rect, WidgetCache};

fn draw(frame: &mut Frame<'_>, cache: &WidgetCache<[u64; 2]>,
        revisions: [u64; 2], labels: [&str; 2]) {
    let area = frame.area();
    cache.render_incremental(revisions, area, frame, |previous, panel| {
        for i in 0..2.min(usize::from(area.height)) {
            if previous.is_some_and(|key| key[i] == revisions[i]) {
                continue;
            }
            let row = Rect::new(area.x, area.y + i as u16, area.width, 1);
            panel.buffer_mut().clear_region(row);
            panel.render_widget(labels[i], row);
        }
    });
}
```

Change the revision for every edit that affects a row, including style
changes. Erase obsolete tails, set the panel cursor again if needed and
paint selection or a drag preview on the outer frame afterward. Compare
with the last **painted** key because several edits can share a draw.
If a theme change affects every cell, reset the panel buffer and redraw
all rows. Keep using `render_frame` for a full redraw on every cache miss.

The [board](../crates/rstui-kitchen-sink/src/screens/board.rs) changes
the revisions of the two columns touched by a drop. Its cursor, preview
and drop target are separate from the stored cells. See the
[full-screen measurements](benchmarking.md#incremental-panel-updates).

### Caller-owned caches: the answer to a per-frame *parse*

Windowing handles "too many rows". The dual problem is a widget whose
input is a *language* — `Markdown`, the `Mermaid`/`Structurizr`/JSON-Canvas
family — where deriving the output means **running a parser + a layout
engine over the whole source every frame**. The 120-section Markdown
example can spend more than a [1 ms frame](benchmarking.md#frame-budgets)
on parsing and layout alone. Immediate mode forbids a
retained tree, but the parse is an immutable, deterministic function of its
inputs, so the answer is the same `ScrollState` seam: a **caller-owned
cache** in your model that the widget *reads through*.

Hold a `rstui_widgets::MarkdownCache` (or `DiagramCache`) in your model
beside the `ScrollState`. Attach it with `.cache(&self.md)` or
`.diagram_cache(&self.diagrams)`. The first draw computes the layout.
Later draws with the same inputs check source equality and reuse that layout.
Call `.line_count(inner.width)` for the scroll clamp and render with the same
cache to borrow the visible rows. A cache hit and a miss produce identical
output ([ADR 0025](adr/0025-caller-owned-line-cache.md)).

## Mouse: clicks, drags, and reusable pointer gestures

The framework delivers `Event::Mouse(MouseEvent { kind, position, .. })`;
`kind` is `Down/Up/Drag(button)`, `Moved`, or `Scroll*`. Hit-testing is the
reducer's job — and it must test **what was actually rendered**, because a
real terminal does not always send an initial `Resize`, so a layout guessed
from a seed size mis-places every click.

**The geometry seam (always do this).** `view` already computes the `Rect`s
of every region. Record them, in `view`, into an interior-mutable
`Cell<Geom>` (a small `Copy` struct of the rects this frame laid out); the
reducer reads `self.geom.get()` and hit-tests against it. `view` stays a pure
projection (it only *writes its own* geometry cache); the reducer never
guesses a size. This is the one rstui mouse rule.

**Click vs. drag.** Defer the click to `Up`: on `Down` record the press
cell, on `Drag` set a `moved` flag, on `Up` it is a *click* if `!moved`
else a *drag* finished. (Drag-select → copy is the worked case;
[ADR 0012 §P1](adr/0012-widget-composition-and-layout-model.md).)

**The reusable drag-and-drop recipe.** A whole press→drag→release gesture
(reorder a list, drag a card between columns, drag a pane divider) is plain
caller-owned state and a three-call seam:

1. Keep the in-flight gesture as `Option<Drag>` model state — `{ what was
   grabbed, where the pointer is }` — mutated only in `update`.
2. `on_press(pos)`: hit-test; if it grabs something, store the `Drag` and
   **return "handled"** to *claim the gesture*; else return "ignored" so the
   default behaviour (a click, or a text selection) still runs. Returning
   ignored by default means a component opts in **purely additively** —
   nothing else changes.
3. While claimed, the host routes `on_pointer_drag(pos)` (update
   `drag.at`) and `on_release(pos)` (commit the move, or cancel if it did
   not cross a valid target) to that component instead of the
   click/selection path.
4. `view` *projects* the gesture: dim the lifted item in place, draw a
   ghost following `drag.at`, highlight the drop target. The widget owns
   nothing; clamp the ghost to the area so it stays total.

Two worked, headless-tested references implement exactly this:

- the kitchen-sink **Kanban board** — drag a card across columns
  (`crates/rstui-kitchen-sink/src/screens/board.rs`, with the host seam in
  `screens/mod.rs` + `lib.rs`: `on_press` returning *handled* diverts
  `MouseDrag`/`MouseUp` from the selection machinery to the screen);
- **`rstui-git-review`** — drag the history/diff divider to resize and
  click a commit ([docs/git-review.md](git-review.md)), the same
  `Cell<Geom>` discipline in a standalone `App`.

Copy either: the seam is the same whether the host is the kitchen-sink
shell routing to screens or an `App` handling `Event::Mouse` directly.

### Mouse-resizable layout: the ready-made `SplitPane` seam

You do **not** hand-roll the pointer→size math for a draggable split.
[`SplitPane`](widgets/navigation-and-layout.md#splitpane) ships the seam —
the divider geometry *and* the conversion — as pure accessors; the split
position stays caller-owned model state (a `Constraint`):

```rust
// model: split: Constraint   (e.g. Constraint::Length(40))
let sp = SplitPane::new(self.split).block(/* … */);
let (left, right) = sp.split(area);            // render children into these
// in update(), on Event::Mouse against the area `view` recorded:
Down(p) if sp.contains_divider(area, p) => self.resizing = true,   // 1-cell grab tolerance
Drag(p) if self.resizing => self.split = sp.resize_to(area, p),    // pure, clamped, total
Up(_)   => self.resizing = false,
```

`resize_to` returns a clamped `Constraint::Length` (both panes stay ≥1
cell; a too-small area is a no-op), so it is stable under repeated drags
and total at any size. This is the generalisation of the bespoke divider
math `rstui-git-review` used — new code should use this seam, not re-derive
it.

### Widget review: what is mouse-friendly, and how

Every widget audited for pointer use. Widgets are pure projections, so
"mouse-friendly" means **the widget exposes the pure geometry seam** an
app's reducer needs (`Rect` accessors + a pointer→state converter); the
reducer owns the drag/selection.

| Class | Widgets | Seam |
|---|---|---|
| **Resizable / drag-to-set (drag seam)** | `SplitPane` | `contains_divider` + `resize_to` (above) |
| | `Scrollbar` / `ScrollView` | draggable thumb: `thumb_rect` + `position_at` (`*_scrollbar_rect` on `ScrollView`) |
| | `Slider` | drag-to-set: `track_rect` + `value_at` (pure, clamped to `min..=max`, both axes) |
| | `Table`, `DataTable`, `VirtualTable` | `column_resize_at` on the header, then `ResizeDrag` for the motion and release |
| | `Grid`, `Drawer` | `row_resize_at` / `column_resize_at` on a grid divider or `resize_at` on the moving edge of a drawer |
| **Pure layout** (resize = change its input `Constraint`s, plain model state) | `Layout` (core), `Align`, `Flow`, `Card`, `Block` | `split` / `cell` / `inner` `Rect` accessors |
| **Click/drag hit seam** | `List` / `Tree` | `row_at(area,pos) -> Option<usize>` (border + scroll-offset aware) — click to select, press+drag to reorder |
| | `Tabs` | `tab_at(area,pos) -> Option<usize>` (variable-width, divider-aware — an even split mis-hits) |
| | `Table` | `column_rects(area)` + `header_cell_at(area,pos) -> Option<usize>` — press a header, release over another ⇒ the caller moves the column in its own `widths`+cells (pure projection: the order is yours) |
| | `DataTable` | `hit(area,pos) -> Header(col)` + `cell_rect`. Use [`move_column`](widgets/forms-and-data.md#moving-columns) for a drag. Read and edit cells by their backing `cell_index`. |
| **Pointer-navigable** (app hit-tests a `Rect` accessor; click/drag, not resize) | `Accordion`, `Sidebar`, `Menu`, `Select`, `Pagination`, `Stepper`, `Calendar`/`DatePicker`, `Link`/`Markdown` (link regions), `Modal`/`Popover`/`Drawer` (`area`/`panel` focus accessors) | the screen maps a click to an index/region against the widget's geometry; full drag-and-drop uses the pointer-gesture recipe above |
| **Decorative** (no pointer surface by design) | `Paragraph`, `Gauge`, `Badge`, `Spinner`, `Skeleton`, `Divider`, `StatusBar`, `Toast`, `Kbd`, `Avatar` | — |
| **Content selection** | `Editor` | `cell_to_doc` maps a press or drag to a logical caret. Update a `DocSelection` with `start` and `extend`, then render with `selection`. |
| **Dates and events** | `Calendar`, `DatePicker`, `DateRangePicker` | Use `day_at` on the first two. See [date range selection](widgets/forms-and-data.md#daterangepicker) for selecting a span. |
| **Plot interaction** | [Charts](widgets/charts.md) | Map a cell back to the plot, then show the selected sample or a crosshair. |

### Drag an item between views

Store an `Option<Drag<Id>>` in the model. Capture a stable identifier
from the row under the pointer. For a card, use `Drag::grab` with its
rectangle to preserve the grip point. For a room label, `Drag::new`
places the label at the pointer. A threshold of two cells tolerates
one cell of motion during a click.

1. On motion, call `move_to`. Use `ghost` to position a clipped preview.
   Highlight the destination only while it accepts the item.
2. To scroll near a boundary, apply `edge_scroll(viewport, band)` on
   a timer. The distance from the edge controls speed, so a faster
   mouse does not change the scroll rate.
3. On release, take the capture and call `finish(position)`. For
   `DragRelease::Click(id)`, check the original row. For
   `DragRelease::Drop(id)`, hit-test the release location even if
   the last motion report was elsewhere. Apply the change once.
4. Clear the capture on Escape, focus loss, resize or source removal.
   Save the viewport at press time alongside the item ID. Check it
   against the current frame before drawing the preview and again
   against the last painted layout before committing a drop. A timer
   or incoming message can draw a resized terminal before the host
   delivers the resize event. The [resize replay](benchmarking.md#resizing-during-a-drag)
   exercises this ordering.

See the [capture API](../crates/rstui-widgets/src/drag.rs), [card preview](../crates/rstui-kitchen-sink/src/screens/board.rs)
and [live channel pinning](../crates/rstui-kitchen-sink/examples/chat/pointer.rs).
Both examples keep the model intact during motion and support keyboard
alternatives.

### Find what delays a drag

In the gallery, move a card, drop it, press **F12** and select
**3 · Events**. Check press, motion and release separately. The
[local timings](devtools.md#inspect-individual-input-reports) start at
dispatch. The [PTY replay](testing.md#input-latency-and-drag-correctness)
also measures waiting for the event to reach the app and for the
corresponding screen to arrive at the reader.

| What the trace shows | First thing to check |
|---|---|
| A long press or motion handler | Capture a stable ID. Reuse the [visible layout](component-performance.md#pointer-queries) for hit testing and defer persistence until release. |
| A long wait behind previous logic | Bound the work in each [message batch](runtime.md#wake-an-idle-app-with-new-messages). Apply expensive results on a later turn. |
| A long wait behind the previous view | Check which rows and overlays changed. [The chat renderer](../crates/rstui-kitchen-sink/examples/chat/view.rs) reuses stable regions, repairs the old preview and paints the new one. Redraw normally if `Frame::reuse_region` returns false. |
| A long wait behind a terminal write | Try [one output slot with coalescing](runtime.md#overlap-input-with-terminal-output). Check the matching PTY times as well. A queued frame can still be waiting for the device. |
| A long pause before dispatch | Inspect the [write gaps and prior frame](benchmarking.md#inspect-every-input-over-1-ms). Compare [CPU time with elapsed time](benchmarking.md#rechecking-the-individual-drag-workloads) before changing the handler. |

Check individual [late reports](benchmarking.md#where-a-single-report-waited)
when a pointer occasionally jumps. A short median can coexist with a
long interruption. Keep every motion in the update measurement even
if several share a single frame.

### Resize a panel or column

Capture a [`ResizeDrag`](../crates/rstui-widgets/src/resize.rs) once
on left-button down, before deciding whether the press selects a cell
or starts a reorder. Keep that original capture for the whole gesture.
Its size calculation uses the distance from the press, so receiving
just the release produces the same size as receiving every move.

- For a [grid](widgets/overlays-and-control.md#grid) or an ordinary table,
  `sizes_at(position)` returns the two adjacent sizes. Their sum stays
  fixed. Save both with `Constraint::Length`. With zero spacing, grab the
  last cell of the first track. With spacing, grab the gap.
- For a [virtual table](widgets/forms-and-data.md#virtualtable), call
  `columns.resize(id, drag.size_at(position))`. The column keeps its ID
  and its own width limits. The table can scroll horizontally.
- For a [drawer](widgets/overlays-and-control.md#drawer), apply
  `size_at(position)` as the new length. Right and bottom edges grow
  toward the origin. Set `limits(min, max)` on the capture to keep room
  for the drawer contents or the surrounding screen.

Apply the final position on release. On Escape, terminal resize or focus
loss, discard the capture and restore any live preview. The
[gallery data grid](../crates/rstui-kitchen-sink/src/screens/data_grid.rs)
draws a guide during the drag and changes widths only on release. The
settings drawer shows its new size on each motion. The
[gesture benchmark](benchmarking.md#dragging-appointments-and-table-columns)
checks both approaches.

## Totality

Every widget clips or no-ops on a tiny, zero, or oversized area and on
out-of-range state — never panics. Your `view` therefore composes
safely at any terminal size; resize handling is automatic (the next
frame just re-splits the new `area`).

## See also

- [ADR 0012](adr/0012-widget-composition-and-layout-model.md) — the
  recorded composition decision and the residual-gap roadmap.
- [ADR 0002](adr/0002-widget-crate-boundary.md) /
  [ADR 0004](adr/0004-focus-routing-architecture.md) — the crate
  boundary and the focus model this builds on.
- `cargo run -p rstui-widgets --example gallery` — the executable,
  headless-tested flagship that demonstrates all of the above.
- Per-widget examples: `cargo run -p rstui-widgets --example <name>_demo`.
