//! Reads a note as Obsidian does, into a tree in which everything has its place in the file.
//!
//! It has line endings, byte order marks, frontmatter with its properties, paragraphs, headings, lines across
//! the page, code, quotes, callouts, lists, tasks, tables, emphasis, strikethrough, escapes, entities, wikilinks, tags, block ids, links,
//! images, embeds, references with their definitions, HTML and addresses, in `<…>` or without. All other syntax is still text. On a
//! page, only the HTML stays that can do no harm there. The reading view and tasks go by it. Its rules are in `docs/adr/0027-own-parser-from-remark-parse-8.md`, its design in
//! `plans/ofm-parser-design.md`.
//!
//! ```
//! use notesmith_ofm::{Kind, parse};
//!
//! let note = parse("one\r\ntwo\n\nthree")?;
//! let blocks: Vec<_> = note.children(note.root()).map(|id| note.source(id)).collect();
//! assert_eq!(blocks, ["one\r\ntwo", "three"]);
//! assert_eq!(note.kind(note.root()), Kind::Document);
//! # Ok::<(), notesmith_ofm::Refusal>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::string_slice,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::unwrap_used
    )
)]

mod address;
mod bare;
mod block;
mod callout;
mod case;
mod chars;
mod clean;
mod container;
mod declarations;
mod definition;
mod entities;
mod entity;
mod footnote;
pub mod html;
mod inline;
mod link;
mod marks;
mod maths;
pub mod metadata;
mod moved;
mod open;
mod part;
mod places;
pub mod properties;
mod raw_html;
mod resolver;
mod source;
mod style;
mod table;
mod tag;
mod tree;
mod wikilink;
mod yaml;

pub use places::{LinkPlace, link_places};
pub use resolver::{Files, NoFiles, Resolver, is_seen as is_seen_file, normal as normal_path};
pub use tree::{
    Alignment, Colour, DEEPEST_BLOCK, DEEPEST_INLINE, Document, Fold, Kind, NodeId, Refusal,
};

use inline::Inlines;
use source::{Steps, offset};
use std::ops::Range;
use tree::Builder;

/// The licences of what this crate is based on. Whatever ships the crate has to show them.
pub const THIRD_PARTY: &str = include_str!("../THIRD-PARTY.md");

/// What bounds the memory. The size of a note does not, because the largest ones are drawings
/// and pictures in a few very long lines, which have links and tags like any other.
#[derive(Clone, Copy, Debug)]
struct Budget {
    bytes: usize,
    lines: usize,
    nodes: usize,
    /// Runs of a marker in one block, which are listed to look ahead.
    markers: usize,
    /// Bytes to look at, for each byte of the note and in any note. This bounds the time, and not the
    /// memory: each level of blocks in one another looks at all of its lines.
    steps_per_byte: u64,
    steps: u64,
}

const BUDGET: Budget = Budget {
    // Offsets are `u32`.
    bytes: u32::MAX as usize - 1,
    lines: 1 << 22,
    nodes: 1 << 22,
    markers: 1 << 22,
    // The most that was found without lists or quotes in one another is 55, for blank lines in an item, and
    // real notes take up to 38. A note of 1 MiB that takes all of it is refused after about a third of a
    // second. The second part is for notes that are deep, but not long.
    steps_per_byte: 128,
    steps: 1 << 24,
};

/// Every text has a tree. Only a note that would take too much memory is refused, and nothing is
/// known about what is in it: it must not be taken for one without links, tags or properties.
pub fn parse(source: &str) -> Result<Document<'_>, Refusal> {
    parse_within(source, BUDGET, &mut Steps::default())
}

/// Also says how many bytes were looked at, for tests that the time grows linearly.
#[doc(hidden)]
pub fn parse_counting(source: &str) -> Result<(Document<'_>, u64), Refusal> {
    let mut steps = Steps::default();
    let note = parse_within(source, BUDGET, &mut steps)?;
    Ok((note, steps.count()))
}

/// How many bytes would be looked at without a limit on that, which hides how the time grows. For tests.
#[doc(hidden)]
pub fn count_all(source: &str) -> Result<u64, Refusal> {
    let budget = Budget {
        steps: u64::MAX,
        steps_per_byte: 0,
        ..BUDGET
    };
    let mut steps = Steps::default();
    parse_within(source, budget, &mut steps)?;
    Ok(steps.count())
}

/// Where the frontmatter of a note is, for whoever needs no more than that. It is the same as in the tree, but nothing behind it is
/// read, so this has an answer for a note that [`parse`] refuses, unless it is too long for any answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fences {
    /// The lines in between, without the line ending of the last one, as in [`metadata::Frontmatter::yaml`].
    pub yaml: Range<usize>,
    /// Where the line after the last fence starts, or the end of the note.
    pub body: usize,
}

/// See [`Fences`].
pub fn frontmatter(source: &str) -> Option<Fences> {
    if source.len() > BUDGET.bytes {
        return None;
    }
    let mut lines = source::pieces_from(source, source::byte_order_marks(source));
    let first = lines
        .next()
        .filter(|it| block::is_first_fence(source, it))?;
    let start = first.end as usize;
    let mut end = start;
    for line in lines {
        if block::is_last_fence(source, &line) {
            return Some(Fences {
                yaml: start..end,
                body: line.end as usize,
            });
        }
        end = line.text_end as usize;
    }
    None
}

fn parse_within<'s>(
    source: &'s str,
    budget: Budget,
    steps: &mut Steps,
) -> Result<Document<'s>, Refusal> {
    if source.len() > budget.bytes {
        return Err(Refusal::TooManyBytes);
    }
    let start = source::byte_order_marks(source);
    let mut pieces = source::pieces(source, start, budget.lines, steps)?;
    let mut tree = Builder::new(offset(source.len()), budget.nodes);
    let body = block::frontmatter(source, &mut pieces, &mut tree, steps);
    parse_blocks(source, body, tree, budget, steps)
}

/// A part of a note, which has no frontmatter. `leave` takes off its lines what does not belong to it.
fn parse_part<'s>(
    source: &'s str,
    budget: Budget,
    steps: &mut Steps,
    leave: impl FnOnce(&mut [source::Piece]),
) -> Result<Document<'s>, Refusal> {
    let mut pieces = source::pieces(source, 0, budget.lines, steps)?;
    leave(&mut pieces);
    let tree = Builder::new(offset(source.len()), budget.nodes);
    parse_blocks(source, &mut pieces, tree, budget, steps)
}

fn parse_blocks<'s>(
    source: &'s str,
    body: &mut [source::Piece],
    mut tree: Builder,
    budget: Budget,
    steps: &mut Steps,
) -> Result<Document<'s>, Refusal> {
    let mut inlines = Inlines::new(budget.markers);
    steps.allow(budget.steps + budget.steps_per_byte * source.len() as u64);
    block::blocks(source, body, &mut inlines, &mut tree, steps);
    Ok(Document::new(source, tree.finish()?))
}

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Budget = Budget {
        bytes: 40,
        lines: 6,
        nodes: 9,
        markers: 3,
        steps_per_byte: 30,
        steps: 400,
    };

    #[test]
    fn a_note_beyond_the_budget_is_refused() {
        let refusal = |source: &str| parse_within(source, SMALL, &mut Steps::default()).err();
        assert_eq!(refusal(&"a".repeat(40)), None);
        assert_eq!(refusal(&"a".repeat(41)), Some(Refusal::TooManyBytes));
        assert_eq!(refusal(&"\n".repeat(6)), None);
        assert_eq!(refusal(&"\n".repeat(7)), Some(Refusal::TooManyLines));
        // The document, a paragraph and seven escapes.
        assert_eq!(refusal(&"\\*".repeat(7)), None);
        assert_eq!(refusal(&"\\*".repeat(8)), Some(Refusal::TooManyNodes));
        // A text goes across lines.
        assert_eq!(refusal("a\nb\nc\nd\ne\nf"), None);
        // For each block.
        assert_eq!(refusal("`a ``b `c\n\n`a `b"), None);
        assert_eq!(refusal("`a ``b `c\n`"), Some(Refusal::TooManyMarkers));
        // Brackets too, which have a list of their own.
        assert_eq!(refusal("[ [ [\n\n["), None);
        assert_eq!(refusal("[ [ [\n["), Some(Refusal::TooManyMarkers));
        // Also for a footnote, which reads them before the text behind it.
        assert_eq!(refusal("^[a]<b c='[['>"), None);
        assert_eq!(refusal("^[a]<b c='[[['>"), Some(Refusal::TooManyMarkers));
    }

    /// Lines without a marker below many quotes cost the most.
    #[test]
    fn a_note_that_takes_too_much_time_is_refused() {
        let budget = Budget {
            lines: 999,
            bytes: 9999,
            nodes: 999,
            ..SMALL
        };
        let refusal = |levels, lines| {
            let source = format!("{} a\n{}", ">".repeat(levels), "b\n".repeat(lines));
            let mut steps = Steps::default();
            let refusal = parse_within(&source, budget, &mut steps).err();
            (refusal, steps.count() / source.len() as u64)
        };
        assert_eq!(refusal(3, 300), (None, 9));
        assert_eq!(refusal(20, 5).0, None);
        // It stops soon after its budget.
        assert_eq!(refusal(40, 300), (Some(Refusal::TooMuchWork), 30));
    }

    /// A paragraph asks for the budget at each of its lines, before its inlines are read.
    #[test]
    fn a_paragraph_stops_with_the_budget() {
        let source = "a\n".repeat(1 << 12);
        for eighths in 17..=47 {
            let most = source.len() as u64 * eighths / 8;
            let budget = Budget {
                steps_per_byte: 0,
                steps: most,
                ..BUDGET
            };
            let mut steps = Steps::default();
            let refusal = parse_within(&source, budget, &mut steps).err();
            assert_eq!(refusal, Some(Refusal::TooMuchWork));
            let more = steps.count() - most;
            assert!(more <= 100, "{more} more after {eighths} eighths");
        }
    }

    /// Wherever the budget ends, also within a paragraph that is all of the note, the work ends after a few
    /// more looks at the note, for which the ends of what is open are found once. So a text that takes too long by
    /// a mistake is refused in time, whatever the mistake is.
    #[test]
    fn the_budget_holds_within_blocks() {
        let bytes = 1 << 14;
        for (name, source) in [common::all(bytes), common::deep(bytes)].concat() {
            let work = |most| {
                let budget = Budget {
                    steps_per_byte: 0,
                    steps: most,
                    ..BUDGET
                };
                let mut steps = Steps::default();
                let refusal = parse_within(&source, budget, &mut steps).err();
                (refusal, steps.count())
            };
            let (refusal, all) = work(u64::MAX);
            assert_eq!(refusal, None);
            for most in [1, all / 4, all / 2, all * 3 / 4, all - 1] {
                let (refusal, count) = work(most);
                assert_eq!(
                    refusal,
                    Some(Refusal::TooMuchWork),
                    "{name}: {most} of {all}"
                );
                let more = (count - most) as f64 / source.len() as f64;
                assert!(
                    more <= 6.0,
                    "{name}: {more} more for each byte after {most} of {all}"
                );
            }
            assert_eq!(work(all).0, None);
        }
    }
}
