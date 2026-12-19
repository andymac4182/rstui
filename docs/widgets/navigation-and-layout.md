# Navigation & layout

Menus, command palette, breadcrumbs, the structural split/accordion/card
containers, the navigation rail and the progress widgets.
[Back to the component library](README.md).

---

## Menu

![Menu demo](media/menu_demo.gif)

An opaque action list with key hints, separators and disabled rows (reuses
[`List`](core-set.md#list)).

- **Companion types:** `MenuItem`
- **State model:** pure projection of caller-owned items + `highlight`/`offset`.

```rust
Menu::new(items: impl IntoIterator)
.highlight(Option<usize>) .offset(usize) .block(Block)
```

**Demo:** `cargo run -p rstui-widgets --example menu_demo`

---

## CommandPalette

![CommandPalette demo](media/command_palette_demo.gif)

A centred opaque fuzzy-command panel — the worked composition of `Input` +
`List` + `Block` + `clear_region`. Filtering/ranking is the reducer's job; the
widget projects the query and the already-filtered results.

- **State model:** pure projection of a borrowed [`TextEdit`](../core-reference.md#textedit) query + a result slice + `highlight`/`offset`.

```rust
CommandPalette::new(query: &TextEdit, results: &[Line])
.highlight(usize) .offset(usize) .focused(bool)
.prompt(impl Into<Cow<str>>) .width(Constraint) .height(Constraint)
.area(overlay: Rect) -> Rect
```

For a search over a fixed catalog, keep the original lines and project the
matching indices. Offset and highlight both refer to the filtered order.

```rust
CommandPalette::new(&query, &[])
    .highlight(selected)
    .offset(first_visible)
    .render_lines(area, buf, matches.iter().map(|&i| &catalog[i]));
```

**Demo:** `cargo run -p rstui-widgets --example command_palette_demo`

---

## Tooltip

![Tooltip demo](media/tooltip_demo.gif)

A small opaque popup anchored beside a control, flipping side when near an
edge.

- **State model:** pure projection of caller-owned text + an anchor `Rect`.

```rust
Tooltip::new(impl Into<Text>)
.block(Block)
.placement(anchor: Rect, buffer: Rect) -> Rect
```

**Demo:** `cargo run -p rstui-widgets --example tooltip_demo`

---

## Breadcrumb

![Breadcrumb demo](media/breadcrumb_demo.gif)

A one-row path strip with a separator; the last/selected segment is
emphasized and middle segments elide to `…` when space is tight.

- **State model:** pure projection of a caller-owned segment slice + optional `selected`.

```rust
Breadcrumb::new(segments: &[Line])
.selected(Option<usize>) .separator(char) .emphasis_style(Style)
.crumb_at(area: Rect, pos: Position) -> Option<usize>
```

**Demo:** `cargo run -p rstui-widgets --example breadcrumb_demo`

---

## SplitPane

![SplitPane demo](media/split_pane_demo.gif)

Divides an area into two panes by a caller-owned `Constraint` — pure layout.
The resize state (the constraint) lives in your model.

- **State model:** pure layout projection of a caller-owned `Constraint`.

```rust
SplitPane::new(Constraint) / ::horizontal(Constraint) / ::vertical(Constraint)
.divider(char)
.split(area: Rect) -> (Rect, Rect)
.divider_rect(area: Rect) -> Rect
// mouse-resize seam (pure; the reducer owns the drag):
.contains_divider(area: Rect, pos: Position) -> bool   // 1-cell grab tolerance
.resize_to(area: Rect, pos: Position) -> Constraint    // clamped Length, total
```

Mouse-resize is a 3-line reducer — see the recipe + the full widget
mouse-friendliness review in
[composition.md](../composition.md#mouse-resizable-layout-the-ready-made-splitpane-seam).

**Demo:** `cargo run -p rstui-widgets --example split_pane_demo`

---

## Accordion

![Accordion demo](media/accordion_demo.gif)

A stack of titled collapsible sections — pure layout, no child widgets. The
expanded/height state per section is caller-owned.

- **Companion types:** `AccordionSection`
- **State model:** pure layout projection of caller-owned sections (each with `expanded`/`body_height`).

```rust
Accordion::new(sections: impl IntoIterator)
.header_style(Style)
.layout(area: Rect) -> Vec<Option<Rect>>   // None = collapsed section
Accordion::from_slice(&[AccordionSection])
.bodies(area: Rect) -> impl Iterator<Item = Option<Rect>>
```

**Demo:** `cargo run -p rstui-widgets --example accordion_demo`

---

## Card

![Card demo](media/card_demo.gif)

A titled container with header/footer rows — a thin `Block` composition.

- **State model:** pure projection of caller-owned title/header/footer.

```rust
Card::new()
.header_str(&str) .footer_str(&str) // borrowed plain labels
.header_parts(&[&str]) .footer_parts(&[&str])
.title(impl Into<Cow<str>>) .header(impl Into<Line>) .footer(impl Into<Line>)
.inner(area: Rect) -> Rect
.header_str(&str) .footer_str(&str)
```

**Demo:** `cargo run -p rstui-widgets --example card_demo`

---

## Sidebar

![Sidebar demo](media/sidebar_demo.gif)

A navigation rail (icon + label, collapsible groups) in expanded or narrow
mode (reuses [`List`](core-set.md#list)). The kitchen sink's left rail.

- **Companion types:** `SidebarItem`
- **State model:** pure projection of caller-owned items + `selected`/`offset`/`collapsed`.

```rust
Sidebar::new(items: impl IntoIterator)
.selected(Option<usize>) .offset(usize) .collapsed(bool)
```

**Demo:** `cargo run -p rstui-widgets --example sidebar_demo`

---

## Stepper

![Stepper demo](media/stepper_demo.gif)

Wizard progress steps (numbered / checkmark) on one row or column.

- **Companion types:** `Step`, `StepperOrientation` (`Horizontal`/`Vertical`)
- **State model:** pure projection of caller-owned steps + `current` index.

```rust
Stepper::new(steps: impl IntoIterator)
.current(usize) .orientation(StepperOrientation)
Stepper::from_slice(&[Step])
```

**Demo:** `cargo run -p rstui-widgets --example stepper_demo`

---

## Pagination

![Pagination demo](media/pagination_demo.gif)

A windowed pager (`‹ 1 … 4 [5] 6 … ›`). No lifetime.

- **State model:** pure projection of caller-owned `page` (0-based) + `page_count`.

```rust
Pagination::new(page: usize, page_count: usize)
.siblings(usize)
```

With unknown totals, keep a `PageState` in the model, update it with `received(total, has_more)` and use `advance` or `previous`. When a page count is available `pagination()` returns a configured widget.

**Demo:** `cargo run -p rstui-widgets --example pagination_demo`

---

Next: [Overlays & control](overlays-and-control.md) · [Core set](core-set.md) ·
[Rich rendering](rich-rendering.md) · [Forms & data](forms-and-data.md)

---

## PageControls

![PageControls demo](media/page_controls_demo.gif)

Show the current page, available navigation and rows per page in a single line. For unknown totals the server controls whether the next page is available.

- **Companion types** `PageAction`, `PageState`.
- **State model** Use `hit_test` or keyboard input to choose an action. A true return from `page.apply(action)` means you should update the data window. Keep opaque cursors in the page loader.

```rust
let view = PageControls::new(page).sizes(&[10, 25, 50]).focus(Some(PageAction::Next));
let action = view.hit_test(area, pointer);
```

**Demo** `cargo run -p rstui-widgets --example page_controls_demo`

---

## RouteOutlet

![RouteOutlet demo](media/route_outlet_demo.gif)

Reserve the body of a screen under a breadcrumb and a segmented switch. Nest another outlet or a `ResourceView` for loading, empty and error states. Empty header rows take no space.

- **Companion types** `RouteHit`, `Tabs`, `Breadcrumb` and [typed navigation](../building-apps.md#open-a-link-and-guard-navigation).
- **State model** Keep path labels, selection, history and focus in the reducer. Pointer actions return original label indices after clipping or elision.

```rust
RouteOutlet::new(path: &[Line], body: impl Widget)
.sections(&[Line], active: usize)
.styles(bar: Style, emphasis: Style, selection: Style)
.content_area(Rect) -> Rect
.hit_test(Rect, Position) -> Option<RouteHit>
.key(KeyEvent) -> Option<RouteHit>
```

**Demo** `cargo run -p rstui-widgets --example route_outlet_demo`
