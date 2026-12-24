//! What a `notesmith://` link may do in the desktop app.
//!
//! Every website and every program can open such a link, so all of its text is untrusted:
//! - it reaches a page only as data, never as part of a script ([`PageMessage`]);
//! - it reaches the daemon only as one path segment or as JSON ([`vault_api_url`]);
//! - a vault it names has to exist before anything happens ([`LinkAction::check`]).

use notesmith_core::NotesmithUrl;
use notesmith_tauri::app_url::encode_query_value;
use serde_json::{Value, json};
use tauri::Url;

/// Everything the desktop shell says to a page through a script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMessage<'a> {
    /// The computer woke up; connections may be stale.
    Wake,
    /// Put `route` into the hash of the address.
    Navigate(&'a str),
}

impl PageMessage<'_> {
    pub fn script(self) -> String {
        match self {
            Self::Wake => "window.dispatchEvent(new Event('notesmith://wake'));".to_string(),
            Self::Navigate(route) => format!("window.location.hash = {};", js_string(route)),
        }
    }
}

/// `text` as a JavaScript string literal, quotes included.
///
/// JSON is JavaScript, except that older engines end a line at U+2028 and U+2029. `<` is
/// escaped as well, so that the literal could also stand in a `<script>` element.
fn js_string(text: &str) -> String {
    Value::from(text)
        .to_string()
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// What a link asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkAction {
    /// Show the window of `vault` at `route`.
    ShowVault { vault: String, route: String },
    /// Show any window of the app at `route`.
    ShowApp { route: String },
    /// Send `body` to the route of the daemon for `vault` that ends in `path`.
    Post {
        vault: String,
        path: &'static [&'static str],
        body: Value,
    },
}

/// A [`LinkAction`] whose vault exists. Only [`LinkAction::check`] makes one.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedAction(LinkAction);

impl CheckedAction {
    pub fn into_action(self) -> LinkAction {
        self.0
    }
}

impl LinkAction {
    /// The vault that has to exist, if the link names one.
    pub fn vault(&self) -> Option<&str> {
        match self {
            Self::ShowVault { vault, .. } | Self::Post { vault, .. } => Some(vault),
            Self::ShowApp { .. } => None,
        }
    }

    /// The action, if its vault is one of `known`.
    pub fn check(self, known: &[String]) -> Option<CheckedAction> {
        let allowed = self
            .vault()
            .is_none_or(|vault| known.iter().any(|name| name == vault));
        allowed.then_some(CheckedAction(self))
    }
}

impl From<NotesmithUrl> for LinkAction {
    fn from(link: NotesmithUrl) -> Self {
        match link {
            NotesmithUrl::Open { vault, path } => {
                let mut segments = vec!["note"];
                segments.extend(path.split('/'));
                let route = vault_route(&vault, &segments, &[]);
                Self::ShowVault { vault, route }
            }
            NotesmithUrl::Daily { vault } => {
                let route = vault_route(&vault, &["daily"], &[]);
                Self::ShowVault { vault, route }
            }
            NotesmithUrl::Search { vault, query } => {
                let route = vault_route(&vault, &["search"], &[("q", Some(&query))]);
                Self::ShowVault { vault, route }
            }
            NotesmithUrl::New {
                vault,
                template,
                folder,
            } => {
                let params = [
                    ("template", template.as_deref()),
                    ("folder", folder.as_deref()),
                ];
                let route = vault_route(&vault, &["new"], &params);
                Self::ShowVault { vault, route }
            }
            NotesmithUrl::Capture { vault, text } => Self::Post {
                vault,
                path: &["capture"],
                body: json!({ "text": text }),
            },
            NotesmithUrl::Task {
                vault,
                path,
                line_hash,
                status,
            } => Self::Post {
                vault,
                path: &["tasks", "toggle"],
                body: json!({ "path": path, "line_hash": line_hash, "status": status }),
            },
            NotesmithUrl::Command { command_name, .. } => Self::ShowApp {
                route: route(&["command", &command_name], &[]),
            },
            // The command line runs user actions; the app only comes to the front.
            NotesmithUrl::UserAction { action_name, .. } => Self::ShowApp {
                route: route(&["action", &action_name], &[]),
            },
        }
    }
}

fn vault_route(vault: &str, rest: &[&str], params: &[(&str, Option<&str>)]) -> String {
    let segments = [&["vault", vault], rest].concat();
    route(&segments, params)
}

/// A route in which every part of a link stays the one segment or value it is.
fn route(segments: &[&str], params: &[(&str, Option<&str>)]) -> String {
    let mut route = String::new();
    for segment in segments {
        route.push('/');
        route.push_str(&encode_query_value(segment));
    }
    let params = params
        .iter()
        .filter_map(|(name, value)| Some((name, (*value)?)));
    for (index, (name, value)) in params.enumerate() {
        route.push(if index == 0 { '?' } else { '&' });
        route.push_str(&format!("{name}={}", encode_query_value(value)));
    }
    route
}

/// The address `{daemon_base}/api/v/{vault}/{path…}`, with `vault` as a single segment
/// whatever it contains. `None` if that is not possible.
pub fn vault_api_url(daemon_base: &str, vault: &str, path: &[&str]) -> Option<Url> {
    // `Url` leaves these out instead of encoding them.
    if matches!(vault, "" | "." | "..") {
        return None;
    }
    let mut url = Url::parse(daemon_base).ok()?;
    url.path_segments_mut()
        .ok()?
        .pop_if_empty()
        .extend(["api", "v", vault])
        .extend(path);
    Some(url)
}

#[cfg(test)]
mod tests {
    use notesmith_core::url_scheme::parse_notesmith_url;

    use super::*;

    /// Text that would leave a string, a line, a script element or a path segment.
    const HOSTILE: [&str; 9] = [
        "x%5C%27;alert(1)%2F%2F",
        "x%27;alert(1)%2F%2F",
        "x%22;alert(1)%2F%2F",
        "x%5C%22;alert(1)%2F%2F",
        "x%5C",
        "x%0A%0D;alert(1)",
        "x%E2%80%A8;alert(1)%E2%80%A9",
        "%3C%2Fscript%3E%3Cscript%3Ealert(1)",
        "%60$%7Balert(1)%7D%23%3F&%00",
    ];

    fn action(link: &str) -> LinkAction {
        parse_notesmith_url(link).unwrap().into()
    }

    fn known(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn shown(action: LinkAction) -> String {
        match action {
            LinkAction::ShowVault { route, .. } | LinkAction::ShowApp { route } => route,
            LinkAction::Post { .. } => panic!("not shown: {action:?}"),
        }
    }

    /// The text that a script puts into the hash, which fails if the script does more.
    fn hash_set_by(script: &str) -> String {
        let literal = script
            .strip_prefix("window.location.hash = ")
            .and_then(|rest| rest.strip_suffix(';'))
            .unwrap_or_else(|| panic!("not a single assignment: {script}"));
        assert!(
            !literal.contains(['<', '\n', '\r', '\u{2028}', '\u{2029}']),
            "{literal}"
        );
        serde_json::from_str(literal).unwrap_or_else(|_| panic!("not one string: {literal}"))
    }

    #[test]
    fn a_script_holds_a_route_as_one_string() {
        for encoded in HOSTILE {
            let link = format!("notesmith://app/search/work?q={encoded}");
            let NotesmithUrl::Search { query, .. } = parse_notesmith_url(&link).unwrap() else {
                panic!("not a search: {link}");
            };
            // Raw, without the encoding that routes get as well.
            assert_eq!(hash_set_by(&PageMessage::Navigate(&query).script()), query);
        }
    }

    #[test]
    fn a_route_keeps_every_part_of_a_link_in_its_place() {
        for encoded in HOSTILE {
            for link in [
                format!("notesmith://app/open/work/{encoded}"),
                format!("notesmith://app/open/{encoded}/A.md"),
                format!("notesmith://app/daily/{encoded}"),
                format!("notesmith://app/search/work?q={encoded}"),
                format!("notesmith://app/new/work?template={encoded}&folder={encoded}"),
                format!("notesmith://app/command/{encoded}"),
                format!("notesmith://user/{encoded}"),
            ] {
                let Ok(parsed) = parse_notesmith_url(&link) else {
                    continue; // refused even earlier
                };
                let route = shown(parsed.into());
                assert!(
                    route
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "/-_.~%?=&".contains(c)),
                    "{link}: {route}"
                );
                assert_eq!(hash_set_by(&PageMessage::Navigate(&route).script()), route);
            }
        }
    }

    #[test]
    fn routes_of_ordinary_links() {
        for (link, expected) in [
            (
                "notesmith://app/open/my%20work/A%20B/C%26D.md",
                "/vault/my%20work/note/A%20B/C%26D.md",
            ),
            ("notesmith://app/daily/work", "/vault/work/daily"),
            (
                "notesmith://app/search/work?q=a+b%23c",
                "/vault/work/search?q=a%20b%23c",
            ),
            (
                "notesmith://app/new/work?folder=In/box",
                "/vault/work/new?folder=In%2Fbox",
            ),
            (
                "notesmith://app/new/work?template=t&folder=f",
                "/vault/work/new?template=t&folder=f",
            ),
            (
                "notesmith://app/command/theme-toggle",
                "/command/theme-toggle",
            ),
            ("notesmith://user/standup?date=x", "/action/standup"),
        ] {
            assert_eq!(shown(action(link)), expected);
        }
    }

    #[test]
    fn a_link_needs_a_vault_that_exists() {
        for link in [
            "notesmith://app/open/work/A.md",
            "notesmith://app/daily/work",
            "notesmith://app/search/work?q=x",
            "notesmith://app/new/work",
            "notesmith://app/capture/work?text=x",
            "notesmith://app/task/work/A.md?line_hash=a&status=done",
        ] {
            assert_eq!(action(link).vault(), Some("work"), "{link}");
            assert!(action(link).check(&known(&["home", "work"])).is_some());
            for names in [&["home", "Work", "work "][..], &[]] {
                assert_eq!(action(link).check(&known(names)), None, "{link} {names:?}");
            }
        }
        for link in ["notesmith://app/command/x", "notesmith://user/x"] {
            assert!(action(link).check(&[]).is_some(), "{link}");
        }
    }

    #[test]
    fn a_vault_name_stays_one_segment_of_the_address() {
        let url = |base: &str, vault: &str| vault_api_url(base, vault, &["capture"]);
        assert_eq!(
            url("http://127.0.0.1:27183", "my work").unwrap().as_str(),
            "http://127.0.0.1:27183/api/v/my%20work/capture"
        );
        assert_eq!(
            url("https://notes.example/sub/", "work").unwrap().as_str(),
            "https://notes.example/sub/api/v/work/capture"
        );
        for vault in [
            "work/jobs/x/run?",
            "work/../../admin/shutdown#",
            "//other.example/",
            "http://other.example",
            "a\\..\\b",
            "%2e%2e/x",
        ] {
            let url = url("http://127.0.0.1:27183", vault).unwrap();
            let segments: Vec<_> = url.path_segments().unwrap().collect();
            assert_eq!(segments.len(), 4, "{url}");
            assert_eq!(
                (segments[0], segments[1], segments[3]),
                ("api", "v", "capture")
            );
            assert_eq!(url.host_str(), Some("127.0.0.1"));
            assert_eq!((url.query(), url.fragment()), (None, None), "{url}");
        }
        for vault in ["", ".", ".."] {
            assert_eq!(url("http://127.0.0.1:27183", vault), None, "{vault:?}");
        }
        assert_eq!(url("not an address", "work"), None);
    }

    /// A second place that builds scripts would bring back what [`PageMessage`] prevents.
    #[test]
    fn scripts_reach_a_page_in_one_place_only() {
        let mut calls = Vec::new();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with("deep_link.rs") {
                continue; // the names in this test
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for name in ["eval", "eval_with_callback", "initialization_script"] {
                let call = format!(".{name}(");
                for line in source.lines().filter(|line| line.contains(&call)) {
                    calls.push(line.trim().to_string());
                }
            }
        }
        assert_eq!(
            calls,
            ["if let Err(error) = window.eval(message.script()) {"]
        );
    }
}
