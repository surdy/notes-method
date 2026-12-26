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
             Notesmith was not sure that they are meant to be passed on. Left out: {shown}{more}]"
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
            let Import { path, in_doubt } = import;
            // `@notes.md.` at the end of a sentence means `notes.md`.
            let shorter = path.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"']);
            let paths = [folder.join(&path), folder.join(shorter)];
            let _ = paths.iter().any(|path| {
                if in_doubt {
                    self.note_refused(path)
                } else {
                    self.add(path, depth + 1)
                }
            });
        }
        true
    }

    /// The path of a file as the agent sees it.
    fn name(&self, path: &Path) -> String {
        let inside = path.strip_prefix(&self.files.root).unwrap_or(path);
        let name = inside.to_string_lossy().replace('\\', "/");
        name.replace(char::is_control, "?")
    }

    /// Name a file that is not passed on, if there is one and it is not there already. Files outside of the vault and those
    /// that are plainly in a settings folder count as if there were none.
    fn note_refused(&mut self, path: &Path) -> bool {
        let Ok(real) = path.canonicalize() else {
            return false;
        };
        let is_named = real
            .strip_prefix(&self.files.root)
            .is_ok_and(|inside| !has_settings_folder(inside))
            && real.is_file();
        if is_named && !self.seen.contains(&real) {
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

/// A path that is imported with `@path`.
#[derive(Debug, PartialEq)]
struct Import {
    path: String,
    /// It may be in code, so it is not followed.
    in_doubt: bool,
}

/// HTML in which nothing is imported, and how it ends.
const HTML: [(&str, &str); 7] = [
    ("<!--", "-->"),
    ("<pre", "</pre"),
    ("<code", "</code"),
    ("<script", "</script"),
    ("<style", "</style"),
    ("<textarea", "</textarea"),
    ("<![cdata[", "]]>"),
];

/// The paths that are imported with `@path`.
///
/// This is no Markdown parser. It knows for sure only some simple cases, such as fences at the
/// start of a line. Where a path could be in code, it is in doubt.
fn imports(content: &str) -> Vec<Import> {
    let mut imports: Vec<Import> = Vec::new();
    // The character and the length of the fence that is open at the start of a line.
    let mut fence: Option<(char, usize)> = None;
    // There was a fence in a quote or a list item, which ends with it.
    let mut in_nested = false;
    // It is not known any more which fences are open.
    let mut is_lost = false;
    // What ends the HTML around the line.
    let mut html: Option<&str> = None;
    // Where the text of the list item starts that surely is around the line.
    let mut item: Option<usize> = None;
    // Since the last empty line: the first import, and whether there is a line with HTML.
    let mut first_of_paragraph = 0;
    let mut has_ticks = false;
    let mut has_html = false;
    // At the start and after an empty line.
    let mut is_new = true;
    // Whether an indented line goes on with the text of the line before it.
    let mut goes_on = false;
    let content = content.replace("\r\n", "\n").replace('\r', "\n");
    for line in content.lines() {
        let (marks, rest) = split_marks(line);
        if rest.is_empty() {
            if marks.trim_matches([' ', '\t']).is_empty() {
                first_of_paragraph = imports.len();
                (has_ticks, has_html, is_new) = (false, false, true);
            } else {
                item = None;
            }
            goes_on = false;
            continue;
        }
        let mark = rest.chars().next().unwrap_or_default();
        let length = rest.chars().take_while(|c| *c == mark).count();
        let after = &rest[length * mark.len_utf8()..];
        let is_fence = length >= 3 && (mark == '~' || mark == '`' && !after.contains('`'));
        // Programs do not agree whether such a line is the end of a fence.
        let is_odd = matches!(mark, '`' | '~')
            && length >= 3
            && !after.trim_matches(' ').is_empty()
            && after.trim_matches(['`', '~', ' ', '\t']).is_empty();
        if let Some((open, open_length)) = fence {
            let is_end = mark == open && length >= open_length;
            if is_end && marks.len() <= 3 && marks.trim_matches(' ').is_empty() {
                if after.trim_matches(' ').is_empty() {
                    fence = None;
                }
                is_lost |= is_odd;
            }
            add_imports(rest, true, &mut imports);
            first_of_paragraph = imports.len();
            continue;
        }

        // The white space before each mark, and before the text.
        let mut spaces = marks.split(|c: char| c != ' ' && c != '\t');
        let before = spaces.next().unwrap_or_default();
        // Nothing but a quote goes on at the start of a line, except for text.
        let is_at_start = !marks.starts_with(['>', ' ', '\t']);
        in_nested &= !is_at_start;
        // `- ---` is a line across the page.
        let is_item = is_at_start
            && !marks.is_empty()
            && !rest.trim_matches(['-', '*', ' ', '\t']).is_empty();
        // In a text, other numbers do not start a list.
        let can_start = is_new
            || ["-", "*", "+", "1.", "1)"]
                .iter()
                .any(|m| marks.starts_with(m));
        if is_item && (item.is_some() || can_start) && !has_html && html.is_none() {
            let mark = marks.trim_start_matches(|c: char| c.is_ascii_digit());
            let text = mark[1..].trim_start_matches([' ', '\t']);
            let mark_end = marks.len() - mark.len() + 1;
            let width = columns(&marks[..marks.len() - text.len()]);
            item = Some(if width > mark_end + 4 {
                mark_end + 1
            } else {
                width
            });
            // The text before it has ended.
            first_of_paragraph = imports.len();
            has_ticks = false;
        } else if columns(before) < item.unwrap_or(0) || marks.starts_with('>') || is_item {
            item = None;
        }

        if is_fence {
            if html.is_some() || has_html || is_odd {
                is_lost = true;
            } else if marks.is_empty() {
                fence = Some((mark, length));
                goes_on = false;
                continue;
            } else if marks.trim_matches([' ', '\t']).is_empty() && item.is_none() {
                is_lost = true;
            } else {
                in_nested = true;
            }
        }
        let is_heading = rest.starts_with('#');
        if is_heading && marks.is_empty() {
            first_of_paragraph = imports.len();
            has_ticks = false;
        }
        let text = without_code(rest);
        has_ticks |= text.contains('`') || rest.contains("\\`");
        has_html |= rest.starts_with('<');
        let is_in_html = html.is_some() | skip_html(&text.to_ascii_lowercase(), &mut html);

        // Code can be indented, but not where it would go on with a text.
        // How wide a tab is depends on where it is.
        let is_wide = |space: &str| columns(space) > 4 || space.len() > 1 && space.contains('\t');
        let is_indented = columns(before) >= 4 && !goes_on || spaces.any(is_wide);
        let in_doubt = in_nested || is_lost || is_in_html || is_indented;
        add_imports(rest, in_doubt, &mut imports);
        if has_ticks {
            for import in &mut imports[first_of_paragraph..] {
                import.in_doubt = true;
            }
        }
        // Only what is surely text counts as such. A line of a table is not.
        let is_text = |c: char| c.is_alphanumeric() || "@`(\"'".contains(c);
        is_new = false;
        goes_on = !(is_indented || is_fence || has_html)
            && rest.starts_with(is_text)
            && !rest.contains('|');
    }
    imports
}

/// Split a line behind the marks of quotes and list items and the white space around them.
fn split_marks(line: &str) -> (&str, &str) {
    let is_space = |c: char| c == ' ' || c == '\t';
    let mut rest = line.trim_start_matches(is_space);
    loop {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let next = if digits == 0 {
            match rest.strip_prefix('>') {
                Some(next) => Some(next),
                None => rest
                    .strip_prefix(['-', '*', '+'])
                    .filter(|next| next.is_empty() || next.starts_with(is_space)),
            }
        } else if digits <= 9 {
            let next = rest[digits..].strip_prefix(['.', ')']);
            next.filter(|next| next.is_empty() || next.starts_with(is_space))
        } else {
            None
        };
        let Some(next) = next else {
            return line.split_at(line.len() - rest.len());
        };
        rest = next.trim_start_matches(is_space);
    }
}

/// Whether there is such HTML in the text, and what ends the one that is open after it.
fn skip_html(mut text: &str, html: &mut Option<&str>) -> bool {
    let mut found = false;
    loop {
        if let Some(end) = *html {
            let Some(at) = text.find(end) else {
                return true;
            };
            text = &text[at + end.len()..];
            *html = None;
        }
        let starts = HTML
            .iter()
            .filter_map(|(start, end)| text.find(start).map(|at| (at + start.len(), *end)));
        let Some((at, end)) = starts.min() else {
            return found;
        };
        found = true;
        text = &text[at..];
        *html = Some(end);
    }
}

fn add_imports(line: &str, in_doubt: bool, imports: &mut Vec<Import>) {
    let line = without_code(line);
    let mut previous = ' ';
    for (at, c) in line.char_indices() {
        if c == '@' && previous.is_whitespace() {
            let path = import_at(&line[at + 1..]);
            imports.extend(path.map(|path| Import { path, in_doubt }));
        }
        previous = c;
    }
}

/// How wide the start of a line is. A tab goes on to the next multiple of four.
fn columns(space: &str) -> usize {
    space
        .chars()
        .fold(0, |at, c| if c == '\t' { at / 4 * 4 + 4 } else { at + 1 })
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

    /// The imports of a text, those in doubt with a question mark. All line endings are alike.
    fn found(text: &str) -> String {
        for ending in ["\r\n", "\r"].iter().filter(|_| !text.contains('\r')) {
            assert_eq!(
                found_as_is(&text.replace('\n', ending)),
                found_as_is(text),
                "{text:?} {ending:?}"
            );
        }
        found_as_is(text)
    }

    fn found_as_is(text: &str) -> String {
        let show = |import: Import| import.path + if import.in_doubt { "?" } else { "" };
        imports(text)
            .into_iter()
            .map(show)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn imports_are_paths_outside_of_code() {
        for (text, expected) in [
            (
                "@a.md x@mail.example @ b\n`@c.md` ``@d ` @d2`` @e.md",
                "a.md e.md",
            ),
            ("- @i\\ j.md @k.md#part\n``` @l ```\n> @m", "i j.md k.md m"),
            // Fences at the start of a line.
            ("```\n@a\n~~~\n````\n@b", "a? b"),
            ("~~~~ x\n@a\n```\n~~~\n@b\n~~~~~  \n@c", "a? b? c"),
            ("```\n@a\n   ```\n@b\n```\n    ```\n> ```\n@c", "a? b c?"),
            ("Text\r```\r@a\r```\r@b", "a? b"),
            // An end that not all programs take as one.
            ("```\n```~\n@a\n```\n@b\n```\n@c", "a? b? c?"),
            // Text in lists and quotes.
            (
                "1. One\n   @a\n2. Two\n   - @b\n    - @c\n\nText @d",
                "a b c d",
            ),
            ("# T\n@a\nText\n    @b", "a b"),
        ] {
            assert_eq!(found(text), expected, "{text:?}");
        }
    }

    #[test]
    fn a_path_that_could_be_in_code_is_in_doubt() {
        for (text, expected) in [
            // Fences in quotes and list items. The next line at the start ends these.
            ("> ```\n> @a\n> ```\n> @b\n\n@c", "a? b? c"),
            ("> ```\n> x\ntext\n> ```\n> @a\n\n@b", "a? b"),
            ("- ```\n  @a\n  ```\n- @b", "a? b"),
            ("1. One\n\n   ~~~\n   @a\n   ~~~\n2. Two @b", "a? b"),
            ("- > 1. ```\n  >    @a\n\n@b", "a? b"),
            ("- One\n\n  - ```\n    @a", "a?"),
            // This one is not in the item, so the line at the start is code.
            ("10. One\n\n  ```\n@a\n  ```\n@b", "a? b?"),
            ("- One\n\nText\n\n  ```\n@a", "a?"),
            ("  ```\n@a", "a?"),
            ("Text\n2. No item\n   ```\n@a", "a?"),
            ("<div>\n- No item\n\n  ```\n@a", "a?"),
            ("-\n\n  ```\n@a", "a?"),
            // Backticks over several lines, up to an empty one.
            ("@a `code\n@b\nend` @c\n\n@d", "a? b? c? d"),
            ("`x\r\n@a\r\nx`\r\n\r\n@b", "a? b"),
            ("`x\r@a\r\r\n@b", "a? b"),
            ("> ``code\n> @a `` \n\n@b", "a? b"),
            ("\\` @a `b`", ""),
            ("\\`x` @a", "a?"),
            // Indented code.
            ("Example:\n\n    @a\n\n\t@b\nText @c", "a? b? c"),
            (
                "# T\n    @a\n```\n```\n    @b\n    @c\n---\n    @d",
                "a? b? c? d?",
            ),
            ("-     @a\n- One\n\n      @b\n>      @c", "a? b? c?"),
            ("\n    - @a", "a?"),
            // White space between marks, and what only looks like an item.
            ("10. \t@a\n-     - @b", "a? b?"),
            ("- ---\n  ```\ntext\n\n@a", "a?"),
            ("Text\n\t+ x\n2. ```\n   @a", "a?"),
            ("- One\n  ```~\n\n@a", "a?"),
            ("-\tOne\n\n   ```\n@a", "a?"),
            ("1. One\n  - > x\n   ~~~\n\n@a", "a?"),
            ("Text\n```\n```\n    @a", "a?"),
            ("> </x>\n> x\n    @a", "a?"),
            // HTML.
            ("a | b\n--- | ---\nc | d\n    @a", "a?"),
            ("<!-- @a\n\n@b --> @c\n@d", "a? b? c? d"),
            ("<PRE>\n@a\n</pre>\n@b", "a? b"),
            ("x <code> @a </code>\n@b", "a? b"),
            ("<!--\n```\n-->\n@a\n```\n@b", "a? b?"),
            ("<div>\n```\n@a", "a?"),
            ("<details>\n\n```\n@a\n```\n@b", "a? b"),
        ] {
            assert_eq!(found(text), expected, "{text:?}");
        }
    }

    #[test]
    fn an_import_in_doubt_is_named_if_there_is_such_a_file() {
        let dir = vault(&[
            (
                "CLAUDE.md",
                "> ```\n> @a.md. @none.md @.git/config\n> @b.md\n\n@b.md",
            ),
            ("a.md", "Not passed."),
            ("b.md", "Passed."),
            (".git/config", ""),
        ]);
        let text = vault_instructions(dir.path()).unwrap();
        assert!(
            text.contains("Passed.") && !text.contains("Not passed."),
            "{text}"
        );
        assert!(text.contains("Left out: a.md]"), "{text}");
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
