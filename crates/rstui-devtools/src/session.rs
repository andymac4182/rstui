//! [`PerfSession`] — a caller-owned ring of per-frame [`FrameSample`]s
//! plus order-statistic [`Aggregate`]s (ADR 0018 §3).
//!
//! This is **model state you own**, exactly the ADR-0012
//! `ScrollState`/`Input`/`Editor` seam: the reducer (or the runtime
//! `FrameObserver`) calls [`PerfSession::record`]; the DevTools overlay is
//! a pure projection that only *reads* it. There is no global state and no
//! retained widget tree — `rstui-devtools` adds zero rendering machinery,
//! it just gives you the numbers and a widget that draws them.

use std::time::Duration;

use crate::alloc::AllocDelta;

/// Everything measured about one event-loop iteration (one rendered, or
/// skipped, frame). Phase `Duration`s sum to roughly `total`; `produced`
/// is the RT-01 flag (did `update` actually change anything — `false`
/// means the render was skipped/idle).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameSample {
    /// Monotonic frame index since the session started.
    pub frame: u64,
    /// Draining + decoding coalesced input events.
    pub input: Duration,
    /// Reducer and command work. The runtime observer puts all batch
    /// logic here and leaves [`Self::input`] at zero.
    pub update: Duration,
    /// `App::view` projection into the back buffer.
    pub view: Duration,
    /// Buffer diff + terminal flush.
    pub flush: Duration,
    /// Whole-iteration wall time.
    pub total: Duration,
    /// RT-01: did this iteration actually change state/render?
    pub produced: bool,
    /// How many input events were coalesced into this iteration (a high
    /// value during a mouse-move flood is the latency-risk signal).
    pub events_coalesced: u32,
    /// First input event through the end of the batch. See
    /// [`Self::input_to_frame`] to exclude skipped paints.
    pub input_latency: Duration,
    /// Heap activity attributed to this iteration (via
    /// [`CountingAllocator`](crate::alloc::CountingAllocator)).
    pub alloc: AllocDelta,
}

impl FrameSample {
    /// First decoded event through state ready for a paint. For a custom
    /// recorder, this includes both explicit input time and update work.
    #[must_use]
    pub fn input_to_update(&self) -> Option<Duration> {
        (self.produced && self.events_coalesced > 0).then(|| self.input.saturating_add(self.update))
    }

    /// First decoded event through backend flush for a painted input batch.
    #[must_use]
    pub fn input_to_frame(&self) -> Option<Duration> {
        (self.produced && self.events_coalesced > 0).then_some(self.input_latency)
    }
}

/// Order statistics over one selected metric across the recorded window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Aggregate {
    /// Smallest sample — the cleanest cross-run signal (mirrors the bench
    /// harness's `min` convention).
    pub min: Duration,
    /// Lower-middle element (the bench harness's `median` convention).
    pub median: Duration,
    /// Nearest-rank 95th percentile — the "slow frame" threshold.
    pub p95: Duration,
    /// Nearest-rank 99th percentile — the "jank" threshold.
    pub p99: Duration,
    /// Largest sample (the worst stall in the window).
    pub max: Duration,
    /// Arithmetic mean.
    pub mean: Duration,
}

const INLINE: usize = 256;
mod input;
pub(crate) use input::InputHistory;
pub use input::InputStats;
mod ranks;
use ranks::Ranks;
use rstui_runtime::FrameCause;
use std::{collections::VecDeque, sync::Mutex};

/// Metrics that can be read without scanning the entire retained history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Active work, excluding idle waits.
    Total,
    /// Time spent handling messages.
    Update,
    /// Time spent painting widgets.
    View,
    /// Time spent diffing and flushing.
    Flush,
    /// First input through backend flush for batches that produced frames.
    InputLatency,
    /// First input through state ready to paint for those same batches.
    InputUpdate,
    /// Through the last input handler, before polling for another event.
    /// Only available for painted batches with recorded handler timings.
    InputHandler,
}

impl Phase {
    const ALL: [Phase; 7] = [
        Self::Total,
        Self::Update,
        Self::View,
        Self::Flush,
        Self::InputLatency,
        Self::InputUpdate,
        Self::InputHandler,
    ];

    fn value(self, sample: &FrameSample, handler: Option<Duration>) -> Option<Duration> {
        Some(match self {
            Self::Total => sample.total,
            Self::Update => sample.update,
            Self::View => sample.view,
            Self::Flush => sample.flush,
            Self::InputLatency => sample.input_to_frame()?,
            Self::InputUpdate => sample.input_to_update()?,
            Self::InputHandler => handler?,
        })
    }
}

#[derive(Debug)]
struct Entry {
    sample: FrameSample,
    handler: Option<Duration>,
    cause: Option<FrameCause>,
}

/// Totals over the current window. Counts shrink as frames leave the ring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowTotals {
    /// Frames that reached the backend.
    pub produced: usize,
    /// Number of input batches which produced a paint, counting a burst once.
    pub input_frames: usize,
    /// Painted input batches which included a separate handler measurement.
    pub handler_frames: usize,
    /// Individual input events processed.
    pub input: u64,
    /// Worker and timer completions reported through the batch observer.
    pub replies: u64,
    /// Messages delivered from bounded async inboxes, excluding command replies.
    pub messages: u64,
    /// Standalone periodic ticks.
    pub ticks: usize,
    /// Allocation calls.
    pub allocs: u128,
    /// Deallocation calls.
    pub deallocs: u128,
    /// Total allocation traffic in bytes.
    pub bytes: u128,
    /// Change in live bytes.
    pub net: i128,
    /// Sum of active work in nanoseconds.
    pub nanos: u128,
}

impl WindowTotals {
    fn adjust(&mut self, entry: &Entry, added: bool) {
        let sample = entry.sample;
        macro_rules! adjust {
            ($field:ident,$value:expr) => {
                if added {
                    self.$field += $value;
                } else {
                    self.$field -= $value;
                }
            };
        }
        adjust!(produced, usize::from(sample.produced));
        adjust!(input, u64::from(sample.events_coalesced));
        adjust!(input_frames, usize::from(sample.input_to_frame().is_some()));
        adjust!(handler_frames, usize::from(entry.handler.is_some()));
        adjust!(allocs, u128::from(sample.alloc.allocs));
        adjust!(deallocs, u128::from(sample.alloc.deallocs));
        adjust!(bytes, u128::from(sample.alloc.bytes));
        adjust!(net, i128::from(sample.alloc.net_live));
        adjust!(nanos, sample.total.as_nanos());
        match entry.cause {
            Some(FrameCause::Commands(n)) => adjust!(replies, u64::from(n)),
            Some(FrameCause::Messages(n)) => adjust!(messages, u64::from(n)),
            Some(FrameCause::Tick) => adjust!(ticks, 1),
            _ => {}
        }
    }
}

/// A fixed-capacity ring of recent [`FrameSample`]s. Call [`Self::record`]
/// on each update. The overlay can read [`Self::phase`] without sorting or
/// copying an arbitrarily long history. Windows up to 256 frames need only
/// a small inline sort. Larger windows maintain one exact rank index per phase.
#[derive(Debug)]
pub struct PerfSession {
    ring: Vec<Entry>,
    cap: usize,
    head: usize,
    count: u64,
    totals: WindowTotals,
    peak: VecDeque<(u64, u32)>,
    indexes: Option<Box<[Ranks; Phase::ALL.len()]>>,
    scratch: Mutex<Vec<Duration>>,
}

impl Clone for PerfSession {
    fn clone(&self) -> Self {
        let mut copy = Self::with_capacity(self.cap);
        copy.count = self.count.wrapping_sub(self.len() as u64);
        for i in 0..self.len() {
            let e = self.entry(i).unwrap();
            copy.push(e.sample, e.cause, e.handler);
        }
        copy
    }
}

impl PerfSession {
    /// A session retaining the last `capacity` frames (at least one).
    /// Reserve all storage for updates, indexed queries and custom aggregation.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        let indexed = cap > INLINE;
        let scratch = Mutex::new(Vec::with_capacity(if indexed { cap } else { 0 }));
        if indexed {
            // Some targets initialize the native mutex lazily, including
            // its backing storage. Pay that cost with the other reservations.
            drop(scratch.try_lock().expect("new aggregate scratch"));
        }
        Self {
            ring: Vec::with_capacity(cap),
            cap,
            head: 0,
            count: 0,
            totals: WindowTotals::default(),
            peak: VecDeque::with_capacity(cap),
            indexes: indexed.then(|| Box::new(std::array::from_fn(|_| Ranks::with_capacity(cap)))),
            scratch,
        }
    }

    /// Drop samples and reset window totals without reallocating. New frames
    /// keep their monotonic IDs, so a stale selection cannot point at a new event.
    pub fn clear(&mut self) {
        self.ring.clear();
        self.head = 0;
        self.totals = WindowTotals::default();
        self.peak.clear();
        if let Some(indexes) = self.indexes.as_deref_mut() {
            for index in indexes {
                index.clear();
            }
        }
    }

    /// Record one iteration with an automatically assigned frame number.
    pub fn record(&mut self, sample: FrameSample) {
        self.push(sample, None, None);
    }

    /// Record an iteration including the event source supplied by the live loop.
    pub fn record_batch(&mut self, sample: FrameSample, cause: FrameCause) {
        self.push(sample, Some(cause), None);
    }

    pub(crate) fn push(
        &mut self,
        mut sample: FrameSample,
        cause: Option<FrameCause>,
        handler: Option<Duration>,
    ) {
        let handler = handler.filter(|_| sample.input_to_frame().is_some());
        sample.frame = self.count;
        self.count = self.count.wrapping_add(1);
        let slot = if self.len() == self.cap {
            let evicted = &self.ring[self.head];
            self.totals.adjust(evicted, false);
            if self
                .peak
                .front()
                .is_some_and(|&(id, _)| id == evicted.sample.frame)
            {
                self.peak.pop_front();
            }
            self.head
        } else {
            self.len()
        };
        if let Some(indexes) = self.indexes.as_deref_mut() {
            for (index, phase) in indexes.iter_mut().zip(Phase::ALL) {
                index.replace(slot, phase.value(&sample, handler));
            }
        }
        let n = sample.events_coalesced;
        while self.peak.back().is_some_and(|&(_, count)| count <= n) {
            self.peak.pop_back();
        }
        self.peak.push_back((sample.frame, n));
        let entry = Entry {
            sample,
            cause,
            handler,
        };
        self.totals.adjust(&entry, true);
        if slot == self.len() {
            self.ring.push(entry);
        } else {
            self.ring[slot] = entry;
            self.head = (self.head + 1) % self.cap;
        }
    }

    /// Largest input burst among the retained frames.
    #[must_use]
    pub fn max_input(&self) -> u32 {
        self.peak.front().map_or(0, |e| e.1)
    }

    /// Running counters, including memory and command traffic.
    #[must_use]
    pub fn totals(&self) -> WindowTotals {
        self.totals
    }

    fn entry(&self, index: usize) -> Option<&Entry> {
        (index < self.len()).then(|| &self.ring[(self.head + index) % self.cap])
    }

    /// Sample by chronological position, oldest first.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&FrameSample> {
        self.entry(index).map(|e| &e.sample)
    }

    /// Look up a stable frame ID. Returns `None` when evicted or cleared.
    #[must_use]
    pub fn position(&self, frame: u64) -> Option<usize> {
        let offset = frame.wrapping_sub(self.get(0)?.frame);
        (offset < self.len() as u64).then_some(offset as usize)
    }

    /// Event source at a chronological position, if supplied.
    #[must_use]
    pub fn cause(&self, index: usize) -> Option<FrameCause> {
        self.entry(index)?.cause
    }

    /// First input through the last handler, before the empty poll and
    /// any tick. Only recorded by the runtime's input-batch observer.
    #[must_use]
    pub fn input_handler(&self, index: usize) -> Option<Duration> {
        self.entry(index)?.handler
    }

    /// Retained frames, oldest first.
    pub fn samples(&self) -> impl DoubleEndedIterator<Item = &FrameSample> + ExactSizeIterator {
        (0..self.len()).map(move |i| &self.ring[(self.head + i) % self.cap].sample)
    }

    /// Most recent frame.
    #[must_use]
    pub fn last(&self) -> Option<&FrameSample> {
        self.samples().next_back()
    }

    /// Frame count in the window.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ring.len()
    }

    /// Whether the window is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// All frames ever recorded including evicted and cleared frames.
    #[must_use]
    pub fn total_frames(&self) -> u64 {
        self.count
    }

    /// Processing throughput over active time. This includes skipped repaints.
    #[must_use]
    pub fn fps(&self) -> f32 {
        if self.totals.nanos == 0 {
            0.0
        } else {
            (self.len() as f64 * 1e9 / self.totals.nanos as f64) as f32
        }
    }

    /// Exact window statistics for a built-in phase, with logarithmic
    /// lookups for long histories. Empty windows produce zeroes.
    #[must_use]
    pub fn phase(&self, phase: Phase) -> Aggregate {
        if let Some(indexes) = &self.indexes {
            return indexes[phase as usize].aggregate();
        }
        inline(
            self.ring
                .iter()
                .filter_map(|e| phase.value(&e.sample, e.handler)),
        )
    }

    /// Exact statistics for a custom selector. Use [`Self::phase`] for
    /// the built-in timings. For a long window, this borrows the reserved
    /// scratch buffer. Concurrent or nested calls get their own workspace.
    #[must_use]
    pub fn aggregate(&self, select: impl Fn(&FrameSample) -> Duration) -> Aggregate {
        if self.len() <= INLINE {
            return inline(self.samples().map(select));
        }
        match self.scratch.try_lock() {
            Ok(mut scratch) => self.aggregate_into(select, &mut scratch),
            Err(std::sync::TryLockError::Poisoned(e)) => {
                self.aggregate_into(select, &mut e.into_inner())
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                self.aggregate_into(select, &mut Vec::with_capacity(self.len()))
            }
        }
    }

    /// Reuse a caller-owned buffer for custom statistics on parallel readers.
    /// Reserve the capacity of the session to avoid reallocation.
    pub fn aggregate_into(
        &self,
        select: impl Fn(&FrameSample) -> Duration,
        scratch: &mut Vec<Duration>,
    ) -> Aggregate {
        scratch.clear();
        scratch.extend(self.samples().map(select));
        aggregate(scratch)
    }

    /// The retained frame with the largest value of a selected metric.
    #[must_use]
    pub fn worst(&self, select: impl Fn(&FrameSample) -> Duration) -> Option<&FrameSample> {
        self.samples().max_by_key(|s| select(s))
    }
}

fn mean(sum: u128, n: usize) -> Duration {
    duration(sum / n as u128)
}

fn duration(ns: u128) -> Duration {
    Duration::new((ns / 1_000_000_000) as u64, (ns % 1_000_000_000) as u32)
}

fn inline(values: impl Iterator<Item = Duration>) -> Aggregate {
    let mut buf = [Duration::ZERO; INLINE];
    let mut n = 0;
    for v in values {
        buf[n] = v;
        n += 1;
    }
    aggregate(&mut buf[..n])
}

fn aggregate(values: &mut [Duration]) -> Aggregate {
    let n = values.len();
    if n == 0 {
        return Aggregate::default();
    }
    values.sort_unstable();
    Aggregate {
        min: values[0],
        median: values[(n - 1) / 2],
        p95: values[nearest_rank(95, n)],
        p99: values[nearest_rank(99, n)],
        max: values[n - 1],
        mean: mean(values.iter().map(Duration::as_nanos).sum(), n),
    }
}

/// Nearest-rank index for the `p`-th percentile of `n` sorted samples:
/// `ceil(p/100 · n) − 1`, clamped to `0..n`.
fn nearest_rank(p: u32, n: usize) -> usize {
    debug_assert!(n > 0 && p <= 100);
    let rank = ((u64::from(p) * n as u64).div_ceil(100)) as usize;
    rank.saturating_sub(1).min(n - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn sample(total_ms: u64) -> FrameSample {
        FrameSample {
            total: ms(total_ms),
            view: ms(total_ms / 2),
            ..FrameSample::default()
        }
    }

    #[test]
    fn input_percentiles_track_only_painted_input_across_eviction() {
        for capacity in [4, 257] {
            let mut session = PerfSession::with_capacity(capacity);
            let input = FrameSample {
                events_coalesced: 32,
                input: Duration::from_nanos(120),
                update: Duration::from_nanos(280),
                input_latency: Duration::from_micros(55),
                produced: true,
                ..FrameSample::default()
            };
            session.record_batch(input, FrameCause::Input(32));
            let skipped = FrameSample {
                produced: false,
                input_latency: Duration::MAX,
                update: Duration::MAX,
                ..input
            };
            session.record_batch(skipped, FrameCause::Input(32));
            let tick = FrameSample {
                events_coalesced: 0,
                input_latency: Duration::MAX,
                update: Duration::MAX,
                ..input
            };
            for _ in 2..capacity {
                session.record_batch(tick, FrameCause::Tick);
            }
            assert_eq!(session.totals().input, 64);
            assert_eq!(session.totals().input_frames, 1);
            assert_eq!(
                session.phase(Phase::InputUpdate).p99,
                Duration::from_nanos(400)
            );
            assert_eq!(
                session.phase(Phase::InputLatency).median,
                Duration::from_micros(55)
            );
            assert_eq!(session.phase(Phase::Update).max, Duration::MAX);
            session.record_batch(tick, FrameCause::Tick);
            assert_eq!(session.totals().input_frames, 0);
            for phase in [Phase::InputLatency, Phase::InputUpdate] {
                assert_eq!(session.phase(phase), Aggregate::default());
            }
        }
    }

    #[test]
    fn ring_wraps_keeping_the_last_capacity_in_order() {
        let mut s = PerfSession::with_capacity(3);
        assert!(s.is_empty());
        for i in 1..=5 {
            s.record(sample(i));
        }
        assert_eq!(s.len(), 3);
        assert_eq!(s.total_frames(), 5);
        // Oldest-first: the last 3 recorded (totals 3,4,5).
        let totals: Vec<u64> = s.samples().map(|x| x.total.as_millis() as u64).collect();
        assert_eq!(totals, vec![3, 4, 5]);
        // Monotonic frame indices were assigned (0..5), last three kept.
        let frames: Vec<u64> = s.samples().map(|x| x.frame).collect();
        assert_eq!(frames, vec![2, 3, 4]);
        assert_eq!(s.last().unwrap().frame, 4);
    }

    #[test]
    fn capacity_is_clamped_to_at_least_one() {
        let mut s = PerfSession::with_capacity(0);
        s.record(sample(7));
        s.record(sample(9));
        assert_eq!(s.len(), 1);
        assert_eq!(s.last().unwrap().total, ms(9));
        assert_eq!(s.total_frames(), 2);
    }

    #[test]
    fn aggregate_order_statistics_are_exact() {
        let mut s = PerfSession::with_capacity(16);
        // Deterministic spread 1..=10 ms.
        for n in 1..=10 {
            s.record(sample(n));
        }
        let a = s.aggregate(|x| x.total);
        assert_eq!(a.min, ms(1));
        assert_eq!(a.max, ms(10));
        // n=10 → median = sorted[(10-1)/2] = sorted[4] = 5 ms.
        assert_eq!(a.median, ms(5));
        // nearest-rank: p95 → ceil(0.95·10)=10 → idx 9 → 10 ms;
        // p99 → ceil(0.99·10)=10 → idx 9 → 10 ms.
        assert_eq!(a.p95, ms(10));
        assert_eq!(a.p99, ms(10));
        // mean = (1+..+10)/10 = 5.5 ms.
        assert_eq!(a.mean, Duration::from_micros(5_500));
        // A selector projecting a different field still works.
        assert_eq!(s.aggregate(|x| x.view).max, ms(5)); // view = total/2, max at total=10
    }

    #[test]
    fn empty_aggregate_and_fps_are_zero_not_a_panic() {
        let s = PerfSession::with_capacity(4);
        assert_eq!(s.aggregate(|x| x.total), Aggregate::default());
        assert_eq!(s.fps(), 0.0);
        assert!(s.worst(|x| x.total).is_none());
        assert!(s.last().is_none());
    }

    #[test]
    fn fps_and_worst_match_the_recorded_window() {
        let mut s = PerfSession::with_capacity(8);
        // Four frames at 10 ms each → 40 ms total → 100 fps.
        for _ in 0..4 {
            s.record(sample(10));
        }
        assert!((s.fps() - 100.0).abs() < 0.01);
        // Introduce a 50 ms stall; it must be the `worst` by total.
        s.record(sample(50));
        assert_eq!(s.worst(|x| x.total).unwrap().total, ms(50));
        let a = s.aggregate(|x| x.total);
        assert_eq!(a.max, ms(50));
        assert_eq!(a.min, ms(10));
    }

    #[test]
    fn nearest_rank_matches_the_classic_definition() {
        // 100 samples 1..=100 ms: p95 → 95 ms, p99 → 99 ms, p50 (median
        // via (n-1)/2) → sorted[49] = 50 ms.
        let mut s = PerfSession::with_capacity(128);
        for n in 1..=100 {
            s.record(sample(n));
        }
        let a = s.aggregate(|x| x.total);
        assert_eq!(a.p95, ms(95));
        assert_eq!(a.p99, ms(99));
        assert_eq!(a.median, ms(50));
        assert_eq!(a.min, ms(1));
        assert_eq!(a.max, ms(100));
    }
}

#[cfg(test)]
mod rolling {
    use super::*;

    #[test]
    fn moving_window_matches_sorted_oracle_after_replacements_and_resets() {
        for cap in [1, 13, 256, 257, 511, 1024] {
            let mut state = 0x61e237a5u32;
            let mut s = PerfSession::with_capacity(cap);
            let mut oracle = VecDeque::new();
            for i in 0..10_000u64 {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                // Exercise sorted, reverse, identical and duplicate-heavy data.
                let nanos = match i / 2000 {
                    0 => i,
                    1 => 4000 - i,
                    2 => 0,
                    3 => u64::from(state % 31),
                    _ => u64::from(state),
                };
                let mut v = FrameSample {
                    frame: i,
                    total: Duration::from_nanos(nanos),
                    update: Duration::from_nanos(nanos % 67),
                    view: Duration::from_nanos(nanos % 773),
                    flush: Duration::from_nanos(nanos % 91),
                    input_latency: Duration::from_nanos(nanos / 2),
                    produced: state % 5 != 0,
                    events_coalesced: state % 130,
                    alloc: AllocDelta {
                        bytes: u64::from(state),
                        allocs: u64::from(state % 77),
                        deallocs: 3,
                        net_live: i64::from((state % 39) as i32 - 19),
                    },
                    ..FrameSample::default()
                };
                let cause = match state % 4 {
                    0 => FrameCause::Tick,
                    1 => FrameCause::Commands(state % 29),
                    2 => FrameCause::Messages(state % 1024 + 1),
                    _ => FrameCause::Input(v.events_coalesced.max(1)),
                };
                v.events_coalesced = if let FrameCause::Input(n) = cause {
                    n
                } else {
                    0
                };
                if i == 4111 {
                    s.clear();
                    assert_eq!(s.len(), 0);
                    assert_eq!(s.total_frames(), i);
                    assert_eq!(s.phase(Phase::View), Aggregate::default());
                    oracle.clear();
                }
                s.record_batch(v, cause);
                if oracle.len() == cap {
                    oracle.pop_front();
                }
                oracle.push_back((v, cause));
                assert_eq!(s.last(), Some(&v));
                assert_eq!(s.position(i), Some(oracle.len() - 1));
                assert_eq!(s.position(i - (oracle.len() as u64 - 1)), Some(0));
                assert_eq!(s.position(i.wrapping_sub(oracle.len() as u64)), None);
                assert_eq!(s.cause(s.len() - 1), Some(cause));
                if i % 103 != 0 && i != 9999 {
                    continue;
                }
                for phase in Phase::ALL {
                    let mut times: Vec<_> = oracle
                        .iter()
                        .filter_map(|(sample, _)| phase.value(sample, None))
                        .collect();
                    assert_eq!(
                        s.phase(phase),
                        aggregate(&mut times),
                        "{phase:?} {cap} frame {i}"
                    );
                }
                assert_eq!(s.aggregate(|f| f.total), s.phase(Phase::Total));
                let t = s.totals();
                assert_eq!(
                    t.input_frames,
                    oracle
                        .iter()
                        .filter(|(v, _)| v.produced && v.events_coalesced > 0)
                        .count()
                );
                assert_eq!(
                    t.produced,
                    oracle.iter().filter(|(v, _)| v.produced).count()
                );
                assert_eq!(
                    t.bytes,
                    oracle
                        .iter()
                        .map(|(v, _)| u128::from(v.alloc.bytes))
                        .sum::<u128>()
                );
                assert_eq!(
                    t.net,
                    oracle
                        .iter()
                        .map(|(v, _)| i128::from(v.alloc.net_live))
                        .sum::<i128>()
                );
                assert_eq!(
                    t.replies,
                    oracle
                        .iter()
                        .map(|(_, c)| if let FrameCause::Commands(n) = c {
                            u64::from(*n)
                        } else {
                            0
                        })
                        .sum::<u64>()
                );
                assert_eq!(
                    t.messages,
                    oracle
                        .iter()
                        .map(|(_, cause)| match cause {
                            FrameCause::Messages(n) => u64::from(*n),
                            _ => 0,
                        })
                        .sum::<u64>()
                );
                assert_eq!(
                    s.max_input(),
                    oracle
                        .iter()
                        .map(|(v, _)| v.events_coalesced)
                        .max()
                        .unwrap()
                );
            }
            let copy = s.clone();
            assert_eq!(copy.total_frames(), s.total_frames());
            assert_eq!(copy.totals(), s.totals());
            assert!(copy.samples().eq(s.samples()));
            assert_eq!(
                copy.phase(Phase::InputLatency),
                s.phase(Phase::InputLatency)
            );
        }
    }

    #[test]
    fn duration_sums_are_wider_than_one_sample() {
        let mut session = PerfSession::with_capacity(300);
        for _ in 0..700 {
            session.record(FrameSample {
                total: Duration::MAX,
                ..FrameSample::default()
            });
        }
        assert_eq!(session.phase(Phase::Total).mean, Duration::MAX);
        assert_eq!(session.aggregate(|f| f.total).mean, Duration::MAX);
        let inner = session.aggregate(|_| session.aggregate(|s| s.total).min);
        assert_eq!(inner.max, Duration::MAX);
    }
}
