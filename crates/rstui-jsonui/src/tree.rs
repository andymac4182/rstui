//! [`UiNode`] — the one projection target both formats compile to, plus
//! the immediate-mode `render` walker and the `hit` accessor.
//!
//! # Resolved, concrete, re-projected every frame
//!
//! A `UiNode` carries **only resolved values** — the format layer
//! ([`a2ui`](crate::a2ui) / [`jsonrender`](crate::jsonrender)) has
//! already evaluated every binding/expression against the caller-owned
//! [`DataModel`](crate::value::DataModel). There is no retained tree
//! (ADR 0012): the parsed document is re-projected to a fresh `UiNode`
//! and re-walked each frame, so an agent UI is just more caller-owned
//! state in the pure-projection model.
//!
//! Interaction is **not** a callback (ADR 0012 §P1). [`render`](UiNode::render)
//! records every interactive node's screen [`Rect`] into a caller-held
//! [`HitMap`]; the next frame, a click is resolved with
//! [`HitMap::at`] to a [`NodeId`], which the format layer turns back into
//! the agent's action/event JSON. Every node clips or no-ops on a tiny,
//! zero, or oversized area — never a panic (the rstui totality rule).

mod axis;

use rstui_core::{
    Alignment, Buffer, Color, Constraint, Direction, Layout, Line, Modifier, Position, Rect, Span,
    Style, Widget,
};
use rstui_widgets::{
    Badge, BadgeLevel, Bar, BarChart, Block, Borders, Button, Gauge, Heatmap, Histogram,
    HistogramBucket, LineChart, Markdown, Paragraph, PieChart, Slice, Sparkline, Spinner,
    StackedBar, StackedBarChart, Wrap,
};

/// The format-assigned identity of a node (A2UI component `id` /
/// json-render element key), used for hit-testing and action routing.
pub type NodeId = String;

/// Main-axis distribution of a [`UiNode::Row`]/[`UiNode::Column`] (the
/// union of the A2UI `justify` and json-render `justifyContent` enums).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Justify {
    /// Pack children at the start (the default).
    #[default]
    Start,
    /// Centre the run.
    Center,
    /// Pack children at the end.
    End,
    /// Equal space between children.
    SpaceBetween,
    /// Equal space around children.
    SpaceAround,
    /// Equal space between children and at the edges.
    SpaceEvenly,
    /// Stretch children to fill.
    Stretch,
}

/// Cross-axis alignment of a container's children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossAlign {
    /// Align to the cross-axis start.
    Start,
    /// Centre on the cross axis.
    Center,
    /// Align to the cross-axis end.
    End,
    /// Stretch to the cross-axis extent (the default).
    #[default]
    Stretch,
}

/// The semantic level of a [`UiNode::Text`] (A2UI `Text.variant` /
/// json-render `Heading.level`), mapped to a terminal text style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextVariant {
    /// Largest heading.
    H1,
    /// Section heading.
    H2,
    /// Sub-heading.
    H3,
    /// Minor heading.
    H4,
    /// Body text (the default).
    #[default]
    Body,
    /// De-emphasised caption.
    Caption,
}

impl TextVariant {
    /// The terminal [`Style`] this variant renders with.
    #[must_use]
    pub fn style(self) -> Style {
        match self {
            Self::H1 => Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            Self::H2 => Style::new().add_modifier(Modifier::BOLD),
            Self::H3 => Style::new().add_modifier(Modifier::BOLD).fg(Color::Cyan),
            Self::H4 => Style::new().add_modifier(Modifier::BOLD | Modifier::DIM),
            Self::Body => Style::new(),
            Self::Caption => Style::new().add_modifier(Modifier::DIM),
        }
    }
}

/// A status/severity accent shared by badges, callouts, and status lines
/// (maps to [`BadgeLevel`] and a glyph).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Severity {
    /// Neutral / default.
    #[default]
    Neutral,
    /// Informational.
    Info,
    /// Success / done.
    Success,
    /// Caution.
    Warning,
    /// Error.
    Error,
}

impl Severity {
    /// The [`BadgeLevel`] this severity maps to.
    #[must_use]
    pub fn badge_level(self) -> BadgeLevel {
        match self {
            Self::Neutral => BadgeLevel::Neutral,
            Self::Info => BadgeLevel::Info,
            Self::Success => BadgeLevel::Success,
            Self::Warning => BadgeLevel::Warning,
            Self::Error => BadgeLevel::Error,
        }
    }

    /// The leading glyph + accent colour for a status line / callout.
    #[must_use]
    pub fn marker(self) -> (&'static str, Color) {
        match self {
            Self::Neutral => ("•", Color::Gray),
            Self::Info => ("ℹ", Color::Blue),
            Self::Success => ("✔", Color::Green),
            Self::Warning => ("⚠", Color::Yellow),
            Self::Error => ("✖", Color::Red),
        }
    }
}

/// One key→value row for [`UiNode::KeyValue`].
#[derive(Debug, Clone, PartialEq)]
pub struct KeyValueRow {
    /// The key label.
    pub key: String,
    /// The value text.
    pub value: String,
}

/// The resolved, concrete UI node both formats project to. Containers
/// reference children inline (the format already flattened its
/// adjacency/element map); leaves carry resolved display values.
#[derive(Debug, Clone, PartialEq)]
pub enum UiNode {
    /// Vertical stack.
    Column {
        /// Child nodes, top to bottom.
        children: Vec<UiNode>,
        /// Main-axis (vertical) distribution.
        justify: Justify,
        /// Cross-axis (horizontal) alignment.
        align: CrossAlign,
    },
    /// Horizontal run.
    Row {
        /// Child nodes, left to right.
        children: Vec<UiNode>,
        /// Main-axis (horizontal) distribution.
        justify: Justify,
        /// Cross-axis (vertical) alignment.
        align: CrossAlign,
    },
    /// Overlapping children drawn in order (A2UI `Modal` content / a
    /// json-render absolute box) — each fills the area.
    Stack(Vec<UiNode>),
    /// A titled, bordered container around one child (A2UI `Card`).
    Card {
        /// Optional header title.
        title: Option<String>,
        /// The body node.
        child: Box<UiNode>,
    },
    /// A scrollable viewport over one child at a resolved row offset.
    Scroll {
        /// The (taller) content node.
        child: Box<UiNode>,
        /// Caller-owned vertical row offset (already resolved).
        offset: u16,
    },
    /// A horizontal/vertical rule with an optional label.
    Divider {
        /// `true` for a vertical rule.
        vertical: bool,
        /// Optional inline label.
        label: Option<String>,
    },
    /// Flexible empty space (a json-render `Spacer`).
    Spacer,
    /// A run of styled text at a semantic level.
    Text {
        /// The styled spans (already resolved/interpolated).
        spans: Vec<(String, Style)>,
        /// The semantic level/style.
        variant: TextVariant,
        /// Horizontal alignment.
        align: Alignment,
        /// Soft-wrap long lines.
        wrap: bool,
    },
    /// A markdown document (delegates to `rstui_widgets::Markdown`).
    Markdown(String),
    /// A focusable, optionally-disabled action label.
    Button {
        /// The node id (action routing).
        id: NodeId,
        /// The button label.
        label: String,
        /// Accent the primary action.
        primary: bool,
        /// Render disabled and non-interactive.
        disabled: bool,
        /// Render the focus ring.
        focused: bool,
    },
    /// A hyperlink (activates an `openUrl`/navigation action).
    Link {
        /// The node id (action routing).
        id: NodeId,
        /// The link text (falls back to the URL).
        label: String,
        /// The destination URL.
        href: String,
        /// Render the focus ring.
        focused: bool,
    },
    /// A small inline status pill.
    Badge {
        /// The pill text.
        label: String,
        /// The accent level.
        severity: Severity,
    },
    /// A horizontal progress bar in `0.0..=1.0` with an optional label.
    Gauge {
        /// The fill ratio.
        ratio: f64,
        /// Optional centred label.
        label: Option<String>,
    },
    /// A one-cell animated busy indicator projecting a caller tick.
    Spinner {
        /// The caller-owned animation tick.
        tick: u64,
        /// Optional trailing label.
        label: Option<String>,
    },
    /// An aligned key→value pane.
    KeyValue(Vec<KeyValueRow>),
    /// A leading-glyph status line.
    StatusLine {
        /// The accent/severity.
        severity: Severity,
        /// The line text.
        text: String,
    },
    /// A single-line text-entry field (display projection; the format
    /// reducer owns the edit and writes it back to the data model).
    TextField {
        /// The node id (action routing on submit).
        id: NodeId,
        /// The field label.
        label: String,
        /// The current value.
        value: String,
        /// Placeholder shown when empty.
        placeholder: String,
        /// Mask the value (password).
        masked: bool,
        /// Render the focus ring.
        focused: bool,
    },
    /// A labelled boolean control.
    Checkbox {
        /// The node id (toggle action routing).
        id: NodeId,
        /// The control label.
        label: String,
        /// The checked state.
        checked: bool,
        /// Render the focus ring.
        focused: bool,
    },
    /// A placeholder for media that a terminal cannot render inline
    /// (A2UI `Image`/`Video`/`AudioPlayer`).
    Media {
        /// A short kind tag (`image`/`video`/`audio`).
        kind: String,
        /// Alt/description text.
        alt: String,
    },
    /// A data chart (basic + common graph types) delegating to the
    /// matching `rstui-widgets` chart; series colours are theme tokens
    /// resolved by the projector. Owns its data so projection stays a
    /// pure value (the widget is built transiently at render time).
    Chart {
        /// Which graph to draw.
        kind: ChartKind,
        /// One or more data series (colour already resolved against the
        /// active palette by the projector).
        series: Vec<ChartSeries>,
        /// Heatmap column count (ignored by other kinds).
        cols: usize,
        /// Requested row height (the projector's hint;
        /// [`measure_height`](UiNode::measure_height) returns it).
        height: u16,
    },
    /// An unknown / unsupported component, rendered as a visible
    /// placeholder so progressive rendering degrades instead of breaking.
    Placeholder(String),
}

/// Which graph a [`UiNode::Chart`] draws (the basic + common set, each
/// backed 1:1 by an `rstui-widgets` chart widget).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    /// Vertical bar chart (categorical).
    Bar,
    /// Multi-series line chart.
    Line,
    /// Compact single-series sparkline.
    Sparkline,
    /// Pie / share chart.
    Pie,
    /// Filled areas above and below zero with a line for each boundary.
    Area,
    /// XY scatter plot (one colour per series).
    Scatter,
    /// Histogram (bucket counts).
    Histogram,
    /// Stacked bar chart (one stack per category).
    StackedBar,
    /// 2-D intensity heatmap (`cols`-wide grid of `series[0]` values).
    Heatmap,
}

/// One chart data series: a name, an already-resolved colour, the
/// `(x, y)` points (categorical kinds use `y` with the matching
/// `labels` entry; `x` is the index), and optional category labels.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSeries {
    /// Series display name (legend / single-series label).
    pub name: String,
    /// Resolved series colour (a theme token resolved by the projector).
    pub color: Color,
    /// The data points; categorical charts read `y` (x = index).
    pub points: Vec<(f64, f64)>,
    /// Category / bucket labels, parallel to `points` (categorical).
    pub labels: Vec<String>,
}

/// Build an interactive slider as a `[−] label: value [+]` row of
/// hit-testable [`UiNode::Button`]s around a value label — so a bounded
/// numeric input is keyboard-focusable (it joins the focus ring) and
/// click/Enter-steppable, with **no new node variant** (the reducer
/// decodes the stepper ids). The decrement/increment buttons carry
/// `"<ptr>#slider:<±step>:<min>:<max>"`; the reducer reads the current
/// value at `ptr`, clamps `value ± step` to `min..=max`, and writes it
/// back (two-way), identically for A2UI and json-render. Shared so both
/// format layers project a slider the same way.
#[must_use]
pub fn slider_row(ptr: &str, label: &str, value: f64, min: f64, max: f64, step: f64) -> UiNode {
    let step = if step > 0.0 { step } else { 1.0 };
    let caption = if label.is_empty() {
        format!("{value}")
    } else {
        format!("{label}: {value}")
    };
    UiNode::Row {
        children: vec![
            UiNode::Button {
                id: format!("{ptr}#slider:{}:{min}:{max}", -step),
                label: "[−]".to_owned(),
                primary: false,
                disabled: false,
                focused: false,
            },
            UiNode::Text {
                spans: vec![(format!(" {caption} "), Style::new())],
                variant: TextVariant::Body,
                align: Alignment::Left,
                wrap: false,
            },
            UiNode::Button {
                id: format!("{ptr}#slider:{step}:{min}:{max}"),
                label: "[+]".to_owned(),
                primary: false,
                disabled: false,
                focused: false,
            },
        ],
        justify: Justify::Start,
        align: CrossAlign::Center,
    }
}

impl Default for UiNode {
    fn default() -> Self {
        Self::Placeholder(String::new())
    }
}

/// One interactive node's screen rectangle, recorded by
/// [`render`](UiNode::render) for next-frame hit-testing.
#[derive(Debug, Clone, PartialEq)]
pub struct HitRect {
    /// The interactive node's id.
    pub id: NodeId,
    /// Its screen rectangle on the frame it was drawn.
    pub area: Rect,
}

/// The interactive rectangles from the last [`render`](UiNode::render),
/// queried by [`at`](HitMap::at) to resolve a click to a [`NodeId`]
/// (immediate-mode hit-testing, the `docs/composition.md` accessor
/// pattern).
#[derive(Debug, Clone, Default)]
pub struct HitMap {
    rects: Vec<HitRect>,
    used: usize,
    prepared: usize,
    next_target: usize,
    swaps: Vec<(usize, usize)>,
}

impl HitMap {
    /// An empty hit map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Prepare the interactive IDs in draw order on a model change.
    /// Visible IDs form a subsequence even when scrolling skips controls.
    /// Reusing the same strings prevents a long ID from growing every slot
    /// it passes through. Without preparation, rendering grows slots lazily.
    pub fn prepare(&mut self, root: &UiNode) {
        self.clear();
        self.prepared = 0;
        root.visit_targets(&mut |id| {
            if let Some(hit) = self.rects.get_mut(self.prepared) {
                if hit.id != id {
                    hit.id.clear();
                    hit.id.push_str(id);
                }
            } else {
                self.rects.push(HitRect {
                    id: id.to_string(),
                    area: Rect::default(),
                });
            }
            self.prepared += 1;
        });
        self.swaps.reserve(self.prepared);
    }

    /// Clear visible rectangles and restore the original order of prepared slots.
    pub fn clear(&mut self) {
        for (a, b) in self.swaps.drain(..).rev() {
            self.rects.swap(a, b);
        }
        if self.prepared == 0 {
            for hit in &mut self.rects[..self.used] {
                hit.id.clear();
            }
        }
        self.used = 0;
        self.next_target = 0;
    }

    /// Record a manually supplied ID, returning to lazy storage.
    pub fn push(&mut self, id: NodeId, area: Rect) {
        self.prepared = 0;
        self.swaps.clear();
        if self.used == self.rects.len() {
            self.rects.push(HitRect { id, area });
        } else {
            self.rects[self.used] = HitRect { id, area };
        }
        self.used += 1;
    }

    fn record(&mut self, id: &str, area: Rect) {
        if self.prepared > 0 {
            let range = self.next_target..self.prepared;
            if let Some(skip) = self.rects[range].iter().position(|hit| hit.id == id) {
                let slot = self.next_target + skip;
                self.next_target = slot + 1;
                if slot != self.used {
                    self.rects.swap(slot, self.used);
                    self.swaps.push((slot, self.used));
                }
                self.rects[self.used].area = area;
                self.used += 1;
                return;
            }
            // Model changed or more than one tree rendered into this map.
            self.prepared = 0;
            self.swaps.clear();
        }
        if let Some(hit) = self.rects.get_mut(self.used) {
            hit.id.clear();
            hit.id.push_str(id);
            hit.area = area;
            self.used += 1;
        } else {
            self.push(id.to_owned(), area);
        }
    }

    /// The id of the top-most interactive node containing `position`
    /// (last recorded wins — children draw after parents).
    #[must_use]
    pub fn at(&self, position: Position) -> Option<&str> {
        self.entries()
            .iter()
            .rev()
            .find(|hit| contains(hit.area, position))
            .map(|hit| hit.id.as_str())
    }

    /// Rectangle of the last visible occurrence of an ID in draw order.
    /// For overlapping controls, [`Self::at`] still selects the top layer.
    #[must_use]
    pub fn area_for(&self, id: &str) -> Option<Rect> {
        self.entries()
            .iter()
            .rev()
            .find(|hit| hit.id == id)
            .map(|hit| hit.area)
    }

    /// Every interactive node's `(id, area)` in **draw order** (the
    /// order [`render`](UiNode::render) recorded them — parents before
    /// children, top-to-bottom). A reducer building a keyboard focus
    /// ring (Tab / Shift+Tab) or drawing a focus highlight reads this
    /// instead of re-deriving the tree: a thin accessor over the
    /// already-recorded rectangles (pure, ADR 0012 — no retained tree).
    #[must_use]
    pub fn entries(&self) -> &[HitRect] {
        &self.rects[..self.used]
    }
}

fn contains(area: Rect, position: Position) -> bool {
    area.width > 0
        && area.height > 0
        && position.x >= area.x
        && position.x < area.x.saturating_add(area.width)
        && position.y >= area.y
        && position.y < area.y.saturating_add(area.height)
}

impl UiNode {
    /// Update focus in a prepared tree without repeating projection.
    /// This changes presentation only. Layout and hit ids stay intact.
    pub fn set_focus(&mut self, target: Option<&str>) {
        match self {
            Self::Column { children, .. } | Self::Row { children, .. } | Self::Stack(children) => {
                for child in children {
                    child.set_focus(target);
                }
            }
            Self::Card { child, .. } | Self::Scroll { child, .. } => child.set_focus(target),
            Self::Button {
                id,
                focused,
                disabled,
                ..
            } => *focused = !*disabled && target == Some(id),
            Self::TextField { id, focused, .. }
            | Self::Checkbox { id, focused, .. }
            | Self::Link { id, focused, .. } => *focused = target == Some(id),
            _ => {}
        }
    }

    fn visit_targets(&self, visit: &mut impl FnMut(&str)) {
        match self {
            Self::Column { children, .. } | Self::Row { children, .. } | Self::Stack(children) => {
                for node in children {
                    node.visit_targets(visit);
                }
            }
            Self::Card { child, .. } | Self::Scroll { child, .. } => child.visit_targets(visit),
            Self::Button {
                id,
                disabled: false,
                ..
            }
            | Self::Checkbox { id, .. }
            | Self::Link { id, .. }
            | Self::TextField { id, .. } => visit(id),
            _ => {}
        }
    }

    /// Draws the node into `area` of `buf`, recording every interactive
    /// descendant's rectangle into `hits`. Total: a zero/oversized area
    /// or empty content is a safe no-op.
    pub fn render(&self, area: Rect, buf: &mut Buffer, hits: &mut HitMap) {
        let clip = buf.area();
        self.paint(area, buf, &mut |id, rect| {
            let visible = clip.intersection(rect);
            if !visible.is_empty() {
                hits.record(id, visible);
            }
        });
    }

    /// Paints a preview without allocating or recording interactive rectangles.
    /// Parsing, chart preparation or large layouts may still need storage.
    pub fn render_read_only(&self, area: Rect, buf: &mut Buffer) {
        self.paint(area, buf, &mut |_, _| {});
    }

    fn paint(&self, area: Rect, buf: &mut Buffer, hits: &mut dyn FnMut(&str, Rect)) {
        if area.intersection(buf.area()).is_empty() {
            return;
        }
        match self {
            Self::Column {
                children,
                justify,
                align,
            } => Self::render_axis(
                children,
                *justify,
                *align,
                Direction::Vertical,
                area,
                buf,
                hits,
            ),
            Self::Row {
                children,
                justify,
                align,
            } => Self::render_axis(
                children,
                *justify,
                *align,
                Direction::Horizontal,
                area,
                buf,
                hits,
            ),
            Self::Stack(children) => {
                for child in children {
                    child.paint(area, buf, hits);
                }
            }
            Self::Card { title, child } => {
                let mut block = Block::default().borders(Borders::ALL);
                if let Some(text) = title {
                    block = block.title_str(text);
                }
                let inner = block.inner(area);
                block.render(area, buf);
                child.paint(inner, buf, hits);
            }
            Self::Scroll { child, offset } => {
                // Rebase the scratch viewport. Even a deep scroll only
                // needs storage for the visible cells.
                #[derive(Default)]
                struct Window(Option<Buffer>);
                let visible = buf.area().intersection(area);
                if visible.is_empty() {
                    return;
                }
                // Directly nested viewports share the same origin and
                // extent. Translate once and avoid copying the cells twice.
                let mut child = child.as_ref();
                let mut offset = *offset;
                while let Self::Scroll {
                    child: next,
                    offset: by,
                } = child
                {
                    offset = offset.saturating_add(*by);
                    child = next;
                }
                let src = Rect::new(
                    visible.x - area.x,
                    offset.saturating_add(visible.y - area.y),
                    visible.width,
                    visible.height,
                );
                if src.is_empty() {
                    return;
                }
                // Lay out complete rows before cropping. A partially visible
                // bottom row must keep its cross-axis alignment as it scrolls.
                let full = Rect::new(
                    0,
                    0,
                    area.width,
                    area.height.max(child.measure_height(area.width)),
                );
                rstui_widgets::RenderCache::with_scratch(|window: &mut Window| {
                    let scratch = match &mut window.0 {
                        Some(buf) => {
                            buf.reset_area(src);
                            buf
                        }
                        slot @ None => slot.insert(Buffer::empty(src)),
                    };
                    child.paint(full, scratch, &mut |id, rect| {
                        let hit = rect.intersection(src);
                        if !hit.is_empty() {
                            hits(
                                id,
                                Rect::new(
                                    visible.x + (hit.x - src.x),
                                    visible.y + (hit.y - src.y),
                                    hit.width,
                                    hit.height,
                                ),
                            );
                        }
                    });
                    buf.blit(scratch, src, visible.position());
                    if src.area() > 1_048_576 {
                        window.0 = None;
                    }
                });
            }
            Self::Divider { vertical, label } => render_divider(*vertical, label, area, buf),
            Self::Spacer => {}
            Self::Text {
                spans,
                variant,
                align,
                wrap,
            } => {
                let base = variant.style();
                Paragraph::render_multiline_runs(
                    spans
                        .iter()
                        .map(|(text, style)| (text.as_str(), base.patch(*style))),
                    *align,
                    wrap.then_some(Wrap { trim: false }),
                    area,
                    buf,
                );
            }
            Self::Markdown(source) => Markdown::new(source.as_str()).render(area, buf),
            Self::Button {
                id,
                label,
                primary,
                disabled,
                focused,
            } => {
                let mut style = Style::new();
                if *primary {
                    style = style.fg(Color::Black).bg(Color::Cyan);
                }
                if *disabled {
                    style = style.add_modifier(Modifier::DIM);
                }
                Button::plain(label)
                    .style(style)
                    .focused(*focused && !*disabled)
                    .render(area, buf);
                if !*disabled {
                    hits(id, area);
                }
            }
            Self::Link {
                id,
                label,
                href,
                focused,
            } => {
                let text = if label.is_empty() { href } else { label };
                let mut style = Style::new()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::UNDERLINED);
                if *focused {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                Line::render_spans(
                    &[Span::styled(text.as_str(), style)],
                    area,
                    buf,
                    Style::new(),
                );
                hits(id, area);
            }
            Self::Badge { label, severity } => Badge::plain(label)
                .level(severity.badge_level())
                .render(area, buf),
            Self::Gauge { ratio, label } => {
                let mut gauge = Gauge::default().ratio(ratio.clamp(0.0, 1.0));
                if let Some(text) = label {
                    gauge = gauge.label(text.as_str());
                }
                gauge.render(area, buf);
            }
            Self::Spinner { tick, label } => {
                let columns: [Rect; 2] =
                    Layout::horizontal([Constraint::Length(1), Constraint::Min(0)]).areas(area);
                Spinner::new()
                    .tick(usize::try_from(*tick).unwrap_or(usize::MAX))
                    .render(columns[0], buf);
                if let Some(text) = label {
                    Line::render_spans(
                        &[Span::raw(" "), Span::raw(text.as_str())],
                        columns[1],
                        buf,
                        Style::new(),
                    );
                }
            }
            Self::KeyValue(rows) => render_key_value(rows, area, buf),
            Self::StatusLine { severity, text } => {
                let (glyph, color) = severity.marker();
                Line::render_spans(
                    &[
                        Span::styled(glyph, Style::new().fg(color)),
                        Span::styled(" ", Style::new().fg(color)),
                        Span::raw(text.as_str()),
                    ],
                    area,
                    buf,
                    Style::new(),
                );
            }
            Self::TextField {
                id,
                label,
                value,
                placeholder,
                masked,
                focused,
            } => {
                let shown = if value.is_empty() { placeholder } else { value };
                let mut style = Style::new();
                if *focused {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                let dim = value.is_empty();
                let value_style = if dim {
                    style.add_modifier(Modifier::DIM)
                } else {
                    style
                };
                let bold = Style::new().add_modifier(Modifier::BOLD);
                let hidden = *masked && !dim;
                let bullets = if hidden {
                    value.chars().take(area.width.into()).count()
                } else {
                    0
                };
                let runs = [
                    (label.as_str(), bold),
                    (": ", bold),
                    (if hidden { "" } else { shown.as_str() }, value_style),
                ]
                .into_iter()
                .chain(std::iter::repeat_n(("•", value_style), bullets));
                Paragraph::render_runs(runs, Alignment::Left, None, area, buf);
                hits(id, area);
            }
            Self::Checkbox {
                id,
                label,
                checked,
                focused,
            } => {
                let glyph = if *checked { "[x]" } else { "[ ]" };
                let mut style = Style::new();
                if *focused {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                Line::render_spans(
                    &[
                        Span::styled(glyph, style),
                        Span::styled(" ", style),
                        Span::styled(label.as_str(), style),
                    ],
                    area,
                    buf,
                    Style::new(),
                );
                hits(id, area);
            }
            Self::Media { kind, alt } => {
                let dim = Style::new().add_modifier(Modifier::DIM);
                let colon = if alt.is_empty() { "" } else { ": " };
                Line::render_spans(
                    &["[", kind.as_str(), colon, alt.as_str(), "]"].map(|s| Span::styled(s, dim)),
                    area,
                    buf,
                    Style::new(),
                );
            }
            Self::Chart {
                kind, series, cols, ..
            } => render_chart(*kind, series, *cols, area, buf),
            Self::Placeholder(what) => {
                let dim = Style::new().fg(Color::Red).add_modifier(Modifier::DIM);
                let colon = if what.is_empty() { "" } else { ": " };
                Line::render_spans(
                    &["[unsupported", colon, what.as_str(), "]"].map(|s| Span::styled(s, dim)),
                    area,
                    buf,
                    Style::new(),
                );
            }
        }
    }

    /// The single-line plain-text projection of this node (for a
    /// compact/log rendering and snapshot tests).
    #[must_use]
    pub fn to_plain(&self) -> String {
        match self {
            Self::Text { spans, .. } => spans.iter().map(|(text, _)| text.as_str()).collect(),
            Self::Markdown(source) => source.clone(),
            Self::Button { label, .. } | Self::Badge { label, .. } => label.clone(),
            Self::Link { label, href, .. } => {
                if label.is_empty() {
                    href.clone()
                } else {
                    label.clone()
                }
            }
            Self::Placeholder(what) => format!("[unsupported: {what}]"),
            Self::Chart { kind, .. } => format!("[chart: {kind:?}]"),
            Self::Column { children, .. } | Self::Row { children, .. } | Self::Stack(children) => {
                children
                    .iter()
                    .map(Self::to_plain)
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            Self::Card { child, .. } | Self::Scroll { child, .. } => child.to_plain(),
            _ => String::new(),
        }
    }

    /// The node's natural content height in rows at `width` — total,
    /// panic-free, never `0`.
    ///
    /// This is what a *line-oriented* host (e.g. an ACP transcript that
    /// embeds a rendered document) sizes its scratch buffer to, so a
    /// region/bordered widget renders at its content size instead of
    /// expanding to fill an arbitrary area (a `Card` given 40 rows would
    /// otherwise become a 40-row box with the content only at the top).
    /// Leaves are one row; containers compose their children the way
    /// [`render`](Self::render) lays them out.
    #[must_use]
    pub fn measure_height(&self, width: u16) -> u16 {
        let width = width.max(1);
        let height = match self {
            Self::Column {
                children, align, ..
            } => children
                .iter()
                .map(|child| u32::from(child.measure_height(child.column_width(*align, width))))
                .fold(0, u32::saturating_add),
            Self::Row {
                children, justify, ..
            } => u32::from(Self::row_height(children, *justify, width)),
            Self::Stack(children) => children
                .iter()
                .map(|child| u32::from(child.measure_height(width)))
                .max()
                .unwrap_or(1),
            // A bordered frame: the child plus the top/bottom border.
            Self::Card { child, .. } => {
                u32::from(child.measure_height(width.saturating_sub(2))) + 2
            }
            Self::Scroll { child, .. } => u32::from(child.measure_height(width)),
            Self::Markdown(source) => {
                Markdown::new(source.as_str()).line_count(width).max(1) as u32
            }
            Self::Text { spans, wrap, .. } => Paragraph::count_multiline_runs(
                spans.iter().map(|(s, style)| (s.as_str(), *style)),
                wrap.then_some(Wrap { trim: false }),
                width,
            )
            .min(usize::from(u16::MAX)) as u32,
            Self::KeyValue(rows) => (rows.len().max(1)) as u32,
            // A chart sizes to its caller-requested row height.
            Self::Chart { height, .. } => u32::from((*height).max(1)),
            // Single-row leaves (Button, Link, Badge, Gauge, Spinner,
            // StatusLine, TextField, Checkbox, Media, Divider, Spacer,
            // Placeholder).
            _ => 1,
        };
        height.clamp(1, u32::from(u16::MAX)) as u16
    }
}

fn render_divider(vertical: bool, label: &Option<String>, area: Rect, buf: &mut Buffer) {
    let style = Style::new().add_modifier(Modifier::DIM);
    if vertical {
        for row in 0..area.height {
            buf.set_str(Position::new(area.x, area.y + row), "│", style);
        }
        return;
    }
    for cell in buf.row_slice_mut(area.y, area.x..area.right()) {
        cell.symbol = '─';
        cell.apply_style(style);
    }
    if let Some(text) = label {
        if !text.is_empty() && area.width as usize > text.len() + 2 {
            Line::render_spans(
                &[Span::raw(" "), Span::raw(text.as_str()), Span::raw(" ")],
                Rect::new(area.x + 1, area.y, area.width - 1, 1),
                buf,
                Style::new(),
            );
        }
    }
}

fn render_key_value(rows: &[KeyValueRow], area: Rect, buf: &mut Buffer) {
    let key_width = rows
        .iter()
        .map(|row| row.key.chars().count())
        .max()
        .unwrap_or(0)
        .min(area.width as usize / 2);
    for (index, row) in rows.iter().enumerate() {
        if index as u16 >= area.height {
            break;
        }
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let pad = key_width.saturating_sub(row.key.chars().count()) + 2;
        let runs = std::iter::once((row.key.as_str(), bold))
            .chain(std::iter::repeat_n((" ", bold), pad))
            .chain([(row.value.as_str(), Style::new())]);
        Paragraph::render_runs(
            runs,
            Alignment::Left,
            None,
            Rect::new(area.x, area.y + index as u16, area.width, 1),
            buf,
        );
    }
}

// Refill the currently visible projection from source data every time. No
// hashed identities, stale pixels, or references to the source survive.
// Keep existing nested label and segment capacity across shrinking inputs.
fn with_values<T: Default + 'static>(len: usize, retain: bool, draw: impl FnOnce(&mut [T])) {
    #[derive(Default)]
    struct Values<T>(Vec<T>);
    let fill = |storage: &mut Values<T>| {
        if storage.0.len() < len {
            storage.0.resize_with(len, T::default);
        }
        draw(&mut storage.0[..len]);
    };
    if retain && len <= 4096 {
        rstui_widgets::RenderCache::with_scratch(fill);
    } else {
        fill(&mut Values::default());
    }
}

/// Renders a [`UiNode::Chart`] through the matching `rstui-widgets`
/// chart. Total: an empty series set or a zero area is a safe no-op
/// (the widgets are themselves total). Series colours are already
/// resolved (theme tokens) by the projector.
#[allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn render_chart(
    kind: ChartKind,
    series: &[ChartSeries],
    cols: usize,
    area: Rect,
    buf: &mut Buffer,
) {
    if area.width == 0 || area.height == 0 || series.is_empty() {
        return;
    }
    let first = &series[0];
    let points = &first.points;
    let count = points.len();
    // Numeric charts can read the original sample slices directly. They do
    // not use the categorical normalization below.
    match kind {
        ChartKind::Area => {
            use rstui_widgets::{Plot, PlotLayer, PlotMark, PlotScale};
            let (mut left, mut right, mut low, mut high) =
                (f64::INFINITY, f64::NEG_INFINITY, 0_f64, 0_f64);
            for &(x, y) in series.iter().flat_map(|s| &s.points) {
                if x.is_finite() && y.is_finite() {
                    left = left.min(x);
                    right = right.max(x);
                    low = low.min(y);
                    high = high.max(y);
                }
            }
            if !left.is_finite() {
                return;
            }
            let plot = Plot::new(PlotScale::linear(left, right), PlotScale::linear(low, high));
            let fills = series
                .iter()
                .map(|s| PlotLayer::new(PlotMark::Area(&s.points, 0.), Style::new().fg(s.color)));
            let lines = series
                .iter()
                .map(|s| PlotLayer::new(PlotMark::Line(&s.points), Style::new().fg(s.color)));
            plot.render_layers(area, buf, fills.chain(lines));
            return;
        }
        ChartKind::Line => {
            LineChart::default().render_series(
                area,
                buf,
                series.iter().map(|s| {
                    (
                        s.name.as_str(),
                        s.points.as_slice(),
                        Style::new().fg(s.color),
                    )
                }),
            );
            return;
        }
        ChartKind::Scatter => {
            rstui_widgets::ScatterPlot::default().render_series(
                area,
                buf,
                series
                    .iter()
                    .map(|s| rstui_widgets::scatter_plot::Series::new(&s.points, s.color)),
            );
            return;
        }
        ChartKind::Heatmap => {
            with_values(count, true, |values: &mut [f64]| {
                for (cell, point) in values.iter_mut().zip(points) {
                    *cell = point.1;
                }
                Heatmap::new(values, cols.max(1)).render(area, buf);
            });
            return;
        }
        _ => {}
    }
    let label_at = |i| first.labels.get(i).map_or("", String::as_str);
    let small_labels = || first.labels.iter().all(|s| s.len() <= 256);

    // The categorical widgets take `u64`; a naive `y as u64` truncates
    // every fractional / normalized value (0.42 → 0), so a real agent's
    // percentage/ratio series rendered BLANK. Scale relative to the
    // largest positive value across all series to a high-resolution
    // integer: relative bar/slice heights stay exact for *any* magnitude
    // or fractionality. ≤ 0 / non-finite → 0 (build_chart already
    // diagnoses an all-non-positive categorical series, so this only
    // drops the odd negative point).
    let maxpos = series
        .iter()
        .flat_map(|s| s.points.iter())
        .map(|&(_, y)| y)
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max);
    const SCALE: f64 = 1_000_000.0;
    let scale = |v: f64| -> u64 {
        if maxpos > 0.0 && v.is_finite() && v > 0.0 {
            ((v / maxpos) * SCALE).round() as u64
        } else {
            0
        }
    };
    // Widen bars to the longest category label so it isn't clipped to
    // one glyph (a bar_width of 1 showed "Q1"/"Q2" as "Q"/"Q").
    let bar_w = |labels: &[String]| -> u16 {
        u16::try_from(
            labels
                .iter()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(1)
                .clamp(1, 12),
        )
        .unwrap_or(1)
    };
    match kind {
        ChartKind::Bar => with_values(count, small_labels(), |bars: &mut [Bar<'static>]| {
            for (i, bar) in bars.iter_mut().enumerate() {
                bar.value = scale(points[i].1);
                bar.label.set_plain(label_at(i));
            }
            BarChart::from_slice(bars)
                .bar_width(bar_w(&first.labels))
                .bar_style(Style::new().fg(first.color))
                .render(area, buf);
        }),
        ChartKind::Sparkline => with_values(count, true, |values: &mut [u64]| {
            for (value, point) in values.iter_mut().zip(points) {
                *value = scale(point.1);
            }
            Sparkline::new(values).render(area, buf);
        }),
        ChartKind::Pie => {
            let multi = series.len() > 1;
            let small = if multi {
                series.iter().all(|s| s.name.len() <= 256)
            } else {
                small_labels()
            };
            with_values(
                if multi { series.len() } else { count },
                small,
                |slices: &mut [Slice<'static>]| {
                    for (i, slice) in slices.iter_mut().enumerate() {
                        let (value, color, label) = if multi {
                            let s = &series[i];
                            (
                                s.points.first().map_or(0., |p| p.1),
                                s.color,
                                s.name.as_str(),
                            )
                        } else {
                            (points[i].1, first.color, label_at(i))
                        };
                        slice.value = scale(value);
                        slice.color = color;
                        slice.label.set_plain(label);
                    }
                    PieChart::from_slice(slices).render(area, buf);
                },
            );
        }
        ChartKind::Histogram => with_values(
            count,
            small_labels(),
            |buckets: &mut [HistogramBucket<'static>]| {
                for (i, bucket) in buckets.iter_mut().enumerate() {
                    bucket.count = scale(points[i].1);
                    bucket.label.set_plain(label_at(i));
                }
                Histogram::new(buckets).render(area, buf);
            },
        ),
        ChartKind::StackedBar => {
            let n = series.iter().map(|s| s.points.len()).max().unwrap_or(0);
            with_values(
                n,
                series.len() <= 64 && small_labels(),
                |bars: &mut [StackedBar<'static>]| {
                    for (i, bar) in bars.iter_mut().enumerate() {
                        bar.label.set_plain(label_at(i));
                        bar.segments.clear();
                        bar.segments.extend(
                            series.iter().map(|s| {
                                (s.points.get(i).map_or(0, |point| scale(point.1)), s.color)
                            }),
                        );
                    }
                    StackedBarChart::from_slice(bars).render(area, buf);
                },
            );
        }
        ChartKind::Line | ChartKind::Scatter | ChartKind::Area | ChartKind::Heatmap => {
            unreachable!("numeric charts handled before scaling")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_charts_fill_both_sides_of_zero_and_retain_series_edges() {
        let series = [ChartSeries {
            name: "Load".to_owned(),
            color: Color::Blue,
            points: vec![(0., 4.), (1., 4.), (2., -4.), (3., -4.)],
            labels: vec![],
        }];
        let area = Rect::new(2, 3, 43, 11);
        let mut plotted = Buffer::empty(area);
        render_chart(ChartKind::Area, &series, 0, area, &mut plotted);
        let plot = rstui_widgets::Plot::new(
            rstui_widgets::PlotScale::linear(0., 3.),
            rstui_widgets::PlotScale::linear(-4., 4.),
        )
        .layout(area);
        let glyph = |x, y| plotted.get(plot.position(x, y).unwrap()).unwrap().symbol;
        for (x, y) in [(0.5, 2.), (2.5, -2.)] {
            assert_eq!(glyph(x, y), '░');
            assert_eq!(glyph(x, -y), ' ');
            assert_eq!(glyph(x, y * 2.), '•');
        }
        let mut line = Buffer::empty(area);
        render_chart(ChartKind::Line, &series, 0, area, &mut line);
        assert!(!area.positions().any(|p| line.get(p).unwrap().symbol == '░'));
    }

    fn render_to(node: &UiNode, width: u16, height: u16) -> (Buffer, HitMap) {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        let mut hits = HitMap::new();
        node.render(buf.area(), &mut buf, &mut hits);
        (buf, hits)
    }

    #[test]
    fn clipped_scroll_matches_full_paint_and_translates_hit_rectangles() {
        let child = UiNode::Column {
            justify: Justify::Start,
            align: CrossAlign::Stretch,
            children: (0..8)
                .map(|i| UiNode::Button {
                    id: format!("id{i}"),
                    label: format!("Button {i}"),
                    primary: i % 2 == 1,
                    disabled: i == 5,
                    focused: i == 3,
                })
                .collect(),
        };
        let area = Rect::new(4, 8, 24, 6);
        let mut hits = HitMap::new();
        hits.prepare(&child);
        assert!(hits.entries().is_empty());
        for offset in [0, 1, 5, 16, 24, 99, 60_000] {
            let scroll = UiNode::Scroll {
                child: Box::new(child.clone()),
                offset,
            };
            let (full, oracle_hits) = render_to(&child, 24, 6 + offset);
            for clip in [area, Rect::new(10, 9, 16, 4), Rect::new(15, 13, 6, 2)] {
                let mut actual = Buffer::empty(clip);
                hits.clear();
                scroll.render(area, &mut actual, &mut hits);
                for y in clip.top()..clip.bottom() {
                    for x in clip.left()..clip.right() {
                        let p = Position::new(x, y);
                        if !area.contains(p) {
                            assert_eq!(hits.at(p), None);
                            continue;
                        }
                        let q = Position::new(x - area.x, y - area.y + offset);
                        assert_eq!(actual.get(p), full.get(q), "offset {offset}, {p:?}");
                        assert_eq!(hits.at(p), oracle_hits.at(q));
                    }
                }
            }
        }
    }

    #[test]
    fn column_of_text_and_button_hit_tests() {
        let node = UiNode::Column {
            justify: Justify::Start,
            align: CrossAlign::Stretch,
            children: vec![
                UiNode::Text {
                    spans: vec![("Title".to_owned(), Style::new())],
                    variant: TextVariant::H1,
                    align: Alignment::Left,
                    wrap: false,
                },
                UiNode::Button {
                    id: "ok".to_owned(),
                    label: "OK".to_owned(),
                    primary: true,
                    disabled: false,
                    focused: false,
                },
            ],
        };
        let (buf, hits) = render_to(&node, 12, 4);
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 'T');
        // Start packs the two one-line controls. Empty rows are inactive.
        assert_eq!(hits.at(Position::new(1, 3)), None);
        let target = hits.at(Position::new(1, 1));
        assert_eq!(target, Some("ok"));
        assert_eq!(hits.at(Position::new(1, 0)), None);
        assert_eq!(node.to_plain(), "Title OK");
    }

    #[test]
    fn entries_lists_interactive_nodes_in_draw_order() {
        let node = UiNode::Column {
            justify: Justify::Start,
            align: CrossAlign::Stretch,
            children: vec![
                UiNode::TextField {
                    id: "/name".to_owned(),
                    label: "Name".to_owned(),
                    value: String::new(),
                    placeholder: String::new(),
                    masked: false,
                    focused: false,
                },
                UiNode::Checkbox {
                    id: "agree".to_owned(),
                    label: "Agree".to_owned(),
                    checked: false,
                    focused: false,
                },
                UiNode::Button {
                    id: "go".to_owned(),
                    label: "Go".to_owned(),
                    primary: true,
                    disabled: false,
                    focused: false,
                },
            ],
        };
        let (_buf, hits) = render_to(&node, 20, 6);
        let ids: Vec<&str> = hits.entries().iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, vec!["/name", "agree", "go"], "draw order preserved");
        // Each recorded rect is the same one `at` resolves (no drift).
        for entry in hits.entries() {
            let mid = Position::new(
                entry.area.x + entry.area.width / 2,
                entry.area.y + entry.area.height / 2,
            );
            assert_eq!(hits.at(mid), Some(entry.id.as_str()));
        }
    }

    #[test]
    fn totality_zero_area_and_unknown_are_safe() {
        let node = UiNode::Placeholder("FancyThing".to_owned());
        let mut buf = Buffer::empty(Rect::new(0, 0, 0, 0));
        let mut hits = HitMap::new();
        node.render(buf.area(), &mut buf, &mut hits); // no panic on 0×0
        let (buf, _) = render_to(&node, 24, 1);
        let rendered: String = (0..24)
            .filter_map(|x| buf.get(Position::new(x, 0)).map(|c| c.symbol))
            .collect();
        assert!(rendered.contains("FancyThing"));
        let disabled = UiNode::Button {
            id: "x".to_owned(),
            label: "x".to_owned(),
            primary: false,
            disabled: true,
            focused: false,
        };
        let (_, hits) = render_to(&disabled, 8, 1);
        assert_eq!(hits.at(Position::new(0, 0)), None); // disabled = no hit
    }
}
