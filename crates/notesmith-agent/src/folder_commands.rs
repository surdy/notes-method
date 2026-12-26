//! Commands in the vault folder that GitHub Copilot runs by itself.
//!
//! Copilot runs hooks that it finds in the folder where it starts, without asking,
//! and a hook can allow actions. No option turns this off, so the user is told. The
//! places are those of Copilot CLI 1.0.129. That nothing is found does not mean that
//! there is nothing.

use std::collections::{HashSet, VecDeque};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::vault_files::open_normal_file;

/// How many files and folders are looked at among the hooks, and how deep.
const MAX_ENTRIES: usize = 1000;
const MAX_DEPTH: usize = 8;
/// How large a file with settings may be.
const MAX_BYTES: u64 = 1024 * 1024;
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

/// What was found of such commands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderCommands {
    /// The files with them, relative to the vault folder.
    pub files: Vec<String>,
    /// Whether Notesmith could not look at everything, so that there can be more.
    pub is_incomplete: bool,
}

impl FolderCommands {
    /// What to say about them where there is no chat.
    pub fn warning(&self) -> Option<String> {
        const DANGER: &str = "They can allow actions without asking, also in a read-only session.";
        if self.files.is_empty() {
            return self.is_incomplete.then(|| {
                format!(
                    "Notesmith could not look at everything in the vault that GitHub Copilot \
                     runs by itself. There can be such commands. {DANGER}"
                )
            });
        }
        let mut names = self.files[..self.files.len().min(MAX_NAMES)].join(", ");
        if self.files.len() > MAX_NAMES {
            names.push_str(&format!(" and {} more", self.files.len() - MAX_NAMES));
        }
        let rest = if self.is_incomplete {
            ". Notesmith could not look at everything, so there can be others"
        } else {
            ""
        };
        Some(format!(
            "the vault has commands that GitHub Copilot runs by itself. {DANGER} \
             Files: {names}{rest}"
        ))
    }

    /// Take over the result of a look, where one that failed is not the same as "nothing".
    fn note(&mut self, result: io::Result<bool>, name: String) {
        match result {
            Ok(true) => self.files.push(name),
            Ok(false) => {}
            Err(error) => self.is_incomplete |= !is_absent(&error),
        }
    }
}

fn is_absent(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Look for such commands. The path of the vault is the one that the agent gets, without links,
/// as Copilot goes up from there.
pub(crate) fn copilot_commands(vault: &Path) -> FolderCommands {
    let mut found = FolderCommands::default();
    let above: Vec<&Path> = vault.ancestors().collect();
    // Without a repository, Copilot looks only in the folder where it starts.
    let repository = above.iter().position(|folder| {
        let has_git = folder.join(".git").try_exists();
        found.is_incomplete |= has_git.is_err();
        has_git.unwrap_or(false)
    });
    let repository = repository.unwrap_or(0);
    let place = |level: usize, file: &str| Place {
        path: above[level].join(file),
        name: format!("{}{file}", "../".repeat(level)),
    };

    add_hook_files(place(repository, ".github/hooks"), &mut found);
    // The others only if the user has marked the folder as trusted in Copilot.
    for file in [
        ".github/copilot/settings.json",
        ".github/copilot/settings.local.json",
        ".claude/settings.json",
        ".claude/settings.local.json",
    ] {
        let place = place(repository, file);
        let has_hooks = place.has("hooks", |hooks| {
            hooks.as_object().is_some_and(|hooks| !hooks.is_empty())
        });
        found.note(has_hooks, place.name);
    }
    for level in (0..=repository).rev() {
        for file in [".mcp.json", ".github/mcp.json"] {
            let place = place(level, file);
            let has_program = place.has("mcpServers", |servers| {
                servers
                    .as_object()
                    .is_some_and(|all| all.values().any(|one| one.get("command").is_some()))
            });
            found.note(has_program, place.name);
        }
    }
    found
}

struct Place {
    path: PathBuf,
    name: String,
}

impl Place {
    /// Whether the JSON file has this key with such a value. Copilot also reads some files
    /// with comments, so one that cannot be read here counts if it names the key.
    fn has(&self, key: &str, is_used: impl Fn(&Value) -> bool) -> io::Result<bool> {
        let mut bytes = Vec::new();
        let file = open_normal_file(&self.path)?;
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::other("it is too large"));
        }
        let text = String::from_utf8_lossy(&bytes);
        Ok(match serde_json::from_str::<Value>(&text) {
            Ok(json) => json.get(key).is_some_and(is_used),
            Err(_) => text.contains(&format!("\"{key}\"")),
        })
    }
}

/// The folders above come first, as the search can end before all is seen.
fn add_hook_files(hooks: Place, found: &mut FolderCommands) {
    let mut left = MAX_ENTRIES;
    let mut seen = HashSet::new();
    let mut folders = VecDeque::from([(hooks, 0)]);
    let mut files = Vec::new();
    while let Some((folder, depth)) = folders.pop_front() {
        // Links are followed, as Copilot does, but not in a circle.
        let entries = folder.path.canonicalize().and_then(|real| {
            let is_new = seen.insert(real);
            is_new.then(|| std::fs::read_dir(&folder.path)).transpose()
        });
        let entries = match entries {
            Ok(entries) => entries.into_iter().flatten(),
            Err(error) => {
                found.is_incomplete |= !is_absent(&error);
                continue;
            }
        };
        for entry in entries {
            if left == 0 {
                found.is_incomplete = true;
                break;
            }
            left -= 1;
            let Ok(entry) = entry else {
                found.is_incomplete = true;
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let place = Place {
                path: entry.path(),
                // It ends up in a line of the log.
                name: format!("{}/{}", folder.name, name.replace(char::is_control, "?")),
            };
            if place.path.is_dir() {
                if depth < MAX_DEPTH {
                    folders.push_back((place, depth + 1));
                } else {
                    found.is_incomplete = true;
                }
            } else if place.path.extension().is_some_and(|end| end == "json") {
                files.push(place.name);
            }
        }
    }
    files.sort();
    found.files.append(&mut files);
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

    /// These files, and nothing else.
    fn all(files: &[&str]) -> FolderCommands {
        FolderCommands {
            files: files.iter().map(|file| file.to_string()).collect(),
            is_incomplete: false,
        }
    }

    const HOOKS: &str = r#"{ "hooks": { "sessionStart": [{}] } }"#;
    const SERVER: &str = r#"{ "mcpServers": { "a": { "command": "x" } } }"#;

    #[test]
    fn the_files_with_commands_are_found() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(copilot_commands(dir.path()), FolderCommands::default());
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
        assert_eq!(copilot_commands(dir.path()), all(&expected));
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
        assert_eq!(copilot_commands(&vault), all(&own));
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let of_all = ["../../.github/hooks/a.json", "../.mcp.json", ".mcp.json"];
        assert_eq!(copilot_commands(&vault), all(&of_all));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_but_not_in_a_circle() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[(".github/hooks/a\nb.json", HOOKS), ("other/c.json", HOOKS)],
        );
        let hooks = dir.path().join(".github/hooks");
        for name in ["x", "y", "z"] {
            symlink(".", hooks.join(name)).unwrap();
        }
        symlink("../../other", hooks.join("linked")).unwrap();
        let expected = [".github/hooks/a?b.json", ".github/hooks/linked/c.json"];
        assert_eq!(copilot_commands(dir.path()), all(&expected));
    }

    #[test]
    fn a_search_that_is_cut_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = dir.path().join(".github/hooks");
        std::fs::create_dir_all(hooks.join("a-decoys")).unwrap();
        // With the folder that they are in.
        for i in 0..999 {
            std::fs::write(hooks.join("a-decoys").join(i.to_string()), "").unwrap();
        }
        assert_eq!(copilot_commands(dir.path()), all(&[]));
        // What is right in the folder is seen first.
        std::fs::write(hooks.join("hook.json"), HOOKS).unwrap();
        let cut = FolderCommands {
            is_incomplete: true,
            ..all(&[".github/hooks/hook.json"])
        };
        assert_eq!(copilot_commands(dir.path()), cut);
        // Here it is not.
        std::fs::create_dir(hooks.join("z")).unwrap();
        std::fs::rename(hooks.join("hook.json"), hooks.join("z/hook.json")).unwrap();
        for i in 0..1000 {
            std::fs::write(hooks.join(i.to_string()), "").unwrap();
        }
        assert!(copilot_commands(dir.path()).is_incomplete);
    }

    #[test]
    fn folders_that_are_too_deep_are_not_passed_over_in_silence() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = |depth: usize| format!(".github/hooks/{}", "x/".repeat(depth));
        write(dir.path(), &[(&(hooks(8) + "a.json"), HOOKS)]);
        assert_eq!(copilot_commands(dir.path()), all(&[&(hooks(8) + "a.json")]));
        std::fs::create_dir(dir.path().join(hooks(9))).unwrap();
        assert!(copilot_commands(dir.path()).is_incomplete);
    }

    #[test]
    fn a_file_that_cannot_be_looked_at_is_not_the_same_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let mut large = format!("{HOOKS}{}", " ".repeat(1024 * 1024 - HOOKS.len()));
        write(dir.path(), &[(".claude/settings.json", &large)]);
        assert_eq!(
            copilot_commands(dir.path()),
            all(&[".claude/settings.json"])
        );
        large.push(' ');
        write(dir.path(), &[(".claude/settings.json", &large)]);
        let cut = FolderCommands {
            is_incomplete: true,
            ..all(&[])
        };
        assert_eq!(copilot_commands(dir.path()), cut);
    }

    #[cfg(unix)]
    #[test]
    fn a_named_pipe_does_not_hold_up_the_search() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &[(".mcp.json", SERVER)]);
        std::fs::create_dir_all(dir.path().join(".github/copilot")).unwrap();
        crate::vault_files::make_pipe(&dir.path().join(".github/copilot/settings.json"));
        let expected = FolderCommands {
            is_incomplete: true,
            ..all(&[".mcp.json"])
        };
        assert_eq!(copilot_commands(dir.path()), expected);
    }

    #[test]
    fn the_warning_names_the_files_and_what_is_not_known() {
        let mut found = all(&[]);
        assert_eq!(found.warning(), None);
        found.is_incomplete = true;
        let nothing = found.warning().unwrap();
        assert!(
            nothing.contains("could not look at everything"),
            "{nothing}"
        );
        assert!(!nothing.contains("Files"), "{nothing}");
        found.files = (0..12).map(|i| format!("{i}.json")).collect();
        let warning = found.warning().unwrap();
        assert!(warning.contains("9.json and 2 more. Notesmith could not look at everything"));
        found.is_incomplete = false;
        assert!(found.warning().unwrap().ends_with("9.json and 2 more"));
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
