//! [`Mermaid`] — a read-only widget that parses a narrow but real subset of
//! [Mermaid](https://mermaid.js.org/) flowchart syntax and renders a
//! deterministic box-and-arrow diagram in Unicode/ASCII.
//!
//! # Why a hand-written parser and layout
//!
//! rstui is deliberately dependency-free below the backend (see
//! [ADR 0002](https://github.com/andymac4182/rstui/blob/main/docs/adr/0002-widget-crate-boundary.md)
//! §4: a graph/layout crate is exactly the kind of transitive dependency a
//! widget must not pull pre-emptively). The subset of Mermaid real terminal
//! docs need — a header, shaped node declarations, a handful of edge styles,
//! edge labels, subgraph clusters, `classDef`/`class`/`style` skinning, and
//! `click` activation — is a line-oriented scan, and a layered tree/DAG
//! layout is a longest-path ranking plus deterministic box placement and
//! orthogonal routing. All of it is a few hundred lines, the same way
//! [`Markdown`](crate::Markdown)'s parser and [`Paragraph`](crate::Paragraph)'s
//! wrap composer are hand-written rather than pulling a crate. So `Mermaid`
//! is a plain [`Widget`] module here, zero new dependencies.
//!
//! # Progressive fidelity, not a fake renderer
//!
//! This is a real, tested subset — not a placeholder that pretends to be a
//! complete Mermaid engine. Supported now:
//!
//! - **Header**: `graph TD` / `graph TB` / `graph LR` / `graph BT` /
//!   `graph RL` (and the `flowchart` keyword). `TD`/`TB` are top-down, `LR`
//!   left-to-right, `BT` bottom-to-top (the axis is genuinely inverted —
//!   ranks stack upward and the arrowhead points up, `▲`), `RL`
//!   right-to-left (columns mirrored, the arrowhead points left, `◀`).
//! - **Node shapes**: `A[Rectangle]`, `A(Round)`, `A{Diamond}`,
//!   `A((Circle))`, and a bare `A` (the id doubles as the label). Quoted
//!   labels keep their spaces and brackets: `A["a, [b]"]`.
//! - **Edges**: `A --> B` (arrow), `A --- B` (open, no arrowhead),
//!   `A -.-> B` (dotted), `A ==> B` (thick), with edge labels written either
//!   as `A -->|text| B` or `A -- text --> B`. A node is declared on first use
//!   and may be re-referenced by id to add edges. An arrow-like sequence
//!   *inside* a bracketed/quoted label (`A["x --> y"]`) is not mistaken for
//!   an operator.
//! - **Chained edges** on one line: `A --> B --> C` records both links and
//!   declares the shared middle node once; each hop may carry its own label
//!   (`A -->|go| B --> C`).
//! - **`&` group shorthand**: `A & B --> C` and `A --> B & C` (and both at
//!   once) expand to the Cartesian set of links, a shared label riding every
//!   one.
//! - **Subgraphs**: `subgraph Title ... end` (nestable). Members are laid
//!   out grouped and wrapped in a labelled bordered cluster box; an edge that
//!   crosses a cluster border still routes cleanly. Parsed into
//!   [`MermaidGraph::subgraphs`] with id/title/member ids and a parent link.
//! - **`classDef`/`class`/`style`**: `classDef name fill:#rgb,stroke:#rgb,`
//!   `color:#rgb,stroke-width:..`, `class A,B name`, the `A:::name`
//!   shorthand, and a per-node `style A fill:#rgb,...`. CSS-ish colors map
//!   deterministically to the nearest [`rstui_core::Color`] (see
//!   [`MermaidGraph::class_defs`] / [`Node::style`]).
//! - **`click`/`href`**: `click NODE "url" "tooltip"` and
//!   `click NODE href "url"` register an activation target, exposed exactly
//!   like [`Markdown`](crate::Markdown)'s links via [`Mermaid::links`],
//!   [`Mermaid::link_regions`], and [`Mermaid::link_at`].
//! - `%%` line comments and blank lines are ignored.
//!
//! Malformed lines never panic — an unparseable line is skipped, and a graph
//! with no parseable nodes renders a clear placeholder.
//!
//! # Layout
//!
//! Nodes are assigned integer ranks by a longest-path layering from the roots
//! (nodes with no incoming edge); a graph that is all cycles falls back to
//! declaration order for its roots, and back-edges into an already-ranked
//! node are drawn but do not deepen the layering. The canonical layout is
//! top-down; `LR` is its transpose, and `BT`/`RL` are the same layout with
//! the rank axis genuinely inverted (a `BT` root sits at the bottom with its
//! arrowheads pointing up, an `RL` root at the right pointing left).
//!
//! Connectors are routed orthogonally through a shared connection grid:
//! a parent's forward edges leave on a per-parent *bus*, each turning into
//! its child's own distinct routing channel and meeting the box with a single
//! arrowhead. Because every cell's glyph is chosen from the merged set of
//! segments crossing it, corners, tees, and crossings resolve to the exact
//! `┌┐└┘├┤┬┴┼`. A back-edge or self-loop is a fully routed return path (out
//! the side, down a reserved side channel, back into the target with a proper
//! arrowhead — a self-loop is a small routed loop on the node itself), an
//! edge that skips ranks jogs into a free inter-column channel rather than
//! dropping through an intervening box, and every edge label is reserved its
//! own free cell(s) so two labels can never share a cell. Spacing is fixed so
//! the same source and area always produce the same cells — output is
//! snapshot-testable through [`Buffer`] exactly like every other widget.
//!
//! # Example
//!
//! ```
//! use rstui_core::{Buffer, Rect, Widget};
//! use rstui_widgets::Mermaid;
//!
//! let graph = Mermaid::parse("graph TD\n  A[Start] --> B[Stop]").unwrap();
//! assert_eq!(graph.nodes.len(), 2);
//! assert_eq!(graph.edges.len(), 1);
//!
//! let mut buf = Buffer::empty(Rect::new(0, 0, 24, 9));
//! Mermaid::new("graph TD\n  A[Start] --> B[Stop]").render(buf.area(), &mut buf);
//! ```

use std::borrow::Cow;

use crate::block::Block;
use crate::link::Link;
use rstui_core::{Buffer, Color, Position, Rect, Style, Widget};

// The flowchart renderer is the original implementation, kept verbatim in
// this module. Every *other* Mermaid diagram type is a self-contained sibling
// module that parses its own dialect and renders onto the shared
// [`draw::Surface`]; the [`Mermaid`] widget dispatches on the header keyword
// (see [`DiagramKind`]) so one widget renders any Mermaid source.
mod draw;
mod flow;
use crate::inline_vec::InlineVec;
use flow::{Flow, Key};
mod layered;
mod lifeline;
mod source;

mod architecture;
mod block_diagram;
mod c4;
mod class_diagram;
mod er;
mod gantt;
mod gitgraph;
mod journey;
mod kanban;
mod mindmap;
mod packet;
mod pie;
mod quadrant;
mod radar;
mod requirement;
mod sankey;
mod sequence;
mod state;
mod timeline;
mod xychart;
mod zenuml;

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

/// The flow direction declared by the `graph`/`flowchart` header.
///
/// All four Mermaid directions are distinct here: `TD`/`TB` are
/// [`TopDown`](Self::TopDown), `LR` is [`LeftRight`](Self::LeftRight), `BT` is
/// [`BottomTop`](Self::BottomTop) (the rank axis is genuinely inverted —
/// ranks stack upward, arrowheads point up), and `RL` is
/// [`RightLeft`](Self::RightLeft) (columns mirrored, arrowheads point left).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Direction {
    /// Roots at the top, edges flowing downward (`graph TD` / `graph TB`).
    #[default]
    TopDown,
    /// Roots at the left, edges flowing rightward (`graph LR`).
    LeftRight,
    /// Roots at the bottom, edges flowing upward (`graph BT`).
    BottomTop,
    /// Roots at the right, edges flowing leftward (`graph RL`).
    RightLeft,
}

impl Direction {
    /// Whether this direction lays ranks along the vertical axis (rows of
    /// boxes) rather than the horizontal axis (columns).
    const fn is_vertical(self) -> bool {
        matches!(self, Self::TopDown | Self::BottomTop)
    }

    /// Whether the rank axis is inverted relative to the canonical
    /// top-down / left-right layout (`BT` stacks upward, `RL` mirrors right
    /// to left).
    const fn is_reversed(self) -> bool {
        matches!(self, Self::BottomTop | Self::RightLeft)
    }
}

/// The drawn outline of a node, chosen by the bracket style in its
/// declaration.
///
/// The terminal has no curves, so [`Round`](Self::Round),
/// [`Diamond`](Self::Diamond), and [`Circle`](Self::Circle) approximate their
/// SVG shapes with distinct box glyphs (rounded corners, a `◇` marker prefix,
/// a doubled border) rather than literal geometry — enough to tell the shapes
/// apart at a glance, documented as an approximation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    /// `A[label]` — a square-cornered box.
    #[default]
    Rectangle,
    /// `A(label)` — a rounded-corner box (a stadium/round node).
    Round,
    /// `A{label}` — a decision: square box with a leading `◇` marker.
    Diamond,
    /// `A((label))` — a circle: a doubled-line box.
    Circle,
}

impl Shape {
    /// The four corner glyphs `(top_left, top_right, bottom_left,
    /// bottom_right)` and the `(horizontal, vertical)` edge glyphs this shape
    /// draws its box with.
    const fn glyphs(self) -> (char, char, char, char, char, char) {
        match self {
            Self::Rectangle | Self::Diamond => ('┌', '┐', '└', '┘', '─', '│'),
            Self::Round => ('╭', '╮', '╰', '╯', '─', '│'),
            Self::Circle => ('╔', '╗', '╚', '╝', '═', '║'),
        }
    }
}

/// The line style of an edge, chosen by its arrow token.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EdgeKind {
    /// `A --> B` — a solid line with an arrowhead.
    #[default]
    Arrow,
    /// `A --- B` — a solid line with no arrowhead (an open/undirected link).
    Open,
    /// `A -.-> B` — a dotted line with an arrowhead.
    Dotted,
    /// `A ==> B` — a thick line with an arrowhead.
    Thick,
}

impl EdgeKind {
    /// Whether this edge draws an arrowhead at its destination.
    const fn has_head(self) -> bool {
        !matches!(self, Self::Open)
    }

    /// The glyph this edge draws its straight run with on the flow axis.
    const fn line(self, vertical: bool) -> char {
        match self {
            Self::Dotted => {
                if vertical {
                    '┊'
                } else {
                    '┄'
                }
            }
            Self::Thick => {
                if vertical {
                    '┃'
                } else {
                    '━'
                }
            }
            Self::Arrow | Self::Open => {
                if vertical {
                    '│'
                } else {
                    '─'
                }
            }
        }
    }
}

/// A per-node visual override resolved from a `classDef`/`class`/`style`
/// directive: the colors to draw the node's border and label with.
///
/// Each field is `None` when the directive did not set it, so it layers as a
/// patch over the [`MermaidTheme`] exactly like the rest of the style
/// cascade. CSS-ish hex (`#rgb` / `#rrggbb`) and the named CSS colors map to
/// the nearest [`Color`] by the deterministic rule in [`css_color`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NodeStyle {
    /// `fill:` — the node's background color.
    pub fill: Option<Color>,
    /// `stroke:` — the node's border color.
    pub stroke: Option<Color>,
    /// `color:` — the node's label text color.
    pub text: Option<Color>,
}

impl NodeStyle {
    /// Whether any field is set (an empty style applies nothing).
    const fn is_empty(self) -> bool {
        self.fill.is_none() && self.stroke.is_none() && self.text.is_none()
    }

    /// Layers `other` over `self` (set fields in `other` win) — the cascade
    /// of `classDef` then a later `class`/`:::`/`style` on the same node.
    fn patch(self, other: Self) -> Self {
        Self {
            fill: other.fill.or(self.fill),
            stroke: other.stroke.or(self.stroke),
            text: other.text.or(self.text),
        }
    }
}

/// One declared node: a stable `id`, its display `label`, its [`Shape`], and
/// any resolved style.
///
/// The first declaration of an id fixes its shape and label; a later bare
/// reference (e.g. the `B` in a second `B --> C`) reuses it and does not
/// overwrite either. `class` is the last class name attached to the node (the
/// `class`/`:::` directive) and `style` is the fully resolved
/// [`NodeStyle`] (its `classDef` patched by any per-node `style`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The identifier used to reference this node in edges.
    pub id: String,
    /// The text drawn inside the node's box.
    pub label: String,
    /// The node's drawn outline.
    pub shape: Shape,
    /// The class name attached via `class A name` or `A:::name`, if any.
    pub class: Option<String>,
    /// The resolved colors to draw this node with (its `classDef` patched by
    /// any per-node `style`), empty when nothing skinned it.
    pub style: NodeStyle,
}

/// One directed connection between two node ids.
///
/// `from` and `to` are ids that are guaranteed to exist in
/// [`MermaidGraph::nodes`] (a node is auto-declared on first use). `label` is
/// the optional text drawn on the connector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// The source node id.
    pub from: String,
    /// The destination node id.
    pub to: String,
    /// The connector's optional label.
    pub label: Option<String>,
    /// The connector's line style.
    pub kind: EdgeKind,
}

/// One `subgraph Title ... end` cluster: a stable `id`, its display `title`,
/// the node ids that belong directly to it, and its enclosing parent (for a
/// nested `subgraph`).
///
/// Membership is *direct*: a node nested two clusters deep lists only in the
/// inner cluster; the outer cluster's [`members`](Self::members) holds the
/// inner subgraph through [`MermaidGraph::cluster_members`]. Clusters appear
/// in first-`subgraph`-line order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subgraph {
    /// The identifier (an explicit `subgraph id [Title]` id, else the title).
    pub id: String,
    /// The text drawn on the cluster's border.
    pub title: String,
    /// The node ids declared directly inside this cluster, in source order.
    pub members: Vec<String>,
    /// The id of the enclosing [`Subgraph`], if this one is nested.
    pub parent: Option<String>,
}

/// One `classDef name fill:#..,stroke:#..,color:#..` style class: the name it
/// is referenced by and the [`NodeStyle`] it resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassDef {
    /// The class name used by `class A name` / `A:::name`.
    pub name: String,
    /// The colors this class applies to a node it is attached to.
    pub style: NodeStyle,
}

/// The parsed flowchart: its [`Direction`], the declared [`Node`]s, [`Edge`]s,
/// [`Subgraph`]s, [`ClassDef`]s, and `click` registry, in source order.
///
/// This is the public parse result so a caller or test can assert the parse
/// independently of the layout. Nodes appear in first-declaration order;
/// edges, subgraphs, and class definitions in source order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MermaidGraph {
    /// The declared flow direction.
    pub direction: Direction,
    /// Every node, in first-declaration order.
    pub nodes: Vec<Node>,
    /// Every edge, in source order.
    pub edges: Vec<Edge>,
    /// Every `subgraph` cluster, in source order (nestable via `parent`).
    pub subgraphs: Vec<Subgraph>,
    /// Every `classDef`, in source order.
    pub class_defs: Vec<ClassDef>,
    /// `click NODE "url"` activation targets, in source order: `(node id,
    /// href)`. The public registry behind [`Mermaid::links`].
    pub clicks: Vec<(String, String)>,
}

impl MermaidGraph {
    #[cfg(test)]
    /// The index into [`nodes`](Self::nodes) of the node with `id`, if any.
    fn index_of(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.id == id)
    }

    #[cfg(test)]
    /// The [`Subgraph`] with `id`, if any.
    fn subgraph(&self, id: &str) -> Option<&Subgraph> {
        self.subgraphs.iter().find(|s| s.id == id)
    }

    /// The direct member node ids of the cluster `id`, recursively flattened
    /// to include the members of any nested cluster — every node that renders
    /// inside the cluster box, in source order.
    ///
    /// A handle for a host that wants the full membership of a cluster
    /// without walking [`subgraphs`](Self::subgraphs) and `parent` itself.
    #[must_use]
    pub fn cluster_members(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let graph = Flow::borrow(self);
        if let Some(i) = graph.cluster(Key::from(id)) {
            graph.members(i, |key| {
                if !out.iter().any(|m: &String| Key::from(m.as_str()) == key) {
                    out.push(key.owned());
                }
            });
        }
        out
    }
}

/// Why [`Mermaid::parse`] could not produce a graph.
///
/// Parsing is intentionally lenient — individual malformed lines are skipped,
/// not reported — so the only hard errors are a missing/unrecognised header
/// and a source with no parseable nodes at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MermaidError {
    /// The first non-blank, non-comment line was not a
    /// `graph`/`flowchart <DIR>` header.
    MissingHeader,
    /// The header parsed but no node was ever declared or referenced.
    EmptyGraph,
}

impl std::fmt::Display for MermaidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingHeader => {
                f.write_str("expected a `graph`/`flowchart <TD|LR|...>` header line")
            }
            Self::EmptyGraph => f.write_str("no nodes were declared"),
        }
    }
}

impl std::error::Error for MermaidError {}

// ---------------------------------------------------------------------------
// CSS-ish color mapping
// ---------------------------------------------------------------------------

/// Maps a CSS-ish color token (`#rgb`, `#rrggbb`, or a named CSS color) to the
/// nearest [`Color`], deterministically.
///
/// A hex value is expanded to 8-bit RGB and snapped to the closest of the 16
/// ANSI palette colors by squared-distance in RGB space (ties resolve to the
/// earlier palette entry, so the mapping is total and stable); a recognised
/// CSS color name maps to its palette twin directly. An unparseable token
/// yields `None` (the field stays unset and falls through the theme cascade).
/// This is the single documented rule the `classDef`/`style` skinning uses.
#[must_use]
pub fn css_color(token: &str) -> Option<Color> {
    let t = token.trim();
    if let Some(hex) = t.strip_prefix('#') {
        let (r, g, b) = parse_hex(hex)?;
        return Some(nearest_ansi(r, g, b));
    }
    // The longest supported named colour is eight ASCII bytes.
    let mut bytes = [0; 8];
    let name = bytes.get_mut(..t.len())?;
    name.copy_from_slice(t.as_bytes());
    name.make_ascii_lowercase();
    let named = match std::str::from_utf8(name).ok()? {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "lime" => (0, 255, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "gray" | "grey" | "silver" => (192, 192, 192),
        "darkgray" | "darkgrey" => (128, 128, 128),
        "orange" => (255, 165, 0),
        "purple" => (128, 0, 128),
        "navy" => (0, 0, 128),
        "teal" => (0, 128, 128),
        "olive" => (128, 128, 0),
        "maroon" => (128, 0, 0),
        "pink" => (255, 192, 203),
        _ => return None,
    };
    Some(nearest_ansi(named.0, named.1, named.2))
}

/// Parses a 3- or 6-digit hex body (no leading `#`) into 8-bit `(r, g, b)`.
fn parse_hex(hex: &str) -> Option<(u8, u8, u8)> {
    let h = hex.trim();
    if !h.is_ascii() {
        return None;
    }
    let nib = |c: char| c.to_digit(16).map(|d| d as u8);
    match h.len() {
        3 => {
            let mut it = h.chars();
            let r = nib(it.next()?)?;
            let g = nib(it.next()?)?;
            let b = nib(it.next()?)?;
            Some((r * 17, g * 17, b * 17))
        }
        6 => {
            let r = u8::from_str_radix(&h[0..2], 16).ok()?;
            let g = u8::from_str_radix(&h[2..4], 16).ok()?;
            let b = u8::from_str_radix(&h[4..6], 16).ok()?;
            Some((r, g, b))
        }
        _ => None,
    }
}

/// The closest of the 16 ANSI palette colors to `(r, g, b)` by squared RGB
/// distance; ties resolve to the earlier palette entry so the result is
/// stable and order-independent.
fn nearest_ansi(r: u8, g: u8, b: u8) -> Color {
    // The canonical 16-color ANSI RGB approximations, in palette order.
    const PALETTE: [(Color, (i32, i32, i32)); 16] = [
        (Color::Black, (0, 0, 0)),
        (Color::Red, (205, 0, 0)),
        (Color::Green, (0, 205, 0)),
        (Color::Yellow, (205, 205, 0)),
        (Color::Blue, (0, 0, 238)),
        (Color::Magenta, (205, 0, 205)),
        (Color::Cyan, (0, 205, 205)),
        (Color::Gray, (229, 229, 229)),
        (Color::DarkGray, (127, 127, 127)),
        (Color::LightRed, (255, 0, 0)),
        (Color::LightGreen, (0, 255, 0)),
        (Color::LightYellow, (255, 255, 0)),
        (Color::LightBlue, (92, 92, 255)),
        (Color::LightMagenta, (255, 0, 255)),
        (Color::LightCyan, (0, 255, 255)),
        (Color::White, (255, 255, 255)),
    ];
    let (tr, tg, tb) = (r as i32, g as i32, b as i32);
    let mut best = Color::Black;
    let mut best_d = i32::MAX;
    for (col, (pr, pg, pb)) in PALETTE {
        let d = (tr - pr).pow(2) + (tg - pg).pow(2) + (tb - pb).pow(2);
        if d < best_d {
            best_d = d;
            best = col;
        }
    }
    best
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

/// The styles [`Mermaid`] applies to the pieces of the diagram.
///
/// Every field is a *patch* layered over the widget base style (itself layered
/// over the framing [`Block`] fill), so an unset color falls through rather
/// than overriding the surrounding theme — the same
/// [`Style::patch`](rstui_core::Style) cascade the text model uses. A
/// per-node [`NodeStyle`] resolved from `classDef`/`class`/`style` is layered
/// *over* [`node_border`](Self::node_border)/[`node_label`](Self::node_label)
/// for that node only, so skinned nodes stand out while the rest keep the
/// theme. Construct the tuned terminal default with [`MermaidTheme::default`]
/// and override only the fields you care about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MermaidTheme {
    /// The box border glyphs around every node.
    pub node_border: Style,
    /// The label text drawn inside a node.
    pub node_label: Style,
    /// The connector lines and arrowheads between nodes.
    pub edge: Style,
    /// An edge's label text.
    pub edge_label: Style,
    /// A subgraph cluster's border and its title.
    pub cluster: Style,
    /// The placeholder shown when the source has no parseable graph.
    pub placeholder: Style,
}

impl Default for MermaidTheme {
    fn default() -> Self {
        Self {
            node_border: Style::new().fg(Color::Cyan),
            node_label: Style::new(),
            edge: Style::new().fg(Color::DarkGray),
            edge_label: Style::new().fg(Color::Yellow),
            cluster: Style::new().fg(Color::Magenta),
            placeholder: Style::new().fg(Color::Red),
        }
    }
}

// ---------------------------------------------------------------------------
// Widget
// ---------------------------------------------------------------------------

/// Where a clickable node's box landed on screen, returned by
/// [`Mermaid::link_regions`].
///
/// `index` is the key into [`Mermaid::links`] (the activation registry);
/// `rect` is the screen cells the node's box covers. Mirrors
/// [`markdown::LinkRegion`](crate::LinkRegion) so a host hit-tests a Mermaid
/// node exactly the way it hit-tests a Markdown link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRegion {
    /// The link's position in [`Mermaid::links`].
    pub index: usize,
    /// The screen rectangle the clickable node's box covers.
    pub rect: Rect,
}

/// A read-only Mermaid flowchart view: parses its source and draws the
/// supported subset as a deterministic box-and-arrow diagram.
///
/// The source is a [`Cow<str>`](std::borrow::Cow) (a literal borrows, a
/// `String` is owned). An optional framing [`Block`], a base [`Style`] that
/// also fills the content area, and a [`MermaidTheme`] are the only knobs —
/// everything else is derived from the diagram. Parsing is exposed separately
/// via [`Mermaid::parse`] so callers and tests can assert the graph
/// independently of how it is laid out, and `click` targets are exposed via
/// [`Mermaid::links`]/[`Mermaid::link_at`] exactly like
/// [`Markdown`](crate::Markdown).
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Position, Rect, Widget};
/// use rstui_widgets::{Block, Mermaid};
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 16, 5));
/// Mermaid::new("graph LR\n  A --> B")
///     .block(Block::bordered())
///     .render(buf.area(), &mut buf);
///
/// assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, '┌'); // block frame
/// ```
#[derive(Debug, Clone)]
pub struct Mermaid<'a> {
    source: Cow<'a, str>,
    /// MM-1/2: a caller-supplied pre-parsed flowchart graph. When set,
    /// `render` skips the per-frame parse + `diagram_kind` dispatch and
    /// lays this out directly — the caller-owned-cache seam for an app
    /// that holds a stable flowchart source in its model. `None` is the
    /// unchanged parse-`source`-every-frame path.
    graph: Option<&'a MermaidGraph>,
    block: Option<Block<'a>>,
    style: Style,
    theme: MermaidTheme,
}

impl<'a> Mermaid<'a> {
    /// Prepare a fixed layout, including any block in the given size.
    /// Draw its [view](crate::PreparedDiagram::view) repeatedly or pan
    /// across smaller viewports. Preparation can allocate.
    #[must_use]
    pub fn prepare(&self, size: rstui_core::Size) -> crate::PreparedDiagram<'a> {
        if let Some(graph) = self.flowchart() {
            let layout = Geometry::place(&graph);
            let mut result = crate::PreparedDiagram::record(
                size,
                self.block.clone(),
                self.style,
                |inner, buf| layout.draw(&graph, inner, buf, self.style, &self.theme),
            );
            result.links = graph_links(&graph);
            result.regions =
                graph_regions(&graph, &layout, Rect::from_size(result.content_size())).collect();
            return result;
        }
        crate::PreparedDiagram::record(size, self.block.clone(), self.style, |inner, buf| {
            self.paint(inner, buf)
        })
    }

    fn flowchart(&self) -> Option<Flow<'_>> {
        if let Some(graph) = self.graph {
            return Some(Flow::borrow(graph));
        }
        if !matches!(
            diagram_kind(&self.source),
            DiagramKind::Flowchart | DiagramKind::Unknown
        ) {
            return None;
        }
        flow::parse(&self.source).ok()
    }

    /// A Mermaid view of `source` with the default theme, no block.
    pub fn new(source: impl Into<Cow<'a, str>>) -> Self {
        Self {
            source: source.into(),
            graph: None,
            block: None,
            style: Style::new(),
            theme: MermaidTheme::default(),
        }
    }

    /// Borrow a [`MermaidGraph`] parsed once with [`Mermaid::parse`].
    /// Each frame uses the same placement and drawing code as a source
    /// flowchart. [`Self::prepare`] also saves the layout and raster.
    /// Other diagram kinds have their own grammars and use [`Self::new`].
    #[must_use]
    pub fn from_graph(graph: &'a MermaidGraph) -> Self {
        Self {
            source: Cow::Borrowed(""),
            graph: Some(graph),
            block: None,
            style: Style::new(),
            theme: MermaidTheme::default(),
        }
    }

    /// Frames the diagram in `block`; content renders into
    /// [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`] beneath the theme cascade. It also fills the
    /// content area so a background covers the whole region.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Replaces the [`MermaidTheme`].
    #[must_use]
    pub fn theme(mut self, theme: MermaidTheme) -> Self {
        self.theme = theme;
        self
    }

    /// Parses `source` into a [`MermaidGraph`] without rendering.
    ///
    /// This is the same parse the widget runs at draw time, exposed so a host
    /// or a test can inspect the graph (node/edge/subgraph/class structure,
    /// shapes, labels, direction, click targets) independently of layout.
    /// Malformed lines are skipped; the only errors are a missing header
    /// ([`MermaidError::MissingHeader`]) or a graph with no nodes
    /// ([`MermaidError::EmptyGraph`]).
    pub fn parse(source: impl AsRef<str>) -> Result<MermaidGraph, MermaidError> {
        flow::parse(source.as_ref()).map(|graph| graph.owned())
    }

    /// The diagram's `click` targets, in source order — the activation
    /// registry, exactly the shape [`Markdown::links`](crate::Markdown::links)
    /// returns.
    ///
    /// The index into this list is the focus key: a host tracks a focused
    /// index in its own state and the reducer turns Enter or a click into a
    /// [`LinkActivation`](crate::link::LinkActivation) via
    /// [`Link::activate`](crate::Link::activate). The link `label` is the
    /// node's display label so a host can show what was clicked.
    /// For repeated lookups use [Self::prepare] and borrow its link slice.
    #[must_use]
    pub fn links(&self) -> Vec<Link<'static>> {
        self.flowchart()
            .map_or_else(Vec::new, |graph| graph_links(&graph))
    }

    /// The screen rectangles every clickable node's box occupies when this
    /// widget is rendered into `area` (same block/centring as
    /// [`render`](Widget::render)) — the geometry half of clickable nodes.
    ///
    /// Deterministic and side-effect-free: it re-runs the exact parse and
    /// layout `render` uses and maps each clicked node's placed box through
    /// the same centring offsets and clip, so a region is reported only for
    /// the part of the box actually on screen. One [`LinkRegion`] per
    /// clickable node, in [`links`](Self::links) order.
    #[must_use]
    pub fn link_regions(&self, area: Rect) -> Vec<LinkRegion> {
        let inner = match &self.block {
            Some(b) => b.inner(area),
            None => area,
        };
        if inner.is_empty() {
            return Vec::new();
        }
        let Some(graph) = self.flowchart() else {
            return Vec::new();
        };
        if graph.clicks.is_empty() {
            return Vec::new();
        }
        graph_regions(&graph, &Geometry::place(&graph), inner).collect()
    }

    /// The registry index of the clickable node whose box covers `position`
    /// (screen coordinates, the same `area` passed to [`render`](Widget::render)),
    /// or `None`.
    ///
    /// The mouse half of activation as a raw index. Prefer
    /// [`link_activation_at`](Self::link_activation_at), which returns the
    /// resolved [`LinkActivation`](crate::link::LinkActivation) in one call.
    #[must_use]
    pub fn link_at(&self, position: Position, area: Rect) -> Option<usize> {
        self.hit(position, area).map(|(index, _)| index)
    }

    /// Visit the index and borrowed destination of a clickable flowchart
    /// node without copying the URL. A miss returns `None` without invoking
    /// the visitor. See [`crate::Markdown::with_link_at`] for the same pattern
    /// with Markdown links.
    pub fn with_link_at<T>(
        &self,
        position: Position,
        area: Rect,
        visit: impl FnOnce(usize, &str) -> T,
    ) -> Option<T> {
        let (index, href) = self.hit(position, area)?;
        Some(visit(index, href))
    }

    fn hit(&self, position: Position, area: Rect) -> Option<(usize, &str)> {
        let inner = self.block.as_ref().map_or(area, |block| block.inner(area));
        if !inner.contains(position) {
            return None;
        }
        let graph = self.flowchart()?;
        if graph.clicks.is_empty() {
            return None;
        }
        let layout = Geometry::place(&graph);
        let index = graph_regions(&graph, &layout, inner)
            .find(|region| region.rect.contains(position))?
            .index;
        Some((index, graph.clicks[index].1))
    }

    /// Resolve a click `position` straight to the
    /// [`LinkActivation`](crate::link::LinkActivation) (index + owned `href`)
    /// of the `click`-directive node it activates, or `None`.
    /// Hit-test and `href` come from the same parse of the same immutable
    /// source, so the index/`links()` desync the raw
    /// [`link_at`](Self::link_at) pattern invites cannot happen.
    #[must_use]
    pub fn link_activation_at(
        &self,
        position: Position,
        area: Rect,
    ) -> Option<crate::link::LinkActivation> {
        let (index, href) = self.hit(position, area)?;
        Some(crate::link::LinkActivation {
            index,
            href: href.into(),
        })
    }
}

fn graph_links(graph: &Flow<'_>) -> Vec<Link<'static>> {
    graph
        .clicks
        .iter()
        .map(|&(id, href)| {
            let label = graph.index_of(id).map_or(id, |i| graph.nodes[i].label);
            Link::new(label.to_owned(), href.to_owned())
        })
        .collect()
}

fn graph_regions<'a>(
    graph: &'a Flow<'_>,
    layout: &'a Geometry,
    inner: Rect,
) -> impl Iterator<Item = LinkRegion> + 'a {
    let off_x = ((i32::from(inner.width) - layout.w) / 2).max(0);
    let off_y = ((i32::from(inner.height) - layout.h) / 2).max(0);
    graph
        .clicks
        .iter()
        .enumerate()
        .filter_map(move |(index, (id, _))| {
            let b = &layout.boxes[graph.index_of(id)?];
            // The box in screen space, then clipped to the visible inner area.
            let bx0 = inner.x as i32 + off_x + b.x;
            let by0 = inner.y as i32 + off_y + b.y;
            let bx1 = bx0 + b.w;
            let by1 = by0 + b.h;
            let cx0 = bx0.max(inner.x as i32);
            let cy0 = by0.max(inner.y as i32);
            let cx1 = bx1.min(inner.right() as i32);
            let cy1 = by1.min(inner.bottom() as i32);
            if cx1 > cx0 && cy1 > cy0 {
                return Some(LinkRegion {
                    index,
                    rect: Rect::new(
                        cx0 as u16,
                        cy0 as u16,
                        (cx1 - cx0) as u16,
                        (cy1 - cy0) as u16,
                    ),
                });
            }
            None
        })
}

impl Widget for Mermaid<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let inner = match &self.block {
            Some(b) => b.inner(area),
            None => area,
        };
        if let Some(b) = &self.block {
            b.render_ref(area, buf);
        }
        if inner.is_empty() {
            return;
        }
        buf.set_style(inner, self.style);
        crate::raster_cache::render(
            &self.source,
            self.graph,
            (self.style, self.theme),
            inner,
            buf,
            |local, buf| self.paint(local, buf),
        );
    }
}

impl Mermaid<'_> {
    pub(crate) fn paint(&self, inner: Rect, buf: &mut dyn crate::raster_cache::Target) {
        if let Some(graph) = self.graph {
            let graph = Flow::borrow(graph);
            Geometry::place(&graph).draw(&graph, inner, buf, self.style, &self.theme);
            return;
        }

        let src = self.source.as_ref();
        match diagram_kind(src) {
            DiagramKind::Sequence => sequence::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Class => class_diagram::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::State => state::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Er => er::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Journey => journey::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Gantt => gantt::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Pie => pie::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Quadrant => quadrant::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Requirement => {
                requirement::render(src, inner, buf, self.style, &self.theme)
            }
            DiagramKind::GitGraph => gitgraph::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Mindmap => mindmap::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Timeline => timeline::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Sankey => sankey::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::XyChart => xychart::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Block => block_diagram::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Packet => packet::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Kanban => kanban::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::Architecture => {
                architecture::render(src, inner, buf, self.style, &self.theme)
            }
            DiagramKind::Radar => radar::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::C4 => c4::render(src, inner, buf, self.style, &self.theme),
            DiagramKind::ZenUml => zenuml::render(src, inner, buf, self.style, &self.theme),
            // Flowchart *and* an unrecognised header both take the original
            // path verbatim: a real `graph`/`flowchart` lays out, anything
            // else yields the long-standing `missing graph header`
            // placeholder. The legacy behaviour and its exact messages are
            // preserved unchanged for backward compatibility.
            DiagramKind::Flowchart | DiagramKind::Unknown => match flow::parse(src) {
                Ok(graph) => {
                    Geometry::place(&graph).draw(&graph, inner, buf, self.style, &self.theme);
                }
                Err(err) => {
                    let msg = match err {
                        MermaidError::MissingHeader => "[mermaid: missing graph header]",
                        MermaidError::EmptyGraph => "[mermaid: empty graph]",
                    };
                    let style = self.style.patch(self.theme.placeholder);
                    // Keep the ASCII error message inside the panel.
                    buf.set_str(
                        inner.position(),
                        &msg[..msg.len().min(usize::from(inner.width))],
                        style,
                    );
                }
            },
        }
    }
}

/// Draws a centred, framed `[mermaid: <note>]` message — the shared fallback
/// every non-flowchart renderer uses when its source has nothing parseable
/// (or while a renderer is a stub), so a bad diagram is an honest, legible
/// box rather than a blank area or a panic. `kind` is the diagram label,
/// `note` the short reason (e.g. `"no data"`).
pub(crate) fn diagram_placeholder(
    kind: &str,
    note: &str,
    area: Rect,
    buf: &mut dyn crate::raster_cache::Target,
    base: Style,
    theme: &MermaidTheme,
) {
    let msg = rstui_core::format_inline!("mermaid · {kind}: {note}");
    let w = (msg.chars().count() as i32 + 4)
        .min(area.width as i32)
        .max(2);
    let h = 3.min(area.height as i32).max(1);
    draw::Surface::with(w, h, |mut s| {
        let border = base.patch(theme.cluster);
        let text = base.patch(theme.placeholder);
        if h >= 3 && w >= 4 {
            s.labeled_box(0, 0, w, h, draw::BoxStyle::Round, &msg, border, text);
        } else {
            s.text_clipped(0, 0, &msg, w, text);
        }
        s.blit(area, buf, base);
    });
}

// ---------------------------------------------------------------------------
// Diagram-type dispatch
// ---------------------------------------------------------------------------

/// Which Mermaid diagram a source declares.
///
/// Detected from the first significant line's leading keyword after skipping
/// blank lines, `%%` comments / `%%{init}%%` directives, and an optional
/// leading `--- … ---` YAML frontmatter block — the same preamble Mermaid
/// itself tolerates. Drives the [`Mermaid`] widget's per-type render
/// dispatch; [`Unknown`](Self::Unknown) falls through to the original
/// flowchart path so its long-standing placeholder text is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DiagramKind {
    /// `graph` / `flowchart` — the original box-and-arrow renderer.
    Flowchart,
    /// `sequenceDiagram`.
    Sequence,
    /// `classDiagram` (and `classDiagram-v2`).
    Class,
    /// `stateDiagram` (and `stateDiagram-v2`).
    State,
    /// `erDiagram`.
    Er,
    /// `journey`.
    Journey,
    /// `gantt`.
    Gantt,
    /// `pie`.
    Pie,
    /// `quadrantChart`.
    Quadrant,
    /// `requirementDiagram`.
    Requirement,
    /// `gitGraph`.
    GitGraph,
    /// `mindmap`.
    Mindmap,
    /// `timeline`.
    Timeline,
    /// `sankey-beta`.
    Sankey,
    /// `xychart-beta`.
    XyChart,
    /// `block-beta`.
    Block,
    /// `packet-beta` / `packet`.
    Packet,
    /// `kanban`.
    Kanban,
    /// `architecture-beta`.
    Architecture,
    /// `radar-beta` / `radar`.
    Radar,
    /// `C4Context` / `C4Container` / `C4Component` / `C4Dynamic` /
    /// `C4Deployment`.
    C4,
    /// `zenuml`.
    ZenUml,
    /// A header we do not recognise — routed through the legacy flowchart
    /// path so the existing `missing graph header` placeholder is preserved.
    Unknown,
}

/// Detects the [`DiagramKind`] of `src`: skip blanks, `%%` comment/directive
/// lines, and an optional leading `--- … ---` frontmatter block, then match
/// the first significant line's leading keyword.
fn diagram_kind(src: &str) -> DiagramKind {
    let mut lines = src
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .map(strip_comment)
        .map(str::trim)
        .filter(|l| !l.is_empty());

    let Some(mut first) = lines.next() else {
        return DiagramKind::Unknown;
    };
    // An optional YAML frontmatter block (`---` … `---`) precedes the header.
    if first == "---" {
        for l in lines.by_ref() {
            if l == "---" {
                break;
            }
        }
        let Some(next) = lines.next() else {
            return DiagramKind::Unknown;
        };
        first = next;
    }

    let word = first
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '{'))
        .next()
        .unwrap_or("");
    match word {
        "graph" | "flowchart" => DiagramKind::Flowchart,
        "sequenceDiagram" => DiagramKind::Sequence,
        w if w.starts_with("classDiagram") => DiagramKind::Class,
        w if w.starts_with("stateDiagram") => DiagramKind::State,
        "erDiagram" => DiagramKind::Er,
        "journey" => DiagramKind::Journey,
        "gantt" => DiagramKind::Gantt,
        "pie" => DiagramKind::Pie,
        "quadrantChart" => DiagramKind::Quadrant,
        "requirementDiagram" => DiagramKind::Requirement,
        "gitGraph" => DiagramKind::GitGraph,
        "mindmap" => DiagramKind::Mindmap,
        "timeline" => DiagramKind::Timeline,
        "sankey-beta" | "sankey" => DiagramKind::Sankey,
        "xychart-beta" | "xychart" => DiagramKind::XyChart,
        "block-beta" | "block" => DiagramKind::Block,
        "packet-beta" | "packet" => DiagramKind::Packet,
        "kanban" => DiagramKind::Kanban,
        "architecture-beta" | "architecture" => DiagramKind::Architecture,
        "radar-beta" | "radar" => DiagramKind::Radar,
        w if w.starts_with("C4") => DiagramKind::C4,
        "zenuml" => DiagramKind::ZenUml,
        _ => DiagramKind::Unknown,
    }
}

// ---------------------------------------------------------------------------
// Parser
/// Drops a `%%` line comment (everything from the first `%%` to end of line).
fn strip_comment(line: &str) -> &str {
    match line.find("%%") {
        Some(i) => &line[..i],
        None => line,
    }
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// The centre lines and bounds are shared by painting and pointer hits.
#[derive(Clone, Copy, Default)]
struct PlacedBox {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl PlacedBox {
    fn bottom_center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h - 1)
    }
    fn top_center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y)
    }
    fn right_center(&self) -> (i32, i32) {
        (self.x + self.w - 1, self.y + self.h / 2)
    }
    fn left_center(&self) -> (i32, i32) {
        (self.x, self.y + self.h / 2)
    }
}

/// A character grid the diagram is rendered into before being blitted to the
/// [`Buffer`], so layout math is plain integer arithmetic and the result is a
/// single deterministic snapshot.
struct Canvas<'a> {
    w: i32,
    h: i32,
    cells: Grid<'a>,
}

/// Which theme style a painted cell takes — kept abstract so the canvas does
/// not depend on a concrete [`Style`]. A node-bordered/labelled cell carries
/// the index of its node so a per-node [`NodeStyle`] can be resolved at blit.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum CellRole {
    #[default]
    Blank,
    Route(Conn),
    NodeBorder(usize),
    NodeLabel(usize),
    Edge,
    EdgeLabel,
    Cluster,
}

// A Unicode scalar leaves 11 bits for the role and node number.
// Connector cells carry arms and texture until glyph resolution. Very
// large models can exceed the tag space and use the full representation.
const BITS: u32 = 21;
const FIRST_NODE: u32 = 6;
const PACKED_NODES: usize = ((1 << (32 - BITS)) - FIRST_NODE) as usize / 2;

enum Grid<'a> {
    Packed(&'a mut [u32]),
    Full(Vec<(char, CellRole)>),
}
impl Grid<'_> {
    fn set(&mut self, i: usize, ch: char, role: CellRole) {
        match self {
            Grid::Full(cells) => cells[i] = (ch, role),
            Grid::Packed(cells) => {
                let tag = match role {
                    CellRole::Blank => {
                        cells[i] = 0;
                        return;
                    }
                    CellRole::Cluster => 1,
                    CellRole::Edge => 2,
                    CellRole::EdgeLabel => 3,
                    CellRole::Route(c) => {
                        cells[i] = (4 << BITS) | c.pack();
                        return;
                    }
                    CellRole::NodeBorder(id) => FIRST_NODE + 2 * id as u32,
                    CellRole::NodeLabel(id) => FIRST_NODE + 1 + 2 * id as u32,
                };
                cells[i] = tag << BITS | u32::from(ch);
            }
        }
    }

    fn get(&self, i: usize) -> (char, CellRole) {
        match self {
            Grid::Full(cells) => cells[i],
            Grid::Packed(cells) => {
                let word = cells[i];
                let tag = word >> BITS;
                let data = word & ((1 << BITS) - 1);
                let role = match tag {
                    0 => return (' ', CellRole::Blank),
                    1 => CellRole::Cluster,
                    2 => CellRole::Edge,
                    3 => CellRole::EdgeLabel,
                    4 => return (' ', CellRole::Route(Conn::unpack(data))),
                    t if t & 1 == 0 => CellRole::NodeBorder(((t - FIRST_NODE) / 2) as usize),
                    t => CellRole::NodeLabel(((t - FIRST_NODE) / 2) as usize),
                };
                (char::from_u32(data).unwrap_or(' '), role)
            }
        }
    }

    fn occupied(&self, range: std::ops::Range<usize>) -> bool {
        match self {
            Grid::Full(cells) => cells[range]
                .iter()
                .any(|(_, role)| !matches!(role, CellRole::Blank | CellRole::Cluster)),
            Grid::Packed(cells) => cells[range].iter().any(|word| word >> BITS >= 2),
        }
    }
}

impl Canvas<'_> {
    #[cfg(test)]
    fn new(w: i32, h: i32) -> Canvas<'static> {
        Canvas {
            w,
            h,
            cells: Grid::Full(vec![(' ', CellRole::Blank); w as usize * h as usize]),
        }
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h
    }

    fn put(&mut self, x: i32, y: i32, ch: char, role: CellRole) {
        if !self.contains(x, y) {
            return;
        }
        self.cells
            .set(y as usize * self.w as usize + x as usize, ch, role);
    }

    /// Paints `text` left-to-right from `(x, y)` with `role`.
    fn put_str(&mut self, x: i32, y: i32, text: &str, role: CellRole) {
        for (i, ch) in text.chars().enumerate() {
            self.put(x + i as i32, y, ch, role);
        }
    }

    /// The glyph already painted at `(x, y)`, or a space if out of bounds.
    #[cfg(test)]
    fn glyph(&self, x: i32, y: i32) -> char {
        if !self.contains(x, y) {
            return ' ';
        }
        let (ch, role) = self.cells.get(y as usize * self.w as usize + x as usize);
        if let CellRole::Route(c) = role {
            c.glyph()
        } else {
            ch
        }
    }

    /// Draws a subgraph cluster's bordered, titled box.
    fn draw_cluster(&mut self, x: i32, y: i32, w: i32, h: i32, title: &str) {
        if w < 2 || h < 2 {
            return;
        }
        let (x1, y1) = (x + w - 1, y + h - 1);
        for cx in x..=x1.min(self.w - 1) {
            self.put(cx, y, '─', CellRole::Cluster);
            self.put(cx, y1, '─', CellRole::Cluster);
        }
        for cy in y..=y1.min(self.h - 1) {
            self.put(x, cy, '│', CellRole::Cluster);
            self.put(x1, cy, '│', CellRole::Cluster);
        }
        self.put(x, y, '┌', CellRole::Cluster);
        self.put(x1, y, '┐', CellRole::Cluster);
        self.put(x, y1, '└', CellRole::Cluster);
        self.put(x1, y1, '┘', CellRole::Cluster);
        if !title.is_empty() {
            let inner = (w - 2).max(0) as usize;
            let shown = std::iter::once(' ')
                .chain(title.chars())
                .chain(std::iter::once(' '))
                .take(inner.min((self.w - x - 1).max(0) as usize));
            for (i, ch) in shown.enumerate() {
                self.put(x + 1 + i as i32, y, ch, CellRole::Cluster);
            }
        }
    }

    /// Draws a node's box with its shape glyphs and centred (clipped) label,
    /// tagging every cell with `node` so its [`NodeStyle`] resolves at blit.
    fn draw_box(&mut self, node: usize, b: &PlacedBox, label: &str, shape: Shape) {
        let (tl, tr, bl, br, horiz, vert) = shape.glyphs();
        let (x0, y0, x1, y1) = (b.x, b.y, b.x + b.w - 1, b.y + b.h - 1);
        for x in x0..=x1.min(self.w - 1) {
            self.put(x, y0, horiz, CellRole::NodeBorder(node));
            self.put(x, y1, horiz, CellRole::NodeBorder(node));
        }
        for y in y0..=y1 {
            self.put(x0, y, vert, CellRole::NodeBorder(node));
            self.put(x1, y, vert, CellRole::NodeBorder(node));
        }
        self.put(x0, y0, tl, CellRole::NodeBorder(node));
        self.put(x1, y0, tr, CellRole::NodeBorder(node));
        self.put(x0, y1, bl, CellRole::NodeBorder(node));
        self.put(x1, y1, br, CellRole::NodeBorder(node));

        // Width already includes one cell of padding on each side,
        // plus the decision marker. Paint the text directly from source.
        let row = b.y + b.h / 2;
        let role = CellRole::NodeLabel(node);
        self.put(x0 + 1, row, ' ', role);
        self.put(x1 - 1, row, ' ', role);
        if label.is_empty() {
            self.put(x0 + 2, row, ' ', role);
        }
        let prefix = if shape == Shape::Diamond { "◇ " } else { "" };
        for (i, ch) in prefix
            .chars()
            .chain(label.chars())
            .take((self.w - x0 - 2).max(0) as usize)
            .enumerate()
        {
            self.put(x0 + 2 + i as i32, row, ch, role);
        }
    }

    /// Blits the canvas into `area` of `buf`, centred when smaller than the
    /// area and clipped when larger, resolving each [`CellRole`] to a style.
    fn blit(
        &self,
        area: Rect,
        buf: &mut dyn crate::raster_cache::Target,
        base: Style,
        theme: &MermaidTheme,
        graph: &Flow<'_>,
    ) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        let off_x = ((area.width as i32 - self.w) / 2).max(0);
        let off_y = ((area.height as i32 - self.h) / 2).max(0);
        for cy in 0..self.h {
            for cx in 0..self.w {
                let (ch, role) = self.cells.get(cy as usize * self.w as usize + cx as usize);
                if role == CellRole::Blank {
                    continue;
                }
                let px = area.x as i32 + off_x + cx;
                let py = area.y as i32 + off_y + cy;
                if px < area.x as i32
                    || py < area.y as i32
                    || px >= area.right() as i32
                    || py >= area.bottom() as i32
                {
                    continue;
                }
                // Per-node skin: a node's resolved `NodeStyle` overlays the
                // themed border/label for that node only.
                let node_skin = |idx: usize, border: bool| -> Style {
                    let ns = graph.nodes[idx].style;
                    if ns.is_empty() {
                        return Style::new();
                    }
                    let mut s = Style::new();
                    if border {
                        if let Some(c) = ns.stroke {
                            s = s.fg(c);
                        }
                    } else if let Some(c) = ns.text {
                        s = s.fg(c);
                    }
                    if let Some(c) = ns.fill {
                        s = s.bg(c);
                    }
                    s
                };
                let style = match role {
                    CellRole::Blank => base,
                    CellRole::NodeBorder(i) => {
                        base.patch(theme.node_border).patch(node_skin(i, true))
                    }
                    CellRole::NodeLabel(i) => {
                        base.patch(theme.node_label).patch(node_skin(i, false))
                    }
                    CellRole::Edge | CellRole::Route(_) => base.patch(theme.edge),
                    CellRole::EdgeLabel => base.patch(theme.edge_label),
                    CellRole::Cluster => base.patch(theme.cluster),
                };
                let ch = if let CellRole::Route(c) = role {
                    c.glyph()
                } else {
                    ch
                };
                buf.set_cell(Position::new(px as u16, py as u16), ch, style);
            }
        }
    }
}

/// Compute placement once. Pointer movement needs the positions and
/// centring offsets, never the raster, line routing or node styles.
struct Geometry {
    w: i32,
    h: i32,
    boxes: InlineVec<PlacedBox, 32>,
    base_rank: InlineVec<usize, 32>,
    endpoints: InlineVec<(usize, usize, usize), 48>,
}

impl Geometry {
    fn place(graph: &Flow<'_>) -> Self {
        let n = graph.nodes.len();
        let endpoints: InlineVec<_, 48> = graph
            .edges
            .iter()
            .enumerate()
            .filter_map(|(i, e)| Some((i, graph.index_of(e.from)?, graph.index_of(e.to)?)))
            .collect();
        let base_rank = layered::rank(n, endpoints.iter().map(|&(_, a, b)| (a, b)));
        let mut boxes = InlineVec::filled(PlacedBox::default(), n);
        if n == 0 {
            return Self {
                w: 0,
                h: 0,
                boxes,
                base_rank,
                endpoints,
            };
        }
        let max_rank = base_rank.iter().copied().max().unwrap_or(0);
        let rank = |i: usize| {
            if graph.direction.is_reversed() {
                max_rank - base_rank[i]
            } else {
                base_rank[i]
            }
        };
        let groups: InlineVec<_, 32> = graph
            .nodes
            .iter()
            .map(|node| outermost_cluster(graph, node.id).unwrap_or(graph.subgraphs.len()))
            .collect();
        let mut order: InlineVec<_, 32> = (0..n).collect();
        order.sort_unstable_by_key(|&i| (rank(i), groups[i], i));
        for (b, node) in boxes.iter_mut().zip(graph.nodes.iter()) {
            let marker = if node.shape == Shape::Diamond { 2 } else { 0 };
            b.w = (node.label.chars().count() as i32 + marker + 4).max(5);
            b.h = 3;
        }
        let skips = endpoints
            .iter()
            .filter(|&&(_, a, b)| base_rank[b] > base_rank[a] + 1)
            .take(4)
            .count() as i32;
        let side = if endpoints
            .iter()
            .any(|&(_, a, b)| base_rank[a] >= base_rank[b])
        {
            4
        } else {
            0
        };
        let extra = skips * 2 + side;
        let (h_gap, v_gap) = (3i32, 3 + skips.min(3));
        let depth = (0..graph.subgraphs.len())
            .map(|i| ancestry(graph, i).0 + 1)
            .max()
            .unwrap_or(0) as i32;
        let (inset_x, inset_y) = (depth * 3, depth * 2);
        let (w, h) = if graph.direction.is_vertical() {
            // Each outer cluster has a horizontal band. Process only
            // populated groups, even when cycles leave thousands of gaps.
            let runs = || order.chunk_by(|&a, &b| rank(a) == rank(b) && groups[a] == groups[b]);
            let row_width = |row: &[usize], boxes: &[PlacedBox]| {
                row.iter().map(|&i| boxes[i].w + h_gap).sum::<i32>() - h_gap
            };
            let mut bands = InlineVec::<_, 16>::filled((0i32, 0i32), graph.subgraphs.len() + 1);
            for row in runs() {
                let band = &mut bands[groups[row[0]]];
                band.1 = band.1.max(row_width(row, &boxes));
            }
            let mut acc = inset_x;
            for (x, width) in bands.iter_mut() {
                if *width != 0 {
                    *x = acc;
                    acc += *width + h_gap * 2;
                }
            }
            for row in runs() {
                let (start, width) = bands[groups[row[0]]];
                let mut x = start + (width - row_width(row, &boxes)) / 2;
                let y = rank(row[0]) as i32 * (3 + v_gap) + inset_y;
                for &i in row {
                    boxes[i].x = x;
                    boxes[i].y = y;
                    x += boxes[i].w + h_gap;
                }
            }
            let label_pad = graph
                .edges
                .iter()
                .filter_map(|e| e.label)
                .map(|label| label.chars().count() as i32 + 2)
                .max()
                .unwrap_or(0);
            (
                acc - h_gap * 2 + inset_x + extra + label_pad,
                max_rank as i32 * (3 + v_gap) + 3 + 2 * inset_y,
            )
        } else {
            let columns = || order.chunk_by(|&a, &b| rank(a) == rank(b));
            let height = |column: &[usize]| column.len() as i32 * (3 + v_gap) - v_gap;
            let tallest = columns().map(height).max().unwrap_or(3);
            let mut x = inset_x;
            let mut next_rank = 0;
            for column in columns() {
                let current = rank(column[0]);
                x += (current - next_rank) as i32 * (5 + h_gap * 2);
                next_rank = current + 1;
                let mut y = inset_y + (tallest - height(column)) / 2;
                let mut widest = 5;
                for &i in column {
                    boxes[i].x = x;
                    boxes[i].y = y;
                    widest = widest.max(boxes[i].w);
                    y += 3 + v_gap;
                }
                x += widest + h_gap * 2;
            }
            (x + inset_x, tallest + extra + inset_y * 2)
        };
        Self {
            w,
            h,
            boxes,
            base_rank,
            endpoints,
        }
    }

    fn draw(
        &self,
        graph: &Flow<'_>,
        area: Rect,
        buf: &mut dyn crate::raster_cache::Target,
        style: Style,
        theme: &MermaidTheme,
    ) {
        if area.is_empty() || self.boxes.is_empty() {
            return;
        }
        let w = self.w.min(i32::from(area.width));
        let h = self.h.min(i32::from(area.height));
        let len = w as usize * h as usize;
        let can_pack = graph.nodes.len() <= PACKED_NODES;
        crate::diagram::with_grid(if can_pack { len } else { usize::MAX }, |words| {
            let cells = match words {
                Some(words) => Grid::Packed(words),
                None => Grid::Full(vec![(' ', CellRole::Blank); len]),
            };
            let mut canvas = Canvas { w, h, cells };
            self.paint(graph, &mut canvas);
            canvas.blit(area, buf, style, theme, graph);
        });
    }

    #[cfg(test)]
    fn raster(&self, graph: &Flow<'_>, width: i32, height: i32) -> Canvas<'static> {
        let mut canvas = Canvas::new(self.w.min(width), self.h.min(height));
        self.paint(graph, &mut canvas);
        canvas
    }

    fn paint(&self, graph: &Flow<'_>, canvas: &mut Canvas<'_>) {
        draw_clusters(canvas, graph, &self.boxes);
        for (i, b) in self.boxes.iter().enumerate() {
            if b.x < canvas.w && b.y < canvas.h {
                let node = &graph.nodes[i];
                canvas.draw_box(i, b, node.label, node.shape);
            }
        }
        if graph.direction.is_vertical() {
            route_vertical(canvas, graph, self);
        } else {
            route_horizontal(canvas, graph, self);
        }
    }
}

/// Returns the depth and outermost cluster. A caller can supply a
/// malformed graph with cyclic parent links, so bound the walk.
fn ancestry(graph: &Flow<'_>, mut i: usize) -> (usize, usize) {
    let mut depth = 0;
    while let Some(id) = graph.subgraphs[i].parent {
        if depth == graph.subgraphs.len() {
            break;
        }
        depth += 1;
        let Some(parent) = graph.cluster(id) else {
            break;
        };
        i = parent;
    }
    (depth, i)
}

fn outermost_cluster(graph: &Flow<'_>, id: &str) -> Option<usize> {
    let direct = graph
        .subgraphs
        .iter()
        .position(|cluster| cluster.members.contains(&Key::from(id)))?;
    Some(ancestry(graph, direct).1)
}

fn draw_clusters(canvas: &mut Canvas, graph: &Flow<'_>, boxes: &[PlacedBox]) {
    let mut order: InlineVec<_, 8> = (0..graph.subgraphs.len())
        .map(|i| (ancestry(graph, i).0, i))
        .collect();
    order.sort_unstable();
    for &(_, index) in &order {
        let (mut mx0, mut my0, mut mx1, mut my1) = (i32::MAX, i32::MAX, 0, 0);
        graph.members(index, |key| {
            if let Some(i) = graph.nodes.iter().position(|n| Key::from(n.id) == key) {
                let b = boxes[i];
                mx0 = mx0.min(b.x);
                my0 = my0.min(b.y);
                mx1 = mx1.max(b.x + b.w);
                my1 = my1.max(b.y + b.h);
            }
        });
        if mx0 == i32::MAX {
            continue;
        }
        let x0 = (mx0 - 2).max(0);
        let y0 = (my0 - 2).max(0);
        canvas.draw_cluster(
            x0,
            y0,
            (mx1 + 1 - x0).max(2),
            (my1 + 2 - y0).max(2),
            graph.subgraphs[index].title,
        );
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Conn {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    kind: Option<EdgeKind>,
}

impl Conn {
    fn pack(self) -> u32 {
        let kind = match self.kind {
            None => 0,
            Some(EdgeKind::Arrow) => 1,
            Some(EdgeKind::Open) => 2,
            Some(EdgeKind::Dotted) => 3,
            Some(EdgeKind::Thick) => 4,
        };
        kind << 4
            | u32::from(self.up)
            | u32::from(self.down) << 1
            | u32::from(self.left) << 2
            | u32::from(self.right) << 3
    }

    fn unpack(value: u32) -> Self {
        let kind = match value >> 4 {
            1 => Some(EdgeKind::Arrow),
            2 => Some(EdgeKind::Open),
            3 => Some(EdgeKind::Dotted),
            4 => Some(EdgeKind::Thick),
            _ => None,
        };
        Self {
            up: value & 1 != 0,
            down: value & 2 != 0,
            left: value & 4 != 0,
            right: value & 8 != 0,
            kind,
        }
    }

    /// The box-drawing glyph for this connection set. A straight run keeps its
    /// own edge texture; every corner or junction falls back to the solid
    /// set, which reads cleanly there.
    fn glyph(self) -> char {
        let kind = self.kind.unwrap_or(EdgeKind::Arrow);
        match (self.up, self.down, self.left, self.right) {
            (true, true, false, false) => kind.line(true),
            (false, false, true, true) => kind.line(false),
            (false, true, false, true) => '┌',
            (false, true, true, false) => '┐',
            (true, false, false, true) => '└',
            (true, false, true, false) => '┘',
            (true, true, false, true) => '├',
            (true, true, true, false) => '┤',
            (false, true, true, true) => '┬',
            (true, false, true, true) => '┴',
            (true, true, true, true) => '┼',
            (true, false, false, false) | (false, true, false, false) => kind.line(true),
            (false, false, true, false) | (false, false, false, true) => kind.line(false),
            (false, false, false, false) => ' ',
        }
    }
}

/// A portion of an occupied row or column to the right of the viewport.
/// Hidden strokes can push a partially visible label to the next row.
#[derive(Default)]
struct Span {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
}

struct Router<'a, 'grid> {
    canvas: &'a mut Canvas<'grid>,
    outside: InlineVec<Span, 64>,
}

impl<'a, 'grid> Router<'a, 'grid> {
    fn new(canvas: &'a mut Canvas<'grid>, boxes: &[PlacedBox]) -> Self {
        let mut router = Self {
            canvas,
            outside: InlineVec::default(),
        };
        for b in boxes {
            router.reserve_hidden(b.x, b.x + b.w - 1, b.y, b.y + b.h - 1);
        }
        router
    }

    fn reserve_hidden(&mut self, x0: i32, x1: i32, y0: i32, y1: i32) {
        if x1 >= self.canvas.w && y0 < self.canvas.h && y1 >= 0 {
            self.outside.push(Span {
                x0: x0.max(self.canvas.w),
                x1,
                y0,
                y1,
            });
        }
    }

    fn segment(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, kind: EdgeKind) {
        if y0 == y1 && (0..self.canvas.h).contains(&y0) {
            let (lo, hi) = (x0.min(x1), x0.max(x1));
            self.reserve_hidden(lo, hi, y0, y0);
            for x in lo.max(0)..=hi.min(self.canvas.w - 1) {
                self.merge(x, y0, |c| {
                    c.left |= x > lo;
                    c.right |= x < hi;
                    c.kind = Some(kind);
                });
            }
        } else if x0 == x1 && x0 >= 0 {
            let (lo, hi) = (y0.min(y1), y0.max(y1));
            if x0 >= self.canvas.w {
                self.reserve_hidden(x0, x0, lo, hi);
                return;
            }
            for y in lo.max(0)..=hi.min(self.canvas.h - 1) {
                self.merge(x0, y, |c| {
                    c.up |= y > lo;
                    c.down |= y < hi;
                    c.kind = Some(kind);
                });
            }
        }
    }

    fn tap(&mut self, x: i32, y: i32, arm: impl FnOnce(&mut Conn)) {
        if self.canvas.contains(x, y) {
            self.merge(x, y, arm);
        } else {
            self.reserve_hidden(x, x, y, y);
        }
    }

    // The canvas itself is the connection grid. Once an arrowhead
    // claims a cell, subsequent strokes cannot erase it.
    fn merge(&mut self, x: i32, y: i32, arm: impl FnOnce(&mut Conn)) {
        let i = y as usize * self.canvas.w as usize + x as usize;
        let mut c = match self.canvas.cells.get(i).1 {
            CellRole::Edge => return,
            CellRole::Route(c) => c,
            _ => Conn::default(),
        };
        arm(&mut c);
        self.canvas.cells.set(i, ' ', CellRole::Route(c));
    }

    fn mark(&mut self, x: i32, y: i32, ch: char) {
        self.reserve_hidden(x, x, y, y);
        self.canvas.put(x, y, ch, CellRole::Edge);
    }

    fn occupied(&self, x: i32, end: i32, y: i32) -> bool {
        let row = y as usize * self.canvas.w as usize;
        if x < self.canvas.w
            && self
                .canvas
                .cells
                .occupied(row + x as usize..row + end.min(self.canvas.w) as usize)
        {
            return true;
        }
        end > self.canvas.w
            && self
                .outside
                .iter()
                .any(|span| x <= span.x1 && end > span.x0 && y >= span.y0 && y <= span.y1)
    }

    /// Keep declaration order and the same eight-row fallback as the
    /// original router. The painted label reserves its visible run.
    fn label(&mut self, p: &PendingLabel<'_>) {
        let x = p.x.max(0);
        let end = x + p.text.chars().count() as i32;
        let mut y = p.y.max(0);
        for _ in 0..8 {
            if y >= self.canvas.h || !self.occupied(x, end, y) {
                break;
            }
            y += 1;
        }
        if y < self.canvas.h {
            self.reserve_hidden(x, end - 1, y, y);
            if x < self.canvas.w {
                self.canvas.put_str(x, y, p.text, CellRole::EdgeLabel);
            }
        }
    }
}

/// One edge label awaiting placement: its text and the natural anchor cell it
/// would like its first glyph at (deterministically de-conflicted later).
#[derive(Default)]
struct PendingLabel<'a> {
    text: &'a str,
    x: i32,
    y: i32,
}

/// Routes every edge of a vertical (`TD`/`BT`) graph.
///
/// Forward edges out of one node share a single horizontal *bus* on the row
/// just past the parent (below for `TD`, above for `BT`), then each runs into
/// its child's own column with a directional arrowhead — so every label sits
/// on its child's distinct column and a fan-out's labels never overprint. A
/// skip-rank edge jogs into a free inter-column channel rather than dropping
/// through an intervening box; a back-edge/self-loop is a fully routed return
/// path out the side, down a reserved side channel, and back into the target.
///
/// Strokes share one grid so intersecting routes form junctions.
/// Labels are placed last and shift down to avoid boxes and strokes.
fn route_vertical(canvas: &mut Canvas, graph: &Flow<'_>, geometry: &Geometry) {
    let boxes = &geometry.boxes;
    let base_rank = &geometry.base_rank;
    let mut r = Router::new(canvas, boxes);
    let up = graph.direction == Direction::BottomTop; // arrowhead points up
    let head = if up { '▲' } else { '▼' };
    let side_x = geometry.w - 2;
    let mut return_lane = 0i32;
    // Skip-rank edges route through their own dedicated column band just
    // right of every box, one column per edge — clear of both boxes and the
    // label band further right.
    let skip_x0 = boxes.iter().map(|b| b.x + b.w).max().unwrap_or(0) + 1;
    let mut skip_lane = 0i32;
    let mut pending = InlineVec::<PendingLabel<'_>, 48>::default();

    for &(edge, a, b) in &geometry.endpoints {
        let e = &graph.edges[edge];
        let (pa, pb) = (&boxes[a], &boxes[b]);

        // Self-loop: a small routed loop out the side and back in.
        if a == b {
            route_self_loop(&mut r, pa, e.kind, true, head);
            continue;
        }

        // Back-edge (target at/behind the source in flow order): a real
        // orthogonal return path through a reserved side lane.
        if base_rank[a] >= base_rank[b] {
            let lane = side_x - return_lane;
            return_lane = (return_lane + 2).min(side_x - 2).max(0);
            let (sx, sy) = if up {
                (pa.x + pa.w / 2, pa.y)
            } else {
                (pa.x + pa.w / 2, pa.y + pa.h - 1)
            };
            let (tx, ty) = (pb.x + pb.w - 1, pb.y + pb.h / 2);
            let exit_y = if up { sy - 1 } else { sy + 1 };
            r.tap(sx, exit_y, |c| {
                if up {
                    c.down = true;
                } else {
                    c.up = true;
                }
            });
            r.segment(sx, exit_y, lane, exit_y, e.kind);
            r.segment(lane, exit_y, lane, ty, e.kind);
            r.segment(lane, ty, tx + 1, ty, e.kind);
            if e.kind.has_head() {
                r.mark(tx + 1, ty, '◀');
            }
            r.tap(tx + 1, ty, |c| c.right = true);
            if let Some(label) = e.label {
                let len = label.chars().count() as i32;
                pending.push(PendingLabel {
                    text: label,
                    x: lane - len - 1,
                    y: exit_y,
                });
            }
            continue;
        }

        let (sx, sy) = if up {
            (pa.x + pa.w / 2, pa.y)
        } else {
            pa.bottom_center()
        };
        let (tx, ty) = if up {
            (pb.x + pb.w / 2, pb.y + pb.h - 1)
        } else {
            pb.top_center()
        };
        let by = if up { sy - 1 } else { sy + 1 }; // the per-parent bus row
        r.tap(sx, by, |c| {
            if up {
                c.down = true;
            } else {
                c.up = true;
            }
        });
        r.tap(tx, by, |c| {
            if up {
                c.up = true;
            } else {
                c.down = true;
            }
        });
        r.segment(sx, by, tx, by, e.kind);

        let skip = base_rank[b] > base_rank[a] + 1;
        if skip {
            // Jog out to this edge's own channel column in the skip band so
            // the descent never crosses an intervening box, then drop and
            // come back to the child's column at its entry row.
            let chan = skip_x0 + skip_lane * 2;
            skip_lane += 1;
            r.segment(tx, by, chan, by, e.kind);
            r.segment(chan, by, chan, near_row(ty, up), e.kind);
            r.segment(chan, near_row(ty, up), tx, near_row(ty, up), e.kind);
            r.segment(tx, near_row(ty, up), tx, ty_head(ty, up), e.kind);
        } else {
            r.segment(tx, by, tx, ty_head(ty, up), e.kind);
        }
        let hy = ty_head(ty, up);
        if (up && hy <= by) || (!up && hy >= by) {
            if e.kind.has_head() {
                r.mark(tx, hy, head);
            }
            r.tap(tx, hy, |c| {
                if up {
                    c.up = true;
                } else {
                    c.down = true;
                }
            });
        }
        if let Some(label) = e.label {
            // The label rides just right of the child's column, one row past
            // the bus — distinct per child, then de-conflicted below.
            pending.push(PendingLabel {
                text: label,
                x: tx + 1,
                y: if up { by - 1 } else { by + 1 },
            });
        }
    }

    for label in &pending {
        r.label(label);
    }
}

/// The last row before the destination box.
fn near_row(ty: i32, up: bool) -> i32 {
    if up { ty + 1 } else { ty - 1 }
}

/// The row the arrowhead sits on (one cell off the box on the bus side).
fn ty_head(ty: i32, up: bool) -> i32 {
    if up { ty + 1 } else { ty - 1 }
}

/// A small routed loop on a node (out the trailing edge, around, and back in
/// one row offset) with a proper arrowhead — a real self-loop, not a stub.
fn route_self_loop(r: &mut Router, b: &PlacedBox, kind: EdgeKind, vertical: bool, head: char) {
    if vertical {
        let (rx, ry) = b.right_center();
        let ox = rx + 2;
        let top = ry - 1;
        let bot = ry + 1;
        r.tap(rx + 1, top, |c| c.left = true);
        r.segment(rx + 1, top, ox, top, kind);
        r.segment(ox, top, ox, bot, kind);
        r.segment(ox, bot, rx + 1, bot, kind);
        if kind.has_head() {
            r.mark(rx + 1, bot, '◀');
        }
        r.tap(rx, bot, |c| c.right = true);
        let _ = head;
    } else {
        let (bx, by) = b.bottom_center();
        let oy = by + 2;
        let left = bx - 1;
        let right = bx + 1;
        r.tap(left, by + 1, |c| c.up = true);
        r.segment(left, by + 1, left, oy, kind);
        r.segment(left, oy, right, oy, kind);
        r.segment(right, oy, right, by + 1, kind);
        if kind.has_head() {
            r.mark(right, by + 1, head);
        }
    }
}

/// Routes every edge of a horizontal (`LR`/`RL`) graph — the column-wise
/// transpose of [`route_vertical`], with `RL` flipping the bus to the left of
/// the parent and the arrowhead to `◀`.
fn route_horizontal(canvas: &mut Canvas, graph: &Flow<'_>, geometry: &Geometry) {
    let boxes = &geometry.boxes;
    let base_rank = &geometry.base_rank;
    let mut r = Router::new(canvas, boxes);
    let left = graph.direction == Direction::RightLeft; // arrowhead points left
    let head = if left { '◀' } else { '▶' };
    let side_y = geometry.h - 2;
    let mut return_lane = 0i32;
    // Skip-rank edges route through their own dedicated row band just below
    // every box, one row per edge — clear of boxes and labels.
    let skip_y0 = boxes.iter().map(|b| b.y + b.h).max().unwrap_or(0) + 1;
    let mut skip_lane = 0i32;
    let mut pending = InlineVec::<PendingLabel<'_>, 48>::default();

    for &(edge, a, b) in &geometry.endpoints {
        let e = &graph.edges[edge];
        let (pa, pb) = (&boxes[a], &boxes[b]);

        if a == b {
            route_self_loop(&mut r, pa, e.kind, false, '▼');
            continue;
        }

        if base_rank[a] >= base_rank[b] {
            let lane = side_y - return_lane;
            return_lane = (return_lane + 2).min(side_y - 2).max(0);
            let (sx, sy) = if left {
                (pa.x, pa.y + pa.h / 2)
            } else {
                (pa.x + pa.w - 1, pa.y + pa.h / 2)
            };
            let (tx, ty) = (pb.x + pb.w / 2, pb.y + pb.h - 1);
            let exit_x = if left { sx - 1 } else { sx + 1 };
            r.tap(exit_x, sy, |c| {
                if left {
                    c.right = true;
                } else {
                    c.left = true;
                }
            });
            r.segment(exit_x, sy, exit_x, lane, e.kind);
            r.segment(exit_x, lane, tx, lane, e.kind);
            r.segment(tx, lane, tx, ty + 1, e.kind);
            if e.kind.has_head() {
                r.mark(tx, ty + 1, '▼');
            }
            r.tap(tx, ty + 1, |c| c.down = true);
            if let Some(label) = e.label {
                pending.push(PendingLabel {
                    text: label,
                    x: exit_x + 1,
                    y: lane - 1,
                });
            }
            continue;
        }

        let (sx, sy) = if left {
            (pa.x, pa.y + pa.h / 2)
        } else {
            pa.right_center()
        };
        let (tx, ty) = if left {
            (pb.x + pb.w - 1, pb.y + pb.h / 2)
        } else {
            pb.left_center()
        };
        let bx = if left { sx - 1 } else { sx + 1 }; // the per-parent bus col
        r.tap(bx, sy, |c| {
            if left {
                c.right = true;
            } else {
                c.left = true;
            }
        });
        r.tap(bx, ty, |c| {
            if left {
                c.left = true;
            } else {
                c.right = true;
            }
        });
        r.segment(bx, sy, bx, ty, e.kind);

        let skip = base_rank[b] > base_rank[a] + 1;
        if skip {
            let chan = skip_y0 + skip_lane * 2;
            skip_lane += 1;
            r.segment(bx, ty, bx, chan, e.kind);
            r.segment(bx, chan, near_col(tx, left), chan, e.kind);
            r.segment(near_col(tx, left), chan, near_col(tx, left), ty, e.kind);
            r.segment(near_col(tx, left), ty, tx_head(tx, left), ty, e.kind);
        } else {
            r.segment(bx, ty, tx_head(tx, left), ty, e.kind);
        }
        // The head sits one cell off the child's entry edge, reached only if
        // it is on the flow side of the bus (leftward for `RL`, else right).
        let hx = tx_head(tx, left);
        if (left && hx <= bx) || (!left && hx >= bx) {
            if e.kind.has_head() {
                r.mark(hx, ty, head);
            }
            r.tap(hx, ty, |c| {
                if left {
                    c.left = true;
                } else {
                    c.right = true;
                }
            });
        }
        if let Some(label) = e.label {
            let len = label.chars().count() as i32;
            // Sit the label above the child's entry row, between the bus and
            // the child (clamped so it never starts left of the bus).
            let lx0 = if left {
                (bx + 1).min(tx - 1 - len)
            } else {
                (bx + 1).max(tx - 1 - len)
            };
            pending.push(PendingLabel {
                text: label,
                x: lx0.max(0),
                y: ty.saturating_sub(1).max(0),
            });
        }
    }

    for label in &pending {
        r.label(label);
    }
}

/// Horizontal analog of [`near_row`].
fn near_col(tx: i32, left: bool) -> i32 {
    if left { tx - 1 } else { tx + 1 }
}

/// Horizontal analog of [`ty_head`].
fn tx_head(tx: i32, left: bool) -> i32 {
    if left { tx + 1 } else { tx - 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders `widget` into a fresh `width`×`height` buffer and returns the
    /// glyphs as one newline-terminated line per row.
    fn lines<W: Widget>(widget: W, width: u16, height: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area(), &mut buf);
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push(buf.get(Position::new(x, y)).unwrap().symbol);
            }
            out.push('\n');
        }
        out
    }

    fn lay_out(g: &MermaidGraph) -> Canvas<'static> {
        let graph = Flow::borrow(g);
        Geometry::place(&graph).raster(&graph, i32::MAX, i32::MAX)
    }

    /// The canvas glyphs as one newline-terminated string per row (test-only,
    /// for layout assertions independent of the buffer blit).
    fn canvas_text(c: &Canvas) -> String {
        let mut s = String::new();
        for y in 0..c.h {
            for x in 0..c.w {
                s.push(c.glyph(x, y));
            }
            s.push('\n');
        }
        s
    }

    #[test]
    fn packed_grid_preserves_all_connector_arms_and_extreme_roles() {
        let mut data = [0];
        let mut grid = Grid::Packed(&mut data);
        assert!(grid.get(0) == (' ', CellRole::Blank));
        for role in [
            CellRole::Cluster,
            CellRole::Edge,
            CellRole::EdgeLabel,
            CellRole::NodeBorder(0),
            CellRole::NodeLabel(0),
            CellRole::NodeBorder(PACKED_NODES - 1),
            CellRole::NodeLabel(PACKED_NODES - 1),
        ] {
            for ch in [' ', '\0', '◀', char::MAX] {
                grid.set(0, ch, role);
                assert!(grid.get(0) == (ch, role));
                assert_eq!(grid.occupied(0..1), role != CellRole::Cluster);
            }
        }
        for bits in 0..80 {
            let role = CellRole::Route(Conn::unpack(bits));
            grid.set(0, ' ', role);
            assert!(grid.get(0).1 == role);
        }
    }

    #[test]
    fn subgraph_identifiers_normalize_without_recursing_on_cycles() {
        let src = "flowchart TD\nsubgraph Outer box\nB[]\nsubgraph Inner box\nA[Task]\nsubgraph Outer box\nend\nend\nend";
        let mut graph = Mermaid::parse(src).unwrap();
        assert_eq!(graph.subgraphs[0].id, "Outer_box");
        assert_eq!(graph.subgraphs[1].parent.as_deref(), Some("Outer_box"));
        assert_eq!(graph.cluster_members("Outer_box"), ["B", "A"]);
        assert_eq!(graph.cluster_members("Inner_box"), ["A", "B"]);
        assert_eq!(
            lines(Mermaid::new(src), 60, 20),
            lines(Mermaid::from_graph(&graph), 60, 20)
        );
        graph.subgraphs[0].parent = Some("Inner_box".to_owned());
        assert!(lines(Mermaid::from_graph(&graph), 100, 60).contains("Task"));
        assert!(graph.cluster_members("missing").is_empty());
    }

    #[test]
    fn clipped_routing_keeps_partial_labels_and_styles() {
        let cases = [
            "A[App] -->|a long label| B[]\nA -.->|retry| C{Stop?}\nB --> B\nB ==> C\nclick B \"x\"\nstyle B fill:ReD",
            "A -->|one| B & C\nB & C -->|two| D\nA ---> D\nC -->|redo| A\nD --> D\nclick A \"next\"",
        ];
        for direction in ["TD", "BT", "LR", "RL"] {
            for body in cases {
                let src = format!("graph {direction}\n{body}");
                let graph = flow::parse(&src).unwrap();
                let geo = Geometry::place(&graph);
                let full = geo.raster(&graph, geo.w, geo.h);
                for (w, h) in [(1, 1), (12, 7), (23, 17), (41, 24)] {
                    let clip = geo.raster(&graph, w, h);
                    for y in 0..clip.h {
                        for x in 0..clip.w {
                            assert_eq!(
                                full.glyph(x, y),
                                clip.glyph(x, y),
                                "{direction} ({x},{y}) {w}x{h}"
                            );
                            let role = |c: &Canvas| c.cells.get((y * c.w + x) as usize).1;
                            assert!(role(&full) == role(&clip));
                        }
                    }
                    let widget = Mermaid::new(src.as_str());
                    let area = Rect::new(12, 3, w as u16, h as u16);
                    for region in widget.link_regions(area) {
                        assert_eq!(
                            widget.link_at(region.rect.position(), area),
                            Some(region.index)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn sparse_cycle_allocates_only_the_visible_grid() {
        use std::fmt::Write;
        let mut source = String::from("graph TD\nRoot --> N0\n");
        for i in 0..256 {
            writeln!(source, "N{i} --> N{}", (i + 1) % 256).unwrap();
        }
        let graph = flow::parse(&source).unwrap();
        let geometry = Geometry::place(&graph);
        assert!(geometry.h > 100_000);
        let c = geometry.raster(&graph, 8, 4);
        assert_eq!((c.w, c.h), (8, 4));
        assert!(canvas_text(&c).contains("Root"));
    }

    #[test]
    fn shorthand_does_not_slice_through_a_multibyte_character() {
        let src = "graph TD\nA:世界\nB[Keep]:::ok\nclassDef ok FILL:DARKGRAY";
        let graph = Mermaid::parse(src).unwrap();
        assert_eq!(graph.nodes.len(), 1);
        assert_eq!(graph.nodes[0].style.fill, css_color("darkgray"));
    }

    // --- parse-level tests -------------------------------------------------

    #[test]
    fn header_sets_direction_and_accepts_flowchart_keyword() {
        assert_eq!(
            Mermaid::parse("graph TD\nA-->B").unwrap().direction,
            Direction::TopDown
        );
        assert_eq!(
            Mermaid::parse("flowchart LR\nA-->B").unwrap().direction,
            Direction::LeftRight
        );
        assert_eq!(
            Mermaid::parse("graph TB\nA-->B").unwrap().direction,
            Direction::TopDown
        );
        // BT/RL are now genuinely their own directions, not aliases.
        assert_eq!(
            Mermaid::parse("graph BT\nA-->B").unwrap().direction,
            Direction::BottomTop
        );
        assert_eq!(
            Mermaid::parse("graph RL\nA-->B").unwrap().direction,
            Direction::RightLeft
        );
    }

    #[test]
    fn missing_or_unrecognised_header_is_an_error() {
        assert_eq!(Mermaid::parse(""), Err(MermaidError::MissingHeader));
        assert_eq!(Mermaid::parse("A --> B"), Err(MermaidError::MissingHeader));
        assert_eq!(
            Mermaid::parse("graphic TD\nA-->B"),
            Err(MermaidError::MissingHeader)
        );
        assert_eq!(
            Mermaid::parse("graph TD\n%% only a comment"),
            Err(MermaidError::EmptyGraph)
        );
    }

    #[test]
    fn node_shapes_parse_from_bracket_style() {
        let g = Mermaid::parse("graph TD\nA[Rect]\nB(Round)\nC{Dec}\nD((Circ))\nE").unwrap();
        let by = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(by("A").shape, Shape::Rectangle);
        assert_eq!(by("A").label, "Rect");
        assert_eq!(by("B").shape, Shape::Round);
        assert_eq!(by("C").shape, Shape::Diamond);
        assert_eq!(by("D").shape, Shape::Circle);
        assert_eq!(by("D").label, "Circ");
        assert_eq!(by("E").shape, Shape::Rectangle);
        assert_eq!(by("E").label, "E");
    }

    #[test]
    fn quoted_label_keeps_spaces_and_brackets() {
        let g = Mermaid::parse("graph TD\nA[\"a, [b] c\"]").unwrap();
        assert_eq!(g.nodes[0].label, "a, [b] c");
    }

    #[test]
    fn edge_kinds_and_inline_label_parse() {
        let g = Mermaid::parse(
            "graph TD\n\
             A --> B\n\
             B --- C\n\
             C -.-> D\n\
             D ==> E\n\
             E -->|yes| F\n\
             F -- no --> G",
        )
        .unwrap();
        let kinds: Vec<_> = g.edges.iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            vec![
                EdgeKind::Arrow,
                EdgeKind::Open,
                EdgeKind::Dotted,
                EdgeKind::Thick,
                EdgeKind::Arrow,
                EdgeKind::Arrow,
            ]
        );
        assert_eq!(g.edges[4].label.as_deref(), Some("yes"));
        assert_eq!(g.edges[5].label.as_deref(), Some("no"));
        assert_eq!(g.nodes.len(), 7);
    }

    #[test]
    fn inline_declaration_on_first_use_then_reference_by_id() {
        let g = Mermaid::parse("graph TD\nA[Start] --> B[Mid]\nB --> C[End]").unwrap();
        assert_eq!(g.nodes.len(), 3);
        let b = g.nodes.iter().find(|n| n.id == "B").unwrap();
        assert_eq!(b.label, "Mid");
        assert_eq!(g.edges.len(), 2);
        assert_eq!(g.edges[1].from, "B");
        assert_eq!(g.edges[1].to, "C");
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let g = Mermaid::parse(
            "graph TD\n\
             %% a full-line comment\n\
             \n\
             A --> B  %% trailing comment\n",
        )
        .unwrap();
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.edges.len(), 1);
    }

    #[test]
    fn malformed_lines_are_skipped_not_panicked() {
        let g = Mermaid::parse(
            "graph TD\n\
             --> B\n\
             ![oops\n\
             {}\n\
             A --> B",
        )
        .unwrap();
        assert_eq!(g.edges.len(), 1);
        assert_eq!(g.edges[0].from, "A");
        assert_eq!(g.edges[0].to, "B");
    }

    #[test]
    fn dash_label_form_keeps_open_vs_arrow_kind() {
        let g = Mermaid::parse("graph TD\nA -- plain --- B\nA -- go --> C").unwrap();
        assert_eq!(g.edges[0].kind, EdgeKind::Open);
        assert_eq!(g.edges[0].label.as_deref(), Some("plain"));
        assert_eq!(g.edges[1].kind, EdgeKind::Arrow);
        assert_eq!(g.edges[1].label.as_deref(), Some("go"));
    }

    // --- chained / `&` shorthand parse tests ------------------------------

    #[test]
    fn chained_edges_on_one_line_parse_to_consecutive_links() {
        let g = Mermaid::parse("graph TD\nA --> B --> C").unwrap();
        assert_eq!(g.nodes.len(), 3);
        assert_eq!(
            g.edges
                .iter()
                .map(|e| (e.from.as_str(), e.to.as_str()))
                .collect::<Vec<_>>(),
            vec![("A", "B"), ("B", "C")]
        );
        let g = Mermaid::parse("graph TD\nA[Start] -->|go| B(Mid) --> C{End}").unwrap();
        assert_eq!(g.edges[0].label.as_deref(), Some("go"));
        assert_eq!(g.edges[1].label, None);
        let mid = g.nodes.iter().find(|n| n.id == "B").unwrap();
        assert_eq!(mid.label, "Mid");
        assert_eq!(mid.shape, Shape::Round);
        assert_eq!(g.edges.last().unwrap().to, "C");
    }

    #[test]
    fn ampersand_shorthand_expands_to_a_cartesian_fan() {
        let g = Mermaid::parse("graph TD\nA & B --> C\nD --> E & F").unwrap();
        let pairs: Vec<_> = g
            .edges
            .iter()
            .map(|e| (e.from.as_str(), e.to.as_str()))
            .collect();
        assert_eq!(pairs, vec![("A", "C"), ("B", "C"), ("D", "E"), ("D", "F")]);
        let g = Mermaid::parse("graph TD\nA & B -->|link| C & D").unwrap();
        assert_eq!(g.edges.len(), 4);
        assert!(g.edges.iter().all(|e| e.label.as_deref() == Some("link")));
        assert_eq!(g.nodes.len(), 4);
    }

    #[test]
    fn arrow_inside_a_quoted_label_is_not_an_operator() {
        let g = Mermaid::parse("graph TD\nA[\"x --> y\"] --> B").unwrap();
        assert_eq!(g.nodes.len(), 2);
        let a = g.nodes.iter().find(|n| n.id == "A").unwrap();
        assert_eq!(a.label, "x --> y");
        assert_eq!(g.edges.len(), 1);
        assert_eq!(
            (g.edges[0].from.as_str(), g.edges[0].to.as_str()),
            ("A", "B")
        );
    }

    #[test]
    fn ampersand_inside_a_label_is_not_a_group_separator() {
        let g = Mermaid::parse("graph TD\nA[\"R & D\"] --> B & C").unwrap();
        let a = g.nodes.iter().find(|n| n.id == "A").unwrap();
        assert_eq!(a.label, "R & D");
        let pairs: Vec<_> = g
            .edges
            .iter()
            .map(|e| (e.from.as_str(), e.to.as_str()))
            .collect();
        assert_eq!(pairs, vec![("A", "B"), ("A", "C")]);
    }

    #[test]
    fn cycle_is_broken_deterministically_without_hanging() {
        let g = Mermaid::parse("graph TD\nA --> B\nB --> A").unwrap();
        let r = Geometry::place(&Flow::borrow(&g)).base_rank;
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|&x| x <= 1));
    }

    // --- subgraph parse + render tests ------------------------------------

    #[test]
    fn subgraph_parses_members_title_and_nesting() {
        let g = Mermaid::parse(
            "graph TD\n\
             subgraph Outer\n\
             A --> B\n\
             subgraph Inner\n\
             C --> D\n\
             end\n\
             end\n\
             B --> C",
        )
        .unwrap();
        assert_eq!(g.subgraphs.len(), 2);
        let outer = g.subgraph("Outer").unwrap();
        assert_eq!(outer.title, "Outer");
        assert_eq!(outer.parent, None);
        // Outer's direct members are A, B, and the nested Inner subgraph.
        assert_eq!(outer.members, vec!["A", "B", "Inner"]);
        let inner = g.subgraph("Inner").unwrap();
        assert_eq!(inner.parent.as_deref(), Some("Outer"));
        assert_eq!(inner.members, vec!["C", "D"]);
        // Recursive flatten: Outer contains every leaf node.
        assert_eq!(g.cluster_members("Outer"), vec!["A", "B", "C", "D"]);
        // The cross-cluster edge B --> C still exists.
        assert!(g.edges.iter().any(|e| e.from == "B" && e.to == "C"));
    }

    #[test]
    fn subgraph_explicit_id_with_shaped_title() {
        let g = Mermaid::parse("graph TD\nsubgraph s1[Pipeline]\nA --> B\nend").unwrap();
        let sg = &g.subgraphs[0];
        assert_eq!(sg.id, "s1");
        assert_eq!(sg.title, "Pipeline");
        assert_eq!(sg.members, vec!["A", "B"]);
    }

    #[test]
    fn subgraph_draws_a_titled_cluster_box_around_members() {
        let g = Mermaid::parse("graph TD\nsubgraph G1\nA --> B\nend").unwrap();
        let txt = canvas_text(&lay_out(&g));
        assert_eq!(
            txt,
            " ┌ G1 ──┐  \n\
             \u{20}│      │  \n\
             \u{20}│ ┌───┐│  \n\
             \u{20}│ │ A ││  \n\
             \u{20}│ └───┘│  \n\
             \u{20}│   │  │  \n\
             \u{20}│   │  │  \n\
             \u{20}│   ▼  │  \n\
             \u{20}│ ┌───┐│  \n\
             \u{20}│ │ B ││  \n\
             \u{20}│ └───┘│  \n\
             \u{20}│      │  \n\
             \u{20}└──────┘  \n"
        );
        assert!(txt.contains("┌ G1 "));
        assert!(txt.contains("│ A │") && txt.contains("│ B │"));
    }

    // --- classDef / class / style tests -----------------------------------

    #[test]
    fn class_def_and_class_directive_resolve_node_style() {
        let g = Mermaid::parse(
            "graph TD\n\
             classDef warn fill:#f00,stroke:#ff0,color:#000\n\
             A --> B\n\
             class A warn",
        )
        .unwrap();
        assert_eq!(g.class_defs.len(), 1);
        let a = g.nodes.iter().find(|n| n.id == "A").unwrap();
        assert_eq!(a.class.as_deref(), Some("warn"));
        // #f00 -> nearest ANSI is LightRed, #ff0 -> LightYellow, #000 -> Black.
        assert_eq!(a.style.fill, Some(Color::LightRed));
        assert_eq!(a.style.stroke, Some(Color::LightYellow));
        assert_eq!(a.style.text, Some(Color::Black));
        // B is untouched.
        let b = g.nodes.iter().find(|n| n.id == "B").unwrap();
        assert_eq!(b.style, NodeStyle::default());
    }

    #[test]
    fn triple_colon_shorthand_and_style_directive() {
        let g = Mermaid::parse(
            "graph TD\n\
             classDef ok fill:#0f0\n\
             A:::ok --> B\n\
             style B fill:#00f,stroke:#fff",
        )
        .unwrap();
        let a = g.nodes.iter().find(|n| n.id == "A").unwrap();
        assert_eq!(a.class.as_deref(), Some("ok"));
        assert_eq!(a.style.fill, Some(Color::LightGreen));
        let b = g.nodes.iter().find(|n| n.id == "B").unwrap();
        assert_eq!(b.style.fill, Some(Color::Blue));
        assert_eq!(b.style.stroke, Some(Color::White));
    }

    #[test]
    fn css_color_maps_deterministically_to_nearest_ansi() {
        assert_eq!(css_color("#000"), Some(Color::Black));
        assert_eq!(css_color("#ffffff"), Some(Color::White));
        assert_eq!(css_color("#ff0000"), Some(Color::LightRed));
        assert_eq!(css_color("red"), Some(Color::LightRed));
        assert_eq!(css_color("navy"), Some(Color::Blue));
        assert_eq!(css_color("not-a-color"), None);
        assert_eq!(css_color("#xyz"), None);
    }

    #[test]
    fn styled_node_paints_its_fill_and_stroke_through_the_blit() {
        let g = Mermaid::parse(
            "graph TD\n\
             classDef hot fill:#f00,color:#000\n\
             A:::hot",
        )
        .unwrap();
        let graph = Flow::borrow(&g);
        let layout = Geometry::place(&graph);
        let mut buf = Buffer::empty(Rect::new(0, 0, 9, 3));
        layout.draw(
            &graph,
            buf.area(),
            &mut buf,
            Style::new(),
            &MermaidTheme::default(),
        );
        // The border carries the node skin's fill bg; the label cell its text
        // fg + fill bg.
        let border = buf.get(Position::new(2, 0)).unwrap();
        assert_eq!(border.symbol, '┌');
        assert_eq!(border.bg, Color::LightRed);
        let label = buf.get(Position::new(4, 1)).unwrap();
        assert_eq!(label.symbol, 'A');
        assert_eq!(label.fg, Color::Black);
        assert_eq!(label.bg, Color::LightRed);
    }

    // --- click / link registry tests --------------------------------------

    #[test]
    fn click_directive_registers_links_in_source_order() {
        let g = Mermaid::parse(
            "graph TD\n\
             A --> B\n\
             click A \"https://a.example\" \"tip\"\n\
             click B href \"https://b.example\"",
        )
        .unwrap();
        assert_eq!(
            g.clicks,
            vec![
                ("A".to_owned(), "https://a.example".to_owned()),
                ("B".to_owned(), "https://b.example".to_owned()),
            ]
        );
        let m = Mermaid::new(
            "graph TD\n\
             A[Start] --> B[Stop]\n\
             click A \"https://a.example\"\n\
             click B href \"https://b.example\"",
        );
        let links = m.links();
        assert_eq!(
            links,
            vec![
                Link::new("Start", "https://a.example"),
                Link::new("Stop", "https://b.example"),
            ]
        );
        // The activation shape mirrors Markdown's.
        let ev = links[1].activate(1);
        assert_eq!(ev.index, 1);
        assert_eq!(ev.href, "https://b.example");
    }

    #[test]
    fn link_at_hit_tests_a_clicked_node_box_and_misses_elsewhere() {
        let src = "graph TD\nA[Start] --> B[Stop]\nclick A \"u1\"\nclick B \"u2\"";
        let m = Mermaid::new(src);
        let area = Rect::new(0, 0, 24, 11);
        let regions = m.link_regions(area);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].index, 0);
        assert_eq!(regions[1].index, 1);
        // A point inside A's box hits index 0; inside B's box hits index 1.
        let a_rect = regions[0].rect;
        let inside_a = Position::new(a_rect.x + 1, a_rect.y + 1);
        assert_eq!(m.link_at(inside_a, area), Some(0));
        let b_rect = regions[1].rect;
        let inside_b = Position::new(b_rect.x + 1, b_rect.y + 1);
        assert_eq!(m.link_at(inside_b, area), Some(1));
        // The gap between the boxes is not a link.
        assert_eq!(m.link_at(Position::new(0, 0), area), None);
        // No clicks at all → no regions, no panic.
        assert!(
            Mermaid::new("graph TD\nA --> B")
                .link_regions(area)
                .is_empty()
        );
        assert_eq!(
            Mermaid::new("graph TD\nA --> B").link_at(Position::new(1, 1), area),
            None
        );
    }

    #[test]
    fn link_activation_at_resolves_a_clicked_node_to_its_href() {
        let src = "graph TD\nA[Start] --> B[Stop]\nclick A \"u1\"\nclick B \"u2\"";
        let m = Mermaid::new(src);
        let area = Rect::new(0, 0, 24, 11);
        let regions = m.link_regions(area);
        let inside_a = Position::new(regions[0].rect.x + 1, regions[0].rect.y + 1);
        let inside_b = Position::new(regions[1].rect.x + 1, regions[1].rect.y + 1);

        assert_eq!(
            m.link_activation_at(inside_a, area),
            Some(m.links()[0].activate(0))
        );
        assert_eq!(
            m.link_activation_at(inside_b, area),
            Some(m.links()[1].activate(1))
        );
        assert_eq!(m.link_activation_at(Position::new(0, 0), area), None);
        // No-desync: href tracks the resolved index.
        if let Some(act) = m.link_activation_at(inside_b, area) {
            assert_eq!(act.href, m.links()[act.index].href);
            assert_eq!(act.index, 1);
        }
    }

    #[test]
    fn link_regions_through_a_block_are_in_screen_coords() {
        let m = Mermaid::new("graph TD\nA[X]\nclick A \"u\"").block(Block::bordered());
        let area = Rect::new(0, 0, 12, 7);
        let regions = m.link_regions(area);
        assert_eq!(regions.len(), 1);
        // The region sits strictly inside the border frame.
        let r = regions[0].rect;
        assert!(r.x >= 1 && r.y >= 1);
        assert!(r.right() < area.right() && r.bottom() < area.bottom());
        // A click on the frame is not the node.
        assert_eq!(m.link_at(Position::new(0, 0), area), None);
    }

    // --- render snapshot tests --------------------------------------------

    #[test]
    fn two_node_top_down_renders_boxes_and_a_down_arrow() {
        let out = lines(Mermaid::new("graph TD\nA --> B"), 9, 9);
        assert_eq!(
            out,
            "  ┌───┐  \n\
             \u{20}\u{20}│ A │  \n\
             \u{20}\u{20}└───┘  \n\
             \u{20}\u{20}\u{20}\u{20}│    \n\
             \u{20}\u{20}\u{20}\u{20}│    \n\
             \u{20}\u{20}\u{20}\u{20}▼    \n\
             \u{20}\u{20}┌───┐  \n\
             \u{20}\u{20}│ B │  \n\
             \u{20}\u{20}└───┘  \n"
        );
    }

    #[test]
    fn branch_graph_lays_children_side_by_side() {
        let g = Mermaid::parse("graph TD\nA --> B\nA --> C").unwrap();
        let layout = lay_out(&g);
        let txt = canvas_text(&layout);
        assert!(txt.contains("│ B │") && txt.contains("│ C │"));
        assert!(txt.lines().next().unwrap().contains("┌───┐"));
        assert_eq!(txt.matches('▼').count(), 2);
    }

    #[test]
    fn left_right_direction_uses_columns_and_a_right_arrow() {
        let out = lines(Mermaid::new("graph LR\nA --> B"), 18, 5);
        assert!(out.contains('▶'));
        let row: &str = out.lines().nth(2).unwrap();
        let a = row.find('A').unwrap();
        let b = row.find('B').unwrap();
        assert!(a < b, "A column must be left of B column: {row:?}");
    }

    #[test]
    fn edge_label_is_drawn_on_the_connector() {
        let out = lines(Mermaid::new("graph TD\nA -->|yes| B"), 12, 9);
        assert!(out.contains("yes"), "edge label missing:\n{out}");
    }

    #[test]
    fn diamond_node_gets_a_decision_marker() {
        let out = lines(Mermaid::new("graph TD\nA{Go?}"), 14, 3);
        assert!(out.contains("◇ Go?"), "diamond marker missing:\n{out}");
    }

    #[test]
    fn malformed_source_renders_a_placeholder_not_a_panic() {
        let out = lines(Mermaid::new("not mermaid at all"), 32, 1);
        assert_eq!(out, "[mermaid: missing graph header] \n");
        let out = lines(Mermaid::new("graph TD\n%% nothing"), 24, 1);
        assert_eq!(out, "[mermaid: empty graph]  \n");
    }

    #[test]
    fn block_frames_the_diagram_in_the_inner_area() {
        let out = lines(
            Mermaid::new("graph TD\nA --> B").block(Block::bordered()),
            11,
            11,
        );
        assert!(out.starts_with("┌─────────┐\n"));
        assert!(out.ends_with("└─────────┘\n"));
        assert!(out.contains("│ A │"));
    }

    #[test]
    fn zero_area_and_tiny_area_are_no_ops() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 3));
        Mermaid::new("graph TD\nA --> B").render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
        let out = lines(
            Mermaid::new("graph TD\nA --> B").block(Block::bordered()),
            2,
            2,
        );
        assert_eq!(out, "┌┐\n└┘\n");
    }

    #[test]
    fn fan_out_labels_render_separately_not_overprinted() {
        let g = Mermaid::parse("graph TD\nA{Go?}\nA -->|yes| B\nA -->|no| C").unwrap();
        let txt = canvas_text(&lay_out(&g));
        assert_eq!(
            txt,
            "  ┌───────┐       \n\
             \u{20}\u{20}│ ◇ Go? │       \n\
             \u{20}\u{20}└───────┘       \n\
             \u{20}\u{20}┌───┴───┐       \n\
             \u{20}\u{20}│yes    │no     \n\
             \u{20}\u{20}▼       ▼       \n\
             ┌───┐   ┌───┐     \n\
             │ B │   │ C │     \n\
             └───┘   └───┘     \n"
        );
        assert!(txt.contains("│yes "));
        assert!(txt.contains("│no "));
        assert!(!txt.contains("nos"));
        assert!(txt.contains("┌───┴───┐"));
        assert_eq!(txt.matches('▼').count(), 2);
    }

    #[test]
    fn fan_in_converges_with_a_tee_not_an_overwrite() {
        let g = Mermaid::parse("graph TD\nA --> C\nB --> C").unwrap();
        let txt = canvas_text(&lay_out(&g));
        assert!(txt.contains("└───┬───┘"), "fan-in tee missing:\n{txt}");
        assert_eq!(txt.matches('▼').count(), 1);
    }

    #[test]
    fn left_right_fan_out_labels_render_separately() {
        let g = Mermaid::parse("graph LR\nA -->|hot| B\nA -->|cold| C").unwrap();
        let txt = canvas_text(&lay_out(&g));
        assert_eq!(
            txt,
            "       hot ┌───┐      \n\
             \u{20}\u{20}\u{20}\u{20}\u{20}┌────▶│ B │      \n\
             \u{20}\u{20}\u{20}\u{20}\u{20}│     └───┘      \n\
             ┌───┐│                \n\
             │ A │┤                \n\
             └───┘│                \n\
             \u{20}\u{20}\u{20}\u{20}\u{20}│cold ┌───┐      \n\
             \u{20}\u{20}\u{20}\u{20}\u{20}└────▶│ C │      \n\
             \u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}└───┘      \n"
        );
        assert!(txt.contains("hot") && txt.contains("cold"));
        assert_eq!(txt.matches('▶').count(), 2);
    }

    #[test]
    fn chained_edges_render_as_a_three_box_column() {
        let out = lines(Mermaid::new("graph TD\nA --> B --> C"), 9, 15);
        assert!(out.contains("│ A │"));
        assert!(out.contains("│ B │"));
        assert!(out.contains("│ C │"));
        assert_eq!(out.matches('▼').count(), 2);
    }

    // --- BT / RL true-flip tests ------------------------------------------

    #[test]
    fn bottom_top_inverts_the_axis_with_an_up_arrow() {
        // `A --> B` in BT: A (the root) sits at the BOTTOM, B above it, with
        // the arrowhead pointing UP into B.
        let g = Mermaid::parse("graph BT\nA --> B").unwrap();
        let txt = canvas_text(&lay_out(&g));
        let a_row = txt.lines().position(|l| l.contains("│ A │")).unwrap();
        let b_row = txt.lines().position(|l| l.contains("│ B │")).unwrap();
        assert!(a_row > b_row, "BT: root A must be below B:\n{txt}");
        assert!(txt.contains('▲'), "BT must use an up arrowhead:\n{txt}");
        assert!(!txt.contains('▼'));
    }

    #[test]
    fn right_left_inverts_the_axis_with_a_left_arrow() {
        // `A --> B` in RL: A on the RIGHT, B on the LEFT, arrowhead `◀`.
        let g = Mermaid::parse("graph RL\nA --> B").unwrap();
        let txt = canvas_text(&lay_out(&g));
        let row = txt
            .lines()
            .find(|l| l.contains('A') && l.contains('B'))
            .unwrap();
        let a = row.find('A').unwrap();
        let b = row.find('B').unwrap();
        assert!(a > b, "RL: root A must be right of B: {row:?}");
        assert!(txt.contains('◀'), "RL must use a left arrowhead:\n{txt}");
        assert!(!txt.contains('▶'));
    }

    // --- routed back-edge / self-loop tests -------------------------------

    #[test]
    fn back_edge_is_a_routed_return_path_not_a_stub() {
        // B --> A is a back-edge: it must route as a real orthogonal path
        // with a proper arrowhead back into A, never the old `↺` stub.
        let g = Mermaid::parse("graph TD\nA --> B\nB --> A").unwrap();
        let txt = canvas_text(&lay_out(&g));
        assert!(!txt.contains('↺'), "no stub glyph allowed:\n{txt}");
        // The forward edge keeps its ▼ head; the return path adds a ◀ head
        // into A's side and routes through corners.
        assert!(txt.contains('▼'), "forward head missing:\n{txt}");
        assert!(txt.contains('◀'), "return arrowhead missing:\n{txt}");
        // A routed path bends — at least one corner glyph is present.
        assert!(
            txt.contains('┐') || txt.contains('┘') || txt.contains('└') || txt.contains('┌'),
            "return path must bend orthogonally:\n{txt}"
        );
    }

    #[test]
    fn self_loop_is_a_small_routed_loop_not_a_stub() {
        let g = Mermaid::parse("graph TD\nA --> A").unwrap();
        let txt = canvas_text(&lay_out(&g));
        assert!(!txt.contains('↺'), "no stub glyph allowed:\n{txt}");
        // A real loop: corners around the node and an arrowhead back in.
        assert!(txt.contains('◀'), "self-loop arrowhead missing:\n{txt}");
        assert!(
            txt.contains('┐') && txt.contains('┘'),
            "self-loop must form a routed rectangle:\n{txt}"
        );
    }

    // --- skip-rank routing test -------------------------------------------

    #[test]
    fn skip_rank_edge_routes_around_the_intervening_box() {
        // A --> B --> C plus A --> C: the A→C edge spans two ranks and must
        // jog into a free channel instead of dropping through B's box.
        let g = Mermaid::parse("graph TD\nA --> B\nB --> C\nA --> C").unwrap();
        let layout = lay_out(&g);
        let txt = canvas_text(&layout);
        // Locate B's box and assert no edge glyph is painted inside it.
        let bi = g.index_of("B").unwrap();
        let bb = Geometry::place(&Flow::borrow(&g)).boxes[bi];
        for y in (bb.y + 1)..(bb.y + bb.h - 1) {
            for x in (bb.x + 1)..(bb.x + bb.w - 1) {
                let ch = layout.glyph(x, y);
                assert!(
                    ch == ' ' || ch == 'B',
                    "skip edge passed through B at ({x},{y})={ch:?}:\n{txt}"
                );
            }
        }
        // C still receives both incoming edges (a ┬ fan-in) and one head.
        assert!(txt.contains('▼'));
    }

    // --- label-cell sharing test ------------------------------------------

    #[test]
    fn two_children_in_one_column_get_distinct_label_cells() {
        // A skip layout that previously could land two labels in one cell:
        // every label cell must be unique.
        let g = Mermaid::parse("graph TD\nA -->|one| B\nB --> C\nA -->|two| C").unwrap();
        let layout = lay_out(&g);
        let c = &layout;
        // Collect the cells of every edge-label glyph and assert the labels
        // `one` and `two` are both fully present and never share a cell.
        let txt = canvas_text(&layout);
        assert!(txt.contains("one"), "label `one` missing:\n{txt}");
        assert!(txt.contains("two"), "label `two` missing:\n{txt}");
        // The two labels occupy different rows (deterministic de-conflict),
        // so neither overwrote the other into a fused string.
        let row_one =
            (0..c.h).find(|&y| (0..c.w).any(|x| c.glyph(x, y) == 'o' && c.glyph(x + 1, y) == 'n'));
        let row_two =
            (0..c.h).find(|&y| (0..c.w).any(|x| c.glyph(x, y) == 't' && c.glyph(x + 1, y) == 'w'));
        assert!(row_one.is_some() && row_two.is_some());
        assert_ne!(
            row_one, row_two,
            "the two labels must not share a row/cell:\n{txt}"
        );
    }

    // --- combined smoke test ----------------------------------------------

    #[test]
    fn subgraph_with_classdef_and_click_renders_without_panic() {
        let src = "graph TD\n\
                   classDef hot fill:#f00\n\
                   subgraph Pipe[Pipeline]\n\
                   A[Start]:::hot --> B[Stop]\n\
                   end\n\
                   click A \"https://example\"";
        let out = lines(Mermaid::new(src).block(Block::bordered()), 30, 16);
        assert!(out.contains("Pipeline"), "cluster title missing:\n{out}");
        assert!(out.contains("Start") && out.contains("Stop"));
        let m = Mermaid::new(src);
        assert_eq!(m.links(), vec![Link::new("Start", "https://example")]);
    }

    #[test]
    fn from_graph_renders_byte_identical_to_parsing_the_source() {
        // MM-1/2 gate (the PG-2/CM-3 exactness discipline): rendering a
        // pre-parsed graph must be cell-for-cell identical (symbol *and*
        // style) to `Mermaid::new(src)` whose `src` parses to that graph —
        // the whole correctness contract of the caller-owned parse cache.
        // Covered plain, framed (`.block`), and styled, since the cache
        // path runs after the same block/inner/`set_style`.
        let src = "graph TD\n  A[Start] --> B[Decide]\n  B -->|yes| C[Ship]\n  \
                   B -->|no| D[Fix]\n  D --> B\n  C --> E[Done]";
        let graph = Mermaid::parse(src).expect("fixture parses");
        for (w, h) in [(40u16, 18u16), (24, 10), (60, 24)] {
            let area = Rect::new(0, 0, w, h);

            let mut from_src = Buffer::empty(area);
            Mermaid::new(src).render(area, &mut from_src);
            let mut from_cache = Buffer::empty(area);
            Mermaid::from_graph(&graph).render(area, &mut from_cache);
            assert_eq!(
                from_src.cells(),
                from_cache.cells(),
                "from_graph diverged from new(src) at {w}x{h}"
            );

            // …and through the builder chain (block + style), exactly the
            // kitchen-sink rich_text call shape.
            let sty = Style::new().fg(Color::Cyan);
            let mut b_src = Buffer::empty(area);
            Mermaid::new(src)
                .style(sty)
                .block(Block::bordered())
                .render(area, &mut b_src);
            let mut b_cache = Buffer::empty(area);
            Mermaid::from_graph(&graph)
                .style(sty)
                .block(Block::bordered())
                .render(area, &mut b_cache);
            assert_eq!(
                b_src.cells(),
                b_cache.cells(),
                "from_graph+block+style diverged from new at {w}x{h}"
            );
        }
    }
}
