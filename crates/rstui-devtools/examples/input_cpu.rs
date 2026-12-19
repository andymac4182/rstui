//! Isolate dispatch and completion handling from terminal drawing.
//! Run `python3 scripts/bench-cpu.py --input` on macOS, or run the
//! example with one workload name for portable timing and allocation checks.

use rstui_ai::{PendingQueue, PendingTask};
use rstui_core::{KeyCode, KeyEvent, RequestId};
use rstui_devtools::alloc::{CountingAllocator, snapshot};
use rstui_keymap::{Action, Capture, Dispatch, Keymap, Keymaps};
use rstui_widgets::Link;
use std::{
    hint::black_box,
    io::{self, Write},
    time::Instant,
};

#[global_allocator]
static COUNT: CountingAllocator = CountingAllocator::system();

fn checkpoint(label: &str) {
    if std::env::var_os("RSTUI_BENCH_CPU").is_some() {
        println!("cpu {label}");
        io::stdout().flush().unwrap();
        io::stdin().read_line(&mut String::new()).unwrap();
    }
}

fn measure(mut batch: impl FnMut(usize)) {
    for i in 0..32 {
        batch(i);
    }
    checkpoint("start");
    let start = snapshot();
    let now = Instant::now();
    for i in 0..1_000 {
        batch(i);
    }
    let elapsed = now.elapsed();
    let delta = snapshot().delta(&start);
    checkpoint("finish");
    assert_eq!((delta.allocs, delta.bytes), (0, 0));
    println!("1000 batches in {elapsed:?}, 0 allocations");
}

fn requests() {
    let mut queue = PendingQueue::default();
    let worker = RequestId::next();
    let mut ids = (0..11_032)
        .map(|_| {
            queue
                .push(
                    worker,
                    PendingTask::SignIn(Link::new("Review", "https://example.org")),
                )
                .unwrap()
        })
        .collect::<Vec<_>>();
    measure(|_| {
        let id = black_box(ids.pop().unwrap());
        assert!(queue.signed_in(id));
    });
    assert_eq!(queue.len(), 10_000);
}

fn digit(n: usize) -> KeyEvent {
    KeyEvent::from_code(KeyCode::Char(char::from(b'0' + (n % 10) as u8)))
}

fn main() {
    let mode = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "sequence".to_owned());
    if mode == "reply" {
        return requests();
    }
    if mode == "quit" || mode == "arrow" {
        let mut maps = Keymaps::new();
        let (code, expected) = if mode == "quit" {
            (KeyCode::Char('q'), Dispatch::Act(Action::Quit))
        } else {
            (KeyCode::Up, Dispatch::Fall)
        };
        let key = KeyEvent::from_code(code);
        return measure(|i| assert_eq!(maps.dispatch(black_box(&key), i as u64), expected));
    }
    let mut map = Keymap::new("Large");
    for i in 0..10_000 {
        let seq = format!("g {} {} {} {}", i / 1000, i / 100 % 10, i / 10 % 10, i % 10);
        map.bind(Action::Goto((i % 256) as u8), &[&seq]);
    }
    map.bind_in("editor", Action::Custom("save"), &["g 1"]);
    let mut maps = Keymaps::from_maps(vec![map]);
    match mode.as_str() {
        "sequence" => {
            let g = KeyEvent::from_code(KeyCode::Char('g'));
            measure(|i| {
                let n = black_box(i * 97 % 10_000);
                let now = i as u64;
                for key in [g, digit(n / 1000), digit(n / 100), digit(n / 10)] {
                    assert_eq!(maps.dispatch(&key, now), Dispatch::Pending);
                }
                assert_eq!(
                    maps.dispatch(&digit(n), now),
                    Dispatch::Act(Action::Goto((n % 256) as u8))
                );
            })
        }
        "inactive" => {
            maps.register_context("editor", Capture::Text);
            maps.set_context("editor");
            let g = KeyEvent::from_code(KeyCode::Char('g'));
            measure(|i| {
                assert_eq!(maps.dispatch(black_box(&g), i as u64), Dispatch::Pending);
                assert_eq!(
                    maps.dispatch(&digit(1), i as u64),
                    Dispatch::Act(Action::Custom("save"))
                );
            })
        }
        "unbound" => {
            let up = KeyEvent::from_code(KeyCode::Up);
            measure(|i| assert_eq!(maps.dispatch(black_box(&up), i as u64), Dispatch::Fall))
        }
        _ => panic!("expected quit, arrow, sequence, inactive, unbound or reply"),
    }
}
