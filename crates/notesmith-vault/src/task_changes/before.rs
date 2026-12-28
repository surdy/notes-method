//! How `parse_note` found tasks before #325, line by line with a regular expression. Only what compares both uses it,
//! and it can go with that.

use crate::parser::{
    InlineFieldScanner, find_code_block_ranges, line_starts, normalize_whitespace,
    overlaps_excluded, source_position, trim_line_ending,
};
use notesmith_core::{Task, TaskStatusMap};
use regex::Regex;
use std::{collections::HashMap, sync::OnceLock};

#[derive(Debug, Default, Clone)]
struct TaskMetadata {
    inline_fields: HashMap<String, String>,
    cleaned_content: String,
}

/// Those of a text without its properties, and their places count from its start.
pub fn parse_tasks(body: &str, statuses: &TaskStatusMap) -> Vec<Task> {
    let excluded = find_code_block_ranges(body);
    let line_starts = line_starts(body);
    let mut tasks = Vec::new();
    let mut offset = 0;

    for segment in body.split_inclusive('\n') {
        let line_end = offset + segment.len();
        if overlaps_excluded(offset, line_end, &excluded) {
            offset = line_end;
            continue;
        }

        let line = trim_line_ending(segment);
        if let Some(captures) = task_regex().captures(line) {
            // Capture group 0 (the whole match) is guaranteed to be present
            // whenever `captures()` returns `Some` — a regex-crate invariant,
            // not a value derived from (untrusted) note content.
            let full = captures
                .get(0)
                .expect("capture group 0 always exists on a match");
            let status_char = captures
                .name("marker")
                .and_then(|marker| marker.as_str().chars().next())
                .unwrap_or(' ');
            let content = captures
                .name("content")
                .map(|content| content.as_str())
                .unwrap_or_default();
            let metadata = parse_task_metadata(content);

            tasks.push(Task {
                status_char,
                status_group: statuses.resolve_group(status_char),
                content: metadata.cleaned_content,
                position: source_position(
                    body,
                    &line_starts,
                    offset + full.start(),
                    full.end() - full.start(),
                ),
                inline_fields: metadata.inline_fields,
                content_hash: Some(blake3::hash(line.as_bytes()).to_hex().to_string()),
                mark: offset + captures.name("marker").map_or(0, |marker| marker.start()),
                source: line.to_string(),
            });
        }

        offset = line_end;
    }

    tasks
}

fn parse_task_metadata(content: &str) -> TaskMetadata {
    let mut inline_fields = HashMap::new();
    let mut cleaned = String::new();
    let mut scanner = InlineFieldScanner::new(content);
    let mut index = 0;

    while index < content.len() {
        let current = content[index..].chars().next().unwrap_or_default();
        if current == '[' && !content[index..].starts_with("[[") {
            if let Some((end, key, value)) = scanner.field_at(index) {
                inline_fields.insert(key, value);
                if !cleaned.ends_with(' ') && !cleaned.is_empty() {
                    cleaned.push(' ');
                }
                index = end;
                continue;
            }
        }

        cleaned.push(current);
        index += current.len_utf8().max(1);
    }

    TaskMetadata {
        inline_fields,
        cleaned_content: normalize_whitespace(&cleaned),
    }
}

fn task_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(?P<indent>\s*)- \[(?P<marker>.)\] (?P<content>.*)$")
            .expect("valid task regex")
    })
}
