//! Lines, and pieces of them, as places in the file. Nothing is copied or normalized.

use crate::tree::Refusal;

/// Counts the bytes that were looked at.
#[derive(Debug, Default)]
pub(crate) struct Steps(u64);

impl Steps {
    pub(crate) fn add(&mut self, bytes: usize) {
        self.0 = self.0.saturating_add(bytes as u64);
    }

    pub(crate) fn count(&self) -> u64 {
        self.0
    }
}

/// The budget keeps every offset below the largest `u32`.
pub(crate) fn offset(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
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

    pub(crate) fn is_ended(&self) -> bool {
        self.end > self.text_end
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
    let after = |start: usize| piece(source.as_bytes(), start);
    let lines = || std::iter::successors(after(from), |line| after(line.end as usize));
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

/// Each line of a text, and whether it has an ending.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let after = |start: usize| piece(text.as_bytes(), start);
    std::iter::successors(after(0), move |line| after(line.end as usize))
        .map(|line| (line.text(text), line.is_ended()))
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
    fn at_most_two_byte_order_marks() {
        assert_eq!(byte_order_marks("a\u{feff}"), 0);
        assert_eq!(byte_order_marks("\u{feff}a"), 3);
        assert_eq!(byte_order_marks("\u{feff}\u{feff}\u{feff}a"), 6);
    }
}
