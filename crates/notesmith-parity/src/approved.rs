//! What the maintainer has approved to be different from Obsidian, as far as it can be recognized.
//!
//! This does not excuse any case: `failures` only says of a difference that it is one of these, so
//! that `tools/obsidian-fuzz` can count them apart from what has to be fixed. A case of the corpus
//! needs a line in the list of known failures as ever.
//!
//! There are two, both of them difference 14.
//!
//! On the line right below the title of a callout that is inside something else, Obsidian takes at least as many characters for marks as there are before the callout. If there
//! are fewer, every position on that line is too far to the right by the difference, and
//! `original` is the text from there.
//!
//! The other one is in [`behind_comment`].
//!
//! What the true position is comes from the note and from what Obsidian has, never from the
//! candidate, which must have exactly that. Where the note leaves a doubt, the difference counts:
//! if Obsidian's page has other callouts than are found here, or if more than one item starts on
//! the line.

pub mod behind_comment;

use crate::html::Tree;
use crate::json::{Json, Text};
use crate::rules::{Offsets, Place};
use std::cmp::max;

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

/// The types of the callouts on a page of Obsidian's, in their order.
pub fn callouts(page: &Tree) -> Vec<String> {
    let callouts = page.iter().filter(|node| node.has_class("callout"));
    let types = callouts.map(|node| node.attr("data-callout").unwrap_or_default());
    types.map(String::from).collect()
}

/// The metadata of a note with right positions wherever `field` has a wrong one for this reason, and the
/// candidate has the right one. `None` if there is no such place. If this is the same as what the
/// candidate has, there was no other difference. `callouts` are those that Obsidian shows.
pub fn corrected(
    metadata: &Json,
    file: &[u8],
    callouts: &[String],
    field: &str,
    candidate: &Json,
) -> Option<Json> {
    if !FIELDS.contains(&field) {
        return None;
    }
    let note = Note::new(file, callouts)?;
    let items = metadata.get("cache")?.get("listItems");
    each(metadata, field, candidate, |theirs, ours| {
        note.correct(field, theirs, ours, items)
    })
}

/// The metadata with every entry of `field` that `correct` could change, together with the candidate's entry.
/// `None` if there is none.
fn each(
    metadata: &Json,
    field: &str,
    candidate: &Json,
    correct: impl Fn(&mut Json, &Json) -> Option<()>,
) -> Option<Json> {
    let mut corrected = metadata.clone();
    let entries = get_mut(get_mut(&mut corrected, "cache")?, field)?;
    let mut any = false;
    match (entries, candidate) {
        (Json::List(theirs), Json::List(ours)) => {
            for (theirs, ours) in theirs.iter_mut().zip(ours) {
                any |= correct(theirs, ours).is_some();
            }
        }
        (Json::Object(theirs), Json::Object(_)) => {
            for (key, theirs) in theirs {
                let ours = candidate.get(&key.to_string());
                any |= ours.is_some_and(|ours| correct(theirs, ours).is_some());
            }
        }
        _ => {}
    }
    any.then_some(corrected)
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

/// Where an entry starts that is on a line.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    Text,
    /// At the mark of its item.
    Item,
    /// At the label of its footnote.
    Footnote,
}

impl Note {
    fn new(file: &[u8], callouts: &[String]) -> Option<Self> {
        let text = std::str::from_utf8(file).ok()?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let lines = text.replace("\r\n", "\n").replace('\r', "\n");
        // Columns count units, and none of the marks needs more than one.
        let lines: Vec<Vec<char>> = lines
            .split('\n')
            .map(|line| line.encode_utf16().map(character).collect())
            .collect();
        let (shifted, found) = shifted(&lines);
        (found == callouts).then_some(Self {
            units: text.encode_utf16().collect(),
            shifted,
            offsets: Offsets::new(file),
        })
    }

    /// Changes the entry only if all of it is as the rule says.
    fn correct(
        &self,
        field: &str,
        theirs: &mut Json,
        ours: &Json,
        items: Option<&Json>,
    ) -> Option<()> {
        let at = start_of(field, theirs, items)?;
        let wrong = theirs.get("position")?;
        let (start, end) = (wrong.get("start")?, wrong.get("end")?);
        let is_one_line = start.get("line") == end.get("line");
        let right = [
            self.right(start, at)?,
            // An item or a footnote is only wrong on the line on which it starts.
            if is_one_line || at == Start::Text {
                self.right(end, at)?
            } else {
                self.as_it_is(end)?
            },
        ];
        let offsets = [integer(start.get("offset")?)?, integer(end.get("offset")?)?];
        if offsets == right.map(|place| place.unit as i128) {
            return None;
        }
        if let Some(original) = theirs.get("original") {
            if *original != Json::Text(self.substring(offsets)) {
                return None;
            }
        }
        let true_text = self.units.get(right[0].unit..right[1].unit)?;
        if !is_text_of(field, theirs, &self.units[..right[0].unit], true_text) {
            return None;
        }
        put(theirs, ours, right, true_text)
    }

    /// Where a point of Obsidian's should be, which is the same place if the rule is not about it.
    fn right(&self, point: &Json, start: Start) -> Option<Place> {
        let line = point.get("line")?.as_index()?;
        let Some(shifted) = self.shifted.get(line)?.as_ref() else {
            return self.as_it_is(point);
        };
        let taken = match (start, &shifted.items[..], &shifted.footnotes[..]) {
            (Start::Text, _, _) => shifted.taken,
            (Start::Item, [only], _) | (Start::Footnote, _, [only]) => *only,
            _ => return None,
        };
        let shift = shifted.at_least.saturating_sub(taken);
        if shift == 0 {
            return self.as_it_is(point);
        }
        let column = point.get("col")?.as_index()?.checked_sub(shift)?;
        let right = self.offsets.place(self.offsets.line(line)? + column)?;
        let offset = (right.unit + shift) as i128;
        let offset = if offset > self.units.len() as i128 {
            -1
        } else {
            offset
        };
        let is_rule =
            right.line == line && right.column >= taken && integer(point.get("offset")?)? == offset;
        is_rule.then_some(right)
    }

    /// The place of a point that is right.
    fn as_it_is(&self, point: &Json) -> Option<Place> {
        let number = |name: &str| point.get(name).and_then(Json::as_index);
        let place = self.offsets.place(number("offset")?)?;
        (number("line")? == place.line && number("col")? == place.column).then_some(place)
    }

    /// As in JavaScript.
    fn substring(&self, between: [i128; 2]) -> Text {
        let [start, end] = between.map(|at| at.clamp(0, self.units.len() as i128) as usize);
        Text::from_utf16(&self.units[start.min(end)..start.max(end)])
    }
}

/// Gives the entry the right places, if the candidate has exactly these.
fn put(theirs: &mut Json, ours: &Json, right: [Place; 2], text: &[u16]) -> Option<()> {
    for (name, right) in ["start", "end"].into_iter().zip(right) {
        if ours.get("position")?.get(name)?.as_index()? != right.byte {
            return None;
        }
    }
    for (name, right) in ["start", "end"].into_iter().zip(right) {
        *get_mut(get_mut(theirs, "position")?, name)? = Json::object([
            ("line", Json::integer(right.line as i128)),
            ("col", Json::integer(right.column as i128)),
            ("offset", Json::integer(right.unit as i128)),
        ]);
    }
    if let Some(original) = get_mut(theirs, "original") {
        *original = Json::Text(Text::from_utf16(text));
    }
    Some(())
}

fn integer(value: &Json) -> Option<i128> {
    match value {
        Json::Number(number) => number.parse().ok(),
        _ => None,
    }
}

/// `None` if it cannot be told.
fn start_of(field: &str, entry: &Json, items: Option<&Json>) -> Option<Start> {
    match field {
        "listItems" => Some(Start::Item),
        // Inline footnotes have made-up names, and stand in the text.
        "footnotes" if text_of(entry, "id")?.starts_with("[inline") => Some(Start::Text),
        "footnotes" => Some(Start::Footnote),
        // Only those of items are wrong, and are where the item is.
        "blocks" => {
            let Json::List(items) = items? else {
                return None;
            };
            let is_it =
                |item: &&Json| item.get("id").is_some() && item.get("id") == entry.get("id");
            let item = items.iter().find(is_it)?;
            (item.get("position") == entry.get("position")).then_some(Start::Item)
        }
        _ => Some(Start::Text),
    }
}

fn text_of(entry: &Json, name: &str) -> Option<String> {
    match entry.get(name)? {
        Json::Text(text) => Some(text.to_string()),
        _ => None,
    }
}

/// Whether such an entry can be written like this, behind this text.
fn is_text_of(field: &str, entry: &Json, before: &[u16], units: &[u16]) -> bool {
    let text = String::from_utf16_lossy(units);
    match field {
        "tags" => text_of(entry, "tag").is_some_and(|tag| tag == text),
        "links" | "referenceLinks" => text.starts_with('['),
        "embeds" => text.starts_with("!["),
        "footnoteRefs" => text.starts_with("[^"),
        // Of an inline footnote, only what is in it.
        "footnotes" => text.starts_with("[^") || String::from_utf16_lossy(before).ends_with("^["),
        _ => true,
    }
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

/// What begins with one of the marks of a line.
#[derive(Clone, Copy, PartialEq)]
enum Begins {
    Quote,
    Item,
    Footnote,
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

    fn begin(&mut self) -> Option<(Begins, Around)> {
        if self.quote() {
            return Some((Begins::Quote, Around::Quote));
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
                return Some((Begins::Footnote, Around::Indented(4, 4)));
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
        Some((Begins::Item, Around::Indented(width, spaces + most)))
    }
}

/// A line right below the title of a callout that is inside something else.
struct Shifted {
    /// Obsidian takes so many characters for marks: those before the callout.
    at_least: usize,
    /// So many are, before the text of the line.
    taken: usize,
    /// Where the items and the footnotes start that begin on the line.
    items: Vec<usize>,
    footnotes: Vec<usize>,
}

/// Follows what the lines of a note are in, as far as this needs it. Also returns the types of all
/// callouts.
fn shifted(lines: &[Vec<char>]) -> (Vec<Option<Shifted>>, Vec<String>) {
    let mut open: Vec<Around> = Vec::new();
    let (mut found, mut callouts) = (Vec::new(), Vec::new());
    let mut above = None; // of the title in the line before
    for line in lines {
        let mut marks = Marks { line, at: 0 };
        // Of a lazy line, too, what is there of the marks is taken off.
        let known: Vec<_> = open.iter().map(|it| marks.known(*it)).collect();
        let (mut new, mut title) = (Vec::new(), None);
        let (mut items, mut footnotes) = (Vec::new(), Vec::new());
        loop {
            let (before, start) = (marks.at, marks.at + marks.spaces());
            let Some((begins, around)) = marks.begin() else {
                break;
            };
            match begins {
                Begins::Item => items.push(start),
                Begins::Footnote => footnotes.push(start),
                Begins::Quote => {
                    if let Some((name, has_title)) = callout(marks.rest()) {
                        callouts.push(name);
                        title = has_title.then_some(before).or(title);
                    }
                }
            }
            new.push(around);
        }
        // It is wrong about the callouts in this line as well.
        let below = title.map(|before| max(before, above.unwrap_or(0)));
        found.push(above.map(|at_least| Shifted {
            at_least,
            taken: marks.at,
            items,
            footnotes,
        }));
        above = below.filter(|before| *before > 0);
        let kept = known.iter().take_while(|is_there| **is_there).count();
        open.truncate(kept);
        open.extend(new);
    }
    (found, callouts)
}

/// The type of `[!note]- Text`, or without the `-`, and whether it has a text of its own. One without is
/// a callout, but not one that this is about.
fn callout(rest: &[char]) -> Option<(String, bool)> {
    let spaces = rest.iter().take_while(|char| is_space(char)).count();
    let rest = rest[spaces..].strip_prefix(&['[', '!'])?;
    let close = rest.iter().position(|char| matches!(char, '[' | ']'))?;
    let (name, after) = rest.split_at(close);
    let title = match after {
        [']', '+' | '-', title @ ..] | [']', title @ ..] => title,
        _ => return None,
    };
    // Otherwise it is a link, or a text like any other.
    if !title.first().is_none_or(is_space) {
        return None;
    }
    let name: String = name.iter().take_while(|char| **char != '|').collect();
    let has_title = title.iter().any(|char| !char.is_whitespace());
    Some((name.trim().to_lowercase(), has_title))
}
