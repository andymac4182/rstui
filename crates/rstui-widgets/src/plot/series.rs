//! Bounded time series with stable selection IDs and extrema-preserving sampling.
//!
//! The circular buffer and range index are allocated once. Each push or
//! range query takes O(log capacity) time. Sampling visits visible terminal
//! columns and emits at most four times the width plus two boundary neighbors.

use super::PlotScale;
use std::{num::NonZeroUsize, ops::Range};

/// A time-series observation with an application key shared by charts and rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotSample {
    /// Strictly increasing stable ID. Gaps between IDs are fine.
    pub id: u64,
    /// Nondecreasing finite timestamp or other X coordinate.
    pub x: f64,
    /// Finite measurement.
    pub y: f64,
}
impl PlotSample {
    /// One observation.
    #[must_use]
    pub const fn new(id: u64, x: f64, y: f64) -> Self {
        Self { id, x, y }
    }
}

/// A rejected input leaves the ring and index unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleError {
    /// Non-finite X or Y.
    Invalid,
    /// Duplicate or decreasing ID or decreasing X.
    Order,
}
impl std::fmt::Display for SampleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "time series values must be finite",
            Self::Order => "sample IDs must increase and timestamps cannot decrease",
        })
    }
}
impl std::error::Error for SampleError {}

// Physical indices. Ties resolve to the earliest ID even after wrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Extrema {
    min: usize,
    max: usize,
}
impl Extrema {
    const EMPTY: Self = Self::one(usize::MAX);
    const fn one(i: usize) -> Self {
        Self { min: i, max: i }
    }
    fn merge(self, other: Self, samples: &[PlotSample]) -> Self {
        if self == Self::EMPTY {
            return other;
        }
        if other == Self::EMPTY {
            return self;
        }
        let (a, b) = (samples[self.min], samples[other.min]);
        let min = if (a.y, a.id) < (b.y, b.id) {
            self.min
        } else {
            other.min
        };
        let (a, b) = (samples[self.max], samples[other.max]);
        let max = if a.y > b.y || a.y == b.y && a.id < b.id {
            self.max
        } else {
            other.max
        };
        Self { min, max }
    }
}

/// Fixed-capacity ordered samples, indexed by logical row, X and stable ID.
/// Row zero is the oldest observation.
#[derive(Debug)]
pub struct TimeSeries {
    head: usize,
    samples: Vec<PlotSample>,
    // Iterative segment tree. Leaves at n..2n refer directly to samples.
    tree: Vec<Extrema>,
    stride: f64,
    regular: usize,
}
impl TimeSeries {
    /// Reserve the sample ring and index for `capacity` observations.
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        let n = capacity.get();
        Self {
            head: 0,
            stride: 0.,
            regular: 0,
            samples: Vec::with_capacity(n),
            tree: vec![Extrema::EMPTY; n],
        }
    }
    /// Maximum retained observations.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.tree.len()
    }
    /// Current observations.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }
    /// Whether the series has no observations yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
    /// Clear the history without releasing storage.
    pub fn clear(&mut self) {
        self.samples.clear();
        self.head = 0;
        self.regular = 0;
        self.stride = 0.;
        self.tree.fill(Extrema::EMPTY);
    }
    fn node(&self, i: usize) -> Extrema {
        if i < self.capacity() {
            self.tree[i]
        } else if i - self.capacity() < self.len() {
            Extrema::one(i - self.capacity())
        } else {
            Extrema::EMPTY
        }
    }
    /// Append a new point. At capacity return the evicted sample.
    pub fn push(&mut self, sample: PlotSample) -> Result<Option<PlotSample>, SampleError> {
        let previous = self.last();
        Self::validate(previous, sample)?;
        let (slot, evicted) = self.insert(sample, previous);
        let n = self.capacity();
        let mut parent = (n + slot) / 2;
        while parent != 0 {
            let old = self.tree[parent];
            let next = self
                .node(parent * 2)
                .merge(self.node(parent * 2 + 1), &self.samples);
            // If a retained extremum itself was overwritten, its value may
            // have changed even when the physical index is unchanged.
            if next == old && old.min != slot && old.max != slot {
                break;
            }
            self.tree[parent] = next;
            parent /= 2;
        }
        Ok(evicted)
    }
    /// Append an ordered batch and return the number of evicted observations,
    /// including values displaced by later entries in the same batch.
    ///
    /// An invalid sample rejects the whole batch. The order and finite-value
    /// requirements are the same as for [`Self::push`]. Storage does not grow.
    /// Index maintenance takes O(batch length + log capacity) time.
    ///
    /// ```
    /// use rstui_widgets::{PlotSample, TimeSeries};
    /// let mut points = TimeSeries::new(2usize.try_into().unwrap());
    /// let first = PlotSample::new(10, 0., 7.);
    /// let peak = PlotSample::new(11, 1., 16.);
    /// let last = PlotSample::new(12, 2., 4.);
    /// assert_eq!(points.push_batch(&[first, peak, last]), Ok(1));
    /// assert_eq!(points.extrema(0..2), Some((last, peak)));
    /// ```
    pub fn push_batch(&mut self, batch: &[PlotSample]) -> Result<usize, SampleError> {
        match batch {
            [] => return Ok(0),
            [sample] => return self.push(*sample).map(|v| usize::from(v.is_some())),
            _ => {}
        }

        let mut previous = self.last();
        for &sample in batch {
            Self::validate(previous, sample)?;
            previous = Some(sample);
        }
        let n = self.capacity();
        let start = self.physical(self.len());
        let dropped = batch.len().saturating_sub(n - self.len());
        for &sample in batch {
            self.insert(sample, self.last());
        }

        if batch.len() >= n {
            for parent in (1..n).rev() {
                self.rebuild(parent);
            }
        } else {
            let end = start + batch.len();
            self.rebuild_range(start..end.min(n));
            if end > n {
                self.rebuild_range(0..end - n);
            }
        }
        Ok(dropped)
    }

    fn rebuild(&mut self, parent: usize) {
        self.tree[parent] = self
            .node(2 * parent)
            .merge(self.node(2 * parent + 1), &self.samples);
    }

    fn rebuild_range(&mut self, slots: Range<usize>) {
        // Parents of a contiguous run are contiguous at every level.
        // With an odd capacity the first and last leaves can differ
        // in depth, so keep going until the last path reaches the root.
        let mut first = self.capacity() + slots.start;
        let mut last = self.capacity() + slots.end - 1;
        while last > 1 {
            first /= 2;
            last /= 2;
            for parent in first.max(1)..=last {
                self.rebuild(parent);
            }
        }
    }

    fn validate(previous: Option<PlotSample>, sample: PlotSample) -> Result<(), SampleError> {
        if !sample.x.is_finite() || !sample.y.is_finite() {
            return Err(SampleError::Invalid);
        }
        if previous.is_some_and(|prev| sample.id <= prev.id || sample.x < prev.x) {
            return Err(SampleError::Order);
        }
        Ok(())
    }

    fn insert(
        &mut self,
        sample: PlotSample,
        previous: Option<PlotSample>,
    ) -> (usize, Option<PlotSample>) {
        let n = self.capacity();
        // Track the exact, equally spaced integer suffix. In this range
        // even the difference between the endpoints fits in a double.
        const EXACT: f64 = 4_503_599_627_370_496.;
        if let Some(prev) = previous {
            let step = sample.x - prev.x;
            if step > 0.
                && sample.x.abs() <= EXACT
                && prev.x.abs() <= EXACT
                && sample.x.fract() == 0.
                && prev.x.fract() == 0.
            {
                self.regular = if self.stride == step {
                    (self.regular + 1).min(n)
                } else {
                    2.min(n)
                };
                self.stride = step;
            } else {
                self.regular = 1;
                self.stride = 0.;
            }
        } else {
            self.regular = 1;
        }
        if self.len() == n {
            let i = self.head;
            self.head = (i + 1) % n;
            (i, Some(std::mem::replace(&mut self.samples[i], sample)))
        } else {
            self.samples.push(sample);
            (self.len() - 1, None)
        }
    }
    fn physical(&self, row: usize) -> usize {
        let idx = self.head + row;
        if idx >= self.capacity() {
            idx - self.capacity()
        } else {
            idx
        }
    }
    fn logical(&self, slot: usize) -> usize {
        if slot < self.head {
            self.capacity() - self.head + slot
        } else {
            slot - self.head
        }
    }
    fn at(&self, row: usize) -> PlotSample {
        self.samples[self.physical(row)]
    }
    /// Observation at an oldest-first row.
    #[must_use]
    pub fn get(&self, row: usize) -> Option<PlotSample> {
        (row < self.len()).then(|| self.at(row))
    }
    /// Most recent observation.
    #[must_use]
    pub fn last(&self) -> Option<PlotSample> {
        self.get(self.len().checked_sub(1)?)
    }
    fn partition(&self, span: Range<usize>, mut before: impl FnMut(PlotSample) -> bool) -> usize {
        let (mut lo, mut hi) = (span.start, span.end);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if before(self.at(mid)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
    /// Logical row for an ID, or none if it has been evicted.
    #[must_use]
    pub fn row(&self, id: u64) -> Option<usize> {
        let i = self.partition(0..self.len(), |s| s.id < id);
        self.get(i).filter(|s| s.id == id).map(|_| i)
    }
    /// Rows in a closed X domain in either direction. Duplicate times stay together.
    #[must_use]
    pub fn window(&self, a: f64, b: f64) -> Range<usize> {
        if a.is_nan() || b.is_nan() {
            return 0..0;
        }
        let start = self.partition(0..self.len(), |s| s.x < a.min(b));
        let end = self.partition(start..self.len(), |s| s.x <= a.max(b));
        start..end
    }
    /// Closest observation by X. Equal distances favor earlier timestamps,
    /// then the earliest ID. Use the returned ID to select a linked table row.
    #[must_use]
    pub fn nearest(&self, x: f64) -> Option<PlotSample> {
        self.nearest_in(x, 0..self.len())
    }
    /// Restrict nearest-point lookup to the visible rows of a chart.
    #[must_use]
    pub fn nearest_in(&self, x: f64, rows: Range<usize>) -> Option<PlotSample> {
        if !x.is_finite() || rows.is_empty() || rows.end > self.len() {
            return None;
        }
        let after = self.partition(rows.clone(), |s| s.x < x);
        if after == rows.start {
            return self.get(rows.start);
        }
        let left = self.at(after - 1);
        if after < rows.end {
            let right = self.at(after);
            if right.x - x < x - left.x {
                return Some(right);
            }
        }
        let first = self.partition(rows.start..after, |s| s.x < left.x);
        self.get(first)
    }

    // Each physical interval passed here is in chronological order. The
    // left accumulator grows towards newer samples, the right towards
    // older ones. On a tie keep the left value and replace the right.
    fn query(&self, slots: Range<usize>) -> Extrema {
        #[derive(Clone, Copy)]
        struct Bounds {
            low: f64,
            high: f64,
            slots: Extrema,
        }
        impl Bounds {
            fn merge(self, newer: Self) -> Self {
                Self {
                    low: if self.low <= newer.low {
                        self.low
                    } else {
                        newer.low
                    },
                    high: if self.high >= newer.high {
                        self.high
                    } else {
                        newer.high
                    },
                    slots: Extrema {
                        min: if self.low <= newer.low {
                            self.slots.min
                        } else {
                            newer.slots.min
                        },
                        max: if self.high >= newer.high {
                            self.slots.max
                        } else {
                            newer.slots.max
                        },
                    },
                }
            }
        }
        let n = self.capacity();
        let get = |i: usize| {
            let slots = if i < n {
                self.tree[i]
            } else {
                Extrema::one(i - n)
            };
            Bounds {
                low: self.samples[slots.min].y,
                high: self.samples[slots.max].y,
                slots,
            }
        };
        let (mut a, mut b) = (n + slots.start, n + slots.end);
        let mut left = Bounds {
            low: f64::INFINITY,
            high: f64::NEG_INFINITY,
            slots: Extrema::EMPTY,
        };
        let mut right = left;
        while a < b {
            if a % 2 == 1 {
                left = left.merge(get(a));
                a += 1;
            }
            if b % 2 == 1 {
                b -= 1;
                right = get(b).merge(right);
            }
            a /= 2;
            b /= 2;
        }
        left.merge(right).slots
    }
    fn extrema_slots(&self, rows: Range<usize>) -> Extrema {
        let start = self.physical(rows.start);
        let end = start + rows.len();
        if end <= self.capacity() {
            self.query(start..end)
        } else {
            self.query(start..self.capacity())
                .merge(self.query(0..end - self.capacity()), &self.samples)
        }
    }
    /// Lowest and highest Y in a valid, nonempty logical range.
    #[must_use]
    pub fn extrema(&self, rows: Range<usize>) -> Option<(PlotSample, PlotSample)> {
        if rows.is_empty() || rows.end > self.len() {
            return None;
        }
        let found = self.extrema_slots(rows);
        Some((self.samples[found.min], self.samples[found.max]))
    }
}

/// A reusable line projection. A column retains its first, last, minimum
/// and maximum samples in source order. One offscreen neighbor per side
/// keeps segments crossing an edge connected. At most 4 × width + 2 points.
#[derive(Debug, Default, Clone)]
pub struct SampledLine {
    points: Vec<(f64, f64)>,
    ids: Vec<u64>,
    ends: Vec<usize>,
    plan: Option<(u16, usize, f64)>,
}
impl SampledLine {
    /// Reserve enough space for any series at this terminal width.
    #[must_use]
    pub fn new(width: u16) -> Self {
        let n = usize::from(width) * 4 + 2;
        Self {
            points: Vec::with_capacity(n),
            ids: Vec::with_capacity(n),
            ends: Vec::with_capacity(usize::from(width)),
            plan: None,
        }
    }
    /// Geometry for a [`super::PlotMark::Line`] or [`super::PlotMark::Area`].
    #[must_use]
    pub fn points(&self) -> &[(f64, f64)] {
        &self.points
    }
    /// Parallel stable keys, in chronological order.
    #[must_use]
    pub fn ids(&self) -> &[u64] {
        &self.ids
    }
    fn push(&mut self, s: PlotSample) {
        self.points.push((s.x, s.y));
        self.ids.push(s.id);
    }
    fn bucket(&mut self, series: &TimeSeries, start: usize, end: usize) {
        if end - start <= 4 {
            for i in start..end {
                self.push(series.at(i));
            }
        } else {
            let range = series.extrema_slots(start..end);
            let min = series.logical(range.min);
            let max = series.logical(range.max);
            let a = min.min(max);
            let b = min.max(max);
            self.push(series.at(start));
            if a > start && a < end - 1 {
                self.push(series.at(a));
            }
            if b > a && b < end - 1 {
                self.push(series.at(b));
            }
            self.push(series.at(end - 1));
        }
    }
    /// Rebuild after a data, domain or width change. Pass the inner plot width
    /// returned by [`super::Plot::layout`]. Reuses existing storage.
    pub fn update(&mut self, series: &TimeSeries, scale: PlotScale, width: u16) {
        self.update_rows(series, 0..series.len(), scale, width);
    }
    /// Limit the sampling source to a logical range. Useful for a brushed
    /// region or viewport that splits a run of identical timestamps.
    /// Empty and invalid ranges clear the projection.
    pub fn update_rows(
        &mut self,
        series: &TimeSeries,
        rows: Range<usize>,
        scale: PlotScale,
        width: u16,
    ) {
        self.points.clear();
        self.ids.clear();
        if width == 0 || rows.is_empty() || rows.end > series.len() {
            return;
        }
        let [lo, hi] = scale.domain();
        let all = series.window(lo, hi);
        let visible = all.start.max(rows.start)..all.end.min(rows.end);
        if visible.end <= rows.start || visible.start >= rows.end {
            return;
        }
        if visible.len() <= usize::from(width) {
            let first = visible.start.saturating_sub(1).max(rows.start);
            let end = (visible.end + 1).min(rows.end);
            for i in first..end {
                self.push(series.at(i));
            }
            return;
        }
        if visible.start > rows.start {
            self.push(series.at(visible.start - 1));
        }
        // On scrolling fixed-interval plots, exact relative bucket
        // boundaries repeat even as the underlying observations change.
        // Never reuse them for irregular timestamps or a different scale.
        let cache = visible == rows
            && series.len() - rows.start <= series.regular
            && lo < hi
            && scale.kind() != super::ScaleKind::Log
            && lo == series.at(rows.start).x
            && hi == series.at(rows.end - 1).x;
        if cache {
            let key = (width, visible.len(), series.stride);
            if self.plan == Some(key) {
                let mut first = visible.start;
                for i in 0..self.ends.len() {
                    let end = visible.start + self.ends[i];
                    self.bucket(series, first, end);
                    first = end;
                }
                return;
            }
            self.ends.clear();
            self.plan = Some(key);
        }
        let mut start = visible.start;
        let last = f64::from(width - 1);
        let column = |sample: PlotSample| {
            let t = scale.fraction(sample.x).unwrap_or(0.);
            let col = (t * last).round() as u16;
            if lo <= hi { col } else { width - 1 - col }
        };
        // Estimate the end of each bucket by interpolation. Uniformly
        // spaced data usually takes two adjacent reads. Check both sides
        // against the exact pixel transform, including reversed ties.
        // Irregular input falls back to a bounded binary search.
        let origin = series.at(visible.start).x;
        let spread = series.at(visible.end - 1).x - origin;
        let density = (visible.len() - 1) as f64 / spread;
        while start < visible.end {
            let col = column(series.at(start));
            let end = if col == width - 1 || start + 1 == visible.end {
                visible.end
            } else {
                let fraction = (f64::from(col) + 0.5) / last;
                let at = scale
                    .value(if lo <= hi { fraction } else { 1. - fraction })
                    .unwrap_or(origin);
                let delta = (at - origin) * density;
                let offset = if lo <= hi {
                    delta.ceil()
                } else {
                    delta.floor() + 1.
                };
                let guess = visible
                    .start
                    .saturating_add(offset as usize)
                    .clamp(start + 1, visible.end);
                if column(series.at(guess - 1)) > col {
                    series.partition(start + 1..guess - 1, |s| column(s) <= col)
                } else if guess < visible.end && column(series.at(guess)) <= col {
                    series.partition(guess + 1..visible.end, |s| column(s) <= col)
                } else {
                    guess
                }
            };
            self.bucket(series, start, end);
            if cache {
                self.ends.push(end - visible.start);
            }
            start = end;
        }
        if visible.end < rows.end {
            self.push(series.at(visible.end));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &TimeSeries, b: &TimeSeries) {
        assert_eq!(a.samples, b.samples);
        assert_eq!(a.head, b.head);
        assert_eq!(a.regular, b.regular);
        assert_eq!(a.stride, b.stride);
        assert_eq!(a.tree, b.tree);
    }

    #[test]
    fn batches_match_individual_pushes_through_wrap_partial_and_total_replacement() {
        for capacity in (1..=35).chain([63, 64, 65, 127, 256, 257]) {
            let cap = NonZeroUsize::new(capacity).unwrap();
            let mut batch = TimeSeries::new(cap);
            let mut serial = TimeSeries::new(cap);
            let mut id = 0;
            for round in 0..30 {
                let n = match round {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => capacity,
                    4 => capacity + 2,
                    5 => capacity * 2 + 1,
                    _ => (round * 7) % capacity + 1,
                };
                let updates: Vec<_> = (0..n)
                    .map(|_| {
                        id += 1;
                        // Equal timestamps, ties at both extrema and data
                        // crossing the start of a circular buffer.
                        PlotSample::new(id * 3, (id / 3) as f64, (id * 43 % 7) as f64)
                    })
                    .collect();
                let mut dropped = 0;
                for &sample in &updates {
                    dropped += usize::from(serial.push(sample).unwrap().is_some());
                }
                assert_eq!(batch.push_batch(&updates), Ok(dropped));
                same(&batch, &serial);
                for first in 0..batch.len() {
                    let mut low = batch.at(first);
                    let mut high = low;
                    for last in first..batch.len() {
                        let s = batch.at(last);
                        if s.y < low.y {
                            low = s;
                        }
                        if s.y > high.y {
                            high = s;
                        }
                        assert_eq!(batch.extrema(first..last + 1), Some((low, high)));
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_batches_cannot_partially_replace_samples_or_change_spacing() {
        let cap = NonZeroUsize::new(5).unwrap();
        let mut batch = TimeSeries::new(cap);
        let mut original = TimeSeries::new(cap);
        let sample = |i| PlotSample::new(i, i as f64, i as f64);
        for i in 0..9 {
            batch.push(sample(i)).unwrap();
            original.push(sample(i)).unwrap();
        }
        for (invalid, reason) in [
            (PlotSample::new(17, 17., f64::NAN), SampleError::Invalid),
            (PlotSample::new(17, f64::INFINITY, 0.), SampleError::Invalid),
            (PlotSample::new(17, 15., 0.), SampleError::Order),
            (sample(16), SampleError::Order),
            (sample(8), SampleError::Order),
        ] {
            let mut data: Vec<_> = (9..=16).map(sample).collect();
            data.push(invalid);
            assert_eq!(batch.push_batch(&data), Err(reason));
            same(&batch, &original);
        }
        assert_eq!(
            batch.push_batch(&[sample(8), sample(9)]),
            Err(SampleError::Order)
        );
        same(&batch, &original);
        assert_eq!(batch.push_batch(&[sample(9), sample(10)]), Ok(2));
        assert_eq!(batch.regular, 5);
    }
}
