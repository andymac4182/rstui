//! Caller-owned, single-entry cache for a [`DataTable`](crate::DataTable).
//!
//! [`ProjectionCache::with_rows`] lets a view borrow the result without
//! cloning it. Hits compare the slice identity, column count and the
//! active query. This work is independent of the number of source rows.
//! An owned [`project_cached`](crate::data_table::project_cached) result
//! still copies the output, including its group labels.
//!
//! Call [`ProjectionCache::clear`] on an in-place edit or when replacing
//! the source. The same pointer and length can refer to different data,
//! including after an allocator reuses a previous address.
//!
//! ```
//! use rstui_widgets::{DataColumn, DataRow, DataTableState, ProjectionCache};
//!
//! let cols = [DataColumn::new("Room")];
//! let mut rows = [DataRow::text(["general"]), DataRow::text(["dev"])];
//! let mut state = DataTableState::new();
//! state.set_filter("gen");
//! let cache = ProjectionCache::new();
//! assert_eq!(cache.with_rows(&cols, &rows, &state, |v| v.len()), 1);
//! rows[0].set_text(0, "support");
//! cache.clear();
//! assert!(cache.with_rows(&cols, &rows, &state, |v| v.is_empty()));
//! ```

use crate::data_table::{VisualRow, project};
use crate::{DataColumn, DataProjection, DataRow, DataTableState, SortDirection};
use std::cell::{Cell, RefCell};

#[derive(Debug, Default)]
struct ProjKey {
    rows_ptr: usize,
    rows_len: usize,
    cols_len: usize,
    // The same key can move to a different display position while
    // the rows and their intrinsic field order remain unchanged.
    sort: Vec<(usize, SortDirection)>,
    filter: String,
    group_by: Option<usize>,
    group_dir: SortDirection,
    collapsed: Vec<String>,
    count: usize,
}

impl ProjKey {
    fn same_rows(&self, rows: &[DataRow]) -> bool {
        self.rows_ptr == rows.as_ptr() as usize && self.rows_len == rows.len()
    }

    fn same_source(
        &self,
        columns: &[DataColumn],
        rows: &[DataRow],
        state: &DataTableState,
    ) -> bool {
        self.same_rows(rows)
            && self.cols_len == columns.len()
            && self.filter == state.filter()
            && self.group_by == state.group_field(columns)
    }

    fn can_reorder(
        &self,
        columns: &[DataColumn],
        rows: &[DataRow],
        state: &DataTableState,
    ) -> bool {
        self.same_source(columns, rows, state)
            && self
                .sort
                .iter()
                .map(|k| k.0)
                .eq(state.sort_fields(columns).map(|k| k.0))
    }

    fn matches(&self, columns: &[DataColumn], rows: &[DataRow], state: &DataTableState) -> bool {
        self.same_source(columns, rows, state)
            && self.sort.iter().copied().eq(state.sort_fields(columns))
            && self.group_dir == state.group_direction()
            && &self.collapsed[..self.count] == state.collapsed()
    }

    fn update(&mut self, columns: &[DataColumn], rows: &[DataRow], state: &DataTableState) {
        self.rows_ptr = rows.as_ptr() as usize;
        self.rows_len = rows.len();
        self.cols_len = columns.len();
        self.sort.clear();
        self.sort.extend(state.sort_fields(columns));
        self.filter.clear();
        self.filter.push_str(state.filter());
        self.group_by = state.group_field(columns);
        self.group_dir = state.group_direction();
        self.count = state.collapsed().len();
        if self.collapsed.len() < self.count {
            self.collapsed.resize_with(self.count, String::new);
        }
        for (slot, key) in self.collapsed.iter_mut().zip(state.collapsed()) {
            slot.clone_from(key);
        }
    }
}

#[derive(Debug, Default)]
struct Slot {
    key: ProjKey,
    projection: DataProjection,
    index: Option<Vec<[u64; 3]>>,
}

/// Memoize one table and retain the workspace for subsequent queries.
/// See the [invalidation contract](crate::projection_cache).
#[derive(Debug, Default)]
pub struct ProjectionCache {
    warm: Cell<bool>,
    slot: RefCell<Slot>,
}

impl ProjectionCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a search index on the first projection. This trades
    /// 24 bytes per source row and a scan at preparation time for faster
    /// repeated queries over the same mostly ASCII data. Non-ASCII rows
    /// and all potential matches receive the full text comparison.
    ///
    /// Use [`Self::clear`] after replacing the source or editing a row.
    /// The index will rebuild on the next projection, even without a filter.
    #[must_use]
    pub fn indexed() -> Self {
        let mut cache = Self::new();
        cache.slot.get_mut().index = Some(Vec::new());
        cache
    }

    /// Whether a projection is currently memoized.
    #[must_use]
    pub fn is_warm(&self) -> bool {
        self.warm.get()
    }

    /// Invalidate the result after changing rows in place. Retains storage
    /// for the next build. Drop the cache to free its buffers.
    pub fn clear(&self) {
        self.warm.set(false);
    }

    /// Borrow the current projection. Direction and collapse changes can
    /// reuse the existing groups and sort keys. An inner query for different data during
    /// a visit gets a temporary result and leaves the outer slot intact.
    pub fn with_rows<R>(
        &self,
        columns: &[DataColumn],
        rows: &[DataRow],
        state: &DataTableState,
        visit: impl FnOnce(&[VisualRow]) -> R,
    ) -> R {
        if self.warm.get() {
            let slot = self.slot.borrow();
            if slot.key.matches(columns, rows, state) {
                return visit(slot.projection.rows());
            }
        }
        let Ok(mut slot) = self.slot.try_borrow_mut() else {
            return visit(&project(columns, rows, state));
        };
        let Slot {
            key,
            projection,
            index,
        } = &mut *slot;
        let warm = self.warm.replace(false);
        if warm && key.can_reorder(columns, rows, state) {
            projection.reorder(state, &key.sort, key.group_dir);
        } else if let Some(index) = index {
            if !warm || !key.same_rows(rows) {
                index.clear();
            }
            projection.rebuild_indexed(columns, rows, state, index);
        } else {
            projection.rebuild(columns, rows, state);
        }
        key.update(columns, rows, state);
        self.warm.set(true);
        drop(slot);
        visit(self.slot.borrow().projection.rows())
    }

    pub(crate) fn resolve(
        &self,
        columns: &[DataColumn],
        rows: &[DataRow],
        state: &DataTableState,
    ) -> Vec<VisualRow> {
        self.with_rows(columns, rows, state, <[VisualRow]>::to_vec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Vec<DataColumn<'static>>, Vec<DataRow<'static>>) {
        let cols = vec![DataColumn::new("name"), DataColumn::new("team")];
        let rows = vec![
            DataRow::new(["bea", "x"]),
            DataRow::new(["ada", "y"]),
            DataRow::new(["cy", "x"]),
        ];
        (cols, rows)
    }

    #[test]
    fn a_hit_is_byte_identical_to_an_uncached_project() {
        let (cols, rows) = fixture();
        let cache = ProjectionCache::new();
        for spec in [
            DataTableState::new(),
            {
                let mut s = DataTableState::new();
                s.set_sort(Some((0, SortDirection::Ascending)));
                s
            },
            {
                let mut s = DataTableState::new();
                s.set_filter("x");
                s
            },
            {
                let mut s = DataTableState::new();
                s.set_group_by(Some(1));
                s.set_sort(Some((0, SortDirection::Descending)));
                s
            },
        ] {
            cache.clear();
            let uncached = project(&cols, &rows, &spec);
            let miss = cache.resolve(&cols, &rows, &spec);
            let hit = cache.resolve(&cols, &rows, &spec);
            assert_eq!(uncached, miss, "a miss equals an uncached project");
            assert_eq!(uncached, hit, "a hit equals an uncached project");
        }
    }

    #[test]
    fn a_changed_input_misses_and_re_projects() {
        let (cols, rows) = fixture();
        let cache = ProjectionCache::new();
        let mut s = DataTableState::new();
        let a = cache.resolve(&cols, &rows, &s);
        s.set_sort(Some((0, SortDirection::Ascending)));
        let b = cache.resolve(&cols, &rows, &s); // sort changed ⇒ miss
        assert_ne!(a, b, "a changed sort key re-projects");
        assert_eq!(b, project(&cols, &rows, &s));
    }

    #[test]
    fn clear_forces_a_re_projection() {
        let (cols, rows) = fixture();
        let cache = ProjectionCache::new();
        let s = DataTableState::new();
        let _ = cache.resolve(&cols, &rows, &s);
        assert!(cache.is_warm());
        cache.clear();
        assert!(!cache.is_warm());
        assert_eq!(cache.resolve(&cols, &rows, &s), project(&cols, &rows, &s));
    }
}
