//! The tree. Its nodes are in one vector, so neither walking nor dropping it recurses.

use crate::chars::is_white_space;
use crate::definition::{Name, Names, Taken};
use crate::source::Steps;
use std::cell::Cell;
use std::fmt;
use std::num::NonZeroU32;
use std::ops::Range;

/// How many blocks can be inside of each other, without the document and the innermost block. A list counts
/// as two, itself and its item. So does a callout, itself and its content, and in its title it is three, which are as many
/// elements. What would open one more is not tried, so its marker is text.
///
/// Together with [`DEEPEST_INLINE`] it keeps a page within what a browser nests: Chrome puts elements that
/// are deeper than 512 beside each other, as captures of 1,000 quotes show. Obsidian itself
/// has no such limit, but does not index a note with 10,000 quotes or 1,000 lists in one another.
pub const DEEPEST_BLOCK: usize = 400;

/// How many inlines can be inside of each other in a block, without the innermost one.
pub const DEEPEST_INLINE: usize = 100;

/// Of a highlight, by a sign at its start. By captures that are not in the corpus yet: 42 other signs give none, also hearts and small squares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Colour {
    /// 🔴 or 🟥
    Red,
    /// 🟠 or 🟧
    Orange,
    /// 🟡 or 🟨
    Yellow,
    /// 🟢 or 🟩
    Green,
    /// 🔵 or 🟦
    Blue,
    /// 🟣 or 🟪
    Purple,
}

impl Colour {
    pub(crate) fn of_sign(sign: char) -> Option<Self> {
        Some(match sign {
            '🔴' | '🟥' => Self::Red,
            '🟠' | '🟧' => Self::Orange,
            '🟡' | '🟨' => Self::Yellow,
            '🟢' | '🟩' => Self::Green,
            '🔵' | '🟦' => Self::Blue,
            '🟣' | '🟪' => Self::Purple,
            _ => return None,
        })
    }

    /// As the page has it in `data-highlight`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
        }
    }
}

/// What a node is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// The whole note, and the root of its tree.
    Document,
    /// From the first fence to the last. Its child, if there is a line in between, is [`Kind::Yaml`].
    Frontmatter,
    /// The lines between the fences, without the last line ending.
    Yaml,
    /// Lines of text. Its children are its inlines.
    Paragraph,
    /// A line with one to six `#` before it, or one with a line of `=` (level 1) or `-` (level 2) below
    /// it. Its children are its inlines.
    Heading(u8),
    /// Lines with `>` before them, and lines of text that go on without it. Its children are blocks.
    Quote,
    /// A quote whose first line starts with `[!kind]`. Its first child is a [`Kind::CalloutKind`]. The others follow in this
    /// order, each if it is there: [`Kind::CalloutMetadata`], [`Kind::CalloutTitle`] and [`Kind::CalloutContent`].
    Callout(Fold),
    /// What a callout is, as the note says it, such as `note`. It can be empty, or a kind that nobody knows.
    CalloutKind,
    /// What is after the first `|` in its brackets. It can be empty.
    CalloutMetadata,
    /// The rest of the first line. Its child is a block, which is read as if it was all of a note. It has none if nothing
    /// is there but white space.
    CalloutTitle,
    /// The lines below. Its children are blocks.
    CalloutContent,
    /// Its children are its items.
    List {
        /// With numbers. That of the first item is the first in its text.
        is_ordered: bool,
        /// There is a blank line between two of its items or in one of them. So its paragraphs stand apart.
        is_loose: bool,
    },
    /// One of a list, with its marker. Its children are blocks. If a blank line and another item come after
    /// it, it ends after its last line ending.
    ///
    /// Of a task, the first child is a [`Kind::TaskMark`].
    Item,
    /// The character in the box of a task: the `x` of `- [x] text`. It can be any one, also white space.
    TaskMark,
    /// A line of `***`, `---` or `___`.
    ThematicBreak,
    /// Its children are its lines, without their indentation, and their endings.
    IndentedCode,
    /// Also has a [`Kind::Info`], if there is something after the first fence.
    FencedCode,
    /// The language of code and whatever is after it, with texts, escapes and entities.
    Info,
    /// Its first child is a [`Kind::TableRow`], the head. After that comes a [`Kind::TableColumn`] for each column, and
    /// then all other rows. A row can have fewer cells than there are columns, or more, which a page does not show.
    Table,
    /// A line of a table. Its children are its cells.
    TableRow,
    /// The marks of a column in the second line, such as `:-:`.
    TableColumn(Alignment),
    /// What is between two `|`, without the spaces and tabs around it. It can be empty. Its children are its inlines.
    TableCell,
    /// Lines of HTML, as they stand in the note. Its children are its lines, and their endings. It is not
    /// safe to give them to a browser.
    Html,
    /// A tag, a comment or something like it in a text. The same holds for it.
    InlineHtml,
    /// An address in `<…>`: anything with `://` in it, or that of a mail. Its children are the text to show, which
    /// is without `mailto:`. It can be one that runs a program.
    ///
    /// Or an address as it is in a text: `https://…`, `www.…`, or that of a mail. The last two lack their scheme.
    Address,
    /// `#name`, or `#name/name`. It has no children, and what it says is all of its text.
    Tag,
    /// `^id` at the end of a paragraph, a heading, a cell or a comment. It names the innermost item that it is in, or else the
    /// outermost block. It is not on the page.
    ///
    /// Or a block of its own with nothing else in it. Then it names the block before it, by the same rule.
    BlockId,
    /// `%%…%%` in a line, or as a block of its own, which can have any lines in it, and lack its end. Its children are
    /// its inlines. It is not on the page, but the links and tags in it count.
    Comment,
    /// Maths in a text. Its children are its LaTeX, as it stands in the note. Nothing says whether it is right.
    Math {
        /// `$$…$$`, to be shown on a line of its own, and not `$…$`.
        is_display: bool,
    },
    /// The same as a block, with `$$`. It can lack its end.
    MathBlock,
    /// Code in a line. Its children are its content, without a space or a line ending that is only
    /// there to keep the backticks apart from it.
    CodeSpan,
    /// `[[target#fragment|alias]]`. Has a [`Kind::Target`], and the other two if their marker is there.
    Wikilink,
    /// `![[target#fragment|alias]]`, a file to show in place, or a part of a note. It has the same in it. An
    /// [`Kind::Image`] of the vault is one too. The alias can have a size in it.
    Embed,
    /// The file that a link leads to, as the note says it. It is empty in a link to the note itself.
    Target,
    /// What is after the first `#`: a heading, headings with `#` in between, or `^` and a block.
    Fragment,
    /// The text to show instead of the target.
    Alias,
    /// Text in `*` or `_`. Its children are inlines, as in the next two.
    Emphasis,
    /// Text in `**` or `__`.
    Strong,
    /// Text in `~~`. It can be empty.
    Strikethrough,
    /// Text in `==`. Its children are inlines. If a sign of a colour is right behind the first `==`, that is in no child.
    Highlight(Option<Colour>),
    /// A backslash and a character, which stands for itself.
    Escape,
    /// `[text](address "title")`. Its children are inlines, and after them a [`Kind::Destination`] and, if it is
    /// there, a [`Kind::Title`].
    Link,
    /// `![text](address "title")`, with a [`Kind::Alt`] instead of the inlines.
    Image,
    /// `[text][label]`, `[text][]` or `[text]`. Its children are inlines, and after them a [`Kind::Label`] if
    /// there is a second pair of brackets. It is a link only if [`Document::definition`] has something for it,
    /// and text otherwise.
    Reference,
    /// The same with a `!` before it, for an image. Instead of the inlines it has a [`Kind::Alt`].
    ImageReference,
    /// `[label]: address "title"`, a block that a page does not show. Has a [`Kind::Label`], a
    /// [`Kind::Destination`], and, if it is there, a [`Kind::Title`].
    Definition,
    /// `[^label]`, which leads to a footnote if [`Document::footnote`] has something for it. It has no children.
    FootnoteReference,
    /// `^[text]`, a footnote with its text in place. Its children are inlines.
    InlineFootnote,
    /// `[^label]:` and the blocks that a footnote consists of, which are its children. A page has them below everything else.
    FootnoteDefinition,
    /// The address of a link, without its angle brackets. Like the next two it has texts, escapes and entities
    /// in it, or nothing. It can be one that runs a program.
    Destination,
    /// Without its quotes or parentheses.
    Title,
    /// The text of an image, in which nothing else counts.
    Alt,
    /// What a reference or a definition is known by. It has only texts in it. Upper and lower case are the same.
    Label,
    /// A character by its name or number, such as `&copy;` or `&#169;`, and `&copy` without `;`.
    Entity,
    /// A line ending with the backslash before it, or with all of the spaces, if there are two or more.
    HardBreak,
    /// Stands in the file exactly as it is, with its line endings. Only where the file has something
    /// in between that is no text, such as the indentation of code, another one starts.
    Text,
}

/// Where the text of a column of a table stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Alignment {
    /// The note does not say it.
    None,
    /// `:--`
    Left,
    /// `:-:`
    Center,
    /// `--:`
    Right,
}

/// Whether a reader can close a callout and open it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fold {
    /// It cannot be closed.
    None,
    /// `[!kind]+`
    Open,
    /// `[!kind]-`: it is closed at first.
    Closed,
}

/// Why a note was not parsed, or not written. It has to be reported as such, and never as a note
/// without links, tags or properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Refusal {
    /// It is too long for its offsets, at 4 GiB.
    TooManyBytes,
    /// More than the budget of lines.
    TooManyLines,
    /// More than the budget of nodes.
    TooManyNodes,
    /// More than the budget of runs of a marker, in a single block.
    TooManyMarkers,
    /// More than the budget of time, which takes many lines in blocks inside of others.
    TooMuchWork,
    /// The page would be longer than [`crate::html::write_parts`] makes one.
    TooMuchHtml,
    /// Links in links in links, each of which has all of its text in [`crate::metadata::Metadata::links`].
    TooMuchMetadata,
    /// The system did not give the memory for one of the long lists.
    OutOfMemory,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooManyBytes => "the note is too long to be parsed",
            Self::TooManyLines => "the note has too many lines to be parsed",
            Self::TooManyNodes => "the note has too many parts to be parsed",
            Self::TooManyMarkers => "a block of the note has too many markers to be parsed",
            Self::TooMuchWork => {
                "the note has too many lines in quotes and lists inside of others to be parsed"
            }
            Self::TooMuchHtml => "the page of the note would be too long",
            Self::TooMuchMetadata => "the note has too many links inside of others",
            Self::OutOfMemory => "there is not enough memory to parse the note",
        })
    }
}

impl std::error::Error for Refusal {}

/// Names a node of the document that gave it. In another document it can be a wrong node, or none.
/// None is like an empty text without a parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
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
    /// A comment too, because no block can be in one.
    fn is_inline(self) -> bool {
        matches!(
            self,
            Self::CodeSpan
                | Self::Info
                | Self::Wikilink
                | Self::Embed
                | Self::InlineHtml
                | Self::Address
                | Self::Tag
                | Self::BlockId
                | Self::Comment
                | Self::Math { .. }
                | Self::Emphasis
                | Self::Strong
                | Self::Strikethrough
                | Self::Highlight(_)
                | Self::Link
                | Self::Image
                | Self::Reference
                | Self::ImageReference
                | Self::FootnoteReference
                | Self::InlineFootnote
        )
    }

    /// What is in it cannot have anything in it, so it takes no room.
    pub(crate) fn is_part(self) -> bool {
        matches!(
            self,
            Self::Destination | Self::Title | Self::Alt | Self::Label
        )
    }

    /// No block can be in it, so it takes no room besides that of the table.
    fn is_in_table(self) -> bool {
        matches!(self, Self::TableRow | Self::TableCell)
    }
}

impl Node {
    fn document(end: u32) -> Self {
        Self {
            kind: Kind::Document,
            start: 0,
            end,
            parent: 0,
            first_child: None,
            next: None,
        }
    }
}

/// A list in parts of a fixed size. So it grows without a copy, which would take twice the memory while
/// it is made.
#[derive(Clone, Debug)]
pub(crate) struct Parts<T> {
    parts: Vec<Vec<T>>,
    count: usize,
}

impl<T> Default for Parts<T> {
    fn default() -> Self {
        Self {
            parts: Vec::new(),
            count: 0,
        }
    }
}

/// 96 KiB of nodes.
const PART: usize = 1 << 12;

impl<T> Parts<T> {
    fn get(&self, id: u32) -> Option<&T> {
        let id = id as usize;
        self.parts.get(id / PART)?.get(id % PART)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut T> {
        let id = id as usize;
        self.parts.get_mut(id / PART)?.get_mut(id % PART)
    }

    pub(crate) fn len(&self) -> usize {
        self.count
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.parts.iter().flatten()
    }

    pub(crate) fn push(&mut self, item: T) -> Result<(), Refusal> {
        if self.parts.last().is_none_or(|part| part.len() >= PART) {
            let mut part = Vec::new();
            // Only the first one grows, because most notes are small.
            if !self.parts.is_empty() {
                part.try_reserve_exact(PART)
                    .map_err(|_| Refusal::OutOfMemory)?;
            }
            self.parts
                .try_reserve(1)
                .map_err(|_| Refusal::OutOfMemory)?;
            self.parts.push(part);
        }
        if let Some(part) = self.parts.last_mut() {
            part.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            part.push(item);
            self.count += 1;
        }
        Ok(())
    }
}

/// What a tree is made of.
#[derive(Clone, Debug, Default)]
pub(crate) struct Nodes {
    nodes: Parts<Node>,
    /// The references that have a definition, and that, in the order of the references.
    definitions: Vec<(u32, u32)>,
    /// The same for footnotes.
    footnotes: Vec<(u32, u32)>,
    /// Of several definitions with the same label the last, and the first.
    first_footnotes: Vec<(u32, u32)>,
    is_cut_off: bool,
}

/// A parsed note, together with its text.
#[derive(Clone, Debug)]
pub struct Document<'s> {
    source: &'s str,
    nodes: Nodes,
}

impl<'s> Document<'s> {
    pub(crate) fn new(source: &'s str, nodes: Nodes) -> Self {
        Self { source, nodes }
    }

    /// How many nodes it has.
    pub(crate) fn len(&self) -> usize {
        self.nodes.nodes.len()
    }

    /// The node that has all others, of [`Kind::Document`].
    pub fn root(&self) -> NodeId {
        NodeId(0)
    }

    fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.nodes.get(id.0)
    }

    /// Whether something was, or may have been, too deep to be read, see [`DEEPEST_BLOCK`] and [`DEEPEST_INLINE`]. Then it is text or
    /// a node without children, and what the note says there, such as a link, may be missing in the tree.
    pub fn is_cut_off(&self) -> bool {
        self.nodes.is_cut_off
    }

    /// Whether it has any HTML.
    pub(crate) fn has_html(&self) -> bool {
        let mut nodes = self.nodes.nodes.iter();
        nodes.any(|it| matches!(it.kind, Kind::Html | Kind::InlineHtml))
    }

    /// What the node is.
    pub fn kind(&self, id: NodeId) -> Kind {
        self.node(id).map_or(Kind::Text, |node| node.kind)
    }

    /// In bytes of the text that was parsed, with byte order marks and line endings as they are.
    pub fn span(&self, id: NodeId) -> Range<usize> {
        self.node(id)
            .map_or(0..0, |node| node.start as usize..node.end as usize)
    }

    /// The text of the span.
    pub fn source(&self, id: NodeId) -> &'s str {
        self.source.get(self.span(id)).unwrap_or_default()
    }

    /// The node that has this one, which only the document lacks.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let node = self.node(id).filter(|_| id != self.root())?;
        Some(NodeId(node.parent))
    }

    /// The first of [`Document::children`].
    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        Some(NodeId(self.node(id)?.first_child?.get()))
    }

    /// The next child of the same parent.
    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        Some(NodeId(self.node(id)?.next?.get()))
    }

    /// The [`Kind::Definition`] that a reference stands for. The first with its label counts, wherever it is in
    /// the note.
    pub fn definition(&self, reference: NodeId) -> Option<NodeId> {
        Self::defined(&self.nodes.definitions, reference)
    }

    /// The [`Kind::FootnoteDefinition`] that a [`Kind::FootnoteReference`] leads to. The last with its label counts,
    /// wherever it is in the note.
    pub fn footnote(&self, reference: NodeId) -> Option<NodeId> {
        Self::defined(&self.nodes.footnotes, reference)
    }

    /// The first definition with the label of this one, which is the last.
    pub(crate) fn first_footnote(&self, last: NodeId) -> NodeId {
        Self::defined(&self.nodes.first_footnotes, last).unwrap_or(last)
    }

    fn defined(all: &[(u32, u32)], reference: NodeId) -> Option<NodeId> {
        let index = all.binary_search_by_key(&reference.0, |(reference, _)| *reference);
        let (_, definition) = all.get(index.ok()?)?;
        Some(NodeId(*definition))
    }

    /// The nodes right below this one, in the order of the note.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.first_child(id), |id| self.next_sibling(*id))
    }

    /// From the first child to the last: the text of a heading without its marks, and without the white space
    /// around it, which the page can have.
    pub(crate) fn content(&self, id: NodeId) -> &'s str {
        let start = self.first_child(id).map(|first| self.span(first).start);
        let end = self.children(id).last().map(|last| self.span(last).end);
        let span = start.zip(end).map_or(0..0, |(start, end)| start..end);
        let content = self.source.get(span).unwrap_or_default();
        content.trim_matches(is_white_space)
    }

    /// All nodes, each before its children, in the order of the note.
    pub fn walk(&self) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::once(self.root()).chain(self.descendants(self.root()))
    }

    /// All nodes inside of this one, in the same order.
    pub fn descendants(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let after = move |last: NodeId| {
            std::iter::successors(Some(last), |id| self.parent(*id))
                .take_while(|above| *above != id)
                .find_map(|above| self.next_sibling(above))
        };
        std::iter::successors(self.first_child(id), move |last| {
            self.first_child(*last).or_else(|| after(*last))
        })
    }
}

/// Makes a tree from left to right.
#[derive(Debug)]
pub(crate) struct Builder {
    nodes: Parts<Node>,
    names: Names,
    footnotes: Names,
    most: usize,
    refusal: Option<Refusal>,
    /// From the document to the node that is being filled.
    open: Vec<Open>,
    /// Whether there was no room for something.
    is_cut_off: Cell<bool>,
}

#[derive(Clone, Copy, Debug)]
struct Open {
    id: u32,
    /// How many inlines are open, with this one.
    inlines: usize,
    /// How many titles of callouts are, with this one. Each is two elements.
    titles: usize,
    last_child: Option<NonZeroU32>,
}

impl Builder {
    /// Whether nothing but the note is open.
    pub(crate) fn is_outermost(&self) -> bool {
        self.open.len() == 1
    }

    /// The last node in the one that is open.
    pub(crate) fn last(&self) -> Option<Kind> {
        let last = self.open.last()?.last_child?;
        self.nodes.get(last.get()).map(|node| node.kind)
    }

    /// `most` is how many nodes it takes.
    pub(crate) fn new(end: u32, most: usize) -> Self {
        let mut nodes = Parts::default();
        let mut refusal = nodes.push(Node::document(end)).err();
        let mut open = Vec::new();
        if open.try_reserve(1).is_ok() {
            open.push(Open {
                id: 0,
                inlines: 0,
                titles: 0,
                last_child: None,
            });
        } else {
            refusal = Some(Refusal::OutOfMemory);
        }
        Self {
            nodes,
            names: Names::default(),
            footnotes: Names::default(),
            most,
            refusal,
            open,
            is_cut_off: Cell::new(false),
        }
    }

    /// The tree is of no use any more. The first reason counts.
    pub(crate) fn refuse(&mut self, refusal: Refusal) {
        self.refusal.get_or_insert(refusal);
    }

    pub(crate) fn is_refused(&self) -> bool {
        self.refusal.is_some()
    }

    /// Whether one more can be opened. Blocks and inlines count apart. Who asks wants to open one, so a no is remembered.
    pub(crate) fn has_room(&self, kind: Kind) -> bool {
        let inlines = self.inlines();
        let has_room = if kind.is_part() || kind.is_in_table() {
            true
        } else if kind.is_inline() {
            inlines <= DEEPEST_INLINE
        } else {
            // One more for the document.
            self.depth() - inlines <= DEEPEST_BLOCK + 1
        };
        self.remember(has_room)
    }

    fn remember(&self, has_room: bool) -> bool {
        self.is_cut_off.set(self.is_cut_off.get() || !has_room);
        has_room
    }

    fn inlines(&self) -> usize {
        self.open.last().map_or(0, |open| open.inlines)
    }

    /// How many elements of a page are open, about.
    fn depth(&self) -> usize {
        self.open.len() + self.titles()
    }

    fn titles(&self) -> usize {
        self.open.last().map_or(0, |open| open.titles)
    }

    /// Whether so many containers can be opened in one another, and a block in the last one. The same goes for this.
    pub(crate) fn has_room_for(&self, containers: usize) -> bool {
        // One more for the document.
        self.remember(self.depth() + containers <= DEEPEST_BLOCK + 1)
    }

    /// Adds a node without children.
    pub(crate) fn leaf(&mut self, kind: Kind, start: u32, end: u32) {
        self.add(kind, start, end);
    }

    /// Adds text. If the last node is text that ends here, that one gets longer.
    pub(crate) fn text(&mut self, start: u32, end: u32) {
        if start >= end {
            return;
        }
        let last = self.open.last().and_then(|open| open.last_child);
        let last = last.and_then(|id| self.nodes.get_mut(id.get()));
        match last {
            Some(node) if node.kind == Kind::Text && node.end == start => node.end = end,
            _ => self.leaf(Kind::Text, start, end),
        }
    }

    /// What is added from now on is inside of this node, until it is closed. If that is too deep,
    /// it adds nothing and returns false. Then it must not be closed.
    #[must_use]
    pub(crate) fn open(&mut self, kind: Kind, start: u32) -> bool {
        if !self.has_room(kind) {
            return false;
        }
        if self.open.try_reserve(1).is_err() {
            self.refuse(Refusal::OutOfMemory);
            return false;
        }
        let inlines = match self.inlines() {
            inlines if kind.is_part() => inlines,
            inlines if kind.is_inline() => inlines + 1,
            _ => 0,
        };
        let titles = self.titles() + usize::from(kind == Kind::CalloutTitle);
        let Some(id) = self.add(kind, start, start) else {
            return false;
        };
        self.open.push(Open {
            id: id.get(),
            inlines,
            titles,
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

    /// What labels are known by, as long as the tree is made.
    pub(crate) fn names(&self) -> &Names {
        &self.names
    }

    /// The node that is open is a definition with this name.
    pub(crate) fn define(&mut self, name: Name) {
        let node = self.open.last().map_or(0, |open| open.id);
        if let Err(refusal) = self.names.define(name, node) {
            self.refuse(refusal);
        }
    }

    /// The node that is open is a reference to this name.
    pub(crate) fn refer(&mut self, name: Name) {
        let node = self.open.last().map_or(0, |open| open.id);
        if let Err(refusal) = self.names.refer(name, node) {
            self.refuse(refusal);
        }
    }

    /// The node that is open is the definition of a footnote with this label.
    pub(crate) fn define_footnote(&mut self, label: &str, steps: &mut Steps) {
        let node = self.open.last().map_or(0, |open| open.id);
        let name = self.footnotes.name_of_footnote(label, steps);
        if let Err(refusal) = name.and_then(|name| self.footnotes.define(name, node)) {
            self.refuse(refusal);
        }
    }

    /// Adds a reference to the footnote with this label.
    pub(crate) fn refer_to_footnote(&mut self, label: &str, span: Range<u32>, steps: &mut Steps) {
        let Some(node) = self.add(Kind::FootnoteReference, span.start, span.end) else {
            return;
        };
        let name = self.footnotes.name_of_footnote(label, steps);
        if let Err(refusal) = name.and_then(|name| self.footnotes.refer(name, node.get())) {
            self.refuse(refusal);
        }
    }

    fn add(&mut self, kind: Kind, start: u32, end: u32) -> Option<NonZeroU32> {
        if self.nodes.count >= self.most {
            self.refuse(Refusal::TooManyNodes);
            return None;
        }
        let id = NonZeroU32::new(u32::try_from(self.nodes.count).ok()?)?;
        let parent = self.open.last()?;
        let node = Node {
            kind,
            start,
            end,
            parent: parent.id,
            first_child: None,
            next: None,
        };
        if let Err(refusal) = self.nodes.push(node) {
            self.refuse(refusal);
            return None;
        }
        let parent = self.open.last_mut()?;
        let link = match parent.last_child.replace(id) {
            Some(before) => &mut self.nodes.get_mut(before.get())?.next,
            None => &mut self.nodes.get_mut(parent.id)?.first_child,
        };
        *link = Some(id);
        Some(id)
    }

    pub(crate) fn finish(mut self) -> Result<Nodes, Refusal> {
        if let Some(refusal) = self.refusal {
            return Err(refusal);
        }
        if let Some(part) = self.nodes.parts.last_mut() {
            // `shrink_to_fit` could abort the program.
            let mut cut = Vec::new();
            if cut.try_reserve_exact(part.len()).is_ok() {
                cut.extend_from_slice(part);
                *part = cut;
            }
        }
        let [definitions, _] = self.names.resolved(Taken::First)?;
        let [footnotes, first_footnotes] = self.footnotes.resolved(Taken::Last)?;
        Ok(Nodes {
            nodes: self.nodes,
            definitions,
            footnotes,
            first_footnotes,
            is_cut_off: self.is_cut_off.get(),
        })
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
    fn says_that_something_is_cut_off() {
        let is_cut_off = |source: &str| crate::parse(source).unwrap().is_cut_off();
        let deep = |start: &str, inside: &str, end: &str, count: usize| {
            format!("{}{inside}{}", start.repeat(count), end.repeat(count))
        };
        // Links can be in links behind a `</a>`.
        let in_links = |inside: &str, count| is_cut_off(&deep("[a </a> ", inside, "](b)", count));
        let most = DEEPEST_INLINE;
        for inside in [
            "[[a]]",
            "`a`",
            "[a](b)",
            "https://a.b",
            "<b>",
            "$a$",
            "^[a]",
            "%%a%%",
            "*a*",
        ] {
            let of = |count| in_links(inside, count);
            assert_eq!((of(most), of(most + 1)), (false, true), "{inside}");
        }
        // Tags have no room of their own, and text needs none.
        assert!(!in_links("#a b & c", most));
        for (start, inside, most) in [
            ("> ", "a", DEEPEST_BLOCK),
            ("- ", "a", DEEPEST_BLOCK / 2),
            ("> ", "[^a]: b", DEEPEST_BLOCK - 1),
            ("> ", "[!a]", DEEPEST_BLOCK - 2),
        ] {
            let of = |count| is_cut_off(&deep(start, inside, "", count));
            assert_eq!((of(most), of(most + 1)), (false, true), "{start}{inside}");
        }
    }

    #[test]
    fn a_node_that_is_not_there_is_empty() {
        let mut tree = Builder::new(1, 999);
        tree.leaf(Kind::Text, 0, 1);
        let id = Document::new("a", tree.finish().unwrap())
            .walk()
            .last()
            .unwrap();
        let note = Document::new("b", Builder::new(1, 999).finish().unwrap());
        assert_eq!((note.kind(id), note.span(id)), (Kind::Text, 0..0));
        assert_eq!((note.source(id), note.parent(id)), ("", None));
        assert_eq!(note.children(id).count(), 0);
    }

    #[test]
    fn titles_count_twice() {
        let mut tree = Builder::new(1, 999);
        let mut open = |kind| (0..999).filter(|_| tree.open(kind, 0)).count();
        assert_eq!(open(Kind::CalloutTitle), DEEPEST_BLOCK / 2 + 1);
        assert_eq!(open(Kind::Quote), 0);
        assert!(!tree.has_room_for(0));
        (0..2).for_each(|_| tree.close(1));
        assert!(tree.has_room_for(2) && !tree.has_room_for(3));
    }

    #[test]
    fn blocks_and_inlines_count_apart() {
        let mut tree = Builder::new(1, 999);
        let mut open = |kind| (0..999).filter(|_| tree.open(kind, 0)).count();
        assert_eq!(open(Kind::Paragraph), DEEPEST_BLOCK + 1);
        assert_eq!(open(Kind::Comment), DEEPEST_INLINE + 1);
        // Or there would be room for as many again in each comment.
        assert_eq!(open(Kind::CodeSpan), 0);
        assert_eq!(open(Kind::Math { is_display: false }), 0);
        tree.close(1);
        assert!(tree.has_room(Kind::CodeSpan));
        for kind in [Kind::Highlight(None), Kind::InlineFootnote] {
            let mut tree = Builder::new(1, 999);
            let opened = (0..999).filter(|_| tree.open(kind, 0)).count();
            assert_eq!(opened, DEEPEST_INLINE + 1);
            assert!(!tree.has_room(Kind::FootnoteReference));
        }
    }

    #[test]
    fn nodes_are_found_in_all_parts() {
        let count = 3 * PART as u32;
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
