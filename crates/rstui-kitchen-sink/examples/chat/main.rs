//! A local, simulated chat workspace. Run with --bench for an unpaced
//! full-screen load test, --check for the warmed frame budgets or --soak
//! for 5 million deliveries with message and history verification.
//! With the async feature, --inbox runs the interactive app with a
//! separate worker delivering each post through a bounded inbox.

#[cfg(feature = "async")]
mod inbox;
#[cfg(unix)]
#[path = "../measurement/input.rs"]
mod input;
#[path = "../measurement/mod.rs"]
mod measurement;
mod pointer;
mod soak;
#[cfg(test)]
mod tests;
mod view;

use rstui_data::ChannelHistory;
use std::cell::RefCell;
use std::time::{Duration, Instant};

use rstui_core::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, Rect};
use rstui_runtime::{App, Cmd, Event, FRAME_BUDGET, Frame};
use rstui_widgets::Drag;

#[cfg(test)]
use rstui_runtime::Harness;

const BATCH: usize = 50;
const CHANNELS: usize = 10_000;
// A 120-row Mac terminal shows 113 messages, with space to page back.
const HISTORY: usize = 128;
const BODY_BYTES: usize = 110;
const RATE: u64 = 50_000;
// Catch up after stalls without putting a large backlog in front of a
// mouse press. A normal 1 ms tick has only 50 messages.
const MAX_TICK: u64 = 256;
const USERS: [&str; 8] = ["maya", "leo", "nina", "kai", "ava", "theo", "sam", "you"];
const POSTS: [&str; 12] = [
    "First pass on the new sidebar is up for review.",
    "The migration finished. All regions are reporting.",
    "Does anyone have the link to the launch checklist?",
    "I'll take the next support shift.",
    "Just pushed the revised keyboard shortcuts.",
    "The build is green. Ready when you are.",
    "Thanks for the notes. Trying the smaller layout now.",
    "Can we pin the release schedule here?",
    "Saved a recording of the demo in the project folder.",
    "The new latency chart looks good on mobile.",
    "I'll pair on the importer after lunch.",
    "The staging workspace is ready for testing.",
];

// General gets 10 posts/s. All other posts rotate through the other
// rooms, including rooms far outside the viewport.
fn sample(n: u64, count: usize) -> (usize, usize, &'static str) {
    let room = if n % 5000 == 0 {
        0
    } else {
        1 + ((n - n / 5000 - 1) % (count - 1) as u64) as usize
    };
    (
        room,
        (n % 7) as usize,
        POSTS[(n % POSTS.len() as u64) as usize],
    )
}

// Copy the payload into the ring. The producer can immediately reuse its
// input buffer. Display only validated text and never forward control codes.
struct Post {
    id: std::num::NonZeroU64,
    author: u8,
    len: u8,
    body: [u8; BODY_BYTES],
}

impl Post {
    #[inline(always)]
    fn new(id: u64, author: usize, text: &str) -> Self {
        let mut len = text.len().min(BODY_BYTES);
        while !text.is_char_boundary(len) {
            len -= 1;
        }
        let mut body = [0; BODY_BYTES];
        body[..len].copy_from_slice(&text.as_bytes()[..len]);
        Self {
            id: std::num::NonZeroU64::new(id).expect("post ids start at one"),
            author: u8::try_from(author).expect("author index fits in a byte"),
            len: u8::try_from(len).expect("message length fits in a byte"),
            body,
        }
    }

    fn text(&self) -> &str {
        std::str::from_utf8(&self.body[..usize::from(self.len)])
            .expect("copied a complete UTF-8 prefix")
    }
}

struct Channel {
    name: rstui_core::InlineText<16>,
    unread: u32,
    shown: std::cell::Cell<u16>,
}

impl Channel {
    fn new(id: usize) -> Self {
        let name = match id {
            0 => "general".into(),
            1 => "announcements".into(),
            2 => "engineering".into(),
            3 => "design".into(),
            4 => "random".into(),
            _ => rstui_core::InlineText::new(format_args!("team-{id:04}")),
        };
        Self {
            name,
            unread: 0,
            shown: std::cell::Cell::new(0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Browse,
    Search,
    Compose,
}

enum Msg {
    Tick,
    Batch(usize),
    #[cfg(feature = "async")]
    Incoming {
        sequence: u64,
        room: usize,
        author: usize,
        text: &'static str,
    },
    Key(KeyCode),
    Paste(String),
    Pointer(MouseEvent),
    CancelPointer,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PaneKey {
    active: usize,
    last: Option<std::num::NonZeroU64>,
    scroll: usize,
    area: rstui_core::Rect,
    hint: bool,
}

// Bound badge checks to the intersection of the visible room list and
// changes since its last draw. Multiple room opens may share one frame.
#[derive(Clone, Copy)]
struct BadgeChanges {
    first: usize,
    end: usize,
}

impl BadgeChanges {
    const EMPTY: Self = Self {
        first: usize::MAX,
        end: 0,
    };

    fn mark(&mut self, id: usize) {
        self.first = self.first.min(id);
        self.end = self.end.max(id + 1);
    }
}

#[derive(Clone, Copy)]
struct CapturedRoom {
    id: usize,
    area: Rect,
}

struct Chat {
    badges: std::cell::Cell<BadgeChanges>,
    channels: Vec<Channel>,
    history: ChannelHistory<Post>,
    active: usize,
    pinned: Option<usize>,
    drag: Option<Drag<CapturedRoom>>,
    viewport: std::cell::Cell<Rect>,
    label: std::cell::Cell<Option<view::Underlay>>,
    // Number of newer posts below the viewport. Zero follows the live tail.
    scroll: usize,
    mode: Mode,
    draft: String,
    matches: Vec<usize>,
    selected: usize,
    received: u64,
    sent: u64,
    paused: bool,
    last: Option<Instant>,
    credit: u128,
    scratch: RefCell<String>,
    // Geometry changes also invalidate reuse in the terminal.
    controls: std::cell::Cell<Option<(view::Controls, u64)>>,
    pane: std::cell::Cell<Option<[Option<PaneKey>; 2]>>,
    // Upper bound on the length of any message body ever drawn, in bytes.
    // The transcript writes at most one cell per character.
    drawn_bytes: std::cell::Cell<u8>,
}

impl Chat {
    fn new(count: usize) -> Self {
        assert!(count >= 2);
        let mut chat = Self {
            badges: std::cell::Cell::new(BadgeChanges::EMPTY),
            history: ChannelHistory::new(count, HISTORY),
            channels: (0..count).map(Channel::new).collect(),
            active: 0,
            pinned: None,
            drag: None,
            viewport: std::cell::Cell::new(Rect::ZERO),
            label: std::cell::Cell::new(None),
            scroll: 0,
            mode: Mode::Browse,
            draft: String::with_capacity(BODY_BYTES),
            matches: Vec::with_capacity(count),
            selected: 0,
            received: 0,
            sent: 0,
            paused: false,
            last: None,
            credit: 0,
            scratch: RefCell::new(String::with_capacity(256)),
            controls: std::cell::Cell::new(None),
            pane: std::cell::Cell::new(None),
            drawn_bytes: std::cell::Cell::new(0),
        };
        for i in 0..HISTORY {
            chat.history.push(
                0,
                Post::new(i as u64 + 1, i % (USERS.len() - 1), POSTS[i % POSTS.len()]),
            );
        }
        chat
    }

    // A transport adapter can pass each decoded (channel id, author, body)
    // here on the reducer thread, then draw once for the whole batch.
    #[inline(always)]
    fn receive(&mut self, channel: usize, author: usize, body: &str) {
        self.received += 1;
        let room = &mut self.channels[channel];
        self.history.push(
            channel,
            Post::new(HISTORY as u64 + self.received + self.sent, author, body),
        );
        if channel != self.active {
            room.unread = room.unread.saturating_add(1);
            self.badges.get_mut().mark(channel);
        } else if self.scroll > 0 {
            self.scroll = (self.scroll + 1).min(self.history.channel(channel).len() - 1);
        }
    }

    fn ingest(&mut self, count: usize) {
        for _ in 0..count {
            let (room, author, text) = sample(self.received, self.channels.len());
            self.receive(room, author, text);
        }
    }

    fn hot_batch(&mut self, step: u32) {
        let start = self.received;
        let _ = self.update(Msg::Batch(BATCH - 1));
        self.receive(
            self.active,
            step as usize % 7,
            POSTS[step as usize % POSTS.len()],
        );
        assert_eq!(self.received - start, BATCH as u64);
    }

    fn advance(&mut self, now: Instant) {
        let Some(prev) = self.last.replace(now) else {
            return;
        };
        // Keep fractional messages and carry work across delayed ticks.
        // Limit one update so the UI stays interactive after a long stall.
        self.credit += (now - prev).as_nanos() * u128::from(RATE);
        let count = (self.credit / 1_000_000_000).min(u128::from(MAX_TICK));
        self.credit -= count * 1_000_000_000;
        self.ingest(count as usize);
    }

    fn open(&mut self, index: usize) {
        self.active = index;
        self.channels[index].unread = 0;
        self.badges.get_mut().mark(index);
        self.scroll = 0;
        self.mode = Mode::Browse;
        self.draft.clear();
    }

    fn filter(&mut self) {
        self.matches.clear();
        let needle = self.draft.trim_start_matches('#');
        self.matches.extend(
            self.channels
                .iter()
                .enumerate()
                .filter(|(_, ch)| ch.name.contains(needle))
                .map(|(id, _)| id),
        );
        self.selected = 0;
    }

    fn type_text(&mut self, text: &str) {
        if self.mode == Mode::Browse {
            return;
        }
        for mut ch in text.chars().filter(|c| !c.is_control()) {
            if self.draft.len() + ch.len_utf8() > BODY_BYTES {
                break;
            }
            if self.mode == Mode::Search {
                ch.make_ascii_lowercase();
            }
            self.draft.push(ch);
        }
        if self.mode == Mode::Search {
            self.filter();
        }
    }

    fn key(&mut self, key: KeyCode) -> Cmd<Msg> {
        use KeyCode::*;
        if self.drag.take().is_some() && key == Esc {
            return Cmd::none();
        }
        if self.mode != Mode::Browse {
            match key {
                Esc => {
                    self.mode = Mode::Browse;
                    self.draft.clear();
                }
                Up if self.mode == Mode::Search => self.selected = self.selected.saturating_sub(1),
                Down if self.mode == Mode::Search => {
                    self.selected = (self.selected + 1).min(self.matches.len().saturating_sub(1))
                }
                Enter if self.mode == Mode::Search => {
                    if let Some(&id) = self.matches.get(self.selected) {
                        self.open(id);
                    }
                }
                Enter if !self.draft.trim().is_empty() => {
                    self.sent += 1;
                    let id = HISTORY as u64 + self.received + self.sent;
                    self.history
                        .push(self.active, Post::new(id, USERS.len() - 1, &self.draft));
                    self.open(self.active);
                }
                Backspace => {
                    self.draft.pop();
                    if self.mode == Mode::Search {
                        self.filter();
                    }
                }
                Char(ch) => self.type_text(ch.encode_utf8(&mut [0; 4])),
                _ => {}
            }
            return Cmd::none();
        }
        match key {
            Char('p') => {
                self.pinned = if self.pinned.is_some() {
                    None
                } else {
                    Some(self.active)
                };
            }
            Char('q') | Esc => return Cmd::quit(),
            Char('/') => {
                self.mode = Mode::Search;
                self.filter();
            }
            Enter | Char('i') => self.mode = Mode::Compose,
            Up | Char('k') => self.open(self.active.saturating_sub(1)),
            Down | Char('j') => self.open((self.active + 1).min(self.channels.len() - 1)),
            Tab => {
                if let Some(id) = (1..self.channels.len())
                    .map(|i| (self.active + i) % self.channels.len())
                    .find(|&id| self.channels[id].unread > 0)
                {
                    self.open(id);
                }
            }
            PageUp => {
                self.scroll = (self.scroll + 10)
                    .min(self.history.channel(self.active).len().saturating_sub(1))
            }
            PageDown => self.scroll = self.scroll.saturating_sub(10),
            End => self.scroll = 0,
            Char(' ') => {
                self.paused = !self.paused;
                self.last = None;
            }
            _ => {}
        }
        Cmd::none()
    }
}

impl App for Chat {
    type Message = Msg;

    fn tick_rate(&self) -> Option<Duration> {
        (!self.paused).then_some(FRAME_BUDGET)
    }

    fn on_tick(&self) -> Option<Msg> {
        (!self.paused).then_some(Msg::Tick)
    }

    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Paste(text) => Some(Msg::Paste(text)),
            Event::FocusLost | Event::Resize(_) => Some(Msg::CancelPointer),
            Event::Mouse(m) if self.mode != Mode::Compose => match m.kind {
                MouseEventKind::ScrollUp if self.mode == Mode::Browse => {
                    Some(Msg::Key(KeyCode::PageUp))
                }
                MouseEventKind::ScrollDown if self.mode == Mode::Browse => {
                    Some(Msg::Key(KeyCode::PageDown))
                }
                MouseEventKind::Down(MouseButton::Left) => Some(Msg::Pointer(m)),
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
                    if self.drag.is_some() =>
                {
                    Some(Msg::Pointer(m))
                }
                _ => None,
            },
            _ => {
                let key = event.as_key_press()?;
                Some(
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.code == KeyCode::Char('c')
                    {
                        Msg::Quit
                    } else {
                        Msg::Key(key.code)
                    },
                )
            }
        }
    }

    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Tick if !self.paused => self.advance(Instant::now()),
            Msg::Tick => {}
            Msg::Batch(n) => self.ingest(n),
            #[cfg(feature = "async")]
            Msg::Incoming {
                sequence,
                room,
                author,
                text,
            } => {
                assert_eq!(sequence, self.received, "chat delivery out of order");
                self.receive(room, author, text);
            }
            Msg::Key(key) => return self.key(key),
            Msg::Paste(text) => {
                self.drag = None;
                self.type_text(&text);
            }
            Msg::Pointer(mouse) => self.pointer(mouse),
            Msg::CancelPointer => {
                self.drag = None;
                self.viewport.set(Rect::ZERO);
            }
            Msg::Quit => return Cmd::quit(),
        }
        Cmd::none()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        view::draw(self, frame);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mode = args.next();
    let (hot, split, pin) = match (args.next().as_deref(), args.next()) {
        (Some("--hot"), None) => (true, false, false),
        (Some("--split"), None) => (true, true, false),
        (Some("--pin"), None) if mode.as_deref() != Some("--soak") => (false, false, true),
        (Some("--pin-hot"), None) if mode.as_deref() != Some("--soak") => (true, false, true),
        (None, None) => (false, false, false),
        _ => {
            return Err(
                "expected --hot, --split, --pin or --pin-hot (pin modes require playback)".into(),
            );
        }
    };
    let streaming = mode.as_deref() == Some("--inbox");
    if streaming && (pin || hot) {
        return Err("--inbox takes no playback flags".into());
    }
    #[cfg(not(feature = "async"))]
    if streaming {
        return Err("--inbox needs --features async".into());
    }
    let period = match mode.as_deref() {
        None | Some("--inbox") => {
            #[cfg(unix)]
            if let Some((path, asynchronous)) = input::destination() {
                let out = std::fs::File::create_new(&path)?;
                // At most 2,020 gestures of six reports in the PTY replay.
                let mut trace = rstui_devtools::InputTrace::new(12_288, || {
                    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
                    now.tv_sec as u128 * 1_000_000_000 + now.tv_nsec as u128
                })
                .with_frame_times()
                .with_classified_events(16_384)
                .with_allocations();
                let chat = Chat::new(CHANNELS);
                #[cfg(feature = "async")]
                if streaming {
                    use std::io::Write;
                    if !asynchronous {
                        return Err("--inbox expects the async input trace".into());
                    }
                    let mut stats = std::fs::File::create_new(
                        std::path::Path::new(&path).with_extension("inbox.csv"),
                    )?;
                    let report = inbox::run(chat, Some(&mut trace))?;
                    let heap = trace.session_heap().ok_or("missing initial frame")?;
                    writeln!(
                        stats,
                        "received,queued,sent,full,elapsed_ns,allocations,allocated_bytes,deallocations,reallocations"
                    )?;
                    writeln!(
                        stats,
                        "{},{},{},{},{},{},{},{},{}",
                        report.received,
                        report.queued,
                        report.sent,
                        report.full,
                        report.elapsed.as_nanos(),
                        heap.allocs,
                        heap.bytes,
                        heap.deallocs,
                        heap.reallocs
                    )?;
                    trace.write_csv(std::io::BufWriter::new(out))?;
                    return Ok(());
                }
                input::run(chat, &mut trace, asynchronous)?;
                trace.write_csv(std::io::BufWriter::new(out))?;
                return Ok(());
            }
            #[cfg(feature = "async")]
            if streaming {
                let report = inbox::run(Chat::new(CHANNELS), None)?;
                println!(
                    "{} posts accepted in {:.3}s, {} processed before exit, {} queued, {} full-queue retries",
                    report.sent,
                    report.elapsed.as_secs_f64(),
                    report.received,
                    report.queued,
                    report.full
                );
                return Ok(());
            }
            rstui_crossterm::run_app(Chat::new(CHANNELS))?;
            return Ok(());
        }
        Some("--bench" | "--check" | "--soak") => None,
        Some("--unpaced") => Some(Duration::ZERO),
        Some("--paced") => Some(FRAME_BUDGET),
        _ => return Err("expected --inbox, --bench, --check, --soak, --paced or --unpaced".into()),
    };
    if pin {
        use rstui_core::Backend;
        let size = if period.is_some() {
            rstui_crossterm::CrosstermBackend::new(std::io::stdout()).size()?
        } else {
            measurement::screen::size()
        };
        if pointer::pin_target(Rect::from_size(size)).is_empty() {
            return Err("channel pin playback needs at least 180 columns and 9 rows".into());
        }
    }
    let mut chat = soak::filled(mode.as_deref() == Some("--soak"));
    if split {
        chat.pinned = Some(0);
        chat.open(CHANNELS - 1);
    }
    // Force an actual transcript shift each frame in the hot-room case.
    let advance: fn(&mut Chat, u32) = if pin && hot {
        pointer::playback::<true>
    } else if pin {
        pointer::playback::<false>
    } else if hot {
        Chat::hot_batch
    } else {
        |chat, _| {
            let start = chat.received;
            let _ = chat.update(Msg::Batch(BATCH));
            assert_eq!(chat.received - start, BATCH as u64);
        }
    };
    if mode.as_deref() == Some("--soak") {
        soak::run(chat, hot, advance);
        return Ok(());
    }
    let report = measurement::run(
        chat,
        period,
        advance,
        "Campfire",
        mode.as_deref() == Some("--check"),
    )?;
    if split {
        println!("Pinned general alongside the active channel on wide grids");
    }
    if pin {
        println!("Pressed, dragged, pinned and opened rooms during delivery");
    }
    if hot {
        println!("Active channel updated every frame");
    }
    let messages = u64::from(report.frames) * BATCH as u64;
    println!(
        "{CHANNELS} channels, {messages} messages, {:.0} messages/s",
        messages as f64 / report.seconds
    );
    Ok(())
}
