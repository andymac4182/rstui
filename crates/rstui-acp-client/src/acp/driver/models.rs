//! Project the current ACP model setting and the older models extension
//! into the same picker. The agent chooses the config id, not the client.

use super::super::events::{AcpEvent, ModelOption};
use agent_client_protocol::{
    Agent, UntypedMessage,
    v1::{
        ConnectionTo,
        schema::{
            NewSessionResponse, SessionConfigId, SessionConfigKind, SessionConfigOptionCategory,
            SessionConfigOptionValue, SessionConfigSelectOption, SessionConfigSelectOptions,
            SessionConfigValueId, SessionId, SetSessionConfigOptionRequest,
        },
    },
};
use serde_json::Value;

fn option(item: &SessionConfigSelectOption) -> ModelOption {
    ModelOption {
        id: item.value.0.to_string(),
        name: item.name.clone(),
        description: item.description.clone().unwrap_or_default(),
    }
}

pub(super) struct Session {
    pub response: NewSessionResponse,
    pub config_id: Option<SessionConfigId>,
    pub models: Option<AcpEvent>,
}

pub(super) fn decode(mut raw: Value) -> serde_json::Result<Session> {
    // Consume the extension once before the schema discards unknown fields.
    let legacy = raw.get_mut("models").map(Value::take);
    let response: NewSessionResponse = serde_json::from_value(raw)?;
    for config in response.config_options.iter().flatten() {
        if !matches!(config.category, Some(SessionConfigOptionCategory::Model))
            && !(config.category.is_none() && config.id.0.as_ref() == "model")
        {
            continue;
        }
        let SessionConfigKind::Select(select) = &config.kind else {
            continue;
        };
        let available = match &select.options {
            SessionConfigSelectOptions::Ungrouped(items) => items.iter().map(option).collect(),
            SessionConfigSelectOptions::Grouped(groups) => groups
                .iter()
                .flat_map(|group| group.options.iter())
                .map(option)
                .collect(),
            _ => continue,
        };
        return Ok(Session {
            config_id: Some(config.id.clone()),
            models: Some(AcpEvent::Models {
                current: select.current_value.0.to_string(),
                available,
            }),
            response,
        });
    }
    let models = legacy.and_then(|models| {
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
    Ok(Session {
        response,
        config_id: None,
        models,
    })
}

pub(super) async fn select(
    conn: &ConnectionTo<Agent>,
    session: &SessionId,
    config_id: Option<&SessionConfigId>,
    model: &str,
) -> agent_client_protocol::Result<()> {
    if let Some(id) = config_id {
        let choice =
            SessionConfigOptionValue::value_id(SessionConfigValueId::new(model.to_owned()));
        let request = SetSessionConfigOptionRequest::new(session.clone(), id.clone(), choice);
        conn.send_request(request).block_task().await?;
    } else {
        let request = UntypedMessage::new(
            "session/set_model",
            serde_json::json!({
                "sessionId": session, "modelId": model,
            }),
        )?;
        conn.send_request(request).block_task().await?;
    }
    Ok(())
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
        })).unwrap();
        assert_eq!(session.config_id.unwrap().0.as_ref(), "backend");
        let Some(AcpEvent::Models { current, available }) = session.models else {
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
        })).unwrap();
        assert!(session.config_id.is_none());
        let Some(AcpEvent::Models { current, available }) = session.models else {
            panic!()
        };
        assert_eq!(current, "m");
        assert_eq!(available[0].name, "Model");
    }
}
