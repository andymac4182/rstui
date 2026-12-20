//! The hot-path scenarios, each measured through `rstui-core`'s public API
//! only — this crate never reaches into another stream's internals (it is a
//! consumer of the published surface, exactly like a downstream app).
//!
//! Every scenario does its allocation/setup *outside* the timed closure and
//! measures only the operation named in the brief as a hot path:
//!
//! - `buffer/diff/*` — the per-frame change set a backend flushes. Four
//!   shapes because the cost profile differs sharply: idle (no change),
//!   a small update, a full repaint, and the resize-invalidation path.
//! - `buffer/fill` — allocating and filling a frame-sized grid.
//! - `buffer/set_str` — stamping styled text into every row (what widgets do).
//! - `buffer/clear_region` — the opaque-overlay reclaim a modal/popup runs.
//! - `layout/split/nested` — solving a realistic nested app layout.
//!
//! Frame size defaults to 400×120 (48,000 cells), set via RSTUI_BENCH_SIZE,
//! so numbers are comparable run to run.

use rstui_core::{
    Buffer, Cell, Color, Constraint, Event, KeyModifiers, Layout, MouseEvent, MouseEventKind,
    Position, Rect, Selection, Style, Text, TextArea, Widget, selected_text,
};
use rstui_runtime::{App, Cmd, Frame, Harness};
use rstui_widgets::{
    DataColumn, DataRow, DataTable, DataTableState, JsonCanvas, List, ListItem, Markdown,
    MarkdownCache, Paragraph, ProjectionCache, Row, SortDirection, Structurizr, Table, Tree,
    TreeItem, Wrap,
    data_table::{project, project_cached},
};

use crate::measure::{Bench, Stats};

/// A scenario's measuring function: do its own setup, then time only the hot
/// op via [`Bench::run`], returning the per-iteration [`Stats`]. A named
/// alias because the bare `fn` pointer is, on its own, a `clippy`
/// `type_complexity` violation everywhere it appears.
pub(crate) type Scenario = fn(&Bench) -> Stats;

/// Full-screen terminal grid, at the origin.
fn frame() -> Rect {
    Rect::from_size(crate::screen::size())
}

/// A representative mixed-glyph line. `set_str` clips at the right edge, so a
/// line longer than the frame just fills the row.
const PATTERN: &str = "the quick brown fox jumps over the lazy dog 0123456789 ── ";

/// Fill every row of `buf` with [`PATTERN`] in the default style.
fn paint(buf: &mut Buffer) {
    let style = Style::new();
    for y in 0..frame().height {
        buf.set_str(Position::new(0, y), PATTERN, style);
    }
}

/// `buffer/diff/identical` — diff two identical painted frames. Zero changes,
/// but every cell is still compared: the idle steady-state redraw cost.
fn buffer_diff_identical(bench: &Bench) -> Stats {
    let mut previous = Buffer::empty(frame());
    paint(&mut previous);
    let current = previous.clone();
    bench.run(|| current.diff(&previous))
}

/// `buffer/diff/sparse` — one changed row against an otherwise identical
/// frame: a status line or cursor blink update.
fn buffer_diff_sparse(bench: &Bench) -> Stats {
    let mut previous = Buffer::empty(frame());
    paint(&mut previous);
    let mut current = previous.clone();
    current.set_str(
        Position::new(0, frame().height / 2),
        "── changed row ──",
        Style::new(),
    );
    bench.run(|| current.diff(&previous))
}

/// `buffer/diff/full` — every cell differs: a full repaint or scroll.
fn buffer_diff_full(bench: &Bench) -> Stats {
    let previous = Buffer::empty(frame());
    let current = Buffer::filled(frame(), Cell::new('#'));
    bench.run(|| current.diff(&previous))
}

/// `buffer/diff/resized` — areas differ, so the whole surface is invalidated
/// and re-emitted (the resize path, distinct from a same-size diff).
fn buffer_diff_resized(bench: &Bench) -> Stats {
    let previous = Buffer::empty(frame());
    let current = Buffer::empty(Rect::new(0, 0, frame().width + 1, frame().height));
    bench.run(|| current.diff(&previous))
}

/// `buffer/fill` — allocate and fill a fresh frame-sized grid.
fn buffer_fill(bench: &Bench) -> Stats {
    bench.run(|| Buffer::filled(frame(), Cell::new('x')))
}

/// `buffer/set_str` — stamp a styled line into every row of a reused frame
/// buffer: the per-frame text-rendering throughput widgets pay.
fn buffer_set_str(bench: &Bench) -> Stats {
    let mut buf = Buffer::empty(frame());
    let style = Style::new();
    bench.run(|| {
        let mut last = Position::ORIGIN;
        for y in 0..frame().height {
            last = buf.set_str(Position::new(0, y), PATTERN, style);
        }
        last
    })
}

/// `buffer/clear_region` — reclaim an inner rectangle, the opaque-overlay
/// primitive a modal/popup runs every frame it is visible. The trailing
/// read keeps the optimizer from eliding the clear.
fn buffer_clear_region(bench: &Bench) -> Stats {
    let mut buf = Buffer::filled(frame(), Cell::new('x'));
    let inner = Rect::new(40, 12, 80, 24);
    bench.run(|| {
        buf.clear_region(inner);
        buf.get(Position::new(40, 12)).cloned()
    })
}

/// `layout/split/nested` — solve a realistic app frame: a header/body/footer
/// vertical split, then a sidebar/content/aside horizontal split of the body.
fn layout_split_nested(bench: &Bench) -> Stats {
    let area = frame();
    let outer = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ]);
    let inner = Layout::horizontal([
        Constraint::Length(24),
        Constraint::Fill(1),
        Constraint::Min(20),
    ]);
    bench.run(|| {
        let rows = outer.split(area);
        inner.split(rows[1])
    })
}

/// `edit/textarea/insert` — one keystroke into a mid-sized document: the
/// per-keypress cost the chat composer / IDE editor pays (BN03). Insert then
/// immediately delete so the document and cursor are stable across
/// iterations, isolating the `byte_at` + cached `char_len` edit path
/// (CM-2/CM-4) rather than measuring an ever-growing buffer.
fn edit_textarea_insert(bench: &Bench) -> Stats {
    let doc: String = (0..200)
        .map(|i| format!("{i:>4}  the quick brown fox jumps over the lazy dog 0123456789\n"))
        .collect();
    let mut ta = TextArea::from_value(doc);
    ta.set_cursor(100, 20);
    bench.run(|| {
        ta.insert_char('x');
        ta.delete_backward()
    })
}

/// `selection/extract` — the copy path: read a large drag-selected region
/// out of the content buffer as text (BN03). A full-frame selection over a
/// painted full-screen buffer, the worst case `selected_text` walks.
fn selection_extract(bench: &Bench) -> Stats {
    let mut buf = Buffer::empty(frame());
    paint(&mut buf);
    let mut sel = Selection::new();
    sel.start(Position::new(0, 0));
    sel.extend(Position::new(frame().width - 1, frame().height - 1));
    bench.run(|| selected_text(&buf, &sel))
}

/// A representative multi-cell dataset, built once outside the timed
/// closure (the scenario brief: only the hot op is measured).
fn rows_data(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!("{i:>5}  the quick brown fox jumps over the lazy dog 0123456789"))
        .collect()
}

/// `widget/list/render` — project + stamp a long `List` (the kitchen-sink
/// log/menu pane): the immediate-mode per-frame cost of building the
/// `Vec<ListItem>` from borrowed rows and rendering the visible window.
fn widget_list_render(bench: &Bench) -> Stats {
    let data = rows_data(1000);
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        List::new(data.iter().map(|s| ListItem::new(s.as_str()))).render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/table/render` — a 200×4 data grid: per-frame `Vec<Row>` build,
/// column solve, and cell stamping (the `Table` hot path T1/T3/T5 cover).
fn widget_table_render(bench: &Bench) -> Stats {
    let data: Vec<[String; 4]> = (0..200)
        .map(|i| {
            [
                format!("row {i}"),
                format!("value {}", i * 7),
                "the quick brown fox".to_owned(),
                format!("{}%", i % 100),
            ]
        })
        .collect();
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        Table::new(
            data.iter().map(|c| Row::new(c.iter().map(String::as_str))),
            [Constraint::Fill(1); 4],
        )
        .render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// A `DataTable` fixture: `rows × cols` cells of realistic, deterministic,
/// *varied* content (so a sort actually has work) — the shape a real data
/// grid holds, not a degenerate one-char fixture.
fn datatable_fixture(
    rows: usize,
    cols: usize,
) -> (Vec<DataColumn<'static>>, Vec<DataRow<'static>>) {
    let columns: Vec<DataColumn> = (0..cols)
        .map(|c| DataColumn::new(format!("col{c}")))
        .collect();
    let data: Vec<DataRow> = (0..rows)
        .map(|i| {
            let shuffled = i.wrapping_mul(2_654_435_761) & 0x00ff_ffff;
            DataRow::new((0..cols).map(|c| match c {
                0 => format!("R{shuffled:08}"),
                1 => format!("name-{}", i % 9973),
                _ => format!("c{c}v{}", i % 1000),
            }))
        })
        .collect();
    (columns, data)
}

/// `widget/datatable/render` — a virtualized render of a **50 000**-row × 6-col
/// grid (the projection is built once, outside the timed closure — it is the
/// caller-owned per-state-change artifact, measured separately). Only the
/// ~47-row visible window is ever touched, so this must stay flat regardless
/// of row count: it is the regression guard that `DataTable`'s body render
/// never silently becomes O(rows). (Capacity sweep: identical cost at 1 000
/// and 1 000 000 rows.)
fn widget_datatable_render(bench: &Bench) -> Stats {
    let (columns, data) = datatable_fixture(50_000, 6);
    let state = DataTableState::new();
    let visual = project(&columns, &data, &state);
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        DataTable::new(&columns, &data, &visual, &state).render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/datatable/project` — the identity `project()` (no sort/filter/
/// group) over **50 000** rows: the common per-state-change cost a scroll or
/// selection re-runs. O(rows) but allocation-light (it builds the index
/// `Vec` then the `Vec<VisualRow>`, never touching cell text) — sub-10ms even
/// at 1 000 000 rows in the capacity sweep.
fn widget_datatable_project(bench: &Bench) -> Stats {
    let (columns, data) = datatable_fixture(50_000, 6);
    let state = DataTableState::new();
    bench.run(|| project(&columns, &data, &state).len())
}

/// `widget/datatable/project_sorted` — a single-key sorted `project()`. **2 000**
/// rows, not 50 000: a single-key sort. Since DT-OPT-1 the sort-key text
/// is precomputed once instead of `line_text`-allocated twice per
/// comparison (was O(n log n) *allocations*, the millions-row wall) — this
/// guards that the comparator stays allocation-free (`project_sorted` fell
/// 1.10 ms → ~0.21 ms at this N; far more at 1M).
fn widget_datatable_project_sorted(bench: &Bench) -> Stats {
    let (columns, data) = datatable_fixture(2_000, 6);
    let mut state = DataTableState::new();
    state.set_sort(Some((0, SortDirection::Ascending)));
    bench.run(|| project(&columns, &data, &state).len())
}

/// `widget/datatable/project_cached` — the same sorted projection read
/// through a warm caller-owned [`ProjectionCache`] (DT-OPT-1, the ADR 0025
/// seam, the `widget/markdown/cached` precedent): an unchanged-input
/// re-projection is an `O(1)` slot read, not the filter→group→sort→collapse
/// pipeline. Guards that the cache hit stays flat regardless of row count.
fn widget_datatable_project_cached(bench: &Bench) -> Stats {
    let (columns, data) = datatable_fixture(2_000, 6);
    let mut state = DataTableState::new();
    state.set_sort(Some((0, SortDirection::Ascending)));
    let cache = ProjectionCache::new();
    let _ = project_cached(&columns, &data, &state, &cache); // warm the slot
    bench.run(|| project_cached(&columns, &data, &state, &cache).len())
}

/// `widget/tree/render` — a 300-node tree (the files/navigation pane): the
/// clean per-widget exemplar, bounded to the visible window.
fn widget_tree_render(bench: &Bench) -> Stats {
    let data = rows_data(300);
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        Tree::new(
            data.iter()
                .enumerate()
                .map(|(i, s)| TreeItem::new((i % 5) as u16, s.as_str())),
        )
        .render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/paragraph/render` — soft-wrap + stamp a ~400-line document (the
/// scrollable transcript/description pane); PG-1 caps this to the window.
fn widget_paragraph_render(bench: &Bench) -> Stats {
    let text = rows_data(400).join("\n");
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        Paragraph::new(text.as_str())
            .wrap(Wrap { trim: false })
            .render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/markdown/render` — the heaviest widget: a full CommonMark
/// parse + layout on **every** render (MD-1), the dominant cost of any
/// frame with a Markdown pane until a caller-owned cache lands (Tier-2).
/// The shared ~120-section CommonMark document the markdown render/cached
/// scenarios both measure (apples-to-apples: same input, with vs without
/// the caller-owned `MarkdownCache`).
fn markdown_doc() -> String {
    let mut src = String::new();
    for i in 0..120 {
        src.push_str(&format!(
            "# Heading {i}\n\nThe quick **brown** fox _jumps_ over the `lazy` dog. \
             A short paragraph with [a link](https://example.com) and some text.\n\n\
             - bullet one\n- bullet two\n\n```rust\nfn main() {{ let x = {i}; }}\n```\n\n"
        ));
    }
    src
}

fn widget_markdown_render(bench: &Bench) -> Stats {
    let src = markdown_doc();
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        Markdown::new(src.as_str()).render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/markdown/cached` — the same document rendered with a
/// caller-owned [`MarkdownCache`] attached:
/// the whole CommonMark parse + width-aware layout happens on the first
/// frame (a miss) and later frames borrow just the visible rows.
/// This is the steady-state cost after R3-2 — it must collapse from
/// the ~1.5 ms `widget/markdown/render` class to the windowed-widget class.
fn widget_markdown_cached(bench: &Bench) -> Stats {
    let src = markdown_doc();
    let cache = MarkdownCache::new();
    let mut buf = Buffer::empty(frame());
    // Warm the cache once (the first real frame's miss) so the measured
    // loop is the steady state every later idle frame actually pays.
    Markdown::new(src.as_str())
        .cache(&cache)
        .render(frame(), &mut buf);
    bench.run(|| {
        Markdown::new(src.as_str())
            .cache(&cache)
            .render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// A markdown doc with one embedded Mermaid fence and one embedded
/// Structurizr fence — the kitchen-sink Rich Text §10 shape.
fn diagram_doc() -> String {
    "\
# Embedding diagrams\n\nProse before the diagram, a couple of lines so the \
markdown parser and line layout do real work around the fences.\n\n\
```mermaid\ngraph TD\n  A[fence] --> B[Markdown]\n  B --> C{diagram?}\n  \
C -->|yes| D[render widget]\n  C -->|no| E[code block]\n```\n\n\
Prose between the two diagrams.\n\n\
```structurizr\nworkspace \"demo\" {\n  model {\n    u = person \"Reader\"\n\
    s = softwareSystem \"Markdown\" \"Embeds diagrams inline\"\n    \
u -> s \"Scrolls\"\n  }\n  views {\n    systemContext s \"Ctx\" { include * }\n\
  }\n}\n```\n\nTrailing prose after both diagrams.\n"
        .to_owned()
}

/// `widget/markdown/diagrams_render` — `Markdown::diagrams(true)`
/// **uncached**: every render re-parses + re-lays-out *both* embedded
/// diagrams (Mermaid + Structurizr) and rasterises each through a scratch
/// buffer. This is the per-frame cost an animated screen pays without a
/// caller-owned cache (the 9fps regression); `diagrams_cached` is the fix.
fn widget_markdown_diagrams_render(bench: &Bench) -> Stats {
    let src = diagram_doc();
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        Markdown::new(src.as_str())
            .diagrams(true)
            .render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/markdown/diagrams_cached` — the same doc rendered with a
/// caller-owned [`DiagramCache`](rstui_widgets::DiagramCache) attached: the
/// expensive parse+layout+rasterise happens on the first frame (a cache
/// miss) and every later frame is an `O(1)` keyed lookup + a row clone.
/// This is the steady-state cost after the fix — it must be back in the
/// `widget/markdown/render` class, not the `diagrams_render` class.
fn widget_markdown_diagrams_cached(bench: &Bench) -> Stats {
    let src = diagram_doc();
    let cache = rstui_widgets::DiagramCache::new();
    let mut buf = Buffer::empty(frame());
    // Warm the cache once (the first real frame's miss) so the measured
    // loop is the steady state every later idle frame actually pays.
    Markdown::new(src.as_str())
        .diagrams(true)
        .diagram_cache(&cache)
        .render(frame(), &mut buf);
    bench.run(|| {
        Markdown::new(src.as_str())
            .diagrams(true)
            .diagram_cache(&cache)
            .render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// A representative Structurizr C4 workspace (the `rich_text` shape).
fn structurizr_doc() -> &'static str {
    "workspace \"Sys\" \"A service.\" {\n  model {\n    \
     u = person \"User\" \"An end user.\"\n    \
     s = softwareSystem \"App\" \"The product.\" {\n      \
     web = container \"Web\" \"SPA.\" \"TS\"\n      \
     api = container \"API\" \"Logic.\" \"Rust\"\n      \
     db = container \"DB\" \"State.\" \"SQL\"\n    }\n    \
     ext = softwareSystem \"Email\" \"SMTP\" \"External\"\n    \
     u -> web \"Uses\"\n    web -> api \"Calls\"\n    \
     api -> db \"Reads/writes\"\n    api -> ext \"Sends via\"\n  }\n  \
     views {\n    systemContext s \"ctx\" { include * autolayout }\n    \
     container s \"cont\" { include * autolayout }\n  }\n}"
}

/// `widget/structurizr/render` — `Structurizr::new(src)` re-parses the C4
/// DSL **every frame** (`render` → `parse_workspace`); the Class-C cost.
fn widget_structurizr_render(bench: &Bench) -> Stats {
    let src = structurizr_doc();
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        Structurizr::new(src).render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/structurizr/cached` — R3-3 `from_workspace(&ws)`: the caller
/// holds the parse, `render` lays it out parse-free. Steady-state cost
/// after the fix.
fn widget_structurizr_cached(bench: &Bench) -> Stats {
    let ws = Structurizr::parse(structurizr_doc()).expect("parses");
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        Structurizr::from_workspace(&ws).render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// A representative JSON Canvas document (the `rich_text` shape).
fn json_canvas_doc() -> &'static str {
    r##"{"nodes":[
      {"id":"g","type":"group","x":-20,"y":-20,"width":640,"height":360,"label":"Loop"},
      {"id":"ev","type":"text","text":"Event","x":0,"y":0,"width":160,"height":80},
      {"id":"up","type":"text","text":"update()","x":240,"y":0,"width":160,"height":80,"color":"4"},
      {"id":"vw","type":"text","text":"view()","x":240,"y":140,"width":160,"height":80},
      {"id":"d","type":"link","url":"https://jsoncanvas.org","x":480,"y":60,"width":150,"height":70}
    ],"edges":[
      {"id":"a","fromNode":"ev","fromSide":"right","toNode":"up","toSide":"left","label":"msg"},
      {"id":"b","fromNode":"up","fromSide":"bottom","toNode":"vw","toSide":"top"},
      {"id":"c","fromNode":"vw","fromSide":"left","toNode":"ev","toSide":"bottom","label":"redraw"}
    ]}"##
}

/// `widget/json_canvas/render` — `JsonCanvas::new(src)` re-scans the JSON
/// **every frame** (`render` → `JsonCanvas::parse`); the Class-C cost.
fn widget_json_canvas_render(bench: &Bench) -> Stats {
    let src = json_canvas_doc();
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        JsonCanvas::new(src).render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `widget/json_canvas/cached` — R3-3 `from_parsed(&canvas)`: the caller
/// holds the parse, `render` lays it out parse-free.
fn widget_json_canvas_cached(bench: &Bench) -> Stats {
    let canvas = JsonCanvas::parse(json_canvas_doc()).expect("parses");
    let mut buf = Buffer::empty(frame());
    bench.run(|| {
        JsonCanvas::from_parsed(&canvas).render(frame(), &mut buf);
        buf.get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// The same two-pane app with either freshly-built or reusable view inputs.
/// Both paths lay out and paint all visible rows on every frame.
struct FrameApp {
    content: FrameContent,
    sel: usize,
}

const LIST_LEN: usize = 500;

enum FrameContent {
    Rebuild {
        rows: Vec<String>,
        para: String,
    },
    Prepared {
        rows: Vec<ListItem<'static>>,
        para: Text<'static>,
        layout: Layout,
    },
}

fn frame_layout() -> Layout {
    Layout::horizontal([Constraint::Percentage(40), Constraint::Fill(1)])
}

/// `Bump` moves the selection one row — the "one widget changed" frame.
enum FrameMsg {
    Bump,
}

impl App for FrameApp {
    type Message = FrameMsg;

    fn update(&mut self, message: FrameMsg) -> Cmd<FrameMsg> {
        match message {
            FrameMsg::Bump => {
                self.sel = (self.sel + 1) % LIST_LEN;
            }
        }
        Cmd::none()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        let ([left, right], list, para) = match &self.content {
            FrameContent::Rebuild { rows, para } => {
                let cols = frame_layout().split(frame.area());
                (
                    [cols[0], cols[1]],
                    List::new(rows.iter().map(|s| ListItem::new(s.as_str()))),
                    Paragraph::new(para.as_str()),
                )
            }
            FrameContent::Prepared { rows, para, layout } => (
                layout.areas::<2>(frame.area()),
                List::from_slice(rows),
                Paragraph::from_text(para),
            ),
        };
        let page = usize::from(left.height).max(1);
        frame.render_widget(
            list.selected(Some(self.sel))
                .highlight_style(Style::new().bg(Color::Blue))
                .offset(self.sel / page * page),
            left,
        );
        frame.render_widget(para.wrap(Wrap { trim: false }), right);
    }
}

fn frame_app() -> FrameApp {
    FrameApp {
        content: FrameContent::Prepared {
            rows: rows_data(LIST_LEN).into_iter().map(ListItem::new).collect(),
            para: Text::from(rows_data(120).join("\n")),
            layout: frame_layout(),
        },
        sel: 0,
    }
}

fn rebuilding_app() -> FrameApp {
    FrameApp {
        content: FrameContent::Rebuild {
            rows: rows_data(LIST_LEN),
            para: rows_data(120).join("\n"),
        },
        sel: 0,
    }
}

/// `runtime/frame/idle` — the steady-state idle re-render through the public
/// `Harness`: `view` re-projects the whole screen, `Buffer::diff` finds
/// (near) zero changes, the backend flushes nothing. The dominant cost of an
/// animated/idle app, and what `Buffer::diff`/`Terminal::reset` ultimately
/// pay into (BN01). `Harness::tick` re-renders even with no state change.
fn runtime_frame_idle(bench: &Bench) -> Stats {
    let mut h = Harness::new(frame_app(), frame().width, frame().height);
    bench.run(|| {
        h.tick();
        h.app().sel
    })
}

/// `runtime/frame/changed` — one widget's state changed: `update` folds the
/// message, `view` re-projects, `Buffer::diff` emits the small delta, the
/// backend flushes it. The realistic interactive frame cost (BN01).
fn runtime_frame_changed(bench: &Bench) -> Stats {
    changing_frames(bench, frame_app())
}

/// Same pixels, including the highlighted selection and page changes, with
/// the original per-view conversions retained as a control.
fn runtime_frame_rebuild(bench: &Bench) -> Stats {
    changing_frames(bench, rebuilding_app())
}

fn changing_frames(bench: &Bench, app: FrameApp) -> Stats {
    let mut h = Harness::new(app, frame().width, frame().height);
    bench.run(|| {
        h.message(FrameMsg::Bump);
        let y = (h.app().sel % usize::from(frame().height)) as u16;
        h.backend().buffer().get(Position::new(0, y)).map(|c| c.bg)
    })
}

/// A document stays open while the viewport scrolls one row on each input.
/// Includes the full update, render, diff and in-memory backend write.
struct DocumentApp {
    source: String,
    cache: MarkdownCache,
    offset: u16,
}

impl App for DocumentApp {
    type Message = ();

    fn update(&mut self, (): ()) -> Cmd<()> {
        self.offset = (self.offset + 1) % 200;
        Cmd::none()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        frame.render_widget(
            Markdown::new(self.source.as_str())
                .cache(&self.cache)
                .scroll(self.offset),
            frame.area(),
        );
    }
}

fn runtime_frame_markdown(bench: &Bench) -> Stats {
    let mut h = Harness::new(
        DocumentApp {
            source: markdown_doc(),
            cache: MarkdownCache::new(),
            offset: 0,
        },
        frame().width,
        frame().height,
    );
    bench.run(|| {
        h.message(());
        h.backend().buffer().get(Position::ORIGIN).map(|c| c.symbol)
    })
}

/// `runtime/input/mouse_move` — one pointer-motion frame on a representative
/// two-pane app: `on_event` (no modelled message) then the full
/// `view`+`diff`+`flush` a naive loop pays *per mouse-move sample*. This is
/// the "pause from moving the mouse over the screen" signal (ADR 0018): the
/// RT-01 coalesce/skip is what stops a real run paying this every sample, so
/// a regression here is exactly the freeze-while-moving class. The cursor
/// advances each iteration so it is real motion, not a repeated no-op cell.
fn runtime_input_mouse_move(bench: &Bench) -> Stats {
    let mut h = Harness::new(frame_app(), frame().width, frame().height);
    let mut x: u16 = 0;
    bench.run(|| {
        x = (x + 1) % frame().width;
        h.handle(Event::Mouse(MouseEvent::new(
            MouseEventKind::Moved,
            Position::new(x, 1),
            KeyModifiers::NONE,
        )));
        h.app().sel
    })
}

/// The scenario registry: stable `name` → measuring function. `main` filters
/// and iterates this; the names are the substring-filter and `--list`
/// vocabulary, so keep them stable and `/`-segmented.
pub(crate) const SCENARIOS: &[(&str, Scenario)] = &[
    ("buffer/diff/identical", buffer_diff_identical),
    ("buffer/diff/sparse", buffer_diff_sparse),
    ("buffer/diff/full", buffer_diff_full),
    ("buffer/diff/resized", buffer_diff_resized),
    ("buffer/fill", buffer_fill),
    ("buffer/set_str", buffer_set_str),
    ("buffer/clear_region", buffer_clear_region),
    ("layout/split/nested", layout_split_nested),
    ("edit/textarea/insert", edit_textarea_insert),
    ("selection/extract", selection_extract),
    ("widget/list/render", widget_list_render),
    ("widget/table/render", widget_table_render),
    ("widget/datatable/render", widget_datatable_render),
    ("widget/datatable/project", widget_datatable_project),
    (
        "widget/datatable/project_sorted",
        widget_datatable_project_sorted,
    ),
    (
        "widget/datatable/project_cached",
        widget_datatable_project_cached,
    ),
    ("widget/tree/render", widget_tree_render),
    ("widget/paragraph/render", widget_paragraph_render),
    ("widget/markdown/render", widget_markdown_render),
    ("widget/markdown/cached", widget_markdown_cached),
    (
        "widget/markdown/diagrams_render",
        widget_markdown_diagrams_render,
    ),
    (
        "widget/markdown/diagrams_cached",
        widget_markdown_diagrams_cached,
    ),
    ("widget/structurizr/render", widget_structurizr_render),
    ("widget/structurizr/cached", widget_structurizr_cached),
    ("widget/json_canvas/render", widget_json_canvas_render),
    ("widget/json_canvas/cached", widget_json_canvas_cached),
    ("runtime/frame/idle", runtime_frame_idle),
    ("runtime/frame/changed", runtime_frame_changed),
    ("runtime/frame/rebuild", runtime_frame_rebuild),
    ("runtime/frame/markdown", runtime_frame_markdown),
    ("runtime/input/mouse_move", runtime_input_mouse_move),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_selection_matches_rebuild_and_changes_the_screen() {
        let mut prepared = Harness::new(frame_app(), frame().width, frame().height);
        let mut rebuild = Harness::new(rebuilding_app(), frame().width, frame().height);
        // Cross a page boundary as well as moving the selection in place.
        for step in 1..=frame().height.min(498) + 1 {
            prepared.message(FrameMsg::Bump);
            rebuild.message(FrameMsg::Bump);
            let screen = prepared.backend().buffer();
            assert_eq!(screen, rebuild.backend().buffer());
            let bg = |y| screen.get(Position::new(0, y)).unwrap().bg;
            assert_eq!(bg(step % frame().height), Color::Blue);
            assert_eq!(bg((step - 1) % frame().height), Color::Reset);
        }
    }

    /// A 1-iteration run of every registered scenario: proves each one
    /// compiles against the public API, runs, and produces a sane summary —
    /// `cargo test` therefore guards the benchmarks from bit-rotting even
    /// though they are not a CI gate.
    #[test]
    fn every_scenario_runs_and_summarizes() {
        let bench = Bench {
            warmup: 0,
            iters: 1,
        };
        for (name, scenario) in SCENARIOS {
            let stats = scenario(&bench);
            assert_eq!(stats.samples, 1, "{name} must record its iteration");
            assert!(
                stats.min_ns <= stats.median_ns,
                "{name} produced an inconsistent summary"
            );
        }
    }

    /// Scenario names are the user-facing filter vocabulary: unique, and
    /// `/`-segmented so a prefix like `buffer/diff` selects a family.
    #[test]
    fn scenario_names_are_unique_and_segmented() {
        let mut seen = Vec::new();
        for (name, _) in SCENARIOS {
            assert!(name.contains('/'), "scenario `{name}` must be /-segmented");
            assert!(!seen.contains(name), "duplicate scenario name `{name}`");
            seen.push(name);
        }
    }
}
