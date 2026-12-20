//! Isolate dispatch, input history, form state and request completion from terminal drawing.
//! Run `python3 scripts/bench-cpu.py --input` on macOS, or run the
//! example with one workload name for portable timing and allocation checks.
//! Use `setup` to report allocations during configuration separately.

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

fn groups() {
    let mut state = rstui_widgets::FormState::new();
    for i in 0..2_000 {
        assert!(state.append(i / 1_000, i, ""));
    }
    measure(|i| {
        let to = if i % 2 == 0 { 1_000 } else { 0 };
        assert!(state.move_group(0, to));
        assert_eq!(state.fields()[to].id(), 0);
        assert_eq!(state.fields()[to + 999].id(), 999);
        black_box(&state);
    });
}

fn edits() {
    use rstui_widgets::{FieldKind, FieldSpec, FormArray, FormModel};
    let flag = |id| FieldSpec::new(id, "Flag", FieldKind::Toggle);
    let mut form = FormModel::new((0..10_000).map(flag)).unwrap();
    let mut records =
        FormArray::from_rows((0..10_000).map(|id| (id, "Target", [flag(1)]))).unwrap();
    measure(|i| {
        let id = (i as u64 * 379) % 10_000;
        for (value, expected) in [("true", true), ("false", false)] {
            assert!(form.set(id, value));
            assert!(records.set(id, 1, value));
            assert_eq!(form.state().dirty(), expected);
            assert_eq!(records.dirty(), expected);
        }
        black_box((&form, &records));
    });
}

fn submit() {
    use rstui_widgets::{FieldKind, FieldSpec, FormModel};
    let mut form = FormModel::new((0..10_000).map(|id| {
        FieldSpec::new(id, "Flag", FieldKind::Toggle)
            .required()
            .initial("true")
    }))
    .unwrap();
    measure(|_| {
        let ticket = form.begin_submit().unwrap();
        assert!(form.finish_submit(&ticket, Ok(())));
        black_box(&form);
    });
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

fn setup_cost<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let start = snapshot();
    let now = Instant::now();
    let x = black_box(f());
    let cost = now.elapsed();
    let delta = snapshot().delta(&start);
    println!(
        "{name:<25} {:>7} calls {:>10} bytes {:?}",
        delta.allocs, delta.bytes, cost
    );
    x
}

fn setup() {
    setup_cost("default profiles", Keymaps::new);
    let labels: Vec<_> = (0..10_000)
        .map(|i| format!("g {} {} {} {}", i / 1000, i / 100 % 10, i / 10 % 10, i % 10))
        .collect();
    let keys = setup_cost("build 10k", || {
        let mut map = Keymap::new("Large");
        for (i, seq) in labels.iter().enumerate() {
            map.bind(Action::Goto((i % 256) as u8), &[seq]);
        }
        map
    });
    let mut config = setup_cost("prepare", || Keymaps::from_maps(vec![keys]));
    setup_cost("customize", || {
        config.set_override(Action::Goto(2), "ctrl+p");
        assert_eq!(config.bindings().len(), 10_000);
    });
    let refs: Vec<_> = labels.iter().map(String::as_str).collect();
    setup_cost("10k alternatives", || {
        Keymap::new("Single").bound(Action::Help, &refs)
    });
    setup_cost("1k duplicate triggers", || {
        let mut map = Keymap::new("Same");
        for i in 0..1000 {
            map.bind(Action::Goto((i % 256) as u8), &["y"]);
        }
        Keymaps::from_maps(vec![map])
    });
    let mut panel = setup_cost("256 grouped rows", || {
        rstui_keymap::ShortcutPreferences::new(&config)
    });
    assert_eq!(panel.len(), 256);
    setup_cost("5 refreshes", || {
        for _ in 0..5 {
            panel.refresh(&config)
        }
    });
    setup_cost("conflict scan", || assert!(config.conflicts().is_empty()));
    let mut defaults = Keymaps::new();
    let mut prefs = rstui_keymap::ShortcutPreferences::new(&defaults);
    setup_cost("30 profile switches", || {
        for _ in 0..30 {
            defaults.cycle();
            prefs.refresh(&defaults);
        }
    });
}

fn digit(n: usize) -> KeyEvent {
    KeyEvent::from_code(KeyCode::Char(char::from(b'0' + (n % 10) as u8)))
}

// Measure recording one report per frame at the gallery's capacities.
// Synthetic times keep every variant on exactly the same samples. The
// second case also reads the current drag percentiles after each report.
fn input_history(inspect: bool) {
    use rstui_devtools::{DevToolsAdapter, PerfMeter, alloc::HeapCounters};
    use rstui_runtime::{FrameMetrics, FrameObserver, InputKind};
    use std::time::Duration;

    let meter = PerfMeter::with_capacity(240).with_input_history(256);
    let mut observer = DevToolsAdapter::new(&meter);
    let mut sequence = 0u64;
    let start = Instant::now();
    measure(|_| {
        let heap = HeapCounters::read();
        for _ in 0..64 {
            let x = sequence.wrapping_mul(0x985c_8f5e_a223_a011) >> 32;
            let handled = Duration::from_nanos(42 * (1 + x % 19));
            let draw = Duration::from_nanos(9_000 + x % 81_000);
            let total = handled + draw;
            let metrics = FrameMetrics {
                frame: sequence,
                logic: handled,
                view: draw / 2,
                flush: draw - draw / 2,
                total,
                events_coalesced: 1,
                produced: true,
                input_latency: total,
            };
            observer.on_input_start(1, start);
            observer.on_input_kind(1, InputKind::Drag, handled);
            observer.on_input_batch(start, handled, &metrics);
            if inspect {
                black_box(meter.input_stats(InputKind::Drag).unwrap());
            }
            sequence += 1;
        }
        assert!(HeapCounters::read().delta(&heap).is_zero());
    });
    let stats = meter.input_stats(InputKind::Drag).unwrap();
    assert_eq!((stats.reports, stats.with_frame), (256, 256));
    assert!(stats.handler.max <= stats.to_flush.unwrap().min);
}

fn main() {
    let mode = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "sequence".to_owned());
    if mode == "setup" {
        return setup();
    }
    if mode == "record" || mode == "inspect" {
        return input_history(mode == "inspect");
    }

    if mode == "groups" {
        return groups();
    }
    if mode == "edits" {
        return edits();
    }
    if mode == "submit" {
        return submit();
    }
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
        _ => panic!(
            "expected quit, arrow, sequence, inactive, unbound, groups, edits, submit, reply, record, inspect or setup"
        ),
    }
}
