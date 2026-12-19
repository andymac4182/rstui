//! Full-screen shortcut preferences with coalesced background persistence.
//! Pass a JSON path to use an isolated settings document.

use rstui::{core::Backend, prelude::*};
use std::{error::Error, path::PathBuf, time::Instant};

struct Shortcuts {
    maps: Keymaps,
    panel: ShortcutPreferences,
    settings: Persisted<ShortcutSettings>,
    size: Size,
    clock: Instant,
    status: &'static str,
    closing: bool,
}
enum Msg {
    Input(Event),
    Saved(SaveReply),
}

fn body(size: Size) -> Rect {
    Rect::new(
        0,
        0,
        size.width,
        if size.height > 2 {
            size.height - 1
        } else {
            size.height
        },
    )
}

impl Shortcuts {
    fn open(path: PathBuf, size: Size, report_releases: bool) -> Result<Self, Box<dyn Error>> {
        let mut maps = Keymaps::new();
        maps.bind(Action::Custom("inbox.archive"), "ctrl+a");
        maps.bind(Action::Custom("inbox.refresh"), "ctrl+r");
        maps.bind_in("inbox", Action::Custom("inbox.reply"), "r");
        maps.set_context("inbox");
        let settings =
            Persisted::json(JsonFile::new(path, 1), || ShortcutSettings::capture(&maps))?;
        settings.get().restore(&mut maps)?;
        let panel =
            ShortcutPreferences::new(&maps).track_releases(if report_releases { 8 } else { 0 });
        Ok(Self {
            maps,
            panel,
            settings,
            size,
            clock: Instant::now(),
            status: "Ctrl+V records the next key literally. Delete disables a shortcut.",
            closing: false,
        })
    }
    fn write(&mut self) -> Cmd<Msg> {
        self.status = "Saving…";
        self.settings.save(Msg::Saved)
    }
}
impl App for Shortcuts {
    type Message = Msg;
    fn on_event(&self, event: Event) -> Option<Msg> {
        Some(Msg::Input(event))
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Saved(reply) => match self.settings.apply(reply) {
                Ok(SaveStatus::Clean) if self.closing => return Cmd::quit(),
                Ok(SaveStatus::Clean) => self.status = "Saved",
                Ok(SaveStatus::Dirty) => return self.write(),
                Ok(SaveStatus::Obsolete) => {}
                Err(_) => {
                    self.closing = false;
                    self.status = "Save failed. Esc retries. Ctrl+D exits without saving.";
                }
            },
            Msg::Input(Event::Resize(size)) => self.size = size,
            Msg::Input(_) if self.closing => {}
            Msg::Input(Event::Mouse(mouse))
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) =>
            {
                if let Some(i) = self.panel.hit_test(body(self.size), mouse.position) {
                    self.panel.select(i);
                }
            }
            Msg::Input(event) => {
                if self.settings.dirty()
                    && !self.settings.saving()
                    && event.as_key_press()
                        == Some(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL))
                {
                    return Cmd::quit();
                }
                let now = self.clock.elapsed().as_millis() as u64;
                match self
                    .panel
                    .handle_event(&event, now, &mut self.maps, body(self.size))
                {
                    PreferenceChange::Close if self.settings.dirty() => {
                        self.closing = true;
                        return self.write();
                    }
                    PreferenceChange::Close => return Cmd::quit(),
                    PreferenceChange::Saved(_) | PreferenceChange::Profile(_) => {
                        self.settings.set(ShortcutSettings::capture(&self.maps));
                        return self.write();
                    }
                    PreferenceChange::Full => {
                        self.status = "Eight chords recorded. Backspace undoes the last one."
                    }
                    _ => {}
                }
            }
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let area = body(frame.size());
        frame.render_widget(&self.panel, area);
        if area.height < frame.area().height {
            frame.render_widget(self.status, Rect::new(0, area.height, area.width, 1));
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut path = None;
    let mut releases = false;
    for arg in std::env::args_os().skip(1) {
        if arg == "--releases" {
            releases = true
        } else if path.replace(PathBuf::from(arg)).is_some() {
            return Err("expected [--releases] [FILE]".into());
        }
    }
    let path = match path {
        Some(path) => path,
        None => AppDir::State
            .path(env!("CARGO_PKG_NAME"))?
            .join("shortcuts.json"),
    };
    let size = rstui::terminal::CrosstermBackend::new(std::io::stdout()).size()?;
    rstui::run(Shortcuts::open(path, size, releases)?)?;
    Ok(())
}

#[test]
fn a_saved_shortcut_is_used_after_restarting() {
    use KeyCode::*;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shortcuts.json");
    let size = Size::new(400, 120);
    let mut app = Harness::new(
        Shortcuts::open(path.clone(), size, false).unwrap(),
        400,
        120,
    );
    for code in [Enter, F(6), Enter] {
        app.handle(KeyEvent::from_code(code).into());
    }
    assert!(app.snapshot().contains("Saved"));
    let mut reopened = Shortcuts::open(path, size, false).unwrap();
    assert_eq!(
        reopened.maps.resolve(&F(6).into(), 1),
        Some(Action::Custom("inbox.reply"))
    );
}
