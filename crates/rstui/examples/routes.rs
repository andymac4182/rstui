//! Open a local channel link, warm a second screen and navigate without
//! losing per-entry focus or scroll. Try `/rooms/2?unread=true`.

use rstui::{core::format_inline, prelude::*, widgets::Modal};
use std::{error::Error, time::Instant};

const ROOMS: [&str; 3] = ["#general", "#builds", "#design"];
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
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

fn main() -> Result<(), Box<dyn Error>> {
    let link = std::env::args().nth(1);
    let room = Room::from_link(link.as_deref().unwrap_or("/rooms/1"))
        .ok_or("Expected /rooms/1 through /rooms/3 with optional ?unread=true or false")?;
    rstui::run(Rooms::new(room))?;
    Ok(())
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
