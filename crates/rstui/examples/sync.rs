//! Queue votes offline, retry a conflict and inspect the two JSON files.
//! Run with "cargo run -p rstui --example sync -- ./votes".

use rstui::{core::format_inline, data::Mutation, prelude::*};
use std::{
    cell::Cell as Slot,
    path::Path,
    time::{Duration, Instant},
};

type Edits = SyncQueue<u64, u8, &'static str>;
type Votes = Collection<u64, u8>;

struct Board {
    edits: Edits,
    receiver: Document,
    last: u64,
    accepted: usize,
    conflict: bool,
    notice: &'static str,
    closing: bool,
    timer: Option<Instant>,
    panel: Slot<Rect>,
}
enum Msg {
    Key(KeyCode),
    Action(SyncAction, Option<DiscardPermit>),
    Reply(SyncReply<usize, &'static str>),
    Wake(Instant),
}

// The peer is a second local document. Replay recognizes the same operation
// across restarts, even if the app missed the previous acknowledgment.
fn receive(doc: &Document, job: &Mutation<u64, u8>) -> Result<usize, SyncFailure<&'static str>> {
    let (votes, revision) = doc
        .load::<Votes>()
        .map_err(|_| SyncFailure::Rejected("Cannot read the local receiver"))?;
    let mut votes = votes.unwrap_or_default();
    if let Some(old) = votes.get(&job.id) {
        if *old != job.value {
            return Err(SyncFailure::Conflict(
                "Operation ID already has a different vote",
            ));
        }
    } else {
        votes.insert(job.id, job.value);
        revision.save(&votes).map_err(|e| match e {
            DataError::Conflict => {
                SyncFailure::Conflict("Receiver changed. Retry after reviewing the file.")
            }
            _ => SyncFailure::Transient("Cannot save the received votes"),
        })?;
    }
    Ok(votes.len())
}

impl Board {
    fn open(dir: &Path) -> Result<Self, DataError> {
        let pending = Document::json(JsonFile::new(dir.join("pending.json"), 1));
        let receiver = Document::json(JsonFile::new(dir.join("accepted.json"), 1));
        let mut edits = Edits::load(
            &pending,
            1024,
            Retry {
                retries: 2,
                initial: Duration::from_secs(1),
                max: Duration::from_secs(5),
            },
        )?;
        edits.set_online(false);
        let votes = receiver.load::<Votes>()?.0.unwrap_or_default();
        let last = votes
            .rows()
            .iter()
            .map(|p| p.0)
            .chain(edits.queue().pending().map(|p| p.id))
            .max()
            .unwrap_or(0);
        Ok(Self {
            edits,
            receiver,
            last,
            accepted: votes.len(),
            conflict: false,
            notice: "Vote with 1–3, then press o to connect.",
            closing: false,
            timer: None,
            panel: Slot::new(Rect::ZERO),
        })
    }

    fn schedule(&mut self, now: Instant) -> Cmd<Msg> {
        if self.closing && self.edits.can_close() {
            return Cmd::quit();
        }
        if let Some(work) = self.edits.poll(now) {
            let peer = self.receiver.clone();
            let conflict =
                matches!(work, SyncWork::Deliver(_)) && std::mem::take(&mut self.conflict);
            return work.command(
                move |job| {
                    if conflict {
                        return Err(SyncFailure::Conflict(
                            "Example conflict. Retry to resend, or review and discard.",
                        ));
                    }
                    receive(&peer, job)
                },
                Msg::Reply,
            );
        }
        if let Some(deadline) = self.edits.deadline() {
            if self.timer != Some(deadline) {
                self.timer = Some(deadline);
                return Cmd::tick(deadline.saturating_duration_since(now), move || {
                    Msg::Wake(deadline)
                });
            }
        }
        Cmd::none()
    }

    fn panel(&self) -> SyncStatus<'_> {
        let detail = if self.edits.checkpoint_failure().is_some() {
            self.notice
        } else if self.edits.confirmation().is_some() {
            "Only the first queued vote will be removed."
        } else {
            self.edits.failure().map_or(self.notice, |e| *e.detail())
        };
        sync_status(&self.edits, Instant::now(), detail)
    }
}

impl App for Board {
    type Message = Msg;
    fn on_event(&self, event: Event) -> Option<Msg> {
        let action = |a| Msg::Action(a, self.edits.confirmation());
        match event {
            Event::Key(k) if k.kind == KeyEventKind::Press && k.modifiers == KeyModifiers::NONE => {
                self.panel().key(k).map(action).or(Some(Msg::Key(k.code)))
            }
            Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => self
                .panel()
                .hit_test(self.panel.get(), m.position)
                .map(action),
            _ => None,
        }
    }

    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        let mut now = Instant::now();
        use KeyCode::Char;
        match msg {
            Msg::Key(Char('q')) => {
                if self.edits.can_close() {
                    return Cmd::quit();
                }
                self.edits.set_online(false);
                self.closing = true;
            }
            Msg::Key(Char('x')) if self.closing && self.edits.checkpoint_failure().is_some() => {
                return Cmd::quit();
            }
            Msg::Key(Char('o')) if !self.closing => {
                self.edits.set_online(!self.edits.online());
                self.notice = if self.edits.online() {
                    "Delivering saved edits"
                } else {
                    "Changes will stay on this device"
                };
            }
            Msg::Key(Char('c')) if !self.closing => {
                self.conflict = !self.conflict;
            }
            Msg::Key(Char(n @ '1'..='3')) if !self.closing => {
                let Some(key) = self.last.checked_add(1) else {
                    self.notice = "Vote IDs exhausted";
                    return Cmd::none();
                };
                self.notice = if self.edits.enqueue(key, n as u8 - b'0').is_ok() {
                    self.last = key;
                    "Vote queued"
                } else {
                    "The queue is full. Reconnect before adding another vote."
                };
            }
            Msg::Action(action, permit) => match (action, permit) {
                (SyncAction::Retry, _) => {
                    self.edits.retry();
                }
                (SyncAction::Discard, None) => {
                    self.edits.request_discard();
                }
                (SyncAction::Keep, Some(p)) => {
                    self.edits.cancel_discard(p);
                }
                (SyncAction::Confirm, Some(p)) if self.edits.confirm_discard(p).is_some() => {
                    self.notice = "Removed one vote";
                }
                _ => {}
            },
            Msg::Reply(reply) => match self.edits.apply(reply, now) {
                Ok(SyncOutcome::Accepted(total)) => {
                    self.accepted = total;
                    self.notice = "Peer accepted vote";
                }
                Err(DataError::Conflict | DataError::DirectorySync(_)) => {
                    self.notice = "Review pending.json before reopening. Local state may differ.";
                }
                Err(_) => {
                    self.notice = "Cannot checkpoint. Check write access and retry.";
                }
                _ => {}
            },
            Msg::Wake(deadline) if self.timer == Some(deadline) => {
                // The deterministic harness completes timer effects inline.
                // Treat the requested deadline as reached in either driver.
                now = now.max(deadline);
                self.timer = None;
            }
            _ => return Cmd::none(),
        }
        self.schedule(now)
    }

    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let block = Block::bordered().title_str(" Offline votes ");
        let r = block.inner(area);
        frame.render_widget(block, area);
        let line = |n: u16| Rect::new(r.x, r.y.saturating_add(n), r.width, u16::from(n < r.height));
        let title = format_inline!(
            "{} accepted   {}   {}",
            self.accepted,
            if self.edits.online() {
                "Connected"
            } else {
                "Disconnected"
            },
            if self.conflict {
                "Next delivery will conflict"
            } else {
                ""
            }
        );
        frame.render_widget(title.as_str(), line(0));
        let hint = if self.closing && self.edits.checkpoint_failure().is_some() {
            "[x] Exit without saving  •  Unsaved votes will be lost"
        } else if self.closing {
            "Saving before exit…"
        } else {
            "[1–3] Vote   [o] Connect / disconnect   [c] Test conflict   [q] Quit"
        };
        frame.render_widget(hint, line(1));
        let panel = Rect::new(
            r.x,
            r.y.saturating_add(3),
            r.width,
            r.height.saturating_sub(3).min(3),
        );
        self.panel.set(panel);
        frame.render_widget(self.panel(), panel);
        frame.render_widget("Pending votes", line(7));
        for (i, job) in self
            .edits
            .queue()
            .pending()
            .take(usize::from(r.height.saturating_sub(8)))
            .enumerate()
        {
            let label = format_inline!(
                "  #{:<6}  choice {}    {} attempts",
                job.id,
                job.value,
                job.attempts
            );
            frame.render_widget(label.as_str(), line(8 + i as u16));
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args_os().nth(1).unwrap_or_else(|| "votes".into());
    let app = Board::open(Path::new(&dir))?;
    rstui::run(app)?;
    Ok(())
}

#[test]
fn offline_restart_conflict_replay_and_discard() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Harness::new(Board::open(dir.path()).unwrap(), 400, 120);
    let press = |h: &mut Harness<Board>, ch| h.handle(KeyEvent::char(ch).into());
    let mut app = open();
    for key in ['1', '2', 'q'] {
        press(&mut app, key);
    }
    assert!(!app.is_running());
    let mut app = open();
    assert!(app.snapshot().contains("2 pending"));
    for key in ['c', 'o'] {
        press(&mut app, key);
    }
    assert!(app.snapshot().contains("Conflict"));
    press(&mut app, 'd');
    assert!(app.snapshot().contains("Discard this edit?"));
    press(&mut app, 'n');
    assert_eq!(app.app().edits.queue().len(), 2);
    press(&mut app, 'r');
    assert_eq!(app.app().accepted, 2);
    assert!(app.snapshot().contains("Synced"));
    for key in ['c', '3', 'd', 'y'] {
        press(&mut app, key);
    }
    assert!(app.app().edits.can_close());
    let app = open();
    assert_eq!(app.app().accepted, 2);
    assert!(app.app().edits.queue().is_empty());
    let previous = Mutation {
        id: 1,
        value: 1,
        attempts: 2,
    };
    assert_eq!(receive(&app.app().receiver, &previous), Ok(2));
}

#[test]
fn inline_timer_retries_exhaust_without_busy_looping() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = Harness::new(Board::open(dir.path()).unwrap(), 80, 15);
    app.handle(KeyEvent::char('1').into());
    // A one-byte document limit prevents persisting the first received vote.
    let target = dir.path().join("blocked");
    let mut model = Board::open(dir.path()).unwrap();
    model.receiver = Document::json(JsonFile::new(&target, 1).with_limit(1));
    let mut app = Harness::new(model, 80, 15);
    app.handle(KeyEvent::char('o').into());
    assert_eq!(
        app.app().edits.queue().pending().next().unwrap().attempts,
        3
    );
    assert!(app.app().edits.deadline().is_none());
    assert!(app.app().edits.can_close());
}
