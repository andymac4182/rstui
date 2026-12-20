//! [`Sankey`] — a left→right flow diagram: nodes are vertical bars whose height
//! is proportional to their throughput and links are proportional connector
//! bands between them, the dashboard primitive for "where does the volume go"
//! (a request funnel, an energy/spend breakdown, an ETL pipeline, a conversion
//! path).
//!
//! # A pure projection, like every other widget
//!
//! `Sankey` owns no state. It is a slice of caller-built [`SankeyNode`]s (a
//! label [`Line`] and a column) and a slice of [`SankeyLink`]s (`from`/`to`
//! node indices and a `u64` value); the reducer decides *what* the graph is and
//! the widget only projects it. That keeps it deterministically
//! headless-testable and composes with the Elm `view(&self)` model exactly like
//! [`BarChart`](crate::BarChart) and [`List`](crate::List).
//!
//! # The layout, then a reused plotting surface for the links
//!
//! Nodes are grouped into columns; a column's bars are stacked top to bottom
//! with even gaps, each bar's height the node's **throughput** (the larger of
//! its inbound and outbound flow) scaled against the busiest column so the
//! whole diagram fits. Columns are placed at evenly spaced x positions across
//! the content width — pure integer geometry, the [`Grid`](crate::Grid) tiling
//! discipline. The link bands are *not* a second renderer: a band is a fan of
//! straight segments, so the widget **composes [`Canvas`] +
//! [`CanvasLine`]** over the inner area (Bresenham,
//! gap-free at any slope, already total over non-finite/out-of-bounds), exactly
//! the reuse [`DescriptionList`](crate::DescriptionList) makes of
//! [`Paragraph`](crate::Paragraph).
//!
//! # Total, never a panic
//!
//! Per the [`Gauge`](crate::Gauge) rule a pure projection is *total*: an empty
//! node/link list, a link whose `from`/`to` is out of range (skipped), a link
//! that does not flow strictly left→right (a same-column or backward link —
//! its band is skipped, the bars stay), a single column, an all-zero series (no
//! divide-by-zero — every bar is the floor height), and an area too small for
//! the columns are all safe clips/no-ops — never a panic. An optional framing
//! [`Block`] follows the container-widget convention; deterministic geometry is
//! chosen over visual perfection (curved ribbons, crossing minimisation are
//! deliberately deferred additives).

use rstui_core::{Buffer, Color, Line, Position, Rect, Style, Widget};

use crate::canvas::{Canvas, CanvasLine, Context};
use crate::{bar_fill, block::Block, scratch::Scratch};

/// One node of a [`Sankey`]: a label [`Line`] and the 0-based column it sits
/// in.
///
/// Build the label from anything a [`Line`] is built from (`&str`, `String`,
/// [`Span`](rstui_core::Span), [`Line`], `Vec<Span>`); style it through the
/// [`Line`] it wraps. The node's *height* is derived from the links, not stored
/// here — the reducer owns the flow, the widget only projects it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SankeyNode<'a> {
    /// The clipped caption stamped beside the node bar.
    label: Line<'a>,
    /// The 0-based column this node is stacked in (left to right).
    column: u16,
}

impl<'a> SankeyNode<'a> {
    /// A node in `column` (0-based, left to right) captioned `label` (anything
    /// convertible to a [`Line`]).
    pub fn new(column: u16, label: impl Into<Line<'a>>) -> Self {
        Self {
            label: label.into(),
            column,
        }
    }
}

/// One directed flow of a [`Sankey`]: a `value` flowing from node
/// [`from`](Self::from) to node [`to`](Self::to) (both indices into the
/// [`Sankey::new`] node slice).
///
/// An index outside the node slice makes the link a safe no-op (the totality
/// rule) — the reducer can rebuild the node list freely without first pruning
/// every link.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SankeyLink {
    /// Source node index (into the [`Sankey::new`] node slice).
    pub from: usize,
    /// Target node index (into the [`Sankey::new`] node slice).
    pub to: usize,
    /// The flow magnitude, scaled into a proportional connector band.
    pub value: u64,
}

impl SankeyLink {
    /// A link carrying `value` from node `from` to node `to`.
    #[must_use]
    pub fn new(from: usize, to: usize, value: u64) -> Self {
        Self { from, to, value }
    }
}

/// A left→right flow diagram of caller-built [`SankeyNode`]s and
/// [`SankeyLink`]s with an optional framing [`Block`].
///
/// Nodes are stacked per column with heights proportional to their throughput;
/// links are drawn as straight proportional connector bands (a reused
/// [`Canvas`] + [`CanvasLine`]). Styling is a
/// base [`Style`] (filling the content) with a [`node_style`](Self::node_style)
/// for the bars, a [`link_style`](Self::link_style) for the connectors, and a
/// [`label_style`](Self::label_style) beneath each label's own
/// [`Line`]/[`Span`](rstui_core::Span) styles.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Rect, Widget};
/// use rstui_widgets::{Sankey, SankeyLink, SankeyNode};
///
/// let nodes = [SankeyNode::new(0, "in"), SankeyNode::new(1, "out")];
/// let links = [SankeyLink::new(0, 1, 10)];
/// let mut buf = Buffer::empty(Rect::new(0, 0, 12, 4));
/// Sankey::new(&nodes, &links).render(buf.area(), &mut buf);
/// // Two columns, a connector band between them — no panic, deterministic.
/// ```
#[derive(Debug, Clone)]
pub struct Sankey<'a> {
    nodes: &'a [SankeyNode<'a>],
    links: &'a [SankeyLink],
    node_width: u16,
    block: Option<Block<'a>>,
    style: Style,
    node_style: Style,
    link_style: Style,
    label_style: Style,
}

impl<'a> Sankey<'a> {
    /// A diagram of borrowed `nodes` and `links`, with 1-wide node bars and no
    /// frame.
    #[must_use]
    pub fn new(nodes: &'a [SankeyNode<'a>], links: &'a [SankeyLink]) -> Self {
        Self {
            nodes,
            links,
            node_width: 1,
            block: None,
            style: Style::default(),
            node_style: Style::default(),
            link_style: Style::default(),
            label_style: Style::default(),
        }
    }

    /// Sets the width of each node bar in cells (default `1`). Clamped to at
    /// least `1` at render time.
    #[must_use]
    pub fn node_width(mut self, node_width: u16) -> Self {
        self.node_width = node_width;
        self
    }

    /// Frames the diagram in `block`; it renders into [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`]; it also fills the content area so a background
    /// covers the whole pane.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Sets the [`Style`] the node bars are drawn with, over the base.
    #[must_use]
    pub fn node_style(mut self, style: Style) -> Self {
        self.node_style = style;
        self
    }

    /// Sets the [`Style`] the connector bands are drawn with, over the base.
    #[must_use]
    pub fn link_style(mut self, style: Style) -> Self {
        self.link_style = style;
        self
    }

    /// Sets the base [`Style`] for labels, beneath each label's own
    /// [`Line`]/[`Span`](rstui_core::Span) styles.
    #[must_use]
    pub fn label_style(mut self, style: Style) -> Self {
        self.label_style = style;
        self
    }
}

#[derive(Clone, Copy, Default)]
struct NodeLayout {
    incoming: u128,
    outgoing: u128,
    bar: Rect,
}

impl NodeLayout {
    fn throughput(&self) -> u128 {
        self.incoming.max(self.outgoing)
    }

    fn caption(&self, inner: Rect, label: &Line<'_>) -> Rect {
        let width = label.width().min(usize::from(inner.width)) as u16;
        let bar = self.bar;
        if bar.right() < inner.right() {
            Rect::new(
                bar.right(),
                bar.y,
                width.min(inner.right() - bar.right()),
                1,
            )
        } else {
            let width = width.min(bar.x - inner.x);
            Rect::new(bar.x - width, bar.y, width, 1)
        }
    }
}

impl Sankey<'_> {
    // Group only populated columns. Stable input order inside each column
    // is encoded in the key so no extra sorting buffer is needed. A large
    // gap in the column numbers only affects x coordinates.
    fn layout(&self, inner: Rect) -> Scratch<NodeLayout> {
        let mut rows = Scratch::filled(NodeLayout::default(), self.nodes.len());
        for link in self.links {
            if link.from < rows.len() && link.to < rows.len() {
                rows[link.from].outgoing += u128::from(link.value);
                rows[link.to].incoming += u128::from(link.value);
            }
        }
        let mut order: Scratch<usize> = (0..rows.len()).collect();
        order.sort_unstable_by_key(|&i| (self.nodes[i].column, i));
        let columns = || order.chunk_by(|&a, &b| self.nodes[a].column == self.nodes[b].column);
        let mut busiest = 1u128;
        let mut max_count = 1usize;
        for group in columns() {
            max_count = max_count.max(group.len());
            busiest = busiest.max(group.iter().map(|&i| rows[i].throughput()).sum());
        }
        let gaps = (max_count - 1).min(usize::from(inner.height)) as u16;
        let span = inner.height.saturating_sub(gaps).max(1);
        let width = self.node_width.max(1).min(inner.width);
        let last = order
            .last()
            .map_or(1, |&i| u64::from(self.nodes[i].column).max(1));
        for group in columns() {
            let col = u64::from(self.nodes[group[0]].column);
            let x = inner.x + ((col * u64::from(inner.width - width) + last / 2) / last) as u16;
            let mut y = inner.y;
            for &i in group {
                if y >= inner.bottom() {
                    break;
                }
                let rows_high =
                    crate::chart_math::share(rows[i].throughput(), busiest, u64::from(span)) as u16;
                let h = rows_high.max(1).min(inner.bottom() - y);
                rows[i].bar = Rect::new(x, y, width, h);
                y = (y + h).saturating_add(1);
            }
        }
        rows
    }

    /// Return the input node under the pointer, including its caption.
    /// Labels are drawn above bars. A connector alone has no target.
    #[must_use]
    pub fn hit_test(&self, area: Rect, point: Position) -> Option<usize> {
        let inner = crate::chart_math::inner(area, self.block.as_ref());
        if !inner.contains(point) {
            return None;
        }
        let rows = self.layout(inner);
        let mut bar = None;
        for (i, row) in rows.iter().enumerate().rev() {
            if row.bar.is_empty() {
                continue;
            }
            if row.bar.y == point.y && row.caption(inner, &self.nodes[i].label).contains(point) {
                return Some(i);
            }
            if bar.is_none() && row.bar.contains(point) {
                bar = Some(i);
            }
        }
        bar
    }

    fn draw_links(&self, rows: &[NodeLayout], inner: Rect, buf: &mut Buffer) {
        if self.links.is_empty() {
            return;
        }
        let links = self.links;
        let band_color = self.link_style.fg.unwrap_or(Color::DarkGray);
        let mut used = Scratch::filled((0u16, 0u16), rows.len());
        let w = inner.width;
        let h = inner.height;
        let canvas = Canvas::default()
            .x_bounds([0.0, f64::from(w)])
            .y_bounds([0.0, f64::from(h)])
            .single_ink(band_color)
            .paint(move |ctx: &mut Context| {
                for link in links {
                    let (Some(src), Some(dst)) = (rows.get(link.from), rows.get(link.to)) else {
                        continue;
                    };
                    let (s, d) = (src.bar, dst.bar);
                    if link.value == 0 || s.is_empty() || d.is_empty() || s.right() > d.x {
                        continue;
                    }
                    let height = |node: &NodeLayout| {
                        let scaled = u128::from(link.value) * u128::from(node.bar.height)
                            / node.throughput();
                        (scaled as u16).max(1)
                    };
                    let band_s = height(src);
                    let band_d = height(dst);
                    let s_off = used[link.from].0;
                    let d_off = used[link.to].1;
                    used[link.from].0 = s_off.saturating_add(band_s);
                    used[link.to].1 = d_off.saturating_add(band_d);
                    // Very small shares still get one row. Clamp their last
                    // shared pixel to the node, even with heavy fan-out.
                    let to_cy = |bar: Rect, offset: u16, step: u16, size: u16| {
                        let row = offset
                            .saturating_add(step.min(size - 1))
                            .min(bar.height - 1);
                        f64::from(inner.bottom() - (bar.y + row))
                    };
                    let sx = f64::from(s.right() - inner.x);
                    let dx = f64::from(d.x - inner.x);
                    for k in 0..band_s.max(band_d) {
                        ctx.draw(&CanvasLine {
                            x1: sx,
                            y1: to_cy(s, s_off, k, band_s),
                            x2: dx,
                            y2: to_cy(d, d_off, k, band_d),
                            color: band_color,
                        });
                    }
                }
            });
        canvas.render(inner, buf);
    }
}

impl Widget for Sankey<'_> {
    fn render(mut self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let inner = crate::chart_math::inner(area, self.block.as_ref());
        if let Some(block) = self.block.take() {
            block.render(area, buf);
        }
        if inner.intersection(buf.area()).is_empty() {
            return;
        }
        buf.set_style(inner, self.style);
        if self.nodes.is_empty() {
            return;
        }
        let rows = self.layout(inner);
        self.draw_links(&rows, inner, buf);
        let bar_style = self.style.patch(self.node_style);
        for row in rows.iter().filter(|row| !row.bar.is_empty()) {
            buf.paint_region(row.bar, '█', bar_style);
        }
        let label_style = self.style.patch(self.label_style);
        for (row, node) in rows.iter().zip(self.nodes) {
            if row.bar.is_empty() {
                continue;
            }
            let label = row.caption(inner, &node.label);
            bar_fill::label(
                buf,
                &node.label,
                label_style,
                label.x,
                label.y,
                label.right(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Modifier, Span};

    /// Renders `widget` into a fresh `width`×`height` buffer and returns the
    /// glyphs as one newline-terminated line per row (the bar_chart helper).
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

    #[test]
    fn two_nodes_one_link_place_two_columns_with_a_connector() {
        let nodes = [SankeyNode::new(0, "a"), SankeyNode::new(1, "b")];
        let links = [SankeyLink::new(0, 1, 10)];
        let out = lines(Sankey::new(&nodes, &links), 12, 5);
        // The left bar is at x=0, the right bar at the right edge; both rise
        // the full height (single node per column), with a connector between.
        assert_eq!(buf_char(&out, 0, 0), '█'); // left bar top
        assert_eq!(buf_char(&out, 0, 4), '█'); // left bar bottom (full height)
        assert_eq!(buf_char(&out, 11, 0), '█'); // right bar at the right edge
        // A label sits beside each bar.
        assert_eq!(buf_char(&out, 1, 0), 'a');
    }

    /// The glyph at `(x, y)` of a `lines()` snapshot.
    fn buf_char(s: &str, x: usize, y: usize) -> char {
        s.lines().nth(y).unwrap().chars().nth(x).unwrap()
    }

    #[test]
    fn a_link_with_an_out_of_range_index_is_skipped_not_a_panic() {
        let nodes = [SankeyNode::new(0, "a")];
        // `to = 9` is past the single node — the link is a no-op.
        let links = [SankeyLink::new(0, 9, 5), SankeyLink::new(7, 0, 3)];
        let out = lines(Sankey::new(&nodes, &links), 8, 3);
        // A dangling link must not contribute flow to the valid endpoint.
        assert_eq!(out, lines(Sankey::new(&nodes, &[]), 8, 3));
        assert_eq!(buf_char(&out, 0, 0), '█');
        assert_eq!(buf_char(&out, 0, 2), ' ');
    }

    #[test]
    fn a_single_column_stacks_its_nodes_and_skips_the_same_column_band() {
        let nodes = [SankeyNode::new(0, "x"), SankeyNode::new(0, "y")];
        // A same-column link has no left→right ribbon, so its band is skipped
        // (the bars/labels stay) — the gap row reads as blank.
        let links = [SankeyLink::new(0, 1, 4)];
        // 5 tall, 2 nodes, equal throughput (4 each), 1-row gap → 2 rows each.
        let out = lines(Sankey::new(&nodes, &links), 6, 5);
        assert_eq!(buf_char(&out, 0, 0), '█'); // node x row 0
        assert_eq!(buf_char(&out, 0, 1), '█'); // node x row 1
        assert_eq!(buf_char(&out, 0, 2), ' '); // the gap row, no band drawn
        assert_eq!(buf_char(&out, 0, 3), '█'); // node y
        assert_eq!(buf_char(&out, 0, 4), '█'); // node y row 1
    }

    #[test]
    fn an_all_zero_series_floors_every_bar_without_a_divide_by_zero() {
        let nodes = [SankeyNode::new(0, "a"), SankeyNode::new(1, "b")];
        let links = [SankeyLink::new(0, 1, 0)];
        // Zero flow everywhere: busiest floors at 1, every bar is the 1-row
        // floor, the zero-value link is skipped — no panic, no div0.
        let out = lines(Sankey::new(&nodes, &links), 10, 3);
        assert_eq!(buf_char(&out, 0, 0), '█');
        assert_eq!(buf_char(&out, 9, 0), '█');
    }

    #[test]
    fn empty_nodes_just_fill_the_area() {
        let nodes: [SankeyNode; 0] = [];
        let links: [SankeyLink; 0] = [];
        assert_eq!(lines(Sankey::new(&nodes, &links), 4, 2), "    \n    \n");
    }

    #[test]
    fn empty_nodes_with_a_block_still_render_the_block() {
        let nodes: [SankeyNode; 0] = [];
        let links: [SankeyLink; 0] = [];
        let s = Sankey::new(&nodes, &links).block(Block::bordered());
        assert_eq!(lines(s, 3, 3), "┌─┐\n│ │\n└─┘\n");
    }

    #[test]
    fn a_block_frames_the_diagram_in_the_inner_area() {
        let nodes = [SankeyNode::new(0, "")];
        let links: [SankeyLink; 0] = [];
        let s = Sankey::new(&nodes, &links).block(Block::bordered());
        // inner is 1x1 → one full-block node bar in the centre.
        assert_eq!(lines(s, 3, 3), "┌─┐\n│█│\n└─┘\n");
    }

    #[test]
    fn node_width_thickens_each_bar() {
        let nodes = [SankeyNode::new(0, "")];
        let links: [SankeyLink; 0] = [];
        let s = Sankey::new(&nodes, &links).node_width(2);
        assert_eq!(lines(s, 2, 1), "██\n");
    }

    #[test]
    fn style_cascades_base_then_node_and_label_styles() {
        let nodes = [SankeyNode::new(
            0,
            Line::from(Span::styled("L", Style::new().fg(Color::Red))),
        )];
        let links: [SankeyLink; 0] = [];
        let s = Sankey::new(&nodes, &links)
            .style(Style::new().bg(Color::Blue))
            .node_style(Style::new().fg(Color::Green))
            .label_style(Style::new().add_modifier(Modifier::BOLD));
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        s.render(buf.area(), &mut buf);

        let bar = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(bar.symbol, '█');
        assert_eq!(bar.fg, Color::Green); // node_style fg
        assert_eq!(bar.bg, Color::Blue); // base fill cascades

        let lab = buf.get(Position::new(1, 0)).unwrap();
        assert_eq!(lab.symbol, 'L');
        assert_eq!(lab.fg, Color::Red); // span fg wins
        assert!(lab.modifier.contains(Modifier::BOLD)); // label_style cascades
        assert_eq!(lab.bg, Color::Blue);
    }

    #[test]
    fn a_tiny_area_clips_without_a_panic() {
        let nodes = [SankeyNode::new(0, "a"), SankeyNode::new(1, "b")];
        let links = [SankeyLink::new(0, 1, 7)];
        // 1x1: a single cell, the first column's bar wins it, no panic.
        let out = lines(Sankey::new(&nodes, &links), 1, 1);
        assert_eq!(out, "█\n");
    }

    #[test]
    fn a_block_too_small_for_an_inner_area_draws_no_nodes() {
        let nodes = [SankeyNode::new(0, "x")];
        let links: [SankeyLink; 0] = [];
        let s = Sankey::new(&nodes, &links).block(Block::bordered());
        assert_eq!(lines(s, 2, 2), "┌┐\n└┘\n");
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let nodes = [SankeyNode::new(0, "x")];
        let links: [SankeyLink; 0] = [];
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        Sankey::new(&nodes, &links).render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
    }

    #[test]
    fn wide_flows_keep_both_ends_and_overlapping_captions_match_the_picture() {
        let nodes = [
            SankeyNode::new(u16::MAX, "C"),
            SankeyNode::new(0, "A"),
            SankeyNode::new(0, "B"),
        ];
        let links = [
            SankeyLink::new(1, 0, u64::MAX),
            SankeyLink::new(2, 0, u64::MAX),
        ];
        let chart = Sankey::new(&nodes, &links);
        let rect = Rect::new(5, 9, 12, 7);
        let rows = chart.layout(rect);
        assert_eq!(rows[0].bar, Rect::new(16, 9, 1, 6));
        assert_eq!(rows[1].bar, Rect::new(5, 9, 1, 3));
        assert_eq!(rows[2].bar, Rect::new(5, 13, 1, 3));
        let mut buf = Buffer::empty(rect);
        chart.clone().render(rect, &mut buf);
        for p in rect.positions() {
            let cell = buf.get(p).unwrap();
            let expected = match cell.symbol {
                'C' => Some(0),
                'A' => Some(1),
                'B' => Some(2),
                '█' => rows.iter().position(|row| row.bar.contains(p)),
                _ => None,
            };
            assert_eq!(chart.hit_test(rect, p), expected);
        }
        let small = Rect::new(0, 0, 3, 2);
        // A and C both use the middle cell. The later caption wins.
        assert_eq!(chart.hit_test(small, Position::new(1, 0)), Some(1));
        assert_eq!(chart.hit_test(small, Position::new(0, 1)), None);
    }

    #[test]
    fn a_large_column_number_does_not_change_relative_positions() {
        let nodes = |k| {
            [
                SankeyNode::new(k, "B"),
                SankeyNode::new(0, "A"),
                SankeyNode::new(k * 2, "C"),
            ]
        };
        let links = [SankeyLink::new(1, 0, 4), SankeyLink::new(0, 2, 4)];
        let compact = nodes(1);
        let sparse = nodes(32767);
        let mut a = Buffer::empty(Rect::new(1, 1, 400, 120));
        let mut b = Buffer::empty(a.area());
        Sankey::new(&compact, &links).render(a.area(), &mut a);
        Sankey::new(&sparse, &links).render(b.area(), &mut b);
        assert_eq!(a.cells(), b.cells());
    }
}
