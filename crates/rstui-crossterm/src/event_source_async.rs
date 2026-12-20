//! The crossterm [`AsyncEventSource`], with unmodeled input
//! skipped — the async dual of [`CrosstermEventSource`](crate::CrosstermEventSource).
//!
//! Available only with the `async` cargo feature (ADR 0011). On Unix with
//! a terminal on stdin a worker waits for readiness. On macOS the raw-mode
//! reader uses kqueue by default. Setting `RSTUI_KQUEUE_INPUT=0` or a
//! failure to set up kqueue selects the ordinary Unix worker.
//! Other configurations use
//! [`EventStream`](crossterm::event::EventStream). Both paths translate
//! each native event through the already-tested [`from_crossterm`] map, so the
//! deterministic event vocabulary is unchanged: this is the *only* extra
//! surface async adds on the input side, and even it is unit-tested in memory
//! with a scripted stream (no TTY).
//!
//! It implements [`rstui_runtime::AsyncEventSource`], so the same
//! `rstui_runtime::run_async` `tokio::select!` loop the headless async tests
//! drive runs an unmodified [`App`](https://docs.rs/rstui-runtime) live over a
//! [`TerminalGuard`](crate::TerminalGuard) + this source — see
//! [`run_app_async`](crate::run_app_async).
//!
//! # Unmodeled input is skipped, not end-of-stream
//!
//! Like the sync source's *blocking* mode, an event rstui deliberately does
//! not model (a Kitty-only `CapsLock`, …) maps to `None` from
//! [`from_crossterm`] and is **skipped** — the loop reads the next stream item
//! rather than reporting it. `Ok(None)` is reserved for its single, correct
//! meaning: the stream **ended** (terminal closed). Returning `Ok(None)` for
//! an unmodeled key would make `run_async` treat a CapsLock press as
//! end-of-input and quit the app — the same bug the sync source documents.
//!
//! # Cancel-safety
//!
//! [`AsyncEventSource::next_event`] must be cancel-safe (a `tokio::select!`
//! drops the losing branch's future). On a pending read,
//! a worker waits for input on another thread.
//! The subscription and its waker live in the source, so the next arm
//! can resume the read without losing input or competing for that lock.
//!
//! # Testability: the one PTY-only surface is the real input source
//!
//! Mirroring [`CrosstermEventSource`](crate::CrosstermEventSource) being
//! generic over a private `RawEventReader`, this is generic over a private
//! `AsyncEventReader` stream seam. The real reader
//! ([`CrosstermEventStream`]) owns one input source for the terminal
//! device (ADR 0001 testing layer L4c); every decision branch — translate,
//! skip-unmodeled, error, end-of-stream — is asserted in memory against a
//! scripted reader with no terminal and no async runtime.

#[cfg(test)]
use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};

use rstui_core::event::Event;
use rstui_runtime::AsyncEventSource;

use crate::event::from_crossterm;

#[cfg(target_os = "macos")]
mod edge;

#[cfg(unix)]
mod tty;

/// crossterm's input `Stream`, abstracted so the source's decision logic is
/// unit-testable without a TTY (the async analog of the sync source's
/// `RawEventReader`).
///
/// One method: await the next native item — `Some(Ok(event))`,
/// `Some(Err(io))`, or `None` (stream ended). Kept private; the public
/// surface is just [`CrosstermAsyncEventSource::new`].
trait AsyncEventReader {
    /// Awaits the next native event from the underlying stream.
    fn next(
        &mut self,
    ) -> impl std::future::Future<Output = Option<io::Result<crossterm::event::Event>>> + Send;
}

/// Native input for [`CrosstermAsyncEventSource`]. On Unix TTYs, keep
/// decoding on the UI thread and delegate only the wait for new input.
/// A raw terminal uses the same reader settings as
/// [`CrosstermEventSource::prepare`](crate::CrosstermEventSource::prepare).
/// A redirected stdin or unavailable watcher uses crossterm's stream.
#[derive(Debug)]
pub struct CrosstermEventStream(Driver);

#[derive(Debug)]
enum Driver {
    #[cfg(target_os = "macos")]
    Edge(edge::Watch),
    #[cfg(unix)]
    Terminal(tty::Watch),
    Stream {
        inner: crossterm::event::EventStream,
        subscription: Subscription,
    },
}

impl Default for CrosstermEventStream {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        if std::env::var_os("RSTUI_KQUEUE_INPUT").as_deref() != Some(std::ffi::OsStr::new("0")) {
            if let Ok(watch) = edge::Watch::start() {
                return Self(Driver::Edge(watch));
            }
        }

        #[cfg(unix)]
        if let Ok(watch) = tty::Watch::start() {
            return Self(Driver::Terminal(watch));
        }
        Self(Driver::Stream {
            inner: crossterm::event::EventStream::new(),
            subscription: Subscription::default(),
        })
    }
}

// If a timer or an inbox wakes the UI while crossterm's read thread
// holds the terminal lock, a speculative poll can contend on that lock.
// Keep the subscription across cancelled select arms. Poll the stream
// again only when its own waker fires. An already-buffered event still
// takes the direct path and doesn't register an additional waker.
#[derive(Debug, Default)]
struct Signal {
    ready: std::sync::atomic::AtomicBool,
    task: futures_util::task::AtomicWaker,
}

impl std::task::Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.ready.store(true, Ordering::Release);
        self.task.wake();
    }
}

#[derive(Debug)]
struct Subscription {
    signal: Arc<Signal>,
    waker: std::task::Waker,
    waiting: bool,
}

impl Default for Subscription {
    fn default() -> Self {
        let signal = Arc::new(Signal::default());
        Self {
            waker: std::task::Waker::from(signal.clone()),
            signal,
            waiting: false,
        }
    }
}

impl Subscription {
    fn poll<T>(
        &mut self,
        cx: &mut Context<'_>,
        mut poll: impl FnMut(&mut Context<'_>) -> Poll<T>,
    ) -> Poll<T> {
        loop {
            if self.waiting {
                // A new select arm may use a different task. Register
                // before checking the flag to cover a racing wakeup.
                self.signal.task.register(cx.waker());
                if !self.signal.ready.swap(false, Ordering::Acquire) {
                    return Poll::Pending;
                }
                self.signal.task.take();
                self.waiting = false;
            }
            match poll(&mut Context::from_waker(&self.waker)) {
                Poll::Ready(value) => return Poll::Ready(value),
                Poll::Pending => self.waiting = true,
            }
        }
    }
}

impl AsyncEventReader for CrosstermEventStream {
    fn next(
        &mut self,
    ) -> impl std::future::Future<Output = Option<io::Result<crossterm::event::Event>>> + Send {
        use futures_util::Stream;
        std::future::poll_fn(|cx| match &mut self.0 {
            #[cfg(unix)]
            Driver::Terminal(watch) => watch.next(cx),
            #[cfg(target_os = "macos")]
            Driver::Edge(watch) => watch.next(cx),
            Driver::Stream {
                inner,
                subscription,
            } => subscription.poll(cx, |cx| std::pin::Pin::new(&mut *inner).poll_next(cx)),
        })
    }
}

/// An [`AsyncEventSource`] reading a crossterm terminal and translating input
/// into rstui's [`Event`] vocabulary.
///
/// Construct it with [`new`](CrosstermAsyncEventSource::new) and hand it (with
/// a [`CrosstermBackend`](crate::CrosstermBackend) in a
/// [`TerminalGuard`](crate::TerminalGuard)) to `rstui_runtime::run_async`;
/// [`run_app_async`](crate::run_app_async) composes exactly that for you.
#[derive(Debug)]
pub struct CrosstermAsyncEventSource<R = CrosstermEventStream> {
    reader: R,
    first: Option<io::Result<Option<Event>>>,
}

impl CrosstermAsyncEventSource {
    /// A source reading the real crossterm terminal asynchronously.
    ///
    /// The only public constructor: the framework is zero-config here. The
    /// internal reader seam exists purely for the in-memory tests.
    #[must_use]
    pub fn new() -> Self {
        Self {
            reader: CrosstermEventStream::default(),
            first: None,
        }
    }
}

/// Concrete (not `#[derive]`d) so `CrosstermAsyncEventSource::default()`
/// resolves the reader to [`CrosstermEventStream`] with no annotation —
/// equivalent to [`new`](CrosstermAsyncEventSource::new).
impl Default for CrosstermAsyncEventSource {
    fn default() -> Self {
        Self::new()
    }
}

impl<R> CrosstermAsyncEventSource<R> {
    /// Builds a source over an arbitrary async reader — the in-memory test
    /// seam. Crate-internal: the public surface stays
    /// [`new`](CrosstermAsyncEventSource::new).
    #[cfg(test)]
    fn with_reader(reader: R) -> Self {
        Self {
            reader,
            first: None,
        }
    }
}

impl<R> CrosstermAsyncEventSource<R> {
    // Arm the stream during terminal setup. Poll once with the real
    // task waker, keeping any input that arrived before the first draw.
    pub(crate) async fn prepare(&mut self)
    where
        Self: AsyncEventSource<Error = io::Error>,
    {
        use std::future::{Future, poll_fn};
        use std::task::Poll;
        if self.first.is_none() {
            let ready = {
                let mut event = std::pin::pin!(self.next_event());
                poll_fn(|cx| Poll::Ready(event.as_mut().poll(cx))).await
            };
            if let Poll::Ready(item) = ready {
                self.first = Some(item);
            }
        }
    }
}

impl<R: AsyncEventReader + Send> AsyncEventSource for CrosstermAsyncEventSource<R> {
    type Error = io::Error;

    async fn next_event(&mut self) -> Result<Option<Event>, io::Error> {
        if let Some(event) = self.first.take() {
            return event;
        }
        loop {
            match self.reader.next().await {
                // A modeled event: translate and deliver.
                Some(Ok(native)) => {
                    if let Some(event) = from_crossterm(native) {
                        return Ok(Some(event));
                    }
                    // Unmodeled (Kitty-only CapsLock, …): skip and read on —
                    // *not* end-of-input (see the module docs).
                }
                Some(Err(error)) => return Err(error),
                // Stream ended for good: the one true meaning of `Ok(None)`.
                None => return Ok(None),
            }
        }
    }
}

/// A scripted `AsyncEventReader` for the in-memory tests: each `next` pops
/// the next queued item. No TTY, no async runtime — every item is immediately
/// ready, so the decision logic is driven deterministically.
#[cfg(test)]
#[derive(Default)]
struct ScriptedReader {
    items: VecDeque<io::Result<crossterm::event::Event>>,
}

#[cfg(test)]
impl ScriptedReader {
    fn with<I>(items: I) -> Self
    where
        I: IntoIterator<Item = io::Result<crossterm::event::Event>>,
    {
        Self {
            items: items.into_iter().collect(),
        }
    }
}

#[cfg(test)]
impl AsyncEventReader for ScriptedReader {
    fn next(
        &mut self,
    ) -> impl std::future::Future<Output = Option<io::Result<crossterm::event::Event>>> + Send {
        let item = self.items.pop_front();
        async move { item }
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use crossterm::event::{
        Event as CtEvent, KeyCode as CtKeyCode, KeyEvent as CtKeyEvent,
        KeyModifiers as CtKeyModifiers,
    };
    use rstui_core::event::KeyCode;
    use rstui_core::geometry::Size;

    use super::*;

    /// Drives a future to completion with the stable no-op [`Waker`]. Sound
    /// here because the scripted reader's futures are always immediately
    /// `Ready`, so the loop converges in one poll — no runtime, no real
    /// waker, dependency-free and deterministic (the `unsafe`-free `unsafe`-
    /// forbidden workspace cannot hand-roll a `RawWaker`, and need not).
    fn block_on<F: Future>(future: F) -> F::Output {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut future = pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
        }
    }

    fn ct_char(c: char) -> CtEvent {
        CtEvent::Key(CtKeyEvent::new(CtKeyCode::Char(c), CtKeyModifiers::NONE))
    }

    /// A native event rstui does not model — `from_crossterm` drops it; it
    /// must be skipped, never reported as end-of-stream.
    fn ct_unmodeled() -> CtEvent {
        CtEvent::Key(CtKeyEvent::new(CtKeyCode::CapsLock, CtKeyModifiers::NONE))
    }

    #[test]
    fn preparing_twice_preserves_input_order_errors_and_end_of_stream() {
        let mut src = CrosstermAsyncEventSource::with_reader(ScriptedReader::with([
            Ok(ct_unmodeled()),
            Ok(ct_char('a')),
            Ok(ct_char('b')),
            Err(io::Error::from(io::ErrorKind::BrokenPipe)),
        ]));
        for expected in ['a', 'b'] {
            block_on(src.prepare());
            block_on(src.prepare());
            let e = block_on(src.next_event()).unwrap().unwrap();
            assert_eq!(e.as_key_press().unwrap().code, KeyCode::Char(expected));
        }
        block_on(src.prepare());
        assert_eq!(
            block_on(src.next_event()).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        block_on(src.prepare());
        assert!(block_on(src.next_event()).unwrap().is_none());
    }

    #[test]
    fn pending_reader_waits_for_its_wake_and_notifies_the_latest_task() {
        use std::sync::atomic::AtomicUsize;
        #[derive(Default)]
        struct Count(AtomicUsize);
        impl std::task::Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let old = Arc::new(Count::default());
        let next = Arc::new(Count::default());
        let (a, b) = (Waker::from(old.clone()), Waker::from(next.clone()));
        let mut sub = Subscription::default();
        let mut notification = None;
        let r = sub.poll(&mut Context::from_waker(&a), |cx| {
            notification = Some(cx.waker().clone());
            Poll::<usize>::Pending
        });
        assert!(r.is_pending());
        let mut cx = Context::from_waker(&b);
        for _ in 0..128 {
            let result: Poll<()> = sub.poll(&mut cx, |_| panic!("contended with reader"));
            assert!(result.is_pending());
        }
        notification.unwrap().wake();
        assert_eq!(old.0.load(Ordering::Relaxed), 0);
        assert_eq!(next.0.load(Ordering::Relaxed), 1);
        assert_eq!(sub.poll(&mut cx, |_| Poll::Ready(1)), Poll::Ready(1));
        // Extra buffered reports should be available immediately.
        assert_eq!(sub.poll(&mut cx, |_| Poll::Ready(2)), Poll::Ready(2));
    }

    #[test]
    fn notification_before_registration_is_not_lost() {
        let mut sub = Subscription::default();
        let mut calls = 0;
        let out = sub.poll(&mut Context::from_waker(Waker::noop()), |cx| {
            calls += 1;
            if calls == 1 {
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(42)
            }
        });
        assert_eq!(out, Poll::Ready(42));
        assert_eq!(calls, 2);
    }
    #[test]
    fn translates_a_modeled_event() {
        let mut src =
            CrosstermAsyncEventSource::with_reader(ScriptedReader::with([Ok(ct_char('k'))]));
        let event = block_on(src.next_event()).unwrap().expect("an event");
        assert_eq!(event.as_key_press().unwrap().code, KeyCode::Char('k'));
    }

    #[test]
    fn skips_unmodeled_input_then_returns_the_next_modeled_event() {
        // Two unmodeled events are skipped and the modeled one delivered — it
        // must NOT surface `Ok(None)` (which `run_async` treats as stop).
        let mut src = CrosstermAsyncEventSource::with_reader(ScriptedReader::with([
            Ok(ct_unmodeled()),
            Ok(ct_unmodeled()),
            Ok(ct_char('a')),
        ]));
        let event = block_on(src.next_event())
            .unwrap()
            .expect("a modeled event");
        assert_eq!(event.as_key_press().unwrap().code, KeyCode::Char('a'));
    }

    #[test]
    fn a_drained_stream_is_end_of_input() {
        let mut src = CrosstermAsyncEventSource::with_reader(ScriptedReader::default());
        assert_eq!(block_on(src.next_event()).unwrap(), None);
    }

    #[test]
    fn a_read_error_propagates_rather_than_ending_input() {
        let mut src = CrosstermAsyncEventSource::with_reader(ScriptedReader::with([Err(
            io::Error::other("device gone"),
        )]));
        let err = block_on(src.next_event()).unwrap_err();
        assert_eq!(err.to_string(), "device gone");
    }

    #[test]
    fn non_key_events_pass_through() {
        let mut src = CrosstermAsyncEventSource::with_reader(ScriptedReader::with([Ok(
            CtEvent::Resize(80, 24),
        )]));
        assert_eq!(
            block_on(src.next_event()).unwrap(),
            Some(Event::Resize(Size::new(80, 24))),
        );
    }

    /// The type is a real [`AsyncEventSource`], so `rstui_runtime::run_async`
    /// accepts it. Asserted through the scripted seam: the public `new()` /
    /// `Default` construct a real `crossterm::event::EventStream`, which
    /// initializes the process-global terminal reader and so is the L4c
    /// PTY-only surface (constructing it with no TTY panics — the same reason
    /// the sync source documents its real reader as untestable). The trait
    /// bound is what matters, and it is proven here with no terminal.
    #[test]
    fn the_scripted_seam_is_a_usable_async_event_source() {
        fn assert_async_source<S: AsyncEventSource>(_: &S) {}
        assert_async_source(&CrosstermAsyncEventSource::with_reader(
            ScriptedReader::default(),
        ));
    }
}
