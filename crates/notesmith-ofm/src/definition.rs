//! `[label]: address "title"`: a block that is not on the page, and what references to it mean.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/definition.js` and `lib/util/normalize.js`, © Titus Wormer,
//! © Christopher Jeffrey, and on collapse-white-space 1.0.6, © Titus Wormer, MIT, see THIRD-PARTY.md. Changed: ported to work on lines, and nothing is searched
//! twice.

use crate::chars::{is_blank, is_white_space};
use crate::footnote::lower_case;
use crate::link::Span;
use crate::source::{Answer, Content, Place, Steps, offset};
use crate::tree::{Parts, Refusal};
use std::hash::{BuildHasher, Hasher, RandomState};

/// Where its parts are, without their marks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Definition {
    pub(crate) label: Span,
    pub(crate) destination: Span,
    pub(crate) title: Option<Span>,
    /// With white space after it, which is all that its last line can have.
    pub(crate) end: Place,
}

/// What is known about the blocks of a container that are still to be read, so that not each `[` goes
/// through all of them.
#[derive(Debug, Default)]
pub(crate) struct Ahead {
    /// Before this place no definition starts.
    none_before: u32,
    /// Where the title and the definition end, for each of the three marks.
    titles: [Answer<(Place, Place)>; 3],
}

impl Ahead {
    /// The definition that starts with the `[` at `open`, if there is one.
    pub(crate) fn definition(
        &mut self,
        content: &Content,
        open: Place,
        steps: &mut Steps,
    ) -> Option<Definition> {
        if open.at < self.none_before {
            return None;
        }
        let start = open.after(1);
        let close = label_end(content, start, steps);
        // Another `[` before this one has the same end.
        self.none_before = close.map_or(content.block_end(), |close| close.at);
        let close = close.filter(|close| start.at < close.at)?;
        if !content.rest(close.after(1)).starts_with(b":") {
            return None;
        }
        let from = skip(content, close.after(2), steps);
        let (destination, end) = destination(content, from, steps)?;
        let mark = skip(content, end, steps);
        let title = match content.rest(mark).first() {
            Some(b'"') => Some(0),
            Some(b'\'') => Some(1),
            Some(b'(') => Some(2),
            _ => None,
        };
        let (title, end) = match title {
            Some(title) => {
                let title = self.titles.get_mut(title).filter(|_| end.at < mark.at)?;
                let (to, end) = title.get(mark, || title_end(content, mark, steps))?;
                (Some((mark.after(1), to)), end)
            }
            None => (None, line_end(content, end, steps)?),
        };
        // It ends the footnote above it, and then it is asked for again.
        self.none_before = open.at;
        Some(Definition {
            label: (start, close),
            destination,
            title,
            end,
        })
    }
}

/// The first `]`, also after blank lines, by `links/malformed-definition-label-over-blank-line`.
fn label_end(content: &Content, from: Place, steps: &mut Steps) -> Option<Place> {
    let mut place = Some(from);
    let mut is_escaped = false;
    while let Some(line) = place {
        let text = content.rest(line);
        for (at, byte) in text.iter().enumerate() {
            steps.add(1);
            match byte {
                _ if is_escaped => is_escaped = false,
                b'\\' => is_escaped = true,
                b']' => return Some(line.after(offset(at))),
                _ => {}
            }
        }
        steps.add(1);
        // It can be the line ending that is escaped.
        is_escaped = false;
        place = content.next_line(line);
    }
    None
}

/// Without the spaces, tabs and line endings from here on.
fn skip(content: &Content, from: Place, steps: &mut Steps) -> Place {
    let mut place = from;
    loop {
        let text = content.rest(place);
        let blank = text.iter().take_while(|byte| matches!(byte, b' ' | b'\t'));
        let blank = blank.count();
        steps.add(blank + 1);
        place.at += offset(blank);
        match content.next_line(place) {
            Some(next) if blank == text.len() => place = next,
            _ => return place,
        }
    }
}

/// The address, and where it ends with its marks.
fn destination(content: &Content, from: Place, steps: &mut Steps) -> Option<(Span, Place)> {
    let mut start = from;
    if content.rest(from).first() == Some(&b'<') {
        let mut place = from.after(1);
        loop {
            let text = content.rest(place);
            let end = text
                .iter()
                .position(|byte| matches!(byte, b'>' | b'[' | b']'));
            steps.add(end.unwrap_or(text.len()) + 1);
            match end {
                Some(end) => {
                    let end = place.after(offset(end));
                    if content.rest(end).first() != Some(&b'>') {
                        return None;
                    }
                    if from.at + 1 < end.at {
                        return Some(((from.after(1), end), end.after(1)));
                    }
                    // With nothing in it, what is after it counts.
                    start = end.after(1);
                    break;
                }
                None => place = content.next_line(place)?,
            }
        }
    }
    let text = content.text(start);
    let is_end = |character| matches!(character, '[' | ']') || is_white_space(character);
    let length = text.find(is_end).unwrap_or(text.len());
    steps.add(length);
    let end = start.after(offset(length));
    (length > 0).then_some(((start, end), end))
}

/// If there is nothing more on the line.
fn line_end(content: &Content, from: Place, steps: &mut Steps) -> Option<Place> {
    let text = content.text(from);
    let blank = text.len() - text.trim_start_matches([' ', '\t']).len();
    steps.add(blank + 1);
    is_blank(text).then_some(from.after(offset(blank)))
}

/// Up to where the answer holds, and where the title and the definition end. An empty line ends the search, and
/// so does a mark at the start of a line, by `commonmark/link-reference-definitions/b0deed711e`. No backslash
/// counts, by `534a57c2ad`.
fn title_end(content: &Content, start: Place, steps: &mut Steps) -> (u32, Option<(Place, Place)>) {
    let mark = match content.rest(start).first() {
        Some(b'(') => b')',
        Some(mark) => *mark,
        None => b'"',
    };
    let mut place = start.after(1);
    loop {
        let text = content.rest(place);
        let end = text.iter().position(|byte| *byte == mark);
        steps.add(end.unwrap_or(text.len()) + 1);
        if let Some(end) = end {
            let end = place.after(offset(end));
            let after = line_end(content, end.after(1), steps);
            return (end.at - 1, after.map(|after| (end, after)));
        }
        let Some(next) = content.next_line(place) else {
            return (content.block_end(), None);
        };
        // The line ending is still before the place where it fails.
        let first = content.rest(next).first();
        if first == Some(&mark) || first.is_none() {
            return (next.at - 1, None);
        }
        place = next;
    }
}

/// A label without what does not count: upper and lower case, and how much white space there is.
///
/// It takes the place of the text, so that nothing is copied. That two labels have the same one by accident
/// does not happen: there are 128 bits, and nobody can know them before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Name([u32; 4]);

/// Which of several definitions with the same name counts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Taken {
    First,
    Last,
}

/// The definitions of a note and what refers to them, which can come first. Nodes are given by their numbers,
/// and come in the order of these.
#[derive(Debug, Default)]
pub(crate) struct Names {
    states: [RandomState; 2],
    definitions: Parts<(Name, u32)>,
    references: Parts<(Name, u32)>,
}

impl Names {
    pub(crate) fn name(&self, content: &Content, (from, to): Span, steps: &mut Steps) -> Name {
        steps.add((to.at - from.at) as usize);
        let mut hashers = self.states.each_ref().map(BuildHasher::build_hasher);
        let mut write = |character: char| {
            for hasher in &mut hashers {
                hasher.write_u32(character.into());
            }
        };
        let mut was_space = false;
        for character in content.characters(from, to) {
            let is_space = is_white_space(character);
            if is_space && !was_space {
                write(' ');
            } else if !is_space {
                // Both, because `ẞ` is `ß` in lower case and `SS` in upper case, by
                // `commonmark/links/54ed134ae0`.
                let lower = character.to_lowercase();
                lower.flat_map(char::to_uppercase).for_each(&mut write);
            }
            was_space = is_space;
        }
        let [first, second] = hashers.map(|hasher| hasher.finish());
        Name([
            first as u32,
            (first >> 32) as u32,
            second as u32,
            (second >> 32) as u32,
        ])
    }

    pub(crate) fn define(&mut self, name: Name, node: u32) -> Result<(), Refusal> {
        self.definitions.push((name, node))
    }

    pub(crate) fn refer(&mut self, name: Name, node: u32) -> Result<(), Refusal> {
        self.references.push((name, node))
    }

    /// For footnotes, whose labels have no white space. Only upper and lower case are the same.
    pub(crate) fn name_of_footnote(&self, label: &str, steps: &mut Steps) -> Result<Name, Refusal> {
        steps.add(2 * label.len());
        let label = lower_case(label)?;
        let [first, second] = self.states.each_ref().map(|state| state.hash_one(&*label));
        Ok(Name([
            first as u32,
            (first >> 32) as u32,
            second as u32,
            (second >> 32) as u32,
        ]))
    }

    /// Each reference that has a definition, and that. Of those for links the first definition with a name counts, by
    /// `commonmark/links/46ec7821ce`, and of those for footnotes the last, by `footnotes/malformed-duplicate-definition`.
    ///
    /// Then for each name with several definitions the one that counts, and the first if that is another one.
    pub(crate) fn resolved(self, taken: Taken) -> Result<[Vec<(u32, u32)>; 2], Refusal> {
        let mut definitions = Vec::new();
        let room = definitions.try_reserve_exact(self.definitions.len());
        room.map_err(|_| Refusal::OutOfMemory)?;
        definitions.extend(self.definitions.iter().copied());
        definitions.sort_unstable();
        let definition = |name: Name| {
            let index = match taken {
                Taken::First => definitions.partition_point(|(other, _)| *other < name),
                Taken::Last => definitions
                    .partition_point(|(other, _)| *other <= name)
                    .checked_sub(1)?,
            };
            let found = definitions.get(index).filter(|(other, _)| *other == name);
            found.map(|(_, node)| *node)
        };
        let resolved = || {
            let references = self.references.iter();
            references.filter_map(|(name, node)| Some((*node, definition(*name)?)))
        };
        let mut all = Vec::new();
        let room = all.try_reserve_exact(resolved().count());
        room.map_err(|_| Refusal::OutOfMemory)?;
        all.extend(resolved());
        let others = || {
            let same = definitions.chunk_by(|a, b| a.0 == b.0);
            let same = same.filter(|same| matches!(taken, Taken::Last) && same.len() > 1);
            same.filter_map(|same| Some((same.last()?.1, same.first()?.1)))
        };
        let mut firsts = Vec::new();
        let room = firsts.try_reserve_exact(others().count());
        room.map_err(|_| Refusal::OutOfMemory)?;
        firsts.extend(others());
        firsts.sort_unstable();
        Ok([all, firsts])
    }
}
