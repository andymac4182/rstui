//! A bounded stream of local build events. Replace `produce` with a socket or log reader.
use rstui::{core::InlineText, prelude::*, widgets::StatusBar};
use std::{cell::RefCell, num::NonZeroUsize, time::Duration};
use tokio::{
    sync::watch,
    time::{MissedTickBehavior, interval},
};

const HISTORY: usize = 65_536;
const PACKET: u64 = 100;
const ACTIONS: [&str; 6] = [
    "picked up job",
    "restored cache",
    "ran unit tests",
    "built package",
    "checked artifacts",
    "published report",
];

struct Record(InlineText<80>);

impl Record {
    fn new(id: u64) -> Self {
        let step = (id - 1) % 6;
        let job = (id - 1) / 6;
        Self(InlineText::new(format_args!(
            "  {id:09}   worker-{:02}   job {:06}   {}",
            job % 32 + 1,
            job + 1,
            ACTIONS[step as usize]
        )))
    }
}

impl FeedEntry for Record {
    fn row(&self) -> MessageRow<'_> {
        MessageRow::Post {
            heading: "",
            text: &self.0,
        }
    }
}

pub(crate) enum Msg {
    Received(u64),
    Scroll(isize),
    Latest,
    Pause,
    Quit,
}

pub(crate) struct Live {
    // Only viewport preparation needs interior mutability during a draw.
    history: RefCell<FeedHistory<Record>>,
    received: u64,
    paused: watch::Sender<bool>,
}

impl Live {
    pub(crate) fn new(paused: watch::Sender<bool>) -> Self {
        Self {
            history: RefCell::new(FeedHistory::new(HISTORY)),
            received: 0,
            paused,
        }
    }
}

impl App for Live {
    type Message = Msg;

    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(key) if key.is_press() => match key.code {
                KeyCode::Char('q') | KeyCode::Esc => Some(Msg::Quit),
                KeyCode::Char(' ') if key.kind == KeyEventKind::Press => Some(Msg::Pause),
                KeyCode::Up => Some(Msg::Scroll(-1)),
                KeyCode::Down => Some(Msg::Scroll(1)),
                KeyCode::PageUp => Some(Msg::Scroll(-20)),
                KeyCode::PageDown => Some(Msg::Scroll(20)),
                KeyCode::End => Some(Msg::Latest),
                _ => None,
            },
            Event::Mouse(m) => match m.kind {
                MouseEventKind::ScrollUp => Some(Msg::Scroll(-3)),
                MouseEventKind::ScrollDown => Some(Msg::Scroll(3)),
                _ => None,
            },
            _ => None,
        }
    }

    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        let history = self.history.get_mut();
        match msg {
            Msg::Received(id) => {
                self.received += 1;
                debug_assert_eq!(self.received, id);
                history.push(Record::new(id));
            }
            Msg::Scroll(lines) => history.scroll_by(lines),
            Msg::Latest => history.latest(),
            Msg::Pause => self.paused.send_modify(|p| *p = !*p),
            Msg::Quit => return Cmd::quit(),
        }
        Cmd::none()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.is_empty() {
            return;
        }
        let mut history = self.history.borrow_mut();
        let strip = Style::new().fg(Color::White).bg(Color::DarkGray);
        let (state, tint) = if *self.paused.borrow() {
            (" PAUSED ", Color::Yellow)
        } else if history.following() {
            (" LIVE ", Color::LightGreen)
        } else {
            (" BROWSING ", Color::LightCyan)
        };
        let count = InlineText::<64>::new(format_args!(
            " {} received   {} retained ",
            self.received,
            history.len()
        ));
        StatusBar::render_spans(
            Rect::new(area.x, area.y, area.width, 1),
            frame.buffer_mut(),
            strip,
            [
                &[
                    Span::styled(state, Style::new().bg(tint).fg(Color::Black)),
                    Span::raw(count.as_str()),
                ],
                &[],
                &[Span::raw(" Build stream   32 workers ")],
            ],
        );
        let body = Rect::new(
            area.x,
            area.y.saturating_add(1),
            area.width,
            area.height.saturating_sub(2),
        );
        history.prepare(body.width, body.height);
        frame.render_widget(
            MessageFeed::new(&history).latest_label("End  Jump to latest"),
            body,
        );
        if area.height > 1 {
            let footer = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            let pause = if *self.paused.borrow() {
                " Space  Resume "
            } else {
                " Space  Pause "
            };
            StatusBar::render_spans(
                footer,
                frame.buffer_mut(),
                strip,
                [
                    &[Span::raw(pause), Span::raw("   ↑ ↓  Scroll    End  Latest")],
                    &[],
                    &[Span::raw(" q  Quit ")],
                ],
            );
        }
    }
}

// One hundred updates every ten milliseconds. Backpressure slows the
// generator instead of dropping records. Already queued messages can still
// arrive just after pausing.
async fn produce(tx: MessageSender<Msg>, mut paused: watch::Receiver<bool>) {
    let mut timer = interval(Duration::from_millis(10));
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut id = 0;
    loop {
        timer.tick().await;
        if paused.wait_for(|paused| !*paused).await.is_err() {
            return;
        }
        for _ in 0..PACKET {
            id += 1;
            if tx.send(Msg::Received(id)).await.is_err() {
                return;
            }
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::new(512).unwrap());
    let (pause, rx) = watch::channel(false);
    let producer = tokio::spawn(produce(tx, rx));
    // Release the pause handle and the queue before joining. The producer
    // might be waiting for permission to run or for an empty slot.
    let result = rstui::run_async_with_inbox(Live::new(pause), &mut inbox)
        .await
        .map(drop);
    drop(inbox);
    producer.await?;
    result?;
    Ok(())
}

#[test]
fn browsing_keeps_its_place_and_end_resumes_the_tail() {
    let (pause, rx) = watch::channel(false);
    let mut app = Live::new(pause);
    for id in 1..=50 {
        let _ = app.update(Msg::Received(id));
    }
    let mut ui = Harness::new(app, 100, 10);
    assert!(ui.snapshot().contains("000000050"));
    ui.handle(Event::Key(KeyCode::PageUp.into()));
    let start = ui.app().history.borrow().offset();
    assert!(ui.snapshot().contains("BROWSING"));
    ui.message(Msg::Received(51));
    assert_eq!(ui.app().history.borrow().offset(), start);
    assert!(!ui.snapshot().contains("000000051"));
    ui.handle(Event::Key(KeyCode::End.into()));
    assert!(ui.snapshot().contains("000000051"));
    ui.resize(10, 1);
    ui.handle(Event::Key(KeyEvent::char(' ')));
    assert!(*rx.borrow());
    ui.resize(100, 10);
    assert!(ui.snapshot().contains("PAUSED"));
    ui.handle(Event::Key(KeyEvent::char(' ')));
    assert!(!*rx.borrow());
    ui.handle(Event::Key(KeyEvent::char('q')));
    assert!(!ui.is_running());
}

#[test]
fn old_events_leave_in_order_without_growing_history() {
    let (pause, _) = watch::channel(false);
    let mut app = Live::new(pause);
    for id in 1..=HISTORY as u64 + 5 {
        let _ = app.update(Msg::Received(id));
    }
    let history = app.history.get_mut();
    assert_eq!(history.len(), HISTORY);
    assert!(history.get(0).unwrap().0.starts_with("  000000006"));
    assert!(
        history
            .get(HISTORY - 1)
            .unwrap()
            .0
            .starts_with("  000065541")
    );
}

#[tokio::test]
async fn producer_exits_on_a_full_queue_or_a_closed_pause_control() {
    for is_paused in [false, true] {
        let (pause, rx) = watch::channel(is_paused);
        let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::MIN);
        let task = tokio::spawn(produce(tx, rx));
        if is_paused {
            drop(pause);
        } else {
            assert!(matches!(inbox.recv().await, Some(Msg::Received(1))));
            assert!(matches!(inbox.recv().await, Some(Msg::Received(2))));
            drop(inbox);
        }
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    }
}
