//! User-defined URL actions loaded from `.notesmith/url-actions.yaml`.
//!
//! An action is a named sequence of steps (API calls, open-note navigations)
//! triggered by a `notesmith://user/{action_name}?params…` URL.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Top-level file loaded from `.notesmith/url-actions.yaml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UrlActionsFile {
    pub actions: Vec<UrlAction>,
}

/// A single named action containing one or more steps.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UrlAction {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub steps: Vec<ActionStep>,
}

/// One step inside an action.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum ActionStep {
    /// Call an HTTP endpoint on the Notesmith daemon.
    #[serde(rename = "api")]
    ApiCall {
        method: String,
        /// Path template — supports `{param}` interpolation.
        path: String,
        #[serde(default)]
        body: Option<serde_json::Value>,
    },
    /// Open a note in the vault.
    #[serde(rename = "open")]
    OpenNote {
        vault: String,
        /// Path template — supports `{param}` interpolation.
        path: String,
    },
}

/// Load and parse `.notesmith/url-actions.yaml` from a vault root.
///
/// Returns `Ok(file)` on success, or an error if the file is missing or malformed.
pub fn load_url_actions(vault_root: &Path) -> Result<UrlActionsFile, UrlActionsError> {
    let path = vault_root.join(".notesmith").join("url-actions.yaml");
    let content = std::fs::read_to_string(&path).map_err(|e| UrlActionsError::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    let file: UrlActionsFile =
        serde_yaml::from_str(&content).map_err(|e| UrlActionsError::Parse {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
    Ok(file)
}

/// Find a named action inside a [`UrlActionsFile`].
pub fn find_action<'a>(file: &'a UrlActionsFile, name: &str) -> Option<&'a UrlAction> {
    file.actions.iter().find(|a| a.name == name)
}

/// Interpolate `{param}` placeholders in a template string using the provided map.
///
/// Values are not looked at again, whatever they contain.
pub fn interpolate(template: &str, params: &HashMap<String, String>) -> String {
    interpolate_with(template, params, str::to_string)
}

fn interpolate_with(
    template: &str,
    params: &HashMap<String, String>,
    encode: impl Fn(&str) -> String,
) -> String {
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let placeholder = rest.find('}').map(|end| &rest[..=end]);
        let value = placeholder.and_then(|name| params.get(&name[1..name.len() - 1]));
        match (placeholder, value) {
            (Some(placeholder), Some(value)) => {
                result.push_str(&encode(value));
                rest = &rest[placeholder.len()..];
            }
            _ => {
                result.push('{');
                rest = &rest[1..];
            }
        }
    }
    result + rest
}

/// Path and query of an `api` step, ready for a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiAddress {
    pub path: String,
    pub query: Option<String>,
}

/// Fill in the address of an `api` step.
///
/// The author of the action chose the route, and a link must not choose another one. So a
/// value stays inside the segment or the query pair that its placeholder stands in: `/`, `?`,
/// `&` and the like are encoded, and values that change the route even so are refused.
pub fn interpolate_address(
    template: &str,
    params: &HashMap<String, String>,
) -> Result<ApiAddress, UrlActionsError> {
    let (path, query) = match template.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (template, None),
    };
    for segment in path.split('/') {
        let filled = interpolate(segment, params);
        let leaves_route = |part: &str| matches!(part, "." | "..");
        if filled != segment && (filled.is_empty() || filled.split(['/', '\\']).any(leaves_route)) {
            return Err(UrlActionsError::InvalidParameter {
                segment: segment.to_string(),
            });
        }
    }
    let fill = |template| interpolate_with(template, params, percent_encode);
    Ok(ApiAddress {
        path: fill(path),
        query: query.map(fill),
    })
}

/// Encode everything that could mean something in a URL.
fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Errors from loading or executing URL actions.
#[derive(Debug, thiserror::Error)]
pub enum UrlActionsError {
    #[error("could not read {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse {path}: {message}")]
    Parse { path: String, message: String },
    #[error("the parameters do not fit into '{segment}' of the action's path")]
    InvalidParameter { segment: String },
    #[error("action not found: {0}")]
    ActionNotFound(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_YAML: &str = r#"
actions:
  - name: standup
    description: Create today's standup note from template
    steps:
      - type: api
        method: POST
        path: /api/v/main/templates/daily-note/instantiate
        body:
          folder: "Inbox/Daily"
      - type: open
        vault: main
        path: "Inbox/Daily/{date}.md"
  - name: weekly-review
    description: Open the weekly review dashboard
    steps:
      - type: open
        vault: main
        path: "Dashboards/Weekly Review.md"
"#;

    #[test]
    fn parse_url_actions_yaml() {
        let file: UrlActionsFile = serde_yaml::from_str(SAMPLE_YAML).unwrap();
        assert_eq!(file.actions.len(), 2);
        assert_eq!(file.actions[0].name, "standup");
        assert_eq!(
            file.actions[0].description.as_deref(),
            Some("Create today's standup note from template")
        );
        assert_eq!(file.actions[0].steps.len(), 2);
    }

    #[test]
    fn parse_api_step() {
        let file: UrlActionsFile = serde_yaml::from_str(SAMPLE_YAML).unwrap();
        match &file.actions[0].steps[0] {
            ActionStep::ApiCall { method, path, body } => {
                assert_eq!(method, "POST");
                assert_eq!(path, "/api/v/main/templates/daily-note/instantiate");
                assert!(body.is_some());
            }
            other => panic!("expected ApiCall, got {other:?}"),
        }
    }

    #[test]
    fn parse_open_step() {
        let file: UrlActionsFile = serde_yaml::from_str(SAMPLE_YAML).unwrap();
        match &file.actions[0].steps[1] {
            ActionStep::OpenNote { vault, path } => {
                assert_eq!(vault, "main");
                assert_eq!(path, "Inbox/Daily/{date}.md");
            }
            other => panic!("expected OpenNote, got {other:?}"),
        }
    }

    #[test]
    fn find_action_by_name() {
        let file: UrlActionsFile = serde_yaml::from_str(SAMPLE_YAML).unwrap();
        let action = find_action(&file, "weekly-review").unwrap();
        assert_eq!(action.name, "weekly-review");
    }

    #[test]
    fn find_action_missing_returns_none() {
        let file: UrlActionsFile = serde_yaml::from_str(SAMPLE_YAML).unwrap();
        assert!(find_action(&file, "nonexistent").is_none());
    }

    #[test]
    fn interpolate_params_in_template() {
        let mut params = HashMap::new();
        params.insert("date".into(), "2026-05-10".into());
        params.insert("vault".into(), "main".into());

        assert_eq!(
            interpolate("Inbox/Daily/{date}.md", &params),
            "Inbox/Daily/2026-05-10.md"
        );
        assert_eq!(
            interpolate("/api/v/{vault}/inbox", &params),
            "/api/v/main/inbox"
        );
    }

    #[test]
    fn interpolate_missing_param_left_as_is() {
        let params = HashMap::new();
        assert_eq!(interpolate("Inbox/{date}.md", &params), "Inbox/{date}.md");
    }

    fn address(template: &str, value: &str) -> Result<String, UrlActionsError> {
        let params = HashMap::from([("x".to_string(), value.to_string())]);
        let address = interpolate_address(template, &params)?;
        Ok(match address.query {
            Some(query) => format!("{}?{query}", address.path),
            None => address.path,
        })
    }

    #[test]
    fn a_parameter_stays_in_its_place_of_the_address() {
        for (template, value, expected) in [
            ("/api/v/{x}/tasks", "my vault", "/api/v/my%20vault/tasks"),
            ("/n/{x}", "Inbox/A b.md", "/n/Inbox%2FA%20b.md"),
            ("/n/{x}.md", "2026-05-10", "/n/2026-05-10.md"),
            ("/n/{x}", "a?b=1#c", "/n/a%3Fb%3D1%23c"),
            ("/n/{x}", "%2e%2e", "/n/%252e%252e"),
            ("/n/{x}", "...", "/n/..."),
            ("/n/{x}", "é", "/n/%C3%A9"),
            (
                "/n?q={x}&limit=5",
                "a&limit=9 +../",
                "/n?q=a%26limit%3D9%20%2B..%2F&limit=5",
            ),
            ("/n?q={x}", "", "/n?q="),
            ("/n/{y}/{x}", "{x}", "/n/{y}/%7Bx%7D"),
        ] {
            assert_eq!(address(template, value).unwrap(), expected, "{value}");
        }
    }

    #[test]
    fn a_parameter_cannot_choose_another_route() {
        for (template, value) in [
            ("/api/v/{x}/tasks", ".."),
            ("/api/v/{x}/tasks", "."),
            ("/api/v/{x}/tasks", ""),
            ("/{x}/tasks", ""),
            ("/n/{x}", "../../admin/shutdown"),
            ("/n/{x}", "a/../b"),
            ("/n/{x}", "a\\..\\b"),
            ("/n/.{x}", "."),
        ] {
            let error = address(template, value).unwrap_err();
            assert!(
                matches!(error, UrlActionsError::InvalidParameter { .. }),
                "{template} {value}"
            );
        }
    }

    #[test]
    fn values_are_not_filled_in_again() {
        let params = HashMap::from([
            ("a".to_string(), "{b}".to_string()),
            ("b".to_string(), "{a}".to_string()),
        ]);
        assert_eq!(interpolate("{a} {b} {c} {", &params), "{b} {a} {c} {");
    }

    #[test]
    fn load_from_disk() {
        // Use a path that doesn't exist to verify the error handling
        let result = load_url_actions(Path::new("/nonexistent/vault"));
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.to_string().contains("could not read"));
    }

    #[test]
    fn load_from_golden_vault() {
        let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("golden-vault");
        // Only run this test when the golden vault fixture has the file
        if golden.join(".notesmith").join("url-actions.yaml").exists() {
            let file = load_url_actions(&golden).unwrap();
            assert!(!file.actions.is_empty());
        }
    }
}
