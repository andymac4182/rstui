//! One-time schema and default validation. Unknown constraints are errors.
use super::{JsonForm, JsonFormError, Kind, Property};
use crate::{
    data::json::Value,
    widgets::{FieldKind, FieldSpec, FormModel},
};
use std::collections::HashSet;

type Check<T> = Result<T, &'static str>;
const MAX_CONTROLS: usize = 65_536;
const MAX_OPTIONS: usize = 65_536;

fn keywords(object: &Value, allowed: &[&str]) -> Check<()> {
    let map = object.as_object().ok_or("must be an object")?;
    for key in map.keys().map(String::as_str) {
        if !matches!(
            key,
            "title" | "description" | "_meta" | "$comment" | "examples"
        ) && !key.starts_with("x-")
            && !allowed.contains(&key)
        {
            return Err("has an unsupported constraint");
        }
    }
    Ok(())
}
fn string<'a>(v: &'a Value, key: &str) -> Check<Option<&'a str>> {
    v.get(key)
        .map(|value| value.as_str().ok_or("has a non-text annotation"))
        .transpose()
}
fn length(v: &Value, key: &str, fallback: usize) -> Check<usize> {
    v.get(key).map_or(Ok(fallback), |x| {
        x.as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("has an invalid length")
    })
}
fn plain(text: &str) -> String {
    text.replace(char::is_control, " ")
}

pub(super) fn compile(schema: &Value, saved: Option<&Value>) -> Result<JsonForm, JsonFormError> {
    use JsonFormError::{Object, Property as Error};
    keywords(
        schema,
        &[
            "$schema",
            "$id",
            "type",
            "properties",
            "required",
            "additionalProperties",
        ],
    )
    .map_err(Object)?;
    if schema["type"] != "object"
        || schema
            .get("additionalProperties")
            .is_some_and(|v| !v.is_boolean())
    {
        return Err(Object("expected an object with a fixed set of properties"));
    }
    let fields = schema["properties"]
        .as_object()
        .ok_or(Object("missing object properties"))?;
    if fields.len() > MAX_CONTROLS {
        return Err(Object("too many controls"));
    }
    let mut required = HashSet::new();
    if let Some(keys) = schema.get("required") {
        for key in keys
            .as_array()
            .ok_or(Object("required must be a list of property keys"))?
        {
            let name = key.as_str().ok_or(Object("required keys must be text"))?;
            if !fields.contains_key(name) || !required.insert(name) {
                return Err(Object("unknown or duplicate required property"));
            }
        }
    }
    if let Some(saved) = saved {
        let map = saved
            .as_object()
            .ok_or(Object("saved values must be an object"))?;
        if map.keys().any(|key| !fields.contains_key(key)) {
            return Err(Object("saved values contain an unknown property"));
        }
    }
    let mut specs = Vec::with_capacity(fields.len());
    let mut properties = Vec::with_capacity(fields.len());
    for (name, definition) in fields {
        let first = specs.len() as u64 + 1;
        let required = required.contains(name.as_str());
        let initial = saved
            .and_then(|v| v.get(name))
            .or_else(|| definition.get("default"));
        let kind =
            build(&mut specs, name, definition, initial, required).map_err(|reason| Error {
                field: name.clone(),
                reason,
            })?;
        properties.push(Property {
            name: name.clone(),
            first,
            required,
            kind,
        });
    }
    // Keep the controls in map iteration order. A sorted index supports key
    // lookup even if another crate enables serde_json's preserve_order feature.
    properties.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let mut model = FormModel::new(specs).map_err(JsonFormError::Controls)?;
    for property in &properties {
        for id in property.fields().skip(1) {
            model.link(id, property.first);
        }
    }
    Ok(JsonForm { model, properties })
}

fn build(
    specs: &mut Vec<FieldSpec>,
    key: &str,
    definition: &Value,
    initial: Option<&Value>,
    required: bool,
) -> Check<Kind> {
    if specs.len() >= MAX_CONTROLS {
        return Err("exceeds the control limit");
    }
    let id = specs.len() as u64 + 1;
    let title = plain(
        string(definition, "title")?
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(key),
    );
    if title.trim().is_empty() {
        return Err("needs a visible title");
    }
    let description = string(definition, "description")?.unwrap_or_default();
    let help = plain(description);
    let spec = |kind: FieldKind, value: &str| {
        let field = FieldSpec::new(id, &title, kind).initial(value).hint(&help);
        if required { field.required() } else { field }
    };
    let kind = definition
        .get("type")
        .and_then(Value::as_str)
        .ok_or("needs a property type")?;
    match kind {
        "boolean" => {
            keywords(definition, &["type", "default"])?;
            let value = match initial {
                None => "",
                Some(Value::Bool(false)) => "No",
                Some(Value::Bool(true)) => "Yes",
                _ => return Err("expects a boolean"),
            };
            // Required means an explicit answer, including false. A required
            // checkbox in FormModel has different semantics (must be true).
            specs.push(spec(FieldKind::choices(["No", "Yes"]), value));
            Ok(Kind::Boolean)
        }
        "integer" => {
            keywords(definition, &["type", "default", "minimum", "maximum"])?;
            let bound = |v: &Value| v.as_i64().ok_or("expects signed integers");
            let min = definition
                .get("minimum")
                .map(bound)
                .transpose()?
                .unwrap_or(i64::MIN);
            let max = definition
                .get("maximum")
                .map(bound)
                .transpose()?
                .unwrap_or(i64::MAX);
            let value = initial.map(bound).transpose()?;
            if min > max || value.is_some_and(|v| !(min..=max).contains(&v)) {
                return Err("has invalid integer bounds or initial value");
            }
            let text = value.map(|n| n.to_string()).unwrap_or_default();
            specs.push(spec(FieldKind::Integer { min, max }, &text));
            Ok(Kind::Integer)
        }
        "number" => {
            keywords(definition, &["type", "default", "minimum", "maximum"])?;
            let bound = |v: &Value| {
                v.as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or("expects finite numbers")
            };
            let min = definition
                .get("minimum")
                .map(bound)
                .transpose()?
                .unwrap_or(f64::MIN);
            let max = definition
                .get("maximum")
                .map(bound)
                .transpose()?
                .unwrap_or(f64::MAX);
            let value = initial.map(bound).transpose()?;
            if min > max || value.is_some_and(|v| !(min..=max).contains(&v)) {
                return Err("has invalid number bounds or initial value");
            }
            let text = value.map(|n| n.to_string()).unwrap_or_default();
            specs.push(spec(FieldKind::Number { min, max }, &text));
            Ok(Kind::Number)
        }
        "string" => {
            keywords(
                definition,
                &[
                    "type",
                    "default",
                    "enum",
                    "oneOf",
                    "minLength",
                    "maxLength",
                    "format",
                ],
            )?;
            let min = length(definition, "minLength", 0)?;
            let max = length(definition, "maxLength", usize::MAX)?;
            let value = initial
                .map(|x| x.as_str().ok_or("expects a string"))
                .transpose()?;
            if min > max
                || value.is_some_and(|s| {
                    !(min..=max).contains(&s.chars().count()) || s.chars().any(char::is_control)
                })
            {
                return Err("has invalid string bounds or initial value");
            }
            let format = string(definition, "format")?;
            if definition.get("enum").is_some() || definition.get("oneOf").is_some() {
                let mut options = choices(definition, "oneOf")?;
                options.retain(|(value, _)| (min..=max).contains(&value.chars().count()));
                if options.is_empty() {
                    return Err("has no choices within the length limits");
                }
                let selected = value
                    .map(|v| {
                        options
                            .iter()
                            .position(|(x, _)| x == v)
                            .ok_or("has an unknown default choice")
                    })
                    .transpose()?;
                let (values, titles): (Vec<_>, Vec<_>) = options.into_iter().unzip();
                let initial = selected.map_or("", |i| titles[i].as_str()).to_owned();
                specs.push(spec(FieldKind::Choice(titles), &initial));
                return Ok(Kind::Select(values));
            }
            let mut item = spec(FieldKind::Text, value.unwrap_or_default()).length(min, max);
            if help.is_empty() {
                if let Some(format) = format {
                    item = item.hint(plain(format))
                }
            }
            specs.push(item);
            Ok(Kind::Text)
        }
        "array" => {
            keywords(
                definition,
                &[
                    "type",
                    "default",
                    "minItems",
                    "maxItems",
                    "uniqueItems",
                    "items",
                ],
            )?;
            if definition
                .get("uniqueItems")
                .is_some_and(|v| !v.is_boolean())
            {
                return Err("has a non-boolean uniqueItems");
            }
            let items = &definition["items"];
            keywords(items, &["type", "enum", "anyOf"])?;
            if items.get("type").is_some_and(|v| v != "string") {
                return Err("requires a string list");
            }
            let options = choices(items, "anyOf")?;
            if options.len() > MAX_CONTROLS - specs.len() {
                return Err("exceeds the control limit");
            }
            let min = length(definition, "minItems", 0)?;
            let max = length(definition, "maxItems", options.len())?.min(options.len());
            if min > max {
                return Err("has invalid selection limits");
            }
            let mut selected = HashSet::new();
            if let Some(list) = initial {
                for item in list.as_array().ok_or("expects a list")? {
                    if !selected.insert(item.as_str().ok_or("expects a string list")?) {
                        return Err("contains a duplicate initial choice");
                    }
                }
                if !(min..=max).contains(&selected.len()) {
                    return Err("has the wrong number of initial choices");
                }
            }
            let mut values = Vec::with_capacity(options.len());
            for (value, label) in options {
                let checked = selected.remove(value.as_str());
                let next = specs.len() as u64 + 1;
                specs.push(
                    FieldSpec::new(next, format!("{title} · {label}"), FieldKind::Toggle)
                        .hint(&help)
                        .initial(if checked { "true" } else { "false" }),
                );
                values.push(value);
            }
            if !selected.is_empty() {
                return Err("contains an unknown initial choice");
            }
            Ok(Kind::Multiple {
                values,
                min,
                max,
                explicit: initial.is_some(),
            })
        }
        _ => Err("has an unsupported type"),
    }
}

fn choices(spec: &Value, titled: &str) -> Check<Vec<(String, String)>> {
    let (items, named) = match (spec.get("enum"), spec.get(titled)) {
        (Some(Value::Array(items)), None) => (items, false),
        (None, Some(Value::Array(items))) => (items, true),
        _ => return Err("needs one fixed choice list"),
    };
    if items.is_empty() || items.len() > MAX_OPTIONS {
        return Err("has an invalid number of choices");
    }
    let mut values = HashSet::with_capacity(items.len());
    let mut titles = HashSet::with_capacity(items.len());
    let mut result = Vec::with_capacity(items.len());
    for item in items {
        let (value, label) = if named {
            keywords(item, &["const", "type"])?;
            if item.get("type").is_some_and(|v| v != "string") {
                return Err("expects string choices");
            }
            let value = string(item, "const")?.ok_or("is missing a choice value")?;
            (value, string(item, "title")?.unwrap_or(value))
        } else {
            let value = item.as_str().ok_or("expects string choices")?;
            (value, value)
        };
        if label.trim().is_empty()
            || label.chars().any(char::is_control)
            || !values.insert(value)
            || !titles.insert(label)
        {
            return Err("has empty, ambiguous or duplicate choices");
        }
        result.push((value.to_owned(), label.to_owned()));
    }
    Ok(result)
}
