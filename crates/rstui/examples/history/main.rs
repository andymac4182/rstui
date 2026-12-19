//! Read and write local chat history with bounded, bidirectional paging.
//! Use --state to choose the SQLite database.
//! Pass `-- --bench` to profile a private database.
pub(crate) mod store;
#[cfg(test)]
mod tests;
mod view;

use rstui::{core::Backend, prelude::*};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use store::{CHANNELS, PAGE, Post, WINDOW};

const MAX_INPUT: usize = 4096;
const TARGETS: [PageTarget; 3] = [PageTarget::First, PageTarget::Before, PageTarget::After];

pub(crate) enum Msg {
    Input(Event),
    Loaded(PageReply<HistoryEntry<Post>, HistoryCursor>),
    Sent(Result<(), DataError>),
}

pub(crate) struct History {
    path: Arc<Path>,
    channel: usize,
    rows: PageLoader<HistoryEntry<Post>, HistoryCursor>,
    selected: usize,
    height: u16,
    draft: TextEdit,
    composing: bool,
    saving: bool,
    failed: bool,
    quitting: bool,
}

impl History {
    pub(crate) fn new(path: PathBuf, height: u16) -> Self {
        Self {
            path: path.into(),
            channel: 0,
            rows: PageLoader::new(WINDOW.try_into().unwrap()),
            selected: 0,
            height,
            draft: TextEdit::new(),
            composing: false,
            saving: false,
            failed: false,
            quitting: false,
        }
    }

    fn load(&mut self, target: PageTarget) -> Cmd<Msg> {
        let channel = CHANNELS[self.channel];
        let path = self.path.clone();
        self.rows.load(
            target,
            move |cursor, _| store::read(&path, channel, cursor.copied()),
            Msg::Loaded,
        )
    }

    fn loaded(&mut self, reply: PageReply<HistoryEntry<Post>, HistoryCursor>) {
        let old = self.rows.pages().len();
        let anchor = self.selected;
        match self.rows.apply(reply) {
            PageChange::Reset => self.selected = self.rows.pages().len().saturating_sub(1),
            PageChange::Extended(shift) => {
                self.selected = shift.restore(anchor, old).unwrap_or_else(|| {
                    if shift.removed_front > 0 {
                        0
                    } else {
                        self.rows.pages().len().saturating_sub(1)
                    }
                });
            }
            PageChange::Failed(_) | PageChange::Ignored => {}
        }
    }

    fn move_by(&mut self, delta: isize) -> Cmd<Msg> {
        // Prefetch before the reader reaches an edge. Preserve the message
        // under the cursor as older pages are prepended and new ones expire.
        let len = self.rows.pages().len();
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(len.saturating_sub(1));
        let target = if delta < 0 && self.selected < PAGE / 2 {
            PageTarget::Before
        } else if delta > 0 && len.saturating_sub(self.selected) <= PAGE / 2 {
            PageTarget::After
        } else {
            return Cmd::none();
        };
        self.load(target)
    }

    fn quit(&mut self) -> Cmd<Msg> {
        if self.saving {
            self.quitting = true;
            Cmd::none()
        } else {
            Cmd::quit()
        }
    }

    fn key(&mut self, key: KeyCode) -> Cmd<Msg> {
        use KeyCode::*;
        if self.saving {
            return if key == Char('q') {
                self.quit()
            } else {
                Cmd::none()
            };
        }
        if self.composing {
            match key {
                Esc => {
                    self.draft.clear();
                    self.composing = false;
                    self.failed = false;
                }
                Enter if !self.draft.value().trim().is_empty() => {
                    self.saving = true;
                    self.failed = false;
                    let path = self.path.clone();
                    let channel = CHANNELS[self.channel];
                    let body = self.draft.value().to_owned();
                    return Cmd::perform(move || Msg::Sent(store::send(&path, channel, &body)));
                }
                Char(_) if self.draft.len() >= MAX_INPUT => {}
                _ => {
                    self.draft.edit_key(key);
                }
            }
            return Cmd::none();
        }
        let step = self.height.saturating_sub(4).clamp(1, PAGE as u16) as isize;
        match key {
            Esc | Char('q') => return self.quit(),
            Enter | Char('i') => self.composing = true,
            Left | Right | Tab => {
                self.channel = (self.channel + if key == Left { CHANNELS.len() - 1 } else { 1 })
                    % CHANNELS.len();
                self.rows.clear();
                self.selected = 0;
                return self.load(PageTarget::First);
            }
            Char('r') | End => return self.load(PageTarget::First),
            Char('[') => return self.load(PageTarget::Before),
            Char(']') => return self.load(PageTarget::After),
            Up | Char('k') => return self.move_by(-1),
            Down | Char('j') => return self.move_by(1),
            PageUp => return self.move_by(-step),
            PageDown => return self.move_by(step),
            _ => {}
        }
        Cmd::none()
    }
}

impl App for History {
    type Message = Msg;
    fn init(&mut self) -> Cmd<Msg> {
        self.load(PageTarget::First)
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        Some(Msg::Input(event))
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Loaded(reply) => self.loaded(reply),
            Msg::Sent(result) => {
                self.saving = false;
                if result.is_err() {
                    self.failed = true;
                    self.quitting = false;
                    return Cmd::none();
                }
                self.draft.clear();
                self.composing = false;
                if self.quitting {
                    return Cmd::quit();
                }
                self.rows.cancel(PageTarget::First);
                return self.load(PageTarget::First);
            }
            Msg::Input(Event::Key(k)) if k.kind != KeyEventKind::Release => {
                if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
                    return self.quit();
                }
                return self.key(k.code);
            }
            Msg::Input(Event::Paste(text)) if self.composing && !self.saving => {
                self.draft
                    .paste_line(text, MAX_INPUT.saturating_sub(self.draft.len()));
            }
            Msg::Input(Event::Mouse(m)) if !self.composing => match m.kind {
                MouseEventKind::ScrollUp => return self.move_by(-3),
                MouseEventKind::ScrollDown => return self.move_by(3),
                _ => {}
            },
            Msg::Input(Event::Resize(size)) => self.height = size.height,
            _ => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        self.draw(frame)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = match (args.next(), args.next(), args.next()) {
        (None, None, None) => AppDir::State
            .ensure(env!("CARGO_PKG_NAME"))?
            .join("history.sqlite3"),
        (Some(flag), Some(path), None) if flag == "--state" => path.into(),
        (Some(flag), None, None) if flag == "--bench" => return Ok(store::bench()?),
        _ => return Err("usage: history [--state FILE | --bench]".into()),
    };
    let size = rstui::terminal::CrosstermBackend::new(std::io::stdout()).size()?;
    store::prepare(&path)?;
    rstui::run(History::new(path, size.height))?;
    Ok(())
}
