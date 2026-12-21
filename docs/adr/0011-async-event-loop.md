# ADR 0011: Async event loop (`tokio::select!`)

- **Status:** Accepted
- **Date:** 2026-05-17
- **Deciders:** rstui maintainers
- **Supersedes:** [ADR 0009](0009-optional-async-runtime-policy.md)

## Context

[ADR 0009](0009-optional-async-runtime-policy.md) added a feature-gated
`run_async` that was, deliberately, only a *command executor* change:
the event loop stayed synchronous (`run_core` blocking on
`EventSource::poll_event(timeout)`), tokio merely ran command closures
on `spawn_blocking`. ADR 0009 explicitly *deferred* the async event
loop and recorded it as a separate, unscheduled decision (echoing
[ADR 0001](0001-terminal-backend-strategy.md)).

A maintainer has now explicitly directed that rstui have the **best
architecture for a fast TUI**, and specifically that the async event
loop be built. This ADR makes that decision and supersedes ADR 0009.

The cost of the sync loop for a "fast TUI" is concrete and measurable:
`run_threaded`/`run_pooled`/`run_async` (0009) all wake on
`COMMAND_POLL_INTERVAL` (~16 ms) to drain off-loop command results,
because a blocking `poll_event` cannot also await a channel. That is
up-to-16 ms added latency on every async command/result and a steady
~60 Hz wakeup even when the UI is idle. A true async loop that
`select!`s input, results, and ticks reacts to whichever is ready
*immediately* and is genuinely idle (zero wakeups) when nothing is
happening.

The hard constraint is unchanged from ADR 0008/0009: **one reducer**
(`settle`), one `App` contract, and a deterministic headless `Harness`
— none of which may regress.

## Decision drivers

1. **Latency / idle cost** — eliminate the poll-interval; idle = no
   wakeups (the "fast TUI" requirement).
2. **One reducer, zero drift** — `settle`/`step`/`App`/`Harness`
   unchanged; the async loop is *another driver* over the same reducer,
   exactly as `run_threaded` is to `run`.
3. **Determinism preserved** — the sync `Harness` still deterministically
   tests app logic (it drives the same `settle`); the async loop's own
   plumbing must be testable with **no real clock**.
4. **Dependency discipline (carried from ADR 0009)** — tokio stays
   optional, off by default, minimal-feature, documented; the default
   build and every sync entry point stay tokio-free.
5. **No two confusing async entry points** — pre-1.0, feature-gated, no
   external users: redefine, do not accumulate.

## Decision

**Build the async event loop and make it the meaning of the `async`
feature**, superseding ADR 0009's sync-loop `run_async`:

- Add `AsyncEventSource` — the async dual of `EventSource`:
  `async fn next_event(&mut self) -> Result<Option<Event>, Self::Error>`
  (native async-fn-in-trait; Rust 1.85). One unambiguous meaning per
  outcome — `Ok(None)` is *only* permanent end-of-input — because ticks
  are a separate `select!` arm, not a poll-timeout overload. It must be
  cancel-safe (a `select!` drops the losing future).
- Redefine `run_async` as an `async fn` that `tokio::select!`s, `biased`
  with a rotating first choice (input → results → ticks) over the
  `AsyncEventSource`, a `tokio::sync::mpsc` of command results fed by a
  new `TokioCommandExecutor`, and a pinned `tokio::time::Sleep` armed when
  `tick_rate()` is `Some`. Small overruns retain the original phase.
  Missed periods coalesce and reset the next deadline. The timer
  stays in the driver future across cancelled polls and rate changes. Every arm calls the **same sync**
  `step`/`settle`/`render` — no `await` in the reducer path.
- Remove the ADR 0009 sync-loop `run_async` and its `spawn_blocking`-
  over-`std::mpsc` executor (pre-1.0, feature-gated, unused externally):
  one async entry point, one clear meaning.
- The **policy half of ADR 0009 is carried forward unchanged**: tokio is
  `optional`, off by default, `default-features = false`, minimal
  features (`rt`, `sync`, `time`, `macros`, `test-util`), justified and
  documented; `run`/`run_threaded`/`run_pooled`/`Harness`/the default
  build are tokio-free and untouched.
- `rstui_crossterm::run_app` stays synchronous. Applications that enable
  `async` can await `run_app_async` inside a Tokio runtime they own.

Still **deliberately not** done (recorded so it is decided, not "TBD"):
a futures-valued `Cmd::perform_future` (the cross-executor
determinism problem ADR 0009 §Option D records; the `Send + 'static`
seam keeps it non-breaking later). The async loop does not require it.

## Evidence

- **`crates/rstui-runtime/src/run.rs`** — `settle`/`step` already take a
  `&mut dyn CommandExecutor`; the async loop reuses them verbatim, and
  `TokioCommandExecutor` is just another `CommandExecutor` impl (no
  `settle` change), confirming ADR 0008's "same seam, new impl".
- **crossterm `EventStream`** (feature `event-stream`) is a plain
  `futures::Stream<Item = io::Result<Event>>`, executor-agnostic — it
  drops cleanly into `AsyncEventSource` via the existing, tested
  `from_crossterm` map, with no change to the deterministic event
  vocabulary.
- **tokio** uses a biased `select!` with rotating priority. A cancelled
  `mpsc::Receiver::recv` leaves its item in the channel. A cancelled
  poll borrows the pinned timer without dropping it. The `start_paused` virtual
  time makes the loop deterministically testable with no wall clock —
  the async analogue of the sync `Harness` guarantee.
- **`crates/xtask/src/ci.rs`** — the gate runs `--all-features`, so the
  gated async loop is fmt/clippy(`-D`)/rustdoc(`-D`)/test enforced on
  every merge; the default (no `async`) build never compiles tokio.
- **ADR 0009** itself recorded the sync-loop step as interim and
  pre-1.0; superseding it now (no external users) is the documented
  ADR convention, not churn.

## Consequences

**Positive**

- No poll-interval latency; the loop is idle (zero wakeups) when
  nothing happens — the fast-TUI win, on the framework's primary hot
  path (input).
- The reducer is untouched: `run`/`run_threaded`/`run_pooled`/the async
  loop all fold messages through the *same* `settle`, so the headless
  `Harness` stays the exact deterministic test of app logic. Only
  IO/effect multiplexing is async.
- One async entry point with one meaning; the tokio dependency is now
  justified by a genuine architectural benefit, not a managed pool.
- Determinism intact end-to-end: app logic via `Harness`; async-loop
  plumbing via `#[tokio::test(start_paused = true)]` (no real clock).

**Negative / accepted**

- `run_async` is now `async fn` and must be awaited inside a tokio
  runtime (the caller's, or a future `run_app_async`). Accepted: that
  is inherent to an async loop and is exactly the opt-in boundary.
- ADR 0009's sync-loop `run_async` is removed (a breaking change *only*
  under the off-by-default `async` feature, pre-1.0, no external users).
  Accepted and recorded here.
- `AsyncEventSource::next_event` must be cancel-safe. Documented on the
  trait; channel/stream-backed sources (the only realistic ones)
  satisfy it.

**Neutral / deferred**

- `Cmd::perform_future`: still deferred (ADR 0009 §Option D rationale);
  non-breaking later via the same seam.

## Terminal readiness

On a Unix terminal connected to stdin, a dedicated worker waits for
readable input or a resize. The portable Unix driver uses
`rustix::event::poll`. The worker
never consumes terminal bytes. The foreground task drains the input
buffer and decodes each event in order. This avoids sending a new job down a
thread channel for each wait, including lazy channel allocations that
could otherwise occur on the very first gesture.

The worker enters its wait loop before the first frame. A pending
select arm stores a waker in the source and updates it if a different
task resumes the read. A notification remains ready until consumed,
even when a timer or message wins the current turn. The wake socket
also receives SIGWINCH through `signal-hook`. In the portable driver,
when a timer or inbox wakes the UI first, the foreground reader updates
its waker and makes one nonblocking probe. A successful read leaves the
descriptor worker armed while the UI drains pending input. The worker
can signal readiness or closure during that drain. The reader handles
that notification after the last buffered event. Dropping the source
unregisters the notification, interrupts the wait and joins the worker.

Raw macOS terminals use a [kqueue worker](../../crates/rstui-crossterm/src/event_source_async/edge.rs)
by default. It stays armed between reports, avoiding a round trip to
rearm the descriptor after every successful read. The foreground task
registers its waker **before** checking the input level. Bytes that
arrived before registration remain readable and later edges wake the
task. After an empty level check, a message or timer wake can reuse the
pending read. The task replaces its waker and checks a flag that the
worker sets before waking it. This avoids a system call on every
background message batch. Closure and expired deadlines still trigger
a probe.

A cancelled input future leaves the bytes and readiness with the reader.
If the decoder consumes part of a paste or control sequence, the reader
requests another poll until it finds an event or an empty descriptor.
This matters when one write crosses the 4 KiB read boundary. All the
remaining bytes can be readable without a second edge.
A control wake changes the wait when a lone Escape needs a deadline
and interrupts an idle worker on shutdown. On hangup, the reader drains
the last bytes, including events spanning multiple reads.

Use `RSTUI_KQUEUE_INPUT=0` to select the portable Unix worker on macOS.
The same fallback runs when kqueue setup fails or the raw reader is
disabled.

Redirected Unix stdin, systems without this watcher and failures to
initialize it use crossterm's `EventStream`. A subscription survives
cancelled polls so a timer need not contend with its active reader.
Both paths translate through `from_crossterm` and share the runtime's
ordering and fairness budgets.

## Raw input on Unix

The prepared sync source and the async source share a
[decoder](../../crates/rstui-crossterm/src/unix_input/decode.rs)
on a raw terminal connected to stdin. Direct reads avoid creating a
temporary I/O error for every unmodified function or navigation key.
On macOS, opening and closing DevTools with legacy F12 each triggered
three allocations and three frees in the previous parser. A prepared
reader handles both without heap activity.

Only the foreground reader owns input. It waits for readiness before
reading, leaves terminal status flags untouched and retains partial
UTF-8 and control sequences between polls. A 4 KiB buffer holds many
reports. A separate limit of 256 bytes bounds a control header. Oversized
headers are skipped through their final byte. A bracketed paste owns
its text and can grow beyond the input buffer. Pending text is omitted
from debugging output. The decoder follows the
[Xterm mouse formats](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h2-Mouse-Tracking)
and the modeled keys and actions of the
[Kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/).
It emits the same event vocabulary for `from_crossterm`.

A lone Escape can begin a mouse report or cancel a drag. The reader
holds just that ambiguous prefix for up to 500 µs by default. A complete
report has no added delay. A timed caller can return before this window
expires, including with a zero timeout. Pending bytes and the deadline
survive a cancelled read. If another task wakes the UI and it finds the
prefix before the worker does, a control notification interrupts the
indefinite wait. The next wait includes the deadline. Before reporting
Escape the reader checks once more for a readable continuation.

macOS rounds a positive poll timeout up to whole milliseconds. The
driver uses the existing `mio` dependency directly for kqueue precision
on short waits. A level check covers unread data across edge-triggered
wakes. Failure to initialize the timer falls back to ordinary polling.
Resizes use a nonblocking self-pipe registered for SIGWINCH and a fresh
window-size query. Shutdown unregisters the signal and joins the worker.

Use `RSTUI_ESC_DELAY_US` to change the ambiguity window or
`RSTUI_CROSSTERM_INPUT=1` to use crossterm's input parser for a session.
See the [split input replay](../benchmarking.md#split-mouse-reports).
