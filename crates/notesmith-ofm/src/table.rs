//! Tables: which lines are one, and what is in their cells.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/table.js`, © Titus Wormer, © Christopher Jeffrey, MIT, see
//! THIRD-PARTY.md. Changed: ported to work on lines, and white space after a backslash is at the end of its cell like
//! any other, by `tables/boundary-grid-backslash-then-space`. A first line that starts with `|` and a second that starts
//! with `:` are no table.

use crate::chars::is_white_space;
use crate::inline::Inlines;
use crate::source::{Lines, Piece, Steps, offset};
use crate::tree::{Alignment, Builder, Kind};
use std::ops::Range;

/// Returns how many lines it has. The first two decide whether it is one.
pub(crate) fn table(
    source: &str,
    lines: Lines,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let (first, second) = (lines.get(0)?, lines.get(1)?);
    let is_row = |line: &Piece, steps: &mut Steps| {
        // One at the start is not enough.
        let mut text = line.text(source).bytes().skip(1);
        let pipe = text.position(|byte| byte == b'|');
        steps.add(pipe.unwrap_or(line.text(source).len()) + 1);
        pipe.is_some()
    };
    if !is_row(&first, steps) || !is_row(&second, steps) {
        return None;
    }
    let delimiters = second.text(source);
    // By `gfm/tables/d9f084a5a0`, which stands alone. Whether one of the two is enough needs a capture.
    let [is_after_pipe, is_after_colon] = [(first.text(source), '|'), (delimiters, ':')]
        .map(|(line, mark)| line.trim_start_matches([' ', '\t']).starts_with(mark));
    if is_after_pipe && is_after_colon {
        return None;
    }
    if !columns(delimiters, steps, |_, _| {}) {
        return None;
    }
    if !tree.open(Kind::Table, first.start) {
        return None;
    }
    row(source, &first, inlines, tree, steps);
    columns(delimiters, steps, |span, alignment| {
        let [start, end] = [span.start, span.end].map(|at| second.start + offset(at));
        tree.leaf(Kind::TableColumn(alignment), start, end);
    });
    let mut last = second;
    let mut count = 2;
    for line in lines.skip(2).iter() {
        if steps.are_too_many() || tree.is_refused() || !is_row(&line, steps) {
            break;
        }
        row(source, &line, inlines, tree, steps);
        last = line;
        count += 1;
    }
    tree.close(last.text_end);
    Some(count)
}

/// Goes over the row that has only `|`, `-`, `:` and white space, and gives the place and the alignment of each
/// column. False if it is no such row.
fn columns(line: &str, steps: &mut Steps, mut add: impl FnMut(Range<usize>, Alignment)) -> bool {
    // The marks of a column so far, and what they say.
    let mut column: Option<(Range<usize>, Alignment)> = None;
    let mut has_dash = false;
    let mut is_first = true;
    let mut count = 0;
    for (at, character) in line.char_indices() {
        let before = column.as_ref().map(|(_, alignment)| *alignment);
        let alignment = match character {
            '|' => {
                match column.take() {
                    Some((span, alignment)) => {
                        add(span, alignment);
                        count += 1;
                    }
                    // Only at the start there can be nothing before it.
                    None if !is_first => {
                        steps.add(at);
                        return false;
                    }
                    None => {}
                }
                has_dash = false;
                is_first = false;
                continue;
            }
            '-' => {
                has_dash = true;
                before.unwrap_or(Alignment::None)
            }
            ':' => match before {
                Some(Alignment::Left) => Alignment::Center,
                Some(Alignment::None) if has_dash => Alignment::Right,
                _ => Alignment::Left,
            },
            character if is_white_space(character) => continue,
            _ => {
                steps.add(at);
                return false;
            }
        };
        let start = column.map_or(at, |(span, _)| span.start);
        column = Some((start..at + 1, alignment));
    }
    steps.add(line.len());
    if let Some((span, alignment)) = column {
        add(span, alignment);
        count += 1;
    }
    count > 0
}

fn row(source: &str, line: &Piece, inlines: &mut Inlines, tree: &mut Builder, steps: &mut Steps) {
    if !tree.open(Kind::TableRow, line.start) {
        return;
    }
    let text = line.text(source);
    steps.add(3 * text.len());
    let start = text.len() - text.trim_start_matches([' ', '\t']).len();
    let mut at = start + usize::from(text.as_bytes().get(start) == Some(&b'|'));
    while !steps.are_too_many() && !tree.is_refused() {
        let rest = text.get(at..).unwrap_or_default();
        let length = cell(rest.as_bytes());
        let is_ended = length < rest.len();
        let inside = rest.get(..length).unwrap_or_default();
        let end = at + inside.trim_end_matches([' ', '\t']).len();
        let start = end.min(at + length - inside.trim_start_matches([' ', '\t']).len());
        // Nothing after the last `|` is no cell.
        if start == end && !is_ended {
            break;
        }
        let [from, to] = [start, end].map(|at| line.start + offset(at));
        if tree.open(Kind::TableCell, from) {
            if start < end {
                let content = Piece {
                    start: from,
                    text_end: to,
                    end: to,
                };
                inlines.parse(source, &[content], tree, steps);
            }
            tree.close(to);
        }
        if !is_ended {
            break;
        }
        at += length + 1;
    }
    tree.close(line.text_end);
}

/// The length up to the next `|` that has no backslash before it, whatever it is in.
fn cell(text: &[u8]) -> usize {
    let mut is_escaped = false;
    let end = text.iter().position(|byte| {
        let was_escaped = std::mem::replace(&mut is_escaped, false);
        is_escaped = *byte == b'\\' && !was_escaped;
        *byte == b'|' && !was_escaped
    });
    end.unwrap_or(text.len())
}
