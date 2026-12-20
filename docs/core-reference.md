# `rstui-core` reference

`rstui-core` is the dependency-free substrate every other crate builds on.
Every public type is a **pure value** — total, panic-free, no terminal, no
async, no clock. This page is the API reference, by module.

> Convention used below: only the public surface is shown, signatures
> condensed. "Total" means *arbitrary input never panics and never leaves an
> invalid state* — it is a guarantee, not a hope ([ADR 0012](adr/0012-widget-composition-and-layout-model.md)).

- [Geometry](#geometry) · [Style](#style) · [Stylize](#stylize) ·
  [Layout](#layout) · [Buffer](#buffer) · [Backend](#backend) ·
  [Terminal](#terminal) · [Event](#event) · [EventSource](#eventsource) ·
  [Widget](#widget) · [Text](#text) · [TextEdit](#textedit) ·
  [TextArea](#textarea) · [Scroll](#scroll) · [Selection](#selection) ·
  [Focus](#focus)

## Geometry

`module rstui_core::geometry`. Origin `(0,0)` is top-left; x grows right, y
grows down. Constructors clamp so edges never overflow `u16`.

```rust
struct Position { x: u16, y: u16 }
Position::ORIGIN; Position::new(x, y); From<(u16,u16)>

struct Size { width: u16, height: u16 }
Size::new(w, h); size.area() -> u32; size.is_empty() -> bool

struct Margin { horizontal: u16, vertical: u16 }
Margin::new(h, v)

struct Rect { x: u16, y: u16, width: u16, height: u16 }
Rect::ZERO; Rect::new(x,y,w,h); Rect::from_size(size)
rect.area() -> u32                rect.is_empty() -> bool
rect.left()/right()/top()/bottom() -> u16   // half-open: right/bottom exclusive
rect.position() -> Position       rect.size() -> Size
rect.contains(pos) -> bool        rect.intersects(other) -> bool
rect.intersection(other) -> Rect  // zero-area if disjoint
rect.union(other) -> Rect
rect.inner(margin) -> Rect        // shrink; zero-area if margin too large
rect.positions() -> impl Iterator<Item = Position>   // row-major
```

`Rect` is the universal currency: `Layout::split` returns `Rect`s, every
widget renders into a `Rect`, container widgets expose `.inner(area) -> Rect`
so you nest by passing the child rect — there is no parent/child object graph.

## Style

`module rstui_core::style`.

```rust
enum Color {
    Reset,
    Black, Red, Green, Yellow, Blue, Magenta, Cyan, Gray,
    DarkGray, LightRed, LightGreen, LightYellow,
    LightBlue, LightMagenta, LightCyan, White,
    Indexed(u8),        // 256-color palette
    Rgb(u8, u8, u8),    // 24-bit truecolor
}

struct Modifier(/* bitset */);
Modifier::{EMPTY, BOLD, DIM, ITALIC, UNDERLINED, SLOW_BLINK,
           RAPID_BLINK, REVERSED, HIDDEN, CROSSED_OUT}
m.contains(o) / m.is_empty() / m.union(o) / m.difference(o)   // + BitOr

struct Style { fg: Option<Color>, bg: Option<Color>,
               add_modifier: Modifier, sub_modifier: Modifier }
Style::new()                 // changes nothing (unset = inherit)
Style::reset()               // explicit reset to terminal default
.fg(c) .bg(c) .add_modifier(m) .remove_modifier(m)
.patch(other) -> Style       // overlay `other` on top of `self`
```

`Style` is a *patch*, not an absolute: unset colors inherit, and modifiers are
split into add/remove sets so partial styles compose predictably. A cell's
final style is `text.style` ▸ `line.style` ▸ `span.style` (see [Text](#text)).

## Stylize

`module rstui_core::stylize`. One blanket trait giving fluent shorthands to
anything that carries a `Style` (`&str`, `String`, `Span`, `Line`, `Text`,
`Style`).

```rust
"error".red().bold()                 // -> Span
Line::raw("info").cyan().on_blue()   // -> Line
```

Every named color has a foreground form (`.red()`) and a background form
(`.on_red()`); every modifier has an on form (`.bold()`) and an off form
(`.not_bold()`). Plus `.fg(c)`, `.bg(c)`, `.reset()`,
`.add_modifier(m)`, `.remove_modifier(m)`.

## Layout

`module rstui_core::layout`. Deterministic, integer-only rectangle division —
no float rounding, no constraint solver.

```rust
enum Alignment { Left, Center, Right }            // default Left
enum Direction { Horizontal, Vertical }           // default Vertical; .opposite()

enum Constraint {
    Length(u16),        // exact cells
    Percentage(u16),    // 0..=100 of the span
    Ratio(u32, u32),    // numerator / denominator
    Min(u16),           // at least; absorbs leftover
    Max(u16),           // at most; absorbs leftover
    Fill(u16),          // weighted share of leftover
}
From<u16> for Constraint  // u16 -> Length

struct Layout { /* direction, constraints, margins, spacing */ }
Layout::new(dir, constraints) / Layout::vertical(cs) / Layout::horizontal(cs)
.direction(d) .constraints(cs) .margin(n)
.horizontal_margin(n) .vertical_margin(n) .spacing(n)
.split(area) -> Vec<Rect>
.areas::<N>(area) -> [Rect; N]      // destructure into a fixed array
.for_each_rect(area, |rect| { ... }) // visit in order without collecting
```

Layouts store up to eight constraints inline. Keep larger layouts in the
model. `split` returns an owned vector. Use `split_into(area, &mut output)`
to reuse a vector, or `for_each_rect` to consume rectangles directly.

`LayoutScratch::default()` keeps the first 16 working slots inline during
a split and grows a reusable buffer beyond that. Call
`for_each_rect(direction, area, spacing, constraints, emit)` with an exact
size iterator of constraints. Pass an inset area for margins.

The resolution algorithm (documented and reproducible): reserve spacing →
resolve fixed constraints and `Min` floors → distribute leftover by weight →
scale down proportionally on overflow → hand the rounding remainder to the
last segment so sizes always sum to the span exactly.

```rust
let [header, body, footer] = Layout::vertical([
    Constraint::Length(1),
    Constraint::Fill(1),
    Constraint::Length(1),
]).areas(area);
```

## Buffer

`module rstui_core::buffer`. A row-major grid of `Cell`s covering a `Rect`.
**Every method is bounds-safe and panic-free** — out-of-bounds writes are
silently ignored. This is the contract third-party widgets build on.

```rust
struct Cell { symbol: char, fg: Color, bg: Color, modifier: Modifier }
Cell::EMPTY; Cell::new(symbol)
cell.apply_style(style) / cell.style() -> Style / cell.reset()

struct Buffer { /* area + cells */ }
Buffer::empty(area) / Buffer::filled(area, cell)
buf.area() -> Rect            buf.cells() -> &[Cell]
buf.get(pos) -> Option<&Cell> buf.get_mut(pos) -> Option<&mut Cell>

// the public cell-stamping contract every widget uses:
buf.set_cell(pos, symbol, style)               // single cell; OOB ignored
buf.set_str(pos, text, style) -> Position      // clips at right edge
buf.set_style(area, style)                     // restyle a region
buf.fill_region(area, cell)                  // replace the glyph and all styling
buf.clear_region(area)                         // the opaque-overlay primitive

buf.blit(&other, source_rect, dest_position) // row copies clipped at both ends
buf.reset() / buf.reset_area(area) / buf.resize(area)
buf.diff_iter(&previous) -> impl Iterator<Item = (Position, &Cell)>
buf.comparison_ranges(&previous) -> Option<impl Iterator<Item = Range<usize>>>
buf.reused_rows(&previous) -> Option<(Rect, Rect)>
buf.diff(&previous) -> Vec<(Position, &Cell)>  // changed cells only
```

`clear_region` is what makes modals/drawers/popovers opaque: blank the overlay
rect, then render the overlay into it. `diff` is what makes rendering cheap:
the terminal only receives the cells that changed since last frame.
`Terminal::flush` streams equal-sized frame changes directly to the
backend. Use `Buffer::diff` when you need to collect the changes into a vector.

`reset_area` discards all old cells and reuses the backing capacity.
`resize` preserves overlapping cells, including style, and clears the
new margins. Both operations can reuse capacity across changes of origin
and row width. The terminal keeps both frame buffers for later resizes.
Growing past the largest allocated area may still request memory.

A backend can use `comparison_ranges` to scan pairs of slices in row
order. Each disjoint index range fits one row of both cell arrays. Compare
the cells within each range, since a marked tile can contain unchanged
cells. Fall back to `diff_iter` on `None`, including when the sizes differ.

The backend may translate rows when
`reused_rows` returns identical source and target content at different
coordinates. Mutating the overlap discards that information.

`RowCache::default().paint(&lines, scroll, area, buf, base)` draws from
`Rc<[Line<'static>]>` over an opaque base. Keep the cache alive across
draws. An empty viewport or one larger than 262,144 cells returns
`false` without painting. See [ADR 0028](adr/0028-reusable-render-storage.md)
for the rendering contract.

## Backend

`module rstui_core::backend`. "Make the screen look like these cells." Not
object-safe; the runtime is monomorphized over a concrete backend.

```rust
trait Backend {
    type Error: std::error::Error;
    fn draw<'a, I: IntoIterator<Item=(Position, &'a Cell)>>(&mut self, cells: I)
        -> Result<(), Self::Error>;
    fn hide_cursor / show_cursor(&mut self) -> Result<(), Self::Error>;
    fn cursor_position(&mut self) -> Result<Position, Self::Error>;
    fn set_cursor_position(&mut self, pos) -> Result<(), Self::Error>;
    fn clear(&mut self) -> Result<(), Self::Error>;
    fn size(&self) -> Result<Size, Self::Error>;
    fn flush(&mut self) -> Result<(), Self::Error>;
}

struct TestBackend { /* in-memory; Error = Infallible */ }
TestBackend::new(w, h)   .buffer() -> &Buffer   .cursor_visible() -> bool
.resize(w, h)            impl Display            // one line per row — the snapshot
```

`TestBackend` is why every test is TTY-free: render into it, then assert on
`format!("{backend}")`. The crossterm backend lives in
[`rstui-crossterm`](runtime.md#crossterm-the-live-terminal).

`Backend::draw_diff(previous, current)` defaults to streaming
`current.diff_iter(previous)` to `draw`. A specialized backend can issue
equivalent operations when its surface displays `previous`. The complete
grids remain available for custom output and frame inspection.

When the frame driver proves that a region stayed in place it calls
`Backend::draw_partial(PartialDiff<'_>)`. The default streams
`diff.changes()` to `draw`. Access `diff.previous()`, `diff.current()`
and `diff.unchanged()` for custom encoding. Only the terminal constructs
a [`PartialDiff`](../crates/rstui-core/src/backend.rs). The in-memory
backend can skip a pinned rectangle and a separate rectangular scroll
in the same update. See [ADR 0028](adr/0028-reusable-render-storage.md).

## Terminal

`module rstui_core::terminal`. Drives the double-buffered render loop.

```rust
struct Frame<'a> { /* buffer + area + count + cursor */ }
frame.area() -> Rect          // anchored at origin (fullscreen viewport)
frame.size() -> Size
frame.count() -> usize        // zero-based frame number: the animation clock
frame.buffer_mut() -> &mut Buffer
frame.render_widget(widget, area)
frame.reuse_region(area) -> bool
frame.copy_previous(source: Rect, dest: Position) -> bool
frame.set_cursor_position(pos)

struct Terminal<B: Backend> { /* two buffers, front/back */ }
Terminal::new(backend) -> Result<Self, B::Error>
.backend() / .backend_mut() / .into_backend()
.area() -> Rect
.draw(|frame| { ... }) -> Result<CompletedFrame, B::Error>
.flush() / .clear() / .resize(area)
```

`Terminal::draw` *is* the render loop in one call: autoresize → run your
closure → diff against the previous buffer → send the diff to the backend →
position/hide the cursor → flush → swap buffers. `frame.count()` is the
deterministic animation clock that `Spinner`, `Skeleton` and friends project
(no wall clock anywhere).

`Frame::reuse_region` copies a region from the previous presented frame.
Use it only if the content, styles and any overlays are unchanged. Draw
normally when it returns `false`, including on first paint, resize or clear.
Call it last to also skip comparisons in that region. Later writes through
`buffer_mut` or `render_widget` restore the full comparison.

`Frame::copy_previous` moves a rectangle of cells and styles from the
last presented frame into the current one. The source remains intact, so
the two rectangles may overlap. Use this to shift a transcript by a line
and paint the exposed row. Redraw any changed styles or overlays too.
Fall back to a complete draw on `false`, including for an empty source
or either rectangle outside the viewport.

## Event

`module rstui_core::event`. Everything the input layer can deliver.

```rust
struct KeyModifiers(u8);  // NONE SHIFT CONTROL ALT SUPER + BitOr
enum KeyCode {
    Char(char), F(u8), Backspace, Enter,
    Left, Right, Up, Down, Home, End, PageUp, PageDown,
    Tab, BackTab, Delete, Insert, Esc,
}
enum KeyEventKind { Press, Repeat, Release }   // default Press
struct KeyEvent { code, modifiers, kind }
KeyEvent::new(code, mods) / ::from_code(code) / ::char(c) / .is_press()

enum MouseButton { Left, Right, Middle }
enum MouseEventKind { Down(b), Up(b), Drag(b), Moved,
                      ScrollUp, ScrollDown, ScrollLeft, ScrollRight }
struct MouseEvent { kind, position: Position, modifiers }

enum Event { Key(KeyEvent), Mouse(MouseEvent), Resize(Size),
             FocusGained, FocusLost, Paste(String) }
event.as_key_press() -> Option<KeyEvent>   // press or repeat, not release
event.as_key() / event.as_mouse()
event.is_key(KeyCode) -> bool              // bare press, no modifiers
```

`KeyEvent` is `Eq + Hash`, so a keymap can be a `HashMap<KeyEvent, Msg>`. A
*tick* is deliberately **not** an `Event` variant — terminal input and runtime
timing are distinct concepts ([ADR 0006](adr/0006-runtime-tick-and-loop-model.md)).

## EventSource

`module rstui_core::event_source`. The input dual of `Backend`.

```rust
trait EventSource {
    type Error: std::error::Error;
    fn poll_event(&mut self, timeout: Option<Duration>)
        -> Result<Option<Event>, Self::Error>;
    // Some(dur): wait at most dur; None on timeout (transient miss)
    // None timeout: block until an event or permanent end-of-input
}

struct TestEventSource { /* replays a fixed script; ignores timeout */ }
TestEventSource::new() / ::with_events(iter) / .push(e) / .extend(iter)

struct ChannelEventSource { /* fed by another thread over mpsc */ }
ChannelEventSource::new() -> (Self, Sender<Event>)
ChannelEventSource::from_receiver(rx)
```

`TestEventSource` makes input deterministic in tests; `ChannelEventSource`
lets a background thread feed the live loop (see the `external_input`
runtime example).

## Widget

`module rstui_core::widget`. The single rendering seam.

```rust
trait Widget {
    fn render(self, area: Rect, buf: &mut Buffer) where Self: Sized;
}
impl Widget for &str / String        // one clipped line
impl<W: Widget> Widget for Option<W>  // Some renders, None is a no-op
```

Authoring a third-party widget is exactly this: depend on `rstui-core`,
implement `Widget`, stamp through `buf.set_cell`/`set_str`, tolerate a
zero-area `area` by returning early, and snapshot-test against `TestBackend`.
Every widget in [`rstui-widgets`](widgets/README.md) is a worked example of
this and nothing more.

### Caching an opaque panel

Keep one `WidgetCache<K>` in the model for each panel. Its key should
cover content revision, theme, focus, scroll and every other visual input.
The cache automatically checks the area and destination clip. On a miss
it renders to an empty buffer, so the panel must supply its own background.
A hit copies the raster without calling the builder. `clear()` frees it.

```rust
cache.render((revision, theme_id), panel, frame.buffer_mut(), || {
    Mermaid::new(source.as_str())
});
```

Use `cache.render_frame(key, panel, frame, |layer| { … })` when several
widgets share a panel. The closure receives a frame with absolute panel
coordinates and an empty background. A hit replays its cursor too.
Paint changing overlays after the call. See the [gallery](kitchen-sink.md#it-is-just-an-app)
for a complete example.

## Text

`module rstui_core::text`. The styled-text model.

```rust
struct Span<'a> { style: Style, content: Cow<'a, str> }
Span::raw(s) / ::styled(s, style) / .style(s) / .patch_style(s) / .width()

struct Line<'a> { style: Style, alignment: Option<Alignment>, spans: Vec<Span> }
Line::raw(s) / ::styled(s, style) / .spans(iter) / .push_span(s)
.style(s) .alignment(a) .left_aligned() .centered() .right_aligned() .width()
Line::from_cells(cells)                // own one span per run of equal styles
Line::render_spans(&spans, area, &mut buf, base) // accepts a stack array
line.render_with_style(area, &mut buf, base) // borrow the line, inherit base beneath its style

struct Text<'a> { style: Style, alignment: Option<Alignment>, lines: Vec<Line> }
Text::raw(s)   // splits on '\n'
::styled(s, style) / .lines(iter) / .push_line(l)
.style(s) .alignment(a) .left_aligned() .centered() .right_aligned()
.width() .height()
```

`Span`, `Line` and `Text` all implement `Widget` and `Styled` (so `Stylize`
shorthands apply). Many widgets accept `impl Into<Line>` / `impl Into<Text>`,
so `"plain"`, a styled `Span`, or a multi-span `Line` are all valid arguments.

Use `rstui_core::format_inline!("row {index}")` for short labels. Borrow its
`as_str()` while drawing. `InlineText` holds 128 UTF-8 bytes by default and
spills to a string on overflow. `InlineText::<256>::new(format_args!(...))`
changes the inline capacity.

Use `Text::render_ref(area, buf)` to draw prepared text and
`Line::set_plain(&str)` to update a reused line. `InlineText<N>` and
`format_inline!` keep short labels on the stack. The default capacity is
128 UTF-8 bytes. Longer strings spill to owned storage without truncation.

## TextEdit

`module rstui_core::text_edit`. The single-line editing model — a `String` +
a character-indexed cursor. **Total**: the cursor never lands mid-codepoint.
Lives in your model; the `Input`/`MaskedInput` widgets project it.

```rust
struct TextEdit { /* value + cursor */ }
TextEdit::new() / ::from_value(s)            // from_value: cursor at end
.value() -> &str  .cursor() -> usize  .len()  .is_empty()
.set_value(s) .clear() .set_cursor(i)        // set_cursor clamped to 0..=len
.move_left()/right()/home()/end()            // move_*: bool "did it move"
.insert_char(c) .insert_str(s)               // s = paste path
.delete_backward() .delete_forward()          // -> bool "changed"
.edit_key(key: KeyCode) -> bool
.paste_line(text: String, max_chars: usize) -> bool
```

Handle focus, shortcuts, Enter and Escape in the application. Pass
editing keys to `edit_key`. It reports whether the value changed. A
cursor move still needs a redraw. `paste_line` drops control characters
and limits each paste. To cap the entire field, pass
`limit.saturating_sub(edit.len())` as the second argument.

## TextArea

`module rstui_core::text_area`. The multi-line editing model — a non-empty
`Vec<String>` of logical lines + a `(row, col)` cursor with a sticky goal
column for vertical motion. **Total.** The `Editor` widget projects it.

```rust
struct TextArea { /* lines + (row,col) + goal_col */ }
TextArea::new() / ::from_value(s)            // split on '\n'; cursor at end
.lines() -> &[String]  .line(r) -> Option<&str>  .cursor() -> (usize,usize)
.row_count() (>=1)  .is_empty()
.set_value(s) .clear() .set_cursor(r, c)
.insert_char(c)  // '\n' splits   .insert_str(s)  .insert_newline()
.delete_backward() .delete_forward()
.move_left()/right()/up()/down()/home()/end()
.move_doc_start()/doc_end()  .move_page_up(n)/page_down(n)
impl Display  // '\n'-joined
```

## Scroll

`module rstui_core::scroll`. The scroll-position model: an offset plus a
sticky-bottom intent. **Total.** The `Scrollbar`/`ScrollView` widgets project
it.

```rust
struct ScrollState { /* offset + follow_tail */ }
ScrollState::new()      // offset 0, FOLLOWING (streaming-transcript default)
ScrollState::default()  // offset 0, INERT (top-anchored pane)
.offset() .following()
.set_offset(n) .clamp(content_len, viewport_len)
.at_end(content_len, viewport_len) -> bool
.scroll_by(delta, content_len, viewport_len)   // re-arms follow at end
.scroll_to_top()  .scroll_to_end(content_len, viewport_len)
.on_content_change(content_len, viewport_len)  // snap to end if following
.show(child_y, child_h, viewport_len, content_len)
```

`new()` vs `default()` is the one deliberate divergence in the model family:
`new()` follows the tail (a log/chat transcript), `Default` is inert (a
fixed pane).

## VirtualAxis

[`VirtualAxis`](../crates/rstui-core/src/virtual_axis.rs) indexes logical
cell offsets as `usize`. A uniform axis needs no per-item storage. A
measured axis uses a Fenwick tree for logarithmic lookups and point updates.

```rust
VirtualAxis::uniform(count: usize, size: usize)
VirtualAxis::measured(impl IntoIterator<Item = usize>)
VirtualAxis::bounded(capacity: usize)
.gap(usize) .padding(leading: usize, trailing: usize)
.total() -> usize
.start(index: usize) -> Option<usize>
.item_at(cell: usize) -> Option<usize>
.measure(index: usize, size: usize) -> bool
.replace_sizes(sizes: impl IntoIterator<Item = usize>)
.push(size: usize) -> bool
.push_front(size: usize) -> bool
.pop_front() .pop_back() -> Option<usize>
.measure_window(&mut scroll, extent, overscan, measure) -> usize
.visible(offset: usize, extent: usize) -> Placements<'_>
.range(offset: usize, extent: usize, overscan: usize) -> Range<usize>
.offset_for(index: usize, align: Reveal, current: usize, extent: usize) -> Option<usize>
```

A bounded axis reserves a circular index. Push and pop at either end
without moving existing entries. A full axis refuses new items until
the caller removes one. `measure_window` takes a callback returning
`Some(height)` to update a visible estimate, or `None` for a cache hit.
It preserves the first visible item and returns the number of changed
heights. See [MessageFeed](widgets/overlays-and-control.md#messagefeed).

After filtering or reordering, `replace_sizes` rebuilds a measured axis
in linear time. It keeps padding, gaps and the existing vector capacities.
Zero sizes occupy one cell. Use `measure` for a single changed item.

`Reveal` supports `Nearest`, `Start`, `Center` and `End`. Each `Placement`
carries the source index, absolute start, full size, screen offset, skipped
cells and visible length. Capture `anchor(&scroll, extent, key)` before
prepending, filtering or resizing. Call `restore(&mut scroll, extent,
&anchor, locate)` to keep the same item and in-item offset or follow the
tail. See [VirtualList and VirtualGrid](widgets/overlays-and-control.md#virtuallist).

## Selection

`module rstui_core::selection`. An anchor/active pair, row-major terminal
stream semantics. **Total** for any buffer/selection.

```rust
struct Selection { /* Option<(anchor, active)> */ }
Selection::new() / .is_empty()
.start(pos) .extend(pos) .clear()
.ordered() -> Option<(Position, Position)>   // (top_left, bottom_right)
.contains(pos) -> bool

selected_text(&buffer, &selection) -> String  // anchor→EOL, mid rows, SOL→active
```

For drag highlights, compute `selection.span()` once. For a nonempty span,
iterate `span.rows(panel)` and style the returned ranges through
`buffer.row_slice_mut(y, columns)`. To keep a copy preview up to date,
`span.copy_into(&buffer, panel, &mut text)` overwrites a reusable string
with the selected text clipped to that panel. Clear it on deselection.

## Focus

`module rstui_core::focus`. Caller-owned focus: a token type plus an ordered
ring with a modal scope stack. **Total and panic-free.** `update` steps it;
`view` only reads it ([ADR 0004](adr/0004-focus-routing-architecture.md)).

```rust
struct FocusId(u64);
FocusId::new(raw)                 // const NAME: FocusId = FocusId::new(0);

struct FocusRing { /* order + focused + scope stack */ }
FocusRing::new() / ::with_ids(iter)   // with_ids: first focused
.len() .is_empty() .contains(id) .focused() -> Option<FocusId> .is_focused(id)
.focus(id) -> Option<FocusId>           // no-op if id not in active scope
.focus_next() / .focus_prev()           // wrapping
.push_scope(iter) -> Option<FocusId>    // open a modal: trap focus, capture prev
.pop_scope() -> Option<FocusId>         // close: validate-restore the captured id
.scope_depth() -> usize  .in_scope() -> bool   // reducer gates background keys
```

```rust
let mut ring = FocusRing::with_ids([NAME, EMAIL, SUBMIT]);
ring.focus_next();              // EMAIL
ring.push_scope([OK, CANCEL]);  // modal opens; NAME/EMAIL/SUBMIT trapped out
ring.focus(NAME);               // no-op while trapped
ring.pop_scope();               // restores SUBMIT
```

## Examples

```sh
cargo run -p rstui-core --example buffer_demo     # draw → diff → TestBackend
cargo run -p rstui-core --example terminal_loop   # 4 frames, frame.count() clock
```

Next: the widgets that project these models — [Component library](widgets/README.md) —
and the loop that drives them — [Runtime](runtime.md).
