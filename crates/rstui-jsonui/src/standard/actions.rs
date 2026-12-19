//! Preview, approve and commit local actions. No handler performs I/O.
use super::{
    Control, Error, Map, Projection, Surface, VERSION, Value, delta, expression::Eval,
    present::Input, required, set_data,
};
use rstui_core::RequestId;
use serde_json::json;
use std::borrow::Cow;

/// A request for the host. The library does not execute it.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A resolved Standard UI action including delivery and correlation ids.
    Emit(Value),
    /// Consider opening a URL under the host's navigation policy.
    Open(String),
    /// Request a named query refresh.
    Refresh(String),
    /// A host-defined function and its evaluated arguments.
    Call {
        /// The catalog function name.
        name: String,
        /// Resolved arguments.
        args: Value,
        /// An optional pointer for a later result.
        into: Option<String>,
    },
}

/// A checked, single-use proposal. Dropping it rejects all changes.
/// Commit it against the same surface generation which produced it.
#[derive(Debug)]
pub struct ActionPlan {
    version: RequestId,
    data: Option<Value>,
    kept: Option<Value>,
    selection: Option<(String, usize)>,
    confirmations: Vec<Value>,
    effects: Vec<Effect>,
}
impl ActionPlan {
    /// Requested confirmation prompts. Present them before passing
    /// `confirmed = true` to [Surface::commit].
    #[must_use]
    pub fn confirmations(&self) -> &[Value] {
        &self.confirmations
    }
    /// Inspect outgoing intents before deciding whether to commit.
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }
    /// Candidate local data if the proposal contains writes.
    #[must_use]
    pub fn data(&self) -> Option<&Value> {
        self.data.as_ref()
    }
}

impl Surface {
    fn target<'a>(&self, view: &'a Projection, id: &str) -> Result<&'a Control, Error> {
        if !self.current(view) {
            return Err(Error::Stale);
        }
        if self.status().ended() {
            return Err(Error::Ended);
        }
        view.control(id)
            .filter(|c| c.enabled)
            .ok_or(Error::Inactive)
    }

    /// Edit a bound input without handlers in place. Use [Self::plan]
    /// for fields whose change handlers may require confirmation.
    pub fn edit(&mut self, view: &Projection, id: &str, value: String) -> Result<(), Error> {
        let control = self.target(view, id)?;
        if !matches!(control.input, Input::Edit) || control.event.is_some() {
            return Err(Error::Inactive);
        }
        self.write(
            control.binding().ok_or(Error::Inactive)?,
            Value::String(value),
        )
    }

    /// Evaluate an activation. Supply text for an input, and `None` for
    /// buttons, choices and toggles. The caller provides an action id
    /// unique to this activation and a timestamp. A multi-emit handler adds
    /// a numeric suffix to later ids. No host effect has run yet.
    ///
    /// `include_data` is a local permission. Only set it if the producer
    /// may receive this surface's complete data snapshot. Even then the
    /// surface must request syncData onAction or always.
    pub fn plan(
        &self,
        view: &Projection,
        id: &str,
        text: Option<&str>,
        action_id: &str,
        timestamp: &str,
        include_data: bool,
    ) -> Result<ActionPlan, Error> {
        let control = self.target(view, id)?;
        if action_id.is_empty() {
            return Err(Error::Malformed);
        }
        let entry = &self.document()["components"][&control.component];
        let mut draft = Draft {
            surface: self,
            control,
            data: Cow::Borrowed(self.data()),
            kept: self.checkpoint.as_ref().map(|c| Cow::Borrowed(&c.data)),
            effects: Vec::new(),
            prompts: Vec::new(),
            action_id,
            timestamp,
            include_data: include_data
                && matches!(
                    self.options["syncData"].as_str(),
                    Some("onAction" | "always")
                ),
            emitted: 0,
            left: 128,
        };
        let steps = control.event.as_ref().map(|key| &entry["handlers"][key]);
        let prevent = steps
            .and_then(Value::as_array)
            .is_some_and(|s| s.iter().any(|step| step["preventDefault"] == true));
        if !prevent {
            draft.default_action(text)?;
        }
        if let Some(steps) = steps {
            draft.steps(steps, 0)?;
        }
        Ok(ActionPlan {
            version: self.version,
            data: changed(draft.data),
            kept: draft.kept.and_then(changed),
            selection: if let (false, Input::Select(key, index)) = (prevent, &control.input) {
                Some((key.clone(), *index))
            } else {
                None
            },
            confirmations: draft.prompts,
            effects: draft.effects,
        })
    }

    /// Apply a whole proposal and return its effects once. Late replies,
    /// unconfirmed proposals and proposals from other surfaces cannot
    /// write through a newer projection.
    pub fn commit(&mut self, plan: ActionPlan, confirmed: bool) -> Result<Vec<Effect>, Error> {
        if plan.version != self.version {
            return Err(Error::Stale);
        }
        if !confirmed && !plan.confirmations.is_empty() {
            return Err(Error::Confirmation);
        }
        if let Some(data) = plan.data {
            self.current.data = data;
        }
        if let Some((key, index)) = plan.selection {
            if index == 0 {
                self.selections.remove(&key);
            } else {
                self.selections.insert(key, index);
            }
        }
        if let (Some(old), Some(data)) = (&mut self.checkpoint, plan.kept) {
            old.data = data;
        }
        self.version = RequestId::next();
        Ok(plan.effects)
    }
}

fn changed(value: Cow<'_, Value>) -> Option<Value> {
    match value {
        Cow::Owned(v) => Some(v),
        Cow::Borrowed(_) => None,
    }
}
struct Draft<'a> {
    surface: &'a Surface,
    control: &'a Control,
    data: Cow<'a, Value>,
    kept: Option<Cow<'a, Value>>,
    effects: Vec<Effect>,
    prompts: Vec<Value>,
    action_id: &'a str,
    timestamp: &'a str,
    include_data: bool,
    emitted: usize,
    left: usize,
}

impl Draft<'_> {
    fn eval(&self) -> Eval<'_> {
        Eval {
            data: &self.data,
            scope: &self.control.scope,
            strict: self.surface.strict(),
        }
    }
    fn put(&mut self, path: &str, value: Value) -> Result<(), Error> {
        if let Some(kept) = &mut self.kept {
            let _ = set_data(kept.to_mut(), path, value.clone());
        }
        set_data(self.data.to_mut(), path, value)
    }
    fn remove(&mut self, path: &str) -> Result<(), Error> {
        if path.is_empty() {
            return Err(Error::Inactive);
        }
        let edits = [json!({"op":"remove","path":path})];
        delta::apply(self.data.to_mut(), &edits).map_err(Error::Patch)?;
        if let Some(kept) = &mut self.kept {
            let _ = delta::apply(kept.to_mut(), &edits);
        }
        Ok(())
    }

    fn default_action(&mut self, text: Option<&str>) -> Result<(), Error> {
        if let Input::Link(url) = &self.control.input {
            self.effects.push(Effect::Open(url.clone()));
            return Ok(());
        }
        let Some(path) = self.control.binding() else {
            return Ok(());
        };
        let current = delta::read(&self.data, path).unwrap_or(&Value::Null);
        let next = match &self.control.input {
            Input::Toggle => Value::Bool(!self.eval().truth(current)),
            Input::Edit => Value::from(text.ok_or(Error::Malformed)?),
            Input::Choice(choice, multiple) => {
                let mut items = current.as_array().cloned().unwrap_or_default();
                if let Some(i) = items.iter().position(|v| v == choice) {
                    items.remove(i);
                } else {
                    if !multiple {
                        items.clear();
                    }
                    items.push(choice.clone());
                }
                Value::Array(items)
            }
            Input::Step(amount, min, max) => {
                let value = current.as_f64().unwrap_or(*min);
                Value::from((value + amount).clamp(*min, *max))
            }
            Input::Press | Input::Link(_) | Input::Select(..) => return Ok(()),
        };
        self.put(path, next)
    }

    fn path(&self, step: &Value, key: &str) -> Result<String, Error> {
        let raw = step.get(key).ok_or(Error::Malformed)?;
        let value = self
            .eval()
            .eval(raw)?
            .as_str()
            .ok_or(Error::Malformed)?
            .to_owned();
        self.control.scope.pointer(&value, None)
    }

    fn steps(&mut self, list: &Value, depth: usize) -> Result<(), Error> {
        if depth >= 24 {
            return Err(Error::Limit);
        }
        for step in list.as_array().ok_or(Error::Malformed)? {
            self.left = self.left.checked_sub(1).ok_or(Error::Limit)?;
            if let Some(confirm) = step.get("confirm") {
                super::object(confirm)?;
                self.prompts.push(self.eval().eval(confirm)?.into_owned());
            }
            let kind = required(step, "do")?;
            // A host effect cannot report synchronous success. Refuse
            // asynchronous continuations instead of running them early.
            if step.get("onError").is_some()
                || step.get("onSuccess").is_some()
                    && matches!(kind, "emit" | "open" | "call" | "refresh")
            {
                return Err(Error::Unsupported);
            }
            match kind {
                "emit" => self.emit(step)?,
                "set" | "reset" | "remove" | "push" => self.change(kind, step)?,
                "if" => {
                    let cond = self
                        .eval()
                        .condition(step.get("cond").ok_or(Error::Malformed)?)?;
                    if let Some(branch) = step.get(if cond { "ifTrue" } else { "ifFalse" }) {
                        self.steps(branch, depth + 1)?;
                    }
                }
                "validate" => {
                    let active = step["target"]
                        .as_str()
                        .unwrap_or(self.control.component_id());
                    let target = &self.surface.document()["components"][active];
                    if !target.is_object() {
                        return Err(Error::Inactive);
                    }
                    let valid = self.eval().checks(target);
                    if let Some(path) = step["into"].as_str() {
                        self.put(path, json!({"valid":valid}))?;
                    }
                    if !valid {
                        return Err(Error::Validation);
                    }
                }
                "open" => {
                    let url = self.eval().text(step.get("url").ok_or(Error::Malformed)?)?;
                    self.effects.push(Effect::Open(url));
                }
                "refresh" => self
                    .effects
                    .push(Effect::Refresh(required(step, "query")?.to_owned())),
                "call" => {
                    let name = required(step, "function")?.to_owned();
                    let args = self.eval().eval(&step["args"])?.into_owned();
                    self.effects.push(Effect::Call {
                        name,
                        args,
                        into: step["into"].as_str().map(str::to_owned),
                    });
                }
                _ => return Err(Error::Unsupported),
            }
            if let Some(success) = step.get("onSuccess") {
                self.steps(success, depth + 1)?;
            }
        }
        Ok(())
    }
    fn change(&mut self, kind: &str, step: &Value) -> Result<(), Error> {
        let path = self.path(step, "path")?;
        match kind {
            "remove" => self.remove(&path),
            "reset" => match delta::read(&self.surface.document()["data"], &path) {
                Ok(value) => self.put(&path, value.clone()),
                Err(delta::Problem::Missing) if path.is_empty() => self.put("", super::empty()),
                Err(delta::Problem::Missing) => self.remove(&path),
                Err(problem) => Err(problem.into()),
            },
            _ => {
                let value = self
                    .eval()
                    .eval(step.get("value").ok_or(Error::Malformed)?)?
                    .into_owned();
                if kind == "set" {
                    return self.put(&path, value);
                }
                match delta::read(&self.data, &path) {
                    Ok(Value::Array(_)) => self.put(&format!("{path}/-"), value)?,
                    Err(delta::Problem::Missing) => self.put(&path, Value::Array(vec![value]))?,
                    _ => return Err(Error::Malformed),
                }
                if step.get("clear").is_some() {
                    let clear = self.path(step, "clear")?;
                    self.put(&clear, Value::from(""))?;
                }
                Ok(())
            }
        }
    }

    fn emit(&mut self, step: &Value) -> Result<(), Error> {
        let name = required(step, "name")?;
        let delivery = match step.get("delivery") {
            Some(v) => v.as_str().ok_or(Error::Malformed)?,
            None => "host",
        };
        let mut action = Map::new();
        self.emitted += 1;
        let id = if self.emitted == 1 {
            self.action_id.to_owned()
        } else {
            format!("{}#{}", self.action_id, self.emitted)
        };
        action.insert("actionId".into(), Value::from(id));
        for (key, value) in [
            ("standardUI", VERSION),
            ("type", "action"),
            ("surfaceId", self.surface.id()),
            ("componentId", self.control.component_id()),
            ("name", name),
            ("delivery", delivery),
            ("timestamp", self.timestamp),
        ] {
            action.insert(key.into(), Value::from(value));
        }
        if let Some(event) = &self.control.event {
            action.insert("event".into(), Value::from(event.as_str()));
        }
        if let Some(params) = step.get("params") {
            let values = self.eval().eval(params)?.into_owned();
            super::object(&values)?;
            action.insert("params".into(), values);
        }
        for key in ["userMessage", "interruptId", "toolCallId"] {
            if let Some(raw) = step.get(key) {
                let value = self.eval().eval(raw)?.into_owned();
                if !value.is_string() {
                    return Err(Error::Malformed);
                }
                action.insert(key.into(), value);
            }
        }
        match delivery {
            "host" | "message" | "context" => {}
            "resume" => {
                if action
                    .get("interruptId")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
                {
                    return Err(Error::Malformed);
                }
                let outcome = step["outcome"].as_str().unwrap_or("accept");
                if !matches!(outcome, "accept" | "decline" | "cancel") {
                    return Err(Error::Malformed);
                }
                action.insert("outcome".into(), Value::from(outcome));
            }
            "toolResult" => {
                if action
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
                {
                    return Err(Error::Malformed);
                }
            }
            _ => return Err(Error::Unsupported),
        }
        if self.include_data {
            action.insert("data".into(), self.data.as_ref().clone());
        }
        self.effects.push(Effect::Emit(Value::Object(action)));
        Ok(())
    }
}
