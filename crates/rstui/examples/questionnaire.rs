//! Edit a JSON Schema file, then review the answers before exporting JSON.
//! With no path, a built-in notification preferences schema is used.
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

struct Questionnaire {
    form: JsonForm,
    reviewing: bool,
    accepted: bool,
}
impl Questionnaire {
    fn new(schema: &Value) -> Result<Self, JsonFormError> {
        Ok(Self {
            form: JsonForm::new(schema)?,
            reviewing: false,
            accepted: false,
        })
    }
}
impl App for Questionnaire {
    type Message = KeyCode;
    fn on_event(&self, event: Event) -> Option<KeyCode> {
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => Some(k.code),
            _ => None,
        }
    }
    fn update(&mut self, key: KeyCode) -> Cmd<KeyCode> {
        use KeyCode::*;
        if self.reviewing {
            match key {
                Char('y' | 'Y') => {
                    self.accepted = true;
                    return Cmd::quit();
                }
                Esc | Char('n' | 'N') => self.reviewing = false,
                _ => {}
            }
        } else {
            match key {
                Esc => return Cmd::quit(),
                F(2) => self.form.reset(),
                Enter => self.reviewing = self.form.validate().is_ok(),
                _ => {
                    self.form.key(key);
                }
            }
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let block = Block::bordered().title_str(" Questionnaire ");
        let mut body = block.inner(area);
        frame.render_widget(block, area);
        let help = if self.reviewing {
            "Export these answers?   Y  Export JSON    N  Edit"
        } else {
            "Tab  Next    ← →  Choose    Space  Toggle    F2  Reset    Enter  Review    Esc  Cancel"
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
    let schema = match std::env::args_os().nth(1) {
        Some(path) => json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?,
        None => example(),
    };
    let mut app = rstui::run(Questionnaire::new(&schema)?)?;
    if app.accepted {
        let mut out = std::io::stdout().lock();
        json::to_writer(&mut out, &app.form.answers()?)?;
        writeln!(out)?;
    }
    Ok(())
}

#[test]
fn a_second_key_is_required_before_exporting() {
    let mut h = Harness::new(Questionnaire::new(&example()).unwrap(), 400, 120);
    assert!(h.snapshot().contains("Mentions only"));
    h.message(KeyCode::Enter);
    assert!(h.snapshot().contains("Export these answers?"));
    h.message(KeyCode::Esc);
    assert!(!h.app().accepted);
    assert!(h.is_running());
    h.message(KeyCode::Enter);
    h.message(KeyCode::Char('y'));
    assert!(h.app().accepted);
    assert!(!h.is_running());
}
