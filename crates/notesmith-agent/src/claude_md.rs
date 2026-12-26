//! The instructions for Claude Code that lie in the vault folder.
//!
//! In a read-only session Claude Code is told to leave out the settings of the
//! folder, as these can allow actions (see `AcpSession::session_meta`). It then
//! leaves out `CLAUDE.md` too, so Notesmith passes that text itself.

use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::vault_files::{VaultFiles, has_settings_folder, open_normal_file};

/// What Claude Code reads in the folder where it runs. It also reads
/// `.claude/rules/`, files in the folders above, and those in a folder below when
/// it works there. Notesmith leaves these out.
const FILES: [&str; 3] = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"];

/// Together, imports included.
const MAX_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 50;
/// How far imports are followed, as in Claude Code.
const MAX_IMPORT_DEPTH: usize = 5;

/// How many of the files that are left out the text names.
const MAX_NAMES: usize = 10;

/// What the agent is told if the files could not be read in time.
pub(crate) const NOT_READ: &str = "Notesmith could not read the instructions in the vault \
    folder (CLAUDE.md) in time, so they are not here. Tell the user about it.";

/// The text of the files in the vault folder, or `None` if there is none. The path of the
/// folder is one without links.
pub(crate) fn vault_instructions(vault: &Path) -> Option<String> {
    let mut reader = Instructions {
        files: VaultFiles::new(vault.to_path_buf()),
        seen: HashSet::new(),
        left: MAX_BYTES,
        text: String::new(),
        left_out: BTreeSet::new(),
    };
    for file in FILES {
        reader.add(&vault.join(file), 0);
    }
    let mut text = String::new();
    if !reader.text.is_empty() {
        text = format!(
            "Instructions for you from files in the vault folder:\n{}",
            reader.text
        );
    }
    if !reader.left_out.is_empty() {
        let names: Vec<&str> = reader.left_out.iter().map(String::as_str).collect();
        let shown = names[..names.len().min(MAX_NAMES)].join(", ");
        let more = match names.len().saturating_sub(MAX_NAMES) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        text.push_str(&format!(
            "\n\n[Not all instructions of the vault folder are here. There are too many, or \
             Notesmith could not make sure that they are only ordinary files of the vault. \
             Left out: {shown}{more}]"
        ));
    }
    (!text.is_empty()).then_some(text)
}

struct Instructions {
    files: VaultFiles,
    /// All that were opened, also without text in them. Also ends imports that go in a circle.
    seen: HashSet<PathBuf>,
    /// How many bytes there may still be.
    left: usize,
    text: String,
    /// What is not in the text, because of the limits or because it may not be passed on.
    left_out: BTreeSet<String>,
}

impl Instructions {
    /// Add the file and what it imports. Returns whether there is such a file.
    fn add(&mut self, path: &Path, depth: usize) -> bool {
        let opened = self.files.resolve(path).ok();
        let Some((file, path)) = opened.and_then(|path| self.open(&path)) else {
            return self.note_refused(path);
        };
        let name = self.name(&path);
        if self.seen.contains(&path) {
            return true;
        }
        if depth > MAX_IMPORT_DEPTH || self.seen.len() >= MAX_FILES || self.left == 0 {
            self.left_out.insert(name);
            return true;
        }
        self.seen.insert(path.clone());
        // Another file can have imported it below the last step.
        self.left_out.remove(&name);
        if !self.files.has_one_way(&file, &path) {
            self.left_out.insert(name);
            return true;
        }
        let Some((content, is_cut)) = read_text(file, self.left) else {
            return true;
        };
        self.left -= content.len();
        if is_cut {
            self.left = 0;
            self.left_out.insert(format!("the rest of {name}"));
        }
        if content.trim().is_empty() {
            return true;
        }
        self.text.push_str(&format!(
            "\nContents of {name}:\n\n{}\n",
            content.trim_end()
        ));
        let folder = path.parent().unwrap_or(&path);
        for import in imports(&content) {
            // `@notes.md.` at the end of a sentence means `notes.md`.
            let shorter = import.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"']);
            let _ = self.add(&folder.join(&import), depth + 1)
                || self.add(&folder.join(shorter), depth + 1);
        }
        true
    }

    /// The path of a file as the agent sees it.
    fn name(&self, path: &Path) -> String {
        let inside = path.strip_prefix(&self.files.root).unwrap_or(path);
        let name = inside.to_string_lossy().replace('\\', "/");
        name.replace(char::is_control, "?")
    }

    /// Name a file that was not opened, if there is one. Files outside of the vault and those
    /// that are plainly in a settings folder count as if there were none.
    fn note_refused(&mut self, path: &Path) -> bool {
        let Ok(real) = path.canonicalize() else {
            return false;
        };
        let is_named = real
            .strip_prefix(&self.files.root)
            .is_ok_and(|inside| !has_settings_folder(inside))
            && real.is_file();
        if is_named {
            self.left_out.insert(self.name(&real));
        }
        is_named
    }

    /// Open a file at a path that was found to be allowed, and say where it is. An agent may
    /// follow links out of the vault when the user has allowed that access, but this text is
    /// passed without a question.
    fn open(&self, path: &Path) -> Option<(File, PathBuf)> {
        let file = open_normal_file(path).ok()?;
        let path = self.files.check_opened(&file, path).ok()?;
        path.starts_with(&self.files.root).then_some((file, path))
    }
}

/// At most `limit` bytes of a text file, and whether there are more, or `None` if it is no text.
fn read_text(file: File, limit: usize) -> Option<(String, bool)> {
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    let is_cut = bytes.len() > limit;
    bytes.truncate(limit);
    if let Err(error) = std::str::from_utf8(&bytes) {
        if error.error_len().is_some() {
            return None;
        }
        // The end is within a character.
        bytes.truncate(error.valid_up_to());
    }
    Some((String::from_utf8(bytes).ok()?, is_cut))
}

/// The paths that are imported with `@path`, except in code.
fn imports(content: &str) -> Vec<String> {
    let mut imports = Vec::new();
    // The character and the length of the fence of the code block around the line.
    let mut fence: Option<(char, usize)> = None;
    // Where the text of the list items around the line starts, the outermost first.
    let mut items: Vec<usize> = Vec::new();
    // Not within a paragraph, which goes on with an indented line.
    let mut can_be_code = true;
    for line in content.lines() {
        let start = line.trim_start();
        if fence.is_none() {
            if start.is_empty() {
                can_be_code = true;
                continue;
            }
            let indent = columns(&line[..line.len() - start.len()]);
            let item = list_item(start);
            if can_be_code || item.is_some() {
                while items.last().is_some_and(|text| *text > indent) {
                    items.pop();
                }
            }
            if can_be_code && indent >= items.last().unwrap_or(&0) + 4 {
                continue;
            }
            items.extend(item.map(|width| indent + width));
            // A heading ends in its line.
            can_be_code = start.starts_with('#');
        }
        let mark = start.chars().next().unwrap_or_default();
        let length = start.chars().take_while(|c| *c == mark).count();
        let is_fence = matches!(mark, '`' | '~') && length >= 3;
        if let Some((open, open_length)) = fence {
            let is_end = start[length * mark.len_utf8()..].trim().is_empty();
            if is_fence && mark == open && length >= open_length && is_end {
                fence = None;
                can_be_code = true;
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

/// How far white space indents a line. A tab goes on to the next multiple of four.
fn columns(space: &str) -> usize {
    space
        .chars()
        .fold(0, |at, c| if c == '\t' { at / 4 * 4 + 4 } else { at + 1 })
}

/// If a list item starts here, how far its text is from its mark.
fn list_item(line: &str) -> Option<usize> {
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let marks: &[char] = if digits == 0 {
        &['-', '*', '+']
    } else {
        &['.', ')']
    };
    let after = line[digits..].strip_prefix(marks)?;
    let text = after.trim_start();
    let space = columns(&after[..after.len() - text.len()]);
    match space {
        0 if !text.is_empty() => None,
        1..=4 if !text.is_empty() => Some(digits + 1 + space),
        _ => Some(digits + 2),
    }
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

    /// The folder for temporary files is a link on some systems.
    fn vault_instructions(vault: &Path) -> Option<String> {
        super::vault_instructions(&vault.canonicalize().unwrap_or(vault.to_path_buf()))
    }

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

    #[test]
    fn indented_code_has_no_imports() {
        for (text, expected) in [
            (
                "Example:\n\n    @a.md\n\n    @b.md\nText @c.md",
                &["c.md"][..],
            ),
            ("\t@a.md\n  \t@b.md\n   @c.md", &["c.md"]),
            ("# Title\n    @a.md\n```\n```\n    @b.md", &[]),
            // It goes on with the paragraph.
            ("Text\n    @a.md\n\t@b.md", &["a.md", "b.md"]),
            // The text of a list item is indented, and code in it by four more.
            ("- One\n\n    @a.md\n\n      @b.md", &["a.md"]),
            (
                "1. One\n   - Two\n     @a.md\n\n     @b.md\n\n   @c.md",
                &["a.md", "b.md", "c.md"],
            ),
            ("- One\n    - Two @a.md\n\nText\n\n    @b.md", &["a.md"]),
            ("-no item\n\n    @a.md", &[]),
            ("    ```\n@a.md", &["a.md"]),
        ] {
            assert_eq!(imports(text), expected, "{text:?}");
        }
    }

    /// What may be passed on is not known for these, so only their names are.
    #[cfg(unix)]
    #[test]
    fn a_file_with_a_second_way_to_it_is_left_out() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let imports = "Here. @sub/data/private.md @sub/ok.md @plugin.md @two.md @far/data/a.md";
        let dir = vault(&[
            ("CLAUDE.md", imports),
            ("sub/data/private.md", "settings"),
            ("sub/ok.md", "Passed."),
            (".obsidian/plugins/a/deep/er/x.md", "settings"),
            ("two.md", "settings"),
            ("other/x.md", ""),
            ("far/data/a.md", "Accepted."),
        ]);
        let root = dir.path();
        symlink("data", root.join("sub/.notesmith")).unwrap();
        // These lead nowhere, or to somewhere else.
        symlink("none", root.join("sub/.git")).unwrap();
        symlink("../other", root.join("sub/.obsidian")).unwrap();
        std::fs::hard_link(
            root.join(".obsidian/plugins/a/deep/er/x.md"),
            root.join("plugin.md"),
        )
        .unwrap();
        std::fs::hard_link(root.join("two.md"), root.join("other/two.md")).unwrap();
        let text = vault_instructions(root).unwrap();
        assert!(
            text.contains("Passed.") && text.contains("Accepted."),
            "{text}"
        );
        assert!(!text.contains("settings"), "{text}");
        let left_out = "Left out: plugin.md, sub/data/private.md, two.md]";
        assert!(text.contains(left_out), "{text}");

        // To the file itself, and in a circle.
        std::fs::remove_file(root.join("sub/.git")).unwrap();
        for (target, link) in [("ok.md", "sub/.git"), (".Git", "sub/.Git")] {
            symlink(target, root.join(link)).unwrap();
            let text = vault_instructions(root).unwrap();
            assert!(
                !text.contains("Passed.") && text.contains("sub/ok.md"),
                "{text}"
            );
            std::fs::remove_file(root.join(link)).unwrap();
        }

        // The folder cannot be listed. That does not hold back the administrator.
        let mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(root.join("sub"), mode).unwrap();
        };
        mode(0o300);
        if std::fs::read_dir(root.join("sub")).is_err() {
            let text = vault_instructions(root).unwrap();
            assert!(
                !text.contains("Passed.") && text.contains("sub/ok.md"),
                "{text}"
            );
        }
        mode(0o700);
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
            "Here. @{} @{up} @link.md @folder/secret.md @.git/config @git @inside.md @pipe",
            secret.display()
        );
        let dir = vault(&[
            ("CLAUDE.md", &imports),
            (".git/config", "settings"),
            ("real.md", "Linked."),
        ]);
        let root = dir.path();
        crate::vault_files::make_pipe(&root.join("pipe"));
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

    /// `.git` can be a link, and the files are then in a folder with an ordinary name.
    #[cfg(unix)]
    #[test]
    fn nothing_of_a_linked_settings_folder_is_passed() {
        let dir = vault(&[
            ("CLAUDE.md", "Here. @.git/config @git-data/config"),
            ("git-data/config", "settings"),
        ]);
        std::os::unix::fs::symlink("git-data", dir.path().join(".git")).unwrap();
        let text = vault_instructions(dir.path()).unwrap();
        assert!(!text.contains("settings"), "{text}");
        assert!(text.contains("Left out: git-data/config]"), "{text}");
    }

    /// Between the look at the path and the opening, the file is replaced by a link.
    #[cfg(unix)]
    #[test]
    fn a_file_that_becomes_a_link_is_not_passed() {
        use std::os::unix::fs::symlink;

        let outside = vault(&[("secret.md", "outside")]);
        let dir = vault(&[("CLAUDE.md", "Here."), (".git/config", "settings")]);
        let root = dir.path().canonicalize().unwrap();
        let reader = Instructions {
            files: VaultFiles::new(root.clone()),
            seen: HashSet::new(),
            left: 100,
            text: String::new(),
            left_out: BTreeSet::new(),
        };
        let path = reader.files.resolve(&root.join("CLAUDE.md")).unwrap();
        assert_eq!(reader.open(&path).unwrap().1, path);
        for target in [
            &outside.path().join("secret.md"),
            Path::new(".git/config"),
            Path::new("/dev/null"),
        ] {
            std::fs::remove_file(&path).unwrap();
            symlink(target, &path).unwrap();
            assert!(reader.open(&path).is_none(), "{}", target.display());
        }
    }

    #[test]
    fn there_are_at_most_64_kib() {
        let filled = |bytes: usize| vault(&[("CLAUDE.md", &"x".repeat(bytes))]);
        let text = vault_instructions(filled(65_536).path()).unwrap();
        assert_eq!(text.matches('x').count(), 65_536);
        assert!(!text.contains("Left out"));
        let text = vault_instructions(filled(65_537).path()).unwrap();
        let rest = "Left out: the rest of CLAUDE.md]";
        assert_eq!(text.matches("xx").count(), 32_768);
        assert!(text.contains(rest), "{}", &text[65_536..]);

        // Together, and cut within a character.
        let long = "ä".repeat(32_770);
        let files = [
            // 18 and 5 bytes, so that the end is within a character.
            ("CLAUDE.md", "  @CLAUDE.local.md"),
            (".claude/CLAUDE.md", &long),
            ("CLAUDE.local.md", "Last."),
        ];
        let text = vault_instructions(vault(&files).path()).unwrap();
        assert_eq!(text.matches('ä').count(), (65_536 - 18 - 5) / 2);
        assert!(text.contains("Left out: the rest of .claude/CLAUDE.md]"));
        let text = vault_instructions(vault(&files[1..]).path()).unwrap();
        assert!(text.contains("Left out: CLAUDE.local.md, the rest of .claude/CLAUDE.md]"));
        assert!(!text.contains("Last."));
    }

    /// `CLAUDE.md` with the text, and so many files `0.md`, `1.md` and so on.
    fn numbered(first: &str, count: usize, text: impl Fn(usize) -> String) -> String {
        let dir = vault(&[("CLAUDE.md", first)]);
        for i in 0..count {
            std::fs::write(dir.path().join(format!("{i}.md")), text(i)).unwrap();
        }
        vault_instructions(dir.path()).unwrap()
    }

    #[test]
    fn there_are_at_most_50_files() {
        let first: String = (0..60).map(|i| format!("@{i}.md ")).collect();
        // `CLAUDE.md` is one of them.
        for (count, left_out) in [(49, None), (50, Some("Left out: 49.md]"))] {
            let text = numbered(&first, count, |_| "One.".to_string());
            assert_eq!(text.matches("One.").count(), 49);
            match left_out {
                Some(names) => assert!(text.contains(names), "{text}"),
                None => assert!(!text.contains("Left out"), "{text}"),
            }
        }
        // Files without text are opened too.
        let text = numbered(&first, 60, |i| {
            if i < 49 { "\n" } else { "One." }.to_string()
        });
        assert_eq!(text.matches("One.").count(), 0);
        let names = "Left out: 49.md, 50.md, 51.md, 52.md, 53.md, 54.md, 55.md, 56.md, 57.md, \
                     58.md and 1 more]";
        assert!(text.contains(names), "{text}");
    }

    #[test]
    fn imports_are_followed_for_5_steps() {
        let next = |i: usize| format!("File{i} @{}.md", i + 1);
        let text = numbered("@0.md", 9, next);
        assert!(text.contains("File4") && !text.contains("File5"), "{text}");
        assert!(text.contains("Left out: 5.md]"), "{text}");
        assert!(!numbered("@0.md", 5, next).contains("Left out"));
        // It is not left out if there is a shorter way.
        let text = numbered("@0.md @5.md", 6, next);
        assert!(
            text.contains("File5") && !text.contains("Left out"),
            "{text}"
        );
    }

    #[test]
    fn what_is_no_text_is_not_passed() {
        let dir = vault(&[("CLAUDE.md", "")]);
        std::fs::write(dir.path().join("CLAUDE.md"), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(vault_instructions(dir.path()), None);
    }
}
