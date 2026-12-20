# Rich rendering

Read-only document renderers with hand-written parsers (no external parsing
dependency — [ADR 0002](../adr/0002-widget-crate-boundary.md)) plus the
character-range overlay primitive. [Back to the component library](README.md).

---

## Markdown

![Markdown demo](media/markdown_demo.gif)

A read-only CommonMark-ish renderer: headings, emphasis, inline + fenced code,
tables, lists, links — with a hand-written parser. Exposes link regions so the
reducer can implement focus/activation.

With `.diagrams(true)` a fenced ` ```mermaid `, ` ```structurizr `, or
` ```canvas ` block is rasterised **inline into the document flow** as the
diagram it describes — the renderer hands the fence body to
[Mermaid](#mermaid) / [Structurizr](#structurizr) / [JsonCanvas](#jsoncanvas)
and splices the drawn rows between the prose, scrolled and clamped like the
text around them. It is **off by default** (the fence stays a verbatim code
block), so `Markdown::new` is byte-identical — a purely additive opt-in, the
same total projection `rstui_ai::stream_markdown` uses for an inline diagram
([ADR 0012](../adr/0012-widget-composition-and-layout-model.md)). A
non-diagram fence is untouched and an unparseable diagram degrades to the
renderer's own placeholder, never a panic.

A diagram parse+layout is a `widget/markdown/render`-class cost *per
diagram* — far more than the cheap prose re-wrap immediate mode assumes —
so a screen that embeds diagrams *and* animates pays it every idle frame
(~4.4 ms for one Mermaid + one Structurizr, and a clamp-in-view screen
measures twice a frame). Attach a caller-owned `DiagramCache` with
`.diagram_cache(&cache)`: the fence body is immutable, so its rasterised
rows are memoised by `(source, width)` — the first frame at a width
misses and computes them (byte-identical), every later frame is an `O(1)`
lookup (a Mermaid+Structurizr doc went 4.70 ms → 31 µs, restoring 60 fps).

For a live answer or command preview, use
`Markdown::new(text).streaming(true)`. Up to 2,048 UTF-8 bytes can
draw and count rows directly without adding every partial answer to
the shared render cache. This also works automatically outside a cache.
Paragraphs, headings and highlighted code have a short path. Links,
footnotes, quotes, lists, tables and diagram fences can use the same
grammar as a prepared document, rendering one block at a time. The
grammar handles 48 nested list or quote levels and 48 levels of inline
markup. Deeper markers become literal text.

Small inputs use inline storage. A high number of tokens, rows, links
or table columns can grow the temporary lists. Longer sources and an
explicit diagram cache use the ordinary layout path. An explicit
`.cache(&cache)` takes precedence over streaming.

For hover or click handling, `with_link_at` on both Markdown and Mermaid
visits just the matching index and URL. The callback can inspect the
target without allocating a URL string. For example, resolve an issue
number from the label under the pointer.

```rust
use rstui_core::{Position, Rect};
use rstui_widgets::Markdown;

let body = Markdown::new("See [ticket](#42)");
let ticket = body.with_link_at(Position::new(4, 0), Rect::new(0, 0, 40, 2),
    |_, url| url.strip_prefix('#')?.parse::<u64>().ok());
assert_eq!(ticket.flatten(), Some(42));
```

A miss returns `None` without calling the visitor. Use
`link_activation_at` to retain an owned URL beyond the callback.
For repeated hits on a long document, reuse `MarkdownDocument::link_at`
and borrow the corresponding `links()[index].href`.

For a scrolling document, keep a `MarkdownCache` in the model and attach
it with `.cache(&cache)` on each draw. The key includes the exact source
text, content width, focused link, diagram setting and theme. Changing
the scroll offset or base style reuses the layout. The renderer borrows
the visible rows and applies the base style without editing cached spans.

`with_link_at` shares the wrapped target index in the same cache entry.
A hit borrows the URL and a miss skips the callback. Both avoid a second
layout. You can also clear the cache inside the callback. The current
entry stays alive until the callback returns. Only the visible links
are copied if you request an owned `link_regions` vector. For a very
large source, `MarkdownDocument` avoids hashing the text on every move.

Use `.line_count(inner.width)` for the scroll limit. It reads the cached
row count without cloning the document. `.lines(width)` still returns an
owned copy when you need to edit or retain individual rows. Both caches
follow [ADR 0025](../adr/0025-caller-owned-line-cache.md).

- **Companion types:** `MarkdownTheme`, `LinkRegion`, `MarkdownCache`, `DiagramCache`, [`Link`](#link)
- **State model:** pure projection of caller-owned markdown source + optional focused-link index; `MarkdownCache`/`DiagramCache` (if attached) are caller-owned model state, read through like a `ScrollState`.

```rust
Markdown::new(src: &str)
.theme(MarkdownTheme) .focused_link(index: usize)
.diagrams(bool)                     // opt-in: ```mermaid/```structurizr/```canvas → inline diagram
.cache(&MarkdownCache)              // memoise the whole parse and layout
.line_count(width: u16) -> usize    // display rows at this content width
.lines(width: u16) -> Vec<Line<'static>>
.diagram_cache(&DiagramCache)       // memoise embedded diagrams by (source,width)
.links() -> Vec<Link>               // for keyboard focus/activation
.link_regions(area: Rect) -> Vec<LinkRegion>  // hit-test rectangles
.link_at(pos: Position, area: Rect) -> Option<usize>
.scroll_rows(offset: usize) .opaque(bool)
.prepare(width: u16) -> MarkdownDocument
```

Choose `.opaque(true)` when the document owns all interior cells. With a cache this retains a raster of at most one viewport, up to 262,144 cells. A one-row scroll reuses the overlap. The default preserves the background content. For repeated hit tests and headings, prepare a [DocumentView](#documentview).

**Demo:** `cargo run -p rstui-widgets --example markdown_demo`

---

## Link

![Link demo](media/markdown_links_demo.gif)

The link-span model (label + href) and the activation event shape `Markdown`
and `Mermaid` share. A pure data structure, not a projection.

- **Companion types:** `LinkActivation`

```rust
Link::new(label: impl Into<Cow<str>>, href: impl Into<Cow<str>>)
Link::activate(index: usize) -> LinkActivation
```

**Demo:** `cargo run -p rstui-widgets --example markdown_links_demo`

---

## Mermaid

![Mermaid demo](media/mermaid_demo.gif)

One read-only widget that renders **any** Mermaid diagram. It dispatches on
the header keyword to a hand-written per-type parser + **deterministic**
integer layout (no layout engine, no float jitter — same source, same
picture, every time): `flowchart`/`graph` (the original bus-routed
box-and-arrow renderer), `sequenceDiagram`, `classDiagram`,
`stateDiagram-v2`, `erDiagram`, `journey`, `gantt`, `pie`, `quadrantChart`,
`requirementDiagram`, `gitGraph`, `mindmap`, `timeline`, `sankey-beta`,
`xychart-beta`, `block-beta`, `packet-beta`, `kanban`, `architecture-beta`,
`radar-beta`, the `C4*` family, and `zenuml`. An unrecognised header
degrades to a legible placeholder, never a panic; non-flowchart types share
one `Surface` toolkit and approximate non-textual shapes honestly (a radar
is a polygon of spokes, a mindmap a left-rooted bracket tree). Zero new
dependencies — every parser is line-oriented and lenient. Embeds **inline**
in a [Markdown](#markdown) document — a fenced ` ```mermaid ` block — when
the document is built with `.diagrams(true)`.

The shared drawing grid used by the non-flowchart renderers,
Structurizr and JSON Canvas keeps up to 48,000 cells and 32 styles in
local scratch storage. Each cell uses four bytes. The renderer selects
one of three stack sizes for up to 2,048, 8,192 or 48,000 cells. The
largest uses 192,000 bytes for the cells, which matters on threads with
a custom small stack. Larger grids or palettes switch to heap storage
without truncation. This covers the drawing grid only. Parsing, layout
and collecting link targets have separate storage costs. For repeated
draws and interactive panning see [DiagramView](#diagramview).

Flowcharts can draw directly from source or borrow the public graph.
The node and route grid also uses four bytes per cell for small graphs
up to 48,000 cells. Pointer motion only needs geometry. Call `link_at`
on hover and `link_activation_at` on release to copy the chosen URL.
Collecting every target with `link_regions` or `links` creates an owned
list. Reuse that list when navigating by keyboard.

- **Companion types:** `MermaidError`, `MermaidTheme`, `MermaidGraph` (flowchart AST), [`Link`](#link)
- **State model:** caller-owned source or flowchart model.

```rust
Mermaid::new(src: &str)
Mermaid::parse(src: &str) -> Result<MermaidGraph, MermaidError>
Mermaid::from_graph(graph: &MermaidGraph)
.theme(MermaidTheme)
.links() -> Vec<Link>  .link_regions(area: Rect) -> Vec<LinkRegion>
.link_at(pos: Position, area: Rect) -> Option<usize>
.link_activation_at(pos: Position, area: Rect) -> Option<LinkActivation>
```

**Demo:** `cargo run -p rstui-widgets --example mermaid_demo`

---

## Structurizr

![Structurizr demo](media/structurizr_demo.gif)

A read-only [Structurizr DSL](https://docs.structurizr.com/dsl/language)
view: parses a real subset of the C4-model DSL (`workspace` → `model` of
`person`/`softwareSystem`/nested `container`/`component` + `->`
relationships, and `views`) and lays out the selected view as a
**deterministic** C4 diagram — stereotyped element cards, a dashed boundary
box around a system's containers, and labelled relationship arrows, with a
`‹ k/n ›` view pager. A *separate* diagramming language from
[Mermaid](#mermaid), so a separate widget; the two share one internal
drawing surface (`crate::diagram`) rather than reinventing rasterisation.
Hand-written brace/quote/comment-aware parser, zero new dependencies,
lenient (an unparseable line is skipped, never a panic). Embeds **inline**
in a [Markdown](#markdown) document — a fenced ` ```structurizr ` block —
when the document is built with `.diagrams(true)`.

Direct draws borrow the workspace text while parsing. The scanner keeps
128 logical lines, 512 tokens and 8,192 bytes of decoded text inline.
The model has inline space for 32 elements, 48 relationships and eight
views. Large inputs and long names or tag lists use dynamic storage.
`Structurizr::parse` returns an owned workspace for callers that need to
inspect or edit the model. Use [`prepare`](#diagramview) to keep the
same rendered view while its position or clip changes.

- **Companion types:** `StructurizrError`, `StructurizrTheme`, `Workspace`
  (C4 model AST: `Element`/`ElementKind`/`Relationship`/`View`/`ViewKind`)
- **State model:** pure projection of caller-owned DSL source + an optional
  selected view index.

```rust
Structurizr::new(src: &str)
.block(Block) .style(Style) .theme(StructurizrTheme)
.view(index: usize)            // select/page a view (wraps)
Structurizr::parse(src) -> Result<Workspace, StructurizrError>
```

**Demo:** `cargo run -p rstui-widgets --example structurizr_demo`

---

## JsonCanvas

![JsonCanvas demo](media/json_canvas_demo.gif)

A read-only [JSON Canvas 1.0](https://jsoncanvas.org/) renderer — the
**explicit-placement** complement to auto-layout Mermaid/Structurizr.
Mermaid and the Structurizr DSL describe structure and a layout engine
positions it; JSON Canvas is a `{ "nodes": [...], "edges": [...] }`
document where every node carries integer `x`/`y`/`width`/`height`, so the
author (an AI tool, Obsidian Canvas, a human) controls the layout. A
hand-written **zero-dependency, total** JSON scanner (the ADR 0002 §4
precedent, like [Mermaid](#mermaid)/[Structurizr](#structurizr)) parses the
whole 1.0 spec; the bounding box is scaled to fit the area so the chosen
*relative* placement is preserved and snapshot-testable. Malformed/hostile
input never panics. Shares the internal `crate::diagram` surface the other
diagram widgets render onto. It is the format an agent emits when it needs
to place objects itself (advertised via `rstui_jsonui::capability`). Embeds
**inline** in a [Markdown](#markdown) document — a fenced ` ```canvas `
block — when the document is built with `.diagrams(true)`.

Direct draws use a flat JSON scanner. Keys and values share space for 256
tokens and 4,096 bytes of decoded UTF-8. The renderer keeps up to 32 nodes
and 32 edges inline. Each limit applies independently, so a description
with many properties can cross the token budget first. Larger inputs
use dynamic storage. The public `JsonCanvas::parse` still returns an owned
model. For repeated draws, `from_parsed` skips scanning and
[`prepare`](#diagramview) also skips layout.

- **Companion types:** `JsonCanvasError`, `JsonCanvasTheme`,
  `json_canvas::Canvas` (AST: `CanvasNode`/`NodeKind`/`CanvasEdge`/
  `Side`/`Endpoint`/`CanvasColor`)
- **State model:** pure projection of caller/agent-owned JSON Canvas source.

```rust
JsonCanvas::new(src: &str)
.block(Block) .style(Style) .theme(JsonCanvasTheme)
JsonCanvas::parse(src) -> Result<Canvas, JsonCanvasError>
```

**Demo:** `cargo run -p rstui-widgets --example json_canvas_demo`

---

## Extmark

![Extmark demo](media/extmark_demo.gif)

A styled character-index range overlay (Neovim-style "extmark"): the model for
`@`-mention pills and inline highlights, optionally *atomic* (cursor skips
over it as a unit). Consumed by `Input` and `Editor`.

- **State model:** pure data — the reducer owns and re-derives the list each frame.

```rust
Extmark::new(range: Range<usize>, style: Style)
Extmark::pill(range: Range<usize>, style: Style)
```

**Demo:** `cargo run -p rstui-code --example extmark_demo`

---

Next: [Forms & data](forms-and-data.md) ·
[Navigation & layout](navigation-and-layout.md) ·
[Overlays & control](overlays-and-control.md) · [Core set](core-set.md)

---

## DocumentView

![DocumentView demo](media/document_view_demo.gif)

Show a prepared Markdown document at a row offset beyond terminal coordinate limits.

- **Companion types** `MarkdownDocument`, `Heading`, `Link`, `LinkRegion`
- **State model** Keep the prepared document and scroll offset in the model. Prepare again when source, width, theme or focus changes. Pass the same area and scroll to hit testing. `anchor` resolves duplicate-safe fragments.

```rust
Markdown::new(source).prepare(width: u16) -> MarkdownDocument
.headings() -> &[Heading]
.anchor(fragment: &str) -> Option<usize>
.heading_at(row: usize) -> Option<&Heading>
.link_row(index: usize) -> Option<usize>
.link_at(point: Position, area: Rect, scroll: usize) -> Option<usize>
.link_regions(area: Rect, scroll: usize) -> impl Iterator<Item = LinkRegion>
.view(scroll: usize) -> DocumentView<'_>
```

When the document owns the entire pane, keep a `RowCache` in app state.
The first call at the reserved size fills the viewport. Scrolling one row
then rasterizes only the exposed line. When you need to retain cells
beneath the document, use `frame.render_widget` for a transparent view.

```rust
// Once, when the initial body size is known
let cache = RowCache::with_size(body.size());

// In each view
doc.view(top).marks(&marks).render_opaque(body, frame.buffer_mut(), &cache);
```

**Demo** `cargo run -p rstui-widgets --example document_view_demo`

---

## DocumentOutline

![DocumentOutline demo](media/document_outline_demo.gif)

A table of contents that follows scrolling, centers the highlighted heading and resolves clicks to the same heading index. Only visible labels are visited.

- **Companion types** `MarkdownDocument`, `Heading`, `DocumentCursor`, `DocumentPosition`, `DocumentBlock`, `DocumentKind`, `TextMark`, `TextMarks`.
- **State model** Rebuild the document and marks after reflow. The reducer keeps the cursor and bounded jump history.

```rust
let doc = Markdown::new("# Guide\n\n## Jobs").prepare(80);
let mut cursor = DocumentCursor::new(32);
cursor.follow(&doc, "#jobs");
let outline = DocumentOutline::new(&doc).follow(cursor.row(&doc));
if let Some(i) = outline.hit_test(area, point) {
    cursor.jump(&doc, doc.headings()[i].row);
}
frame.render_widget(outline, area);
```

**Demo** `cargo run -p rstui-widgets --example document_outline_demo`

---

## ExampleTabs

![ExampleTabs demo](media/example_tabs_demo.gif)

Switch between file examples or sections of a document. The tab strip keeps the selection visible and uses the same geometry for pointer input.

- **Companion types** `MarkdownExamples`, `ExampleMode`, `ExampleHit`, `MarkdownDocument`, `DocumentTask` and `Tabs`.
- **State model** Prepare once for the active width. The reducer holds the selection and vertical offset. `body` exposes the visible rectangle and underlying document row for annotations.

```rust
let panels = Markdown::new(source).prepare_examples(80, ExampleMode::Files);
let view = panels.view(selected).scroll(offset);
let hit = view.hit_test(area, point);
frame.render_widget(view, area);
```

**Demo** `cargo run -p rstui-widgets --example example_tabs_demo`

---

## DiagramView

![DiagramView demo](media/diagram_view_demo.gif)

Pan a fixed diagram under a stationary frame. The view preserves the background under transparent cells and clips hit targets to the viewport. [Pan a prepared diagram](../agent-ui.md#pan-a-prepared-diagram) shows a linked view.

- **Companion types** `PreparedDiagram`, `mermaid::LinkRegion`, `Link`, `Position`.
- **State model** Call `prepare(size)` on `Mermaid`, `JsonCanvas`, `Structurizr` or the AI `Diagram` when the source, layout size or theme changes. Keep an offset and selected link in the reducer. `window` gives the visible content rectangle, and `reveal_link` suggests an offset that brings the link into view. `link_at` indexes `PreparedDiagram::links`.

```rust
Mermaid::new(source).prepare(size)
JsonCanvas::from_parsed(&canvas).prepare(size)
Structurizr::new(source).prepare(size)
layer.view().offset((left, top)).highlight_link(index, style)
view.window(area)  view.max_offset(area)
view.reveal_link(index, area)  view.link_regions(area)
view.link_at(position, area)
```

**Demo** `cargo run -p rstui-widgets --example diagram_view_demo`
