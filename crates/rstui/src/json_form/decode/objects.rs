//! Walk fixed object schemas once and flatten controls in display order.
use super::{
    FieldKind, FieldSpec, FormModel, HashSet, JsonForm, JsonFormError, Kind, MAX_CONTROLS,
    Property, Section, Value, build, keywords, plain, string, title,
};

const MAX_DEPTH: usize = 32;

pub(in crate::json_form) fn compile(
    schema: &Value,
    saved: Option<&Value>,
    preserve_absence: bool,
) -> Result<JsonForm, JsonFormError> {
    let mut compiler = Compiler {
        preserve_absence,
        ..Compiler::default()
    };
    let properties = compiler.object(schema, saved, Section::default(), 0)?;
    let mut model = FormModel::new(compiler.specs).map_err(JsonFormError::Controls)?;
    link_groups(&properties, &mut model);
    Ok(JsonForm { model, properties })
}

fn link_groups(properties: &[Property], model: &mut FormModel) {
    for p in properties {
        match &p.kind {
            Kind::Object { children, .. } => link_groups(children, model),
            Kind::Multiple { .. } => {
                for id in p.fields().skip(1) {
                    model.link(id, p.first);
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Compiler {
    specs: Vec<FieldSpec>,
    properties: usize,
    preserve_absence: bool,
}

// Only error paths build a pointer. Each child has already escaped
// its own name by the time we prepend its parent.
fn path(name: &str, suffix: &str) -> String {
    let mut out = String::with_capacity(name.len() + 1 + suffix.len());
    out.push('/');
    for ch in name.chars() {
        match ch {
            '/' => out.push_str("~1"),
            '~' => out.push_str("~0"),
            _ => out.push(ch),
        }
    }
    out.push_str(suffix);
    out
}

impl Compiler {
    fn object(
        &mut self,
        schema: &Value,
        saved: Option<&Value>,
        section: Section<'_>,
        depth: usize,
    ) -> Result<Vec<Property>, JsonFormError> {
        use JsonFormError::Object;
        if depth > MAX_DEPTH {
            return Err(Object("object nesting exceeds the form limit"));
        }
        let keys = if depth == 0 {
            &[
                "$schema",
                "$id",
                "type",
                "properties",
                "required",
                "additionalProperties",
            ][..]
        } else {
            &[
                "type",
                "properties",
                "required",
                "additionalProperties",
                "default",
            ][..]
        };
        keywords(schema, keys).map_err(Object)?;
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
        if fields.is_empty() && depth > 0 {
            return Err(Object("must contain at least one property"));
        }
        if fields.len() > MAX_CONTROLS - self.properties {
            return Err(Object("too many properties"));
        }
        self.properties += fields.len();
        let mut required = HashSet::new();
        if let Some(names) = schema.get("required") {
            for key in names
                .as_array()
                .ok_or(Object("required must be a list of property keys"))?
            {
                let name = key.as_str().ok_or(Object("required keys must be text"))?;
                if !fields.contains_key(name) || !required.insert(name) {
                    return Err(Object("unknown or duplicate required property"));
                }
            }
        }
        let saved = saved
            .map(|v| {
                v.as_object()
                    .ok_or(Object("saved values must be an object"))
            })
            .transpose()?;
        if saved.is_some_and(|values| values.keys().any(|key| !fields.contains_key(key))) {
            return Err(Object("saved values contain an unknown property"));
        }
        self.specs.reserve(fields.len());
        let mut properties = Vec::with_capacity(fields.len());
        for (name, definition) in fields {
            let invalid = |reason| JsonFormError::Property {
                field: if depth == 0 {
                    name.clone()
                } else {
                    path(name, "")
                },
                reason,
            };
            let required = required.contains(name.as_str());
            let initial = match saved {
                Some(values) if self.preserve_absence && !required => values.get(name),
                _ => saved
                    .and_then(|values| values.get(name))
                    .or_else(|| definition.get("default")),
            };
            let first = self.specs.len() as u64 + 1;
            let kind = if definition["type"] == "object" {
                let caption = title(definition, name).map_err(invalid)?;
                let description = string(definition, "description")
                    .map_err(invalid)?
                    .unwrap_or_default();
                let presence = if required {
                    section.presence
                } else {
                    if self.specs.len() >= MAX_CONTROLS {
                        return Err(invalid("exceeds the control limit"));
                    }
                    let toggle = section
                        .field(first, &format!("Include {caption}"), FieldKind::Toggle)
                        .initial(if initial.is_some() { "true" } else { "false" })
                        .hint(plain(description));
                    self.specs.push(toggle);
                    Some(first)
                };
                // Keep the field name first in narrow layouts. Bound the
                // repeated caption even if the schema has a very long title.
                let caption: String = caption.chars().take(64).collect();
                let children = self
                    .object(
                        definition,
                        initial,
                        Section {
                            caption: &caption,
                            presence,
                        },
                        depth + 1,
                    )
                    .map_err(|err| match err {
                        Object(reason) => invalid(reason),
                        JsonFormError::Property { field, reason } => JsonFormError::Property {
                            field: path(name, &field),
                            reason,
                        },
                        other => other,
                    })?;
                Kind::Object {
                    children,
                    end: self.specs.len() as u64 + 1,
                }
            } else {
                build(
                    &mut self.specs,
                    name,
                    definition,
                    initial,
                    required,
                    section,
                )
                .map_err(invalid)?
            };
            properties.push(Property {
                name: name.clone(),
                first,
                required,
                kind,
            });
        }
        // Keep fields in declaration order and index by unescaped property
        // name even when serde_json's preserve_order feature is enabled.
        properties.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(properties)
    }
}
