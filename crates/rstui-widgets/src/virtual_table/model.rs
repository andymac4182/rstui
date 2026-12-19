//! Projection and selection keyed by stable IDs.

use super::{CellSource, Column, Columns, DuplicateColumn, SortKey, TableQuery};
use std::{collections::HashSet, fmt, ops::RangeInclusive};

/// Identity of one cell, unaffected by ordering or visibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellKey {
    /// Stable row ID.
    pub row: u64,
    /// Stable column ID.
    pub column: u64,
}
impl CellKey {
    /// Construct a stable cell reference.
    #[must_use]
    pub const fn new(row: u64, column: u64) -> Self {
        Self { row, column }
    }
}

/// Inclusive rectangular selection in stable IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    /// Where the selection started.
    pub anchor: CellKey,
    /// Most recently selected cell.
    pub active: CellKey,
}

/// Reducer-side state shared with [`super::VirtualTable`].
/// Project once when data or query settings change. An unfiltered, unsorted
/// view maps indices directly, with no storage proportional to the row count.
#[derive(Debug, Clone)]
pub struct TableModel {
    /// Order, visibility, edge placement and widths.
    pub columns: Columns,
    count: usize,
    revision: u64,
    identity: bool,
    order: Vec<usize>,
    ranks: Vec<u32>,
    sort: Vec<SortKey>,
    selected: HashSet<u64>,
    cells: Option<CellRange>,
    endpoints: Option<(usize, usize)>,
}

impl TableModel {
    /// Identity projection of the current source.
    pub fn new(
        source: &dyn CellSource,
        columns: impl IntoIterator<Item = Column>,
    ) -> Result<Self, DuplicateColumn> {
        Ok(Self {
            columns: Columns::new(columns)?,
            count: source.row_count(),
            revision: source.revision(),
            identity: true,
            order: Vec::new(),
            ranks: Vec::new(),
            sort: Vec::new(),
            selected: HashSet::new(),
            cells: None,
            endpoints: None,
        })
    }
    /// Whether this model still matches the number and revision of source rows.
    #[must_use]
    pub fn current(&self, source: &dyn CellSource) -> bool {
        self.count == source.row_count() && self.revision == source.revision()
    }
    /// Recompute in `update`. Filter first, then stably sort the retained
    /// indices. Reapply the query after changes to visible search columns.
    pub fn project(&mut self, source: &dyn CellSource, query: TableQuery<'_>) {
        self.project_search(source, query, super::SearchMode::Substring);
    }

    /// Reproject using a ranked or substring global search. Each candidate
    /// is scored just once. Typed sorts then source order resolve ties.
    pub fn project_search(
        &mut self,
        source: &dyn CellSource,
        query: TableQuery<'_>,
        mode: super::SearchMode,
    ) {
        self.order.clear();
        self.count = source.row_count();
        self.revision = source.revision();
        self.sort.clear();
        self.sort.extend_from_slice(query.sort);
        self.identity =
            query.search.is_empty() && query.filters.is_empty() && query.sort.is_empty();
        if !self.identity {
            let ranked = mode == super::SearchMode::Ranked && !query.search.is_empty();
            if ranked {
                self.ranks.resize(self.count, 0);
            }
            for i in 0..self.count {
                if let Some(score) = query.score(source, i, self.columns.visible_ids(), None, mode)
                {
                    self.order.push(i);
                    if ranked {
                        self.ranks[i] = score;
                    }
                }
            }
            if ranked {
                self.order.sort_unstable_by(|&a, &b| {
                    self.ranks[a]
                        .cmp(&self.ranks[b])
                        .then_with(|| query.compare(source, a, b))
                });
            } else if !self.sort.is_empty() {
                self.order
                    .sort_unstable_by(|&a, &b| query.compare(source, a, b));
            }
        }
        self.resolve_rows(source);
    }
    /// Whether projected rows use direct indexing with no per-row order vector.
    #[must_use]
    pub fn order_is_implicit(&self) -> bool {
        self.identity
    }
    /// Number of rows after local processing.
    #[must_use]
    pub fn len(&self) -> usize {
        if self.identity {
            self.count
        } else {
            self.order.len()
        }
    }
    /// Whether there is anything to display.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Map a projected index to the original source row.
    #[must_use]
    pub fn source_row(&self, index: usize) -> Option<usize> {
        if self.identity {
            (index < self.count).then_some(index)
        } else {
            self.order.get(index).copied()
        }
    }
    /// Find a row in projected order. Resolve in `update` after sorting or filtering.
    #[must_use]
    pub fn position(&self, source: &dyn CellSource, id: u64) -> Option<usize> {
        if !self.current(source) {
            return None;
        }
        let index = source.row_index(id)?;
        if self.identity {
            (index < self.count).then_some(index)
        } else {
            self.order.iter().position(|&i| i == index)
        }
    }
    /// Stable cell at a projected row and visible column.
    #[must_use]
    pub fn cell_at(&self, source: &dyn CellSource, row: usize, column: usize) -> Option<CellKey> {
        if !self.current(source) {
            return None;
        }
        Some(CellKey::new(
            source.row_id(self.source_row(row)?),
            *self.columns.visible_ids().get(column)?,
        ))
    }
    /// The current ordered sort rules for header controls.
    #[must_use]
    pub fn sort(&self) -> &[SortKey] {
        &self.sort
    }
    /// Select or deselect a row by ID independently of the active cell.
    pub fn toggle_row(&mut self, id: u64) -> bool {
        if self.selected.remove(&id) {
            false
        } else {
            self.selected.insert(id);
            true
        }
    }
    /// Selected row IDs, including any currently filtered out.
    #[must_use]
    pub fn selected_rows(&self) -> &HashSet<u64> {
        &self.selected
    }
    /// Clear the row selection.
    pub fn clear_rows(&mut self) {
        self.selected.clear()
    }
    /// Clear the active cell and its range.
    pub fn clear_cells(&mut self) {
        self.cells = None;
        self.endpoints = None
    }
    /// Stable endpoints, even if currently hidden.
    #[must_use]
    pub fn selection(&self) -> Option<CellRange> {
        self.cells
    }
    /// Start or extend a rectangle at a projected row and visible column.
    pub fn select(
        &mut self,
        source: &dyn CellSource,
        row: usize,
        column: usize,
        extend: bool,
    ) -> bool {
        let Some(active) = self.cell_at(source, row, column) else {
            return false;
        };
        let (anchor, first) = if extend {
            self.cells
                .zip(self.endpoints)
                .map_or((active, row), |(c, (start, _))| (c.anchor, start))
        } else {
            (active, row)
        };
        self.cells = Some(CellRange { anchor, active });
        self.endpoints = Some((first, row));
        true
    }
    fn resolve_rows(&mut self, source: &dyn CellSource) {
        self.endpoints = self.cells.and_then(|range| {
            let a = self.position(source, range.anchor.row)?;
            let b = if range.anchor.row == range.active.row {
                a
            } else {
                self.position(source, range.active.row)?
            };
            Some((a, b))
        });
    }
    /// Active cell in current projected coordinates.
    #[must_use]
    pub fn active(&self) -> Option<(usize, usize)> {
        Some((
            self.endpoints?.1,
            self.columns.position(self.cells?.active.column)?,
        ))
    }
    /// Move the active cell by signed row and column deltas.
    pub fn step(
        &mut self,
        source: &dyn CellSource,
        rows: isize,
        cols: isize,
        extend: bool,
    ) -> bool {
        let Some((r, c)) = self.active() else {
            return self.select(source, 0, 0, false);
        };
        let row = r
            .saturating_add_signed(rows)
            .min(self.len().saturating_sub(1));
        let col = c
            .saturating_add_signed(cols)
            .min(self.columns.visible_ids().len().saturating_sub(1));
        self.select(source, row, col, extend)
    }
    /// Inclusive visual bounds. No rectangle is returned while either endpoint is hidden.
    #[must_use]
    pub fn bounds(&self) -> Option<(RangeInclusive<usize>, RangeInclusive<usize>)> {
        let (a, b) = self.endpoints?;
        let range = self.cells?;
        let left = self.columns.position(range.anchor.column)?;
        let right = self.columns.position(range.active.column)?;
        Some((a.min(b)..=a.max(b), left.min(right)..=left.max(right)))
    }
    /// Copy the visible selection in display order. Embedded tabs and line
    /// breaks are flattened to keep one field per cell. Returns cells written.
    pub fn write_tsv(
        &self,
        source: &dyn CellSource,
        out: &mut impl fmt::Write,
    ) -> Result<usize, fmt::Error> {
        self.write_fields(source, out, false)
    }

    /// Copy a selection losslessly as quoted TSV. Tabs, quotes and line
    /// endings round trip through [`TablePaste`](super::TablePaste).
    pub fn write_quoted_tsv(
        &self,
        source: &dyn CellSource,
        out: &mut impl fmt::Write,
    ) -> Result<usize, fmt::Error> {
        self.write_fields(source, out, true)
    }

    fn write_fields(
        &self,
        source: &dyn CellSource,
        out: &mut impl fmt::Write,
        quoted: bool,
    ) -> Result<usize, fmt::Error> {
        if !self.current(source) {
            return Ok(0);
        }
        let Some((rows, columns)) = self.bounds() else {
            return Ok(0);
        };
        let mut count = 0;
        for (i, row) in rows.enumerate() {
            if i != 0 {
                out.write_char('\n')?
            }
            let Some(index) = self.source_row(row) else {
                break;
            };
            for (j, c) in columns.clone().enumerate() {
                if j != 0 {
                    out.write_char('\t')?
                }
                let column = self.columns.visible_ids()[c];
                source.cell(index, column).with_text(|text| {
                    if quoted {
                        if !text.is_empty() && !text.contains(['\t', '\r', '\n', '"']) {
                            return out.write_str(text);
                        }
                        out.write_char('"')?;
                        for ch in text.chars() {
                            if ch == '"' {
                                out.write_char('"')?;
                            }
                            out.write_char(ch)?;
                        }
                        return out.write_char('"');
                    }
                    for ch in text.chars() {
                        out.write_char(if matches!(ch, '\r' | '\n' | '\t') {
                            ' '
                        } else {
                            ch
                        })?;
                    }
                    Ok(())
                })?;
                count += 1;
            }
        }
        Ok(count)
    }
}

/// The explicit set of locally available records affected by select-all.
/// For a remotely paged source, `Results` still means only loaded rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowScope {
    /// Every record in the source, including filtered-out records.
    Source,
    /// Filtered and sorted result.
    Results,
    /// A single page of the filtered result.
    Page(crate::PageState),
}

impl RowScope {
    fn range(self, model: &TableModel) -> std::ops::Range<usize> {
        match self {
            Self::Source => 0..model.count,
            Self::Results => 0..model.len(),
            Self::Page(page) => page.range(model.len()),
        }
    }

    fn source_index(self, model: &TableModel, index: usize) -> usize {
        if self == Self::Source || model.identity {
            index
        } else {
            model.order[index]
        }
    }
}

impl TableModel {
    /// Summarize a selection for [`VirtualTable::gutter`](super::VirtualTable::gutter)
    /// in the reducer. Returns `None` if the source changed since projection.
    #[must_use]
    pub fn row_check(&self, source: &dyn CellSource, scope: RowScope) -> Option<crate::CheckState> {
        if !self.current(source) {
            return None;
        }
        let range = scope.range(self);
        if self.selected.is_empty() {
            return Some(crate::CheckState::Unchecked);
        }
        let len = range.len();
        let selected = range
            .filter(|&i| {
                self.selected
                    .contains(&source.row_id(scope.source_index(self, i)))
            })
            .count();
        Some(crate::CheckState::group(selected, len))
    }

    /// Set selection for the requested scope. Does not disturb other rows.
    /// Returns the number of changed rows, or `None` for a stale source.
    pub fn set_rows(
        &mut self,
        source: &dyn CellSource,
        scope: RowScope,
        checked: bool,
    ) -> Option<usize> {
        if !self.current(source) {
            return None;
        }
        let mut changed = 0;
        for i in scope.range(self) {
            let id = source.row_id(scope.source_index(self, i));
            changed += usize::from(if checked {
                self.selected.insert(id)
            } else {
                self.selected.remove(&id)
            });
        }
        Some(changed)
    }
}
