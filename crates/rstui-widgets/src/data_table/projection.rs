//! Reusable storage for filtering, grouping and sorting data rows.

use super::{DataCells, DataColumn, DataRow, DataTableState, RowSource, SortDirection, VisualRow};
use std::{cmp::Ordering, collections::HashMap};

/// A table projection whose output and working storage survive query changes.
///
/// Rebuild in the reducer after changing data or the sort, filter, grouping
/// or collapse state. Scroll and select against [`Self::rows`] directly.
/// Both forms visit each requested row at most once, including generated
/// rows. Only the requested sort columns are retained as comparison keys.
///
/// Storage can grow when more rows or groups match, keys get longer, or
/// a new Unicode context-sensitive lowercase mapping is needed. A source
/// that constructs owned rows can also allocate in its own visitor.
///
/// ```
/// use rstui_widgets::{DataColumn, DataProjection, DataRow, DataTableState, VisualRow};
/// let columns = [DataColumn::new("Team")];
/// let rows = [DataRow::text(["Platform"]), DataRow::text(["Mobile"])];
/// let mut state = DataTableState::new();
/// let mut view = DataProjection::default();
/// state.push_filter('m');
/// view.rebuild(&columns, &rows, &state);
/// assert_eq!(view.rows(), &[VisualRow::Data { source: 0 }, VisualRow::Data { source: 1 }]);
/// state.push_filter('o');
/// view.rebuild(&columns, &rows, &state);
/// assert_eq!(view.rows(), &[VisualRow::Data { source: 1 }]);
/// ```
#[derive(Debug, Default)]
pub struct DataProjection {
    rows: Vec<VisualRow>,
    kept: Vec<Record>,
    order: Vec<usize>,
    keys: Keys,
    groups: Groups,
    filter: Filter,
    cell: String,
}

#[derive(Debug)]
struct Record {
    source: usize,
    group: usize,
}

#[derive(Clone, Copy)]
enum OrderChange {
    Same,
    FlipLast,
    Sort,
}

#[derive(Debug)]
struct SortField {
    cell: usize,
    width: usize,
}

#[derive(Debug, Default)]
struct Keys {
    text: String,
    offsets: Vec<usize>,
    fields: Vec<SortField>,
    digits: Vec<u16>,
    scratch: Vec<usize>,
}

impl Keys {
    fn push(&mut self, row: Option<&DataRow>) {
        for field in &mut self.fields {
            let start = self.text.len();
            self.offsets.push(start);
            if let Some(row) = row {
                append_text(row, field.cell, &mut self.text);
            }
            field.width = field.width.max(self.text.len() - start);
        }
    }

    fn get(&self, index: usize) -> &[u8] {
        &self.text.as_bytes()[self.offsets[index]..self.offsets[index + 1]]
    }

    // For many short keys, stable byte passes avoid random comparisons
    // of strings with long common prefixes. Symbol zero marks the end
    // of a string. Real bytes map to 1..=256, including embedded NULs.
    fn radix_sort(&mut self, order: &mut [usize], sort: &[(usize, SortDirection)]) {
        let n = order.len();
        self.scratch.resize(n, 0);
        self.digits.resize(n, 0);
        let (mut input, mut output) = (&mut *order, self.scratch.as_mut_slice());
        let mut swapped = false;
        for (col, &(_, direction)) in sort.iter().enumerate().rev() {
            for offset in (0..self.fields[col].width).rev() {
                let mut counts = [0usize; 257];
                for (&slot, digit) in input.iter().zip(&mut self.digits) {
                    let k = slot * sort.len() + col;
                    let i = self.offsets[k] + offset;
                    let byte = if i < self.offsets[k + 1] {
                        u16::from(self.text.as_bytes()[i]) + 1
                    } else {
                        0
                    };
                    *digit = match direction {
                        SortDirection::Ascending => byte,
                        SortDirection::Descending => 256 - byte,
                    };
                    counts[usize::from(*digit)] += 1;
                }
                if counts[usize::from(self.digits[0])] == n {
                    continue;
                }
                let mut sum = 0;
                for count in &mut counts {
                    let next = sum + *count;
                    *count = sum;
                    sum = next;
                }
                for (&slot, &digit) in input.iter().zip(&self.digits) {
                    let index = &mut counts[usize::from(digit)];
                    output[*index] = slot;
                    *index += 1;
                }
                std::mem::swap(&mut input, &mut output);
                swapped = !swapped;
            }
        }
        if swapped {
            output.copy_from_slice(input);
        }
    }

    // A single direction change on the last key reverses the order of
    // distinct values within each equal-prefix run. Restore source order
    // among exact ties by reversing them once before reversing the run.
    // Compare only adjacent existing keys, with no string reconstruction.
    fn flip_last(&self, order: &mut [usize], depth: usize) {
        debug_assert!(depth != 0);
        if order.len() < 2 {
            return;
        }
        let (mut prefix, mut ties) = (0, 0);
        for i in 1..order.len() {
            let left = order[i - 1] * depth;
            let right = order[i] * depth;
            let matches = |col| self.get(left + col) == self.get(right + col);
            let same_prefix = (0..depth - 1).all(matches);
            if same_prefix && matches(depth - 1) {
                continue;
            }
            if i - ties > 1 {
                order[ties..i].reverse();
            }
            ties = i;
            if !same_prefix {
                order[prefix..i].reverse();
                prefix = i;
            }
        }
        order[ties..].reverse();
        order[prefix..].reverse();
    }

    fn arrange(
        &mut self,
        order: &mut [usize],
        sort: &[(usize, SortDirection)],
        change: OrderChange,
    ) {
        match change {
            OrderChange::Same => {}
            OrderChange::FlipLast => self.flip_last(order, sort.len()),
            OrderChange::Sort => self.sort(order, sort),
        }
    }

    fn sort(&mut self, order: &mut [usize], sort: &[(usize, SortDirection)]) {
        if sort.is_empty() {
            return;
        }
        if order.len() >= 2048 && self.fields.iter().map(|f| f.width).sum::<usize>() <= 24 {
            self.radix_sort(order, sort);
            return;
        }
        order.sort_unstable_by(|&a, &b| {
            for (j, &(_, direction)) in sort.iter().enumerate() {
                let left = self.get(a * sort.len() + j);
                let right = self.get(b * sort.len() + j);
                let cmp = compare(left, right, direction);
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
            // Slots are assigned in source order. This gives the same
            // stable tie break without a merge buffer.
            a.cmp(&b)
        });
    }
}

fn compare<T: Ord + ?Sized>(a: &T, b: &T, dir: SortDirection) -> Ordering {
    match dir {
        SortDirection::Ascending => a.cmp(b),
        SortDirection::Descending => b.cmp(a),
    }
}

// A single scatter groups rows in linear time. A bucket is a range
// into one shared index vector, even if every row has a distinct key.
#[derive(Debug, Default)]
struct Groups {
    ids: HashMap<String, usize>,
    buckets: Vec<Bucket>,
    sorted: Vec<(String, usize)>,
    spare: Vec<String>,
}

#[derive(Debug, Default)]
struct Bucket {
    count: usize,
    end: usize,
    header: usize,
    visible: bool,
}

impl Groups {
    fn add(&mut self, label: &str) -> usize {
        let id = if let Some(&id) = self.ids.get(label) {
            id
        } else {
            let id = self.buckets.len();
            let mut key = self.spare.pop().unwrap_or_default();
            key.clear();
            key.push_str(label);
            self.ids.insert(key, id);
            self.buckets.push(Bucket::default());
            id
        };
        self.buckets[id].count += 1;
        id
    }

    fn scatter(&mut self, kept: &[Record], order: &mut Vec<usize>, direction: SortDirection) {
        let mut start = 0;
        for bucket in &mut self.buckets {
            bucket.end = start;
            start += bucket.count;
        }
        order.resize(kept.len(), 0);
        for (slot, row) in kept.iter().enumerate() {
            let bucket = &mut self.buckets[row.group];
            order[bucket.end] = slot;
            bucket.end += 1;
        }
        self.sorted.extend(self.ids.drain());
        self.sorted
            .sort_unstable_by(|(a, _), (b, _)| compare(a, b, direction));
    }
}

// Read plain or single-span cells directly. Flatten a styled cell only
// when its text must cross span boundaries.
fn cell_text<'a>(row: &'a DataRow, column: usize, scratch: &'a mut String) -> &'a str {
    match &row.cells {
        DataCells::Text(v) => v.get(column).map_or("", |value| value.as_ref()),
        DataCells::Lines(v) => match v.get(column).map(|line| line.spans.as_slice()) {
            None | Some([]) => "",
            Some([one]) => &one.content,
            Some(spans) => {
                scratch.clear();
                for span in spans {
                    scratch.push_str(&span.content);
                }
                scratch
            }
        },
    }
}

fn append_text(row: &DataRow, column: usize, text: &mut String) {
    match &row.cells {
        DataCells::Text(v) => {
            if let Some(value) = v.get(column) {
                text.push_str(value);
            }
        }
        DataCells::Lines(v) => {
            if let Some(line) = v.get(column) {
                for span in &line.spans {
                    text.push_str(&span.content);
                }
            }
        }
    }
}

// Optional rejection test for successive filters on the same table.
// Store one bit per distinct folded byte, pair and triple in each row.
// Collisions only cause extra exact comparisons. A row containing any
// Unicode text always takes the ordinary context-aware comparison path.
fn signatures(text: &str) -> [u64; 3] {
    if !text.is_ascii() {
        return [u64::MAX; 3];
    }
    let mut bits = [0; 3];
    let mut word = 0_u32;
    for (i, byte) in text.bytes().enumerate() {
        word = (word << 8) | u32::from(byte.to_ascii_lowercase());
        bits[0] |= 1 << (word & 63);
        if i >= 1 {
            bits[1] |= fingerprint(word & 0xffff);
        }
        if i >= 2 {
            bits[2] |= fingerprint(word & 0xff_ffff);
        }
    }
    bits
}

fn fingerprint(bytes: u32) -> u64 {
    1 << (bytes.wrapping_mul(0x9e37_79b9) >> 26)
}

fn index_row(row: &DataRow, scratch: &mut String) -> [u64; 3] {
    let mut bits = [0; 3];
    for column in 0..row.cell_count() {
        let masks = signatures(cell_text(row, column, scratch));
        for (target, mask) in bits.iter_mut().zip(masks) {
            *target |= mask;
        }
    }
    bits
}

#[derive(Debug, Default)]
struct Filter {
    needle: String,
    lower: String,
    // Only capital sigma needs surrounding text to match str::to_lowercase.
    // Retain mappings used by the previous query, bounded by its input.
    contextual: HashMap<String, (String, bool)>,
}

fn lowercase(text: &str, out: &mut String, contextual: &mut HashMap<String, (String, bool)>) {
    out.clear();
    if text.is_ascii() {
        out.push_str(text);
        out.make_ascii_lowercase();
    } else if text.contains('Σ') {
        if let Some((lower, seen)) = contextual.get_mut(text) {
            out.push_str(lower);
            *seen = true;
        } else {
            let lower = text.to_lowercase();
            out.push_str(&lower);
            contextual.insert(text.to_owned(), (lower, true));
        }
    } else {
        out.extend(text.chars().flat_map(char::to_lowercase));
    }
}

impl Filter {
    fn matches(&mut self, row: &DataRow, scratch: &mut String) -> bool {
        if self.needle.is_empty() {
            return true;
        }
        (0..row.cell_count()).any(|column| {
            let value = cell_text(row, column, scratch);
            if value.is_ascii() {
                let needle = self.needle.as_bytes();
                return value
                    .as_bytes()
                    .windows(needle.len())
                    .any(|part| part.eq_ignore_ascii_case(needle));
            }
            lowercase(value, &mut self.lower, &mut self.contextual);
            self.lower.contains(&self.needle)
        })
    }

    fn finish(&mut self) {
        self.contextual.retain(|_, (_, used)| std::mem::take(used));
    }
}

impl DataProjection {
    /// Current visual rows, in display order.
    #[must_use]
    pub fn rows(&self) -> &[VisualRow] {
        &self.rows
    }

    /// Take ownership of the finished projection and discard its scratch.
    #[must_use]
    pub fn into_rows(self) -> Vec<VisualRow> {
        self.rows
    }

    /// Replace the projection of a materialized table.
    pub fn rebuild(&mut self, columns: &[DataColumn], rows: &[DataRow], state: &DataTableState) {
        self.rebuild_source(columns, rows, state);
    }

    /// Replace the projection of a borrowed or generated source.
    /// Missing rows behave like empty records for sorting and grouping.
    pub fn rebuild_source<S: RowSource + ?Sized>(
        &mut self,
        columns: &[DataColumn],
        src: &S,
        state: &DataTableState,
    ) {
        self.build(columns, src, state, &[]);
    }

    pub(crate) fn rebuild_indexed(
        &mut self,
        columns: &[DataColumn],
        rows: &[DataRow],
        state: &DataTableState,
        index: &mut Vec<[u64; 3]>,
    ) {
        if index.is_empty() {
            index.extend(rows.iter().map(|row| index_row(row, &mut self.cell)));
        }
        self.build(columns, rows, state, index);
    }

    fn build<S: RowSource + ?Sized>(
        &mut self,
        columns: &[DataColumn],
        src: &S,
        state: &DataTableState,
        index: &[[u64; 3]],
    ) {
        let n = src.row_count();
        let group = state.group_field(columns);
        let sort = state.sort_keys();
        let direct = group.is_none() && sort.is_empty();

        // Restore the string pool in first-seen order, independently
        // of group sort direction. Even very different label lengths
        // can reuse their storage after one build.
        for bucket in self.groups.buckets.iter().rev() {
            if let Some(VisualRow::Group { key, .. }) = self.rows.get_mut(bucket.header) {
                self.groups.spare.push(std::mem::take(key));
            }
        }
        self.rows.clear();
        self.kept.clear();
        self.keys.text.clear();
        self.keys.offsets.clear();
        // Resolve the display order once, outside the row loop.
        self.keys.fields.clear();
        self.keys.fields.extend(
            state
                .sort_fields(columns)
                .map(|(cell, _)| SortField { cell, width: 0 }),
        );
        self.groups.ids.clear();
        self.groups.buckets.clear();
        self.groups.sorted.clear();
        self.order.clear();
        lowercase(
            state.filter(),
            &mut self.filter.needle,
            &mut self.filter.contextual,
        );
        if direct && self.filter.needle.is_empty() {
            self.rows
                .extend((0..n).map(|source| VisualRow::Data { source }));
            self.filter.finish();
            return;
        }

        let needle = &self.filter.needle;
        let check = !index.is_empty() && !needle.is_empty() && needle.is_ascii();
        let lane = needle.len().clamp(1, 3) - 1;
        let required = if check { signatures(needle)[lane] } else { 0 };
        let mut visit = |source| {
            let present = src.with_row(source, |row| {
                if self.filter.matches(row, &mut self.cell) {
                    self.record(source, Some(row), group);
                }
            });
            if present.is_none() && self.filter.needle.is_empty() {
                self.record(source, None, group);
            }
        };
        if check {
            debug_assert_eq!(index.len(), n);
            for (source, bits) in index.iter().enumerate() {
                if bits[lane] & required == required {
                    visit(source);
                }
            }
        } else {
            (0..n).for_each(visit);
        }
        self.filter.finish();
        if direct {
            return;
        }

        self.keys.offsets.push(self.keys.text.len());
        if group.is_none() {
            self.order.extend(0..self.kept.len());
        } else {
            self.groups
                .scatter(&self.kept, &mut self.order, state.group_direction());
        }
        self.arrange(state, OrderChange::Sort);
    }

    // The caller checked the slice, filter, grouping and sort column IDs.
    // Only directions and collapsed groups can have changed. All records,
    // group membership and comparison keys are still valid, including
    // keys for collapsed rows that have never been sorted.
    pub(crate) fn reorder(
        &mut self,
        state: &DataTableState,
        old_sort: &[(usize, SortDirection)],
        old_direction: SortDirection,
    ) {
        if self.groups.sorted.is_empty() && old_sort.is_empty() {
            return;
        }
        // The cache matched the underlying cell IDs. A moved column
        // may have a new display index with the very same direction.
        let changed = old_sort
            .iter()
            .zip(state.sort_keys())
            .position(|(a, b)| a.1 != b.1);
        let change = match changed {
            None => OrderChange::Same,
            Some(i) if i + 1 == old_sort.len() => OrderChange::FlipLast,
            Some(_) => OrderChange::Sort,
        };
        for (key, id) in &mut self.groups.sorted {
            let bucket = &self.groups.buckets[*id];
            let VisualRow::Group { key: label, .. } = &mut self.rows[bucket.header] else {
                unreachable!("bucket must refer to a group")
            };
            *key = std::mem::take(label);
        }
        if old_direction != state.group_direction() {
            self.groups.sorted.reverse();
        }
        self.rows.clear();
        self.arrange(state, change);
    }

    fn arrange(&mut self, state: &DataTableState, change: OrderChange) {
        let sort = state.sort_keys();
        let as_row = |&slot: &usize| VisualRow::Data {
            source: self.kept[slot].source,
        };
        if self.groups.sorted.is_empty() {
            self.keys.arrange(&mut self.order, sort, change);
            self.rows.extend(self.order.iter().map(as_row));
            return;
        }
        self.groups.spare.reserve(self.groups.buckets.len());
        self.rows
            .reserve(self.groups.buckets.len() + self.kept.len());
        for (key, id) in &mut self.groups.sorted {
            let bucket = &mut self.groups.buckets[*id];
            bucket.header = self.rows.len();
            let Bucket { count, end, .. } = *bucket;
            let collapsed = state.is_collapsed(key);
            self.rows.push(VisualRow::Group {
                key: std::mem::take(key),
                count,
                collapsed,
            });
            if !collapsed {
                let members = &mut self.order[end - count..end];
                self.keys.arrange(
                    members,
                    sort,
                    if bucket.visible {
                        change
                    } else {
                        OrderChange::Sort
                    },
                );
                self.rows.extend(members.iter().map(as_row));
            }
            bucket.visible = !collapsed;
        }
    }

    fn record(&mut self, source: usize, row: Option<&DataRow>, group: Option<usize>) {
        if group.is_none() && self.keys.fields.is_empty() {
            self.rows.push(VisualRow::Data { source });
            return;
        }
        self.keys.push(row);
        let id = if let Some(column) = group {
            let label = row.map_or("", |r| {
                r.group
                    .as_deref()
                    .unwrap_or_else(|| cell_text(r, column, &mut self.cell))
            });
            self.groups.add(label)
        } else {
            0
        };
        self.kept.push(Record { source, group: id });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectionCache;
    use rstui_core::{Line, Span};
    use std::{cell::Cell, collections::BTreeMap};

    // Deliberately allocate lowercase strings and sort stably, with no shared
    // key storage or comparison code from the reusable implementation.
    fn reference(
        columns: &[DataColumn],
        rows: &[DataRow],
        state: &DataTableState,
    ) -> Vec<VisualRow> {
        let text = |i: usize, c| rows[i].cell_text(c).unwrap_or_default().into_owned();
        let needle = state.filter().to_lowercase();
        let filtered = (0..rows.len()).filter(|&i| {
            needle.is_empty()
                || (0..rows[i].cell_count()).any(|c| text(i, c).to_lowercase().contains(&needle))
        });
        let sorted = |mut values: Vec<usize>| {
            for &(column, direction) in state.sort_keys().iter().rev() {
                if direction == SortDirection::Descending {
                    values.sort_by_key(|&i| std::cmp::Reverse(text(i, column)));
                } else {
                    values.sort_by_key(|&i| text(i, column));
                }
            }
            values.into_iter().map(|source| VisualRow::Data { source })
        };
        let Some(group) = state.grouped_by().filter(|&col| col < columns.len()) else {
            return sorted(filtered.collect()).collect();
        };
        let mut groups = BTreeMap::<String, Vec<usize>>::new();
        for i in filtered {
            let key = rows[i]
                .group
                .as_ref()
                .map_or_else(|| text(i, group), |v| v.to_string());
            groups.entry(key).or_default().push(i);
        }
        let mut ordered = groups.into_iter().collect::<Vec<_>>();
        if state.group_direction() == SortDirection::Descending {
            ordered.reverse();
        }
        let mut result = Vec::new();
        for (key, rows) in ordered {
            let collapsed = state.is_collapsed(&key);
            result.push(VisualRow::Group {
                key,
                count: rows.len(),
                collapsed,
            });
            if !collapsed {
                result.extend(sorted(rows));
            }
        }
        result
    }

    #[test]
    fn reusing_storage_preserves_filter_order_group_labels_and_stable_ties() {
        use SortDirection::{Ascending, Descending};
        let columns = ["Name", "Tag", "Region"].map(DataColumn::new);
        let rows = [
            DataRow::text(["Z", "rust", "one"]),
            DataRow::new(["Z", "rust", "two"]).group("override"),
            DataRow::new([
                Line::from(vec![Span::raw("A"), Span::raw("Σ")]),
                Line::from("Rust"),
                Line::from("one"),
            ]),
            DataRow::text(["AΣA", "🙂abc", "one"]),
            DataRow::new(["İ", "Σ", "two"]),
            DataRow::new(["case", "rust"]),
            DataRow::text(["", "rust", "two"]),
            DataRow::default(),
            DataRow::text(["Z", "rust", "one"]),
        ];
        let cache = ProjectionCache::new();
        let mut reused = DataProjection::default();
        let mut state = DataTableState::new();
        for filter in ["", "ST", "AΣ", "Σ", "ς", "i\u{307}", "🙂AB", "absent", ""] {
            state.replace_filter(filter);
            for group in [None, Some(2), Some(999), Some(0)] {
                state.set_group_by(group);
                for keys in [
                    &[][..],
                    &[(1, Ascending)],
                    &[(99, Descending), (2, Descending), (0, Ascending)],
                ] {
                    state.set_sort_keys(keys.iter().copied());
                    for _ in 0..2 {
                        state.toggle_group_direction();
                        state.toggle_collapse("one");
                        let expected = reference(&columns, &rows, &state);
                        reused.rebuild(&columns, &rows, &state);
                        assert_eq!(reused.rows(), expected);
                        cache.with_rows(&columns, &rows, &state, |actual| {
                            assert_eq!(actual, expected)
                        });
                    }
                }
            }
        }
    }

    #[test]
    fn short_keys_preserve_utf8_prefixes_nuls_both_directions_and_equal_sources() {
        use SortDirection::{Ascending, Descending};
        let columns = ["a", "b", "group"].map(DataColumn::new);
        let cases = ["", "a", "a\0", "a\0b", "abc", "aΣ", "A", "è", "Z", "🙂"];
        let rows: Vec<_> = (0..4500)
            .map(|i| {
                DataRow::text([
                    cases[(i * 71) % cases.len()],
                    cases[(i * 41 / 19) % cases.len()],
                    if i % 2 == 0 { "a" } else { "b" },
                ])
            })
            .collect();
        let mut state = DataTableState::new();
        let mut reuse = DataProjection::default();
        for group in [None, Some(2)] {
            state.set_group_by(group);
            for (a, b) in [
                (Ascending, Descending),
                (Descending, Descending),
                (Descending, Ascending),
            ] {
                state.set_sort_keys([(0, a), (1, b), (10, b)]);
                reuse.rebuild(&columns, &rows, &state);
                assert_eq!(reuse.rows(), reference(&columns, &rows, &state));
            }
        }
    }

    #[test]
    fn cached_direction_changes_preserve_ties_and_lazy_expansion() {
        use SortDirection::{Ascending as A, Descending as D};
        let cols = ["letter", "queue", "state"].map(DataColumn::new);
        let mut state = DataTableState::new();
        let mut x = 31_u64;
        let mut random = || {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            (x >> 32) as usize
        };
        for n in [0, 1, 2, 37, 5001] {
            let rows: Vec<_> = (0..n)
                .map(|i| {
                    let v = ["", "ab", "a", "aa", "x\0", "x", "y", "é", "Σ"];
                    DataRow::text([
                        v[random() % v.len()],
                        ["first", "second"][i % 2],
                        v[random() % v.len()],
                    ])
                })
                .collect();
            let cache = ProjectionCache::new();
            for grouped in [Some(1), None, Some(8)] {
                state.set_group_by(grouped);
                for columns in [vec![], vec![0], vec![2, 0], vec![0, 2, 1], vec![2, 0, 9]] {
                    for step in 0..10 {
                        let dirs = [A, D, D, A, D, A, A, D, D, A];
                        state.set_sort_keys(columns.iter().enumerate().map(|(i, &column)| {
                            let dir = if i + 1 == columns.len() {
                                dirs[step]
                            } else {
                                dirs[step / 3]
                            };
                            (column, dir)
                        }));
                        if step % 3 == 0 {
                            state.toggle_group_direction();
                        }
                        if matches!(step, 0 | 2 | 4 | 7) {
                            state.toggle_collapse_ref("first");
                        }
                        let expected = reference(&cols, &rows, &state);
                        cache.with_rows(&cols, &rows, &state, |v| {
                            assert_eq!(
                                v, expected,
                                "n={n} group={grouped:?} keys={columns:?} step={step}"
                            );
                        });
                    }
                }
            }
        }
    }

    #[test]
    fn filter_index_only_rejects_impossible_matches_and_respects_invalidation() {
        let cols = ["value", "status"].map(DataColumn::new);
        let mut rows = [
            DataRow::text(["α", "pEnding"]),
            DataRow::text(["A", "bc"]),
            DataRow::new([Line::from(vec![Span::raw("a"), Span::raw("BCd")])]),
            DataRow::text(["Kelvin", "𝛼Σ"]),
            DataRow::text(["aa\0b", "AΣ"]),
            DataRow::text(["aBCd", "xyz"]),
            DataRow::text(["HELLO", "there"]),
        ];
        let cache = ProjectionCache::indexed();
        let mut state = DataTableState::new();
        for group in [None, Some(1)] {
            state.set_group_by(group);
            for query in [
                "",
                "a",
                "B",
                "aB",
                "ABc",
                "cD",
                "aBcD",
                "abce",
                "aa\0b",
                "\0b",
                "pEnd",
                "K",
                "Kelvin",
                "α",
                "𝛼",
                "αΣ",
                "aς",
                "hello",
                "ther",
                "hellothere",
                "",
            ] {
                state.replace_filter(query);
                let expected = reference(&cols, &rows, &state);
                cache.with_rows(&cols, &rows, &state, |result| {
                    assert_eq!(result, expected, "{query:?}")
                });
            }
        }
        // Rebuild after a same-size edit, including when the next query
        // has no filter and subsequent input uses that prepared index.
        rows[1].set_text(0, "replacement");
        cache.clear();
        cache.with_rows(&cols, &rows, &state, |_| ());
        state.replace_filter("replacement");
        cache.with_rows(&cols, &rows, &state, |v| {
            assert_eq!(v, reference(&cols, &rows, &state))
        });
        let other = [DataRow::text(["replacement"]), DataRow::text(["fresh"])];
        cache.with_rows(&cols, &other, &state, |v| {
            assert_eq!(v, reference(&cols, &other, &state))
        });
        state.replace_filter("fresh");
        cache.with_rows(&cols, &other, &state, |v| {
            assert_eq!(v, reference(&cols, &other, &state))
        });
    }

    #[test]
    fn ascii_signatures_preserve_substrings_in_every_lane() {
        let mut seed = 15_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 25) as u8
        };
        for _ in 0..512 {
            let text: String = (0..40).map(|_| char::from(next())).collect();
            let masks = signatures(&text);
            for n in 1..=7 {
                for start in 0..=text.len() - n {
                    let needle = &text[start..start + n];
                    let lane = n.min(3) - 1;
                    let bits = signatures(needle)[lane];
                    assert_eq!(bits & masks[lane], bits);
                }
            }
        }
    }

    #[test]
    fn generated_rows_are_visited_once_and_missing_cells_are_empty() {
        struct Generated(Cell<usize>);
        impl RowSource for Generated {
            fn row_count(&self) -> usize {
                64
            }
            fn with_row<R>(&self, index: usize, f: impl FnOnce(&DataRow) -> R) -> Option<R> {
                self.0.set(self.0.get() + 1);
                (index % 5 != 0).then(|| f(&DataRow::text([format!("row {index}")])))
            }
        }
        let source = Generated(Cell::new(0));
        let mut view = DataProjection::default();
        let mut state = DataTableState::default();
        let columns = [DataColumn::new("name")];
        view.rebuild_source(&columns, &source, &state);
        assert_eq!((source.0.get(), view.rows().len()), (0, 64));
        state.set_sort(Some((0, SortDirection::Ascending)));
        view.rebuild_source(&columns, &source, &state);
        assert_eq!((source.0.get(), view.rows().len()), (64, 64));
        assert_eq!(view.rows()[1], VisualRow::Data { source: 5 });
        state.set_group_by(Some(0));
        state.set_filter("row");
        view.rebuild_source(&columns, &source, &state);
        assert_eq!((source.0.get(), view.rows().len()), (128, 102));
    }

    #[test]
    fn edits_invalidate_the_cache_and_nested_reads_preserve_the_parent() {
        let columns = [DataColumn::new("Room")];
        let mut rows = [DataRow::text(["general"]), DataRow::new(["support"])];
        let cache = ProjectionCache::new();
        let mut state = DataTableState::new();
        state.push_filter('s');
        state.push_filter('ö');
        assert_eq!(state.pop_filter(), Some('ö'));
        let count = |state: &DataTableState, rows: &[DataRow]| {
            cache.with_rows(&columns, rows, state, <[VisualRow]>::len)
        };
        cache.with_rows(&columns, &rows, &state, |outer| {
            assert_eq!(count(&DataTableState::new(), &rows), 2);
            cache.with_rows(&columns, &rows, &state, |inner| {
                assert_eq!(outer.as_ptr(), inner.as_ptr())
            });
            assert_eq!(outer.len(), 1);
        });
        assert!(rows[0].set_text(0, "sales"));
        assert!(!rows[0].set_text(0, "sales"));
        assert!(rows[0].set_text(0, "sales ops"));
        assert!(!rows[1].set_text(0, "new"));
        assert!(!rows[0].set_text(2, "new"));
        cache.clear();
        assert_eq!(count(&state, &rows), 2);
    }
}
