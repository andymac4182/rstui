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
}

/// Borrowed predicate for a single column.
#[derive(Debug, Clone, Copy)]
pub enum Predicate<'a> {
    /// Case-insensitive for ASCII. Other characters match exactly.
    Contains(&'a str),
    /// Compare typed values. Dates compare timestamps.
    Equal(CellValue<'a>),
    /// Inclusive bounds for a typed value.
    Between(CellValue<'a>, CellValue<'a>),
    /// Include only blanks if true, only populated cells if false.
    Missing(bool),
}

fn includes(text: &str, needle: &str) -> bool {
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
    pub(super) fn matches(
        self,
        source: &dyn CellSource,
        row: usize,
        columns: &[u64],
        skip: Option<u64>,
    ) -> bool {
        let columns = if self.search_columns.is_empty() {
            columns
        } else {
            self.search_columns
        };
        (self.search.is_empty()
            || columns
                .iter()
                .any(|&c| Predicate::Contains(self.search).accepts(source.cell(row, c))))
            && self
                .filters
                .iter()
                .all(|&(id, rule)| Some(id) == skip || rule.accepts(source.cell(row, id)))
    }
    pub(super) fn compare(self, src: &dyn CellSource, a: usize, b: usize) -> Ordering {
        use CellValue::Empty;
        for sort in self.sort {
            let id = sort.column;
            let pair = (src.cell(a, id), src.cell(b, id));
            let ord = match pair {
                (Empty, Empty) => Ordering::Equal,
                (Empty, _) => {
                    if sort.missing_last {
                        Ordering::Greater
                    } else {
                        Ordering::Less
                    }
                }
                (_, Empty) => {
                    if sort.missing_last {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    }
                }
                (left, right) => {
                    let ord = src.compare(id, left, right);
                    if sort.direction == SortDirection::Descending {
                        ord.reverse()
                    } else {
                        ord
                    }
                }
            };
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
        for i in 0..source.row_count() {
            if !query.matches(source, i, columns, Some(column)) {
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
        out
    }
}
