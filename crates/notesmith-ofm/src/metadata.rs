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
    let mut points = Points::new(note.source(note.root()))?;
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
