//! Correlate decoded input, reducer completion and flush with an external
//! input driver. Event classes are optional. No input contents are retained.
use crate::alloc::{AllocDelta, AllocSnapshot, HeapCounters, reallocations, snapshot};
use rstui_runtime::{FrameCause, FrameMetrics, FrameObserver, InputKind};
use std::io::{self, Write};
use std::time::{Duration, Instant};

/// One input batch measured on the driver's clock. A burst of motion
/// reports has individual handlers and can share one draw.
#[derive(Clone, Copy, Debug)]
pub struct InputBatch {
    /// Runtime batch number, including any intervening non-input batches.
    pub frame: u64,
    /// Number of input events included in this batch.
    pub events: u32,
    /// Whether this batch produced a frame.
    pub produced: bool,
    /// Time of receipt of the first decoded event, in nanoseconds.
    pub received_ns: u128,
    /// Time through the last input handler and its immediate commands.
    pub updated_ns: u128,
    /// State ready for painting, including the final input poll and any tick.
    pub ready_ns: u128,
    /// End of the draw, or of processing if no draw occurred.
    pub finished_ns: u128,
    /// Width of the interval bracketing the clock read. This excludes
    /// the external clock's own resolution.
    pub bracket_ns: u128,
    /// Process-wide allocation deltas since the preceding runtime batch.
    /// Includes input polling and decoding. See [`InputTrace::with_allocations`].
    pub allocations: Option<AllocDelta>,
    /// Successful reallocations in the same window, including shrinkage.
    /// Zero when allocation tracing is disabled.
    pub reallocations: u64,
    /// Duration of the app's view within this draw.
    pub view_ns: u128,
    /// Last observation boundary before input receipt, on the same clock.
    /// Zero when previous batch timing was disabled or no batch preceded it.
    pub previous_end_ns: u128,
    /// The most recent completed batch, including a timer or worker
    /// completion. Available with [`InputTrace::with_frame_times`] after
    /// the first observed batch.
    pub previous: Option<PreviousFrame>,
}

/// Previous batch boundaries in nanoseconds on the same external clock
/// as [`InputBatch`]. Intersect the interval after a particular input
/// was written with each phase to measure its actual wait.
#[derive(Clone, Copy, Debug)]
pub struct PreviousFrame {
    /// What started that batch.
    pub cause: FrameCause,
    /// Start of processing.
    pub started_ns: u128,
    /// End of logic, before backend setup and size checks.
    pub ready_ns: u128,
    /// Start of the application's view. Equals `ready_ns` if skipped.
    pub view_start_ns: u128,
    /// Return from the application's view.
    pub view_end_ns: u128,
    /// End of frame output, before observation.
    pub finished_ns: u128,
}

impl PreviousFrame {
    fn write_csv(self, out: &mut impl Write) -> io::Result<()> {
        let cause = match self.cause {
            FrameCause::Input(_) => "input",
            FrameCause::Commands(_) => "commands",
            FrameCause::Messages(_) => "messages",
            FrameCause::Tick => "tick",
            _ => "other",
        };
        write!(
            out,
            ",{cause},{},{},{},{},{}",
            self.started_ns, self.ready_ns, self.view_start_ns, self.view_end_ns, self.finished_ns
        )
    }
}

#[derive(Clone, Copy)]
struct Timing {
    cause: FrameCause,
    start: Instant,
    view: Option<Instant>,
    metrics: FrameMetrics,
}

impl Timing {
    fn on_clock(self, start: Instant, received_ns: u128) -> PreviousFrame {
        let age = start.saturating_duration_since(self.start);
        let at = |offset| received_ns.saturating_sub(age.saturating_sub(offset).as_nanos());
        let projection = self.view.map_or(self.metrics.logic, |t| {
            t.saturating_duration_since(self.start)
        });
        PreviousFrame {
            cause: self.cause,
            started_ns: at(Duration::ZERO),
            ready_ns: at(self.metrics.logic),
            view_start_ns: at(projection),
            view_end_ns: at(projection + self.metrics.view),
            finished_ns: at(self.metrics.total),
        }
    }
}

/// Bounded in-memory trace of input batches. Pass a monotonic clock
/// shared with the input driver, in nanoseconds. Reserve one slot per
/// expected batch including setup, warmup and shutdown. Recording stops
/// at the limit and counts every lost batch. No keys, text or coordinates
/// are captured. Export after the run to keep I/O out of the frame path.
pub struct InputTrace<'a> {
    limit: usize,
    now_ns: fn() -> u128,
    samples: Vec<InputBatch>,
    missed: usize,
    event_times: Option<Vec<Duration>>,
    event_starts: Option<Vec<Duration>>,
    event_kinds: Option<Vec<InputKind>>,
    event_limit: usize,
    missed_events: usize,
    baseline: Option<(AllocSnapshot, u64)>,
    initial: Option<HeapCounters>,
    frame_times: bool,
    previous_end: Option<Instant>,
    pending: Option<(Instant, Option<Instant>)>,
    previous: Option<Timing>,
    observer: Option<&'a mut dyn FrameObserver>,
}

impl<'a> InputTrace<'a> {
    /// Allocate the storage once. On Unix the driver and app can both
    /// read `CLOCK_MONOTONIC` with their respective platform libraries.
    #[must_use]
    pub fn new(limit: usize, now_ns: fn() -> u128) -> Self {
        Self {
            limit,
            now_ns,
            samples: Vec::with_capacity(limit),
            missed: 0,
            event_times: None,
            event_starts: None,
            event_kinds: None,
            event_limit: 0,
            missed_events: 0,
            baseline: None,
            initial: None,
            frame_times: false,
            previous_end: None,
            pending: None,
            previous: None,
            observer: None,
        }
    }

    /// Record a completion time for each handler, even when many
    /// reports share one draw. Reserve for all events, including warmup
    /// and exit. The runtime already takes these timestamps to bound
    /// each burst. Recording needs no clock calls or heap growth.
    #[must_use]
    pub fn with_event_times(mut self, limit: usize) -> Self {
        self.event_starts = None;
        self.event_kinds = None;
        self.event_times = Some(Vec::with_capacity(limit));
        self.event_limit = limit;
        self.missed_events = 0;
        self
    }

    /// Record event classes alongside per-event times. Use this instead
    /// of [`Self::with_event_times`] to distinguish motion, releases and
    /// terminal resizes. Also measure each handler's start. Only the
    /// second and later events in a batch require an extra clock read.
    /// No keys, mouse positions or pasted text are stored.
    #[must_use]
    pub fn with_classified_events(self, limit: usize) -> Self {
        let mut trace = self.with_event_times(limit);
        trace.event_starts = Some(Vec::with_capacity(limit));
        trace.event_kinds = Some(Vec::with_capacity(limit));
        trace
    }

    /// Start offsets for each handler since the first event in its
    /// batch, recorded by [`Self::with_classified_events`]. The end of
    /// one handler and the start of the next bound polling and decoding.
    #[must_use]
    pub fn event_starts(&self) -> Option<&[Duration]> {
        self.event_starts.as_deref()
    }

    /// One class per recorded event, in the same order as [`Self::event_times`].
    #[must_use]
    pub fn event_kinds(&self) -> Option<&[InputKind]> {
        self.event_kinds.as_deref()
    }

    /// Handler completion offsets since the first event in each batch,
    /// in receipt order. Read [`InputBatch::events`] offsets per batch.
    #[must_use]
    pub fn event_times(&self) -> Option<&[Duration]> {
        self.event_times.as_deref()
    }

    /// Number of reports that did not fit in the event timing buffer.
    #[must_use]
    pub fn missed_events(&self) -> usize {
        self.missed_events
    }

    /// Report allocation activity through the backend flush of each input
    /// batch. Requires [`crate::alloc::CountingAllocator`] as the global
    /// allocator. The baseline advances after the initial render and
    /// every batch, including ticks and worker completions.
    /// The interval includes polling, decoding and any concurrent workers.
    /// Use an isolated process to measure one input path.
    #[must_use]
    pub fn with_allocations(mut self) -> Self {
        self.baseline = Some((snapshot(), reallocations()));
        self
    }

    /// Heap activity since the initial frame through the last observed
    /// batch, including idle polling, input, timer and background work.
    /// This uses the stored readings, so later teardown and exporting
    /// the trace are excluded. The counters cover the entire process.
    /// Returns `None` before the first draw or without [`Self::with_allocations`].
    #[must_use]
    pub fn session_heap(&self) -> Option<HeapCounters> {
        Some(self.heap_at_boundary()?.delta(&self.initial?))
    }

    fn heap_at_boundary(&self) -> Option<HeapCounters> {
        let (snapshot, reallocs) = self.baseline?;
        Some(HeapCounters {
            allocs: snapshot.total_allocs,
            reallocs,
            deallocs: snapshot.total_deallocs,
            bytes: snapshot.total_bytes,
        })
    }

    /// Export view duration and the phases of the previous runtime batch,
    /// including ticks and worker completions. A driver can use this to
    /// separate queueing behind prior work from waiting for a decoded
    /// event. Adds one timestamp after each batch, after observer callbacks.
    #[must_use]
    pub fn with_frame_times(mut self) -> Self {
        self.frame_times = true;
        self
    }

    fn advance(&mut self, batch: Option<(FrameCause, &FrameMetrics)>) {
        if self.frame_times {
            self.previous =
                self.pending
                    .take()
                    .zip(batch)
                    .map(|((start, view), (cause, metrics))| Timing {
                        cause,
                        start,
                        view,
                        metrics: *metrics,
                    });
            self.previous_end = Some(Instant::now());
        }
        if self.baseline.is_some() {
            self.baseline = Some((snapshot(), reallocations()));
        }
    }

    /// Forward every batch to an existing observer, such as the live
    /// performance meter, without sampling the frame a second time.
    #[must_use]
    pub fn with_observer(mut self, observer: &'a mut dyn FrameObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Captured input batches in receipt order.
    #[must_use]
    pub fn samples(&self) -> &[InputBatch] {
        &self.samples
    }

    /// Number of batches beyond the reserved limit.
    #[must_use]
    pub fn missed(&self) -> usize {
        self.missed
    }

    /// Save a complete trace in nanoseconds. With per-event timing,
    /// `event_updates_ns` holds one space-separated absolute driver
    /// timestamp per report in each batch.
    ///
    /// # Errors
    /// Returns an error if any batch or event time was lost or a write failed.
    pub fn write_csv(&self, mut out: impl Write) -> io::Result<()> {
        if self.missed != 0 {
            return Err(io::Error::other("input trace exceeded its batch limit"));
        }
        let events = if let Some(times) = &self.event_times {
            if self.missed_events != 0
                || times.len()
                    != self
                        .samples
                        .iter()
                        .map(|b| b.events as usize)
                        .sum::<usize>()
            {
                return Err(io::Error::other("incomplete per-event input trace"));
            }
            if let Some(starts) = &self.event_starts {
                if times.len() != starts.len() {
                    return Err(io::Error::other("incomplete input start times"));
                }
                ",event_starts_ns,event_kinds,event_updates_ns"
            } else {
                ",event_updates_ns"
            }
        } else {
            ""
        };
        let extra = if self.baseline.is_some() {
            ",allocations,allocated_bytes,deallocations,net_live_bytes,reallocations"
        } else {
            ""
        };
        let phases = if self.frame_times {
            concat!(
                ",previous_end_ns,view_ns,prior_cause,prior_start_ns,prior_ready_ns,",
                "prior_view_start_ns,prior_view_end_ns,prior_finished_ns"
            )
        } else {
            ""
        };
        writeln!(
            out,
            "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns{extra}{phases}{events}"
        )?;
        let mut offset = 0;
        for b in &self.samples {
            write!(
                out,
                "{},{},{},{},{},{},{},{}",
                b.frame,
                b.events,
                u8::from(b.produced),
                b.received_ns,
                b.updated_ns,
                b.ready_ns,
                b.finished_ns,
                b.bracket_ns
            )?;
            if let Some(delta) = b.allocations {
                write!(
                    out,
                    ",{},{},{},{},{}",
                    delta.allocs, delta.bytes, delta.deallocs, delta.net_live, b.reallocations
                )?;
            }
            if self.frame_times {
                write!(out, ",{},{}", b.previous_end_ns, b.view_ns)?;
                if let Some(previous) = b.previous {
                    previous.write_csv(&mut out)?;
                } else {
                    write!(out, ",none,0,0,0,0,0")?;
                }
            }
            if let Some(times) = &self.event_times {
                let end = offset + b.events as usize;
                if let Some(starts) = &self.event_starts {
                    write_times(&mut out, b.received_ns, &starts[offset..end])?;
                }
                if let Some(kinds) = &self.event_kinds {
                    for (i, kind) in kinds[offset..end].iter().enumerate() {
                        let sep = if i == 0 { ',' } else { ' ' };
                        let tag = match kind {
                            InputKind::Key => "key",
                            InputKind::Press => "press",
                            InputKind::Drag => "drag",
                            InputKind::Release => "release",
                            InputKind::Move => "move",
                            InputKind::Scroll => "scroll",
                            InputKind::Resize(size) => {
                                write!(out, "{sep}resize-{}x{}", size.width, size.height)?;
                                continue;
                            }
                            InputKind::Focus => "focus",
                            InputKind::Paste => "paste",
                            _ => "unknown",
                        };
                        write!(out, "{sep}{tag}")?;
                    }
                }
                write_times(&mut out, b.received_ns, &times[offset..end])?;
                offset = end;
            }
            writeln!(out)?;
        }
        out.flush()
    }

    fn record(&mut self, start: Instant, handled: Duration, metrics: &FrameMetrics) {
        if self.samples.len() == self.limit {
            self.missed += 1;
            return;
        }
        let (allocations, reallocations) = match self.baseline {
            Some((b, calls)) => (
                Some(snapshot().delta(&b)),
                reallocations().saturating_sub(calls),
            ),
            None => (None, 0),
        };
        // Translate the measured boundary *after* the frame. Polling
        // the external clock never adds time to the recorded reducer
        // or draw. Retry a wide bracket caused by preemption.
        let mut best = (u128::MAX, 0);
        for _ in 0..3 {
            let before = start.elapsed().as_nanos();
            let now = (self.now_ns)();
            let after = start.elapsed().as_nanos();
            let width = after - before;
            let received = now.saturating_sub(before + width / 2);
            if width < best.0 {
                best = (width, received);
            }
            if width < 1_000 {
                break;
            }
        }
        let (bracket_ns, received_ns) = best;
        self.samples.push(InputBatch {
            frame: metrics.frame,
            events: metrics.events_coalesced,
            produced: metrics.produced,
            received_ns,
            updated_ns: received_ns + handled.as_nanos(),
            ready_ns: received_ns + metrics.logic.as_nanos(),
            finished_ns: received_ns + metrics.total.as_nanos(),
            bracket_ns,
            allocations,
            reallocations,
            view_ns: metrics.view.as_nanos(),
            previous: self
                .previous
                .map(|prior| prior.on_clock(start, received_ns)),
            previous_end_ns: self.previous_end.map_or(0, |end| {
                received_ns.saturating_sub(start.saturating_duration_since(end).as_nanos())
            }),
        });
    }
}

fn write_times(out: &mut impl Write, received_ns: u128, times: &[Duration]) -> io::Result<()> {
    for (i, t) in times.iter().enumerate() {
        let sep = if i == 0 { ',' } else { ' ' };
        write!(out, "{sep}{}", received_ns + t.as_nanos())?;
    }
    Ok(())
}

impl FrameObserver for InputTrace<'_> {
    fn on_frame_times(&mut self, started: Instant, view_started: Option<Instant>) {
        if self.frame_times {
            self.pending = Some((started, view_started));
        }
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_frame_times(started, view_started);
        }
    }

    fn on_initial_frame(&mut self) {
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_initial_frame();
        }
        self.advance(None);
        self.initial = self.heap_at_boundary();
    }

    fn on_frame(&mut self, metrics: &FrameMetrics) {
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_frame(metrics);
        }
        self.advance(None);
    }

    fn on_batch(&mut self, cause: FrameCause, metrics: &FrameMetrics) {
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_batch(cause, metrics);
        }
        self.advance(Some((cause, metrics)));
    }

    fn on_input_start(&mut self, report: u32, received: Instant) {
        if let Some(starts) = &mut self.event_starts {
            if starts.len() < self.event_limit {
                starts.push(if report == 1 {
                    Duration::ZERO
                } else {
                    received.elapsed()
                });
            }
        }
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_input_start(report, received);
        }
    }

    fn on_input_update(&mut self, report: u32, handled: Duration) {
        self.on_input_kind(report, InputKind::Unknown, handled);
    }

    fn on_input_kind(&mut self, report: u32, kind: InputKind, handled: Duration) {
        if let Some(times) = self.event_times.as_mut() {
            if times.len() < self.event_limit {
                times.push(handled);
                if let Some(kinds) = &mut self.event_kinds {
                    kinds.push(kind);
                }
            } else {
                self.missed_events += 1;
            }
        }
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_input_kind(report, kind, handled);
        }
    }

    fn on_input_batch(&mut self, received: Instant, handled: Duration, metrics: &FrameMetrics) {
        self.record(received, handled, metrics);
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_input_batch(received, handled, metrics);
        }
        self.advance(Some((FrameCause::Input(metrics.events_coalesced), metrics)));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Event, KeyEvent, TestBackend, TestEventSource};
    use rstui_runtime::{App, Cmd, Frame, run_with_observer};

    struct Probe;

    impl App for Probe {
        type Message = ();
        fn on_event(&self, _: Event) -> Option<()> {
            Some(())
        }
        fn update(&mut self, (): ()) -> Cmd<()> {
            Cmd::none()
        }
        fn view(&self, _: &mut Frame<'_>) {}
    }

    #[test]
    fn allocation_columns_are_opt_in_and_the_initial_draw_is_forwarded() {
        #[derive(Default)]
        struct Ready(bool);
        impl FrameObserver for Ready {
            fn on_initial_frame(&mut self) {
                self.0 = true;
            }
            fn on_frame(&mut self, _: &FrameMetrics) {
                assert!(self.0);
            }
        }
        for (enabled, timed) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut ready = Ready::default();
            let mut trace = InputTrace::new(2, || 1_000_000_000).with_observer(&mut ready);
            if enabled {
                trace = trace.with_allocations();
            }
            if timed {
                trace = trace.with_frame_times();
            }
            assert!(trace.session_heap().is_none());
            let mut source = TestEventSource::with_events([Event::from(KeyEvent::char('i'))]);
            run_with_observer(Probe, TestBackend::new(4, 1), &mut source, &mut trace).unwrap();
            assert_eq!(trace.session_heap().is_some(), enabled);
            assert_eq!(trace.samples()[0].allocations.is_some(), enabled);
            let batch = trace.samples()[0];
            assert!(batch.previous_end_ns <= batch.received_ns);
            assert_eq!(batch.previous_end_ns > 0, timed);
            assert!(batch.view_ns <= batch.finished_ns - batch.ready_ns);
            let mut out = Vec::new();
            trace.write_csv(&mut out).unwrap();
            let text = String::from_utf8(out).unwrap();
            assert_eq!(
                text.contains(
                    "allocations,allocated_bytes,deallocations,net_live_bytes,reallocations"
                ),
                enabled
            );
            assert_eq!(text.contains("previous_end_ns,view_ns"), timed);
            for line in text.lines() {
                assert_eq!(
                    line.split(',').count(),
                    8 + 5 * usize::from(enabled) + 8 * usize::from(timed)
                );
            }
            assert!(ready.0);
        }
    }

    #[test]
    fn session_totals_cover_work_even_without_input_samples() {
        let mut trace = InputTrace::new(0, || 0).with_allocations();
        trace.on_initial_frame();
        assert_eq!(trace.session_heap(), Some(HeapCounters::default()));
        // Simulate readings after a background batch independently of
        // which allocator the test runner uses.
        let (snap, calls) = trace.baseline.as_mut().unwrap();
        snap.total_allocs += 2;
        snap.total_deallocs += 1;
        snap.total_bytes += 64;
        *calls += 3;
        assert_eq!(
            trace.session_heap(),
            Some(HeapCounters {
                allocs: 2,
                deallocs: 1,
                bytes: 64,
                reallocs: 3
            })
        );
        trace.on_initial_frame();
        assert_eq!(trace.session_heap(), Some(HeapCounters::default()));
        assert!(trace.samples().is_empty());
    }

    #[test]
    fn classified_reports_pair_resize_and_drag_with_their_own_handler() {
        use rstui_core::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind, Position, Size};
        let mouse = |kind| {
            Event::Mouse(MouseEvent::new(
                kind,
                Position::new(321, 93),
                KeyModifiers::NONE,
            ))
        };
        let size = Size::new(240, 80);
        let mut source = TestEventSource::with_events([
            Event::Paste("do not record".into()),
            Event::from(KeyEvent::char('x')),
            mouse(MouseEventKind::Down(MouseButton::Left)),
            mouse(MouseEventKind::Drag(MouseButton::Left)),
            Event::Resize(size),
            mouse(MouseEventKind::Up(MouseButton::Left)),
        ]);
        let mut trace = InputTrace::new(6, || 4_000_000_000).with_classified_events(6);
        run_with_observer(Probe, TestBackend::new(4, 1), &mut source, &mut trace).unwrap();
        assert_eq!(
            trace.event_kinds().unwrap(),
            [
                InputKind::Paste,
                InputKind::Key,
                InputKind::Press,
                InputKind::Drag,
                InputKind::Resize(size),
                InputKind::Release,
            ]
        );
        assert_eq!(trace.event_times().unwrap().len(), 6);
        let starts = trace.event_starts().unwrap();
        assert_eq!(starts.len(), 6);
        let mut offset = 0;
        for batch in trace.samples() {
            let mut last = Duration::ZERO;
            assert_eq!(starts[offset], last);
            for _ in 0..batch.events {
                let end = trace.event_times().unwrap()[offset];
                assert!(last <= starts[offset] && starts[offset] <= end);
                last = end;
                offset += 1;
            }
        }
        let mut csv = Vec::new();
        trace.write_csv(&mut csv).unwrap();
        let text = String::from_utf8(csv).unwrap();
        assert!(!text.contains("do not record"));
        let tags: Vec<_> = text
            .lines()
            .skip(1)
            .flat_map(|line| line.rsplit(',').nth(1).unwrap().split_whitespace())
            .collect();
        assert_eq!(
            tags,
            ["paste", "key", "press", "drag", "resize-240x80", "release"]
        );
    }

    #[test]
    fn a_previous_worker_draw_uses_the_current_input_clock() {
        let now = Instant::now();
        let us = Duration::from_micros;
        let mut trace = InputTrace::new(2, || 1u128 << 64).with_frame_times();
        trace.on_initial_frame();
        let prior = FrameMetrics {
            logic: us(15),
            view: us(20),
            total: us(90),
            flush: us(55),
            produced: true,
            ..Default::default()
        };
        trace.on_frame_times(now - us(100), Some(now - us(70)));
        trace.on_batch(FrameCause::Messages(3), &prior);
        let metrics = FrameMetrics {
            events_coalesced: 1,
            logic: us(2),
            total: us(2),
            ..Default::default()
        };
        trace.on_frame_times(now, None);
        trace.on_input_batch(now, us(1), &metrics);
        let batch = trace.samples()[0];
        let draw = batch.previous.unwrap();
        assert_eq!(draw.cause, FrameCause::Messages(3));
        assert_eq!(draw.started_ns + 100_000, batch.received_ns);
        assert_eq!(draw.ready_ns + 85_000, batch.received_ns);
        assert_eq!(draw.view_start_ns + 70_000, batch.received_ns);
        assert_eq!(draw.view_end_ns + 50_000, batch.received_ns);
        assert_eq!(draw.finished_ns + 10_000, batch.received_ns);
        let later = now + us(200);
        trace.on_frame_times(later, None);
        trace.on_input_batch(later, us(1), &metrics);
        let skipped = trace.samples()[1].previous.unwrap();
        assert_eq!(skipped.cause, FrameCause::Input(1));
        assert_eq!(skipped.ready_ns, skipped.finished_ns);
        assert_eq!(skipped.view_end_ns, skipped.view_start_ns);
        let mut csv = Vec::new();
        trace.write_csv(&mut csv).unwrap();
        let csv = String::from_utf8(csv).unwrap();
        assert!(csv.contains(",messages,"));
        assert!(csv.contains(",input,"));
    }

    #[test]
    fn coalesced_events_use_distinct_timestamps_and_a_fixed_limit() {
        #[derive(Default)]
        struct Events(u32);
        impl FrameObserver for Events {
            fn on_frame(&mut self, _: &FrameMetrics) {}
            fn on_input_update(&mut self, report: u32, elapsed: Duration) {
                self.0 += 1;
                assert_eq!(report, self.0);
                assert_eq!(elapsed, Duration::from_nanos(90 * u64::from(report)));
            }
        }
        for limit in [0, 1, 3] {
            let mut events = Events::default();
            let mut trace = InputTrace::new(1, || 4_000_000_000)
                .with_event_times(limit)
                .with_observer(&mut events);
            let start = Instant::now();
            for i in 1..=3 {
                trace.on_input_update(i, Duration::from_nanos(90 * u64::from(i)));
            }
            let metrics = FrameMetrics {
                events_coalesced: 3,
                logic: Duration::from_nanos(300),
                total: Duration::from_nanos(450),
                ..Default::default()
            };
            trace.on_input_batch(start, Duration::from_nanos(270), &metrics);
            assert_eq!(trace.event_times().unwrap().len(), limit);
            assert_eq!(trace.missed_events(), 3 - limit);
            let mut csv = Vec::new();
            let result = trace.write_csv(&mut csv);
            if limit < 3 {
                assert!(result.is_err());
                assert!(csv.is_empty());
            } else {
                result.unwrap();
                let data = String::from_utf8(csv).unwrap();
                assert!(data.lines().next().unwrap().ends_with(",event_updates_ns"));
                let start = trace.samples()[0].received_ns;
                assert!(data.ends_with(&format!(
                    ",{} {} {}\n",
                    start + 90,
                    start + 180,
                    start + 270
                )));
            }
            assert_eq!(events.0, 3);
        }
    }
    #[test]
    fn first_event_to_update_and_flush_share_the_original_clock() {
        let meter = crate::PerfMeter::with_capacity(4);
        let mut devtools = crate::DevToolsAdapter::new(&meter);
        let mut trace = InputTrace::new(1, || 42_000_000_000).with_observer(&mut devtools);
        let reports = [Event::from(KeyEvent::char('a'))];
        let mut source = TestEventSource::with_events(reports);
        run_with_observer(Probe, TestBackend::new(40, 8), &mut source, &mut trace).unwrap();
        let [b] = trace.samples() else {
            panic!("expected one input batch")
        };
        assert!(b.allocations.is_none());
        assert_eq!(b.reallocations, 0);
        assert!(b.produced);
        assert_eq!(b.events, 1);
        assert!(
            b.received_ns <= b.updated_ns
                && b.updated_ns <= b.ready_ns
                && b.ready_ns <= b.finished_ns
        );
        assert!(b.finished_ns <= 42_000_000_000);
        meter.with_session(|session| {
            let frame = session.samples().next().unwrap();
            let handler = session.input_handler(0).unwrap();
            assert_eq!(b.updated_ns - b.received_ns, handler.as_nanos());
            assert_eq!(session.phase(crate::Phase::InputHandler).median, handler);
            assert_eq!(session.totals().handler_frames, 1);
            assert_eq!(b.ready_ns - b.received_ns, frame.update.as_nanos());
            assert_eq!(b.previous_end_ns, 0);
            assert_eq!(b.view_ns, frame.view.as_nanos());
            assert_eq!(b.finished_ns - b.received_ns, frame.total.as_nanos());
        });
        let mut out = Vec::new();
        trace.write_csv(&mut out).unwrap();
        assert_eq!(out.iter().filter(|&&c| c == b'\n').count(), 2);
        let mut source = TestEventSource::with_events([Event::from(KeyEvent::char('c'))]);
        run_with_observer(Probe, TestBackend::new(40, 8), &mut source, &mut trace).unwrap();
        assert_eq!(trace.missed(), 1);
        assert_eq!(trace.samples().len(), 1);
        assert!(trace.write_csv(Vec::new()).is_err());
    }
}
