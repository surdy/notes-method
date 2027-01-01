//! Footnotes: `[^label]` and what `[^label]:` says for it, and `^[text]`, which has its text in place.
//!
//! From captures alone, in `handwritten/footnotes` and `interactions/in-footnotes`.

use crate::block::continues_footnote;
use crate::case;
use crate::container::white_space;
use crate::definition::Ahead;
use crate::source::{Answer, Content, Lines, Piece, Place, Steps, offset};
use crate::tree::{Document, Kind, NodeId, Refusal};
use std::borrow::Cow;
use std::ops::Range;

/// How far in a line has to be, to go on with a definition after a blank line. As much is taken off each line.
const INDENTATION: usize = 4;

/// Where the label ends that starts behind a `[^`. The first `]` ends it, also after a backslash. It has no space, tab
/// or line ending in it, and any other character, but at least one.
fn label_end(text: &[u8]) -> Result<usize, usize> {
    let is_end = |byte: &u8| matches!(byte, b']' | b' ' | b'\t');
    let end = text.iter().position(is_end).unwrap_or(text.len());
    if end > 0 && text.get(end) == Some(&b']') {
        Ok(end)
    } else {
        Err(end)
    }
}

/// The marks of a definition at the start of a line, up to its label, and up to what is behind them.
pub(crate) fn opening(line: &str, steps: &mut Steps) -> Option<(Range<usize>, usize)> {
    let marks = line.trim_start_matches([' ', '\t']);
    let label = marks.strip_prefix("[^")?;
    let end = label_end(label.as_bytes());
    let (Ok(length) | Err(length)) = end;
    steps.add(length + 2);
    let after = label.get(end.ok()?..)?.strip_prefix("]:")?;
    let start = line.len() - label.len();
    Some((start..start + length, line.len() - after.len()))
}

/// Which lines belong to the definition that starts in the first of them. Moves the start of each of them behind what
/// the definition takes, and returns their number.
///
/// Right below another one of its lines, any line goes on with it that could not end a paragraph, whatever the
/// definition ends with. So text goes on after a heading in it, too. Behind blank lines, or if there is nothing behind its
/// marks, a line has to be further in.
pub(crate) fn definition(
    source: &str,
    pieces: &mut [Piece],
    is_ended: bool,
    ahead: &mut Ahead,
    steps: &mut Steps,
) -> Option<usize> {
    let first = pieces.first()?.text(source);
    let (_, start) = opening(first, steps)?;
    let after = first.get(start..)?;
    // A space behind them is something, by captures that are not in the corpus yet.
    let mut is_below_blank = after.is_empty();
    let mut count = 1;
    for index in 1..pieces.len() {
        let rest = pieces.get(index..).unwrap_or_default();
        let lines = Lines::new(rest, is_ended);
        let Some(line) = lines.get(0).filter(|_| !steps.are_too_many()) else {
            break;
        };
        let text = line.text(source);
        steps.add(INDENTATION);
        let (taken, columns) = white_space(text, INDENTATION);
        // One that is further in belongs to it even if it has only spaces and tabs.
        if taken == text.len() {
            is_below_blank = true;
            continue;
        }
        if columns < INDENTATION
            && (is_below_blank || !continues_footnote(source, lines, ahead, steps))
        {
            break;
        }
        is_below_blank = false;
        count = index + 1;
    }
    for (index, line) in pieces.iter_mut().take(count).enumerate() {
        if index == 0 {
            line.start += offset(start);
        }
        line.start += offset(white_space(line.text(source), INDENTATION).0);
    }
    Some(count)
}

/// A `[` behind which its `]` is known.
#[derive(Clone, Copy, Debug)]
struct Bracket {
    start: u32,
    /// Its `]`, or [`NONE`], and the number of its line in the block. While that is not known, the index of the open one
    /// before it.
    close: u32,
    line: u32,
}

const NONE: u32 = u32::MAX;

/// How often the brackets of a block are read again, because one starts in what looked like code. That takes a backtick in
/// something else, such as a link. What starts after so many is text.
const MOST_READ: u32 = 8;

/// Finds footnotes in a text.
#[derive(Debug, Default)]
pub(crate) struct Notes {
    most: usize,
    /// How often the brackets of this block were read.
    count: u32,
    brackets: Vec<Bracket>,
    /// The first of them that may still be asked for.
    next: usize,
    /// Runs of backticks: how many there are, and where.
    runs: Vec<(u32, u32)>,
    labels: Answer<Place>,
}

impl Notes {
    /// `most` is how many brackets a block may have, and how many runs of backticks.
    pub(crate) fn new(most: usize) -> Self {
        Self {
            most,
            ..Self::default()
        }
    }

    /// Another block comes.
    pub(crate) fn forget(&mut self) {
        self.count = 0;
        self.labels = Answer::default();
    }

    /// Where the `]` is that ends the label behind the `[^` at `start`.
    pub(crate) fn label(
        &mut self,
        content: &Content,
        start: Place,
        steps: &mut Steps,
    ) -> Option<Place> {
        let from = start.after(2);
        let line = content.lines.get(from.line)?;
        // An empty one has its `]` there, and is none.
        let end = self.labels.get(from, || {
            let end = label_end(content.bytes(from.at, line.text_end));
            let (Ok(length) | Err(length)) = end;
            steps.add(length + 1);
            let place = from.after(offset(length));
            (place.at, end.ok().map(|_| place))
        });
        end.filter(|end| from.at < end.at && end.at < content.end.at)
    }

    /// Where the `]` is that ends the footnote with the `[` at `open`. The questions come in the order of the note.
    ///
    /// Pairs of brackets count, and nothing is looked over but code and what a backslash hides, by `inline-footnote--…` and
    /// `footnotes/boundary-note-inline-with-bracket-…`. Backticks that have no end hide all that is behind them.
    pub(crate) fn inline(
        &mut self,
        content: &Content,
        open: Place,
        steps: &mut Steps,
    ) -> Result<Option<Place>, Refusal> {
        let is_asked = |bracket: &Bracket| bracket.start == open.at;
        // Those of the block before are all before it.
        if !self.find(open.at, steps).is_some_and(is_asked) {
            if self.count >= MOST_READ {
                return Ok(None);
            }
            self.count += 1;
            self.read(content, open, steps)?;
        }
        let bracket = self.brackets.get(self.next);
        let bracket = bracket.filter(|it| it.close < content.end.at);
        Ok(bracket.map(|it| Place {
            line: it.line as usize,
            at: it.close,
        }))
    }

    /// The first bracket at this place or after it.
    fn find(&mut self, at: u32, steps: &mut Steps) -> Option<&Bracket> {
        while self.brackets.get(self.next).is_some_and(|it| it.start < at) {
            steps.add(1);
            self.next += 1;
        }
        self.brackets.get(self.next)
    }

    /// All brackets from this one on.
    fn read(&mut self, content: &Content, from: Place, steps: &mut Steps) -> Result<(), Refusal> {
        self.brackets.clear();
        self.runs.clear();
        self.next = 0;
        let block = Content::of_block(content.source, content.lines).unwrap_or(*content);
        let lines = || std::iter::successors(Some(from), |place| block.next_line(*place));
        for line in lines() {
            let text = block.rest(line);
            let mut at = 0;
            steps.add(text.len() + 1);
            while let Some(before) = text
                .get(at..)
                .and_then(|it| it.iter().position(|it| *it == b'`'))
            {
                at += before;
                let length = backticks(text, at);
                push(
                    &mut self.runs,
                    (offset(length), line.at + offset(at)),
                    self.most,
                )?;
                at += length;
            }
        }
        self.runs.sort_unstable();
        steps.add(8 * self.runs.len());
        let mut open = NONE;
        // Before this is code.
        let mut after_code = from.at;
        for line in lines() {
            let text = block.rest(line);
            let mut at = after_code.saturating_sub(line.at) as usize;
            steps.add(text.len().saturating_sub(at) + 1);
            while let Some(byte) = text.get(at) {
                let place = line.at + offset(at);
                match byte {
                    b'\\' => at += 1,
                    b'[' => {
                        let bracket = Bracket {
                            start: place,
                            close: open,
                            line: NONE,
                        };
                        open = offset(self.brackets.len());
                        push(&mut self.brackets, bracket, self.most)?;
                    }
                    b']' => {
                        if let Some(bracket) = self.brackets.get_mut(open as usize) {
                            open = std::mem::replace(&mut bracket.close, place);
                            bracket.line = offset(line.line);
                        }
                    }
                    b'`' => {
                        let length = backticks(text, at);
                        let run = (offset(length), place);
                        let end = self.runs.partition_point(|it| *it <= run);
                        steps.add(self.runs.len().checked_ilog2().unwrap_or(0) as usize);
                        let end = self.runs.get(end).filter(|it| it.0 == run.0);
                        match end {
                            Some(end) => after_code = end.1 + end.0,
                            // What is open has no end, and the rest is read as from there on.
                            None => {
                                self.close_none(open);
                                open = NONE;
                                after_code = place + run.0;
                            }
                        }
                        at = (after_code - line.at) as usize;
                        continue;
                    }
                    _ => {}
                }
                at += 1;
            }
        }
        self.close_none(open);
        Ok(())
    }

    /// Those that are open have no end.
    fn close_none(&mut self, last: u32) {
        let mut open = last;
        while let Some(bracket) = self.brackets.get_mut(open as usize) {
            open = std::mem::replace(&mut bracket.close, NONE);
        }
    }
}

fn backticks(text: &[u8], at: usize) -> usize {
    let rest = text.get(at..).unwrap_or_default();
    rest.iter().take_while(|byte| **byte == b'`').count()
}

fn push<T>(list: &mut Vec<T>, value: T, most: usize) -> Result<(), Refusal> {
    if list.len() >= most {
        return Err(Refusal::TooManyMarkers);
    }
    list.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
    list.push(value);
    Ok(())
}

/// A label in lower case, which is how two of them are compared. That is not without case: `ß` is not `SS`.
pub(crate) fn lower_case(label: &str) -> Result<Cow<'_, str>, Refusal> {
    if !label.chars().any(|it| it.to_lowercase().ne([it])) {
        return Ok(Cow::Borrowed(label));
    }
    case::lower(label).map(Cow::Owned)
}

/// One with a zero before it is none.
pub(crate) fn number_in_label(note: &Document, id: NodeId) -> Option<u32> {
    let label = label(note, id);
    let is_number = label.bytes().all(|it| it.is_ascii_digit()) && !label.starts_with('0');
    label.parse().ok().filter(|_| is_number)
}

/// The numbers that are the label of a definition, in order.
pub(crate) fn numbers(note: &Document) -> Result<Vec<u32>, Refusal> {
    let number = |id| number_in_label(note, id);
    let is_definition = |id: &NodeId| note.kind(*id) == Kind::FootnoteDefinition;
    let mut all = Vec::new();
    for number in note.walk().filter(is_definition).filter_map(number) {
        push(&mut all, number, usize::MAX)?;
    }
    all.sort_unstable();
    Ok(all)
}

/// The label of a reference or of a definition, as it stands in the note.
pub(crate) fn label<'s>(note: &Document<'s>, id: NodeId) -> &'s str {
    let label = note.source(id).split_once("[^");
    let label = label.and_then(|(_, label)| label.split_once(']'));
    label.map_or("", |(label, _)| label)
}

/// What Obsidian calls a footnote with its text in place.
pub(crate) fn name_of_inline(number: u32) -> Result<String, Refusal> {
    let mut name = String::new();
    let number = Number::decimal(number.saturating_sub(1));
    let start = "[inline";
    let room = name.try_reserve_exact(start.len() + number.text().len());
    room.map_err(|_| Refusal::OutOfMemory)?;
    name.push_str(start);
    name.push_str(number.text());
    Ok(name)
}

/// Its digits, without memory of their own.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Number {
    bytes: [u8; 17],
    start: usize,
}

impl Number {
    pub(crate) fn decimal(number: u32) -> Self {
        let mut bytes = [0; 17];
        let mut start = bytes.len();
        let mut rest = number;
        for (index, byte) in bytes.iter_mut().enumerate().rev() {
            *byte = b'0' + (rest % 10) as u8;
            rest /= 10;
            start = index;
            if rest == 0 {
                break;
            }
        }
        Self { bytes, start }
    }

    /// A `-` and 16 digits.
    pub(crate) fn hexadecimal(number: u64) -> Self {
        let mut bytes = [b'-'; 17];
        for (index, byte) in bytes.iter_mut().skip(1).rev().enumerate() {
            let digit = (number >> (4 * index) & 15) as u8;
            *byte = digit + if digit < 10 { b'0' } else { b'a' - 10 };
        }
        Self { bytes, start: 0 }
    }

    pub(crate) fn text(&self) -> &str {
        let digits = self.bytes.get(self.start..).unwrap_or_default();
        std::str::from_utf8(digits).unwrap_or_default()
    }
}

/// A footnote that the list below the page has.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Footnote {
    /// A [`Kind::FootnoteDefinition`] or a [`Kind::InlineFootnote`].
    pub(crate) node: NodeId,
    /// How many references lead to it.
    pub(crate) references: u32,
}

/// All footnotes of a note that have a number.
#[derive(Debug, Default)]
pub(crate) struct Footnotes {
    /// In the order of their numbers, which start with 1.
    pub(crate) all: Vec<Footnote>,
    /// Each reference, its number, and how many there are before it that lead to the same one. In the order of the note.
    references: Vec<(NodeId, u32, u32)>,
    /// The number of each definition that has one, by where it is in the note.
    definitions: Vec<(NodeId, u32)>,
}

impl Footnotes {
    /// The numbers go by the first reference in the note, also in comments and in definitions. What is in a footnote in
    /// the text has none.
    pub(crate) fn of(note: &Document) -> Result<Self, Refusal> {
        let mut found = Self::default();
        let mut numbers = std::collections::HashMap::new();
        let mut inside = 0;
        for id in note.walk() {
            let node = match note.kind(id) {
                Kind::InlineFootnote if note.span(id).start >= inside => {
                    inside = note.span(id).end;
                    id
                }
                Kind::FootnoteReference if note.span(id).start >= inside => {
                    match note.footnote(id) {
                        Some(definition) => definition,
                        None => continue,
                    }
                }
                _ => continue,
            };
            let new = found.all.len();
            // One with its text in place is met once.
            let number = if node == id {
                new
            } else {
                numbers.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                *numbers.entry(node).or_insert(new)
            };
            if number == new {
                let footnote = Footnote {
                    node,
                    references: 0,
                };
                push(&mut found.all, footnote, usize::MAX)?;
                if node != id {
                    let definition = (node, offset(number) + 1);
                    push(&mut found.definitions, definition, usize::MAX)?;
                }
            }
            if let Some(footnote) = found.all.get_mut(number) {
                let reference = (id, offset(number) + 1, footnote.references);
                footnote.references += 1;
                push(&mut found.references, reference, usize::MAX)?;
            }
        }
        found.definitions.sort_unstable();
        Ok(found)
    }

    /// The number of the footnote that a reference leads to, or that an inline one has, and how many references to the
    /// same one are before it.
    pub(crate) fn reference(&self, id: NodeId) -> Option<(u32, u32)> {
        let index = self.references.binary_search_by_key(&id, |it| it.0).ok()?;
        self.references.get(index).map(|it| (it.1, it.2))
    }

    /// The number of a definition, or of one with its text in place.
    pub(crate) fn number(&self, id: NodeId) -> Option<u32> {
        match self.definitions.binary_search_by_key(&id, |it| it.0) {
            Ok(index) => self.definitions.get(index).map(|it| it.1),
            Err(_) => self.reference(id).map(|(number, _)| number),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        for number in [0, 9, 10, 1_234_567_890, u32::MAX] {
            assert_eq!(Number::decimal(number).text(), number.to_string());
        }
        for number in [0, 0x0123_4567_89ab_cdef, u64::MAX] {
            let text = Number::hexadecimal(number);
            assert_eq!(text.text(), format!("-{number:016x}"));
        }
    }
}
