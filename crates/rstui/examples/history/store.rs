//! SQLite lives outside the renderer. Every request owns its connection.
use rstui::{data::sqlite::Condition, prelude::*};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const CHANNELS: [&str; 3] = ["#general", "#builds", "#design"];
pub const PAGE: usize = 128;
pub const WINDOW: usize = 4;
const VERSION: u32 = 1;

#[derive(Deserialize, Serialize)]
pub struct Post<S = String> {
    pub author: S,
    pub body: S,
}

fn sample(i: usize) -> Post<&'static str> {
    const AUTHORS: [&str; 6] = ["Ada", "Ren", "Ty", "Lin", "Sam", "Jo"];
    const POSTS: [&str; 8] = [
        "Can someone check the new keyboard shortcuts?",
        "The latest build is ready.",
        "Thanks, I'll take a look after lunch.",
        "Is the release branch open?",
        "Review is in. Looks good to me.",
        "I pushed a fix for high contrast mode.",
        "Let's keep the old key binding too.",
        "All platforms passed the smoke tests.",
    ];
    Post {
        author: AUTHORS[i % AUTHORS.len()],
        body: POSTS[(i / 3 + i) % POSTS.len()],
    }
}

/// Seed once. A second process waits for the transaction, then sees its marker.
pub fn prepare(path: &Path) -> Result<(), DataError> {
    SqliteStore::open(path)?.transaction(|tx| {
        if tx
            .get::<bool>("history-demo", "initialized", VERSION)?
            .is_none()
        {
            tx.append_history(
                VERSION,
                (0..12_288).map(|i| (CHANNELS[i % CHANNELS.len()], sample(i))),
            )?;
            tx.put(
                "history-demo",
                "initialized",
                VERSION,
                &true,
                Condition::Absent,
            )?;
        }
        Ok(())
    })
}

pub fn read(
    path: &Path,
    channel: &str,
    cursor: Option<HistoryCursor>,
) -> Result<Page<HistoryEntry<Post>, HistoryCursor>, DataError> {
    SqliteStore::open_read_only(path)?.history(channel, VERSION, cursor, PAGE.try_into().unwrap())
}

pub fn send(path: &Path, channel: &str, body: &str) -> Result<(), DataError> {
    SqliteStore::open(path)?.append_history(
        VERSION,
        [(
            channel,
            Post {
                author: "You",
                body,
            },
        )],
    )?;
    Ok(())
}

/// Run the actual insert, commit and read path on a private database.
/// The timer excludes building channel names and creating the schema.
pub fn bench() -> Result<(), DataError> {
    const STREAMS: usize = 10_000;
    const TOTAL: usize = 200_000;
    const BATCH: usize = 1_000;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("history.db");
    let names: Vec<_> = (0..STREAMS).map(|i| format!("#team-{i:04}")).collect();
    let mut db = SqliteStore::open(&path)?;
    let start = std::time::Instant::now();
    {
        let mut writer = db.history_writer()?;
        for n in (0..TOTAL).step_by(BATCH) {
            // Every twentieth post lands in the hot channel. Round-robin the
            // other posts over all remaining streams without excluding any.
            let count = writer.append(
                VERSION,
                (n..n + BATCH).map(|i| {
                    let channel = if i % 20 == 0 {
                        0
                    } else {
                        1 + (i - 1 - i / 20) % (STREAMS - 1)
                    };
                    (names[channel].as_str(), sample(i))
                }),
            )?;
            assert_eq!(count, BATCH);
        }
    }
    let written = start.elapsed();
    drop(db);
    let db = SqliteStore::open_read_only(&path)?;
    let mut cursor = None;
    let mut count = 0;
    let mut pages = 0;
    let start = std::time::Instant::now();
    loop {
        let page = db.history::<Post>(&names[0], VERSION, cursor, PAGE.try_into().unwrap())?;
        pages += 1;
        for row in page.items.iter().rev() {
            let i = TOTAL - 20 * (count + 1);
            assert_eq!(row.sequence, i as i64 + 1);
            let expected = sample(i);
            assert_eq!(row.value.author, expected.author);
            assert_eq!(row.value.body, expected.body);
            count += 1;
        }
        cursor = page.previous;
        if cursor.is_none() {
            break;
        }
    }
    let read = start.elapsed();
    assert_eq!(count, TOTAL / 20);
    for name in &names[1..] {
        let row = db.history::<Post>(name, VERSION, None, 1.try_into().unwrap())?;
        assert_eq!(row.items.len(), 1);
    }
    println!(
        "{TOTAL} posts, {STREAMS} channels, {} transactions, {:.0} posts/s ({:.3}s)",
        TOTAL / BATCH,
        TOTAL as f64 / written.as_secs_f64(),
        written.as_secs_f64()
    );
    println!(
        "reopened, verified {count} hot posts in {pages} pages ({:.1} µs/page) and checked every other channel",
        read.as_secs_f64() * 1e6 / pages as f64
    );
    Ok(())
}
