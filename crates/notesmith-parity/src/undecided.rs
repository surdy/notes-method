//! What is known to differ from Obsidian while nobody has decided whether it should.
//!
//! This does not excuse any case: `failures` only says of a difference that it is one of these, so
//! that `tools/obsidian-fuzz` can count them apart from what has to be fixed.
//!
//! There is one so far. On the line right below the title of a callout that is inside something else,
//! Obsidian takes at least as many characters for marks as there are before the callout. If there
//! are fewer, every position on that line is too far to the right, and with it the text that
//! `original` takes from there.

use crate::json::{Json, Text};
use crate::rules::{Offsets, Place};
use std::cmp::max;
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// How `failures` calls it.
pub const WHY: &str = "undecided: positions below the title of a callout in something else";

/// The fields in which it happens.
const FIELDS: [&str; 7] = [
    "links",
    "embeds",
    "tags",
    "footnotes",
    "footnoteRefs",
    "listItems",
    "blocks",
];

/// The metadata of a note with right positions wherever `field` has a wrong one for this reason, and the
/// candidate has the right one. `None` if there is no such place. If this is the same as what the
/// candidate has, there was no other difference.
pub fn corrected(metadata: &Json, file: &[u8], field: &str, candidate: &Json) -> Option<Json> {
    if !FIELDS.contains(&field) {
        return None;
    }
    let note = Note::new(file)?;
    let mut metadata = metadata.clone();
    let entries = get_mut(get_mut(&mut metadata, "cache")?, field)?;
    let mut any = false;
    match (entries, candidate) {
        (Json::List(theirs), Json::List(ours)) => {
            for (theirs, ours) in theirs.iter_mut().zip(ours) {
                any |= note.correct(theirs, ours).is_some();
            }
        }
        (Json::Object(theirs), Json::Object(_)) => {
            for (key, theirs) in theirs {
                let ours = candidate.get(&key.to_string());
                any |= ours.is_some_and(|ours| note.correct(theirs, ours).is_some());
            }
        }
        _ => {}
    }
    any.then_some(metadata)
}

fn get_mut<'a>(value: &'a mut Json, key: &str) -> Option<&'a mut Json> {
    let Json::Object(entries) = value else {
        return None;
    };
    let mut entries = entries.iter_mut();
    entries
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

struct Note {
    /// As Obsidian counts: UTF-16, without a byte order mark.
    units: Vec<u16>,
    lines: Vec<Vec<char>>,
    offsets: Offsets,
}

/// A point of Obsidian's that is wrong, and what it should be.
struct Moved {
    wrong: i128,
    right: Place,
}

impl Note {
    fn new(file: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(file).ok()?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let lines = text.replace("\r\n", "\n").replace('\r', "\n");
        Some(Self {
            units: text.encode_utf16().collect(),
            lines: lines
                .split('\n')
                .map(|line| line.chars().collect())
                .collect(),
            offsets: Offsets::new(file),
        })
    }

    /// Changes the entry only if all of it is as the rule says.
    fn correct(&self, theirs: &mut Json, ours: &Json) -> Option<()> {
        let mut positions = Vec::new();
        let mut any = false;
        for end in ["start", "end"] {
            let point = theirs.get("position")?.get(end)?;
            let right = ours.get("position")?.get(end)?.as_index()?;
            let right = self.offsets.of_byte(right)?;
            let moved = self.moved(point, right);
            any |= moved.is_some();
            let wrong = match &moved {
                Some(moved) => moved.wrong,
                None if is_at(point, right) => right.unit as i128,
                None => return None,
            };
            positions.push((wrong, moved));
        }
        let [(start, _), (end, _)] = &positions[..] else {
            return None;
        };
        if !any {
            return None;
        }
        if let Some(original) = theirs.get("original") {
            if *original != Json::Text(self.substring(*start, *end)) {
                return None;
            }
        }
        let mut right = Vec::new();
        for (name, (wrong, moved)) in ["start", "end"].into_iter().zip(positions) {
            right.push(moved.as_ref().map_or(wrong, |it| it.right.unit as i128));
            let Some(Moved { right, .. }) = moved else {
                continue;
            };
            *get_mut(get_mut(theirs, "position")?, name)? = Json::object([
                ("line", Json::integer(right.line as i128)),
                ("col", Json::integer(right.column as i128)),
                ("offset", Json::integer(right.unit as i128)),
            ]);
        }
        if let Some(original) = get_mut(theirs, "original") {
            *original = Json::Text(self.substring(right[0], right[1]));
        }
        Some(())
    }

    fn moved(&self, point: &Json, right: Place) -> Option<Moved> {
        let number = |name: &str| integer(point.get(name)?);
        let (line, column, wrong) = (number("line")?, number("col")?, number("offset")?);
        let below = usize::try_from(line)
            .ok()
            .filter(|line| *line == right.line)?;
        let shift = usize::try_from(column - right.column as i128).ok()?;
        let taken = marks(self.lines.get(below)?);
        let before = self.before_callout(below.checked_sub(1)?)?;
        let is_rule = shift > 0 && taken.iter().any(|taken| before.contains(&(taken + shift)));
        let offset = (right.unit + shift) as i128;
        let offset = if offset > self.units.len() as i128 {
            -1
        } else {
            offset
        };
        (is_rule && wrong == offset).then_some(Moved { wrong, right })
    }

    /// How many characters Obsidian takes to be before the callout whose title this line is.
    fn before_callout(&self, line: usize) -> Option<RangeInclusive<usize>> {
        let mut before: Option<RangeInclusive<usize>> = None;
        for line in self.lines[..=line].iter().rev() {
            let Some(own) = before_callout(line) else {
                break;
            };
            // It is wrong about the title, too, if that is right below another one.
            before = Some(match before {
                None => own,
                Some(before) => max(*before.start(), *own.start())..=max(*before.end(), *own.end()),
            });
        }
        before
    }

    /// As in JavaScript.
    fn substring(&self, start: i128, end: i128) -> Text {
        let place = |at: i128| at.clamp(0, self.units.len() as i128) as usize;
        let (start, end) = (place(start), place(end));
        Text::from_utf16(&self.units[start.min(end)..start.max(end)])
    }
}

fn integer(value: &Json) -> Option<i128> {
    match value {
        Json::Number(number) => number.parse().ok(),
        _ => None,
    }
}

fn is_at(point: &Json, place: Place) -> bool {
    [
        ("line", place.line),
        ("col", place.column),
        ("offset", place.unit),
    ]
    .iter()
    .all(|(name, wanted)| point.get(name).and_then(Json::as_index) == Some(*wanted))
}

fn is_space(char: &char) -> bool {
    matches!(char, ' ' | '\t')
}

/// Every place at the start of a line up to which there is nothing but marks of quotes, items,
/// tasks and footnotes, with spaces.
fn marks(line: &[char]) -> BTreeSet<usize> {
    let mut found = BTreeSet::from([0]);
    let (mut at, mut is_item) = (0, false);
    while let Some(char) = line.get(at) {
        let rest = &line[at..];
        let is_end = |length: usize| rest.get(length).is_none_or(is_space);
        let digits = rest.iter().take_while(|char| char.is_ascii_digit()).count();
        let is_bullet = matches!(char, '-' | '+' | '*') && is_end(1);
        let length = if is_space(char) || *char == '>' || is_bullet {
            1
        } else if (1..=9).contains(&digits)
            && matches!(rest.get(digits), Some('.' | ')'))
            && is_end(digits + 1)
        {
            digits + 1
        } else if is_item && matches!(rest, ['[', _, ']', ..]) && is_end(3) {
            3
        } else if rest.starts_with(&['[', '^']) {
            let close = rest.windows(2).position(|two| two == [']', ':']);
            let Some(close) = close else { break };
            close + 2
        } else {
            break;
        };
        is_item = !is_space(char) && *char != '>' || is_item && is_space(char);
        at += length;
        found.insert(at);
    }
    found
}

/// How many characters are before the callout whose title this line is, if there are any and the
/// title has a text. For a callout that is not on the first line of what it is in, only the most
/// is known.
fn before_callout(line: &[char]) -> Option<RangeInclusive<usize>> {
    let is_title = |at: &usize| {
        let Some(('>', rest)) = line.get(*at).copied().zip(line.get(at + 1..)) else {
            return false;
        };
        let spaces = rest.iter().take_while(|char| is_space(char)).count();
        let rest = &rest[spaces..];
        let Some(close) = rest.iter().position(|char| *char == ']') else {
            return false;
        };
        let rest_of_title = &rest[close + 1..];
        let title = match rest_of_title {
            ['+' | '-', title @ ..] => title,
            title => title,
        };
        rest.starts_with(&['[', '!']) && title.iter().any(|char| !char.is_whitespace())
    };
    let at = marks(line).into_iter().find(is_title)?;
    let before = &line[..at];
    let spaces = before
        .iter()
        .rev()
        .take_while(|char| is_space(char))
        .count();
    match at - spaces {
        _ if at == 0 => None,
        0 => Some(1..=at),
        // One space belongs to the mark of a quote. Others may be the indentation of an item.
        marks if before[marks - 1] == '>' => Some(marks + spaces.min(1)..=at),
        _ => Some(at..=at),
    }
}
