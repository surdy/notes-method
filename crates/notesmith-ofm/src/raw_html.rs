//! Finds HTML, and addresses in `<…>`, which start in the same way. It says where they are, and not whether
//! they are safe: that is for the writer.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/html-block.js`, `lib/tokenize/html-inline.js`,
//! `lib/tokenize/auto-link.js`, `lib/util/html.js` and `lib/block-elements.js`, © Titus Wormer,
//! © Christopher Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work on lines and without regular
//! expressions, and no text is searched twice for the same end.

use crate::chars::is_white_space;
use crate::source::{Piece, Place, Steps, offset};

/// The elements that start a block, whatever is after them on their line. Sorted, because each quote around
/// a line can ask for its name again.
const BLOCKS: [&str; 65] = [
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
    "hgroup",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "meta",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "pre",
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

/// The most that finding a name in [`BLOCKS`] takes.
const COMPARISONS: usize = 7;

/// Of these, the content is no text. It goes on over blank lines.
const RAW: [&str; 3] = ["script", "pre", "style"];

/// What ends a block of HTML.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The end tag of any of [`RAW`], on the same line or a later one, which is the last one.
    RawTag,
    /// The same with this text.
    Text(&'static str),
    /// A line with nothing at all. It is not part of the block.
    EmptyLine,
}

impl End {
    pub(crate) fn is_in(self, line: &str) -> bool {
        match self {
            Self::RawTag => line.match_indices("</").any(|(at, _)| {
                let name = line.get(at + 2..).unwrap_or_default();
                RAW.iter().any(|raw| {
                    let is_raw = |name: &str| name.eq_ignore_ascii_case(raw);
                    name.get(..raw.len()).is_some_and(is_raw)
                        && name.as_bytes().get(raw.len()) == Some(&b'>')
                })
            }),
            Self::Text(text) => line.contains(text),
            Self::EmptyLine => line.is_empty(),
        }
    }
}

/// If a block of HTML starts with this line, what ends it. `line` has no white space before it. The start
/// can interrupt a paragraph and a quote.
pub(crate) fn opening(line: &str, steps: &mut Steps) -> Option<End> {
    let after = line.strip_prefix('<')?;
    let is_end_tag = after.starts_with('/');
    let name = after.strip_prefix('/').unwrap_or(after);
    // The longest is `blockquote`.
    let is_part = |byte: &u8| byte.is_ascii_alphanumeric();
    let length = name.bytes().take(11).take_while(is_part).count();
    let (name, rest) = name.split_at_checked(length)?;
    let is_ended = rest.is_empty() || rest.starts_with(is_white_space) || rest.starts_with('>');
    let is_raw = || RAW.iter().any(|it| it.eq_ignore_ascii_case(name));
    steps.add(length + RAW.len() + 1);
    if is_ended && !is_end_tag && is_raw() {
        return Some(End::RawTag);
    }
    if after.starts_with("!--") {
        return Some(End::Text("-->"));
    }
    if after.starts_with('?') {
        return Some(End::Text("?>"));
    }
    if let Some(after) = after.strip_prefix('!') {
        if after.starts_with(|first: char| first.is_ascii_alphabetic()) {
            return Some(End::Text(">"));
        }
        return after.starts_with("[CDATA[").then_some(End::Text("]]>"));
    }
    if !is_ended && !rest.starts_with("/>") {
        return None;
    }
    steps.add(COMPARISONS * (length + 1));
    let name = || name.bytes().map(|byte| byte.to_ascii_lowercase());
    let found = BLOCKS.binary_search_by(|it| it.bytes().cmp(name()));
    found.is_ok().then_some(End::EmptyLine)
}

/// Whether the line has a single tag, of any element, and nothing else. That starts a block too, but it does
/// not interrupt anything.
pub(crate) fn is_single_tag(source: &str, line: Piece, start: u32, steps: &mut Steps) -> bool {
    let lines = [line];
    let mut reader = Reader {
        source,
        lines: &lines,
        place: Place { line: 0, at: start },
    };
    let is_tag = reader.tag().is_some();
    reader.white_space();
    steps.add((reader.place.at - start) as usize);
    is_tag && reader.character().is_none()
}

/// What starts with a `<` in a text, and where it ends.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Found {
    /// `<https://…>`, or `<a@b>`.
    Address(Place),
    Html(Place),
}

/// Whether what is in an [`Found::Address`] is that of a mail: there is an `@` before any `:/`.
pub(crate) fn is_mail(address: &str) -> bool {
    let colon = address.find(":/").unwrap_or(address.len());
    address.find('@').is_some_and(|at| at < colon)
}

const MAIL: &str = "mailto:";

/// The address of a mail without its scheme, which can be missing.
pub(crate) fn without_scheme(address: &str) -> &str {
    match address.split_at_checked(MAIL.len()) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case(MAIL) => rest,
        _ => address,
    }
}

/// Looks for what a `<` starts, in the order of the note.
///
/// A `<` that has no end is text, and the search goes on right after it. So that many of them do not each
/// read all of the rest, the last answer to each question is kept. Tags do not need it: of all that are read
/// at the same time, each is outside of quotes, in `"` or in `'`, and no two are alike. Where another one
/// starts, the one that is outside has ended. So there are never more than three.
#[derive(Debug, Default)]
pub(crate) struct Finder {
    instruction: Answer,
    declaration: Answer,
    cdata: Answer,
    /// The end of the first part of an address, and that of all of it.
    scheme: Answer,
    address: Answer,
}

/// The first place where something is, not before the place of the question.
#[derive(Clone, Copy, Debug, Default)]
struct Answer {
    /// For questions from here on it is not known.
    known_to: u32,
    place: Option<Place>,
}

impl Answer {
    /// `from` must not be before that of the last time.
    fn get(&mut self, from: Place, find: impl FnOnce() -> (u32, Option<Place>)) -> Option<Place> {
        if from.at > self.known_to {
            (self.known_to, self.place) = find();
        }
        self.place
    }
}

impl Finder {
    /// `start` is the place of a `<`. Addresses are not looked for in a link.
    pub(crate) fn find(
        &mut self,
        source: &str,
        lines: &[Piece],
        start: Place,
        is_in_link: bool,
        steps: &mut Steps,
    ) -> Option<Found> {
        if !is_in_link {
            if let Some(end) = self.address(source, lines, start, steps) {
                return Some(Found::Address(end));
            }
        }
        let reader = Reader {
            source,
            lines,
            place: start,
        };
        let line = lines.get(start.line)?;
        let rest = source.get(start.at as usize..line.text_end as usize)?;
        let inside = |length| Place {
            at: start.at + length,
            ..start
        };
        let end = match rest.as_bytes().get(1)? {
            b'!' if rest.starts_with("<!--") => reader.comment(inside(4), steps),
            b'!' if rest.starts_with("<![CDATA[") => {
                let found = || reader.find("]]>", inside(9), steps);
                self.cdata.get(inside(9), found)
            }
            b'!' => {
                let mut reader = reader;
                reader.place = inside(2);
                let has_name = reader.skip(|it| it.is_ascii_alphabetic());
                let is_declaration = has_name && reader.white_space();
                steps.add((reader.place.at - start.at) as usize);
                let from = reader.place;
                let found = || reader.find(">", from, steps);
                is_declaration
                    .then(|| self.declaration.get(from, found))
                    .flatten()
            }
            b'?' => {
                // Only on this line, and for a regular expression there are more ends of lines.
                let from = inside(2);
                self.instruction.get(from, || {
                    let rest = rest.get(2..).unwrap_or_default();
                    let end = rest.find(['\u{2028}', '\u{2029}']).unwrap_or(rest.len());
                    let end = rest.get(..end).unwrap_or_default();
                    let found = end.find("?>").map(offset);
                    steps.add(end.len());
                    let known_to = from.at + found.unwrap_or(offset(end.len()));
                    let after = |found| Place {
                        at: from.at + found + 2,
                        ..from
                    };
                    (known_to, found.map(after))
                })
            }
            _ => {
                let mut reader = reader;
                let end = reader.tag();
                steps.add(2 * (reader.place.at - start.at) as usize);
                end
            }
        };
        end.map(Found::Html)
    }

    /// `<`, something with `://` or `@` in it, and `>`. No white space. It need not be a good address.
    fn address(
        &mut self,
        source: &str,
        lines: &[Piece],
        start: Place,
        steps: &mut Steps,
    ) -> Option<Place> {
        let line = lines.get(start.line)?;
        let mut first = |from: Place, is_end: fn(&str, char) -> bool| {
            let text = source.get(from.at as usize..line.text_end as usize);
            let text = text.unwrap_or_default();
            let is_end = |(at, character): &(usize, char)| {
                is_end(text.get(*at..).unwrap_or_default(), *character)
            };
            let found = text.char_indices().find(is_end).map(|(at, _)| offset(at));
            let length = found.unwrap_or(offset(text.len()));
            steps.add(length as usize);
            let at = from.at + length;
            (at, found.map(|_| Place { at, ..from }))
        };
        let from = Place {
            at: start.at + 1,
            ..start
        };
        let scheme = self.scheme.get(from, || {
            first(from, |rest, character| {
                matches!(character, '>' | '@')
                    || is_white_space(character)
                    || rest.starts_with(":/")
            })
        })?;
        let rest = source.get(scheme.at as usize..line.text_end as usize)?;
        if scheme.at == from.at || !(rest.starts_with('@') || rest.starts_with("://")) {
            return None;
        }
        let from = Place {
            at: scheme.at + 1,
            ..start
        };
        let end = self.address.get(from, || {
            first(from, |_, character| {
                character == '>' || is_white_space(character)
            })
        })?;
        let is_ended = source.as_bytes().get(end.at as usize) == Some(&b'>');
        // After `://` this is always so.
        let has_more = end.at > from.at;
        (is_ended && has_more).then_some(Place {
            at: end.at + 1,
            ..end
        })
    }
}

/// Reads the content of a block, in which a line ending is one character.
#[derive(Clone, Copy)]
struct Reader<'a> {
    source: &'a str,
    lines: &'a [Piece],
    place: Place,
}

impl Reader<'_> {
    fn character(&self) -> Option<char> {
        let line = self.lines.get(self.place.line)?;
        let rest = self
            .source
            .get(self.place.at as usize..line.text_end as usize)?;
        let ending = || self.lines.get(self.place.line + 1).map(|_| '\n');
        rest.chars().next().or_else(ending)
    }

    fn pass(&mut self, character: char) {
        let next = self.lines.get(self.place.line + 1);
        match next.filter(|_| character == '\n') {
            Some(next) => {
                self.place = Place {
                    line: self.place.line + 1,
                    at: next.start,
                }
            }
            None => self.place.at += offset(character.len_utf8()),
        }
    }

    /// Returns whether there is any.
    fn skip(&mut self, is_part: impl Fn(char) -> bool) -> bool {
        let mut has_any = false;
        while let Some(character) = self.character().filter(|it| is_part(*it)) {
            self.pass(character);
            has_any = true;
        }
        has_any
    }

    fn white_space(&mut self) -> bool {
        self.skip(is_white_space)
    }

    fn take(&mut self, expected: char) -> Option<()> {
        let found = self.character().filter(|it| *it == expected)?;
        self.pass(found);
        Some(())
    }

    /// After the text, and up to where the answer is known.
    fn find(&self, text: &str, from: Place, steps: &mut Steps) -> (u32, Option<Place>) {
        let mut at = from.at;
        for (line, piece) in self.lines.iter().enumerate().skip(from.line) {
            if line > from.line {
                at = piece.start;
            }
            let rest = self.source.get(at as usize..piece.text_end as usize);
            let found = rest.and_then(|rest| rest.find(text)).map(offset);
            steps.add(found.unwrap_or(piece.text_end - at) as usize + 1);
            if let Some(found) = found {
                let at = at + found;
                let after = at + offset(text.len());
                return (at, Some(Place { line, at: after }));
            }
        }
        (self.lines.last().map_or(from.at, |line| line.end), None)
    }

    /// There is no `--` in it, and it does not start with `>` or `->`. So the first one ends it, if it can,
    /// and those that cannot are all before the next comment starts.
    fn comment(&self, from: Place, steps: &mut Steps) -> Option<Place> {
        let line = self.lines.get(from.line)?;
        let rest = self.source.get(from.at as usize..line.text_end as usize)?;
        if rest.starts_with('>') || rest.starts_with("->") {
            return None;
        }
        let (_, dashes) = self.find("--", from, steps);
        let mut reader = Reader {
            place: dashes?,
            ..*self
        };
        reader.take('>')?;
        Some(reader.place)
    }

    /// Either tag, from its `<`.
    fn tag(&mut self) -> Option<Place> {
        self.take('<')?;
        let is_end = self.take('/').is_some();
        self.character().filter(char::is_ascii_alphabetic)?;
        self.skip(|it| it.is_ascii_alphanumeric() || it == '-');
        if is_end {
            self.white_space();
            self.take('>')?;
            return Some(self.place);
        }
        loop {
            let is_apart = self.white_space();
            match self.character()? {
                '>' => break,
                '/' => {
                    self.pass('/');
                    break;
                }
                first if is_apart && is_name(first, true) => {
                    self.skip(|it| is_name(it, false));
                    self.values()?;
                }
                _ => return None,
            }
        }
        self.take('>')?;
        Some(self.place)
    }

    /// What is after the name of an attribute: nothing, or `=` and a value.
    ///
    /// A value without quotes can have white space, but only that beyond ASCII. So its end can be the name of
    /// another attribute: `a=b` U+00A0 `c=d`. That counts if there is an `=` after it.
    fn values(&mut self) -> Option<()> {
        loop {
            let name_end = self.place;
            self.white_space();
            if self.take('=').is_none() {
                self.place = name_end;
                return Some(());
            }
            // White space can be all of a value, too.
            let (mut has_value, mut has_value_before) = (false, false);
            while let Some(space) = self.character().filter(|it| is_white_space(*it)) {
                has_value_before |= has_value;
                has_value |= space > ' ';
                self.pass(space);
            }
            if let Some(quote @ ('"' | '\'')) = self.character() {
                self.pass(quote);
                self.skip(|it| it != quote);
                return self.take(quote);
            }
            // Whether what is after the last white space is a name, with a value before it.
            let mut is_other_name = false;
            let mut is_first = true;
            let mut is_apart = false;
            while let Some(character) = self.character().filter(|it| is_unquoted(*it)) {
                if is_white_space(character) {
                    is_apart = true;
                    is_other_name = false;
                } else {
                    let is_start = is_first || is_apart;
                    let has_value = if is_first { has_value_before } else { is_apart };
                    is_other_name = is_name(character, is_start)
                        && if is_start { has_value } else { is_other_name };
                    is_apart = false;
                }
                is_first = false;
                self.pass(character);
            }
            if is_first {
                return has_value.then_some(());
            }
            let value_end = self.place;
            self.white_space();
            let has_more = self.character() == Some('=');
            self.place = value_end;
            if !has_more {
                return Some(());
            }
            if !is_other_name {
                return None;
            }
        }
    }
}

/// Whether it can be in the name of an attribute, or start one.
fn is_name(character: char, is_start: bool) -> bool {
    character.is_ascii_alphabetic()
        || matches!(character, '_' | ':')
        || (!is_start && (character.is_ascii_digit() || matches!(character, '.' | '-')))
}

/// Whether it can be in a value without quotes.
fn is_unquoted(character: char) -> bool {
    character > ' ' && !matches!(character, '"' | '\'' | '=' | '<' | '>' | '`')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_of_blocks_are_found() {
        assert!(BLOCKS.is_sorted_by(|a, b| a < b));
        assert_eq!(BLOCKS.len().ilog2() as usize + 1, COMPARISONS);
        for name in BLOCKS {
            for name in [name.to_string(), name.to_ascii_uppercase()] {
                let end = opening(&format!("</{name}>"), &mut Steps::default());
                assert_eq!(end, Some(End::EmptyLine), "{name}");
            }
        }
        for name in ["", "a", "zz", "blockquotes", "di", "divs", "\u{e9}"] {
            assert_eq!(opening(&format!("</{name}>"), &mut Steps::default()), None);
        }
    }
}
