//! Long, checked playback of the same batches as the short benchmarks.
use super::{BATCH, CHANNELS, Chat, HISTORY, POSTS, measurement};
use rstui_core::{Terminal, TestBackend};
use rstui_runtime::App;
use std::time::Instant;

const STEPS: usize = 100_000;
const PRIME: u32 = 100;

// A separate ring of IDs is enough to check every retained entry after
// multiple wraps. No second copy of message bodies is needed.
struct Expected {
    ids: [u64; HISTORY],
    count: usize,
    unread: u32,
}

// Check the first insertions as well as evictions from the full rings.
// Only the long test prints startup counters so terminal playback still
// begins on a clean screen.
pub(super) fn filled(report: bool) -> Chat {
    use rstui_devtools::alloc::HeapCounters;

    let before = HeapCounters::read();
    let mut chat = Chat::new(CHANNELS);
    let setup = HeapCounters::read();
    chat.ingest(CHANNELS * (HISTORY + 1));
    assert_eq!(HeapCounters::read().delta(&setup), HeapCounters::default());
    assert!((0..chat.history.channels()).all(|id| chat.history.channel(id).len() == HISTORY));
    let reserved = setup.delta(&before);
    assert!(
        reserved.allocs <= 10 && reserved.reallocs == 0,
        "{reserved:?}"
    );
    if report {
        println!(
            "Chat setup {reserved:?}, first {} messages used zero heap calls",
            chat.received
        );
    }
    chat
}

pub(super) fn run(mut chat: Chat, hot: bool, advance: fn(&mut Chat, u32)) {
    use rstui_devtools::alloc::HeapCounters;

    let size = measurement::screen::size();
    let mut terminal = Terminal::new(TestBackend::new(size.width, size.height)).unwrap();
    for step in 0..PRIME {
        advance(&mut chat, step);
        terminal.draw(|frame| chat.view(frame)).unwrap();
    }
    let active = chat.active;
    let mut expected: Vec<_> = chat
        .channels
        .iter()
        .map(|room| Expected {
            ids: [0; HISTORY],
            count: 0,
            unread: room.unread,
        })
        .collect();
    let mut times = vec![0u64; STEPS];
    let first = chat.received as usize;
    assert_eq!(first % 5000, 0);
    // Advance a round-robin cursor independently of the generator's
    // division-based addressing. Forced posts replace a scheduled slot.
    let mut next = 1 + (first - first / 5000) % (CHANNELS - 1);
    let before = HeapCounters::read();
    let start = Instant::now();
    for (i, ns) in times.iter_mut().enumerate() {
        let step = PRIME + i as u32;
        let t = Instant::now();
        advance(&mut chat, step);
        terminal.draw(|frame| chat.view(frame)).unwrap();
        *ns = t.elapsed().as_nanos() as u64;

        // No two regular posts in a 50-item batch reach the same room.
        // A forced hot-room post can share it with the preceding stream.
        for j in 0..BATCH {
            let n = first + i * BATCH + j;
            let mut channel = 0;
            if n % 5000 != 0 {
                channel = next;
                next = if next + 1 == CHANNELS { 1 } else { next + 1 };
            }
            let forced = hot && j + 1 == BATCH;
            if forced {
                channel = active;
            }
            let body = if forced { step as usize } else { n };
            let back = usize::from(hot && channel == active && !forced);
            let posts = chat.history.channel(channel);
            assert_eq!(posts.len(), HISTORY);
            let actual = &posts[HISTORY - 1 - back];
            let id = (HISTORY + n + 1) as u64;
            assert_eq!(actual.id.get(), id);
            assert_eq!(usize::from(actual.author), body % 7);
            assert_eq!(actual.text(), POSTS[body % POSTS.len()]);
            let room = &mut expected[channel];
            room.ids[room.count % HISTORY] = id;
            room.count += 1;
        }
    }
    let wall = start.elapsed();
    let delta = HeapCounters::read().delta(&before);
    assert_eq!(delta, HeapCounters::default());
    assert_eq!(chat.received as usize, first + BATCH * STEPS);
    let mut min = usize::MAX;
    assert_eq!(chat.active, active);
    for (index, (channel, history)) in chat.channels.iter().zip(&expected).enumerate() {
        let added = if index == active {
            0
        } else {
            history.count as u32
        };
        assert_eq!(channel.unread, history.unread + added);
        let posts = chat.history.channel(index);
        assert_eq!(posts.len(), HISTORY);
        min = min.min(history.count);
        for (i, post) in posts.iter().enumerate() {
            assert_eq!(post.id.get(), history.ids[(history.count + i) % HISTORY]);
        }
    }
    assert!(min >= 3 * HISTORY);
    times.sort_unstable();
    let work = times.iter().sum::<u64>() as f64;
    let p99 = times[(times.len() * 99).div_ceil(100) - 1];
    println!(
        "{}×{}, {STEPS} frames and {} verified messages in {wall:.3?}, {:.1} messages/s including verification",
        size.width,
        size.height,
        BATCH * STEPS,
        (BATCH * STEPS) as f64 / wall.as_secs_f64()
    );
    println!(
        "{CHANNELS} channels, at least {min} deliveries per room, {} retained IDs checked in order and all unread counts verified",
        CHANNELS * HISTORY
    );
    println!(
        "0 allocations, 0 bytes, update and draw {:.1} fps, p99 {:.3} µs",
        1e9 * STEPS as f64 / work,
        p99 as f64 / 1e3
    );
    if std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
        assert!(work < 1e6 * STEPS as f64 && p99 <= 1_000_000);
    }
}
