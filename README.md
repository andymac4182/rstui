# rstui

An idiomatic Rust TUI framework for building powerful terminal applications
quickly.

rstui learns from the architecture of OpenTUI, the real application needs of
OpenCode, the update/view/event-loop ergonomics of Bubble Tea, the terminal
rendering ecosystem of ratatui, and the breadth and polish of gpui-component —
while staying idiomatic to Rust.

> **Status:** early foundation. The rendering substrate, the terminal
> `Backend` boundary, the `EventSource` input boundary (with an in-memory
> `TestEventSource`), the double-buffered `Terminal` frame driver, the
> constraint-based `Layout` divider, the keyboard/mouse/focus/resize `Event`
> model, the `Widget` abstraction with the foundational `Block` container,
> the `Paragraph` text widget (word wrap, scroll, alignment), the
> scrollable single-select `List`, the horizontal `Tabs` strip, the
> sub-cell-precision `Gauge` progress bar, the `Scrollbar` scroll
> indicator, the animated `Spinner` busy indicator, the column-aligned
> `Table` grid (optional header, single-row selection), the labelled
> boolean `Checkbox` control, the centred focusable `Button` action
> label, the exclusive-choice `Radio` control and the single-line
> text-entry `Input` field (the form-control family, with a focus
> visual), the centred opaque `Modal` dialog (the visual half of the
> modal-focus model, over the new `Buffer::clear_region` overlay
> primitive), the optional caller-owned `focus` model (`FocusId` value
> tokens plus a pure, total, wrapping `FocusRing` with a model-owned
> modal **focus-scope stack** — `push_scope`/`pop_scope`, validated
> capture/restore, declarative reducer-gated trapping) those controls'
> `focused: bool` projects from, the optional caller-owned single-line
> text-editing model (`TextEdit`, a pure, total
> `String`+character-cursor value the `Input` widget projects with a
> rendered caret), the styled-text
> model (`Span`/`Line`/`Text`) with the `Stylize` fluent shorthand
> (`"x".green().bold()`, `.on_blue()`), the Elm-style
> `App`/`Cmd`/`Harness` runtime **plus the live `run` loop (the production
> twin of `Harness`, generic over any `Backend` + `EventSource`)**, and the
> crossterm terminal driver's input translation, `Backend` implementation,
> panic-safe RAII lifecycle guard, **and `CrosstermEventSource` input source**
> exist and are tested. **The framework now composes end to end — the same
> `run` the headless tests drive runs an unmodified app on a real terminal**
> (the `run_app` example). A broader component set is still growing; the
> permissioned plugin host (`rstui-plugin-host`,
> [ADR 0007](docs/adr/0007-plugin-host-and-secure-execution.md)) is
> functionally complete and end-to-end testable — manifest, capability
> model, policy, fail-closed frame protocol, the host mediation loop, a
> real `std::process` runner, the plugin-side SDK
> (`plugin_sdk::PluginConnection`), a semver `api_version` gate,
> deadline-bounded reads, real filesystem-write/network effects, and the
> `before_capability` veto + lifecycle hook extension points (a hook can
> only ever *narrow* authority) — both ends of the protocol have
> first-class support.

## Workspace

The project is a Cargo workspace (Rust 2024 edition). Crates are introduced
only when there is enough real API surface to justify the boundary.

| Crate                  | Responsibility                                                                 |
| ---------------------- | ------------------------------------------------------------------------------ |
| `crates/rstui-core`      | Dependency-free substrate: geometry, style, stylize, layout, buffer, backend, terminal, event, event_source, focus, the `Widget` trait, text, text_edit, text_area, scroll, selection |
| `crates/rstui-widgets`   | The concrete widget set ([ADR 0002](docs/adr/0002-widget-crate-boundary.md)), one module per widget — the core set (`Block`, `Paragraph`, `List`, `Tabs`, `Gauge`, `Scrollbar`, `Spinner`, `Table`, `Checkbox`, `Button`, `Radio`, `Input`, `Modal`, `StatusBar`, `Toast`, `Tree`, `Select`, `Editor`), the rich-rendering family (`Markdown`, `Link`, `Diff`, `Mermaid`), the form/data family (`Slider`, `Switch`, `Form`, `Sparkline`, `BarChart`, `Calendar`, `DescriptionList`, `Badge`, `Alert`, `Divider`), the calendar-app family (`MonthView`, `WeekView`, `DayView`, `AgendaView`, `YearView`, `TimePicker`, `EventCard`, `EventEditor`, `DateNavigator`), the navigation/layout family (`Menu`, `CommandPalette`, `Tooltip`, `Breadcrumb`, `SplitPane`, `Accordion`, `Card`), and the layout/overlay/control family (`ScrollView`, `Grid`, `Align`, `Popover`, `Drawer`, `Sidebar`, `Skeleton`, `Avatar`, `Kbd`, `HelpOverlay`, `Pagination`, `Stepper`, `MaskedInput`, `DatePicker`) — ~71 today. Depends only on `rstui-core`; the worked reference for third-party widget crates |
| `crates/rstui-runtime`   | Elm-style `App`/`Cmd` contract, a deterministic terminal-free test harness, and the live `run` loop they share |
| `crates/rstui-crossterm` | The crossterm-backed terminal driver ([ADR 0001](docs/adr/0001-terminal-backend-strategy.md)); the workspace's only external dependency, isolated here. The crossterm → `rstui-core` event translation, the `Backend` impl over `io::Write`, the panic-safe RAII lifecycle guard, and the `CrosstermEventSource` input source |
| `crates/rstui-plugin-host` | Dependency-free permissioned plugin host ([ADR 0007](docs/adr/0007-plugin-host-and-secure-execution.md)): plugins run as separate OS processes the host fully mediates, deny-by-default. The closed four-capability model, the strict fail-closed manifest parser, the manifest-derived `PermissionPolicy`, the hand-rolled length-prefixed frame codec, the `PluginHost` mediation loop (host-canonicalised path, policy-checked, effect only if allowed; fail-closed + timeout), a real `env_clear`+allowlist `std::process` runner, and in-memory fakes so every security property is a `Harness`-grade deterministic test (see the `permissioned_plugin` example). No `unsafe`, no dependencies |
| `crates/xtask`           | Workspace automation (the cargo-xtask convention; dependency-free). Hosts `lint-names`, the project-specific [vague-generic-naming gate](docs/conventions/naming.md) ([ADR 0003](docs/adr/0003-lint-and-code-quality-policy.md) §7) — the one defect class clippy/rustdoc cannot see |

The `rstui-crossterm` crate ([ADR 0001](docs/adr/0001-terminal-backend-strategy.md))
is now complete for the synchronous path: its crossterm → `rstui-core`
event-translation layer, its `Backend` implementation over `io::Write`, its
panic-safe terminal-lifecycle guard, and its `CrosstermEventSource`
(`rstui-core`'s `EventSource` over sync `poll`/`read`) have all landed. With
the live `run` loop in `rstui-runtime`, the whole framework composes end to
end: the `run_app` example runs an unmodified `App` on a real terminal via
the *same* `run` the headless harness tests drive. A feature-gated async
`EventStream` source is a future enhancement. Other planned
boundaries as the framework grows: a broader component set (the `Widget`
trait stays in core; concrete widgets live in the grouped `rstui-widgets`
crate per [ADR 0002](docs/adr/0002-widget-crate-boundary.md), now extracted
— `Block`, `Paragraph`, `List`, `Tabs`, `Gauge`, `Scrollbar`, `Spinner`,
`Table`, `Checkbox`, `Button`, `Radio`, `Input`, `Modal`, and `StatusBar`
ship there
today, with `Buffer::set_cell` the public cell-stamping contract third-party widgets
build on; `Alignment`
stays in `rstui-core::layout` as the placement primitive the text model
needs), more widgets and examples, and the permissioned plugin host
([ADR 0007](docs/adr/0007-plugin-host-and-secure-execution.md)) — the
dependency-free, no-`unsafe` `rstui-plugin-host` crate (manifest, the
closed capability model, the manifest-derived `PermissionPolicy`, the
fail-closed frame codec, the `PluginHost` mediation loop, a real
`std::process` runner, a semver `api_version` gate, deadline-bounded
reads, real fs-write/network effects, the `before_capability` veto +
lifecycle hooks, and the fakeable seams that make every security
property a deterministic unit test, plus the plugin-side
`plugin_sdk::PluginConnection`) is functionally complete with a
runnable `permissioned_plugin` example.

### `rstui-core`

`rstui-core` is pure and deterministic — no terminal, async runtime, or event
loop — so every layer above it can be unit tested without a TTY.

- `geometry` — `Position`, `Size`, `Rect`, `Margin`. `Rect::new` clamps so
  edge accessors can never overflow.
- `style` — `Color`, `Modifier`, and a composable `Style` patch model that
  themes, focus, and selection highlights build on.
- `stylize` — the `Stylize` extension trait: fluent `"x".green().bold()` /
  `.on_blue()` / `.not_bold()` shorthands over any `Styled` value (`&str`,
  `String`, `Span`, `Line`, `Text`, `Style`). One blanket impl over `Styled`,
  so a custom widget gets the whole vocabulary by implementing one trait.
- `layout` — `Layout`, `Direction`, and the `Constraint` vocabulary
  (`Length`/`Percentage`/`Ratio`/`Min`/`Max`/`Fill`) for dividing a `Rect`
  into contiguous regions. A deterministic, integer-only divider (no Cassowary
  solver, no floats) that always tiles the area exactly. Also `Alignment`
  (left/center/right) — the placement primitive the text model and widgets
  share, kept in core so the text model never reaches back into a widget crate
  (matching `ratatui_core::layout::Alignment`).
- `buffer` — `Cell` and the immediate-mode `Buffer` grid widgets draw into and
  renderers `diff` against; `Buffer::clear_region` is the opaque-overlay
  primitive (a true reset a style patch cannot express) floating widgets like
  `Modal` take exclusive ownership of their area through.
- `backend` — the `Backend` trait (the screen boundary that consumes a
  `Buffer` diff) and an in-memory `TestBackend` so UIs are testable without a
  TTY. Real terminal backends will live in their own crate.
- `terminal` — the `Terminal` frame driver: double buffers plus a
  `draw(|frame| …)` closure that diffs, flushes, places the cursor, and swaps
  so redraws are minimal and flicker-free. The seam a model/update/view
  runtime will sit on.
- `event` — the `Event` vocabulary (`KeyEvent`, `MouseEvent`, resize, focus,
  paste) the runtime, components, and focus routing share. Pure data shaped
  like the de-facto crossterm model so a real backend bridges 1:1, but using
  rstui's own `Position`/`Size`.
- `event_source` — the `EventSource` input boundary (the dual of `Backend`):
  one `poll_event(timeout)` call folding crossterm's `poll`+`read`, plus an
  in-memory `TestEventSource` that replays a scripted event stream so whole
  apps are drivable end-to-end with no TTY. The real terminal input source
  lives in the backend crate; the trait and the test source stay here.
- `focus` — the optional, caller-owned focus model
  ([ADR 0004](docs/adr/0004-focus-routing-architecture.md)): `FocusId`, an
  opaque `Copy` value-identity token the app mints, and `FocusRing`, a pure
  value type (explicit ordered ids + the focused one) that lives as a field in
  the app's model — `update` calls `focus`/`focus_next`/`focus_prev` (wrapping
  and **total**), `view` reads `is_focused`. `FocusRing` also carries a
  **modal scope stack** (ADR 0004 §6): `push_scope`/`pop_scope` trap focus to
  a modal's own ids (every traversal/lookup is scope-constrained while active),
  capture-and-validate-restore the prior focus, and expose
  `in_scope`/`scope_depth` so the reducer gates background input declaratively.
  An un-scoped ring is byte-for-byte the pre-scope behavior. Never runtime- or
  widget-owned, and distinct from terminal-window `FocusGained`/`FocusLost`.
  Not required — an app may use its own `enum`; this just removes the
  boilerplate.
- `widget` — the `Widget` trait (`render(self, area, buf)`) every component
  implements, plus blanket impls for `&str`/`String`/`Option<W>`. Only the
  trait lives here; the concrete widget set is the separate `rstui-widgets`
  crate so core stays primitives-only ([ADR 0002](docs/adr/0002-widget-crate-boundary.md)).
  `Frame::render_widget` is the entry point, and `Buffer::set_cell` is the
  public, bounds-safe cell-stamping contract a custom widget draws through.
- `text` — the styled-text model: `Span` (a styled run), `Line` (a row of
  spans with optional alignment), and `Text` (a block of lines). One
  committed, data-driven model with a predictable text→line→span `Style`
  cascade; `Cow<str>` content keeps literals allocation-free. Width is a
  `char` count, matching the single-`char` `Cell`; wrap/scroll live in the
  `Paragraph` widget, not these primitives.
- `text_edit` — the optional, caller-owned single-line editing model
  ([ADR 0004](docs/adr/0004-focus-routing-architecture.md) Follow-up §2):
  `TextEdit`, a pure value type (a `String` plus a **character-indexed**
  cursor) that lives as a field in the app's model — `update` calls
  `insert_char`/`insert_str`/`delete_backward`/`delete_forward`/`move_*`,
  the pure `view` reads `value`/`cursor` to project it through an `Input`
  widget. The editing-side dual of `FocusRing`: every method is **total**
  (a multi-byte paste or an out-of-range `set_cursor` never panics or
  strands the cursor mid-codepoint). Single-line by convention; not
  required — an app may keep its own `String`+`usize`.
- `text_area` — the optional, caller-owned **multi-line** editing model
  ([ADR 0004](docs/adr/0004-focus-routing-architecture.md) Follow-up §2):
  `TextArea`, the document dual of `TextEdit` — a `Vec<String>` of logical
  lines (no embedded `'\n'`) plus a `(row, col)` **character-indexed** cursor
  with an internal sticky goal column for vertical motion. `update` calls
  `insert_char`/`insert_str`/`insert_newline`/`delete_*`/`move_*` (incl.
  `move_up`/`down`/`page_*`/`doc_*`); the pure `view` reads `lines`/`cursor`
  to project it through an `Editor` widget. Every method is **total** (a
  multi-line paste of arbitrary UTF-8 or an out-of-range `set_cursor` never
  panics, strands the cursor mid-codepoint, or leaves it off the document) —
  the same guarantee `TextEdit` gives single-line. A separate model, not a
  flag on `TextEdit`; not required — an app may keep its own `Vec<String>`.
- `scroll` — the optional, caller-owned scroll/viewport model
  ([ADR 0012](docs/adr/0012-widget-composition-and-layout-model.md) §P0):
  `ScrollState`, a pure, total `offset` + `follow_tail` value the app stores
  and `update` mutates — `clamp`/`scroll_by`/`scroll_to_*`, `at_end`,
  `on_content_change` (sticky-bottom **while a transcript streams**), and
  `show` (scroll-into-view). `ScrollView` projects it; the app owns it. Every
  method is **total** (degenerate/`usize::MAX` content & viewport never panic;
  `offset` stays in bounds after `clamp`) — the `TextEdit`/`FocusRing`
  discipline. `new()` follows the tail (the useful streaming default),
  `Default` is inert — a deliberate, documented divergence.
- `selection` — the optional, caller-owned text-selection model
  ([ADR 0012](docs/adr/0012-widget-composition-and-layout-model.md) §P1):
  `Selection`, a row-major terminal-stream span over content coordinates
  (`start`/`extend`/`clear`/`ordered`/`contains`), plus `selected_text(&Buffer,
  &Selection) -> String` (per-row trailing-space trim, `'\n'`-joined). The app
  sets the span on mouse drag in `update`, widgets read `contains` to style
  selected cells, the app extracts the copied text — enabling drag-select →
  copy. **Total** (20k-op LCG property test; out-of-buffer coords clamp, never
  panic). The `TextEdit`/`ScrollState` discipline.

### `rstui-widgets`

The concrete widget set, kept out of `rstui-core` so the universally
depended-on primitives crate stays small and slow-moving
([ADR 0002](docs/adr/0002-widget-crate-boundary.md)). One grouped crate,
**one module per widget** (not one crate per widget), depending only on
`rstui-core`. Because it uses nothing but `rstui-core`'s public API
(`impl rstui_core::Widget`, stamp through `Buffer::set_cell`, snapshot-test
against `TestBackend`), it is the worked reference a third-party widget
crate copies.

- `block` — `Block`: the foundational container — `Borders`, `BorderType`,
  `BorderSet`, `Padding`, a styled fill, and a clipped title that is a full
  `Line` (per-span styles and its own alignment, cascading over block-level
  `title_style`/`title_alignment`), with `Block::inner` handing the remaining
  area to the content drawn inside.
- `paragraph` — `Paragraph`: the multi-line text widget adding soft word
  `Wrap` (`trim` controls leading-whitespace handling; over-wide words hard
  split), a `Position` scroll offset, per-block alignment, and an optional
  framing `Block` — none of which leak into the core text primitives.
- `list` — `List`: a scrollable, single-select column of `ListItem` rows with
  a full-width highlight bar, a reserved highlight-symbol gutter, and an
  optional framing `Block`. A **pure projection** of caller-owned
  `selected`/`offset` state — never mutated at render time — so it composes
  with the Elm `view(&self)` model rather than needing ratatui's
  render-mutating `StatefulWidget`.
- `tabs` — `Tabs`: a one-row horizontal title strip with a configurable
  divider, an optional framing `Block`, and one `selected` title emphasised
  (the highlight covers the title glyphs only, not the padding/dividers). The
  same caller-owned **pure projection** as `List`, on the horizontal axis —
  concrete proof the projection model is axis-independent.
- `gauge` — `Gauge`: a horizontal progress bar with an optional framing
  `Block` and a centred label (the rounded percentage by default,
  colour-swapped for readability where it crosses the bar). The first
  **sub-cell-precision** widget: the fill boundary is drawn with the partial
  eighth-block glyph (`▏▎▍▌▋▊▉█`) nearest the true fraction, so the bar has
  `8·width` positions, not `width`. `ratio`/`percent` clamp instead of
  panicking — a gauge is a pure projection of a caller-owned number.
- `scrollbar` — `Scrollbar`: a track-and-thumb scroll indicator placed on any
  edge by `ScrollbarOrientation`. The visible companion to `List`/`Paragraph`
  scrolling — it reads the *same* caller-owned `position` they scroll by, the
  same caller-owned **pure projection** as `List`/`Tabs`/`Gauge`, with the
  out-of-range `position` clamped (never panicking). No framing `Block` (it is
  a one-cell edge adornment, not a container) and — every part being one
  `char` — the first widget with no lifetime parameter.
- `spinner` — `Spinner`: a one-cell animated busy indicator
  (`BRAILLE`/`LINE`/`DOTS`/`ARC` sets, or your own `char` frames). The same
  caller-owned **pure projection** as the others, on the *time* axis: it shows
  `frames[tick % frames.len()]` and only reads the caller-owned `tick`
  (typically `frame.count()`) — the first consumer of the `Frame::count()`
  animation clock. An empty frame set is a total no-op, never a modulo panic.
- `table` — `Table`/`Row`: a column-aligned grid, the 2D generalization of
  `List`. Columns are sized by the same `Constraint` divider top-level
  `Layout` uses (with `column_spacing`); an optional fixed `header` labels
  them, and the selected data row gets the same full-width highlight bar and
  reserved gutter as `List`. The same caller-owned **pure projection** —
  `selected`/`offset` are read, never render-mutated — and **total**: an
  out-of-range width percentage is clamped where ratatui panics.
- `checkbox` — `Checkbox`: a single-line labelled boolean control
  (`[x] Enable logging`), the first of the interactive form-control family
  and the first widget to model a **focus** visual. A **pure projection** of
  *two* caller-owned `bool`s — `checked` (the data, like `List`'s `selected`)
  and `focused` (drawn with a `focus_style` patched last, the same
  highlight-wins-last bar `List` uses for selection). It renders a focused
  control but deliberately does **not** decide *which* control is focused:
  focus *routing* was kept out of the widget as a separate,
  expensive-to-reverse decision, now resolved in
  [ADR 0004](docs/adr/0004-focus-routing-architecture.md) (focus is
  caller-owned model state the pure `view` projects in — the widget's
  `focused: bool` is exactly that contract). A leaf control like
  `Scrollbar`/`Spinner` — no framing
  `Block`, one row — and **total** (narrow/empty/multi-row areas clip safely).
- `button` — `Button`: a single-line **centred** focusable *action* label,
  the second form control and the first with **no data state at all** — a
  **pure projection** of only a caller-owned `focused` `bool` (drawn with the
  same `focus_style`-patched-last full-width bar as `Checkbox`). What a press
  *does* is the reducer's concern in `update`; the widget only renders the
  affordance. The label is centred by default, but the label `Line`'s own
  alignment wins (the line-wins-over-container rule a `Block` title uses). A
  leaf control like `Checkbox` — no framing `Block`, one row — and **total**.
- `radio` — `Radio`: a single-line labelled **exclusive-choice** control
  (`(•) High`), the third form control and the exclusive-selection sibling
  of `Checkbox`. A **pure projection** of *two* caller-owned `bool`s —
  `selected` (the data, the `List`-style "which one is chosen" concept, so
  not `Checkbox`'s independent `checked`) and `focused` (the same
  `focus_style`-patched-last full-width bar the other form controls use).
  Exactly-one-per-group is the **caller's invariant**, not the widget's: the
  model holds one chosen index and projects `selected(i == chosen)` per
  option (gpui-component-validated — its `Radio` says the group "is not
  included … you can manage the group by yourself"). A `RadioGroup`
  convenience (one owned index + layout) is a deliberately deferred
  *additive* future widget. A leaf control like `Checkbox` — no framing
  `Block`, one row — and **total** (narrow/empty/multi-row areas clip safely).
- `input` — `Input`: a single-line **text-entry** field, the fourth form
  control, the **first text-edit/cursor widget**, and the first
  [`focus`](docs/adr/0004-focus-routing-architecture.md) consumer. A **pure
  projection** of a *borrowed* caller-owned `TextEdit` (the rstui-core
  `String`+character-cursor model) plus `focused`. The widget cannot reach the
  `Frame`, so it draws its **own** caret (default reverse-video at the cursor
  column) rather than the terminal hardware cursor — the only TTY-free
  snapshot-testable choice, and the OpenTUI-aligned one. The caret-following
  horizontal scroll is a **stateless pure function of cursor + width** (no
  caller-owned scroll state; a `List`-style owned `offset` is a deferred
  additive). `focus_style` is the same patched-last full-width bar the other
  form controls use; an optional `placeholder` shows while empty. A leaf
  control like `Checkbox` — no framing `Block`, one row — and **total**
  (one-cell/empty/multi-byte/multi-row areas clip safely). Driven end to end
  across two fields via `Harness` in the `input_demo` example.
- `modal` — `Modal`: a centred, **opaque**, optionally-`Block`-framed dialog
  over an overlay area — the *visual* half of the modal-focus model whose
  *state* half is the `FocusRing` scope stack
  ([ADR 0004](docs/adr/0004-focus-routing-architecture.md) §6, **Follow-up §3**).
  A **pure projection**: the widget never reads focus; the app decides "a
  modal is open" (`ring.in_scope()`) and `view` renders it. It **clears** its
  box via `Buffer::clear_region` so background content cannot bleed through
  (the defining always-on affordance — the `Input`-caret precedent); the
  optional `backdrop_style` scrim is opt-in. Sizing reuses the `Constraint`
  vocabulary (like `Table`'s columns), centred; `inner()`/`area()` are pure
  derived rects. The `modal_demo` example wires both halves under `Harness`,
  proving declarative trapping, scope-constrained `Tab`, and validated
  capture/restore TTY-free.
- `status_bar` — `StatusBar`: a one-row strip with independently
  left-/centre-/right-anchored `Line` segments over a base-style fill — the
  editor/file-manager status strip (mode + path, a transient message, cursor
  position). The first **multi-anchor** layout widget and a **pure
  projection** of three caller-built segments. Contention is resolved by one
  fixed, documented rule (right is anchored and kept intact; left is clipped
  before it reaches right; centre draws only in the gap between them), so the
  output is always well-defined and **total** under any width. A leaf control
  like `Input` — no framing `Block`; the surrounding `Layout` owns the edge it
  pins to. The `status_bar_demo` example renders the canonical bottom strip
  TTY-free.
- `toast` — `Toast`: a corner-anchored, **opaque** stack of transient
  `ToastMessage` notifications (the editor "saved"/"build failed" strip), the
  first **floating multi-box** widget. A **pure projection** of a caller-owned
  `&[ToastMessage]` — `messages[0]` is the newest, anchored flush to a
  `ToastCorner`; older entries stack away from it across `gap` blank rows, only
  `max_visible` drawn — so *expiry and dismissal stay the reducer's job*, never
  a wall clock smuggled into the pure `view` (the `Spinner` caller-owned-tick
  precedent). Each box `clear_region`s itself opaque (the `Modal` affordance)
  and soft-wraps its body by **reusing `Paragraph`** (`Paragraph::line_count`
  sizes the box — no second wrap algorithm), with per-`ToastLevel` accent
  styles and an optional framing `Block`. **Total** (empty list/overlay,
  `max_visible == 0`, over-wide/over-tall bodies all clip safely). The
  `toast_demo` example renders a realistic info/success/warning/error stack
  over background content TTY-free.
- `tree` — `Tree`/`TreeItem`/`TreeGuides`: a single-select column of indented,
  expand/collapse rows — file explorers, outline panes, nested settings. The
  `List` projection generalized: a **pure projection** of a caller-owned
  **flattened** `Vec` of the currently-visible rows. Each `TreeItem` carries
  only its `depth`/`has_children`/`expanded`; which nodes exist, which are
  expanded, and which is `selected`/`offset` is reducer-owned state (expanding
  a node is "splice its children into the flattened list") — the widget reads,
  never writes, exactly like `List`. `TreeGuides` selects the prefix style
  (`Markers` arrows or `Lines` box-drawing); true last-sibling `├`/`└` elbows
  need a tree fact the flattened contract withholds, so they are a
  deliberately deferred `TreeItem` additive, not smuggled in. **Total** (empty
  list, zero/!inner areas, offsets past the end, deep indents all clip
  safely). The `tree_demo` example renders a realistic partially-expanded
  explorer TTY-free.
- `select` — `Select`: a single-line dropdown — a closed field that drops an
  **opaque**, field-anchored option panel when the caller-owned `open` flag is
  set; the seventh interactive control and the first **floating** one. A
  **pure projection** of four reducer-owned fields — `open` (panel dropped?),
  `selected` (the committed choice shown closed), `highlight` (the keyboard
  row while open, committed into `selected` by the reducer on `Enter`), and
  `offset` (panel scroll, exactly `List`'s). It **reuses `List` wholesale**
  for the panel (inheriting its scroll/highlight/totality) and `Block` for its
  optional frame, and borrows `Modal`'s `clear_region` opacity so the
  background cannot bleed through — but is deliberately **not** a `Modal`: no
  focus-scope trap, anchored below the field (flipping above when the screen
  runs out), sized to its options. **Total** (empty options, zero/!inner
  areas, out-of-range `selected`/`highlight`, a panel that fits neither way
  all clip safely). The `select_demo` example renders a focused open dropdown
  over a framed form TTY-free.
- `editor` — `Editor`: a multi-line text-entry widget — the `Input` dual for
  documents (code/notes/commit-message panes). A **pure projection** of a
  borrowed caller-owned `rstui_core::TextArea` model plus a caller-owned 2D
  `scroll` `(row, col)` offset and `focused`, with a **rendered** (not
  terminal) 2D block caret so it snapshot-tests. The reducer owns the edit
  *and* the scroll (caller-owned offset, the `List` model — not `Input`'s
  derived scroll, since a multi-line viewport that re-centres every keystroke
  is jarring; ADR 0004 §1); the widget only reads. Takes a framing `Block`
  like the container widgets; renders its own caret like `Input`. **Total**
  (empty model, zero/!inner areas, scroll past the document, a caret scrolled
  out of view, one-cell inner, multi-byte lines all clip safely). The
  `editor_demo` example renders a focused multi-line buffer with a visible 2D
  caret TTY-free.

The Wave 2 set extends this to full opencode/gpui-component-class breadth —
each the same pure-projection, caller-owned-state, total discipline:

- `slider` — `Slider`: a horizontal value selector (sub-cell `Gauge` ramp), a
  pure projection of caller-owned `value` in `min..=max` + `focused`. Leaf.
- `switch` — `Switch`: a two-state sliding toggle, the `Checkbox` focus idiom.
- `form` — `Form`/`FormField`: a pure **layout** projection owning no app
  state; exposes a per-field control `Rect` (the `Modal::inner` pattern) so
  the caller renders its own controls into an aligned label/help grid.
- `menu` — `Menu`/`MenuItem`: an opaque action list (key hints, separators,
  disabled rows) reusing `List`; commits via the reducer.
- `command_palette` — `CommandPalette`: the worked **composition** — `Input` +
  filtered `List` + `Block` + clear-region, centred; the reducer filters.
- `tooltip` — `Tooltip`: an opaque popup anchored to a caller `Rect`, flipping
  to stay on-buffer; a `placement` accessor.
- `breadcrumb` — `Breadcrumb`: a one-row path strip (` › ` joiner, elision to
  `…` when narrow). Leaf, the `StatusBar` precedent.
- `sparkline` — `Sparkline`: a one-row data trend via the eight block glyphs.
- `bar_chart` — `BarChart`/`Bar`/`BarChartDirection`: labelled
  horizontal/vertical bars at sub-cell precision; optional `Block`.
- `calendar` — `Calendar`: a month grid doing **no** date math (caller
  supplies day numbers — dependency-free, no `chrono`); optional `Block`.
- `description_list` — `DescriptionList`/`DescriptionRow`: an aligned key→value
  pane; values wrap by reusing `Paragraph`.
- `badge` — `Badge`/`BadgeLevel`: a tiny inline status pill. Leaf.
- `alert` — `Alert`/`AlertLevel`: a persistent (non-transient, unlike `Toast`)
  framed banner; body wrap reuses `Paragraph`.
- `divider` — `Divider`/`DividerOrientation`: a horizontal/vertical rule with
  an optional label. Leaf.
- `split_pane` — `SplitPane`: splits an area into two panes by a caller-owned
  `Constraint` with a divider; `split`/`inner` accessors, owns no state.
- `accordion` — `Accordion`/`AccordionSection`: a stack of titled collapsible
  sections; a pure layout projection exposing each open body `Rect`.
- `card` — `Card`: a titled container, a thin convenience composition over
  `Block` with header/footer lines and an `inner` body accessor.

Wave 3 completes opencode/gpui-component-class coverage with the
layout/overlay/control family — the same pure-projection, total discipline:

- `scroll_view` — `ScrollView`: the keystone scroll primitive. Clips a
  **borrowed pre-rendered content `Buffer`** to a window from a caller-owned
  2D offset and draws a `Scrollbar` per overflowing axis (immediate-mode
  correct — u16 coords can't negative-translate a child; the `&TextEdit`
  borrow precedent). `viewport()` accessor; the basis for chat transcripts /
  log panes.
- `grid` — `Grid`: a 2-D layout reusing core `Layout` per axis (no new
  solver); `split`/`cell` accessors, owns no state.
- `align` — `Align`/`VerticalAlignment`: centres/aligns a `Constraint`-sized
  child on both axes (the `Modal` centring generalized); a pure accessor.
- `popover` — `Popover`/`PopoverSide`: the generic anchored opaque panel
  `Tooltip`/`Menu`/`Select` specialize from; flips to stay on-buffer.
- `drawer` — `Drawer`/`DrawerSide`: an edge-anchored opaque side sheet with
  optional backdrop; caller-owned `open` + size `Constraint`.
- `sidebar` — `Sidebar`/`SidebarItem`: an app navigation rail (collapsible
  groups, narrow/expanded) reusing `List`.
- `skeleton` — `Skeleton`/`SkeletonShape`: a loading placeholder whose shimmer
  is a pure projection of a caller-owned tick (the `Spinner` precedent).
- `avatar` — `Avatar`: a small initials swatch; a leaf.
- `kbd` — `Kbd`: an inline keycap glyph cluster (`⌃⇧P`); a leaf.
- `help_overlay` — `HelpOverlay`/`HelpEntry`: a centred opaque keybinding
  cheat-sheet reusing `Kbd` + clear-region.
- `pagination` — `Pagination`: a windowed pager (`‹ 1 … 4 [5] 6 … ›`); a leaf.
- `stepper` — `Stepper`/`Step`/`StepperOrientation`: a horizontal/vertical
  wizard progress.
- `masked_input` — `MaskedInput`: the `Input` projection with a mask glyph +
  unmask toggle (passwords); `Input` itself untouched.
- `date_picker` — `DatePicker`: a closed field dropping an opaque anchored
  `Calendar` panel (the `Select` idiom, self-contained, no date math).
- `extmark` — `Extmark`: a caller-owned `(range, Style, atomic)` overlay
  `Editor`/`Input` project as styled, optionally cursor-atomic "pills"
  (@-mention/paste chips). The reducer owns and re-derives the ranges on every
  edit; the widget only reads (ADR 0012 §P1). Char-indexed, multi-byte-safe,
  total (empty/reversed/overlapping/out-of-range ranges clip).
- `line_number_gutter` — `LineNumberGutter`: a pure layout widget drawing a
  right-aligned numeric (+ optional per-row sign) gutter and exposing the inner
  content `Rect` (the `Block::inner` pattern) for code/diff/editor panes.
  Total (huge numbers saturate, narrow area collapses `inner`).
- `flow` — `Flow`: a wrapped horizontal run of `Line` items packed across rows
  within the area with a configurable gap (the `flex-wrap` pill-row — file
  attachments, tag chips); a **pure layout projection** with a `layout(area)
  -> Vec<Rect>` accessor, owns no state. Total (empty, item wider than area,
  zero area all clip). Wave 4 P2 also added (additive, existing APIs intact):
  `Table` `column_fit` (proportional/balanced) + `wrap_cells`, `Scrollbar`
  `.arrows(bool)` end caps, `Slider` vertical `orientation`, and
  `Block::bottom_title` — closing the last reconciled opentui parity items.

### `rstui-runtime`

The Elm/Bubble Tea–style application loop, expressed as a contract so the same
app code runs headless today and under a real terminal later.

- `App` — the trait you implement on your state: `init`/`on_event`/`update`/
  `view`. State changes flow through `update` only; `on_event` (taking
  `&self`) maps input to intent and `view` (taking `&self`) just renders.
- `Cmd` — the side effects an `update` schedules (`none`, `quit`, `message`,
  `perform`, `batch`). The runtime performs them and feeds resulting messages
  back into `update`; the app never does IO or quits directly.
- `Harness` — a deterministic, terminal-free driver that runs the real loop
  over `rstui-core`'s `TestBackend`, so whole apps are unit-testable (assert
  on state and the rendered snapshot) with no TTY, threads, or clock.
- `run` — the **live** event loop, generic over any `rstui-core` `Backend` +
  `EventSource`. It shares one `settle` command-settling core with `Harness`,
  so the harness is not merely *a* reference for the live loop — it is
  literally the same reducer logic with a `TestBackend` and scripted input
  swapped in. The same `App`/`Cmd` code runs headless in tests and live on a
  terminal, unchanged. Commands run inline and the loop blocks on input
  (threaded commands and a periodic tick are separable future slices,
  deliberately deferred, not stubbed).

### `rstui-crossterm`

The crossterm-backed terminal driver, and the deliberate home of the
workspace's only external dependency so `rstui-core` stays dependency-free
(see [ADR 0001](docs/adr/0001-terminal-backend-strategy.md)). Apps never
import crossterm; they depend on `rstui-core`'s `Backend` trait and `Event`
vocabulary, so the backend stays swappable.

- `from_crossterm` — a pure, total, terminal-free translation from a
  `crossterm::event::Event` to an `rstui-core` `Event`. Because rstui shaped
  its core event model 1:1 like crossterm's on purpose, the map is
  near-mechanical and fully unit-testable with hand-built events and no TTY
  (ADR 0001 testing layer L4a). Input rstui deliberately does not model
  (Kitty-only lock/media/modifier keys, the `HYPER`/`META` modifiers, lock
  state) is dropped rather than stubbed, matching the core's "defer, do not
  stub" discipline.
- `CrosstermBackend<W: io::Write>` — the `rstui-core` `Backend` impl. Every
  escape is *queued* (never `execute!`d) and flushed once per frame, a
  deliberate divergence from ratatui made possible because rstui's `Terminal`
  owns the loop; an empty diff emits zero bytes. The cell diff drives the
  proven minimal-output algorithm (cursor moved only on a discontinuity,
  colors/attributes re-emitted only on change). Generic over any writer, so
  the full ANSI output is asserted in-memory with no TTY (ADR 0001 testing
  layer L4b); only `size`/`cursor_position` query the real terminal (L4c).
- `TerminalGuard` / `LifecycleOptions` — a panic-safe RAII guard that
  enables the requested terminal modes (raw mode, alternate screen,
  mouse/paste/focus reporting) and restores exactly those on drop,
  **including while unwinding from a panic**. It wraps `CrosstermBackend`
  and is itself a `Backend`, so it drops into `Terminal` for one
  panic-safe ownership chain — a deliberate divergence from ratatui's
  free `init`/`restore`, affordable because rstui owns the loop. The
  enter/leave choreography is asserted in memory with no TTY (raw mode is
  the only PTY-only seam, gated by `LifecycleOptions::raw_mode`).
- `CrosstermEventSource` — the `rstui-core` `EventSource` impl, folding
  crossterm's `poll`/`read` into one timed call and translating via
  `from_crossterm`. Blocking mode **skips** unmodeled input (a CapsLock press
  is ignored, never read as the end-of-input that would stop the app); timed
  mode does one poll and at most one read so an animation tick is never
  starved. Generic over a private reader seam exactly as `CrosstermBackend`
  is generic over `io::Write`, so every decision branch is asserted in memory
  with no TTY; only the real reader's two `crossterm::event::{poll, read}`
  calls are the PTY-only surface (ADR 0001 testing layer L4c).
- With this, the framework composes end to end. The `run_app` example wires
  `TerminalGuard` + `CrosstermBackend` + `CrosstermEventSource` into
  `rstui_runtime::run` to drive an unmodified `App` on a real terminal — the
  *same* `run` the headless harness tests call over a `TestBackend` +
  `TestEventSource`.
- Next: a feature-gated async `EventStream` source, and an opt-in panic hook
  so a panicking app's message stays visible (a concern separate from
  teardown, belonging with the runtime driver).

## Architecture decisions

Decisions that are expensive to reverse are recorded as dated, immutable
Architecture Decision Records in [`docs/adr`](docs/adr). They capture the
context, the options weighed, the decision, and the evidence behind it.

- [ADR 0001 — Terminal backend strategy](docs/adr/0001-terminal-backend-strategy.md):
  crossterm behind a dedicated `rstui-crossterm` crate is the default
  backend; `rstui-core` keeps owning the `Backend` trait and `TestBackend`;
  the trait stays the single seam so an optional high-fidelity `rstui-termwiz`
  crate remains possible later. Also fixes the four-layer end-to-end testing
  contract every new capability must satisfy.
- [ADR 0002 — Widget crate boundary](docs/adr/0002-widget-crate-boundary.md):
  concrete widgets move out of `rstui-core` into a single grouped
  `rstui-widgets` crate (one module per widget, **not** one crate per
  widget); `rstui-core` keeps the `Widget` trait and the primitives; the
  bounds-safe cell-stamping helper becomes a public `Buffer` method so
  third-party widget crates have the same authoring contract; a widget is
  feature-gated only when it adds a transitive dependency; an umbrella
  `rstui` crate is deferred until a second backend or a feature-gated
  widget exists.
- [ADR 0003 — Lint and code-quality policy](docs/adr/0003-lint-and-code-quality-policy.md):
  an evidence-shaped tiered policy rolled out in reviewable phases.
  Clippy default groups stay denied in CI; `clippy::pedantic` is
  opt-in at `warn` with an explicit allow-list and lands as its own
  slice; `nursery`/`cargo`/`restriction` groups are never adopted
  wholesale; `unsafe_code`/`missing_docs` consolidate into
  `[workspace.lints.*]`; a `cargo doc` `-D warnings` gate closes the
  rustdoc silent-failure gap. Phase 3's vague-generic-naming check has
  landed as the first rstui-specific lint (`cargo xtask lint-names`,
  [convention](docs/conventions/naming.md)); supply-chain
  (`cargo-deny`, `cargo-machete`) and an MSRV CI leg remain sequenced
  as later independent slices.
- [ADR 0004 — Focus-routing architecture](docs/adr/0004-focus-routing-architecture.md):
  focus is **caller-owned model state**, mutated only in `update` and
  read by the pure `view` to project `focused: bool` into widgets —
  the only shape compatible with rstui's pure-view, immediate-mode,
  single-testable-reducer invariants (runtime- and widget-owned focus
  and retained-tree traversal are rejected). The zero-framework floor
  (an app's own `enum` + `focused: bool`, the existing
  `Checkbox`/`Button`/`Radio` contract) is permanent; the optional,
  pure, model-resident `rstui_core::focus` primitive (`FocusId` +
  a total, wrapping `FocusRing`) that reduces the boilerplate has
  landed (Follow-up §1), as has its editing-side dual
  `rstui_core::text_edit::TextEdit` and the `rstui-widgets` `Input`
  widget that projects a borrowed `TextEdit` + `focused` (the first
  `FocusRing` consumer), driven across two fields via `Harness` in
  the `input_demo` example — **Follow-up §2 is complete**. The §6
  modal model has landed in `rstui_core::focus` as the `FocusRing`
  scope stack (`push_scope`/`pop_scope`, scope-constrained traversal,
  captured/validate-restored focus, `in_scope`/`scope_depth` for
  declarative reducer-gated trapping), and the `rstui-widgets` `Modal`
  widget — the centred opaque dialog that projects it — with the
  `modal_demo` example wiring both halves under `Harness` (declarative
  trapping, scope-constrained `Tab`, validated capture/restore, all
  TTY-free) — **Follow-up §3 is complete**. Terminal
  `FocusGained`/`FocusLost` stay distinct from widget focus.

## High-throughput chat example

Run `cargo run --release -p rstui-kitchen-sink --example chat` for a
[local chat workspace](docs/kitchen-sink.md#chat) with 10,000 channels
and 50,000 simulated messages per second. Press `/` to find a channel,
`Enter` to write a reply, `Space` to pause and `q` to exit. Press `p` to pin a
room and open another beside it on terminals at least 180 columns wide.

## Build & test

Run `cargo xtask bench --check-frames` to enforce a 1 ms mean and p99
and zero heap allocations after warmup at 284×92 cells. To benchmark
the size of your full-screen terminal, run
`python3 scripts/bench-pty.py --size current`. See the
[full-screen results](docs/benchmarking.md#frame-budgets) and
[widget allocation audit](docs/component-performance.md).

```sh
cargo test --all-features
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
cargo xtask lint-names
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features --workspace
cargo run -p rstui-core --example buffer_demo
cargo run -p rstui-core --example terminal_loop
cargo run -p rstui-widgets --example block_demo
cargo run -p rstui-widgets --example text_demo
cargo run -p rstui-widgets --example paragraph_demo
cargo run -p rstui-widgets --example list_demo
cargo run -p rstui-widgets --example tabs_demo
cargo run -p rstui-widgets --example gauge_demo
cargo run -p rstui-widgets --example scrollbar_demo
cargo run -p rstui-widgets --example spinner_demo
cargo run -p rstui-widgets --example table_demo
cargo run -p rstui-widgets --example checkbox_demo
cargo run -p rstui-widgets --example button_demo
cargo run -p rstui-widgets --example radio_demo
cargo run -p rstui-widgets --example input_demo
cargo run -p rstui-widgets --example modal_demo
cargo run -p rstui-widgets --example status_bar_demo
cargo run -p rstui-widgets --example toast_demo
cargo run -p rstui-widgets --example tree_demo
cargo run -p rstui-widgets --example select_demo
cargo run -p rstui-widgets --example editor_demo
cargo run -p rstui-widgets --example slider_demo
cargo run -p rstui-widgets --example switch_demo
cargo run -p rstui-widgets --example form_demo
cargo run -p rstui-widgets --example menu_demo
cargo run -p rstui-widgets --example command_palette_demo
cargo run -p rstui-widgets --example tooltip_demo
cargo run -p rstui-widgets --example breadcrumb_demo
cargo run -p rstui-widgets --example sparkline_demo
cargo run -p rstui-widgets --example bar_chart_demo
cargo run -p rstui-widgets --example calendar_demo
cargo run -p rstui-widgets --example description_list_demo
cargo run -p rstui-widgets --example badge_demo
cargo run -p rstui-widgets --example alert_demo
cargo run -p rstui-widgets --example divider_demo
cargo run -p rstui-widgets --example split_pane_demo
cargo run -p rstui-widgets --example accordion_demo
cargo run -p rstui-widgets --example card_demo
cargo run -p rstui-widgets --example scroll_view_demo
cargo run -p rstui-widgets --example grid_demo
cargo run -p rstui-widgets --example align_demo
cargo run -p rstui-widgets --example popover_demo
cargo run -p rstui-widgets --example drawer_demo
cargo run -p rstui-widgets --example sidebar_demo
cargo run -p rstui-widgets --example skeleton_demo
cargo run -p rstui-widgets --example avatar_demo
cargo run -p rstui-widgets --example kbd_demo
cargo run -p rstui-widgets --example help_overlay_demo
cargo run -p rstui-widgets --example pagination_demo
cargo run -p rstui-widgets --example stepper_demo
cargo run -p rstui-widgets --example masked_input_demo
cargo run -p rstui-widgets --example date_picker_demo
cargo run -p rstui-widgets --example extmark_demo
cargo run -p rstui-widgets --example line_number_gutter_demo
cargo run -p rstui-widgets --example flow_demo
# The flagship: one dynamic full-screen app exercising every widget +
# layout, driven by the public runtime, headless-testable. The executable
# proof of docs/composition.md / ADR 0012.
cargo run -p rstui-widgets --example gallery
cargo run -p rstui-runtime --example counter
```

CI runs the same fmt, clippy, naming, doc (`-D warnings`), and test gates
on every push and pull request. Lint policy lives in one place — the
`[workspace.lints.*]` tables in the root `Cargo.toml` — per
[ADR 0003](docs/adr/0003-lint-and-code-quality-policy.md); the
project-specific naming rule is in
[`docs/conventions`](docs/conventions/naming.md).

## GNHF Claude Runner

Use the repo-local helper to run gnhf with Claude Code on Opus 4.7 using max
effort.

```sh
npm install -g gnhf
claude setup-token

scripts/run-gnhf-rstui.sh
```

By default this runs:

```sh
--current-branch --push
```

That keeps going until you stop it, gnhf reaches its failure limit, or you pass
your own stop condition. Pass custom gnhf flags to override the defaults:

```sh
scripts/run-gnhf-rstui.sh --worktree --max-iterations 10
```

Set `RSTUI_CLAUDE_MODEL` or `RSTUI_CLAUDE_EFFORT` to override the Claude model
or effort level for the wrapper.

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE).
