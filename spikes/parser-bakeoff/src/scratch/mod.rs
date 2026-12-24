//! What writing the parser from scratch could look like: a prototype to measure the size of the
//! work, written from the captures. It covers CommonMark and GFM, and highlights, wikilinks,
//! inline math and comments to see what a construct of Obsidian's own costs.

mod blocks;
mod inlines;

use crate::adapters::Candidate;
use crate::tree::{Kind, Node, merge_texts};
use std::collections::HashMap;
use std::ops::Range;

pub const CANDIDATE: Candidate = Candidate {
    name: "scratch",
    parse,
    own_html: None,
    only_parse: Some(|text| {
        parse(text);
    }),
};

/// The text inside a container, without the markers of the container, and where in the file
/// each piece of it is from.
struct Content {
    text: String,
    /// Offsets in `text` and in the file where the two stop running side by side.
    map: Vec<(usize, usize)>,
}

impl Content {
    fn new() -> Self {
        Self {
            text: String::new(),
            map: Vec::new(),
        }
    }

    fn push(&mut self, text: &str, at: usize) {
        self.map.push((self.text.len(), at));
        self.text.push_str(text);
    }

    fn in_file(&self, at: usize) -> usize {
        let index = self
            .map
            .partition_point(|(own, _)| *own <= at)
            .saturating_sub(1);
        self.map
            .get(index)
            .map_or(0, |(own, file)| file + (at - own))
    }

    /// The end is that of the last byte, so that it does not slip into the next piece.
    fn span(&self, range: Range<usize>) -> Range<usize> {
        let start = self.in_file(range.start);
        start..if range.is_empty() {
            start
        } else {
            self.in_file(range.end - 1) + 1
        }
    }
}

/// Label to address and title. The first definition counts.
type Definitions = HashMap<String, (String, String)>;

fn parse(text: &str) -> Node {
    let mark = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut content = Content::new();
    let mut at = mark;
    for line in text[mark..].split_inclusive('\n') {
        match line.strip_suffix("\r\n") {
            Some(line) => {
                content.push(line, at);
                content.push("\n", at + line.len() + 1);
            }
            None => content.push(line, at),
        }
        at += line.len();
    }
    let mut document = Node::new(Kind::Document, Some(0..text.len()));
    let mut blocks = blocks::Blocks::default();
    let body = blocks.frontmatter(&content, &mut document.children);
    document.children.extend(blocks.parse(&content, body));
    // A definition counts everywhere, so inline syntax has to wait until all are known.
    let mut leaves = blocks.leaves.into_iter();
    fill(&mut document, &mut leaves, &blocks.definitions);
    document
}

/// `leaves` has the text of each paragraph, heading and cell, in document order.
fn fill(node: &mut Node, leaves: &mut impl Iterator<Item = Content>, definitions: &Definitions) {
    if matches!(node.kind, Kind::Paragraph | Kind::Heading(_) | Kind::Cell) {
        if let Some(content) = leaves.next() {
            let inlines = inlines::Inlines::new(&content, definitions);
            node.children = merge_texts(inlines.parse(0..content.text.len(), false));
        }
        return;
    }
    for child in &mut node.children {
        fill(child, leaves, definitions);
    }
}

/// As labels are compared.
fn normalize(label: &str) -> String {
    let words: Vec<_> = label.split_whitespace().collect();
    words.join(" ").to_lowercase().to_uppercase()
}
