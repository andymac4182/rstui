//! The ACP review is modal. Text typed here never enters the prompt,
//! readline history, transcript, plugin events, or the raw wire log.
use super::{ChatApp, Cmd, DriverCmd, KeyCode, KeyEvent, KeyModifiers, Msg, Size};
use crate::acp::{Elicitation, Review};
use rstui::JsonForm;

pub(crate) enum Kind {
    Form(Box<JsonForm>),
    Link { origin: String, url: String },
}

pub(crate) struct Dialog {
    id: u64,
    pub message: String,
    pub kind: Kind,
    pub reviewing: bool,
}

impl Dialog {
    fn new(id: u64, message: String, prompt: Elicitation) -> Option<Self> {
        let kind = match prompt {
            Elicitation::Form(schema) if Elicitation::flat_form(&schema) => {
                Kind::Form(Box::new(JsonForm::new(&schema).ok()?))
            }
            Elicitation::Form(_) => return None,
            Elicitation::Url { origin, url } => Kind::Link { origin, url },
        };
        Some(Self {
            id,
            message,
            kind,
            reviewing: false,
        })
    }

    /// Consent requires room for the full canonical origin and both control rows.
    pub fn fits(&self, size: Size) -> bool {
        size.height >= 12
            && size.width >= 60
            && match &self.kind {
                Kind::Form(_) => true,
                Kind::Link { origin, .. } => origin.len() + 2 <= usize::from(size.width),
            }
    }

    fn key(&mut self, key: KeyEvent, size: Size) -> Option<Review> {
        match key.code {
            KeyCode::Esc => return Some(Review::Cancel),
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Some(Review::Decline);
            }
            _ if !self.fits(size) || key.modifiers.contains(KeyModifiers::CONTROL) => return None,
            _ => {}
        }
        match &mut self.kind {
            Kind::Form(form) if self.reviewing => match key.code {
                KeyCode::Char('y' | 'Y') => {
                    let answers = form.answers().ok()?;
                    return Some(
                        serde_json::to_value(answers).map_or(Review::Invalid, Review::Answers),
                    );
                }
                KeyCode::Char('n' | 'N') => self.reviewing = false,
                KeyCode::Tab | KeyCode::BackTab => {
                    form.key(key.code);
                }
                _ => {}
            },
            Kind::Form(form) => {
                if key.code == KeyCode::Enter {
                    self.reviewing = form.validate().is_ok();
                } else {
                    form.key(key.code);
                }
            }
            Kind::Link { .. } => match key.code {
                KeyCode::Char('y' | 'Y') => self.reviewing = true,
                KeyCode::Char('n' | 'N') => return Some(Review::Decline),
                KeyCode::Enter if self.reviewing => return Some(Review::AcceptUrl),
                _ => {}
            },
        }
        None
    }
}

impl ChatApp {
    pub(crate) fn review(&self) -> Option<&Dialog> {
        self.review.as_ref()
    }

    pub(super) fn request_review(&mut self, id: u64, message: String, prompt: Elicitation) {
        if let Some(dialog) = Dialog::new(id, message, prompt) {
            self.review = Some(dialog);
        } else {
            if let Some(driver) = &self.driver {
                driver.send(DriverCmd::Review {
                    id,
                    choice: Review::Invalid,
                });
            }
            self.toast("agent requested an unsupported form");
        }
    }

    pub(super) fn review_key(&mut self, key: KeyEvent) -> Cmd<Msg> {
        if let Some(dialog) = &mut self.review {
            if let Some(choice) = dialog.key(key, self.last_size) {
                if let Some(driver) = &self.driver {
                    driver.send(DriverCmd::Review {
                        id: dialog.id,
                        choice,
                    });
                }
                self.review = None;
            }
        }
        Cmd::none()
    }
}
