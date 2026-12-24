//! Which lines make which block.

use crate::chars::{is_blank, is_white_space};
use crate::inline::{Inlines, add_unescaped};
use crate::source::{Piece, Steps, offset};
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

/// In the order of the note, because `inlines` goes along from block to block.
pub(crate) fn blocks(
    source: &str,
    lines: &[Piece],
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    let mut rest = lines;
    while let Some(first) = rest.first() {
        if tree.is_refused() {
            return;
        }
        steps.add(first.text(source).len());
        // The order decides what a line is that could be several of them.
        let count = if is_blank(first.text(source)) {
            1
        } else if let Some(count) = indented_code(source, rest, tree, steps) {
            count
        } else if let Some(count) = fenced_code(source, rest, tree, steps) {
            count
        } else {
            paragraph(source, rest, inlines, tree, steps)
        };
        rest = rest.get(count.max(1)..).unwrap_or_default();
    }
}

/// Returns how many lines it has.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/code-indented.js`, © Titus Wormer, © Christopher
/// Jeffrey, and on trim-trailing-lines 1.1.4, © Titus Wormer, both MIT, see THIRD-PARTY.md.
/// Changed: ported to work on lines.
fn indented_code(
    source: &str,
    lines: &[Piece],
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let indentation = |line: &Piece| match line.text(source).as_bytes() {
        [b' ', b' ', b' ', b' ', ..] => Some(4),
        [b'\t', ..] => Some(1),
        _ => None,
    };
    let first = lines.first()?;
    indentation(first)?;
    // Blank lines at the end count if they are indented, but are not content.
    let mut last = first;
    let mut count = 0;
    let mut with_content = 0;
    for (index, line) in lines.iter().enumerate() {
        let text = line.text(source);
        if let Some(indentation) = indentation(line) {
            let has_content = text.len() > indentation;
            if has_content {
                with_content = index + 1;
            }
            // The end of the note is no reason to have a line with nothing else.
            if has_content || line.is_ended() {
                last = line;
                count = index + 1;
            }
        } else {
            steps.add(text.len());
            if !is_blank(text) || !line.is_ended() {
                break;
            }
        }
    }
    if tree.open(Kind::IndentedCode, first.start) {
        let content = lines.get(..with_content).unwrap_or_default();
        add_code(content, false, tree, |line| {
            indentation(line).unwrap_or(line.text(source).len())
        });
        tree.close(last.text_end);
    }
    Some(count)
}

struct Fence {
    /// How many spaces and tabs there are before it.
    indentation: usize,
    marker: u8,
    length: usize,
}

/// Opens code, if the line is no indented code. Also returns what is after it.
fn opening_fence(line: &str) -> Option<(Fence, &str)> {
    let fence = line.trim_start_matches([' ', '\t']);
    let marker = *fence.as_bytes().first()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let after = fence.trim_start_matches(char::from(marker));
    let length = fence.len() - after.len();
    if length < 3 || (marker == b'`' && after.contains('`')) {
        return None;
    }
    let fence = Fence {
        indentation: line.len() - fence.len(),
        marker,
        length,
    };
    Some((fence, after.trim_matches([' ', '\t'])))
}

impl Fence {
    fn is_closed_by(&self, line: &str) -> bool {
        let fence = line.trim_start_matches(' ');
        let after = fence.trim_start_matches(char::from(self.marker));
        line.len() - fence.len() < 4 && fence.len() - after.len() >= self.length && is_blank(after)
    }
}

/// Returns how many lines it has.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/code-fenced.js`, © Titus Wormer, © Christopher
/// Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work on lines.
fn fenced_code(
    source: &str,
    lines: &[Piece],
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let (first, rest) = lines.split_first()?;
    let text = first.text(source);
    steps.add(2 * text.len());
    let (fence, info) = opening_fence(text)?;
    let is_closing = |line: &Piece| {
        let text = line.text(source);
        steps.add(text.len());
        fence.is_closed_by(text)
    };
    let closing = rest.iter().position(is_closing);
    let content = rest.get(..closing.unwrap_or(rest.len()));
    let content = content.unwrap_or_default();
    // Without a closing fence it has all of the rest, with its last line ending.
    let end = match closing.and_then(|index| rest.get(index)) {
        Some(line) => line.text_end,
        None => lines.last()?.end,
    };
    if tree.open(Kind::FencedCode, first.start) {
        if !info.is_empty() {
            let blank = text.len() - text.trim_end_matches([' ', '\t']).len();
            let info_end = first.text_end - offset(blank);
            let info_start = info_end - offset(info.len());
            if tree.open(Kind::Info, info_start) {
                add_unescaped(source, info_start, info_end, tree, steps);
                tree.close(info_end);
            }
        }
        add_code(content, closing.is_none(), tree, |line| {
            let spaces = line.text(source).bytes().take_while(|byte| *byte == b' ');
            spaces.take(fence.indentation).count()
        });
        tree.close(end);
    }
    Some(1 + content.len() + usize::from(closing.is_some()))
}

/// `indentation` is how much of a line is left out.
fn add_code(
    lines: &[Piece],
    with_last_ending: bool,
    tree: &mut Builder,
    indentation: impl Fn(&Piece) -> usize,
) {
    for (index, line) in lines.iter().enumerate() {
        let start = line.start + offset(indentation(line));
        if start < line.text_end {
            tree.leaf(Kind::Text, start, line.text_end);
        }
        let is_last = index + 1 == lines.len();
        if line.is_ended() && (!is_last || with_last_ending) {
            tree.leaf(Kind::LineEnding, line.text_end, line.end);
        }
    }
}

/// Returns how many lines it has. The first is part of it, whatever it is.
fn paragraph(
    source: &str,
    lines: &[Piece],
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> usize {
    let more = lines.iter().skip(1);
    let count = 1 + more
        .take_while(|line| continues_paragraph(line, source, steps))
        .count();
    let lines = lines.get(..count).unwrap_or_default();
    if let (Some(first), Some(last)) = (lines.first(), lines.last()) {
        if tree.open(Kind::Paragraph, first.start) {
            inlines.parse(source, lines, tree, steps);
            tree.close(last.text_end);
        }
    }
    count
}

/// Whether a line that follows one of a paragraph belongs to it too.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/paragraph.js` with the option `commonmark`, © Titus
/// Wormer, © Christopher Jeffrey, and on trim 0.0.1, © TJ Holowaychuk, both MIT, see
/// THIRD-PARTY.md. Changed: ported to work on one line at a time. Of what interrupts a paragraph,
/// only fenced code is there yet.
fn continues_paragraph(line: &Piece, source: &str, steps: &mut Steps) -> bool {
    let text = line.text(source);
    steps.add(2 * text.len());
    let spaces = text.bytes().take_while(|byte| *byte == b' ').count();
    match text.as_bytes().get(spaces) {
        // Even if there is nothing else in the line.
        Some(b'\t') => true,
        Some(_) if spaces >= 4 => true,
        Some(b'`' | b'~') if opening_fence(text).is_some() => false,
        // The end of the note goes along with its last line.
        _ if !line.is_ended() => true,
        _ => !text.chars().all(is_white_space),
    }
}
