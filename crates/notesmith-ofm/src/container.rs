//! Which lines quotes have, and what is taken off the start of each. What is inside is then read like a
//! note of its own.

use crate::block::interrupts_quote;
use crate::chars::is_white_space;
use crate::source::{Piece, Steps, offset};

/// Whether a quote starts here. It can also interrupt a paragraph.
pub(crate) fn starts_quote(line: &str) -> bool {
    line.trim_start_matches([' ', '\t']).starts_with('>')
}

/// Moves the start of each line of a quote behind its marker, and returns how many lines it has. The
/// first of the lines starts it, and the others are all that come after it in the same block.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/blockquote.js` with the option `commonmark`, © Titus
/// Wormer, © Christopher Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to move the starts of lines
/// instead of copying them.
pub(crate) fn quote(source: &str, lines: &mut [Piece], steps: &mut Steps) -> usize {
    for index in 0..lines.len() {
        let rest = lines.get(index..).unwrap_or_default();
        steps.add(2);
        if goes_on_anyway(source, rest) {
            continue;
        }
        let text = rest.first().map_or("", |line| line.text(source));
        let after_blank = text.trim_start_matches([' ', '\t']);
        // It takes about ten times as long as the way out above.
        steps.add(text.len() - after_blank.len() + 20);
        if let Some(after) = after_blank.strip_prefix('>') {
            let content = after.strip_prefix(' ').unwrap_or(after);
            if let Some(line) = lines.get_mut(index) {
                line.start += offset(text.len() - content.len());
            }
        } else if is_empty(text, steps) || interrupts_quote(source, rest, steps) {
            return index;
        }
    }
    lines.len()
}

/// Only to be fast, because each quote in another one looks at all lines again: a letter starts nothing
/// but text, unless what is below makes it a heading.
fn goes_on_anyway(source: &str, lines: &[Piece]) -> bool {
    let first_byte = |index| {
        lines
            .get(index)
            .and_then(|line: &Piece| line.first_byte(source))
    };
    first_byte(0).is_some_and(|byte| byte.is_ascii_alphabetic())
        && !matches!(first_byte(1), Some(b'=' | b'-'))
}

/// Whether quotes take a line for an empty one. They go by the white space of JavaScript, and not by
/// that of blank lines.
///
/// Based on trim 0.0.1, © TJ Holowaychuk, MIT, see THIRD-PARTY.md.
fn is_empty(line: &str, steps: &mut Steps) -> bool {
    if line.starts_with(|first: char| first.is_ascii_graphic()) {
        return false;
    }
    let rest = line.trim_start_matches(is_white_space);
    steps.add(line.len() - rest.len() + 1);
    rest.is_empty()
}
