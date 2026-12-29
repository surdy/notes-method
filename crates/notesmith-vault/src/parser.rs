use crate::frontmatter::extract_frontmatter;
use notesmith_core::{
    Block, InlineField, Link, LinkType, Note, SourcePosition, Task, TaskStatusMap, VaultName,
    VaultPath,
};
use regex::Regex;
use std::{collections::HashMap, ops::Range, sync::OnceLock};

#[derive(Debug, Default, Clone)]
struct TaskMetadata {
    inline_fields: HashMap<String, String>,
    cleaned_content: String,
}

/// The groups of the tasks are those of the default statuses. The index asks for those of the vault
/// itself. Who gives them out otherwise needs [`parse_note_with`].
pub fn parse_note(vault_name: &VaultName, path: &VaultPath, content: &str) -> Note {
    parse_note_with(vault_name, path, content, &TaskStatusMap::default())
}

/// [`parse_note`] with the task statuses of the vault.
pub fn parse_note_with(
    vault_name: &VaultName,
    path: &VaultPath,
    content: &str,
    statuses: &TaskStatusMap,
) -> Note {
    let (raw_frontmatter, body) = extract_frontmatter(content);
    let frontmatter = raw_frontmatter
        .as_deref()
        .and_then(|yaml| serde_yaml::from_str(yaml).ok());
    let mut links = parse_links(body);
    links.extend(parse_embeds(body));
    links.extend(parse_markdown_links(body));
    links.sort_by_key(|link| link.position.offset);

    Note {
        vault: vault_name.clone(),
        path: path.clone(),
        frontmatter,
        raw_frontmatter,
        body: body.to_string(),
        links,
        inline_fields: parse_inline_fields(body),
        tasks: parse_tasks(body, statuses),
        blocks: parse_blocks(body),
        hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
    }
}

pub(crate) fn find_code_block_ranges(body: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut offset = 0;
    let mut active_fence: Option<(usize, char, usize)> = None;

    for segment in body.split_inclusive('\n') {
        let line_start = offset;
        let line_end = offset + segment.len();
        let trimmed = trim_line_ending(segment).trim_start_matches([' ', '\t']);

        if let Some((fence_start, marker, len)) = active_fence {
            if is_fence_delimiter(trimmed, marker, len) {
                ranges.push(fence_start..line_end);
                active_fence = None;
            }
        } else if let Some((marker, len)) = parse_fence_start(trimmed) {
            active_fence = Some((line_start, marker, len));
        }

        offset = line_end;
    }

    if let Some((fence_start, _, _)) = active_fence {
        ranges.push(fence_start..body.len());
    }

    let mut inline_ranges = find_inline_code_ranges(body, &ranges);
    ranges.append(&mut inline_ranges);
    ranges.sort_by_key(|range| range.start);
    merge_ranges(&ranges)
}

fn parse_links(body: &str) -> Vec<Link> {
    let excluded = find_code_block_ranges(body);
    parse_links_excluding(body, &excluded)
}

fn parse_links_excluding(body: &str, excluded: &[Range<usize>]) -> Vec<Link> {
    let mut positions = Positions::new(body);
    let mut comments = Comments::new(body, excluded);
    wikilink_regex()
        .captures_iter(body)
        .filter_map(|captures| {
            let full = captures.get(0)?;
            if comments.end_in(full.range()) {
                return None;
            }
            if overlaps_excluded(full.start(), full.end(), excluded) {
                return None;
            }
            if full.start() > 0 && body.as_bytes()[full.start() - 1] == b'!' {
                return None;
            }

            let inner = captures.get(1)?.as_str();
            let (target, display_text) = inner
                .split_once('|')
                .map_or((inner.trim(), None), |(target, alias)| {
                    (target.trim(), Some(alias.trim().to_string()))
                });
            let (link_type, parsed_target) = classify_wikilink(target);

            Some(Link {
                link_type,
                target: parsed_target,
                display_text,
                position: positions.at(full.start(), full.end() - full.start()),
            })
        })
        .collect()
}

/// Finds the wikilinks that Obsidian does not see, because a comment ends inside of them: in
/// `%%a [[b%%c]]` the comment is `a [[b`. Without a comment before it, `[[b%%c]]` is a link.
///
/// Only for comments that begin on the line of the link. Links that are in a comment as a whole
/// are still taken for links, as everywhere in this parser.
struct Comments<'a> {
    body: &'a [u8],
    /// Code, in which `%%` is text. Sorted.
    code: &'a [Range<usize>],
    /// Up to where the marks are read.
    at: usize,
    /// Whether a comment has begun and not ended there.
    open: bool,
}

impl<'a> Comments<'a> {
    fn new(body: &'a str, code: &'a [Range<usize>]) -> Self {
        Self {
            body: body.as_bytes(),
            code,
            at: 0,
            open: false,
        }
    }

    /// Whether a comment ends inside `link`. The links must come in their order.
    fn end_in(&mut self, link: Range<usize>) -> bool {
        self.read(link.start, false);
        if self.open && self.read(link.end, true) {
            return true;
        }
        // The marks in a link are part of it.
        self.at = self.at.max(link.end);
        false
    }

    /// Reads the marks up to `end`, or only the rest of the open comment. Whether that ended at
    /// a mark.
    fn read(&mut self, end: usize, only_comment: bool) -> bool {
        while self.at < end && (self.open || !only_comment) {
            while self.code.first().is_some_and(|code| code.end <= self.at) {
                self.code = &self.code[1..];
            }
            match self.code.first() {
                Some(code) if code.start <= self.at => {
                    // A fence ends the line, too, and code within a line does not.
                    self.open &= !self.body[self.at..code.end].contains(&b'\n');
                    self.at = code.end;
                    continue;
                }
                _ => {}
            }
            if self.body[self.at] == b'\n' {
                self.open = false;
            } else if self.body[self.at..].starts_with(b"%%") {
                self.open = !self.open;
                self.at += 2;
                if only_comment {
                    return true;
                }
                continue;
            }
            self.at += 1;
        }
        false
    }
}

fn parse_embeds(body: &str) -> Vec<Link> {
    let excluded = find_code_block_ranges(body);
    let mut positions = Positions::new(body);

    embed_regex()
        .captures_iter(body)
        .filter_map(|captures| {
            let full = captures.get(0)?;
            if overlaps_excluded(full.start(), full.end(), &excluded) {
                return None;
            }

            let inner = captures.get(1)?.as_str().trim();
            let (target, display_text) = inner
                .split_once('|')
                .map_or((inner.to_string(), None), |(target, alias)| {
                    (target.trim().to_string(), Some(alias.trim().to_string()))
                });

            Some(Link {
                link_type: LinkType::Embed,
                target,
                display_text,
                position: positions.at(full.start(), full.end() - full.start()),
            })
        })
        .collect()
}

fn parse_inline_fields(body: &str) -> Vec<InlineField> {
    let excluded = find_code_block_ranges(body);
    let mut excluded = excluded.as_slice();
    let mut positions = Positions::new(body);
    let mut fields = Vec::new();
    let mut scanner = InlineFieldScanner::new(body);
    let mut index = 0;

    while index < body.len() {
        while excluded.first().is_some_and(|range| range.end <= index) {
            excluded = &excluded[1..];
        }
        if let Some(range) = excluded.first()
            && range.start <= index
        {
            index = range.end;
            continue;
        }

        let current = body[index..].chars().next().unwrap_or_default();
        if current == '['
            && !body[index..].starts_with("[[")
            && !(index > 0 && body.as_bytes()[index - 1] == b'!')
        {
            if let Some((end, key, value)) = scanner.field_at(index) {
                fields.push(InlineField {
                    key,
                    value,
                    position: positions.at(index, end - index),
                });
                index = end;
                continue;
            }
        }

        index += current.len_utf8().max(1);
    }

    fields
}

pub(crate) fn parse_tasks(body: &str, statuses: &TaskStatusMap) -> Vec<Task> {
    let excluded = find_code_block_ranges(body);
    let mut positions = Positions::new(body);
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
                position: positions.at(offset + full.start(), full.end() - full.start()),
                inline_fields: metadata.inline_fields,
                content_hash: Some(blake3::hash(line.as_bytes()).to_hex().to_string()),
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

fn parse_blocks(body: &str) -> Vec<Block> {
    let excluded = find_code_block_ranges(body);
    let mut positions = Positions::new(body);
    let mut blocks = Vec::new();
    let mut offset = 0;

    for segment in body.split_inclusive('\n') {
        let line_end = offset + segment.len();
        if overlaps_excluded(offset, line_end, &excluded) {
            offset = line_end;
            continue;
        }

        let line = trim_line_ending(segment);
        if line.trim().is_empty() {
            offset = line_end;
            continue;
        }

        let (block_id, content) = block_id_regex()
            .captures(line)
            .and_then(|captures| {
                let full = captures.get(0)?;
                let block_id = captures.get(1)?.as_str().to_string();
                let content = line[..full.start()].trim_end().to_string();
                Some((Some(block_id), content))
            })
            .unwrap_or_else(|| (None, line.to_string()));

        blocks.push(Block {
            content,
            block_id,
            position: positions.at(offset, line.len()),
        });

        offset = line_end;
    }

    blocks
}

fn parse_markdown_links(body: &str) -> Vec<Link> {
    let excluded = find_code_block_ranges(body);
    let mut positions = Positions::new(body);

    markdown_link_regex()
        .captures_iter(body)
        .filter_map(|captures| {
            let full = captures.get(0)?;
            if overlaps_excluded(full.start(), full.end(), &excluded) {
                return None;
            }
            if full.start() > 0 && body.as_bytes()[full.start() - 1] == b'!' {
                return None;
            }

            let text = captures.name("text")?.as_str().to_string();
            let target = captures.name("target")?.as_str().to_string();
            let link_type = if target.starts_with("http://") || target.starts_with("https://") {
                LinkType::ExternalLink
            } else {
                LinkType::MarkdownLink
            };

            Some(Link {
                link_type,
                target,
                display_text: Some(text),
                position: positions.at(full.start(), full.end() - full.start()),
            })
        })
        .collect()
}

/// Reads `[key:: value]`, whose value may contain wikilinks.
///
/// From each `[` it is a search for the `]` on the same line that is not in a wikilink.
/// Searching from every one of them takes quadratic time for a line such as `^[^[^[`, so this
/// answers all of a line's searches in one pass from its end, when the first is asked for.
pub(crate) struct InlineFieldScanner<'a> {
    text: &'a str,
    /// The line that the tables are for.
    line: Range<usize>,
    /// For each position in the line, relative to its start, what a search beginning there
    /// finds. `NONE` if nothing. Empty if there cannot be a field in the line.
    tables: Vec<FieldSearch>,
}

#[derive(Clone, Copy)]
struct FieldSearch {
    /// The `]` that ends the field, outside of wikilinks.
    close: usize,
    /// Just behind the `]]` that ends the wikilink around this position.
    after_wikilink: usize,
    /// The next `::`.
    separator: usize,
}

const NONE: usize = usize::MAX;

impl<'a> InlineFieldScanner<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            line: 0..0,
            tables: Vec::new(),
        }
    }

    /// The end, key and value of the field that begins with the `[` at `start`.
    pub(crate) fn field_at(&mut self, start: usize) -> Option<(usize, String, String)> {
        if !self.line.contains(&start) {
            self.scan_line_from(start);
        }
        let search = self.tables.get(start + 1 - self.line.start)?;
        if search.close == NONE || search.separator == NONE {
            return None;
        }
        let close = self.line.start + search.close;
        let separator = self.line.start + search.separator;
        if separator + 2 > close {
            return None;
        }
        let key = self.text[start + 1..separator].trim();
        if key.is_empty() {
            return None;
        }
        let value = self.text[separator + 2..close].trim();
        Some((close + 1, key.to_string(), value.to_string()))
    }

    /// Fills the tables for the rest of the line. Fields are asked for in order, so nothing
    /// before `start` is needed again.
    fn scan_line_from(&mut self, start: usize) {
        let rest = &self.text[start..];
        let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
        self.line = start..start + line.len();
        self.tables.clear();
        if !line.contains("::") || !line.contains(']') {
            return;
        }

        let nothing = FieldSearch {
            close: NONE,
            after_wikilink: NONE,
            separator: NONE,
        };
        // One more for the end of the line, where a search finds nothing.
        self.tables.resize(line.len() + 1, nothing);
        let bytes = line.as_bytes();
        for index in (0..bytes.len()).rev() {
            let next = self.tables[index + 1];
            let pair = bytes.get(index + 1) == Some(&bytes[index]);
            self.tables[index] = match bytes[index] {
                b'[' if pair => {
                    let inside = self.tables[index + 2].after_wikilink;
                    let behind = self.tables.get(inside).copied().unwrap_or(nothing);
                    FieldSearch {
                        separator: next.separator,
                        ..behind
                    }
                }
                b']' => FieldSearch {
                    close: index,
                    after_wikilink: if pair { index + 2 } else { next.after_wikilink },
                    ..next
                },
                b':' if pair => FieldSearch {
                    separator: index,
                    ..next
                },
                _ => next,
            };
        }
    }
}

fn classify_wikilink(target: &str) -> (LinkType, String) {
    if let Some(anchor) = target.strip_prefix('#') {
        return (LinkType::Anchor, anchor.to_string());
    }
    if let Some((base, fragment)) = target.split_once('#') {
        if fragment.starts_with('^') {
            return (LinkType::BlockRef, base.trim().to_string());
        }
        return (LinkType::HeadingRef, base.trim().to_string());
    }
    (LinkType::WikiLink, target.to_string())
}

/// Finds the lines and columns of offsets.
struct Positions<'a> {
    body: &'a str,
    line_starts: Vec<usize>,
    /// The offset that was asked for last, and its column. The next one is mostly behind it, and
    /// a line can be as long as the note, so its characters are not counted again.
    last: (usize, usize),
}

impl<'a> Positions<'a> {
    fn new(body: &'a str) -> Self {
        Self {
            body,
            line_starts: line_starts(body),
            last: (0, 1),
        }
    }

    fn at(&mut self, offset: usize, length: usize) -> SourcePosition {
        let line = self.line_starts.partition_point(|start| *start <= offset);
        let line_start = self.line_starts[line - 1];
        let (from, column) = if (line_start..=offset).contains(&self.last.0) {
            self.last
        } else {
            (line_start, 1)
        };
        let column = column + self.body[from..offset].chars().count();
        self.last = (offset, column);
        SourcePosition::new(line, column, offset, length)
    }
}

fn line_starts(body: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        body.char_indices()
            .filter_map(|(index, ch)| (ch == '\n' && index + 1 < body.len()).then_some(index + 1)),
    );
    starts
}

fn parse_fence_start(line: &str) -> Option<(char, usize)> {
    let marker = line.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = line.chars().take_while(|ch| *ch == marker).count();
    (len >= 3).then_some((marker, len))
}

fn is_fence_delimiter(line: &str, marker: char, len: usize) -> bool {
    let run = line.chars().take_while(|ch| *ch == marker).count();
    run >= len && line[run..].trim().is_empty()
}

/// `excluded` is sorted.
fn find_inline_code_ranges(body: &str, mut excluded: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut active: Option<(usize, usize)> = None;
    let mut index = 0;

    while index < body.len() {
        while excluded.first().is_some_and(|range| range.end <= index) {
            excluded = &excluded[1..];
        }
        if let Some(range) = excluded.first()
            && range.start <= index
        {
            index = range.end;
            continue;
        }

        if body.as_bytes()[index] == b'`' {
            let run = body[index..]
                .bytes()
                .take_while(|byte| *byte == b'`')
                .count();
            if let Some((start, delimiter_len)) = active {
                if delimiter_len == run {
                    ranges.push(start..index + run);
                    active = None;
                }
            } else {
                active = Some((index, run));
            }
            index += run;
            continue;
        }

        index += body[index..].chars().next().map_or(1, char::len_utf8);
    }

    ranges
}

fn merge_ranges(ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut() {
            if range.start <= last.end {
                last.end = last.end.max(range.end);
                continue;
            }
        }
        merged.push(range.clone());
    }
    merged
}

/// `excluded` is sorted, and its ranges do not overlap.
fn overlaps_excluded(start: usize, end: usize, excluded: &[Range<usize>]) -> bool {
    let next = excluded.partition_point(|range| range.end <= start);
    excluded.get(next).is_some_and(|range| range.start < end)
}

fn trim_line_ending(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

pub(crate) fn normalize_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn wikilink_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\[\[([^\]]+)\]\]").expect("valid wikilink regex"))
}

fn embed_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"!\[\[([^\]]+)\]\]").expect("valid embed regex"))
}

fn markdown_link_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r#"\[(?P<text>[^\]\n]+)\]\((?P<target>[^)\s]+)(?:\s+"[^"]*")?\)"#)
            .expect("valid markdown link regex")
    })
}

fn task_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(?P<indent>\s*)- \[(?P<marker>.)\] (?P<content>.*)$")
            .expect("valid task regex")
    })
}

fn block_id_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\^([a-zA-Z0-9-]+)\s*$").expect("valid block id regex"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notesmith_core::StatusGroup;

    #[test]
    fn parse_note_populates_note_metadata() {
        let vault = VaultName::new("test");
        let path = VaultPath::new("Inbox/note.md");
        let note = parse_note(&vault, &path, "# Hello");

        assert_eq!(note.vault, vault);
        assert_eq!(note.path, path);
        assert_eq!(
            note.hash,
            blake3::hash("# Hello".as_bytes()).to_hex().to_string()
        );
    }

    #[test]
    fn parse_wikilink_simple() {
        let links = parse_links("See [[Acme Corp]] for details");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "Acme Corp");
        assert_eq!(links[0].link_type, LinkType::WikiLink);
        assert!(links[0].display_text.is_none());
    }

    #[test]
    fn parse_wikilink_with_alias() {
        let links = parse_links("See [[Acme Corp|Acme]] for details");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "Acme Corp");
        assert_eq!(links[0].display_text, Some("Acme".to_string()));
    }

    #[test]
    fn a_wikilink_in_which_a_comment_ends_is_none() {
        let targets = |body: &str| -> Vec<String> {
            let links = parse_links(body);
            links.into_iter().map(|link| link.target).collect()
        };
        // Obsidian has no link in these.
        for body in ["Go %%to [[Harb%%our]] now", "%%a [[b|c%%d]] e"] {
            assert_eq!(targets(body), [""; 0], "{body}");
        }
        for (body, expected) in [
            // No comment is open, so the marks are part of the link.
            ("Go to [[Harbour|the %% to check %% place]] now.", "Harbour"),
            ("[[b%%c]]", "b%%c"),
            ("[[b|%%]] [[c%%d]]", "b c%%d"),
            ("%%a%% [[b%%c]]", "b%%c"),
            ("%%%%[[b%%c]]", "b%%c"),
            ("`%%` [[b%%c]]", "b%%c"),
            ("%% `%%` ```x``` [[b%%c]] [[d%%e]]", "d%%e"),
            ("a %%b\n[[c%%d]]", "c%%d"),
            ("a %%b\n```\nx\n```\n[[c%%d]]", "c%%d"),
            ("50 % [[b%%c]]", "b%%c"),
            // A comment is open and does not end in the link.
            ("%%a [[b]]%% [[c]]", "b c"),
            ("%%a [[b\nc]]", "b\nc"),
            // The rest of the link is text, and can open the next comment.
            ("%%a [[b%%c]] [[d%%e]]", "d%%e"),
            ("%%a [[b%%c%%]] [[d%%e]] [[f]]", "f"),
            ("ä %%ö [[ü%%]] 🦀 [[é]]", "é"),
        ] {
            assert_eq!(targets(body).join(" "), expected, "{body}");
        }
    }

    #[test]
    fn many_comments_take_time_that_grows_with_the_text() {
        let body = "`a` %%b [[c%%d]] [[e|%%]]\n".repeat(40_000);
        let started = std::time::Instant::now();
        assert_eq!(parse_links(&body).len(), 40_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn parse_wikilink_with_heading() {
        let links = parse_links("See [[Note#Section]] for details");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "Note");
        assert_eq!(links[0].link_type, LinkType::HeadingRef);
    }

    #[test]
    fn parse_wikilink_with_block_ref() {
        let links = parse_links("See [[Note#^abc123]] for details");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "Note");
        assert_eq!(links[0].link_type, LinkType::BlockRef);
    }

    #[test]
    fn parse_wikilink_same_doc_anchor() {
        let links = parse_links("See [[#Heading]] above");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].link_type, LinkType::Anchor);
    }

    #[test]
    fn parse_embed() {
        let links = parse_embeds("![[image.png]]");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].link_type, LinkType::Embed);
        assert_eq!(links[0].target, "image.png");
    }

    #[test]
    fn parse_inline_field_basic() {
        let fields = parse_inline_fields("Some text [customer:: [[Acme Corp]]] more text");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].key, "customer");
        assert_eq!(fields[0].value, "[[Acme Corp]]");
    }

    #[test]
    fn parse_task_all_statuses() {
        let body = "- [ ] Todo\n- [/] In progress\n- [b] Blocked\n- [w] Waiting\n- [h] On hold\n- [x] Done\n- [-] Cancelled";
        let tasks = parse_tasks(body, &TaskStatusMap::default());
        assert_eq!(tasks.len(), 7);
        assert_eq!(tasks[0].status_char, ' ');
        assert_eq!(tasks[1].status_char, '/');
        assert_eq!(tasks[2].status_char, 'b');
        assert_eq!(tasks[3].status_char, 'w');
        assert_eq!(tasks[4].status_char, 'h');
        assert_eq!(tasks[5].status_char, 'x');
        assert_eq!(tasks[6].status_char, '-');
        assert_eq!(tasks[0].status_group, StatusGroup::Open);
        assert_eq!(tasks[5].status_group, StatusGroup::Done);
        assert_eq!(tasks[6].status_group, StatusGroup::Done);
    }

    #[test]
    fn parse_task_extracts_inline_fields() {
        let body = "- [ ] Plan rollout [customer:: [[Acme Corp]]] [due:: 2025-03-15]";
        let tasks = parse_tasks(body, &TaskStatusMap::default());
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].content, "Plan rollout");
        assert_eq!(
            tasks[0].inline_fields.get("customer"),
            Some(&"[[Acme Corp]]".to_string())
        );
        assert_eq!(
            tasks[0].inline_fields.get("due"),
            Some(&"2025-03-15".to_string())
        );
    }

    #[test]
    fn parse_task_keeps_non_field_metadata_in_content() {
        let body = "- [ ] Something 📅 2025-03-15 🔼";
        let tasks = parse_tasks(body, &TaskStatusMap::default());
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].content, "Something 📅 2025-03-15 🔼");
    }

    #[test]
    fn parse_block_reference() {
        let body = "Some paragraph text ^abc123\n\nAnother paragraph";
        let blocks = parse_blocks(body);
        let with_id: Vec<_> = blocks.iter().filter(|b| b.block_id.is_some()).collect();
        assert_eq!(with_id.len(), 1);
        assert_eq!(with_id[0].block_id.as_deref(), Some("abc123"));
    }

    #[test]
    fn parse_external_link() {
        let links =
            parse_markdown_links("Check [Google](https://google.com) and [Docs](https://docs.rs)");
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].target, "https://google.com");
        assert_eq!(links[0].display_text, Some("Google".to_string()));
        assert_eq!(links[0].link_type, LinkType::ExternalLink);
    }

    #[test]
    fn code_block_exclusion() {
        let body = "[[real link]]\n```\n[[fake link]]\n```\n[[another real]]";
        let excluded = find_code_block_ranges(body);
        assert!(!excluded.is_empty());
        let links = parse_links_excluding(body, &excluded);
        let targets: Vec<_> = links.iter().map(|l| l.target.as_str()).collect();
        assert!(targets.contains(&"real link"));
        assert!(targets.contains(&"another real"));
        assert!(!targets.contains(&"fake link"));
    }

    /// The search from every `[` that `InlineFieldScanner` does in one pass.
    fn field_by_search(text: &str, start: usize) -> Option<(usize, String, String)> {
        let mut index = start + 1;
        let mut wikilinks = 0;
        loop {
            let rest = &text[index..];
            let next = rest.chars().next()?;
            if rest.starts_with("[[") {
                wikilinks += 1;
                index += 2;
            } else if wikilinks > 0 && rest.starts_with("]]") {
                wikilinks -= 1;
                index += 2;
            } else if next == '\n' {
                return None;
            } else if next == ']' && wikilinks == 0 {
                let (key, value) = text[start + 1..index].split_once("::")?;
                let key = key.trim();
                return (!key.is_empty())
                    .then(|| (index + 1, key.to_string(), value.trim().to_string()));
            } else {
                index += next.len_utf8();
            }
        }
    }

    #[test]
    fn inline_fields_are_those_that_a_search_from_every_bracket_finds() {
        const PARTS: [&str; 12] = [
            "[", "[", "]", "]", "[[", "]]", "::", ":", "a", " ", "\u{e9}", "\n",
        ];
        let mut random = 1u32;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..24 {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                text.push_str(PARTS[(random >> 16) as usize % PARTS.len()]);
            }
            let mut scanner = InlineFieldScanner::new(&text);
            for (start, _) in text.match_indices('[') {
                assert_eq!(
                    scanner.field_at(start),
                    field_by_search(&text, start),
                    "at {start} in {text:?}"
                );
            }
        }
    }

    /// Each `[` was searched from to the end of the line, for minutes in all.
    #[test]
    fn many_open_brackets_take_linear_time() {
        let started = std::time::Instant::now();
        for part in ["^[", "a [b ", "[k:: ", "[[a [k:: "] {
            for close in ["", "]"] {
                let line = part.repeat(40_000) + &close.repeat(40_000);
                parse_note(&VaultName::new("v"), &VaultPath::new("a.md"), &line);
                parse_tasks(&format!("- [ ] {line}"), &TaskStatusMap::default());
            }
        }
        assert!(started.elapsed().as_secs() < 30);
    }

    /// How many times as long `work` takes for eight times as many of `part`: about 8 if it
    /// reads each a fixed number of times, and about 64 if it reads all of them for each.
    fn growth(part: &str, work: impl Fn(&str)) -> f64 {
        let time = |count: usize| {
            let body = part.repeat(count);
            // The machine may be busy with something else during one of them.
            let times = (0..5).map(|_| {
                let started = std::time::Instant::now();
                work(&body);
                started.elapsed()
            });
            times.min().unwrap().as_secs_f64()
        };
        time(16_000) / time(2_000)
    }

    #[test]
    fn the_time_for_a_note_grows_with_its_size_and_not_faster() {
        for part in [
            "[a:: b] ",
            "[[a]] ![[b]] [c](d) ",
            "`a` ",
            "`a` [b:: c] [[d]] ![[e]] [f](g)\n",
            "- [ ] a `b`\n",
            "```\na\n```\nb\n",
        ] {
            let growth = growth(part, |body| {
                parse_note(&VaultName::new("v"), &VaultPath::new("a.md"), body);
            });
            assert!(growth < 25.0, "{part:?}: {growth}");
        }
        // To count characters is so fast that the rest of the parser hides it here.
        let growth = growth("[a:: b] ", |body| {
            let mut positions = Positions::new(body);
            for offset in (0..body.len()).step_by(8) {
                std::hint::black_box(positions.at(offset, 7));
            }
        });
        assert!(growth < 25.0, "positions: {growth}");
    }

    #[test]
    fn many_items_on_a_line_have_their_own_columns() {
        let part = "\u{e9}[a:: b]`[x:: y]`[[c]]![[d]] [e](f)\n";
        let body = [part.trim_end(), part, "\n", part].concat();
        let note = parse_note(&VaultName::new("v"), &VaultPath::new("a.md"), &body);
        let links = note.links.iter().map(|link| link.position);
        let fields = note.inline_fields.iter().map(|field| field.position);
        let positions: Vec<_> = links.chain(fields).collect();
        assert_eq!(positions.len(), 9 + 3);
        for position in positions {
            let before = &body[..position.offset];
            let line_start = before.rfind('\n').map_or(0, |end| end + 1);
            assert_eq!(position.line, before.matches('\n').count() + 1);
            assert_eq!(position.column, before[line_start..].chars().count() + 1);
        }
    }
}
