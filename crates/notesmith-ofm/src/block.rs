//! Which lines make which block.

use crate::chars::{is_blank, is_white_space};
use crate::source::{Piece, Steps};
use crate::tree::{Builder, Kind};

/// Adds the frontmatter, if there is any, and returns the lines after it.
///
/// From captures. One thing is a guess: that a fence may have white space at its end is only
/// captured for spaces after the last one.
pub(crate) fn frontmatter<'p>(
    source: &str,
    lines: &'p [Piece],
    tree: &mut Builder,
    steps: &mut Steps,
) -> &'p [Piece] {
    let mut is_fence = |line: &Piece| {
        let text = line.text(source);
        steps.add(text.len());
        text.strip_prefix("---").is_some_and(is_blank)
    };
    let Some((first, rest)) = lines.split_first().filter(|(first, _)| is_fence(first)) else {
        return lines;
    };
    let Some(count) = rest.iter().position(is_fence) else {
        return lines;
    };
    let (yaml, rest) = rest.split_at_checked(count).unwrap_or_default();
    let Some((last, body)) = rest.split_first() else {
        return lines;
    };
    if tree.open(Kind::Frontmatter, first.start) {
        if let (Some(from), Some(to)) = (yaml.first(), yaml.last()) {
            tree.leaf(Kind::Yaml, from.start, to.text_end);
        }
        tree.close(last.text_end);
    }
    body
}

pub(crate) fn blocks(source: &str, lines: &[Piece], tree: &mut Builder, steps: &mut Steps) {
    let mut rest = lines;
    while let Some((first, after)) = rest.split_first() {
        if tree.is_full() {
            return;
        }
        steps.add(first.text(source).len());
        if is_blank(first.text(source)) {
            rest = after;
            continue;
        }
        let more = after
            .iter()
            .take_while(|line| continues_paragraph(line, source, steps))
            .count();
        let (more, others) = after.split_at_checked(more).unwrap_or_default();
        paragraph(first, more, tree);
        rest = others;
    }
}

fn paragraph(first: &Piece, more: &[Piece], tree: &mut Builder) {
    if !tree.open(Kind::Paragraph, first.start) {
        return;
    }
    let mut last = first;
    tree.leaf(Kind::Text, first.start, first.text_end);
    for line in more {
        tree.leaf(Kind::LineEnding, last.text_end, last.end);
        tree.leaf(Kind::Text, line.start, line.text_end);
        last = line;
    }
    tree.close(last.text_end);
}

/// Whether a line that follows one of a paragraph belongs to it too.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/paragraph.js` with the option `commonmark`, © Titus
/// Wormer, © Christopher Jeffrey, and on trim 0.0.1, © TJ Holowaychuk, both MIT, see
/// THIRD-PARTY.md. Changed: ported to work on one line at a time. What interrupts a paragraph is
/// not there yet.
fn continues_paragraph(line: &Piece, source: &str, steps: &mut Steps) -> bool {
    let text = line.text(source);
    steps.add(2 * text.len());
    let spaces = text.bytes().take_while(|byte| *byte == b' ').count();
    match text.as_bytes().get(spaces) {
        // Even if there is nothing else in the line.
        Some(b'\t') => true,
        Some(_) if spaces >= 4 => true,
        // The end of the note goes along with its last line.
        _ if !line.is_ended() => true,
        _ => !text.chars().all(is_white_space),
    }
}
