//! Isolate the process-wide allocator from other tests. To check mean and
//! p99 as well as allocations, set RSTUI_CHECK_FRAMES=1 in a release build.

use rstui_core::{Rect, Terminal, TestBackend};
use rstui_devtools::{
    Inspector, InspectorPanel, InspectorState,
    alloc::{CountingAllocator, snapshot},
    panels::{FormPanel, TablePanel, ViewportPanel},
};
use rstui_widgets::{CellSource, CellValue, Column, FormState, Pin, TableModel, VirtualTable};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

struct Orders;

impl CellSource for Orders {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn cell(&self, _: usize, _: u64) -> CellValue<'_> {
        panic!("no cell reads during inspection")
    }
}

const AREA: Rect = Rect::new(0, 0, 400, 120);

fn measure(name: &str, mut draw: impl FnMut(usize)) {
    let check = std::env::var_os("RSTUI_CHECK_FRAMES").is_some();
    let n = if cfg!(debug_assertions) && !check {
        10
    } else {
        1000
    };
    let mut times = Vec::with_capacity(n);
    draw(0);
    let start = snapshot();
    for i in 0..n {
        let t = Instant::now();
        draw(i);
        times.push(t.elapsed());
    }
    let d = snapshot().delta(&start);
    assert_eq!((d.allocs, d.bytes), (0, 0), "{name}");
    times.sort_unstable();
    let avg = times.iter().sum::<Duration>() / n as u32;
    let p99 = times[(n * 99).div_ceil(100) - 1];
    println!(
        "{name:>14}  0 allocations, {:.1} FPS, mean {avg:?}, p99 {p99:?}",
        1.0 / avg.as_secs_f64()
    );
    if check {
        assert!(
            avg < Duration::from_millis(1) && p99 <= Duration::from_millis(1),
            "{name}"
        );
    }
}

#[test]
fn active_panel_draws_without_allocations() {
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut form = FormState::new();
    for id in 0..10_000 {
        form.register(id, "Description");
        if id % 13 == 0 {
            form.validate(id, Err("Required".into()));
        }
    }
    let mut table = TableModel::new(
        &Orders,
        (0..10_000).map(|col| Column::new(col, "Value", 12)),
    )
    .unwrap();
    table.columns.pin(0, Pin::Start);
    table.columns.pin(9999, Pin::End);
    let mut nav = InspectorState::default();
    for (tab, name) in ["Viewports", "Table", "Form"].into_iter().enumerate() {
        nav.select_panel(tab);
        measure(name, |i| {
            let grid = VirtualTable::new(&Orders, &table)
                .offsets(800_000 + i, 50_000 + i)
                .pinned_rows(2, 1);
            grid.with_windows(AREA, |_, rows, cols| {
                let windows = [("Rows", rows), ("Columns", cols)];
                let panels: &[&dyn InspectorPanel] = &[
                    &ViewportPanel::new(&windows),
                    &TablePanel::new(&Orders, &table),
                    &FormPanel::new(&form).show_labels(true).show_errors(true),
                ];
                nav.select([i % 2, i % 5, 7_000 + i % 3_000][tab] as u64);
                terminal
                    .draw(|f| f.render_widget(Inspector::new(panels, &nav), AREA))
                    .unwrap();
            });
        });
    }

    #[cfg(feature = "data")]
    {
        services(&mut terminal);
        stores(&mut terminal);
    }

    #[cfg(feature = "keymap")]
    bindings(&mut terminal);
    #[cfg(feature = "ai")]
    agents(&mut terminal);

    #[cfg(feature = "cache-stats")]
    {
        use rstui_widgets::{Markdown, RenderCache};
        RenderCache::new().scope(|| {
            nav.select_panel(0);
            measure("Cache", |i| {
                let _ = Markdown::new("**Hello**").line_count(24);
                let stats = RenderCache::current_stats().unwrap();
                assert_eq!(stats.markdown.misses, 1);
                nav.select((i % 3) as u64);
                terminal
                    .draw(|f| f.render_widget(Inspector::new(&[&stats], &nav), AREA))
                    .unwrap();
            });
        });
    }
}

#[cfg(feature = "data")]
fn services(terminal: &mut Terminal<TestBackend>) {
    use rstui_data::{
        CachePolicy, Document, JsonFile, Location, PacerStats, Page, PageLoader, QueryGraph, Retry,
        RouteStack, Router, SyncQueue,
    };
    use rstui_devtools::panels::{QueryPanel, RoutePanel};
    let size = 100_000;
    let mut graph = QueryGraph::<usize, usize, ()>::new(
        CachePolicy {
            capacity: size,
            ..Default::default()
        },
        0..size,
        (1..size).map(|i| (i / 2, i)),
    )
    .unwrap();
    graph.watch(&[size - 1], Instant::now()).unwrap();
    let health =
        rstui_data::Reachability::new(2, Duration::from_millis(100), Duration::from_secs(5));
    let routes = Router::new(RouteStack::new(
        Location::new("orders", ()),
        8.try_into().unwrap(),
    ));
    let mut pages = PageLoader::<u64, &str, ()>::new(16.try_into().unwrap());
    pages.reset(Page {
        items: (0..100_000).collect(),
        previous: None,
        next: Some("continue"),
    });
    let stats = PacerStats {
        running: 8,
        pending: 256,
        coalesced: 1_000_000,
        ..Default::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let doc = Document::json(JsonFile::new(dir.path().join("queue.json"), 1));
    let mut sync = SyncQueue::<u64, u64, ()>::load(&doc, 10_000, Retry::default()).unwrap();
    sync.set_online(false);
    for i in 0..10_000 {
        sync.enqueue(i, i).unwrap();
    }
    let mut nav = InspectorState::default();
    for (tab, name) in ["Queries", "Routes", "Pages", "Pacer", "Sync"]
        .into_iter()
        .enumerate()
    {
        nav.select_panel(tab);
        measure(name, |i| {
            let panels: &[&dyn InspectorPanel] = &[
                &QueryPanel::graph(&graph, Instant::now()).connection(&health),
                &RoutePanel::new(&routes, |route| route),
                &pages,
                &stats,
                &sync,
            ];
            nav.select(if tab == 0 {
                size - 1 - i
            } else {
                i % panels[tab].len()
            } as u64);
            terminal
                .draw(|f| f.render_widget(Inspector::new(panels, &nav), AREA))
                .unwrap();
        });
    }
}

#[cfg(feature = "keymap")]
fn bindings(terminal: &mut Terminal<TestBackend>) {
    use rstui_keymap::{Action, Keymap, Keymaps};
    let mut map = Keymap::new("Editor");
    for _ in 0..10_000 {
        map.bind_in("draft", Action::Custom("save"), &["ctrl+s", "g s"]);
    }
    let mut keys = Keymaps::from_maps(vec![map]);
    let mut nav = InspectorState::default();
    measure("Bindings", |i| {
        keys.set_context(if i % 2 == 0 { Some("draft") } else { None });
        nav.select(9_999 - i as u64);
        terminal
            .draw(|f| f.render_widget(Inspector::new(&[&keys], &nav), AREA))
            .unwrap();
    });
    // Reuse the same 10,000 registrations across changing scopes and
    // labels long enough to cross both sides of the clipped column.
    let mut profile = Keymap::with_capacity("Commands", 10_001);
    for i in 0..10_000 {
        let seq = format!("g {} {} {} {}", i / 1000, i / 100 % 10, i / 10 % 10, i % 10);
        profile.bind(Action::Goto((i % 256) as u8), &[&seq]);
    }
    profile.bind_in("draft", Action::Help, &["f1"]);
    let mut keys = Keymaps::from_maps(vec![profile]);
    keys.set_context("draft");
    let mut prefs = rstui_keymap::ShortcutPreferences::new(&keys);
    measure("Preferences", |i| {
        keys.set_context(if i % 2 == 0 { Some("draft") } else { None });
        prefs.refresh(&keys);
        assert_eq!(prefs.len(), if i % 2 == 0 { 257 } else { 256 });
        prefs.select(i % 256);
        terminal.draw(|f| f.render_widget(&prefs, AREA)).unwrap();
    });
}

#[cfg(feature = "ai")]
fn agents(terminal: &mut Terminal<TestBackend>) {
    use rstui_ai::{AgentForest, AgentNode, PendingQueue, PendingTask, RunPhase, RunState};
    use rstui_devtools::panels::RunPanel;
    use rstui_widgets::Link;
    let agents = AgentForest::new(
        (0..100_000)
            .map(|i| AgentNode::new(i, "Agent", RunPhase::Streaming))
            .collect(),
    )
    .unwrap();
    let mut run = RunState::default();
    let worker = run.start().unwrap();
    let mut queue = PendingQueue::default();
    for _ in 0..10_000 {
        queue
            .push(
                worker,
                PendingTask::SignIn(Link::new("Example", "https://example.org")),
            )
            .unwrap();
    }
    let runs = [("History", &run)];
    let mut nav = InspectorState::default();
    for (i, name) in ["Agents", "Requests", "Runs"].into_iter().enumerate() {
        nav.select_panel(i);
        measure(name, |frame| {
            let panels: &[&dyn InspectorPanel] = &[&agents, &queue, &RunPanel::new(&runs)];
            let p = panels[i];
            let index = p.len() - 1 - frame % p.len();
            nav.select(p.key(index));
            let inspector = Inspector::new(panels, &nav);
            assert_eq!(inspector.selection().unwrap().row, index);
            terminal.draw(|f| f.render_widget(inspector, AREA)).unwrap();
        });
    }
}

#[cfg(feature = "data")]
fn stores(terminal: &mut Terminal<TestBackend>) {
    use rstui_data::{Derived, Store, Subscription};
    use rstui_devtools::panels::StorePanel;
    let mut rows = Store::new((0..10_000u64).collect::<Vec<_>>());
    let limit = Store::new(5_000);
    let mut visible = Derived::default();
    let mut work = Vec::with_capacity(5_000);
    let mut watcher = Subscription::default();
    let refresh = |rows: &Store<Vec<u64>>, view: &mut Derived<Vec<u64>, 2>, work: &mut Vec<u64>| {
        view.refresh_into([rows.revision(), limit.revision()], work, |out| {
            out.clear();
            out.extend(
                rows.get()
                    .iter()
                    .copied()
                    .filter(|n| n % 2 == 1)
                    .take(*limit.get()),
            );
        })
        .revision()
    };
    let mut nav = InspectorState::default();
    // Reserve the second buffer once the view takes the first.
    watcher.poll([refresh(&rows, &mut visible, &mut work)]);
    work.reserve(5_000);
    measure("Stores", |i| {
        rows.update(|items| items[i % 10_000] += 2);
        let current = [rows.revision(), limit.revision()];
        let panel = StorePanel::new(&["Rows", "Limit"], &current, visible.inputs());
        nav.select((i % 2) as u64);
        terminal
            .draw(|f| f.render_widget(Inspector::new(&[&panel], &nav), AREA))
            .unwrap();
        assert!(visible.inputs().pending(&current));
        let next = refresh(&rows, &mut visible, &mut work);
        assert_eq!(watcher.poll([next]).is_some(), i % 2 == 1);
    });
}
