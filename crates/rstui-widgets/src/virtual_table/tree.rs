//! Flat records with parent IDs and independent detail rows.

use super::{CellSource, CellValue, TableModel};
use rstui_core::{Buffer, Modifier, Position, Rect, Style};
use std::collections::{HashMap, HashSet};

/// Parent and optional detail key for one record. Root rows have no parent.
/// A detail key must be unique among both records and other details.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowLink {
    /// Parent record ID. Children can come before parents in the source.
    pub parent: Option<u64>,
    /// Optional extra row shown just after the record.
    pub detail: Option<u64>,
}

/// Source for a hierarchy. Return child and detail information for original
/// source indices. Only visible detail cells are read during a frame.
pub trait TreeSource: CellSource {
    /// Relationship to other records.
    fn link(&self, row: usize) -> RowLink;
    /// A cell in the auxiliary row. The index identifies the owning record.
    fn detail(&self, _row: usize, _column: u64) -> CellValue<'_> {
        CellValue::Empty
    }
}

/// A failed projection leaves the view empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeError {
    /// Data or order changed since the input projection.
    Stale,
    /// Record and detail IDs must be unique.
    Duplicate(u64),
    /// No matching record in the projection.
    MissingParent(u64),
    /// The parent graph contains a cycle.
    Cycle,
}
impl std::fmt::Display for TreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => f.write_str("input projection is stale"),
            Self::Duplicate(id) => write!(f, "duplicate tree row ID {id}"),
            Self::MissingParent(id) => write!(f, "missing parent record {id}"),
            Self::Cycle => f.write_str("cycle in tree rows"),
        }
    }
}
impl std::error::Error for TreeError {}

/// Presentation of an indented cell. The marker travels with the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeMarker {
    /// Expanded or collapsed child records.
    Branch {
        /// True if descendants are visible.
        expanded: bool,
    },
    /// An ordinary record with no children.
    Leaf,
    /// Extra information about the parent.
    Detail,
}
/// Indentation and disclosure glyph for a tree column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowOutline {
    /// Zero-based nesting depth.
    pub depth: usize,
    /// Disclosure state.
    pub marker: TreeMarker,
}

impl RowOutline {
    pub(super) fn draw(self, buf: &mut Buffer, rect: &mut Rect, skip: &mut usize) {
        let offset = self.depth.saturating_mul(2);
        if let Some(dx) = offset
            .checked_sub(*skip)
            .filter(|&dx| dx < rect.width as usize)
        {
            let ch = match self.marker {
                TreeMarker::Branch { expanded: true } => '▾',
                TreeMarker::Branch { expanded: false } => '▸',
                TreeMarker::Detail => '↳',
                TreeMarker::Leaf => ' ',
            };
            buf.set_cell(Position::new(rect.x + dx as u16, rect.y), ch, Style::new());
        }
        let indent = offset.saturating_add(2);
        let delta = indent.saturating_sub(*skip).min(rect.width as usize) as u16;
        rect.x += delta;
        rect.width -= delta;
        *skip = skip.saturating_sub(indent);
    }
}

#[derive(Debug, Clone, Copy)]
struct Node {
    source: usize,
    id: u64,
    link: RowLink,
    child: Option<usize>,
    next: Option<usize>,
    depth: usize,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    id: u64,
    node: usize,
    outline: RowOutline,
}

/// Flatten a forest once after changing the query or data. An iterative
/// traversal supports deep or unordered input. Each sibling list follows the
/// input projection. Toggling visibility reuses its order and record keys.
#[derive(Debug, Default, Clone)]
pub struct TableTree {
    current: Option<(usize, u64)>,
    revision: u64,
    nodes: Vec<Node>,
    keys: HashMap<u64, usize>,
    order: Vec<usize>,
    stack: Vec<(usize, usize)>,
    visible: Vec<Entry>,
    positions: HashMap<u64, usize>,
    collapsed: HashSet<u64>,
    open: HashSet<u64>,
}
impl TableTree {
    /// Build from the filtered and sorted model. Use `promote_orphans` for
    /// search results that intentionally exclude parents. Otherwise missing
    /// parent records are errors. Children and detail rows start expanded
    /// and closed respectively. Existing choices survive reprojection.
    pub fn project<S: TreeSource>(
        &mut self,
        source: &S,
        input: &TableModel,
        promote_orphans: bool,
    ) -> Result<(), TreeError> {
        self.current = None;
        self.nodes.clear();
        self.keys.clear();
        self.order.clear();
        self.stack.clear();
        self.visible.clear();
        self.positions.clear();
        if !input.current(source) {
            return Err(TreeError::Stale);
        }
        for i in 0..input.len() {
            let row = input.source_row(i).expect("in bounds");
            let id = source.row_id(row);
            let link = source.link(row);
            for key in [Some(id), link.detail].into_iter().flatten() {
                if self.keys.insert(key, i).is_some() {
                    return Err(TreeError::Duplicate(key));
                }
            }
            self.nodes.push(Node {
                source: row,
                id,
                link,
                child: None,
                next: None,
                depth: 0,
            });
        }
        let mut roots = None;
        for i in (0..self.nodes.len()).rev() {
            let mut next = &mut roots;
            if let Some(parent) = self.nodes[i].link.parent {
                if let Some(&p) = self
                    .keys
                    .get(&parent)
                    .filter(|&&p| self.nodes[p].id == parent)
                {
                    next = &mut self.nodes[p].child;
                } else if !promote_orphans {
                    return Err(TreeError::MissingParent(parent));
                }
            }
            let sibling = next.replace(i);
            self.nodes[i].next = sibling;
        }
        if let Some(root) = roots {
            self.stack.push((root, 0));
        }
        while let Some((i, depth)) = self.stack.pop() {
            self.order.push(i);
            let node = &mut self.nodes[i];
            node.depth = depth;
            if let Some(next) = node.next {
                self.stack.push((next, depth));
            }
            if let Some(child) = node.child {
                self.stack.push((child, depth + 1));
            }
        }
        if self.order.len() != self.nodes.len() {
            return Err(TreeError::Cycle);
        }
        self.current = Some((source.row_count(), source.revision()));
        self.refresh();
        Ok(())
    }

    fn refresh(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.visible.clear();
        self.positions.clear();
        let mut hidden_below = usize::MAX;
        for &i in &self.order {
            let n = self.nodes[i];
            if n.depth > hidden_below {
                continue;
            }
            hidden_below = usize::MAX;
            let marker = if n.child.is_some() {
                let expanded = !self.collapsed.contains(&n.id);
                if !expanded {
                    hidden_below = n.depth;
                }
                TreeMarker::Branch { expanded }
            } else {
                TreeMarker::Leaf
            };
            self.positions.insert(n.id, self.visible.len());
            self.visible.push(Entry {
                id: n.id,
                node: i,
                outline: RowOutline {
                    depth: n.depth,
                    marker,
                },
            });
            if let Some(id) = n.link.detail.filter(|_| self.open.contains(&n.id)) {
                self.positions.insert(id, self.visible.len());
                self.visible.push(Entry {
                    id,
                    node: i,
                    outline: RowOutline {
                        depth: n.depth + 1,
                        marker: TreeMarker::Detail,
                    },
                });
            }
        }
    }
    fn record(&self, id: u64) -> Option<&Node> {
        self.current?;
        self.nodes.get(*self.keys.get(&id)?).filter(|n| n.id == id)
    }
    /// Toggle children by record ID. Returns the new expanded state for
    /// branches. Detail visibility is independent of child visibility.
    pub fn toggle(&mut self, id: u64) -> Option<bool> {
        self.record(id)?.child?;
        let expanded = self.collapsed.remove(&id);
        if !expanded {
            self.collapsed.insert(id);
        }
        self.refresh();
        Some(expanded)
    }
    /// Toggle the extra row by record ID. Returns whether it's open,
    /// or `None` if there is no detail row.
    pub fn toggle_detail(&mut self, id: u64) -> Option<bool> {
        self.record(id)?.link.detail?;
        let open = !self.open.remove(&id);
        if open {
            self.open.insert(id);
        }
        self.refresh();
        Some(open)
    }
    /// Restore visibility by stable record IDs, e.g. from saved preferences.
    pub fn restore(
        &mut self,
        collapsed: impl IntoIterator<Item = u64>,
        open: impl IntoIterator<Item = u64>,
    ) {
        self.collapsed.clear();
        self.collapsed.extend(collapsed);
        self.open.clear();
        self.open.extend(open);
        if self.current.is_some() {
            self.refresh();
        }
    }
    /// Collapsed parent IDs, including hidden descendants.
    pub fn collapsed(&self) -> impl Iterator<Item = u64> + '_ {
        self.collapsed.iter().copied()
    }
    /// Record IDs with open details.
    pub fn details(&self) -> impl Iterator<Item = u64> + '_ {
        self.open.iter().copied()
    }
    /// Access the visible projection. Changes to the source revision or
    /// length invalidate this view until the next successful projection.
    #[must_use]
    pub fn view<'a>(&'a self, source: &'a dyn TreeSource) -> TreeRows<'a> {
        TreeRows { tree: self, source }
    }
}

/// Use this borrowed view as a new table's `CellSource`. Set
/// [`VirtualTable::tree_column`](super::VirtualTable::tree_column) to display
/// the hierarchy.
#[derive(Clone, Copy)]
pub struct TreeRows<'a> {
    tree: &'a TableTree,
    source: &'a dyn TreeSource,
}
impl TreeRows<'_> {
    fn current(&self) -> bool {
        self.tree.current == Some((self.source.row_count(), self.source.revision()))
    }
    fn entry(&self, row: usize) -> Option<&Entry> {
        self.tree.visible.get(row).filter(|_| self.current())
    }
    /// Source index of a record or of the owner of a detail row.
    #[must_use]
    pub fn source_row(&self, row: usize) -> Option<usize> {
        Some(self.tree.nodes[self.entry(row)?.node].source)
    }
}
impl CellSource for TreeRows<'_> {
    fn row_count(&self) -> usize {
        if self.current() {
            self.tree.visible.len()
        } else {
            0
        }
    }
    fn revision(&self) -> u64 {
        self.tree.revision
    }
    fn row_id(&self, row: usize) -> u64 {
        self.tree.visible[row].id
    }
    fn row_index(&self, id: u64) -> Option<usize> {
        if self.current() {
            self.tree.positions.get(&id).copied()
        } else {
            None
        }
    }
    fn outline(&self, row: usize) -> Option<RowOutline> {
        Some(self.entry(row)?.outline)
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        let Some(entry) = self.entry(row) else {
            return CellValue::Empty;
        };
        let source = self.tree.nodes[entry.node].source;
        if entry.outline.marker == TreeMarker::Detail {
            self.source.detail(source, column)
        } else {
            self.source.cell(source, column)
        }
    }
    fn style(&self, row: usize, column: u64) -> Style {
        let Some(entry) = self.entry(row) else {
            return Style::new();
        };
        if entry.outline.marker == TreeMarker::Detail {
            Style::new().add_modifier(Modifier::ITALIC)
        } else {
            self.source
                .style(self.tree.nodes[entry.node].source, column)
        }
    }
    fn compare(&self, column: u64, a: CellValue<'_>, b: CellValue<'_>) -> std::cmp::Ordering {
        self.source.compare(column, a, b)
    }
}
