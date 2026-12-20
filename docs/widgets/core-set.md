# Core set

The foundational widgets. Containers, text, the 1-D/2-D selection family, the
form controls, the overlay primitives. [Back to the component library](README.md).

---

## Block

![Block demo](media/block_demo.gif)

The foundational container: optional borders (any side, any of four styles), a
styled fill, padding, and a clipped titled `Line`. Almost every other widget
takes an optional `Block`.

- **Companion types:** `Borders` (bitset), `BorderType` (`Plain`/`Rounded`/`Double`/`Thick`), `BorderSet`, `Padding`
- **State model:** owns nothing — pure decoration configured by the caller.

```rust
Block::new() / Block::bordered()
.borders(Borders) .border_type(BorderType) .border_style(Style)
.title_parts(&[&str]) .title_padded(&str)
.bottom_title_str(&str) .bottom_title_ref(&line)
.bottom_title_parts(&[&str]) .bottom_title_padded(&str) .bottom_title_alignment(Alignment)
.title(impl Into<Line>) .title_ref(&line) .title_str(&str) .style(Style) .padding(Padding)
.inner(area: Rect) -> Rect          // the content rect inside borders+padding
.render_ref(area: Rect, &mut Buffer)
.render_opaque(area: Rect, &mut Buffer)
```

`block.inner(area)` is the canonical nesting move: frame with the block, then
render content into the returned inner `Rect`.

For changing captions and keyboard hints, use `title_str` and `bottom_title_str`
to borrow both strings. The `_ref` methods borrow a prepared styled line.
The `_parts` variants draw fragments in order, and `_padded` draws a space
on each side. All four avoid building a span vector inside the draw loop.

Use `render_opaque` when the panel owns its entire area. It replaces the glyphs and attributes underneath the panel.

**Demo:** `cargo run -p rstui-widgets --example block_demo`

---

## Paragraph

![Paragraph demo](media/paragraph_demo.gif)

Multi-line text with soft word-wrap, scroll, alignment and an optional framing
`Block`. The general-purpose text body.

- **Companion types:** `Wrap { trim: bool }`
- **State model:** pure projection of caller-owned `Text` + scroll offset.

```rust
Paragraph::new(impl Into<Text>)
Paragraph::from_lines(&lines)         // borrow a slice of styled rows
Paragraph::render_wrapped(text, wrap, style, area, buf) // plain, left aligned
Paragraph::from_text(&text)          // borrow a prepared Text across frames
.block(Block) .wrap(Wrap) .scroll(impl Into<Position>) .scroll_rows(usize) .alignment(Alignment)
.line_count(width: u16) -> usize     // wrapped line count, for scroll math
Paragraph::plain(&str)
```

Use `plain` for one borrowed string and `from_text` for a prepared styled
document. For large indexed logs, `from_lines(&lines).scroll_rows(first)`
jumps directly to the first visible source row when wrapping is off.
Wrapped paragraphs scroll by visual row and need to find the preceding
breaks. Use `Buffer::set_runs` to draw a single row from borrowed
`(&str, Style)` pairs with a horizontal offset. `Buffer::set_str_clipped`
returns the logical next column even when part of the row is off screen.

**Demo:** `cargo run -p rstui-widgets --example paragraph_demo`

---

## List

![List demo](media/list_demo.gif)

A vertical scrollable single-select column with a highlight bar/gutter. The
1-D selection primitive `Menu`, `Select` and `Sidebar` reuse.

- **Companion types:** `ListItem`
- **State model:** pure projection of caller-owned `selected: Option<usize>` and `offset: usize`.

```rust
List::new(items: impl IntoIterator)
List::default().render_span_rows(area, buf, labels) // iterator of span arrays
List::from_slice(&items)             // borrow prepared ListItem rows
List::plain(&labels)                 // borrow a slice of &str
.highlight_symbol(impl Into<Cow<str>>) .highlight_style(Style)
.selected(Option<usize>) .offset(usize)
.row_at(area: Rect, pos: Position) -> Option<usize>  // click/drag hit seam (border+offset aware)
```

Use `List::plain` for single-line labels. Rendering borrows visible labels
and lets the caller reuse the slice. Selection, scrolling and pointer
positions use the same row indices as `List::from_slice`.

**Demo:** `cargo run -p rstui-widgets --example list_demo`

---

## Tabs

![Tabs demo](media/tabs_demo.gif)

A one-row horizontal title strip with one selected — `List`'s pure-projection
model on the other axis.

- **State model:** pure projection of caller-owned `selected: Option<usize>`.

```rust
Tabs::new(titles: impl IntoIterator)
.selected(Option<usize>) .highlight_style(Style) .divider(impl Into<Span>)
.tab_at(area: Rect, pos: Position) -> Option<usize>  // variable-width hit seam (not an even split)
Tabs::from_labels(&[&str]) // borrowed plain labels
Tabs::from_slice(&[Line])
Tabs::segmented_labels(&[&str], selected: usize)
Tabs::segmented(&[Line], selected: usize) // selected padding and automatic scrolling
.key(KeyEvent) -> Option<usize>           // Left, Right, Home or End
```

**Demo:** `cargo run -p rstui-widgets --example tabs_demo`

---

## Gauge

![Gauge demo](media/gauge_demo.gif)

A horizontal progress bar — the first widget to render at **sub-cell
precision** (fractional eighth-block glyphs).

- **State model:** pure projection of caller-owned `ratio: f64` (clamped `0.0..=1.0`).

```rust
Gauge::default()
.ratio(f64) .label(impl Into<Span>) .gauge_style(Style)
```

**Demo:** `cargo run -p rstui-widgets --example gauge_demo`

---

## Scrollbar

![Scrollbar demo](media/scrollbar_demo.gif)

A track-and-thumb scroll indicator along one edge; the visible companion to
`List`/`Paragraph` scrolling. No lifetime — every part is a single `char`.

- **Companion types:** `ScrollbarOrientation` (`VerticalRight`/`VerticalLeft`/`HorizontalBottom`/`HorizontalTop`)
- **State model:** pure projection of caller-owned content/viewport lengths + position (pairs with [`ScrollState`](../core-reference.md#scroll)).

```rust
Scrollbar::default()
.content_length(usize) .viewport_length(usize) .position(usize)
.orientation(ScrollbarOrientation)
// draggable-thumb mouse seam (pure; the reducer owns the scroll position):
.thumb_rect(area: Rect) -> Rect                 // exactly the painted thumb
.position_at(area: Rect, pos: Position) -> usize // clamped, total
```

The thumb is mouse-draggable in a 3-line reducer — see the widget
mouse-friendliness review in
[composition.md](../composition.md#widget-review-what-is-mouse-friendly-and-how).

**Demo:** `cargo run -p rstui-widgets --example scrollbar_demo`

---

## Spinner

![Spinner demo](media/spinner_demo.gif)

A one-cell animated busy indicator and the first consumer of the
`Frame::count()` animation clock.

- **State model:** pure projection of a caller-owned `tick: usize` (frame index — *not* a wall clock).

```rust
Spinner::default()
.tick(usize) .frames(&[char])
.glyph() -> Option<char>
```

**Demo:** `cargo run -p rstui-widgets --example spinner_demo`

---

## FpsCounter

![FpsCounter demo](media/fps_counter_demo.gif)

A live render-rate readout — one line to make any app's frame performance
visible. A pure projection of a caller-owned `FpsMeter`; the widget samples
the borrowed meter as it renders, so a drop-in `FpsCounter::new(&self.fps)`
per frame is the whole feature.

- **State model:** pure projection of a caller-owned `FpsMeter` (the §P1
  interior-mutable caller-owned-state pattern, like `ScrollState`).
- **Sampling** groups fast frames into intervals of at least 4 ms. The
  label starts at `--- fps` and grows past three digits at 1,000 fps.
  Format the meter with `Display` to write into a reusable string.

```rust
FpsMeter::new()              // own one on your model
FpsCounter::new(&meter)
.style(Style) .prefix(&str)
// meter.fps() -> Option<f32> ; meter.label() -> String
```

**Demo:** `cargo run -p rstui-widgets --example fps_counter_demo`

---

## Table

![Table demo](media/table_demo.gif)

A column-aligned grid with an optional fixed header and single-row selection —
the 2-D generalization of `List`, reusing the `Constraint` divider for column
widths.

Press a header divider to [resize two adjacent columns](../composition.md#resize-a-panel-or-column).
`column_resize_at(area, pos)` returns the first column index and a `ResizeDrag`.
Use `header_cell_at` for header presses outside those handles.

- **Companion types:** `Row`, `TableColumnFit` (`Manual`/`Proportional`/`Balanced`)
- **State model:** pure projection of caller-owned rows + `selected`/`offset`.

```rust
Table::new(rows, widths)
.header(Row) .selected(Option<usize>) .offset(usize)
.highlight_symbol(impl Into<Cow<str>>) .column_spacing(u16)
.wrap_cells(bool) .column_fit(TableColumnFit)
// column mouse seam (pure; faithful to render, drift-tested):
.column_rects(area: Rect) -> Vec<Rect>
.header_cell_at(area: Rect, pos: Position) -> Option<usize>  // press→drag a header to reorder
Table::from_slice(&[Row], impl IntoIterator<Item = Constraint>)
Table::borrowed(&[Row], &[Constraint]).header_ref(&Row)
.for_each_column(area: Rect, impl FnMut(usize, Rect))
```

The borrowed constructor shares both the constraint slice and the rows. For data generated on demand, see [VirtualTable](forms-and-data.md#virtualtable).

**Demo:** `cargo run -p rstui-widgets --example table_demo`

---

## Checkbox

![Checkbox demo](media/checkbox_demo.gif)

A single-line labelled control with checked, unchecked and mixed states.

- **Companion types** `CheckState` (`Unchecked`, `Checked`, `Mixed`)
- **State model** The caller owns the state and focus. Use `checked(bool)` for a binary choice and `state` for a group of options.

```rust
Checkbox::new(impl Into<Line>)
.checked(bool) .focused(bool)
.checked_symbol(impl Into<Cow<str>>) .unchecked_symbol(impl Into<Cow<str>>)
.focus_style(Style)
Checkbox::plain(&str)
.state(CheckState) .mixed_symbol(impl Into<Cow<str>>)
```

**Demo:** `cargo run -p rstui-widgets --example checkbox_demo`

---

## Button

![Button demo](media/button_demo.gif)

A single-line centred focusable *action* label — the first control with **no
data**: a pure projection of only a caller-owned `focused` bool. The press
action is the reducer's concern.

- **State model:** pure projection of caller-owned `focused: bool`.

```rust
Button::new(impl Into<Line>)
.focused(bool) .alignment(Alignment) .focus_style(Style)
Button::plain(&str)
```

**Demo:** `cargo run -p rstui-widgets --example button_demo`

---

## Radio

![Radio demo](media/radio_demo.gif)

A single-line labelled *exclusive-choice* control — the exclusive-selection
sibling of `Checkbox`. Exactly-one-per-group is the caller's invariant, not
the widget's.

- **State model:** pure projection of caller-owned `selected: bool` and `focused: bool`.

```rust
Radio::new(impl Into<Line>)
.selected(bool) .focused(bool)
.selected_symbol(impl Into<Cow<str>>) .unselected_symbol(impl Into<Cow<str>>)
Radio::plain(&str)
```

**Demo:** `cargo run -p rstui-widgets --example radio_demo`

---

## Input

![Input demo](media/input_demo.gif)

A single-line text-entry field — the first text-edit/cursor widget and the
first `focus` consumer. Renders a (non-terminal) caret and a stateless
caret-following horizontal scroll.

- **Companion types:** `Extmark` (styled char-range overlays)
- **State model:** pure projection of a borrowed caller-owned [`TextEdit`](../core-reference.md#textedit) + `focused`.

```rust
Input::new(edit: &TextEdit)
.focused(bool) .placeholder(impl Into<Cow<str>>) .cursor_style(Style)
.extmarks(&[Extmark])
```

**Demo:** `cargo run -p rstui-widgets --example input_demo`

---

## Modal

![Modal demo](media/modal_demo.gif)

A centred opaque dialog with an optional `Block`, sized by `Constraint` — the
*visual* half of the modal-focus model (the focus half is your
[`FocusRing`](../core-reference.md#focus) scope stack). Built on
`Buffer::clear_region`.

- **State model:** pure projection; the open/closed flag and trapped focus live in your model.

```rust
Modal::new()
.width(Constraint) .height(Constraint) .block(Block) .backdrop_style(Style)
.area(overlay: Rect) -> Rect        // the modal's own rect (centred)
.inner(overlay: Rect) -> Rect       // content rect inside it
```

**Demo:** `cargo run -p rstui-widgets --example modal_demo`

---

## StatusBar

![StatusBar demo](media/status_bar_demo.gif)

A one-row strip with left/centre/right-anchored `Line` segments — the
multi-anchor layout primitive (used by the kitchen sink footer).

- **State model:** pure projection of caller-owned segments.

```rust
StatusBar::new()
.left(impl Into<Line>) .center(impl Into<Line>) .right(impl Into<Line>)
bar.render_ref(area, &mut buf) // reuse all three prepared labels
StatusBar::render_spans(area: Rect, &mut Buffer, Style, [&[Span]; 3])
```

**Demo:** `cargo run -p rstui-widgets --example status_bar_demo`

---

## Toast

![Toast demo](media/toast_demo.gif)

A corner-anchored opaque stack of transient notifications (newest first).
Expiry/dismissal is the reducer's job — the widget only projects the live list.

- **Companion types:** `ToastMessage`, `ToastLevel` (`Info`/`Success`/`Warning`/`Error`), `ToastCorner`
- **State model:** pure projection of a caller-owned `&[ToastMessage]`.

```rust
let messages = [ToastMessage::plain(ToastLevel::Info, "Moved to Review")];
let toast = Toast::new(&messages)
    .width(Constraint::Length(32))
    .gap(1)
    .max_visible(4)
    .corner(ToastCorner::TopRight);
```

Use `ToastMessage::plain` to borrow a label or multiline text directly.
`ToastMessage::new` accepts a styled `Line` for rich content.

**Demo:** `cargo run -p rstui-widgets --example toast_demo`

---

## Tree

![Tree demo](media/tree_demo.gif)

A single-select column of indented, expand/collapse rows. The caller supplies
a *flattened* list with depth + expanded flags — the tree shape and toggling
live in your model.

- **Companion types:** `TreeItem`, `TreeGuides` (`None`/`Blanks`/`Lines`)
- **State model:** pure projection of caller-owned flattened `TreeItem`s + `selected`/`offset`.

```rust
Tree::default().indent(2).render_span_rows(area, buf, rows) // (depth, Option<bool>, spans)
Tree::new(items: impl IntoIterator)
.selected(Option<usize>) .offset(usize) .guides(TreeGuides)
.row_at(area: Rect, pos: Position) -> Option<usize>  // flattened-visible click hit seam
Tree::from_slice(&[TreeItem])
```

**Demo:** `cargo run -p rstui-widgets --example tree_demo`

---

## Select

![Select demo](media/select_demo.gif)

A single-line dropdown with an opaque anchored option panel (reuses `List` for
the panel). A worked composition example.

- **State model:** pure projection of caller-owned `open`/`selected`/`highlight`/`offset`.

```rust
Select::new(options: impl IntoIterator)
.open(bool) .selected(Option<usize>) .highlight(Option<usize>) .offset(usize)
.placeholder(impl Into<Cow<str>>) .block(Block)
.panel(area: Rect) -> Rect          // natural position below the field
.panel_in(area: Rect, screen: Rect) -> Rect
.option_at(area: Rect, screen: Rect, pos: Position) -> Option<usize>
Select::from_slice(&[Line])
```

**Demo:** `cargo run -p rstui-widgets --example select_demo`

---

Next: [Rich rendering](rich-rendering.md) · [Forms & data](forms-and-data.md) ·
[Navigation & layout](navigation-and-layout.md) ·
[Overlays & control](overlays-and-control.md)
