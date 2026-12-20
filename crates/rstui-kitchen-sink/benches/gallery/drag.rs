//! End-to-end gestures beyond Kanban. Find the next subject on the
//! last presented screen so a broken drop cannot silently time a no-op.
use rstui_core::{
    Buffer, Event, KeyCode, MouseButton, MouseEvent, MouseEventKind, Position, Size, Terminal,
    TestBackend,
};
use rstui_devtools::alloc::snapshot;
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

fn replay(name: &str, mode: char) -> bool {
    let mut app = KitchenSink::new(Size::new(400, 120));
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let screen = "Calendar";
    let index = KitchenSink::screen_labels()
        .position(|s| s == screen)
        .unwrap();
    for _ in 0..index {
        super::key(&mut app, KeyCode::Down);
    }
    super::key(&mut app, KeyCode::Enter);
    assert_eq!(app.active_screen(), screen);
    super::key(&mut app, KeyCode::Char(mode));
    terminal.draw(|f| app.view(f)).unwrap();
    let mut stages: [Vec<(Duration, Duration)>; 3] = std::array::from_fn(|_| Vec::with_capacity(N));
    let mut baseline = snapshot();
    let mut start = locate(terminal.backend().buffer(), "Team standup", 7);
    for i in 0..N + WARMUP {
        let end = if mode == 'a' {
            let other = if i % 2 == 0 {
                "Sprint planning"
            } else {
                "1:1 with Sam"
            };
            locate(terminal.backend().buffer(), other, 7)
        } else if i % 2 == 0 {
            // May starts on Friday. Pick a full week in Month view.
            Position::new(86, if mode == 'm' { 31 } else { 19 })
        } else {
            Position::new(243, 91)
        };
        if i == WARMUP {
            baseline = snapshot();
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
        let next = locate(terminal.backend().buffer(), "Team standup", 7);
        assert_ne!(next, start, "{name} did not move on transfer {i}");
        start = next;
    }
    let delta = snapshot().delta(&baseline);
    let mut ok = delta.allocs == 0 && delta.bytes == 0;
    println!(
        "{name}: {N} transfers, {} allocations, {} bytes",
        delta.allocs, delta.bytes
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
        if std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
            ok &= mean < Duration::from_millis(1) && p99 <= Duration::from_millis(1);
        }
    }
    ok
}

pub(super) fn check() -> usize {
    [
        ("Calendar day", 'd'),
        ("Calendar week", 'w'),
        ("Calendar agenda", 'a'),
        ("Calendar month", 'm'),
    ]
    .into_iter()
    .filter(|&(name, mode)| !replay(name, mode))
    .count()
}
