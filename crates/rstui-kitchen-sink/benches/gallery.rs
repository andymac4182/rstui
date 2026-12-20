//! Measure live, composed screens including the shell and animation clock.
//! Run with `cargo bench -p rstui-kitchen-sink --bench gallery`.

use rstui_core::{KeyCode, KeyModifiers, Position, Size, Terminal, TestBackend};
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use rstui_kitchen_sink::{KitchenSink, Msg};
use rstui_runtime::App;
use rstui_widgets::RenderCache;
use std::time::Instant;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::system();

#[path = "gallery/drag.rs"]
mod drag;

const FRAMES: usize = 32;

fn measure(name: &str, mut app: KitchenSink, ticking: bool) -> bool {
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut step = 0;
    if name == "Text drag" {
        terminal.draw(|frame| app.view(frame)).unwrap();
        let _ = app.update(Msg::MouseDown(Position::new(23, 2)));
    }
    let mut draw = || {
        if ticking {
            let _ = app.update(Msg::Tick);
        }
        if name == "Text drag" {
            let _ = app.update(Msg::MouseDrag(Position::new(395, 116 - step as u16 % 32)));
            step += 1;
        }
        if name == "Search" {
            key(
                &mut app,
                [
                    KeyCode::Char('l'),
                    KeyCode::Down,
                    KeyCode::Up,
                    KeyCode::Backspace,
                ][step % 4],
            );
            step += 1;
        }
        if name == "Big Grid" {
            use KeyCode::{End, Left, PageDown, PageUp, Right};
            key(
                &mut app,
                [End, Left, PageUp, Right, PageDown, Right, Left][step % 7],
            );
            step += 1;
        }
        terminal.draw(|frame| app.view(frame)).unwrap();
    };
    for _ in 0..4 {
        draw();
    }
    let start = Instant::now();
    let before = HeapCounters::read();
    for _ in 0..FRAMES {
        draw();
    }
    let delta = HeapCounters::read().delta(&before);
    let us = start.elapsed().as_secs_f64() * 1e6 / FRAMES as f64;
    if name == "Text drag" {
        assert!(app.last_selection().lines().count() > 80);
    }
    if !ticking {
        // Confirm the keys actually opened the requested overlay. Build
        // this text outside the timing and allocation window.
        let marker = match name {
            "Help" => "Keyboard ·",
            "Palette" | "Search" => "Go to screen",
            "Drawer" => "r/⏎ rebind",
            "Quit" => "Leave the kitchen sink?",
            "DevTools" => "DevTools ·",
            "Toast" => "Keymap →",
            "Theme picker" => "Browse · preview live",
            "Which key" => "Settings drawer",
            _ => unreachable!(),
        };
        assert!(
            terminal.backend().to_string().contains(marker),
            "{name} missing {marker}"
        );
    }
    println!(
        "{name:25} {us:8.2} µs/frame {:8} calls {:10} bytes {:8} resizes {:8} frees",
        delta.allocs, delta.bytes, delta.reallocs, delta.deallocs
    );
    delta.is_zero()
}

fn key(app: &mut KitchenSink, code: KeyCode) {
    let _ = app.update(Msg::Key(code, KeyModifiers::NONE));
}

fn main() {
    let new = || KitchenSink::new(Size::new(400, 120));
    let timing_misses = RenderCache::new().scope(drag::check);
    let mut failures = 0;
    for (i, label) in KitchenSink::screen_labels().enumerate() {
        let mut app = new();
        for _ in 0..i {
            key(&mut app, KeyCode::Down);
        }
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.active_screen(), label);
        failures += usize::from(!RenderCache::new().scope(|| measure(label, app, true)));
    }
    let mut forms = new();
    key(&mut forms, KeyCode::Down);
    key(&mut forms, KeyCode::Enter);
    failures += usize::from(!RenderCache::new().scope(|| measure("Text drag", forms, true)));
    use KeyCode::{Char, F};
    for (name, keys) in [
        ("Help", &[Char('?')][..]),
        ("Palette", &[Char(':')]),
        ("Search", &[Char(':'), Char('a')]),
        ("Drawer", &[Char('g')]),
        ("Quit", &[Char('q')]),
        ("DevTools", &[F(12)]),
        ("Toast", &[F(2)]),
        ("Theme picker", &[]),
        ("Which key", &[F(2), F(2)]),
    ] {
        let mut app = new();
        for &code in keys {
            key(&mut app, code);
        }
        if name == "Theme picker" || name == "Which key" {
            let c = if keys.is_empty() { 't' } else { 'x' };
            let _ = app.update(Msg::Key(Char(c), KeyModifiers::CONTROL));
        }
        failures += usize::from(!RenderCache::new().scope(|| measure(name, app, false)));
    }
    assert_eq!(failures, 0, "gallery scenarios allocating after warmup");
    assert_eq!(
        timing_misses, 0,
        "gesture replays exceeding the 1 ms mean or p99 budget"
    );
}
