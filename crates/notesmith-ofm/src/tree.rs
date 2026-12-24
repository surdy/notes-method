//! The tree. Its nodes are in one vector, so neither walking nor dropping it recurses.

use std::num::NonZeroU32;
use std::ops::Range;

/// How many blocks can be inside of each other, without the document and the innermost block.
pub const DEEPEST_BLOCK: usize = 100;

/// How many inlines can be inside of each other in a block, without the innermost one.
pub const DEEPEST_INLINE: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    Document,
    /// From the first fence to the last. Its child, if there is a line in between, is [`Kind::Yaml`].
    Frontmatter,
    /// The lines between the fences, without the last line ending.
    Yaml,
    Paragraph,
    /// Its children are its lines, without their indentation, and their endings.
    IndentedCode,
    /// Also has a [`Kind::Info`], if there is something after the first fence.
    FencedCode,
    /// The language of code and whatever is after it, with texts and escapes.
    Info,
    /// Code in a line. Its children are its content, without a space or a line ending that is only
    /// there to keep the backticks apart from it.
    CodeSpan,
    /// A backslash and a character, which stands for itself.
    Escape,
    /// A line ending with the backslash before it.
    HardBreak,
    /// Stands in the file exactly as it is, and never goes across a line ending.
    Text,
    /// In a paragraph or in code.
    LineEnding,
    /// The only node of a note with a [`Refusal`], in place of [`Kind::Document`].
    NotParsed,
}

/// Why a note was not parsed. It then has to be reported as such, and never as a note that has no
/// links, tags or properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// It is too long for its offsets, at 4 GiB.
    TooManyBytes,
    TooManyLines,
    TooManyNodes,
    /// In a single block.
    TooManyMarkers,
}

/// Belongs to the document that gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(u32);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Node {
    kind: Kind,
    start: u32,
    end: u32,
    /// That of the document is the document, at 0. No other link can point there.
    parent: u32,
    first_child: Option<NonZeroU32>,
    next: Option<NonZeroU32>,
}

// The memory that a note takes depends on it.
const _: () = assert!(size_of::<Node>() <= 24);

impl Kind {
    fn is_inline(self) -> bool {
        matches!(self, Self::CodeSpan | Self::Info)
    }
}

impl Node {
    fn root(kind: Kind, end: u32) -> Self {
        Self {
            kind,
            start: 0,
            end,
            parent: 0,
            first_child: None,
            next: None,
        }
    }
}

/// In parts of a fixed size. So it grows without a copy, which would take twice the memory while
/// it is made.
#[derive(Clone, Debug, Default)]
pub(crate) struct Nodes {
    parts: Vec<Vec<Node>>,
    count: usize,
}

impl Nodes {
    /// 96 KiB.
    const PART: usize = 1 << 12;

    fn get(&self, id: u32) -> Option<&Node> {
        let id = id as usize;
        self.parts.get(id / Self::PART)?.get(id % Self::PART)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut Node> {
        let id = id as usize;
        self.parts
            .get_mut(id / Self::PART)?
            .get_mut(id % Self::PART)
    }

    fn push(&mut self, node: Node) {
        self.count += 1;
        match self.parts.last_mut() {
            Some(part) if part.len() < Self::PART => part.push(node),
            // Only the first one grows, because most notes are small.
            Some(_) => {
                let mut part = Vec::with_capacity(Self::PART);
                part.push(node);
                self.parts.push(part);
            }
            None => self.parts.push(vec![node]),
        }
    }
}

/// A parsed note, together with its text.
#[derive(Clone, Debug)]
pub struct Document<'s> {
    source: &'s str,
    nodes: Nodes,
    refusal: Option<Refusal>,
}

impl<'s> Document<'s> {
    pub(crate) fn new(source: &'s str, nodes: Nodes) -> Self {
        Self {
            source,
            nodes,
            refusal: None,
        }
    }

    pub(crate) fn refused(source: &'s str, refusal: Refusal) -> Self {
        let mut nodes = Nodes::default();
        nodes.push(Node::root(Kind::NotParsed, 0));
        Self {
            source,
            nodes,
            refusal: Some(refusal),
        }
    }

    /// If there is one, nothing is known about what is in the note.
    pub fn refusal(&self) -> Option<Refusal> {
        self.refusal
    }

    pub fn root(&self) -> NodeId {
        NodeId(0)
    }

    fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0)
    }

    pub fn kind(&self, id: NodeId) -> Kind {
        self.node(id).map_or(Kind::NotParsed, |node| node.kind)
    }

    /// In bytes of the text that was parsed, with byte order marks and line endings as they are.
    pub fn span(&self, id: NodeId) -> Range<usize> {
        match self.node(id) {
            Some(node) if id != self.root() => node.start as usize..node.end as usize,
            // Not from the node, as a note that was refused may have more bytes than fit there.
            _ => 0..self.source.len(),
        }
    }

    /// The text of the span.
    pub fn source(&self, id: NodeId) -> &'s str {
        self.source.get(self.span(id)).unwrap_or_default()
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let node = self.node(id).filter(|_| id != self.root())?;
        Some(NodeId(node.parent))
    }

    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        Some(NodeId(self.node(id)?.first_child?.get()))
    }

    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        Some(NodeId(self.node(id)?.next?.get()))
    }

    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.first_child(id), |id| self.next_sibling(*id))
    }

    /// All nodes, each before its children, in the order of the note.
    pub fn walk(&self) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(self.root()), |id| {
            self.first_child(*id).or_else(|| {
                std::iter::successors(Some(*id), |id| self.parent(*id))
                    .find_map(|id| self.next_sibling(id))
            })
        })
    }
}

/// Makes a tree from left to right.
#[derive(Debug)]
pub(crate) struct Builder {
    nodes: Nodes,
    most: usize,
    refusal: Option<Refusal>,
    /// From the document to the node that is being filled.
    open: Vec<Open>,
}

#[derive(Clone, Copy, Debug)]
struct Open {
    id: u32,
    is_inline: bool,
    last_child: Option<NonZeroU32>,
}

impl Builder {
    /// `most` is how many nodes it takes.
    pub(crate) fn new(end: u32, most: usize) -> Self {
        let mut nodes = Nodes::default();
        nodes.push(Node::root(Kind::Document, end));
        Self {
            nodes,
            most,
            refusal: None,
            open: vec![Open {
                id: 0,
                is_inline: false,
                last_child: None,
            }],
        }
    }

    /// The tree is of no use any more. The first reason counts.
    pub(crate) fn refuse(&mut self, refusal: Refusal) {
        self.refusal.get_or_insert(refusal);
    }

    pub(crate) fn is_refused(&self) -> bool {
        self.refusal.is_some()
    }

    /// Whether one more can be opened. Blocks and inlines count apart.
    pub(crate) fn has_room(&self, kind: Kind) -> bool {
        let inlines = self.open.iter().rev().take_while(|open| open.is_inline);
        let inlines = inlines.count();
        if kind.is_inline() {
            inlines <= DEEPEST_INLINE
        } else {
            // One more for the document.
            self.open.len() - inlines <= DEEPEST_BLOCK + 1
        }
    }

    /// Adds a node without children.
    pub(crate) fn leaf(&mut self, kind: Kind, start: u32, end: u32) {
        self.add(kind, start, end);
    }

    /// What is added from now on is inside of this node, until it is closed. If that is too deep,
    /// it adds nothing and returns false. Then it must not be closed.
    #[must_use]
    pub(crate) fn open(&mut self, kind: Kind, start: u32) -> bool {
        if !self.has_room(kind) {
            return false;
        }
        let Some(id) = self.add(kind, start, start) else {
            return false;
        };
        self.open.push(Open {
            id: id.get(),
            is_inline: kind.is_inline(),
            last_child: None,
        });
        true
    }

    pub(crate) fn close(&mut self, end: u32) {
        // The document stays open.
        if self.open.len() < 2 {
            return;
        }
        let closed = self.open.pop();
        if let Some(node) = closed.and_then(|open| self.nodes.get_mut(open.id)) {
            node.end = end;
        }
    }

    fn add(&mut self, kind: Kind, start: u32, end: u32) -> Option<NonZeroU32> {
        if self.nodes.count >= self.most {
            self.refuse(Refusal::TooManyNodes);
            return None;
        }
        let id = NonZeroU32::new(u32::try_from(self.nodes.count).ok()?)?;
        let parent = self.open.last_mut()?;
        let before = parent.last_child.replace(id);
        let parent = parent.id;
        let link = match before {
            Some(before) => &mut self.nodes.get_mut(before.get())?.next,
            None => &mut self.nodes.get_mut(parent)?.first_child,
        };
        *link = Some(id);
        self.nodes.push(Node {
            kind,
            start,
            end,
            parent,
            first_child: None,
            next: None,
        });
        Some(id)
    }

    pub(crate) fn finish(mut self) -> Result<Nodes, Refusal> {
        if let Some(refusal) = self.refusal {
            return Err(refusal);
        }
        if let Some(part) = self.nodes.parts.last_mut() {
            part.shrink_to_fit();
        }
        Ok(self.nodes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_every_node() {
        let mut tree = Builder::new(9, 99);
        assert!(tree.open(Kind::Paragraph, 1));
        tree.leaf(Kind::Text, 1, 2);
        tree.leaf(Kind::Text, 2, 4);
        tree.close(4);
        tree.leaf(Kind::Text, 5, 6);
        tree.close(7);
        let note = Document::new("123456789", tree.finish().unwrap());
        let spans: Vec<_> = note.walk().map(|id| note.span(id)).collect();
        assert_eq!(spans, [0..9, 1..4, 1..2, 2..4, 5..6]);
        let parents: Vec<_> = note.walk().map(|id| note.parent(id)).collect();
        let paragraph = note.first_child(note.root());
        let root = Some(note.root());
        assert_eq!(parents, [None, root, paragraph, paragraph, root]);
    }

    #[test]
    fn refuses_what_is_too_deep() {
        let mut tree = Builder::new(1, 999);
        let opened = (0..10_000)
            .filter(|_| tree.open(Kind::Paragraph, 0))
            .count();
        assert_eq!(opened, DEEPEST_BLOCK + 1);
        tree.leaf(Kind::Text, 0, 1);
        (0..10_000).for_each(|_| tree.close(1));
        tree.leaf(Kind::Text, 1, 1);
        let note = Document::new("a", tree.finish().unwrap());
        assert_eq!(note.walk().count(), opened + 3);
        assert_eq!(note.children(note.root()).count(), 2);
    }

    #[test]
    fn blocks_and_inlines_count_apart() {
        let mut tree = Builder::new(1, 999);
        let mut open = |kind| (0..999).filter(|_| tree.open(kind, 0)).count();
        assert_eq!(open(Kind::Paragraph), DEEPEST_BLOCK + 1);
        assert_eq!(open(Kind::CodeSpan), DEEPEST_INLINE + 1);
        tree.close(1);
        assert!(tree.has_room(Kind::CodeSpan));
    }

    #[test]
    fn nodes_are_found_in_all_parts() {
        let count = 3 * Nodes::PART as u32;
        let mut tree = Builder::new(count, usize::MAX);
        for at in 0..count {
            tree.leaf(Kind::Text, at, at + 1);
        }
        let source = "a".repeat(count as usize);
        let note = Document::new(&source, tree.finish().unwrap());
        let starts = note.children(note.root()).map(|id| note.span(id).start);
        assert!(starts.eq(0..count as usize));
    }
}
