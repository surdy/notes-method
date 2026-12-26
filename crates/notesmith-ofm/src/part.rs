//! The part of a note that an embed shows: below a heading, or a block with an id.
//!
//! By the captures in `links/embed-sections` and `links/embed-blocks`. All of them are as if Obsidian took the text of the part,
//! and made a page of that alone: a table is by itself there, and the second item of a list is the first of a list that
//! starts with 2. So that is what [`Part::parse`] does.

use crate::container::white_space;
use crate::metadata::{self, Named};
use crate::source::{Piece, Steps, offset};
use crate::wikilink;
use crate::{Budget, Document, Kind, NodeId, Refusal};
use std::ops::Range;

/// Where a part is in its note, and what the lines after its first one have before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Part {
    span: Range<usize>,
    /// How many quotes it is in.
    quotes: usize,
    /// How far in an item is.
    columns: usize,
}

impl Part {
    /// `name` is what a link says after the first `#`. None if there is no such part, or if the name is empty. Obsidian shows all of
    /// the note then.
    pub(crate) fn find(note: &Document, name: &str) -> Result<Option<Self>, Refusal> {
        // Behind a heading, `^a` is the name of another one.
        match name.strip_prefix('^') {
            Some(id) => block(note, id),
            None => section(note, name),
        }
    }

    /// Reads only this. It cannot see what the rest of the note defines, which is a guess.
    pub(crate) fn parse<'s>(
        &self,
        note: &'s str,
        budget: Budget,
        steps: &mut Steps,
    ) -> Result<Document<'s>, Refusal> {
        let source = note.get(self.span.clone()).unwrap_or_default();
        crate::parse_part(source, budget, steps, |lines| self.leave(source, lines))
    }

    /// Moves the start of each line but the first behind what belongs to the quotes and the items around the part.
    fn leave(&self, source: &str, lines: &mut [Piece]) {
        if self.quotes == 0 && self.columns == 0 {
            return;
        }
        for line in lines.iter_mut().skip(1) {
            let (text, _) = behind_quotes(line.text(source), self.quotes);
            let (blank, _) = white_space(text, self.columns);
            line.start = line.text_end - offset(text.len() - blank);
        }
    }
}

/// What is left of a line without its first marks of quotes, and how many of these it has not.
fn behind_quotes(line: &str, quotes: usize) -> (&str, usize) {
    let mut text = line;
    for left in (1..=quotes).rev() {
        let Some(after) = text.trim_start_matches([' ', '\t']).strip_prefix('>') else {
            return (text, left);
        };
        text = after.strip_prefix(' ').unwrap_or(after);
    }
    (text, 0)
}

/// From a heading to the next one that is not below it. Only headings that are in no quote and no list count, by `embed-sections/in-quote`
/// and `in-list`.
///
/// Each name is looked for behind the one before, by `deepest`. It need not be below it, by `nested-wrong-parent`. That it is not looked
/// for before it, too, is a guess. Of those with the same name the first counts, by `two-with-one-name`.
fn section(note: &Document, names: &str) -> Result<Option<Part>, Refusal> {
    let mut names = names
        .split('#')
        .filter(|name| words(name).next().is_some())
        .peekable();
    if names.peek().is_none() {
        return Ok(None);
    }
    let headings = note.children(note.root());
    let mut headings = headings.filter_map(|id| match note.kind(id) {
        Kind::Heading(level) => Some((id, level)),
        _ => None,
    });
    while let Some((id, level)) = headings.next() {
        let heading = wikilink::normal(note.content(id))?;
        let found = names.next_if(|name| words(name).eq(words(&heading)));
        if found.is_none() || names.peek().is_some() {
            continue;
        }
        let next = headings.find(|(_, next)| *next <= level);
        let end = next.map_or(note.span(note.root()).end, |(id, _)| note.span(id).start);
        return Ok(Some(Part {
            span: note.span(id).start..end,
            ..Part::default()
        }));
    }
    Ok(None)
}

/// The letters by which two headings are compared, in lower case and with one space between two words. Punctuation is no part of a word.
/// Of `:`, `?`, `*`, `[`, `]`, `#` and the backtick that is captured, of the others it is a guess.
fn words(heading: &str) -> impl Iterator<Item = char> + '_ {
    let is_between = |it: char| it.is_whitespace() || it.is_ascii_punctuation();
    let words = heading
        .split(is_between)
        .filter(|word| !word.is_empty())
        .enumerate();
    words.flat_map(|(index, word)| {
        let space = (index > 0).then_some(' ');
        space
            .into_iter()
            .chain(word.chars().flat_map(char::to_lowercase))
    })
}

/// The last block with this id, by `embed-blocks/two-with-one-id`. Of an item it has what is in it too, which is a guess.
fn block(note: &Document, id: &str) -> Result<Option<Part>, Refusal> {
    let ids = metadata::block_ids(note)?;
    let mut ids = ids.iter().rev();
    let Some(found) = ids.find(|it| it.id.eq_ignore_ascii_case(id)) else {
        return Ok(None);
    };
    let source = note.source(note.root());
    let start = found.position.start.byte as usize;
    let end = found.position.end.byte as usize;
    if let Named::Section(_) = found.block {
        // An id in a footnote belongs to a section without any text, and so does the page then.
        let blank = source.get(..start).unwrap_or_default();
        // That of code belongs to it.
        let start = blank.trim_end_matches([' ', '\t']).len();
        return Ok(Some(Part {
            span: start.min(end)..end,
            ..Part::default()
        }));
    }
    let is_it = |id: &NodeId| note.kind(*id) == Kind::Item && note.span(*id).start == start;
    let Some(item) = note.walk().find(is_it) else {
        return Ok(None);
    };
    let above = std::iter::successors(note.parent(item), |id| note.parent(*id));
    let is_quote = |id: &NodeId| matches!(note.kind(*id), Kind::Quote | Kind::Callout(_));
    let quotes = above.filter(is_quote).count();
    let before = source.get(..start).unwrap_or_default();
    let line = before.rsplit(['\n', '\r']).next().unwrap_or_default();
    let (before, quotes_missing) = behind_quotes(line, quotes);
    Ok(Some(Part {
        span: note.span(item),
        quotes: quotes - quotes_missing,
        columns: columns(before),
    }))
}

fn columns(text: &str) -> usize {
    text.chars().fold(0, |column, it| match it {
        '\t' => (column / 4 + 1) * 4,
        _ => column + 1,
    })
}
