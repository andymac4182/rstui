# Overlays & control

The layout/overlay primitives and the small control affordances.
[Back to the component library](README.md).

---

## ScrollView

![ScrollView demo](media/scroll_view_demo.gif)

A clipping viewport over an oversized content `Buffer` with an automatic
`Scrollbar`. Immediate-mode: you render content into a scratch `Buffer`, then
project a window of it.

- **State model:** pure projection; borrows a caller-owned content `Buffer` + offsets.

```rust
ScrollView::new(content: &Buffer)
.offset(col: u16, row: u16) .vertical_scrollbar(bool) .horizontal_scrollbar(bool)
.viewport(area: Rect) -> Rect                       // the visible content rect
// mouse seam — hit-test, then Scrollbar::position_at for the new offset:
.vertical_scrollbar_rect(area: Rect) -> Option<Rect>
.horizontal_scrollbar_rect(area: Rect) -> Option<Rect>
```

**Demo:** `cargo run -p rstui-widgets --example scroll_view_demo`

---

## Grid

![Grid demo](media/grid_demo.gif)

A 2-D layout tiling an area into rows × columns of cells (reuses
[`Layout`](../core-reference.md#layout) per axis). Use `row_resize_at` and `column_resize_at` to
[drag a divider](../composition.md#resize-a-panel-or-column). Both return
the index of the preceding track and a `ResizeDrag`.

- **State model:** pure layout projection of caller-owned `Constraint` lists.

```rust
Grid::new(rows, columns)  / .rows(iter) / .columns(iter)
.split(area: Rect) -> Vec<Vec<Rect>>
.cell(area: Rect, row: usize, col: usize) -> Option<Rect>
Grid::from_slices(rows: &[Constraint], columns: &[Constraint])
.for_each_cell(area: Rect, impl FnMut(usize, usize, Rect))
```

**Demo:** `cargo run -p rstui-widgets --example grid_demo`

---

## Align

![Align demo](media/align_demo.gif)

Places a child `Rect` within an area on both axes — the `Modal`-centring math,
generalized. Pure layout.

- **Companion types:** `VerticalAlignment` (`Top`/`Center`/`Bottom`)
- **State model:** pure layout — no state.

```rust
Align::new()
.width(Constraint) .height(Constraint)
.horizontal(Alignment) .vertical(VerticalAlignment)
.rect(area: Rect) -> Rect
```

**Demo:** `cargo run -p rstui-widgets --example align_demo`

---

## Popover

![Popover demo](media/popover_demo.gif)

A generic anchored opaque floating panel — the shared shape `Tooltip`, `Menu`
and `Select` are built on.

- **Companion types:** `PopoverSide` (`Bottom`/`Top`/`Right`/`Left`)
- **State model:** pure projection of a caller-owned anchor `Rect`.

```rust
Popover::new()
.width(u16) .height(u16) .side(PopoverSide) .block(Block)
.placement(anchor: Rect, buffer: Rect) -> Rect
.inner(anchor: Rect, buffer: Rect) -> Rect
```

**Demo:** `cargo run -p rstui-widgets --example popover_demo`

---

## Drawer

![Drawer demo](media/drawer_demo.gif)

An edge-anchored side sheet over an opaque overlay, with an optional `Block`.
The kitchen sink uses it for the settings panel. Grab the edge facing
the content with `resize_at(overlay, pos)`, then use the captured
[`ResizeDrag`](../composition.md#resize-a-panel-or-column) to update
the width or height.

- **Companion types:** `DrawerSide` (`Left`/`Right`/`Top`/`Bottom`)
- **State model:** pure projection of a caller-owned `open: bool`.

```rust
Drawer::new()
.open(bool) .side(DrawerSide) .size(Constraint) .backdrop_style(Style)
.panel(overlay: Rect) -> Rect
.inner(overlay: Rect) -> Rect
```

**Demo:** `cargo run -p rstui-widgets --example drawer_demo`

---

## Skeleton

![Skeleton demo](media/skeleton_demo.gif)

A loading placeholder with a sweeping shimmer column — driven by a frame tick,
no wall clock.

- **Companion types:** `SkeletonShape` (`Block`/`Lines(u16)`)
- **State model:** pure projection of a caller-owned `tick: usize`.

```rust
Skeleton::new()
.tick(usize) .shape(SkeletonShape)
```

**Demo:** `cargo run -p rstui-widgets --example skeleton_demo`

---

## Avatar

![Avatar demo](media/avatar_demo.gif)

A small initials swatch (1–3 characters centred) on an accent fill.

- **State model:** pure projection of a caller-owned initials string.

```rust
Avatar::new(initials: impl Into<Cow<str>>)
.style(Style)
```

**Demo:** `cargo run -p rstui-widgets --example avatar_demo`

---

## Kbd

![Kbd demo](media/kbd_demo.gif)

An inline keycap cluster (`[Ctrl]+[K]`). No `Block`, no label. Reused by
`HelpOverlay`.

- **State model:** pure projection of a caller-owned key-label slice.

```rust
Kbd::new(keys: impl IntoIterator)
Kbd::from_slice(&keys) // borrow existing Cow<str> labels
.separator(impl Into<Cow<str>>)
.delimiters(open: impl Into<Cow<str>>, close: impl Into<Cow<str>>)
.key_style(Style)
Kbd::default().render_keys(area, buf, shortcuts.split(" / "))
```

**Demo:** `cargo run -p rstui-widgets --example kbd_demo`

---

## HelpOverlay

![HelpOverlay demo](media/help_overlay_demo.gif)

A centred opaque keybinding cheat-sheet (the `Kbd` + `Modal` idiom). The
kitchen sink's `?` panel.

- **Companion types:** `HelpEntry`
- **State model:** pure projection of a caller-owned `&[HelpEntry]`.

```rust
HelpOverlay::new(entries: &[HelpEntry])
.width(Constraint) .height(Constraint)
.separator(impl Into<Cow<str>>) .block(Block)
```

**Demo:** `cargo run -p rstui-widgets --example help_overlay_demo`

---

## KeymapView

![KeymapView demo](media/keymap_view_demo.gif)

`HelpOverlay`'s **interactive** sibling: a keybinding *table* with a
selection cursor, a per-row state (selected / capturing / disabled), an
optional id column, scroll windowing, and `hit()` for click-to-rebind —
the reusable "see and remap your keys" panel. Engine-agnostic: any
`(label, keys, state)` source drives it (no keymap-engine dependency, so
`rstui-widgets` stays `rstui-core`-only). Reuses `Kbd` for the key caps.
Used by the kitchen sink, acp-client and git-review settings panels;
adapts straight from [`rstui-keymap`](../keymaps.md)'s `keys_for`.

For a floating keymap, use `backdrop_style(dim).render_over(outer, panel, buf)`.
The view dims only the surrounding cells. Pass `outer.intersection(panel)` to
`hit` to keep the click target aligned when the panel is clipped. A regular
widget draw covers its entire area with the opaque table.

- **Companion types:** `KeymapRow`, `RowState` (`Normal`/`Selected`/`Capturing`/`Disabled`)
- **State model:** pure projection of a caller-owned `&[KeymapRow]` + the
  reducer-owned selection / capture FSM.

```rust
KeymapRow::delimited("Find", "Ctrl+F / F3", " / ")
KeymapView::new(rows: &[KeymapRow])
.header(impl Into<Line>) .footer(impl Into<Line>)
.header_str(&str) .header_style(Style)
.footer_str(&str) .footer_style(Style)
.scroll(usize) .block(Block) .separator(impl Into<Cow<str>>)
.hit(area, pos) -> Option<usize>   // click → source row
```

Use `KeymapRow::delimited` to borrow the label and the complete key
string. For example, a shortcut containing two alternatives can display
as `[Ctrl+F] [F3]` without building a list of caps. An empty string
leaves the keys column blank. Selection and capture still use
`RowState`. The [settings drawer](../../crates/rstui-kitchen-sink/src/chrome.rs)
uses this during live resize.

**Demo:** `cargo run -p rstui-widgets --example keymap_view_demo`

---

## WhichKey

![WhichKey demo](media/which_key_demo.gif)

The transient **leader-hint popup**: a small, bottom-anchored, opaque
`key → action` panel shown while a prefix/leader chord is armed — so a
sequence is *discoverable*, not memorised (the opencode / Helix /
which-key.nvim affordance). Content-sized, clamped, `max_height`-capped;
reuses `Kbd` for the caps. Engine-agnostic: a caller-owned
`&[(key, label)]` slice drives it (no keymap-engine dependency, so
`rstui-widgets` stays `rstui-core`-only). The kitchen sink feeds it from
[`rstui-keymap`](../keymaps.md)'s `continuations()` while a leader is
armed; `git-review`/`acp-client` ship no leader map so they never need
it.

- **State model:** pure projection of a caller-owned `&[(Cow, Line)]` +
  the reducer-owned armed state.

```rust
WhichKey::new(rows: &[(Cow<str>, Line)])
.title(impl Into<Line>) .block(Block)
.max_height(u16) .column_gap(u16)
.area(outer) -> Rect   // bottom-anchored, content-sized (pure)
```

**Demo:** `cargo run -p rstui-widgets --example which_key_demo`

---

## Flow

![Flow demo](media/flow_demo.gif)

A wrapped horizontal run of `Line`s — a flex-wrap pill row. Pure layout.

- **State model:** pure layout projection of a caller-owned `Line` slice.

```rust
Flow::new(items: impl IntoIterator)
.horizontal_gap(u16) .vertical_gap(u16)
.layout(area: Rect) -> Vec<Rect>    // one rect per item, wrapped
Flow::from_slice(&[Line])
Flow::plain(&[&str])
```

Use `Flow::plain` for borrowed tags or shortcuts. Rendering walks
the labels in place. Only call `layout` when you need a separate
vector of rectangles.

**Demo:** `cargo run -p rstui-widgets --example flow_demo`

---

That's the full set. Back to the [component library index](README.md), or see
how they compose into a real screen in
[`docs/composition.md`](../composition.md) and the `gallery` example.

---

## VirtualList

![VirtualList demo](media/virtual_list_demo.gif)

Draw a window of fixed or variable sized items with optional pinned ends.
Use `reversed()` to count from the bottom or right. Lines within a card retain their reading order.

- **Companion types** [`VirtualAxis`](../core-reference.md#virtualaxis), `AxisWindow`, `Placement`
- **State model** The caller owns the axis and cell offset. The paint function receives a clipped rectangle and placement for each visible item. Honor `Placement::skipped` when drawing a partially visible item.

```rust
VirtualList::new(&VirtualAxis, paint: impl FnMut(Placement, Rect, &mut Buffer))
.offset(usize) .pinned(first: usize, last: usize) .horizontal() .reversed()
.hit_test(area: Rect, pos: Position) -> Option<usize>
```

**Demo** `cargo run -p rstui-widgets --example virtual_list_demo`

---

## VirtualGrid

![VirtualGrid demo](media/virtual_grid_demo.gif)

Window two independent axes for a grid with frozen edges.

- **Companion types** [`VirtualAxis`](../core-reference.md#virtualaxis), `AxisWindow`, `Placement`
- **State model** The caller supplies row and column measurements, offsets and pinned counts. Paint receives the row and column placement in that order. The same geometry maps clicks to source indices.

```rust
VirtualGrid::new(rows: &VirtualAxis, cols: &VirtualAxis,
                 paint: impl FnMut(Placement, Placement, Rect, &mut Buffer))
.offsets(vertical: usize, horizontal: usize)
.pinned(top: usize, bottom: usize, left: usize, right: usize)
.hit_test(area: Rect, pos: Position) -> Option<(usize, usize)>
```

**Demo** `cargo run -p rstui-widgets --example virtual_grid_demo`

---

## ShortcutRecorder

![ShortcutRecorder demo](media/shortcut_recorder_demo.gif)

Capture a key sequence and show binding conflicts before committing it.

- **Companion types** `Action`, `Chord`, `KeySequence`, `Keymaps`, `BindingConflict`, `Recording` (`Ignored`, `Changed`, `Full`, `Conflict`, `Cancelled`, `Saved`)
- **State model** The app owns the draft and scoped maps in `rstui-keymap`. Pass key events to `handle` and render `&recorder`. Only accepted edits change the bindings.

```rust
ShortcutRecorder::new(Action)
.record(Chord, &Keymaps) -> Recording
.handle(KeyEvent, &mut Keymaps) -> Recording
.sequence() -> &KeySequence
.conflict() -> Option<BindingConflict>
.accept(&mut Keymaps) -> Recording
.clear()
```

**Demo** `cargo run -p rstui-keymap --example shortcut_recorder_demo`

---

## VirtualMasonry

![VirtualMasonry demo](media/virtual_masonry_demo.gif)

Pack variable-height cards into lanes. A new card goes into the shortest lane. After a measurement changes it stays in its assigned lane.

- **Companion types** `LaneLayout`, `Placement`, `Reveal`
- **State model** Keep the layout in the model. Respect `Placement::skipped` for a partial card and use the same layout for pointer targets.

```rust
LaneLayout::new(count: u16, gap: usize, heights: impl IntoIterator<Item = usize>)
.push(height: usize) -> usize
.measure(index: usize, height: usize) -> bool
.total() .locate(index) .offset_for(index, Reveal, offset, extent)
VirtualMasonry::new(&LaneLayout, paint: impl FnMut(Placement, usize, Rect, &mut Buffer))
.offset(usize) .hit_test(area, position) -> Option<usize>
```

**Demo** `cargo run -p rstui-widgets --example virtual_masonry_demo`

---

## ChannelList

![ChannelList demo](media/channel_list_demo.gif)

Display a directory of rooms with unread counts, mentions and mute state. Only visible rows call the supplied function.

- **Companion types** `Channel`, `ChannelStyle`, optional [`ComboState`](forms-and-data.md#combobox)
- **State model** Pass the length and index lookup of a filtered view. Resolve the displayed index to your stable room key before replacing or sorting the view.

```rust
ChannelList::new(len: usize, row: impl Fn(usize) -> Channel<'_>)
.offset(usize) .selected(usize) .style(ChannelStyle)
.hit_test(area: Rect, pos: Position) -> Option<usize>
```

**Demo** `cargo run -p rstui-widgets --example channel_list_demo`

---

## MessageFeed

![MessageFeed demo](media/message_feed_demo.gif)

Render a wrapping timeline with day and unread dividers, a jump to latest action and history loading, progress and retry rows.

- **Companion types** `FeedHistory<T>`, `FeedEntry`, `MessageRow`, `FeedStyle`, `FeedHit`
- **State model** The caller owns a bounded history and handles `Older`, `Retry` and `Latest` actions. Call `prepare` after a batch or a resize. A visible post keeps its line under the cursor when older posts arrive. An evicted post yields to the next surviving post.

```rust
FeedHistory::<T>::new(capacity: usize)
.push(T) .prepend(T) -> Option<T> // evicted record
.get(index) .get_mut(index) .clear()
.prepare(width: u16, height: u16) -> usize
.scroll_by(isize) .reveal(index, Reveal) .latest()
MessageFeed::new(&FeedHistory<T>).style(FeedStyle).latest_label(&str)
.hit_test(area: Rect, pos: Position) -> Option<FeedHit>
```

**Demo** `cargo run -p rstui-widgets --example message_feed_demo`

---

## ShortcutPreferences

![ShortcutPreferences demo](media/shortcut_preferences_demo.gif)

Search, change or reset the shortcuts active in a terminal app. Record an alternative for a chord the terminal intercepts, detect a conflicting prefix before saving it and see which bindings you changed.

- **Companion types** `ShortcutRecorder`, `PreferenceChange`, `ShortcutStyle`, `HeldKeys`, `Keymaps` and `rstui::ShortcutSettings`
- **State model** Keep the panel and maps in the application. Call `refresh` after external keymap changes. Render `&panel` to read its retained labels and visible rows.

```rust
ShortcutPreferences::new(&maps).descriptions(describe)
panel.set_filter(text)
panel.handle_event(&event, now_ms, &mut maps, area)
panel.hit_test(area, point)
panel.record(append)
```

**Demo** `cargo run -p rstui-keymap --example shortcut_preferences_demo`
