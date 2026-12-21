# Runtime

`rstui-runtime` is the Elm-style application model: a trait-based `App`, a
side-effect `Cmd` returned from `update`, a deterministic `Harness` for
tests, and the live `run` loop they **share**. The headless harness is not a
copy of the loop — it is the loop with a `TestBackend` swapped in.

The [application facade](building-apps.md) provides `rstui::run(app)`,
which installs a synchronous render cache and the pooled full-screen
driver. This entry point is distinct from the low-level, inline
`rstui_runtime::run(app, backend, events)`.

## Record terminal output without a TTY

For an in-memory ANSI recording use
`CrosstermBackend::new(Vec::new()).with_fixed_size(Size::new(400, 120))`.
The runtime can query the size on a headless runner. Leave the size unset
for a live terminal so resize events use its current dimensions.

## The `App` contract

```rust
trait App {
    type Message;

    fn init(&mut self) -> Cmd<Self::Message> { Cmd::none() }
    fn on_event(&self, event: Event) -> Option<Self::Message> { None }
    fn tick_rate(&self) -> Option<Duration> { None }
    fn on_tick(&self) -> Option<Self::Message> { None }

    fn update(&mut self, message: Self::Message) -> Cmd<Self::Message>;  // required
    fn view(&self, frame: &mut Frame<'_>);                               // required
}
```

| Seam | `self` | Responsibility |
|------|--------|----------------|
| `init` | `&mut` | One-shot startup work, as a `Cmd` (load data, arm a tick). Runs before the first frame. |
| `on_event` | `&self` | Map an input `Event` to an optional message. Reads state to decide *meaning*; never mutates. |
| `tick_rate` | `&self` | The animation cadence as a pure function of state — `Some(dur)` to wake periodically, `None` to block purely on input. |
| `on_tick` | `&self` | Map the *passage of time* to a message. The temporal dual of `on_event`. |
| `update` | `&mut` | **The only place state changes.** Fold one message in, return a `Cmd`. |
| `view` | `&self` | Pure projection of state into the `Frame`. The frame starts blank every time. |

The split is the whole point: `on_event`/`on_tick`/`view` are read-only, so
they can never desync from `update`. See
[ADR 0006](adr/0006-runtime-tick-and-loop-model.md).

## `Cmd`: describing effects

A `Cmd` is an ordered *description* of side effects `update` hands back to the
runtime — not code that runs inline. Composition is concatenation; order is
always preserved.

```rust
Cmd::none()                              // state changed, nothing else to do
Cmd::quit()                              // stop after the current command settles
Cmd::message(m)                          // feed m straight back into update
Cmd::perform(|| -> M { ... })            // run work, feed its message back
Cmd::tick(delay, || -> M { ... })        // one-shot timer
Cmd::every(period, || -> M { ... })      // wall-clock-aligned repeat
Cmd::batch([cmd, cmd, ...])              // concatenate, order preserved
cmd.len() / cmd.is_empty()
```

Where the work runs is the *executor's* choice, and it is the only thing that
varies between test and production ([ADR 0008](adr/0008-async-command-executor.md)):

| Loop | Executor | `perform`/`tick` behaviour |
|------|----------|----------------------------|
| `Harness`, `run` | inline | runs *now*, timer delay collapses to zero — deterministic |
| `run_threaded` | thread-per-command | off the render loop; timers actually wait |
| `run_pooled` | bounded worker pool | like threaded, hard concurrency cap |
| `run_async` *(feature `async`)* | tokio | `spawn_blocking` + `tokio::time` |

The reducer is **identical** in every case. Only IO multiplexing changes.

### Command settling

After every input the runtime processes commands to a fixed point: a
`Cmd::perform` message re-enters `update`, whose returned command is processed
too, breadth-first and in order, until no work remains. `Cmd::quit` stops the
program; further input is ignored. A pathological app that emits messages
without end is bounded by a command budget (default 1024) and panics rather
than hanging. This `settle` core is shared verbatim by the `Harness` and every
`run*` loop — that shared core is *why* the harness is an exact stand-in.

## The live `run` loop

```rust
fn run        <A,B,S>(app, backend, &mut events) -> Result<A, RunError<…>>
fn run_threaded<A,B,S>(app, backend, &mut events) -> Result<A, RunError<…>>
fn run_pooled  <A,B,S>(app, backend, &mut events, workers: NonZeroUsize) -> …
#[cfg(feature="async")]
async fn run_async<A,B,S>(app, backend, &mut events) -> …   // AsyncEventSource

enum RunError<R, I> { Backend(R), Input(I) }
```

Flow: `init` → settle → render the first frame → block on
`poll_event(None)` (or `poll_event(Some(until_next_tick))` if the app
declares a tick rate) → input through `on_event`→`update`, a tick through
`on_tick`→`update` → settle → repaint (a no-op diff if nothing changed). A
`Cmd::quit` stops the loop; so does end-of-input *when the app is not
ticking* (a ticking app is in animation mode — a bounded `None` is a tick,
not the end).

`run` and `run_threaded`/`run_pooled` are generic over **any** `Backend` +
`EventSource`, so the same app runs on crossterm, on a channel, or on a test
double with no code change.

### Frame budget and cadence (1,000 fps)

The runtime is event-driven. Set `App::tick_rate` while an animation is
active and return `None` to stop it. For a 1,000 fps animation, request the
1 ms frame budget and use `on_tick` to emit an update message.

```rust
fn tick_rate(&self) -> Option<std::time::Duration> {
    Some(rstui_runtime::FRAME_BUDGET)
}
```

The synchronous loop checks the clock between events and stops draining a
burst after 500 µs or 1,024 events including the first. This leaves time for rendering
and output. Worker results normally get the same budget. Immediately
after an input paint, the next turn processes at most 64 replies or
125 µs of replies, whichever comes first. This lets a second key or
drag report through promptly. With no further input, the normal
budget resumes on the following turn. Command checks run at most
1 ms apart subject to the cost of rendering and handling each message.

`rstui::run` and `rstui::run_with` start up to four workers on demand.
Choose a different limit with `rstui::run_pooled(app, options, workers)`
or `rstui_crossterm::run_app_pooled`. The event loop holds delayed jobs in
one deadline queue. With no results pending, it waits for input or the
next scheduled deadline. Delayed jobs are dropped on exit. Jobs already
submitted drain in the background. Wait for critical saves before quitting.
A panic from a worker is propagated when the owning loop reads the result.

The worker limit bounds concurrency. Use a [bounded feed](building-apps.md#stream-large-collections)
for high-rate producers so the command queue stays small. Commands must be
able to finish without waiting for a job later in the same queue. The
thread-per-command `run_threaded` entry point continues polling at 1 ms.

Small timer overruns shorten the next wait. A stall that misses a full
period coalesces missed ticks. Changing the requested period resets the
deadline. OS scheduling, slow reducers, a cold document parse and terminal
I/O can all reduce the delivered rate. Use the [frame benchmarks](benchmarking.md#frame-budgets)
to measure rendering cost and terminal throughput separately.

### Wake an idle app with new messages

With the `async` feature, a producer can wake the app immediately when
a record arrives. This is useful for a socket, a database subscription
or a log reader. Keep a single `MessageInbox<AppMessage>` in the UI task.
Give each producer a clone of its sender. Set capacity to bound the number
of messages that can wait. The ring reserves all slots up front.

```rust
use rstui_runtime::{App, AsyncEventSource, MessageInbox, run_async_with_inbox};
use rstui_core::Backend;
use std::num::NonZeroUsize;

async fn listen<A, B, S>(app: A, backend: B, events: &mut S, first: A::Message)
    -> Result<A, rstui_runtime::RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: AsyncEventSource,
{
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::new(512).unwrap());
    // In an application, move tx into the task reading the stream.
    tx.send(first).await.expect("the UI still owns the receiver");
    drop(tx);
    run_async_with_inbox(app, backend, events, &mut inbox).await
}
```

- `send(value).await` waits for a slot. A producer that must retain the
  message on cancellation should keep a copy or use `try_send`. The
  nonwaiting call returns `TrySendError::Full(value)` on backpressure.
  Closed queues return the value to the producer.
- The reducer receives every accepted value in insertion order. Each
  batch draws once. Multiple producers can interleave. Use sequence IDs
  to restore ordering across independent connections if the protocol
  needs it.
- Dropping the last sender lets the UI finish the backlog and continue
  handling input. To close a screen after its last record, send an
  explicit completion message and return `Cmd::quit()` in the reducer.
- Quitting leaves any later messages in the borrowed inbox. After the
  driver returns, call `inbox.close()` before draining to release waiting
  producers, or drop the inbox to discard the backlog. Persist changes
  that must survive process exit with the [offline queue](building-apps.md#save-and-replay-offline-edits).
- `run_async_with_inbox_and_observer` reports `FrameCause::Messages(n)`.
  See the [delivery and shutdown tests](../crates/rstui-runtime/tests/inbox.rs)
  and the [simultaneous input test](../crates/rstui-runtime/src/run/observation.rs).

Use `MessageSender::try_send_batch` when a read yields several messages
at once. It reserves one slot per element, appends the entire array in
order and wakes the receiver once if the queue was empty. The reducer
still receives each message individually. A full or disconnected queue
returns the whole array. A group larger than the queue's capacity will
never fit. Split it into smaller groups or use `send` for each element.
This example falls back to waiting for individual slots.

```rust
use rstui_runtime::MessageSender;
use std::sync::mpsc::TrySendError;

async fn deliver(tx: &MessageSender<u64>, ready: [u64; 16]) -> bool {
    match tx.try_send_batch(ready) {
        Ok(()) => true,
        Err(TrySendError::Disconnected(_)) => false,
        Err(TrySendError::Full(items)) => {
            for item in items {
                if tx.send(item).await.is_err() {
                    return false;
                }
            }
            true
        }
    }
}
```

A fallback can interleave with other producers. Use the returned
array to retry the whole group if contiguous delivery is required.
[Campfire](kitchen-sink.md#chat) groups only posts already due.
It sends the remaining posts immediately, even if there are fewer
than 16.

### Overlap input with terminal output

By default the application thread writes each update to the terminal.
On Unix with a terminal on stdout, set `RSTUI_OUTPUT_THREAD=1` to
let a separate worker finish the previous write while the application
handles another event. For example, try it with two live rooms.

```sh
RSTUI_OUTPUT_THREAD=1 cargo run --release -p rstui-kitchen-sink --features async --example chat -- --inbox
```

Use this when profiling shows that previous writes delay input.
It adds a thread and a handoff per batch.
The default queue allows one frame in flight. The shell reserves
two 128 KiB byte buffers at startup. A larger frame can grow either
buffer. To absorb a short pause during a drag, also set
`RSTUI_OUTPUT_FRAMES` to a value from 1 to 32. Out-of-range or
invalid values use one frame. Each additional slot reserves another
128 KiB. A deeper queue can leave the display further behind the
model. Use the [slow reader replay](benchmarking.md#continued-motion-while-the-terminal-is-blocked)
to choose the smallest depth that handles your bursts.

When the queue fills, the next submission waits for a free slot.
All diffs reach the writer in order. A sustained slow reader can
still stall the app. The shell waits for terminal setup, drains
restoration on exit and propagates a late device error if the
application loop otherwise succeeded.

The same mechanism is available as
[`rstui::terminal::OutputThread`](../crates/rstui-crossterm/src/output.rs)
over your own `Write + Send + 'static` destination. Use `new` for one
slot or `with_frames` to specify the limit. A flush submits a
batch to this queue. Use `drain` to wait for the physical writer and
`finish` to join the worker and recover the writer.
[Observer measurements](#observe-input-worker-results-and-ticks) through
the backend flush end at submission when this option is active. Use
the [overlapping input test](benchmarking.md#input-while-the-terminal-is-blocked)
to measure arrival at a PTY under backpressure.

If the slow reader delays drags, try one slot with motion coalescing.

```sh
RSTUI_OUTPUT_THREAD=1 RSTUI_OUTPUT_COALESCE=1 cargo run --release \
  -p rstui-kitchen-sink --example chat
```

When keyboard or mouse input requires a paint
and no slot is free, the runtime continues handling input. It paints
the latest state once the writer can accept it. This keeps the next
[grab](benchmarking.md#picking-up-another-room-immediately-after-a-drop)
responsive while a drop is pending, even if you [switch channels
between drags](benchmarking.md#switching-channels-between-drags).
All input reaches the app in order. The
synchronous loop waits in interruptible 100 µs input polls. Tokio waits
on the input source and the writer's wakeup together. The 1,024-event
limit still applies. After 50 ms the next report ends the extended
batch, so a stalled device can still block the next flush. The normal
500 µs budget applies when output is ready. As with any coalesced
paint, app logic should tolerate several updates between calls to
`view`.

With coalescing enabled, a full queue also holds back new command,
inbox and timer batches. The async runtime leaves messages in their
queues and waits for either input or a writer wakeup. The synchronous
loop keeps the command polling interval and checks an expired timer
in 100 µs input waits. A due tick can still run as part of an input
batch. This avoids entering a blocking background flush just before
the press. Background work resumes when the writer accepts another
frame. A blocked writer can therefore delay command completion and
fill a bounded inbox. Check [live delivery during a stalled write](benchmarking.md#live-delivery-during-a-stalled-write)
to measure that tradeoff.

The Tokio loop registers a writer wakeup only when a timer, a queued
message or a command reply is ready. An empty inbox continues to wake
on its next message. Waiting for room never frees an inbox slot.
Checking a Tokio command channel can consume a reply, so the driver
keeps space for one message at the front of that queue. An intervening
input event can cancel the wait without discarding or reordering the
reply. See [writer wakeups](benchmarking.md#writer-wakeups-during-a-drag)
for the CPU and latency measurements.

Use [per-report timing](benchmarking.md#finishing-the-drop-during-the-pause)
to check the end of the drag handler independently of the wait before
painting. For a custom writer, borrow `OutputThread::backend()` for the
runtime and call `finish()` afterwards. Direct writes are still the
default and avoid cross-thread wakeups.

### Observe input, worker results and ticks

When terminal input and background work are ready together at startup
or [after an idle wait](benchmarking.md#input-after-an-idle-wait),
the async loop handles input first. This lets a new drag update the
cursor before painting an arriving message burst. While both stay
ready, the loop alternates input with one background batch. Command
results, inbox messages and ticks rotate on background turns. No turn
waits for a quota to fill.

A background turn waiting only on the writer keeps its place if
input and writer space become available together. Input can still
run while the writer remains blocked with coalescing enabled.

Input and background batches normally stop at 1,024 items or 500 µs.
The turn immediately after a painted input uses the shorter 64-item,
125 µs limit for worker replies and inbox messages. This keeps the
queue responsive during sustained motion. It also means processing
fewer data items per paint while dragging. Individual reducers still
run to completion. A slow reducer or blocked backend can exceed these
budgets. See the [loaded input replay](benchmarking.md#queued-input-under-load).

Use `run_with_observer`, `run_threaded_with_observer`,
`run_pooled_with_observer` or `run_async_with_observer` in
`rstui_runtime`. The final argument is a mutable observer. The callback
runs after each batch, including a skipped repaint or a final command
that quits. The first paint during initialization precedes observation.

```rust
use rstui_runtime::{FrameCause, FrameMetrics, FrameObserver};

#[derive(Default)]
struct Counts {
    replies: u64,
    paints: u64,
}

impl FrameObserver for Counts {
    fn on_frame(&mut self, m: &FrameMetrics) {
        self.paints += u64::from(m.produced);
    }

    fn on_batch(&mut self, cause: FrameCause, m: &FrameMetrics) {
        if let FrameCause::Commands(n) = cause {
            self.replies += u64::from(n);
        }
        self.on_frame(m);
    }
}
```

In the observer, use `m.input_to_update()` to see how long the state
for a repaint took to become ready. Use `m.input_to_frame()` for the
time through the corresponding backend flush. Both return `None` for
skipped paints, worker batches and standalone ticks. An input burst
counts once. Its clock starts when the runtime receives the first
decoded event. Immediate commands and any due tick folded into this
batch count toward update time. Terminal size checks, layout, drawing,
diffing and output count toward the final flush time.

For a precise end to input processing, implement
[`FrameObserver::on_input_batch`](../crates/rstui-runtime/src/run.rs).
Its `received` argument is the monotonic start. Add `handled` for the
instant the last event and its immediate commands finished. The gap
between `handled` and `m.logic` includes the final empty poll and any
due tick. This uses the runtime's existing coalescing clock. The hook
receives the batch after the draw and forwards to `on_batch` by default.
A custom implementation takes over just the input callbacks.

To separate a drag from the release in the same batch, use
[per-kind input history](devtools.md#inspect-individual-input-reports).
An observer that wraps the DevTools adapter should forward
`on_input_start` immediately before dispatch, `on_input_kind` after
each update and `on_input_batch` when the batch ends. Keep the first
two callbacks short. They run on the input path, before painting.

The [SDK](../crates/rstui/src/lib.rs) provides `rstui::run_with_observer`.
It uses the same caches and four-worker pool as `rstui::run`. Use
`rstui_crossterm::run_app_pooled_with_observer` for custom terminal
options or a different worker limit.

With `async`, call `rstui::run_async_with_observer` or
`rstui::run_async_with_inbox_and_observer` with the observer as
the final argument. The SDK keeps the normal rendering cache in both
paths. The corresponding `rstui_crossterm::run_app_async_with_observer`
and `run_app_async_with_inbox_and_observer` functions take lifecycle
options after the app. All callbacks run inline on the UI task.

The async loop pins one optional timer in its own future. A rate change
replaces it in place. When another source wins, the timer keeps its
deadline. On a Unix TTY, a worker waits for readiness and resize
signals while the UI thread decodes input. Pending reads survive ticks
and worker completions. Buffered reports drain immediately. On macOS,
raw-mode Tokio apps use kqueue to wake the UI task. After a check
finds no input, a background update can reuse the pending read.
A paste larger than the input buffer continues across reads without
waiting for another keystroke. Set
`RSTUI_KQUEUE_INPUT=0` to select the portable Unix driver. See
[terminal readiness](adr/0011-async-event-loop.md#terminal-readiness)
for the portable fallback and cancellation behavior.
See [input timing](devtools.md#match-state-changes-to-external-input)
for first-use costs.

On Unix the prepared source owns raw terminal input for the session.
Avoid simultaneous reads and other terminal queries that consume replies.
Set `RSTUI_CROSSTERM_INPUT=1` before launching to use crossterm's parser
instead. For a fragmented link, [adjust the Escape delay](benchmarking.md#split-mouse-reports).
Keys, drags and focus changes fit in the prepared buffer. Paste events
own their strings, so a paste can allocate.

The [Events tab](devtools.md#explore-a-long-history) shows p50 and p99
through the handlers, paint readiness and flush. A custom wrapper around
`DevToolsAdapter` should forward `on_input_batch` to keep all three
measurements. To include input transport and decoding, run the
[interactive PTY checks](benchmarking.md#input-to-matching-screen-update).
Neither timer measures when a physical display lights up.

Implement just `on_frame` when the cause does not matter. Overriding
`on_batch` takes over delivery. It receives a count without retaining
payloads. Only input sets `events_coalesced` and `input_latency`. A skipped
paint has zero view and flush time. Idle waits are excluded from totals.
An observer can borrow a local meter. When spawning the async loop on
a multi-threaded runtime, use a Send observer.

## The `Harness`: deterministic, TTY-free

```rust
Harness::new(app, width, height)              // runs init, settles, renders frame 0
        .with_command_budget(n)
harness.handle(event)                          // on_event → update → settle → render
harness.message(msg)                           // straight into update (skip on_event)
harness.resize(w, h)                           // + delivers Event::Resize
harness.tick()                                 // on_tick → update → settle → render
harness.app() -> &A        harness.is_running() -> bool
harness.backend() -> &TestBackend
harness.snapshot() -> String                   // the screen as a string — assert this
```

No threads, no wall clock, no terminal. `harness.tick()` advances time
explicitly, so animation is deterministic. This is the backbone of
[Testing](testing.md).

### Compare a widget with a reference

```sh
cargo run --release -p rstui --example replay_list -- 62020 50000
```

The [example](../crates/rstui/examples/replay_list.rs) takes a seed and a
step count. It scrolls a measured list, resizes through empty and narrow
screens, changes row heights, reverses order, pins rows and selects items.
A separate renderer walks the raw heights. After every frame it compares
every visible cell and hit target, including the margin. Run the same
command to replay the same choices.

Use [`rstui::runtime::differential`](../crates/rstui-runtime/src/differential.rs)
to add a regression test. Create two fresh harnesses per replay. Stub
external commands because the harness runs commands for **both** apps and
reruns them while reducing a failure.

```rust
use rstui::runtime::differential::{Step, minimize, replay, sample};

let inputs = [Step::key(KeyCode::Down), Step::resize(80, 25), Step::Tick];
let trace: Vec<_> = sample(42, &inputs).take(200).cloned().collect();
let check = |steps: &[Step]| {
    let mut old = Harness::new(Reference::new(), 100, 32);
    let mut new = Harness::new(Optimized::new(), 100, 32);
    replay(&mut old, &mut new, steps)
};
if let Err(failure) = check(&trace) {
    let small = minimize(&trace[..failure.after], |steps| {
        check(steps).is_err_and(|err| err.difference == failure.difference)
    });
    panic!("{failure}, replay {small:?}");
}
```

`after` is a count of inputs. Zero identifies a difference at startup.
Checks cover exit state, size, symbols, colors, modifiers and the visible
cursor. `Step::resize` resizes the backend and sends the event.
`replay_with` accepts your own operations and checks. For example, inject
a late page reply with `harness.message` and compare the current row ID.
`compare_hits` reports the first disagreement in reading order.

Keep the reduced sequence in a regression test. `minimize` removes chunks
and tries individual deletions until no one input can be removed. It
allocates temporary vectors and assumes deterministic results. Screen and
hit comparisons borrow existing buffers. [The allocation test](../scripts/components/replay.rs)
checks keyboard events, focus and ticks at 400×120. Pasted strings, resized
surfaces, changing app state and individual commands can allocate.

## crossterm: the live terminal

The full-screen shell enables single-line scroll regions for recognized
Unix terminals. To also move a single pane independently on compatible
terminals, see [column margins](benchmarking.md#scrolling-inside-one-pane).
The builder requires both settings for pane moves. Custom writers default
to plain diffs.

`rstui-crossterm` is the only crate with an external dependency
([ADR 0001](adr/0001-terminal-backend-strategy.md)). It provides the four
seams the live loop needs and one call that composes them.

```rust
struct CrosstermBackend<W: Write>;             // Backend over any io::Write
CrosstermBackend::new(stdout) / .writer() / .writer_mut()
    .with_scroll_regions(bool) / .with_column_margins(bool)

struct CrosstermEventSource;                   // EventSource over poll/read
CrosstermEventSource::new()

struct LifecycleOptions { raw_mode, alternate_screen, mouse,
                          bracketed_paste, focus_events }
struct TerminalGuard<B: Backend>;              // panic-safe RAII; restores on drop
TerminalGuard::with_options(backend, opts)

fn from_crossterm(ev) -> Option<rstui_core::event::Event>   // event translation

fn run_app<A: App>(app: A) -> Result<(), CrosstermRunError>
```

`run_app` is the canonical wiring: it owns the alternate screen, raw mode,
mouse/paste/focus capture, the live loop, and a panic hook that restores the
terminal *before* the panic prints. From `main` it is one line:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    run_app(MyApp::default())?;
    Ok(())
}
```

`TerminalGuard` restores *exactly* the modes it enabled, even while unwinding
from a panic — so a crash never leaves a wrecked terminal.

## Example index

`crates/rstui-runtime/examples/` — each teaches one part of the contract:

| Example | Teaches | Run |
|---------|---------|-----|
| `counter` | the whole contract end to end; `Harness` drives it deterministically | `cargo run -p rstui-runtime --example counter` |
| `spinner` | the tick seam (`tick_rate`/`on_tick`); `Harness::tick()` advances time | `cargo run -p rstui-runtime --example spinner` |
| `app_shell` | full-screen layout, focus ring traversal, resize reflow, mouse hit-test, paste, OS focus | `cargo run -p rstui-runtime --example app_shell` |
| `external_input` | `run` with a non-crossterm `ChannelEventSource` fed by a thread | `cargo run -p rstui-runtime --example external_input` |
| `background_load` | `Cmd::perform` + `Cmd::tick` retry; same reducer, inline vs threaded | `cargo run -p rstui-runtime --example background_load` |

`crates/rstui-crossterm/examples/` — the same apps, live on a real TTY:

| Example | Teaches | Run |
|---------|---------|-----|
| `run_app` | one call from `main` to a live terminal | `cargo run -p rstui-crossterm --example run_app` |
| `fullscreen_shell` | the `app_shell` reducer, unchanged, on a real TTY | `cargo run -p rstui-crossterm --example fullscreen_shell` |

The proof rstui keeps making: the same `App`, same reducer, runs headless in a
deterministic test and live on a terminal with **no changes**.
