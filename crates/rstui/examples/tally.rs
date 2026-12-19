//! A minimal persistent application.
//! An optional first argument selects the JSON state file.

use rstui::prelude::*;
use std::fmt::Write;

enum Msg {
    Key(KeyCode),
    Saved(SaveReply),
}

struct Tally {
    count: Persisted<i64>,
    label: String,
    failed: bool,
    quitting: bool,
}

impl Tally {
    fn open(path: impl Into<std::path::PathBuf>) -> Result<Self, DataError> {
        let count = Persisted::json(JsonFile::new(path, 1), || 0_i64)?;
        let label = count.get().to_string();
        Ok(Self {
            count,
            label,
            failed: false,
            quitting: false,
        })
    }
}

impl App for Tally {
    type Message = Msg;

    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => Some(Msg::Key(k.code)),
            _ => None,
        }
    }

    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        use KeyCode::*;
        match msg {
            Msg::Saved(reply) => match self.count.apply(reply) {
                Ok(SaveStatus::Obsolete) => return Cmd::none(),
                Err(_) => {
                    self.failed = true;
                    self.quitting = false;
                    return Cmd::none();
                }
                Ok(_) => {}
            },
            Msg::Key(Esc) if self.failed => return Cmd::quit(),
            Msg::Key(Char('q')) => self.quitting = true,
            Msg::Key(Char('+' | ' ') | Up) => self.count.update(|n| *n = n.saturating_add(1)),
            Msg::Key(Char('-') | Down) => self.count.update(|n| *n = n.saturating_sub(1)),
            Msg::Key(Char('s')) => {}
            _ => return Cmd::none(),
        }
        self.failed = false;
        self.label.clear();
        write!(&mut self.label, "{}", self.count.get()).unwrap();
        if self.quitting && !self.count.dirty() {
            return Cmd::quit();
        }
        // Empty while the writer is busy. Its reply re-enters this reducer
        // and schedules a second snapshot if more edits have arrived.
        self.count.save(Msg::Saved)
    }

    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let prompt = if self.failed {
            "Write failed   s retry   Esc discard and quit"
        } else if self.count.saving() {
            "Saving…"
        } else {
            "+ / - adjust   q save and quit"
        };
        let panel = Block::bordered().title_str(prompt);
        let inner = panel.inner(area);
        frame.render_widget(panel, area);
        frame.render_widget(self.label.as_str(), inner);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = match std::env::args_os().nth(1) {
        Some(file) => file.into(),
        None => AppDir::State
            .path(env!("CARGO_PKG_NAME"))?
            .join("tally.json"),
    };
    rstui::run(Tally::open(path)?)?;
    Ok(())
}

#[test]
fn saved_count_survives_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("tally.json");
    let mut app = Harness::new(Tally::open(&file).unwrap(), 80, 24);
    for key in ['+', '+', '-', 'q'] {
        app.handle(KeyEvent::char(key).into());
    }
    assert!(!app.is_running());
    assert_eq!(*Tally::open(&file).unwrap().count.get(), 1);
}
