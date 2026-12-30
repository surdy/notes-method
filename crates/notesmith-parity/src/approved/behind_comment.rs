//! Positions on a line on which a comment ends and a list, a quote, a callout or a footnote begins.
//!
//! The comment has to be a block of several lines. Obsidian forgets the `%%` in front, so what is
//! inside of the block is two places too early on that line, also in `original`. The block itself is
//! right, except for the end of an item with a list below it.
//!
//! Which `%%` ends a comment is not found out here: Obsidian's `sections` say it. They only have
//! blocks that are in nothing else, so a comment within an item or a quote counts as a difference.
//! So does every other distance. There are some, such as behind `%%>` without a space, or if the block is
//! indented and there is something before the `%%`.
//!
//! There are two more places where it forgets what is in front, and then the same happens:
//!
//! - the `%%` at the start of a comment that is a block, with the spaces before it. All that is in the comment on that
//!   line is too early by as much.
//! - the second of two byte order marks at the start of a file, if a list, a quote, a callout or a footnote follows. All
//!   that is inside of the block on that line is one place too early.
//!
//! In these two only what is on one line is known.

use super::{Place, integer, is_text_of, put, start_of};
use crate::json::{Json, Text};
use crate::rules::Offsets;

/// What Obsidian forgets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Forgotten {
    EndOfComment,
    StartOfComment,
    SecondByteOrderMark,
}

impl Forgotten {
    pub const ALL: [Self; 3] = [
        Self::EndOfComment,
        Self::StartOfComment,
        Self::SecondByteOrderMark,
    ];

    /// How `failures` calls it.
    pub fn why(self) -> &'static str {
        match self {
            Self::EndOfComment => "approved: true positions behind the end of a comment",
            Self::StartOfComment => "approved: true positions at the start of a comment",
            Self::SecondByteOrderMark => "approved: true positions behind two byte order marks",
        }
    }
}

const FIELDS: [&str; 8] = [
    "links",
    "embeds",
    "tags",
    "footnotes",
    "footnoteRefs",
    "referenceLinks",
    "listItems",
    "blocks",
];

/// The length of `%%`.
const MARK: usize = 2;
const BYTE_ORDER_MARK: u16 = 0xfeff;

/// Like [`super::corrected`].
pub fn corrected(
    forgotten: Forgotten,
    metadata: &Json,
    file: &[u8],
    field: &str,
    candidate: &Json,
) -> Option<Json> {
    if !FIELDS.contains(&field) {
        return None;
    }
    let text = std::str::from_utf8(file).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let note = Note {
        units: text.encode_utf16().collect(),
        offsets: Offsets::new(file),
    };
    let cache = metadata.get("cache")?;
    let blocks = note.blocks(forgotten, cache.get("sections")?);
    if blocks.is_empty() {
        return None;
    }
    let items = cache.get("listItems");
    super::each(metadata, field, candidate, |theirs, ours| {
        note.correct(forgotten, &blocks, field, theirs, ours, items)
    })
}

struct Note {
    /// As Obsidian counts: UTF-16, without a byte order mark.
    units: Vec<u16>,
    offsets: Offsets,
}

/// A block that begins right behind what is forgotten, or with it if it is a comment.
struct Block {
    kind: Kind,
    line: usize,
    /// Where it begins, in units.
    start: usize,
    end: usize,
    /// How long what is forgotten is.
    shift: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    List,
    Footnote,
    /// A quote or a callout, which have no entry of their own.
    Quote,
    Comment,
}

impl Kind {
    fn of(section: &Json) -> Option<Self> {
        Some(match super::text_of(section, "type")?.as_str() {
            "list" => Kind::List,
            "footnoteDefinition" => Kind::Footnote,
            "blockquote" | "callout" => Kind::Quote,
            "comment" => Kind::Comment,
            _ => return None,
        })
    }
}

/// A point as Obsidian has it. It may be in the middle of a character.
#[derive(Clone, Copy)]
struct Point {
    line: usize,
    unit: usize,
}

impl Note {
    fn blocks(&self, forgotten: Forgotten, sections: &Json) -> Vec<Block> {
        let Json::List(sections) = sections else {
            return Vec::new();
        };
        match forgotten {
            Forgotten::EndOfComment => {
                let both = sections.windows(2);
                both.filter_map(|both| self.behind(&both[0], &both[1]))
                    .collect()
            }
            Forgotten::StartOfComment => {
                let comments = sections.iter();
                comments.filter_map(|it| self.comment(it)).collect()
            }
            Forgotten::SecondByteOrderMark => {
                let first = sections.first().and_then(|it| self.first(it));
                first.into_iter().collect()
            }
        }
    }

    fn comment(&self, block: &Json) -> Option<Block> {
        if Kind::of(block)? != Kind::Comment {
            return None;
        }
        let (start, end) = (self.point(block, "start")?, self.point(block, "end")?);
        let text = self.units.get(start.unit..end.unit)?;
        let spaces = text.iter().take_while(|unit| **unit == u16::from(b' '));
        let shift = spaces.count() + MARK;
        text[..shift.min(text.len())]
            .ends_with(&[u16::from(b'%'); MARK])
            .then_some(Block {
                kind: Kind::Comment,
                line: start.line,
                start: start.unit,
                end: end.unit,
                shift,
            })
    }

    fn first(&self, block: &Json) -> Option<Block> {
        let kind = Kind::of(block).filter(|kind| *kind != Kind::Comment)?;
        let start = self.point(block, "start")?;
        // The first mark is not counted.
        (start.unit == 1 && self.units[0] == BYTE_ORDER_MARK).then_some(Block {
            kind,
            line: start.line,
            start: start.unit,
            end: self.point(block, "end")?.unit,
            shift: 1,
        })
    }

    fn behind(&self, comment: &Json, block: &Json) -> Option<Block> {
        if Kind::of(comment)? != Kind::Comment {
            return None;
        }
        let kind = Kind::of(block).filter(|kind| *kind != Kind::Comment)?;
        let begin = self.point(comment, "start")?;
        let (end, start) = (self.point(comment, "end")?, self.point(block, "start")?);
        let before = end.unit.checked_sub(MARK)?;
        let is_one = end.unit == start.unit
            && begin.line < end.line
            && self.units[before..end.unit] == [u16::from(b'%'); MARK];
        is_one.then_some(Block {
            kind,
            line: start.line,
            start: start.unit,
            end: self.point(block, "end")?.unit,
            shift: MARK,
        })
    }

    /// One end of the position of an entry, if its three numbers fit together.
    fn point(&self, entry: &Json, end: &str) -> Option<Point> {
        let point = entry.get("position")?.get(end)?;
        let number = |name: &str| point.get(name).and_then(Json::as_index);
        let (line, unit) = (number("line")?, number("offset")?);
        let is_there = unit <= self.units.len()
            && self.offsets.line(line)?.checked_add(number("col")?)? == unit;
        is_there.then_some(Point { line, unit })
    }

    /// Changes the entry only if all of it is as the rule says.
    fn correct(
        &self,
        forgotten: Forgotten,
        blocks: &[Block],
        field: &str,
        theirs: &mut Json,
        ours: &Json,
        items: Option<&Json>,
    ) -> Option<()> {
        let (start, end) = (self.point(theirs, "start")?, self.point(theirs, "end")?);
        let block = blocks.iter().find(|block| block.line == start.line)?;
        if end.line != start.line && forgotten != Forgotten::EndOfComment {
            return None;
        }
        // Of the entries of other blocks, only those are known that are where their item is.
        start_of(field, theirs, items)?;
        let is_block = start.unit == block.start && self.is_block(block, field, theirs, items)?;
        let start_shift = if is_block { 0 } else { block.shift };
        let end_shift = match (is_block, block.kind) {
            _ if end.line != start.line => 0,
            (false, _) => block.shift,
            (true, Kind::List) if has_list_below(items?, block.line) => block.shift,
            (true, _) => 0,
        };
        if start_shift + end_shift == 0 {
            return None;
        }
        let right = [self.right(start, start_shift)?, self.right(end, end_shift)?];
        if right[1].unit > block.end {
            return None;
        }
        let is_item = matches!(field, "listItems" | "blocks");
        if (is_block || is_item) && !self.is_end_of_line(right[1]) {
            return None;
        }
        if let Some(original) = theirs.get("original") {
            let wrong = self.units.get(start.unit..end.unit)?;
            if *original != Json::Text(Text::from_utf16(wrong)) {
                return None;
            }
        }
        let (before, _) = self.units.split_at_checked(right[0].unit)?;
        let text = self.units.get(right[0].unit..right[1].unit)?;
        let fits = is_text_of(field, theirs, before, text)
            && (is_block || !is_item || begins_item(text))
            && (field != "links" || is_link(before, text));
        fits.then(|| put(theirs, ours, right, text))?
    }

    /// Whether an entry that begins where the block does is the block itself, and not in it.
    fn is_block(
        &self,
        block: &Block,
        field: &str,
        entry: &Json,
        items: Option<&Json>,
    ) -> Option<bool> {
        Some(match (field, block.kind) {
            // Of items that begin at the same place, the outer one is the first.
            ("listItems" | "blocks", Kind::List) => {
                let Json::List(items) = items? else {
                    return None;
                };
                let is_there = |item: &&Json| {
                    let start = self.point(item, "start");
                    start.is_some_and(|start| start.unit == block.start)
                };
                let outer = items.iter().find(is_there)?;
                if field == "blocks" {
                    outer.get("id") == entry.get("id")
                } else {
                    // Two that are the same cannot be told apart.
                    let same = items.iter().filter(|item| *item == entry).count();
                    if outer == entry && same > 1 {
                        return None;
                    }
                    outer == entry
                }
            }
            ("footnotes", Kind::Footnote) => true,
            _ => false,
        })
    }

    fn right(&self, point: Point, shift: usize) -> Option<Place> {
        self.offsets.place(point.unit + shift)
    }

    fn is_end_of_line(&self, place: Place) -> bool {
        let next = self.units.get(place.unit).copied();
        next.is_none_or(|unit| unit == u16::from(b'\n') || unit == u16::from(b'\r'))
    }
}

/// Whether an item on this line has another one inside that begins further down.
fn has_list_below(items: &Json, line: usize) -> bool {
    let Json::List(items) = items else {
        return false;
    };
    items.iter().any(|item| {
        let start = item.get("position").and_then(|it| it.get("start"));
        let below = start.and_then(|it| it.get("line")).and_then(Json::as_index);
        let parent = item.get("parent").and_then(integer);
        parent == Some(line as i128) && below.is_some_and(|below| below > line)
    })
}

/// Whether this can be all of a link. One that is off by one place also begins with `[`.
fn is_link(before: &[u16], text: &[u16]) -> bool {
    let last = text.last().copied();
    before.last() != Some(&u16::from(b'['))
        && (last == Some(b']'.into()) || last == Some(b')'.into()))
}

/// Whether this begins with the mark of an item.
fn begins_item(text: &[u16]) -> bool {
    let text = String::from_utf16_lossy(text);
    let rest = text.trim_start_matches(|char: char| char.is_ascii_digit());
    let is_mark = if rest.len() == text.len() {
        rest.starts_with(['-', '+', '*'])
    } else {
        rest.starts_with(['.', ')'])
    };
    is_mark && !rest[1..].starts_with(|char: char| !char.is_whitespace())
}
