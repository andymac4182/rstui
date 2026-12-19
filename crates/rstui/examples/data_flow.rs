//! A headless app data path with live updates, history and offline edits.
//! Run with `cargo run --release -p rstui --example data_flow`.

use rstui::prelude::*;
use serde::{Deserialize, Serialize};
use std::{num::NonZeroUsize, thread, time::Instant};

const CHANNELS: usize = 10_000;
const PER_TICK: usize = 512;
const UPDATES: usize = 1_000_000;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Screen {
    Channels,
    Thread(usize),
}

#[derive(Serialize, Deserialize)]
struct Session {
    channels: Collection<usize, usize>,
    history: RouteStack<Screen, usize>,
    edits: Outbox<u64, usize>,
}

fn update(i: usize) -> Change<usize, usize> {
    Change::Upsert(i % CHANNELS, i)
}

// Read ahead near the selected row. An app can replace the worker with a
// bounded file or HTTP request. The harness settles these same commands inline.
struct Preview {
    loads: PrefetchQueue<usize>,
    rows: ResourceCache<usize, usize>,
    peak: usize,
}

impl Preview {
    fn pump(&mut self) -> Cmd<Reply<usize, usize>> {
        let now = Instant::now();
        Cmd::batch(std::iter::from_fn(|| {
            let job = self.loads.request(&mut self.rows, now).ok()??;
            self.peak = self.peak.max(self.loads.in_flight());
            Some(job.perform(|&id, _| Ok(id + 1), |reply| reply))
        }))
    }
}

impl App for Preview {
    type Message = Reply<usize, usize>;

    fn init(&mut self) -> Cmd<Self::Message> {
        self.pump()
    }

    fn update(&mut self, reply: Self::Message) -> Cmd<Self::Message> {
        self.rows.apply(reply, Instant::now());
        self.pump()
    }

    fn view(&self, _: &mut Frame<'_>) {}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run(|work| work())
}

pub(crate) fn run(
    measure: impl FnOnce(&mut dyn FnMut()),
) -> Result<(), Box<dyn std::error::Error>> {
    let mut channels = Collection::with_capacity(CHANNELS);
    channels.apply((0..CHANNELS).map(update));

    // Track a batch of changed indices so independent filtered views only
    // need to reconsider the rows that changed since the last tick.
    channels.track_changes(PER_TICK);
    let mut recent = Projection::default();
    let by_activity = |a: &(usize, usize), b: &(usize, usize)| b.1.cmp(&a.1);
    recent.refresh(&channels, |_, _| true, by_activity);

    // First isolate the queues and reducer from producer thread startup and
    // parking costs. Batch size and channel count stay within reserved space.
    let (tx, mut feed) = Feed::channel(NonZeroUsize::new(PER_TICK).unwrap());
    measure(&mut || {
        for i in (0..UPDATES).step_by(PER_TICK) {
            let count = PER_TICK.min(UPDATES - i);
            for j in i..i + count {
                tx.try_send(update(j)).unwrap();
            }
            assert_eq!(feed.apply_to(&mut channels, PER_TICK).count, count);
            recent.refresh(&channels, |_, _| true, by_activity);
            let newest = *(recent.get(&channels, 0).unwrap().1);
            assert_eq!(newest, (i + count - 1).max(CHANNELS - 1));
        }
    });

    // With real workers, a full queue backpressures the producer. In a TUI,
    // apply one batch per tick and return to the event loop after each one.
    let start = Instant::now();
    let writer = thread::spawn(move || {
        for i in UPDATES..2 * UPDATES {
            if tx.send(update(i)).is_err() {
                break;
            }
        }
    });
    let mut total = 0;
    while !feed.closed() {
        let drained = feed.apply_to(&mut channels, PER_TICK);
        total += drained.count;
        if drained.state == FeedState::Idle {
            thread::yield_now();
        }
    }
    writer.join().expect("producer panicked");
    let elapsed = start.elapsed();
    assert_eq!((channels.len(), total), (CHANNELS, UPDATES));
    for id in 0..CHANNELS {
        assert_eq!(channels.get(&id), Some(&(2 * UPDATES - CHANNELS + id)));
    }
    println!(
        "{total} updates across {CHANNELS} channels, {:.0} updates/s from a worker",
        total as f64 / elapsed.as_secs_f64()
    );

    // Use stable keys across projection changes and a process restart.
    recent.refresh(&channels, |_, _| true, by_activity);
    let selected = *recent.get(&channels, 42).unwrap().0;
    let mut loads = PrefetchQueue::new(32, 3);
    for i in 32..64 {
        loads.enqueue(*recent.get(&channels, i).unwrap().0).unwrap();
    }
    // The window moved before the first worker started.
    loads.retain(|id| *id <= selected);
    let h = Harness::new(
        Preview {
            loads,
            rows: ResourceCache::new(CachePolicy::default()),
            peak: 0,
        },
        400,
        120,
    );
    assert_eq!(h.app().peak, 3);
    assert_eq!(h.app().rows.len(), 22);
    assert!(h.app().loads.is_empty());
    assert_eq!(h.app().loads.in_flight(), 0);
    assert_eq!(
        h.app().rows.read(&selected, Instant::now()).value,
        Some(&(selected + 1))
    );
    println!("PASS preloaded 22 nearby channel previews with at most 3 outstanding jobs");
    let mut history = RouteStack::new(Location::new(Screen::Channels, selected), 32.try_into()?);
    history.push(Location::new(Screen::Thread(selected), 7));
    let mut edits = Outbox::new(128);
    edits.enqueue(1, selected).unwrap();
    let mut session = Session {
        channels,
        history,
        edits,
    };
    let temp = tempfile::tempdir()?;
    let file = JsonFile::new(temp.path().join("session.json"), 1);
    file.save(&session)?;
    // Simulate loss of a worker's acknowledgment. The server must deduplicate
    // the operation by its durable ID. Tickets are local to each attempt.
    let lost = session.edits.begin().unwrap().ticket;
    drop(session);
    let mut restored: Session = file.load()?.expect("session saved");
    assert_eq!(restored.history.current().route, Screen::Thread(selected));
    assert_eq!(restored.history.current().state, 7);
    assert!(restored.history.back());
    assert_eq!(restored.history.current().state, selected);
    assert_eq!(restored.channels.len(), CHANNELS);
    let job = restored.edits.begin().unwrap();
    assert_eq!((job.mutation.id, job.mutation.value), (1, selected));
    let ticket = job.ticket;
    assert!(restored.edits.acknowledge(&lost).is_none());
    assert!(restored.edits.acknowledge(&ticket).is_some());
    file.save(&restored)?;
    assert!(file.load::<Session>()?.unwrap().edits.is_empty());
    println!(
        "PASS restored channels and screen history, replayed and acknowledged an offline edit"
    );
    Ok(())
}

#[test]
fn only_prefetch_keys_in_the_remaining_window() {
    let mut loads = PrefetchQueue::new(8, 2);
    for key in [10, 11, 12, 13, 14] {
        loads.enqueue(key).unwrap();
    }
    loads.retain(|key| (11..=13).contains(key));
    let harness = Harness::new(
        Preview {
            loads,
            rows: ResourceCache::new(CachePolicy::default()),
            peak: 0,
        },
        400,
        120,
    );
    let app = harness.app();
    assert_eq!(app.peak, 2);
    assert_eq!(app.loads.in_flight(), 0);
    assert_eq!(app.rows.len(), 3);
    let now = Instant::now();
    for key in 10..=14 {
        let expected = (11..=13).contains(&key).then_some(key + 1);
        assert_eq!(app.rows.read(&key, now).value.copied(), expected);
    }
}
