//! Edit a JSON Schema file, then review the answers before exporting JSON.
//! With no path, a built-in notification preferences schema is used.
//! Pass `--answers PATH` to open a versioned JSON document and save
//! changes on confirmation. Use `--features sqlite` and `--sqlite PATH`
//! to coordinate writers in several processes.
use rstui::{
    data::json::{self, Value, json},
    prelude::*,
};
use std::{error::Error, io::Write};

fn example() -> Value {
    json!({
        "type":"object",
        "properties":{
            "channel":{"type":"string","title":"Channel","default":"support","minLength":2,"maxLength":40},
            "email":{"type":"object","title":"Email alerts","properties":{
                "address":{"type":"string","title":"Recipient","minLength":3},
                "digest":{"type":"boolean","title":"Daily digest","default":false}
            },"required":["address"]},
            "notify":{"type":"boolean","title":"Notifications","default":false},
            "priority":{"type":"string","title":"Priority","oneOf":[
                {"title":"All messages","const":"all"},{"title":"Mentions only","const":"mentions"}
            ],"default":"mentions"},
            "quiet_hours":{"type":"number","title":"Quiet hours","minimum":0,"maximum":24,"default":8.5},
            "tags":{"type":"array","title":"Team","items":{"enum":["Support","Operations","Sales"]},
                "minItems":1,"maxItems":2,"default":["Support"]}
        },
        "required":["channel","priority","tags","notify"]
    })
}

#[derive(PartialEq, Eq)]
enum Phase {
    Editing,
    Reviewing,
    Saving,
    Failed(&'static str),
    ConfirmReload,
    Loading,
}
struct Target {
    schema: std::sync::Arc<Value>,
    document: Document,
    revision: DocumentRevision,
}

enum Msg {
    Key(KeyCode),
    Written(Submission, Result<DocumentRevision, DataError>),
    Reloaded(Option<Box<(JsonForm, DocumentRevision)>>),
}

struct Questionnaire {
    form: JsonForm,
    phase: Phase,
    export: bool,
    target: Option<Target>,
}

fn load(schema: &Value, doc: &Document) -> Result<(JsonForm, DocumentRevision), Box<dyn Error>> {
    let (values, revision) = doc.load::<Value>()?;
    let form = match values {
        Some(v) => JsonForm::restore(schema, &v)?,
        None => JsonForm::new(schema)?,
    };
    Ok((form, revision))
}

impl Questionnaire {
    fn open(schema: Value, source: Option<Document>) -> Result<Self, Box<dyn Error>> {
        let (form, target) = match source {
            None => (JsonForm::new(&schema)?, None),
            Some(document) => {
                let (form, revision) = load(&schema, &document)?;
                (
                    form,
                    Some(Target {
                        schema: schema.into(),
                        document,
                        revision,
                    }),
                )
            }
        };
        Ok(Self {
            form,
            target,
            export: false,
            phase: Phase::Editing,
        })
    }

    fn confirm(&mut self) -> Cmd<Msg> {
        let Some(target) = &self.target else {
            self.export = true;
            return Cmd::quit();
        };
        let Ok((ticket, answers)) = self.form.begin_submit() else {
            self.phase = Phase::Editing;
            return Cmd::none();
        };
        let data = json::to_value(answers);
        let revision = target.revision.clone();
        self.phase = Phase::Saving;
        Cmd::perform(move || {
            Msg::Written(
                ticket,
                data.map_err(DataError::from)
                    .and_then(|value| revision.save(&value)),
            )
        })
    }

    fn key(&mut self, key: KeyCode) -> Cmd<Msg> {
        use KeyCode::*;
        match self.phase {
            Phase::Editing => match key {
                Esc => return Cmd::quit(),
                F(2) => self.form.reset(),
                Enter => {
                    if self.form.validate().is_ok() {
                        self.phase = Phase::Reviewing;
                    }
                }
                _ => {
                    self.form.key(key);
                }
            },
            Phase::Reviewing => match key {
                Char('y' | 'Y') => return self.confirm(),
                Esc | Char('n' | 'N') => self.phase = Phase::Editing,
                Tab | BackTab => {
                    self.form.key(key);
                }
                _ => {}
            },
            Phase::Failed(_) => match key {
                Char('r' | 'R') => self.phase = Phase::ConfirmReload,
                Esc | Char('n' | 'N') => self.phase = Phase::Editing,
                _ => {}
            },
            Phase::ConfirmReload => match key {
                Char('y' | 'Y') => {
                    if let Some(target) = &self.target {
                        let doc = target.document.clone();
                        let schema = target.schema.clone();
                        self.phase = Phase::Loading;
                        return Cmd::perform(move || {
                            Msg::Reloaded(load(&schema, &doc).ok().map(Box::new))
                        });
                    }
                }
                Esc | Char('n' | 'N') => self.phase = Phase::Editing,
                _ => {}
            },
            Phase::Saving | Phase::Loading => {}
        }
        Cmd::none()
    }

    // Only explicit export mode writes the answers to standard output.
    fn finish(mut self, mut out: impl Write) -> Result<(), Box<dyn Error>> {
        if self.export {
            json::to_writer(&mut out, &self.form.answers()?)?;
            writeln!(out)?;
        }
        Ok(())
    }
}
impl App for Questionnaire {
    type Message = Msg;
    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => Some(Msg::Key(k.code)),
            _ => None,
        }
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Key(key) => return self.key(key),
            Msg::Written(ticket, result) => {
                let failure = match result {
                    Ok(_) => None,
                    Err(DataError::Conflict) => Some("Answers changed on disk"),
                    Err(_) => Some("Save failed"),
                };
                let outcome = failure.map_or(Ok(()), |text| Err(text.to_owned()));
                if self.form.finish_submit(&ticket, outcome) {
                    if let Some(problem) = failure {
                        self.phase = Phase::Failed(problem);
                    } else {
                        return Cmd::quit();
                    }
                }
            }
            Msg::Reloaded(reply) if self.phase == Phase::Loading => {
                if let (Some(saved), Some(target)) = (reply, &mut self.target) {
                    (self.form, target.revision) = *saved;
                    self.phase = Phase::Editing;
                } else {
                    self.phase = Phase::Failed("Reload failed");
                }
            }
            Msg::Reloaded(_) => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let title = match self.phase {
            Phase::Failed(text) => text,
            _ => "Questionnaire",
        };
        let block = Block::bordered().title_str(title);
        let mut body = block.inner(area);
        frame.render_widget(block, area);
        let help = match self.phase {
            Phase::Editing => {
                "Tab  Next    ← →  Choose    Space  Toggle    F2  Reset    Enter  Review    Esc  Cancel"
            }
            Phase::Reviewing if self.target.is_some() => {
                "Save these answers?   Y  Save    N  Edit    Tab  Next"
            }
            Phase::Reviewing => "Export these answers?   Y  Export JSON    N  Edit    Tab  Next",
            Phase::Saving => "Saving…",
            Phase::Loading => "Reloading…",
            Phase::Failed(_) => "Draft kept    R  Reload    N  Edit",
            Phase::ConfirmReload => "Discard draft and reload?    Y  Reload    N  Keep draft",
        };
        if body.height > 1 {
            body.height -= 1;
            frame.render_widget(help, Rect::new(body.x, body.bottom(), body.width, 1));
        }
        frame.render_widget(
            self.form.view().label_width(28).compact(body.height < 4),
            body,
        );
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    const USAGE: &str = "questionnaire [schema.json] [--answers path | --sqlite path]";
    let mut schema_path = None;
    let mut source = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--answers" && source.is_none() {
            source = Some(Document::json(JsonFile::new(args.next().ok_or(USAGE)?, 1)));
        } else if arg == "--sqlite" && source.is_none() {
            #[cfg(not(feature = "sqlite"))]
            return Err("enable --features sqlite for --sqlite".into());
            #[cfg(feature = "sqlite")]
            {
                source = Some(Document::sqlite(
                    args.next().ok_or(USAGE)?,
                    "questionnaire",
                    "answers",
                    1,
                )?);
            }
        } else if schema_path.is_none() && !arg.to_string_lossy().starts_with('-') {
            schema_path = Some(arg);
        } else {
            return Err(USAGE.into());
        }
    }
    let schema = match schema_path {
        Some(path) => json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?,
        None => example(),
    };
    let app = rstui::run(Questionnaire::open(schema, source)?)?;
    app.finish(std::io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    #[test]
    fn a_second_key_is_required_before_exporting() {
        let mut h = Harness::new(Questionnaire::open(example(), None).unwrap(), 400, 120);
        assert!(h.snapshot().contains("Mentions only"));
        h.message(Msg::Key(Enter));
        assert!(h.snapshot().contains("Export these answers?"));
        h.message(Msg::Key(Esc));
        assert!(!h.app().export);
        assert!(h.is_running());
        h.message(Msg::Key(Enter));
        h.message(Msg::Key(Tab));
        h.message(Msg::Key(Char('y')));
        assert!(h.app().export);
        assert!(!h.is_running());
    }

    fn saved_answers(doc: Document) {
        let open = || Questionnaire::open(example(), Some(doc.clone())).unwrap();
        let mut first = open();
        let mut output = Vec::new();
        open().finish(&mut output).unwrap();
        assert!(doc.load::<Value>().unwrap().0.is_none());
        let mut late = Harness::new(open(), 400, 120);
        let toggle = first.form.presence("/email").unwrap();
        let address = first.form.fields_at("/email/address").unwrap().start;
        first.form.set(toggle, "true");
        first.form.set(address, "ops@example.org");
        let mut a = Harness::new(first, 400, 120);
        a.message(Msg::Key(Enter));
        assert!(a.snapshot().contains("Save these answers?"));
        assert!(doc.load::<Value>().unwrap().0.is_none());
        a.message(Msg::Key(Char('y')));
        assert!(!a.is_running());
        assert!(!a.app().export);
        assert!(!a.app().form.model().state().dirty());
        assert_eq!(open().form.model().value(address), Some("ops@example.org"));

        for key in [Char('x'), Enter, Char('y')] {
            late.message(Msg::Key(key));
        }
        let channel = late.app().form.fields("channel").unwrap().start;
        let value =
            |h: &Harness<Questionnaire>| h.app().form.model().value(channel).unwrap().to_string();
        assert!(late.is_running());
        assert!(late.snapshot().contains("Answers changed on disk"));
        assert!(value(&late).contains('x'));
        assert!(late.app().form.model().state().dirty());
        assert_eq!(open().form.model().value(channel), Some("support"));
        late.message(Msg::Key(Char('r')));
        assert!(late.snapshot().contains("Discard draft and reload?"));
        late.message(Msg::Key(Char('n')));
        assert!(value(&late).contains('x'));
        for key in [Enter, Char('y'), Char('r'), Char('y')] {
            late.message(Msg::Key(key));
        }
        assert_eq!(value(&late), "support");
        assert_eq!(
            late.app().form.model().value(address),
            Some("ops@example.org")
        );
        assert!(!late.app().form.model().state().dirty());
        assert!(late.app().form.model().active(address));

        let mut restored = open();
        restored.form.set(toggle, "false");
        let mut last = Harness::new(restored, 80, 16);
        last.message(Msg::Key(Enter));
        last.message(Msg::Key(Char('y')));
        assert!(!last.is_running());
        assert!(!open().form.model().active(address));
        assert!(
            doc.load::<Value>()
                .unwrap()
                .0
                .unwrap()
                .get("email")
                .is_none()
        );
        assert!(output.is_empty());
    }

    #[test]
    fn json_restart_and_stale_writes() {
        let temp = tempfile::tempdir().unwrap();
        let doc = Document::json(JsonFile::new(temp.path().join("answers.json"), 1));
        saved_answers(doc);
    }
    #[cfg(feature = "sqlite")]
    #[test]
    fn sqlite_restart_and_stale_writes() {
        let temp = tempfile::tempdir().unwrap();
        let doc = Document::sqlite(
            temp.path().join("answers.db"),
            "questionnaire",
            "answers",
            1,
        )
        .unwrap();
        saved_answers(doc);
    }

    #[test]
    fn reload_failure_keeps_the_local_draft() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("answers.json");
        let doc = Document::json(JsonFile::new(&path, 1));
        let mut h = Harness::new(Questionnaire::open(example(), Some(doc)).unwrap(), 90, 18);
        std::fs::write(&path, b"not JSON").unwrap();
        for key in [Char('x'), Enter, Char('y'), Char('r'), Char('y')] {
            h.message(Msg::Key(key));
        }
        let id = h.app().form.fields("channel").unwrap().start;
        assert!(h.app().form.model().value(id).unwrap().contains('x'));
        assert!(h.snapshot().contains("Reload failed"));
        assert!(h.app().form.model().state().dirty());
        assert_eq!(std::fs::read(&path).unwrap(), b"not JSON");
    }
}
