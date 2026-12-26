//! In-app model selection (ADR 0012, Decision 12).
//!
//! Agents advertise the models a session can use in the answer to `session/new` or
//! `session/load`: as an entry of `configOptions` whose `category` is `model`, or in the
//! older field `models`, which `claude-code-acp` uses. Notesmith **hardcodes no model
//! list**: it renders whatever the agent advertises and applies the user's choice back to
//! the session.
//!
//! This module normalizes either source into a single UI-agnostic [`ModelPicker`], and
//! yields `None` when an agent advertises neither (the caller then shows no picker — never
//! an error). The `modes` of an agent are no models: they say how much it asks, so they are
//! neither offered nor set here.

use agent_client_protocol::schema::{
    SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory, SessionConfigSelectOption,
    SessionConfigSelectOptions,
};
use serde::Deserialize;
use serde_json::Value;

/// One selectable model, as advertised by the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    /// Stable identifier sent back to the agent when this model is chosen.
    pub id: String,
    /// Human-readable label for display.
    pub name: String,
    /// Optional longer description.
    pub description: Option<String>,
}

/// Which ACP mechanism backs a [`ModelPicker`], so the session knows whether to
/// apply a choice via `session/set_config_option` or `session/set_model`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PickerKind {
    /// A `configOptions` model selector, set by its config id.
    ConfigOption { config_id: String },
    /// The `models` field, set by model id.
    Models,
}

/// A normalized, UI-agnostic model selector derived from a `session/new`
/// result. Carries the current selection, the advertised options, and the
/// mechanism used to apply a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPicker {
    current: String,
    options: Vec<ModelOption>,
    kind: PickerKind,
}

impl ModelPicker {
    /// The id of the currently selected model.
    pub fn current(&self) -> &str {
        &self.current
    }

    /// The advertised model options, in the order the agent listed them.
    pub fn options(&self) -> &[ModelOption] {
        &self.options
    }

    /// Whether `value` is one of the advertised option ids.
    pub fn contains(&self, value: &str) -> bool {
        self.options.iter().any(|option| option.id == value)
    }

    /// The backing config-option id when this picker is a `configOptions`
    /// selector, or `None` when it is the `models` field. The
    /// session uses this to route the setter to the right ACP method.
    pub(crate) fn config_id(&self) -> Option<&str> {
        match &self.kind {
            PickerKind::ConfigOption { config_id } => Some(config_id),
            PickerKind::Models => None,
        }
    }
}

/// Flatten an ungrouped or grouped option list into [`ModelOption`]s.
fn flatten_options(options: &SessionConfigSelectOptions) -> Vec<ModelOption> {
    match options {
        SessionConfigSelectOptions::Ungrouped(list) => list.iter().map(to_model_option).collect(),
        SessionConfigSelectOptions::Grouped(groups) => groups
            .iter()
            .flat_map(|group| group.options.iter().map(to_model_option))
            .collect(),
        // The enum is `#[non_exhaustive]`; an unknown shape contributes nothing.
        _ => Vec::new(),
    }
}

fn to_model_option(option: &SessionConfigSelectOption) -> ModelOption {
    ModelOption {
        id: option.value.0.to_string(),
        name: option.name.clone(),
        description: option.description.clone(),
    }
}

/// Build a [`ModelPicker`] from the answer to `session/new` or `session/load`. Prefers a model
/// `configOptions` entry over the `models` field, and returns `None` when neither advertises
/// selectable values (so the caller renders no picker, without error).
pub(crate) fn parse_model_picker(
    config_options: Option<&[SessionConfigOption]>,
    models: Option<&Value>,
) -> Option<ModelPicker> {
    config_options
        .and_then(picker_from_config_options)
        .or_else(|| models.and_then(picker_from_models))
}

/// Find the first `category: "model"` select option and turn it into a picker.
fn picker_from_config_options(options: &[SessionConfigOption]) -> Option<ModelPicker> {
    options.iter().find_map(|option| {
        if !matches!(option.category, Some(SessionConfigOptionCategory::Model)) {
            return None;
        }
        let SessionConfigKind::Select(select) = &option.kind else {
            return None;
        };
        let models = flatten_options(&select.options);
        if models.is_empty() {
            return None;
        }
        Some(ModelPicker {
            current: select.current_value.0.to_string(),
            options: models,
            kind: PickerKind::ConfigOption {
                config_id: option.id.0.to_string(),
            },
        })
    })
}

/// The `models` field, which the ACP crate does not know.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportedModels {
    available_models: Vec<Value>,
    current_model_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportedModel {
    model_id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
}

/// Turn the `models` field into a picker. An entry that is not as expected is left out.
fn picker_from_models(models: &Value) -> Option<ModelPicker> {
    let reported = ReportedModels::deserialize(models).ok()?;
    let options: Vec<ModelOption> = reported
        .available_models
        .iter()
        .filter_map(|model| ReportedModel::deserialize(model).ok())
        .map(|model| ModelOption {
            id: model.model_id,
            name: model.name,
            description: model.description,
        })
        .collect();
    (!options.is_empty()).then_some(ModelPicker {
        current: reported.current_model_id,
        options,
        kind: PickerKind::Models,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol::schema::SessionConfigOption;
    use serde_json::json;

    fn config_options_from(value: serde_json::Value) -> Vec<SessionConfigOption> {
        serde_json::from_value(value).expect("valid config options")
    }

    #[test]
    fn prefers_model_config_option_and_lists_its_values() {
        let options = config_options_from(json!([
            {
                "id": "thought",
                "name": "Reasoning",
                "category": "thought_level",
                "type": "select",
                "currentValue": "low",
                "options": [{ "value": "low", "name": "Low" }]
            },
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "gpt-5",
                "options": [
                    { "value": "gpt-5", "name": "GPT-5" },
                    { "value": "claude", "name": "Claude", "description": "Anthropic" }
                ]
            }
        ]));
        let picker = parse_model_picker(Some(&options), None).expect("model picker");
        assert_eq!(picker.current(), "gpt-5");
        assert_eq!(picker.config_id(), Some("model"));
        assert_eq!(
            picker.options(),
            &[
                ModelOption {
                    id: "gpt-5".to_string(),
                    name: "GPT-5".to_string(),
                    description: None
                },
                ModelOption {
                    id: "claude".to_string(),
                    name: "Claude".to_string(),
                    description: Some("Anthropic".to_string())
                },
            ]
        );
        assert!(picker.contains("claude"));
        assert!(!picker.contains("missing"));
    }

    #[test]
    fn flattens_grouped_model_options() {
        let options = config_options_from(json!([
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "a",
                "options": [
                    { "group": "fast", "name": "Fast", "options": [{ "value": "a", "name": "A" }] },
                    { "group": "smart", "name": "Smart", "options": [{ "value": "b", "name": "B" }] }
                ]
            }
        ]));
        let picker = parse_model_picker(Some(&options), None).expect("model picker");
        let ids: Vec<&str> = picker.options().iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
    }

    #[test]
    fn takes_the_models_field_when_there_is_no_model_config_option() {
        let models = json!({
            "currentModelId": "default",
            "availableModels": [
                { "modelId": "default", "name": "Default" },
                { "name": "no id" },
                { "modelId": "opus", "name": "Opus", "description": "Capable" }
            ]
        });
        let picker = parse_model_picker(Some(&[]), Some(&models)).expect("models picker");
        assert_eq!(picker.current(), "default");
        assert_eq!(picker.config_id(), None);
        let ids: Vec<&str> = picker.options().iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, vec!["default", "opus"]);
        assert_eq!(picker.options()[1].description.as_deref(), Some("Capable"));
    }

    #[test]
    fn absent_selectors_yield_no_picker() {
        assert!(parse_model_picker(None, None).is_none());
        // Empty or odd advertisements also degrade to no picker, not an error.
        assert!(parse_model_picker(Some(&[]), None).is_none());
        for models in [
            json!(null),
            json!([]),
            json!({ "currentModelId": "x", "availableModels": [] }),
            json!({ "currentModelId": "x", "availableModels": [{ "id": "x" }] }),
        ] {
            assert!(parse_model_picker(None, Some(&models)).is_none());
        }
    }

    #[test]
    fn a_mode_option_is_no_model() {
        let options = config_options_from(json!([
            {
                "id": "mode",
                "name": "Mode",
                "category": "mode",
                "type": "select",
                "currentValue": "agent",
                "options": [{ "value": "agent", "name": "Agent" }]
            }
        ]));
        assert!(parse_model_picker(Some(&options), None).is_none());
    }

    #[test]
    fn ignores_model_option_with_no_values() {
        let options = config_options_from(json!([
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "x",
                "options": []
            }
        ]));
        let _ = config_options_from(json!([]));
        let picker = parse_model_picker(Some(&options), None);
        // An empty model selector contributes nothing.
        assert!(picker.is_none());
    }

    #[test]
    fn model_config_option_takes_precedence_over_the_models_field() {
        let options = config_options_from(json!([
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "gpt-5",
                "options": [{ "value": "gpt-5", "name": "GPT-5" }]
            }
        ]));
        let models = json!({
            "currentModelId": "other",
            "availableModels": [{ "modelId": "other", "name": "Other" }]
        });
        let picker = parse_model_picker(Some(&options), Some(&models)).expect("picker");
        assert_eq!(picker.config_id(), Some("model"));
        assert_eq!(picker.current(), "gpt-5");
    }
}
