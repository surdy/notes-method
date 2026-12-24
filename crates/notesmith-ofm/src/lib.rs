//! Reads a note as Obsidian does, into a tree in which everything has its place in the file.
//!
//! It has line endings, byte order marks, where frontmatter ends, paragraphs, headings, lines across
//! the page, code, escapes and wikilinks. All other syntax is still text. Only `notesmith-parity`
//! uses the crate yet. Its rules are in `docs/adr/0027-own-parser-from-remark-parse-8.md`, its design in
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

mod block;
mod chars;
pub mod html;
mod inline;
pub mod metadata;
mod resolver;
mod source;
mod tree;
mod wikilink;

pub use resolver::{Files, NoFiles, Resolver};
pub use tree::{DEEPEST_BLOCK, DEEPEST_INLINE, Document, Kind, NodeId, Refusal};

use inline::Inlines;
use source::{Lines, Steps, offset};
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
}

const BUDGET: Budget = Budget {
    // Offsets are `u32`.
    bytes: u32::MAX as usize - 1,
    lines: 1 << 22,
    nodes: 1 << 22,
    markers: 1 << 22,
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

fn parse_within<'s>(
    source: &'s str,
    budget: Budget,
    steps: &mut Steps,
) -> Result<Document<'s>, Refusal> {
    if source.len() > budget.bytes {
        return Err(Refusal::TooManyBytes);
    }
    let start = source::byte_order_marks(source);
    let pieces = source::pieces(source, start, budget.lines, steps)?;
    let mut tree = Builder::new(offset(source.len()), budget.nodes);
    let body = block::frontmatter(source, &pieces, &mut tree, steps);
    let mut inlines = Inlines::new(budget.markers);
    block::blocks(
        source,
        Lines::new(body, true),
        &mut inlines,
        &mut tree,
        steps,
    );
    Ok(Document::new(source, tree.finish()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Budget = Budget {
        bytes: 40,
        lines: 6,
        nodes: 9,
        markers: 3,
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
    }
}
