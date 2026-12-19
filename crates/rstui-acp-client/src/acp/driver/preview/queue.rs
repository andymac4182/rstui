//! Present one approval or elicitation at a time. The transport stays live
//! while the user is reviewing. Reply handles remain on the driver side.
use super::super::super::{AcpEvent, Elicitation, PermissionChoice, PermissionOption, Review};
use agent_client_protocol::{
    Error, Result,
    v2::{Responder, schema as acp},
};
use std::{collections::VecDeque, sync::mpsc::Sender};

pub(super) struct Queue {
    tx: Sender<AcpEvent>,
    next: u64,
    items: VecDeque<Pending>,
}
struct Pending {
    ticket: u64,
    event: Option<AcpEvent>,
    reply: Reply,
}
enum Reply {
    Permission(
        Responder<acp::RequestPermissionResponse>,
        Vec<acp::PermissionOptionId>,
    ),
    Review(Responder<acp::CreateElicitationResponse>, bool),
}

// Check the wire shape for custom drivers too. The Rust protocol
// types have an open-ended fallback, while other SDKs reject extra kinds.
fn flat_content(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    value.as_object().is_some_and(|fields| {
        fields.values().all(|v| match v {
            Value::String(_) | Value::Bool(_) | Value::Number(_) => true,
            Value::Array(items) => items.iter().all(Value::is_string),
            Value::Null | Value::Object(_) => false,
        })
    })
}

fn cancelled() -> acp::RequestPermissionOutcome {
    acp::RequestPermissionOutcome::Cancelled(acp::CancelledPermissionOutcome::new())
}

impl Reply {
    fn id(&self) -> &acp::RequestId {
        match self {
            Self::Permission(r, _) => r.id(),
            Self::Review(r, _) => r.id(),
        }
    }
    fn dismiss(self) -> Result<()> {
        match self {
            Self::Permission(r, _) => r.respond(acp::RequestPermissionResponse::new(cancelled())),
            Self::Review(r, _) => r.respond(acp::CreateElicitationResponse::new(
                acp::ElicitationAction::Cancel,
            )),
        }
    }
}

fn destination(href: &str) -> Option<(String, String)> {
    if href.chars().any(char::is_control) {
        return None;
    }
    let url = url::Url::parse(href).ok()?;
    (url.scheme() == "https"
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| (url.origin().ascii_serialization(), url.to_string()))
}

impl Queue {
    pub fn new(tx: Sender<AcpEvent>) -> Self {
        Self {
            tx,
            next: 0,
            items: VecDeque::new(),
        }
    }
    fn enqueue(&mut self, reply: Reply, event: impl FnOnce(u64) -> AcpEvent) -> Result<()> {
        if self.items.len() >= 128 {
            return reply.dismiss();
        }
        self.next = self.next.wrapping_add(1);
        self.items.push_back(Pending {
            ticket: self.next,
            event: Some(event(self.next)),
            reply,
        });
        self.show();
        Ok(())
    }
    fn show(&mut self) {
        if let Some(event) = self.items.front_mut().and_then(|p| p.event.take()) {
            let _ = self.tx.send(event);
        }
    }
    pub fn permission(
        &mut self,
        active: Option<&acp::SessionId>,
        request: acp::RequestPermissionRequest,
        reply: Responder<acp::RequestPermissionResponse>,
    ) -> Result<()> {
        if Some(&request.session_id) != active || request.options.is_empty() {
            return reply.respond(acp::RequestPermissionResponse::new(cancelled()));
        }
        let (ids, options) = request
            .options
            .into_iter()
            .map(|o| {
                let option = PermissionOption {
                    option_id: o.option_id.0.to_string(),
                    label: o.name,
                };
                (o.option_id, option)
            })
            .unzip();
        let mut title = request.title;
        if let Some(description) = request.description {
            title.push_str(" · ");
            title.push_str(&description);
        }
        self.enqueue(Reply::Permission(reply, ids), |id| AcpEvent::Permission {
            id,
            title,
            options,
        })
    }
    pub fn elicit(
        &mut self,
        active: Option<&acp::SessionId>,
        request: acp::CreateElicitationRequest,
        reply: Responder<acp::CreateElicitationResponse>,
    ) -> Result<()> {
        let (scope, prompt) = match request.mode {
            acp::ElicitationMode::Form(form) => (
                form.scope,
                Elicitation::Form(serde_json::to_value(form.requested_schema)?),
            ),
            acp::ElicitationMode::Url(link) => {
                let Some((origin, url)) = destination(&link.url) else {
                    return reply.respond_with_error(Error::invalid_params());
                };
                (link.scope, Elicitation::Url { origin, url })
            }
            _ => return reply.respond_with_error(Error::invalid_params()),
        };
        if !matches!(scope,acp::ElicitationScope::Session(scope) if Some(&scope.session_id)==active)
        {
            return reply.respond(acp::CreateElicitationResponse::new(
                acp::ElicitationAction::Cancel,
            ));
        }
        if matches!(&prompt, Elicitation::Form(schema) if !Elicitation::flat_form(schema)) {
            return reply.respond_with_error(Error::invalid_params());
        }
        let form = matches!(prompt, Elicitation::Form(_));
        self.enqueue(Reply::Review(reply, form), |id| AcpEvent::Elicitation {
            id,
            message: request.message,
            prompt,
        })
    }
    pub fn choose(&mut self, ticket: u64, choice: PermissionChoice) -> Result<()> {
        if !self
            .items
            .front()
            .is_some_and(|p| p.ticket == ticket && matches!(p.reply, Reply::Permission(..)))
        {
            return Ok(());
        }
        if let Some(Pending {
            reply: Reply::Permission(responder, ids),
            ..
        }) = self.items.pop_front()
        {
            let outcome = match choice {
                PermissionChoice::Cancelled => cancelled(),
                PermissionChoice::Selected(value) => ids
                    .into_iter()
                    .find(|id| id.0.as_ref() == value)
                    .map_or_else(cancelled, |id| {
                        acp::RequestPermissionOutcome::Selected(
                            acp::SelectedPermissionOutcome::new(id),
                        )
                    }),
            };
            responder.respond(acp::RequestPermissionResponse::new(outcome))?;
        }
        self.show();
        Ok(())
    }
    pub fn review(&mut self, ticket: u64, choice: Review) -> Result<()> {
        if !self
            .items
            .front()
            .is_some_and(|p| p.ticket == ticket && matches!(p.reply, Reply::Review(..)))
        {
            return Ok(());
        }
        if let Some(Pending {
            reply: Reply::Review(responder, form),
            ..
        }) = self.items.pop_front()
        {
            let action = match choice {
                Review::Decline => Some(acp::ElicitationAction::Decline),
                Review::Cancel => Some(acp::ElicitationAction::Cancel),
                Review::AcceptUrl if !form => Some(acp::ElicitationAction::Accept(
                    acp::ElicitationAcceptAction::new(),
                )),
                Review::Answers(value) if form && flat_content(&value) => {
                    serde_json::from_value(value).ok().map(|content| {
                        let mut answer = acp::ElicitationAcceptAction::new();
                        answer.content = Some(content);
                        acp::ElicitationAction::Accept(answer)
                    })
                }
                _ => None,
            };
            match action {
                Some(action) => responder.respond(acp::CreateElicitationResponse::new(action))?,
                None => responder.respond_with_error(Error::invalid_params())?,
            }
        }
        self.show();
        Ok(())
    }
    pub fn withdraw(&mut self, id: &acp::RequestId) -> Result<()> {
        if let Some(index) = self.items.iter().position(|p| p.reply.id() == id) {
            if let Some(p) = self.items.remove(index) {
                p.reply.dismiss()?;
            }
            if index == 0 {
                let _ = self.tx.send(AcpEvent::PermissionsCleared);
                self.show();
            }
        }
        Ok(())
    }
    pub fn clear(&mut self) {
        if !self.items.is_empty() {
            let _ = self.tx.send(AcpEvent::PermissionsCleared);
        }
        for item in self.items.drain(..) {
            let _ = item.reply.dismiss();
        }
    }
}
