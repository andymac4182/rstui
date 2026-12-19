//! Radial partitions of a preorder forest with drill-down by stable ID.
use super::{PolarArea, region::RegionMap};
use rstui_core::{Buffer, Position, Style};
use std::collections::HashMap;

/// One preorder row. Siblings follow input order. Supply a node's own
/// weight, excluding all descendants. Groups may have zero weight.
#[derive(Debug, Clone, Copy)]
pub struct SunNode {
    /// Stable, unique node ID.
    pub id: u64,
    /// Roots start at zero. Children increase the previous depth by one.
    pub depth: usize,
    /// Weight contributed by this record alone.
    pub weight: u64,
    /// Fill for this node's sector.
    pub style: Style,
    /// Fill glyph. Use a distinct pattern for monochrome output.
    pub symbol: char,
}

impl SunNode {
    /// Make a new node with a solid fill.
    #[must_use]
    pub const fn new(id: u64, depth: usize, weight: u64, style: Style) -> Self {
        Self {
            id,
            depth,
            weight,
            style,
            symbol: '█',
        }
    }
    /// Select a custom fill symbol.
    #[must_use]
    pub const fn symbol(mut self, symbol: char) -> Self {
        self.symbol = symbol;
        self
    }
}

/// Invalid layout input. A failed preparation clears the visible layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SunError {
    /// Repeated node ID.
    Duplicate(u64),
    /// A node with this ID skipped a parent level.
    Depth(u64),
    /// The requested root ID wasn't present.
    Missing(u64),
}
impl std::fmt::Display for SunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Duplicate(id) => write!(f, "duplicate node {id}"),
            Self::Depth(id) => write!(f, "node {id} skips a level"),
            Self::Missing(id) => write!(f, "missing root {id}"),
        }
    }
}
impl std::error::Error for SunError {}

#[derive(Debug, Clone)]
struct Branch {
    row: SunNode,
    parent: Option<usize>,
    total: u128,
    offset: u128,
    next: u128,
}

/// A reusable, depth-indexed hierarchy. Prepare after a data, root or
/// layout change. Changing the selection only repaints the stored runs.
#[derive(Debug, Clone, Default)]
pub struct Sunburst {
    area: Option<PolarArea>,
    nodes: Vec<Branch>,
    keys: HashMap<u64, usize>,
    stack: Vec<usize>,
    rings: Vec<(usize, usize)>,
    map: RegionMap,
}

impl Sunburst {
    /// Build a forest or drill into one subtree. A focused root occupies
    /// the innermost ring. Angles are proportional to subtree totals.
    /// The radial and angular scales are used by other layers. This mark
    /// fills the available sweep and divides it into equal-width rings.
    pub fn prepare(
        &mut self,
        area: PolarArea,
        rows: impl IntoIterator<Item = SunNode>,
        root: Option<u64>,
    ) -> Result<(), SunError> {
        self.area = None;
        self.nodes.clear();
        self.map.clear();
        self.keys.clear();
        self.stack.clear();
        self.rings.clear();
        for row in rows {
            if row.depth > self.stack.len() {
                return Err(SunError::Depth(row.id));
            }
            self.stack.truncate(row.depth);
            let i = self.nodes.len();
            if self.keys.insert(row.id, i).is_some() {
                return Err(SunError::Duplicate(row.id));
            }
            self.nodes.push(Branch {
                row,
                parent: self.stack.last().copied(),
                total: u128::from(row.weight),
                offset: 0,
                next: 0,
            });
            self.stack.push(i);
        }
        // Iterative postorder aggregation works for very deep trees.
        let mut total = 0;
        for i in (0..self.nodes.len()).rev() {
            let value = self.nodes[i].total;
            if let Some(parent) = self.nodes[i].parent {
                self.nodes[parent].total += value;
            } else {
                total += value;
            }
        }
        let (start, depth, end) = if let Some(id) = root {
            let &i = self.keys.get(&id).ok_or(SunError::Missing(id))?;
            let d = self.nodes[i].row.depth;
            total = self.nodes[i].total;
            let end = (i + 1..self.nodes.len())
                .find(|&n| self.nodes[n].row.depth <= d)
                .unwrap_or(self.nodes.len());
            (i, d, end)
        } else {
            (0, 0, self.nodes.len())
        };

        self.area = Some(area);
        if total == 0 {
            return Ok(());
        }
        let mut roots = 0;
        let mut levels = 0;
        for i in start..end {
            let weight = self.nodes[i].total;
            if weight == 0 {
                continue;
            }
            let cursor = if let Some(parent) = self.nodes[i].parent.filter(|&p| p >= start) {
                &mut self.nodes[parent].next
            } else {
                &mut roots
            };
            let offset = *cursor;
            *cursor += weight;
            let n = &mut self.nodes[i];
            n.offset = offset;
            n.next = offset;
            let d = n.row.depth - depth;
            self.rings.push((d, i));
            levels = levels.max(d + 1);
        }
        self.rings.sort_unstable();
        let Self {
            nodes, rings, map, ..
        } = self;
        map.prepare(area.rect(), |p| {
            let (a, r) = area.fractions(p)?;
            let d = ((r * levels as f64) as usize).min(levels - 1);
            let unit = ((a * total as f64) as u128).min(total - 1);
            let slot = rings.partition_point(|&(level, i)| {
                level < d || level == d && nodes[i].offset + nodes[i].total <= unit
            });
            let &(level, i) = rings.get(slot)?;
            (level == d && nodes[i].offset <= unit).then_some(i)
        });
        Ok(())
    }

    /// Visible node at a terminal cell. Unassigned portions of a ring
    /// (including a parent's own weight) are transparent.
    #[must_use]
    pub fn hit_test(&self, pos: Position) -> Option<u64> {
        Some(self.nodes[self.map.hit_test(pos)?].row.id)
    }

    /// Retrieve the sum of a node and its descendants, including nodes
    /// outside the current focus.
    #[must_use]
    pub fn total(&self, id: u64) -> Option<u128> {
        self.area?;
        Some(self.nodes[*self.keys.get(&id)?].total)
    }

    /// Parent for a drill-out action.
    #[must_use]
    pub fn parent(&self, id: u64) -> Option<u64> {
        self.area?;
        let parent = self.nodes[*self.keys.get(&id)?].parent?;
        Some(self.nodes[parent].row.id)
    }

    pub(super) fn paint(
        &self,
        area: PolarArea,
        buf: &mut Buffer,
        focus: Option<u64>,
        style: Style,
    ) {
        if self.area != Some(area) {
            return;
        }
        for &(rect, i) in self.map.runs() {
            let row = self.nodes[i].row;
            let ink = if focus == Some(row.id) {
                row.style.patch(style)
            } else {
                row.style
            };
            buf.paint_region(rect, row.symbol, ink);
        }
    }
}
