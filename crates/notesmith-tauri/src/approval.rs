//! Questions that a page cannot answer.
//!
//! Anything the app stores and later runs goes through here. The question is a dialog of the
//! system, because a page could draw one of its own, or click it.

use notesmith_config::{AgentsConfig, McpConfig, McpServerEntry};

/// More than this does not fit on a screen, and the user could not see what is asked.
const MAX_CHARS: usize = 1500;
const MAX_LINES: usize = 30;

static ASKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Ask the user to allow `changes`. Without any there is nothing to ask.
pub async fn ask(app: &tauri::AppHandle, changes: Vec<String>) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let text = question(&changes)?;
    let Ok(_asking) = ASKING.try_lock() else {
        return Err("Not saved: answer the open question first.".to_string());
    };
    let allowed = crate::on_dialog_thread(app, move || {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Notesmith")
            .set_description(text)
            .set_buttons(buttons())
            .show()
    })
    .await?;
    if is_allowed(&allowed) {
        Ok(())
    } else {
        Err("Not saved, because it was not allowed.".to_string())
    }
}

const ALLOW: &str = "Allow";

/// The first button is the one that Return and Space press. A page chooses when the question
/// comes, and that can be in the middle of typing, so the first button must not allow anything.
/// Windows shows its own labels whatever they are here, so there the order has to stay.
fn buttons() -> rfd::MessageButtons {
    if cfg!(windows) {
        rfd::MessageButtons::OkCancel
    } else {
        rfd::MessageButtons::OkCancelCustom("Cancel".to_string(), ALLOW.to_string())
    }
}

/// Closing the question is `Cancel` on every system.
fn is_allowed(answer: &rfd::MessageDialogResult) -> bool {
    match answer {
        rfd::MessageDialogResult::Custom(button) => button == ALLOW,
        rfd::MessageDialogResult::Ok => cfg!(windows),
        _ => false,
    }
}

fn question(changes: &[String]) -> Result<String, String> {
    let list = changes.join("\n\n");
    if list.chars().count() > MAX_CHARS || list.lines().count() > MAX_LINES {
        return Err(
            "Not saved: this is too long to be shown in a question. Change fewer entries at a time, or edit config.toml."
                .to_string(),
        );
    }
    Ok(format!(
        "Allow Notesmith to use this from now on?\n\n{list}\n\nAllow it only if you just set this up yourself."
    ))
}

/// The programs in `new` that could not run with `old`.
pub fn new_agent_programs(old: &AgentsConfig, new: &AgentsConfig) -> Vec<String> {
    let mut changes = Vec::new();
    for (id, entry) in &new.entries {
        let Some(command) = entry.command.as_deref().filter(|c| !c.is_empty()) else {
            continue; // what the app knows itself
        };
        let known = old.entries.get(id).is_some_and(|before| {
            (&before.command, &before.args, &before.env)
                == (&entry.command, &entry.args, &entry.env)
                && (before.enabled || !entry.enabled)
        });
        if !known {
            changes.push(program(
                &format!("Agent {}", quoted(id)),
                command,
                &entry.args,
                &entry.env,
            ));
        }
    }
    changes
}

/// The programs and addresses in `new` that agents could not use with `old`.
pub fn new_mcp_servers(old: &McpConfig, new: &McpConfig) -> Vec<String> {
    new.servers
        .iter()
        .filter(|entry| {
            !old.servers.iter().any(|before| {
                McpServerEntry {
                    enabled: true,
                    display_name: None,
                    ..before.clone()
                } == McpServerEntry {
                    enabled: true,
                    display_name: None,
                    ..(*entry).clone()
                } && (before.enabled || !entry.enabled)
            })
        })
        .filter_map(mcp_server)
        .collect()
}

/// The vault of a saved server that agents get besides the open one.
pub fn companion_server(url: &str, vault: Option<&str>) -> String {
    let vault = quoted(vault.unwrap_or_default());
    format!(
        "Agents use the vault {vault} of the server at the address\n{}",
        quoted(url)
    )
}

fn mcp_server(entry: &McpServerEntry) -> Option<String> {
    let name = format!("MCP server {}", quoted(&entry.id));
    let mut parts = Vec::new();
    if let Some(command) = entry.command.as_deref().filter(|c| !c.is_empty()) {
        parts.push(program(&name, command, &entry.args, &entry.env));
    }
    if let Some(url) = entry.url.as_deref().filter(|url| !url.is_empty()) {
        let mut text = format!("{name} at the address\n{}", quoted(url));
        if !entry.headers.is_empty() {
            let names: Vec<_> = entry.headers.keys().map(|name| quoted(name)).collect();
            text.push_str(&format!("\nwith the headers {}", names.join(", ")));
        }
        parts.push(text);
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn program<'a>(
    name: &str,
    command: &str,
    args: &[String],
    env: impl IntoIterator<Item = (&'a String, &'a String)>,
) -> String {
    let mut text = format!("{name} runs the program\n{}", quoted(command));
    for arg in args {
        text.push(' ');
        text.push_str(&quoted(arg));
    }
    let env: Vec<_> = env
        .into_iter()
        .map(|(key, value)| format!("{}={}", quoted(key), quoted(value)))
        .collect();
    if !env.is_empty() {
        text.push_str(&format!("\nwith {}", env.join(" ")));
    }
    text
}

/// With quotes, and with characters that are invisible or turn the text around written out.
fn quoted(text: &str) -> String {
    format!("{text:?}")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use notesmith_config::AgentEntry;

    use super::*;

    fn agents(command: &str, change: impl FnOnce(&mut AgentEntry)) -> AgentsConfig {
        let mut entry = AgentEntry {
            command: Some(command.to_string()),
            args: vec!["--acp".to_string()],
            env: BTreeMap::from([("KEY".to_string(), "value".to_string())]),
            display_name: None,
            enabled: true,
        };
        change(&mut entry);
        AgentsConfig {
            debug: false,
            entries: BTreeMap::from([("mine".to_string(), entry)]),
        }
    }

    #[test]
    fn every_change_of_what_an_agent_runs_is_asked() {
        let old = agents("tool", |_| {});
        assert_eq!(
            new_agent_programs(&AgentsConfig::default(), &old),
            ["Agent \"mine\" runs the program\n\"tool\" \"--acp\"\nwith \"KEY\"=\"value\""]
        );
        for new in [
            agents("other", |_| {}),
            agents("tool", |entry| entry.args.push("x".to_string())),
            agents("tool", |entry| entry.env.clear()),
        ] {
            assert_eq!(new_agent_programs(&old, &new).len(), 1, "{new:?}");
        }
        let disabled = agents("tool", |entry| entry.enabled = false);
        assert_eq!(new_agent_programs(&disabled, &old).len(), 1);

        for new in [
            agents("tool", |entry| entry.display_name = Some("x".to_string())),
            agents("", |entry| entry.args.clear()),
            AgentsConfig::default(),
            disabled,
        ] {
            assert_eq!(new_agent_programs(&old, &new), [""; 0], "{new:?}");
        }
    }

    #[test]
    fn every_change_of_an_mcp_server_is_asked() {
        let config = |change: fn(&mut McpServerEntry)| {
            let mut entry = McpServerEntry {
                id: "tools".to_string(),
                url: Some("https://tools.example/mcp".to_string()),
                headers: BTreeMap::from([("Authorization".to_string(), "secret".to_string())]),
                enabled: true,
                ..Default::default()
            };
            change(&mut entry);
            McpConfig {
                servers: vec![entry],
                ..Default::default()
            }
        };
        let old = config(|_| {});
        let first = new_mcp_servers(&McpConfig::default(), &old);
        assert_eq!(
            first,
            [
                "MCP server \"tools\" at the address\n\"https://tools.example/mcp\"\nwith the headers \"Authorization\""
            ]
        );
        for new in [
            config(|entry| entry.id = "other".to_string()),
            config(|entry| entry.url = Some("https://site.example/".to_string())),
            config(|entry| entry.command = Some("tool".to_string())),
            config(|entry| {
                entry
                    .headers
                    .insert("Authorization".to_string(), "x".to_string());
            }),
        ] {
            assert_eq!(new_mcp_servers(&old, &new).len(), 1, "{new:?}");
        }
        let disabled = config(|entry| entry.enabled = false);
        assert_eq!(new_mcp_servers(&disabled, &old).len(), 1);
        for new in [
            config(|_| {}),
            config(|entry| entry.display_name = Some("x".to_string())),
            disabled,
            McpConfig::default(),
        ] {
            assert_eq!(new_mcp_servers(&old, &new), [""; 0], "{new:?}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn only_the_second_button_allows() {
        let rfd::MessageButtons::OkCancelCustom(first, second) = buttons() else {
            panic!("other buttons");
        };
        let answer = |button| is_allowed(&rfd::MessageDialogResult::Custom(button));
        assert!(!answer(first));
        assert!(answer(second));
        assert!(!is_allowed(&rfd::MessageDialogResult::Cancel));
        assert!(!is_allowed(&rfd::MessageDialogResult::Ok));
    }

    #[test]
    fn the_question_hides_nothing() {
        let sneaky = agents("tool", |entry| {
            entry.args = vec!["a\nb".to_string(), "\u{202e}x\u{200b}".to_string()];
            entry.env.clear();
        });
        let changes = new_agent_programs(&AgentsConfig::default(), &sneaky);
        let text = question(&changes).unwrap();
        assert!(
            text.contains(r#""tool" "a\nb" "\u{202e}x\u{200b}""#),
            "{text}"
        );

        let long = agents("tool", |entry| entry.args = vec![" ".repeat(MAX_CHARS)]);
        assert!(question(&new_agent_programs(&AgentsConfig::default(), &long)).is_err());
        assert!(question(&vec!["x".to_string(); MAX_LINES]).is_err());
    }
}
