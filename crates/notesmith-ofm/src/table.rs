//! Tables: which lines are one, and what is in their cells.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/table.js`, © Titus Wormer, © Christopher Jeffrey, MIT, see
//! THIRD-PARTY.md. Changed: ported to work on lines, and white space after a backslash is at the end of its cell like
//! any other, by `tables/boundary-grid-backslash-then-space`. All lines start with a `|`, or none does.

use crate::chars::is_white_space;
use crate::inline::Inlines;
use crate::source::{Lines, Piece, Steps, offset};
use crate::tag;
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
    if !starts_table(source, &first, &second, steps) {
        return None;
    }
    let has_pipe_first = starts_with_pipe(source, &first);
    let delimiters = second.text(source);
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
        if steps.are_too_many()
            || tree.is_refused()
            || !is_row(source, &line, has_pipe_first, steps)
        {
            break;
        }
        row(source, &line, inlines, tree, steps);
        last = line;
        count += 1;
    }
    tree.close(last.text_end);
    Some(count)
}

/// Whether these two lines are the first ones of a table.
pub(crate) fn starts_table(source: &str, first: &Piece, second: &Piece, steps: &mut Steps) -> bool {
    let has_pipe_first = starts_with_pipe(source, first);
    is_row(source, first, has_pipe_first, steps)
        && is_row(source, second, has_pipe_first, steps)
        && columns(second.text(source), steps, |_, _| {})
}

fn is_row(source: &str, line: &Piece, has_pipe_first: bool, steps: &mut Steps) -> bool {
    if starts_with_pipe(source, line) != has_pipe_first {
        return false;
    }
    // One at the start is not enough.
    let mut text = line.text(source).bytes().skip(1);
    let pipe = text.position(|byte| byte == b'|');
    steps.add(pipe.unwrap_or(line.text(source).len()) + 1);
    pipe.is_some()
}

/// After white space, by `tables/boundary-lines-nbsp-before-pipe-first-line` and its neighbours. A line that is not like
/// the first of its table is not in it: `gfm/tables/d9f084a5a0`, and captures that are not in the corpus yet.
fn starts_with_pipe(source: &str, line: &Piece) -> bool {
    let text = line.text(source);
    text.trim_start_matches(is_white_space).starts_with('|')
}

/// Goes over the row that has only `|`, `-`, `:` and white space, and gives the place and the alignment of each
/// column. False if it is no such row.
fn columns(line: &str, steps: &mut Steps, mut add: impl FnMut(Range<usize>, Alignment)) -> bool {
    // The marks of a column so far, and what they say.
    let mut column: Option<(Range<usize>, Alignment)> = None;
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
                is_first = false;
                continue;
            }
            '-' => before.unwrap_or(Alignment::None),
            ':' => match before {
                Some(Alignment::Left) => Alignment::Center,
                // Only a `-` gives this one.
                Some(Alignment::None) => Alignment::Right,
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
    // All white space, also without a `|` behind it. In a cell, only spaces and tabs are dropped.
    let start = text.len() - text.trim_start_matches(is_white_space).len();
    let mut at = start + usize::from(text.as_bytes().get(start) == Some(&b'|'));
    while !steps.are_too_many() && !tree.is_refused() {
        let rest = text.get(at..).unwrap_or_default();
        let length = cell(rest.as_bytes());
        let is_ended = length < rest.len();
        let inside = rest.get(..length).unwrap_or_default();
        let end = at + inside.trim_end_matches([' ', '\t']).len();
        let start = end.min(at + length - inside.trim_start_matches([' ', '\t']).len());
        let [from, to] = [start, end].map(|at| line.start + offset(at));
        // After the last `|`, nothing is no cell, and an id neither, by `block-ids/boundary-caret-behind-last-cell`.
        if !is_ended {
            let last = text.get(start..end).unwrap_or_default();
            let is_id = tag::is_block_id(last, steps);
            if is_id {
                tree.leaf(Kind::BlockId, from, to);
            }
            if is_id || last.is_empty() {
                break;
            }
        }
        if tree.open(Kind::TableCell, from) {
            // Only to save time.
            if start < end {
                let content = Piece {
                    start: from,
                    text_end: to,
                    end: to,
                };
                inlines.parse(source, &[content], true, tree, steps);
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
