//! Inserted only in the temporary profiling build of rstui-core.
//! Sample storage is fixed before any render starts.

use std::cell::RefCell;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

pub static FULL_SCREEN: AtomicBool = AtomicBool::new(false);

pub fn grid(width: u16, height: u16) -> (u16, u16) {
    if FULL_SCREEN.load(Ordering::Relaxed) {
        (400, 120)
    } else {
        (width, height)
    }
}
use std::time::Instant;

pub static COUNTERS: OnceLock<fn() -> (u64, u64)> = OnceLock::new();

#[derive(Default, Clone, Copy)]
struct Record {
    n: u64,
    allocs: u64,
    max_allocs: u64,
    bytes: u64,
    ns: u64,
    min_ns: u64,
    own_allocs: u64,
    own_bytes: u64,
    max_ns: u64,
    over_budget: u64,
    full_screen: u64,
}

#[derive(Default)]
struct State {
    records: Vec<Record>,
    // Taken only for 400×120 samples. Allocate storage between warmup and
    // measurement, never inside a parent widget or draw.
    times: Vec<Vec<u64>>,
    measuring: bool,
    // Inclusive children are subtracted from their immediate parent.
    nested: (u64, u64),
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn reset(n: usize) {
    STATE.with_borrow_mut(|state| {
        state.measuring = false;
        state.records.resize(n, Record::default());
        state.records.fill(Record::default());
        state.nested = (0, 0);
    });
}

pub fn measure(repeats: usize) {
    STATE.with_borrow_mut(|state| {
        state.times.resize_with(state.records.len(), Vec::new);
        for (record, times) in state.records.iter().zip(&mut state.times) {
            times.clear();
            // Some first renders prime caches that skip children on repeats.
            // Allow a little slack for changes in child composition.
            if record.full_screen != 0 || FULL_SCREEN.load(Ordering::Relaxed) {
                times.reserve((record.full_screen as usize + 1) * repeats);
            }
        }
        state.records.fill(Record::default());
        state.measuring = true;
    });
}

pub struct Sample {
    id: usize,
    full_screen: bool,
    start: Instant,
    allocs: u64,
    bytes: u64,
    siblings: (u64, u64),
}

pub fn begin(id: usize, area: crate::Rect) -> Sample {
    let siblings = STATE.with_borrow_mut(|s| std::mem::take(&mut s.nested));
    let (allocs, bytes) = COUNTERS.get().unwrap()();
    Sample {
        id,
        full_screen: (area.width, area.height) == (400, 120),
        start: Instant::now(),
        allocs,
        bytes,
        siblings,
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        let ns = self.start.elapsed().as_nanos() as u64;
        let (a, b) = COUNTERS.get().unwrap()();
        let (calls, bytes) = (a - self.allocs, b - self.bytes);
        STATE.with_borrow_mut(|state| {
            let (child_calls, child_bytes) = state.nested;
            let rec = &mut state.records[self.id];
            if rec.n == 0 || ns < rec.min_ns {
                rec.min_ns = ns;
            }
            rec.n += 1;
            rec.full_screen += u64::from(self.full_screen);
            rec.allocs += calls;
            rec.own_allocs += calls - child_calls;
            rec.bytes += bytes;
            rec.own_bytes += bytes - child_bytes;
            rec.max_allocs = rec.max_allocs.max(calls);
            rec.ns += ns;
            rec.max_ns = rec.max_ns.max(ns);
            rec.over_budget += u64::from(ns > 1_000_000);
            if self.full_screen && state.measuring {
                let times = &mut state.times[self.id];
                assert!(times.len() < times.capacity(), "unplanned sample growth");
                times.push(ns);
            }
            state.nested = (self.siblings.0 + calls, self.siblings.1 + bytes);
        });
    }
}

pub fn report(label: &str) {
    STATE.with_borrow_mut(|s| {
        s.measuring = false;
        for (id, r) in s.records.iter().enumerate().filter(|(_, r)| r.n != 0) {
            let times = &mut s.times[id];
            let n = times.len();
            assert_eq!(n as u64, r.full_screen);
            let total: u64 = times.iter().sum();
            let p99 = if n == 0 {
                0
            } else {
                *times.select_nth_unstable(n - 1 - n / 100).1
            };
            eprintln!(
                "RSTUI_SAMPLE,{label},{id},{},{},{},{},{},{},{},{},{},{},{},{total},{p99}",
                r.n,
                r.allocs,
                r.max_allocs,
                r.bytes,
                r.ns,
                r.min_ns,
                r.own_allocs,
                r.own_bytes,
                r.max_ns,
                r.over_budget,
                r.full_screen
            );
        }
    });
}
