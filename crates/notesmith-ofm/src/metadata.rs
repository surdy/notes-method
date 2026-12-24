//! What Obsidian's metadata cache has about a note, as far as the parser goes.
//!
//! A field that Obsidian leaves out is an empty list or `None` here. It leaves out `sections` if a
//! note has no block at all. `frontmatter`, `frontmatterPosition` and `frontmatterLinks` are only
//! there if the YAML is a mapping that is not empty, while the section `yaml` always is.

use crate::source::offset;
use crate::{Document, Kind, NodeId, Refusal, Resolver};

/// Made by [`extract`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata<'s> {
    /// The outermost blocks, in the order of the note.
    pub sections: Vec<Section>,
    /// Also there if its YAML is empty or wrong.
    pub frontmatter: Option<Frontmatter<'s>>,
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

/// Goes over the blocks once. Fails only if there is no memory for the list.
///
/// `resolver` is for links, which the parser does not find yet.
pub fn extract<'s>(note: &Document<'s>, _resolver: &dyn Resolver) -> Result<Metadata<'s>, Refusal> {
    let mut sections = Vec::new();
    // Counted first, because there can be as many as every third byte.
    sections
        .try_reserve_exact(note.children(note.root()).count())
        .map_err(|_| Refusal::OutOfMemory)?;
    let mut points = Points::new(note.source(note.root()));
    let mut frontmatter = None;
    for id in note.children(note.root()) {
        let position = points.position(note, id);
        let kind = match note.kind(id) {
            Kind::Frontmatter => {
                let yaml = note.first_child(id).map_or("", |yaml| note.source(yaml));
                frontmatter = Some(Frontmatter { position, yaml });
                SectionKind::Yaml
            }
            Kind::IndentedCode | Kind::FencedCode => SectionKind::Code,
            _ => SectionKind::Paragraph,
        };
        sections.push(Section { kind, position });
    }
    Ok(Metadata {
        sections,
        frontmatter,
    })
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
