//! Live latency for each class of input. Individual reports have their
//! own start time, even when several share one frame.
mod distribution;

use super::Aggregate;
use distribution::Distribution;
use rstui_runtime::InputKind;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Recent reports of one input kind. See
/// [`PerfMeter::input_stats`](crate::PerfMeter::input_stats).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputStats {
    /// Individual reports in this window, including handlers that did
    /// not request a repaint.
    pub reports: usize,
    /// Reports that shared or produced a frame. Several reports can end
    /// at the same flush, including superseded drag positions.
    pub with_frame: usize,
    /// From dispatch to completion of this handler and its immediate
    /// commands. Excludes the time spent on earlier reports in a batch.
    pub handler: Aggregate,
    /// From dispatch to the end of the batch's backend flush, for
    /// reports with a frame. Empty when all repaints were skipped.
    pub to_flush: Option<Aggregate>,
}

// Index by class. Resizing a window repeatedly must not create one
// distribution for every observed width and height.
const CLASSES: usize = 10;
fn index(kind: InputKind) -> usize {
    match kind {
        InputKind::Key => 0,
        InputKind::Press => 1,
        InputKind::Drag => 2,
        InputKind::Release => 3,
        InputKind::Move => 4,
        InputKind::Scroll => 5,
        InputKind::Resize(_) => 6,
        InputKind::Focus => 7,
        InputKind::Paste => 8,
        _ => 9,
    }
}

#[derive(Debug)]
struct Window {
    handler: Distribution,
    flush: Distribution,
    pending: VecDeque<(Duration, Duration)>,
    next: usize,
}

impl Window {
    fn new(cap: usize) -> Self {
        Self {
            handler: Distribution::with_capacity(cap),
            flush: Distribution::with_capacity(cap),
            pending: VecDeque::with_capacity(cap),
            next: 0,
        }
    }

    fn clear(&mut self) {
        self.pending.clear();
        self.handler.clear();
        self.flush.clear();
        self.next = 0;
    }

    fn stats(&self) -> Option<InputStats> {
        let reports = self.handler.len();
        let with_frame = self.flush.len();
        (reports != 0).then(|| InputStats {
            reports,
            with_frame,
            handler: self.handler.aggregate(),
            to_flush: (with_frame != 0).then(|| self.flush.aggregate()),
        })
    }
}

/// Bounded staging keeps rank updates off the path to the current
/// repaint. Only the most recent `cap` events per class can survive a
/// larger burst. This also works with custom batch sizes.
#[derive(Debug)]
pub(crate) struct InputHistory {
    windows: [Window; CLASSES],
    cap: usize,
    current: Option<(u32, Duration)>,
    dirty: u16,
}

impl InputHistory {
    pub(crate) fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            windows: std::array::from_fn(|_| Window::new(cap)),
            cap,
            current: None,
            dirty: 0,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.dirty = 0;
        self.current = None;
        for w in &mut self.windows {
            w.clear();
        }
    }

    pub(crate) fn stats(&self, kind: InputKind) -> Option<InputStats> {
        self.windows[index(kind)].stats()
    }

    pub(crate) fn discard(&mut self) {
        self.current = None;
        while self.dirty != 0 {
            self.windows[self.dirty.trailing_zeros() as usize]
                .pending
                .clear();
            self.dirty &= self.dirty - 1;
        }
    }

    pub(crate) fn begin(&mut self, report: u32, received: Instant) {
        let start = if report == 1 {
            // A failed draw may have ended a previous observation before
            // its completion callback.
            self.discard();
            Duration::ZERO
        } else {
            received.elapsed()
        };
        self.current = Some((report, start));
    }

    pub(crate) fn handled(&mut self, report: u32, kind: InputKind, end: Duration) {
        let Some((id, start)) = self.current.take() else {
            return;
        };
        if id != report || end < start {
            return;
        }
        let slot = index(kind);
        self.dirty |= 1 << slot;
        let events = &mut self.windows[slot].pending;
        if events.len() == self.cap {
            events.pop_front();
        }
        events.push_back((start, end - start));
    }

    pub(crate) fn commit(&mut self, flush: Option<Duration>) {
        self.current = None;
        while self.dirty != 0 {
            let w = &mut self.windows[self.dirty.trailing_zeros() as usize];
            self.dirty &= self.dirty - 1;
            for (start, handler) in w.pending.drain(..) {
                w.handler.replace(w.next, Some(handler));
                w.flush
                    .replace(w.next, flush.map(|t| t.saturating_sub(start)));
                w.next += 1;
                if w.next == self.cap {
                    w.next = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::Size;

    fn ns(v: u64) -> Duration {
        Duration::from_nanos(v)
    }

    #[test]
    fn each_input_uses_its_own_start_and_a_shared_flush() {
        let mut h = InputHistory::new(4);
        for (i, (kind, start, end)) in [
            (InputKind::Press, 0, 5),
            (InputKind::Drag, 10, 13),
            (InputKind::Drag, 17, 25),
            (InputKind::Release, 30, 33),
        ]
        .into_iter()
        .enumerate()
        {
            let id = i as u32 + 1;
            h.current = Some((id, ns(start)));
            h.handled(id, kind, ns(end));
            assert_eq!(h.stats(kind), None);
        }
        h.commit(Some(ns(50)));
        let drag = h.stats(InputKind::Drag).unwrap();
        assert_eq!((drag.reports, drag.with_frame), (2, 2));
        assert_eq!((drag.handler.min, drag.handler.max), (ns(3), ns(8)));
        let flush = drag.to_flush.unwrap();
        assert_eq!((flush.min, flush.max), (ns(33), ns(40)));
        let up = h.stats(InputKind::Release).unwrap();
        assert_eq!((up.handler.p99, up.to_flush.unwrap().p99), (ns(3), ns(20)));
        assert_eq!(h.stats(InputKind::Press).unwrap().handler.p99, ns(5));
        assert_eq!(h.stats(InputKind::Key), None);
    }

    #[test]
    fn report_windows_wrap_independently_and_skip_unpainted_flushes() {
        let mut h = InputHistory::new(3);
        for i in 0..500_u32 {
            let kind = if i == 1 {
                InputKind::Release
            } else {
                InputKind::Drag
            };
            h.current = Some((i + 1, ns(7)));
            h.handled(i + 1, kind, ns(7 + u64::from(i)));
        }
        h.commit(Some(ns(2000)));
        let drag = h.stats(InputKind::Drag).unwrap();
        assert_eq!((drag.reports, drag.with_frame), (3, 3));
        assert_eq!((drag.handler.min, drag.handler.max), (ns(497), ns(499)));
        for left in (0..3).rev() {
            h.begin(1, Instant::now());
            h.handled(1, InputKind::Drag, ns(11));
            h.commit(None);
            let d = h.stats(InputKind::Drag).unwrap();
            assert_eq!((d.reports, d.with_frame), (3, left));
            assert_eq!(d.to_flush.is_some(), left != 0);
        }
        assert_eq!(h.stats(InputKind::Release).unwrap().reports, 1);
        h.clear();
        assert_eq!(h.stats(InputKind::Release), None);
        assert_eq!(h.stats(InputKind::Drag), None);
    }

    #[test]
    fn a_failed_batch_does_not_leak_into_the_next_and_resizes_share_a_class() {
        let mut h = InputHistory::new(2);
        let now = Instant::now();
        h.begin(1, now);
        h.handled(1, InputKind::Focus, ns(17));
        for cols in [80, 400] {
            h.begin(1, now);
            h.handled(1, InputKind::Resize(Size::new(cols, 120)), ns(42));
            h.commit(None);
        }
        assert!(h.stats(InputKind::Focus).is_none());
        assert_eq!(
            h.stats(InputKind::Resize(Size::new(1, 1))).unwrap().reports,
            2
        );
    }
}
