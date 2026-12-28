//! What is inside of a text: escapes, entities, line breaks, code, wikilinks, tags, HTML, images, and emphasis,
//! links and comments, which can have all of them in them.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/escape.js` and `lib/tokenize/code-inline.js`, © Titus
//! Wormer, © Christopher Jeffrey, and on markdown-escapes 1.0.4, © Titus Wormer, both MIT, see
//! THIRD-PARTY.md. Changed: ported to work on pieces of the file, and where code ends is looked up.

use crate::bare::{self, Bare, Known};
use crate::chars::is_white_space;
use crate::entity::{self, Rules};
use crate::footnote::Notes;
use crate::link::{Found, Links, Span};
use crate::marks::{self, Marks};
use crate::raw_html::{self, Finder};
use crate::source::{Answer, Content, Piece, Place, Steps, offset, parts};
use crate::tree::{Builder, Colour, Kind, Refusal};
use crate::wikilink::starts_with_separator;
use crate::{tag, wikilink};
use std::ops::Range;

/// Goes through all inlines of a note, in the order of the note.
///
/// There is one for the whole note, because blocks are not independent: `<a ` in one switches links
/// off in those after it. Besides that it keeps memory to use again.
#[derive(Debug)]
pub(crate) struct Inlines {
    runs: Runs,
    tags: Finder,
    marks: Marks,
    links: Links,
    notes: Notes,
    bare: Bare,
    /// The place is in the text of a link, or there was a `<a `, and no `</a>` after that. As in remark-parse, a
    /// tag can be open to the end of the note, but blocks of HTML do not count.
    is_link_open: bool,
}

impl Inlines {
    /// `most_marks` is how many runs of a marker a block may have, and how many brackets.
    pub(crate) fn new(most_marks: usize) -> Self {
        Self {
            runs: Runs {
                most: most_marks,
                ..Runs::default()
            },
            tags: Finder::default(),
            marks: Marks::default(),
            links: Links::new(most_marks),
            notes: Notes::new(most_marks),
            bare: Bare::default(),
            is_link_open: false,
        }
    }

    /// Adds what is in the lines of a block. The ending of the last one is not part of it. `can_have_id` says whether an
    /// id at its end is one. At the end of an inline in it, one always is.
    pub(crate) fn parse(
        &mut self,
        source: &str,
        lines: &[Piece],
        can_have_id: bool,
        tree: &mut Builder,
        steps: &mut Steps,
    ) {
        let (Some(first), Some(mut content)) = (lines.first(), Content::of_block(source, lines))
        else {
            return;
        };
        let mut around_it: Vec<Outer> = Vec::new();
        self.runs.is_known = false;
        self.links.forget();
        self.notes.forget();
        let mut place = Place {
            line: 0,
            at: first.start,
        };
        // Everything from here to `place` is text.
        let mut text = place;
        let mut dollars = Dollars::default();
        let mut equals = Answer::default();
        let mut known = Known::default();
        // An entity is text too, so no other inline is tried because of it.
        let mut after_entity = None;
        while let Some(line) = lines.get(place.line) {
            let rest = content.rest(place);
            // At a start each inline is tried. Later only those are that can end a text.
            let is_start_of_text =
                |place: Place| place.at == text.at && after_entity != Some(place.at);
            // Upper case counts right behind a line ending too, by captures that are not in the corpus yet.
            let is_below = |place: Place| place.line > 0 && place.at == line.start;
            let bare = if self.is_link_open {
                None
            } else if (is_start_of_text(place) || is_below(place)) && bare::has_scheme(rest) {
                Some(place.at)
            } else {
                self.bare.next(&content, place, steps)
            };
            let before_bare = bare.map_or(rest.len(), |at| (at - place.at) as usize);
            let plain = rest.iter().take(before_bare).position(can_start);
            let plain = plain.unwrap_or(before_bare);
            steps.add(plain + 1);
            if steps.are_too_many() {
                return;
            }
            place.at += plain as u32;
            if bare == Some(place.at) && tree.has_room(Kind::Address) {
                let end = self.bare.find(&content, place, &mut known, steps);
                if let Some(end) = end {
                    add_text(lines, text, place, tree);
                    if !tree.open(Kind::Address, place.at) {
                        return;
                    }
                    let address = (place.at, end, None);
                    add_decoded(source, address, Rules::Text, false, tree, steps);
                    tree.close(end);
                    place.at = end;
                    text = place;
                    continue;
                }
            }
            match rest.get(plain..).unwrap_or_default() {
                [b'\\', next, ..] if is_escapable(*next) => {
                    add_text(lines, text, place, tree);
                    tree.leaf(Kind::Escape, place.at, place.at + 2);
                    place.at += 2;
                    text = place;
                }
                [b'\\', _, ..] => place.at += 1,
                markers @ [b'`', ..] => {
                    let length = run(markers);
                    steps.add(length as usize);
                    let end = self.code(&content, place, length, tree, steps);
                    if let Some((start, end)) = end {
                        add_text(lines, text, start, tree);
                        add_code(source, lines, start, end, tree, steps);
                        place = end.after;
                        text = place;
                    } else {
                        place.at += length;
                    }
                }
                opening @ [b'[', ..] | opening @ [b'!', b'[', ..] => {
                    let is_image = opening.first() == Some(&b'!');
                    let brackets = opening.get(usize::from(is_image)..);
                    let length = wikilink::length(brackets.unwrap_or_default(), steps);
                    let length = length.map(offset);
                    if let Some(length) = length.filter(|_| tree.has_room(Kind::Wikilink)) {
                        let kind = if is_image {
                            Kind::Embed
                        } else {
                            Kind::Wikilink
                        };
                        add_text(lines, text, place, tree);
                        let start = place.at;
                        place.at += u32::from(is_image);
                        let brackets = place.at..place.at + length;
                        if tree.open(kind, start) {
                            add_wikilink(source, brackets, tree, steps);
                        }
                        place.at += length;
                        text = place;
                        continue;
                    }
                    let found = if is_image || !self.is_link_open {
                        let open = place.after(is_image.into());
                        // A link counts before a footnote, by `[^1](b)`, but a reference does not.
                        let is_taken = |kind| {
                            // Nor does that of an image, by captures of `![^[a]][b]` that are not in the corpus yet.
                            let is_reference =
                                matches!(kind, Kind::Reference | Kind::ImageReference);
                            let is_footnote = is_reference
                                && brackets.is_some_and(|brackets| brackets.starts_with(b"[^"));
                            !is_footnote && tree.has_room(kind)
                        };
                        match self.links.find(&content, open, is_image, is_taken, steps) {
                            Ok(found) => found,
                            Err(refusal) => {
                                tree.refuse(refusal);
                                return;
                            }
                        }
                    } else {
                        None
                    };
                    let is_footnote = found.is_none() && opening.starts_with(b"[^");
                    if is_footnote && tree.has_room(Kind::FootnoteReference) {
                        if let Some(close) = self.notes.label(&content, place, steps) {
                            add_text(lines, text, place, tree);
                            let label = source.get(place.at as usize + 2..close.at as usize);
                            let span = place.at..close.at + 1;
                            tree.refer_to_footnote(label.unwrap_or_default(), span, steps);
                            place = close.after(1);
                            text = place;
                            continue;
                        }
                    }
                    let Some(found) = found else {
                        place.at += 1;
                        continue;
                    };
                    add_text(lines, text, place, tree);
                    if !tree.open(found.kind, place.at) {
                        return;
                    }
                    if found.target.is_none() {
                        let name = tree.names().name(&content, found.name(), steps);
                        tree.refer(name);
                    }
                    if is_image {
                        let alt = found.content;
                        add_part(&content, Kind::Alt, alt, Reading::Text, tree, steps);
                        add_rest(&content, &found, tree, steps);
                        tree.close(found.after.at);
                        place = found.after;
                    } else {
                        if around_it.try_reserve(1).is_err() {
                            tree.refuse(Refusal::OutOfMemory);
                        }
                        if tree.is_refused() {
                            return;
                        }
                        around_it.push(Outer {
                            end: content.end,
                            after: found.after,
                            known,
                            link: Some(found),
                        });
                        self.is_link_open = true;
                        // `known` stays: no address starts here before a `</a>`, which is the end of all that is known.
                        (place, content.end) = found.content;
                    }
                    text = place;
                }
                [b'<', ..] => {
                    let is_in_link = self.is_link_open;
                    let found = self.tags.find(&content, place, is_in_link, steps);
                    let is_taken = |found: &raw_html::Found| tree.has_room(found.node().0);
                    if let Some(found) = found.filter(is_taken) {
                        add_text(lines, text, place, tree);
                        let end = add_found(source, lines, place, &found, tree, steps);
                        // Also in a comment, by `comments/boundary-link-tag-within-then-link`.
                        match bytes(source, place.at, end.at) {
                            [_, b'a' | b'A', b' ', ..] => self.is_link_open = true,
                            [_, b'/', b'a' | b'A', b'>'] => self.is_link_open = false,
                            _ => {}
                        }
                        place = end;
                        text = place;
                    } else {
                        place.at += 1;
                    }
                }
                [b'&', ..] => {
                    let entity = entity::find(content.text(place), Rules::Text, steps);
                    let end = |(length, _)| place.at + offset(length);
                    let is_whole = |end: &u32| !self.bare.cuts(&content, place, *end, steps);
                    if let Some(end) = entity.map(end).filter(is_whole) {
                        add_text(lines, text, place, tree);
                        tree.leaf(Kind::Entity, place.at, end);
                        place.at = end;
                        text = place;
                        after_entity = Some(place.at);
                    } else {
                        place.at += 1;
                    }
                }
                [b'#', ..] => {
                    // After white space, or where a text starts, which is behind a tag too. An entity is text.
                    let before = source.get(line.start as usize..place.at as usize);
                    let before = before.and_then(|it| it.chars().next_back());
                    let can_be_tag = is_start_of_text(place) || before.is_none_or(is_white_space);
                    let found = Some(()).filter(|()| can_be_tag);
                    let found = found.and_then(|()| tag::length(content.text(place), steps));
                    if let Some(length) = found {
                        add_text(lines, text, place, tree);
                        let end = place.at + offset(length);
                        tree.leaf(Kind::Tag, place.at, end);
                        place.at = end;
                        text = place;
                    } else {
                        place.at += 1;
                    }
                }
                [b'^', b'[', ..] => {
                    let open = place.after(1);
                    let close = if tree.has_room(Kind::InlineFootnote) {
                        self.notes.inline(&content, open, steps)
                    } else {
                        Ok(None)
                    };
                    let close = match close {
                        Ok(Some(close)) => close,
                        // The bracket can start a link then, by captures that are not in the corpus yet.
                        Ok(None) => {
                            place.at += 1;
                            continue;
                        }
                        Err(refusal) => {
                            tree.refuse(refusal);
                            return;
                        }
                    };
                    add_text(lines, text, place, tree);
                    if around_it.try_reserve(1).is_err() {
                        tree.refuse(Refusal::OutOfMemory);
                    }
                    if tree.is_refused() || !tree.open(Kind::InlineFootnote, place.at) {
                        return;
                    }
                    around_it.push(Outer {
                        end: content.end,
                        after: close.after(1),
                        known,
                        link: None,
                    });
                    known = Known::default();
                    content.end = close;
                    place = open.after(1);
                    text = place;
                }
                // At the end of the block or of what is in an inline, behind white space, or where a text starts, which is behind
                // anything that is no text too.
                [b'^', ..] => {
                    let before = source.get(line.start as usize..place.at as usize);
                    let before = before.unwrap_or_default();
                    let words = before.trim_end_matches(is_white_space);
                    steps.add(before.len() - words.len());
                    let is_apart = words.len() < before.len() || before.is_empty();
                    let can_be_id = (can_have_id || !around_it.is_empty())
                        && (is_apart || is_start_of_text(place))
                        && content.next_line(place).is_none();
                    if can_be_id && tag::is_block_id(content.text(place), steps) {
                        add_text(lines, text, place, tree);
                        tree.leaf(Kind::BlockId, place.at, content.end.at);
                        place = content.end;
                        text = place;
                    } else {
                        place.at += 1;
                    }
                }
                [b'$', ..] => {
                    let (length, found) = dollars.find(&content, place, steps);
                    let is_display = length == 2;
                    let kind = Kind::Math { is_display };
                    let Some(found) = found.filter(|_| tree.has_room(kind)) else {
                        // After a `$$` without an end, one `$` can start here.
                        place.at += 1;
                        continue;
                    };
                    add_text(lines, text, place, tree);
                    if !tree.open(kind, place.at) {
                        return;
                    }
                    add_text(lines, found.from, found.to, tree);
                    tree.close(found.after.at);
                    place = found.after;
                    // The line ending behind it goes, by `obsidian-sandbox/Benches/Bicycle stand`, with the white space
                    // between them, by captures that are not in the corpus yet.
                    if is_display {
                        let rest = content.text(place);
                        let word = rest.find(|it| !is_white_space(it));
                        steps.add(word.unwrap_or(rest.len()));
                        let below = content.next_line(place).filter(|_| word.is_none());
                        place = below.unwrap_or(place);
                    }
                    text = place;
                }
                [first @ (b'*' | b'_' | b'~'), ..]
                | [first @ b'%', b'%', ..]
                | [first @ b'=', b'=', ..] => {
                    let has_room = tree.has_room(Kind::Emphasis);
                    let found = match first {
                        b'%' => comment(&content, place, steps).map(|it| (Kind::Comment, it)),
                        // Without room it is not even asked for.
                        _ if !has_room => None,
                        b'=' => highlight(&content, place, &mut equals, steps),
                        _ => self.marks.find(&content, place, steps),
                    };
                    let Some((kind, found)) = found else {
                        place.at += 1;
                        continue;
                    };
                    add_text(lines, text, place, tree);
                    if !has_room {
                        // The text of a comment is hidden also where nothing in it is read.
                        tree.leaf(kind, place.at, found.after.at);
                        place = found.after;
                        text = place;
                        continue;
                    }
                    if around_it.try_reserve(1).is_err() {
                        tree.refuse(Refusal::OutOfMemory);
                    }
                    if tree.is_refused() || !tree.open(kind, place.at) {
                        return;
                    }
                    around_it.push(Outer {
                        end: content.end,
                        after: found.after,
                        known,
                        link: None,
                    });
                    known = Known::default();
                    content.end = found.to;
                    place = found.from;
                    text = place;
                }
                // One that starts nothing, or an address that is none.
                [byte, ..] if *byte != b'\\' => place.at += 1,
                rest => {
                    let Some(after) = content.next_line(place) else {
                        add_text(lines, text, content.end, tree);
                        let Some(outer) = around_it.pop() else {
                            return;
                        };
                        content.end = outer.end;
                        known = outer.known;
                        if let Some(link) = outer.link {
                            add_rest(&content, &link, tree, steps);
                            // It was not set before, or there would be no link.
                            self.is_link_open = false;
                        }
                        tree.close(outer.after.at);
                        place = outer.after;
                        text = place;
                        continue;
                    };
                    if rest.is_empty() {
                        place.at -= spaces_at_end(source, text.at.max(line.start), place.at, steps);
                    }
                    if place.at < line.text_end {
                        add_text(lines, text, place, tree);
                        tree.leaf(Kind::HardBreak, place.at, line.end);
                        text = after;
                    }
                    place = after;
                }
            }
        }
    }

    /// The code that starts somewhere in a run of backticks: its start and its end.
    ///
    /// If no run after it is as long as this one, its first backtick is text, and the rest is
    /// tried as if it was the whole run. So the longest that has an end counts.
    fn code(
        &mut self,
        content: &Content,
        place: Place,
        length: u32,
        tree: &mut Builder,
        steps: &mut Steps,
    ) -> Option<(Place, CodeEnd)> {
        if !tree.has_room(Kind::CodeSpan) {
            return None;
        }
        if !self.runs.is_known {
            if let Err(refusal) = self.runs.find(content.source, content.lines, steps) {
                tree.refuse(refusal);
                return None;
            }
        }
        let (length_of_end, at) =
            self.runs
                .next(place.at + length..content.end.at, length, steps)?;
        let start = Place {
            at: place.at + length - length_of_end,
            ..place
        };
        // Lines are passed once, as the code goes to there.
        let line = content
            .lines
            .iter()
            .skip(place.line)
            .position(|line| at < line.end)?;
        steps.add(line);
        let before = Place {
            line: place.line + line,
            at,
        };
        let after = Place {
            at: at + length_of_end,
            ..before
        };
        let from = Place {
            at: place.at + length,
            ..place
        };
        Some((
            start,
            CodeEnd {
                from,
                before,
                after,
            },
        ))
    }
}

/// What a content is in.
struct Outer {
    /// Where that ends.
    end: Place,
    /// Where to go on in it.
    after: Place,
    /// What is known about the rest of it.
    known: Known,
    /// What the content belongs to, if it is a link.
    link: Option<Found>,
}

/// Where the content of code starts and ends, and where the markers after it end.
#[derive(Clone, Copy, Debug)]
struct CodeEnd {
    from: Place,
    before: Place,
    after: Place,
}

fn add_code(
    source: &str,
    lines: &[Piece],
    start: Place,
    code: CodeEnd,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    if !tree.open(Kind::CodeSpan, start.at) {
        return;
    }
    let (from, to) = without_padding(source, lines, code.from, code.before, steps)
        .unwrap_or((code.from, code.before));
    add_text(lines, from, to, tree);
    tree.close(code.after.at);
}

/// The highlight that starts here. No white space and no other `==` can be right behind its start, and nothing is looked
/// over for its end, not even code. By `highlights/boundary-…`, and by captures that are not in the corpus yet.
///
/// A sign of a [`Colour`] is not in its text, but that comes last: a highlight of nothing but white space behind the sign is none.
fn highlight(
    content: &Content,
    start: Place,
    equals: &mut Answer<Place>,
    steps: &mut Steps,
) -> Option<(Kind, marks::Found)> {
    let from = start.after(2);
    let inside = content.text(from);
    if inside.is_empty() || inside.starts_with("==") || inside.starts_with(is_white_space) {
        return None;
    }
    let to = equals.get(from, || find_equals(content, from, steps))?;
    let after = to.after(2);
    let is_inside = after.at <= content.end.at;
    let sign = inside.chars().next();
    let colour = sign.and_then(Colour::of_sign);
    let length = sign.filter(|_| colour.is_some()).map_or(0, char::len_utf8);
    let from = from.after(offset(length));
    is_inside.then_some((Kind::Highlight(colour), marks::Found { from, to, after }))
}

/// Finds maths in a text.
#[derive(Default)]
struct Dollars {
    /// Where the next `$` is that can end it. For `$$` that need not be kept: behind one without an end there is no other,
    /// or it is behind the end of what the first is in.
    one: Answer<Place>,
}

impl Dollars {
    /// The maths that starts here, and how long its marks are. With `$$` it can have white space next to them, and be
    /// empty.
    fn find(
        &mut self,
        content: &Content,
        start: Place,
        steps: &mut Steps,
    ) -> (u32, Option<marks::Found>) {
        let length = match content.rest(start) {
            [b'$', b'$', ..] => 2,
            [_, b' ' | b'\t', ..] => return (1, None),
            _ => 1,
        };
        let from = start.after(length);
        let to = if length == 2 {
            find_dollars(content, from, true, steps).1
        } else {
            let find = || find_dollars(content, from, false, steps);
            self.one.get(from, find)
        };
        let to = to.filter(|to| to.at + length <= content.end.at);
        let found = to.map(|to| marks::Found {
            from: start.after(length),
            to,
            after: to.after(length),
        });
        (length, found)
    }
}

/// The comment that starts here. It ends at the next `%%` on its line, whatever that is in, by
/// `comments/malformed-closing-in-code` and `boundary-across-lines`. One that has no end is not looked for twice: what
/// comes after it on the line has no `%%`. Nor can U+2028 or U+2029 be in it, by captures that are not in the corpus yet.
fn comment(content: &Content, start: Place, steps: &mut Steps) -> Option<marks::Found> {
    let from = start.after(2);
    let rest = content.rest(from);
    let mut pairs = rest.windows(2).enumerate();
    let end = pairs.position(|(at, it)| it == b"%%" || starts_with_separator(rest.get(at..)));
    steps.add(end.unwrap_or(rest.len()) + 2);
    let length = end.filter(|end| rest.get(*end) == Some(&b'%'));
    let to = from.after(offset(length?));
    let after = to.after(2);
    Some(marks::Found { from, to, after })
}

/// As [`find_pair`], for the `$` or the `$$` that ends maths and is not escaped. One `$` has no space before it, and no
/// digit after it, by `beside-text/inline-math--digit-after`. A line ending can be there, by captures that are not in
/// the corpus yet.
fn find_dollars(
    content: &Content,
    start: Place,
    is_display: bool,
    steps: &mut Steps,
) -> (u32, Option<Place>) {
    let block = Content::of_block(content.source, content.lines).unwrap_or(*content);
    let mut place = Some(start);
    while let Some(from) = place {
        let text = block.rest(from);
        let mut before = b'a';
        let mut is_escaped = false;
        let at = text.iter().enumerate().position(|(at, byte)| {
            let after = text.get(at + 1);
            let ends = if is_display {
                after == Some(&b'$')
            } else {
                !matches!(before, b' ' | b'\t') && !after.is_some_and(u8::is_ascii_digit)
            };
            let is_end = *byte == b'$' && !is_escaped && ends;
            is_escaped = *byte == b'\\' && !is_escaped;
            before = *byte;
            is_end
        });
        steps.add(at.unwrap_or(text.len()) + 1);
        if let Some(at) = at {
            let found = from.after(offset(at));
            return (found.at, Some(found));
        }
        place = block.next_line(from);
    }
    (block.block_end(), None)
}

/// As in [`Dollars`], for the `==` that ends a highlight: the next one that has no white space before it.
fn find_equals(content: &Content, start: Place, steps: &mut Steps) -> (u32, Option<Place>) {
    let block = Content::of_block(content.source, content.lines).unwrap_or(*content);
    let mut place = Some(start);
    while let Some(from) = place {
        let line = block.text(from);
        let is_end = |at: usize| {
            let before = line.get(..at).and_then(|it| it.chars().next_back());
            before.is_some_and(|it| !is_white_space(it))
        };
        let pairs = line.as_bytes().windows(2).enumerate();
        let mut ends = pairs.filter(|(at, it)| *it == b"==" && is_end(*at));
        let at = ends.next().map(|(at, _)| at);
        steps.add(at.unwrap_or(line.len()) + 1);
        if let Some(at) = at {
            let found = from.after(offset(at));
            return (found.at, Some(found));
        }
        place = block.next_line(from);
    }
    (block.block_end(), None)
}

impl raw_html::Found {
    fn node(&self) -> (Kind, Place) {
        match self {
            Self::Address(end) => (Kind::Address, *end),
            Self::Html(end) => (Kind::InlineHtml, *end),
        }
    }
}

/// Returns where it ends.
fn add_found(
    source: &str,
    lines: &[Piece],
    start: Place,
    found: &raw_html::Found,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Place {
    let (kind, end) = found.node();
    if !tree.open(kind, start.at) {
        return end;
    }
    match found {
        raw_html::Found::Address(_) => {
            let address = source.get(start.at as usize + 1..end.at as usize - 1);
            let address = address.unwrap_or_default();
            let shown = if raw_html::is_mail(address) {
                raw_html::without_scheme(address)
            } else {
                address
            };
            let shown = end.at - 1 - offset(shown.len());
            let shown = (shown, end.at - 1, None);
            add_decoded(source, shown, Rules::Text, false, tree, steps);
        }
        raw_html::Found::Html(_) => add_text(lines, start, end, tree),
    }
    tree.close(end.at);
    end
}

/// The parts of one that is open, and its end.
fn add_wikilink(source: &str, brackets: Range<u32>, tree: &mut Builder, steps: &mut Steps) {
    let start = brackets.start;
    let link = source.get(start as usize..brackets.end as usize);
    let parts = wikilink::parts(link.unwrap_or_default());
    steps.add(brackets.len());
    let mut add = |kind, range: Range<usize>| {
        tree.leaf(kind, start + offset(range.start), start + offset(range.end));
    };
    add(Kind::Target, parts.target);
    if let Some(fragment) = parts.fragment {
        add(Kind::Fragment, fragment);
    }
    if let Some(alias) = parts.alias {
        add(Kind::Alias, alias);
    }
    tree.close(brackets.end);
}

/// Without a space or a line ending at the start and one at the end, if it has both and also has
/// anything else.
fn without_padding(
    source: &str,
    lines: &[Piece],
    from: Place,
    to: Place,
    steps: &mut Steps,
) -> Option<(Place, Place)> {
    let first = lines.get(from.line)?;
    let last = lines.get(to.line)?;
    let start = match bytes(source, from.at, first.text_end) {
        [] => Place {
            line: from.line + 1,
            at: lines.get(from.line + 1)?.start,
        },
        [b' ', ..] => Place {
            at: from.at + 1,
            ..from
        },
        _ => return None,
    };
    let end = match bytes(source, last.start, to.at) {
        [] => {
            let line = to.line.checked_sub(1)?;
            let at = lines.get(line)?.text_end;
            Place { line, at }
        }
        [.., b' '] => Place {
            at: to.at - 1,
            ..to
        },
        _ => return None,
    };
    let has_more = parts(lines, from, to).any(|(start, end, _)| {
        let text = bytes(source, start, end);
        let spaces = text.iter().take_while(|byte| **byte == b' ').count();
        steps.add(spaces + 1);
        spaces < text.len()
    });
    has_more.then_some((start, end))
}

fn add_text(lines: &[Piece], from: Place, to: Place, tree: &mut Builder) {
    for (start, end, line_end) in parts(lines, from, to) {
        tree.text(start, line_end.unwrap_or(end));
    }
}

/// What counts in a part of something, besides its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    /// Nothing.
    Raw,
    /// Escapes, and entities, also without `;`.
    Text,
    /// Escapes, and entities with `;`.
    Address,
}

/// Adds a node with what is between two places. No inline starts in there.
pub(crate) fn add_part(
    content: &Content,
    kind: Kind,
    (from, to): Span,
    reading: Reading,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    if !tree.open(kind, from.at) {
        return;
    }
    let entities = match reading {
        Reading::Raw => None,
        Reading::Text => Some(Rules::Text),
        Reading::Address => Some(Rules::Address),
    };
    for (start, end, line_end) in parts(content.lines, from, to) {
        match entities {
            Some(rules) => {
                add_decoded(
                    content.source,
                    (start, end, line_end),
                    rules,
                    true,
                    tree,
                    steps,
                );
            }
            None => tree.text(start, line_end.unwrap_or(end)),
        }
    }
    tree.close(to.at);
}

/// Adds the address and the title of a link or a definition.
pub(crate) fn add_parts(
    content: &Content,
    destination: Span,
    title: Option<Span>,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    let kind = Kind::Destination;
    add_part(content, kind, destination, Reading::Address, tree, steps);
    if let Some(title) = title {
        add_part(content, Kind::Title, title, Reading::Text, tree, steps);
    }
}

/// Adds what a link has after its text.
fn add_rest(content: &Content, link: &Found, tree: &mut Builder, steps: &mut Steps) {
    if let Some(target) = link.target {
        add_parts(content, target.destination, target.title, tree, steps);
    }
    if let Some(label) = link.label {
        add_part(content, Kind::Label, label, Reading::Raw, tree, steps);
    }
}

/// Adds text of one line in which only entities count, and escapes, if `with_escapes`. The last number is the
/// end of its line ending, if that is part of it.
fn add_decoded(
    source: &str,
    (start, end, line_end): (u32, u32, Option<u32>),
    rules: Rules,
    with_escapes: bool,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    steps.add((end - start) as usize);
    let mut text = start;
    let mut at = start;
    while let [first, rest @ ..] = bytes(source, at, end) {
        if steps.are_too_many() {
            return;
        }
        let is_escape = *first == b'\\' && with_escapes;
        let found = match rest.first() {
            _ if !matches!(first, b'&' | b'\\') => None,
            Some(next) if is_escape => is_escapable(*next).then_some((Kind::Escape, 2)),
            Some(_) => {
                let here = source.get(at as usize..end as usize);
                let entity = entity::find(here.unwrap_or_default(), rules, steps);
                entity.map(|(length, _)| (Kind::Entity, offset(length)))
            }
            // The line ending is what is escaped.
            None => line_end
                .filter(|_| is_escape)
                .map(|line_end| (Kind::Escape, line_end - at)),
        };
        if let Some((kind, length)) = found {
            tree.text(text, at);
            tree.leaf(kind, at, at + length);
            at += length;
            text = at;
        } else {
            at += 1;
        }
    }
    tree.text(text, line_end.unwrap_or(end));
}

fn bytes(source: &str, start: u32, end: u32) -> &[u8] {
    source
        .as_bytes()
        .get(start as usize..end as usize)
        .unwrap_or_default()
}

/// How many spaces before the end of a line make its line ending a [`Kind::HardBreak`]. One is not enough.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/break.js`, © Titus Wormer, © Christopher Jeffrey, MIT, see
/// THIRD-PARTY.md. Changed: ported to work on lines.
fn spaces_at_end(source: &str, start: u32, end: u32, steps: &mut Steps) -> u32 {
    let text = bytes(source, start, end).iter().rev();
    let count = text.take_while(|byte| **byte == b' ').count();
    steps.add(count);
    if count < 2 { 0 } else { offset(count) }
}

/// A line ending can be escaped too, which makes a [`Kind::HardBreak`].
fn is_escapable(byte: u8) -> bool {
    byte.is_ascii_punctuation()
}

/// Whether anything but text can start here.
fn can_start(byte: &u8) -> bool {
    matches!(
        byte,
        b'\\'
            | b'`'
            | b'['
            | b'!'
            | b'#'
            | b'^'
            | b'$'
            | b'%'
            | b'='
            | b'<'
            | b'&'
            | b'*'
            | b'_'
            | b'~'
    )
}

/// How many backticks there are at the start.
fn run(text: &[u8]) -> u32 {
    text.iter().take_while(|byte| **byte == b'`').count() as u32
}

/// The runs of backticks in a block, found in one pass when they are first needed. They answer where
/// the next run of a length is, without looking at the text again.
///
/// The parser asks from left to right. So for each length there is a cursor, which never goes back.
#[derive(Debug, Default)]
struct Runs {
    most: usize,
    is_known: bool,
    runs: Vec<Run>,
    /// By length. All of them together are as long as the text at most, so there are few: 2,000 for
    /// 2 MB.
    lengths: Vec<Length>,
}

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Run {
    start: u32,
    /// The index of the next one that is as long, or [`NONE`].
    next: u32,
}

#[derive(Clone, Copy, Debug)]
struct Length {
    length: u32,
    /// The index of the first run of this length that may still be asked for, or [`NONE`].
    cursor: u32,
    last: u32,
}

impl Runs {
    fn find(&mut self, source: &str, lines: &[Piece], steps: &mut Steps) -> Result<(), Refusal> {
        self.is_known = true;
        self.runs.clear();
        self.lengths.clear();
        let found = || lines.iter().flat_map(|line| runs_of(source, line));
        let count = found().take(self.most.saturating_add(1)).count();
        if count > self.most {
            return Err(Refusal::TooManyMarkers);
        }
        if count > self.runs.capacity() {
            // Dropped first. Growing would copy, and have both in memory.
            self.runs = Vec::new();
            self.runs
                .try_reserve_exact(count)
                .map_err(|_| Refusal::OutOfMemory)?;
        }
        for (start, length) in found() {
            self.add(start, length, steps)?;
        }
        if let (Some(first), Some(last)) = (lines.first(), lines.last()) {
            steps.add(2 * (last.text_end - first.start) as usize);
        }
        Ok(())
    }

    fn add(&mut self, start: u32, length: u32, steps: &mut Steps) -> Result<(), Refusal> {
        let id = self.runs.len() as u32;
        self.runs.push(Run { start, next: NONE });
        steps.add(self.lengths.len().checked_ilog2().unwrap_or(0) as usize);
        let new = Length {
            length,
            cursor: id,
            last: id,
        };
        match self.lengths.binary_search_by_key(&length, |it| it.length) {
            Ok(index) => {
                let Some(known) = self.lengths.get_mut(index) else {
                    return Ok(());
                };
                let before = std::mem::replace(&mut known.last, id);
                if let Some(run) = self.runs.get_mut(before as usize) {
                    run.next = id;
                }
            }
            Err(index) => {
                steps.add(self.lengths.len() - index);
                self.lengths
                    .try_reserve(1)
                    .map_err(|_| Refusal::OutOfMemory)?;
                self.lengths.insert(index, new);
            }
        }
        Ok(())
    }

    /// The length and the start of a run that is not before `from`: the longest length up to
    /// `most` that there is, and the first run of it. The start of `range` must not be less than the last time.
    /// What is after its end stays for a later question.
    ///
    /// It looks at `most` lengths at most, which is as many bytes as the parser goes on by.
    fn next(&mut self, range: Range<u32>, most: u32, steps: &mut Steps) -> Option<(u32, u32)> {
        let count = self.lengths.partition_point(|it| it.length <= most);
        for length in self.lengths.iter_mut().take(count).rev() {
            steps.add(1);
            while let Some(run) = self.runs.get(length.cursor as usize) {
                if run.start >= range.end {
                    break;
                }
                if run.start >= range.start {
                    return Some((length.length, run.start));
                }
                steps.add(1);
                length.cursor = run.next;
            }
        }
        None
    }
}

/// The start and the length of each.
fn runs_of(source: &str, line: &Piece) -> impl Iterator<Item = (u32, u32)> {
    let end = line.text_end;
    let mut at = line.start;
    std::iter::from_fn(move || {
        let rest = bytes(source, at, end);
        let start = rest.iter().position(|byte| *byte == b'`')?;
        let length = run(rest.get(start..).unwrap_or_default());
        let start = at + start as u32;
        at = start + length;
        Some((start, length))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::pieces;
    use crate::tree::{DEEPEST_INLINE, Document};

    const MOST: usize = 1 << 20;

    /// Every node but text, and the content of code.
    fn found(source: &str) -> Vec<(Kind, Range<usize>)> {
        let mut steps = Steps::default();
        let lines = pieces(source, 0, MOST, &mut steps).unwrap();
        let mut tree = Builder::new(source.len() as u32, MOST);
        Inlines::new(MOST).parse(source, &lines, true, &mut tree, &mut steps);
        let note = Document::new(source, tree.finish().unwrap());
        let mut found = Vec::new();
        for id in note.children(note.root()) {
            let kind = note.kind(id);
            if kind == Kind::Text {
                continue;
            }
            found.push((kind, note.span(id)));
            if kind == Kind::CodeSpan {
                let first = note.children(id).next().unwrap();
                let last = note.children(id).last().unwrap();
                found.push((Kind::Text, note.span(first).start..note.span(last).end));
            }
        }
        found
    }

    /// The rule as remark-parse 8 has it: it tries at each place, and searches from there. Only
    /// for lines that end with LF.
    fn literal(source: &str) -> Vec<(Kind, Range<usize>)> {
        let source = source.strip_suffix('\n').unwrap_or(source).as_bytes();
        let mut found = Vec::new();
        let mut at = 0;
        while at < source.len() {
            let rest = &source[at..];
            let escaped = rest.get(1).filter(|_| rest[0] == b'\\');
            let spaces = rest.iter().take_while(|byte| **byte == b' ').count();
            if spaces >= 2 && rest.get(spaces) == Some(&b'\n') {
                found.push((Kind::HardBreak, at..at + spaces + 1));
                at += spaces + 1;
            } else if escaped == Some(&b'\n') {
                found.push((Kind::HardBreak, at..at + 2));
                at += 2;
            } else if escaped
                .is_some_and(|next| b"!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~".contains(next))
            {
                found.push((Kind::Escape, at..at + 2));
                at += 2;
            } else if let Some((from, to)) = literal_code(rest) {
                let fence = run(rest) as usize;
                let end = at + to + fence;
                let inside = &rest[from..to];
                let is_space = |byte: &u8| matches!(byte, b' ' | b'\n');
                let is_padded = inside.len() > 2
                    && is_space(&inside[0])
                    && is_space(&inside[inside.len() - 1])
                    && !inside.iter().all(is_space);
                let cut = usize::from(is_padded);
                found.push((Kind::CodeSpan, at..end));
                found.push((Kind::Text, at + from + cut..at + to - cut));
                at = end;
            } else {
                at += 1;
            }
        }
        found
    }

    fn literal_code(text: &[u8]) -> Option<(usize, usize)> {
        let fence = run(text) as usize;
        let mut at = fence;
        while fence > 0 && at < text.len() {
            let length = run(&text[at..]) as usize;
            if length == fence {
                return Some((fence, at));
            }
            at += length.max(1);
        }
        None
    }

    fn check(source: &str) {
        assert_eq!(found(source), literal(source), "{source:?}");
    }

    #[test]
    fn all_short_texts_follow_the_literal_rule() {
        const CHARACTERS: [char; 5] = ['`', 'a', '\\', ' ', '\n'];
        for length in 0..=8 {
            for number in 0..5_usize.pow(length) {
                let digits = (0..length).map(|place| number / 5_usize.pow(place) % 5);
                check(&digits.map(|digit| CHARACTERS[digit]).collect::<String>());
            }
        }
    }

    #[test]
    fn runs_of_all_lengths_follow_the_literal_rule() {
        let runs = |lengths: &mut dyn Iterator<Item = usize>| {
            let runs: Vec<_> = lengths.map(|length| "`".repeat(length)).collect();
            runs.join("a")
        };
        for most in 1..=40 {
            check(&runs(&mut (1..=most).rev()));
            check(&runs(&mut (1..=most)));
            check(&runs(&mut (1..=most).chain((1..=most).rev())));
            check(&runs(&mut (1..=most).rev().step_by(2)));
            check(&format!("\\{}", runs(&mut (1..=most).rev())));
        }
        let mut state = 88_172_645_463_325_252_u64;
        for _ in 0..20_000 {
            let mut next = |below: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % below) as usize
            };
            let count = next(12);
            let mut text = String::new();
            for _ in 0..count {
                text.push_str(&"`".repeat(next(7)));
                text.push_str(["a", "\\", " ", "\n", "\\a", "b "][next(6)]);
            }
            check(&text);
        }
    }

    #[test]
    fn what_is_too_deep_is_text() {
        let kinds = |source: &str, depth: usize| {
            let lines = pieces(source, 0, MOST, &mut Steps::default()).unwrap();
            let mut tree = Builder::new(source.len() as u32, MOST);
            for _ in 0..depth {
                assert!(tree.open(Kind::CodeSpan, 0));
            }
            Inlines::new(MOST).parse(source, &lines, true, &mut tree, &mut Steps::default());
            (0..depth).for_each(|_| tree.close(source.len() as u32));
            let note = Document::new(source, tree.finish().unwrap());
            let kinds: Vec<_> = note
                .walk()
                .skip(depth + 1)
                .map(|id| note.kind(id))
                .collect();
            kinds
        };
        use Kind::{CodeSpan, Embed, Escape, Target, Text};
        let [code, embed] = ["`a` \\*", "![[a]] \\*"];
        let expected = [CodeSpan, Text, Text, Escape];
        assert_eq!(kinds(code, DEEPEST_INLINE), expected);
        let expected = [Embed, Target, Text, Escape];
        assert_eq!(kinds(embed, DEEPEST_INLINE), expected);
        for source in [code, embed] {
            assert_eq!(kinds(source, DEEPEST_INLINE + 1), [Text, Escape]);
        }
    }

    #[test]
    fn memory_is_used_again() {
        let mut inlines = Inlines::new(MOST);
        for source in ["`a` `b` ``c`` `d", "`a``", "``a` b` ``", "a"] {
            let mut steps = Steps::default();
            let lines = pieces(source, 0, MOST, &mut steps).unwrap();
            let mut tree = Builder::new(source.len() as u32, MOST);
            inlines.parse(source, &lines, true, &mut tree, &mut steps);
            let mut fresh = Builder::new(source.len() as u32, MOST);
            Inlines::new(MOST).parse(source, &lines, true, &mut fresh, &mut steps);
            let spans = |tree: Builder| {
                let note = Document::new(source, tree.finish().unwrap());
                let spans: Vec<_> = note
                    .walk()
                    .map(|id| (note.kind(id), note.span(id)))
                    .collect();
                spans
            };
            assert_eq!(spans(tree), spans(fresh));
        }
    }
}
