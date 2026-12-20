//! An independent source of synthetic chat posts. Every post goes through
//! the same bounded queue a real transport task would use.

use super::{Chat, Msg, RATE, sample};
use rstui_runtime::{App, Cmd, Event, Frame, FrameObserver, MessageInbox, MessageSender};
use std::num::NonZeroUsize;
use std::sync::{
    Barrier,
    atomic::{AtomicBool, Ordering},
    mpsc::TrySendError,
};
use std::thread;
use std::time::{Duration, Instant};

const CAPACITY: usize = 4096;
const SECOND: u128 = 1_000_000_000;

// Keep the source cursor on the producer. Never silently skip a post
// when the consumer has not yet freed a slot.
#[derive(Default)]
struct Source {
    sequence: u64,
    credit: u128,
    full: u64,
}

impl Source {
    fn advance(&mut self, elapsed: Duration, rooms: usize, sender: &MessageSender<Msg>) {
        self.credit += elapsed.as_nanos() * u128::from(RATE);
        for _ in 0..(self.credit / SECOND).min(CAPACITY as u128) {
            let sequence = self.sequence;
            let (room, author, text) = sample(sequence, rooms);
            match sender.try_send(Msg::Incoming {
                sequence,
                room,
                author,
                text,
            }) {
                Ok(()) => {
                    self.sequence += 1;
                    self.credit -= SECOND;
                }
                Err(TrySendError::Full(_)) => {
                    self.full += 1;
                    break;
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
    }
}

struct Live<'a> {
    chat: Chat,
    paused: &'a AtomicBool,
}

// There is no UI tick generating traffic in this mode. The worker
// remains independent of input handling, rendering and PTY writes.
impl App for Live<'_> {
    type Message = Msg;

    fn on_event(&self, event: Event) -> Option<Msg> {
        self.chat.on_event(event)
    }

    fn update(&mut self, message: Msg) -> Cmd<Msg> {
        let paused = self.chat.paused;
        let cmd = self.chat.update(message);
        if paused != self.chat.paused {
            self.paused.store(self.chat.paused, Ordering::Relaxed);
        }
        cmd
    }

    fn view(&self, frame: &mut Frame<'_>) {
        self.chat.view(frame);
    }
}

pub(super) struct Report {
    pub(super) received: u64,
    pub(super) queued: u64,
    pub(super) sent: u64,
    pub(super) full: u64,
    pub(super) elapsed: Duration,
}

pub(super) fn run(
    chat: Chat,
    observer: Option<&mut dyn FrameObserver>,
) -> Result<Report, Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let paused = AtomicBool::new(false);
    let ready = Barrier::new(2);
    thread::scope(|scope| {
        // The receiver lives inside the scope. An error or unwind closes it
        // before the scope joins the worker.
        let (sender, mut inbox) = MessageInbox::channel(NonZeroUsize::new(CAPACITY).unwrap());
        let rooms = chat.channels.len();
        let signal = &paused;
        let start = &ready;
        let worker = thread::Builder::new()
            .name("chat-feed".into())
            .spawn_scoped(scope, move || {
                let mut source = Source::default();
                start.wait();
                let mut last = Instant::now();
                while !sender.is_closed() {
                    let now = Instant::now();
                    if !signal.load(Ordering::Relaxed) {
                        source.advance(now - last, rooms, &sender);
                    }
                    last = now;
                    thread::sleep(Duration::from_millis(1));
                }
                source
            })?;
        let app = Live {
            chat,
            paused: &paused,
        };
        ready.wait();
        let began = Instant::now();
        let app = runtime.block_on(async {
            rstui_runtime::prepare_async_driver().await;
            let options = Default::default();
            if let Some(observer) = observer {
                rstui_crossterm::run_app_async_with_inbox_and_observer(
                    app, options, &mut inbox, observer,
                )
                .await
            } else {
                rstui_crossterm::run_app_async_with_inbox(app, options, &mut inbox).await
            }
        });
        let elapsed = began.elapsed();
        inbox.close();
        let source = worker.join().map_err(|_| "chat producer panicked")?;
        let mut app = app?;
        let received = app.chat.received;
        // Quitting ends repainting immediately. Account separately for
        // accepted posts that were waiting at shutdown.
        let queued = inbox.len() as u64;
        while let Ok(message) = inbox.try_recv() {
            let _ = app.update(message);
        }
        assert_eq!(received + queued, source.sequence);
        assert_eq!(app.chat.received, source.sequence);
        Ok(Report {
            received,
            queued,
            sent: source.sequence,
            full: source.full,
            elapsed,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::KeyCode;

    #[test]
    fn a_full_queue_keeps_order_credit_and_pause_state() {
        let signal = AtomicBool::new(false);
        let mut app = Live {
            chat: Chat::new(10),
            paused: &signal,
        };
        let (tx, mut rx) = MessageInbox::channel(NonZeroUsize::new(3).unwrap());
        let mut source = Source::default();
        source.advance(Duration::from_micros(5), 10, &tx);
        assert_eq!(rx.len(), 0);
        source.advance(Duration::from_micros(195), 10, &tx);
        assert_eq!((source.sequence, source.full, rx.len()), (3, 1, 3));
        for i in 1..=10 {
            let _ = app.update(rx.try_recv().unwrap());
            assert_eq!(app.chat.received, i);
            source.advance(Duration::ZERO, 10, &tx);
        }
        assert_eq!((source.sequence, source.credit, rx.len()), (10, 0, 0));
        assert!(app.tick_rate().is_none());
        for expected in [true, false] {
            let _ = app.update(Msg::Key(KeyCode::Char(' ')));
            assert_eq!(signal.load(Ordering::Relaxed), expected);
        }
        rx.close();
        source.advance(Duration::from_millis(10), 10, &tx);
        assert_eq!(source.sequence, 10);
    }
}
