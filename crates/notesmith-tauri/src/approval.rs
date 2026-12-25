//! Questions that a page cannot answer.
//!
//! Anything the app stores and later runs goes through here. The question is a dialog of the
//! system, because a page could draw one of its own, or click it.

use notesmith_config::{AgentsConfig, McpConfig, McpServerEntry};

use crate::dialog::{self, quoted};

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
    if crate::on_dialog_thread(app, move || dialog::allows(&text)).await? {
        Ok(())
    } else {
        Err("Not saved, because it was not allowed.".to_string())
    }
}

fn question(changes: &[String]) -> Result<String, String> {
    let list = dialog::fit(&changes.join("\n\n")).ok_or(
        "Not saved: this is too long to be shown in a question. Change fewer entries at a time, or edit config.toml.",
    )?;
    Ok(format!(
        "Allow Notesmith to use this from now on?\n\n{list}\n\nAllow it only if you just set this up yourself."
    ))
}

/// What agents in `new` run that they could not run with `old`.
///
/// Arguments and environment without a program count too: the app does not use them now, but they
/// would be in the file without anybody having seen them.
pub fn new_agent_programs(old: &AgentsConfig, new: &AgentsConfig) -> Vec<String> {
    let mut changes = Vec::new();
    for (id, entry) in &new.entries {
        let known = old.entries.get(id).is_some_and(|before| {
            (&before.command, &before.args, &before.env)
                == (&entry.command, &entry.args, &entry.env)
                && (before.enabled || !entry.enabled)
        });
        if !known {
            let name = format!("Agent {}", quoted(id));
            changes.extend(program(
                &name,
                entry.command.as_deref(),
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

/// A server that is not in the list yet.
pub fn new_server(name: &str, url: &str) -> String {
    format!(
        "New server {} at the address\n{}",
        quoted(name),
        quoted(url)
    )
}

/// Another address for a server in the list.
pub fn moved_server(name: &str, old_url: &str, new_url: &str) -> String {
    format!(
        "Server {} moves from the address\n{}\nto\n{}",
        quoted(name),
        quoted(old_url),
        quoted(new_url)
    )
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
    let mut parts = Vec::from_iter(program(
        &name,
        entry.command.as_deref(),
        &entry.args,
        &entry.env,
    ));
    if let Some(url) = entry.url.as_deref().filter(|url| !url.is_empty()) {
        parts.push(format!("{name} at the address\n{}", quoted(url)));
    }
    if !entry.headers.is_empty() {
        let names: Vec<_> = entry.headers.keys().map(|name| quoted(name)).collect();
        parts.push(format!("{name} with the headers\n{}", names.join(" ")));
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// `None` if there is neither a program nor anything for one.
fn program<'a>(
    name: &str,
    command: Option<&str>,
    args: &[String],
    env: impl IntoIterator<Item = (&'a String, &'a String)>,
) -> Option<String> {
    let command = command.filter(|command| !command.is_empty());
    let words: Vec<_> = command
        .into_iter()
        .chain(args.iter().map(String::as_str))
        .map(quoted)
        .collect();
    let env: Vec<_> = env
        .into_iter()
        .map(|(key, value)| format!("{}={}", quoted(key), quoted(value)))
        .collect();
    let mut parts = Vec::new();
    if !words.is_empty() {
        let what = if command.is_some() {
            "runs the program"
        } else {
            "has no program, but the arguments"
        };
        parts.push(format!("{name} {what}\n{}", words.join(" ")));
    }
    if !env.is_empty() {
        parts.push(format!("{name} has the environment\n{}", env.join(" ")));
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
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
            [
                "Agent \"mine\" runs the program\n\"tool\" \"--acp\"\nAgent \"mine\" has the environment\n\"KEY\"=\"value\""
            ]
        );
        for new in [
            agents("other", |_| {}),
            agents("tool", |entry| entry.args.push("x".to_string())),
            agents("tool", |entry| entry.env.clear()),
            agents("", |_| {}),
            agents("", |entry| entry.args.clear()),
            agents("", |entry| entry.env.clear()),
        ] {
            assert_eq!(new_agent_programs(&old, &new).len(), 1, "{new:?}");
        }
        let disabled = agents("tool", |entry| entry.enabled = false);
        assert_eq!(new_agent_programs(&disabled, &old).len(), 1);

        for new in [
            agents("tool", |entry| entry.display_name = Some("x".to_string())),
            agents("", |entry| {
                entry.args.clear();
                entry.env.clear();
            }),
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
                "MCP server \"tools\" at the address\n\"https://tools.example/mcp\"\nMCP server \"tools\" with the headers\n\"Authorization\""
            ]
        );
        for new in [
            config(|entry| entry.id = "other".to_string()),
            config(|entry| entry.url = Some("https://site.example/".to_string())),
            config(|entry| entry.command = Some("tool".to_string())),
            config(|entry| entry.args.push("x".to_string())),
            config(|entry| {
                entry.env.insert("KEY".to_string(), "x".to_string());
            }),
            config(|entry| entry.url = None),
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

    #[test]
    fn the_question_has_everything_or_is_not_asked() {
        let asked = |args: Vec<String>| {
            let new = agents("tool", |entry| entry.args = args);
            question(&new_agent_programs(&AgentsConfig::default(), &new))
        };
        let text = asked(vec!["a\nb".to_string(), "\u{202e}x\u{200b}".to_string()]).unwrap();
        assert!(
            text.contains(r#""tool" "a\nb" "\u{202e}x\u{200b}""#),
            "{text}"
        );

        let long = asked(vec![format!("{}end", "x".repeat(600))]).unwrap();
        assert!(
            long.replace("\u{21a9}\n", "").contains("xxxend\""),
            "{long}"
        );
        for args in [
            vec![" ".repeat(1500)],
            vec!["x".repeat(3000)],
            vec!["\n".repeat(1000)],
            vec!["an argument of a few words".to_string(); 100],
        ] {
            assert!(asked(args).unwrap_err().starts_with("Not saved"));
        }
    }
}
