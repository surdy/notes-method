//! Finds where links, images and references end, and what is in them.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/link.js` and `lib/tokenize/reference.js`, © Titus Wormer,
//! © Christopher Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work on lines, and nothing is searched
//! twice. There each `[` reads on from its own place to its `]`, and from there to the end of the address. Here
//! one pass over the block answers for all of them, since neither depends on where a content ends.

use crate::chars::is_white_space;
use crate::source::{Answer, Content, Place, Steps, offset};
use crate::tree::{Kind, Refusal};

/// From a place up to, and without, another one.
pub(crate) type Span = (Place, Place);

/// What is in the parentheses after a link, without its marks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
    pub(crate) destination: Span,
    pub(crate) title: Option<Span>,
}

/// Something that starts with a `[`, or with `![`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Found {
    pub(crate) kind: Kind,
    /// What is in the brackets.
    pub(crate) content: Span,
    /// Only a [`Kind::Link`] and a [`Kind::Image`] have it.
    pub(crate) target: Option<Target>,
    /// Of a reference, if it has a second pair of brackets. Without anything in there it is empty.
    pub(crate) label: Option<Span>,
    pub(crate) after: Place,
}

impl Found {
    /// What the definition has to have as its label.
    pub(crate) fn name(&self) -> Span {
        self.label
            .filter(|(from, to)| from.at < to.at)
            .unwrap_or(self.content)
    }
}

const NONE: u32 = u32::MAX;

/// A `[` that has no backslash before it.
#[derive(Clone, Copy, Debug)]
struct Bracket {
    start: u32,
    /// Its `]`, or [`NONE`]. While that is not known, the index of the open one before it.
    close: u32,
    /// That of its `]`, in the block.
    line: u32,
    /// Where the link ends, or [`NONE`], if there is no address after the `]`.
    end: u32,
}

/// The brackets of a block, found in one pass when they are first needed.
#[derive(Debug, Default)]
pub(crate) struct Links {
    most: usize,
    is_known: bool,
    brackets: Vec<Bracket>,
    /// The first one that may still be asked for.
    next: usize,
    waiting: Waiting,
    /// The last `[^` that is no footnote, because it is where a label would be: `[a][^1]` is text, whether or not there is
    /// a footnote.
    refused: Option<u32>,
}

impl Links {
    /// `most` is how many brackets a block may have.
    pub(crate) fn new(most: usize) -> Self {
        Self {
            most,
            ..Self::default()
        }
    }

    /// Another block comes.
    pub(crate) fn forget(&mut self) {
        self.is_known = false;
        self.refused = None;
    }

    pub(crate) fn is_refused(&self, footnote: Place) -> bool {
        self.refused == Some(footnote.at)
    }

    /// What starts with the `[` at `open`. The questions come in the order of the note, and once for each.
    ///
    /// `is_taken` says whether there can be something of this kind. It is asked before the parts of a link are read.
    /// Else a link that is dropped would be read for all that start in its address.
    pub(crate) fn find(
        &mut self,
        content: &Content,
        open: Place,
        is_image: bool,
        is_taken: impl Fn(Kind) -> bool,
        steps: &mut Steps,
    ) -> Result<Option<Found>, Refusal> {
        // Nor is it the text of a link, by captures of `[a][^1](b)` that are not in the corpus yet.
        if self.refused == Some(open.at) {
            return Ok(None);
        }
        if !self.is_known {
            self.is_known = true;
            self.read(content, steps)?;
        }
        while let Some(bracket) = self.brackets.get(self.next) {
            if bracket.start >= open.at {
                break;
            }
            steps.add(1);
            self.next += 1;
        }
        let bracket = self.brackets.get(self.next);
        let Some(bracket) = bracket.filter(|it| it.start == open.at && it.close < content.end.at)
        else {
            return Ok(None);
        };
        let close = Place {
            line: bracket.line as usize,
            at: bracket.close,
        };
        let inner = self.brackets.get(self.next + 1);
        let has_brackets = inner.is_some_and(|inner| inner.start < close.at);
        let text = (open.after(1), close);
        if bracket.end <= content.end.at {
            let kind = if is_image { Kind::Image } else { Kind::Link };
            if !is_taken(kind) {
                return Ok(None);
            }
            if let Some((target, after)) = target(content, close.after(2), steps) {
                return Ok(Some(Found {
                    kind,
                    content: text,
                    target: Some(target),
                    label: None,
                    after,
                }));
            }
        }
        let found = reference(content, text, has_brackets, is_image, steps);
        // By `links/boundary-target-reference-footnote-as-label`, and with a definition of `a` by a capture that is
        // not in the corpus yet.
        let is_footnote = |found: &Found| content.rest(found.name().0).first() == Some(&b'^');
        if found.as_ref().is_some_and(is_footnote) {
            // `[^1][^2]` has no label, but two footnotes.
            let has_text = content.rest(text.0).first() != Some(&b'^');
            if has_text {
                self.refused = Some(close.at + 1);
            }
            return Ok(None);
        }
        Ok(found.filter(|found| is_taken(found.kind)))
    }

    fn read(&mut self, content: &Content, steps: &mut Steps) -> Result<(), Refusal> {
        self.brackets.clear();
        self.next = 0;
        let lines = content.lines.iter().map(|line| line.text(content.source));
        let bytes = lines.flat_map(str::bytes);
        let count = bytes.filter(|byte| *byte == b'[').count();
        if count > self.most {
            return Err(Refusal::TooManyMarkers);
        }
        if count > self.brackets.capacity() {
            // Dropped first. Growing would copy, and have both in memory.
            self.brackets = Vec::new();
            self.brackets
                .try_reserve_exact(count)
                .map_err(|_| Refusal::OutOfMemory)?;
        }
        let block = Content::of_block(content.source, content.lines).unwrap_or(*content);
        let mut reader = Reader {
            content: block,
            brackets: &mut self.brackets,
            waiting: &mut self.waiting,
            open: NONE,
            depth: 0,
            closed: None,
            is_fresh: false,
            titles: Default::default(),
        };
        reader.read(steps)
    }
}

/// Which links wait for the end of their address. All that wait for the same thing are answered at once.
#[derive(Debug, Default)]
struct Waiting {
    /// For white space, or for the `)` at this depth. That of a later one is always deeper.
    plain: Vec<(u32, u32)>,
    /// For a `>` on the line.
    in_angles: Vec<u32>,
}

struct Reader<'a> {
    content: Content<'a>,
    brackets: &'a mut Vec<Bracket>,
    waiting: &'a mut Waiting,
    /// The index of the last `[` that has no `]` yet.
    open: u32,
    /// How many `(` are open, whatever is between them.
    depth: u32,
    /// The index of the bracket that has just been closed, and the place after it.
    closed: Option<(u32, u32)>,
    /// There was nothing but white space since the last `](`.
    is_fresh: bool,
    /// Where a link with a title ends, for each of the three marks.
    titles: [Answer<u32>; 3],
}

impl Reader<'_> {
    fn read(&mut self, steps: &mut Steps) -> Result<(), Refusal> {
        self.waiting.plain.clear();
        self.waiting.in_angles.clear();
        for (line, piece) in self.content.lines.iter().enumerate() {
            let is_ending_escaped = self.line(line, steps)?;
            self.waiting.in_angles.clear();
            let end = Place {
                line,
                at: piece.text_end,
            };
            if is_ending_escaped {
                self.is_fresh = false;
            } else if self.content.next_line(end).is_some() {
                self.white_space(end, steps);
            }
        }
        while let Some(bracket) = self.brackets.get_mut(self.open as usize) {
            self.open = std::mem::replace(&mut bracket.close, NONE);
        }
        Ok(())
    }

    /// Returns whether the line ends with a backslash, which takes the line ending along.
    fn line(&mut self, line: usize, steps: &mut Steps) -> Result<bool, Refusal> {
        let start = self.content.lines.get(line).map_or(0, |line| line.start);
        let text = self.content.text(Place { line, at: start });
        steps.add(2 * text.len() + 1);
        let mut characters = text.char_indices();
        while let Some((at, character)) = characters.next() {
            let place = Place {
                line,
                at: start + offset(at),
            };
            let was_fresh = std::mem::replace(&mut self.is_fresh, false);
            match character {
                '\\' => match characters.next() {
                    // Only in angle brackets a backslash changes nothing.
                    Some((_, '>')) => self.angle(place.after(1), steps),
                    Some(_) => {}
                    None => return Ok(true),
                },
                '[' => {
                    let index = offset(self.brackets.len());
                    self.brackets.push(Bracket {
                        start: place.at,
                        close: self.open,
                        line: 0,
                        end: NONE,
                    });
                    self.open = index;
                }
                ']' => {
                    if let Some(bracket) = self.brackets.get_mut(self.open as usize) {
                        let before = std::mem::replace(&mut bracket.close, place.at);
                        bracket.line = offset(line);
                        self.closed = Some((self.open, place.at + 1));
                        self.open = before;
                    }
                }
                '(' => {
                    self.depth += 1;
                    if let Some((index, _)) = self.closed.filter(|(_, after)| *after == place.at) {
                        let waiting = &mut self.waiting.plain;
                        let room = waiting.try_reserve(1);
                        room.map_err(|_| Refusal::OutOfMemory)?;
                        waiting.push((index, self.depth));
                        self.is_fresh = true;
                    }
                }
                ')' => {
                    let is_its_own = |waiting: &(u32, u32)| waiting.1 == self.depth;
                    if self.waiting.plain.last().is_some_and(is_its_own) {
                        let link = self.waiting.plain.pop();
                        self.end(link.map(|(index, _)| index), Some(place.at + 1));
                    }
                    self.depth = self.depth.saturating_sub(1);
                }
                '<' if was_fresh => {
                    if let Some((index, _)) = self.waiting.plain.pop() {
                        let room = self.waiting.in_angles.try_reserve(1);
                        room.map_err(|_| Refusal::OutOfMemory)?;
                        self.waiting.in_angles.push(index);
                    }
                }
                '>' => self.angle(place, steps),
                character if is_white_space(character) => {
                    self.is_fresh = was_fresh;
                    self.white_space(place, steps);
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// It ends the addresses that have started.
    fn white_space(&mut self, at: Place, steps: &mut Steps) {
        let count = self.waiting.plain.len() - usize::from(self.is_fresh);
        if count == 0 {
            return;
        }
        let end = self.after_address(at, steps);
        let mut plain = std::mem::take(&mut self.waiting.plain);
        steps.add(count);
        for (index, _) in plain.drain(..count) {
            self.end([index], end);
        }
        self.waiting.plain = plain;
    }

    /// The `>` ends the addresses that started with `<`.
    fn angle(&mut self, at: Place, steps: &mut Steps) {
        if self.waiting.in_angles.is_empty() {
            return;
        }
        let end = self.after_address(at.after(1), steps);
        let mut in_angles = std::mem::take(&mut self.waiting.in_angles);
        steps.add(in_angles.len());
        self.end(in_angles.drain(..), end);
        self.waiting.in_angles = in_angles;
    }

    fn end(&mut self, links: impl IntoIterator<Item = u32>, end: Option<u32>) {
        for index in links {
            if let Some(bracket) = self.brackets.get_mut(index as usize) {
                bracket.end = end.unwrap_or(NONE);
            }
        }
    }

    /// Where the link ends, if there is nothing more than a title.
    fn after_address(&mut self, from: Place, steps: &mut Steps) -> Option<u32> {
        let content = &self.content;
        let (at, next) = skip_white_space(content, from, steps);
        let title = match next? {
            ')' => return Some(at.at + 1),
            '"' => 0,
            '\'' => 1,
            '(' => 2,
            _ => return None,
        };
        let title = self.titles.get_mut(title).filter(|_| from.at < at.at)?;
        title.get(at, || {
            let Some(end) = title_end(content, at, steps) else {
                return (content.block_end(), None);
            };
            let (after, next) = skip_white_space(content, end.after(1), steps);
            // The mark can start a title too.
            (
                end.at - 1,
                next.filter(|it| *it == ')').map(|_| after.at + 1),
            )
        })
    }
}

/// The first character that is no white space, and its place.
fn skip_white_space(content: &Content, from: Place, steps: &mut Steps) -> (Place, Option<char>) {
    let mut place = from;
    loop {
        steps.add(1);
        let next = content.character(place);
        match next.filter(|it| is_white_space(*it)) {
            None => return (place, next),
            Some(space) => place = after(content, place, space),
        }
    }
}

/// `character` is the one at this place.
fn after(content: &Content, place: Place, character: char) -> Place {
    match content.next_line(place) {
        Some(next) if content.rest(place).is_empty() => next,
        _ => place.after(offset(character.len_utf8())),
    }
}

/// Where the mark is that ends the title which starts with the mark at `start`.
fn title_end(content: &Content, start: Place, steps: &mut Steps) -> Option<Place> {
    let mark = match content.character(start)? {
        '(' => ')',
        mark => mark,
    };
    let mut place = start.after(1);
    loop {
        steps.add(1);
        let character = content.character(place)?;
        if character == mark {
            return Some(place);
        }
        place = after(content, place, character);
        if character == '\\' {
            place = after(content, place, content.character(place)?);
        }
    }
}

/// Reads the address and the title of a link that is known to have its end, and returns that too. `from` is
/// after the `(`.
fn target(content: &Content, from: Place, steps: &mut Steps) -> Option<(Target, Place)> {
    let (start, first) = skip_white_space(content, from, steps);
    let mut end = start;
    let destination = if first? == '<' {
        let text = content.rest(start);
        let length = text.iter().position(|byte| *byte == b'>')?;
        steps.add(length);
        end = start.after(offset(length + 1));
        (start.after(1), start.after(offset(length)))
    } else {
        let mut depth = 0_usize;
        loop {
            steps.add(1);
            let character = content.character(end)?;
            match character {
                '(' => depth += 1,
                ')' if depth == 0 => break,
                ')' => depth -= 1,
                character if is_white_space(character) => break,
                _ => {}
            }
            end = after(content, end, character);
            if character == '\\' {
                end = after(content, end, content.character(end)?);
            }
        }
        (start, end)
    };
    let (next, mark) = skip_white_space(content, end, steps);
    let (title, after) = if mark? == ')' {
        (None, next)
    } else {
        let end = title_end(content, next, steps)?;
        let after = skip_white_space(content, end.after(1), steps).0;
        (Some((next.after(1), end)), after)
    };
    let target = Target { destination, title };
    Some((target, after.after(1)))
}

/// `[text][label]`, `[text][]` or `[text]`. Whether there is a definition is another question.
fn reference(
    content: &Content,
    text: Span,
    has_brackets: bool,
    is_image: bool,
    steps: &mut Steps,
) -> Option<Found> {
    let close = text.1;
    let after = close.after(1);
    let mut found = Found {
        kind: if is_image {
            Kind::ImageReference
        } else {
            Kind::Reference
        },
        content: text,
        target: None,
        label: None,
        after,
    };
    if content.rest(after).first() == Some(&b'[') {
        let start = after.after(1);
        found.label = label_end(content, start, steps).map(|end| (start, end));
        // With another `[` in it, it is no label. But its first bracket goes, by
        // `commonmark/links/a411cc890b`.
        found.after = found.label.map_or(start, |(_, end)| end.after(1));
    } else if text.0.at == close.at {
        return None;
    }
    let has_label = found.label.is_some_and(|(from, to)| from.at < to.at);
    (has_label || !has_brackets).then_some(found)
}

/// The `]` after a label, which has no brackets in it but for those with a backslash.
fn label_end(content: &Content, from: Place, steps: &mut Steps) -> Option<Place> {
    let mut place = from;
    loop {
        steps.add(1);
        let character = content.character(place)?;
        match character {
            ']' => return Some(place),
            '[' => return None,
            _ => place = after(content, place, character),
        }
        if character == '\\' {
            place = after(content, place, content.character(place)?);
        }
    }
}
