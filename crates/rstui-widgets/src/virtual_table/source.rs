//! Borrowed cells and explicitly triggered data operations.

use crate::SortDirection;
use std::{cmp::Ordering, collections::BTreeMap};

/// One value, borrowed for a single comparison or paint. Blank values
/// sort according to the key's explicit missing-value policy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CellValue<'a> {
    /// Absent value, distinct from an empty string or zero.
    Empty,
    /// UTF-8 label borrowed from the model.
    Text(&'a str),
    /// Integer count, without loss of precision above 2^53.
    Integer(i64),
    /// Scalar metric. Sorting uses total floating point order.
    Number(f64),
    /// False before true.
    Boolean(bool),
    /// A formatted timestamp with its sortable numeric value.
    Date(i64, &'a str),
}

impl CellValue<'_> {
    fn rank(self) -> u8 {
        match self {
            Self::Empty => 0,
            Self::Boolean(_) => 1,
            Self::Integer(_) => 2,
            Self::Number(_) => 3,
            Self::Date(..) => 4,
            Self::Text(_) => 5,
        }
    }
    /// Compare like types by value. Mixed columns order by variant first.
    #[must_use]
    pub fn compare(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Integer(a), Self::Integer(b)) | (Self::Date(a, _), Self::Date(b, _)) => {
                a.cmp(&b)
            }
            (Self::Number(a), Self::Number(b)) => a.total_cmp(&b),
            (Self::Boolean(a), Self::Boolean(b)) => a.cmp(&b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
    /// Borrow the formatted text during a callback. Scalars format inline.
    pub fn with_text<R>(self, read: impl FnOnce(&str) -> R) -> R {
        match self {
            Self::Empty => read(""),
            Self::Text(s) | Self::Date(_, s) => read(s),
            Self::Boolean(true) => read("true"),
            Self::Boolean(false) => read("false"),
            Self::Integer(n) => read(&rstui_core::format_inline!("{n}")),
            Self::Number(n) => read(&rstui_core::format_inline!("{n:?}")),
        }
    }
}

/// A random-access source. Painting requests only visible cells, never
/// an owned row. Stable IDs must be unique across the source.
pub trait CellSource {
    /// Count rows currently available, including any placeholders.
    fn row_count(&self) -> usize;
    /// Increment when data, IDs or order change. Reproject the model on change.
    fn revision(&self) -> u64 {
        0
    }
    /// Stable key. Override for reorderable records.
    fn row_id(&self, row: usize) -> u64 {
        row as u64
    }
    /// Inverse mapping. Override with a keyed lookup for large mutable sources.
    fn row_index(&self, id: u64) -> Option<usize> {
        if let Ok(i) = usize::try_from(id) {
            if i < self.row_count() && self.row_id(i) == id {
                return Some(i);
            }
        }
        (0..self.row_count()).find(|&i| self.row_id(i) == id)
    }
    /// Resolve one source index and stable column ID. Return
    /// [`CellValue::Empty`] for absent data or an unknown column.
    fn cell(&self, row: usize, column: u64) -> CellValue<'_>;
    /// Optional disclosure marker, read once per visible tree row.
    fn outline(&self, _row: usize) -> Option<super::RowOutline> {
        None
    }
    /// Optional cell-specific formatting for conditional highlighting.
    fn style(&self, _row: usize, _column: u64) -> rstui_core::Style {
        rstui_core::Style::new()
    }
    /// Custom collation for non-empty cells. Sorting also handles nulls
    /// and direction. Equal values keep source order.
    fn compare(&self, _column: u64, a: CellValue<'_>, b: CellValue<'_>) -> Ordering {
        a.compare(b)
    }
}

/// One typed ordering rule. Rules apply in priority order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortKey {
    /// Stable column ID.
    pub column: u64,
    /// Direction of non-missing values.
    pub direction: SortDirection,
    /// Place blanks last even when descending.
    pub missing_last: bool,
}
impl SortKey {
    /// Sort non-empty values, followed by missing values.
    #[must_use]
    pub fn new(column: u64, direction: SortDirection) -> Self {
        Self {
            column,
            direction,
            missing_last: true,
        }
    }
    fn order(self, source: &dyn CellSource, left: CellValue<'_>, right: CellValue<'_>) -> Ordering {
        use CellValue::Empty;
        match (left, right) {
            (Empty, Empty) => Ordering::Equal,
            (Empty, _) => {
                if self.missing_last {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            (_, Empty) => {
                if self.missing_last {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            _ => {
                let ord = source.compare(self.column, left, right);
                if self.direction == SortDirection::Descending {
                    ord.reverse()
                } else {
                    ord
                }
            }
        }
    }

    /// Find the contiguous source rows between two inclusive values with
    /// two binary searches. Give lower and upper in natural order, even
    /// for descending data. Duplicate endpoints are included.
    ///
    /// The **source itself** must already follow this sort key, including
    /// missing-value placement and [`CellSource::compare`]. A display sort
    /// alone does not change source order. Unordered input can give an
    /// incorrect subset. Use [`Predicate::Between`] for unsorted sources.
    /// Different endpoint types and reversed bounds produce an empty range.
    /// Pass the result to [`super::TableModel::project_window`].
    #[must_use]
    pub fn sorted_rows(
        self,
        source: &dyn CellSource,
        lower: CellValue<'_>,
        upper: CellValue<'_>,
    ) -> std::ops::Range<usize> {
        if lower.rank() != upper.rank() {
            return 0..0;
        }
        let (first, last) = if self.direction == SortDirection::Descending {
            (upper, lower)
        } else {
            (lower, upper)
        };
        if self.order(source, first, last).is_gt() {
            return 0..0;
        }
        let len = source.row_count();
        let partition = |mut lo: usize, pivot: CellValue<'_>, include_equal: bool| {
            let mut hi = len;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let ord = self.order(source, source.cell(mid, self.column), pivot);
                if ord.is_lt() || (include_equal && ord.is_eq()) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        let start = partition(0, first, false);
        start..partition(start, last, true)
    }
}

/// Borrowed predicate for a single column.
#[derive(Debug, Clone, Copy)]
pub enum Predicate<'a> {
    /// Case-insensitive for ASCII. Other characters match exactly.
    Contains(&'a str),
    /// Ordered subsequence with ASCII case folding.
    Fuzzy(&'a str),
    /// Match any checked label or missing value. An empty selection accepts all.
    Facet(&'a super::FacetSelection),
    /// Compare typed values. Dates compare timestamps.
    Equal(CellValue<'a>),
    /// Inclusive bounds for a typed value.
    Between(CellValue<'a>, CellValue<'a>),
    /// Include only blanks if true, only populated cells if false.
    Missing(bool),
}

pub(super) fn includes(text: &str, needle: &str) -> bool {
    needle.is_empty()
        || text
            .as_bytes()
            .windows(needle.len())
            .any(|s| s.eq_ignore_ascii_case(needle.as_bytes()))
}
impl Predicate<'_> {
    /// Evaluate a single value.
    #[must_use]
    pub fn accepts(self, v: CellValue<'_>) -> bool {
        match self {
            Self::Fuzzy(needle) => v.with_text(|text| fuzzy_rank(text, needle).is_some()),
            Self::Facet(checked) => checked.accepts(v),
            Self::Contains(needle) => v.with_text(|text| includes(text, needle)),
            Self::Equal(target) => v.compare(target).is_eq(),
            Self::Between(lo, hi) => {
                v.rank() == lo.rank()
                    && v.rank() == hi.rank()
                    && !v.compare(lo).is_lt()
                    && !v.compare(hi).is_gt()
            }
            Self::Missing(yes) => matches!(v, CellValue::Empty) == yes,
        }
    }
}

/// Global comparison used consistently for rows and facet counts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SearchMode {
    /// ASCII case-insensitive substring.
    #[default]
    Substring,
    /// Prefer exact labels, then prefixes, contained text and ordered matches.
    Ranked,
}

/// Rank a search without constructing a normalized string. ASCII ignores
/// case, other characters compare literally. Lower scores are better. Greedy
/// subsequence matches favor shorter gaps, then earlier starts.
#[must_use]
pub fn fuzzy_rank(text: &str, query: &str) -> Option<u32> {
    if query.is_empty() || text.eq_ignore_ascii_case(query) {
        return Some(0);
    }
    if text.len() < query.len() {
        return None;
    }
    if let Some(i) = text
        .as_bytes()
        .windows(query.len())
        .position(|w| w.eq_ignore_ascii_case(query.as_bytes()))
    {
        return Some(if i == 0 {
            1
        } else {
            2 + i.min(0x3fff_ffff) as u32
        });
    }
    let mut remaining = query.chars();
    let mut next = remaining.next()?;
    let mut first = None;
    let mut gaps = 0u32;
    for (i, ch) in text.chars().enumerate() {
        if ch.eq_ignore_ascii_case(&next) {
            let start = *first.get_or_insert(i);
            let Some(want) = remaining.next() else {
                return Some(0x8000_0000 | (gaps.min(0x7fff) << 16) | start.min(0xffff) as u32);
            };
            next = want;
        } else if first.is_some() {
            gaps = gaps.saturating_add(1);
        }
    }
    None
}

/// Local table operations. Supply a server-ordered source and an empty
/// query when filtering or ordering must apply beyond loaded pages.
#[derive(Debug, Default, Clone, Copy)]
pub struct TableQuery<'a> {
    /// Global text search, restricted to search columns.
    pub search: &'a str,
    /// Column IDs for global search. An empty list searches visible columns.
    pub search_columns: &'a [u64],
    /// All column predicates must match.
    pub filters: &'a [(u64, Predicate<'a>)],
    /// Ordered primary and secondary typed sorts.
    pub sort: &'a [SortKey],
}
impl TableQuery<'_> {
    pub(super) fn score(
        self,
        source: &dyn CellSource,
        row: usize,
        columns: &[u64],
        skip: Option<u64>,
        mode: SearchMode,
    ) -> Option<u32> {
        if !self
            .filters
            .iter()
            .all(|&(id, rule)| Some(id) == skip || rule.accepts(source.cell(row, id)))
        {
            return None;
        }
        if self.search.is_empty() {
            return Some(0);
        }
        let columns = if self.search_columns.is_empty() {
            columns
        } else {
            self.search_columns
        };
        let mut score = None;
        for &column in columns {
            let cell = source.cell(row, column);
            if mode == SearchMode::Substring {
                if Predicate::Contains(self.search).accepts(cell) {
                    return Some(0);
                }
            } else if let Some(rank) = cell.with_text(|text| fuzzy_rank(text, self.search)) {
                if rank == 0 {
                    return Some(0);
                }
                score = Some(score.map_or(rank, |old: u32| old.min(rank)));
            }
        }
        score
    }
    pub(super) fn compare(self, src: &dyn CellSource, a: usize, b: usize) -> Ordering {
        for sort in self.sort {
            let ord = sort.order(src, src.cell(a, sort.column), src.cell(b, sort.column));
            if !ord.is_eq() {
                return ord;
            }
        }
        a.cmp(&b)
    }
}

/// Distinct displayed values and ranges calculated in the reducer.
/// Counts apply all filters except the faceted column's own predicates.
#[derive(Debug, Default)]
pub struct Facets<'a> {
    /// Value label to count, excluding absent values.
    pub counts: BTreeMap<String, usize>,
    /// Absent rows.
    pub missing: usize,
    /// Lowest non-missing typed value.
    pub min: Option<CellValue<'a>>,
    /// Highest non-missing typed value.
    pub max: Option<CellValue<'a>>,
}

impl<'a> Facets<'a> {
    /// Build a facet menu for one column. This scans source rows once.
    #[must_use]
    pub fn new(
        source: &'a dyn CellSource,
        column: u64,
        columns: &[u64],
        query: TableQuery<'_>,
    ) -> Self {
        let mut out = Self::default();
        out.rebuild(source, column, columns, query, SearchMode::Substring);
        out
    }

    /// Recompute after a query or revision change. Surviving keys keep
    /// their strings and tree nodes. Use the same mode as the row model.
    pub fn rebuild(
        &mut self,
        source: &'a dyn CellSource,
        column: u64,
        columns: &[u64],
        query: TableQuery<'_>,
        mode: SearchMode,
    ) {
        self.rebuild_window(source, 0..source.row_count(), column, columns, query, mode);
    }

    /// Rebuild from the same initial bounds as a table. The window always
    /// applies. Only the facet column's own query predicates are excluded.
    /// See [`super::TableModel::source_window`].
    pub fn rebuild_window(
        &mut self,
        source: &'a dyn CellSource,
        rows: std::ops::Range<usize>,
        column: u64,
        columns: &[u64],
        query: TableQuery<'_>,
        mode: SearchMode,
    ) {
        let out = self;
        out.min = None;
        out.max = None;
        out.missing = 0;
        for count in out.counts.values_mut() {
            *count = 0;
        }
        for i in rows.start..rows.end.min(source.row_count()) {
            if query
                .score(source, i, columns, Some(column), mode)
                .is_none()
            {
                continue;
            }
            let v = source.cell(i, column);
            if v == CellValue::Empty {
                out.missing += 1;
                continue;
            }
            if out.min.is_none_or(|lo| v.compare(lo).is_lt()) {
                out.min = Some(v)
            }
            if out.max.is_none_or(|hi| v.compare(hi).is_gt()) {
                out.max = Some(v)
            }
            v.with_text(|label| match out.counts.get_mut(label) {
                Some(n) => *n += 1,
                None => {
                    out.counts.insert(label.to_owned(), 1);
                }
            });
        }
        out.counts.retain(|_, n| *n != 0);
    }
}
