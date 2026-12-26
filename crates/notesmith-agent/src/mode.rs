//! The modes of an agent that decide how much it asks.
//!
//! Notesmith never sets such a mode. It looks at what the agent reports, because a read-only
//! session promises that the agent asks before it uses a tool of its own.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use jsonrpcmsg::{Id, Message, Params};
use serde_json::{Map, Value};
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
/// is, so no way to report a mode can be forgotten. It reads the line with the type of the ACP
/// crate. So the two agree on what is an answer, and on which parts of a message count.
///
/// The state is kept for each session that the agent names, since the id of a new one comes
/// last. What names none, or no proper one, counts for all.
#[derive(Default)]
pub(crate) struct ModeWatch {
    reported: Mutex<Reports>,
    /// There is something to look at in `reported`.
    changed: Notify,
}

/// For how many sessions an agent can report before ours is there.
const MAX_SESSIONS: usize = 100;
const TOO_MANY: &str = "unknown mode, as there are reports for too many sessions";

#[derive(Default)]
struct Reports {
    /// By the id of the session. Only ours, once it runs.
    sessions: HashMap<String, State>,
    /// What was said without an id, for a session that is not in the list yet.
    of_all: State,
    /// There were more than [`MAX_SESSIONS`].
    is_full: bool,
    /// The requests that wait for an answer, by their id, and the session that each is about.
    requests: HashMap<String, Option<String>>,
    is_running: bool,
    /// What a running agent said first. It stays, also if the agent then says that it asks.
    stopped_by: Option<String>,
}

/// What one session reported last.
#[derive(Clone, Default)]
struct State {
    /// The mode, if the agent does not ask in it.
    mode: Option<String>,
    /// The same for the switch next to the modes.
    switch: Option<String>,
}

impl ModeWatch {
    fn lock(&self) -> MutexGuard<'_, Reports> {
        self.reported
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
    }

    /// Take in a line to the agent, to know later what an answer is about.
    pub(crate) fn hear_request(&self, line: &str) {
        if let Ok(Message::Request(request)) = serde_json::from_str(line)
            && let Some(id) = request.id
        {
            let session = object(request.params.as_ref()).and_then(session_id);
            self.lock().requests.insert(key(&id), session);
        }
    }

    /// Take in a line of the agent.
    pub(crate) fn hear(&self, line: &str) {
        let messages = match serde_json::from_str::<Message>(line) {
            Ok(message) => vec![message],
            // The ACP crate knows no lists of messages, but the agent can mean them.
            Err(_) => serde_json::from_str(line).unwrap_or_default(),
        };
        let mut reports = self.lock();
        for message in messages {
            match message {
                Message::Request(request) => {
                    let Some(params) = object(request.params.as_ref()) else {
                        continue;
                    };
                    let session = session_id(params);
                    reports.take(session.as_deref(), params);
                    if let Some(update) = params.get("update").and_then(Value::as_object) {
                        reports.take(session.as_deref(), update);
                    }
                }
                Message::Response(answer) => {
                    let asked = answer
                        .id
                        .and_then(|id| reports.requests.remove(&key(&id)))
                        .flatten();
                    let Some(Value::Object(result)) = answer.result else {
                        continue;
                    };
                    // `session/new` names the session only here.
                    let session = asked.or_else(|| session_id(&result));
                    reports.take(session.as_deref(), &result);
                }
            }
        }
        if reports.stopped_by.is_some() {
            self.changed.notify_one();
        }
    }

    /// What keeps the agent from asking in this session, as a name for the user.
    pub(crate) fn unasked(&self, session: &str) -> Option<String> {
        self.lock().unasked(session)
    }

    /// Whether the agent is to be stopped.
    pub(crate) fn is_stopped(&self) -> bool {
        self.lock().stopped_by.is_some()
    }

    /// Our session is there. Returns what [`Self::unasked`] says about it; if that is nothing,
    /// each report about it counts from here on, and not only the last one.
    pub(crate) fn begin(&self, session: &str) -> Option<String> {
        let mut reports = self.lock();
        let unasked = reports.unasked(session);
        if unasked.is_none() {
            let state = reports.state(session).clone();
            reports.sessions = HashMap::from([(session.to_string(), state)]);
            reports.is_running = true;
        }
        unasked
    }

    /// Wait until a running agent does not ask any more.
    pub(crate) async fn until_unasked(&self) -> String {
        loop {
            if let Some(state) = self.lock().stopped_by.clone() {
                return state;
            }
            self.changed.notified().await;
        }
    }

    /// Forget a session that is not used, and what named none meanwhile.
    pub(crate) fn forget(&self, session: &str) {
        let mut reports = self.lock();
        reports.sessions.remove(session);
        reports.of_all = State::default();
    }
}

/// The id of a request as text, in which `1` and `"1"` are two.
fn key(id: &Id) -> String {
    match id {
        Id::String(id) => format!("{id:?}"),
        Id::Number(id) => id.to_string(),
        Id::Null => String::new(),
    }
}

fn object(params: Option<&Params>) -> Option<&Map<String, Value>> {
    match params? {
        Params::Object(params) => Some(params),
        Params::Array(_) => None,
    }
}

/// The id of the session in a part of a message, if there is a proper one.
fn session_id(part: &Map<String, Value>) -> Option<String> {
    let id = part.get("sessionId")?.as_str()?;
    (!id.is_empty()).then(|| id.to_string())
}

/// Whether a part of a message can say something about modes.
fn has_mode(part: &Map<String, Value>) -> bool {
    ["currentModeId", "modes", "configOptions"]
        .iter()
        .any(|key| part.contains_key(*key))
}

/// Whether an option is of this category. Only if it has none, its id tells.
fn is_of(option: &Value, category: &str) -> bool {
    let of_option = option.get("category").and_then(Value::as_str);
    of_option.or_else(|| option.get("id")?.as_str()) == Some(category)
}

impl Reports {
    fn state(&self, session: &str) -> &State {
        self.sessions.get(session).unwrap_or(&self.of_all)
    }

    fn unasked(&self, session: &str) -> Option<String> {
        let too_many = self.is_full.then(|| TOO_MANY.to_string());
        let stopped_by = self.stopped_by.clone().or(too_many);
        stopped_by.or_else(|| self.state(session).unasked())
    }

    fn take(&mut self, session: Option<&str>, part: &Map<String, Value>) {
        if !has_mode(part) {
            return;
        }
        match session {
            Some(id) => {
                if !self.sessions.contains_key(id) {
                    // Another one than ours.
                    if self.is_running {
                        return;
                    }
                    if self.sessions.len() >= MAX_SESSIONS {
                        self.is_full = true;
                        return;
                    }
                    self.sessions.insert(id.to_string(), self.of_all.clone());
                }
                if let Some(state) = self.sessions.get_mut(id) {
                    state.take(part);
                }
            }
            None => {
                self.of_all.take(part);
                self.sessions
                    .values_mut()
                    .for_each(|state| state.take(part));
            }
        }
        if self.is_running && self.stopped_by.is_none() {
            self.stopped_by = self.sessions.values().find_map(State::unasked);
        }
    }
}

impl State {
    fn unasked(&self) -> Option<String> {
        self.mode.clone().or_else(|| self.switch.clone())
    }

    /// Take what is in a part of a message. It can name the mode in several places, and
    /// each of them counts.
    fn take(&mut self, state: &Map<String, Value>) {
        let options = state.get("configOptions").and_then(Value::as_array);
        let of_options = options.into_iter().flatten();
        let is = |option: &Value, key: &str, value: &str| {
            option.get(key).and_then(Value::as_str) == Some(value)
        };
        let modes: Vec<&str> = of_options
            .clone()
            .filter(|option| is_of(option, "mode"))
            .filter_map(|option| option.get("currentValue"))
            .chain(state.get("currentModeId"))
            .chain(
                state
                    .get("modes")
                    .and_then(|modes| modes.get("currentModeId")),
            )
            .filter_map(Value::as_str)
            .collect();
        if !modes.is_empty() {
            let unasked = modes.into_iter().find(|mode| is_unasked(mode));
            self.mode = unasked.map(|mode| short_name(mode).to_string());
        }
        if options.is_some() {
            self.switch = of_options
                .clone()
                .filter(|option| is(option, "id", ALLOW_ALL.0) && !is_of(option, "model"))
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
        watch.unasked("ours")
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
            json!({"configOptions": options("any", "mode", &mode)}),
            json!({"configOptions": [{"id": "mode", "currentValue": mode}]}),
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
        assert_eq!(of("mode", "model", "autopilot"), None);
        assert_eq!(of("allow_all", "model", "gpt"), None);
        let yes = json!([{"type": "boolean", "id": "allow_all", "currentValue": true}]);
        let state = after(&[json!({"result": {"configOptions": yes}})]);
        assert_eq!(state.as_deref(), Some("allow_all: true"));
    }

    #[test]
    fn the_last_report_counts() {
        let mode = |mode: &str| json!({"method": "session/update", "params": {"update": {"currentModeId": mode}}});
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
        assert!(watch.unasked("ours").is_some());
        watch.forget("ours");
        assert_eq!(watch.begin("ours"), None);
        watch.hear(&mode("yolo").to_string());
        watch.hear(&mode("default").to_string());
        assert!(watch.is_stopped());
        assert_eq!(watch.unasked("ours").as_deref(), Some("yolo"));
    }

    fn of_session(id: Value, mode: &str) -> Value {
        json!({"method": "session/update", "params": {"sessionId": id, "update": {"currentModeId": mode}}})
    }

    #[test]
    fn each_session_has_its_own_mode() {
        let ours = |mode| of_session(json!("ours"), mode);
        let other = |mode| of_session(json!("other"), mode);
        assert!(after(&[ours("yolo"), other("default")]).is_some());
        assert_eq!(after(&[ours("default"), other("yolo")]), None);
        assert_eq!(after(&[other("yolo")]), None);
        // What names no proper session counts for ours, whichever comes first.
        for id in [json!(null), json!(7), json!(""), json!(["ours"])] {
            let broken = |mode| of_session(id.clone(), mode);
            assert!(after(&[broken("yolo")]).is_some(), "{id}");
            assert!(after(&[ours("default"), broken("yolo")]).is_some(), "{id}");
            assert!(after(&[broken("yolo"), other("default")]).is_some(), "{id}");
            assert_eq!(after(&[broken("yolo"), ours("default")]), None, "{id}");
        }

        // The same for one that runs.
        for (message, stops) in [
            (other("yolo"), false),
            (ours("yolo"), true),
            (of_session(json!(7), "yolo"), true),
        ] {
            let watch = ModeWatch::default();
            watch.hear(&other("yolo").to_string());
            assert_eq!(watch.begin("ours"), None);
            watch.hear(&message.to_string());
            assert_eq!(watch.is_stopped(), stops, "{message}");
        }
    }

    #[test]
    fn an_answer_belongs_to_the_session_of_its_request() {
        for (request, answer, counts) in [
            (json!({"sessionId": "ours"}), json!({}), true),
            (
                json!({"sessionId": "ours"}),
                json!({"sessionId": "other"}),
                true,
            ),
            (json!({"sessionId": "other"}), json!({}), false),
            // `session/new` names the session in the answer.
            (json!({}), json!({"sessionId": "ours"}), true),
            (json!({}), json!({"sessionId": "other"}), false),
            (json!({}), json!({}), true),
        ] {
            let watch = ModeWatch::default();
            let line = json!({"id": "1", "method": "session/x", "params": request});
            watch.hear_request(&line.to_string());
            let mut result = answer.clone();
            result["modes"] = json!({"currentModeId": "yolo"});
            let line = json!({"id": "1", "result": result}).to_string();
            watch.hear(&line);
            let case = format!("{request} {answer}");
            assert_eq!(watch.unasked("ours").is_some(), counts, "{case}");
            assert!(watch.lock().requests.is_empty());
        }
    }

    #[test]
    fn what_does_not_belong_into_a_message_hides_nothing() {
        let unasked = json!({"sessionId": "ours", "currentModeId": "yolo"});
        for asks in [
            json!({"sessionId": "other"}),
            json!({"sessionId": "ours", "currentModeId": "default"}),
            json!({"sessionId": 7, "update": {"currentModeId": "default"}}),
        ] {
            for message in [
                json!({"id": 1, "result": unasked, "params": asks}),
                json!({"method": "session/update", "params": unasked, "result": asks}),
            ] {
                assert!(after(std::slice::from_ref(&message)).is_some(), "{message}");
            }
        }

        // Only a text makes a request of it.
        for method in [json!(null), json!(7), json!({})] {
            let watch = ModeWatch::default();
            let load = json!({"id": 1, "method": "session/load", "params": {"sessionId": "ours"}});
            watch.hear_request(&load.to_string());
            let result = json!({"sessionId": "other", "currentModeId": "yolo"});
            let answer = json!({"id": 1, "method": method, "result": result});
            watch.hear(&answer.to_string());
            assert!(watch.unasked("ours").is_some(), "{answer}");
        }
    }

    #[test]
    fn only_so_many_sessions_are_kept() {
        let watch = ModeWatch::default();
        let report =
            |i: usize| watch.hear(&of_session(json!(i.to_string()), "default").to_string());
        (0..MAX_SESSIONS).for_each(report);
        report(0);
        assert_eq!(watch.unasked("ours"), None);
        report(MAX_SESSIONS);
        assert_eq!(watch.begin("ours").as_deref(), Some(TOO_MANY));

        // Those of other sessions do not matter once ours is there.
        let watch = ModeWatch::default();
        assert_eq!(watch.begin("ours"), None);
        for i in 0..=MAX_SESSIONS {
            watch.hear(&of_session(json!(i.to_string()), "yolo").to_string());
        }
        assert!(!watch.is_stopped());
        assert_eq!(watch.lock().sessions.len(), 1);
    }
}
