//! The small tree that every candidate is translated to, so that one writer can render all.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    /// In bytes of the file, if the candidate says where the node is.
    pub span: Option<Range<usize>>,
    pub children: Vec<Node>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Document,
    Frontmatter(String),
    Paragraph,
    Heading(u8),
    Quote,
    /// What it starts at, if it has numbers.
    List {
        start: Option<u64>,
        loose: bool,
    },
    Item {
        task: Option<char>,
    },
    CodeBlock {
        info: String,
        text: String,
    },
    HtmlBlock(String),
    Rule,
    Table(Vec<Align>),
    Row,
    Cell,
    /// Of a link or a footnote. Not rendered.
    Definition,
    Text(String),
    Emphasis,
    Strong,
    Strike,
    Highlight,
    Code(String),
    SoftBreak,
    HardBreak,
    Link(Target),
    Image(Target),
    Wiki {
        target: String,
        embed: bool,
    },
    Html(String),
    Math {
        source: String,
        display: bool,
    },
    FootnoteRef(String),
    Comment,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub url: String,
    pub title: String,
    /// `[a][b]`, `[a][]` or `[a]`, which Obsidian marks up in another way.
    pub reference: bool,
}

impl Node {
    pub fn new(kind: Kind, span: Option<Range<usize>>) -> Self {
        Self {
            kind,
            span,
            children: Vec::new(),
        }
    }

    pub fn with(mut self, children: Vec<Node>) -> Self {
        self.children = children;
        self
    }

    pub fn is_block(&self) -> bool {
        matches!(
            self.kind,
            Kind::Document
                | Kind::Frontmatter(_)
                | Kind::Paragraph
                | Kind::Heading(_)
                | Kind::Quote
                | Kind::List { .. }
                | Kind::Item { .. }
                | Kind::CodeBlock { .. }
                | Kind::HtmlBlock(_)
                | Kind::Rule
                | Kind::Table(_)
                | Kind::Row
                | Kind::Cell
                | Kind::Definition
        )
    }
}

/// Texts that follow each other are one, however the candidate cut them.
pub fn merge_texts(nodes: Vec<Node>) -> Vec<Node> {
    let mut merged: Vec<Node> = Vec::new();
    for mut node in nodes {
        node.children = merge_texts(node.children);
        if let (Some(last), Kind::Text(text)) = (merged.last_mut(), &node.kind)
            && let Kind::Text(before) = &mut last.kind
        {
            before.push_str(text);
            last.span = match (&last.span, &node.span) {
                (Some(a), Some(b)) => Some(a.start..b.end),
                _ => None,
            };
            continue;
        }
        merged.push(node);
    }
    merged
}
