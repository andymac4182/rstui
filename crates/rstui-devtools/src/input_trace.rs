//! Correlate decoded input, reducer completion and flush with an external
//! input driver. Only timings and counts are retained.
use rstui_runtime::{FrameCause, FrameMetrics, FrameObserver};
use std::io::{self, Write};
use std::time::{Duration, Instant};

/// One input batch measured on the driver's clock. A burst of motion
/// reports can share one update and one draw.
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
            observer: None,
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

    /// Save a complete trace in nanoseconds.
    ///
    /// # Errors
    /// Returns an error if any batch was lost or a write failed.
    pub fn write_csv(&self, mut out: impl Write) -> io::Result<()> {
        if self.missed != 0 {
            return Err(io::Error::other("input trace exceeded its batch limit"));
        }
        writeln!(
            out,
            "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns"
        )?;
        for b in &self.samples {
            writeln!(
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
        }
        out.flush()
    }

    fn record(&mut self, start: Instant, handled: Duration, metrics: &FrameMetrics) {
        if self.samples.len() == self.limit {
            self.missed += 1;
            return;
        }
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
        });
    }
}

impl FrameObserver for InputTrace<'_> {
    fn on_frame(&mut self, metrics: &FrameMetrics) {
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_frame(metrics);
        }
    }

    fn on_batch(&mut self, cause: FrameCause, metrics: &FrameMetrics) {
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_batch(cause, metrics);
        }
    }

    fn on_input_batch(&mut self, received: Instant, handled: Duration, metrics: &FrameMetrics) {
        self.record(received, handled, metrics);
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_input_batch(received, handled, metrics);
        }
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
