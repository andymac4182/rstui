//! Workspace-only allocation checks for the shipped examples.
//! Run `cargo bench -p rstui --bench apps --features sqlite,async`.

#[allow(dead_code)]
#[path = "../examples/activity.rs"]
mod activity;
#[allow(dead_code)]
#[path = "../examples/data_flow.rs"]
mod data_flow;
#[allow(dead_code)]
#[path = "../examples/inbox/main.rs"]
mod inbox;
#[cfg(feature = "async")]
#[allow(dead_code)]
#[path = "../examples/live.rs"]
mod live;
#[allow(dead_code)]
#[path = "../examples/network.rs"]
mod network;
#[allow(dead_code)]
#[path = "../examples/telemetry.rs"]
mod telemetry;
#[allow(dead_code)]
#[path = "../examples/traffic/main.rs"]
mod traffic;

#[cfg(feature = "sqlite")]
#[allow(dead_code)]
#[path = "../examples/history/main.rs"]
mod history;

use inbox::model::{Config, Source};
use rstui::prelude::*;
use rstui_devtools::alloc::{CountingAllocator, snapshot};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::system();

fn measure(label: &str, run: &mut dyn FnMut()) {
    let start = snapshot();
    run();
    let delta = snapshot().delta(&start);
    assert_eq!((delta.allocs, delta.bytes), (0, 0), "{label}");
    println!("{label} passed with 0 allocations and 0 bytes");
}

fn archive_queries() {
    use rstui::data::json;
    let policy = CachePolicy {
        capacity: 2_000,
        ..CachePolicy::default()
    };
    let mut queries = ResourceCache::<u32, String>::new(policy);
    let at = CacheTime::now();
    for key in 0..2_000 {
        queries
            .insert(key, format!("query-{key:04}"), at.instant)
            .unwrap();
    }
    let mut bytes = Vec::with_capacity(512 * 1024);
    measure(
        "100 committed key-value snapshots with 2,000 entries",
        &mut || {
            for _ in 0..100 {
                bytes.clear();
                json::to_writer(&mut bytes, &queries.snapshot_ref(|_, _| true)).unwrap();
                std::hint::black_box(bytes.as_slice());
            }
        },
    );
    measure(
        "100 filtered query snapshots with 1,000 committed values each",
        &mut || {
            for i in 0..100 {
                bytes.clear();
                json::to_writer(
                    &mut bytes,
                    &queries.dehydrate("inbox", at, |key, _| *key % 2 == i % 2),
                )
                .unwrap();
                std::hint::black_box(bytes.as_slice());
            }
        },
    );
    let parsed: CacheSnapshot<u32, String> = json::from_slice(&bytes).unwrap();
    assert_eq!(parsed.len(), 1000);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(stage) =
        std::env::args().find_map(|a| a.strip_prefix("--window-").map(str::to_owned))
    {
        window_benchmark(&stage, true);
        return Ok(());
    }
    #[cfg(feature = "async")]
    if std::env::args().any(|a| a == "--live") {
        build_stream_check();
        return Ok(());
    }
    if std::env::args().any(|a| a == "--resize") {
        resize_checks(tempfile::tempdir()?.path())?;
        return Ok(());
    }
    if std::env::args().any(|a| a == "--activity") {
        activity_check();
        return Ok(());
    }
    if let Some(stage) =
        std::env::args().find_map(|a| a.strip_prefix("--query-").map(str::to_owned))
    {
        query_benchmark(&stage, true);
        return Ok(());
    }
    if let Some(stage) = std::env::args().find_map(|a| a.strip_prefix("--cpu-").map(str::to_owned))
    {
        telemetry_cpu(&stage);
        return Ok(());
    }
    if let Some(stage) =
        std::env::args().find_map(|a| a.strip_prefix("--network-").map(str::to_owned))
    {
        assert!(matches!(stage.as_str(), "nodes" | "regions"));
        network_frames(cpu_size(), stage == "regions", true);
        return Ok(());
    }
    if std::env::args().any(|arg| arg == "--network") {
        network_checks();
        return Ok(());
    }
    activity_check();
    #[cfg(feature = "async")]
    build_stream_check();
    window_benchmark("billion", false);
    archive_queries();
    graph_benchmark("leaf", false);
    graph_benchmark("branch", false);
    graph_benchmark("switch", false);
    graph_benchmark("all", false);
    for stage in [
        "read", "fixed", "watch", "hit", "active", "focus", "replace",
    ] {
        query_benchmark(stage, false);
    }
    let mut queue = Outbox::new(2);
    queue.enqueue(1, 42).unwrap();
    measure(
        "10,000 store and page initializations with retried deliveries",
        &mut || {
            for i in 0..10_000 {
                let store = Store::new(i);
                std::hint::black_box(store.revision());
                std::hint::black_box(Pages::<u32, u32>::new(std::num::NonZeroUsize::MIN));
                let t = queue.begin().unwrap().ticket;
                assert!(queue.retry(&t));
                let next = queue.begin().unwrap().ticket;
                assert!(!queue.retry(&t));
                assert_eq!(queue.acknowledge(&next).unwrap().value, 42);
                queue.enqueue(i, 42).unwrap();
            }
        },
    );
    if std::env::args().any(|arg| arg == "--identities") {
        return Ok(());
    }

    if std::env::args().any(|arg| arg == "--projection") {
        projection_checks();
        table_projection_checks();
        relation_checks();
        live_checks();
        return Ok(());
    }
    telemetry_checks();
    if std::env::args().any(|arg| arg == "--telemetry") {
        return Ok(());
    }
    network_checks();
    stack_checks();
    navigation_checks();
    pace_checks();
    struct Actions(usize);
    impl App for Actions {
        type Message = bool;
        fn update(&mut self, done: bool) -> Cmd<bool> {
            if done {
                self.0 += 1;
                Cmd::none()
            } else {
                Cmd::batch([Cmd::none(), Cmd::perform(|| true), Cmd::none()])
            }
        }
        fn view(&self, _: &mut Frame<'_>) {}
    }
    let mut actions = Harness::new(Actions(0), 16, 1);
    measure("10,000 inline command chains", &mut || {
        for _ in 0..10_000 {
            actions.message(false)
        }
    });
    assert_eq!(actions.app().0, 10_000);
    let now = std::time::Instant::now();
    let mut queries = ResourceCache::<String, usize>::new(CachePolicy::default());
    let mut watcher = QueryObserver::new("inbox:team".to_owned());
    queries.insert(watcher.key().clone(), 42, now)?;
    measure(
        "10,000 observer cache hits and query inspections",
        &mut || {
            for _ in 0..10_000 {
                watcher.set_focused(false);
                watcher.set_focused(true);
                assert!(watcher.request(&mut queries, now).unwrap().is_none());
                let status = queries.inspect(now).next().unwrap();
                assert_eq!(status.resource.value, Some(&42));
            }
        },
    );
    assert_eq!(queries.stats().hits, 10_000);
    let mut refresh = ResourceCache::<usize, usize, ()>::new(CachePolicy::default());
    let mut load = |value: usize| {
        let request = refresh.request(0, now, Fetch::Refresh).unwrap().unwrap();
        assert!(!request.cancellation().cancelled());
        assert!(refresh.apply(request.finish(Ok(value)), now));
        let save = refresh.optimistic(0, value + 1, now).unwrap();
        assert!(refresh.apply(save.finish(Err(())), now));
        assert_eq!(refresh.read(&0, now).value, Some(&value));
    };
    load(0);
    measure("10,000 refreshes and optimistic rollbacks", &mut || {
        for value in 1..=10_000 {
            load(value);
        }
    });

    let mut graph = QueryGraph::<u32, u32, ()>::new(
        CachePolicy::default(),
        [1, 2, 3, 4],
        [(1, 2), (1, 3), (2, 4), (3, 4)],
    )?;
    graph.watch(&[4], now)?;
    let mut sync = || {
        assert!(graph.invalidate(&1, now));
        let mut loaded = 0;
        while let Some(request) = graph.request(now) {
            let key = *request.key();
            let total = graph
                .inputs(&key)
                .map(|parent| *graph.cache().read(parent, now).value.unwrap())
                .sum::<u32>();
            assert!(graph.apply(request.finish(Ok(total + key)), now));
            loaded += 1;
        }
        assert_eq!(loaded, 4);
        assert_eq!(graph.cache().read(&4, now).value, Some(&11));
    };
    sync();
    measure("40,000 dependent query starts and completions", &mut || {
        for _ in 0..10_000 {
            sync()
        }
    });

    let mut prefetch = PrefetchQueue::new(128, 4);
    let mut hot = ResourceCache::<usize, usize>::new(CachePolicy::default());
    for key in 0..128 {
        hot.insert(key, key, now)?;
    }
    measure("12,800 warmed viewport prefetch hits", &mut || {
        for _ in 0..100 {
            for key in 0..128 {
                assert_eq!(prefetch.enqueue(key), Ok(true));
            }
            assert!(prefetch.request(&mut hot, now).unwrap().is_none());
        }
    });
    assert_eq!(hot.stats().hits, 12_800);
    let lines = "\"channel\"\n".repeat(10_001);
    let mut input = JsonLines::new(lines.as_bytes(), 64);
    assert_eq!(input.read::<&str>()?, Some("channel"));
    measure("10,000 borrowed JSON Lines records", &mut || {
        for _ in 0..10_000 {
            assert_eq!(input.read::<&str>().unwrap(), Some("channel"));
        }
    });
    let dir = tempfile::tempdir()?;
    sync_checks(dir.path())?;
    resize_checks(dir.path())?;
    traffic_checks(dir.path())?;
    let json = Document::json(JsonFile::new(dir.path().join("prefs.json"), 1));
    let check = |name: &str, storage| {
        let cfg = Config {
            source: Source::Demo,
            storage,
            cache: None,
        };
        RenderCache::new().scope(|| inbox::cli::check(cfg, true, |run| measure(name, run)))
    };
    check("JSON navigation", json.clone())?;
    let app = inbox::Inbox::new(
        Config {
            source: Source::Demo,
            storage: json,
            cache: None,
        },
        Size::new(400, 120),
    );
    RenderCache::new().scope(|| {
        let mut h = Harness::new(app, 400, 120);
        let toggle = KeyEvent::from_code(KeyCode::Char('i'));
        h.handle(toggle.into());
        h.handle(toggle.into());
        measure("400×120 inspector open and close", &mut || {
            for _ in 0..50 {
                h.handle(toggle.into());
                h.handle(toggle.into());
            }
        });
        assert!(h.is_running());
    });
    #[cfg(feature = "sqlite")]
    check(
        "SQLite navigation",
        Document::sqlite(dir.path().join("prefs.db"), "app", "prefs", 1)?,
    )?;
    #[cfg(feature = "sqlite")]
    history_checks(dir.path())?;
    projection_checks();
    table_projection_checks();
    relation_checks();
    live_checks();
    data_flow::run(|run| measure("One million updates with 1,954 live sorts", run))
}

fn resize_checks(dir: &std::path::Path) -> Result<(), DataError> {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    use rstui::core::{Terminal, TestBackend};
    use rstui::widgets::Grid;
    use std::time::Instant;

    let area = Rect::new(0, 0, 400, 120);
    let tracks = [Constraint::Length(60), Constraint::Fill(1)];
    let grid = Grid::from_slices(&tracks, &tracks)
        .row_spacing(1)
        .column_spacing(1);
    let press = Position::new(60, 60);
    let sample = |pos| {
        let (x, horizontal) = grid.column_resize_at(area, press).unwrap();
        let (y, vertical) = grid.row_resize_at(area, press).unwrap();
        let (a, b) = horizontal.sizes_at(pos);
        let (c, d) = vertical.sizes_at(pos);
        assert_eq!((x, y, a + b, c + d), (0, 0, 399, 119));
        std::hint::black_box((a, c));
    };
    sample(press);
    measure("10,000 grid divider captures in both axes", &mut || {
        for i in 0..10_000 {
            sample(Position::new(i % 400, i % 120));
        }
    });

    let mut app = traffic::Traffic::open(JsonFile::new(dir.join("resize.json"), 1))?;
    let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
    term.draw(|frame| app.view(frame)).unwrap();
    let mut preview = |i: usize| {
        let (x, end) = if i % 2 == 0 { (21, 29) } else { (29, 21) };
        let mut result = [(0, 0); 3];
        for (index, (kind, pos)) in [(Down(Left), x), (Drag(Left), 25), (Up(Left), end)]
            .into_iter()
            .enumerate()
        {
            let point = Position::new(pos, 1);
            let event = Event::Mouse(MouseEvent::new(kind, point, KeyModifiers::NONE));
            let start = Instant::now();
            let msg = app.on_event(event).unwrap();
            let _ = app.update(msg);
            let update = start.elapsed();
            term.draw(|frame| app.view(frame)).unwrap();
            result[index] = (update.as_nanos() as u64, start.elapsed().as_nanos() as u64);
            assert_eq!(term.backend().buffer().get(point).unwrap().symbol, '│');
        }
        result
    };
    for i in 0..8 {
        preview(i);
    }
    const N: usize = 500;
    let mut times = vec![[(0, 0); 3]; N];
    measure(
        "500 live resizes of the grouped traffic table at 400×120",
        &mut || {
            for (i, values) in times.iter_mut().enumerate() {
                *values = preview(i);
            }
        },
    );
    let mut samples = [0; N];
    for (index, action) in ["press", "motion", "release"].into_iter().enumerate() {
        for (duration, values) in samples.iter_mut().zip(&times) {
            *duration = values[index].0;
        }
        report_frames(&format!("Resize {action} to update"), &mut samples);
        for (duration, values) in samples.iter_mut().zip(&times) {
            *duration = values[index].1;
        }
        report_frames(&format!("Resize {action} through draw"), &mut samples);
    }
    Ok(())
}

fn traffic_checks(dir: &std::path::Path) -> Result<(), DataError> {
    let mut ui = Harness::new(
        traffic::Traffic::open(JsonFile::new(dir.join("traffic.json"), 1))?,
        400,
        120,
    );
    let mut step = |key| ui.handle(KeyEvent::from_code(key).into());
    let layout = [
        KeyCode::Enter,
        KeyCode::Enter,
        KeyCode::Char('+'),
        KeyCode::Char('-'),
        KeyCode::Char(']'),
        KeyCode::Char('['),
        KeyCode::Char('p'),
        KeyCode::Char('p'),
        KeyCode::Char('p'),
    ];
    for key in layout {
        step(key);
    }
    measure("Fold, expand, resize, move and pin columns", &mut || {
        for _ in 0..12 {
            for key in layout {
                step(key);
            }
        }
    });
    // Rebuild both the ordered leaf projection and nested summaries.
    // Warm all three states (descending, ascending and unsorted).
    let mut cycle_sort = || {
        for _ in 0..3 {
            step(KeyCode::Char('s'));
        }
    };
    cycle_sort();
    measure("Sort and regroup 10,000 channels", &mut cycle_sort);
    let start = std::time::Instant::now();
    measure("Grouped table, 10,000 channels, 400×120", &mut || {
        for i in 0..1000 {
            step(if i % 100 < 50 {
                KeyCode::PageDown
            } else {
                KeyCode::PageUp
            });
        }
    });
    println!(
        "1,000 grouped frames, {:.1} FPS in the harness",
        1000.0 / start.elapsed().as_secs_f64()
    );
    assert!(ui.snapshot().contains("Row 1 / 10024"));
    Ok(())
}

#[cfg(feature = "sqlite")]
fn history_checks(dir: &std::path::Path) -> Result<(), DataError> {
    let path = dir.join("history.db");
    history::store::prepare(&path)?;
    let mut ui = Harness::new(history::History::new(path, 120), 400, 120);
    for _ in 0..3 {
        ui.handle(KeyEvent::char('[').into());
    }
    for _ in 0..2 {
        ui.handle(KeyEvent::from_code(KeyCode::PageUp).into());
    }
    let start = std::time::Instant::now();
    measure("SQLite history scrolling, 400×120", &mut || {
        for _ in 0..4 {
            for key in [KeyCode::Up, KeyCode::Down] {
                for _ in 0..64 {
                    ui.handle(KeyEvent::from_code(key).into());
                }
            }
        }
    });
    println!(
        "512 history frames, {:.1} FPS in the harness",
        512.0 / start.elapsed().as_secs_f64()
    );

    // Native SQLite allocations are outside the Rust global allocator.
    let mut db = SqliteStore::memory()?;
    use rstui::data::sqlite::Condition;
    db.put("ui", "key", 1, "example", Condition::Any)?;
    measure("SQLite document updates", &mut || {
        for _ in 0..100 {
            db.put("ui", "key", 1, "example", Condition::Any).unwrap();
        }
    });
    db.append_history(1, [("channel", "event")])?;
    measure("SQLite mixed batches", &mut || {
        for batch in [1, 16, 1024] {
            let written = db
                .transaction(|tx| {
                    tx.put("ui", "key", 1, "example", Condition::Any)?;
                    tx.append_history(1, std::iter::repeat_n(("channel", "event"), batch))
                })
                .unwrap();
            assert_eq!(written, batch);
        }
    });
    {
        let mut writer = db.history_writer()?;
        writer.append(1, [("channel", "event")])?;
        measure("SQLite prepared history batches", &mut || {
            for batch in [1, 16, 1024] {
                let written = writer
                    .append(1, std::iter::repeat_n(("channel", "event"), batch))
                    .unwrap();
                assert_eq!(written, batch);
            }
        });
    }
    let mut tail = db.tail_history("channel", 1, 0)?;
    let mut count = 0;
    measure("SQLite borrowed history reads", &mut || {
        while tail
            .drain(128, |event| {
                assert_eq!(event.decode::<&str>()?, "event");
                count += 1;
                Ok(())
            })
            .unwrap()
            > 0
        {}
    });
    assert_eq!(count, 2 * (1 + 1 + 16 + 1024));
    Ok(())
}

// Keep a filtered table live while updating 50 of its 10,000 rows per tick.
// The two paths must always select and order the same records.
fn table_projection_checks() {
    use rstui::core::{Terminal, TestBackend};
    use rstui::widgets::{
        SortDirection::{Ascending, Descending},
        VisualRow,
    };
    use std::time::Instant;

    let columns = ["Queue", "Name", "Attempts", "State"].map(DataColumn::new);
    let mut rows: Vec<_> = (0..10_000)
        .map(|i| {
            let k = (i * 4099) % 10_000;
            DataRow::text([
                format!("queue {:02}", k % 64),
                format!("Run #{k:05}"),
                (k % 17).to_string(),
                ["Completed", "Pending", "Cancelled"][k % 3].to_owned(),
            ])
        })
        .collect();
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    for action in ["filter", "group", "sort", "cache", "edit"] {
        let cache = if action == "filter" {
            ProjectionCache::indexed()
        } else {
            ProjectionCache::new()
        };
        let mut state = DataTableState::new();
        if action == "cache" {
            state.set_group_by(Some(0));
            state.toggle_collapse_ref("queue 25");
            state.set_sort(Some((1, Ascending)));
            state.replace_filter("pend");
        } else if action == "group" {
            state.set_group_by(Some(0));
        }
        // Present the initial table before the first keystroke.
        cache.with_rows(&columns, &rows, &state, |_| ());
        let mut replay = |i: usize| {
            let even = i % 2 == 0;
            let start = Instant::now();
            match action {
                "filter" => state.replace_filter(if even { "pend" } else { "run #00" }),
                "sort" => state.set_sort_keys([
                    (2, Ascending),
                    (1, if even { Ascending } else { Descending }),
                ]),
                "group" => {
                    state.toggle_group_direction();
                    state.toggle_collapse_ref("queue 25");
                }
                "cache" => {}
                "edit" => {
                    assert!(rows[0].set_text(3, if even { "Pending" } else { "Completed" }));
                    cache.clear();
                }
                _ => unreachable!(),
            }
            cache.with_rows(&columns, &rows, &state, |visual| {
                let update = start.elapsed().as_nanos() as u64;
                terminal
                    .draw(|frame| {
                        frame.render_widget(
                            DataTable::new(&columns, &rows, visual, &state),
                            frame.area(),
                        );
                    })
                    .unwrap();
                let total = start.elapsed().as_nanos() as u64;
                match action {
                    "filter" => assert_eq!(visual.len(), if even { 3333 } else { 1000 }),
                    "group" => {
                        assert_eq!(visual.len(), if even { 9908 } else { 10064 });
                        let Some(VisualRow::Group { key, .. }) = visual.first() else {
                            panic!()
                        };
                        assert_eq!(key, if even { "queue 63" } else { "queue 00" });
                    }
                    "sort" => {
                        assert_eq!(visual.len(), rows.len());
                        let Some(VisualRow::Data { source }) = visual.first() else {
                            panic!()
                        };
                        // Attempts are text, so every "0" sorts ahead of "1".
                        assert_eq!((*source * 4099) % 10_000, if even { 0 } else { 9996 });
                    }
                    "cache" => assert_eq!(visual.len(), 3333 + 64 - 52),
                    "edit" => assert_eq!(visual.len(), rows.len()),
                    _ => unreachable!(),
                }
                (update, total)
            })
        };
        for i in 0..8 {
            replay(i);
        }
        let mut update_times = [0; 500];
        let mut total_times = [0; 500];
        let label = format!("DataTable {action} 10,000 rows at 400×120");
        measure(&label, &mut || {
            for (i, (update, total)) in update_times.iter_mut().zip(&mut total_times).enumerate() {
                (*update, *total) = replay(i);
            }
        });
        report_frames(&format!("{label} update"), &mut update_times);
        report_frames(&format!("{label} total"), &mut total_times);
    }
    // One warmup suffices for a repeating set of unequal group lengths.
    let mut state = DataTableState::new();
    state.set_group_by(Some(0));
    let mut projection = DataProjection::default();
    for (i, text) in ["q", "the very long queue name".repeat(32).as_str(), "short"]
        .iter()
        .enumerate()
    {
        rows[i].set_text(0, text);
    }
    projection.rebuild(&columns, &rows, &state);
    measure("Reuse group labels in either direction", &mut || {
        for _ in 0..8 {
            state.toggle_group_direction();
            projection.rebuild(&columns, &rows, &state);
            assert_eq!(projection.rows().len(), 10_067);
        }
    });
}

fn projection_checks() {
    const N: usize = 10_000;
    const BATCH: usize = 50;
    const TICKS: usize = 1_000;
    let run = |incremental, latest| {
        let mut rows: Collection<_, _> = (0..N).map(|i| (i, i)).collect();
        if incremental {
            rows.track_changes(BATCH);
        }
        let mut visible = Projection::default();
        let filter = |_: &usize, v: &usize| v % 4 != 0;
        let order = |a: &(usize, usize), b: &(usize, usize)| b.1.cmp(&a.1);
        // Include a fully populated view in the warmup so neither path
        // has to grow its result when a row becomes visible again.
        visible.refresh(&rows, |_, _| true, order);
        visible.invalidate();
        visible.refresh(&rows, filter, order);
        let label = if incremental {
            "Incremental"
        } else {
            "Full sort"
        };
        let mut checksum = 0;
        let mut elapsed = std::time::Duration::ZERO;
        measure(label, &mut || {
            let begin = std::time::Instant::now();
            for tick in 0..TICKS {
                for edit in tick * BATCH..(tick + 1) * BATCH {
                    let value = if latest {
                        N + edit * 3
                    } else {
                        (edit * 6131) % (N + 3)
                    };
                    rows.insert((edit * 7919) % N, value);
                }
                visible.refresh(&rows, filter, order);
                checksum += *visible.get(&rows, tick % 120).unwrap().0;
            }
            elapsed = begin.elapsed();
        });
        let time = elapsed.as_secs_f64() * 1e6 / TICKS as f64;
        println!("{label}, {N} rows, {BATCH} updates per tick, {time:.2} µs/tick");
        (checksum, visible.indices(&rows).to_vec())
    };
    for latest in [true, false] {
        println!(
            "Order by {}",
            if latest {
                "latest event"
            } else {
                "changing score"
            }
        );
        assert_eq!(run(false, latest), run(true, latest));
    }
}

// Join a viewport of channels with unread counts, keeping both membership
// and source order current. Each room starts with ten read and ten unread.
fn relation_checks() {
    const ROOMS: usize = 10_000;
    const POSTS: usize = ROOMS * 20;
    const BATCH: usize = 50;
    const TICKS: usize = 2_000;
    let rooms: Collection<_, _> = (0..ROOMS).map(|id| (id, ())).collect();
    let mut posts: Collection<_, _> = (0..POSTS)
        .map(|id| (id, (id % ROOMS, id / ROOMS % 2 == 1)))
        .collect();
    posts.track_changes(BATCH);
    let mut index = SecondaryIndex::default();
    index.refresh(&posts, |_, &membership| membership);
    let mut total = 0;
    let mut elapsed = std::time::Duration::ZERO;
    measure("Channel unread counts and previews", &mut || {
        let start = std::time::Instant::now();
        for tick in 0..TICKS {
            let first = tick * BATCH % ROOMS;
            for room in first..first + BATCH {
                let post = posts.get_mut(&(POSTS - ROOMS + room)).unwrap();
                post.1 = !post.1;
            }
            index.refresh(&posts, |_, &membership| membership);
            // Read the count and newest unread post in the visible channels.
            let offset = first.min(ROOMS - 120);
            for &(id, ()) in &rooms.rows()[offset..offset + 120] {
                let mut matches = index.rows(&posts, &(id, true));
                total += matches.len();
                let (&last, _) = matches.next_back().unwrap();
                let read = !posts.rows()[POSTS - ROOMS + id].1.1;
                assert_eq!(last, POSTS - ROOMS + id - usize::from(read) * 2 * ROOMS);
            }
        }
        elapsed = start.elapsed();
    });
    assert_eq!(total, 120 * TICKS * 19 / 2);
    println!(
        "{POSTS} posts, {BATCH} edits, 120 joined rows, {:.2} µs/tick",
        elapsed.as_secs_f64() * 1e6 / TICKS as f64
    );
}

// Use numeric keys so the app can keep its inventory and undo storage
// through bursts of edits. Include a failed write and three-way join per tick.
fn live_checks() {
    const ORDERS: usize = 200_000;
    const REGIONS: usize = 1_000;
    const BATCH: usize = 50;
    const TICKS: usize = 2_000;
    let regions: Collection<_, _> = (0..REGIONS).map(|id| (id, id)).collect();
    let people: Collection<_, _> = (0..500).map(|id| (id, id)).collect();
    let mut orders: Collection<_, _> = (0..ORDERS)
        .map(|id| (id, (id % REGIONS, id % 500, 0i64)))
        .collect();
    orders.track_changes(BATCH);
    let mut journal = EditJournal::with_capacity(BATCH);
    let mut totals = GroupTotals::default();
    let mut by_region = SecondaryIndex::default();
    let mut subscription = Subscription::default();
    let mut derived = Derived::default();
    let classify = |_: &usize, &(region, _, value): &(usize, usize, i64)| Some((region, value));
    let region = |_: &usize, &(region, _, _): &(usize, usize, i64)| region;
    totals.refresh(&orders, classify);
    by_region.refresh(&orders, region);
    let mut run = |tick: usize| {
        let from = tick * BATCH % ORDERS;
        let _ = journal.transaction(&mut orders, |tx| {
            tx.insert(from, (0, 0, -20));
            Err::<(), ()>(())
        });
        journal
            .transaction(&mut orders, |tx| {
                for id in from..from + BATCH {
                    let &(region, person, value) = tx.get(&id).unwrap();
                    tx.insert(id, (region, person, value + 1));
                }
                Ok::<_, ()>(())
            })
            .unwrap();
        assert_eq!(totals.refresh(&orders, classify), BATCH);
        by_region.refresh(&orders, region);
        let total = derived.refresh([orders.revision(), regions.revision()], || {
            totals.get(&orders, &(from % REGIONS)).unwrap().sum
        });
        let _ = std::hint::black_box(subscription.poll([total.revision()]));
        assert_eq!(*total.get(), (tick * BATCH / REGIONS + 1) as i128);
        let count = regions
            .rows()
            .iter()
            .skip(from % REGIONS)
            .join_many(&by_region, &orders, |region| region.0)
            .inner_join(&people, |(_, (_, order))| order.1)
            .take(120)
            .inspect(|((region, (_, order)), person)| {
                assert_eq!(region.0, order.0);
                assert_eq!(order.1, **person);
            })
            .count();
        assert_eq!(count, 120);
    };
    for tick in 0..20 {
        run(tick);
    }
    let mut elapsed = std::time::Duration::ZERO;
    measure(
        "2,000 transactions, rollbacks, totals, subscriptions and joined windows",
        &mut || {
            let start = std::time::Instant::now();
            for tick in 20..TICKS + 20 {
                run(tick);
            }
            elapsed = start.elapsed();
        },
    );
    println!(
        "{ORDERS} orders, {BATCH} transactional edits and 120 matches, {:.2} µs/tick",
        elapsed.as_secs_f64() * 1e6 / TICKS as f64
    );
}

fn sync_checks(path: &std::path::Path) -> Result<(), DataError> {
    let file = Document::json(JsonFile::new(path.join("retained.json"), 1));
    let mut queue = SyncQueue::<u64, u64, &str>::load(&file, 8, Retry::default())?;
    let now = std::time::Instant::now();
    queue.enqueue(7, 1).unwrap();
    let Some(SyncWork::Save(job)) = queue.poll(now) else {
        unreachable!()
    };
    queue.apply::<()>(SyncReply::Saved(job.write()), now)?;
    let mut terminal = rstui::core::Terminal::new(rstui::core::TestBackend::new(400, 120)).unwrap();
    let mut attempt = || {
        let Some(SyncWork::Deliver(job)) = queue.poll(now) else {
            unreachable!()
        };
        let error = SyncFailure::Conflict("The note was edited on another device.");
        let result = job.finish(Err::<(), _>(error));
        assert_eq!(
            queue.apply(SyncReply::Delivered(result), now).unwrap(),
            SyncOutcome::Failed
        );
        let panel = sync_status(&queue, now, queue.failure().unwrap().detail());
        terminal
            .draw(|f| {
                let r = f.area();
                assert_eq!(
                    panel.hit_test(r, Position::new(0, 2)),
                    Some(SyncAction::Retry)
                );
                f.render_widget(panel, r);
            })
            .unwrap();
        let permit = queue.request_discard().unwrap();
        assert!(queue.cancel_discard(permit));
        assert!(queue.retry());
    };
    attempt();
    measure(
        "1,000 delivery conflicts, confirmations, retries and full-screen status draws",
        &mut || {
            for _ in 0..1000 {
                attempt();
            }
        },
    );
    Ok(())
}

fn pace_checks() {
    use std::{
        num::NonZeroUsize,
        time::{Duration, Instant},
    };
    const KEYS: usize = 10_000;
    let mut jobs = Pacer::new(
        NonZeroUsize::new(KEYS).unwrap(),
        Pace::Debounce(Duration::from_millis(10)),
    );
    let mut buffer = Buffer::empty(Rect::new(0, 0, 400, 120));
    let mut now = Instant::now();
    // Keys are distinct in every cycle. Replacing values must update
    // existing timers, then recycling slots must not grow the index.
    let mut batch = |i: usize| {
        for pass in 0..10 {
            for k in 0..KEYS {
                jobs.push(KEYS * i + k, pass, now).unwrap();
            }
            now += Duration::from_millis(1);
            assert!(jobs.poll(now).is_none());
            render_work_status(buffer.area(), &mut buffer, jobs.stats(), Style::new());
        }
        now += Duration::from_millis(10);
        for k in 0..KEYS {
            let job = jobs.poll(now).unwrap();
            assert_eq!((*job.key(), *job.value()), (KEYS * i + k, 9));
            assert!(jobs.finish(job.ticket()));
        }
        assert!(jobs.is_idle());
    };
    batch(0);
    measure(
        "One million keyed submissions and 100,000 completions",
        &mut || {
            for i in 1..=10 {
                batch(i);
            }
        },
    );
    assert_eq!(jobs.stats().coalesced, 990_000);
}

fn navigation_checks() {
    use std::fmt::Write;
    let mut router = Router::new(RouteStack::new(
        Location::new(0u32, 0usize),
        32.try_into().unwrap(),
    ));
    let mut link = RouteLink::default();
    let mut out = String::with_capacity(96);
    let mut roundtrip = || {
        link.parse_into("/rooms/42?q=review%20%F0%9F%93%84&unread=true")
            .unwrap();
        let Some(["rooms", id]) = link.path() else {
            panic!()
        };
        assert!(link.parameter::<bool>("unread").unwrap().unwrap());
        out.clear();
        write!(out, "{link}").unwrap();
        std::hint::black_box(out.as_str());
        let action = RouteAction::Push(Location::new(id.parse::<u32>().unwrap(), 72_000));
        for a in [action, RouteAction::Back, RouteAction::Forward] {
            let Navigation::Loading(ticket) = router.navigate(a, |_, _| Guard::Allow) else {
                panic!()
            };
            assert!(router.commit(ticket));
        }
        assert_eq!(router.current().state, 72_000);
    };
    for _ in 0..64 {
        roundtrip();
    }
    measure(
        "10,000 local links, typed filters, push/back/forward and formatting",
        &mut || {
            for _ in 0..10_000 {
                roundtrip();
            }
        },
    );
}

fn stack_checks() {
    let line: Vec<_> = (0..4096)
        .map(|i| (f64::from(i), f64::from(i % 29) - 8.))
        .collect();
    let mut bands = AreaStack::default();
    bands
        .update(&[&line, &line, &line], AreaMode::Value)
        .unwrap();
    measure("100 signed 4,096-point stacks and regressions", &mut || {
        for i in 0..100 {
            let mode = if i % 2 == 0 {
                AreaMode::Percent
            } else {
                AreaMode::Value
            };
            bands.update(&[&line, &line, &line], mode).unwrap();
            std::hint::black_box(bands.band(2).unwrap());
            std::hint::black_box(TrendLine::fit(&line).unwrap());
        }
    });
}

fn telemetry_checks() {
    use rstui::core::{Terminal, TestBackend};
    use std::time::Instant;
    let mut app = telemetry::Monitor::new(Size::new(400, 120));
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut times = [[0u64; 500]; 4];
    for _ in 0..12 {
        let _ = app.update(telemetry::Msg::Tick);
        terminal.draw(|frame| app.view(frame)).unwrap();
    }
    measure(
        "Live plot and table, two rolling 100,000-sample series, 400x120",
        &mut || {
            for i in 0..500 {
                let a = Instant::now();
                app.ingest();
                let b = Instant::now();
                app.refresh();
                let c = Instant::now();
                terminal.draw(|frame| app.view(frame)).unwrap();
                let d = Instant::now();
                for (t, dt) in times.iter_mut().zip([b - a, c - b, d - c, d - a]) {
                    t[i] = dt.as_nanos() as u64;
                }
            }
        },
    );
    for (name, mut times) in ["64 paired samples", "projection", "draw", "end to end"]
        .into_iter()
        .zip(times)
    {
        times.sort_unstable();
        let mean = times.iter().sum::<u64>() as f64 / times.len() as f64;
        println!(
            "{name}, {:.1} FPS, p50 {:.1} us, p99 {:.1} us",
            1e9 / mean,
            times[249] as f64 / 1e3,
            times[494] as f64 / 1e3
        );
    }
}

fn cpu_checkpoint(enabled: bool, label: &str) {
    use std::io::{self, Write};
    if enabled {
        println!("cpu {label}");
        io::stdout().flush().unwrap();
        io::stdin().read_line(&mut String::new()).unwrap();
    }
}

// An update to one room should not scan the other 4,095 rooms.
// Each room has a source, two dependent queries and their joined result.
fn graph_benchmark(stage: &str, counters: bool) {
    use std::time::Instant;
    const ROOMS: usize = 4096;
    const N: usize = ROOMS * 4;
    let policy = CachePolicy {
        capacity: N,
        ..CachePolicy::default()
    };
    let mut graph = QueryGraph::<usize, usize, ()>::new(
        policy,
        0..N,
        (0..N)
            .step_by(4)
            .flat_map(|i| [(i, i + 1), (i, i + 2), (i + 1, i + 3), (i + 2, i + 3)]),
    )
    .unwrap();
    let now = Instant::now();
    let targets: Vec<_> = (3..N).step_by(4).collect();
    let width = if stage == "branch" { 16 } else { 1 };
    graph.set_limit(width);
    graph.reserve_requests(width);
    let mut batch = Vec::with_capacity(width);
    let setup = snapshot();
    graph.watch(&targets, now).unwrap();
    let finish = |graph: &mut QueryGraph<usize, usize, ()>| {
        let mut n = 0;
        while let Some(request) = graph.request(now) {
            let key = *request.key();
            assert!(graph.apply(request.finish(Ok(key)), now));
            n += 1;
        }
        n
    };
    // Include the first fill, with serial or out-of-order completions.
    let mut count = 0;
    while graph.queued() > 0 {
        while let Some(request) = graph.request(now) {
            batch.push(request);
        }
        assert!(!batch.is_empty());
        count += batch.len();
        while let Some(request) = batch.pop() {
            let key = *request.key();
            assert!(graph.apply(request.finish(Ok(key)), now));
        }
    }
    assert_eq!(count, N);
    let initial = snapshot().delta(&setup);
    assert_eq!((initial.allocs, initial.bytes), (0, 0));
    if stage == "switch" {
        graph.watch(&[3], now).unwrap();
    }
    cpu_checkpoint(counters, "start");
    let before = snapshot();
    let timer = Instant::now();
    for i in 0..1000 {
        let root = (i * 997 % ROOMS) * 4;
        match stage {
            "all" => {
                graph.revalidate(now);
                assert_eq!(graph.queued(), 0);
            }
            "switch" => {
                graph.watch(&[root + 3], now).unwrap();
                assert_eq!(graph.queued(), 0);
                assert_eq!(
                    graph.cache().read(&(root + 3), now).value,
                    Some(&(root + 3))
                );
            }
            "leaf" => {
                graph.insert(root + 3, N + i, now).unwrap();
                assert_eq!(graph.queued(), 0);
                assert_eq!(graph.cache().read(&(root + 3), now).value, Some(&(N + i)));
            }
            "branch" => {
                assert!(graph.invalidate(&root, now));
                let prior = graph.request(now).unwrap();
                assert_eq!(*prior.key(), root);
                graph.insert(root, N + i, now).unwrap();
                assert!(prior.cancellation().cancelled());
                assert!(!graph.apply(prior.finish(Ok(0)), now));
                assert_eq!(finish(&mut graph), 3);
                assert_eq!(graph.cache().read(&root, now).value, Some(&(N + i)));
            }
            _ => panic!("unknown graph stage"),
        }
    }
    let elapsed = timer.elapsed();
    let cost = snapshot().delta(&before);
    cpu_checkpoint(counters, "finish");
    println!(
        "1000 batches in {elapsed:?} ({stage}, {N} queries, {:.3} µs/batch, {} allocations, {} bytes)",
        elapsed.as_secs_f64() * 1e3,
        cost.allocs,
        cost.bytes
    );
    assert_eq!((cost.allocs, cost.bytes), (0, 0));
    assert_eq!((graph.queued(), graph.in_flight()), (0, 0));
}

// Each timed batch either turns over one slot, looks up 100 entries,
// or checks 100 fresh values and records the new access times.
fn query_benchmark(stage: &str, counters: bool) {
    if matches!(stage, "leaf" | "branch" | "switch" | "all") {
        graph_benchmark(stage, counters);
        return;
    }
    use std::{
        hint::black_box,
        time::{Duration, Instant},
    };
    const N: usize = 100_000;
    let mut results = ResourceCache::<usize, usize>::new(CachePolicy {
        capacity: N,
        fresh_for: Duration::from_secs(10),
        ..CachePolicy::default()
    });
    let start = Instant::now();
    for i in 0..N {
        results
            .insert(i, i, start + Duration::from_micros(i as u64))
            .unwrap();
    }
    // Mount a screen of 100 active rows selected from the entire cache.
    // The comparison cases use the exact same keys and timestamps.
    let mut watches = Vec::new();
    if matches!(stage, "watch" | "focus" | "fixed" | "active") {
        for j in 0..100 {
            let mut watch = QueryObserver::new(j * 997);
            assert!(
                watch
                    .request(&mut results, start + Duration::from_micros(N as u64))
                    .unwrap()
                    .is_none()
            );
            watches.push(watch);
        }
    }
    cpu_checkpoint(counters, "start");
    let before = snapshot();
    let timer = Instant::now();
    for i in 0..1000 {
        let now = start + Duration::from_micros((N + i) as u64);
        match stage {
            "replace" => {
                results.insert(N + i, i, now).unwrap();
                assert!(results.read(&i, now).value.is_none());
            }
            "fixed" => {
                for watch in &watches {
                    black_box(results.read(watch.key(), now));
                }
            }
            "watch" => {
                for watch in &watches {
                    black_box(watch.read(&results, now));
                }
            }
            "active" => {
                for watch in &watches {
                    assert!(
                        results
                            .request_ref(watch.key(), now, Fetch::IfStale)
                            .unwrap()
                            .is_none()
                    );
                }
            }
            "focus" => {
                for watch in &mut watches {
                    watch.set_focused(false);
                    watch.set_focused(true);
                    assert!(watch.request(&mut results, now).unwrap().is_none());
                }
            }
            "read" => {
                for j in 0..100 {
                    let key = (i * 379 + j * 331) % N;
                    black_box(results.read(&key, now));
                }
            }
            "hit" => {
                for j in 0..100 {
                    let key = (i * 379 + j * 331) % N;
                    assert!(
                        results
                            .request_ref(&key, now, Fetch::IfStale)
                            .unwrap()
                            .is_none()
                    );
                }
            }
            _ => panic!("unknown query stage"),
        }
    }
    let elapsed = timer.elapsed();
    let delta = snapshot().delta(&before);
    cpu_checkpoint(counters, "finish");
    println!(
        "1000 batches in {elapsed:?} ({stage}, 100,000 cached results, {:.3} µs/batch, {} allocations, {} bytes)",
        elapsed.as_secs_f64() * 1e3,
        delta.allocs,
        delta.bytes
    );
    assert_eq!((delta.allocs, delta.bytes), (0, 0));
    if stage == "replace" {
        assert_eq!(results.stats().evictions, 1000);
    }
}

// Each lookup has 4,096 results, with four rows per distinct timestamp.
// The first and last timestamps both have duplicates. Only the sorted
// version can handle a billion rows without an expensive full scan.
fn window_benchmark(stage: &str, counters: bool) {
    use std::{hint::black_box, time::Instant};
    struct Records(usize);
    impl CellSource for Records {
        fn row_count(&self) -> usize {
            self.0
        }
        fn cell(&self, row: usize, _: u64) -> CellValue<'_> {
            CellValue::Date((row / 4) as i64, "")
        }
    }
    let n = match stage {
        "scan" | "ordered" => 100_000,
        "billion" => 1_000_000_000,
        _ => panic!("unknown table window workload"),
    };
    let records = Records(n);
    let mut model = TableModel::new(&records, [Column::new(0, "Created", 16)]).unwrap();
    let key = SortKey::new(0, SortDirection::Ascending);
    let mut scan = |i: usize| {
        let first = i * 997 % (n / 4 - 1024);
        let lo = CellValue::Date(first as i64, "");
        let hi = CellValue::Date(first as i64 + 1023, "");
        if stage == "scan" {
            let filters = [(0, Predicate::Between(lo, hi))];
            model.project(
                &records,
                TableQuery {
                    filters: &filters,
                    ..TableQuery::default()
                },
            );
        } else {
            let rows = key.sorted_rows(&records, lo, hi);
            model.project_window(&records, rows, TableQuery::default(), SearchMode::Substring);
        }
        let result = black_box(&model);
        assert_eq!(result.len(), 4096);
        assert_eq!(result.source_row(0), Some(first * 4));
        assert_eq!(result.source_row(4095), Some(first * 4 + 4095));
    };
    for i in 0..16 {
        scan(i);
    }
    cpu_checkpoint(counters, "start");
    let before = snapshot();
    let timer = Instant::now();
    for i in 0..1000 {
        scan(i);
    }
    let elapsed = timer.elapsed();
    let delta = snapshot().delta(&before);
    cpu_checkpoint(counters, "finish");
    println!(
        "1000 batches in {elapsed:?} ({stage}, {n} rows, {} allocations, {} bytes)",
        delta.allocs, delta.bytes
    );
    assert_eq!((delta.allocs, delta.bytes), (0, 0));
}

fn activity_check() {
    use rstui::core::{Terminal, TestBackend};
    use std::time::Instant;
    let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut app = activity::Archive::new(Size::new(400, 120));
    use KeyCode::*;
    let keys = [
        End,
        Char('a'),
        Char(' '),
        Char('h'),
        Home,
        Char('a'),
        Char('a'),
        Char('r'),
        Char('f'),
        Right,
        Esc,
        Esc,
        Home,
        Char('h'),
        Down,
        Char('r'),
        Char('f'),
        Tab,
        Down,
        Enter,
        Esc,
    ];
    let mut times = [0u64; 2100];
    measure(
        "2,100 date edits, selections, hour filters and jumps over a billion events at 400x120",
        &mut || {
            for (i, t) in times.iter_mut().enumerate() {
                let start = Instant::now();
                let _ = app.update(Event::Key(keys[i % keys.len()].into()));
                term.draw(|frame| app.view(frame)).unwrap();
                *t = start.elapsed().as_nanos() as u64;
            }
        },
    );
    report_frames("Activity log", &mut times);
}

#[cfg(feature = "async")]
fn build_stream_check() {
    use rstui::core::{Terminal, TestBackend};
    use std::{num::NonZeroUsize, time::Instant};
    let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let (tx, mut queue) = MessageInbox::channel(NonZeroUsize::new(512).unwrap());
    let (control, _receiver) = tokio::sync::watch::channel(false);
    let mut app = CachedApp::new(live::Live::new(control));
    term.draw(|frame| app.view(frame)).unwrap();
    let mut id = 0;
    let mut times = [0u64; 2560];
    measure(
        "256,000 bounded deliveries, formatted build records, scrollback and eviction at 400x120",
        &mut || {
            for (i, t) in times.iter_mut().enumerate() {
                let start = Instant::now();
                for _ in 0..100 {
                    id += 1;
                    tx.try_send(live::Msg::Received(id)).unwrap();
                }
                while let Ok(msg) = queue.try_recv() {
                    let _ = app.update(msg);
                }
                match i % 64 {
                    8 => {
                        let _ = app.update(live::Msg::Scroll(-20));
                    }
                    12 => {
                        let _ = app.update(live::Msg::Latest);
                    }
                    _ => {}
                }
                term.draw(|frame| app.view(frame)).unwrap();
                *t = start.elapsed().as_nanos() as u64;
            }
        },
    );
    let screen = term.backend().to_string();
    assert!(screen.contains("256000 received   65536 retained"));
    assert!(screen.contains("000256000"));
    report_frames("Build stream", &mut times);
}

fn report_frames(label: &str, times: &mut [u64]) {
    times.sort_unstable();
    let mean = times.iter().sum::<u64>() as f64 / times.len() as f64;
    let p99 = times[(times.len() * 99).div_ceil(100) - 1];
    println!(
        "{label} {:.1} fps, mean {:.2} us, p50 {:.2} us, p99 {:.2} us",
        1e9 / mean,
        mean / 1e3,
        times[(times.len() - 1) / 2] as f64 / 1e3,
        p99 as f64 / 1e3
    );
    if std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
        assert!(mean < 1e6 && p99 <= 1_000_000);
    }
}

fn cpu_size() -> Size {
    let size = std::env::var("RSTUI_BENCH_SIZE").unwrap_or_else(|_| "400x120".into());
    let (cols, rows) = size.split_once('x').unwrap();
    Size::new(cols.parse().unwrap(), rows.parse().unwrap())
}

fn telemetry_cpu(stage: &str) {
    use rstui::core::{Terminal, TestBackend};
    use std::time::Instant;
    let Size {
        width: cols,
        height: rows,
    } = cpu_size();
    let mut terminal = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    let mut app = telemetry::Monitor::new(Size::new(cols, rows));
    let mut tick = || {
        match stage {
            "ingest" => app.ingest(),
            "sample" => app.refresh(),
            "live" => {
                let _ = app.update(telemetry::Msg::Tick);
                terminal.draw(|frame| app.view(frame)).unwrap();
            }
            _ => panic!("unknown stage"),
        }
        std::hint::black_box(&app);
    };
    for _ in 0..16 {
        tick();
    }
    cpu_checkpoint(true, "start");
    let start = Instant::now();
    for _ in 0..1000 {
        tick();
    }
    let elapsed = start.elapsed();
    cpu_checkpoint(true, "finish");
    println!("1000 frames in {elapsed:?}");
}

fn network_checks() {
    for regions in [false, true] {
        network_frames(Size::new(400, 120), regions, false);
    }
}

fn network_frames(size: Size, regions: bool, counters: bool) {
    use rstui::core::{Terminal, TestBackend};
    use std::time::Instant;
    let mut terminal = Terminal::new(TestBackend::new(size.width, size.height)).unwrap();
    let mut app = network::Network::new(size);
    if regions {
        let _ = app.update(network::Msg::Input(KeyEvent::char('v').into()));
    }
    let mut step = |i: usize| {
        let t = (i % 100) as f64 * std::f64::consts::TAU / 100.;
        app.pin(0.5 + t.cos() * 0.35, 0.5 + t.sin() * 0.35);
        let _ = app.update(network::Msg::Tick);
        terminal.draw(|frame| app.view(frame)).unwrap();
    };
    for i in 0..100 {
        step(i);
    }
    let mut times = [0u64; 1000];
    let label = if regions {
        "Network with Voronoi regions"
    } else {
        "Network"
    };
    cpu_checkpoint(counters, "start");
    let before = snapshot();
    for (i, t) in times.iter_mut().enumerate() {
        let start = Instant::now();
        step(i);
        *t = start.elapsed().as_nanos() as u64;
    }
    let cost = snapshot().delta(&before);
    cpu_checkpoint(counters, "finish");
    if counters {
        println!("1000 frames in {} ns", times.iter().sum::<u64>());
    }
    assert_eq!((cost.allocs, cost.bytes), (0, 0), "{label}");
    println!(
        "{label}, 128 moving nodes at {}x{}, 0 allocations and 0 bytes",
        size.width, size.height
    );
    report_frames(label, &mut times);
}
