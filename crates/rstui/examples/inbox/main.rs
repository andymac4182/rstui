//! A full-screen local-first inbox. Run with `--headless` for a private
//! store, an edit and restart check, and a navigation benchmark at 400×120.

pub(crate) mod cli;
pub(crate) mod model;
#[cfg(test)]
mod tests;
mod view;

use model::{Board, Config, OWNER, PREVIEW, REPLIES, ROOM, STAR, SUBJECT};
use rstui::{
    data::{Resource, Retry},
    prelude::*,
    widgets::{SortDirection, SortKey, Submission, TableHit, TableQuery},
};
use std::time::{Duration, Instant};

const NOTE: u64 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Browse,
    Inspect,
    Filter,
    Jump,
    Note(u64),
}

pub(crate) enum Msg {
    Input(Event),
    Refresh,
    Restored(Result<(Option<Board>, DocumentRevision), DataError>),
    Loaded(Reply<(), Board>),
    Saved(Reply<(), Board>),
}
pub(crate) struct Inbox {
    config: Config,
    observer: Option<QueryObserver<()>>,
    data: ResourceCache<(), Board>,
    layout: Option<TableModel>,
    top: usize,
    left: usize,
    size: Size,
    mode: Mode,
    search: TextEdit,
    jump: ComboState<'static>,
    text: TextEdit,
    form: FormState,
    ticket: Option<Submission>,
    sort: Option<SortKey>,
    quitting: bool,
    last_error: String,
    restoring: bool,
    cache_stamp: Option<DocumentRevision>,
    cache_warning: String,
}
impl Inbox {
    pub(crate) fn new(config: Config, size: Size) -> Self {
        let mut form = FormState::new();
        form.register(NOTE, "Note");
        Self {
            config,
            observer: None,
            data: ResourceCache::new(CachePolicy {
                capacity: 1,
                ..CachePolicy::default()
            }),
            layout: None,
            top: 0,
            left: 0,
            size,
            mode: Mode::Browse,
            search: TextEdit::new(),
            jump: ComboState::new([]),
            text: TextEdit::new(),
            form,
            ticket: None,
            sort: None,
            quitting: false,
            last_error: String::new(),
            restoring: false,
            cache_stamp: None,
            cache_warning: String::new(),
        }
    }
    fn resource(&self) -> Resource<'_, Board, DataError> {
        let now = Instant::now();
        match &self.observer {
            Some(watch) => watch.read(&self.data, now),
            None => self.data.read(&(), now),
        }
    }
    fn restored(
        &mut self,
        result: Result<(Option<Board>, DocumentRevision), DataError>,
    ) -> Cmd<Msg> {
        self.restoring = false;
        match result {
            Ok((board, token)) => {
                if self
                    .config
                    .cache
                    .as_ref()
                    .is_some_and(|d| !d.is_read_only())
                {
                    self.cache_stamp = Some(token);
                }
                if let Some(board) = board {
                    self.data.restore([((), board)], Instant::now());
                    self.show_board(None);
                }
            }
            Err(error) => self.cache_warning = format!("Could not open feed cache. {error}"),
        }
        self.load()
    }

    fn can_refresh(&self) -> bool {
        matches!(self.mode, Mode::Browse | Mode::Inspect)
            && !self.quitting
            && !self.restoring
            && self.ticket.is_none()
            && !self.resource().pending
    }

    fn auto_refresh(&mut self, focus: Option<bool>) -> Cmd<Msg> {
        let idle = self.can_refresh();
        let Some(watch) = self.observer.as_mut() else {
            return Cmd::none();
        };
        if let Some(focused) = focus {
            watch.set_focused(focused);
        } else if idle {
            watch.tick();
        }
        if idle {
            if let Some(job) = watch
                .request(&mut self.data, Instant::now())
                .expect("one resource")
            {
                return self.fetch(job);
            }
        }
        Cmd::none()
    }

    fn load(&mut self) -> Cmd<Msg> {
        if self.restoring {
            return Cmd::none();
        }
        let Some(job) = self
            .data
            .request((), Instant::now(), Fetch::Refresh)
            .expect("one resource")
        else {
            return Cmd::none();
        };
        self.fetch(job)
    }
    fn fetch(&mut self, job: rstui::data::Request<()>) -> Cmd<Msg> {
        self.last_error.clear();
        let config = self.config.clone();
        let token = self.cache_stamp.clone();
        let previous = self
            .resource()
            .value
            .filter(|b| b.cache_error.is_none())
            .map(|b| b.catalog.clone());
        job.retrying(
            Retry {
                retries: 2,
                initial: Duration::from_millis(100),
                max: Duration::from_millis(500),
            },
            transient,
            move |_, cancel| config.load(cancel, token.as_ref(), previous.as_ref()),
            Msg::Loaded,
        )
    }
    fn selected(&self) -> Option<u64> {
        self.layout
            .as_ref()?
            .selection()
            .map(|range| range.active.row)
    }
    fn save(&mut self, id: u64, change: impl FnOnce(&mut Board)) -> Cmd<Msg> {
        let state = self.resource();
        // Local edits may supersede a background read. The optimistic
        // request cancels it, and the document revision protects the write.
        if state.saving {
            return Cmd::none();
        }
        let Some(mut board) = state.value.cloned() else {
            return Cmd::none();
        };
        board.remember(id);
        change(&mut board);
        let job = self
            .data
            .optimistic((), board.clone(), Instant::now())
            .expect("exclusive write");
        self.reproject(Some(id));
        self.last_error.clear();
        job.perform(move |_, _| board.save(), Msg::Saved)
    }
    fn quit(&mut self) -> Cmd<Msg> {
        let state = self.resource();
        if state.saving {
            self.quitting = true;
            return Cmd::none();
        }
        if let (Some(board), Some(id)) = (state.value, self.selected()) {
            if state.error.is_none() && board.saved_row() != Some(id) {
                self.quitting = true;
                return self.save(id, |_| {});
            }
        }
        Cmd::quit()
    }
    fn report(&mut self) {
        self.last_error = self
            .resource()
            .error
            .map_or_else(String::new, ToString::to_string);
        self.last_error.retain(|c| !c.is_control());
    }
    fn loaded(&mut self, reply: Reply<(), Board>) {
        let current = self.selected();
        let previous = self.resource().value.cloned();
        if !self.data.apply(reply, Instant::now()) {
            return;
        }
        self.report();
        let resource = self.data.read(&(), Instant::now());
        if resource.error.is_some() {
            return;
        }
        if let Some(board) = resource.value {
            if let Some(stamp) = &board.next_cache {
                self.cache_stamp = Some(stamp.clone());
                self.cache_warning.clear();
            } else if let Some(err) = &board.cache_error {
                self.cache_warning = err.chars().filter(|c| !c.is_control()).collect();
            }
            if let Some(old) =
                previous.filter(|old| std::sync::Arc::ptr_eq(&old.catalog, &board.catalog))
            {
                // Local notes and stars are read directly by the view. Only
                // sorting by a changed star can reorder this existing index.
                if self.sort.is_some_and(|s| s.column == STAR) && !board.same_stars(&old) {
                    self.reproject(current);
                }
                return;
            }
        }
        self.show_board(current)
    }
    fn show_board(&mut self, current: Option<u64>) {
        if let Some(board) = self.data.read(&(), Instant::now()).value {
            let selected = current.or(board.saved_row());
            self.jump.replace(board.choices());
            self.layout = Some(board.schema());
            self.resize(self.size);
            self.reproject(selected);
        }
    }
    fn saved(&mut self, reply: Reply<(), Board>) -> Cmd<Msg> {
        if !self.data.apply(reply, Instant::now()) {
            return Cmd::none();
        }
        self.report();
        let failed = self.resource().error.is_some();
        if let Some(submit) = self.ticket.take() {
            let outcome = if failed {
                Err("Write failed. Your draft is still open.".into())
            } else {
                Ok(())
            };
            self.form.finish_submit(&submit, outcome);
            if !failed {
                self.mode = Mode::Browse
            }
        }
        self.reproject(self.selected());
        if std::mem::take(&mut self.quitting) && !failed {
            return self.quit();
        }
        Cmd::none()
    }
    fn resize(&mut self, size: Size) {
        self.size = size;
        let area = view::panes(Rect::from_size(size)).0;
        if let Some(m) = &mut self.layout {
            m.columns.show(OWNER, area.width >= 74);
            m.columns.show(REPLIES, area.width >= 48);
            m.columns
                .resize(ROOM, if area.width < 62 { 11 } else { 16 });
            let wide = area.width >= 128;
            m.columns.show(PREVIEW, wide);
            let used = m
                .columns
                .all()
                .iter()
                .filter(|c| c.is_visible() && c.id != SUBJECT && c.id != PREVIEW)
                .fold(0u16, |n, c| n.saturating_add(c.width() + 1));
            let flexible = area.width.saturating_sub(used);
            let subject = if wide {
                (flexible / 3).clamp(36, 64)
            } else {
                flexible.max(10)
            };
            m.columns.resize(SUBJECT, subject);
            if wide {
                m.columns.resize(PREVIEW, flexible - subject - 1);
            }
        }
        self.reveal();
    }
    fn reproject(&mut self, id: Option<u64>) {
        let state = self.data.read(&(), Instant::now());
        if let (Some(board), Some(model)) = (state.value, &mut self.layout) {
            model.project(
                board,
                TableQuery {
                    search: self.search.value(),
                    search_columns: &[ROOM, SUBJECT, OWNER],
                    sort: self.sort.as_slice(),
                    ..TableQuery::default()
                },
            );
            let index = id
                .and_then(|id| model.position(board, id))
                .unwrap_or_default();
            model.clear_cells();
            model.select(board, index, 1, false);
        }
        self.reveal();
    }
    fn reveal(&mut self) {
        if let Some(m) = &mut self.layout {
            m.clear_rows();
            if let Some(range) = m.selection() {
                m.toggle_row(range.active.row);
            }
        }
        let area = view::panes(Rect::from_size(self.size)).0;
        if let Some((top, left)) = self.table().and_then(|table| table.reveal(area)) {
            self.top = top;
            self.left = left;
        } else {
            self.top = 0;
            self.left = 0
        }
    }
    fn move_by(&mut self, delta: isize) {
        if let (Some(board), Some(model)) =
            (self.data.read(&(), Instant::now()).value, &mut self.layout)
        {
            model.step(board, delta, 0, false);
            self.reveal();
        }
    }
    fn sort(&mut self, column: u64) {
        use SortDirection::*;
        self.sort = match self
            .sort
            .filter(|s| s.column == column)
            .map(|s| s.direction)
        {
            None => Some(SortKey::new(column, Descending)),
            Some(Descending) => Some(SortKey::new(column, Ascending)),
            Some(Ascending) => None,
        };
        self.reproject(self.selected());
    }
    fn jump_action(&mut self, action: ComboAction) {
        match action {
            ComboAction::Dismiss => self.mode = Mode::Browse,
            ComboAction::Selected(id, _) => {
                self.mode = Mode::Browse;
                self.search.clear();
                self.reproject(Some(id));
            }
            _ => {}
        }
    }
    fn mouse(&mut self, mouse: MouseEvent) -> Cmd<Msg> {
        let (table, _, dialog) = view::panes(Rect::from_size(self.size));
        if self.mode == Mode::Jump {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                if let Some(i) = Combobox::new(&self.jump).hit(dialog, mouse.position) {
                    let action = self.jump.choose(i);
                    self.jump_action(action);
                }
            }
            return Cmd::none();
        }
        if self.mode != Mode::Browse {
            return Cmd::none();
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => self.move_by(-3),
            MouseEventKind::ScrollDown => self.move_by(3),
            MouseEventKind::Down(MouseButton::Left) => {
                match self.table().and_then(|t| t.hit(table, mouse.position)) {
                    Some(TableHit::Cell(key)) => {
                        self.reproject(Some(key.row));
                        if key.column == STAR {
                            return self.save(key.row, |b| b.toggle(key.row));
                        }
                    }
                    Some(TableHit::Header(col)) => self.sort(col),
                    _ => {}
                }
            }
            _ => {}
        }
        Cmd::none()
    }
    fn validate_note(&mut self) {
        let dirty = if let Mode::Note(id) = self.mode {
            self.resource()
                .value
                .is_some_and(|b| b.note(id) != self.text.value())
        } else {
            false
        };
        self.form.changed(NOTE, dirty);
        let result = if self.text.len() > 240 {
            Err("Keep the note under 241 characters".into())
        } else {
            Ok(())
        };
        self.form.validate(NOTE, result);
        self.form.touch(NOTE);
    }
    fn key(&mut self, key: KeyCode) -> Cmd<Msg> {
        use KeyCode::*;
        if self.ticket.is_some() && key == Char('q') {
            return self.quit();
        }
        if self.quitting || self.ticket.is_some() {
            return Cmd::none();
        }
        match self.mode {
            Mode::Inspect => match key {
                Esc | Char('i') => self.mode = Mode::Browse,
                Char('r') => return self.load(),
                Char('q') => return self.quit(),
                _ => {}
            },
            Mode::Jump => {
                let height = view::panes(Rect::from_size(self.size)).2.height as usize;
                let action = self.jump.key(key, height);
                self.jump_action(action);
            }
            Mode::Filter => match key {
                Esc => {
                    self.search.clear();
                    self.mode = Mode::Browse;
                    self.reproject(self.selected())
                }
                Enter => self.mode = Mode::Browse,
                _ => {
                    if self.search.edit_key(key) {
                        self.reproject(self.selected())
                    }
                }
            },
            Mode::Note(id) => match key {
                Esc => self.mode = Mode::Browse,
                Enter => {
                    if !self.resource().pending {
                        if let Ok(job) = self.form.begin_submit() {
                            self.ticket = Some(job);
                            let note = self.text.value().to_owned();
                            return self.save(id, |b| b.set_note(id, &note));
                        }
                    }
                }
                _ => {
                    if self.text.edit_key(key) {
                        self.validate_note()
                    }
                }
            },
            Mode::Browse => match key {
                Char('q') | Esc => return self.quit(),
                Char('r') => return self.load(),
                Char('i') => self.mode = Mode::Inspect,
                Char('/') => self.mode = Mode::Filter,
                Char('g') => {
                    self.jump.search("");
                    self.mode = Mode::Jump
                }
                Char('s') => self.sort(REPLIES),
                Down | Char('j') => self.move_by(1),
                Up | Char('k') => self.move_by(-1),
                PageDown | PageUp => {
                    let step =
                        isize::try_from(self.size.height.saturating_sub(6)).unwrap_or(isize::MAX);
                    self.move_by(if key == PageUp { -step } else { step });
                }
                Home => self.move_by(isize::MIN),
                End => self.move_by(isize::MAX),
                Char(' ') => {
                    if let Some(id) = self.selected() {
                        return self.save(id, |b| b.toggle(id));
                    }
                }
                Char('n') | Enter if !self.resource().saving => {
                    if self.resource().refreshing() {
                        self.data.cancel(&());
                    }
                    if let Some(id) = self.selected() {
                        let content = self.resource().value.map_or("", |b| b.note(id)).to_owned();
                        self.text.set_value(content);
                        self.mode = Mode::Note(id);
                        self.validate_note();
                    }
                }
                _ => {}
            },
        }
        Cmd::none()
    }
}

#[cfg(feature = "http")]
fn transient(e: &DataError) -> bool {
    e.transient_http()
}
#[cfg(not(feature = "http"))]
fn transient(_: &DataError) -> bool {
    false
}

impl App for Inbox {
    type Message = Msg;
    fn init(&mut self) -> Cmd<Msg> {
        if let Some(cache) = self.config.cache.clone() {
            self.restoring = true;
            let cfg = self.config.clone();
            Cmd::perform(move || Msg::Restored(cfg.restore(&cache)))
        } else {
            self.load()
        }
    }
    fn tick_rate(&self) -> Option<Duration> {
        let period = self.observer.as_ref()?.tick_rate()?;
        self.can_refresh().then_some(period)
    }
    fn on_tick(&self) -> Option<Msg> {
        self.tick_rate().map(|_| Msg::Refresh)
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        Some(Msg::Input(event))
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Restored(result) => return self.restored(result),
            Msg::Loaded(reply) => self.loaded(reply),
            Msg::Saved(reply) => return self.saved(reply),
            Msg::Refresh => return self.auto_refresh(None),
            Msg::Input(Event::FocusGained) => return self.auto_refresh(Some(true)),
            Msg::Input(Event::FocusLost) => return self.auto_refresh(Some(false)),
            Msg::Input(Event::Resize(size)) => self.resize(size),
            Msg::Input(Event::Mouse(event)) => return self.mouse(event),
            Msg::Input(Event::Key(key)) if key.kind != KeyEventKind::Release => {
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                    return self.quit();
                }
                return self.key(key.code);
            }
            Msg::Input(Event::Paste(text)) if self.ticket.is_none() => match self.mode {
                Mode::Filter => {
                    if self.search.paste_line(text, 4096) {
                        self.reproject(self.selected())
                    }
                }
                Mode::Note(_) => {
                    if self.text.paste_line(text, 4096) {
                        self.validate_note()
                    }
                }
                Mode::Jump => self.jump.search(
                    text.chars()
                        .filter(|c| !c.is_control())
                        .take(4096)
                        .collect::<String>(),
                ),
                Mode::Browse | Mode::Inspect => {}
            },
            _ => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        self.draw(frame)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    cli::run()
}
