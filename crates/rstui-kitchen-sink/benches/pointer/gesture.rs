//! Fixed paths at 400×120. Assert the exact destination in both directions
//! without timing a full search of the frame. The PTY suite also checks
//! the colors, the committed state, and Escape cancellation over the wire.
use rstui_core::{
    Buffer, KeyCode, KeyModifiers, Modifier, MouseButton, MouseEvent, MouseEventKind, Position,
};
use rstui_kitchen_sink::{KitchenSink, Msg};
use rstui_runtime::App;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub(super) enum Gesture {
    #[default]
    Board,
    Column,
    Divider,
    Drawer,
    Day,
    Week,
    Month,
    Agenda,
}

type Point = (u16, u16);

#[derive(Clone, Copy)]
struct Path {
    start: Point,
    end: Point,
    preview: Point,
    destination: Point,
}

impl Gesture {
    pub const ALL: [(&'static str, Self); 7] = [
        ("column", Self::Column),
        ("divider", Self::Divider),
        ("drawer", Self::Drawer),
        ("day", Self::Day),
        ("week", Self::Week),
        ("month", Self::Month),
        ("agenda", Self::Agenda),
    ];

    pub fn open(self, app: &mut KitchenSink) {
        let key = |app: &mut KitchenSink, key| {
            let _ = app.update(Msg::Key(key, KeyModifiers::NONE));
        };
        let (label, mode) = match self {
            Self::Board => ("Kanban Board", None),
            Self::Column | Self::Divider => ("Data Grid", None),
            Self::Drawer => {
                key(app, KeyCode::Char('g'));
                return;
            }
            Self::Day => ("Calendar", Some('d')),
            Self::Week => ("Calendar", Some('w')),
            Self::Month => ("Calendar", Some('m')),
            Self::Agenda => ("Calendar", Some('a')),
        };
        let index = KitchenSink::screen_labels()
            .position(|name| name == label)
            .unwrap();
        for _ in 0..index {
            key(app, KeyCode::Down);
        }
        key(app, KeyCode::Enter);
        assert_eq!(app.active_screen(), label);
        if let Some(mode) = mode {
            key(app, KeyCode::Char(mode));
        }
    }

    pub const fn events(self) -> usize {
        match self {
            Self::Board => super::EVENTS,
            _ => 3,
        }
    }

    fn path(self, cycle: usize) -> Path {
        let forward = cycle % 2 == 0;
        let (start, end, preview, destination) = match (self, forward) {
            (Self::Board, _) => unreachable!(),
            (Self::Column, true) => ((24, 3), (46, 3), (46, 3), (48, 3)),
            (Self::Column, false) => ((48, 3), (24, 3), (24, 3), (24, 3)),
            (Self::Divider, true) => ((32, 3), (35, 3), (35, 3), (36, 3)),
            (Self::Divider, false) => ((35, 3), (32, 3), (32, 3), (33, 3)),
            (Self::Drawer, true) => ((364, 26), (332, 26), (332, 0), (332, 0)),
            (Self::Drawer, false) => ((332, 26), (364, 26), (364, 0), (364, 0)),
            (Self::Day, true) => (
                if cycle == 0 { (30, 26) } else { (214, 90) },
                (86, 19),
                (31, 20),
                (30, 19),
            ),
            (Self::Day, false) => ((30, 19), (243, 91), (31, 91), (214, 90)),
            (Self::Week, true) => (
                if cycle == 0 { (242, 26) } else { (268, 90) },
                (86, 19),
                (84, 19),
                (83, 18),
            ),
            (Self::Week, false) => ((83, 18), (243, 91), (243, 91), (268, 90)),
            (Self::Month, true) => (
                if cycle == 0 { (240, 43) } else { (240, 79) },
                (86, 31),
                (78, 25),
                (81, 26),
            ),
            (Self::Month, false) => ((81, 26), (243, 91), (237, 79), (240, 79)),
            (Self::Agenda, true) => ((39, 11), (39, 9), (24, 9), (39, 9)),
            (Self::Agenda, false) => ((39, 9), (39, 14), (24, 14), (39, 11)),
        };
        Path {
            start,
            end,
            preview,
            destination,
        }
    }

    pub fn event(self, i: usize) -> MouseEvent {
        if self == Self::Board {
            return super::event(i);
        }
        let path = self.path(i / 3);
        let left = MouseButton::Left;
        let (kind, (x, y)) = match i % 3 {
            0 => (MouseEventKind::Down(left), path.start),
            1 => (MouseEventKind::Drag(left), path.end),
            _ => (MouseEventKind::Up(left), path.end),
        };
        MouseEvent::new(kind, Position::new(x, y), KeyModifiers::NONE)
    }

    pub fn check(self, i: usize, grid: &Buffer) {
        let path = self.path(i / 3);
        let phase = i % 3;
        let cell = |(x, y)| grid.get(Position::new(x, y)).unwrap();
        let text = |(x, y): Point, s: &str| {
            grid.row_slice(y, x..x + s.len() as u16)
                .iter()
                .map(|c| c.symbol)
                .eq(s.chars())
        };
        let at = [path.start, path.preview, path.destination][phase];
        let ok = match self {
            Self::Board => unreachable!(),
            Self::Column => {
                if phase == 2 {
                    text(at, "name") && text((at.0, 4), "Ada")
                } else {
                    text(path.start, "name")
                        && (phase == 0
                            || cell(path.start).modifier != cell(path.preview).modifier
                            || cell(path.start).bg != cell(path.preview).bg)
                }
            }
            Self::Drawer => cell((at.0, 0)).symbol == '╭',
            Self::Divider => {
                if phase == 2 {
                    text(at, "role")
                } else {
                    cell(at).symbol == '│'
                }
            }
            _ => {
                text(at, "Team standup")
                    && match phase {
                        0 => cell(at).modifier.contains(Modifier::REVERSED),
                        1 => text(path.start, "Team standup"),
                        _ => {
                            !text(path.start, "Team standup") && !text(path.preview, "Team standup")
                        }
                    }
            }
        };
        assert!(ok, "missing {self:?} marker at {at:?} on event {i}");
    }
}
