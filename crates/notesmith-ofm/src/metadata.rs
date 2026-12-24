//! What Obsidian's metadata cache has about a note, as far as the parser goes.
//!
//! A field that Obsidian leaves out is an empty list or `None` here. It leaves out `sections` if a
//! note has no block at all. `frontmatter`, `frontmatterPosition` and `frontmatterLinks` are only
//! there if the YAML is a mapping that is not empty, while the section `yaml` always is.

use crate::source::offset;
use crate::wikilink::{self, Wikilink};
use crate::{Document, Kind, NodeId, Refusal, Resolver};
use std::borrow::Cow;

/// Made by [`extract`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata<'s> {
    /// The outermost blocks, in the order of the note.
    pub sections: Vec<Section>,
    /// Also there if its YAML is empty or wrong.
    pub frontmatter: Option<Frontmatter<'s>>,
    /// Those that are outermost blocks, not in a quote or a list.
    pub headings: Vec<Heading<'s>>,
    /// Those of all lists, also in quotes and in other lists. An item is before those that are inside.
    pub list_items: Vec<ListItem>,
    /// In the order of the note. Not those in the frontmatter, nor embeds.
    pub links: Vec<Link<'s>>,
    /// How many links lead to each file, by the path that the resolver gave, and in the order of the
    /// paths.
    pub resolved_links: Vec<(String, u32)>,
    /// How many links lead to no file, by what they say without a heading or a block. In order too.
    pub unresolved_links: Vec<(String, u32)>,
}

/// A heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heading<'s> {
    /// The text as it stands in the note, with its markup, but without the marks of the heading.
    pub heading: &'s str,
    /// From 1 to 6.
    pub level: u8,
    /// With its marks.
    pub position: Position,
}

/// An item of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListItem {
    /// With its marker, and without a list that is at its end, below something else. White space before
    /// the marker counts, except for what an item around it takes off its lines.
    pub position: Position,
    /// The line of the item that this one is below. If it is below none, it is the first line of its list,
    /// and negative, but -1 for the first line of the note. Obsidian does not take an item for one above if
    /// it has nothing but the list, or something after it.
    pub parent: i32,
}

/// A link to a file of the vault, whether or not it is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link<'s> {
    /// The target, with the heading or the block. In Unicode's form C, and with spaces for U+00A0.
    pub link: Cow<'s, str>,
    /// All of it, as it stands in the note.
    pub original: &'s str,
    /// The text that the page shows.
    pub shown: Cow<'s, str>,
    /// With its brackets.
    pub position: Position,
}

/// One of the outermost blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    /// What Obsidian calls it.
    pub kind: SectionKind,
    /// With its markers.
    pub position: Position,
}

/// The kinds of sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SectionKind {
    /// Frontmatter, whether or not its YAML can be read.
    Yaml,
    /// Text.
    Paragraph,
    /// Both kinds of headings.
    Heading,
    /// A line across the page.
    ThematicBreak,
    /// Both kinds of code.
    Code,
    /// A quote, whatever is in it.
    Quote,
    /// A list with all of its items.
    List,
    /// Lines of HTML.
    Html,
}

impl SectionKind {
    /// The `type` that Obsidian writes.
    pub fn name(self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
            Self::Paragraph => "paragraph",
            Self::Heading => "heading",
            Self::ThematicBreak => "thematicBreak",
            Self::Code => "code",
            Self::Quote => "blockquote",
            Self::List => "list",
            Self::Html => "html",
        }
    }
}

/// Where the frontmatter is. The YAML is not read here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frontmatter<'s> {
    /// From the first fence to the last.
    pub position: Position,
    /// The lines in between, with the line endings of the file.
    pub yaml: &'s str,
}

/// From a point up to, and without, another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// The first character.
    pub start: Point,
    /// After the last character.
    pub end: Point,
}

/// A place in the file, in bytes and as Obsidian counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    /// In the text that was parsed, with all byte order marks.
    pub byte: u32,
    /// In UTF-16 code units, like the other two. A byte order mark at the start does not count, but
    /// a second one does.
    pub offset: u32,
    /// From 0. LF, CR LF and a lone CR each end one.
    pub line: u32,
    /// From 0.
    pub column: u32,
}

/// Goes over the note once, and asks once for each file that links name. Fails only if there is no
/// memory for the lists. `path` is that of the note.
pub fn extract<'s>(
    note: &Document<'s>,
    path: &str,
    resolver: &dyn Resolver,
) -> Result<Metadata<'s>, Refusal> {
    let mut metadata = Metadata::default();
    // Counted first, because there can be as many as every third byte.
    let is_link = |id: &NodeId| note.kind(*id) == Kind::Wikilink;
    let is_heading = |id: &NodeId| matches!(note.kind(*id), Kind::Heading(_));
    let (sections, headings, links) = (
        note.children(note.root()).count(),
        note.children(note.root()).filter(is_heading).count(),
        note.walk().filter(is_link).count(),
    );
    let out_of_memory = |_| Refusal::OutOfMemory;
    metadata
        .sections
        .try_reserve_exact(sections)
        .map_err(out_of_memory)?;
    metadata
        .headings
        .try_reserve_exact(headings)
        .map_err(out_of_memory)?;
    metadata
        .links
        .try_reserve_exact(links)
        .map_err(out_of_memory)?;
    let mut points = Points::new(note.source(note.root()))?;
    add_list_items(note, &mut metadata.list_items, &mut points)?;
    for id in note.children(note.root()) {
        let start = points.point(note.span(id).start);
        for id in note.descendants(id).filter(is_link) {
            let position = points.position(note, id);
            let Wikilink { link, shown, .. } = Wikilink::of(note, id)?;
            metadata.links.push(Link {
                link,
                original: note.source(id),
                shown,
                position,
            });
        }
        let end = points.point(note.span(id).end);
        let position = Position { start, end };
        let kind = match note.kind(id) {
            Kind::Frontmatter => {
                let yaml = note.first_child(id).map_or("", |yaml| note.source(yaml));
                metadata.frontmatter = Some(Frontmatter { position, yaml });
                SectionKind::Yaml
            }
            Kind::IndentedCode | Kind::FencedCode => SectionKind::Code,
            Kind::Heading(level) => {
                metadata.headings.push(Heading {
                    heading: note.content(id),
                    level,
                    position,
                });
                SectionKind::Heading
            }
            Kind::ThematicBreak => SectionKind::ThematicBreak,
            Kind::Quote => SectionKind::Quote,
            Kind::List { .. } => SectionKind::List,
            Kind::Html => SectionKind::Html,
            _ => SectionKind::Paragraph,
        };
        metadata.sections.push(Section { kind, position });
    }
    let mut paths = Vec::new();
    paths.try_reserve_exact(links).map_err(out_of_memory)?;
    let named = metadata.links.iter();
    paths.extend(named.map(|link| wikilink::path(&link.link)));
    paths.sort_unstable();
    for same in paths.chunk_by(|a, b| a == b) {
        let link = same.first().copied().unwrap_or_default();
        let (list, name) = match resolver.file(path, link) {
            Some(file) => (&mut metadata.resolved_links, file),
            None => {
                let mut name = String::new();
                wikilink::push(&mut name, link)?;
                (&mut metadata.unresolved_links, name)
            }
        };
        list.try_reserve(1).map_err(out_of_memory)?;
        list.push((name, offset(same.len())));
    }
    // Links that say different things can lead to the same file.
    metadata.resolved_links.sort_unstable();
    metadata.resolved_links.dedup_by(|next, first| {
        let is_same = next.0 == first.0;
        first.1 += if is_same { next.1 } else { 0 };
        is_same
    });
    Ok(metadata)
}

/// From captures, see "Rules worth knowing" in `plans/ofm-parser-design.md`.
fn add_list_items(
    note: &Document,
    items: &mut Vec<ListItem>,
    points: &mut Points,
) -> Result<(), Refusal> {
    let is_item = |id: &NodeId| note.kind(*id) == Kind::Item;
    let ids = || note.walk().filter(is_item);
    items
        .try_reserve_exact(ids().count())
        .map_err(|_| Refusal::OutOfMemory)?;
    // The items around the last one, and that one.
    let mut open: Vec<(NodeId, ListItem)> = Vec::new();
    for id in ids() {
        let list = note.parent(id).unwrap_or(note.root());
        let start = points.point(note.span(id).start);
        let mut before = None;
        while let Some((last, item)) = open.last() {
            let is_same_list = note.parent(*last) == Some(list);
            if !is_same_list && note.span(*last).end > note.span(id).start {
                break;
            }
            before = is_same_list.then_some(*item);
            open.pop();
            if is_same_list {
                break;
            }
        }
        let parent = match (before, open.last()) {
            (Some(before), _) => before.parent,
            (None, Some((above, item))) if is_last_of_several(note, *above, list) => {
                line(item.position.start)
            }
            _ => -line(start).max(1),
        };
        let position = Position { start, end: start };
        let item = ListItem { position, parent };
        items.push(item);
        open.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
        open.push((id, item));
    }
    // One after the other, because going back and forth would take long.
    for (id, item) in ids().zip(items) {
        item.position.end = points.point(end_of_item(note, id));
    }
    Ok(())
}

/// The budget of lines keeps it far below the largest.
fn line(point: Point) -> i32 {
    i32::try_from(point.line).unwrap_or(i32::MAX)
}

fn is_last_of_several(note: &Document, above: NodeId, child: NodeId) -> bool {
    note.parent(child) == Some(above)
        && note.next_sibling(child).is_none()
        && note.first_child(above) != Some(child)
}

/// With one block or none, that of the item in the tree. Otherwise that of its last block, or of the one
/// before it, if the last is a list.
fn end_of_item(note: &Document, item: NodeId) -> usize {
    let mut last_two = [None, None];
    for id in note.children(item) {
        last_two = [last_two[1], Some(id)];
    }
    let end = |id| note.span(id).end;
    match last_two {
        [Some(before), Some(last)] if matches!(note.kind(last), Kind::List { .. }) => end(before),
        [Some(_), Some(last)] => end(last),
        _ => end(item),
    }
}

/// Finds places in any order. In the order of the note, all of them take one pass.
struct Points<'s> {
    source: &'s str,
    at: Point,
    /// The first character after each [`Self::STEP`] bytes, as far as they have been counted.
    marks: Vec<Point>,
}

impl<'s> Points<'s> {
    const STEP: usize = 256;

    fn new(source: &'s str) -> Result<Self, Refusal> {
        let mut at = Point::default();
        if source.starts_with('\u{feff}') {
            at.byte = 3;
        }
        let mut marks = Vec::new();
        marks
            .try_reserve_exact(source.len() / Self::STEP + 1)
            .map_err(|_| Refusal::OutOfMemory)?;
        marks.push(at);
        Ok(Self { source, at, marks })
    }

    fn position(&mut self, note: &Document, id: NodeId) -> Position {
        let span = note.span(id);
        Position {
            start: self.point(span.start),
            end: self.point(span.end),
        }
    }

    fn point(&mut self, byte: usize) -> Point {
        let mark = self.marks.get(byte / Self::STEP).or(self.marks.last());
        if let Some(mark) = mark.filter(|mark| {
            let is_behind = self.at.byte as usize > byte;
            is_behind || mark.byte > self.at.byte
        }) {
            self.at = *mark;
        }
        let rest = self.source.get(self.at.byte as usize..);
        let mut characters = rest.unwrap_or_default().chars().peekable();
        while (self.at.byte as usize) < byte {
            let Some(character) = characters.next() else {
                break;
            };
            let units = if character > '\u{ffff}' { 2 } else { 1 };
            self.at.byte += offset(character.len_utf8());
            self.at.offset += units;
            self.at.column += units;
            let is_pair = character == '\r' && characters.peek() == Some(&'\n');
            if matches!(character, '\n' | '\r') && !is_pair {
                self.at.line += 1;
                self.at.column = 0;
            }
            if self.at.byte as usize >= self.marks.len() * Self::STEP {
                self.marks.push(self.at);
            }
        }
        self.at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_count_as_obsidian_does() {
        let mut points = Points::new("\u{feff}\u{feff}a\r\n🎉é\rb\n").unwrap();
        let mut at = |byte| {
            let point = points.point(byte);
            (point.offset, point.line, point.column)
        };
        assert_eq!(at(6), (1, 0, 1));
        assert_eq!(at(7), (2, 0, 2));
        assert_eq!(at(9), (4, 1, 0));
        assert_eq!(at(13), (6, 1, 2));
        assert_eq!(at(15), (7, 1, 3));
        assert_eq!(at(16), (8, 2, 0));
        assert_eq!(at(18), (10, 3, 0));
    }
    #[test]
    fn places_can_come_in_any_order() {
        let source = "\u{feff}a🎉\r\né\r".repeat(400);
        let places: Vec<_> = source.char_indices().map(|(at, _)| at).skip(1).collect();
        let once = |at| Points::new(&source).unwrap().point(at);
        let expected: Vec<_> = places.iter().map(|at| once(*at)).collect();
        // By a step that has no factor in common with their number, back and forth.
        let mut points = Points::new(&source).unwrap();
        for index in (0..places.len()).map(|index| index * 1009 % places.len()) {
            assert_eq!(points.point(places[index]), expected[index]);
        }
        for (at, expected) in places.iter().zip(&expected).rev() {
            assert_eq!(points.point(*at), *expected);
        }
        assert_eq!(points.marks.len(), source.len() / 256 + 1);
        assert_eq!(points.marks.capacity(), points.marks.len());
    }
}
