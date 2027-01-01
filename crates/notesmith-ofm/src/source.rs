//! Lines, and pieces of them, as places in the file. Nothing is copied or normalized.

use crate::tree::Refusal;

/// Counts the bytes that were looked at.
#[derive(Debug)]
pub(crate) struct Steps {
    count: u64,
    /// The budget.
    most: u64,
}

impl Default for Steps {
    /// Without a budget.
    fn default() -> Self {
        Self {
            count: 0,
            most: u64::MAX,
        }
    }
}

impl Steps {
    pub(crate) fn allow(&mut self, most: u64) {
        self.most = most;
    }

    pub(crate) fn add(&mut self, bytes: usize) {
        self.count = self.count.saturating_add(bytes as u64);
    }

    pub(crate) fn count(&self) -> u64 {
        self.count
    }

    /// Asked wherever rules are tried one after the other: for each block, each line of a block and each place
    /// in a text. If so, whoever asks stops. The note is refused where all blocks are read, so it does not
    /// matter what was made of it.
    pub(crate) fn are_too_many(&self) -> bool {
        self.count > self.most
    }
}

/// The budget keeps every offset below the largest `u32`.
pub(crate) fn offset(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

/// A place in the content of a block, which is made of lines.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) line: usize,
    /// In the file.
    pub(crate) at: u32,
}

impl Place {
    /// On the same line.
    pub(crate) fn after(self, bytes: u32) -> Self {
        Self {
            at: self.at + bytes,
            ..self
        }
    }
}

/// The first of something that is not before the place of the question, kept for the next question.
///
/// So a text is read once for all of them, if they come in the order of the note.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Answer<T> {
    /// For questions after this place it is not known, and for none before the first.
    known_to: Option<u32>,
    found: Option<T>,
}

impl<T> Default for Answer<T> {
    fn default() -> Self {
        Self {
            known_to: None,
            found: None,
        }
    }
}

impl<T: Copy> Answer<T> {
    /// `from` must not be before that of the last time. `find` also says up to where its answer holds. That must
    /// not depend on where the content ends, only on the block.
    pub(crate) fn get(
        &mut self,
        from: Place,
        find: impl FnOnce() -> (u32, Option<T>),
    ) -> Option<T> {
        if self.known_to.is_none_or(|known_to| from.at > known_to) {
            let (known_to, found) = find();
            (self.known_to, self.found) = (Some(known_to), found);
        }
        self.found
    }
}

/// What inlines are in: a block, or another inline without its markers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Content<'a> {
    pub(crate) source: &'a str,
    /// Those of the whole block.
    pub(crate) lines: &'a [Piece],
    /// After it there is nothing for what is inside, not even the end of a line.
    pub(crate) end: Place,
}

impl<'a> Content<'a> {
    pub(crate) fn of_block(source: &'a str, lines: &'a [Piece]) -> Option<Self> {
        let end = Place {
            line: lines.len().checked_sub(1)?,
            at: lines.last()?.text_end,
        };
        Some(Self { source, lines, end })
    }

    pub(crate) fn bytes(&self, start: u32, end: u32) -> &'a [u8] {
        let bytes = self.source.as_bytes().get(start as usize..end as usize);
        bytes.unwrap_or_default()
    }

    /// Where the text of a line ends, or the content.
    fn text_end(&self, line: usize) -> Option<u32> {
        if line == self.end.line {
            return Some(self.end.at);
        }
        let line = self.lines.get(line).filter(|_| line < self.end.line)?;
        Some(line.text_end)
    }

    /// What is left of the line.
    pub(crate) fn text(&self, from: Place) -> &'a str {
        let end = self.text_end(from.line).unwrap_or(from.at);
        let text = self.source.get(from.at as usize..end as usize);
        text.unwrap_or_default()
    }

    /// The same, but it can start in a character.
    pub(crate) fn rest(&self, from: Place) -> &'a [u8] {
        self.bytes(from.at, self.text_end(from.line).unwrap_or(from.at))
    }

    /// The start of the line after the one with this place.
    pub(crate) fn next_line(&self, place: Place) -> Option<Place> {
        let line = place.line + 1;
        let start = self.lines.get(line)?.start;
        (line <= self.end.line).then_some(Place { line, at: start })
    }

    /// A line ending is one character.
    pub(crate) fn character(&self, place: Place) -> Option<char> {
        let first = self.text(place).chars().next();
        first.or_else(|| self.next_line(place).map(|_| '\n'))
    }

    /// Those between two places. Again, a line ending is one, whichever it is.
    pub(crate) fn characters(&self, from: Place, to: Place) -> impl Iterator<Item = char> + 'a {
        let source = self.source;
        parts(self.lines, from, to).flat_map(move |(start, end, line_end)| {
            let text = source.get(start as usize..end as usize);
            let ending = line_end.map(|_| '\n');
            text.unwrap_or_default().chars().chain(ending)
        })
    }

    /// Before all of the next block.
    pub(crate) fn block_end(&self) -> u32 {
        self.lines.last().map_or(self.end.at, |line| line.end)
    }
}

/// The text of each line between two places, and the end of its line ending, but for the last.
pub(crate) fn parts(
    lines: &[Piece],
    from: Place,
    to: Place,
) -> impl Iterator<Item = (u32, u32, Option<u32>)> + '_ {
    let lines = lines.get(from.line..=to.line).unwrap_or_default();
    lines.iter().zip(from.line..).map(move |(line, index)| {
        let is_last = index == to.line;
        let start = if index == from.line {
            from.at
        } else {
            line.start
        };
        let end = if is_last { to.at } else { line.text_end };
        (start, end, (!is_last).then_some(line.end))
    })
}

/// What a block has of one line. There is one for each line of the note, however deep its blocks
/// are: a container will move the starts of its lines behind its markers, in the same list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) start: u32,
    /// Where its line ending starts.
    pub(crate) text_end: u32,
    /// After its line ending, which only the last line can lack.
    pub(crate) end: u32,
}

impl Piece {
    /// Without the line ending.
    pub(crate) fn text<'s>(&self, source: &'s str) -> &'s str {
        source
            .get(self.start as usize..self.text_end as usize)
            .unwrap_or_default()
    }

    /// Of its text.
    pub(crate) fn first_byte(&self, source: &str) -> Option<u8> {
        let byte = source.as_bytes().get(self.start as usize);
        byte.copied().filter(|_| self.start < self.text_end)
    }

    pub(crate) fn is_ended(&self) -> bool {
        self.end > self.text_end
    }
}

/// The lines of a block, or those that are left of them.
///
/// Whether the last line has an ending depends on what the lines are in: in a quote it has none, even
/// if one comes after it in the file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lines<'p> {
    pieces: &'p [Piece],
    is_ended: bool,
}

impl<'p> Lines<'p> {
    /// `is_ended` is whether the last line has its line ending, if the file has one there.
    pub(crate) fn new(pieces: &'p [Piece], is_ended: bool) -> Self {
        match pieces.split_last() {
            // Nothing after a line ending is no line, so the one before it is the last, with its ending.
            Some((last, before)) if !is_ended && last.start == last.text_end => Self {
                pieces: before,
                is_ended: true,
            },
            _ => Self { pieces, is_ended },
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.pieces.len()
    }

    pub(crate) fn get(&self, index: usize) -> Option<Piece> {
        let mut piece = *self.pieces.get(index)?;
        if !self.is_ended && index + 1 == self.len() {
            piece.end = piece.text_end;
        }
        Some(piece)
    }

    pub(crate) fn iter(self) -> impl Iterator<Item = Piece> + 'p {
        (0..self.len()).map_while(move |index| self.get(index))
    }

    pub(crate) fn take(self, count: usize) -> Self {
        let count = count.min(self.len());
        Self {
            pieces: self.pieces.get(..count).unwrap_or_default(),
            is_ended: self.is_ended || count < self.len(),
        }
    }

    pub(crate) fn skip(self, count: usize) -> Self {
        Self {
            pieces: self.pieces.get(count..).unwrap_or_default(),
            ..self
        }
    }

    /// As they are in the file, so the last one can have an ending that the block has not.
    pub(crate) fn pieces(&self) -> &'p [Piece] {
        self.pieces
    }
}

/// How many bytes the byte order marks at the start take. Obsidian drops one when it reads the
/// file, and its parser another one, as remark-parse does.
pub(crate) fn byte_order_marks(source: &str) -> usize {
    const MARK: &str = "\u{feff}";
    let rest = source.strip_prefix(MARK).unwrap_or(source);
    let rest = rest.strip_prefix(MARK).unwrap_or(rest);
    source.len().saturating_sub(rest.len())
}

/// The lines after `from`, unless there are more than `most`. LF, CR LF and a lone CR end one.
///
/// Based on remark-parse 8.0.3, `lib/parse.js`, © Titus Wormer, © Christopher Jeffrey, MIT, see
/// THIRD-PARTY.md. Changed: ported, and line endings are found rather than replaced.
pub(crate) fn pieces(
    source: &str,
    from: usize,
    most: usize,
    steps: &mut Steps,
) -> Result<Vec<Piece>, Refusal> {
    let lines = || pieces_from(source, from);
    // Counted first, so that the vector is as large as it has to be.
    steps.add(2 * source.len());
    let count = lines().take(most.saturating_add(1)).count();
    if count > most {
        return Err(Refusal::TooManyLines);
    }
    let mut pieces = Vec::new();
    pieces
        .try_reserve_exact(count)
        .map_err(|_| Refusal::OutOfMemory)?;
    pieces.extend(lines());
    Ok(pieces)
}

/// The same one by one, for a text within the budget.
pub(crate) fn pieces_from(source: &str, from: usize) -> impl Iterator<Item = Piece> {
    let after = |start: usize| piece(source.as_bytes(), start);
    std::iter::successors(after(from), move |line| after(line.end as usize))
}

/// Each line of a text, and whether it has an ending.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = (&str, bool)> {
    pieces_from(text, 0).map(|line| (line.text(text), line.is_ended()))
}

fn piece(source: &[u8], start: usize) -> Option<Piece> {
    let rest = source.get(start..).filter(|rest| !rest.is_empty())?;
    let text = rest
        .iter()
        .position(|byte| matches!(byte, b'\n' | b'\r'))
        .unwrap_or(rest.len());
    let ending = match rest.get(text..) {
        Some([b'\r', b'\n', ..]) => 2,
        Some([_, ..]) => 1,
        _ => 0,
    };
    Some(Piece {
        start: offset(start),
        text_end: offset(start + text),
        end: offset(start + text + ending),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> Vec<(&str, u32)> {
        pieces(source, 0, 9, &mut Steps::default())
            .unwrap()
            .iter()
            .map(|line| (line.text(source), line.end - line.text_end))
            .collect()
    }

    #[test]
    fn all_three_line_endings() {
        assert_eq!(
            found("a\nb\r\nc\rd"),
            [("a", 1), ("b", 2), ("c", 1), ("d", 0)]
        );
        assert_eq!(found("a\r\r\n"), [("a", 1), ("", 2)]);
        assert_eq!(found("\n\r"), [("", 1), ("", 1)]);
        assert_eq!(found(""), []);
    }

    #[test]
    fn nothing_else_ends_a_line() {
        let text = "a\u{85}b\u{2028}c\u{2029}d\u{b}e\u{c}f";
        assert_eq!(found(text), [(text, 0)]);
    }

    #[test]
    fn the_last_line_of_a_block_can_lack_its_ending() {
        let endings = |source: &str, is_ended| -> Vec<_> {
            let pieces = pieces(source, 0, 9, &mut Steps::default()).unwrap();
            let lines = Lines::new(&pieces, is_ended);
            lines.iter().map(|line| line.is_ended()).collect()
        };
        assert_eq!(endings("a\nb\n", true), [true, true]);
        assert_eq!(endings("a\nb\n", false), [true, false]);
        assert_eq!(endings("a\nb", true), [true, false]);
        // An empty last line is only the ending of the one before.
        assert_eq!(endings("a\n\n", true), [true, true]);
        assert_eq!(endings("a\n\n", false), [true]);
        assert_eq!(endings("a\n\n\n", false), [true, true]);
        assert_eq!(endings("a\n \n", false), [true, false]);
        assert_eq!(endings("\n", false), []);
    }

    #[test]
    fn a_part_of_the_lines_knows_whether_it_is_the_last() {
        let pieces = pieces("a\nb\nc\n", 0, 9, &mut Steps::default()).unwrap();
        let lines = Lines::new(&pieces, false);
        let ended = |lines: Lines| lines.iter().map(|line| line.is_ended()).collect::<Vec<_>>();
        assert_eq!(ended(lines.take(2)), [true, true]);
        assert_eq!(ended(lines.take(4)), [true, true, false]);
        assert_eq!(ended(lines.skip(1)), [true, false]);
        assert_eq!(ended(lines.skip(1).take(1)), [true]);
        assert_eq!(ended(lines.skip(3)), []);
    }

    #[test]
    fn at_most_two_byte_order_marks() {
        assert_eq!(byte_order_marks("a\u{feff}"), 0);
        assert_eq!(byte_order_marks("\u{feff}a"), 3);
        assert_eq!(byte_order_marks("\u{feff}\u{feff}\u{feff}a"), 6);
    }
}
