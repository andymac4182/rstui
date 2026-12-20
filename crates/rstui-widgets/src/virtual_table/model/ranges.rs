//! Optional checkbox state for selecting large runs in one source revision.

use super::{CellSource, RowScope, TableModel};
use crate::CheckState;
use std::ops::Range;

/// Checkbox selection stored as non-overlapping runs of source rows.
///
/// Selecting an entire log, an ordered window, or a page of that window
/// can use a single range, regardless of its length. Filtering, sorting
/// and paging keep existing checks. For a source that reorders or mutates
/// records, use [`TableModel::set_rows`] to follow IDs across revisions
/// or explicitly [reset](Self::reset) the ranges after replacing the data.
///
/// As with [`TableModel`], pair this state with one source. Update
/// [`CellSource::revision`] when any order or data changes. A stale
/// selection cannot be applied to another revision.
///
/// Attach it with [`VirtualTable::row_ranges`](crate::VirtualTable::row_ranges).
#[derive(Clone, Debug)]
pub struct RowRanges {
    rows: usize,
    revision: u64,
    selected: usize,
    spans: Vec<Range<usize>>,
    work: Vec<Range<usize>>,
    indices: Vec<usize>,
}

impl RowRanges {
    /// Begin with no checks and reserve room for `capacity` disjoint runs.
    /// Buffers grow on demand and are reused across edits.
    #[must_use]
    pub fn with_capacity(source: &dyn CellSource, capacity: usize) -> Self {
        Self {
            rows: source.row_count(),
            revision: source.revision(),
            selected: 0,
            spans: Vec::with_capacity(capacity),
            work: Vec::with_capacity(capacity),
            indices: Vec::new(),
        }
    }

    /// Drop all marks and bind to the current source without freeing storage.
    pub fn reset(&mut self, source: &dyn CellSource) {
        self.rows = source.row_count();
        self.revision = source.revision();
        self.selected = 0;
        self.spans.clear();
    }

    /// Whether the source has the count and revision of these checks.
    #[must_use]
    pub fn current(&self, source: &dyn CellSource) -> bool {
        self.revision == source.revision() && self.rows == source.row_count()
    }

    /// Number of checked records across all filters and pages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.selected
    }

    /// Whether there are no checked records.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.selected == 0
    }

    /// All checks in this revision as sorted half-open source index ranges.
    #[must_use]
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.spans
    }

    /// Test an original source index in this revision in logarithmic time.
    #[must_use]
    pub fn contains(&self, row: usize) -> bool {
        Self::in_runs(&self.spans, row)
    }

    pub(in crate::virtual_table) fn in_runs(runs: &[Range<usize>], row: usize) -> bool {
        let i = runs.partition_point(|r| r.end <= row);
        runs.get(i).is_some_and(|r| r.start <= row)
    }

    /// Toggle a record by stable ID. Returns the new checked state,
    /// or `None` for a stale source or missing record.
    pub fn toggle(&mut self, source: &dyn CellSource, id: u64) -> Option<bool> {
        if !self.current(source) {
            return None;
        }
        let i = source.row_index(id).filter(|&i| i < self.rows)?;
        let check = !self.contains(i);
        self.edit(i..i + 1, check);
        Some(check)
    }

    /// Change all checks in a half-open range of original source indices,
    /// clipped to the source. Return the number of records changed or
    /// `None` for a stale source.
    pub fn set_range(
        &mut self,
        source: &dyn CellSource,
        rows: Range<usize>,
        checked: bool,
    ) -> Option<usize> {
        if !self.current(source) {
            return None;
        }
        let before = self.selected;
        self.edit(rows.start..rows.end.min(self.rows), checked);
        Some(before.abs_diff(self.selected))
    }

    /// Compute the header marker over one scope for [`crate::VirtualTable::gutter`].
    /// Returns `None` if the checks or the table are stale.
    #[must_use]
    pub fn row_check(
        &self,
        source: &dyn CellSource,
        model: &TableModel,
        scope: RowScope,
    ) -> Option<CheckState> {
        if !self.current(source) || !model.current(source) {
            return None;
        }
        let range = scope.range(model);
        if self.is_empty() || range.is_empty() {
            return Some(CheckState::Unchecked);
        }
        if self.selected == self.rows {
            return Some(CheckState::Checked);
        }
        if let Some(run) = scope.contiguous(model, range.clone()) {
            let i = self.spans.partition_point(|r| r.end <= run.start);
            return Some(match self.spans.get(i) {
                Some(r) if r.start <= run.start && run.end <= r.end => CheckState::Checked,
                Some(r) if r.start < run.end => CheckState::Mixed,
                _ => CheckState::Unchecked,
            });
        }
        let rows = &model.order[range];
        let first = self.contains(rows[0]);
        Some(if rows[1..].iter().any(|&i| self.contains(i) != first) {
            CheckState::Mixed
        } else if first {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        })
    }

    /// Check or uncheck records in a scope. Returns the number changed,
    /// or `None` if the checks or the table are stale. A contiguous scope
    /// operates on runs without visiting individual records. For an
    /// explicit projection this merges source indices with the existing
    /// runs and reuses scratch space for out-of-order indices.
    pub fn set_rows(
        &mut self,
        source: &dyn CellSource,
        model: &TableModel,
        scope: RowScope,
        checked: bool,
    ) -> Option<usize> {
        if !self.current(source) || !model.current(source) {
            return None;
        }
        let range = scope.range(model);
        let before = self.selected;
        if let Some(run) = scope.contiguous(model, range.clone()) {
            self.edit(run, checked);
        } else if !range.is_empty() {
            let mut rows = &model.order[range];
            if !rows.is_sorted() {
                self.indices.clear();
                self.indices.extend_from_slice(rows);
                self.indices.sort_unstable();
                rows = &self.indices;
            }
            if rows[rows.len() - 1] - rows[0] == rows.len() - 1 {
                self.edit(rows[0]..rows[rows.len() - 1] + 1, checked);
            } else {
                self.selected = merge(&self.spans, rows, checked, &mut self.work);
                std::mem::swap(&mut self.work, &mut self.spans);
            }
        }
        Some(before.abs_diff(self.selected))
    }

    fn edit(&mut self, rows: Range<usize>, checked: bool) {
        if rows.is_empty() {
            return;
        }
        if checked {
            // Absorb overlapping and touching neighbors.
            let i = self.spans.partition_point(|r| r.end < rows.start);
            let j = i + self.spans[i..].partition_point(|r| r.start <= rows.end);
            if i == j {
                self.selected += rows.len();
                self.spans.insert(i, rows);
                return;
            }
            let union = self.spans[i].start.min(rows.start)..self.spans[j - 1].end.max(rows.end);
            self.selected -= self.spans[i..j].iter().map(Range::len).sum::<usize>();
            self.selected += union.len();
            self.spans[i] = union;
            self.spans.drain(i + 1..j);
        } else {
            let i = self.spans.partition_point(|r| r.end <= rows.start);
            let j = i + self.spans[i..].partition_point(|r| r.start < rows.end);
            if i == j {
                return;
            }
            let left = self.spans[i].start..rows.start;
            let right = rows.end..self.spans[j - 1].end;
            self.selected -= self.spans[i..j].iter().map(Range::len).sum::<usize>();
            self.selected += left.len() + right.len();
            let mut keep = [left, right].into_iter();
            if keep.as_slice()[0].is_empty() {
                keep.next();
            }
            if keep.as_slice().last().is_some_and(Range::is_empty) {
                keep.next_back();
            }
            // An exact size hint lets splice reuse reserved capacity
            // even when removing one row splits a run in two.
            self.spans.splice(i..j, keep);
        }
    }
}

impl RowScope {
    fn contiguous(self, model: &TableModel, range: Range<usize>) -> Option<Range<usize>> {
        if self == Self::Source {
            Some(range)
        } else if model.implicit {
            let start = model.window.start;
            Some(start + range.start..start + range.end)
        } else {
            None
        }
    }
}

// Both inputs are sorted. Repeated inserts into a fragmented set would
// otherwise shift the tail for each row. Each pass here is linear.
fn merge(
    spans: &[Range<usize>],
    rows: &[usize],
    checked: bool,
    out: &mut Vec<Range<usize>>,
) -> usize {
    out.clear();
    let mut items = rows.iter().copied().peekable();
    if checked {
        let mut add = |range: Range<usize>| {
            if let Some(last) = out.last_mut() {
                if range.start <= last.end {
                    last.end = last.end.max(range.end);
                    return;
                }
            }
            out.push(range);
        };
        for span in spans {
            while let Some(i) = items.next_if(|&i| i < span.start) {
                add(i..i + 1);
            }
            add(span.clone());
        }
        for i in items {
            add(i..i + 1);
        }
    } else {
        for span in spans {
            let mut start = span.start;
            while let Some(i) = items.next_if(|&i| i < span.end) {
                if i >= start {
                    if i > start {
                        out.push(start..i);
                    }
                    start = i + 1;
                }
            }
            if start < span.end {
                out.push(start..span.end);
            }
        }
    }
    out.iter().map(Range::len).sum()
}
