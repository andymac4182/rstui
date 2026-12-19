//! A virtual agent hierarchy keyed independently of insertion order.
//! The reducer updates the forest. The view visits only visible rows.
//! Earlier transcript pages are loaded by the host using tickets.
use crate::{
    RunPhase,
    action_row::{Actions, Button},
};
use rstui_core::{Buffer, KeyCode, Modifier, Position, Rect, RequestId, Span, Style, Widget};
use rstui_widgets::{
    Tree,
    virtual_table::{
        CellSource, CellValue, RowLink, TableModel, TableTree, TreeError, TreeMarker, TreeRows,
        TreeSource,
    },
};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum History {
    #[default]
    End,
    Earlier,
    Loading(RequestId),
    Failed,
}

/// One agent. The input order determines sibling order.
#[derive(Debug)]
pub struct AgentNode {
    id: u64,
    parent: Option<u64>,
    name: String,
    phase: RunPhase,
    history: History,
}

impl AgentNode {
    /// A top-level agent with a stable ID.
    pub fn new(id: u64, name: impl Into<String>, phase: RunPhase) -> Self {
        Self {
            id,
            parent: None,
            name: name.into(),
            phase,
            history: History::End,
        }
    }
    /// Identify a parent, which may follow this node in the input.
    #[must_use]
    pub fn parent(mut self, parent: u64) -> Self {
        self.parent = Some(parent);
        self
    }
    /// Enable fetching earlier turns for this agent.
    #[must_use]
    pub fn earlier(mut self, available: bool) -> Self {
        self.history = if available {
            History::Earlier
        } else {
            History::End
        };
        self
    }
    /// Stable agent ID.
    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }
    /// Immediate parent, or none at the root.
    #[must_use]
    pub fn parent_id(&self) -> Option<u64> {
        self.parent
    }
    /// Current status.
    #[must_use]
    pub fn phase(&self) -> RunPhase {
        self.phase
    }
    /// Display name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Whether a page request is in flight.
    #[must_use]
    pub fn loading(&self) -> bool {
        matches!(self.history, History::Loading(_))
    }
}

/// Worker ticket for a page of earlier messages. Prepend a page to
/// [`crate::Transcript`] only after [`AgentForest::finish`] accepts the ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryRequest {
    /// Agent to load.
    pub agent: u64,
    token: RequestId,
}

/// How a history page request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryOutcome {
    /// A page arrived and the agent still has earlier turns.
    More,
    /// The earliest page has arrived.
    Complete,
    /// The host cancelled the request. Another load can start.
    Cancelled,
    /// Show a retry action.
    Failed,
}

/// Stable row intents. Reapply to the same forest in the reducer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentIntent {
    /// Select a visible row.
    Select(u64),
    /// Expand or collapse children.
    Toggle(u64),
    /// Fetch earlier turns for one agent.
    Earlier(u64),
}

#[derive(Debug)]
struct Nodes(Vec<AgentNode>);
impl CellSource for Nodes {
    fn row_count(&self) -> usize {
        self.0.len()
    }
    fn row_id(&self, row: usize) -> u64 {
        self.0[row].id
    }
    fn cell(&self, _: usize, _: u64) -> CellValue<'_> {
        CellValue::Empty
    }
}
impl TreeSource for Nodes {
    fn link(&self, row: usize) -> RowLink {
        RowLink {
            parent: self.0[row].parent,
            detail: None,
        }
    }
}

/// Indexed hierarchy and in-flight history requests. Rows remain keyed
/// by agent ID after collapse or expansion.
#[derive(Debug)]
pub struct AgentForest {
    nodes: Nodes,
    index: HashMap<u64, usize>,
    tree: TableTree,
    selected: Option<u64>,
}

impl AgentForest {
    /// Validate unique IDs, parents and cycles without traversing recursively.
    ///
    /// # Errors
    /// Returns the invalid relationship reported by [`TableTree`].
    pub fn new(nodes: Vec<AgentNode>) -> Result<Self, TreeError> {
        let nodes = Nodes(nodes);
        let mut tree = TableTree::default();
        let projection = TableModel::new(&nodes, []).expect("no columns to duplicate");
        tree.project(&nodes, &projection, false)?;
        let index = nodes.0.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
        let mut result = Self {
            nodes,
            index,
            tree,
            selected: None,
        };
        result.selected = result.row(0).map(AgentNode::id);
        Ok(result)
    }

    /// Replace the hierarchy atomically, preserving selection and collapsed
    /// branches by ID. All outstanding history tickets become stale.
    ///
    /// # Errors
    /// Leaves the old hierarchy untouched on invalid input.
    pub fn replace(&mut self, nodes: Vec<AgentNode>) -> Result<(), TreeError> {
        let mut next = Self::new(nodes)?;
        next.tree.restore(
            self.tree
                .collapsed()
                .filter(|id| next.index.contains_key(id)),
            [],
        );
        if let Some(id) = self
            .selected
            .filter(|&id| next.rows().row_index(id).is_some())
        {
            next.selected = Some(id);
        }
        *self = next;
        Ok(())
    }
    fn rows(&self) -> TreeRows<'_> {
        self.tree.view(&self.nodes)
    }
    /// Visible row count after disclosure.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows().row_count()
    }
    /// Whether there are no agents.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.0.is_empty()
    }
    /// Row in display order.
    #[must_use]
    pub fn row(&self, index: usize) -> Option<&AgentNode> {
        self.nodes.0.get(self.rows().source_row(index)?)
    }
    /// Display position by stable ID. Hidden or absent agents have no row.
    #[must_use]
    pub fn position(&self, id: u64) -> Option<usize> {
        self.rows().row_index(id)
    }
    /// Find any agent, including one hidden by a collapsed ancestor.
    #[must_use]
    pub fn get(&self, id: u64) -> Option<&AgentNode> {
        self.nodes.0.get(*self.index.get(&id)?)
    }
    fn get_mut(&mut self, id: u64) -> Option<&mut AgentNode> {
        self.nodes.0.get_mut(*self.index.get(&id)?)
    }
    /// Update a running child without rebuilding the hierarchy.
    pub fn set_phase(&mut self, id: u64, phase: RunPhase) -> bool {
        let Some(node) = self.get_mut(id) else {
            return false;
        };
        node.phase = phase;
        true
    }
    /// Selected ID, suitable for a detail pane.
    #[must_use]
    pub fn selected(&self) -> Option<u64> {
        self.selected
    }
    /// First row that keeps selection visible while retaining the previous scroll position.
    #[must_use]
    pub fn reveal(&self, offset: usize, height: u16) -> usize {
        let height = usize::from(height).max(1);
        let i = self.selected.and_then(|id| self.position(id)).unwrap_or(0);
        offset
            .min(self.len().saturating_sub(height))
            .min(i)
            .max(i.saturating_sub(height - 1))
    }
    /// Select, toggle or load a page. Expanding a branch requests earlier
    /// history if advertised. Only one load can be pending per agent.
    #[must_use]
    pub fn apply(&mut self, intent: AgentIntent) -> Option<HistoryRequest> {
        let id = match intent {
            AgentIntent::Select(id) | AgentIntent::Toggle(id) | AgentIntent::Earlier(id) => id,
        };
        self.rows().row_index(id)?;
        self.selected = Some(id);
        match intent {
            AgentIntent::Select(_) => return None,
            AgentIntent::Toggle(_) => {
                if !self.tree.toggle(id)? {
                    return None;
                }
            }
            AgentIntent::Earlier(_) => {}
        }
        let node = self.get_mut(id)?;
        if !matches!(node.history, History::Earlier | History::Failed) {
            return None;
        }
        let token = RequestId::next();
        node.history = History::Loading(token);
        Some(HistoryRequest { agent: id, token })
    }

    /// Invalidate pending page loads when a host stops a run or disconnects.
    /// Newly requested pages get distinct tickets.
    pub fn cancel_history(&mut self) -> usize {
        let mut count = 0;
        for node in &mut self.nodes.0 {
            if node.loading() {
                node.history = History::Earlier;
                count += 1;
            }
        }
        count
    }

    /// Mark the worker done. Returns false for an old, cancelled or duplicate result.
    #[must_use]
    pub fn finish(&mut self, request: HistoryRequest, outcome: HistoryOutcome) -> bool {
        let Some(node) = self.get_mut(request.agent) else {
            return false;
        };
        if node.history != History::Loading(request.token) {
            return false;
        }
        node.history = match outcome {
            HistoryOutcome::More | HistoryOutcome::Cancelled => History::Earlier,
            HistoryOutcome::Complete => History::End,
            HistoryOutcome::Failed => History::Failed,
        };
        true
    }
}

#[derive(Clone, Copy)]
enum Fetch {
    Earlier,
    Retry,
}
impl Button for Fetch {
    fn label(self) -> &'static str {
        match self {
            Self::Earlier => "Earlier",
            Self::Retry => "Retry",
        }
    }
}

struct Row<'a> {
    node: &'a AgentNode,
    depth: u16,
    expanded: Option<bool>,
    actions: Actions<Fetch, 1>,
}

/// A window into the agent hierarchy. Pair the selected ID with an
/// [`crate::AgentCard`] and [`crate::Transcript`] in the detail pane.
#[derive(Debug, Clone, Copy)]
pub struct AgentTree<'a> {
    forest: &'a AgentForest,
    offset: usize,
    style: Style,
    highlight: Style,
}

impl<'a> AgentTree<'a> {
    /// Start at the top with the current agent highlighted.
    pub fn new(forest: &'a AgentForest) -> Self {
        Self {
            forest,
            offset: 0,
            style: Style::new(),
            highlight: Style::new().add_modifier(Modifier::REVERSED),
        }
    }
    /// First visible row. Use [`AgentForest::reveal`] to follow selection.
    #[must_use]
    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = offset;
        self
    }
    /// Base style and patch for the active row.
    #[must_use]
    pub fn styles(mut self, normal: Style, highlight: Style) -> Self {
        self.style = normal;
        self.highlight = highlight;
        self
    }

    fn row(&self, area: Rect, dy: u16) -> Option<Row<'a>> {
        if dy >= area.height || area.is_empty() {
            return None;
        }
        let i = self.offset.checked_add(usize::from(dy))?;
        let node = self.forest.row(i)?;
        let outline = self.forest.rows().outline(i)?;
        let expanded = match outline.marker {
            TreeMarker::Branch { expanded } => Some(expanded),
            _ => None,
        };
        let fetch = match node.history {
            History::Earlier => Some(Fetch::Earlier),
            History::Failed => Some(Fetch::Retry),
            _ => None,
        };
        let actions = Actions::new(Rect::new(area.x, area.y + dy, area.width, 1), [fetch]);
        // Cap indentation so very deep hierarchies still show a name.
        let depth = (outline
            .depth
            .saturating_add(1)
            .min(usize::from((actions.body.width / 4).max(1)))) as u16;
        Some(Row {
            node,
            depth,
            expanded,
            actions,
        })
    }

    /// Resolve a disclosure marker, history button or row selection by ID.
    #[must_use]
    pub fn intent_at(&self, pos: Position, area: Rect) -> Option<AgentIntent> {
        if !area.contains(pos) {
            return None;
        }
        let row = self.row(area, pos.y - area.y)?;
        let id = row.node.id;
        if row.actions.at(pos).is_some() {
            return Some(AgentIntent::Earlier(id));
        }
        if row.expanded.is_some()
            && row.actions.body.contains(pos)
            && (pos.x - area.x) / 2 == row.depth - 1
        {
            return Some(AgentIntent::Toggle(id));
        }
        Some(AgentIntent::Select(id))
    }

    /// Navigate visible rows, use arrows for disclosure and Enter to
    /// request earlier messages. Apply with [`AgentForest::apply`].
    #[must_use]
    pub fn key(&self, key: KeyCode, area: Rect) -> Option<AgentIntent> {
        let id = self.forest.selected?;
        let rows = self.forest.rows();
        let i = rows.row_index(id)?;
        let last = self.forest.len().checked_sub(1)?;
        let step = usize::from(area.height).max(1);
        let to = match key {
            KeyCode::Up => i.saturating_sub(1),
            KeyCode::Down => i.saturating_add(1).min(last),
            KeyCode::PageUp => i.saturating_sub(step),
            KeyCode::PageDown => i.saturating_add(step).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Left => {
                return if rows.outline(i)?.marker == (TreeMarker::Branch { expanded: true }) {
                    Some(AgentIntent::Toggle(id))
                } else {
                    self.forest.row(i)?.parent.map(AgentIntent::Select)
                };
            }
            KeyCode::Right => match rows.outline(i)?.marker {
                TreeMarker::Branch { expanded: false } => return Some(AgentIntent::Toggle(id)),
                TreeMarker::Branch { expanded: true } => i + 1,
                _ => return None,
            },
            KeyCode::Enter => {
                return matches!(
                    self.forest.row(i)?.history,
                    History::Earlier | History::Failed
                )
                .then_some(AgentIntent::Earlier(id));
            }
            _ => return None,
        };
        Some(AgentIntent::Select(rows.row_id(to)))
    }
}

impl Widget for AgentTree<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        buf.set_style(area, self.style);
        for dy in 0..area.height {
            let Some(row) = self.row(area, dy) else {
                break;
            };
            let selected = self.forest.selected == Some(row.node.id);
            let phase = row.node.phase;
            let spans = [
                Span::styled(phase.label(), Style::new().fg(phase.tint())),
                Span::raw("  "),
                Span::raw(row.node.name()),
                Span::raw(if row.node.loading() {
                    "  · Loading…"
                } else {
                    ""
                }),
            ];
            Tree::from_slice(&[])
                .indent(2)
                .selected(selected.then_some(0))
                .highlight_style(self.highlight)
                .render_span_rows(
                    row.actions.body,
                    buf,
                    std::iter::once((row.depth, row.expanded, spans)),
                );
            row.actions.paint(buf, self.style);
        }
    }
}
