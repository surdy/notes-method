//! The modes of an agent that decide how much it asks.
//!
//! Notesmith never sets such a mode. It looks at what the agent reports, because a read-only
//! session promises that the agent asks before it uses a tool of its own.

use std::sync::Mutex;

use serde_json::Value;
use tokio::sync::Notify;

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

/// What a read-only session knows about the modes of its agent.
///
/// It hears each line of the agent before anything else does, whatever kind of message that
/// is. So no way to report a mode can be forgotten, and a line that the ACP crate does not
/// understand counts as well.
#[derive(Default)]
pub(crate) struct ModeWatch {
    reported: Mutex<Reported>,
    /// There is something to look at in `reported`.
    changed: Notify,
}

#[derive(Default)]
struct Reported {
    /// The mode in which the agent does not ask, as it said last.
    mode: Option<String>,
    /// The same for the switch next to the modes.
    switch: Option<String>,
    is_running: bool,
    /// What a running agent said first. It stays, also if the agent then says that it asks.
    stopped_by: Option<String>,
}

impl ModeWatch {
    /// Take in a line of the agent.
    pub(crate) fn hear(&self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let messages = match &message {
            Value::Array(messages) => messages.as_slice(),
            message => std::slice::from_ref(message),
        };
        let mut reported = self
            .reported
            .lock()
            .unwrap_or_else(|lock| lock.into_inner());
        for message in messages {
            for place in ["/result", "/params", "/params/update"] {
                if let Some(state) = message.pointer(place) {
                    reported.take(state);
                    if reported.is_running && reported.stopped_by.is_none() {
                        reported.stopped_by = reported.unasked();
                    }
                }
            }
        }
        if reported.stopped_by.is_some() {
            self.changed.notify_one();
        }
    }

    /// What keeps the agent from asking, as a name for the user.
    pub(crate) fn unasked(&self) -> Option<String> {
        let reported = self
            .reported
            .lock()
            .unwrap_or_else(|lock| lock.into_inner());
        reported.unasked()
    }

    /// The session is there. Returns what [`Self::unasked`] says about it; if that is nothing,
    /// each report counts from here on, and not only the last one.
    pub(crate) fn begin(&self) -> Option<String> {
        let mut reported = self
            .reported
            .lock()
            .unwrap_or_else(|lock| lock.into_inner());
        let unasked = reported.unasked();
        reported.is_running = unasked.is_none();
        unasked
    }

    /// Wait until a running agent does not ask any more.
    pub(crate) async fn until_unasked(&self) -> String {
        loop {
            if let Some(state) = self.unasked() {
                return state;
            }
            self.changed.notified().await;
        }
    }

    /// Forget what a session reported that is not used.
    pub(crate) fn forget(&self) {
        *self
            .reported
            .lock()
            .unwrap_or_else(|lock| lock.into_inner()) = Reported::default();
    }
}

impl Reported {
    fn unasked(&self) -> Option<String> {
        let last = self.mode.as_ref().or(self.switch.as_ref());
        self.stopped_by.as_ref().or(last).cloned()
    }

    /// Take what is in a part of a message. It can name the mode in several places, and
    /// each of them counts.
    fn take(&mut self, state: &Value) {
        let options = state.get("configOptions").and_then(Value::as_array);
        let of_options = options.into_iter().flatten();
        let is = |option: &Value, key: &str, value: &str| {
            option.get(key).and_then(Value::as_str) == Some(value)
        };
        let modes: Vec<&str> = of_options
            .clone()
            .filter(|option| is(option, "category", "mode") || is(option, "id", "mode"))
            .filter_map(|option| option.get("currentValue"))
            .chain(state.get("currentModeId"))
            .chain(state.pointer("/modes/currentModeId"))
            .filter_map(Value::as_str)
            .collect();
        if !modes.is_empty() {
            let unasked = modes.into_iter().find(|mode| is_unasked(mode));
            self.mode = unasked.map(|mode| short_name(mode).to_string());
        }
        if options.is_some() {
            self.switch = of_options
                .clone()
                .filter(|option| is(option, "id", ALLOW_ALL.0))
                .find(|option| !is(option, "currentValue", ALLOW_ALL.1))
                .map(|option| {
                    let name = option.get("name").and_then(Value::as_str);
                    let value = match option.get("currentValue") {
                        Some(Value::String(value)) => value.clone(),
                        Some(value) => value.to_string(),
                        None => "unknown".to_string(),
                    };
                    format!("{}: {value}", name.unwrap_or(ALLOW_ALL.0))
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAGE: &str = "https://agentclientprotocol.com/protocol/session-modes#";

    /// What is known after these messages.
    fn after(messages: &[Value]) -> Option<String> {
        let watch = ModeWatch::default();
        for message in messages {
            watch.hear(&message.to_string());
        }
        watch.unasked()
    }

    fn options(id: &str, category: &str, value: &str) -> Value {
        json!([{"type": "select", "id": id, "name": "Permissions", "category": category,
            "currentValue": value, "options": []}])
    }

    #[test]
    fn knows_the_modes_that_do_not_ask() {
        for mode in ["default", "plan", "dontAsk", "read-only", "auto"] {
            assert!(!is_unasked(mode), "{mode}");
        }
        assert!(!is_unasked(&format!("{PAGE}agent")));
        assert!(is_unasked(&format!("{PAGE}autopilot")));
        for mode in UNASKED {
            assert!(is_unasked(mode), "{mode}");
        }
    }

    #[test]
    fn hears_a_mode_wherever_it_is() {
        let mode = format!("{PAGE}autopilot");
        for state in [
            json!({"currentModeId": mode}),
            json!({"modes": {"currentModeId": mode, "availableModes": []}}),
            json!({"configOptions": options("mode", "mode", &mode)}),
            json!({"configOptions": options("mode", "other", &mode)}),
            // One place says that it asks.
            json!({"currentModeId": "agent", "configOptions": options("m", "mode", &mode)}),
        ] {
            for message in [
                json!({"id": 1, "result": state}),
                json!({"method": "session/update", "params": {"update": state}}),
                json!({"method": "something/new", "params": state}),
                json!([{"id": 1, "result": {}}, {"id": 2, "result": state}]),
            ] {
                assert_eq!(after(&[message]).as_deref(), Some("autopilot"));
            }
        }
    }

    #[test]
    fn hears_the_switch_too() {
        let of = |id, category, value| {
            after(&[json!({"result": {"configOptions": options(id, category, value)}})])
        };
        assert_eq!(of("allow_all", "permissions", "off"), None);
        assert_eq!(
            of("allow_all", "permissions", "on").as_deref(),
            Some("Permissions: on")
        );
        assert!(of("allow_all", "permissions", "auto").is_some());
        assert_eq!(of("mode", "mode", "agent"), None);
        // A model can have any name.
        assert_eq!(of("model", "model", "autopilot"), None);
        let yes = json!([{"type": "boolean", "id": "allow_all", "currentValue": true}]);
        let state = after(&[json!({"result": {"configOptions": yes}})]);
        assert_eq!(state.as_deref(), Some("allow_all: true"));
    }

    #[test]
    fn the_last_report_counts() {
        let mode = |mode: &str| json!({"params": {"update": {"currentModeId": mode}}});
        let switch = |value| json!({"result": {"configOptions": options("allow_all", "permissions", value)}});
        assert_eq!(after(&[mode("yolo"), mode("default")]), None);
        assert_eq!(after(&[switch("on"), switch("off")]), None);
        // What a message says nothing about stays.
        let nothing = json!({"result": {"stopReason": "end_turn"}});
        assert!(after(&[mode("yolo"), switch("off"), nothing.clone()]).is_some());
        assert!(after(&[switch("on"), mode("default"), nothing]).is_some());

        let watch = ModeWatch::default();
        watch.hear(&mode("yolo").to_string());
        watch.hear("no message");
        assert!(watch.unasked().is_some());
        watch.forget();
        assert_eq!(watch.begin(), None);
        watch.hear(&mode("yolo").to_string());
        watch.hear(&mode("default").to_string());
        assert_eq!(watch.unasked().as_deref(), Some("yolo"));
    }
}
