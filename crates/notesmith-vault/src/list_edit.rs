//! Changes single items of a list in the text of a note. All others stay byte for byte, with their quotes, tags and comments.

use serde_yaml::Value as Yaml;
use std::ops::Range;

use crate::property_edit::{
    Style, break_after, ending_at, ends_a_line, is_blank_or_comment, json, line_start, value_of,
};

/// An item of a list that changes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    /// The one with this number in the old list. They keep their order.
    Old(usize),
    New(Yaml),
}

/// Above this many comparisons only the items at the start and at the end are looked up.
const MOST_COMPARISONS: usize = 250_000;

/// The items of the new list, of which as many as possible are old ones. `is` compares an old item with a new one. `told` is what somebody
/// was told of the old ones; an item that comes back like that is the old one.
pub(crate) fn same_items(
    old: usize,
    new: &[Yaml],
    told: &[Yaml],
    is: impl Fn(usize, &Yaml) -> bool,
) -> Vec<Item> {
    // -0 and 0 are the same number, but not the same text.
    let texts = |all: &[Yaml]| -> Vec<_> { all.iter().map(|it| format!("{it:?}")).collect() };
    let (told, texts) = match told.len() == old {
        true => (texts(told), texts(new)),
        false => Default::default(),
    };
    let is = |at: usize, to: usize| {
        told.get(at).is_some_and(|told| *told == texts[to]) || is(at, &new[to])
    };
    let shorter = old.min(new.len());
    let first = (0..shorter).take_while(|at| is(*at, *at)).count();
    let last = (1..=shorter - first)
        .take_while(|at| is(old - at, new.len() - at))
        .count();

    let (height, width) = (old - first - last, new.len() - first - last);
    let mut middle = Vec::new();
    if height.saturating_mul(width) <= MOST_COMPARISONS {
        // How many are the same from these two places on.
        let mut most = vec![vec![0u32; width + 1]; height + 1];
        let same: Vec<Vec<bool>> = (0..height)
            .map(|at| (0..width).map(|to| is(first + at, first + to)).collect())
            .collect();
        for at in (0..height).rev() {
            for to in (0..width).rev() {
                most[at][to] = match same[at][to] {
                    true => most[at + 1][to + 1] + 1,
                    false => most[at + 1][to].max(most[at][to + 1]),
                };
            }
        }
        let (mut at, mut to) = (0, 0);
        while at < height && to < width {
            if same[at][to] {
                middle.push((first + at, first + to));
                (at, to) = (at + 1, to + 1);
            } else if most[at + 1][to] >= most[at][to + 1] {
                at += 1;
            } else {
                to += 1;
            }
        }
    }
    let mut items: Vec<_> = new.iter().cloned().map(Item::New).collect();
    let start = (0..first).map(|at| (at, at));
    let end = (1..=last).map(|at| (old - at, new.len() - at));
    for (at, to) in start.chain(middle).chain(end) {
        items[to] = Item::Old(at);
    }
    items
}

/// The list at `list` with these items. `old` has the place of each old one, and before it the place where the one before it ends. None
/// if it is written in a way that is not known here.
pub(crate) fn with_items(
    note: &str,
    list: Range<usize>,
    old: &[(usize, Range<usize>)],
    items: &[Item],
    style: Style,
) -> Option<(Range<usize>, String)> {
    let mut numbers = items.iter().filter_map(|item| match item {
        Item::Old(at) => Some(*at),
        Item::New(_) => None,
    });
    let is_known = numbers.clone().is_sorted_by(|one, next| one < next);
    if !is_known || numbers.next_back()? >= old.len() {
        return None;
    }
    match note.as_bytes().get(list.start)? {
        b'[' => in_brackets(note, list, old, items, style),
        b'-' => in_lines(note, old, items, style),
        _ => None,
    }
}

/// A single value and other items, as a list. None if it has more than one line.
pub(crate) fn one_with_items(
    note: &str,
    value: Range<usize>,
    items: &[Item],
    style: Style,
    indent: &str,
) -> Option<(Range<usize>, String)> {
    let written = note[value.clone()].trim_matches([' ', '\t', '\n', '\r']);
    if written.contains(['\n', '\r']) || is_blank_or_comment(written) {
        return None;
    }
    let line_end = note[value.end..].find('\n');
    let end = line_end.map_or("\n", |at| ending_at(note, value.end + at));
    let mut lines = String::new();
    for item in items {
        lines.push_str(end);
        lines.push_str(indent);
        match item {
            Item::Old(_) => lines.push_str(&format!("- {written}")),
            Item::New(new) => lines.push_str(&line_of(new, style, end, indent)?),
        }
    }
    Some((value, lines))
}

/// `- a`, each on its own line.
fn in_lines(
    note: &str,
    old: &[(usize, Range<usize>)],
    items: &[Item],
    style: Style,
) -> Option<(Range<usize>, String)> {
    let mut indent = None;
    let lines = old.iter().map(|(start, value)| {
        let dash = skip(note, *start);
        let line = line_start(note, dash);
        let before = &note[line..dash];
        let is_alike = *indent.get_or_insert(before) == before;
        let is_line = before.bytes().all(|it| it == b' ') && note[dash..].starts_with('-');
        if !is_line || !is_alike {
            return None;
        }
        // Empty lines below belong to nobody.
        let written = note.get(dash..value.end.max(dash + 1))?;
        let end = dash + written.trim_end_matches([' ', '\t', '\n', '\r']).len();
        let end = end + note[end..].find(['\n', '\r'])?;
        Some(line..end + break_after(note, end).len())
    });
    let lines = lines.collect::<Option<Vec<_>>>()?;
    let indent = indent?;
    let all = lines.first()?.start..lines.last()?.end;
    let line_end = match note[..lines[0].end].ends_with("\r\n") {
        true => "\r\n",
        false => "\n",
    };

    let mut changed = String::new();
    let (mut at, mut next) = (all.start, 0);
    // What is between the items, such as a comment on its own line, stays.
    let mut pass = |changed: &mut String, until: usize, keep_last: bool| {
        for number in next..until {
            changed.push_str(&note[at..lines[number].start]);
            if keep_last && number + 1 == until {
                changed.push_str(&note[lines[number].clone()]);
            }
            at = lines[number].end;
        }
        next = until;
    };
    for item in items {
        match item {
            Item::Old(number) => pass(&mut changed, number + 1, true),
            Item::New(new) => {
                changed.push_str(indent);
                changed.push_str(&line_of(new, style, line_end, indent)?);
                changed.push_str(line_end);
            }
        }
    }
    pass(&mut changed, lines.len(), false);
    Some((all, changed))
}

/// `- a` without its line ending.
fn line_of(new: &Yaml, style: Style, line_end: &str, indent: &str) -> Option<String> {
    if matches!(style, Style::Json) || ends_a_line(new) {
        return Some(format!("- {}", json(new)?));
    }
    let text = serde_yaml::to_string(&[new]).ok()?;
    let text = text.trim_end_matches('\n');
    Some(text.replace('\n', &format!("{line_end}{indent}")))
}

/// An item between brackets, without the comma.
struct Part<'n> {
    before: &'n str,
    written: &'n str,
    /// Up to the comma.
    after: &'n str,
    /// A comment behind the comma, or behind the last item. It is about this item.
    comment: &'n str,
}

/// `[a, b]`.
fn in_brackets(
    note: &str,
    list: Range<usize>,
    old: &[(usize, Range<usize>)],
    items: &[Item],
    style: Style,
) -> Option<(Range<usize>, String)> {
    let mut parts = Vec::with_capacity(old.len());
    let mut at = list.start + 1;
    let mut is_closed = false;
    for (_, value) in old {
        if is_closed {
            return None;
        }
        let start = skip(note, at);
        let written = note
            .get(start..value.end)?
            .trim_end_matches([' ', '\t', '\n', '\r']);
        let end = start + written.len();
        let comma = skip(note, end);
        let behind = match note.as_bytes().get(comma)? {
            b',' => comma + 1,
            b']' => end,
            _ => return None,
        };
        is_closed = behind == end;
        // The rest of the line is read only if it is a comment, as it can be long and have all items.
        let rest = &note[behind..];
        let length = match rest.trim_start_matches([' ', '\t']).starts_with('#') {
            true => rest.find(['\n', '\r'])?,
            false => 0,
        };
        parts.push(Part {
            before: &note[at..start],
            written,
            after: if is_closed { "" } else { &note[end..comma] },
            comment: &note[behind..behind + length],
        });
        at = behind + length;
    }
    let end = skip(note, at);
    if !note[end..].starts_with(']') || end + 1 != list.end {
        return None;
    }

    let is_blank = |text: &str| text.trim().is_empty();
    let first = parts.first()?.before;
    let between = match parts.last()?.before {
        last if is_blank(last) && (parts.len() > 1 || last.contains('\n')) => last,
        _ => " ",
    };
    let line_end = if note[list.clone()].contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut changed = String::from("[");
    // A comment goes to the end of its line.
    let push = |changed: &mut String, is_comment: bool, text: &str| {
        if is_comment && !text.starts_with(['\n', '\r']) {
            changed.push_str(line_end);
            changed.push(' ');
        }
        changed.push_str(text);
    };
    let mut is_comment = false;
    for (number, item) in items.iter().enumerate() {
        let is_last = number + 1 == items.len();
        let (before, written, after, comment) = match item {
            Item::Old(at) => {
                let part = &parts[*at];
                let before = match part.before {
                    it if number == 0 && is_blank(it) && is_blank(first) => first,
                    "" if number > 0 && *at == 0 => between,
                    it => it,
                };
                (before, part.written.to_string(), part.after, part.comment)
            }
            Item::New(new) => {
                let before = match number {
                    0 if is_blank(first) => first,
                    0 => "",
                    _ => between,
                };
                (before, in_line(new, style)?, "", "")
            }
        };
        push(&mut changed, is_comment, before);
        changed.push_str(&written);
        if !is_last || !is_blank(after) {
            changed.push_str(after);
        }
        let is_old_last = is_closed && *item == Item::Old(parts.len() - 1);
        if !is_last || !is_closed || !(comment.is_empty() || is_old_last) {
            changed.push(',');
        }
        changed.push_str(comment);
        is_comment = !comment.is_empty();
    }
    push(&mut changed, is_comment, &note[at..end]);
    changed.push(']');
    Some((list, changed))
}

/// A value between brackets.
fn in_line(new: &Yaml, style: Style) -> Option<String> {
    let is_single = !matches!(new, Yaml::Sequence(_) | Yaml::Mapping(_) | Yaml::Tagged(_));
    if is_single && matches!(style, Style::Yaml) {
        let value = value_of(new, style)?;
        let value = value.trim_start();
        let is_quoted = value.starts_with(['\'', '"']);
        if !value.contains('\n') && (is_quoted || !value.contains([',', '[', ']', '{', '}', ':'])) {
            return Some(value.to_string());
        }
    }
    json(new)
}

/// The next place that is no space and not in a comment.
fn skip(note: &str, start: usize) -> usize {
    let mut rest = &note[start..];
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\n', '\r']);
        rest = match rest.as_bytes().first() {
            Some(b'#') => rest.trim_start_matches(|it| !matches!(it, '\n' | '\r')),
            _ => return note.len() - rest.len(),
        };
    }
}
