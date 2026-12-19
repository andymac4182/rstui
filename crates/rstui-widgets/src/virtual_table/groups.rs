//! Group the result of a table query before paging and scrolling.

use super::{CellSource, CellValue, TableModel};
use rstui_core::{Modifier, Style};
use std::{
    collections::{HashMap, HashSet},
    fmt::{self, Write},
};

/// Per-column summary shown in a group header. A group label takes
/// precedence over a summary in the same column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aggregate {
    /// All matching leaf records, including those with missing values.
    Count,
    /// Sum of finite numeric cells. Integer-only sums remain exact.
    /// An empty set or a result outside the cell type renders blank.
    Sum,
    /// Average of finite numeric cells, or blank for an empty set.
    Mean,
    /// First minimum nonblank value, using the source's comparison.
    Min,
    /// First maximum nonblank value, using the source's comparison.
    Max,
}

#[derive(Debug, Clone, Copy, Default)]
struct Fold {
    integers: i128,
    numbers: Option<f64>,
    count: usize,
    best: Option<usize>,
}

impl Fold {
    fn add(&mut self, source: &dyn CellSource, row: usize, column: u64, op: Aggregate) {
        if op == Aggregate::Count {
            self.count += 1;
            return;
        }
        let value = source.cell(row, column);
        match op {
            Aggregate::Sum | Aggregate::Mean => {
                match value {
                    CellValue::Integer(v) => self.integers += i128::from(v),
                    CellValue::Number(v) if v.is_finite() => *self.numbers.get_or_insert(0.) += v,
                    _ => return,
                }
                self.count += 1;
            }
            Aggregate::Min | Aggregate::Max
                if value != CellValue::Empty
                    && self.best.is_none_or(|index| {
                        let cmp = source.compare(column, value, source.cell(index, column));
                        if op == Aggregate::Min {
                            cmp.is_lt()
                        } else {
                            cmp.is_gt()
                        }
                    }) =>
            {
                self.best = Some(row);
            }
            _ => {}
        }
    }

    fn result(self, source: &dyn CellSource, column: u64, op: Aggregate) -> CellValue<'_> {
        use CellValue::*;
        match op {
            Aggregate::Count => i64::try_from(self.count).map_or(Empty, Integer),
            Aggregate::Min | Aggregate::Max => {
                self.best.map_or(Empty, |row| source.cell(row, column))
            }
            _ if self.count == 0 => Empty,
            Aggregate::Sum if self.numbers.is_none() => {
                i64::try_from(self.integers).map_or(Empty, Integer)
            }
            Aggregate::Sum | Aggregate::Mean => {
                let sum = self.integers as f64 + self.numbers.unwrap_or_default();
                let result = if op == Aggregate::Mean {
                    sum / self.count as f64
                } else {
                    sum
                };
                if result.is_finite() {
                    Number(result)
                } else {
                    Empty
                }
            }
        }
    }
}

/// Invalid input for a group projection. On error no stale view is exposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupError {
    /// Reproject the input model after changing the data.
    Stale,
    /// A group ID was shared across parents, columns, or with a leaf.
    Duplicate(u64),
}

impl fmt::Display for GroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale => f.write_str("stale table projection"),
            Self::Duplicate(id) => write!(f, "group ID {id} conflicts with another row or group"),
        }
    }
}
impl std::error::Error for GroupError {}

/// Metadata for one group. Totals always include collapsed children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupHeader {
    /// Stable ID returned by the caller's group key function.
    pub id: u64,
    /// Label column at this level.
    pub column: u64,
    /// Zero-based nesting level.
    pub depth: usize,
    /// Number of matching records under this group.
    pub count: usize,
    /// Whether this header is hiding its children.
    pub collapsed: bool,
}

#[derive(Debug, Clone, Copy)]
enum Row {
    Group(usize),
    Item { source: usize, id: u64 },
}

#[derive(Debug, Clone)]
struct Group {
    header: GroupHeader,
    parent: Option<usize>,
    first: usize,
    label: String,
    children: Vec<Row>,
    totals: Vec<Fold>,
}

impl Group {
    fn title(&mut self, source: &dyn CellSource) {
        self.label.clear();
        let h = self.header;
        self.label.push(if h.collapsed { '▸' } else { '▾' });
        self.label.push(' ');
        source.cell(self.first, h.column).with_text(|value| {
            self.label
                .push_str(if value.is_empty() { "—" } else { value });
        });
        write!(self.label, " ({})", h.count).unwrap();
    }
}

/// An explicit reducer-side stage between the filtered, ordered input
/// [`TableModel`] and a virtual table's display model. Rows need not be
/// contiguous. Groups and records keep their first-seen order within
/// each parent. Values stay in the caller's [`CellSource`].
///
/// ```
/// use rstui_widgets::virtual_table::*;
/// struct Jobs;
/// impl CellSource for Jobs {
///     fn row_count(&self) -> usize { 10_000 }
///     fn cell(&self, i: usize, column: u64) -> CellValue<'_> {
///         if column == 1 { CellValue::Text(["Build", "Test"][i % 2]) }
///         else { CellValue::Integer(1) }
///     }
/// }
/// let columns = || [Column::new(1, "Team", 22), Column::new(2, "Jobs", 8)];
/// let input = TableModel::new(&Jobs, columns())?;
/// let mut groups = TableGroups::default();
/// groups.project(&Jobs, &input, &[1], &[(2, Aggregate::Sum)],
///     |row, _| 10_000 + (row % 2) as u64)?;
/// let rows = groups.view(&Jobs);
/// let mut display = TableModel::new(&rows, columns())?;
/// assert_eq!(rows.cell(0, 2), CellValue::Integer(5_000));
/// assert!(groups.toggle(10_000));
/// let rows = groups.view(&Jobs);
/// display.project(&rows, TableQuery::default());
/// assert_eq!(display.len(), 5_002);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Default, Clone)]
pub struct TableGroups {
    source: Option<(usize, u64)>,
    revision: u64,
    levels: usize,
    groups: Vec<Group>,
    keys: HashMap<u64, usize>,
    summaries: Vec<(u64, Aggregate)>,
    collapsed: HashSet<u64>,
    roots: Vec<Row>,
    pending: Vec<Row>,
    visible: Vec<Row>,
    positions: HashMap<u64, usize>,
}

impl TableGroups {
    /// Group only records in the current input projection. Each level is a
    /// label column. Return the same group ID for records in the same group
    /// and distinct IDs across parent paths, columns and records. The key
    /// function receives the original row index and the label column ID.
    /// The first record supplies the label, so keys can also represent bins.
    ///
    /// Work is linear in matching rows times levels and summaries. Run on
    /// query or data changes. Collapsing a group only changes visibility.
    /// Use a separate [`TableModel`] with an empty query for the output.
    pub fn project(
        &mut self,
        source: &dyn CellSource,
        input: &TableModel,
        levels: &[u64],
        summaries: &[(u64, Aggregate)],
        mut key: impl FnMut(usize, u64) -> u64,
    ) -> Result<(), GroupError> {
        self.source = None;
        self.keys.clear();
        self.roots.clear();
        self.positions.clear();
        self.visible.clear();
        if !input.current(source) {
            return Err(GroupError::Stale);
        }
        self.levels = levels.len();
        self.summaries.clear();
        self.summaries.extend_from_slice(summaries);
        for index in 0..input.len() {
            let row = input.source_row(index).expect("in bounds");
            let mut parent = None;
            for (depth, &column) in levels.iter().enumerate() {
                let id = key(row, column);
                let index = if let Some(&i) = self.keys.get(&id) {
                    let g = &self.groups[i];
                    if g.parent != parent || g.header.column != column {
                        return Err(GroupError::Duplicate(id));
                    }
                    i
                } else {
                    let i = self.keys.len();
                    self.keys.insert(id, i);
                    let header = GroupHeader {
                        id,
                        column,
                        depth,
                        count: 0,
                        collapsed: self.collapsed.contains(&id),
                    };
                    if i == self.groups.len() {
                        self.groups.push(Group {
                            header,
                            parent,
                            first: row,
                            label: String::new(),
                            children: Vec::new(),
                            totals: Vec::new(),
                        });
                    }
                    let g = &mut self.groups[i];
                    g.header = header;
                    g.parent = parent;
                    g.first = row;
                    g.children.clear();
                    g.totals.clear();
                    g.totals.resize(summaries.len(), Fold::default());
                    self.append(parent, Row::Group(i));
                    i
                };
                let g = &mut self.groups[index];
                g.header.count += 1;
                for (state, &(col, op)) in g.totals.iter_mut().zip(summaries) {
                    state.add(source, row, col, op);
                }
                parent = Some(index);
            }
            self.append(
                parent,
                Row::Item {
                    source: row,
                    id: source.row_id(row),
                },
            );
        }
        self.groups.truncate(self.keys.len());
        for g in &mut self.groups {
            // Validate hidden records as well as the currently visible ones.
            for &child in &g.children {
                if let Row::Item { id, .. } = child {
                    if self.keys.contains_key(&id) {
                        return Err(GroupError::Duplicate(id));
                    }
                }
            }
            g.title(source);
        }
        self.source = Some((source.row_count(), source.revision()));
        self.flatten();
        Ok(())
    }

    fn append(&mut self, parent: Option<usize>, row: Row) {
        match parent {
            Some(i) => self.groups[i].children.push(row),
            None => self.roots.push(row),
        }
    }

    // Iterative so deeply nested sources need no recursive calls.
    fn flatten(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.visible.clear();
        self.positions.clear();
        self.pending.clear();
        self.pending.extend(self.roots.iter().rev().copied());
        while let Some(row) = self.pending.pop() {
            let id = match row {
                Row::Group(index) => {
                    let g = &self.groups[index];
                    if !g.header.collapsed {
                        self.pending.extend(g.children.iter().rev().copied());
                    }
                    g.header.id
                }
                Row::Item { id, .. } => id,
            };
            self.positions.insert(id, self.visible.len());
            self.visible.push(row);
        }
    }

    /// Current group metadata by stable ID, including hidden subgroups.
    #[must_use]
    pub fn header(&self, id: u64) -> Option<GroupHeader> {
        self.source?;
        Some(self.groups[*self.keys.get(&id)?].header)
    }

    /// Toggle an existing group. Project the display model against
    /// [`Self::view`] again before rendering. Unknown IDs return false.
    pub fn toggle(&mut self, id: u64) -> bool {
        let Some(&i) = self.keys.get(&id).filter(|_| self.source.is_some()) else {
            return false;
        };
        let g = &mut self.groups[i];
        g.header.collapsed = !g.header.collapsed;
        if g.header.collapsed {
            self.collapsed.insert(id);
            g.label.replace_range(..'▾'.len_utf8(), "▸");
        } else {
            self.collapsed.remove(&id);
            g.label.replace_range(..'▸'.len_utf8(), "▾");
        }
        self.flatten();
        true
    }

    /// Collapsed IDs include groups hidden by filters. Clear the set with
    /// [`Self::set_collapsed`] when replacing the dataset.
    pub fn collapsed(&self) -> impl Iterator<Item = u64> + '_ {
        self.collapsed.iter().copied()
    }

    /// Restore a saved set of collapsed group IDs, or pass an empty iterator
    /// to expand all groups. Can be called before the first projection.
    pub fn set_collapsed(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.collapsed.clear();
        self.collapsed.extend(ids);
        if self.source.is_some() {
            for g in &mut self.groups {
                g.header.collapsed = self.collapsed.contains(&g.header.id);
                g.label
                    .replace_range(..'▸'.len_utf8(), if g.header.collapsed { "▸" } else { "▾" });
            }
            self.flatten();
        }
    }

    /// Borrow already grouped rows. A changed source length or revision
    /// exposes zero rows until the next successful [`Self::project`].
    #[must_use]
    pub fn view<'a>(&'a self, source: &'a dyn CellSource) -> GroupView<'a> {
        GroupView {
            groups: self,
            source,
        }
    }
}

/// Borrowed grouped rows with constant-time stable-ID navigation. Use this
/// as the source of a [`VirtualTable`](super::VirtualTable).
#[derive(Clone, Copy)]
pub struct GroupView<'a> {
    source: &'a dyn CellSource,
    groups: &'a TableGroups,
}

impl GroupView<'_> {
    fn current(&self) -> bool {
        self.groups.source == Some((self.source.row_count(), self.source.revision()))
    }

    /// Original row index for a displayed record, absent for headers.
    #[must_use]
    pub fn source_row(&self, row: usize) -> Option<usize> {
        match *self.groups.visible.get(row)? {
            Row::Item { source, .. } if self.current() => Some(source),
            _ => None,
        }
    }
}

impl CellSource for GroupView<'_> {
    fn row_count(&self) -> usize {
        if self.current() {
            self.groups.visible.len()
        } else {
            0
        }
    }
    fn revision(&self) -> u64 {
        self.groups.revision
    }
    fn row_id(&self, row: usize) -> u64 {
        match self.groups.visible[row] {
            Row::Item { id, .. } => id,
            Row::Group(i) => self.groups.groups[i].header.id,
        }
    }
    fn row_index(&self, id: u64) -> Option<usize> {
        if self.current() {
            self.groups.positions.get(&id).copied()
        } else {
            None
        }
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        let Some(&entry) = self.groups.visible.get(row).filter(|_| self.current()) else {
            return CellValue::Empty;
        };
        match entry {
            Row::Item { source, .. } => self.source.cell(source, column),
            Row::Group(i) => {
                let g = &self.groups.groups[i];
                if g.header.column == column {
                    return CellValue::Text(&g.label);
                }
                for (fold, &(id, op)) in g.totals.iter().zip(&self.groups.summaries) {
                    if id == column {
                        return fold.result(self.source, column, op);
                    }
                }
                CellValue::Empty
            }
        }
    }
    fn outline(&self, row: usize) -> Option<super::RowOutline> {
        use super::{RowOutline, TreeMarker};
        if !self.current() {
            return None;
        }
        match *self.groups.visible.get(row)? {
            Row::Item { .. } => Some(RowOutline {
                depth: self.groups.levels,
                marker: TreeMarker::Leaf,
            }),
            Row::Group(i) => {
                let h = self.groups.groups[i].header;
                Some(RowOutline {
                    depth: h.depth,
                    marker: TreeMarker::Branch {
                        expanded: !h.collapsed,
                    },
                })
            }
        }
    }
    fn style(&self, row: usize, column: u64) -> Style {
        if let Some(source) = self.source_row(row) {
            self.source.style(source, column)
        } else {
            Style::new().add_modifier(Modifier::BOLD)
        }
    }
}
