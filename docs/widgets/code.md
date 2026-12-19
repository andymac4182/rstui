# Code

The code-editing widget set — its own crate, `rstui-code`, split out of
`rstui-widgets` so the universally-depended-on `rstui-core`/`rstui-widgets`
stay tree-sitter-free; only `rstui-code` consumers pull tree-sitter
([ADR 0024](../adr/0024-code-widget-crate-and-treesitter-exemption.md), which
supersedes [ADR 0023](../adr/0023-treesitter-tier1-excluded-leaf-crate.md) and
amends [ADR 0022](../adr/0022-syntax-colour-and-symbol-engine.md)). Every
widget here follows the exact same **pure projection** pattern as the rest of
the framework — it implements `rstui_core::Widget`, stamps glyphs through
`Buffer::set_cell`/`set_str`, and is total (degenerate input clips or no-ops,
never panics). [Back to the component library](README.md).

- Every widget has a runnable demo: `cargo run -p rstui-code --example <name>`.
- Every widget has a recorded GIF under [`media/`](media/) (regenerate with
  `cargo xtask record`, see [Recording](../recording.md)).

---

## Editor

![Editor demo](media/editor_demo.gif)

A multi-line text-entry panel with a rendered 2-D caret and caller-owned 2-D
scroll — `Input`'s multi-line sibling.

- **Companion types:** `Extmark`
- **State model:** pure projection of a borrowed caller-owned [`TextArea`](../core-reference.md#textarea) + 2-D scroll + `focused`.

```rust
Editor::new(area: &TextArea)
.scroll((visual_row, column)) .focused(bool)
.opaque() // start the content area from blank cells before styling
.placeholder(impl Into<Cow<str>>) .cursor_style(Style) .extmarks(&[Extmark])
```

Crate: `rstui-code` (ADR 0024) — `use rstui_code::…`

**Demo:** `cargo run -p rstui-code --example editor_demo`

---

## Diff

![Diff demo](media/diff_demo.gif)

A unified-diff parser with a line-number gutter, a three-colour scheme and
intra-line word highlighting. Unified or split (side-by-side) layout.

- **Companion types:** `DiffLayout` (`Unified`/`Split`), `DiffTheme`, `DiffCache`, `DiffSyntaxCache`
- **State model:** pure projection of caller-owned diff source text.

```rust
Diff::new(src: &str)
.layout(DiffLayout) .side_by_side() .syntax(bool) .theme(DiffTheme) .cache(&cache) .scroll(offset)
.row_count(width)
```

Keep a `DiffCache::new()` alongside the patch for repeated draws.
Vertical scrolling and `row_count` reuse the prepared rows. Changes to
the source, width or layout options invalidate the single stored entry.
`lines(width)` still returns an owned copy. With no prepared rows,
`row_count(width)` scans the borrowed patch without allocating or
running syntax analysis. Rendering only styles the requested window.
A visible deletion can still use its offscreen addition for word marks.

For tree-sitter highlighting, keep a separate `DiffSyntaxCache` on
the model. Attach it with `.tree_sitter(true).syntax_cache(&syntax)`
to reuse both sides of each file even across resizes or layout changes.
A new patch compiles one analyzer per language. See [Git review](../git-review.md#large-patches)
for a full-screen example.

Crate: `rstui-code` (ADR 0024) — `use rstui_code::…`

**Demo:** `cargo run -p rstui-code --example diff_demo`

---

## LineNumberGutter

![LineNumberGutter demo](media/line_number_gutter_demo.gif)

A right-aligned numeric gutter with an optional per-row sign column and an
inner accessor — the gutter `Editor`/`Diff`-style views render beside.

- **State model:** pure layout projection of caller-owned line-number metadata.

```rust
LineNumberGutter::new(first: u64, rows: usize)
.signs(&[char]) .row_styles(&[Style])
.inner(area: Rect) -> Rect          // the text rect beside the gutter
```

Crate: `rstui-code` (ADR 0024) — `use rstui_code::…`

**Demo:** `cargo run -p rstui-code --example line_number_gutter_demo`

---

Next: [Core set](core-set.md) · [Rich rendering](rich-rendering.md) ·
[Forms & data](forms-and-data.md) ·
[Navigation & layout](navigation-and-layout.md) ·
[Overlays & control](overlays-and-control.md)

---

## CodeBlock

![CodeBlock demo](media/code_block_demo.gif)

A read-only source panel with a language and file caption, line numbers, horizontal and vertical scrolling, a focused range and a copy target. Prepare a `CodeDocument` once, then switch syntax colors or add line and character marks independently.

- **Companion types** `CodeDocument`, `SyntaxKind`, `SemanticSpan`, `CodeHit`, `CopyCode`, `LineLexer`, `SyntaxStyles` and `rstui_widgets::TextMarks`
- **State model** The app keeps the document, annotations and viewport. `hit_test` returns the original source location and `copy_text` borrows exact input text, including CRLF and tabs.

```rust
CodeDocument::from_file(path, source)
CodeDocument::new(source).parsed(TsLanguage::Rust)
doc.embedded(characters, language)
doc.apply([SemanticSpan::new(characters, SyntaxKind::Type)])
CodeBlock::new(&doc).file(name).syntax(&palette).scroll(row, column)
    .focus(lines).marks(&annotations)
view.hit_test(area, position) -> Option<CodeHit>
view.copy_text(area, CopyCode::Visible) -> &str
```

**Demo** `cargo run -p rstui-code --example code_block_demo`
