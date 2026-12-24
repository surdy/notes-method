use super::{Content, Definitions, normalize};
use crate::tree::{Align, Kind, Node};
use std::ops::Range;

#[derive(Default)]
pub struct Blocks {
    pub definitions: Definitions,
    pub leaves: Vec<Content>,
}

/// One line of a container.
#[derive(Clone, Copy)]
struct Line<'a> {
    /// Without the line ending.
    text: &'a str,
    start: usize,
    /// Columns of white space in front, with tab stops every 4 columns.
    indent: usize,
}

impl<'a> Line<'a> {
    fn rest(&self) -> &'a str {
        self.text.trim_start_matches([' ', '\t'])
    }

    fn is_blank(&self) -> bool {
        self.rest().is_empty()
    }

    fn end(&self) -> usize {
        self.start + self.text.len()
    }

    /// What is left without `columns` of the indentation, and how many bytes that took.
    fn without(&self, columns: usize) -> (&'a str, usize) {
        let mut column = 0;
        let mut bytes = 0;
        for byte in self.text.bytes() {
            if column >= columns || !matches!(byte, b' ' | b'\t') {
                break;
            }
            column += if byte == b'\t' { 4 - column % 4 } else { 1 };
            bytes += 1;
        }
        (&self.text[bytes..], bytes)
    }
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for whole in text.split_inclusive('\n') {
        let text = whole.strip_suffix('\n').unwrap_or(whole);
        lines.push(Line {
            text,
            start,
            indent: indent(text),
        });
        start += whole.len();
    }
    lines
}

fn indent(text: &str) -> usize {
    let mut column = 0;
    for byte in text.bytes() {
        column += match byte {
            b' ' => 1,
            b'\t' => 4 - column % 4,
            _ => break,
        };
    }
    column
}

struct Marker {
    /// `-`, `+`, `*`, or for numbers always `.`, because Obsidian does not tell `1.` from `1)`.
    kind: u8,
    number: u64,
    /// Bytes up to the end of the marker.
    length: usize,
    /// Columns that its text is indented by.
    offset: usize,
}

fn marker(line: &Line) -> Option<Marker> {
    let rest = line.rest();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let kind = *rest.as_bytes().get(digits)?;
    let (kind, number) = match kind {
        b'-' | b'+' | b'*' if digits == 0 => (kind, 0),
        b'.' | b')' if digits > 0 => (b'.', rest[..digits].parse().ok()?),
        _ => return None,
    };
    let after = &rest[digits + 1..];
    if line.indent > 3 || !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let column = line.indent + digits + 1;
    // Tab stops count from the start of the line.
    let padded = format!("{}{}", "x".repeat(column % 4), after);
    let spaces = indent_after(&padded, column % 4);
    let spaces = if after.trim().is_empty() || spaces > 4 {
        1
    } else {
        spaces
    };
    let length = line.text.len() - rest.len() + digits + 1;
    Some(Marker {
        kind,
        number,
        length,
        offset: column + spaces,
    })
}

fn indent_after(text: &str, skip: usize) -> usize {
    let mut column = skip;
    for byte in text[skip..].bytes() {
        column += match byte {
            b' ' => 1,
            b'\t' => 4 - column % 4,
            _ => break,
        };
    }
    column - skip
}

fn is_rule(line: &Line) -> bool {
    let mut bytes = line
        .rest()
        .bytes()
        .filter(|byte| !matches!(byte, b' ' | b'\t'));
    let Some(first @ (b'*' | b'-' | b'_')) = bytes.next() else {
        return false;
    };
    let mut count = 1;
    line.indent < 4
        && bytes.all(|byte| {
            count += 1;
            byte == first
        })
        && count >= 3
}

/// The byte, the length and the info string.
fn fence<'a>(line: &Line<'a>) -> Option<(u8, usize, &'a str)> {
    let rest = line.rest();
    let byte = *rest
        .as_bytes()
        .first()
        .filter(|byte| matches!(byte, b'`' | b'~'))?;
    let length = rest.bytes().take_while(|other| *other == byte).count();
    let info = rest[length..].trim();
    let valid = line.indent < 4 && length >= 3 && !(byte == b'`' && info.contains('`'));
    valid.then_some((byte, length, info))
}

fn atx(line: &Line) -> Option<u8> {
    let rest = line.rest();
    let level = rest.bytes().take_while(|byte| *byte == b'#').count();
    let after = &rest[level..];
    let valid = line.indent < 4 && (1..=6).contains(&level);
    (valid && (after.is_empty() || after.starts_with([' ', '\t']))).then_some(level as u8)
}

/// Whether a block of HTML starts here, and what ends it. Without an end it is a blank line.
fn html(line: &Line, in_paragraph: bool) -> Option<Option<&'static [&'static str]>> {
    const NAMES: &[&str] = &[
        "address",
        "article",
        "aside",
        "base",
        "basefont",
        "blockquote",
        "body",
        "caption",
        "center",
        "col",
        "colgroup",
        "dd",
        "details",
        "dialog",
        "dir",
        "div",
        "dl",
        "dt",
        "fieldset",
        "figcaption",
        "figure",
        "footer",
        "form",
        "frame",
        "frameset",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "head",
        "header",
        "hr",
        "html",
        "iframe",
        "legend",
        "li",
        "link",
        "main",
        "menu",
        "menuitem",
        "nav",
        "noframes",
        "ol",
        "optgroup",
        "option",
        "p",
        "param",
        "section",
        "source",
        "summary",
        "table",
        "tbody",
        "td",
        "tfoot",
        "th",
        "thead",
        "title",
        "tr",
        "track",
        "ul",
    ];
    let rest = line.rest();
    if line.indent > 3 || !rest.starts_with('<') {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    for name in ["<script", "<pre", "<style"] {
        if lower
            .strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '>']))
        {
            return Some(Some(&["</script>", "</pre>", "</style>"]));
        }
    }
    let until: Option<&'static [&'static str]> = match lower.as_bytes() {
        [b'<', b'!', b'-', b'-', ..] => Some(&["-->"]),
        [b'<', b'?', ..] => Some(&["?>"]),
        _ if lower.starts_with("<![cdata[") => Some(&["]]>"]),
        [b'<', b'!', b'a'..=b'z', ..] => Some(&[">"]),
        _ => None,
    };
    if until.is_some() {
        return Some(until);
    }
    let name = lower[1..].strip_prefix('/').unwrap_or(&lower[1..]);
    let length = name.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let after = &name[length..];
    if NAMES.contains(&&name[..length])
        && (after.is_empty() || after.starts_with([' ', '\t', '>']) || after.starts_with("/>"))
    {
        return Some(None);
    }
    let tag = super::inlines::html_tag(rest)?;
    (!in_paragraph && rest[tag..].trim().is_empty()).then_some(None)
}

impl Blocks {
    pub fn frontmatter(&mut self, content: &Content, blocks: &mut Vec<Node>) -> usize {
        let lines = lines(&content.text);
        let is_mark = |line: &&Line| line.text.trim_end() == "---";
        if lines.first().filter(is_mark).is_none() {
            return 0;
        }
        let Some(last) = lines[1..].iter().find(is_mark) else {
            return 0;
        };
        let yaml = content.text[lines[1].start..last.start].trim_end_matches('\n');
        blocks.push(Node::new(
            Kind::Frontmatter(yaml.into()),
            Some(content.span(0..last.end())),
        ));
        last.end()
    }

    pub fn parse(&mut self, content: &Content, from: usize) -> Vec<Node> {
        let lines = lines(&content.text);
        let mut blocks = Vec::new();
        let mut at = lines.partition_point(|line| line.start < from);
        while let Some(line) = lines.get(at) {
            if line.is_blank() {
                at += 1;
                continue;
            }
            let (kind, children, next) = self.block(content, &lines, at);
            // Without the white space in front, which is not part of a block.
            let start = match kind {
                Kind::CodeBlock { .. } | Kind::Paragraph | Kind::Html(_) => line.start,
                _ => line.end() - line.rest().len(),
            };
            let span = content.span(start..lines[next - 1].end().max(start));
            blocks.push(Node::new(kind, Some(span)).with(children));
            at = next;
        }
        blocks
    }

    /// The block that starts at the line, and the line after it.
    fn block(&mut self, content: &Content, lines: &[Line], at: usize) -> (Kind, Vec<Node>, usize) {
        let line = &lines[at];
        if line.indent > 3 {
            return indented_code(content, lines, at);
        }
        if let Some((byte, length, info)) = fence(line) {
            return fenced_code(lines, at, byte, length, info);
        }
        if line.rest().starts_with('>') {
            return self.quote(content, lines, at);
        }
        if let Some(level) = atx(line) {
            let start = line.end() - line.rest().len() + level as usize;
            self.leaf(
                content,
                start..start + closed_atx(&line.text[start - line.start..]),
            );
            return (Kind::Heading(level), Vec::new(), at + 1);
        }
        if is_rule(line) {
            return (Kind::Rule, Vec::new(), at + 1);
        }
        if marker(line).is_some() {
            return self.list(content, lines, at);
        }
        // The text of the heading is one line, and its underline starts at the margin.
        let underline = lines.get(at + 1).map_or("", |line| line.text.trim_end());
        for (byte, level) in [(b'=', 1), (b'-', 2)] {
            if !underline.is_empty() && underline.bytes().all(|other| other == byte) {
                self.leaf(content, line.start..line.end());
                return (Kind::Heading(level), Vec::new(), at + 2);
            }
        }
        if let Some(until) = html(line, false) {
            let ends = |line: &Line| match until {
                None => false,
                Some(ends) => {
                    let text = line.text.to_ascii_lowercase();
                    ends.iter().any(|end| text.contains(end))
                }
            };
            let mut next = at;
            while next < lines.len() && !(until.is_none() && lines[next].is_blank()) {
                next += 1;
                if ends(&lines[next - 1]) {
                    break;
                }
            }
            let text = content.text[line.start..lines[next - 1].end()].to_string();
            return (Kind::HtmlBlock(text), Vec::new(), next);
        }
        if let Some(length) = self.definition(&content.text[line.start..]) {
            let next = lines.partition_point(|line| {
                line.start < content.text.len().min(lines[at].start + length)
            });
            return (Kind::Definition, Vec::new(), next);
        }
        if let Some(table) = self.table(content, lines, at) {
            return table;
        }
        let mut next = at + 1;
        while lines
            .get(next)
            .is_some_and(|line| !line.is_blank() && !interrupts(line))
        {
            next += 1;
        }
        self.leaf(content, line.start..lines[next - 1].end());
        (Kind::Paragraph, Vec::new(), next)
    }

    fn leaf(&mut self, content: &Content, range: Range<usize>) {
        let mut leaf = Content::new();
        let range = trimmed(&content.text, range);
        let mut at = range.start;
        for line in content.text[range].split_inclusive('\n') {
            // A line can be made of several pieces, but only at its start.
            leaf.push(line, content.in_file(at));
            at += line.len();
        }
        self.leaves.push(leaf);
    }

    fn quote(&mut self, content: &Content, lines: &[Line], at: usize) -> (Kind, Vec<Node>, usize) {
        let mut inside = Content::new();
        let mut next = at;
        // Whether a line without a marker would continue a paragraph.
        let mut open = false;
        while let Some(line) = lines.get(next) {
            let rest = line.rest();
            let ending = &content.text[line.end()..(line.end() + 1).min(content.text.len())];
            let (text, start) = match rest.strip_prefix('>').filter(|_| line.indent < 4) {
                Some(text) => {
                    let text = text.strip_prefix([' ', '\t']).unwrap_or(text);
                    let rest = Line {
                        text,
                        start: 0,
                        indent: indent(text),
                    };
                    open = continues(&rest, open);
                    (text, line.end() - text.len())
                }
                None if open && !line.is_blank() && !interrupts(line) => (line.text, line.start),
                None => break,
            };
            inside.push(text, content.in_file(start));
            inside.push(ending, content.in_file(line.end()));
            next += 1;
        }
        (Kind::Quote, self.parse(&inside, 0), next)
    }

    fn list(&mut self, content: &Content, lines: &[Line], at: usize) -> (Kind, Vec<Node>, usize) {
        let mut items = Vec::new();
        let mut loose = false;
        let mut start = None;
        let mut next = at;
        while let Some((line, marker)) =
            lines.get(next).and_then(|line| Some((line, marker(line)?)))
        {
            let first = start.get_or_insert((marker.kind, marker.number));
            if first.0 != marker.kind || is_rule(line) {
                break;
            }
            let end = item_end(lines, next, &marker);
            // The blank lines at the end are between the items, or behind the list.
            let last = (next..end)
                .rev()
                .find(|&at| !lines[at].is_blank())
                .unwrap_or(next);
            let has_blank = |range: Range<usize>| lines[range].iter().any(Line::is_blank);
            let is_followed = lines
                .get(end)
                .and_then(|line| self::marker(line))
                .is_some_and(|next| next.kind == marker.kind);
            loose |= has_blank(next + 1..last + 1) || is_followed && last + 1 < end;
            let mut inside = Content::new();
            for (index, line) in lines[next..=last].iter().enumerate() {
                let (text, bytes) = if index == 0 {
                    let after = Line {
                        text: &line.text[marker.length..],
                        start: 0,
                        indent: 0,
                    };
                    let spaces = usize::from(!after.text.is_empty());
                    let columns = marker.offset
                        - line.indent
                        - (marker.length - (line.text.len() - line.rest().len()));
                    let (text, bytes) =
                        after.without(if after.is_blank() { spaces } else { columns });
                    (text, marker.length + bytes)
                } else {
                    line.without(marker.offset)
                };
                inside.push(text, content.in_file(line.start + bytes));
                inside.push(
                    &content.text[line.end()..(line.end() + 1).min(content.text.len())],
                    content.in_file(line.end()),
                );
            }
            let task = task(&inside.text);
            let from = if task.is_some() { 4 } else { 0 };
            let children = self.item(&inside, from);
            let span =
                content.span(line.start + line.text.len() - line.rest().len()..lines[last].end());
            items.push(Node::new(Kind::Item { task }, Some(span)).with(children));
            next = end;
            // Blank lines behind the last item are not part of the list.
            if !is_followed {
                next = last + 1;
                break;
            }
        }
        let start = start
            .filter(|(kind, _)| *kind == b'.')
            .map(|(_, number)| number);
        (Kind::List { start, loose }, items, next)
    }

    fn item(&mut self, inside: &Content, from: usize) -> Vec<Node> {
        if from == 0 {
            return self.parse(inside, 0);
        }
        let mut rest = Content::new();
        for line in lines(&inside.text[from..]) {
            let end = (from + line.end() + 1).min(inside.text.len());
            rest.push(
                &inside.text[from + line.start..end],
                inside.in_file(from + line.start),
            );
        }
        self.parse(&rest, 0)
    }

    fn table(
        &mut self,
        content: &Content,
        lines: &[Line],
        at: usize,
    ) -> Option<(Kind, Vec<Node>, usize)> {
        let delimiters = lines
            .get(at + 1)
            .filter(|line| line.indent < 4 && line.text.contains('|'))?;
        if !lines[at].text.contains('|') {
            return None;
        }
        let align: Vec<_> = cells(delimiters)
            .into_iter()
            .map(|cell| {
                let cell = &content.text[cell];
                let inner = cell.strip_prefix(':').unwrap_or(cell);
                let inner = inner.strip_suffix(':').unwrap_or(inner);
                let valid = !cell.is_empty() && inner.bytes().all(|byte| byte == b'-');
                valid.then(|| {
                    match (cell.starts_with(':'), cell.len() > 1 && cell.ends_with(':')) {
                        (true, true) => Align::Center,
                        (true, false) => Align::Left,
                        (false, true) => Align::Right,
                        (false, false) => Align::None,
                    }
                })
            })
            .collect::<Option<_>>()?;
        let mut rows = Vec::new();
        let mut next = at;
        while let Some(line) = lines.get(next).filter(|line| line.text.contains('|')) {
            if next != at + 1 {
                let cells = cells(line).into_iter().take(align.len()).map(|cell| {
                    let span = content.span(cell.clone());
                    self.leaf(content, cell);
                    Node::new(Kind::Cell, Some(span))
                });
                let cells = cells.collect();
                let span = content.span(line.end() - line.rest().len()..line.end());
                rows.push(Node::new(Kind::Row, Some(span)).with(cells));
            }
            next += 1;
        }
        Some((Kind::Table(align), rows, next))
    }

    /// How long the definition is that the text starts with, if it does.
    fn definition(&mut self, text: &str) -> Option<usize> {
        use super::inlines::{destination, label, skip_space, title};
        let start = text.len() - text.trim_start_matches(' ').len();
        let end = label(text, start)?;
        let name = &text[start + 1..end - 1];
        if text.as_bytes().get(end) != Some(&b':')
            || name.trim().is_empty()
            || name.starts_with('^')
        {
            return None;
        }
        let at = skip_space(text, end + 1);
        let (url, at) = destination(text, at, false)?;
        if url.is_empty() {
            return None;
        }
        let line_end = |at: usize| {
            let rest = &text[at..];
            let line = rest.split('\n').next().unwrap_or_default();
            line.trim().is_empty().then(|| at + line.len())
        };
        let after = skip_space(text, at);
        let titled = (after > at).then(|| title(text, after)).flatten();
        let (title, end) = match titled.and_then(|(title, at)| Some((title, line_end(at)?))) {
            Some(found) => found,
            None => (
                String::new(),
                line_end(at).filter(|_| titled_line(text, at).is_none())?,
            ),
        };
        self.definitions
            .entry(normalize(name))
            .or_insert((url, title));
        Some(end + 1)
    }
}

/// A line below the address that starts like a title, but is none, spoils the definition.
fn titled_line(text: &str, at: usize) -> Option<()> {
    let below = text[at..].split_once('\n')?.1;
    below
        .trim_start_matches([' ', '\t'])
        .starts_with(['"', '\''])
        .then_some(())
}

fn trimmed(text: &str, range: Range<usize>) -> Range<usize> {
    let whole = &text[range.clone()];
    let start = range.end - whole.trim_start().len();
    start.min(range.end)..range.start + whole.trim_end().len().max(start - range.start)
}

fn indented_code(content: &Content, lines: &[Line], at: usize) -> (Kind, Vec<Node>, usize) {
    let mut next = at;
    let mut last = at;
    while let Some(line) = lines
        .get(next)
        .filter(|line| line.indent > 3 || line.is_blank())
    {
        next += 1;
        if !line.is_blank() {
            last = next;
        }
    }
    let _ = content;
    let text = lines[at..last]
        .iter()
        .fold(String::new(), |text, line| text + line.without(4).0 + "\n");
    (
        Kind::CodeBlock {
            info: String::new(),
            text,
        },
        Vec::new(),
        last,
    )
}

fn fenced_code(
    lines: &[Line],
    at: usize,
    byte: u8,
    length: usize,
    info: &str,
) -> (Kind, Vec<Node>, usize) {
    let mut text = String::new();
    let mut next = at + 1;
    let mut closed = false;
    while let Some(line) = lines.get(next) {
        next += 1;
        let rest = line.rest().trim_end();
        if line.indent < 4 && rest.len() >= length && rest.bytes().all(|other| other == byte) {
            closed = true;
            break;
        }
        text.push_str(line.without(lines[at].indent).0);
        text.push('\n');
    }
    // Obsidian keeps the end of the last line, too, if nothing closes the block.
    if !closed && !text.is_empty() {
        text.push('\n');
    }
    let info = super::inlines::unescape(info);
    (Kind::CodeBlock { info, text }, Vec::new(), next)
}

/// Whether the line ends a paragraph above it. Setext headings do not, nor do tables.
fn interrupts(line: &Line) -> bool {
    let is_item = marker(line).is_some();
    fence(line).is_some()
        || (line.indent < 4 && line.rest().starts_with('>'))
        || atx(line).is_some()
        || is_rule(line)
        || is_item
        || html(line, true).is_some()
}

/// Whether a paragraph is open after this line of a quote.
fn continues(line: &Line, open: bool) -> bool {
    if let Some(text) = line.rest().strip_prefix('>') {
        let text = text.strip_prefix(' ').unwrap_or(text);
        return continues(
            &Line {
                text,
                start: 0,
                indent: indent(text),
            },
            open,
        );
    }
    if let Some(marker) = marker(line).filter(|_| !is_rule(line)) {
        let text = &line.text[marker.length..];
        let text = text.strip_prefix(' ').unwrap_or(text);
        return continues(
            &Line {
                text,
                start: 0,
                indent: indent(text),
            },
            false,
        );
    }
    !line.is_blank() && (open || line.indent < 4) && (line.indent > 3 || !interrupts(line))
}

fn item_end(lines: &[Line], at: usize, marker: &Marker) -> usize {
    let first = Line {
        text: &lines[at].text[marker.length..],
        ..lines[at]
    };
    let mut open = continues(&Line { indent: 0, ..first }, false);
    let mut fenced = fence(&Line { indent: 0, ..first });
    let mut next = at + 1;
    while let Some(line) = lines.get(next) {
        if line.is_blank() {
            // An item cannot start with a blank line.
            if next == at + 1 && first.is_blank() {
                break;
            }
            open = false;
        } else if line.indent >= marker.offset {
            let (text, _) = line.without(marker.offset);
            let inside = Line {
                text,
                start: 0,
                indent: indent(text),
            };
            match (fence(&inside), fenced) {
                (Some(new), None) => fenced = Some(new),
                (Some((byte, length, "")), Some((open, least, _)))
                    if byte == open && length >= least =>
                {
                    fenced = None
                }
                _ => {}
            }
            open = fenced.is_none() && continues(&inside, open);
        } else if !open || interrupts(line) || self::marker(&Line { indent: 0, ..*line }).is_some()
        {
            break;
        }
        next += 1;
    }
    next
}

fn task(text: &str) -> Option<char> {
    let mut chars = text.strip_prefix('[')?.chars();
    let task = chars.next()?;
    chars
        .as_str()
        .starts_with("] ")
        .then_some(task)
        .filter(|_| task.len_utf8() == 1)
}

/// How much of the text behind the `#`s is left without those at the end.
fn closed_atx(text: &str) -> usize {
    let trimmed = text.trim_end();
    let without = trimmed.trim_end_matches('#');
    if without.is_empty() || without.ends_with([' ', '\t']) {
        without.len()
    } else {
        trimmed.len()
    }
}

fn cells(line: &Line) -> Vec<Range<usize>> {
    let text = line.text.trim_end();
    let mut start = line.text.len() - line.rest().len();
    start += usize::from(text[start..].starts_with('|'));
    let mut cells = Vec::new();
    let mut escaped = false;
    for (index, byte) in text.bytes().enumerate().skip(start) {
        if byte == b'|' && !escaped {
            cells.push(start..index);
            start = index + 1;
        }
        escaped = byte == b'\\' && !escaped;
    }
    if start < text.len() {
        cells.push(start..text.len());
    }
    let cells = cells.into_iter().map(|cell| trimmed(text, cell));
    cells
        .map(|cell| line.start + cell.start..line.start + cell.end)
        .collect()
}
