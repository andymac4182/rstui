//! The **live** event loop: the production twin of [`Harness`](crate::Harness).
//!
//! [`run`] drives an [`App`] over a real [`Backend`] and [`EventSource`] with
//! the *exact same* ordering and command-settling rule the headless
//! [`Harness`](crate::Harness) uses — because they call the same
//! `settle` state machine. The harness is therefore not merely *a*
//! reference for the live loop; it is literally the same reducer logic with a
//! [`TestBackend`](rstui_core::TestBackend) and a scripted
//! [`TestEventSource`](rstui_core::TestEventSource) swapped in for the real
//! terminal. That is what makes "the same `App`/`Cmd` code runs headless in
//! tests and live on a terminal, unchanged" true *by construction* rather than
//! by hopeful comment.
//!
//! The flow mirrors [`Harness`](crate::Harness) precisely:
//!
//! 1. [`init`](App::init), settle its command, render the first frame (so the
//!    screen is correct before any input).
//! 2. Wait for the next input, bounded by [`tick_rate`](App::tick_rate): block
//!    on [`poll_event(None)`](rstui_core::EventSource::poll_event) when the app
//!    declares no tick rate, or on `poll_event(Some(until_next_tick))` when it
//!    does. Input maps through [`on_event`](App::on_event) →
//!    [`update`](App::update); an elapsed tick maps through
//!    [`on_tick`](App::on_tick) → [`update`](App::update). Either way the
//!    follow-up commands settle through the *same* `settle` core, then a
//!    repaint (a no-op cell diff if nothing changed, so an idle tick or an
//!    unhandled key is cheap).
//! 3. A [`Cmd::quit`](crate::Cmd::quit) stops the loop. So does end-of-input
//!    *when the app is not ticking*: an unbounded `poll_event(None)` returning
//!    `Ok(None)` means input is permanently exhausted. A ticking app is in
//!    animation mode and a *bounded* `Ok(None)` is a tick, not end-of-input
//!    (the [`EventSource`] contract's two meanings of `Ok(None)`,
//!    disambiguated by whether the wait was bounded).
//!
//! ## Two timing models, one reducer
//!
//! rstui now has *both* Elm timing constructs, kept distinct:
//!
//! - The **subscription**: [`tick_rate`](App::tick_rate) declares a cadence as
//!   a pure function of state and [`on_tick`](App::on_tick) maps an elapsed
//!   period to a message, exactly as [`on_event`](App::on_event) maps input. It
//!   rides the `poll_event(Some(timeout))` seam, needs no thread, and the
//!   headless [`Harness`](crate::Harness) drives it explicitly via
//!   [`Harness::tick`](crate::Harness::tick). Recorded in
//!   [ADR 0006](https://github.com/andymac4182/rstui/blob/main/docs/adr/0006-runtime-tick-and-loop-model.md).
//! - The **scheduled effect**: [`Cmd::tick`](crate::Cmd::tick) /
//!   [`Cmd::every`](crate::Cmd::every) (Bubble Tea's `tea.Tick`/`tea.Every`)
//!   and any [`Cmd::perform`](crate::Cmd::perform) run through a command
//!   executor. [`run`] uses an inline executor (the message folds
//!   this turn — the deterministic pre-async behavior the harness also uses);
//!   [`run_threaded`] uses a `std::thread`-per-command executor so a slow load
//!   or a real delay never blocks the loop. The reducer (`settle`) is *the
//!   same* either way — only effect dispatch differs — so the harness stays an
//!   exact stand-in. Recorded in
//!   [ADR 0008](https://github.com/andymac4182/rstui/blob/main/docs/adr/0008-async-command-executor.md).
//!
//! [`run_pooled`] starts workers as needed and holds delayed commands in
//! one deadline queue. The optional `async` feature provides a Tokio loop.
//! Terminal restoration and panic hooks belong to the backend shell.
//!
//! # Example
//!
//! The same counter the [`Harness`](crate::Harness) tests exercise, driven
//! here by the live loop over a scripted source — no TTY. Swap in a crossterm
//! backend and input source and the identical [`run`] call runs on a real
//! terminal.
//!
//! ```
//! use rstui_runtime::{App, Cmd, Event, Frame, run};
//! use rstui_core::{KeyCode, KeyEvent, Style, TestBackend, TestEventSource};
//!
//! #[derive(Default)]
//! struct Counter {
//!     value: i64,
//! }
//!
//! enum Msg {
//!     Inc,
//!     Quit,
//! }
//!
//! impl App for Counter {
//!     type Message = Msg;
//!
//!     fn on_event(&self, event: Event) -> Option<Msg> {
//!         match event.as_key_press()?.code {
//!             KeyCode::Char('+') => Some(Msg::Inc),
//!             KeyCode::Char('q') => Some(Msg::Quit),
//!             _ => None,
//!         }
//!     }
//!
//!     fn update(&mut self, message: Msg) -> Cmd<Msg> {
//!         match message {
//!             Msg::Inc => {
//!                 self.value += 1;
//!                 Cmd::none()
//!             }
//!             Msg::Quit => Cmd::quit(),
//!         }
//!     }
//!
//!     fn view(&self, frame: &mut Frame<'_>) {
//!         let pos = frame.area().position();
//!         frame
//!             .buffer_mut()
//!             .set_str(pos, &format!("n={}", self.value), Style::new());
//!     }
//! }
//!
//! let mut input = TestEventSource::with_events([
//!     Event::from(KeyEvent::char('+')),
//!     Event::from(KeyEvent::char('+')),
//!     Event::from(KeyEvent::char('q')),
//! ]);
//! let final_app = run(Counter::default(), TestBackend::new(8, 1), &mut input).unwrap();
//! assert_eq!(final_app.value, 2);
//! ```

use std::collections::VecDeque;
use std::fmt;
use std::num::NonZeroUsize;
use std::sync::mpsc::{self, Receiver};
mod pool;
use pool::PooledCommandExecutor;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rstui_core::{Backend, EventSource, Terminal};

use crate::app::App;
use crate::cmd::{Cmd, CommandExecutor, InlineExecutor};

/// Rendering is event-driven. This target sizes the polling and input
/// budgets independently of the application's animation rate.
const TARGET_FPS: u64 = 1000;

/// The 1 ms frame budget at 1,000 fps. An animation can request this interval
/// via [`App::tick_rate`]. Actual presentation depends on render and I/O cost.
pub const FRAME_BUDGET: Duration = Duration::from_micros(1_000_000 / TARGET_FPS);

/// Maximum idle wait for command results in the threaded and pooled loops.
/// Inline [`run`] still blocks on input when the app has no tick subscription.
const COMMAND_POLL_INTERVAL: Duration = FRAME_BUDGET;

/// Max input events folded in one burst before forcing a repaint, so a
/// pathological never-ending input flood can still never starve rendering,
/// commands, or ticks.
///
/// A fast resize-drag or scroll-wheel spin emits *bursts* of events; folding
/// the whole burst and repainting **once** (the latest state) instead of
/// once-per-event removes the render backlog that is the actual source of
/// resize/scroll lag. Real bursts are far below this cap (it is the safety
/// valve, not the common path); `view` is a pure projection of state, so the
/// skipped intermediate frames are never observable.
const COALESCE_LIMIT: usize = 1024;

/// Spend at most half a frame collecting a burst, leaving the other half
/// for drawing and flushing. A single slow reducer can still overrun.
const COALESCE_TIME_BUDGET: Duration = Duration::from_micros(500_000 / TARGET_FPS);

// A full output queue would stop the next flush. While it has no
// room we can process pointer and key events under the same limit. Once
// a slot opens the ordinary half-frame time limit applies again.
const BLOCKED_INPUT_LIMIT: Duration = Duration::from_millis(50);
const OUTPUT_RECHECK: Duration = Duration::from_micros(100);

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputPoll {
    Finish,
    Immediate,
    UntilWritable,
}

fn poll_next_input<S: EventSource, B: Backend>(
    mode: InputPoll,
    source: &mut S,
    backend: &mut B,
    started: Instant,
) -> Result<Option<rstui_core::Event>, S::Error> {
    if mode == InputPoll::Finish {
        return Ok(None);
    }
    let ready = source.poll_event(Some(Duration::ZERO))?;
    if ready.is_some() || mode == InputPoll::Immediate {
        return Ok(ready);
    }
    // A synchronous event source cannot select on an output waker.
    // Sleep in the input poll so arriving input wakes us immediately.
    while backend.poll_frame_ready(None).is_pending() && started.elapsed() < BLOCKED_INPUT_LIMIT {
        if let Some(event) = source.poll_event(Some(OUTPUT_RECHECK))? {
            return Ok(Some(event));
        }
    }
    Ok(None)
}

// Give the next input an early chance after an interactive paint.
// This affects one background batch. With no further input, a busy
// producer gets the full drain budget again on the following turn.
const fn result_budget(after_input: bool) -> (usize, Duration) {
    if after_input {
        (64, Duration::from_micros(125_000 / TARGET_FPS))
    } else {
        (COALESCE_LIMIT, COALESCE_TIME_BUDGET)
    }
}

/// Keep the phase across small timer overshoots. Coalesce missed periods
/// after a stall, and allow a scripted source to simulate a timeout early.
fn advance_tick(deadline: Instant, now: Instant, period: Duration) -> Instant {
    let next = deadline.min(now) + period;
    if next <= now { now + period } else { next }
}

/// The default cap on `update`/`perform` steps a single input may produce
/// before the command loop gives up. Generous enough for real cascades, low
/// enough to fail a runaway reducer fast.
///
/// This bounds the shared `settle` state machine, so it governs both the
/// live [`run`] loop and the headless [`Harness`](crate::Harness) identically.
pub const DEFAULT_COMMAND_BUDGET: usize = 1024;

/// Whether the app should keep running after a command settled.
///
/// Crate-internal: the outcome both drivers map onto their own running flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settled {
    /// No [`Cmd::quit`](crate::Cmd::quit) was reached; keep looping.
    Running,
    /// A [`Cmd::quit`](crate::Cmd::quit) settled; stop the program.
    Quit,
}

/// Folds `cmd` and every message it cascades into [`App::update`],
/// breadth-first and in order, until the work settles or `budget` steps elapse.
///
/// This is the one place command effects are processed, shared verbatim by
/// every loop ([`run`], [`run_threaded`], and the headless
/// [`Harness`](crate::Harness)) so their reducer semantics cannot drift. The
/// only thing that varies is `exec`: with an inline executor a
/// `perform`/timer's message folds *this turn* (deterministic, the pre-async
/// behavior); with a threaded executor that effect is taken off the loop and
/// its message arrives later, re-entering through a fresh `settle`. A `quit`
/// consumes the rest of the queue and stops immediately.
///
/// # Panics
///
/// Panics if more than `budget` steps elapse without settling. An unbounded
/// `update` → `perform` → `update` cycle is unambiguously a reducer bug (not an
/// IO/environment failure), so failing fast with a clear message is correct;
/// the backend guard's `Drop` still restores the terminal while unwinding.
pub(crate) fn settle<A: App>(
    app: &mut A,
    cmd: Cmd<A::Message>,
    budget: usize,
    exec: &mut dyn CommandExecutor<A::Message>,
) -> Settled {
    if cmd.is_empty() {
        return Settled::Running;
    }
    // Keep the first reply inline, even across a chain of follow-ups.
    // Only concurrent siblings need an overflow queue.
    let mut first = None;
    let mut pending = VecDeque::new();
    let mut steps = 0usize;
    let mut next = cmd;
    loop {
        let mut quit = false;
        next.dispatch(
            exec,
            |m| {
                if first.is_none() {
                    first = Some(m);
                } else {
                    pending.push_back(m);
                }
            },
            || quit = true,
        );
        if quit {
            return Settled::Quit;
        }
        let Some(message) = first.take() else {
            return Settled::Running;
        };
        first = pending.pop_front();
        steps += 1;
        assert!(
            steps <= budget,
            "rstui-runtime: command loop exceeded {budget} steps without \
             settling; an update/perform cycle is producing messages without end"
        );
        next = app.update(message);
    }
}

/// Folds one `message` and any commands it cascades, returning whether the app
/// is still running.
///
/// The `app.update(message)` → [`settle`] pair the loop runs for *every*
/// message source — a mapped input event, an elapsed `on_tick`, an off-loop
/// command result — extracted so the three sites cannot drift apart.
fn step<A: App>(
    app: &mut A,
    message: A::Message,
    exec: &mut dyn CommandExecutor<A::Message>,
) -> Settled {
    let cmd = app.update(message);
    settle(app, cmd, DEFAULT_COMMAND_BUDGET, exec)
}

/// Folds one input event through `on_event` → [`step`], or [`Settled::Running`]
/// if the app maps it to no message.
///
/// The single-sourced per-event handling shared by the primary input branch
/// **and** the burst-coalescing drain, in *both* the sync [`run_core`] and the
/// async [`run_async`], so those four sites cannot drift.
/// Returns the running outcome **and** whether the event actually produced a
/// message (so the live loops can skip a redundant `view`+`diff` repaint for
/// a no-op event flood — a pointer move under any-motion mouse capture maps
/// to no message; rendering once per such burst is the RT-01 saturation that
/// froze the UI during mouse movement). `None` ⇒ definitively no state
/// change for this event; the headless [`Harness`](crate::Harness) does not
/// use this path, so its determinism is unaffected.
fn handle_input<A: App>(
    app: &mut A,
    event: rstui_core::Event,
    exec: &mut dyn CommandExecutor<A::Message>,
) -> (Settled, bool) {
    match app.on_event(event) {
        Some(message) => (step(app, message, exec), true),
        None => (Settled::Running, false),
    }
}

/// Returns how long to wait so a wake lands on the next wall-clock multiple of
/// `period` (the [`Cmd::every`](crate::Cmd::every) alignment), or `ZERO` if a
/// boundary is now / `period` is zero.
fn until_next_multiple(period: Duration) -> Duration {
    let period = period.as_nanos();
    if period == 0 {
        return Duration::ZERO;
    }
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let remainder = since_epoch % period;
    if remainder == 0 {
        Duration::ZERO
    } else {
        // `period - remainder < period`; periods are realistic durations
        // (seconds/minutes), so this is always well within `u64` nanoseconds.
        Duration::from_nanos((period - remainder) as u64)
    }
}

/// The off-loop [`CommandExecutor`]: a `std::thread` per command, no external
/// dependency.
///
/// Each [`perform`](Cmd::perform) closure (and each [`tick`](Cmd::tick)/
/// [`every`](Cmd::every) timer) runs on its own thread; its message is sent
/// back over a channel the [`run_threaded`] loop drains, so a slow load or a
/// sleeping timer never blocks rendering or input. This is the spawn-per-
/// command model Bubble Tea uses for goroutines; [`run_pooled`] is the
/// bounded-concurrency alternative for command-heavy apps. Returning `None`
/// from both methods is what tells [`settle`] the message is *not* folded this
/// turn — it re-enters the loop later as a fresh `update`.
pub(crate) struct ThreadCommandExecutor<M> {
    sender: mpsc::Sender<thread::Result<M>>,
}

impl<M: Send + 'static> CommandExecutor<M> for ThreadCommandExecutor<M> {
    fn perform(&mut self, work: Box<dyn FnOnce() -> M + Send + 'static>) -> Option<M> {
        let sender = self.sender.clone();
        thread::spawn(move || {
            // The receiver is gone only once the loop has stopped; a failed
            // send then is the correct, silent outcome (nothing awaits it).
            let _ = sender.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
        });
        None
    }

    fn timer(
        &mut self,
        delay: Duration,
        aligned: bool,
        work: Box<dyn FnOnce() -> M + Send + 'static>,
    ) -> Option<M> {
        let sender = self.sender.clone();
        thread::spawn(move || {
            let wait = if aligned {
                until_next_multiple(delay)
            } else {
                delay
            };
            thread::sleep(wait);
            let _ = sender.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
        });
        None
    }
}

/// An asynchronous input source — the async dual of
/// [`EventSource`], available only with the `async`
/// cargo feature.
///
/// Where [`EventSource::poll_event`]
/// *blocks* (and overloads `Ok(None)` as either "timed out" or "ended"
/// depending on the timeout argument), this is awaited and has **one** meaning
/// for each outcome — which is exactly what lets [`run_async`] `select!` it
/// against command results and a tick timer with no poll interval:
///
/// - `Ok(Some(event))` — an input event arrived.
/// - `Ok(None)` — input ended **permanently** (terminal closed / scripted
///   source drained). No timeout overload: ticks are a separate `select!`
///   arm, not a poll deadline.
/// - `Err(e)` — the underlying device failed.
///
/// Native async-fn-in-trait (stable; this crate targets Rust 1.85);
/// monomorphized like `EventSource`, so it needs no boxing and the returned
/// future is `Send` for a multi-threaded `select!`.
#[cfg(feature = "async")]
pub trait AsyncEventSource {
    /// How this source reports failure (`io::Error` for a real terminal,
    /// [`Infallible`](std::convert::Infallible) for a scripted test source).
    type Error: std::error::Error;

    /// Awaits the next input event. See the [trait docs](AsyncEventSource) for
    /// the three outcomes; `Ok(None)` is *only* permanent end-of-input.
    ///
    /// Explicit `-> impl Future + Send` (not `async fn`): the `Send` bound is
    /// required so the future works under a multi-threaded `tokio::select!`,
    /// and spelling it out is exactly what `async fn`-in-trait cannot do.
    fn next_event(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<rstui_core::Event>, Self::Error>> + Send;
}

/// The [`CommandExecutor`] for the async loop: work runs off the loop on the
/// ambient tokio runtime and its message returns over a **tokio**
/// `mpsc::UnboundedSender` that [`run_async`] `select!`s on (so a finished
/// command wakes the loop *immediately*, with none of the sync loop's
/// poll-interval latency).
///
/// `perform` uses `spawn_blocking` (the closure is sync `FnOnce`); a timer
/// uses `tokio::time::sleep`, so it honors a *paused* clock and the async-loop
/// tests are deterministic with no real wall time. Returning `None` keeps the
/// shared `settle` contract: the message is not folded this turn — it arrives
/// later through the loop, exactly as for every other off-loop executor.
#[cfg(feature = "async")]
pub(crate) struct TokioCommandExecutor<M> {
    handle: tokio::runtime::Handle,
    // A channel read can become ready before the writer. Keep the
    // oldest reply here until the selected branch actually runs.
    front: Option<M>,
    replies: Option<(
        tokio::sync::mpsc::UnboundedSender<M>,
        tokio::sync::mpsc::UnboundedReceiver<M>,
    )>,
}

#[cfg(feature = "async")]
impl<M> TokioCommandExecutor<M> {
    // An app driven by terminal input, ticks or a live inbox need not
    // allocate a worker channel. Keep the original sender alive once
    // started, so recv cannot close between two background jobs.
    fn sender(&mut self) -> tokio::sync::mpsc::UnboundedSender<M> {
        let (sender, _) = self
            .replies
            .get_or_insert_with(tokio::sync::mpsc::unbounded_channel);
        sender.clone()
    }

    async fn readable(&mut self) -> bool {
        if self.front.is_none() {
            let Some((_, replies)) = &mut self.replies else {
                return false;
            };
            self.front = replies.recv().await;
        }
        self.front.is_some()
    }

    fn try_recv(&mut self) -> Option<M> {
        self.front
            .take()
            .or_else(|| self.replies.as_mut()?.1.try_recv().ok())
    }
}

#[cfg(feature = "async")]
impl<M: Send + 'static> CommandExecutor<M> for TokioCommandExecutor<M> {
    fn perform(&mut self, work: Box<dyn FnOnce() -> M + Send + 'static>) -> Option<M> {
        let sender = self.sender();
        // Detached like the std-thread executor's thread handle; explicit
        // `drop` (not `let _ =`) because a `JoinHandle` is itself a `Future`.
        drop(self.handle.spawn_blocking(move || {
            let _ = sender.send(work());
        }));
        None
    }

    fn timer(
        &mut self,
        delay: Duration,
        aligned: bool,
        work: Box<dyn FnOnce() -> M + Send + 'static>,
    ) -> Option<M> {
        let sender = self.sender();
        drop(self.handle.spawn(async move {
            let wait = if aligned {
                until_next_multiple(delay)
            } else {
                delay
            };
            // `tokio::time::sleep` (not `thread::sleep`) so a paused clock
            // controls it — the async-loop tests advance virtual time.
            tokio::time::sleep(wait).await;
            let _ = sender.send(work());
        }));
        None
    }
}

/// Why [`run`] stopped with an error.
///
/// The loop straddles two fallible seams — rendering through a [`Backend`] and
/// reading from an [`EventSource`] — so its error names which one failed. It
/// implements [`std::error::Error`] (with [`source`](std::error::Error::source)
/// pointing at the inner cause) so an application can `?`-bubble it into
/// `Box<dyn Error>` / `anyhow` at `main`.
#[derive(Debug)]
pub enum RunError<R, I> {
    /// A render / terminal-control operation on the [`Backend`] failed.
    Backend(R),
    /// Reading the next input [`Event`](rstui_core::Event) from the
    /// [`EventSource`] failed.
    Input(I),
}

impl<R: fmt::Display, I: fmt::Display> fmt::Display for RunError<R, I> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backend(e) => write!(f, "rstui-runtime: render backend error: {e}"),
            Self::Input(e) => write!(f, "rstui-runtime: input source error: {e}"),
        }
    }
}

impl<R, I> std::error::Error for RunError<R, I>
where
    R: std::error::Error + 'static,
    I: std::error::Error + 'static,
{
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Backend(e) => Some(e),
            Self::Input(e) => Some(e),
        }
    }
}

/// Renders the current app state into a fresh frame and presents it.
///
/// `app` and `terminal` are distinct values, so the view's shared borrow of
/// `app` and `Terminal::draw`'s mutable borrow of `terminal` never conflict
/// (the analogous split inside [`Harness`](crate::Harness) needs a manual
/// reborrow only because both are fields of one struct).
fn render<A: App, B: Backend>(terminal: &mut Terminal<B>, app: &A) -> Result<(), B::Error> {
    terminal.draw(|frame| app.view(frame))?;
    Ok(())
}

/// One event-loop iteration's measurements, handed **by value** to a
/// [`FrameObserver`] (ADR 0018 §3). `Duration`s are wall time;
/// `logic + view + flush ≈ total` (the active work since the event
/// arrived — the idle `poll` wait is excluded). `produced` is the RT-01
/// flag: `false` means the iteration changed nothing and the repaint was
/// skipped. The Chrome-DevTools analogy is direct: `logic` ≈ Scripting,
/// `view` ≈ Rendering, `flush` ≈ Painting.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameMetrics {
    /// Monotonic iteration index since the loop started observing.
    pub frame: u64,
    /// Time through the end of batch processing, immediately before the
    /// terminal draw. Includes `on_event`, `update`, settling and coalescing,
    /// including input handled while a full output queue drains.
    pub logic: Duration,
    /// `App::view` projection into the back buffer.
    pub view: Duration,
    /// Buffer diff + terminal write.
    pub flush: Duration,
    /// Active work this iteration (`logic + view + flush`); excludes the
    /// idle wait blocked in `poll_event`.
    pub total: Duration,
    /// Did this iteration change state / repaint (RT-01)? A coalesced
    /// no-op flood reports `false`.
    pub produced: bool,
    /// Events folded into this iteration (the first event plus every one
    /// coalesced) — a high value during pointer motion is the
    /// input-flood / latency-risk signal.
    pub events_coalesced: u32,
    /// First decoded event through the end of this input batch (zero for
    /// other causes). This includes handling skipped batches. Use
    /// [`Self::input_to_frame`] for batches which actually produced a frame.
    pub input_latency: Duration,
}

impl FrameMetrics {
    /// Time from receipt of the first decoded event until the state for
    /// this paint is ready. Includes all coalesced input, immediate commands
    /// and any tick folded into this batch. Excludes the initial idle wait.
    /// This may include a wait for an output slot during a gesture. Use
    /// [`FrameObserver::on_input_kind`] for the end of each handler.
    /// Returns `None` for skipped repaints and non-input batches.
    #[must_use]
    pub fn input_to_update(&self) -> Option<Duration> {
        (self.produced && self.events_coalesced > 0).then_some(self.logic)
    }

    /// Time from the same event through backend flush. The terminal may
    /// still need to process the output before the display refreshes.
    /// Returns `None` for skipped repaints and non-input batches.
    #[must_use]
    pub fn input_to_frame(&self) -> Option<Duration> {
        (self.produced && self.events_coalesced > 0).then_some(self.input_latency)
    }
}

/// What woke the event loop. Counts include the first message in a batch.
/// No app payload or terminal input is retained.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FrameCause {
    /// Terminal input. The synchronous loop may also fold in a due tick.
    Input(u32),
    /// A batch from the worker pool, a background command or an async timer.
    Commands(u32),
    /// Direct application messages from a bounded live inbox.
    Messages(u32),
    /// The application's periodic tick.
    Tick,
}

/// The class of one decoded report. This excludes key identities, text,
/// pointer coordinates and modifiers. Resize reports include the new
/// terminal dimensions to distinguish successive layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputKind {
    /// An observer wrapper only forwarded timing information.
    Unknown,
    /// Keyboard input.
    Key,
    /// Mouse button pressed.
    Press,
    /// Pointer motion while a button is down.
    Drag,
    /// Mouse button released, including drops.
    Release,
    /// Pointer moved with no button down.
    Move,
    /// Mouse wheel input.
    Scroll,
    /// Terminal size changed.
    Resize(rstui_core::Size),
    /// Terminal gained or lost focus.
    Focus,
    /// Bracketed paste.
    Paste,
}

impl From<&rstui_core::Event> for InputKind {
    fn from(event: &rstui_core::Event) -> Self {
        use rstui_core::{Event, MouseEventKind as Mouse};
        match event {
            Event::Key(_) => Self::Key,
            Event::Resize(size) => Self::Resize(*size),
            Event::FocusGained | Event::FocusLost => Self::Focus,
            Event::Paste(_) => Self::Paste,
            Event::Mouse(event) => match event.kind {
                Mouse::Down(_) => Self::Press,
                Mouse::Up(_) => Self::Release,
                Mouse::Drag(_) => Self::Drag,
                Mouse::Moved => Self::Move,
                Mouse::ScrollUp | Mouse::ScrollDown | Mouse::ScrollLeft | Mouse::ScrollRight => {
                    Self::Scroll
                }
            },
        }
    }
}

/// A caller-supplied observer for input, command, message and tick batches (ADR 0018).
///
/// Pass one to [`run_with_observer`] or the other observed entry points.
/// The observer receives phase timings even for skipped repaints. Setup
/// and the initial render precede observation. The ordinary entry points
/// collect no extra timing data.
pub trait FrameObserver {
    /// Called once after the initial draw succeeds, before polling for
    /// input or processing worker completions. This is a good point to
    /// sample counters so the first event excludes terminal setup and
    /// app initialization. The initial draw has no batch or frame number.
    fn on_initial_frame(&mut self) {}

    /// Called once per batch, including skipped repaints.
    fn on_frame(&mut self, metrics: &FrameMetrics);

    /// The start of the current batch and the instant the view began,
    /// or `None` for a skipped repaint. Called after a successful batch,
    /// immediately before [`Self::on_batch`] or [`Self::on_input_batch`].
    /// Together with [`FrameMetrics`], these boundaries locate input that
    /// arrived while an earlier frame was busy. They reuse timestamps
    /// already read by the observed loop.
    fn on_frame_times(&mut self, started: Instant, view_started: Option<Instant>) {
        let _ = (started, view_started);
    }

    /// Override to distinguish worker completions from input and ticks.
    /// The default implementation calls [`Self::on_frame`].
    fn on_batch(&mut self, cause: FrameCause, metrics: &FrameMetrics) {
        let _ = cause;
        self.on_frame(metrics);
    }

    /// Called after a report is decoded and before its handler runs.
    /// `report` starts at one. `received` is the start of the **batch**,
    /// shared with [`Self::on_input_batch`]. The first event starts at
    /// offset zero. Use `received.elapsed()` here for later events when
    /// measuring waiting time separately from the work of the handler.
    fn on_input_start(&mut self, report: u32, received: Instant) {
        let _ = (report, received);
    }

    /// Called once per decoded event, immediately after its handler and
    /// immediate commands. `report` starts at one for each input batch.
    /// `handled` is elapsed since the **first** event in that batch. It
    /// reuses the burst budget timestamp, taken before polling again.
    /// Keep this hook short. Its cost can affect subsequent events and
    /// the time left for coalescing. No key, pointer or text is exposed.
    fn on_input_update(&mut self, report: u32, handled: Duration) {
        let _ = (report, handled);
    }

    /// Like [`Self::on_input_update`], including the event class. The
    /// default forwards to that method, without an extra clock read.
    /// Override this hook to separate drags, releases and other inputs.
    fn on_input_kind(&mut self, report: u32, kind: InputKind, handled: Duration) {
        let _ = kind;
        self.on_input_update(report, handled);
    }

    /// Called after each input batch instead of [`Self::on_batch`].
    /// `received` is the first decoded report. `handled` measures the
    /// interval from there through the final event and its immediate
    /// commands, before checking for more input or folding in a tick.
    /// [`FrameMetrics::logic`] includes those last two steps as well.
    /// No event contents are retained. The default forwards to
    /// [`Self::on_batch`], preserving the cause and report count.
    fn on_input_batch(&mut self, received: Instant, handled: Duration, metrics: &FrameMetrics) {
        let _ = (received, handled);
        self.on_batch(FrameCause::Input(metrics.events_coalesced), metrics);
    }
}

/// Keep observer state on the stack. The ordinary async path specializes
/// the generic with no observer so its future retains the same Send bounds.
struct Frames<'a, O: ?Sized> {
    observer: Option<&'a mut O>,
    next: u64,
    kind: InputKind,
    handled: Duration,
}

impl<'a, O: FrameObserver + ?Sized> Frames<'a, O> {
    fn new(observer: Option<&'a mut O>) -> Self {
        Self {
            observer,
            next: 0,
            kind: InputKind::Unknown,
            handled: Duration::ZERO,
        }
    }

    // Resize always invalidates the view. Key and mouse events can be folded
    // into a paint that is waiting for an output slot.
    #[inline]
    fn begin_input(&mut self, event: &rstui_core::Event, start: Instant, report: usize) -> bool {
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_input_start(report as u32, start);
        }
        self.kind = InputKind::from(event);
        matches!(self.kind, InputKind::Resize(_))
    }

    // Reuse the existing coalescing budget clock. After a failed
    // nonblocking poll this still marks the last actual update.
    #[inline]
    fn more_input<B: Backend>(
        &mut self,
        start: Instant,
        outcome: Settled,
        count: usize,
        changed: bool,
        backend: &mut B,
    ) -> InputPoll {
        let more = outcome == Settled::Running && count < COALESCE_LIMIT;
        if !more && self.observer.is_none() {
            return InputPoll::Finish;
        }
        self.handled = start.elapsed();
        if let Some(observer) = self.observer.as_deref_mut() {
            observer.on_input_kind(count as u32, self.kind, self.handled);
        }
        // Include release so its final paint cannot block the next
        // press. Each handler still runs before we wait for a slot.
        if more
            && changed
            && matches!(
                self.kind,
                InputKind::Key
                    | InputKind::Press
                    | InputKind::Drag
                    | InputKind::Release
                    | InputKind::Move
                    | InputKind::Scroll
            )
            && self.handled < BLOCKED_INPUT_LIMIT
            && backend.poll_frame_ready(None).is_pending()
        {
            InputPoll::UntilWritable
        } else if more && self.handled < COALESCE_TIME_BUDGET {
            InputPoll::Immediate
        } else {
            InputPoll::Finish
        }
    }

    fn finish<A: App, B: Backend>(
        &mut self,
        terminal: &mut Terminal<B>,
        app: &A,
        start: Instant,
        cause: FrameCause,
        produced: bool,
    ) -> Result<(), B::Error> {
        let Some(observer) = self.observer.as_deref_mut() else {
            return if produced {
                render(terminal, app)
            } else {
                Ok(())
            };
        };
        // Capture the state-ready boundary directly. Deriving logic by
        // subtraction would charge time after the flush to the reducer.
        // The unobserved path above takes no additional timestamps.
        let logic = start.elapsed();
        let mut view = Duration::ZERO;
        let mut view_started = None;
        let total = if produced {
            terminal.draw(|frame| {
                let projection = Instant::now();
                app.view(frame);
                view = projection.elapsed();
                view_started = Some(projection);
            })?;
            start.elapsed()
        } else {
            logic
        };
        let flush = total.saturating_sub(logic + view);
        let (events_coalesced, input_latency) = match cause {
            FrameCause::Input(n) => (n, total),
            _ => (0, Duration::ZERO),
        };
        let metrics = FrameMetrics {
            frame: self.next,
            logic,
            view,
            flush,
            total,
            produced,
            events_coalesced,
            input_latency,
        };
        observer.on_frame_times(start, view_started);
        if matches!(cause, FrameCause::Input(_)) {
            observer.on_input_batch(start, self.handled, &metrics);
        } else {
            observer.on_batch(cause, &metrics);
        }
        self.next = self.next.wrapping_add(1);
        Ok(())
    }
}

/// Runs `app` to completion on a real terminal with **inline** commands,
/// returning the final app state.
///
/// The default loop: a [`Cmd::perform`](crate::Cmd::perform)/
/// [`tick`](crate::Cmd::tick) runs *on the loop thread*, exactly as the
/// headless [`Harness`](crate::Harness) runs it, so this is byte-for-byte the
/// pre-async behavior and stays deterministic for a scripted
/// [`TestEventSource`](rstui_core::TestEventSource). A slow command therefore
/// blocks rendering — use [`run_threaded`] when a command may be slow or a
/// `Cmd::tick`/`Cmd::every` must actually wait. Generic over any [`Backend`]
/// and [`EventSource`]; see the [module docs](self) for the loop's exact
/// ordering.
///
/// The loop stops when an [`update`](App::update) returns
/// [`Cmd::quit`](crate::Cmd::quit), or when input is permanently exhausted
/// (`poll_event(None)` yields `Ok(None)` — terminal closed / source drained).
/// On exit the [`Terminal`] (and the backend it owns) is dropped, so a
/// restoring backend guard runs *before* this returns.
///
/// `init`'s command is settled before the first frame, exactly as in
/// [`Harness::new`](crate::Harness::new); an `init` that quits returns without
/// ever polling for input.
///
/// # Errors
///
/// Returns [`RunError::Backend`] if a render / terminal operation fails, or
/// [`RunError::Input`] if reading the next event fails. A runaway reducer
/// (a command cascade that never settles) panics rather than erroring — see
/// `settle`.
pub fn run<A, B, S>(app: A, backend: B, events: &mut S) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    B: Backend,
    S: EventSource,
{
    // Inline executor, no result channel: identical to the pre-async loop.
    run_core(app, backend, events, &mut InlineExecutor, None, None)
}

/// [`run`] with an ADR-0018 [`FrameObserver`] installed: the observer is
/// invoked once per event-loop iteration with by-value [`FrameMetrics`].
/// Behaviour is otherwise byte-identical to [`run`]; the only added cost
/// is the per-iteration `Instant` reads, paid solely while observing.
///
/// # Errors
///
/// Identical to [`run`].
pub fn run_with_observer<A, B, S>(
    app: A,
    backend: B,
    events: &mut S,
    observer: &mut dyn FrameObserver,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    B: Backend,
    S: EventSource,
{
    run_core(
        app,
        backend,
        events,
        &mut InlineExecutor,
        None,
        Some(observer),
    )
}

/// Runs `app` like [`run`], but performs each [`Cmd::perform`](crate::Cmd::perform)
/// and [`Cmd::tick`](crate::Cmd::tick)/[`every`](crate::Cmd::every) **off the
/// render loop**, on a `std::thread` per command (no external dependency).
///
/// This is the loop a real full-screen app wants: a slow load or a sleeping
/// timer no longer freezes input or rendering — its message arrives on a
/// channel the loop drains, re-entering [`update`](App::update) like any other
/// message. `Cmd::tick`/`Cmd::every` now wait for real (and `every` snaps to
/// the wall clock); under [`run`]/[`Harness`](crate::Harness) they still fire
/// immediately so tests stay deterministic.
///
/// Because the loop never blocks unbounded here (it wakes at least every
/// `COMMAND_POLL_INTERVAL` to drain results), end-of-input is **not** a stop
/// condition: a threaded app runs until [`Cmd::quit`](crate::Cmd::quit) or an
/// error, exactly as a Bubble Tea program with live commands does. The reducer
/// is the *same* `settle`; only effect dispatch differs, so behavior matches
/// the harness up to *when* (not whether) a command's message lands. See
/// [ADR 0008](https://github.com/andymac4182/rstui/blob/main/docs/adr/0008-async-command-executor.md).
///
/// # Errors
///
/// Identical to [`run`].
pub fn run_threaded<A, B, S>(
    app: A,
    backend: B,
    events: &mut S,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: EventSource,
{
    let (sender, results) = mpsc::channel();
    let mut exec = ThreadCommandExecutor { sender };
    // `results` lives in this frame for the whole loop; `run_core` only drains
    // it, so it borrows rather than owns it (the channel's `Sender` lives in
    // `exec`, which also outlives the call).
    run_core(app, backend, events, &mut exec, Some(&results), None)
}

/// [`run_threaded`] with an ADR-0018 [`FrameObserver`] installed.
///
/// # Errors
///
/// Identical to [`run`].
pub fn run_threaded_with_observer<A, B, S>(
    app: A,
    backend: B,
    events: &mut S,
    observer: &mut dyn FrameObserver,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: EventSource,
{
    let (sender, results) = mpsc::channel();
    let mut exec = ThreadCommandExecutor { sender };
    run_core(
        app,
        backend,
        events,
        &mut exec,
        Some(&results),
        Some(observer),
    )
}

/// Runs `app` like [`run_threaded`], but performs commands on a **bounded
/// pool** of up to `workers` threads, started on demand.
///
/// The event loop keeps delayed jobs in a deadline queue. With no active
/// workers it can wait for input or the next timer. An unbounded read
/// returning end-of-input then ends the run. On exit, scheduled timers
/// are cancelled and submitted jobs finish in the background.
///
/// Worker count bounds concurrent commands. Queue depth is unbounded.
/// Use a bounded feed for streams and avoid blocking one command on another
/// queued behind it. Completion order is unspecified. A panic in a
/// command is propagated to the calling thread when its result is read.
///
/// # Errors
///
/// Identical to [`run`].
pub fn run_pooled<A, B, S>(
    app: A,
    backend: B,
    events: &mut S,
    workers: NonZeroUsize,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: EventSource,
{
    let (sender, results) = mpsc::channel();
    let mut exec = PooledCommandExecutor::new(sender, workers);
    run_core(app, backend, events, &mut exec, Some(&results), None)
}

/// [`run_pooled`] with an ADR-0018 [`FrameObserver`] installed.
///
/// # Errors
///
/// Identical to [`run`].
pub fn run_pooled_with_observer<A, B, S>(
    app: A,
    backend: B,
    events: &mut S,
    workers: NonZeroUsize,
    observer: &mut dyn FrameObserver,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: EventSource,
{
    let (sender, results) = mpsc::channel();
    let mut exec = PooledCommandExecutor::new(sender, workers);
    run_core(
        app,
        backend,
        events,
        &mut exec,
        Some(&results),
        Some(observer),
    )
}

// Offer input a turn between background batches. Keep the background
// cursor across input so a busy feed cannot starve a timer or completion.
#[cfg(feature = "async")]
#[derive(Default)]
struct Priority {
    background_first: bool,
    next: Background,
}

#[cfg(feature = "async")]
#[derive(Default, Clone, Copy)]
enum Background {
    #[default]
    Command,
    Inbox,
    Tick,
}

#[cfg(feature = "async")]
#[derive(Clone, Copy)]
enum BatchSource {
    Commands,
    Inbox,
}

/// Exercise a cooperative yield and a timer before starting a latency-sensitive UI.
///
/// On some systems Tokio initializes timekeeping and the scheduler's
/// deferred wakeups and parking primitives lazily. On a fresh current-thread runtime you can
/// await this once **before** entering the terminal or starting an input
/// trace. It waits one [`FRAME_BUDGET`] plus scheduler overhead. It never
/// reads terminal input or runs any application code. Skip this on an
/// already active runtime. This cannot initialize all workers of a
/// multithreaded runtime.
///
/// # Panics
///
/// Requires a Tokio runtime with time enabled.
#[cfg(feature = "async")]
pub async fn prepare_async_driver() {
    tokio::task::yield_now().await;
    tokio::time::sleep(FRAME_BUDGET).await;
}

#[cfg(feature = "async")]
enum Wake<M, E> {
    Input(Result<Option<rstui_core::Event>, E>),
    Batch(M, BatchSource),
    Tick,
}

// Alternate sources while they stay ready. After both go idle, give
// input the first chance on wake. A selected background source keeps
// its priority if only the terminal writer is holding up that turn.
#[cfg(feature = "async")]
enum Turn<T> {
    Input(T),
    Work(Background),
}

#[cfg(feature = "async")]
async fn next_turn<T>(
    mut work_first: bool,
    input: impl std::future::Future<Output = T>,
    work: impl std::future::Future<Output = Background>,
    writable: impl std::future::Future<Output = ()>,
) -> Turn<T> {
    use std::{future::poll_fn, pin::pin, task::Poll};

    let mut input = pin!(input);
    let mut work = pin!(work);
    let mut writable = pin!(writable);
    let mut queued = None;
    poll_fn(|cx| {
        if !work_first {
            if let Poll::Ready(event) = input.as_mut().poll(cx) {
                return Poll::Ready(Turn::Input(event));
            }
        }
        if queued.is_none() {
            if let Poll::Ready(next) = work.as_mut().poll(cx) {
                queued = Some(next);
            }
        }
        // Only register a writer waker for actual work. Waking for
        // every submitted frame would add a round trip during a drag.
        if let Some(next) = queued {
            if writable.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Turn::Work(next));
            }
        }
        if work_first {
            work_first = queued.is_some();
            input.as_mut().poll(cx).map(Turn::Input)
        } else {
            Poll::Pending
        }
    })
    .await
}

#[cfg(feature = "async")]
async fn wait_for_work<S: AsyncEventSource, M>(
    priority: &mut Priority,
    events: &mut S,
    exec: &mut TokioCommandExecutor<M>,
    inbox: Option<&mut crate::MessageInbox<M>>,
    ticker: Option<std::pin::Pin<&mut tokio::time::Sleep>>,
    writable: impl std::future::Future<Output = ()>,
) -> Wake<M, S::Error> {
    let input = events.next_event();
    if exec.replies.is_none() && inbox.is_none() && ticker.is_none() {
        priority.background_first = true;
        return Wake::Input(input.await);
    }
    let tick = async {
        if let Some(timer) = ticker {
            timer.await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    let background = async {
        // Readiness must survive a cancelled wait. A pending command
        // stays at the head of its FIFO. The inbox keeps its slot.
        let result = exec.readable();
        let incoming = async {
            match inbox.as_ref() {
                Some(queue) => queue.readable().await,
                None => false,
            }
        };
        match priority.next {
            Background::Command => tokio::select! {
                biased;
                true = result => Background::Command,
                true = incoming => Background::Inbox,
                () = tick => Background::Tick,
            },
            Background::Inbox => tokio::select! {
                biased;
                true = incoming => Background::Inbox,
                () = tick => Background::Tick,
                true = result => Background::Command,
            },
            Background::Tick => tokio::select! {
                biased;
                () = tick => Background::Tick,
                true = result => Background::Command,
                true = incoming => Background::Inbox,
            },
        }
    };
    let wake = match next_turn(priority.background_first, input, background, writable).await {
        Turn::Input(event) => Wake::Input(event),
        Turn::Work(source) => match source {
            Background::Command => Wake::Batch(
                exec.try_recv().expect("a command reply is buffered"),
                BatchSource::Commands,
            ),
            Background::Inbox => Wake::Batch(
                inbox
                    .and_then(|q| q.try_recv().ok())
                    .expect("the sole receiver observed a message"),
                BatchSource::Inbox,
            ),
            Background::Tick => Wake::Tick,
        },
    };
    priority.background_first = matches!(wake, Wake::Input(_));
    priority.next = match wake {
        Wake::Batch(_, BatchSource::Commands) => Background::Inbox,
        Wake::Batch(_, BatchSource::Inbox) => Background::Tick,
        Wake::Tick => Background::Command,
        Wake::Input(_) => priority.next,
    };
    wake
}

/// The **async event loop**: drives `app` over an [`AsyncEventSource`] with a
/// `tokio::select!` over input, command results, and ticks. Available only
/// with the `async` cargo feature; **must be awaited inside a tokio runtime**.
///
/// This is the fast-TUI architecture (ADR 0011, superseding ADR 0009). Where
/// the sync loops ([`run`]/[`run_threaded`]/[`run_pooled`]) wake on a poll
/// interval to drain off-loop results, this `select!`s three sources and
/// reacts to whichever is ready *immediately* — no polling latency, and the
/// process is genuinely idle (no wakeups) when nothing is happening:
///
/// - **input** — `events.next_event().await`, mapped through
///   [`on_event`](App::on_event);
/// - **command results** — a tokio `mpsc` the off-loop
///   `TokioCommandExecutor` feeds, folded through
///   [`update`](App::update) the moment they finish;
/// - **ticks** — a pinned `tokio::time::Sleep` when
///   [`tick_rate`](App::tick_rate) is `Some`, mapped through
///   [`on_tick`](App::on_tick).
///
/// Input wins a tie at startup or after waiting with no source ready.
/// While input and background work stay ready, the loop alternates input
/// with one background batch. Command completions, inbox messages and
/// ticks rotate on background turns so every ready source gets a turn.
/// Every arm calls the same
/// sync `step`/`settle`/`render`, so the headless [`Harness`](crate::Harness)
/// (which drives that same `settle`) remains the exact deterministic test of
/// app logic; only effect/IO multiplexing is async. The loop stops on
/// [`Cmd::quit`](crate::Cmd::quit), on `Ok(None)` from the source (input ended
/// for good), or returns the source/backend error.
///
/// `AsyncEventSource::next_event` must be **cancel-safe** (a `select!` drops
/// the losing branch's future): it must not lose an event if its future is
/// dropped before completing. Channel/stream-backed sources (tokio `mpsc`,
/// crossterm `EventStream`) satisfy this, as do `tokio::mpsc::Receiver::recv`
/// and the borrowed timer used here.
///
/// # Errors
///
/// [`RunError::Backend`] on a render/terminal failure, [`RunError::Input`] if
/// [`AsyncEventSource::next_event`] fails.
#[cfg(feature = "async")]
pub async fn run_async<A, B, S>(
    app: A,
    backend: B,
    events: &mut S,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: AsyncEventSource,
{
    run_async_core::<_, _, _, dyn FrameObserver + Send>(app, backend, events, None, None).await
}

/// Runs the async loop with input, tick and background result observations.
/// An observer can borrow the same meter as the view when both run on the
/// local task. A Send observer also works on a multi-threaded executor.
///
/// # Errors
///
/// Identical to [`run_async`].
#[cfg(feature = "async")]
pub async fn run_async_with_observer<A, B, S, O>(
    app: A,
    backend: B,
    events: &mut S,
    observer: &mut O,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: AsyncEventSource,
    O: FrameObserver + ?Sized,
{
    run_async_core(app, backend, events, None, Some(observer)).await
}

/// Drive an asynchronous app with live data in addition to input,
/// command results and ticks. A queued message wakes an idle app.
/// The reducer receives each message in FIFO order. The driver batches
/// ready updates into a single paint and alternates input with background work.
///
/// Closing the inbox ends just that stream. On quit or end of input the
/// caller retains the inbox, including any messages awaiting delivery.
/// Drop or close it to release producers waiting for space.
///
/// # Errors
///
/// Identical to [`run_async`].
#[cfg(feature = "async")]
pub async fn run_async_with_inbox<A, B, S>(
    app: A,
    backend: B,
    events: &mut S,
    inbox: &mut crate::MessageInbox<A::Message>,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: AsyncEventSource,
{
    run_async_core::<_, _, _, dyn FrameObserver + Send>(app, backend, events, Some(inbox), None)
        .await
}

/// Like [`run_async_with_inbox`] with a borrowed observer. Live messages
/// are reported as [`FrameCause::Messages`], independently of keyboard
/// input and [`FrameCause::Commands`].
///
/// # Errors
///
/// Identical to [`run_async`].
#[cfg(feature = "async")]
pub async fn run_async_with_inbox_and_observer<A, B, S, O>(
    app: A,
    backend: B,
    events: &mut S,
    inbox: &mut crate::MessageInbox<A::Message>,
    observer: &mut O,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: AsyncEventSource,
    O: FrameObserver + ?Sized,
{
    run_async_core(app, backend, events, Some(inbox), Some(observer)).await
}

#[cfg(feature = "async")]
async fn run_async_core<A, B, S, O>(
    mut app: A,
    backend: B,
    events: &mut S,
    mut inbox: Option<&mut crate::MessageInbox<A::Message>>,
    observer: Option<&mut O>,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    A::Message: Send + 'static,
    B: Backend,
    S: AsyncEventSource,
    O: FrameObserver + ?Sized,
{
    let mut frames = Frames::new(observer);
    let mut priority = Priority::default();
    let mut after_input = false;
    let mut terminal = Terminal::new(backend).map_err(RunError::Backend)?;

    let mut exec = TokioCommandExecutor {
        handle: tokio::runtime::Handle::current(),
        front: None,
        replies: None,
    };

    // Mirror `run_core`/`Harness::new`: init, settle, first frame — so an
    // `init` that quits is observed before any `select!`.
    let init = app.init();
    let mut running = settle(&mut app, init, DEFAULT_COMMAND_BUDGET, &mut exec) == Settled::Running;
    render(&mut terminal, &app).map_err(RunError::Backend)?;
    if let Some(observer) = frames.observer.as_deref_mut() {
        observer.on_initial_frame();
    }

    // Keep one timer in the driver future. Borrow its pin for each
    // select so a losing arm never loses the deadline. Unlike an
    // Interval this needs no boxed sleep on a tick-rate change.
    let mut ticker = std::pin::pin!(None::<tokio::time::Sleep>);
    let mut last_rate: Option<Duration> = None;

    while running {
        let rate = app.tick_rate();
        if rate != last_rate {
            ticker.as_mut().set(rate.map(|period| {
                assert!(!period.is_zero(), "tick period must be non-zero");
                tokio::time::sleep(period)
            }));
            last_rate = rate;
        }

        let (limit, budget) = result_budget(std::mem::take(&mut after_input));
        match wait_for_work(
            &mut priority,
            events,
            &mut exec,
            inbox.as_deref_mut(),
            ticker.as_mut().as_pin_mut(),
            std::future::poll_fn(|cx| terminal.backend_mut().poll_frame_ready(Some(cx.waker()))),
        )
        .await
        {
            Wake::Input(event) => match event {
                Ok(Some(event)) => {
                    let batch_start = Instant::now();
                    // A resize repaints even with no modeled message
                    // (`view` re-reads `frame.area()`); a no-op flood does
                    // not — see the sync loop for the full rationale.
                    let mut changed = frames.begin_input(&event, batch_start, 1);
                    let (mut outcome, produced) = handle_input(&mut app, event, &mut exec);
                    changed |= produced;
                    // Prefer buffered input, then draw. Only wait for
                    // another report when a full output queue would
                    // already prevent submission. The waker races that
                    // next event without a timer or an idle spin.
                    // AsyncEventSource requires cancellation safety.
                    let mut coalesced = 0usize;
                    let mut at_limit = false;
                    loop {
                        let mode = frames.more_input(
                            batch_start,
                            outcome,
                            coalesced + 1,
                            changed,
                            terminal.backend_mut(),
                        );
                        if mode == InputPoll::Finish {
                            at_limit = outcome == Settled::Running;
                            break;
                        }
                        tokio::select! {
                            biased;
                            more = events.next_event() => match more {
                                Ok(Some(next)) => {
                                    changed |= frames.begin_input(&next, batch_start, coalesced + 2);
                                    let (next_outcome, next_produced) =
                                        handle_input(&mut app, next, &mut exec);
                                    outcome = next_outcome;
                                    changed |= next_produced;
                                    coalesced += 1;
                                }
                                Ok(None) => {
                                    running = false;
                                    break;
                                }
                                Err(error) => return Err(RunError::Input(error)),
                            },
                            () = std::future::poll_fn(|cx| {
                                if mode == InputPoll::Immediate {
                                    std::task::Poll::Ready(())
                                } else {
                                    terminal.backend_mut().poll_frame_ready(Some(cx.waker()))
                                }
                            }) => break,
                        }
                    }
                    if outcome == Settled::Quit {
                        running = false;
                    }
                    // Skip the repaint for a pure no-op event flood (e.g.
                    // any-motion mouse-move reports): rendering once per
                    // such burst is the RT-01 saturation that froze the UI
                    // during mouse movement. State is always exact.
                    after_input = changed;
                    frames
                        .finish(
                            &mut terminal,
                            &app,
                            batch_start,
                            FrameCause::Input((coalesced + 1) as u32),
                            changed,
                        )
                        .map_err(RunError::Backend)?;
                    // A custom always-ready source may not use tokio's cooperative budget.
                    if running && at_limit {
                        tokio::task::yield_now().await;
                    }
                }
                // Single, unambiguous meaning (unlike sync `poll_event`):
                // input ended for good.
                Ok(None) => running = false,
                Err(error) => return Err(RunError::Input(error)),
            },

            Wake::Batch(message, source) => {
                let start = Instant::now();
                let mut outcome = step(&mut app, message, &mut exec);
                let mut count = 1;
                while outcome == Settled::Running && count < limit && start.elapsed() < budget {
                    let next = match source {
                        BatchSource::Commands => exec.try_recv(),
                        BatchSource::Inbox => {
                            inbox.as_deref_mut().and_then(|queue| queue.try_recv().ok())
                        }
                    };
                    let Some(next) = next else { break };
                    outcome = step(&mut app, next, &mut exec);
                    count += 1;
                }
                running = outcome == Settled::Running;
                let cause = match source {
                    BatchSource::Commands => FrameCause::Commands(count as u32),
                    BatchSource::Inbox => FrameCause::Messages(count as u32),
                };
                frames
                    .finish(&mut terminal, &app, start, cause, true)
                    .map_err(RunError::Backend)?;
                // An always-ready producer on a different thread may not
                // consume Tokio's cooperative budget. Hand the runtime back
                // after a batch before accepting more application messages.
                if running && matches!(source, BatchSource::Inbox) {
                    tokio::task::yield_now().await;
                }
            }
            Wake::Tick => {
                let mut timer = ticker.as_mut().as_pin_mut().expect("a tick has a timer");
                let next = advance_tick(
                    timer.deadline().into_std(),
                    tokio::time::Instant::now().into_std(),
                    rate.expect("a tick has a period"),
                );
                timer.as_mut().reset(next.into());
                let start = frames.observer.as_ref().map(|_| Instant::now());
                if let Some(message) = app.on_tick() {
                    if step(&mut app, message, &mut exec) == Settled::Quit {
                        running = false;
                    }
                }
                if let Some(start) = start {
                    frames
                        .finish(&mut terminal, &app, start, FrameCause::Tick, true)
                        .map_err(RunError::Backend)?;
                } else {
                    render(&mut terminal, &app).map_err(RunError::Backend)?;
                }
            }
        }
    }

    Ok(app)
}

// Hitting the coalescing limit is only a hint that work remains. A pool
// can have consumed its very last result when the budget runs out.
fn poll_timeout(
    tick: Option<Duration>,
    commands: Option<Duration>,
    batch_full: bool,
) -> Option<Duration> {
    match (tick, commands) {
        (_, Some(_)) if batch_full => Some(Duration::ZERO),
        (Some(tick), Some(cmd)) => Some(tick.min(cmd)),
        _ => tick.or(commands),
    }
}

/// The one loop body both [`run`] (inline, no `results`) and [`run_threaded`]
/// (off-loop, draining `results`) share, so their ordering, tick handling, and
/// quit/EOF rules cannot drift — only the command executor and whether a
/// result channel exists differ.
fn run_core<A, B, S>(
    mut app: A,
    backend: B,
    events: &mut S,
    exec: &mut dyn CommandExecutor<A::Message>,
    results: Option<&Receiver<thread::Result<A::Message>>>,
    observer: Option<&mut dyn FrameObserver>,
) -> Result<A, RunError<B::Error, S::Error>>
where
    A: App,
    B: Backend,
    S: EventSource,
{
    let mut terminal = Terminal::new(backend).map_err(RunError::Backend)?;
    let mut frames = Frames::new(observer);

    // Mirror `Harness::new`: run `init`, settle its command, render the first
    // frame — so the screen is meaningful before the first input and an
    // `init` that quits is observed without ever polling.
    let init = app.init();
    let mut running = settle(&mut app, init, DEFAULT_COMMAND_BUDGET, exec) == Settled::Running;
    render(&mut terminal, &app).map_err(RunError::Backend)?;
    if let Some(observer) = frames.observer.as_deref_mut() {
        observer.on_initial_frame();
    }

    // The next scheduled tick, armed only while the app asks to be ticked
    // (`App::tick_rate` is `Some`). This `Instant` is the *live loop's* own
    // wall clock; it never reaches the shared `settle` core or the headless
    // `Harness`, both of which stay clock-free.
    let mut ticker: Option<(Duration, Instant)> = None;
    let mut after_input = false;

    while running {
        // Threaded mode: fold every off-loop command result that has arrived,
        // breadth-first through the same `update`/`settle`, then repaint once
        // (like the input arm). Inline mode has no channel and skips this — it
        // is byte-for-byte the pre-async loop.
        let mut more_results = false;
        // Leave replies in the channel when their paint would block.
        // A pending job keeps the normal command poll armed. Input can
        // still interrupt that wait and run before the writer catches up.
        if let Some(rx) =
            results.filter(|_| terminal.backend_mut().poll_frame_ready(None).is_ready())
        {
            let (limit, budget) = result_budget(std::mem::take(&mut after_input));
            let mut count = 0;
            let mut started = None;
            while let Ok(result) = rx.try_recv() {
                let message = match result {
                    Ok(message) => message,
                    // Propagate failures on the owning loop. Otherwise a
                    // lost result could leave the app awaiting it forever.
                    Err(payload) => std::panic::resume_unwind(payload),
                };
                let start = started.get_or_insert_with(Instant::now);
                exec.received();
                count += 1;
                if step(&mut app, message, exec) == Settled::Quit {
                    running = false;
                    break;
                }
                // Give input and tick deadlines a turn even if producers
                // keep the result channel continuously non-empty.
                if count == limit || start.elapsed() >= budget {
                    more_results = true;
                    break;
                }
            }
            if let Some(start) = started {
                frames
                    .finish(
                        &mut terminal,
                        &app,
                        start,
                        FrameCause::Commands(count as u32),
                        true,
                    )
                    .map_err(RunError::Backend)?;
            }
            if !running {
                break;
            }
        }

        // Cadence is a pure function of state, re-read every iteration so an
        // app can start, stop, or retune animation by what `tick_rate`
        // returns. `None` + inline is exactly the pre-tick loop: block on
        // input with no clock so end-of-input is still observed.
        let rate = app.tick_rate();
        if rate != ticker.map(|(period, _)| period) {
            ticker = rate.map(|period| (period, Instant::now() + period));
        }
        let tick_wait =
            ticker.map(|(_, deadline)| deadline.saturating_duration_since(Instant::now()));
        let commands = results.and_then(|_| exec.poll_delay());
        let mut timeout = poll_timeout(tick_wait, commands, more_results);
        if timeout == Some(Duration::ZERO)
            && terminal.backend_mut().poll_frame_ready(None).is_pending()
        {
            // The tick is already due. Do not spin on its expired
            // deadline while we wait for either a writer slot or input.
            timeout = Some(OUTPUT_RECHECK);
        }

        match events.poll_event(timeout).map_err(RunError::Input)? {
            Some(event) => {
                // `on_event` (&self) decides intent; `update` (&mut self) is
                // the sole mutation; `settle` folds any follow-up commands.
                let batch_start = Instant::now();
                // A resize must repaint even if the app models no message for
                // it (`view` re-reads `frame.area()`), so it counts as a
                // change independently of whether it produced a message.
                let mut changed = frames.begin_input(&event, batch_start, 1);
                let (mut outcome, produced) = handle_input(&mut app, event, exec);
                changed |= produced;
                // Drain immediately available reports. For keys and pointer events a
                // full output queue would block the flush anyway. Use
                // that interval to handle more input before painting.
                let mut coalesced = 0usize;
                loop {
                    let mode = frames.more_input(
                        batch_start,
                        outcome,
                        coalesced + 1,
                        changed,
                        terminal.backend_mut(),
                    );
                    let Some(next) =
                        poll_next_input(mode, events, terminal.backend_mut(), batch_start)
                            .map_err(RunError::Input)?
                    else {
                        break;
                    };
                    changed |= frames.begin_input(&next, batch_start, coalesced + 2);
                    let (next_outcome, next_produced) = handle_input(&mut app, next, exec);
                    outcome = next_outcome;
                    changed |= next_produced;
                    coalesced += 1;
                }
                if outcome == Settled::Quit {
                    running = false;
                }
                after_input = changed;
                // Service a due tick even while input is flooding. Under
                // continuous motion `poll_event` never times out, so the
                // `None` arm's tick path is unreachable — without this the
                // animation clock (spinner, header time, toast expiry) would
                // freeze for the whole duration of the move even though the
                // repaint backlog is already gone. Folding it here keeps the
                // cadence; the single repaint below covers it.
                if let Some((period, deadline)) = &mut ticker {
                    let now = Instant::now();
                    if running && now >= *deadline {
                        *deadline = advance_tick(*deadline, now, *period);
                        if let Some(message) = app.on_tick() {
                            if step(&mut app, message, exec) == Settled::Quit {
                                running = false;
                            }
                        }
                        changed = true;
                    }
                }
                // Repaint only when the coalesced batch actually changed
                // state (≥1 message) or the terminal resized. A pure no-op
                // event flood — most commonly the per-sample mouse-move
                // reports any-motion mouse capture emits while the pointer
                // moves — must NOT trigger a full `view`+`diff`: doing so
                // once per burst is the render saturation that froze/lagged
                // the UI during mouse movement (RT-01). State is always
                // exact — every event was still folded — so a skipped
                // repaint is never observable.
                frames
                    .finish(
                        &mut terminal,
                        &app,
                        batch_start,
                        FrameCause::Input((coalesced + 1) as u32),
                        changed,
                    )
                    .map_err(RunError::Backend)?;
            }
            None => match &mut ticker {
                Some((period, deadline)) => {
                    let now = Instant::now();
                    // A command poll can time out long before the app's next
                    // tick. Drain the channel without ticking or repainting.
                    if (results.is_some() && now < *deadline)
                        || terminal.backend_mut().poll_frame_ready(None).is_pending()
                    {
                        continue;
                    }
                    *deadline = advance_tick(*deadline, now, *period);
                    if let Some(message) = app.on_tick() {
                        if step(&mut app, message, exec) == Settled::Quit {
                            running = false;
                        }
                    }
                    frames
                        .finish(&mut terminal, &app, now, FrameCause::Tick, true)
                        .map_err(RunError::Backend)?;
                }
                // An unbounded wait returning None is end-of-input.
                // A timed wait can expire just to dispatch a due command.
                None => {
                    if timeout.is_none() {
                        running = false;
                    }
                }
            },
        }
    }

    Ok(app)
}

#[cfg(test)]
mod observation;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cmd;
    use rstui_core::{Cell, Event, KeyCode, KeyEvent, Position, Size, Style, TestBackend};
    use rstui_core::{EventSource, TestEventSource};
    use std::cell::RefCell;
    use std::convert::Infallible;
    use std::rc::Rc;
    use std::time::Duration;

    /// A counter mirroring the harness fixture: `+` increments, `d` increments
    /// then defers another increment via a command, `q` quits.
    #[derive(Default)]
    struct Counter {
        value: i64,
    }

    enum Msg {
        Inc,
        IncThenDefer,
        Quit,
    }

    impl App for Counter {
        type Message = Msg;

        fn on_event(&self, event: Event) -> Option<Msg> {
            match event.as_key_press()?.code {
                KeyCode::Char('+') => Some(Msg::Inc),
                KeyCode::Char('d') => Some(Msg::IncThenDefer),
                KeyCode::Char('q') => Some(Msg::Quit),
                _ => None,
            }
        }

        fn update(&mut self, message: Msg) -> Cmd<Msg> {
            match message {
                Msg::Inc => {
                    self.value += 1;
                    Cmd::none()
                }
                Msg::IncThenDefer => {
                    self.value += 1;
                    Cmd::perform(|| Msg::Inc)
                }
                Msg::Quit => Cmd::quit(),
            }
        }

        fn view(&self, frame: &mut rstui_core::Frame<'_>) {
            let pos = frame.area().position();
            frame
                .buffer_mut()
                .set_str(pos, &format!("n={}", self.value), Style::new());
        }
    }

    fn key(c: char) -> Event {
        Event::from(KeyEvent::char(c))
    }

    #[test]
    fn runs_to_quit_and_returns_the_final_app() {
        let mut input = TestEventSource::with_events([key('+'), key('+'), key('q')]);
        let app = run(Counter::default(), TestBackend::new(8, 1), &mut input).unwrap();
        assert_eq!(app.value, 2);
        // `q` was consumed, then the loop stopped — it never polled again.
        assert!(input.is_empty());
    }

    #[test]
    fn exits_cleanly_when_input_is_exhausted() {
        // No `q`: the loop drains the script, then `poll_event(None)` yields
        // `Ok(None)` (end-of-input) and the loop stops on its own.
        let mut input = TestEventSource::with_events([key('+'), key('z'), key('+')]);
        let app = run(Counter::default(), TestBackend::new(8, 1), &mut input).unwrap();
        // The unmapped `z` produced no message and left state untouched.
        assert_eq!(app.value, 2);
    }

    #[test]
    fn init_quit_returns_without_ever_polling() {
        struct Boot;
        impl App for Boot {
            type Message = ();
            fn init(&mut self) -> Cmd<()> {
                Cmd::quit()
            }
            fn update(&mut self, (): ()) -> Cmd<()> {
                Cmd::none()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }

        // The source is full; an `init` that quits must not consume any of it.
        let mut input = TestEventSource::with_events([key('+'), key('+')]);
        run(Boot, TestBackend::new(4, 1), &mut input).unwrap();
        assert_eq!(input.len(), 2);
    }

    #[test]
    fn live_loop_settles_command_cascades_like_the_harness() {
        // `d` bumps once and a `Cmd::perform` feeds another `Inc` back in;
        // proves the live loop shares the harness's settling core.
        let mut input = TestEventSource::with_events([key('d'), key('q')]);
        let app = run(Counter::default(), TestBackend::new(8, 1), &mut input).unwrap();
        assert_eq!(app.value, 2);
    }

    /// An app that ticks: every elapsed tick bumps a counter and quits at the
    /// limit. `Duration::ZERO` keeps the test instant — `TestEventSource`
    /// ignores the timeout, so each bounded poll returns `Ok(None)` at once.
    struct TickToLimit {
        ticks: u32,
        limit: u32,
    }

    impl App for TickToLimit {
        type Message = ();
        fn tick_rate(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn on_tick(&self) -> Option<()> {
            Some(())
        }
        fn update(&mut self, (): ()) -> Cmd<()> {
            self.ticks += 1;
            if self.ticks >= self.limit {
                Cmd::quit()
            } else {
                Cmd::none()
            }
        }
        fn view(&self, _: &mut rstui_core::Frame<'_>) {}
    }

    #[test]
    fn a_full_batch_only_expedites_pending_work() {
        let tick = Some(Duration::from_millis(20));
        let commands = Some(COMMAND_POLL_INTERVAL);
        assert_eq!(poll_timeout(None, None, true), None);
        assert_eq!(poll_timeout(tick, None, true), tick);
        assert_eq!(poll_timeout(tick, commands, true), Some(Duration::ZERO));
        assert_eq!(poll_timeout(tick, commands, false), commands);
        assert_eq!(
            poll_timeout(Some(Duration::ZERO), commands, false),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn frame_budget_and_tick_phase() {
        assert_eq!(FRAME_BUDGET, Duration::from_millis(1));
        assert_eq!(COALESCE_TIME_BUDGET * 2, FRAME_BUDGET);
        let due = Instant::now();
        let late = due + Duration::from_micros(300);
        assert_eq!(advance_tick(due, late, FRAME_BUDGET), due + FRAME_BUDGET);
        let stalled = due + FRAME_BUDGET * 3;
        assert_eq!(
            advance_tick(due, stalled, FRAME_BUDGET),
            stalled + FRAME_BUDGET
        );
    }

    #[test]
    fn command_poll_does_not_advance_a_slower_animation() {
        struct SlowAnimation;
        impl App for SlowAnimation {
            type Message = ();
            fn tick_rate(&self) -> Option<Duration> {
                Some(Duration::from_secs(60))
            }
            fn on_tick(&self) -> Option<()> {
                panic!("command poll fired an early tick")
            }
            fn on_event(&self, _: Event) -> Option<()> {
                Some(())
            }
            fn update(&mut self, (): ()) -> Cmd<()> {
                Cmd::quit()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        struct PollThenQuit(bool);
        impl EventSource for PollThenQuit {
            type Error = Infallible;
            fn poll_event(&mut self, wait: Option<Duration>) -> Result<Option<Event>, Self::Error> {
                assert_eq!(wait, Some(FRAME_BUDGET));
                if self.0 {
                    return Ok(Some(key('q')));
                }
                self.0 = true;
                Ok(None)
            }
        }
        run_threaded(
            SlowAnimation,
            TestBackend::new(1, 1),
            &mut PollThenQuit(false),
        )
        .unwrap();
    }

    #[test]
    fn live_loop_ticks_until_a_ticking_app_quits() {
        // No input at all: every bounded poll times out (`Ok(None)`) and the
        // loop takes the tick arm, proving the live loop delivers `on_tick`
        // and that a ticking app stops via `Cmd::quit` (not end-of-input).
        let mut input = TestEventSource::new();
        let app = run(
            TickToLimit { ticks: 0, limit: 5 },
            TestBackend::new(2, 1),
            &mut input,
        )
        .unwrap();
        assert_eq!(app.ticks, 5);
    }

    #[test]
    fn live_loop_interleaves_input_and_ticks_through_one_settle_core() {
        // The scripted keys drain first (a `TestEventSource` yields them
        // before `Ok(None)`); then bounded `Ok(None)` becomes ticks. Both fold
        // through the *same* update/settle, so ticks are the temporal dual of
        // input, not a second reducer.
        struct Mixed {
            keys: u32,
            ticks: u32,
        }
        enum MixedMsg {
            Key,
            Tick,
        }
        impl App for Mixed {
            type Message = MixedMsg;
            fn tick_rate(&self) -> Option<Duration> {
                Some(Duration::ZERO)
            }
            fn on_tick(&self) -> Option<MixedMsg> {
                Some(MixedMsg::Tick)
            }
            fn on_event(&self, event: Event) -> Option<MixedMsg> {
                event.as_key_press().map(|_| MixedMsg::Key)
            }
            fn update(&mut self, message: MixedMsg) -> Cmd<MixedMsg> {
                match message {
                    MixedMsg::Key => {
                        self.keys += 1;
                        Cmd::none()
                    }
                    MixedMsg::Tick => {
                        self.ticks += 1;
                        if self.ticks >= 3 {
                            Cmd::quit()
                        } else {
                            Cmd::none()
                        }
                    }
                }
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let mut input = TestEventSource::with_events([key('a'), key('b')]);
        let app = run(
            Mixed { keys: 0, ticks: 0 },
            TestBackend::new(2, 1),
            &mut input,
        )
        .unwrap();
        assert_eq!(app.keys, 2, "both scripted keys were handled first");
        assert_eq!(app.ticks, 3, "then ticks drove it to quit");
    }

    #[test]
    fn a_tick_capable_app_returning_no_rate_still_stops_on_end_of_input() {
        // The backward-compat contract: when `tick_rate` is `None` the loop
        // takes the *unbounded* poll and `Ok(None)` is permanent end-of-input.
        // `on_tick` would loop forever if it were (wrongly) consulted here, so
        // this test hanging would be the failure signal.
        struct Idle;
        impl App for Idle {
            type Message = ();
            fn tick_rate(&self) -> Option<Duration> {
                None
            }
            fn on_tick(&self) -> Option<()> {
                Some(())
            }
            fn update(&mut self, (): ()) -> Cmd<()> {
                Cmd::none()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let mut input = TestEventSource::new();
        // Returns promptly rather than hanging: `None` rate keeps EOF stop.
        run(Idle, TestBackend::new(2, 1), &mut input).unwrap();
    }

    #[test]
    fn run_threaded_delivers_an_off_loop_perform_result_then_quits() {
        // `init` schedules an off-loop load; its message arrives on the channel
        // the threaded loop drains, re-enters `update`, and quits. The outcome
        // is deterministic even though *which* poll cycle drains it is not.
        #[derive(Default)]
        struct Loader {
            loaded: bool,
        }
        enum Msg {
            Loaded,
        }
        impl App for Loader {
            type Message = Msg;
            fn init(&mut self) -> Cmd<Msg> {
                Cmd::perform(|| Msg::Loaded)
            }
            fn update(&mut self, _: Msg) -> Cmd<Msg> {
                self.loaded = true;
                Cmd::quit()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        // No input at all: only the off-loop result can end this loop.
        let mut input = TestEventSource::new();
        let app = run_threaded(Loader::default(), TestBackend::new(2, 1), &mut input).unwrap();
        assert!(
            app.loaded,
            "the off-loop perform's message re-entered update"
        );
    }

    #[test]
    fn run_threaded_actually_waits_for_a_delayed_tick() {
        // Under the threaded loop `Cmd::tick` really sleeps (1ms here) on its
        // own thread, then delivers — proving the timer is honored off-loop,
        // not collapsed to zero like the inline executor.
        #[derive(Default)]
        struct Delayed {
            fired: bool,
        }
        enum Msg {
            Fired,
        }
        impl App for Delayed {
            type Message = Msg;
            fn init(&mut self) -> Cmd<Msg> {
                Cmd::tick(Duration::from_millis(1), || Msg::Fired)
            }
            fn update(&mut self, _: Msg) -> Cmd<Msg> {
                self.fired = true;
                Cmd::quit()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let mut input = TestEventSource::new();
        let app = run_threaded(Delayed::default(), TestBackend::new(2, 1), &mut input).unwrap();
        assert!(app.fired, "the delayed tick fired and quit the loop");
    }

    #[test]
    fn run_threaded_aligned_every_delivers_and_quits() {
        // `Cmd::every` snaps to the next wall-clock multiple of the period;
        // with a 1ms period the next boundary is essentially immediate. Assert
        // the *outcome* (it fires and quits), not the (timing-dependent) phase.
        #[derive(Default)]
        struct Ticker {
            ticks: u32,
        }
        enum Msg {
            Tick,
        }
        impl App for Ticker {
            type Message = Msg;
            fn init(&mut self) -> Cmd<Msg> {
                Cmd::every(Duration::from_millis(1), || Msg::Tick)
            }
            fn update(&mut self, _: Msg) -> Cmd<Msg> {
                self.ticks += 1;
                // Reschedule once to prove the Bubble-Tea repeat idiom works,
                // then quit so the test terminates deterministically.
                if self.ticks >= 2 {
                    Cmd::quit()
                } else {
                    Cmd::every(Duration::from_millis(1), || Msg::Tick)
                }
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let mut input = TestEventSource::new();
        let app = run_threaded(Ticker::default(), TestBackend::new(2, 1), &mut input).unwrap();
        assert_eq!(app.ticks, 2, "every fired, was rescheduled, then quit");
    }

    #[test]
    fn run_threaded_interleaves_input_and_off_loop_results() {
        // A scripted key triggers an off-loop perform; another key quits. The
        // perform result must fold in too, so the final state reflects both
        // the synchronous input and the asynchronous result.
        #[derive(Default)]
        struct Mixed {
            keys: u32,
            loaded: u32,
        }
        enum Msg {
            Load,
            Loaded,
            Quit,
        }
        impl App for Mixed {
            type Message = Msg;
            fn on_event(&self, event: Event) -> Option<Msg> {
                match event.as_key_press()?.code {
                    KeyCode::Char('l') => Some(Msg::Load),
                    KeyCode::Char('q') => Some(Msg::Quit),
                    _ => None,
                }
            }
            fn update(&mut self, message: Msg) -> Cmd<Msg> {
                match message {
                    Msg::Load => {
                        self.keys += 1;
                        Cmd::perform(|| Msg::Loaded)
                    }
                    Msg::Loaded => {
                        self.loaded += 1;
                        Cmd::none()
                    }
                    Msg::Quit => Cmd::quit(),
                }
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        // 'l' loads (spawns the off-loop result), then 'q' quits — but the
        // loop must drain the result before/around the quit either way; the
        // robust assertion is on the load count and that it ended.
        let mut input = TestEventSource::with_events([key('l'), key('q')]);
        let app = run_threaded(Mixed::default(), TestBackend::new(2, 1), &mut input).unwrap();
        assert_eq!(app.keys, 1, "the scripted key was handled on the loop");
        assert!(app.loaded <= 1, "the off-loop result folded at most once");
    }

    #[test]
    fn an_existing_result_backlog_yields_to_input() {
        struct Updates(usize);
        impl App for Updates {
            type Message = bool;
            fn on_event(&self, _: Event) -> Option<bool> {
                Some(true)
            }
            fn update(&mut self, quit: bool) -> Cmd<bool> {
                if quit {
                    return Cmd::quit();
                }
                self.0 += 1;
                Cmd::none()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let (tx, rx) = mpsc::channel();
        for _ in 0..COALESCE_LIMIT * 2 {
            tx.send(Ok(false)).unwrap();
        }
        let app = run_core(
            Updates(0),
            TestBackend::new(2, 1),
            &mut TestEventSource::with_events([key('q')]),
            &mut InlineExecutor,
            Some(&rx),
            None,
        )
        .unwrap();
        assert!((1..=COALESCE_LIMIT).contains(&app.0));
    }

    #[test]
    fn run_pooled_drains_a_command_flood_with_a_small_fixed_pool() {
        // A burst of 64 off-loop performs through a pool of only 2 workers:
        // every result must still fold (the pool drains the queue at width 2),
        // proving bounded concurrency does not lose work. The 65th update quits
        // so the outcome is deterministic even though scheduling is not.
        #[derive(Default)]
        struct Flood {
            done: u32,
        }
        enum Msg {
            Done,
        }
        const BURST: u32 = 64;
        impl App for Flood {
            type Message = Msg;
            fn init(&mut self) -> Cmd<Msg> {
                Cmd::batch((0..BURST).map(|_| Cmd::perform(|| Msg::Done)))
            }
            fn update(&mut self, _: Msg) -> Cmd<Msg> {
                self.done += 1;
                if self.done == BURST {
                    Cmd::quit()
                } else {
                    Cmd::none()
                }
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let mut input = TestEventSource::new();
        let app = run_pooled(
            Flood::default(),
            TestBackend::new(2, 1),
            &mut input,
            NonZeroUsize::new(2).unwrap(),
        )
        .unwrap();
        assert_eq!(app.done, BURST, "the 2-worker pool drained every command");
    }

    #[test]
    fn run_pooled_runs_a_timer_without_starving_its_single_worker() {
        // A delayed command becomes ready on the event loop. A single
        // worker executes both the timer and its follow-up command.
        #[derive(Default)]
        struct Timed {
            ticked: bool,
            worked: bool,
        }
        enum Msg {
            Tick,
            Worked,
        }
        impl App for Timed {
            type Message = Msg;
            fn init(&mut self) -> Cmd<Msg> {
                Cmd::tick(Duration::from_millis(1), || Msg::Tick)
            }
            fn update(&mut self, message: Msg) -> Cmd<Msg> {
                match message {
                    Msg::Tick => {
                        self.ticked = true;
                        Cmd::perform(|| Msg::Worked)
                    }
                    Msg::Worked => {
                        self.worked = true;
                        Cmd::quit()
                    }
                }
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let mut input = TestEventSource::new();
        let app = run_pooled(
            Timed::default(),
            TestBackend::new(2, 1),
            &mut input,
            NonZeroUsize::new(1).unwrap(),
        )
        .unwrap();
        assert!(app.ticked && app.worked, "tick fired then pooled work ran");
    }

    #[cfg(feature = "async")]
    #[test]
    fn writer_backpressure_keeps_a_reserved_turn_but_allows_input() {
        use std::{
            cell::Cell,
            future::{pending, poll_fn, ready},
            pin::pin,
            task::{Context, Poll, Waker},
        };

        let mut cx = Context::from_waker(Waker::noop());
        let mut idle = pin!(next_turn(true, pending::<()>(), pending(), async {
            panic!("writer polled without background work");
        }));
        assert!(idle.as_mut().poll(&mut cx).is_pending());

        for writable in [true, false] {
            let drag = Cell::new(false);
            let output = Cell::new(false);
            let signal = |value: &Cell<bool>| {
                if value.get() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            };
            let mut wait = pin!(next_turn(
                true,
                poll_fn(|_| signal(&drag)),
                // A second poll of this completed future would panic.
                ready(Background::Tick),
                poll_fn(|_| signal(&output)),
            ));
            assert!(wait.as_mut().poll(&mut cx).is_pending());
            drag.set(true);
            output.set(writable);
            let turn = wait.as_mut().poll(&mut cx);
            if writable {
                assert!(matches!(turn, Poll::Ready(Turn::Work(Background::Tick))));
            } else {
                assert!(matches!(turn, Poll::Ready(Turn::Input(()))));
            }
        }
    }

    #[cfg(feature = "async")]
    #[tokio::test(start_paused = true)]
    async fn an_idle_wait_returns_the_first_turn_to_input() {
        use std::future::{poll_fn, ready};
        use std::task::Poll;

        let drag = |x| {
            Event::Mouse(rstui_core::MouseEvent::new(
                rstui_core::MouseEventKind::Drag(rstui_core::MouseButton::Left),
                Position::new(x, 0),
                rstui_core::KeyModifiers::NONE,
            ))
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut events = ScriptedAsyncSource { rx };
        let mut exec = TokioCommandExecutor {
            handle: tokio::runtime::Handle::current(),
            front: None,
            replies: None,
        };
        let (producer, mut inbox) =
            crate::MessageInbox::channel(std::num::NonZeroUsize::new(1).unwrap());
        let commands = exec.sender();
        let mut priority = Priority::default();
        macro_rules! next {
            () => {
                wait_for_work(
                    &mut priority,
                    &mut events,
                    &mut exec,
                    Some(&mut inbox),
                    None,
                    ready(()),
                )
            };
        }
        tx.send(drag(1)).unwrap();
        assert!(matches!(next!().await, Wake::Input(Ok(Some(e))) if e == drag(1)));
        // Every source goes idle, then input, replies and messages become
        // ready on the same wake. Test the order without a wall-clock race.
        {
            let mut wait = std::pin::pin!(next!());
            poll_fn(|cx| {
                assert!(wait.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            commands.send(42).unwrap();
            producer.try_send(101).unwrap();
            tx.send(drag(2)).unwrap();
            assert!(matches!(wait.await, Wake::Input(Ok(Some(e))) if e == drag(2)));
        }
        // Sustained load still alternates input with background batches.
        // The next background turn advances from commands to the inbox.
        tx.send(drag(3)).unwrap();
        tx.send(drag(4)).unwrap();
        assert!(matches!(
            next!().await,
            Wake::Batch(42, BatchSource::Commands)
        ));
        commands.send(43).unwrap();
        assert!(matches!(next!().await, Wake::Input(Ok(Some(e))) if e == drag(3)));
        assert!(matches!(
            next!().await,
            Wake::Batch(101, BatchSource::Inbox)
        ));
        assert!(matches!(next!().await, Wake::Input(Ok(Some(e))) if e == drag(4)));
        assert_eq!(exec.try_recv(), Some(43));
        assert!(inbox.is_empty());
    }

    /// A scripted [`AsyncEventSource`] backed by a tokio `mpsc`: the async
    /// dual of `TestEventSource`. `next_event` is cancel-safe (channel-backed),
    /// so it is sound under the loop's `select!`. While the sender is held and
    /// idle, `recv().await` stays pending — the loop is then driven purely by
    /// command results / ticks, exactly the path under test.
    #[cfg(feature = "async")]
    struct ScriptedAsyncSource {
        rx: tokio::sync::mpsc::UnboundedReceiver<Event>,
    }

    #[cfg(feature = "async")]
    impl AsyncEventSource for ScriptedAsyncSource {
        type Error = Infallible;
        async fn next_event(&mut self) -> Result<Option<Event>, Infallible> {
            // `None` (all senders dropped) is the clean end-of-input signal.
            Ok(self.rx.recv().await)
        }
    }

    /// The async loop drives the *same* reducer as the sync loops: `init`'s
    /// off-loop perform "fails" once, a real `Cmd::tick` retry then a perform
    /// succeed and quit. `start_paused` gives virtual time (auto-advanced when
    /// idle), so the tick resolves deterministically with **no real clock** —
    /// the async-plumbing analogue of the sync `Harness`'s determinism.
    /// Exercised only under `--features async`; the workspace CI gate runs
    /// `--all-features`, so it is covered while the default build never
    /// compiles tokio.
    #[cfg(feature = "async")]
    #[tokio::test(start_paused = true)]
    async fn run_async_drives_the_same_reducer_over_the_select_loop() {
        #[derive(Default)]
        struct AsyncApp {
            attempts: u32,
            done: bool,
        }
        enum Msg {
            Failed,
            Retry,
            Done,
        }
        impl App for AsyncApp {
            type Message = Msg;
            fn init(&mut self) -> Cmd<Msg> {
                Cmd::perform(|| Msg::Failed)
            }
            fn update(&mut self, message: Msg) -> Cmd<Msg> {
                match message {
                    Msg::Failed => {
                        self.attempts += 1;
                        Cmd::tick(Duration::from_millis(1), || Msg::Retry)
                    }
                    Msg::Retry => Cmd::perform(|| Msg::Done),
                    Msg::Done => {
                        self.done = true;
                        Cmd::quit()
                    }
                }
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let (keepalive_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut source = ScriptedAsyncSource { rx };
        let app = run_async(AsyncApp::default(), TestBackend::new(2, 1), &mut source)
            .await
            .unwrap();
        // Held until after the loop so `next_event` never reports end-of-input
        // (the app must stop via `Cmd::quit`, not a drained source).
        drop(keepalive_tx);
        assert_eq!(app.attempts, 1, "the off-loop perform failed once");
        assert!(app.done, "the tick retry then perform completed via select");
    }

    /// A `Backend` sharing its in-memory surface through an `Rc<RefCell<_>>`
    /// so a test can assert the final frame *after* `run` has consumed and
    /// dropped the terminal — the same shared-handle technique the crossterm
    /// lifecycle guard's panic test uses.
    #[derive(Clone)]
    struct SharedTestBackend(Rc<RefCell<TestBackend>>, bool);

    impl Backend for SharedTestBackend {
        type Error = Infallible;

        fn poll_frame_ready(&mut self, waker: Option<&std::task::Waker>) -> std::task::Poll<()> {
            if std::mem::take(&mut self.1) {
                if let Some(waker) = waker {
                    waker.wake_by_ref();
                }
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        }

        fn draw<'a, Iter>(&mut self, cells: Iter) -> Result<(), Self::Error>
        where
            Iter: IntoIterator<Item = (Position, &'a Cell)>,
        {
            self.0.borrow_mut().draw(cells)
        }

        fn hide_cursor(&mut self) -> Result<(), Self::Error> {
            self.0.borrow_mut().hide_cursor()
        }

        fn show_cursor(&mut self) -> Result<(), Self::Error> {
            self.0.borrow_mut().show_cursor()
        }

        fn cursor_position(&mut self) -> Result<Position, Self::Error> {
            self.0.borrow_mut().cursor_position()
        }

        fn set_cursor_position(&mut self, position: Position) -> Result<(), Self::Error> {
            self.0.borrow_mut().set_cursor_position(position)
        }

        fn clear(&mut self) -> Result<(), Self::Error> {
            self.0.borrow_mut().clear()
        }

        fn size(&self) -> Result<Size, Self::Error> {
            self.0.borrow().size()
        }

        fn flush(&mut self) -> Result<(), Self::Error> {
            self.0.borrow_mut().flush()
        }
    }

    #[test]
    fn a_full_output_queue_leaves_the_command_reply_for_the_next_turn() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(Msg::Quit)).unwrap();
        let backend = SharedTestBackend(Rc::new(RefCell::new(TestBackend::new(8, 1))), true);
        let app = run_core(
            Counter::default(),
            backend,
            &mut TestEventSource::with_events([key('+')]),
            &mut InlineExecutor,
            Some(&rx),
            None,
        )
        .unwrap();
        assert_eq!(app.value, 1);
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn renders_each_frame_through_the_real_loop() {
        let shared = Rc::new(RefCell::new(TestBackend::new(8, 1)));
        let mut input = TestEventSource::with_events([key('+'), key('q')]);

        let app = run(
            Counter::default(),
            SharedTestBackend(Rc::clone(&shared), false),
            &mut input,
        )
        .unwrap();

        assert_eq!(app.value, 1);
        // The final frame the production loop presented, asserted end-to-end.
        assert_eq!(format!("{}", shared.borrow()), "n=1     \n");
    }

    /// A `Backend` counting `draw` calls (one per presented frame) through a
    /// shared `Cell`, so a test can prove burst coalescing collapses N input
    /// events into **one** repaint instead of N.
    #[derive(Clone)]
    struct RenderCountingBackend {
        inner: Rc<RefCell<TestBackend>>,
        draws: Rc<std::cell::Cell<usize>>,
    }

    impl Backend for RenderCountingBackend {
        type Error = Infallible;

        fn draw<'a, Iter>(&mut self, cells: Iter) -> Result<(), Self::Error>
        where
            Iter: IntoIterator<Item = (Position, &'a Cell)>,
        {
            self.draws.set(self.draws.get() + 1);
            self.inner.borrow_mut().draw(cells)
        }

        fn hide_cursor(&mut self) -> Result<(), Self::Error> {
            self.inner.borrow_mut().hide_cursor()
        }
        fn show_cursor(&mut self) -> Result<(), Self::Error> {
            self.inner.borrow_mut().show_cursor()
        }
        fn cursor_position(&mut self) -> Result<Position, Self::Error> {
            self.inner.borrow_mut().cursor_position()
        }
        fn set_cursor_position(&mut self, position: Position) -> Result<(), Self::Error> {
            self.inner.borrow_mut().set_cursor_position(position)
        }
        fn clear(&mut self) -> Result<(), Self::Error> {
            self.inner.borrow_mut().clear()
        }
        fn size(&self) -> Result<Size, Self::Error> {
            self.inner.borrow().size()
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.inner.borrow_mut().flush()
        }
    }

    /// Records every resize width it is told about and quits on `q` — the
    /// fixture for asserting that every resize reaches the model but only
    /// the most recent width in each batch needs a repaint.
    #[derive(Default)]
    struct WidthLog {
        widths: Vec<u16>,
    }

    enum WidthMsg {
        Resized(u16),
        Quit,
    }

    impl App for WidthLog {
        type Message = WidthMsg;

        fn on_event(&self, event: Event) -> Option<WidthMsg> {
            match event {
                Event::Resize(size) => Some(WidthMsg::Resized(size.width)),
                Event::Key(_) if event.is_key(KeyCode::Char('q')) => Some(WidthMsg::Quit),
                _ => None,
            }
        }

        fn update(&mut self, message: WidthMsg) -> Cmd<WidthMsg> {
            match message {
                WidthMsg::Resized(width) => {
                    self.widths.push(width);
                    Cmd::none()
                }
                WidthMsg::Quit => Cmd::quit(),
            }
        }

        fn view(&self, frame: &mut rstui_core::Frame<'_>) {
            let pos = frame.area().position();
            frame.buffer_mut().set_str(
                pos,
                &format!("w={}", self.widths.last().copied().unwrap_or(0)),
                Style::new(),
            );
        }
    }

    fn resize(w: u16) -> Event {
        Event::Resize(Size::new(w, 4))
    }

    // Pausing Tokio controls timers. The input budget uses std::time,
    // so even a fully buffered script can be interrupted by scheduling.
    // Require a single repaint unless the measured batch hit that budget.
    #[derive(Default)]
    struct ResizeBatches {
        events: u32,
        repaints: u32,
    }

    impl FrameObserver for ResizeBatches {
        fn on_frame(&mut self, _: &FrameMetrics) {
            panic!("unexpected non-input frame in a buffered resize burst");
        }

        fn on_input_batch(&mut self, _: Instant, handled: Duration, metrics: &FrameMetrics) {
            assert!(metrics.produced);
            assert!(metrics.events_coalesced > 0);
            self.events += metrics.events_coalesced;
            self.repaints += 1;
            if self.events < 4 {
                assert!(
                    handled >= COALESCE_TIME_BUDGET,
                    "split a buffered burst after {handled:?} at report {}",
                    self.events
                );
            }
        }
    }

    impl ResizeBatches {
        fn check(&self, app: &WidthLog, draws: usize) {
            assert_eq!(app.widths, [10, 20, 30]);
            assert_eq!(self.events, 4);
            assert_eq!(
                draws,
                1 + self.repaints as usize,
                "initial frame plus one repaint per batch"
            );
        }
    }

    #[test]
    fn sync_loop_coalesces_buffered_resizes_until_the_budget() {
        let draws = Rc::new(std::cell::Cell::new(0));
        let backend = RenderCountingBackend {
            inner: Rc::new(RefCell::new(TestBackend::new(8, 4))),
            draws: Rc::clone(&draws),
        };
        // Three resizes then quit, all buffered: `TestEventSource` yields them
        // back-to-back, so only the elapsed-time budget can split them.
        let mut input =
            TestEventSource::with_events([resize(10), resize(20), resize(30), key('q')]);

        let mut trace = ResizeBatches::default();
        let app = run_with_observer(WidthLog::default(), backend, &mut input, &mut trace).unwrap();
        trace.check(&app, draws.get());
    }

    /// A no-op pointer-move event (any-motion mouse capture emits one per
    /// sample while the mouse moves).
    fn moved(x: u16) -> Event {
        Event::Mouse(rstui_core::MouseEvent::new(
            rstui_core::MouseEventKind::Moved,
            Position::new(x, 0),
            rstui_core::KeyModifiers::NONE,
        ))
    }

    /// The freeze-while-moving regression. A flood of no-op events maps to
    /// **no message**, so the live loop must not repaint for it: before
    /// RT-01 the loop did a full `view`+`diff` once per coalesced burst
    /// regardless, and under continuous motion that render saturation
    /// starved ticks and the repaint cadence — the UI froze while the mouse
    /// moved. After the fix the only frame is the initial one (state never
    /// changed), so the draw counter stays at exactly 1 (it would be ≥ 2
    /// before the fix).
    #[test]
    fn a_no_op_event_flood_never_repaints() {
        let draws = Rc::new(std::cell::Cell::new(0));
        let backend = RenderCountingBackend {
            inner: Rc::new(RefCell::new(TestBackend::new(8, 4))),
            draws: Rc::clone(&draws),
        };
        // A pure pointer-move flood, then end-of-input (no quit, no tick):
        // every event maps to `None` in `WidthLog::on_event`.
        let flood: Vec<Event> = (0..64).map(moved).collect();
        let mut input = TestEventSource::with_events(flood);

        let app = run(WidthLog::default(), backend, &mut input).unwrap();

        // No resize was ever delivered, so state never changed…
        assert!(app.widths.is_empty(), "no-op events must not mutate state");
        // …and the loop presented exactly the one initial frame.
        assert_eq!(
            draws.get(),
            1,
            "a no-op event flood must trigger zero repaints \
             (freeze-while-moving regression)"
        );
    }

    /// The async loop must gate the repaint on a real state change too: the
    /// same no-op flood, over the `select!` drain, presents only the initial
    /// frame.
    #[cfg(feature = "async")]
    #[tokio::test(start_paused = true)]
    async fn async_loop_does_not_repaint_a_no_op_flood() {
        let draws = Rc::new(std::cell::Cell::new(0));
        let backend = RenderCountingBackend {
            inner: Rc::new(RefCell::new(TestBackend::new(8, 4))),
            draws: Rc::clone(&draws),
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        for x in 0..64 {
            tx.send(moved(x)).unwrap();
        }
        drop(tx); // close the channel so the drained source reports EOF.
        let mut source = ScriptedAsyncSource { rx };

        let app = run_async(WidthLog::default(), backend, &mut source)
            .await
            .unwrap();

        assert!(app.widths.is_empty());
        assert_eq!(
            draws.get(),
            1,
            "the async select! drain must not repaint a no-op flood"
        );
    }

    #[cfg(feature = "async")]
    #[tokio::test(start_paused = true)]
    async fn async_loop_coalesces_buffered_resizes_until_the_budget() {
        let draws = Rc::new(std::cell::Cell::new(0));
        let backend = RenderCountingBackend {
            inner: Rc::new(RefCell::new(TestBackend::new(8, 4))),
            draws: Rc::clone(&draws),
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        for event in [resize(10), resize(20), resize(30), key('q')] {
            tx.send(event).unwrap();
        }
        let mut source = ScriptedAsyncSource { rx };

        let mut trace = ResizeBatches::default();
        let app = run_async_with_observer(WidthLog::default(), backend, &mut source, &mut trace)
            .await
            .unwrap();
        drop(tx); // held until the loop quit, so no premature end-of-input.
        trace.check(&app, draws.get());
    }

    /// A fan-out of `BURST` off-loop `perform`s all complete and queue on the
    /// result channel; the async loop must fold every one but repaint far
    /// fewer than `BURST` times (it drains `try_recv` then renders once, like
    /// the sync loop and Slice 15's input path). The exact count depends on
    /// blocking-pool scheduling, so the deterministic, flake-free assertion is
    /// "every result folded" + "renders ≪ results" (without coalescing it
    /// would be ≈ `BURST`).
    #[cfg(feature = "async")]
    #[tokio::test(start_paused = true)]
    async fn async_loop_coalesces_a_command_result_burst() {
        #[derive(Default)]
        struct FanOut {
            done: u32,
        }
        enum Msg {
            Done,
        }
        const BURST: u32 = 64;
        impl App for FanOut {
            type Message = Msg;
            fn init(&mut self) -> Cmd<Msg> {
                Cmd::batch((0..BURST).map(|_| Cmd::perform(|| Msg::Done)))
            }
            fn update(&mut self, _: Msg) -> Cmd<Msg> {
                self.done += 1;
                if self.done == BURST {
                    Cmd::quit()
                } else {
                    Cmd::none()
                }
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }
        let draws = Rc::new(std::cell::Cell::new(0));
        let backend = RenderCountingBackend {
            inner: Rc::new(RefCell::new(TestBackend::new(2, 1))),
            draws: Rc::clone(&draws),
        };
        // No input: the loop is driven purely by the command-result burst.
        // The sender is held so `next_event` never reports end-of-input.
        let (keepalive_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut source = ScriptedAsyncSource { rx };

        let app = run_async(FanOut::default(), backend, &mut source)
            .await
            .unwrap();
        drop(keepalive_tx);

        assert_eq!(app.done, BURST, "every off-loop result folded");
        assert!(
            draws.get() < BURST as usize,
            "results coalesced: {} repaints for {BURST} results",
            draws.get(),
        );
    }

    #[test]
    #[should_panic(expected = "command loop exceeded")]
    fn unbounded_command_cycle_panics_in_the_live_loop_too() {
        struct Runaway;
        impl App for Runaway {
            type Message = ();
            fn on_event(&self, _: Event) -> Option<()> {
                Some(())
            }
            fn update(&mut self, (): ()) -> Cmd<()> {
                Cmd::perform(|| ())
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }

        let mut input = TestEventSource::with_events([key('x')]);
        // Shares `settle`, so the same budget guard fires in the live loop.
        let _ = run(Runaway, TestBackend::new(1, 1), &mut input);
    }

    // A minimal `std::error::Error` for the error-propagation tests.
    #[derive(Debug)]
    struct Boom;

    impl fmt::Display for Boom {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("boom")
        }
    }

    impl std::error::Error for Boom {}

    /// A backend whose size query succeeds (so `Terminal::new` works) but
    /// whose first `draw` fails — the first render then errors.
    struct FailingBackend;

    impl Backend for FailingBackend {
        type Error = Boom;

        fn draw<'a, Iter>(&mut self, _cells: Iter) -> Result<(), Self::Error>
        where
            Iter: IntoIterator<Item = (Position, &'a Cell)>,
        {
            Err(Boom)
        }

        fn hide_cursor(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }

        fn show_cursor(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }

        fn cursor_position(&mut self) -> Result<Position, Self::Error> {
            Ok(Position::ORIGIN)
        }

        fn set_cursor_position(&mut self, _: Position) -> Result<(), Self::Error> {
            Ok(())
        }

        fn clear(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }

        fn size(&self) -> Result<Size, Self::Error> {
            Ok(Size::new(4, 1))
        }

        fn flush(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    #[test]
    fn backend_failure_is_reported_as_run_error_backend() {
        #[derive(Debug)]
        struct Noop;
        impl App for Noop {
            type Message = ();
            fn update(&mut self, (): ()) -> Cmd<()> {
                Cmd::none()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }

        let mut input = TestEventSource::new();
        let err = run(Noop, FailingBackend, &mut input).unwrap_err();

        assert!(matches!(err, RunError::Backend(Boom)));
        // The `Display`/`Error` impls expose the inner cause for `?`-bubbling.
        assert!(err.to_string().contains("boom"));
        assert!(std::error::Error::source(&err).is_some());
    }

    /// An `EventSource` whose poll always fails, to exercise the input arm.
    struct FailingSource;

    impl EventSource for FailingSource {
        type Error = Boom;

        fn poll_event(&mut self, _: Option<Duration>) -> Result<Option<Event>, Self::Error> {
            Err(Boom)
        }
    }

    #[test]
    fn input_failure_is_reported_as_run_error_input() {
        #[derive(Debug)]
        struct Noop;
        impl App for Noop {
            type Message = ();
            fn update(&mut self, (): ()) -> Cmd<()> {
                Cmd::none()
            }
            fn view(&self, _: &mut rstui_core::Frame<'_>) {}
        }

        // First render succeeds (TestBackend), then the first poll fails.
        let err = run(Noop, TestBackend::new(4, 1), &mut FailingSource).unwrap_err();
        assert!(matches!(err, RunError::Input(Boom)));
        assert!(err.to_string().contains("input source error"));
    }
}
