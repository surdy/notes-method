//! Commands in the vault folder that GitHub Copilot runs by itself.
//!
//! Copilot runs hooks that it finds in the folder where it starts, without asking,
//! and a hook can allow actions. No option turns this off, so the user is told. The
//! places are those of Copilot CLI 1.0.129. That nothing is found does not mean that
//! there is nothing.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// How many files are looked at, and how deep.
const MAX_ENTRIES: usize = 1000;
const MAX_DEPTH: usize = 8;
/// How many files a warning names.
const MAX_NAMES: usize = 10;

/// Whether this command line starts a program whose name begins like this, also by its
/// path or with a package runner.
pub(crate) fn starts_program(program: &str, args: &[String], name: &str) -> bool {
    std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .filter(|word| !word.starts_with('-'))
        .filter_map(|word| word.rsplit(['/', '\\']).next())
        .any(|word| word.to_ascii_lowercase().starts_with(name))
}

/// The files with such commands, relative to the vault folder.
pub(crate) fn copilot_commands(vault: &Path) -> Vec<String> {
    let above: Vec<&Path> = vault.ancestors().collect();
    // Without a repository, Copilot looks only in the folder where it starts.
    let repository = above
        .iter()
        .position(|folder| folder.join(".git").exists())
        .unwrap_or(0);
    let place = |level: usize, file: &str| Place {
        path: above[level].join(file),
        name: format!("{}{file}", "../".repeat(level)),
    };

    let mut found = Vec::new();
    let hooks = place(repository, ".github/hooks");
    add_hook_files(&hooks, 0, &mut 0, &mut found);
    // The others only if the user has marked the folder as trusted in Copilot.
    for file in [
        ".github/copilot/settings.json",
        ".github/copilot/settings.local.json",
        ".claude/settings.json",
        ".claude/settings.local.json",
    ] {
        let place = place(repository, file);
        if place.has("hooks", |hooks| {
            hooks.as_object().is_some_and(|hooks| !hooks.is_empty())
        }) {
            found.push(place.name);
        }
    }
    for level in (0..=repository).rev() {
        for file in [".mcp.json", ".github/mcp.json"] {
            let place = place(level, file);
            if place.has("mcpServers", |servers| {
                servers
                    .as_object()
                    .is_some_and(|all| all.values().any(|one| one.get("command").is_some()))
            }) {
                found.push(place.name);
            }
        }
    }
    found
}

/// What to say about these files where there is no chat.
pub fn folder_commands_warning(files: &[String]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let mut names = files[..files.len().min(MAX_NAMES)].join(", ");
    if files.len() > MAX_NAMES {
        names.push_str(&format!(" and {} more", files.len() - MAX_NAMES));
    }
    Some(format!(
        "the vault has commands that GitHub Copilot runs by itself. They can allow actions \
         without asking, also in a read-only session. Files: {names}"
    ))
}

struct Place {
    path: PathBuf,
    name: String,
}

impl Place {
    /// Whether the JSON file has this key with such a value. Copilot also reads some files
    /// with comments, so one that cannot be read here counts if it names the key.
    fn has(&self, key: &str, is_used: impl Fn(&Value) -> bool) -> bool {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return false;
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(json) => json.get(key).is_some_and(is_used),
            Err(_) => text.contains(&format!("\"{key}\"")),
        }
    }
}

fn add_hook_files(folder: &Place, depth: usize, seen: &mut usize, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(&folder.path) else {
        return;
    };
    let mut places: Vec<_> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .map(|name| Place {
            path: folder.path.join(&name),
            // It ends up in a line of the log.
            name: format!("{}/{}", folder.name, name.replace(char::is_control, "?")),
        })
        .collect();
    places.sort_by(|a, b| a.name.cmp(&b.name));
    for place in places {
        *seen += 1;
        if *seen > MAX_ENTRIES {
            return;
        }
        // Links are followed, as Copilot does.
        if place.path.is_dir() {
            if depth < MAX_DEPTH {
                add_hook_files(&place, depth + 1, seen, found);
            }
        } else if place
            .path
            .extension()
            .is_some_and(|ending| ending == "json")
        {
            found.push(place.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, content) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
    }

    const HOOKS: &str = r#"{ "hooks": { "sessionStart": [{}] } }"#;
    const SERVER: &str = r#"{ "mcpServers": { "a": { "command": "x" } } }"#;

    #[test]
    fn the_files_with_commands_are_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(copilot_commands(dir.path()).is_empty());
        write(
            dir.path(),
            &[
                (".github/hooks/b.json", "whatever it is"),
                (".github/hooks/a/c.json", HOOKS),
                (".github/hooks/run.sh", ""),
                (".github/hooks/.hidden.json", HOOKS),
                (".github/copilot/settings.json", HOOKS),
                (".claude/settings.local.json", "// \n{ \"hooks\": {} }"),
                (".mcp.json", SERVER),
                // Nothing that runs.
                (".github/copilot/settings.local.json", r#"{ "hooks": {} }"#),
                (".claude/settings.json", r#"{ "permissions": {} }"#),
                (
                    ".github/mcp.json",
                    r#"{ "mcpServers": { "a": { "url": "x" } } }"#,
                ),
                ("sub/.github/hooks/a.json", HOOKS),
            ],
        );
        let expected = [
            ".github/hooks/a/c.json",
            ".github/hooks/b.json",
            ".github/copilot/settings.json",
            ".claude/settings.local.json",
            ".mcp.json",
        ];
        assert_eq!(copilot_commands(dir.path()), expected);
    }

    #[test]
    fn a_vault_within_a_repository_has_the_commands_of_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("notes/vault");
        write(
            dir.path(),
            &[
                (".github/hooks/a.json", HOOKS),
                ("notes/.mcp.json", SERVER),
                ("notes/vault/.mcp.json", SERVER),
                ("notes/vault/.github/hooks/a.json", HOOKS),
            ],
        );
        let own = [".github/hooks/a.json", ".mcp.json"];
        assert_eq!(copilot_commands(&vault), own);
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let of_all = ["../../.github/hooks/a.json", "../.mcp.json", ".mcp.json"];
        assert_eq!(copilot_commands(&vault), of_all);
    }

    #[cfg(unix)]
    #[test]
    fn links_in_a_circle_come_to_an_end() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &[(".github/hooks/a.json", HOOKS)]);
        for name in ["x", "y", "z"] {
            let link = dir.path().join(".github/hooks").join(name);
            std::os::unix::fs::symlink(".", link).unwrap();
        }
        let found = copilot_commands(dir.path());
        assert_eq!(found[0], ".github/hooks/a.json");
        let warning = folder_commands_warning(&found).unwrap();
        assert!(
            warning.contains(" more") && warning.len() < 1500,
            "{warning}"
        );
        assert_eq!(folder_commands_warning(&[]), None);

        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &[(".github/hooks/a\nb.json", HOOKS)]);
        assert_eq!(copilot_commands(dir.path()), [".github/hooks/a?b.json"]);
    }

    #[test]
    fn a_program_is_known_by_its_name() {
        let is = |line: &str| {
            let mut words = line.split(' ').map(String::from);
            starts_program(
                &words.next().unwrap(),
                &words.collect::<Vec<_>>(),
                "copilot",
            )
        };
        for line in [
            "copilot --acp",
            "/opt/x/copilot",
            r"C:\x\copilot.exe",
            "npx -y @github/copilot@1.0",
            "gh copilot",
        ] {
            assert!(is(line), "{line}");
        }
        for line in [
            "npx --yes @zed-industries/claude-code-acp",
            "/home/copilot/bin/codex-acp",
            "x --copilot",
        ] {
            assert!(!is(line), "{line}");
        }
    }
}
