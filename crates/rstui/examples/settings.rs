//! A two-step notification settings editor. Pass a file path for an
//! isolated workspace. The model stays editable while the save runs.
use rstui::prelude::*;
use serde::{Deserialize, Serialize};
use std::{error::Error, path::PathBuf};

#[derive(Clone, Serialize, Deserialize)]
struct Settings {
    channel: String,
    visibility: String,
    history: i64,
    watch: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            channel: "release".into(),
            visibility: "Team".into(),
            history: 30,
            watch: true,
        }
    }
}
struct Editor {
    form: FormModel,
    settings: Persisted<Settings>,
    message: &'static str,
    confirm: bool,
}
enum Msg {
    Key(KeyCode),
    Saved(Submission, SaveReply),
}
impl Editor {
    fn open(path: PathBuf) -> Result<Self, Box<dyn Error>> {
        let settings = Persisted::json(JsonFile::new(path, 1), Settings::default)?;
        let value = settings.get();
        let form = FormModel::new([
            FieldSpec::new(1, "Channel", FieldKind::Text)
                .initial(&value.channel)
                .required()
                .validate(|name| {
                    if name.chars().any(char::is_whitespace) {
                        Err("Use a single word")
                    } else {
                        Ok(())
                    }
                })
                .hint("Choose a name without spaces"),
            FieldSpec::new(
                2,
                "Visibility",
                FieldKind::choices(["Private", "Team", "Public"]),
            )
            .initial(&value.visibility)
            .required()
            .hint("Use Left and Right"),
            FieldSpec::new(3, "History", FieldKind::Integer { min: 1, max: 365 })
                .initial(value.history.to_string())
                .required()
                .hint("Keep 1 to 365 days")
                .step(1),
            FieldSpec::new(4, "Watch", FieldKind::Toggle)
                .initial(value.watch.to_string())
                .hint("Space toggles notifications")
                .step(1),
        ])?;
        Ok(Self {
            form,
            settings,
            message: "",
            confirm: false,
        })
    }
    fn submit(&mut self) -> Cmd<Msg> {
        let Ok(ticket) = self.form.begin_submit() else {
            return Cmd::none();
        };
        let value = Settings {
            channel: self.form.value(1).unwrap().to_owned(),
            visibility: self.form.value(2).unwrap().to_owned(),
            history: self.form.integer(3).unwrap(),
            watch: self.form.checked(4).unwrap(),
        };
        self.settings.update(|settings| *settings = value);
        self.message = "";
        self.settings.save(move |reply| Msg::Saved(ticket, reply))
    }
}
impl App for Editor {
    type Message = Msg;
    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => Some(Msg::Key(k.code)),
            _ => None,
        }
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Saved(ticket, reply) => {
                let result = match self.settings.apply(reply) {
                    Ok(SaveStatus::Obsolete) => return Cmd::none(),
                    Ok(_) => Ok(()),
                    Err(e) => Err(e.to_string()),
                };
                self.form.finish_submit(&ticket, result);
                self.message = if self.form.state().submit_error().is_some() {
                    "Save failed. Check the file and try again"
                } else if self.form.state().dirty() {
                    "Saved. Newer edits are still pending"
                } else {
                    "Saved"
                };
            }
            Msg::Key(KeyCode::Esc) => {
                if !self.settings.saving() {
                    if !self.form.state().dirty() || self.confirm {
                        return Cmd::quit();
                    }
                    self.confirm = true;
                    self.message = "Unsaved edits. Esc again discards them";
                }
            }
            Msg::Key(key) => {
                self.message = "";
                self.confirm = false;
                if key == KeyCode::F(2) {
                    if !self.settings.saving() {
                        self.form.reset();
                    }
                } else if self.form.key(key) == FormAction::Submit {
                    return self.submit();
                }
            }
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let title = if self.form.step() == 0 {
            " 1/2  Channel "
        } else {
            " 2/2  History & notifications "
        };
        let block = Block::bordered().title_str(title);
        let mut body = block.inner(area);
        frame.render_widget(block, area);
        let status = if self.settings.saving() {
            "Saving…"
        } else if !self.message.is_empty() {
            self.message
        } else if self.form.step() == 0 {
            "Tab  Next field    Enter  Continue    F2  Reset    Esc  Exit"
        } else {
            "Shift-Tab  Back    Enter  Save    F2  Reset    Esc  Exit"
        };
        if body.height > 1 {
            body.height -= 1;
            frame.render_widget(status, Rect::new(body.x, body.bottom(), body.width, 1));
        }
        frame.render_widget(
            GeneratedForm::new(&self.form).compact(body.height < 4),
            body,
        );
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let path = match std::env::args_os().nth(1) {
        Some(path) => path.into(),
        None => AppDir::State
            .path(env!("CARGO_PKG_NAME"))?
            .join("settings.json"),
    };
    rstui::run(Editor::open(path)?)?;
    Ok(())
}

#[test]
fn settings_are_validated_and_survive_restart() {
    use KeyCode::*;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("prefs.json");
    let mut app = Harness::new(Editor::open(path.clone()).unwrap(), 400, 120);
    for k in [Char(' '), Enter] {
        app.handle(KeyEvent::from_code(k).into());
    }
    assert!(app.snapshot().contains("Use a single word"));
    assert!(!path.exists());
    for k in [
        Backspace,
        Char('s'),
        Tab,
        Right,
        Enter,
        Backspace,
        Char('6'),
        Tab,
        Char(' '),
        Enter,
    ] {
        app.handle(KeyEvent::from_code(k).into());
    }
    assert!(app.snapshot().contains("Saved"));
    let restarted = Editor::open(path).unwrap();
    assert_eq!(restarted.form.value(1), Some("releases"));
    assert_eq!(restarted.form.value(2), Some("Public"));
    assert_eq!(restarted.form.integer(3), Some(36));
    assert_eq!(restarted.form.checked(4), Some(false));
}
