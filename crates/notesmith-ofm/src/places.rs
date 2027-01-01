//! Where a note says to which file a link leads, for whoever changes that.

use crate::address::{file_in_vault, in_vault, meaning, part};
use crate::wikilink::{Wikilink, path};
use crate::{Document, Kind, NodeId, Refusal};
use std::ops::Range;

/// A link, an embed or a definition that leads to a file of the vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPlace {
    /// The part of the note that names the file, without a `#` and what is behind it, and without brackets around it.
    pub range: Range<usize>,
    /// What it says, as a [`Resolver`](crate::Resolver) is asked for it.
    pub file: String,
    /// Whether it is an address of Markdown, as in `[a](b%20c.md)`, and not `[[b c]]`.
    pub is_address: bool,
}

/// All of them, in the order of the note, also those in comments `%%`. Not those that lead to the note itself, and none in code, formulas, HTML
/// or `<!-- -->`, which are no links.
pub fn link_places(note: &Document) -> Result<Vec<LinkPlace>, Refusal> {
    let mut places = Vec::new();
    for id in note.walk() {
        let place = match note.kind(id) {
            Kind::Wikilink | Kind::Embed => of_wikilink(note, id)?,
            Kind::Link | Kind::Image | Kind::Definition => of_address(note, id)?,
            _ => None,
        };
        let Some(place) = place.filter(|it| !it.file.is_empty()) else {
            continue;
        };
        places.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
        places.push(place);
    }
    Ok(places)
}

fn of_wikilink(note: &Document, id: NodeId) -> Result<Option<LinkPlace>, Refusal> {
    let Some(target) = part(note, id, Kind::Target) else {
        return Ok(None);
    };
    let link = Wikilink::of(note, id)?.link;
    Ok(Some(LinkPlace {
        range: note.span(target),
        file: path(&link).to_string(),
        is_address: false,
    }))
}

fn of_address(note: &Document, id: NodeId) -> Result<Option<LinkPlace>, Refusal> {
    let Some(address) = part(note, id, Kind::Destination) else {
        return Ok(None);
    };
    let text = meaning(note, address)?;
    let file = match note.kind(id) {
        Kind::Image => file_in_vault(&text)?,
        _ => in_vault(&text)?,
    };
    let Some(file) = file else {
        return Ok(None);
    };
    let span = note.span(address);
    let end = start_of_part(note, address).unwrap_or(span.end);
    Ok(Some(LinkPlace {
        range: span.start..end,
        file: path(&file).to_string(),
        is_address: true,
    }))
}

/// Where the first `#` of an address stands, which can be an entity.
fn start_of_part(note: &Document, address: NodeId) -> Option<usize> {
    note.children(address).find_map(|id| {
        let (source, start) = (note.source(id), note.span(id).start);
        let at = match note.kind(id) {
            Kind::Entity => entity_is_sign(source).then_some(0),
            Kind::Escape => source.ends_with('#').then_some(0),
            _ => source.find('#'),
        };
        at.map(|at| start + at)
    })
}

fn entity_is_sign(source: &str) -> bool {
    let found = crate::entity::find(
        source,
        crate::entity::Rules::Text,
        &mut crate::source::Steps::default(),
    );
    found.is_some_and(|(_, it)| it.characters().eq(['#']))
}
