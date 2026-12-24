//! What Obsidian's metadata cache has about a note, as far as the parser goes.
//!
//! A field that Obsidian leaves out is an empty list or `None` here. It leaves out `sections` if a
//! note has no block at all. `frontmatter`, `frontmatterPosition` and `frontmatterLinks` are only
//! there if the YAML is a mapping that is not empty, while the section `yaml` always is.

use crate::source::offset;
use crate::wikilink::{self, Wikilink};
use crate::{Document, Kind, NodeId, Refusal, Resolver};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Made by [`extract`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata<'s> {
    /// The outermost blocks, in the order of the note.
    pub sections: Vec<Section>,
    /// Also there if its YAML is empty or wrong.
    pub frontmatter: Option<Frontmatter<'s>>,
    /// In the order of the note. Not those in the frontmatter, nor embeds.
    pub links: Vec<Link<'s>>,
    /// How many links lead to each file, by the path that the resolver gave.
    pub resolved_links: BTreeMap<String, u32>,
    /// How many links lead to no file, by what they say without a heading or a block.
    pub unresolved_links: BTreeMap<String, u32>,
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
    /// Both kinds of code.
    Code,
}

impl SectionKind {
    /// The `type` that Obsidian writes.
    pub fn name(self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
            Self::Paragraph => "paragraph",
            Self::Code => "code",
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
/// memory for the lists.
pub fn extract<'s>(note: &Document<'s>, resolver: &dyn Resolver) -> Result<Metadata<'s>, Refusal> {
    let mut metadata = Metadata::default();
    // Counted first, because there can be as many as every third byte.
    let is_link = |id: &NodeId| note.kind(*id) == Kind::Wikilink;
    let (sections, links) = (
        note.children(note.root()).count(),
        note.walk().filter(is_link).count(),
    );
    let out_of_memory = |_| Refusal::OutOfMemory;
    metadata
        .sections
        .try_reserve_exact(sections)
        .map_err(out_of_memory)?;
    metadata
        .links
        .try_reserve_exact(links)
        .map_err(out_of_memory)?;
    let mut points = Points::new(note.source(note.root()));
    for id in note.children(note.root()) {
        let start = points.point(note.span(id).start);
        for id in note.descendants(id).filter(is_link) {
            let position = points.position(note, id);
            let Wikilink { link, shown, .. } = Wikilink::of(note, id);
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
            _ => SectionKind::Paragraph,
        };
        metadata.sections.push(Section { kind, position });
    }
    let mut counts = BTreeMap::<&str, u32>::new();
    for link in &metadata.links {
        *counts.entry(wikilink::path(&link.link)).or_default() += 1;
    }
    let mut resolved = BTreeMap::new();
    let mut unresolved = BTreeMap::new();
    for (path, count) in counts {
        match resolver.file(path) {
            Some(file) => *resolved.entry(file).or_default() += count,
            None => *unresolved.entry(path.to_string()).or_default() += count,
        }
    }
    metadata.resolved_links = resolved;
    metadata.unresolved_links = unresolved;
    Ok(metadata)
}

/// Counts from one place to the next. It only goes forward, so all of them take one pass.
struct Points<'s> {
    source: &'s str,
    at: Point,
}

impl<'s> Points<'s> {
    fn new(source: &'s str) -> Self {
        let mut at = Point::default();
        if source.starts_with('\u{feff}') {
            at.byte = 3;
        }
        Self { source, at }
    }

    fn position(&mut self, note: &Document, id: NodeId) -> Position {
        let span = note.span(id);
        Position {
            start: self.point(span.start),
            end: self.point(span.end),
        }
    }

    fn point(&mut self, byte: usize) -> Point {
        let text = self.source.get(self.at.byte as usize..byte);
        let mut characters = text.unwrap_or_default().chars().peekable();
        while let Some(character) = characters.next() {
            let units = if character > '\u{ffff}' { 2 } else { 1 };
            self.at.byte += offset(character.len_utf8());
            self.at.offset += units;
            self.at.column += units;
            let is_pair = character == '\r' && characters.peek() == Some(&'\n');
            if matches!(character, '\n' | '\r') && !is_pair {
                self.at.line += 1;
                self.at.column = 0;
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
        let mut points = Points::new("\u{feff}\u{feff}a\r\n🎉é\rb\n");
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
}
