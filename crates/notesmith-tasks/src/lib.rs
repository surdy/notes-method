//! notesmith-tasks: content-hash anchored toggling and generic task insertion.

use notesmith_core::{Task, TaskStatusMap};
use notesmith_ofm::parse;
use notesmith_vault::syntax::{extract, is_mark};
use notesmith_vault::{ends_with_line, line_ending, replace_mark};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ToggleError {
    #[error("no task with hash '{hash}' found in note")]
    TaskNotFound { hash: String },
    #[error("hash '{hash}' matches {count} tasks; cannot toggle unambiguously")]
    HashCollision { hash: String, count: usize },
    #[error("{0:?} cannot be in the box of a task")]
    NotInBox(char),
    #[error("nobody knows the tasks of this note, because {0}")]
    NotParsed(String),
}

#[derive(Debug, Default, Clone)]
pub struct AddTaskOptions {
    pub status_char: Option<char>,
    pub fields: HashMap<String, String>,
}

/// The note with another character in the box of the task whose line has this hash, and nothing else changed.
///
/// What a task is, the tree of the note says, as on its page and in the index. The hash says nothing about where the task
/// is, so of several with the same line none is changed, also if they are on one line.
pub fn toggle_task(
    content: &str,
    task_hash: &str,
    new_status_char: char,
) -> Result<String, ToggleError> {
    let tree = parse(content).map_err(|refusal| ToggleError::NotParsed(refusal.to_string()))?;
    let hash = || task_hash.to_string();
    let tasks = extract(&tree, &TaskStatusMap::default()).tasks;
    let mut found = tasks
        .iter()
        .filter(|it| it.task.content_hash.as_deref() == Some(task_hash));
    let task = found
        .next()
        .ok_or_else(|| ToggleError::TaskNotFound { hash: hash() })?;
    if task.alike > 1 {
        return Err(ToggleError::HashCollision {
            hash: hash(),
            count: task.alike,
        });
    }
    let status = normalize_status_char(new_status_char);
    replace_mark(content, task.mark.clone(), status).ok_or(ToggleError::NotInBox(status))
}

/// The hashes with which [`toggle_task`] finds exactly one task of this text, and that no other line has.
///
/// Only these may stand for a line that somebody sees. With the hash of two equal lines, a change of
/// one of them would lead to the other, also if only one of them is a task and the other is in code. What remains is a
/// line that was the only one, and by now is changed or gone while an equal one is elsewhere: that looks the same as a
/// task that was moved.
///
/// `tasks` are those of the whole text.
pub fn unique_task_hashes(content: &str, tasks: &[Task]) -> HashSet<String> {
    let mut lines: HashMap<&str, usize> = HashMap::new();
    for line in content.split(['\n', '\r']) {
        *lines.entry(line).or_default() += 1;
    }
    let line_of = |task: &Task| {
        let start = task.position.offset;
        content.get(start..start + task.position.length)
    };
    let mut unique = HashSet::new();
    let mut last = None;
    for task in tasks {
        let line = line_of(task).filter(|line| lines.get(line) == Some(&1));
        if let (Some(_), Some(hash)) = (line, &task.content_hash) {
            // Several on one line come one after the other.
            if last.replace(hash) == Some(hash) {
                unique.remove(hash);
            } else {
                unique.insert(hash.clone());
            }
        }
    }
    unique
}

pub fn task_content_hash(raw_line: &str) -> String {
    let stripped = strip_line_ending(raw_line);
    blake3::hash(stripped.as_bytes()).to_hex().to_string()
}

/// The text with a new task at its end, whose line ends like the last one of the text.
///
/// A list cannot start right below some things, such as a block of HTML. Then a blank line comes before it. If it is no
/// task even so, as in code that does not end, it is there as text.
pub fn add_task(content: &str, description: &str, opts: &AddTaskOptions) -> String {
    let mut task = format!(
        "- [{}] {description}",
        normalize_status_char(opts.status_char.unwrap_or(' '))
    );

    let mut keys: Vec<&String> = opts.fields.keys().collect();
    keys.sort();
    for key in keys {
        append_inline_field(&mut task, key, opts.fields.get(key).map(String::as_str));
    }
    let end = line_ending(content).unwrap_or("\n");
    task.push_str(end);

    let separator = if ends_with_line(content) { "" } else { end };
    let is_task = |text: &str| {
        let box_at = text.len() - task.len() + "- [".len();
        parse(text).is_ok_and(|tree| is_mark(&tree, box_at))
    };
    let below = format!("{content}{separator}{task}");
    if is_task(&below) {
        return below;
    }
    let apart = format!("{content}{separator}{end}{task}");
    if is_task(&apart) { apart } else { below }
}

fn append_inline_field(task: &mut String, key: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        task.push_str(&format!(" [{key}:: {value}]"));
    }
}

fn normalize_status_char(status_char: char) -> char {
    if status_char == 'X' { 'x' } else { status_char }
}

fn strip_line_ending(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_hash(line: &str) -> String {
        task_content_hash(line)
    }

    #[test]
    fn toggle_rewrites_the_matching_task_line() {
        let line = "- [ ] Fix the bug";
        let content = format!("{line}\n");
        let hash = line_hash(line);

        let result = toggle_task(&content, &hash, '/').unwrap();
        assert_eq!(result, "- [/] Fix the bug\n");
    }

    #[test]
    fn toggle_preserves_other_lines() {
        let line = "- [ ] Task A";
        let content = format!("Some intro text\n{line}\n- [/] Task B\n");
        let hash = line_hash(line);

        let result = toggle_task(&content, &hash, 'x').unwrap();
        assert_eq!(result, "Some intro text\n- [x] Task A\n- [/] Task B\n");
    }

    #[test]
    fn toggle_supports_custom_status_chars() {
        let line = "- [ ] Review task";
        let content = format!("{line}\n");
        let hash = line_hash(line);

        let result = toggle_task(&content, &hash, '!').unwrap();
        assert_eq!(result, "- [!] Review task\n");
    }

    #[test]
    fn toggle_returns_not_found_when_hash_missing() {
        let content = "- [ ] Some task\n";
        let err = toggle_task(content, "deadbeef", '/').unwrap_err();
        assert!(matches!(err, ToggleError::TaskNotFound { .. }));
    }

    #[test]
    fn toggle_returns_collision_for_duplicate_lines() {
        let line = "- [ ] Duplicate task";
        let content = format!("{line}\n{line}\n");
        let hash = line_hash(line);

        let err = toggle_task(&content, &hash, 'x').unwrap_err();
        assert!(matches!(err, ToggleError::HashCollision { count: 2, .. }));
    }

    #[test]
    fn toggle_works_without_trailing_newline() {
        let line = "- [ ] No trailing newline";
        let hash = line_hash(line);

        let result = toggle_task(line, &hash, 'x').unwrap();
        assert_eq!(result, "- [x] No trailing newline");
    }

    #[test]
    fn toggle_preserves_crlf_endings() {
        let line = "- [ ] Windows line ending";
        let content = format!("{line}\r\n");
        let hash = line_hash(line);

        let result = toggle_task(&content, &hash, '/').unwrap();
        assert_eq!(result, "- [/] Windows line ending\r\n");
    }

    #[test]
    fn add_task_appends_simple_todo() {
        let result = add_task("", "Fix the bug", &AddTaskOptions::default());
        assert_eq!(result, "- [ ] Fix the bug\n");
    }

    #[test]
    fn add_task_appends_after_existing_content_with_newline() {
        let content = "# Heading\n\nSome text\n";
        let result = add_task(content, "New task", &AddTaskOptions::default());
        assert_eq!(result, "# Heading\n\nSome text\n- [ ] New task\n");
    }

    #[test]
    fn add_task_inserts_separator_when_no_trailing_newline() {
        let content = "Some text";
        let result = add_task(content, "New task", &AddTaskOptions::default());
        assert_eq!(result, "Some text\n- [ ] New task\n");
    }

    #[test]
    fn add_task_writes_generic_inline_fields() {
        let opts = AddTaskOptions {
            fields: HashMap::from([
                ("customer".to_string(), "Acme".to_string()),
                ("stream".to_string(), "Migration to v2".to_string()),
                ("due".to_string(), "2025-03-15".to_string()),
                ("priority".to_string(), "high".to_string()),
            ]),
            ..Default::default()
        };
        let result = add_task("", "Plan migration", &opts);
        assert_eq!(
            result,
            "- [ ] Plan migration [customer:: Acme] [due:: 2025-03-15] [priority:: high] [stream:: Migration to v2]\n"
        );
    }

    #[test]
    fn add_task_supports_custom_status_char() {
        let opts = AddTaskOptions {
            status_char: Some('!'),
            ..Default::default()
        };
        let result = add_task("", "Needs review", &opts);
        assert_eq!(result, "- [!] Needs review\n");
    }

    /// Every hash that somebody could send for a line of this text.
    fn hashes(content: &str) -> Vec<(&str, String)> {
        let lines = content.split(['\n', '\r']);
        lines.map(|line| (line, task_content_hash(line))).collect()
    }

    #[test]
    fn unique_hashes_are_those_that_can_be_toggled() {
        let content = "---\nk: |\n  - [ ] in yaml\n---\n- [ ] one\n- [ ] two\r\n  - [ ] in yaml\n\n\
            <!--\n- [ ] two\n-->\n\n- [x] two\n  - [ ] one\n* [ ] three\n\n```\n- [ ] four\n```\n- [ ] four\n\
            > 1. [ ] five\n\n- [ ] - [ ] six\n- [ ] - [ ] seven\n- [ ] - [ ] seven\n- [ ] eight\n- [ ] eight\n\
            %%\n- [ ] nine\n%%\n";
        let tree = parse(content).unwrap();
        let tasks: Vec<_> = extract(&tree, &TaskStatusMap::default())
            .tasks
            .into_iter()
            .map(|it| it.task)
            .collect();
        let unique = unique_task_hashes(content, &tasks);
        let has = |is_one: &dyn Fn(&str, &str) -> bool| -> Vec<&str> {
            let all = hashes(content);
            let mut found: Vec<_> = all
                .into_iter()
                .filter(|(line, hash)| is_one(line, hash))
                .map(|(line, _)| line)
                .collect();
            found.dedup();
            found
        };
        let sure = has(&|_, hash| unique.contains(hash));
        assert_eq!(
            sure,
            [
                "- [ ] one",
                "- [x] two",
                "  - [ ] one",
                "* [ ] three",
                "> 1. [ ] five"
            ]
        );
        // By its hash a task is also found if there is a line like it that is none.
        let mut toggled = has(&|_, hash| toggle_task(content, hash, 'w').is_ok());
        toggled.sort_unstable();
        toggled.dedup();
        let more = ["  - [ ] in yaml", "- [ ] four", "- [ ] two"];
        let mut expected = [&sure[..], &more].concat();
        expected.sort_unstable();
        assert_eq!(toggled, expected);
        assert_eq!(unique.len(), sure.len());
    }

    #[test]
    fn each_kind_of_task_is_toggled_and_only_its_box_changes() {
        let content = "---\na: b\n---\n* [ ] a\n\n+ [/] b  \r\n\n10. [x] c\n\n> [!todo]\n> - [ ] d `e`\n\n\
            f[^1]\n\n[^1]: - [ ] g\n\n-\t[ ]\th [i:: j]";
        let mut count = 0;
        for (line, hash) in hashes(content) {
            let Ok(changed) = toggle_task(content, &hash, '-') else {
                assert!(!line.contains("[ ]"), "{line}");
                continue;
            };
            count += 1;
            let (from, to) = line.split_at(line.find("] ").or(line.find("]\t")).unwrap());
            let new = format!("{}-{to}", &from[..from.len() - 1]);
            assert_eq!(changed, content.replacen(line, &new, 1));
        }
        assert_eq!(count, 6);
    }

    #[test]
    fn what_is_no_task_is_not_found() {
        for (text, line) in [
            ("%%\n- [ ] a\n%%", "- [ ] a"),
            ("<div>\n- [ ] a\n</div>", "- [ ] a"),
            ("```\n- [ ] a\n```", "- [ ] a"),
            ("a\n\n    - [ ] a", "    - [ ] a"),
            ("- [ ] a", "- [ ] "),
            ("", ""),
        ] {
            let error = toggle_task(text, &line_hash(line), 'x').unwrap_err();
            assert!(matches!(error, ToggleError::TaskNotFound { .. }), "{text}");
        }
    }

    #[test]
    fn several_on_a_line_are_not_told_apart() {
        let line = "- [ ] - [x] a";
        let error = toggle_task(line, &line_hash(line), 'x').unwrap_err();
        assert!(matches!(error, ToggleError::HashCollision { count: 2, .. }));
    }

    #[test]
    fn a_status_that_is_none_is_refused() {
        let line = "- [ ] a";
        for status in ['\n', '\r', '\u{1f389}'] {
            let error = toggle_task(line, &line_hash(line), status).unwrap_err();
            assert_eq!(error, ToggleError::NotInBox(status));
        }
        assert_eq!(toggle_task(line, &line_hash(line), 'X').unwrap(), "- [x] a");
    }

    #[test]
    fn a_note_that_cannot_be_parsed_says_so() {
        let text = format!("- [ ] a\n{}", "\n".repeat((1 << 22) + 1));
        let error = toggle_task(&text, &line_hash("- [ ] a"), 'x').unwrap_err();
        assert!(matches!(error, ToggleError::NotParsed(_)), "{error}");
    }

    #[test]
    fn a_new_task_is_one() {
        let options = AddTaskOptions::default();
        for (before, between) in [
            ("a\n", ""),
            ("a", "\n"),
            ("> a\n", ""),
            ("- a\n", ""),
            ("---\nb: c\n---\n", ""),
            ("<div>a</div>\n", "\n"),
            ("<div>\na", "\n\n"),
            // Nothing helps there, so nothing is added.
            ("```\na\n", ""),
            ("%%\na\n", ""),
        ] {
            let after = add_task(before, "new", &options);
            assert_eq!(after, format!("{before}{between}- [ ] new\n"));
        }
    }

    #[test]
    fn task_content_hash_strips_line_ending_before_hashing() {
        let with_newline = "- [ ] Task A\n";
        let without = "- [ ] Task A";
        assert_eq!(task_content_hash(with_newline), task_content_hash(without));
    }
}
