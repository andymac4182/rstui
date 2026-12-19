//! Resolve only declared value forms. Data returned by a binding and
//! the contents of a literal are ordinary JSON, never more expressions.
use super::{Error, Value, delta};
use std::borrow::Cow;

#[derive(Debug, Clone, Default)]
pub(super) struct Scope {
    pub path: String,
    pub aliases: Vec<(String, String)>,
}
impl Scope {
    pub fn child(&self, path: String, alias: Option<&str>) -> Self {
        let mut aliases = self.aliases.clone();
        if let Some(name) = alias {
            aliases.push((name.into(), path.clone()));
        }
        Self { path, aliases }
    }
    pub fn pointer(&self, path: &str, item: Option<&str>) -> Result<String, Error> {
        if path.starts_with('/') {
            return Ok(path.to_owned());
        }
        let base = match item {
            None => self.path.as_str(),
            Some(name) => self
                .aliases
                .iter()
                .rev()
                .find(|(key, _)| key == name)
                .map(|(_, path)| path.as_str())
                .ok_or(Error::Inactive)?,
        };
        if path.is_empty() || path == "." {
            return Ok(base.to_owned());
        }
        Ok(format!("{base}/{path}"))
    }
    pub fn binding(&self, value: &Value) -> Result<String, Error> {
        self.pointer(
            value["$bind"].as_str().ok_or(Error::Inactive)?,
            value["item"].as_str(),
        )
    }
}

pub(super) struct Eval<'a> {
    pub data: &'a Value,
    pub scope: &'a Scope,
    pub strict: bool,
}
impl Eval<'_> {
    pub fn truth(&self, value: &Value) -> bool {
        match value {
            Value::Null => false,
            Value::Bool(v) => *v,
            Value::Number(num) => num.as_f64() != Some(0.0),
            Value::String(s) => {
                if self.strict {
                    s == "true"
                } else {
                    !s.is_empty()
                }
            }
            Value::Object(fields) if self.strict => {
                fields.get("valid").and_then(Value::as_bool) == Some(true)
            }
            Value::Array(_) | Value::Object(_) => !self.strict,
        }
    }

    pub fn condition(&self, value: &Value) -> Result<bool, Error> {
        Ok(self.truth(self.eval(value)?.as_ref()))
    }

    pub fn eval<'a>(&'a self, value: &'a Value) -> Result<Cow<'a, Value>, Error> {
        self.resolve(value, 0)
    }
    pub fn text(&self, value: &Value) -> Result<String, Error> {
        Ok(crate::a2ui::binding::coerce_text(
            self.eval(value)?.as_ref(),
        ))
    }

    fn resolve<'a>(&'a self, value: &'a Value, depth: usize) -> Result<Cow<'a, Value>, Error> {
        if depth > 48 {
            return Err(Error::Limit);
        }
        if let Some(raw) = value.get("$literal") {
            return Ok(Cow::Borrowed(raw));
        }
        if value.get("$bind").is_some() {
            let path = self.scope.binding(value)?;
            let bound = match delta::read(self.data, &path) {
                Ok(v) => v,
                Err(delta::Problem::Missing) => &Value::Null,
                Err(err) => return Err(err.into()),
            };
            return Ok(Cow::Borrowed(bound));
        }
        if let Some(call) = value.get("$call") {
            let name = call.as_str().ok_or(Error::Malformed)?;
            let args = self.resolve(&value["args"], depth + 1)?;
            return self.call(name, &args).map(Cow::Owned);
        }
        match value {
            Value::Object(fields) => {
                let mut out = serde_json::Map::new();
                for (key, val) in fields {
                    out.insert(key.clone(), self.resolve(val, depth + 1)?.into_owned());
                }
                Ok(Cow::Owned(Value::Object(out)))
            }
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for val in items {
                    out.push(self.resolve(val, depth + 1)?.into_owned());
                }
                Ok(Cow::Owned(Value::Array(out)))
            }
            _ => Ok(Cow::Borrowed(value)),
        }
    }
    fn call(&self, name: &str, args: &Value) -> Result<Value, Error> {
        let subject = &args["value"];
        let values = || {
            args.get("values")
                .and_then(Value::as_array)
                .ok_or(Error::Malformed)
        };
        let answer = match name {
            "and" => values()?.iter().all(|v| self.truth(v)),
            "or" => values()?.iter().any(|v| self.truth(v)),
            "not" => !self.truth(subject),
            "equals" => args["left"] == args["right"],
            "required" => match subject {
                Value::Null => false,
                Value::String(s) => !s.trim().is_empty(),
                Value::Array(items) => !items.is_empty(),
                Value::Bool(b) => *b,
                _ => true,
            },
            "length" | "numeric" => {
                let n = if name == "length" {
                    match subject {
                        Value::Array(items) => items.len() as f64,
                        Value::String(text) => text.chars().count() as f64,
                        _ => return Ok(Value::Bool(false)),
                    }
                } else {
                    let Some(n) = subject
                        .as_f64()
                        .or_else(|| subject.as_str()?.parse::<f64>().ok())
                        .filter(|n| n.is_finite())
                    else {
                        return Ok(Value::Bool(false));
                    };
                    n
                };
                args["min"].as_f64().is_none_or(|min| n >= min)
                    && args["max"].as_f64().is_none_or(|max| n <= max)
            }
            _ => return Err(Error::Unsupported),
        };
        Ok(Value::Bool(answer))
    }
}

impl super::Surface {
    pub(super) fn strict(&self) -> bool {
        self.document()["truthiness"] == "strict"
    }
}
impl Eval<'_> {
    pub fn checks(&self, entry: &Value) -> bool {
        let Some(raw) = entry.get("checks") else {
            return true;
        };
        raw.as_array().is_some_and(|list| {
            list.iter().all(|rule| {
                if matches!(rule["severity"].as_str(), Some("warning" | "info")) {
                    return true;
                }
                (rule.get("$call").is_some() || rule.get("$bind").is_some())
                    && self.condition(rule).unwrap_or(false)
            })
        })
    }
}
