//! Tasks, inline fields, links, tags and blocks from the tree of `notesmith-ofm`. [`parse_note`](crate::parse_note), and so the index
//! and all lists, has them from here, and so have the page of a note and everything that changes the status of a task. What differs from the regular expressions of before, and why, is in `tests/syntax.rs` and in "The adapter" of
//! `plans/ofm-parser-design.md`.

use crate::parser::{InlineFieldScanner, normalize_whitespace};
use notesmith_core::{
    Block, InlineField, Link, LinkType, Note, SourcePosition, Task, TaskStatusMap,
};
use notesmith_ofm::{Document, Kind, NoFiles, NodeId, Refusal, metadata};
use std::{collections::HashMap, ops::Range};

/// What Notesmith has to know of a note, besides what Obsidian knows.
#[derive(Debug, Clone, PartialEq)]
pub struct Extracted {
    /// In the order of the note.
    pub tasks: Vec<PlacedTask>,
    /// Those of tasks too. In the order of the note. Unlike in a `Note`, positions count from the start of the file.
    pub inline_fields: Vec<InlineField>,
}

/// A task, and where it stands in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedTask {
    /// The position is that of its line. Unlike in a `Note`, it counts from the start of the file.
    pub task: Task,
    /// The character in the box, in bytes of the file, which is all that a change of the status replaces. The brackets are right
    /// beside it. No two tasks have the same, also if they are on one line.
    pub mark: Range<usize>,
    /// Its line, or its part of it if there are several on one line. All parts of a line are the line, and none is there twice.
    pub source: Range<usize>,
    /// How many tasks of the note have a line like this one, with itself. [`mark_of`] needs it.
    pub alike: usize,
    /// The innermost task that it is in, by its place in the list.
    pub parent: Option<usize>,
}

/// Finds them in the tree of a note. Takes time and memory that grow with its length.
pub fn extract(note: &Document, statuses: &TaskStatusMap) -> Extracted {
    let source = note.source(note.root());
    let mut lines = Lines::new(source);
    let fields = Fields::new(note, source);
    let marks: Vec<(Range<usize>, Range<usize>)> = marks(note).collect();

    let mut tasks: Vec<PlacedTask> = Vec::with_capacity(marks.len());
    // The tasks around the next one, and where they end.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut hash = (usize::MAX, String::new());
    let mut last_line = usize::MAX;
    for (index, (item, mark)) in marks.iter().enumerate() {
        while open.last().is_some_and(|(_, end)| *end <= item.start) {
            open.pop();
        }
        let line = lines.at(mark.start);
        let text = source.get(line.range.clone()).unwrap_or_default();
        if hash.0 != line.range.start {
            hash = (line.range.start, hash_of(text));
        }
        // One that starts on the same line has its own text.
        let next = marks.get(index + 1).map(|(item, _)| item.start);
        let end = next.map_or(line.range.end, |next| next.min(line.range.end));
        // Behind the `]`. White space at the start does not count.
        let start = (mark.end + 1).min(end);
        let status_char = source
            .get(mark.clone())
            .unwrap_or_default()
            .chars()
            .next()
            .unwrap_or(' ');
        let (content, inline_fields) = fields.taken_out_of(start..end);
        let is_first = std::mem::replace(&mut last_line, line.range.start) != line.range.start;
        let from = if is_first {
            line.range.start
        } else {
            item.start
        };
        tasks.push(PlacedTask {
            task: Task {
                status_char,
                status_group: statuses.resolve_group(status_char),
                content,
                position: SourcePosition::new(line.number, 1, line.range.start, text.len()),
                inline_fields,
                content_hash: Some(hash.1.clone()),
                mark: mark.start,
                source: String::new(),
            },
            mark: mark.clone(),
            source: from..end,
            alike: 0,
            parent: open.last().map(|(index, _)| *index),
        });
        open.push((index, item.end));
    }
    let mut alike: HashMap<Option<String>, usize> = HashMap::new();
    for it in &tasks {
        *alike.entry(it.task.content_hash.clone()).or_default() += 1;
    }
    for it in &mut tasks {
        it.alike = alike.get(&it.task.content_hash).copied().unwrap_or(1);
    }
    Extracted {
        tasks,
        inline_fields: fields.placed(source),
    }
}

/// What a note names, and what can be named in it. All in the order of the note, and positions count from the start of the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct References {
    /// Embeds too. Those in properties are not here.
    pub links: Vec<Link>,
    /// Those in properties are not here.
    pub tags: Vec<PlacedTag>,
    /// The blocks with an id.
    pub blocks: Vec<Block>,
}

/// A tag, and where it stands in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedTag {
    /// Without its `#`.
    pub tag: String,
    /// With its `#`.
    pub position: SourcePosition,
}

/// Finds them. Which links lead into the vault, and what they say, is what Obsidian has for them. A Markdown link to anywhere else is
/// Notesmith's own, and has its address as it stands in the note. `path` is that of the note.
pub fn references(note: &Document, path: &str) -> Result<References, Refusal> {
    let found = metadata::extract(note, path, &NoFiles)?;
    let source = note.source(note.root());
    // No two of them start at the same place.
    let in_vault = found.links.iter().chain(&found.embeds);
    let in_vault: HashMap<usize, &str> = in_vault
        .map(|it| (it.position.start.byte as usize, &*it.link))
        .collect();
    let mut links = Vec::with_capacity(in_vault.len());
    let mut places = Places::new(source);
    for id in note.walk() {
        let kind = note.kind(id);
        if !matches!(
            kind,
            Kind::Wikilink | Kind::Embed | Kind::Link | Kind::Image
        ) {
            continue;
        }
        let part = |kind| {
            let part = note.children(id).find(|it| note.kind(*it) == kind)?;
            Some(note.source(part).to_string())
        };
        let span = note.span(id);
        let link = in_vault.get(&span.start).copied();
        let (link_type, target, display_text) = match (kind, link) {
            (Kind::Wikilink, Some(link)) => {
                let (link_type, target) = kind_of_wikilink(link);
                (link_type, target.to_string(), part(Kind::Alias))
            }
            (Kind::Embed, Some(link)) => (LinkType::Embed, link.to_string(), part(Kind::Alias)),
            (Kind::Image, Some(link)) => (
                LinkType::Embed,
                link.to_string(),
                Some(part(Kind::Alt).unwrap_or_default()),
            ),
            (Kind::Link, Some(link)) => (
                LinkType::MarkdownLink,
                link.to_string(),
                text_of_link(note, id),
            ),
            (Kind::Link, None) => (
                LinkType::ExternalLink,
                part(Kind::Destination).unwrap_or_default(),
                text_of_link(note, id),
            ),
            _ => continue,
        };
        links.push(Link {
            link_type,
            target,
            display_text,
            is_markdown: matches!(kind, Kind::Link | Kind::Image),
            position: places.at(span),
        });
    }

    let range = |it: &metadata::Position| it.start.byte as usize..it.end.byte as usize;
    let mut tags: Vec<_> = found.tags.iter().collect();
    // Those in footnotes with their text in place come last there.
    tags.sort_by_key(|it| it.position.start.byte);
    let mut places = Places::new(source);
    let tags = tags.into_iter().map(|it| PlacedTag {
        tag: it.tag.trim_start_matches('#').to_string(),
        position: places.at(range(&it.position)),
    });
    let tags = tags.collect();
    let mut blocks: Vec<_> = found.block_ids.iter().collect();
    blocks.sort_by_key(|it| it.position.start.byte);
    let mut places = Places::new(source);
    let blocks = blocks.into_iter().map(|it| {
        let place = range(&it.position);
        let text = source.get(place.clone()).unwrap_or_default().trim_end();
        let without_id = text
            .strip_suffix(it.id)
            .and_then(|it| it.strip_suffix('^'))
            .unwrap_or(text);
        Block {
            content: without_id.trim_end().to_string(),
            block_id: Some(it.id.to_string()),
            position: places.at(place),
        }
    });
    Ok(References {
        links,
        tags,
        blocks: blocks.collect(),
    })
}

/// What is in the brackets of a Markdown link, as it stands in the note.
fn text_of_link(note: &Document, id: NodeId) -> Option<String> {
    let inlines = note.children(id);
    let inlines = inlines.take_while(|it| note.kind(*it) != Kind::Destination);
    let Some(end) = inlines.last().map(|it| note.span(it).end) else {
        return Some(String::new());
    };
    let span = note.span(id);
    let text = note.source(id).get(1..end.checked_sub(span.start)?)?;
    Some(text.to_string())
}

/// A link to a part of a note counts as one to the note, and `target` is without that part.
fn kind_of_wikilink(link: &str) -> (LinkType, &str) {
    match link.split_once('#') {
        None => (LinkType::WikiLink, link),
        Some(("", part)) => (LinkType::Anchor, part),
        Some((target, part)) if part.starts_with('^') => (LinkType::BlockRef, target),
        Some((target, _)) => (LinkType::HeadingRef, target),
    }
}

/// Counts the places of its tasks, links, fields and blocks from the start of the text without properties. So it is what whoever
/// asks for a note has always got: the editor looks for the line of a task in the `body`. `content` is the whole file.
///
/// Those above the body are left out, as nobody could find them there. That is so if the properties end sooner for
/// Obsidian than for [`extract_frontmatter`](crate::extract_frontmatter).
pub fn count_from_body(note: &mut Note, content: &str) {
    let start = content.len().saturating_sub(note.body.len());
    // Of the first line of the body. A file whose properties are all of it has none there.
    let above = Lines::new(content).at(start).number - 1;
    let move_up = |position: &mut SourcePosition| {
        let is_below = position.offset >= start;
        if is_below {
            position.offset -= start;
            position.line -= above;
        }
        is_below
    };
    note.tasks.retain_mut(|task| {
        let is_below = move_up(&mut task.position);
        if is_below {
            task.mark -= start;
        }
        is_below
    });
    note.links.retain_mut(|it| move_up(&mut it.position));
    note.inline_fields
        .retain_mut(|it| move_up(&mut it.position));
    note.blocks.retain_mut(|it| move_up(&mut it.position));
}

/// Whether the task that was at this place is still there. If so, the character to replace. If not, nothing may be changed.
/// `mark` is where [`PlacedTask::mark`] starts, `hash` is the `content_hash` of its [`Task`], and `alike` is [`PlacedTask::alike`],
/// all of the same [`extract`].
///
/// What it returns is the box of a task at the same byte of the file, in a line with the same text, and there are as many tasks
/// with such a line as before. **Whenever all three are so, two tasks cannot be told apart**, however the note came to that: a line like
/// it can have come to its place, or the text of its own line can have moved by one box. It also
/// refuses when the task is there and only another one like it was added or removed.
pub fn mark_of(note: &Document, mark: usize, hash: &str, alike: usize) -> Option<Range<usize>> {
    let (_, mark) = marks(note).find(|(_, it)| it.start == mark)?;
    let source = note.source(note.root());
    let text = source.get(Lines::new(source).at(mark.start).range)?;
    if hash_of(text) != hash {
        return None;
    }
    let mut lines = Lines::new(source);
    let mut count = 0;
    // A line with many tasks is compared once.
    let mut last = (usize::MAX, false);
    for (_, mark) in marks(note) {
        let line = lines.at(mark.start).range;
        if last.0 != line.start {
            last = (line.start, source.get(line) == Some(text));
        }
        count += usize::from(last.1);
    }
    (count == alike).then_some(mark)
}

/// Whether the character in the box of a task starts here.
pub fn is_mark(note: &Document, mark: usize) -> bool {
    marks(note).any(|(_, it)| it.start == mark)
}

/// Each task with the character in its box. **This alone says what is a task**, and it is what Obsidian says. So none are there with an
/// emoji in the box, nor in comments, HTML, maths and code.
fn marks(note: &Document) -> impl Iterator<Item = (Range<usize>, Range<usize>)> {
    let marks = note.walk().filter(|id| note.kind(*id) == Kind::TaskMark);
    marks.filter_map(|id| Some((note.span(note.parent(id)?), note.span(id))))
}

/// That of a line without its ending, as in `notesmith-tasks`.
fn hash_of(line: &str) -> String {
    blake3::hash(line.as_bytes()).to_hex().to_string()
}

struct Line {
    /// From 1.
    number: usize,
    /// Without its ending.
    range: Range<usize>,
}

/// The lines of a text, which are asked for in order.
struct Lines<'s> {
    source: &'s str,
    number: usize,
    start: usize,
    end: usize,
}

impl<'s> Lines<'s> {
    fn new(source: &'s str) -> Self {
        let mut lines = Self {
            source,
            number: 1,
            start: 0,
            end: 0,
        };
        lines.end = lines.end_from(0);
        lines
    }

    fn end_from(&self, start: usize) -> usize {
        let rest = self.source.get(start..).unwrap_or_default();
        start + rest.find(['\n', '\r']).unwrap_or(rest.len())
    }

    fn next(&mut self) -> bool {
        let rest = self.source.get(self.end..).unwrap_or_default();
        if rest.is_empty() {
            return false;
        }
        self.start = self.end + if rest.starts_with("\r\n") { 2 } else { 1 };
        self.end = self.end_from(self.start);
        self.number += 1;
        true
    }

    fn current(&self) -> Line {
        Line {
            number: self.number,
            range: self.start..self.end,
        }
    }

    /// The one with this byte.
    fn at(&mut self, byte: usize) -> Line {
        while self.end < byte && self.next() {}
        self.current()
    }
}

/// The places of things that come in the order of the note.
struct Places<'s> {
    lines: Lines<'s>,
    /// Where the last one is, and its column.
    last: (usize, usize),
}

impl<'s> Places<'s> {
    fn new(source: &'s str) -> Self {
        Self {
            lines: Lines::new(source),
            last: (0, 1),
        }
    }

    fn at(&mut self, range: Range<usize>) -> SourcePosition {
        let line = self.lines.at(range.start);
        if self.last.0 < line.range.start {
            self.last = (line.range.start, 1);
        }
        let between = self.lines.source.get(self.last.0..range.start);
        let column = self.last.1 + between.unwrap_or_default().chars().count();
        self.last = (range.start, column);
        SourcePosition::new(line.number, column, range.start, range.len())
    }
}

struct Field {
    range: Range<usize>,
    key: String,
    value: String,
}

/// All `[key:: value]` of a note.
struct Fields<'s> {
    source: &'s str,
    all: Vec<Field>,
}

impl<'s> Fields<'s> {
    fn new(note: &Document, source: &'s str) -> Self {
        let taken = taken(note);
        let mut taken = taken.iter().peekable();
        let mut all = Vec::new();
        let mut lines = Lines::new(source);
        loop {
            let line = lines.current();
            let text = source.get(line.range.clone()).unwrap_or_default();
            let mut scanner = InlineFieldScanner::new(text);
            let mut end = 0;
            for (at, _) in text.match_indices('[') {
                let place = line.range.start + at;
                while taken.next_if(|it| it.end <= place).is_some() {}
                // Of `[[`, only the second can be one.
                let is_double = text.get(at + 1..).is_some_and(|it| it.starts_with('['));
                if at < end || is_double || taken.peek().is_some_and(|it| it.start <= place) {
                    continue;
                }
                if let Some((close, key, value)) = scanner.field_at(at) {
                    end = close;
                    all.push(Field {
                        range: place..line.range.start + close,
                        key,
                        value,
                    });
                }
            }
            if !lines.next() {
                return Self { source, all };
            }
        }
    }

    /// The text without its fields, and these. If two have one key, the last one counts.
    fn taken_out_of(&self, range: Range<usize>) -> (String, HashMap<String, String>) {
        let first = self.all.partition_point(|it| it.range.start < range.start);
        let fields = self.all.get(first..).unwrap_or_default().iter();
        let mut text = String::new();
        let mut at = range.start;
        let mut found = HashMap::new();
        for field in fields.take_while(|it| it.range.end <= range.end) {
            text.push_str(self.source.get(at..field.range.start).unwrap_or_default());
            text.push(' ');
            at = field.range.end;
            found.insert(field.key.clone(), field.value.clone());
        }
        text.push_str(self.source.get(at..range.end).unwrap_or_default());
        (normalize_whitespace(&text), found)
    }

    fn placed(self, source: &str) -> Vec<InlineField> {
        let mut places = Places::new(source);
        let place = |field: Field| InlineField {
            key: field.key,
            value: field.value,
            position: places.at(field.range),
        };
        self.all.into_iter().map(place).collect()
    }
}

/// Where a `[` is no text, or that of something else. Sorted, and none is in another one.
fn taken(note: &Document) -> Vec<Range<usize>> {
    // Without a definition it is only text, as two fields side by side are.
    let is_known = |id: Option<NodeId>| id.is_some_and(|id| note.definition(id).is_some());
    let mut taken: Vec<Range<usize>> = Vec::new();
    for id in note.walk() {
        let span = note.span(id);
        let range = match note.kind(id) {
            Kind::Frontmatter
            | Kind::IndentedCode
            | Kind::FencedCode
            | Kind::CodeSpan
            | Kind::Math { .. }
            | Kind::MathBlock
            | Kind::Wikilink
            | Kind::Embed
            | Kind::Escape
            | Kind::Address
            | Kind::Definition
            | Kind::Destination
            | Kind::Title => span,
            // A tag in a text, with its attributes. People hide fields in comments. A block of HTML is one piece of text here, so what is
            // in the attributes of its tags counts, as it always did.
            Kind::InlineHtml if !note.source(id).starts_with("<!--") => span,
            // It is without its brackets.
            Kind::Label if is_known(note.parent(id)) => span.start.saturating_sub(1)..span.end,
            // Only its own bracket. There can be a field in its text.
            Kind::Link | Kind::FootnoteDefinition => span.start..span.start + 1,
            Kind::Reference if is_known(Some(id)) => span.start..span.start + 1,
            Kind::FootnoteReference if note.footnote(id).is_some() => span,
            Kind::Image | Kind::InlineFootnote => span.start..span.start + 2,
            Kind::ImageReference if is_known(Some(id)) => span.start..span.start + 2,
            _ => continue,
        };
        if taken.last().is_none_or(|last| last.end <= range.start) {
            taken.push(range);
        }
    }
    taken
}
