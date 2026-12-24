//! Reads a note as Obsidian does, into a tree in which everything has its place in the file.
//!
//! It has line endings, byte order marks, where frontmatter ends, paragraphs, code and escapes. All
//! other syntax is still text. Nothing uses the crate yet. Its rules are in
//! `docs/adr/0027-own-parser-from-remark-parse-8.md`, its design in `plans/ofm-parser-design.md`.
//!
//! ```
//! use notesmith_ofm::{Kind, parse};
//!
//! let note = parse("one\r\ntwo\n\nthree");
//! let blocks: Vec<_> = note.children(note.root()).map(|id| note.source(id)).collect();
//! assert_eq!(blocks, ["one\r\ntwo", "three"]);
//! assert_eq!(note.kind(note.root()), Kind::Document);
//! ```

#![forbid(unsafe_code)]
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
mod inline;
mod source;
mod tree;

pub use tree::{DEEPEST_BLOCK, DEEPEST_INLINE, Document, Kind, NodeId, Refusal};

use inline::Inlines;
use source::{Steps, offset};
use tree::{Builder, Nodes};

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

/// Every text has a tree, so this cannot fail. But a note can be [refused](Document::refusal), and
/// then the tree says nothing about what is in it.
pub fn parse(source: &str) -> Document<'_> {
    parse_within(source, BUDGET).0
}

/// Also says how many bytes were looked at, for tests that the time grows linearly.
#[doc(hidden)]
pub fn parse_counting(source: &str) -> (Document<'_>, u64) {
    let (note, steps) = parse_within(source, BUDGET);
    (note, steps.count())
}

fn parse_within(source: &str, budget: Budget) -> (Document<'_>, Steps) {
    let mut steps = Steps::default();
    let note = match nodes(source, budget, &mut steps) {
        Ok(nodes) => Document::new(source, nodes),
        Err(refusal) => Document::refused(source, refusal),
    };
    (note, steps)
}

fn nodes(source: &str, budget: Budget, steps: &mut Steps) -> Result<Nodes, Refusal> {
    if source.len() > budget.bytes {
        return Err(Refusal::TooManyBytes);
    }
    let start = source::byte_order_marks(source);
    let pieces = source::pieces(source, start, budget.lines, steps).ok_or(Refusal::TooManyLines)?;
    let mut tree = Builder::new(offset(source.len()), budget.nodes);
    let body = block::frontmatter(source, &pieces, &mut tree, steps);
    let mut inlines = Inlines::new(budget.markers);
    block::blocks(source, body, &mut inlines, &mut tree, steps);
    tree.finish()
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
    fn a_note_beyond_the_budget_is_refused_and_says_so() {
        let refusal = |source: &str| parse_within(source, SMALL).0.refusal();
        assert_eq!(refusal(&"a".repeat(40)), None);
        assert_eq!(refusal(&"a".repeat(41)), Some(Refusal::TooManyBytes));
        assert_eq!(refusal(&"\n".repeat(6)), None);
        assert_eq!(refusal(&"\n".repeat(7)), Some(Refusal::TooManyLines));
        // The document, a paragraph, four texts and the three line endings between them.
        assert_eq!(refusal("a\nb\nc\nd"), None);
        assert_eq!(refusal("a\nb\nc\nd\n\ne"), Some(Refusal::TooManyNodes));
        // For each block.
        assert_eq!(refusal("`a ``b `c\n\n`a `b"), None);
        assert_eq!(refusal("`a ``b `c\n`"), Some(Refusal::TooManyMarkers));
    }

    #[test]
    fn nothing_of_a_refused_note_is_left() {
        let source = "---\na: 1\n---\nb\nc\nd\ne";
        let note = parse_within(source, Budget { nodes: 7, ..BUDGET }).0;
        let nodes: Vec<_> = note
            .walk()
            .map(|id| (note.kind(id), note.span(id)))
            .collect();
        assert_eq!(nodes, [(Kind::NotParsed, 0..source.len())]);
    }
}
