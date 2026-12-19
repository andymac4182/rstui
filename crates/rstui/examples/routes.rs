//! Open a local channel link, warm a second screen and navigate without
//! losing per-entry focus or scroll. Try `/rooms/2?unread=true`.
//! Pass `--cache PATH` to restore committed history and save it on exit.
//! Drafts and navigation state stay in memory.

use rstui::{core::format_inline, prelude::*, widgets::Modal};
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    time::{Duration, Instant},
};

const ROOMS: [&str; 3] = ["#general", "#builds", "#design"];
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Room {
    id: usize,
    unread: bool,
}
impl Room {
    fn from_link(raw: &str) -> Option<Self> {
        let link = raw.parse::<RouteLink>().ok()?;
        let ["rooms", value] = link.path()? else {
            return None;
        };
        let id = value.parse::<usize>().ok()?.checked_sub(1)?;
        ROOMS.get(id)?;
        if link.params().any(|(name, _)| name != "unread") {
            return None;
        }
        let unread = link.parameter("unread").ok()?.unwrap_or(false);
        Some(Self { id, unread })
    }
    fn location(self) -> Screen {
        Location::new(self, View::default())
    }
}
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
struct View {
    scroll: usize,
    sections_focused: bool,
}
type Screen = Location<Room, View>;
type Rows = Vec<String>;
type Loaded = Reply<Room, Rows, &'static str>;
enum Msg {
    Key(KeyEvent),
    Loaded(Loaded),
}
struct Rooms {
    router: Router<Room, View>,
    cache: ResourceCache<Room, Rows, &'static str>,
    paths: [[Line<'static>; 3]; 3],
    filters: [Line<'static>; 2],
    draft: TextEdit,
    editing: bool,
}
impl Rooms {
    fn new(first: Room) -> Self {
        Self {
            router: Router::new(RouteStack::new(first.location(), 32.try_into().unwrap())),
            cache: ResourceCache::new(CachePolicy::default()),
            paths: ROOMS.map(|name| ["Workspace", "Channels", name].map(Line::raw)),
            filters: ["All", "Unread"].map(Line::raw),
            draft: TextEdit::default(),
            editing: false,
        }
    }

    fn read(&mut self, room: Room) -> Cmd<Msg> {
        // Six possible keys, well within the cache limit. Share any prefetch
        // already in progress. Only the current candidate may open on reply.
        let now = Instant::now();
        let Some(request) = self.cache.request(room, now, Fetch::IfStale).unwrap() else {
            self.finish(room);
            return Cmd::none();
        };
        request.perform(
            |room, _| {
                let rows = (1..=2048)
                    .filter(|i| !room.unread || i % 4 == 0)
                    .map(|i| {
                        format!(
                            " {i:04}   {}    {}",
                            ROOMS[room.id],
                            [
                                "Release review",
                                "Can you check the logs?",
                                "On it",
                                "Preview ready"
                            ][i % 4]
                        )
                    })
                    .collect();
                Ok(rows)
            },
            Msg::Loaded,
        )
    }
    fn finish(&mut self, room: Room) {
        let Navigation::Loading(ticket) = self.router.phase() else {
            return;
        };
        if self.router.target().map(|t| t.route) != Some(room) {
            return;
        }
        let data = self.cache.read(&room, Instant::now());
        if data.value.is_some() && self.router.commit(ticket) {
            self.draft = TextEdit::default();
        } else if !data.pending {
            self.router.cancel(ticket);
        }
    }
    fn start(&mut self, step: Navigation) -> Cmd<Msg> {
        if let Navigation::Loading(_) = step {
            return self.read(self.router.target().unwrap().route);
        }
        Cmd::none()
    }
    fn open(&mut self, action: RouteAction<Room, View>) -> Cmd<Msg> {
        let dirty = !self.draft.value().is_empty();
        let step = self.router.navigate(
            action,
            |_, _| if dirty { Guard::Confirm } else { Guard::Allow },
        );
        self.start(step)
    }
}
impl App for Rooms {
    type Message = Msg;
    fn init(&mut self) -> Cmd<Msg> {
        let first = self.router.current().route;
        let adjacent = Room {
            id: (first.id + 1) % ROOMS.len(),
            ..first
        };
        Cmd::batch([self.read(first), self.read(adjacent)])
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        event.as_key_press().map(Msg::Key)
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        use KeyCode::*;
        let key = match msg {
            Msg::Loaded(reply) => {
                let room = *reply.key();
                if self.cache.apply(reply, Instant::now()) {
                    self.finish(room);
                }
                return Cmd::none();
            }
            Msg::Key(key) => key,
        };
        if let Navigation::Confirm(prompt) = self.router.phase() {
            match key.code {
                Char('y') => {
                    let step = self.router.resume(prompt, |_, _| Guard::Allow).unwrap();
                    return self.start(step);
                }
                Esc | Char('n') => {
                    self.router.cancel(prompt);
                }
                _ => {}
            }
            return Cmd::none();
        }
        if self.editing {
            match key.code {
                Esc | Enter => self.editing = false,
                Backspace => {
                    self.draft.delete_backward();
                }
                Char(c) if !c.is_control() && self.draft.value().len() + c.len_utf8() <= 512 => {
                    self.draft.insert_char(c)
                }
                _ => {}
            }
            return Cmd::none();
        }
        let room = self.router.current().route;
        let state = self.router.current().state;
        match key.code {
            Char('q') => return Cmd::quit(),
            Char('e') => {
                if let Navigation::Loading(t) = self.router.phase() {
                    self.router.cancel(t);
                }
                self.editing = true;
            }
            Char('1'..='3') => {
                let Char(c) = key.code else { unreachable!() };
                let next = Room {
                    id: c as usize - '1' as usize,
                    ..room
                };
                if next != room {
                    return self.open(RouteAction::Push(next.location()));
                }
            }
            Char('b') => return self.open(RouteAction::Back),
            Char('f') => return self.open(RouteAction::Forward),
            Tab => self.router.state_mut().sections_focused = !state.sections_focused,
            _ if state.sections_focused => {
                if let Some(i) = Tabs::segmented(&self.filters, usize::from(room.unread)).key(key) {
                    let next = Room {
                        unread: i == 1,
                        ..room
                    };
                    if next != room {
                        let mut screen = next.location();
                        screen.state.sections_focused = true;
                        return self.open(RouteAction::Push(screen));
                    }
                }
            }
            Up => self.router.state_mut().scroll = state.scroll.saturating_sub(1),
            Down => {
                let n = self
                    .cache
                    .read(&room, Instant::now())
                    .value
                    .map_or(0, Vec::len);
                self.router.state_mut().scroll = (state.scroll + 1).min(n.saturating_sub(1));
            }
            _ => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.height < 4 {
            return;
        }
        let screen = self.router.current();
        let room = screen.route;
        let data = self.cache.read(&room, Instant::now());
        let rows = data.value.map_or(&[][..], Vec::as_slice);
        let axis = VirtualAxis::uniform(rows.len(), 1);
        let list = VirtualList::new(&axis, |row, rect, buf| {
            rows[row.index].as_str().render(rect, buf)
        })
        .offset(screen.state.scroll);
        let pane = ResourceView::new(rstui::phase(&data), list);
        let focus = if screen.state.sections_focused {
            "← → filter"
        } else {
            "↑ ↓ scroll"
        };
        let hint = if self.editing {
            format_inline!("Enter or Esc   keep draft")
        } else if let Navigation::Loading(_) = self.router.phase() {
            format_inline!("Loading …")
        } else {
            format_inline!(
                "/rooms/{}?unread={}    {}    Tab focus   1–3 room   b/f history   e draft   q quit",
                room.id + 1,
                room.unread,
                focus
            )
        };
        frame.render_widget(
            RouteOutlet::new(&self.paths[room.id], pane)
                .sections(&self.filters, usize::from(room.unread)),
            Rect::new(0, 0, area.width, area.height - 2),
        );
        frame.render_widget(
            Input::new(&self.draft)
                .focused(self.editing)
                .placeholder("No draft"),
            Rect::new(0, area.height - 2, area.width, 1),
        );
        frame.render_widget(hint.as_str(), Rect::new(0, area.height - 1, area.width, 1));
        if let Navigation::Confirm(_) = self.router.phase() {
            let prompt = Modal::new()
                .block(Block::bordered().title_str(" Leave this screen? "))
                .width(Constraint::Length(40))
                .height(Constraint::Length(3));
            let body = prompt.inner(area);
            frame.render_widget(prompt, area);
            frame.render_widget("Discard draft?   y leave   n stay", body);
        }
    }
}

// This demo has one workspace. Real clients should give each account
// its own document and include its ID and data version in the scope.
const SCOPE: &str = "demo/rooms/v1";

impl Rooms {
    fn restore(&mut self, document: &Document) -> Result<DocumentRevision, Box<dyn Error>> {
        let (snapshot, revision) = document.load::<CacheSnapshot<Room, Rows>>()?;
        if let Some(mut snapshot) = snapshot {
            snapshot.retain(|key, rows| {
                key.id < ROOMS.len()
                    && rows.len() <= 2048
                    && rows.iter().all(|line| !line.chars().any(char::is_control))
            });
            match self
                .cache
                .hydrate(snapshot, SCOPE, CacheTime::now(), Duration::from_secs(300))
            {
                Hydration::WrongScope => {
                    return Err("Choose a cache file for this workspace".into());
                }
                Hydration::Restored(_) | Hydration::ClockReversed | Hydration::Expired => {}
            }
        }
        Ok(revision)
    }

    fn save(&self, revision: &DocumentRevision) -> Result<(), DataError> {
        let history = self
            .cache
            .dehydrate(SCOPE, CacheTime::now(), |room, _| room.id < ROOMS.len());
        revision.save(&history)?;
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    const USAGE: &str = "routes [/rooms/1?unread=true] [--cache PATH]";
    let mut link = None;
    let mut cache = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--cache" && cache.is_none() {
            cache = Some(Document::json(JsonFile::new(args.next().ok_or(USAGE)?, 1)));
        } else if link.is_none() {
            link = Some(arg.into_string().map_err(|_| USAGE)?);
        } else {
            return Err(USAGE.into());
        }
    }
    let room = Room::from_link(link.as_deref().unwrap_or("/rooms/1")).ok_or(USAGE)?;
    let mut app = Rooms::new(room);
    let revision = cache.as_ref().map(|doc| app.restore(doc)).transpose()?;
    let app = rstui::run(app)?;
    if let Some(revision) = revision {
        app.save(&revision)?;
    }
    Ok(())
}

#[test]
fn cache_reopens_fresh_routes_without_leaking_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rooms.json");
    let doc = Document::json(JsonFile::new(&path, 1));
    let first = Room::from_link("/rooms/2?unread=true").unwrap();
    let mut app = Rooms::new(first);
    let revision = app.restore(&doc).unwrap();
    let mut h = Harness::new(app, 400, 120);
    h.handle(KeyEvent::char('e').into());
    for c in "never-store-this".chars() {
        h.handle(KeyEvent::char(c).into());
    }
    assert_eq!(h.app().draft.value(), "never-store-this");
    h.app().save(&revision).unwrap();
    assert!(
        !std::fs::read_to_string(path)
            .unwrap()
            .contains("never-store-this")
    );
    let mut restored = Rooms::new(first);
    restored.restore(&doc).unwrap();
    assert_eq!(restored.cache.len(), 2);
    let fresh = Harness::new(restored, 400, 120);
    assert_eq!(fresh.app().cache.stats().hits, 2);
    assert!(fresh.app().draft.value().is_empty());
    assert!(fresh.snapshot().contains("0012   #builds"));
    assert!(matches!(h.app().save(&revision), Err(DataError::Conflict)));
}

#[test]
fn filtered_channel_history_restores_focus_scroll_and_guards_drafts() {
    use KeyCode::*;
    for bad in [
        "/rooms/0",
        "/rooms/4",
        "/rooms/1?x=true",
        "/rooms/3?unread=1",
    ] {
        assert_eq!(Room::from_link(bad), None);
    }
    let first = Room::from_link("/rooms/2?unread=true").unwrap();
    let mut h = Harness::new(Rooms::new(first), 400, 120);
    let key = |code| KeyEvent::from_code(code).into();
    assert!(h.snapshot().contains("#builds"));
    let next = Room { id: 2, ..first };
    assert!(h.app().cache.read(&next, Instant::now()).value.is_some());
    for code in [
        Down,
        Down,
        Tab,
        Home,
        Char('3'),
        Char('e'),
        Char('z'),
        Esc,
        Char('b'),
    ] {
        h.handle(key(code));
    }
    assert!(h.snapshot().contains("Discard draft?"));
    h.handle(key(Char('n')));
    assert_eq!(h.app().draft.value(), "z");
    h.handle(key(Char('b')));
    h.handle(key(Char('y')));
    assert!(h.app().draft.value().is_empty());
    assert_eq!(
        h.app().router.current().route,
        Room {
            id: 1,
            unread: false
        }
    );
    h.handle(key(Char('b')));
    assert_eq!(
        h.app().router.current(),
        &Location::new(
            first,
            View {
                scroll: 2,
                sections_focused: true
            }
        )
    );
    assert!(h.snapshot().contains("0012   #builds"));
    h.handle(key(Char('f')));
    assert!(h.snapshot().contains("/rooms/2?unread=false"));
}
