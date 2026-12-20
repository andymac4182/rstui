# Forms & data

Form controls beyond the core set, plus the data-visualization widgets.
[Back to the component library](README.md).

---

## Slider

![Slider demo](media/slider_demo.gif)

A horizontal/vertical value selector with sub-cell eighth-block precision.

- **Companion types:** `SliderOrientation` (`Horizontal`/`Vertical`)
- **State model:** pure projection of caller-owned `value: f64` (clamped to `min..=max`) + `focused`.

```rust
Slider::default()
.value(f64) .min(f64) .max(f64) .focused(bool)
.label(impl Into<Line>) .value_label(impl Into<Line>) .orientation(SliderOrientation)
.fraction() -> f64
// drag-to-set mouse seam (pure; the reducer owns `value`):
.track_rect(area: Rect) -> Rect                       // the draggable region
.value_at(area: Rect, pos: Position) -> f64           // clamped to min..=max, total
```

Click/drag-to-set is a 2-line reducer (`on Down/Drag in track_rect ⇒
value = value_at(pos)`) — see the widget mouse-friendliness review in
[composition.md](../composition.md#widget-review-what-is-mouse-friendly-and-how).

**Demo:** `cargo run -p rstui-widgets --example slider_demo`

---

## Switch

![Switch demo](media/switch_demo.gif)

A two-state toggle with a sliding track (`[● ]` / `[ ●]`) and state labels.

- **State model:** pure projection of caller-owned `on: bool` + `focused: bool`.

```rust
Switch::default()
.on(bool) .focused(bool)
.on_label(impl Into<Line>) .off_label(impl Into<Line>)
.on_symbol(impl Into<Cow<str>>) .off_symbol(impl Into<Cow<str>>)
```

**Demo:** `cargo run -p rstui-widgets --example switch_demo`

---

## Form

![Form demo](media/form_demo.gif)

Pure layout: label + control + help rows. It renders the labels/help and hands
back the control `Rect` per field — you render the actual controls into them.

- **Companion types:** `FormField`
- **State model:** pure layout — no application state.

```rust
Form::new(fields: impl IntoIterator)
.label_width(Option<Constraint>) .row_spacing(u16)
.layout(area: Rect) -> Vec<Rect>    // one control rect per field
Form::from_slice(&[FormField])
.controls(area: Rect) -> impl Iterator<Item = Rect>
```

Use `controls` to place the fields without collecting rectangles. See [FieldFeedback](#fieldfeedback) and [ErrorSummary](#errorsummary) for linked field validation and submission state.

**Demo:** `cargo run -p rstui-widgets --example form_demo`

---

## MaskedInput

![MaskedInput demo](media/masked_input_demo.gif)

A single-line text-entry that renders a mask glyph (`•`) with a caller-owned
reveal toggle — the password sibling of [`Input`](core-set.md#input).

- **State model:** pure projection of a borrowed [`TextEdit`](../core-reference.md#textedit) + `unmasked`/`focused`.

```rust
MaskedInput::new(edit: &TextEdit)
.unmasked(bool) .mask(char) .focused(bool)
```

**Demo:** `cargo run -p rstui-widgets --example masked_input_demo`

---

## Sparkline

![Sparkline demo](media/sparkline_demo.gif)

A one-row trend of a `u64` series via eight vertical block glyphs.

- **State model:** pure projection; borrows a caller-owned `&[u64]`.

```rust
Sparkline::new(data: &[u64])
.max(Option<u64>)
```

**Demo:** `cargo run -p rstui-widgets --example sparkline_demo`

---

## BarChart

![BarChart demo](media/bar_chart_demo.gif)

Labelled value bars (vertical or horizontal) with sub-cell precision.

- **Companion types:** `Bar`, `BarChartDirection` (`Vertical`/`Horizontal`)
- **State model:** pure projection of a caller-owned bar list.

```rust
BarChart::new(bars: impl IntoIterator)
.max(Option<u64>) .direction(BarChartDirection) .bar_gap(u16) .bar_width(u16)
BarChart::from_slice(&[Bar])
.hit_test(area, position) -> Option<BarHit>
```

Pass the original chart area. A filled bar, including the fractional
edge, returns `BarHit::Bar(index)`. The label slot returns
`BarHit::Label(index)`. Borders, gaps and space beyond the filled value
return `None`. Use `hit.index()` for the input category. The
[activity example](../../crates/rstui/examples/activity.rs) uses this
to filter a table by hour.

**Demo:** `cargo run -p rstui-widgets --example bar_chart_demo`

---

## Calendar

![Calendar demo](media/calendar_demo.gif)

A month day-grid. It does **no date math** — the caller supplies the day count
and the weekday of the first — so the widget stays dependency-free and total.

- **State model:** pure projection of caller-owned calendar facts + selection.

```rust
Calendar::new(year: i32, month: u32, day_count: u32, first_weekday: u32)
.selected(Option<u32>) .today(Option<u32>) .first_weekday(u32)
.day_range(start: u32, end: u32, style: Style)
.day_at(area: Rect, pos: Position) -> Option<u32>
```

**Demo:** `cargo run -p rstui-widgets --example calendar_demo`

---

## DatePicker

![DatePicker demo](media/date_picker_demo.gif)

A closed date field that drops an opaque `Calendar` panel (the `Calendar` +
`Select` idiom).

- **State model:** pure projection of caller-owned date facts + `open`/`selected`.

```rust
DatePicker::new(year: i32, month: u32, day_count: u32, first_weekday: u32)
.open(bool) .selected(Option<u32>) .today(Option<u32>)
.day_range(start: u32, end: u32, style: Style)
.panel(area: Rect) -> Rect          // natural position below the field
.panel_in(area: Rect, screen: Rect) -> Rect
.day_at(area: Rect, screen: Rect, pos: Position) -> Option<u32>
```

Pass the same screen as the drawing buffer for clicks. `panel_in` places
the calendar above the field if necessary and can slide it left near the
right edge. The [time](calendar-app.md#timepicker) and [option](core-set.md#select)
lists use the same placement rules.

**Demo:** `cargo run -p rstui-widgets --example date_picker_demo`

---

## DescriptionList

![DescriptionList demo](media/description_list_demo.gif)

An aligned two-column key→value inspector; values wrap via `Paragraph`.

- **Companion types:** `DescriptionRow`
- **State model:** pure projection of a caller-owned `&[DescriptionRow]`.

```rust
DescriptionList::new(rows: impl IntoIterator)
.key_width(Option<Constraint>) .column_spacing(u16)
DescriptionList::from_slice(&[DescriptionRow])
```

**Demo:** `cargo run -p rstui-widgets --example description_list_demo`

---

## Badge

![Badge demo](media/badge_demo.gif)

An inline padded level-accented pill. No `Block`; it fills only the pill cells.

- **Companion types:** `BadgeLevel` (`Neutral`/`Info`/`Success`/`Warning`/`Error`)
- **State model:** pure projection of caller-owned label + level.

```rust
Badge::plain(label) // borrowed string
Badge::parts(&[&str]) // borrowed fragments
Badge::new(impl Into<Line>)
.level(BadgeLevel) .padding(u16)
```

**Demo:** `cargo run -p rstui-widgets --example badge_demo`

---

## Alert

![Alert demo](media/alert_demo.gif)

A persistent level-accented banner with an icon, title and optional wrapped
body — the non-transient sibling of [`Toast`](core-set.md#toast).

- **Companion types:** `AlertLevel` (`Info`/`Success`/`Warning`/`Error`)
- **State model:** pure projection of caller-owned title/body/level.

```rust
Alert::new(impl Into<Line>)
.level(AlertLevel) .body(impl Into<Text>) .block(Block)
Alert::plain(AlertLevel, &str)
```

**Demo:** `cargo run -p rstui-widgets --example alert_demo`

---

## Divider

![Divider demo](media/divider_demo.gif)

A one-cell-thick rule with an optional caption. No `Block`.

- **Companion types:** `DividerOrientation` (`Horizontal`/`Vertical`)
- **State model:** pure projection of an optional caller-owned label.

```rust
Divider::new()
.orientation(DividerOrientation) .label(impl Into<Line>) .border_type(BorderType)
Divider::new().label_str(" status ").label_style(style)
Divider::new().label_ref(&line)
```

A plain caption borrows the string directly. For multicolour
text, build the line once and pass it to `label_ref`.

**Demo:** `cargo run -p rstui-widgets --example divider_demo`

---

## DataTable

![DataTable demo](media/data_table_demo.gif)

The comprehensive interactive grid: sortable/filterable/groupable,
mouse-hit-testable, virtualized for fast scroll, with **any form field per
cell** — text, checkbox, switch, a dropdown, or *any* widget via
`cell_rect` — the spreadsheet pane to [`Table`](core-set.md#table)'s
aligned rows.

Boolean columns accept the same tokens across styled span boundaries and
ignore surrounding Unicode whitespace. Edit a select field with
`state.begin_edit(row, column)` and `dropdown.open(Some(option))`, then
pass `.cell_select(&dropdown)` to the table. The list borrows the visible
options. Preparing the option list and updating the projection happen in
the reducer.

Check `column_resize_at` before handling a header press. Use
`sizes_at` on release and apply both sizes with `DataColumn::set_width`.
See [the divider recipe](../composition.md#resize-a-panel-or-column).

- **Companion types:** `DataColumn`, `DataRow`, `DataTableState`,
  `CellField` (`Text`/`Checkbox`/`Switch`/`Select`), `CellSelectState`,
  `cell_truthy`, `VisualRow` (`Group`/`Data`), `DataTableHit`
  (`Header`/`Group`/`Cell`/`DropdownOption`/`Config*`), `SortDirection`
  (`Ascending`/`Descending`)
- **State model:** pure projection of caller-owned `[DataColumn]` /
  `[DataRow]` / a flattened `[VisualRow]` (from `data_table::project`, run
  by the reducer once per data/spec change) / `DataTableState` (composes
  [`ScrollState`](../core-reference.md#scroll)) / an optional editing
  [`TextEdit`](../core-reference.md#textedit) (text cell) /
  `CellSelectState` (open dropdown). A column's `CellField` picks the cell
  control; the widget renders it by **reusing** `Input`/`Checkbox`/`Switch`/
  `Select`, the cell `Line` staying the single value of record (so
  sort/filter keep working and the reducer writes edits back —
  `cell_truthy` for booleans, `CellSelectState::choose` for the dropdown).
  *Any other* widget (Slider/Radio/DatePicker/custom) renders into the rect
  from `cell_rect` — the ADR 0012 accessor escape hatch. The reducer runs
  the filter → **two-tier group/sort** pipeline (the grouping column is
  independent of the ordered multi-key sort: tier 1 lists groups by
  key/`group_direction`, tier 2 sorts rows within each by the sort keys)
  and owns every control's state; change events surface as pure
  `hit`/`cell_rect` accessors, never callbacks. A modal **config-panel
  overlay** (`.config(open)`) lets the user set the group column and the
  multi-key sort independently — hit-tested first, returning the
  `Config*` `DataTableHit`s
  ([ADR 0014](../adr/0014-comprehensive-interactive-datatable.md)).

```rust
DataColumn::new(impl Into<Line>)
.width(Constraint) .editable(bool) .field(CellField) // Text|Checkbox|Switch|Select(opts)
DataTable::new(&[DataColumn], &[DataRow], &[VisualRow], &DataTableState)
.edit(&TextEdit) .cell_select(&CellSelectState) .config(bool) .block(Block)
.column_spacing(u16) .show_header(bool) .style(Style) .header_style(Style)
.group_style(Style) .highlight_style(Style) .cursor_style(Style)
.hit(area: Rect, pos: Position) -> Option<DataTableHit>
.column_resize_at(area: Rect, pos: Position) -> Option<(usize, ResizeDrag)>
.header_rect(area: Rect, column: usize) -> Option<Rect>
.cell_rect(area: Rect, source: usize, column: usize) -> Option<Rect>
// reducer-side: the pipeline + the caller-owned group/sort state
data_table::project(&[DataColumn], &[DataRow], &DataTableState) -> Vec<VisualRow>
DataTableState::{sort_keys, set_sort_keys, push_sort, clear_sort,
                 grouped_by, set_group_by, group_direction,
                 toggle_group_direction, move_column, reorder_column}
DataColumn::cell_index(position)  // backing index after a display move
DataRow::move_cell(from, to)      // physical relocation of one cell
CellSelectState::{open, close, move_highlight, reveal, choose}
DataTable::virtualized(&dyn CellSource, &TableModel) -> VirtualTable
```

### Reusing a table projection

Keep a [`DataProjection`](../../crates/rstui-widgets/src/data_table/projection.rs)
in your model for changing queries. Rebuild after an edit or a change
to the filter, grouping, collapsed keys or sort order. For selection
and scrolling, keep using `view.rows()`.

```rust
use rstui::prelude::{DataColumn, DataProjection, DataRow, DataTableState};
use rstui::widgets::SortDirection;

let columns = ["Run", "State"].map(DataColumn::new);
let mut data = [DataRow::text(["003", "Pending"]), DataRow::text(["002", "Done"])];
let mut state = DataTableState::new();
let mut view = DataProjection::default();
state.replace_filter("pen");
state.set_sort_keys([(0, SortDirection::Ascending)]);
view.rebuild(&columns, &data, &state);
assert_eq!(view.rows().len(), 1);

if data[1].set_text(1, "Pending") {
    view.rebuild(&columns, &data, &state);
}
assert_eq!(view.rows().len(), 2);
```

Pass the slice to `DataTable::new(&columns, &data, view.rows(), &state)`.
For a generated `RowSource`, use `rebuild_source`. Each source row is
visited at most once during the rebuild. Plain rows can use `set_text`
to replace an existing cell, reusing an owned string where possible.
`toggle_collapse_ref` reuses space for group labels.

For a single memoized query,
[`ProjectionCache::with_rows`](../../crates/rstui-widgets/src/projection_cache.rs)
borrows the current result inside a closure. Hits check the slice
address and length, column count and active query. **Call `clear()`
when changing or replacing rows**, even if their length stays the same.
This invalidates the result and keeps the working storage. The owned
`project_cached` function still copies every result row and group label.

When a user flips the last sort direction the cache reverses groups of
equal values while preserving source order within ties. A change to group
order or collapse state can reuse the existing membership and sort keys.

For frequent searches on a stable table, choose `ProjectionCache::indexed()`.
The first projection prepares a 24-byte index per row, even if the initial
filter is empty. This can rule out rows without visiting every cell on
each keystroke. A candidate still has to pass the exact comparison.
Unicode rows use the ordinary text comparison. For a table that changes on
every frame, `ProjectionCache::new()` skips the extra index build.

These APIs reuse capacity. Preparing data, first edits to borrowed text,
new context-sensitive Unicode mappings and larger results can require
more memory. See the [10,000-row replay](../benchmarking.md#interactive-table-queries)
for the measured action sequences.

### Moving columns

The [Data Grid screen](../../crates/rstui-kitchen-sink/src/screens/data_grid.rs)
uses `hit` on press and release. While dragging it draws just the source
and target highlights over the cached table using `header_rect`. Both
`header_rect` and `cell_rect` skip scrolled-out columns.

A drop calls `DataTableState::move_column`. Moving a column visits
only the headers between the two positions and the active sort keys.
The original records stay in place. Grouping, sorting and the editor
follow the moved field. A draft or highlighted choice remains open
until the user confirms it. The current row projection stays valid because
the filter searches every cell. A click sorts and a drop onto empty
space cancels the gesture.

```rust
use rstui_widgets::{DataColumn, DataRow, DataTableState};

let mut columns = ["Room", "Unread", "Topic"].map(DataColumn::new);
let mut rows = [DataRow::text(["design", "3", "Review"])];
let mut state = DataTableState::new();
assert!(state.move_column(&mut columns, 2, 0));

// Positions from hit testing and editing refer to the displayed order.
let position = 0;
let cell = columns[position].cell_index(position);
rows[0].set_text(cell, "Release");
assert_eq!(rows[0].cell_text(2).as_deref(), Some("Release"));
```

Keep the moved columns for later calls to `DataTable::new`,
`DataProjection::rebuild` and `ProjectionCache::with_rows`.
After an in-place **data edit**, rebuild the projection or clear
the cache as usual. Use `DataColumn::header` for the label at the
new position. To physically reorganize the underlying data instead,
start with positional columns, move each row's cells and the column
definitions together, and call `DataTableState::reorder_column`.
Applying both methods would move the data twice. See the
[100,000-row comparison](../benchmarking.md#moving-a-column-in-a-large-table).

Use [VirtualTable](#virtualtable) for a borrowed, typed cell source with stable IDs and two-axis scrolling. `DataTable::virtualized` is a convenience constructor for that widget.

**Demo:** `cargo run -p rstui-widgets --example data_table_demo`

---

Next: [Navigation & layout](navigation-and-layout.md) ·
[Overlays & control](overlays-and-control.md) · [Core set](core-set.md) ·
[Rich rendering](rich-rendering.md)

---

## ColumnMenu

![ColumnMenu demo](media/column_menu_demo.gif)

List columns in display order with visibility, pinning and width controls.

- **Companion types** `Columns`, `Column`, `ColumnSetting`, `Pin` (`Start`, `None`, `End`)
- **State model** The application owns the column schema, scroll offset and focused index. Use the stable ID returned by `hit` to show, move, pin or resize a column.

```rust
ColumnMenu::new(&Columns)
.window(offset: usize, focus: Option<usize>)
.hit(area: Rect, pos: Position) -> Option<u64>
Column::new(id: u64, label: impl Into<String>, width: u16)
.limits(min: u16, max: u16) .pinned(Pin) .visible(bool)
Columns::restore(&mut self, saved: impl IntoIterator<Item = ColumnSetting>)
```

See [saved table layouts](../building-apps.md#group-and-save-a-table)
to restore the display order with either JSON files or SQLite.

**Demo** `cargo run -p rstui-widgets --example column_menu_demo`

---

## Combobox

![Combobox demo](media/combobox_demo.gif)

Search local choices or present remote matches in a single or multiple selection list.

- **Companion types** `Choice`, `ComboState`, `ComboAction` (`Ignored`, `Search`, `Moved`, `Selected`, `Dismiss`), `CheckState`
- **State model** The reducer owns the query, highlight, viewport and selected IDs in `ComboState`. In remote mode, call `request` on `Search` and return its ticket to `receive` or `reject`. A new query discards outstanding replies. Use `FilterBar::choices` for removable tags in selection order, including previously selected labels from other pages. Disabled choices stay out of group selection.

```rust
Choice::new(id: u64, label: impl Into<Cow<'a, str>>).detail(impl Into<Cow<'a, str>>).disabled(bool)
ComboState::new(impl IntoIterator<Item = Choice<'a>>).multiple(bool).remote(bool)
.key(KeyCode, height: usize) -> ComboAction
.choose(index: usize) -> ComboAction
.checked() -> CheckState
.request() -> ChoiceRequest
.receive(ticket, options) -> bool
.reject(ticket, error) -> bool
.selected_ids() -> &[u64]
FilterBar::choices(&ComboState).window(top, focus)
Combobox::new(&ComboState)
.placeholder(&str) .empty(&str) .highlight_style(Style) .focused(bool)
.hit(area: Rect, pos: Position) -> Option<usize>
```

**Demo** `cargo run -p rstui-widgets --example combobox_demo`

---

## ErrorSummary

![ErrorSummary demo](media/error_summary_demo.gif)

Display a scrollable list of field errors with a stable target for each row.

- **Companion types** `FormState`, `FieldMeta`, `Submission`, `SubmitBlocked` (`Busy`, `Pending`, `Invalid`)
- **State model** The caller owns the form and the active field ID. Use the ID from `hit` or `first_error` to move focus in the reducer. Match asynchronous submissions with their returned ticket.

```rust
FormState::new()
.begin_submit() -> Result<Submission, SubmitBlocked>
.finish_submit(&Submission, Result<(), String>) -> bool
.first_error() -> Option<u64>
ErrorSummary::new(&FormState)
.window(offset: usize, active: Option<u64>)
.hit(area: Rect, pos: Position) -> Option<u64>
```

**Demo** `cargo run -p rstui-widgets --example error_summary_demo`

---

## FieldFeedback

![FieldFeedback demo](media/field_feedback_demo.gif)

Show a field hint, validation progress or error next to its control.

- **Companion types** `FormState`, `FieldMeta`, `Validation`
- **State model** The application stores field values and registers stable IDs in `FormState`. Use `append`, `move_group` and `remove_group` for repeatable groups. A `link` invalidates the entire chain of dependent checks. Each linked field is visited once per change, including in cycles. Call `changed` on edits. Finishing an obsolete validation leaves the field untouched.

```rust
FormState::new()
.register(id: u64, label: impl Into<String>) -> bool
.append(group: u64, id: u64, label: impl Into<String>) -> bool
.link(input: u64, dependent: u64) -> bool
.changed(id: u64, dirty: bool) -> bool
.schedule_validation(id, deadline) -> bool
.next_deadline() -> Option<Instant>
.take_due(now) -> Option<Validation>
.start_validation(id: u64) -> Option<Validation>
.finish_validation(&Validation, Result<(), String>) -> bool
FieldFeedback::new(&FieldMeta).hint(&str)
```

**Demo** `cargo run -p rstui-widgets --example field_feedback_demo`

---

## NumberInput

![NumberInput demo](media/number_input_demo.gif)

Edit a bounded signed integer while keeping incomplete text visible.

- **Companion types** `NumberField`, `NumberError` (`Invalid`, `Outside`)
- **State model** The caller owns the committed value, bounds and [`TextEdit`](../core-reference.md#textedit) draft inside `NumberField`. Validate on commit or revert the draft.

```rust
NumberField::new(value: i64, min: i64, max: i64)
.edit() -> &mut TextEdit
.parse() -> Result<i64, NumberError>
.commit() -> Result<i64, NumberError>
.step(delta: i64) -> Result<i64, NumberError>
.revert()
NumberInput::new(&NumberField).focused(bool).invalid_style(Style)
```

**Demo** `cargo run -p rstui-widgets --example number_input_demo`

---

## RangeSlider

![RangeSlider demo](media/range_slider_demo.gif)

Select one or more ordered integer endpoints on a horizontal track.

- **Companion types** `RangeState<N>` with two handles by default, `RangeTick`, `Crossing`
- **State model** The reducer owns the handles, step and active index. Use `press` to pick a handle and `value_at` to map a drag back to the same scale. `Crossing::Clamp` stops at a neighbour, `Swap` follows the moved thumb past it and `Push` moves it too. Supply ticks in ascending order and reserve a second row for their captions.

```rust
RangeState::new(min: i64, max: i64, values: [i64; N]).step(u64).crossing(Crossing)
.key(KeyCode) -> bool
.press(area: Rect, pos: Position) -> bool
.value_at(area: Rect, x: u16) -> i64
.set(value: i64) -> bool
RangeSlider::new(&RangeState<N>).styles(track: Style, fill: Style, active: Style)
.ticks(&[RangeTick], style).segments(&[Style])
```

**Demo** `cargo run -p rstui-widgets --example range_slider_demo`

---

## ResourceStatus

![ResourceStatus demo](media/resource_status_demo.gif)

Show the state of a background request and an optional recovery hint on one line.

- **Companion types** `ResourcePhase` (`Idle`, `Loading`, `Ready`, `Refreshing`, `Stale`, `Saving`, `Failed`, `CachedError`)
- **State model** The application supplies the phase, detail and retry text. Use `rstui::phase` with a [resource cache](../building-apps.md#load-and-refresh-resources) or map your own state.

```rust
ResourceStatus::new(ResourcePhase)
.detail(&str) .retry(&str) .style(Style)
```

**Demo** `cargo run -p rstui-widgets --example resource_status_demo`

---

## VirtualTable

![VirtualTable demo](media/virtual_table_demo.gif)

Paint the visible cells of a borrowed source with pinned columns, pinned rows and range selection.

Show draggable gaps with `resize_handles(style)`. A gap between two
columns fixed to the right edge resizes the one on the right. When all
columns fit, each gap resizes the column on its left.

For a live width preview, capture the stable column ID and drag with
`column_resize_at` on press. Call `Columns::resize` with that ID and
`drag.size_at(pos)` on move and release. The [divider recipe](../composition.md#resize-a-panel-or-column)
also covers cancellation.

- **Companion types** `CellSource`, `CellValue`, `TableModel`, `Columns`, `TableQuery`, `SortKey`, `Facets`, `TableGroups`, `GroupView`, `GroupHeader`, `Aggregate`, `PageState`, `CellKey`, `CellRange`, `TableStyle`, `TableHit` (`Header`, `Resize`, `Cell`)
- **State model** Implement `CellSource` with stable row IDs, typed cells and a revision. The model owns column order, row projection and selection by ID. Call `project` when queries or data change. The default ordering needs no row index vector. Keep `top` and `left` in the reducer and call `reveal` after keyboard movement.

```rust
TableModel::new(&dyn CellSource, impl IntoIterator<Item = Column>) -> Result<TableModel, DuplicateColumn>
.project(&dyn CellSource, TableQuery<'_>)
.project_window(&dyn CellSource, Range<usize>, TableQuery<'_>, SearchMode)
.source_window() -> Range<usize>
.select(&dyn CellSource, row: usize, column: usize, extend: bool) -> bool
.step(&dyn CellSource, rows: isize, cols: isize, extend: bool) -> bool
.write_tsv(&dyn CellSource, &mut impl fmt::Write) -> Result<usize, fmt::Error>
VirtualTable::new(&dyn CellSource, &TableModel)
.offsets(top: usize, left: usize) .pinned_rows(top: usize, bottom: usize)
.page(PageState) .sort_indicators(&[SortKey]) .style(TableStyle)
.hit(area: Rect, pos: Position) -> Option<TableHit>
.resize_handles(Style)
.column_resize_at(area: Rect, pos: Position) -> Option<(u64, ResizeDrag)>
.reveal(area: Rect) -> Option<(usize, usize)>
```

For data stored in key order, `SortKey::sorted_rows(source, lo, hi)`
returns the half-open row range containing both endpoints and their
duplicates. Pass it to `project_window`. Further searches, filters
and local sorts visit only that interval. See the
[activity log](../building-apps.md#filter-a-sorted-event-log) for date
filters and the matching `Facets::rebuild_window` call.

For nested summaries, pass the filtered model to
[`TableGroups::project`](../../crates/rstui-widgets/src/virtual_table/groups.rs).
It groups by stable keys and computes `Count`, `Sum`, `Mean`, `Min` or
`Max` for each requested column. Use the group's `view(source)` as the
display source. `sort_indicators` shows the upstream ordering without
moving records out of their groups.

**Demo** `cargo run -p rstui-widgets --example virtual_table_demo`

### Child rows and details

![Expandable records](media/tree_table_demo.gif)

Implement `TreeSource` for the same source you use for a flat table.
`RowLink` identifies each parent and optional detail by stable ID. All
IDs, including detail IDs, must be unique. Return detail values from
`detail` on demand. Child order follows the input model's sort.

```rust
tree.project(&source, &input, false)?;
let rows = tree.view(&source);
display.project(&rows, TableQuery::default());
let table = VirtualTable::new(&rows, &display).tree_column(name_column);
```

Call `tree.toggle(record_id)` to expand or collapse children and
`tree.toggle_detail(record_id)` to reveal extra information independently.
Reproject the display model with the new view. The third argument to
`project` promotes missing parents' children to roots when true. Enable
this for a filtered search. A cycle or duplicate ID always returns an error
and exposes an empty view. Save and restore `collapsed()` and `details()`
in your app's settings. The same `tree_column` option works with `GroupView`.

**Demo** `cargo run -p rstui-widgets --example tree_table_demo`

### Merged cells and editing

![Staffing sheet](media/sheet_demo.gif)

Define spans by half-open ranges in the projected result before pagination.
Rebuild the layout if new filtering or column order changes what should be
grouped. Each pane clips the same logical label, including interior gaps.
Clicking any visible part of a merged cell returns its top-left stable key.
`TableLayout::step` navigates past a whole span.

```rust
TableLayout::default()
.header(level, columns, text) .footer(level, columns, text)
.merge(rows, columns) -> Result<(), SpanError>
.owner(row, column) -> (usize, usize)
.step(&mut TableModel, &dyn CellSource, rows, columns, extend)
VirtualTable::new(&source, &model)
.layout(&layout) .gutter(CheckState) .editor(&TableEditor)
.target(area, position) -> Option<TableTarget>
```

Call `model.row_check(&source, scope)` during update and pass its result to
`gutter`. On `TableTarget::All`, use `model.set_rows(&source, scope, checked)`.
Choose `RowScope::Page(page)`, `Results` or `Source` explicitly. The source
scope includes filtered records and only addresses locally available rows.
Use `toggle_row` for an individual `TableTarget::Row`.

For large contiguous selections within one source revision, use
[`RowRanges`](../building-apps.md#select-large-runs-of-records).
Attach the checks with `.row_ranges(&marks)` and pass
`marks.row_check(&source, &model, scope)` to the gutter after checking
for a stale revision. `marks.set_rows(&source, &model, scope, checked)`
updates a whole scope and `marks.toggle(&source, id)` toggles one ID.
The model's independent cell selection still controls navigation.

See [editing and clipboard handling](../building-apps.md#edit-and-paste-cells).

**Demo** `cargo run -p rstui-widgets --example sheet_demo`

---

## FacetMenu

![FacetMenu demo](media/facet_menu_demo.gif)

List each distinct value with a count and check mark. Missing values have a separate entry. The menu draws just the visible choices.

- **Companion types** `Facets`, `FacetSelection`, `FacetIndex`, `FacetValue`, `FilterStyle`, `SearchMode`.
- **State model** Rebuild counts and the filtered index on changes. Toggle `hit_test` results in the selection. An empty selection includes every row.

```rust
let index = FacetIndex::new(&counts);
let menu = FacetMenu::new(index.rows(), &selection).window(top, focus);
```

**Demo** `cargo run -p rstui-widgets --example facet_menu_demo`

---

## FilterBar

![FilterBar demo](media/filter_bar_demo.gif)

Display filter choices, grouping levels or sort priorities on one line. Each field has a close button. The same layout handles drawing and hit testing.

- **Companion types** `TableControls`, `FilterHit`, `Predicate`, `FilterStyle`.
- **State model** Supply ordered predicates from your form. Use `move_group` and `move_sort` to reorder rules and focus the returned index. Refresh the projection after a change.

```rust
let filters = FilterBar::new(&model.columns, predicates);
let groups = FilterBar::grouping(&model.columns, rules.groups());
let sorts = FilterBar::sorting(&model.columns, rules.sorts());
```

**Demo** `cargo run -p rstui-widgets --example filter_bar_demo`

---

## GeneratedForm

![GeneratedForm demo](media/generated_form_demo.gif)

Generate editable text, masked inputs, choices, bounded integers, decimal numbers and checkboxes from a set of field definitions. [JsonForm](../building-apps.md#build-a-form-from-json-schema) builds nested forms from JSON Schema and serializes typed answers. The form visits visible controls on the current wizard step and keeps the active field on screen.

- **Companion types** `FieldSpec`, `FieldKind`, `FormModel`, `FormAction`, `FieldPlacement`, `SchemaError`.
- **State model** Keep the model in the reducer. Forward key events to `model.key`, use `focus` to resolve pointer or summary hits, and respond to `FormAction::Submit` with `begin_submit`. See [the runnable wizard](../building-apps.md#generate-a-settings-wizard).

```rust
let form = FormModel::new([
    FieldSpec::new(1, "Team", FieldKind::Text).required(),
    FieldSpec::new(2, "Notify", FieldKind::Toggle).step(1),
])?;
let view = GeneratedForm::new(&form).label_width(12).compact(false);
let field_id = view.hit_test(area, pointer);
let controls = view.fields(area);
```

**Demo** `cargo run -p rstui-widgets --example generated_form_demo`

### Conditional fields

A toggle or single choice can reveal dependent fields. Reference an
earlier controller by ID. The order is by wizard step, then declaration.
A controller must have the expected kind, and a choice index must be
within its list. Invalid conditions fail at construction.

```rust
let mut form = FormModel::new([
    FieldSpec::new(1, "Use a server", FieldKind::Toggle),
    FieldSpec::new(2, "Protocol", FieldKind::choices(["Socket", "HTTP"]))
        .when_toggle(1, true).step(1),
    FieldSpec::new(3, "URL", FieldKind::Text)
        .when_choice(2, 1).required().step(1),
    FieldSpec::new(4, "Display name", FieldKind::Text).step(2),
])?;
form.set(1, "true");
form.set(2, "HTTP");
assert!(form.active(3));
```

Hiding a controller hides all its dependents. Tab, BackTab, hit testing
and the visible window follow the active fields. Empty wizard steps are
skipped. If a programmatic change closes the focused section, focus
returns to the nearest active controller.

Hidden fields keep local drafts, drop validation errors and cancel
pending checks. They require fresh checks on reopening. `form.values()`
yields active fields from every step, while `form.value(id)` can read a
hidden draft. A successful submission updates the saved baseline only
for the fields active when it started. Reset restores that baseline.

Use `form.active_count()` for the number of participating controls. The
inspector still shows hidden field IDs and their local dirty flags.
Conditional forms reserve a display index at construction. Only edits to
controllers rebuild the index. Drawing and hit testing use the same index.

---

## ResourceView

![ResourceView demo](media/resource_view_demo.gif)

Wrap a content widget with a loading placeholder, empty message, live refresh status and retry button. A failed refresh preserves the prior content. `rstui::phase` maps a cache resource to the presentation state.

- **Companion types** `ResourcePhase`, `ResourceStatus`, `ResourceAction` and `Skeleton`
- **State model** The application owns the request, value and tick. Handle `ResourceAction::Retry` in the reducer. The view returns content and retry rectangles for mouse and scroll alignment.

```rust
ResourceView::new(phase, content).detail(message).tick(tick)
    .empty(empty_label).retry("[Retry]")
pane.content_area(area)
pane.hit_test(area, position)
pane.key(event)
```

**Demo** `cargo run -p rstui-widgets --example resource_view_demo`

---

## SyncStatus

![SyncStatus demo](media/sync_status_demo.gif)

Show pending changes, a save or delivery failure, backoff or a conflict. One row fits a compact summary and complete buttons. Three rows also show a borrowed explanation and give actions their own line. See the [durable queue example](../building-apps.md#inspect-offline-delivery-and-conflicts).

- **Companion types** `SyncPhase` and `SyncAction`. The facade maps `SyncQueue` through `rstui::sync_status`.
- **State model** The reducer owns requests, discard permits and retry deadlines. Only the confirmation screen recognizes **y**. Enter and key repeats never authorize discarding an edit.

```rust
SyncStatus::new(phase: SyncPhase, pending: usize)
.attempts(u32).detail(&str).focus(Option<SyncAction>)
.styles(normal: Style, accent: Style, button: Style)
.key(KeyEvent) -> Option<SyncAction>
.hit_test(Rect, Position) -> Option<SyncAction>
```

**Demo** `cargo run -p rstui-widgets --example sync_status_demo`

---

## RepeatableForm

![RepeatableForm demo](media/repeatable_form_demo.gif)

Edit a list of records with independent field IDs, validation and focus. The sidebar follows the selected item. Below 44 columns it becomes a single heading. Only the selected editor and visible labels are drawn.

- **Companion types** `FormArray`, `ArrayError`, `ArrayHit`, `FieldSpec`, `FormModel`, `FormAction`
- **State model** The caller keeps a `FormArray`. Move items by stable ID. Page Up and Page Down select items. Tab navigates inside one item. For a click, pass both parts of `hit_test` to `focus`. See [saving a field array](../building-apps.md#edit-a-list-of-records).

```rust
use rstui_widgets::{FieldKind, FieldSpec, FormArray, RepeatableForm};

let mut recipients = FormArray::from_rows(["Iris", "Kai"].into_iter()
    .enumerate().map(|(i, name)| (i as u64, name,
        [FieldSpec::new(1, "Name", FieldKind::Text).initial(name)]))).unwrap();
recipients.move_to(1, 0);
let view = RepeatableForm::new(&recipients).sidebar(20).label_width(12);
```

**Demo** `cargo run -p rstui-widgets --example repeatable_form_demo`

---

## DateRangePicker

![DateRangePicker demo](media/date_range_picker_demo.gif)

Edit an inclusive date range across months. Optional time fields use a fixed minute step. The fields stack on narrow screens. Paint them last so an open panel can overlap the next row.

- **Companion types** `CalendarMonth`, `DateRangeValue`, `DateRangeField`, `DateRangeHit` and `DateRangeState`.
- **State model** The app owns the month facts and the range. `value()` includes edits and `committed()` returns the last accepted value. Tab accepts and moves focus. Escape restores both endpoints. Use [the range guide](../building-apps.md#edit-a-date-and-time-range) for keyboard and pointer handling.

```rust
DateRangeState::new(months: impl Into<Vec<CalendarMonth>>, days: RangeInclusive<i64>) -> Option<DateRangeState>
state.set_times(from: u16, through: u16, step: u16) -> bool
state.key(key: KeyEvent) -> bool
state.choose(hit: DateRangeHit) -> bool
DateRangePicker::new(&state).first_weekday(u32).focused(bool)
.height(width: u16) -> u16
.field_rect(area: Rect, field: DateRangeField) -> Rect
.hit(area: Rect, screen: Rect, pos: Position) -> Option<DateRangeHit>
```

**Demo** `cargo run -p rstui-widgets --example date_range_picker_demo`
