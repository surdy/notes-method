//! The modes of an agent that decide how much it asks.
//!
//! Notesmith never sets such a mode. It looks at what the agent reports, because a read-only
//! session promises that the agent asks before it uses a tool of its own.

use agent_client_protocol::schema::{
    SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory, SessionUpdate,
};

/// The modes of the agents we know in which some or all of their tools run without a question.
const UNASKED: [&str; 6] = [
    "acceptEdits",
    "bypassPermissions",
    "autopilot",
    "full-access",
    "autoEdit",
    "yolo",
];

/// The switch of Copilot next to its modes, and the value with which it asks.
const ALLOW_ALL: (&str, &str) = ("allow_all", "off");

/// The short name of a mode. Copilot names its modes with the address of a page.
fn short_name(mode: &str) -> &str {
    mode.rsplit('#').next().unwrap_or(mode)
}

/// Whether the agent runs tools without a question in this mode.
pub(crate) fn is_unasked(mode: &str) -> bool {
    UNASKED
        .iter()
        .any(|name| name.eq_ignore_ascii_case(short_name(mode)))
}

/// What of this state keeps the agent from asking, as a name for the user.
pub(crate) fn unasked_state(
    mode: Option<&str>,
    options: Option<&[SessionConfigOption]>,
) -> Option<String> {
    if let Some(mode) = mode.filter(|mode| is_unasked(mode)) {
        return Some(short_name(mode).to_string());
    }
    options?.iter().find_map(|option| {
        let SessionConfigKind::Select(select) = &option.kind else {
            return None;
        };
        let value = &*select.current_value.0;
        let is_mode = matches!(option.category, Some(SessionConfigOptionCategory::Mode));
        if is_mode && is_unasked(value) {
            return Some(short_name(value).to_string());
        }
        (&*option.id.0 == ALLOW_ALL.0 && value != ALLOW_ALL.1)
            .then(|| format!("{}: {value}", option.name))
    })
}

/// The same for a message of a running agent.
pub(crate) fn unasked_update(update: &SessionUpdate) -> Option<String> {
    match update {
        SessionUpdate::CurrentModeUpdate(update) => {
            unasked_state(Some(&update.current_mode_id.0), None)
        }
        SessionUpdate::ConfigOptionUpdate(update) => {
            unasked_state(None, Some(&update.config_options))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options(id: &str, category: &str, value: &str) -> Vec<SessionConfigOption> {
        serde_json::from_value(json!([{
            "type": "select", "id": id, "name": "Permissions", "category": category,
            "currentValue": value, "options": [{"value": value, "name": value}]
        }]))
        .unwrap()
    }

    #[test]
    fn knows_the_modes_that_do_not_ask() {
        let page = "https://agentclientprotocol.com/protocol/session-modes#";
        for mode in ["default", "plan", "dontAsk", "read-only", "auto"] {
            assert!(!is_unasked(mode), "{mode}");
        }
        assert!(!is_unasked(&format!("{page}agent")));
        for mode in UNASKED {
            assert!(is_unasked(mode), "{mode}");
        }
        assert_eq!(
            unasked_state(Some(&format!("{page}autopilot")), None).as_deref(),
            Some("autopilot")
        );
    }

    #[test]
    fn looks_at_the_options_too() {
        let state = |id, category, value| unasked_state(None, Some(&options(id, category, value)));
        assert_eq!(state("allow_all", "permissions", "off"), None);
        assert_eq!(
            state("allow_all", "permissions", "on").as_deref(),
            Some("Permissions: on")
        );
        assert!(state("allow_all", "permissions", "auto").is_some());
        assert_eq!(state("mode", "mode", "agent"), None);
        assert_eq!(
            state("mode", "mode", "x#autopilot").as_deref(),
            Some("autopilot")
        );
        // A model can have any name.
        assert_eq!(state("model", "model", "autopilot"), None);
    }
}
