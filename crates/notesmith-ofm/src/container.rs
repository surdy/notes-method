//! Which lines quotes and lists have, and what is taken off the start of each. What is inside is then
//! read like a note of its own.
//!
//! [`quote`] and [`list`] change the lines that they are given in place: the start of each moves behind what
//! the container takes. So the lines can only be read once for each container, from the outside in.
//!
//! There are three notions of an empty line, all from remark-parse:
//!
//! - `is_empty`: nothing but white space of JavaScript, U+00A0 too. It ends quotes and items.
//! - `text.is_empty()`: nothing at all, after what the item takes is gone. It makes a list loose.
//! - `is_blank` in `chars.rs`: spaces and tabs. Between blocks it is skipped, where U+00A0 starts a paragraph.

use crate::block::{interrupts_list, interrupts_quote, is_thematic_break};
use crate::chars::is_white_space;
use crate::source::{Piece, Steps, offset};
use crate::tree::Refusal;

/// Whether a quote starts here. It can also interrupt a paragraph.
pub(crate) fn starts_quote(line: &str) -> bool {
    line.trim_start_matches([' ', '\t']).starts_with('>')
}

/// Moves the start of each line of a quote behind its marker, and returns how many lines it has. The
/// first of the lines starts it, and the others are all that come after it in the same block. `is_ended` says whether the
/// last of them has its line ending there.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/blockquote.js` with the option `commonmark`, © Titus
/// Wormer, © Christopher Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to move the starts of lines
/// instead of copying them.
pub(crate) fn quote(source: &str, lines: &mut [Piece], is_ended: bool, steps: &mut Steps) -> usize {
    for index in 0..lines.len() {
        if steps.are_too_many() {
            break;
        }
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
        } else if is_empty(text, steps) || interrupts_quote(source, rest, is_ended, steps) {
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

/// One item of a list.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    /// Its first line and the one after its last, as numbers in the lines of the list.
    pub(crate) first: u32,
    pub(crate) after: u32,
    /// Where it is in the file, with its marker. If there are blank lines between it and the next item, it
    /// also has the line ending before them.
    pub(crate) start: u32,
    pub(crate) end: u32,
}

/// What a list has, besides its items.
#[derive(Clone, Copy, Debug)]
pub(crate) struct List {
    pub(crate) is_ordered: bool,
    /// There is a blank line between two items, or in one.
    pub(crate) is_loose: bool,
}

/// The character that makes a line the first of a list. All of its items have the same.
fn list_marker(line: &str, steps: &mut Steps) -> Option<u8> {
    let text = line.trim_start_matches([' ', '\t']).as_bytes();
    let (marker, length) = marker_at(text, steps)?;
    matches!(text.get(length), None | Some(b' ' | b'\t')).then_some(marker)
}

pub(crate) fn starts_list(line: &str, steps: &mut Steps) -> bool {
    list_marker(line, steps).is_some()
}

/// Whether a list starts here that can interrupt something: with a bullet or the number 1.
pub(crate) fn interrupts_with_list(line: &str) -> bool {
    match line.trim_start_matches([' ', '\t']).as_bytes() {
        [b'*' | b'+' | b'-', after @ ..] | [b'1', b'.' | b')', after @ ..] => {
            matches!(after, [] | [b' ' | b'\t', ..])
        }
        _ => false,
    }
}

/// The marker that a text starts with, and its length: a bullet, or digits with `.` or `)`.
fn marker_at(text: &[u8], steps: &mut Steps) -> Option<(u8, usize)> {
    let digits = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    steps.add(digits);
    let marker = *text.get(digits)?;
    let is_marker = match digits {
        0 => matches!(marker, b'*' | b'+' | b'-'),
        _ => matches!(marker, b'.' | b')'),
    };
    is_marker.then_some((marker, digits + 1))
}

/// Adds the items of the list that starts in the first of the lines, and moves the starts of its lines.
/// The others are all that come after it in the same block. If there is no list, nothing is changed.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/list.js` with the option `commonmark`, © Titus Wormer,
/// © Christopher Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to move the starts of lines instead of
/// copying them.
pub(crate) fn list(
    source: &str,
    lines: &mut [Piece],
    items: &mut Vec<Item>,
    steps: &mut Steps,
) -> Result<Option<List>, Refusal> {
    let Some(marker) = lines
        .first()
        .and_then(|line| list_marker(line.text(source), steps))
    else {
        return Ok(None);
    };
    let first = items.len();
    let mut is_loose = find_items(source, lines, marker, items, steps)?;
    for item in items.get(first..).unwrap_or_default() {
        let lines = lines.get_mut(item.first as usize..item.after as usize);
        is_loose |= remove_indentation(source, lines.unwrap_or_default(), steps);
    }
    Ok(Some(List {
        is_ordered: matches!(marker, b'.' | b')'),
        is_loose,
    }))
}

/// Returns whether there are blank lines between two of them.
fn find_items(
    source: &str,
    lines: &[Piece],
    marker: u8,
    items: &mut Vec<Item>,
    steps: &mut Steps,
) -> Result<bool, Refusal> {
    let mut is_loose = false;
    let mut last: Option<Item> = None;
    // The column from which on a line belongs to the last item.
    let mut content = None;
    for (index, line) in lines.iter().enumerate() {
        let text = line.text(source);
        let number = offset(index);
        if steps.are_too_many() {
            break;
        }
        let found = ListLine::new(text, content, steps);
        if let Some((found, column)) = found.marker {
            let can_be_rule = matches!(found, b'*' | b'-');
            if found != marker || (can_be_rule && is_thematic_break(text, steps)) {
                break;
            }
            if let Some(mut item) = last {
                if item.after < number {
                    // It ends where the first of the blank lines starts, behind what is taken off that.
                    let blank = lines.get(item.after as usize);
                    item.end = blank.map_or(item.end, |line| line.start);
                    is_loose = true;
                }
                items.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                items.push(item);
            }
            content = Some(column);
            last = Some(Item {
                first: number,
                after: number + 1,
                start: line.start,
                end: line.text_end,
            });
            continue;
        }
        if !found.is_indented {
            if is_empty(text, steps) {
                continue;
            }
            let before = index.checked_sub(1).and_then(|before| lines.get(before));
            let is_after_blank = before.is_none_or(|line| is_empty(line.text(source), steps));
            if is_after_blank || interrupts_list(text, steps) {
                break;
            }
        }
        // Also the blank lines before this one.
        if let Some(item) = &mut last {
            item.after = number + 1;
            item.end = line.text_end;
        }
    }
    items.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
    items.extend(last);
    Ok(is_loose)
}

const TAB: usize = 4;

/// What a line is to a list.
struct ListLine {
    /// It belongs to the last item because of its indentation.
    is_indented: bool,
    /// The marker of a new item, and the column after it and its spaces.
    marker: Option<(u8, usize)>,
}

impl ListLine {
    /// This is not [`marker_width`], and the two must not become one: only that one has a column more for the
    /// first nine numbers, and only this one counts what is nearly a marker. In remark-parse they are two
    /// places too.
    ///
    /// `content` is the column where the content of the last item starts.
    fn new(text: &str, content: Option<usize>, steps: &mut Steps) -> Self {
        let bytes = text.as_bytes();
        steps.add(20);
        let (mut at, mut column) = (0, 0);
        loop {
            if content.is_some_and(|content| column >= content) {
                steps.add(at);
                return Self {
                    is_indented: true,
                    marker: None,
                };
            }
            match bytes.get(at) {
                Some(b'\t') => column = (column / TAB + 1) * TAB,
                Some(b' ') => column += 1,
                _ => break,
            }
            at += 1;
        }
        let mut marker = None;
        if let Some((found, length)) = marker_at(bytes.get(at..).unwrap_or_default(), steps) {
            at += length;
            column += length;
            marker = Some(found);
            match bytes.get(at) {
                Some(b'\t') => column = (column / TAB + 1) * TAB,
                Some(b' ') => {
                    let spaces = bytes.iter().skip(at).take_while(|byte| **byte == b' ');
                    // Of more than four, only one is the item's, and the others start code.
                    let spaces = spaces.take(TAB + 1).count();
                    column += if spaces > TAB { 1 } else { spaces };
                }
                None => {}
                // It is none, but its columns count below, as in remark-parse: `- a`, a blank line and ` *b`.
                // `*b` starts no item, but its `*` ends in column 2, so it belongs to the item before.
                Some(_) => marker = None,
            }
        }
        steps.add(at);
        Self {
            is_indented: content.is_some_and(|content| column >= content || column > TAB),
            marker: marker.map(|marker| (marker, column)),
        }
    }
}

/// Takes the marker off the first line of an item, and off each other line as much white space as all of
/// them have, but no more than the marker takes. Returns whether there is a blank line in the item, with
/// something after it.
///
/// A line that has none does not count, by `lists/boundary-six-spaces-after-blank-line` and
/// `lists/boundary-plain-line-below-nested-item`. In remark-parse 8 the others keep theirs because of it.
///
/// Based on `lib/util/remove-indentation.js` and `lib/util/get-indentation.js` of remark-parse, too.
fn remove_indentation(source: &str, lines: &mut [Piece], steps: &mut Steps) -> bool {
    let Some((first, rest)) = lines.split_first_mut() else {
        return false;
    };
    let (length, mut columns) = marker_width(first.text(source), steps);
    steps.add(length);
    first.start += offset(length);
    for line in rest.iter() {
        let text = line.text(source);
        let (_, width) = white_space(text, columns);
        steps.add(width + 5);
        if (1..columns).contains(&width) && !is_empty(text, steps) {
            columns = width;
        }
    }
    let mut has_blank = false;
    let mut is_loose = false;
    for line in rest {
        let (length, _) = white_space(line.text(source), columns);
        line.start += offset(length);
        steps.add(length + 5);
        let text = line.text(source);
        is_loose = is_loose || (has_blank && !is_empty(text, steps));
        has_blank |= text.is_empty();
    }
    is_loose
}

/// If the first line of an item starts with the box of a task, moves its start behind that, and returns where the
/// character in it starts and ends. What follows is the start of a block, whatever it is, by `in-tasks/heading--one-at-once` and its neighbours.
///
/// Nothing may be before the box, and right after it there has to be a space or a tab, of which one is taken. U+00A0 is
/// none, by `task-list-items/unicode-checkbox-nbsp-after-box`. The character can be any one, also a `]` or a tab, but it is one of
/// UTF-16 and none that ends a line in JavaScript, by captures that are not in the corpus yet.
pub(crate) fn task_box(source: &str, line: &mut Piece, steps: &mut Steps) -> Option<(u32, u32)> {
    let inside = line.text(source).strip_prefix('[')?;
    steps.add(8);
    let is_one = |it: &char| it.len_utf16() == 1 && !matches!(it, '\u{2028}' | '\u{2029}');
    let mark = inside.chars().next().filter(is_one)?;
    let after = inside.get(mark.len_utf8()..)?.strip_prefix(']')?;
    let content = after.strip_prefix([' ', '\t'])?;
    let start = line.start + 1;
    line.start = line.text_end - offset(content.len());
    Some((start, start + offset(mark.len_utf8())))
}

/// The length of an item's marker with all white space that belongs to it, and how many columns may be
/// taken off the lines after it.
fn marker_width(line: &str, steps: &mut Steps) -> (usize, usize) {
    let (start, column) = white_space(line, usize::MAX);
    let text = line.as_bytes().get(start..).unwrap_or_default();
    let marker = marker_at(text, steps).map_or(0, |(_, length)| length);
    let after = text.get(marker..).unwrap_or_default();
    let spaces = after.iter().take_while(|byte| **byte == b' ');
    let blank = match (spaces.take(TAB + 1).count(), after.first()) {
        (0, Some(b'\t')) => 1,
        (spaces, _) if spaces > TAB => 1,
        (spaces, _) => spaces,
    };
    let length = start + marker + blank;
    // In remark-parse the first nine items take one column more, if that makes it even. It takes the
    // number with its dot for one, but not with a `)`.
    let is_below_ten = match text.get(..marker) {
        Some([zeros @ .., _, b'.']) => zeros.iter().all(|digit| *digit == b'0'),
        _ => false,
    };
    let column = column + marker + usize::from(is_below_ten && length % 2 == 1);
    let is_tab = after.first() == Some(&b'\t');
    let columns = if is_tab {
        (column / TAB + 1) * TAB
    } else {
        column + blank
    };
    (length, columns)
}

/// The white space at the start of a line: its length and its columns. It ends where it has at least
/// `most` columns.
pub(crate) fn white_space(line: &str, most: usize) -> (usize, usize) {
    let (mut length, mut column) = (0, 0);
    for byte in line.bytes() {
        if column >= most {
            break;
        }
        match byte {
            b'\t' => column = (column / TAB + 1) * TAB,
            b' ' => column += 1,
            _ => break,
        }
        length += 1;
    }
    (length, column)
}

/// Whether containers take a line for an empty one. They go by the white space of JavaScript, and not by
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
