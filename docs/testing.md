# Testing

rstui's defining property: **the same `App` you ship is the one you test**,
deterministically, with no terminal, no threads and no clock. There is no mock
layer and no test-only copy of the app.

Three layers, smallest first.

## 1. Widget snapshots (`TestBackend`)

A widget is a pure projection, so render it into an in-memory `TestBackend`
and assert on its string form. This is exactly what every `*_demo.rs` example
is — a runnable demo that doubles as a snapshot test.

```rust
use rstui_core::{Terminal, TestBackend, Style};
use rstui_core::layout::Alignment;
use rstui_widgets::Button;

#[test]
fn button_renders_centered_label() {
    let mut term = Terminal::new(TestBackend::new(20, 1)).unwrap();
    term.draw(|f| f.render_widget(
        Button::new("OK").alignment(Alignment::Center).focused(true),
        f.area(),
    )).unwrap();

    assert_eq!(term.backend().to_string(), "        OK          \n");
}
```

Run any widget's demo to see its frame printed:

```sh
cargo run -p rstui-widgets --example button_demo
```

Because the buffer is bounds-safe and every widget is *total*, a snapshot test
at a tiny or zero-area size proves the no-panic guarantee too.

## 2. Application behaviour (`Harness`)

`Harness` drives a whole `App` over a `TestBackend` with the **same `settle`
core the live loop uses** — same ordering, same command settling, just
synchronous and clock-free.

```rust
use rstui_runtime::Harness;
use rstui_core::event::{Event, KeyEvent, KeyCode};

#[test]
fn counter_increments_and_quits() {
    let mut h = Harness::new(Counter::default(), 40, 1);   // init + frame 0 done

    h.handle(Event::from(KeyEvent::char('+')));
    h.handle(Event::from(KeyEvent::char('+')));
    assert_eq!(h.app().n, 2);
    assert!(h.snapshot().contains("count: 2"));

    h.message(Msg::Quit);                  // inject straight into update
    assert!(!h.is_running());
}
```

- `handle(event)` — the full path: `on_event` → `update` → settle → render.
- `message(msg)` — skip `on_event`, test the reducer directly.
- `resize(w, h)` — resize + deliver `Event::Resize` (test reflow).
- `tick()` — advance time one tick deterministically (test animation).
- `snapshot()` — the rendered screen as a string; assert on it.
- `app()` — the model, for state assertions.

### Testing animation

`tick_rate`/`on_tick` are driven explicitly — no wall clock, so a spinner test
is deterministic:

```rust
let mut h = Harness::new(Spinner::default(), 10, 1);
let f0 = h.snapshot();
h.tick();
assert_ne!(h.snapshot(), f0);   // the frame advanced
```

### Testing effects

Under `Harness` the command executor is **inline**: `Cmd::perform` runs now and
`Cmd::tick` delays collapse to zero. So a background-load + retry flow is
asserted with no threads and no clock — see the `background_load` runtime
example, which is the same app under `Harness`, `run`, and `run_threaded`.

## 3. End-to-end via VHS (the real binary)

Layers 1–2 test the reducer and the projection. The VHS e2e layer tests the
*actual crossterm binary* — real escape sequences, real terminal sizing — by
driving the kitchen sink with scripted keystrokes and diffing its captured
output against a committed golden file.

```sh
cargo xtask record e2e            # drive the real binaries, capture .txt
cargo xtask record e2e --check    # re-capture and assert the .expect markers
```

This complements, not replaces, the deterministic tests: they prove the
logic; VHS proves the *real terminal* wiring (crossterm key/modifier
translation, the panic-safe lifecycle, sizing). The committed real-terminal
gates (`vhs/e2e/*.tape` + `.expect`):

| Tape | Drives | Proves end to end |
|------|--------|-------------------|
| `kitchen-sink-smoke` | the `rstui-kitchen-sink` binary | boots, key routing, chrome renders |
| `text-input` | the `text_input_e2e` fixture | Left/Right/Backspace/Delete + `Ctrl+A`/`Ctrl+E` reach a `TextEdit` and assemble the exact final value/cursor |
| `data-table` | the `data_table_e2e` fixture | keys drive sort → in-cell edit → commit → filter through `DataTableState` + the reducer `project()` pipeline + a borrowed `TextEdit` write-back to the exact final `STATE` |
| `colour-lab` | the `rstui-kitchen-sink` binary | the Colour Lab paints and arrow keys move the 256-cube cursor |
| `themes` *(generated, per theme)* | the `rstui-kitchen-sink` binary under `RSTUI_THEME=<name>` | every gpui-component theme boots and the whole 27-screen app is walked under it (`cargo xtask record themes --check`) |

### The deterministic E2E suites (layer 2, in the `test` gate)

These run with no TTY and gate every push via `cargo xtask ci`:

| Suite | What it proves |
|-------|----------------|
| `rstui-crossterm` `event.rs` matrix | every special key × every modeled modifier (Home/End/arrows/Delete + Ctrl/Alt/Shift) round-trips, incl. press/repeat/release |
| `rstui-smoke/tests/text_input_e2e.rs` | the full key set routes through `Harness` *and* the real `run` loop into `TextEdit`/`TextArea`, asserting model + caret cell + focus colour |
| `rstui-smoke/tests/render_e2e.rs` | every `Color` (incl. `Indexed`/`Rgb`) and all 9 `Modifier` flags survive the text▸line▸span cascade onto the exact `Cell` |
| `rstui-kitchen-sink/src/lib.rs` | cached panels match a fresh terminal and cursor across ticks, input, focus and theme changes |
| [Gallery allocation test](component-performance.md#composed-screens) | 27 screens, nine overlays, text selection and search input at 400×120 |
| `rstui-kitchen-sink/tests/render_e2e.rs` | the palette opens all 27 screens and their cells carry the theme |
| `rstui-runtime/tests/runtime_e2e.rs` | resize reflow, focus routing, paste, window focus through the production loop |

See [Recording](recording.md) for the tape format and
[Kitchen sink](kitchen-sink.md) for the multi-resolution captures.

## Data and allocation regression checks

```sh
cargo test -p rstui-data --all-features
cargo test -p rstui --all-features --examples
cargo xtask bench --check-allocations
python3 scripts/check-inbox.py --sqlite
```

The data tests use local storage and a temporary HTTP loopback server.
`--check-allocations` runs two app benchmarks and both component profiles.
The [app benchmark](../crates/rstui/benches/apps.rs) checks inline command
chains, warmed 400×120 navigation and history scrolling, borrowed JSON Lines
records, SQLite transactions and tail reads, and preallocated feed updates.
It also folds and reorders the [grouped table](building-apps.md#group-and-save-a-table),
pins and resizes columns, sorts and recomputes group statistics. The
[review benchmark](git-review.md#large-patches) pages through a long patch
in both layouts. Both count the Rust global allocator. SQLite also manages
native memory. The
[inbox PTY test](../scripts/check-inbox.py) replays terminal controls,
checks the screen after restarts, verifies saved column settings and
tests immediate quit during writes.
With `--sqlite` it also checks changing channels and paging in the history app.
[Component probes](component-performance.md) count allocations inside
individual render calls and complete draws. They also require every
widget to run on a 400×120 buffer with the shared cache enabled and
disabled. Use `python3 scripts/components/run.py --check --check-frames`
to test both allocation and frame time for each fixture.
Run time-sensitive benchmarks
separately from compilation, recording and the test suite.

For terminal output changes, run
`python3 scripts/bench-pty.py --runs 1 --size 400x120 --verify-screen`.
It compares plain and optimized ANSI streams across 1,101 frames per
workload. Include `--size 80x24` to check the compact layout too.

## Input latency and drag correctness

On a quiet machine, start with a single 400×120 replay. The following
command drags a channel across a busy chat view, checks the visible
positions and final pin, and measures each report up to its handler.

```sh
python3 scripts/bench-input.py --inbox --drag-hz 1000 --count 2000 \
  --check-allocations --p99-update-ms 1 --summary --csv target/chat-drag.csv
```

Run the broader suite for changes to input, rendering or scheduling.
These commands use real pseudo-terminals. They check a 1 ms event p99,
the screen contents and heap counters. Scheduling delays, system load
and terminal backpressure affect elapsed time.

```sh
cargo xtask bench --check-input
cargo xtask bench --check-input --output-thread
cargo xtask bench --check-input --output-thread --coalesce-output
```

The last variant includes a keyboard shortcut between two drags while
output is stalled. See [input traces](benchmarking.md#compare-input-traces)
for the per-action CSVs and [late reports](benchmarking.md#inspect-every-input-over-1-ms)
for individual inputs over budget. An input can finish updating the app
before its frame reaches the terminal. The separate PTY timings end when
the reader has the bytes that produce the matching screen.

The [CI workflow](../.github/workflows/ci.yml) checks functional
behavior and allocations in shorter replays. Run these timing checks
locally to compare changes on the same hardware.

For a deterministic test of input priority, run
`cargo test --release -p rstui --features async --test pointer_cost`.
The first replay keeps an inbox and a pointer ready together.
The [second](benchmarking.md#input-after-an-idle-wait) wakes a sleeping
UI with a drag and 64 messages at the same time. Both measure enqueue
through handler completion and redraw, check the order of events and
require zero heap operations after warmup.

## What runs in CI

The fast loop (`cargo xtask ci`) runs five gates fail-fast: `fmt`,
`lint-names`, `clippy`, `doc`, `test`. Layers 1 and 2 above are ordinary
`#[test]`s caught by the `test` gate. Every example is compiled by
`--all-targets` under the `clippy` gate, and the `gallery`/`kitchen_sink`
tests assert their snapshots. The VHS e2e layer is opt-in (it needs the VHS
toolchain) and documented in [Recording](recording.md); it is not part of the
five-gate fast loop. See [`docs/development.md`](development.md).

## The rule of thumb

| You want to verify… | Use |
|---------------------|-----|
| a widget renders a layout correctly | `TestBackend` snapshot (layer 1) |
| a widget never panics on degenerate input | `TestBackend` at 0×0 / 1×1 (layer 1) |
| a key produces the right state change | `Harness::handle` + `app()` (layer 2) |
| reducer logic in isolation | `Harness::message` (layer 2) |
| animation advances | `Harness::tick` (layer 2) |
| an async/background effect resolves | `Harness` (inline executor) (layer 2) |
| the real terminal wiring still works | `cargo xtask record --check` (layer 3) |
