//! Obsidian reads inline syntax from left to right. At each character it tries what could start
//! there, and looks for the end of that without looking at what is in between. So there are no
//! delimiter runs to match up, and what starts first wins.

use super::{Content, Definitions, normalize};
use crate::tree::{Kind, Node, Target};
use std::ops::Range;

pub struct Inlines<'a> {
    content: &'a Content,
    text: &'a str,
    definitions: &'a Definitions,
}

/// What was found, and where it ends.
type Found = Option<(Vec<Node>, usize)>;

impl<'a> Inlines<'a> {
    pub fn new(content: &'a Content, definitions: &'a Definitions) -> Self {
        Self {
            content,
            text: &content.text,
            definitions,
        }
    }

    fn node(&self, kind: Kind, range: Range<usize>) -> Node {
        Node::new(kind, Some(self.content.span(range)))
    }

    pub fn parse(&self, range: Range<usize>, in_link: bool) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut at = range.start;
        let mut plain = at;
        while at < range.end {
            let text = &self.text[at..range.end];
            let found = match text.as_bytes()[0] {
                b'\\' => self.escape(at, text),
                b'\n' => Some(self.line_break(at, text)),
                b'<' => self.pointed(at, text, in_link),
                b'!' | b'[' => self.bracket(at, text, in_link),
                b'*' | b'_' => self
                    .strong(at, text, in_link)
                    .or_else(|| self.emphasis(at, text, in_link)),
                b'~' => self.pair(at, text, "~~", Kind::Strike, in_link),
                b'=' => self.pair(at, text, "==", Kind::Highlight, in_link),
                b'`' => self.code(at, text),
                b'$' => self.math(at, text),
                b'%' => text.strip_prefix("%%").map(|rest| {
                    let length = rest.find("%%").map_or(text.len(), |length| length + 4);
                    (vec![self.node(Kind::Comment, at..at + length)], length)
                }),
                b'&' => entity(text).map(|(value, length)| {
                    (vec![self.node(Kind::Text(value), at..at + length)], length)
                }),
                _ if !in_link => self.address(range.start, at, text),
                _ => None,
            };
            if let Some((found, length)) = found {
                self.plain(plain..at, &mut nodes);
                nodes.extend(found);
                at += length;
                plain = at;
            } else {
                at += text.chars().next().map_or(1, char::len_utf8);
            }
        }
        self.plain(plain..range.end, &mut nodes);
        nodes
    }

    fn plain(&self, range: Range<usize>, nodes: &mut Vec<Node>) {
        // The white space at the end of a line is not part of it.
        let text = &self.text[range.clone()];
        let ends_line = self.text[range.end..].starts_with('\n');
        let text = if ends_line {
            text.trim_end_matches([' ', '\t'])
        } else {
            text
        };
        if !text.is_empty() {
            nodes.push(self.node(
                Kind::Text(text.into()),
                range.start..range.start + text.len(),
            ));
        }
    }

    fn wrap(&self, at: usize, kind: Kind, mark: usize, inside: usize, in_link: bool) -> Found {
        let length = inside + 2 * mark;
        let children = self.parse(at + mark..at + mark + inside, in_link);
        Some((
            vec![self.node(kind, at..at + length).with(children)],
            length,
        ))
    }

    fn escape(&self, at: usize, text: &str) -> Found {
        let next = text[1..].chars().next()?;
        let kind = match next {
            '\n' => {
                return Some((
                    vec![self.node(Kind::HardBreak, at..at + 2)],
                    2 + leading_space(&text[2..]),
                ));
            }
            _ if next.is_ascii_punctuation() => Kind::Text(next.into()),
            _ => return None,
        };
        Some((vec![self.node(kind, at..at + 2)], 2))
    }

    fn line_break(&self, at: usize, text: &str) -> (Vec<Node>, usize) {
        let kind = if self.text[..at].ends_with("  ") {
            Kind::HardBreak
        } else {
            Kind::SoftBreak
        };
        (
            vec![self.node(kind, at..at + 1)],
            1 + leading_space(&text[1..]),
        )
    }

    /// The last two of the next two or more.
    fn strong(&self, at: usize, text: &str, in_link: bool) -> Found {
        let bytes = text.as_bytes();
        let mark = bytes[0];
        if bytes.get(1) != Some(&mark) {
            return None;
        }
        let mut end = 2;
        while end + 1 < bytes.len() {
            if bytes[end] == mark && bytes[end + 1] == mark && bytes.get(end + 2) != Some(&mark) {
                if text[2..end].trim().is_empty() {
                    return None;
                }
                return self.wrap(at, Kind::Strong, 2, end - 2, in_link);
            }
            if bytes[end] == mark
                && bytes[end + 1] == mark
                && text[2..end].trim().is_empty()
                && end > 2
            {
                return None;
            }
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        None
    }

    /// The next one that is alone. For `_`, no letter may follow.
    fn emphasis(&self, at: usize, text: &str, in_link: bool) -> Found {
        let bytes = text.as_bytes();
        let mark = bytes[0];
        let mut end = 1;
        while end < bytes.len() {
            if bytes[end] == b'\\' {
                end += 2;
                continue;
            }
            if bytes[end] != mark {
                end += 1;
                continue;
            }
            let next = bytes.get(end + 1).copied();
            if next == Some(mark) {
                end += 2;
                continue;
            }
            if text[1..end].trim().is_empty() || bytes[end - 1] == mark {
                return None;
            }
            let in_word = next.is_some_and(|next| next.is_ascii_alphanumeric() || next == b'_');
            if mark == b'*' || !in_word {
                return self.wrap(at, Kind::Emphasis, 1, end - 1, in_link);
            }
            end += 1;
        }
        None
    }

    fn pair(&self, at: usize, text: &str, mark: &str, kind: Kind, in_link: bool) -> Found {
        let rest = text.strip_prefix(mark)?;
        if rest.starts_with(char::is_whitespace) {
            return None;
        }
        let ends = rest
            .match_indices(mark.as_bytes()[0] as char)
            .map(|(end, _)| end);
        let end = ends
            .filter(|&end| end > 0 && rest[end..].starts_with(mark))
            .find(|&end| !rest[..end].ends_with(char::is_whitespace))?;
        self.wrap(at, kind, mark.len(), end, in_link)
    }

    fn code(&self, at: usize, text: &str) -> Found {
        let count = |text: &str| text.bytes().take_while(|byte| *byte == b'`').count();
        let open = count(text);
        let mut end = open;
        while let Some(next) = text[end..].find('`') {
            end += next;
            let close = count(&text[end..]);
            // As many as opened it, if need be the last ones.
            if close == open {
                let inside = text[open..end].replace('\n', " ");
                let inside = match inside
                    .strip_prefix(' ')
                    .and_then(|text| text.strip_suffix(' '))
                {
                    Some(stripped) if !inside.trim_matches(' ').is_empty() => stripped,
                    _ => &inside,
                };
                let length = end + close;
                return Some((
                    vec![self.node(Kind::Code(inside.into()), at..at + length)],
                    length,
                ));
            }
            end += close;
        }
        None
    }

    fn math(&self, at: usize, text: &str) -> Found {
        let mark = if text.starts_with("$$") { 2 } else { 1 };
        let rest = &text[mark..];
        let end = rest
            .match_indices(&text[..mark])
            .map(|(end, _)| end)
            .find(|&end| {
                let after = rest[end + mark..].chars().next();
                end > 0
                    && !rest[..end].ends_with(['\\', ' '])
                    && !after.is_some_and(|c| c.is_ascii_digit())
            })?;
        if rest.starts_with(char::is_whitespace) && mark == 1 {
            return None;
        }
        let kind = Kind::Math {
            source: rest[..end].into(),
            display: mark == 2,
        };
        let length = end + 2 * mark;
        Some((vec![self.node(kind, at..at + length)], length))
    }

    fn pointed(&self, at: usize, text: &str, in_link: bool) -> Found {
        if let Some(end) = text.find('>') {
            let inside = &text[1..end];
            let scheme = inside
                .split_once(':')
                .map(|(scheme, _)| scheme.to_ascii_lowercase());
            let is_url = matches!(scheme.as_deref(), Some("http" | "https" | "mailto"));
            let is_mail = !is_url
                && inside.contains('@')
                && email(inside, 0).is_some_and(|(_, end)| end == inside.len());
            if !in_link && (is_url || is_mail) && !inside.contains([' ', '<', '\n']) {
                let prefix = if is_mail { "mailto:" } else { "" };
                let url = format!("{prefix}{inside}");
                return Some((
                    vec![self.link(at..at + end + 1, url, at + 1..at + end)],
                    end + 1,
                ));
            }
        }
        let length = html_tag(text)?;
        Some((
            vec![self.node(Kind::Html(text[..length].into()), at..at + length)],
            length,
        ))
    }

    /// A link whose text is taken as it is.
    fn link(&self, range: Range<usize>, url: String, text: Range<usize>) -> Node {
        let child = self.node(Kind::Text(self.text[text.clone()].into()), text);
        let target = Target {
            url,
            title: String::new(),
            reference: false,
        };
        self.node(Kind::Link(target), range).with(vec![child])
    }

    fn address(&self, start: usize, at: usize, text: &str) -> Found {
        let is_boundary =
            at == start || !self.text[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
        if !is_boundary {
            return None;
        }
        let prefix = ["http://", "https://", "www."].into_iter().find(|prefix| {
            text.get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        });
        let Some(prefix) = prefix else {
            let (start, end) = email(text, 0).filter(|(start, _)| *start == 0)?;
            let _ = start;
            let url = format!("mailto:{}", &text[..end]);
            return Some((vec![self.link(at..at + end, url, at..at + end)], end));
        };
        let mut end = text
            .find(|c: char| c.is_whitespace() || c == '<')
            .unwrap_or(text.len());
        loop {
            let url = &text[..end];
            let count = |byte| url.bytes().filter(|other| *other == byte).count();
            let last = url.chars().next_back()?;
            let is_part = match last {
                '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"' | ';' => false,
                ')' => count(b')') <= count(b'('),
                _ => true,
            };
            if is_part {
                break;
            }
            end -= last.len_utf8();
        }
        if end <= prefix.len() {
            return None;
        }
        let scheme = if prefix == "www." { "http://" } else { "" };
        let url = format!("{scheme}{}", &text[..end]);
        Some((vec![self.link(at..at + end, url, at..at + end)], end))
    }

    fn bracket(&self, at: usize, text: &str, in_link: bool) -> Found {
        let is_image = text.starts_with('!');
        let open = usize::from(is_image);
        if text[open..].starts_with("[[")
            && let Some(found) = self.wikilink(at, text, open)
        {
            return Some(found);
        }
        if !text[open..].starts_with('[') || (in_link && !is_image) {
            return None;
        }
        let close = closing_bracket(text, open)?;
        let inside = at + open + 1..at + close;
        let (target, end) = match resource(text, close + 1) {
            Some((url, title, end)) => (
                Target {
                    url,
                    title,
                    reference: false,
                },
                end,
            ),
            None => self.reference(text, open, close)?,
        };
        let range = at..at + end;
        let node = if is_image {
            let alt = Kind::Text(self.text[inside.clone()].into());
            self.node(Kind::Image(target), range)
                .with(vec![self.node(alt, inside)])
        } else {
            self.node(Kind::Link(target), range)
                .with(self.parse(inside, true))
        };
        Some((vec![node], end))
    }

    fn reference(&self, text: &str, open: usize, close: usize) -> Option<(Target, usize)> {
        let after = &text[close + 1..];
        let label = label(after, 0).map(|end| (&after[1..end - 1], close + 1 + end));
        let own = &text[open + 1..close];
        let (name, end) = match label {
            Some((name, end)) if !name.trim().is_empty() => (name, end),
            Some((_, end)) => (own, end),
            None => (own, close + 1),
        };
        let (url, title) = self.definitions.get(&normalize(name))?.clone();
        Some((
            Target {
                url,
                title,
                reference: true,
            },
            end,
        ))
    }

    fn wikilink(&self, at: usize, text: &str, open: usize) -> Found {
        let inside = &text[open + 2..];
        let end = inside
            .find("]]")
            .filter(|&end| end > 0 && !inside[..end].contains(['\n', '[']))?;
        let length = open + end + 4;
        let (target, name) = inside[..end]
            .split_once('|')
            .unwrap_or((&inside[..end], &inside[..end]));
        let start = at + open + 2 + end - name.len();
        let child = self.node(Kind::Text(name.into()), start..start + name.len());
        let kind = Kind::Wiki {
            target: target.trim_end_matches('\\').into(),
            embed: open == 1,
        };
        Some((
            vec![self.node(kind, at..at + length).with(vec![child])],
            length,
        ))
    }
}

fn leading_space(text: &str) -> usize {
    text.len() - text.trim_start_matches([' ', '\t']).len()
}

pub fn skip_space(text: &str, at: usize) -> usize {
    text.len() - text[at..].trim_start_matches([' ', '\t', '\n']).len()
}

fn closing_bracket(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut at = open;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'[' => depth += 1,
            b']' if depth == 1 => return Some(at),
            b']' => depth -= 1,
            _ => {}
        }
        at += 1;
    }
    None
}

/// The end of a `[label]` that starts here. It has no brackets in it.
pub fn label(text: &str, at: usize) -> Option<usize> {
    let rest = text.get(at..)?.strip_prefix('[')?;
    let mut escaped = false;
    for (index, char) in rest.char_indices() {
        match char {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            ']' => return Some(at + index + 2),
            '[' => return None,
            _ => {}
        }
    }
    None
}

/// `(url "title")`
fn resource(text: &str, at: usize) -> Option<(String, String, usize)> {
    if text.as_bytes().get(at) != Some(&b'(') {
        return None;
    }
    let at = skip_space(text, at + 1);
    let (url, at) = destination(text, at, true)?;
    let after = at + text[at..].len() - text[at..].trim_start().len();
    let (title, at) = match (after > at).then(|| title(text, after)).flatten() {
        Some((title, at)) => (title, skip_space(text, at)),
        None => (String::new(), after),
    };
    text[at..].starts_with(')').then_some((url, title, at + 1))
}

pub fn destination(text: &str, at: usize, in_link: bool) -> Option<(String, usize)> {
    let rest = &text[at..];
    if let Some(inside) = rest.strip_prefix('<') {
        let end = inside
            .find(['>', '\n'])
            .filter(|&end| inside[end..].starts_with('>'))?;
        let after = &inside[end + 1..];
        let valid = after.is_empty()
            || after.starts_with(|c: char| c.is_whitespace() || (in_link && c == ')'));
        return valid.then(|| (unescape(&inside[..end]), at + end + 2));
    }
    let mut depth = 0;
    let mut escaped = false;
    let mut end = rest.len();
    for (index, char) in rest.char_indices() {
        match char {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' if depth == 0 && in_link => {
                end = index;
                break;
            }
            ')' => depth -= 1,
            _ if char.is_whitespace() => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    (depth == 0).then(|| (unescape(&rest[..end]), at + end))
}

pub fn title(text: &str, at: usize) -> Option<(String, usize)> {
    let rest = &text[at..];
    let close = match rest.chars().next()? {
        '"' => '"',
        '\'' => '\'',
        '(' => ')',
        _ => return None,
    };
    let mut escaped = false;
    for (index, char) in rest.char_indices().skip(1) {
        match char {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if char == close => {
                let inside = &rest[1..index];
                return (!inside.contains("\n\n")).then(|| (unescape(inside), at + index + 1));
            }
            _ => {}
        }
    }
    None
}

/// Without backslashes in front of punctuation, and with the characters that entities stand for.
pub fn unescape(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(char) = text[at..].chars().next() {
        let next = text[at + char.len_utf8()..].chars().next();
        match (char, next) {
            ('\\', Some(next)) if next.is_ascii_punctuation() => {
                plain.push(next);
                at += 2;
            }
            ('&', _) if entity(&text[at..]).is_some() => {
                let (value, length) = entity(&text[at..]).unwrap_or_default();
                plain.push_str(&value);
                at += length;
            }
            _ => {
                plain.push(char);
                at += char.len_utf8();
            }
        }
    }
    plain
}

/// The table of names is that of the HTML parser. A real one would need its own.
fn entity(text: &str) -> Option<(String, usize)> {
    use notesmith_parity::html::{Data, parse};
    let name = text[1..]
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'#')
        .count();
    let has_end = text[1 + name..].starts_with(';');
    if name == 0
        || (!has_end && !["nbsp", "amp", "lt", "gt", "copy", "quot"].contains(&&text[1..1 + name]))
    {
        return None;
    }
    let length = 1 + name + usize::from(has_end);
    let tree = parse(&format!("<b>{}</b>", &text[..length])).ok()?;
    match &tree.get(1)?.data {
        Data::Text(value) if *value != text[..length] && !value.contains(['#', ';']) => {
            Some((value.clone(), length))
        }
        _ => None,
    }
}

/// Where the first address in the text starts and ends.
fn email(text: &str, from: usize) -> Option<(usize, usize)> {
    let is_local = |byte: &u8| byte.is_ascii_alphanumeric() || b".-_+".contains(byte);
    let start = from;
    let local = text[start..].bytes().take_while(is_local).count();
    let rest = text[start + local..].strip_prefix('@')?;
    let domain = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || b"-._".contains(b))
        .count();
    let domain = rest[..domain].trim_end_matches('.');
    let valid = local > 0 && domain.contains('.') && !domain.ends_with(['-', '_']);
    valid.then(|| (start, start + local + 1 + domain.len()))
}

/// The length of the tag, comment or instruction that the text starts with.
pub fn html_tag(text: &str) -> Option<usize> {
    let until = |end: &str| text.find(end).map(|at| at + end.len());
    if let Some(comment) = text.strip_prefix("<!--") {
        // By the rules of older versions of CommonMark, without `--` inside.
        let inside = &comment[..comment.find("--")?];
        let valid = !inside.starts_with(['>', '-']) && comment[inside.len()..].starts_with("-->");
        return valid.then_some(inside.len() + 7);
    }
    if text.starts_with("<?") {
        return until("?>");
    }
    if text.starts_with("<![CDATA[") {
        return until("]]>");
    }
    let bytes = text.as_bytes();
    let byte = |at: usize| bytes.get(at).copied().unwrap_or(0);
    let is_closing = byte(1) == b'/';
    let mut at = 1 + usize::from(is_closing);
    if !byte(at).is_ascii_alphabetic() {
        return (text.starts_with("<!") && byte(2).is_ascii_alphabetic())
            .then(|| until(">"))
            .flatten();
    }
    while byte(at).is_ascii_alphanumeric() || byte(at) == b'-' {
        at += 1;
    }
    let is_space = |byte: u8| matches!(byte, b' ' | b'\t' | b'\n');
    loop {
        let before = at;
        while is_space(byte(at)) {
            at += 1;
        }
        match byte(at) {
            b'>' => return Some(at + 1),
            b'/' if !is_closing && byte(at + 1) == b'>' => return Some(at + 2),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b':' if !is_closing && at > before => {}
            _ => return None,
        }
        while byte(at).is_ascii_alphanumeric() || b"_:.-".contains(&byte(at)) && byte(at) != 0 {
            at += 1;
        }
        let name_end = at;
        while is_space(byte(at)) {
            at += 1;
        }
        if byte(at) != b'=' {
            at = name_end;
            continue;
        }
        at += 1;
        while is_space(byte(at)) {
            at += 1;
        }
        match byte(at) {
            quote @ (b'"' | b'\'') => {
                at += 1 + text[at + 1..].find(quote as char)? + 1;
            }
            _ => {
                let length = text[at..]
                    .bytes()
                    .take_while(|b| !b" \t\n\"'=<>`".contains(b))
                    .count();
                if length == 0 {
                    return None;
                }
                at += length;
            }
        }
    }
}
