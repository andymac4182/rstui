//! Explore a grouped table and keep the chosen layout between sessions.
//! Run with `cargo run --release -p rstui --example traffic`.
mod source;
#[cfg(test)]
mod tests;
mod view;

use rstui::{
    prelude::*,
    widgets::{Pin, ResizeDrag, SortDirection, SortKey, TableGroups, TableQuery},
};
use serde::{Deserialize, Serialize};
use source::{Activity, REGION, TEAM};

#[derive(Clone, Default, Serialize, Deserialize)]
struct Preferences {
    columns: TableSettings,
    collapsed: Vec<u64>,
}

pub(crate) struct Traffic {
    source: Activity,
    ordered: TableModel,
    groups: TableGroups,
    display: TableModel,
    sort: Vec<SortKey>,
    saved: Persisted<Preferences>,
    failed: bool,
    // Last painted table area and offset, including any horizontal reveal.
    viewport: std::cell::Cell<(Rect, usize)>,
    resize: Option<(u64, ResizeDrag)>,
}

pub(crate) enum Msg {
    Key(KeyCode),
    Press(Position),
    Resize(Position, bool),
    Cancel,
    Saved(SaveReply),
}

impl Traffic {
    pub(crate) fn open(file: JsonFile) -> Result<Self, DataError> {
        let saved = Persisted::json(file, Preferences::default)?;
        let source = Activity::sample();
        let mut display = source.table();
        let sort = saved.get().columns.restore(&mut display.columns);
        // The two labels remain reachable even on a changed schema.
        display.columns.show(REGION, true);
        display.columns.show(TEAM, true);
        let mut groups = TableGroups::default();
        groups.set_collapsed(saved.get().collapsed.iter().copied());
        let mut ordered = source.table();
        source.regroup(&mut ordered, &mut groups, &sort);
        let view = groups.view(&source);
        display.project(&view, TableQuery::default());
        display.select(&view, 0, 0, false);
        Ok(Self {
            source,
            ordered,
            groups,
            display,
            sort,
            saved,
            failed: false,
            viewport: std::cell::Cell::default(),
            resize: None,
        })
    }

    fn refresh(&mut self) {
        let view = self.groups.view(&self.source);
        self.display.project(&view, TableQuery::default());
        if self.display.active().is_none() {
            self.display.select(&view, 0, 0, false);
        }
    }

    fn layout(&mut self, key: KeyCode) -> bool {
        use KeyCode::*;
        let Some(cell) = self.display.selection().map(|r| r.active) else {
            return false;
        };
        let id = cell.column;
        let cols = &mut self.display.columns;
        match key {
            Enter | Char(' ') => {
                if !self.groups.toggle(cell.row) {
                    return false;
                }
                self.refresh();
            }
            Char('s') => {
                let dir = match self
                    .sort
                    .first()
                    .filter(|s| s.column == id)
                    .map(|s| s.direction)
                {
                    Some(SortDirection::Descending) => Some(SortDirection::Ascending),
                    Some(SortDirection::Ascending) => None,
                    None => Some(SortDirection::Descending),
                };
                self.sort.clear();
                if let Some(direction) = dir {
                    self.sort.push(SortKey::new(id, direction));
                }
                self.source
                    .regroup(&mut self.ordered, &mut self.groups, &self.sort);
                self.refresh();
            }
            Char('+' | '=' | '-') => return cols.nudge(id, if key == Char('-') { -1 } else { 1 }),
            Char('[' | ']') => {
                let i = cols.all().iter().position(|c| c.id == id).unwrap();
                return cols.move_to(
                    id,
                    if key == Char('[') {
                        i.saturating_sub(1)
                    } else {
                        i + 1
                    },
                );
            }
            Char('p') => {
                let pin = cols.at(cols.position(id).unwrap()).unwrap().pin();
                return cols.pin(
                    id,
                    match pin {
                        Pin::None => Pin::Start,
                        Pin::Start => Pin::End,
                        Pin::End => Pin::None,
                    },
                );
            }
            Char('h') if id != REGION && id != TEAM => {
                let (row, col) = self.display.active().unwrap();
                self.display.columns.show(id, false);
                let last = self.display.columns.visible_ids().len() - 1;
                self.display
                    .select(&self.groups.view(&self.source), row, col.min(last), false);
            }
            Char('r') => {
                self.display = self.source.table();
                self.sort.clear();
                self.groups.set_collapsed([]);
                self.source
                    .regroup(&mut self.ordered, &mut self.groups, &self.sort);
                self.refresh();
            }
            _ => return false,
        }
        true
    }

    fn cancel_resize(&mut self) {
        if let Some((id, drag)) = self.resize.take() {
            self.display.columns.resize(id, drag.initial());
        }
    }

    fn resize_to(&mut self, pos: Position, release: bool) {
        let Some((id, drag)) = self.resize else {
            return;
        };
        let width = drag.size_at(pos);
        self.display.columns.resize(id, width);
        if release {
            self.resize = None;
            if width != drag.initial() {
                self.saved.update(|prefs| {
                    prefs.columns.update(&self.display.columns, &self.sort);
                });
            }
        }
    }

    fn key(&mut self, key: KeyCode) -> Cmd<Msg> {
        use KeyCode::*;
        if self.saved.saving() {
            return Cmd::none();
        }
        if self.failed && key == Esc {
            return Cmd::quit();
        }
        if key == Char('q') {
            if !self.saved.dirty() {
                return Cmd::quit();
            }
            self.failed = false;
            return self.saved.save(Msg::Saved);
        }
        let step = match key {
            Up => (-1, 0),
            Down => (1, 0),
            Left => (0, -1),
            Right => (0, 1),
            Home => (isize::MIN, 0),
            End => (isize::MAX, 0),
            PageUp => (-32, 0),
            PageDown => (32, 0),
            _ => {
                if self.layout(key) {
                    self.saved.update(|prefs| {
                        prefs.columns.update(&self.display.columns, &self.sort);
                        prefs.collapsed.clear();
                        prefs.collapsed.extend(self.groups.collapsed());
                        prefs.collapsed.sort_unstable();
                    });
                }
                return Cmd::none();
            }
        };
        self.display
            .step(&self.groups.view(&self.source), step.0, step.1, false);
        Cmd::none()
    }
}

impl App for Traffic {
    type Message = Msg;
    fn on_event(&self, event: Event) -> Option<Msg> {
        use MouseButton::Left;
        use MouseEventKind::{Down, Drag, Up};
        match event {
            Event::Mouse(mouse) if !self.saved.saving() => {
                return match mouse.kind {
                    Down(Left) => Some(Msg::Press(mouse.position)),
                    Drag(Left) if self.resize.is_some() => Some(Msg::Resize(mouse.position, false)),
                    Up(Left) if self.resize.is_some() => Some(Msg::Resize(mouse.position, true)),
                    _ => None,
                };
            }
            Event::FocusLost | Event::Resize(_) => return Some(Msg::Cancel),
            _ => {}
        }
        let key = event.as_key_press()?;
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Some(Msg::Key(KeyCode::Char('q')));
        }
        Some(Msg::Key(key.code))
    }
    fn update(&mut self, message: Msg) -> Cmd<Msg> {
        match message {
            Msg::Key(key) => {
                if self.resize.is_some() {
                    self.cancel_resize();
                    if key == KeyCode::Esc {
                        return Cmd::none();
                    }
                }
                self.key(key)
            }
            Msg::Press(pos) => {
                self.cancel_resize();
                let (area, left) = self.viewport.get();
                let rows = self.groups.view(&self.source);
                self.resize = VirtualTable::new(&rows, &self.display)
                    .offsets(0, left)
                    .column_resize_at(area, pos);
                Cmd::none()
            }
            Msg::Resize(pos, release) => {
                self.resize_to(pos, release);
                Cmd::none()
            }
            Msg::Cancel => {
                self.cancel_resize();
                Cmd::none()
            }

            Msg::Saved(reply) => match self.saved.apply(reply) {
                Ok(SaveStatus::Clean) => Cmd::quit(),
                Ok(_) => Cmd::none(),
                Err(_) => {
                    self.failed = true;
                    Cmd::none()
                }
            },
        }
    }
    fn view(&self, frame: &mut Frame<'_>) {
        self.draw(frame);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = match (args.next(), args.next(), args.next()) {
        (None, None, None) => AppDir::State
            .ensure(env!("CARGO_PKG_NAME"))?
            .join("traffic.json"),
        (Some(flag), Some(path), None) if flag == "--state" => path.into(),
        _ => return Err("usage: traffic [--state FILE]".into()),
    };
    rstui::run(Traffic::open(JsonFile::new(path, 1))?)?;
    Ok(())
}
