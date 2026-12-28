//! What Obsidian's metadata cache has about a note, as far as the parser goes.
//!
//! A field that Obsidian leaves out is an empty list or `None` here. It leaves out `sections` if a
//! note has no block at all. `frontmatter`, `frontmatterPosition` and `frontmatterLinks` are only
//! there if the YAML is a mapping that is not empty, while the section `yaml` always is.

use crate::address::{file_in_vault, in_vault, meaning, part, shown};
use crate::chars::is_white_space;
use crate::footnote::{self, Footnotes, lower_case};
use crate::properties::{Data, List, Mapping, Properties};
use crate::source::{Steps, offset};
use crate::wikilink::{self, Wikilink};
use crate::yaml::{self, Stop};
use crate::{Document, Kind, NoFiles, NodeId, Refusal, Resolver};
use std::borrow::Cow;
use std::ops::Range;

/// Made by [`extract`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata<'s> {
    /// The outermost blocks, in the order of the note.
    pub sections: Vec<Section>,
    /// Also there if its YAML is empty or wrong.
    pub frontmatter: Option<Frontmatter<'s>>,
    /// Those that are all of a text in the properties, in the order of these.
    pub frontmatter_links: Vec<PropertyLink>,
    /// Those that are outermost blocks, not in a quote or a list.
    pub headings: Vec<Heading<'s>>,
    /// Those of all lists, also in quotes and in other lists. An item is before those that are inside.
    pub list_items: Vec<ListItem>,
    /// In the order of the note. Not those in the frontmatter, nor references.
    pub links: Vec<Link<'s>>,
    /// What stands in the note itself, such as pictures of the vault and other notes. In order too.
    pub embeds: Vec<Link<'s>>,
    /// Those in texts, in order. Not those that properties name.
    pub tags: Vec<Tag<'s>>,
    /// First the ids of sections, and then those of items, each in the order of the note. Obsidian finds ids whatever
    /// their case, and the last of those that are the same.
    pub block_ids: Vec<BlockId<'s>>,
    /// All definitions, whether or not something refers to them, and also those whose name is taken. In order too.
    pub reference_links: Vec<ReferenceLink>,
    /// All definitions of footnotes, and those with their text in place, by where they start. Not those within one of the
    /// latter.
    pub footnotes: Vec<Footnote>,
    /// What leads to a footnote, or would, if there was one with this label. In order too, and without those within a footnote
    /// that has its text in place.
    pub footnote_references: Vec<Footnote>,
    /// How many links lead to each file, by the path that the resolver gave, and in the order of the
    /// paths.
    pub resolved_links: Vec<(String, u32)>,
    /// How many links lead to no file, by what they say without a heading or a block, and without `.md`. In order
    /// too.
    pub unresolved_links: Vec<(String, u32)>,
}

/// A footnote, or a reference to one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footnote {
    /// The label in lower case. One with its text in place has `[inline` and a number.
    pub id: String,
    /// All of it. Of one with its text in place, only the text.
    pub position: Position,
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
    /// With its marker, and without the lists that are at its end, below something else. White space before
    /// the marker counts, except for what an item around it takes off its lines.
    pub position: Position,
    /// The line of the item that this one is below. If it is below none, it is the first line of its list,
    /// and negative, but -1 for the first line of the note. Obsidian does not take an item for one above if
    /// it has nothing but one list, or something after it. The box of a task is something, and so is what the page does not show.
    pub parent: i32,
    /// The character in the box, if it is a task. A space says that it is not done.
    pub task: Option<char>,
}

/// A link to a file of the vault, or an embed of one, whether or not it is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link<'s> {
    /// The target, with the heading or the block. In Unicode's form C, and with spaces for U+00A0.
    pub link: Cow<'s, str>,
    /// What stands in the note at its position. That is all of it, but see [`Position`].
    pub original: &'s str,
    /// The text that the page shows. Of an embed it has the size too.
    pub shown: Cow<'s, str>,
    /// With its brackets and its address.
    pub position: Position,
}

/// A property, or an item in one, that is a link to a file of the vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyLink {
    /// The names of all properties that it is in, and its own, or its number if it is in a list. With a `.` between
    /// each.
    pub key: String,
    /// As in [`Link::link`].
    pub link: String,
    /// All of the text, which can differ from what stands in the note.
    pub original: String,
    /// As in [`Link::shown`].
    pub shown: String,
    /// That of the value in bytes, with its quotes.
    pub span: Range<usize>,
}

/// A tag in a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tag<'s> {
    /// With its `#`, and as it stands in the note, also if another one differs only in case.
    pub tag: &'s str,
    /// All of it.
    pub position: Position,
}

/// A name that a link can have after `#^`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockId<'s> {
    /// Without its `^`, and as it stands in the note.
    pub id: &'s str,
    /// What it names.
    pub block: Named,
    /// That of the block, not of the id.
    pub position: Position,
}

/// What a [`BlockId`] names, by its place in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Named {
    /// One of [`Metadata::sections`].
    Section(usize),
    /// One of [`Metadata::list_items`].
    Item(usize),
}

/// What a definition says about a name that references can have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceLink {
    /// The name as it stands in the note.
    pub id: String,
    /// The address, whose escapes and entities are read. It is not decoded, and can lead anywhere.
    pub link: String,
    /// From its bracket to its end, like the section.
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
    /// What references of links mean.
    Definition,
    /// Both kinds of code.
    Code,
    /// A quote, whatever is in it.
    Quote,
    /// One that is a callout.
    Callout,
    /// A list with all of its items.
    List,
    /// A table with all of its rows.
    Table,
    /// Lines of HTML.
    Html,
    /// `%%` and all up to the next one, if it is a block of its own.
    Comment,
    /// `$$…$$`, if it is a block.
    Math,
    /// What a footnote consists of.
    FootnoteDefinition,
    /// Nothing, at the start of the line below the last section, if the page has footnotes.
    FootnoteText,
    /// The same, right after it. An id in a footnote names it.
    FootnoteElement,
}

impl SectionKind {
    /// The `type` that Obsidian writes.
    pub fn name(self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
            Self::Paragraph => "paragraph",
            Self::Heading => "heading",
            Self::ThematicBreak => "thematicBreak",
            Self::Definition => "definition",
            Self::Code => "code",
            Self::Quote => "blockquote",
            Self::Callout => "callout",
            Self::List => "list",
            Self::Table => "table",
            Self::Html => "html",
            Self::Comment => "comment",
            Self::Math => "math",
            Self::FootnoteDefinition => "footnoteDefinition",
            Self::FootnoteText => "text",
            Self::FootnoteElement => "element",
        }
    }
}

/// Where the frontmatter is, and what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Frontmatter<'s> {
    /// From the first fence to the last.
    pub position: Position,
    /// The lines in between, with the line endings of the file.
    pub yaml: &'s str,
    /// Obsidian has no properties if there is anything wrong in the YAML. The rest of the note counts as ever.
    pub properties: Result<Properties<'s>, NoProperties>,
}

/// Why a note with frontmatter has no properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NoProperties {
    /// There is nothing in it, or not a mapping, such as a list or a text.
    Nothing,
    /// It is no YAML, or a key is there twice.
    Malformed,
    /// It is beyond the budget: too long or too deep, or its aliases stand for too much. Obsidian may have
    /// properties for it.
    TooLarge,
}

/// From a point up to, and without, another one.
///
/// It is what Obsidian says, also where that is wrong: of what is in the first line of a comment that is a block, it is too far
/// at the front. [`Document::span`] is always right.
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

fn is_footnote(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::FootnoteDefinition | Kind::FootnoteReference | Kind::InlineFootnote
    )
}

/// How long all links and embeds can be together: this, and [`TIMES_IN_LINKS`] the note. That is more than the
/// note only if there are links in links, which can be 100 deep. `large-inputs/boundary-nested-links-1000` has 1 MiB
/// of 12 KB.
const MOST_IN_LINKS: usize = 1 << 23;
const TIMES_IN_LINKS: usize = 8;

/// Goes over the note once, and asks once for each file that links name. Fails only if there is no
/// memory for the lists, or with [`Refusal::TooMuchMetadata`]. `path` is that of the note.
pub fn extract<'s>(
    note: &Document<'s>,
    path: &str,
    resolver: &dyn Resolver,
) -> Result<Metadata<'s>, Refusal> {
    extract_with(note, path, resolver, true)
}

/// The blocks and items with an id. Takes less time and memory than all of the metadata.
pub(crate) fn block_ids<'s>(note: &Document<'s>) -> Result<Vec<BlockId<'s>>, Refusal> {
    extract_with(note, "", &NoFiles, false).map(|it| it.block_ids)
}

/// `has_all` is false if only the ids of blocks count, and what they need: the sections and items.
fn extract_with<'s>(
    note: &Document<'s>,
    path: &str,
    resolver: &dyn Resolver,
    has_all: bool,
) -> Result<Metadata<'s>, Refusal> {
    let mut metadata = Metadata::default();
    // Counted first, because there can be as many as every third byte.
    let is_link = |id: &NodeId| has_all && matches!(note.kind(*id), Kind::Wikilink | Kind::Link);
    let is_embed = |id: &NodeId| has_all && matches!(note.kind(*id), Kind::Embed | Kind::Image);
    let is_definition = |id: &NodeId| has_all && note.kind(*id) == Kind::Definition;
    let is_tag = |id: &NodeId| has_all && note.kind(*id) == Kind::Tag;
    let is_block_id = |id: &NodeId| note.kind(*id) == Kind::BlockId;
    let is_heading = |id: &NodeId| has_all && matches!(note.kind(*id), Kind::Heading(_));
    let (sections, headings, links, embeds, tags, block_ids, definitions) = (
        note.children(note.root()).count(),
        note.children(note.root()).filter(is_heading).count(),
        note.walk().filter(is_link).count(),
        note.walk().filter(is_embed).count(),
        note.walk().filter(is_tag).count(),
        note.walk().filter(is_block_id).count(),
        note.walk().filter(is_definition).count(),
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
    metadata
        .embeds
        .try_reserve_exact(embeds)
        .map_err(out_of_memory)?;
    metadata
        .tags
        .try_reserve_exact(tags)
        .map_err(out_of_memory)?;
    metadata
        .block_ids
        .try_reserve_exact(block_ids)
        .map_err(out_of_memory)?;
    let mut of_items = Vec::new();
    of_items
        .try_reserve_exact(block_ids)
        .map_err(out_of_memory)?;
    metadata
        .reference_links
        .try_reserve_exact(definitions)
        .map_err(out_of_memory)?;
    let source = note.source(note.root());
    let most_in_links = MOST_IN_LINKS + TIMES_IN_LINKS * source.len();
    let mut in_links = 0;
    let footnotes = Footnotes::of(note)?;
    // Where the last footnote with its text in place ends.
    let mut in_place = 0;
    // The number of the last footnote with an id, and that.
    let mut of_footnotes: Option<(u32, NodeId)> = None;
    // What is in one of those comes after all others, by captures that are not in the corpus yet.
    let (mut inner_links, mut inner_embeds, mut inner_tags) = (Vec::new(), Vec::new(), Vec::new());
    let mut points = Points::new(source)?;
    let first_lines = FirstLine::all(note)?;
    add_list_items(note, &mut metadata.list_items, &mut points, &first_lines)?;
    for id in note.children(note.root()) {
        // It is no section, but names the one before it.
        if let Some(section) = metadata.sections.last().filter(|_| is_block_id(&id)) {
            metadata.block_ids.push(BlockId {
                id: note.source(id).trim_start_matches('^'),
                block: Named::Section(metadata.sections.len() - 1),
                position: section.position,
            });
            continue;
        }
        let ids_before = metadata.block_ids.len();
        let start = points.point(note.span(id).start);
        let is_quote = matches!(
            note.kind(id),
            Kind::Quote | Kind::Callout(_) | Kind::FootnoteDefinition
        );
        let mut in_comment = None;
        for id in std::iter::once(id).chain(note.descendants(id)) {
            let place = note.span(id).start;
            let is_inner = place < in_place;
            let kind = note.kind(id);
            let first_line = FirstLine::find(&first_lines, place);
            let first_line = first_line
                .filter(|line| line.block < place)
                .map(|line| &line.shift);
            if let Some(found) = Shift::of(note, id, first_line) {
                in_comment = Some(found);
            }
            let is_there = |shift: &&Shift| shift.line.contains(&place);
            let shift = in_comment.as_ref().filter(is_there).or(first_line);
            if has_all && !is_inner && is_footnote(kind) {
                let is_inline = kind == Kind::InlineFootnote;
                let is_empty = is_inline && note.first_child(id).is_none();
                let (mut position, _) = points.found(note, note.span(id), shift);
                let name = match footnotes.number(id).filter(|_| is_inline) {
                    // It counts as a reference.
                    Some(_) if is_empty => String::new(),
                    Some(number) => {
                        let span = note.span(id);
                        in_place = span.end;
                        let text = span.start + 2..span.end - 1;
                        (position, _) = points.found(note, text, shift);
                        footnote::name_of_inline(number)?
                    }
                    None => match lower_case(footnote::label(note, id))? {
                        Cow::Borrowed(label) => {
                            let mut copy = String::new();
                            wikilink::push(&mut copy, label)?;
                            copy
                        }
                        Cow::Owned(label) => label,
                    },
                };
                let list = if kind == Kind::FootnoteReference || is_empty {
                    &mut metadata.footnote_references
                } else {
                    &mut metadata.footnotes
                };
                list.try_reserve(1).map_err(out_of_memory)?;
                list.push(Footnote { id: name, position });
            }
            if is_definition(&id) {
                let text =
                    |kind| part(note, id, kind).map_or(Ok(String::new()), |it| meaning(note, it));
                metadata.reference_links.push(ReferenceLink {
                    id: text(Kind::Label)?,
                    link: text(Kind::Destination)?,
                    position: points.found(note, note.span(id), shift).0,
                });
            }
            if is_block_id(&id) {
                let above = || std::iter::successors(note.parent(id), |id| note.parent(*id));
                // The outermost of those with their text in place, or else the innermost definition.
                let mut footnote = None;
                for id in above() {
                    match note.kind(id) {
                        Kind::InlineFootnote => footnote = Some(id),
                        Kind::FootnoteDefinition => {
                            footnote = footnote.or(Some(id));
                            break;
                        }
                        _ => {}
                    }
                }
                if let Some(footnote) = footnote {
                    if let Some(number) = footnotes.number(footnote) {
                        let is_last = |(last, _): (u32, _)| last <= number;
                        if of_footnotes.is_none_or(is_last) {
                            of_footnotes = Some((number, id));
                        }
                    }
                    if note.kind(footnote) == Kind::InlineFootnote {
                        continue;
                    }
                }
                let mut above = above();
                // What names an item in a quote or in a footnote names that, by trial captures. A quote in an item is a guess.
                let item = above
                    .find(|id| note.kind(*id) == Kind::Item)
                    .filter(|_| !is_quote);
                let item = item.and_then(|id| {
                    let start = start_of_item(note, id, &first_lines);
                    let items = &metadata.list_items;
                    let find = |it: &ListItem| (it.position.start.byte as usize).cmp(&start);
                    let at = items.binary_search_by(find).ok()?;
                    items.get(at).map(|item| (at, item.position))
                });
                let section = (metadata.sections.len(), Position { start, end: start });
                let list = if item.is_some() {
                    &mut of_items
                } else {
                    &mut metadata.block_ids
                };
                let block = if item.is_some() {
                    Named::Item
                } else {
                    Named::Section
                };
                let (at, position) = item.unwrap_or(section);
                list.push(BlockId {
                    id: note.source(id).trim_start_matches('^'),
                    block: block(at),
                    position,
                });
            }
            if is_tag(&id) {
                let (position, _) = points.found(note, note.span(id), shift);
                let list = if is_inner {
                    inner_tags.try_reserve(1).map_err(out_of_memory)?;
                    &mut inner_tags
                } else {
                    &mut metadata.tags
                };
                list.push(Tag {
                    tag: note.source(id),
                    position,
                });
            }
            if !is_link(&id) && !is_embed(&id) {
                continue;
            }
            in_links += note.span(id).len();
            if in_links > most_in_links {
                return Err(Refusal::TooMuchMetadata);
            }
            let Some([link, shown]) = link(note, id)? else {
                continue;
            };
            let list = match (is_embed(&id), is_inner) {
                (true, false) => &mut metadata.embeds,
                (true, true) => &mut inner_embeds,
                (false, false) => &mut metadata.links,
                (false, true) => &mut inner_links,
            };
            if is_inner {
                list.try_reserve(1).map_err(out_of_memory)?;
            }
            let (position, original) = points.found(note, note.span(id), shift);
            list.push(Link {
                link,
                original,
                shown,
                position,
            });
        }
        let end = points.point(note.span(id).end);
        let position = Position { start, end };
        for block in metadata.block_ids.iter_mut().skip(ids_before) {
            block.position = position;
        }
        let kind = match note.kind(id) {
            Kind::Frontmatter if !has_all => SectionKind::Yaml,
            Kind::Frontmatter => {
                let yaml = note.first_child(id).map_or("", |yaml| note.source(yaml));
                let place = note.first_child(id).map_or(0..0, |yaml| note.span(yaml));
                let found = properties(source, place, yaml::BUDGET, &mut Steps::default())?;
                let (properties, links) = match found {
                    Ok((properties, links)) => (Ok(properties), links),
                    Err(reason) => (Err(reason), Vec::new()),
                };
                metadata.frontmatter_links = links;
                metadata.frontmatter = Some(Frontmatter {
                    position,
                    yaml,
                    properties,
                });
                SectionKind::Yaml
            }
            Kind::IndentedCode | Kind::FencedCode => SectionKind::Code,
            Kind::Heading(_) if !has_all => SectionKind::Heading,
            Kind::Heading(level) => {
                metadata.headings.push(Heading {
                    heading: note.content(id),
                    level,
                    position,
                });
                SectionKind::Heading
            }
            Kind::ThematicBreak => SectionKind::ThematicBreak,
            Kind::Definition => SectionKind::Definition,
            Kind::Quote => SectionKind::Quote,
            Kind::Callout(_) => SectionKind::Callout,
            Kind::List { .. } => SectionKind::List,
            Kind::Table => SectionKind::Table,
            Kind::Html => SectionKind::Html,
            Kind::Comment => SectionKind::Comment,
            Kind::MathBlock => SectionKind::Math,
            Kind::FootnoteDefinition => SectionKind::FootnoteDefinition,
            _ => SectionKind::Paragraph,
        };
        metadata.sections.push(Section { kind, position });
    }
    metadata.links.append(&mut inner_links);
    metadata.embeds.append(&mut inner_embeds);
    metadata.tags.append(&mut inner_tags);
    if let Some(last) = metadata
        .sections
        .last()
        .filter(|_| !footnotes.all.is_empty())
    {
        // An id below that names a block counts too, although it is no section, by
        // `footnotes/boundary-note-definition-then-block-id-alone`.
        let end = note.children(note.root()).last();
        let end = end.map_or(last.position.end, |id| points.position(note, id).end);
        let below = Point {
            line: end.line + 1,
            column: 0,
            ..end
        };
        let position = Position {
            start: below,
            end: below,
        };
        for kind in [SectionKind::FootnoteText, SectionKind::FootnoteElement] {
            metadata.sections.try_reserve(1).map_err(out_of_memory)?;
            metadata.sections.push(Section { kind, position });
        }
        if let Some((_, id)) = of_footnotes {
            metadata.block_ids.try_reserve(1).map_err(out_of_memory)?;
            metadata.block_ids.push(BlockId {
                id: note.source(id).trim_start_matches('^'),
                block: Named::Section(metadata.sections.len() - 1),
                position,
            });
        }
    }
    // An item can go on after one that is in it.
    of_items.sort_unstable_by_key(|it| (it.position.start.byte, it.id.as_ptr()));
    metadata.block_ids.extend(of_items);
    // Of several ids of a section only the last is in `blocks`, by `block-ids/boundary-caret-two-in-one-quote`, but of those
    // of an item only the first, by a capture that is not in the corpus yet.
    metadata.block_ids.dedup_by(|next, first| {
        let is_same = next.block == first.block;
        if is_same && matches!(next.block, Named::Section(_)) {
            *first = *next;
        }
        is_same
    });
    let mut paths = Vec::new();
    paths
        .try_reserve_exact(links + embeds + metadata.frontmatter_links.len())
        .map_err(out_of_memory)?;
    let named = metadata.links.iter().chain(&metadata.embeds);
    let named = named.map(|link| &*link.link);
    let of_properties = metadata.frontmatter_links.iter().map(|link| &*link.link);
    paths.extend(named.chain(of_properties).map(wikilink::path));
    paths.sort_unstable();
    for same in paths.chunk_by(|a, b| a == b) {
        let link = same.first().copied().unwrap_or_default();
        let (list, name) = match resolver.file(path, link) {
            Some(file) => (&mut metadata.resolved_links, file),
            None => {
                let mut name = String::new();
                // By `note-links/boundary-encoded-slash-and-hash` and `links/link-extensions/other-extension`.
                let note = link.split_at_checked(link.len().saturating_sub(3));
                let note = note.filter(|(name, ending)| {
                    ending.eq_ignore_ascii_case(".md") && !name.is_empty() && !name.ends_with('/')
                });
                wikilink::push(&mut name, note.map_or(link, |(note, _)| note))?;
                (&mut metadata.unresolved_links, name)
            }
        };
        list.try_reserve(1).map_err(out_of_memory)?;
        list.push((name, offset(same.len())));
    }
    // Links that say different things can lead to the same file.
    for list in [&mut metadata.resolved_links, &mut metadata.unresolved_links] {
        list.sort_unstable();
        list.dedup_by(|next, first| {
            let is_same = next.0 == first.0;
            first.1 += if is_same { next.1 } else { 0 };
            is_same
        });
    }
    Ok(metadata)
}

/// How many bytes are looked at for the properties of a note that is only YAML, and why it has none. For tests that the
/// time grows linearly, so there is no limit on the bytes, which would hide it.
#[doc(hidden)]
pub fn count_for_yaml(yaml: &str) -> Result<(Option<NoProperties>, u64), Refusal> {
    let mut steps = Steps::default();
    let budget = yaml::Budget {
        steps: u64::MAX,
        steps_per_byte: 0,
        ..yaml::BUDGET
    };
    let reason = properties(yaml, 0..yaml.len(), budget, &mut steps)?.err();
    Ok((reason, steps.count()))
}

type Found<'s> = Result<(Properties<'s>, Vec<PropertyLink>), NoProperties>;

/// Whatever is wrong with them, only a lack of memory concerns the note.
fn properties<'s>(
    source: &'s str,
    yaml: Range<usize>,
    budget: yaml::Budget,
    steps: &mut Steps,
) -> Result<Found<'s>, Refusal> {
    let most_in_links = MOST_IN_LINKS + TIMES_IN_LINKS * yaml.len();
    let reason = |stop| match stop {
        Stop::Malformed => Ok(Err(NoProperties::Malformed)),
        Stop::TooLarge => Ok(Err(NoProperties::TooLarge)),
        Stop::OutOfMemory => Err(Refusal::OutOfMemory),
    };
    let properties = match yaml::read(source, yaml, budget, steps) {
        Ok(properties) => properties,
        Err(stop) => return reason(stop),
    };
    if properties.iter().len() == 0 {
        return Ok(Err(NoProperties::Nothing));
    }
    let mut links = PropertyLinks {
        key: String::new(),
        rest: most_in_links,
        found: Vec::new(),
        steps,
    };
    if let Err(stop) = links.find(&properties) {
        return reason(stop);
    }
    let links = links.found;
    Ok(Ok((properties, links)))
}

/// The links in properties.
struct PropertyLinks<'b> {
    key: String,
    /// How many more bytes there can be. The same long key can be in many.
    rest: usize,
    found: Vec<PropertyLink>,
    steps: &'b mut Steps,
}

impl PropertyLinks<'_> {
    fn find(&mut self, properties: &Properties) -> Result<(), Stop> {
        // What is left of each value that has others, with the length of its key.
        let mut open = Vec::new();
        open.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
        open.push((0, Inside::Mapping(properties.iter())));
        while let Some((length, rest)) = open.last_mut() {
            self.key.truncate(*length);
            if *length > 0 {
                yaml::push(&mut self.key, ".")?;
            }
            let value = match rest {
                Inside::List(items) => items.next().map(|(at, item)| {
                    push_digits(&mut self.key, at)?;
                    Ok(item)
                }),
                Inside::Mapping(entries) => entries.next().map(|(key, value)| {
                    let key = key.text().unwrap_or_default();
                    self.steps.add(key.len());
                    yaml::push(&mut self.key, key)?;
                    Ok(value)
                }),
            };
            self.steps.add(1);
            if self.steps.are_too_many() {
                return Err(Stop::TooLarge);
            }
            let Some(value) = value.transpose()? else {
                open.pop();
                continue;
            };
            let inside = match value.data() {
                Data::Text(text) => {
                    let link = whole_link(text, self.steps).map_err(|_| Stop::OutOfMemory)?;
                    if let Some([link, shown]) = link {
                        self.push(text, link, shown, value.span())?;
                    }
                    continue;
                }
                Data::List(items) => Inside::List(items.enumerate()),
                Data::Mapping(entries) => Inside::Mapping(entries),
                _ => continue,
            };
            open.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
            open.push((self.key.len(), inside));
        }
        Ok(())
    }

    fn push(
        &mut self,
        text: &str,
        link: String,
        shown: String,
        span: Range<usize>,
    ) -> Result<(), Stop> {
        let bytes = self.key.len() + text.len() + link.len() + shown.len();
        self.rest = self.rest.checked_sub(bytes).ok_or(Stop::TooLarge)?;
        let own = |text: &str| {
            let mut own = String::new();
            yaml::push(&mut own, text).map(|()| own)
        };
        let link = PropertyLink {
            key: own(&self.key)?,
            link,
            original: own(text)?,
            shown,
            span,
        };
        let room = self.found.try_reserve(1);
        room.map_err(|_| Stop::OutOfMemory)?;
        self.found.push(link);
        Ok(())
    }
}

enum Inside<'a> {
    List(std::iter::Enumerate<List<'a>>),
    Mapping(Mapping<'a>),
}

fn push_digits(text: &mut String, number: usize) -> Result<(), Stop> {
    let mut unit = 1;
    while number / unit > 9 {
        unit *= 10;
    }
    while unit > 0 {
        let digit = char::from_digit(offset(number / unit % 10), 10).unwrap_or_default();
        yaml::push(text, digit.encode_utf8(&mut [0; 4]))?;
        unit /= 10;
    }
    Ok(())
}

/// If all of a text is a link, as `links/link-properties/text-with-more` and `embed` are not. Obsidian does not read it like
/// the text of a note: nothing in it is an escape, an entity or a mark, and brackets need no pairs. By captures that are not
/// in the corpus yet.
fn whole_link(text: &str, steps: &mut Steps) -> Result<Option<[String; 2]>, Refusal> {
    let is_wikilink = text.starts_with("[[") && text.ends_with("]]") && text.len() > "[[]]".len();
    let mut own = [String::new(), String::new()];
    let found = if is_wikilink {
        steps.add(text.len());
        let Wikilink { link, shown, .. } = Wikilink::read(text)?;
        [link, shown]
    } else {
        let Some((shown, address)) = markdown_link(text, steps) else {
            return Ok(None);
        };
        let Some(address) = file_in_vault(address)? else {
            return Ok(None);
        };
        [address.into(), shown.into()]
    };
    for (own, text) in own.iter_mut().zip(found) {
        match text {
            Cow::Owned(text) => *own = text,
            Cow::Borrowed(text) => wikilink::push(own, text)?,
        }
    }
    Ok(Some(own))
}

/// The text and the address, if all of it is `[text](address "title")`. The first `](` counts with which it is one.
fn markdown_link<'t>(text: &'t str, steps: &mut Steps) -> Option<(&'t str, &'t str)> {
    let inside = text.strip_prefix('[')?.strip_suffix(')')?;
    let inside = inside.trim_end_matches(is_white_space);
    let line = inside.find(['\n', '\r', '\u{2028}', '\u{2029}']);
    steps.add(text.len());
    for (at, _) in inside.match_indices("](") {
        // What is before the address is on one line.
        if steps.are_too_many() || line.is_some_and(|line| line < at) {
            return None;
        }
        let (shown, rest) = inside.split_at_checked(at)?;
        let rest = rest.get("](".len()..)?.trim_start_matches(is_white_space);
        if let Some(bracketed) = rest.strip_prefix('<') {
            let end = bracketed.find('>');
            steps.add(end.unwrap_or(bracketed.len()));
            let (address, title) = bracketed.split_at_checked(end.unwrap_or_default())?;
            if end.is_some() && is_title(title.get(1..)?, steps) {
                return Some((shown, address));
            }
        }
        let end = rest.find(is_white_space).unwrap_or(rest.len());
        steps.add(end + 1);
        let (address, title) = rest.split_at_checked(end)?;
        if !address.contains('"') && is_title(title, steps) {
            return Some((shown, address));
        }
    }
    None
}

/// Whether that can be behind an address: nothing, or white space and one word, or a text in quotes or in `(…)`.
fn is_title(text: &str, steps: &mut Steps) -> bool {
    let title = text.trim_start_matches(is_white_space);
    if title.is_empty() || title.len() == text.len() {
        return text.is_empty();
    }
    let word = title.find(is_white_space).unwrap_or(title.len());
    steps.add(text.len() - title.len() + word);
    let end = match title.chars().next() {
        Some(mark @ ('"' | '\'')) => mark,
        Some('(') => ')',
        _ => return word == title.len(),
    };
    let quoted = title.get(1..).and_then(|inside| inside.find(end));
    steps.add(quoted.unwrap_or(title.len()));
    word == title.len() || quoted.is_some_and(|at| at + 2 == title.len())
}

/// Where it leads, and its text. None if that is out of the vault.
fn link<'s>(note: &Document<'s>, id: NodeId) -> Result<Option<[Cow<'s, str>; 2]>, Refusal> {
    if matches!(note.kind(id), Kind::Wikilink | Kind::Embed) {
        let Wikilink { link, shown, .. } = Wikilink::of(note, id)?;
        return Ok(Some([link, shown]));
    }
    let text = |kind| part(note, id, kind).map_or(Ok(String::new()), |part| meaning(note, part));
    let address = text(Kind::Destination)?;
    let address = if note.kind(id) == Kind::Image {
        file_in_vault(&address)?
    } else {
        in_vault(&address)?
    };
    let Some(address) = address else {
        return Ok(None);
    };
    let shown = match note.kind(id) {
        Kind::Image => text(Kind::Alt)?.into(),
        _ => shown(note, id)?,
    };
    Ok(Some([address.into(), shown]))
}

/// From captures, see "Rules worth knowing" in `plans/ofm-parser-design.md`.
fn add_list_items(
    note: &Document,
    items: &mut Vec<ListItem>,
    points: &mut Points,
    first_lines: &[FirstLine],
) -> Result<(), Refusal> {
    let is_item = |id: &NodeId| note.kind(*id) == Kind::Item;
    let ids = || note.walk().filter(is_item);
    items
        .try_reserve_exact(ids().count())
        .map_err(|_| Refusal::OutOfMemory)?;
    // The items around the last one, and that one, each with where its own lists start.
    let mut open: Vec<(NodeId, ListItem, Option<usize>)> = Vec::new();
    for id in ids() {
        let list = note.parent(id).unwrap_or(note.root());
        let start = points.point(start_of_item(note, id, first_lines));
        let mut before = None;
        while let Some((last, item, _)) = open.last() {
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
            // What starts there and is in no other item is one of them.
            (None, Some((_, item, Some(lists)))) if note.span(list).start >= *lists => {
                line(item.position.start)
            }
            _ => -line(start).max(1),
        };
        let position = Position { start, end: start };
        let mark = note.first_child(id);
        let mark = mark.filter(|it| note.kind(*it) == Kind::TaskMark);
        let item = ListItem {
            position,
            parent,
            task: mark.and_then(|it| note.source(it).chars().next()),
        };
        items.push(item);
        open.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
        open.push((id, item, own_lists(note, id).map(|it| it.start)));
    }
    // One after the other, because going back and forth would take long.
    let source = note.source(note.root());
    for (id, item) in ids().zip(items) {
        let at = end_of_item(note, id);
        let mut end = points.point(at);
        // The item itself ends in the right place, by malformed-start-marks-two-before-one-item and -item-with-paragraph.
        let (start, whole) = (note.span(id).start, note.span(id).end);
        let line = FirstLine::find(first_lines, start);
        if let Some(line) = line.filter(|line| at != whole || line.block < start) {
            end = points.moved_back(source, at, Some(&line.shift)).0;
        }
        item.position.end = end;
    }
    Ok(())
}

/// The budget of lines keeps it far below the largest.
fn line(point: Point) -> i32 {
    i32::try_from(point.line).unwrap_or(i32::MAX)
}

/// The lists that an item has at its end, all that stand there together.
struct OwnLists {
    start: usize,
    /// Where the block before them ends, if there is one.
    end_before: Option<usize>,
}

/// An item with only one part has none, but the box of a task is a part. By captures that are not in the corpus yet.
fn own_lists(note: &Document, item: NodeId) -> Option<OwnLists> {
    let is_list = |id: NodeId| matches!(note.kind(id), Kind::List { .. });
    let mut before = None;
    let mut first = None;
    let mut count = 0;
    for id in note.children(item) {
        count += 1;
        if is_list(id) {
            first = first.or(Some(id));
        } else {
            before = Some(id);
            first = None;
        }
    }
    let first = first.filter(|_| count > 1)?;
    let block = before.filter(|id| note.kind(*id) != Kind::TaskMark);
    Some(OwnLists {
        start: note.span(first).start,
        end_before: block.map(|id| note.span(id).end),
    })
}

/// That of what is before its own lists. Otherwise that of its last block, if it has several, and that of the item in the
/// tree, if it has one or none. The box of a task counts for one, but is in the paragraph if one follows. That is by captures
/// that are not in the corpus yet.
fn end_of_item(note: &Document, item: NodeId) -> usize {
    let whole = note.span(item).end;
    if let Some(lists) = own_lists(note, item) {
        return lists.end_before.unwrap_or(whole);
    }
    let mut kinds = note.children(item).map(|id| note.kind(id));
    let is_one = matches!(
        (kinds.next(), kinds.next()),
        (Some(Kind::TaskMark), Some(Kind::Paragraph))
    );
    let mut blocks = note.children(item).skip(1 + usize::from(is_one));
    blocks.next().map_or(whole, |second| {
        note.span(blocks.last().unwrap_or(second)).end
    })
}

const TWO_MARKS: &str = "\u{feff}\u{feff}";
const COMMENT: &str = "%%";

/// The first line of a list, a quote or a footnote that something is right in front of, and how far all that is found in it is too far
/// at the front, but not that block itself. By captures that are not in the corpus yet, and the first by
/// `byte-order-mark/malformed-marks-two-before-list`:
///
/// - Of two byte order marks at the start, the second counts, but not there.
/// - Nor do the `%%` that end a comment on the line where the block starts.
struct FirstLine {
    /// Where the block starts.
    block: usize,
    shift: Shift,
}

impl FirstLine {
    /// All of them, in their order.
    fn all(note: &Document) -> Result<Vec<Self>, Refusal> {
        let source = note.source(note.root());
        let end_of_line = |start: usize| {
            let rest = source.get(start..).unwrap_or_default();
            start + rest.find(['\n', '\r']).unwrap_or(rest.len())
        };
        let end_behind_marks = if source.starts_with(TWO_MARKS) {
            end_of_line(TWO_MARKS.len())
        } else {
            0
        };
        let mut all: Vec<Self> = Vec::new();
        for id in note.walk() {
            let block = note.span(id).start;
            let is_other = matches!(
                note.kind(id),
                Kind::List { .. } | Kind::Quote | Kind::Callout(_) | Kind::FootnoteDefinition
            );
            if !is_other || all.last().is_some_and(|last| last.has(block)) {
                continue;
            }
            let before = source.get(..block).unwrap_or_default();
            let shift = if block < end_behind_marks {
                Shift {
                    line: TWO_MARKS.len()..end_behind_marks,
                    length: 1,
                }
            } else if before.ends_with(COMMENT) {
                Shift {
                    line: block - COMMENT.len()..end_of_line(block),
                    length: COMMENT.len(),
                }
            } else {
                continue;
            };
            all.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            all.push(Self { block, shift });
        }
        Ok(all)
    }

    fn has(&self, place: usize) -> bool {
        (self.block..self.shift.line.end).contains(&place)
    }

    fn find(all: &[Self], place: usize) -> Option<&Self> {
        let after = all.partition_point(|it| it.block <= place);
        let last = all.get(after.checked_sub(1)?)?;
        last.has(place).then_some(last)
    }
}

/// Where Obsidian has the start of the item. All before that is ASCII.
fn start_of_item(note: &Document, item: NodeId, first_lines: &[FirstLine]) -> usize {
    let start = note.span(item).start;
    let line = FirstLine::find(first_lines, start).filter(|line| line.block < start);
    start - line.map_or(0, |line| line.shift.length)
}

/// Obsidian's mistake in the first line of a comment that is a block: all that it finds there is too far at the front, by the marks and
/// the spaces before them. By captures that are not in the corpus yet. The tree has the right places.
struct Shift {
    line: Range<usize>,
    /// What is before the text, all of it ASCII.
    length: usize,
}

impl Shift {
    /// `around` is that of what the comment is in.
    fn of(note: &Document, id: NodeId, around: Option<&Self>) -> Option<Self> {
        let is_block = |id| {
            matches!(
                note.kind(id),
                Kind::Document
                    | Kind::Quote
                    | Kind::Item
                    | Kind::CalloutTitle
                    | Kind::CalloutContent
                    | Kind::FootnoteDefinition
            )
        };
        if note.kind(id) != Kind::Comment || !note.parent(id).is_some_and(is_block) {
            return None;
        }
        let start = note.span(id).start;
        let text = note.source(id);
        let line = text.split(['\n', '\r']).next().unwrap_or_default();
        let marks = line.trim_start_matches(' ');
        let around = around.filter(|it| it.line.contains(&start));
        Some(Self {
            line: around.map_or(start, |it| it.line.start)..start + line.len(),
            length: line.len() - marks.len() + COMMENT.len() + around.map_or(0, |it| it.length),
        })
    }

    /// Also returns 1 if it is in the middle of a character of two UTF-16 units, and then the place is that of the character.
    fn move_back(&self, source: &str, at: usize) -> (usize, u32) {
        if !self.line.contains(&at) && at != self.line.end {
            return (at, 0);
        }
        let before = source.get(self.line.start..at).unwrap_or_default();
        let mut units = 0;
        let start = before.char_indices().rev().find(|(_, it)| {
            units += it.len_utf16();
            units >= self.length
        });
        let more = offset(units.saturating_sub(self.length));
        (self.line.start + start.map_or(0, |(at, _)| at), more)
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

    /// Where Obsidian finds something, and what stands there.
    fn found(
        &mut self,
        note: &Document<'s>,
        span: Range<usize>,
        shift: Option<&Shift>,
    ) -> (Position, &'s str) {
        let source = note.source(note.root());
        let (start, first) = self.moved_back(source, span.start, shift);
        let (end, last) = self.moved_back(source, span.end, shift);
        let position = Position { start, end };
        (position, source.get(first..last).unwrap_or_default())
    }

    /// Also returns the byte of the character that it is in.
    fn moved_back(&mut self, source: &str, at: usize, shift: Option<&Shift>) -> (Point, usize) {
        let (at, more) = shift.map_or((at, 0), |shift| shift.move_back(source, at));
        let mut point = self.point(at);
        point.column += more;
        point.offset += more;
        (point, at)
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
