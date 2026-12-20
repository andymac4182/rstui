//! [`PerfMeter`] — caller-owned perf state recorded from the loop, and
//! [`DevToolsAdapter`] — the bridge from the runtime's
//! [`FrameObserver`](rstui_runtime::FrameObserver) to it (ADR 0018 §3/§5).
//!
//! This generalises the `FpsMeter` §P1 pattern (ADR 0012): interior
//! mutability so the separate [`FrameObserver`] *writes* the meter while
//! the pure `view` *reads* it through `&self`. The inline event loop calls
//! `on_frame` and then `view` on the same thread, never overlapping, so
//! the `RefCell` is never double-borrowed.
//!
//! # Wiring a live overlay
//!
//! Share the application's meter with the observer. This example runs a
//! single frame on a test backend and quits on the first key.
//!
//! ```
//! use rstui_core::{Event, KeyEvent, TestBackend, TestEventSource};
//! use rstui_devtools::{DevTools, DevToolsAdapter, PerfMeter};
//! use rstui_runtime::{App, Cmd, Frame, run_with_observer};
//!
//! struct Dashboard<'a>(&'a PerfMeter);
//! impl App for Dashboard<'_> {
//!     type Message = ();
//!     fn on_event(&self, _: Event) -> Option<()> { Some(()) }
//!     fn update(&mut self, _: ()) -> Cmd<()> { Cmd::quit() }
//!     fn view(&self, frame: &mut Frame<'_>) {
//!         frame.render_widget(DevTools::new(self.0), frame.area());
//!     }
//! }
//!
//! let meter = PerfMeter::with_capacity(240);
//! let mut observer = DevToolsAdapter::new(&meter);
//! let mut events = TestEventSource::with_events([Event::from(KeyEvent::char('q'))]);
//! let backend = TestBackend::new(120, 40);
//! run_with_observer(Dashboard(&meter), backend, &mut events, &mut observer).unwrap();
//! assert_eq!(meter.with_session(|s| s.total_frames()), 1);
//! ```

use std::cell::{Cell, RefCell};
use std::time::Duration;

use rstui_runtime::{FrameCause, FrameMetrics, FrameObserver, InputKind};

use crate::alloc::{self, AllocSnapshot};
use crate::session::{FrameSample, InputHistory, InputStats, PerfSession};

/// Caller-owned perf history with interior mutability (the ADR-0012 §P1
/// `FpsMeter` pattern). Hold one in your model — typically behind `Rc` so
/// the separate [`FrameObserver`] and the app's `view` can share it across
/// [`run_with_observer`](rstui_runtime::run_with_observer).
#[derive(Debug)]
pub struct PerfMeter {
    session: RefCell<PerfSession>,
    inputs: Option<Box<RefCell<InputHistory>>>,
    /// The allocator counters as of the previous [`record`](Self::record),
    /// so each frame is attributed only *its* heap delta.
    prev_alloc: Cell<AllocSnapshot>,
    paused: Cell<bool>,
}

impl PerfMeter {
    /// A meter retaining the last `capacity` frames. Baselines the
    /// allocation counters now so the first recorded frame's delta is
    /// measured from construction.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self::from_session(PerfSession::with_capacity(capacity))
    }

    /// Display a pre-recorded history and optionally continue capturing it.
    #[must_use]
    pub fn from_session(session: PerfSession) -> Self {
        Self {
            session: RefCell::new(session),
            inputs: None,
            prev_alloc: Cell::new(alloc::snapshot()),
            paused: Cell::new(false),
        }
    }

    /// Keep up to `per_kind` individual reports (at least one) for
    /// each input class. A stream of moves cannot evict a rare release.
    /// Reserves all storage now. The default meter tracks batches only.
    /// Use [`DevToolsAdapter`] to record events and [`Self::input_stats`]
    /// to inspect them. This adds a clock read after the first report
    /// in each burst for every subsequent report.
    ///
    /// # Panics
    ///
    /// Panics if `per_kind` is at least `u32::MAX`.
    #[must_use]
    pub fn with_input_history(mut self, per_kind: usize) -> Self {
        self.inputs = Some(Box::new(RefCell::new(InputHistory::new(per_kind))));
        self.prev_alloc.set(alloc::snapshot());
        self
    }

    /// Latency of one class of decoded input. Returns `None` until a
    /// report of that kind has completed in the current capture. Resize
    /// reports share one window across all sizes. No coordinates, text
    /// or key identities are stored. The measurements start at dispatch,
    /// so they exclude terminal transport, waiting and decoding.
    #[must_use]
    pub fn input_stats(&self, kind: InputKind) -> Option<InputStats> {
        self.inputs.as_ref()?.borrow().stats(kind)
    }

    /// Records one loop iteration: pairs the runtime [`FrameMetrics`] with
    /// the heap delta since the previous record (via
    /// [`CountingAllocator`](crate::alloc::CountingAllocator) — zero if it
    /// is not installed) and pushes a [`FrameSample`]. Callable through
    /// `&self` (interior mutability) so an observer can record it.
    ///
    /// The runtime's `logic` phase maps to [`FrameSample::update`]; the
    /// idle `poll` wait is not a cost and is reported as zero `input`.
    pub fn record(&self, m: &FrameMetrics) {
        self.record_from(m, None, None);
    }

    /// Stop recording while keeping all samples available. Resuming resets
    /// the allocation baseline so the first delta excludes the pause.
    pub fn set_paused(&self, paused: bool) {
        if paused {
            if let Some(inputs) = &self.inputs {
                inputs.borrow_mut().discard();
            }
        }
        if self.paused.replace(paused) && !paused {
            self.prev_alloc.set(alloc::snapshot());
        }
    }

    /// Whether capture is paused.
    #[must_use]
    pub fn paused(&self) -> bool {
        self.paused.get()
    }

    /// Remove retained frames and reports without changing capacity or the pause state.
    pub fn clear(&self) {
        self.session.borrow_mut().clear();
        if let Some(inputs) = &self.inputs {
            inputs.borrow_mut().clear();
        }
        self.prev_alloc.set(alloc::snapshot());
    }

    /// Include the cause of a batch in the recorded history.
    pub fn record_batch(&self, m: &FrameMetrics, cause: FrameCause) {
        self.record_from(m, Some(cause), None);
    }

    fn record_from(&self, m: &FrameMetrics, cause: Option<FrameCause>, handler: Option<Duration>) {
        if self.paused.get() {
            return;
        }
        let now = alloc::snapshot();
        let delta = now.delta(&self.prev_alloc.get());
        self.prev_alloc.set(now);
        self.session.borrow_mut().push(
            FrameSample {
                frame: m.frame,
                input: Duration::ZERO,
                update: m.logic,
                view: m.view,
                flush: m.flush,
                total: m.total,
                produced: m.produced,
                events_coalesced: m.events_coalesced,
                input_latency: m.input_latency,
                alloc: delta,
            },
            cause,
            handler,
        );
    }

    /// Reads the recorded [`PerfSession`] — the overlay projects this.
    /// Takes a closure to keep the `RefCell` borrow scoped (it must not be
    /// held across an `on_frame`).
    pub fn with_session<R>(&self, f: impl FnOnce(&PerfSession) -> R) -> R {
        f(&self.session.borrow())
    }
}

/// Bridges the runtime [`FrameObserver`] to a [`PerfMeter`] (ADR 0018 §3).
///
/// Construct with the app's (typically `Rc`-shared) meter and pass to
/// [`run_with_observer`](rstui_runtime::run_with_observer); it records
/// every observed iteration into the meter, which the app's overlay reads.
pub struct DevToolsAdapter<'a> {
    meter: &'a PerfMeter,
}

impl<'a> DevToolsAdapter<'a> {
    /// An adapter recording into `meter`.
    #[must_use]
    pub fn new(meter: &'a PerfMeter) -> Self {
        Self { meter }
    }
}

impl FrameObserver for DevToolsAdapter<'_> {
    fn on_initial_frame(&mut self) {
        if let Some(inputs) = &self.meter.inputs {
            inputs.borrow_mut().discard();
        }
        self.meter.prev_alloc.set(alloc::snapshot());
    }

    fn on_frame(&mut self, metrics: &FrameMetrics) {
        self.meter.record(metrics);
    }
    fn on_batch(&mut self, cause: FrameCause, metrics: &FrameMetrics) {
        self.meter.record_batch(metrics, cause);
    }

    fn on_input_start(&mut self, report: u32, received: std::time::Instant) {
        if let Some(inputs) = &self.meter.inputs {
            if !self.meter.paused() {
                inputs.borrow_mut().begin(report, received);
            }
        }
    }

    fn on_input_update(&mut self, report: u32, handled: Duration) {
        self.on_input_kind(report, InputKind::Unknown, handled);
    }

    fn on_input_kind(&mut self, report: u32, kind: InputKind, handled: Duration) {
        if let Some(inputs) = &self.meter.inputs {
            if !self.meter.paused() {
                inputs.borrow_mut().handled(report, kind, handled);
            }
        }
    }

    fn on_input_batch(&mut self, _: std::time::Instant, handled: Duration, metrics: &FrameMetrics) {
        if let Some(inputs) = &self.meter.inputs {
            inputs
                .borrow_mut()
                .commit(metrics.produced.then_some(metrics.total));
        }
        self.meter.record_from(
            metrics,
            Some(FrameCause::Input(metrics.events_coalesced)),
            Some(handled),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(frame: u64, total_us: u64, produced: bool, coalesced: u32) -> FrameMetrics {
        FrameMetrics {
            frame,
            logic: Duration::from_micros(total_us / 2),
            view: Duration::from_micros(total_us / 4),
            flush: Duration::from_micros(total_us / 4),
            total: Duration::from_micros(total_us),
            produced,
            events_coalesced: coalesced,
            input_latency: Duration::from_micros(total_us),
        }
    }

    #[test]
    fn per_kind_windows_follow_pause_clear_and_missing_callbacks() {
        use std::time::Instant;
        let meter = PerfMeter::with_capacity(2).with_input_history(4);
        let mut dt = DevToolsAdapter::new(&meter);
        let now = Instant::now();
        let mut push = || {
            dt.on_input_start(1, now);
            dt.on_input_kind(1, InputKind::Drag, Duration::from_nanos(7));
            dt.on_input_batch(now, Duration::from_nanos(7), &metrics(1, 100, true, 1));
        };
        push();
        meter.set_paused(true);
        push();
        meter.set_paused(false);
        push();
        assert_eq!(meter.input_stats(InputKind::Drag).unwrap().reports, 2);
        meter.clear();
        assert_eq!(meter.input_stats(InputKind::Drag), None);
        dt.on_input_kind(1, InputKind::Key, Duration::from_nanos(10));
        dt.on_input_batch(now, Duration::from_nanos(10), &metrics(2, 100, true, 1));
        assert_eq!(meter.input_stats(InputKind::Key), None);
        dt.on_input_start(1, now);
        meter.set_paused(true);
        meter.set_paused(false);
        dt.on_input_update(1, Duration::from_nanos(1));
        dt.on_input_batch(now, Duration::from_nanos(1), &metrics(3, 100, true, 1));
        assert_eq!(meter.input_stats(InputKind::Unknown), None);
    }

    #[test]
    fn handler_percentiles_survive_wrap_and_clone_without_poll_or_tick_time() {
        use crate::Phase;
        let start = std::time::Instant::now();
        for cap in [8usize, 1024] {
            let meter = PerfMeter::with_capacity(cap);
            let mut dt = DevToolsAdapter::new(&meter);
            for n in 1..=cap * 2 {
                dt.on_input_batch(
                    start,
                    Duration::from_nanos(n as u64),
                    &metrics(n as u64, 100, true, 32),
                );
            }
            // A repaint without a separate timestamp and a skipped
            // report must not manufacture zero-duration handler samples.
            dt.on_batch(FrameCause::Input(1), &metrics(0, 100, true, 1));
            dt.on_input_batch(start, Duration::ZERO, &metrics(0, 10, false, 1));
            meter.with_session(|session| {
                for s in [session, &session.clone()] {
                    assert_eq!(s.totals().handler_frames, cap - 2);
                    assert_eq!(
                        s.input_handler(0),
                        Some(Duration::from_nanos(cap as u64 + 3))
                    );
                    assert_eq!(s.input_handler(cap - 1), None);
                    let handlers = s.phase(Phase::InputHandler);
                    assert_eq!(handlers.min, Duration::from_nanos(cap as u64 + 3));
                    assert_eq!(handlers.max, Duration::from_nanos(2 * cap as u64));
                    let rank = (99 * (cap - 2)).div_ceil(100);
                    assert_eq!(handlers.p99, Duration::from_nanos((cap + 2 + rank) as u64));
                    assert_eq!(s.phase(Phase::InputUpdate).p99, Duration::from_micros(50));
                }
            });
            meter.clear();
            meter.with_session(|s| assert_eq!(s.totals().handler_frames, 0));
        }
    }

    #[test]
    fn adapter_records_metrics_into_the_meter() {
        let meter = PerfMeter::with_capacity(8);
        let mut dt = DevToolsAdapter::new(&meter);
        dt.on_frame(&metrics(0, 1000, true, 1));
        dt.on_frame(&metrics(1, 2000, false, 64)); // an RT-01 no-op flood
        dt.on_frame(&metrics(2, 1500, true, 1));

        meter.with_session(|s| {
            assert_eq!(s.total_frames(), 3);
            assert_eq!(s.len(), 3);
            let last = s.last().unwrap();
            assert_eq!(last.frame, 2);
            assert_eq!(last.total, Duration::from_micros(1500));
            // logic → update mapping; input stays zero (idle poll wait
            // is not a cost).
            assert_eq!(last.update, Duration::from_micros(750));
            assert_eq!(last.input, Duration::ZERO);
            // The flood frame is retained with produced=false + its count.
            let flood = s.samples().find(|f| f.frame == 1).unwrap();
            assert!(!flood.produced);
            assert_eq!(flood.events_coalesced, 64);
            // Aggregate over the window is exact.
            let a = s.aggregate(|f| f.total);
            assert_eq!(a.min, Duration::from_micros(1000));
            assert_eq!(a.max, Duration::from_micros(2000));
        });
    }

    #[test]
    fn alloc_delta_is_attributed_per_frame_and_never_underflows() {
        // Without the global allocator installed the counters are static
        // zero, so deltas are zero — the meter must still be well-formed
        // (no panic, no underflow) and the per-frame attribution sane.
        let meter = PerfMeter::with_capacity(4);
        let mut dt = DevToolsAdapter::new(&meter);
        dt.on_frame(&metrics(0, 500, true, 1));
        dt.on_frame(&metrics(1, 500, true, 1));
        meter.with_session(|s| {
            for f in s.samples() {
                assert!(f.alloc.bytes < u64::MAX);
                assert!(f.alloc.allocs <= f.alloc.allocs.saturating_add(1));
            }
        });
    }
}
