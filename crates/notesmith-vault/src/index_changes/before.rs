//! How `parse_note` and the index found links, tags and inline fields before #326, with regular expressions, and what it made
//! of the properties. Only what compares both uses it, and it can go with that. All that finds something in the text takes one without its
//! properties, and places count from its start.

use crate::parser::{InlineFieldScanner, Positions, find_code_block_ranges, overlaps_excluded};
use notesmith_core::{Frontmatter, InlineField, Link, LinkType, SourcePosition};
use regex::Regex;
use serde_yaml::Value;
use std::{ops::Range, sync::OnceLock};

/// Where the properties ended.
pub fn extract_frontmatter(content: &str) -> (Option<String>, &str) {
    let mut lines = content.split_inclusive('\n');
    let Some(first_line) = lines.next() else {
        return (None, content);
    };
    if trim_line_ending(first_line) != "---" {
        return (None, content);
    }

    let mut offset = first_line.len();
    for line in lines {
        let line_start = offset;
        offset += line.len();
        if trim_line_ending(line) == "---" {
            let raw = content[first_line.len()..line_start]
                .trim_end_matches(['\r', '\n'])
                .to_string();
            return (Some(raw), &content[offset..]);
        }
    }

    (None, content)
}

fn trim_line_ending(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

/// Those of YAML that could be read.
pub fn parse_properties(yaml: &str) -> Option<Frontmatter> {
    serde_yaml::from_str(yaml).ok()
}

/// Only the texts in a list called `tags` were some.
pub fn tags_of_properties(properties: &Frontmatter) -> Vec<String> {
    let tags = properties.fields.get("tags").and_then(Value::as_sequence);
    let tags = tags.into_iter().flatten();
    tags.filter_map(|it| Some(it.as_str()?.to_string()))
        .collect()
}

/// The file and the text of each link in the texts of a property.
pub fn links_of_property(value: &Value, found: &mut Vec<[String; 2]>) {
    match value {
        Value::String(text) => {
            static REGEX: OnceLock<Regex> = OnceLock::new();
            let regex = REGEX
                .get_or_init(|| Regex::new(r"\[\[([^\]]+)\]\]").expect("valid wikilink regex"));
            for captures in regex.captures_iter(text) {
                let inner = captures[1].trim();
                let (target, alias) = inner.split_once('|').unwrap_or((inner, ""));
                let target = target.split('#').next().unwrap_or_default().trim();
                if !target.is_empty() {
                    found.push([target.to_string(), alias.trim().to_string()]);
                }
            }
        }
        Value::Sequence(items) => items.iter().for_each(|it| links_of_property(it, found)),
        Value::Mapping(entries) => {
            let values = entries.iter().map(|(_, value)| value);
            values.for_each(|it| links_of_property(it, found));
        }
        _ => {}
    }
}

/// As the index had them.
pub fn parse_links(body: &str) -> Vec<Link> {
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
                is_markdown: false,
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

/// As the index had them.
pub fn parse_embeds(body: &str) -> Vec<Link> {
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
                is_markdown: false,
                position: positions.at(full.start(), full.end() - full.start()),
            })
        })
        .collect()
}

/// As the index had them.
pub fn parse_inline_fields(body: &str) -> Vec<InlineField> {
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

/// As the index had them.
pub fn parse_markdown_links(body: &str) -> Vec<Link> {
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
                is_markdown: true,
                position: positions.at(full.start(), full.end() - full.start()),
            })
        })
        .collect()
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

/// Without their `#`, and where they are with it.
pub fn parse_tags(body: &str) -> Vec<(String, SourcePosition)> {
    let excluded = find_code_block_ranges(body);
    let mut positions = Positions::new(body);
    let mut tags = Vec::new();
    for captures in tag_regex().captures_iter(body) {
        let (Some(full), Some(tag)) = (captures.get(0), captures.name("tag")) else {
            continue;
        };
        if !overlaps_excluded(full.start(), full.end(), &excluded) {
            let position = positions.at(tag.start() - 1, tag.len() + 1);
            tags.push((tag.as_str().to_string(), position));
        }
    }
    tags
}

fn tag_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"(?m)(^|[\s(])#(?P<tag>[A-Za-z][A-Za-z0-9/_-]*)").expect("valid tag regex")
    })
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
