//! End-to-end gestures beyond Kanban. Find the next subject on the
//! last presented screen so a broken drop cannot silently time a no-op.
use rstui_core::{
    Buffer, Event, KeyCode, MouseButton, MouseEvent, MouseEventKind, Position, Size, Terminal,
    TestBackend,
};
use rstui_devtools::alloc::HeapCounters;
use rstui_kitchen_sink::KitchenSink;
use rstui_runtime::App;
use std::time::{Duration, Instant};

const N: usize = 500;
const WARMUP: usize = 8;

fn locate(grid: &Buffer, title: &str, start_row: u16) -> Position {
    let width = title.chars().count();
    for y in start_row..grid.area().bottom() {
        if let Some(x) = grid
            .row_slice(y, 0..grid.area().width)
            .windows(width)
            .position(|run| {
                run[0].symbol == title.as_bytes()[0] as char
                    && run.iter().map(|cell| cell.symbol).eq(title.chars())
            })
        {
            return Position::new(x as u16, y);
        }
    }
    panic!("missing {title:?} below row {start_row}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gesture {
    Column,
    Divider,
    Drawer,
    Calendar(char),
}

fn replay(name: &str, mode: Gesture) -> bool {
    let mut app = KitchenSink::new(Size::new(400, 120));
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    if mode == Gesture::Drawer {
        super::key(&mut app, KeyCode::Char('g'));
    } else {
        let screen = if matches!(mode, Gesture::Calendar(_)) {
            "Calendar"
        } else {
            "Data Grid"
        };
        let index = KitchenSink::screen_labels()
            .position(|s| s == screen)
            .unwrap();
        for _ in 0..index {
            super::key(&mut app, KeyCode::Down);
        }
        super::key(&mut app, KeyCode::Enter);
        assert_eq!(app.active_screen(), screen);
        if let Gesture::Calendar(key) = mode {
            super::key(&mut app, KeyCode::Char(key));
        }
    }
    let subject = |grid: &Buffer| match mode {
        Gesture::Calendar(_) => locate(grid, "Team standup", 7),
        Gesture::Column => locate(grid, "name", 3),
        Gesture::Divider => {
            let pos = locate(grid, "role", 3);
            Position::new(pos.x - 1, pos.y)
        }
        Gesture::Drawer => {
            let edge = grid
                .row_slice(0, 300..400)
                .iter()
                .position(|c| c.symbol == '╭')
                .expect("drawer top left");
            Position::new(300 + edge as u16, 26)
        }
    };
    terminal.draw(|f| app.view(f)).unwrap();
    let mut stages: [Vec<(Duration, Duration)>; 3] = std::array::from_fn(|_| Vec::with_capacity(N));
    let mut baseline = HeapCounters::read();
    let mut start = subject(terminal.backend().buffer());
    for i in 0..N + WARMUP {
        let end = if mode == Gesture::Drawer {
            Position::new(if i % 2 == 0 { 332 } else { 364 }, 26)
        } else if mode == Gesture::Divider {
            Position::new(if i % 2 == 0 { start.x + 3 } else { start.x - 3 }, start.y)
        } else if mode == Gesture::Column {
            // Move name to team and then back to the first position.
            let target = if i % 2 == 0 { "team" } else { "role" };
            locate(terminal.backend().buffer(), target, 3)
        } else if mode == Gesture::Calendar('a') {
            let other = if i % 2 == 0 {
                "Sprint planning"
            } else {
                "1:1 with Sam"
            };
            locate(terminal.backend().buffer(), other, 7)
        } else if i % 2 == 0 {
            // May starts on Friday. Pick a full week in Month view.
            Position::new(
                86,
                if mode == Gesture::Calendar('m') {
                    31
                } else {
                    19
                },
            )
        } else {
            Position::new(243, 91)
        };
        if i == WARMUP {
            baseline = HeapCounters::read();
        }
        let left = MouseButton::Left;
        for ((kind, pos), samples) in [
            (MouseEventKind::Down(left), start),
            (MouseEventKind::Drag(left), end),
            (MouseEventKind::Up(left), end),
        ]
        .into_iter()
        .zip(&mut stages)
        {
            let input = Event::Mouse(MouseEvent::new(kind, pos, rstui_core::KeyModifiers::NONE));
            let sent = Instant::now();
            let msg = app.on_event(input).expect("mouse report");
            let _ = app.update(msg);
            let update = sent.elapsed();
            terminal.draw(|frame| app.view(frame)).unwrap();
            let elapsed = sent.elapsed();
            if i >= WARMUP {
                samples.push((update, elapsed));
            }
        }
        let next = subject(terminal.backend().buffer());
        assert_ne!(next, start, "{name} did not move on transfer {i}");
        if matches!(mode, Gesture::Divider | Gesture::Drawer) {
            assert_eq!(next, end, "released edge drifted");
        }
        if mode == Gesture::Column {
            let cell = locate(terminal.backend().buffer(), "Ada", 3);
            assert_eq!(cell.x, next.x, "lost the column's cells on transfer {i}");
        }
        start = next;
    }
    let delta = HeapCounters::read().delta(&baseline);
    let mut ok = true;
    println!(
        "{name}: {N} transfers, {} allocations, {} bytes",
        delta.allocs, delta.bytes
    );
    assert_eq!(
        delta,
        HeapCounters::default(),
        "{name} allocated after warmup"
    );
    for (stage, mut samples) in ["press", "move", "drop"].into_iter().zip(stages) {
        let median = (N - 1) / 2;
        let tail = (99 * N).div_ceil(100) - 1;
        samples.sort_unstable_by_key(|s| s.0);
        let (update, update_tail) = (samples[median].0, samples[tail].0);
        samples.sort_unstable_by_key(|s| s.1);
        let mean = samples.iter().map(|s| s.1).sum::<Duration>() / N as u32;
        let (p50, p99) = (samples[median].1, samples[tail].1);
        println!(
            "{name} {stage}: update p50 {update:?} p99 {update_tail:?}, total mean {mean:?} p50 {p50:?} p99 {p99:?}"
        );
        if std::env::var_os("RSTUI_CHECK_FRAMES").is_some()
            && (mean >= Duration::from_millis(1) || p99 > Duration::from_millis(1))
        {
            eprintln!("{name} {stage} exceeded 1 ms (mean {mean:?}, p99 {p99:?})");
            ok = false;
        }
    }
    ok
}

pub(super) fn check() -> usize {
    [
        ("Data grid", Gesture::Column),
        ("Column resize", Gesture::Divider),
        ("Drawer resize", Gesture::Drawer),
        ("Calendar day", Gesture::Calendar('d')),
        ("Calendar week", Gesture::Calendar('w')),
        ("Calendar agenda", Gesture::Calendar('a')),
        ("Calendar month", Gesture::Calendar('m')),
    ]
    .into_iter()
    .filter(|&(name, mode)| !replay(name, mode))
    .count()
}
