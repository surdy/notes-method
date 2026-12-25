//! The instructions for Claude Code that lie in the vault folder.
//!
//! In a read-only session Claude Code is told to leave out the settings of the
//! folder, as these can allow actions (see `AcpSession::session_meta`). It then
//! leaves out `CLAUDE.md` too, so Notesmith passes that text itself.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use notesmith_core::is_reserved_folder;

/// What Claude Code reads in the folder where it runs. It also reads
/// `.claude/rules/`, files in the folders above, and those in a folder below when
/// it works there. Notesmith leaves these out.
const FILES: [&str; 3] = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"];

/// Together, imports included.
const MAX_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 50;
/// How far imports are followed, as in Claude Code.
const MAX_IMPORT_DEPTH: usize = 5;

/// The text of the files in the vault folder, or `None` if there is none.
pub(crate) fn vault_instructions(vault: &Path) -> Option<String> {
    let mut reader = Instructions {
        vault: vault.canonicalize().ok()?,
        seen: HashSet::new(),
        left: MAX_BYTES,
        is_cut: false,
        text: String::new(),
    };
    for file in FILES {
        reader.add(&vault.join(file), 0);
    }
    if reader.text.is_empty() {
        return None;
    }
    let mut text = format!(
        "Instructions for you from files in the vault folder:\n{}",
        reader.text
    );
    if reader.is_cut {
        text.push_str("\n\n[The rest is left out, as there is too much.]");
    }
    Some(text)
}

struct Instructions {
    /// Without links.
    vault: PathBuf,
    /// Also ends imports that go in a circle.
    seen: HashSet<PathBuf>,
    left: usize,
    /// Whether something was left out for the limits.
    is_cut: bool,
    text: String,
}

impl Instructions {
    /// Add the file and what it imports. Returns whether there is such a file.
    fn add(&mut self, path: &Path, depth: usize) -> bool {
        // Links are followed only within the vault, and not to the settings folders.
        let Ok(file) = path.canonicalize() else {
            return false;
        };
        let Ok(inside) = file.strip_prefix(&self.vault) else {
            return false;
        };
        let is_reserved = inside
            .components()
            .any(|name| is_reserved_folder(&name.as_os_str().to_string_lossy()));
        if is_reserved || !file.is_file() {
            return false;
        }
        if self.seen.contains(&file) {
            return true;
        }
        if self.left == 0 || self.seen.len() >= MAX_FILES {
            self.is_cut = true;
            return true;
        }
        let Some(content) = read_text(&file, self.left) else {
            return false;
        };
        let name = inside.to_string_lossy().replace('\\', "/");
        self.left -= content.len();
        self.is_cut |= self.left == 0;
        if content.trim().is_empty() {
            return true;
        }
        self.text.push_str(&format!(
            "\nContents of {name}:\n\n{}\n",
            content.trim_end()
        ));
        self.seen.insert(file.clone());
        let folder = file.parent().unwrap_or(&self.vault).to_path_buf();
        if depth < MAX_IMPORT_DEPTH {
            for import in imports(&content) {
                // `@notes.md.` at the end of a sentence means `notes.md`.
                let shorter = import.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"']);
                let _ = self.add(&folder.join(&import), depth + 1)
                    || self.add(&folder.join(shorter), depth + 1);
            }
        }
        true
    }
}

/// At most `limit` bytes of a text file, or `None` if it is none. Exactly `limit`
/// bytes if there are more: cut within a character, the rest is filled with spaces.
fn read_text(file: &Path, limit: usize) -> Option<String> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(file).ok()?;
    file.take(limit as u64).read_to_end(&mut bytes).ok()?;
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        // The end of a file that is cut, and not a file that is no text.
        Err(error) if error.utf8_error().error_len().is_none() => {
            let valid = error.utf8_error().valid_up_to();
            let mut bytes = error.into_bytes();
            let rest = bytes.len() - valid;
            bytes.truncate(valid);
            bytes.extend(std::iter::repeat_n(b' ', rest));
            String::from_utf8(bytes).ok()
        }
        Err(_) => None,
    }
}

/// The paths that are imported with `@path`, except in code.
fn imports(content: &str) -> Vec<String> {
    let mut imports = Vec::new();
    // The character and the length of the fence of the code block around the line.
    let mut fence: Option<(char, usize)> = None;
    for line in content.lines() {
        let start = line.trim_start();
        let mark = start.chars().next().unwrap_or_default();
        let length = start.chars().take_while(|c| *c == mark).count();
        let is_fence = matches!(mark, '`' | '~') && length >= 3;
        if let Some((open, open_length)) = fence {
            let is_end = start[length * mark.len_utf8()..].trim().is_empty();
            if is_fence && mark == open && length >= open_length && is_end {
                fence = None;
            }
            continue;
        }
        if is_fence && !(mark == '`' && start[length..].contains('`')) {
            fence = Some((mark, length));
            continue;
        }
        let line = without_code(line);
        let mut previous = ' ';
        for (at, c) in line.char_indices() {
            if c == '@' && previous.is_whitespace() {
                imports.extend(import_at(&line[at + 1..]));
            }
            previous = c;
        }
    }
    imports
}

/// The path at the start of the text. Spaces in it are written as `\ `.
fn import_at(text: &str) -> Option<String> {
    let mut path = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&' ') => {
                path.push(' ');
                chars.next();
            }
            c if c.is_whitespace() => break,
            c => path.push(c),
        }
    }
    // A part of the file, which Claude Code ignores as well.
    let path = path.split('#').next().unwrap_or_default();
    (!path.is_empty()).then(|| path.to_string())
}

/// The line with spaces in place of `code`.
fn without_code(line: &str) -> String {
    let mut text = String::new();
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        let after = &rest[ticks..];
        let mut from = 0;
        let end = loop {
            let Some(at) = after[from..].find('`').map(|at| at + from) else {
                break None;
            };
            let length = after[at..].len() - after[at..].trim_start_matches('`').len();
            if length == ticks {
                break Some(at + length);
            }
            from = at + length;
        };
        // Without an end, the ticks are ordinary characters.
        text.push_str(if end.is_some() { " " } else { &rest[..ticks] });
        rest = &after[end.unwrap_or(0)..];
    }
    text + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        dir
    }

    #[test]
    fn the_files_of_the_folder_are_passed_with_what_they_import() {
        let dir = vault(&[
            ("CLAUDE.md", "First. See @AGENTS.md and @docs/more.md.\n"),
            (".claude/CLAUDE.md", "Second. @../AGENTS.md\n"),
            ("CLAUDE.local.md", "Third."),
            ("AGENTS.md", "Shared.\n"),
            // From its own folder, and back.
            ("docs/more.md", "More: @deep.md#part @../CLAUDE.md"),
            ("docs/deep.md", "Deep."),
            ("docs/with space.md", "Never asked for."),
            (".claude/rules/r.md", "A rule."),
            ("sub/CLAUDE.md", "Nested."),
        ]);
        let text = vault_instructions(dir.path()).unwrap();
        for once in ["First.", "Second.", "Third.", "Shared.", "More:", "Deep."] {
            assert_eq!(text.matches(once).count(), 1, "{once}\n{text}");
        }
        assert!(text.contains("Contents of docs/more.md:"));
        for not in ["Never", "A rule", "Nested", "left out"] {
            assert!(!text.contains(not), "{not}\n{text}");
        }
        assert_eq!(vault_instructions(vault(&[]).path()), None);
        assert_eq!(
            vault_instructions(vault(&[("CLAUDE.md", " \n")]).path()),
            None
        );
        assert_eq!(vault_instructions(Path::new("/does/not/exist")), None);
    }

    #[test]
    fn imports_are_paths_outside_of_code() {
        let text = "@a.md x@mail.example @ b\n`@c.md` ``@d ` @d2`` @e.md `@f.md\n\
                    ```\n@g.md\n~~~\n````\n  ~~~~ x\n@h.md\n```\n~~~\n~~~~~\n\
                    - @i\\ j.md @k.md#part\n``` @l ```\n";
        assert_eq!(imports(text), ["a.md", "e.md", "i j.md", "k.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn nothing_outside_of_the_vault_is_passed() {
        use std::os::unix::fs::symlink;

        let outside = vault(&[("secret.md", "outside")]);
        let secret = outside.path().join("secret.md");
        let up = format!(
            "../{}/secret.md",
            outside.path().file_name().unwrap().to_str().unwrap()
        );
        let imports = format!(
            "Here. @{} @{up} @link.md @folder/secret.md @.git/config @git @inside.md",
            secret.display()
        );
        let dir = vault(&[
            ("CLAUDE.md", &imports),
            (".git/config", "settings"),
            ("real.md", "Linked."),
        ]);
        let root = dir.path();
        symlink(&secret, root.join("link.md")).unwrap();
        symlink(outside.path(), root.join("folder")).unwrap();
        symlink(".git/config", root.join("git")).unwrap();
        symlink("real.md", root.join("inside.md")).unwrap();
        symlink(&secret, root.join("CLAUDE.local.md")).unwrap();
        let text = vault_instructions(root).unwrap();
        assert!(text.contains("Linked."), "{text}");
        assert!(
            !text.contains("Contents of .git") && !text.contains("settings"),
            "{text}"
        );
        assert_eq!(text.matches("outside").count(), 0, "{text}");
        std::fs::remove_file(root.join("CLAUDE.md")).unwrap();
        assert_eq!(vault_instructions(root), None);
    }

    #[test]
    fn there_is_a_limit() {
        // Cut within a character.
        let long = format!("x{}", "ä".repeat(MAX_BYTES));
        let dir = vault(&[("CLAUDE.md", &long), ("CLAUDE.local.md", "Last.")]);
        let text = vault_instructions(dir.path()).unwrap();
        assert!(text.len() < MAX_BYTES + 500);
        assert!(text.contains("left out") && !text.contains("Last."));

        let mut files: Vec<_> = (0..9)
            .map(|i| (format!("{i}.md"), format!("File{i} @{}.md", i + 1)))
            .collect();
        files.push(("CLAUDE.md".to_string(), "@0.md".to_string()));
        let files: Vec<_> = files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let text = vault_instructions(vault(&files).path()).unwrap();
        assert!(text.contains("File4") && !text.contains("File5"), "{text}");

        let imports: String = (0..60).map(|i| format!("@{i}.md ")).collect();
        let mut files: Vec<_> = (0..60).map(|i| (format!("{i}.md"), "One.")).collect();
        files.push(("CLAUDE.md".to_string(), &imports));
        let files: Vec<_> = files.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        let text = vault_instructions(vault(&files).path()).unwrap();
        assert_eq!(text.matches("One.").count(), MAX_FILES - 1);
        assert!(text.contains("left out"));

        // No text.
        let dir = vault(&[("CLAUDE.md", "")]);
        std::fs::write(dir.path().join("CLAUDE.md"), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(vault_instructions(dir.path()), None);
    }
}
