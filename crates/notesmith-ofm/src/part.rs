//! The part of a note that an embed shows: below a heading, or a block with an id.
//!
//! By the captures in `links/embed-sections` and `links/embed-blocks`. All of them are as if Obsidian took the text of the part,
//! and made a page of that alone: a table is by itself there, and the second item of a list is the first of a list that
//! starts with 2. So that is what [`Part::parse`] does.

use crate::container::white_space;
use crate::metadata::{self, BlockId, Named};
use crate::source::{Piece, Steps, offset};
use crate::wikilink;
use crate::{Budget, Document, Kind, NodeId, Refusal};
use std::ops::Range;

/// Where a part is in its note, and what the lines after its first one have before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Part {
    span: Range<usize>,
    /// How far in the line of an item is.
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

    /// Moves the start of each line but the first behind what belongs to the items around the part.
    fn leave(&self, source: &str, lines: &mut [Piece]) {
        if self.columns == 0 {
            return;
        }
        for line in lines.iter_mut().skip(1) {
            let text = line.text(source);
            let (blank, _) = white_space(text, self.columns);
            line.start = line.text_end - offset(text.len() - blank);
        }
    }
}

/// From a heading to the next one that is not below it. Only headings that are in no quote and no list count, by `embed-sections/in-quote`
/// and `in-list`.
///
/// Each name is looked for behind the one before, by `deepest`, and at a deeper level, by trial captures. It need not be below it, by
/// `nested-wrong-parent`. Of those with the same name the first counts, by `two-with-one-name`.
fn section(note: &Document, names: &str) -> Result<Option<Part>, Refusal> {
    Ok(heading(note, names)?.map(|(_, span)| Part {
        span,
        ..Part::default()
    }))
}

/// And the heading itself.
fn heading(note: &Document, names: &str) -> Result<Option<(NodeId, Range<usize>)>, Refusal> {
    let mut names = names.split('#');
    let Some(mut name) = next_name(&mut names)? else {
        return Ok(None);
    };
    let headings = note.children(note.root());
    let mut headings = headings.filter_map(|id| match note.kind(id) {
        Kind::Heading(level) => Some((id, level)),
        _ => None,
    });
    let mut above = 0;
    while let Some((id, level)) = headings.next() {
        if level <= above {
            continue;
        }
        let heading = wikilink::normal(note.content(id))?;
        if !name.chars().eq(words(&heading)) {
            continue;
        }
        above = level;
        if let Some(next) = next_name(&mut names)? {
            name = next;
            continue;
        }
        let next = headings.find(|(_, next)| *next <= level);
        let end = next.map_or(note.span(note.root()).end, |(id, _)| note.span(id).start);
        return Ok(Some((id, note.span(id).start..end)));
    }
    Ok(None)
}

/// The [`words`] of the next one that has any. In a text of their own, because each heading is compared with them, and they can be long.
fn next_name<'a>(names: &mut impl Iterator<Item = &'a str>) -> Result<Option<String>, Refusal> {
    for name in names {
        let mut all = String::new();
        for letter in words(name) {
            wikilink::push(&mut all, letter.encode_utf8(&mut [0; 4]))?;
        }
        if !all.is_empty() {
            return Ok(Some(all));
        }
    }
    Ok(None)
}

/// The letters by which two headings are compared, in lower case and with one space between two words. Punctuation is no part of a word.
/// Of `:`, `?`, `*`, `[`, `]`, `#`, `&` and the backtick that is captured, and of `-`, `'`, `_` and signs like `«` and `–` that they
/// are a part. Of the others it is a guess.
fn words(heading: &str) -> impl Iterator<Item = char> + '_ {
    let is_between = |it: char| {
        it.is_whitespace() || (it.is_ascii_punctuation() && !matches!(it, '-' | '\'' | '_'))
    };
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

/// The first item with this id, wherever blocks with it are, by captures that are not in the corpus yet, and else the last block, by
/// `embed-blocks/two-with-one-id`. Of an item it has what is in it too.
fn block(note: &Document, id: &str) -> Result<Option<Part>, Refusal> {
    let Some(found) = named(note, id)? else {
        return Ok(None);
    };
    let source = note.source(note.root());
    let start = found.position.start.byte as usize;
    let end = found.position.end.byte as usize;
    if let Named::Section(_) = found.block {
        // An id in a footnote belongs to a section without any text, and so does the page then.
        return Ok(Some(Part {
            span: start.min(end)..end,
            ..Part::default()
        }));
    }
    let Some(item) = item_at(note, start) else {
        return Ok(None);
    };
    // All of its first line is shown, also the quotes and the items that start there, by captures that are not in the corpus yet.
    let before = source.get(..start).unwrap_or_default();
    let line = before.rsplit(['\n', '\r']).next().unwrap_or_default();
    let blank = line.len() - line.trim_start_matches([' ', '\t']).len();
    Ok(Some(Part {
        span: start - line.len() + blank..note.span(item).end,
        columns: columns(line.get(..blank).unwrap_or_default()),
    }))
}

/// The block or item with this id.
fn named<'s>(note: &Document<'s>, id: &str) -> Result<Option<BlockId<'s>>, Refusal> {
    let mut ids = metadata::block_ids(note)?;
    ids.retain(|it| it.id.eq_ignore_ascii_case(id));
    let items = ids
        .iter()
        .filter(|it| matches!(it.block, Named::Item(_)))
        .min_by_key(|it| it.id.as_ptr());
    Ok(items
        .or_else(|| ids.iter().max_by_key(|it| it.id.as_ptr()))
        .copied())
}

fn item_at(note: &Document, start: usize) -> Option<NodeId> {
    let is_it = |id: &NodeId| note.kind(*id) == Kind::Item && note.span(*id).start == start;
    note.walk().find(is_it)
}

/// The heading, block or item that [`Part::find`] finds, for a page that is to be seen from there on. None for a block that is
/// in a footnote.
pub(crate) fn place(note: &Document, name: &str) -> Result<Option<NodeId>, Refusal> {
    let Some(id) = name.strip_prefix('^') else {
        return Ok(heading(note, name)?.map(|(id, _)| id));
    };
    let Some(found) = named(note, id)? else {
        return Ok(None);
    };
    let start = found.position.start.byte as usize;
    Ok(match found.block {
        Named::Item(_) => item_at(note, start),
        Named::Section(_) => note
            .children(note.root())
            .find(|it| note.span(*it).contains(&start)),
    })
}

fn columns(text: &str) -> usize {
    text.chars().fold(0, |column, it| match it {
        '\t' => (column / 4 + 1) * 4,
        _ => column + 1,
    })
}
