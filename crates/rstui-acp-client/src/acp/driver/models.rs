//! Map ACP config options and older model and mode catalogs to both pickers.
//! Always send the agent's config id. The category only affects presentation.

use super::super::events::{AcpEvent, ModeOption, ModelOption};
use agent_client_protocol::v1::schema::{
    NewSessionResponse, SessionConfigId, SessionConfigKind, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelectOption, SessionConfigSelectOptions, SessionId,
};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Selection {
    pub id: Option<SessionConfigId>,
    pub event: Option<AcpEvent>,
}

#[derive(Default)]
pub(super) struct Settings {
    pub model: Selection,
    pub mode: Selection,
}

fn option(item: SessionConfigSelectOption) -> ModelOption {
    ModelOption {
        id: item.value.0.to_string(),
        name: item.name,
        description: item.description.unwrap_or_default(),
    }
}

impl Settings {
    pub fn from_options(configs: Vec<SessionConfigOption>) -> Self {
        let mut settings = Self::default();
        for config in configs {
            let model = match config.category {
                Some(SessionConfigOptionCategory::Model) => true,
                Some(SessionConfigOptionCategory::Mode) => false,
                None if config.id.0.as_ref() == "model" => true,
                None if config.id.0.as_ref() == "mode" => false,
                _ => continue,
            };
            let target = if model {
                &mut settings.model
            } else {
                &mut settings.mode
            };
            if target.id.is_some() {
                continue;
            }
            let SessionConfigKind::Select(select) = config.kind else {
                continue;
            };
            let items = match select.options {
                SessionConfigSelectOptions::Ungrouped(items) => items,
                SessionConfigSelectOptions::Grouped(groups) => {
                    groups.into_iter().flat_map(|group| group.options).collect()
                }
                _ => continue,
            };
            let current = select.current_value.0.to_string();
            target.id = Some(config.id);
            target.event = Some(if model {
                AcpEvent::Models {
                    current,
                    available: items.into_iter().map(option).collect(),
                }
            } else {
                AcpEvent::Modes {
                    current,
                    available: items
                        .into_iter()
                        .map(|item| ModeOption {
                            id: item.value.0.to_string(),
                            name: item.name,
                            description: item.description.unwrap_or_default(),
                        })
                        .collect(),
                }
            });
        }
        settings
    }
}

pub(super) struct Session {
    pub id: SessionId,
    pub settings: Settings,
}

/// Both responses carry the same settings. On load only the requested ID
/// identifies the session, even when a server includes an extra field.
pub(super) fn decode(mut raw: Value, loaded: Option<&SessionId>) -> serde_json::Result<Session> {
    let legacy = raw.get_mut("models").map(Value::take);
    if let (Some(id), Some(response)) = (loaded, raw.as_object_mut()) {
        response.insert("sessionId".into(), Value::String(id.0.to_string()));
    }
    let response: NewSessionResponse = serde_json::from_value(raw)?;
    let mut settings = Settings::from_options(response.config_options.unwrap_or_default());
    if settings.mode.id.is_none() {
        settings.mode.event = response.modes.map(|state| AcpEvent::Modes {
            current: state.current_mode_id.0.to_string(),
            available: state
                .available_modes
                .into_iter()
                .map(|mode| ModeOption {
                    id: mode.id.0.to_string(),
                    name: mode.name,
                    description: mode.description.unwrap_or_default(),
                })
                .collect(),
        });
    }
    if settings.model.id.is_none() {
        settings.model.event = legacy.and_then(|models| {
            let current = models["currentModelId"].as_str()?.to_owned();
            let available = models["availableModels"]
                .as_array()?
                .iter()
                .filter_map(|model| {
                    Some(ModelOption {
                        id: model["modelId"].as_str()?.to_owned(),
                        name: model["name"].as_str()?.to_owned(),
                        description: model["description"].as_str().unwrap_or_default().to_owned(),
                    })
                })
                .collect();
            Some(AcpEvent::Models { current, available })
        });
    }
    Ok(Session {
        id: response.session_id,
        settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn grouped_model_options_take_precedence_and_keep_the_server_config_id() {
        let session = decode(json!({
            "sessionId": "s",
            "configOptions": [{
                "id": "backend", "name": "Model", "category": "model", "type": "select",
                "currentValue": "alpha", "options": [{"group": "team", "name": "Team",
                    "options": [{"value": "alpha", "name": "Alpha"}, {"value": "beta", "name": "Beta"}]}]
            }],
            "models": {"currentModelId": "old", "availableModels": []}
        }),None).unwrap();
        assert_eq!(session.settings.model.id.unwrap().0.as_ref(), "backend");
        let Some(AcpEvent::Models { current, available }) = session.settings.model.event else {
            panic!()
        };
        assert_eq!(current, "alpha");
        assert_eq!(available[1].id, "beta");
    }

    #[test]
    fn legacy_agents_keep_their_picker_and_set_model_method() {
        let session = decode(json!({
            "sessionId": "s",
            "models": {"currentModelId": "m", "availableModels": [{"modelId": "m", "name": "Model"}]}
        }),None).unwrap();
        assert!(session.settings.model.id.is_none());
        let Some(AcpEvent::Models { current, available }) = session.settings.model.event else {
            panic!()
        };
        assert_eq!(current, "m");
        assert_eq!(available[0].name, "Model");
    }
}
