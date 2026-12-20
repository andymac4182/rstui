# ADR 0028 · Reusable render storage, virtual views and terminal scrolling

- **Status** Implemented on the performance branch, pending maintainer review
- **Date** 2026-12-19
- **Related** [Composition](0012-widget-composition-and-layout-model.md),
  [terminal compatibility](0013-terminal-emulator-compatibility.md) and
  [line caches](0025-caller-owned-line-cache.md)

## Context

At 400×120 a frame contains 48,000 cells. A one-row scroll changes the
screen position of most of a document. Rebuilding a large dataset, laying
out an unchanged document and comparing every interior cell can dominate
the cost of handling the key that caused the move.

## Decision

Keep complete immediate-mode frames. Separate the costs of creating or
changing content from projecting existing content into a viewport.

1. Widgets accept borrowed slices, prepared text and caller-owned models.
   Index measured rows with [`VirtualAxis`](../../crates/rstui-core/src/virtual_axis.rs).
   Window logical indices before converting to terminal coordinates. Use
   the same placements for input and rendering.
2. A [`RenderCache`](../../crates/rstui-widgets/src/render_cache.rs) belongs
   to the app. A synchronous scope lends it to nested widgets on the drawing
   thread. Dropping the guard restores the previous scope, including on
   unwind. Explicit widget caches take precedence. A missing or reentrant
   scratch slot falls back to temporary storage. Clear scratch on use and
   cap retained storage for inputs with unbounded growth.
3. A [line cache](../../crates/rstui-widgets/src/line_cache.rs) compares the
   source and all layout inputs. It retains at most 128 entries with
   an estimated 16 MiB budget per cache. A result over budget can render
   directly. The cache keeps source text until eviction or disposal.
4. With `Markdown::opaque(true)`, the document replaces every interior
   cell over an explicit base style. A [row cache](../../crates/rstui-core/src/buffer/rows.rs)
   holds at most one viewport of painted cells, capped at 262,144. Shared
   slices use weak references. Prepared Markdown and diff views use an
   immutable vector with a unique ID, so the cache holds no document alive.
   ID exhaustion selects direct painting. Width, height, base cell or source
   changes invalidate the raster. For sparse opaque pages the cache copies
   each row through its last changed cell only when a matching fill is
   known or can be restored from the panel's dirty tiles. Other pages keep
   the rectangular copy. The default transparent path
   keeps style composition with earlier widgets.
5. A private origin on a complete opaque rectangle proves where the same
   cells were painted in the previous frame. It is discarded on mutation
   of any overlapping region, including access to a mutable row or cell.
   Exhausting origin IDs disables the shortcut. Equality and ordinary
   diffs still describe the actual cell grids.
6. The [terminal backend](../../crates/rstui-crossterm/src/scroll.rs)
   estimates savings using glyph samples. It can move a single row or
   use the exact displacement of a proven overlap for wheel input and
   batched keys. It scrolls full-width rows, resets the margins,
   repaints every exposed row and
   compares surrounding cells including styles. An exact origin match
   permits skipping a proven overlap at the displacement actually issued.
   A bad estimate can increase output size. It cannot justify omitting a
   correction. The memory backend uses rectangular copies and edge diffs.
7. `Frame::copy_previous` copies a rectangle from the last presented frame.
   The buffer records the source and destination. Only an exact match with
   an issued scroll operation allows comparisons to be skipped. Overlapping
   edits invalidate this information. The chat example tests the result
   against a complete redraw across resizes, selection and pin changes.
8. The ANSI writer retains the current style and cursor while encoding a
   batch. It can address a column directly on the same row using CHA. A
   cursor move after wrapping or changing rows uses full coordinates.
9. [Diff](../../crates/rstui-code/src/diff.rs) counts rows from borrowed
   lines. Both the count and the layout use the same change groups and
   gutter thresholds. A syntax cache compares the complete patch and
   syntax styles, independent of width and offset. It holds up to 64
   entries. Git review clears it when the selected patch changes. A
   separate single-entry cache retains styled rows across vertical
   scrolls for [bounded patches](../git-review.md#large-patches).
10. In a synchronized truecolor update without a scroll command the Unix
    [writer](../../crates/rstui-crossterm/src/backend/runs.rs) combines
    adjacent ASCII cells into runs on the stack. In a batch with repeated
    RGB changes, strictly increasing positions allow the writer to group
    disjoint runs by style. The first and last runs stay in place. Unicode
    and control characters delimit batches. Unordered positions, overlapping
    cells and complex palettes keep their original order.
11. `Backend::draw_partial` receives complete buffers and a rectangle that
    stayed in place. A memory display can skip this rectangle and a second
    one after a translated copy. With the full current grid the ANSI writer
    can repaint an unchanged gap of up to four printable ASCII cells in the
    same style. A raw iterator passed to `Backend::draw` has no such proof.
12. [WidgetCache](../../crates/rstui-core/src/widget_cache.rs) keeps a single
    opaque panel and its cursor. A frame builder paints absolute coordinates
    in a clipped layer on a miss. Geometry and the caller's key must match
    for reuse. Paint animations and selection highlights after the panel.
    The gallery compares replay with a fresh terminal under navigation,
    focus and theme changes. `SelectionSpan` clips by row so copying a
    panel selection requires no intermediate cell grid.

13. [Pane scrolling](../../crates/rstui-crossterm/src/scroll_pane.rs)
    uses exact copied rectangles to set top, bottom, left and right
    margins. The writer repaints every exposed cell and resets margins
    within the synchronized update. This requires explicit opt-in because
    an emulator ignoring [DEC mode 69 and DECSLRM](https://ghostty.org/docs/vt/csi/decslrm)
    might scroll the whole row instead. See also the
    [xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html).

14. [Frame coverage](../../crates/rstui-core/src/buffer/damage.rs)
    stores 16 masks of 32 bits inside each buffer. Terminal grids of
    at least 2,048 cells track writes and mutable borrows. A zero bit
    proves that a tile matches the base fill and an optional second fill
    inside one opaque panel. Applying a full-screen backdrop changes the
    base outside that panel. When both fills and the panel bounds agree,
    ordinary diffs can skip tiles untouched in **both** frames. A sparse reset clears just the previously touched runs on a
    blank base. Range clipping, style-only edits, copies and erasures use
    the same rules. Dense writes fall back to a linear scan. Memory
    surfaces copy the affected spans directly. Streaming backends
    continue to emit only the individual changes. An independent test
    compares these indexes to a complete scan.

## Consequences

The [facade](../building-apps.md) scopes reusable storage to a run.
Applications calling the individual layers choose their own scopes. Do
not hold a scope across an async suspension. Use a scope inside a
synchronous `view` when using an async driver.

The automatic terminal optimization is limited to a Unix full-screen TTY
with a recognized `TERM` family. Set `RSTUI_NO_SCROLL=1` for plain diffs.
Custom writers opt in explicitly. See the [xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
for DECSTBM, SU/SD and CHA.

Fixed-capacity rendering can run without heap traffic after warmup.
Construction, resizing, first use, eviction and data I/O have separate
costs. The [allocation audit](../component-performance.md) measures both
warm and cold fixtures. The [benchmark suite](../benchmarking.md) measures
full draws, terminal output and CPU work separately.
