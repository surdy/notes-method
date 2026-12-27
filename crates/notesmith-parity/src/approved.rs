//! What the maintainer has approved to be different from Obsidian, as far as it can be recognized.
//!
//! This does not excuse any case: `failures` only says of a difference that it is one of these, so
//! that `tools/obsidian-fuzz` can count them apart from what has to be fixed. A case of the corpus
//! needs a line in the list of known failures as ever.
//!
//! There is one so far. On the line right below the title of a callout that is inside something else,
//! Obsidian takes at least as many characters for marks as there are before the callout. If there
//! are fewer, every position on that line is too far to the right by the difference, and
//! `original` is the text from there. The candidate has the true positions.

use crate::json::{Json, Text};
use crate::rules::{Offsets, Place};
use std::cmp::max;
use std::collections::BTreeSet;

/// How `failures` calls it.
pub const WHY: &str = "approved: true positions below the title of a nested callout";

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
                any |= note.correct(field, theirs, ours).is_some();
            }
        }
        (Json::Object(theirs), Json::Object(_)) => {
            for (key, theirs) in theirs {
                let ours = candidate.get(&key.to_string());
                any |= ours.is_some_and(|ours| note.correct(field, theirs, ours).is_some());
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
    /// What Obsidian does to each line, where it is one of these.
    shifted: Vec<Option<Shifted>>,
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
        // Columns count units, and none of the marks needs more than one.
        let lines: Vec<Vec<char>> = lines
            .split('\n')
            .map(|line| line.encode_utf16().map(character).collect())
            .collect();
        Some(Self {
            units: text.encode_utf16().collect(),
            shifted: shifted(&lines),
            offsets: Offsets::new(file),
        })
    }

    /// Changes the entry only if all of it is as the rule says.
    fn correct(&self, field: &str, theirs: &mut Json, ours: &Json) -> Option<()> {
        // What is before an item, a footnote or a block ends at its own mark.
        let has_mark = matches!(field, "listItems" | "footnotes" | "blocks");
        let start = ours.get("position")?.get("start")?.as_index()?;
        let own = self.offsets.of_byte(start).filter(|_| has_mark);
        let mut positions = Vec::new();
        let mut any = false;
        for end in ["start", "end"] {
            let point = theirs.get("position")?.get(end)?;
            let right = ours.get("position")?.get(end)?.as_index()?;
            let right = self.offsets.of_byte(right)?;
            let moved = self.moved(point, right, own);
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

    /// `own` is where the entry starts, if it has a mark of its own.
    fn moved(&self, point: &Json, right: Place, own: Option<Place>) -> Option<Moved> {
        let shifted = self.shifted.get(right.line)?.as_ref()?;
        let taken = match own {
            None => shifted.taken,
            Some(own) => *shifted.marks.get(&own.column).unwrap_or(&shifted.taken),
        };
        if own.is_some_and(|own| own.line != right.line) {
            return None;
        }
        let shift = shifted.at_least.checked_sub(taken)?;
        let offset = (right.unit + shift) as i128;
        let offset = if offset > self.units.len() as i128 {
            -1
        } else {
            offset
        };
        let number = |name: &str| integer(point.get(name)?);
        let is_rule = shift > 0
            && number("line")? == right.line as i128
            && number("col")? == (right.column + shift) as i128
            && number("offset")? == offset;
        is_rule.then_some(Moved {
            wrong: offset,
            right,
        })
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

/// Whether Obsidian has this point as it should be.
fn is_at(point: &Json, place: Place) -> bool {
    [
        ("line", place.line),
        ("col", place.column),
        ("offset", place.unit),
    ]
    .iter()
    .all(|(name, wanted)| point.get(name).and_then(Json::as_index) == Some(*wanted))
}

fn character(unit: u16) -> char {
    char::from_u32(unit.into()).unwrap_or(char::REPLACEMENT_CHARACTER)
}

fn is_space(char: &char) -> bool {
    matches!(char, ' ' | '\t')
}

/// What a line is in.
#[derive(Clone, Copy, PartialEq)]
enum Around {
    Quote,
    /// An item, or a footnote definition: how far its other lines have to be indented, and how much
    /// of that Obsidian takes off at most.
    Indented(usize, usize),
}

/// The marks at the start of a line, one after the other.
struct Marks<'a> {
    line: &'a [char],
    at: usize,
}

impl Marks<'_> {
    fn rest(&self) -> &[char] {
        &self.line[self.at..]
    }

    fn spaces(&self) -> usize {
        self.rest().iter().take_while(|char| is_space(char)).count()
    }

    /// Up to three spaces, `>`, and a space that belongs to it.
    fn quote(&mut self) -> bool {
        let spaces = self.spaces();
        let is_one = spaces <= 3 && self.rest().get(spaces) == Some(&'>');
        if is_one {
            self.at += spaces + 1;
            self.at += self.spaces().min(1);
        }
        is_one
    }

    fn known(&mut self, around: Around) -> bool {
        match around {
            Around::Quote => self.quote(),
            Around::Indented(width, most) => {
                let spaces = self.spaces();
                let is_blank = spaces == self.rest().len();
                self.at += spaces.min(most);
                is_blank || spaces >= width || self.rest().first() == Some(&'\t')
            }
        }
    }

    fn begin(&mut self) -> Option<Around> {
        if self.quote() {
            return Some(Around::Quote);
        }
        let spaces = self.spaces();
        let rest = &self.rest()[spaces..];
        let digits = rest.iter().take_while(|char| char.is_ascii_digit()).count();
        let mark = match (rest.first()?, rest.get(digits)) {
            ('-' | '+' | '*', _) => 1,
            (_, Some('.' | ')')) if (1..=9).contains(&digits) => digits + 1,
            _ if rest.starts_with(&['[', '^']) => {
                let end = rest.windows(2).position(|two| two == [']', ':'])? + 2;
                self.at += spaces + end;
                self.at += self.spaces();
                return Some(Around::Indented(4, 4));
            }
            _ => return None,
        };
        let has_dot = rest.get(digits) == Some(&'.');
        if spaces > 3 || !rest.get(mark).is_none_or(is_space) {
            return None;
        }
        self.at += spaces + mark;
        let gap = match self.spaces() {
            gap if gap == self.rest().len() => gap.min(1),
            gap if gap > 4 => 1,
            gap => gap,
        };
        self.at += gap;
        let width = spaces + mark + gap.max(1);
        let most = match mark + gap {
            _ if self.rest().is_empty() => mark,
            // Of a number with one digit and a dot.
            odd if mark == 2 && has_dot && odd % 2 == 1 => odd + 1,
            other => other,
        };
        if let ['[', _, ']', after, ..] = self.rest() {
            if is_space(after) {
                self.at += 4;
            }
        }
        Some(Around::Indented(width, spaces + most))
    }
}

/// A line right below the title of a callout that is inside something else.
struct Shifted {
    /// Obsidian takes so many characters for marks: those before the callout.
    at_least: usize,
    /// So many are, before the text of the line.
    taken: usize,
    /// Where the text, and the items and footnotes that begin on the line, start.
    marks: BTreeSet<usize>,
}

/// Follows what the lines of a note are in, as far as this needs it.
fn shifted(lines: &[Vec<char>]) -> Vec<Option<Shifted>> {
    let mut open: Vec<Around> = Vec::new();
    let mut found = Vec::new();
    let mut above = None; // of the title in the line before
    for line in lines {
        let mut marks = Marks { line, at: 0 };
        // Of a lazy line, too, what is there of the marks is taken off.
        let known: Vec<_> = open.iter().map(|it| marks.known(*it)).collect();
        let (mut new, mut title, mut own) = (Vec::new(), None, BTreeSet::new());
        loop {
            let before = marks.at;
            own.insert(before + marks.spaces());
            let Some(one) = marks.begin() else { break };
            if one == Around::Quote && is_title(marks.rest()) {
                title = Some(before);
            }
            new.push(one);
        }
        // It is wrong about the callouts in this line as well.
        let below = title.map(|before| max(before, above.unwrap_or(0)));
        found.push(above.map(|at_least| Shifted {
            at_least,
            taken: marks.at,
            marks: own,
        }));
        above = below.filter(|before| *before > 0);
        let kept = known.iter().take_while(|is_there| **is_there).count();
        open.truncate(kept);
        open.extend(new);
    }
    found
}

/// `[!note]- Text`, or without the `-`. A callout without a text of its own is not one of these.
fn is_title(rest: &[char]) -> bool {
    let spaces = rest.iter().take_while(|char| is_space(char)).count();
    let rest = &rest[spaces..];
    let Some(close) = rest.iter().position(|char| *char == ']') else {
        return false;
    };
    let title = match &rest[close + 1..] {
        ['+' | '-', title @ ..] => title,
        title => title,
    };
    rest.starts_with(&['[', '!']) && title.iter().any(|char| !char.is_whitespace())
}
