//! What the parts of links mean: their addresses, titles and labels, and the text that they show.

use crate::chars::is_white_space;
use crate::entity::{self, Rules};
use crate::html::size;
use crate::source::{Steps, lines};
use crate::wikilink::{Wikilink, normal, push};
use crate::{Document, Kind, NodeId, Refusal};
use std::borrow::Cow;

/// The text of a [`Kind::Destination`], a [`Kind::Title`], a [`Kind::Alt`] or a [`Kind::Label`], with what its
/// escapes and entities stand for.
pub(crate) fn meaning(note: &Document, part: NodeId) -> Result<String, Refusal> {
    let mut meaning = String::new();
    each_meant(note, part, &mut |text| {
        push(&mut meaning, text).map(|()| true)
    })?;
    Ok(meaning)
}

/// Takes the next part of a text, and says whether it needs more of them.
type Take<'t> = dyn FnMut(&str) -> Result<bool, Refusal> + 't;

fn each_meant(note: &Document, part: NodeId, take: &mut Take) -> Result<bool, Refusal> {
    for id in note.children(part) {
        if !take_meaning(note, id, take)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Of a text, an escape or an entity. Others have none.
fn take_meaning(note: &Document, id: NodeId, take: &mut Take) -> Result<bool, Refusal> {
    let source = note.source(id);
    let text = match note.kind(id) {
        Kind::Text | Kind::Tag => source,
        Kind::Escape => source.get(1..).unwrap_or_default(),
        Kind::Entity => {
            // An address has none without `;`, where both rules are the same.
            let found = entity::find(source, Rules::Text, &mut Steps::default());
            let characters = found.into_iter().flat_map(|(_, it)| it.characters());
            for character in characters {
                if !take(character.encode_utf8(&mut [0; 4]))? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        _ => return Ok(true),
    };
    for (line, is_ended) in lines(text) {
        if !take(line)? || (is_ended && !take("\n")?) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The child of this kind, which a link has after its text.
pub(crate) fn part(note: &Document, id: NodeId, kind: Kind) -> Option<NodeId> {
    note.children(id).find(|id| note.kind(*id) == kind)
}

/// Whether it leads out of the vault: with a `:`, but not behind `./` or `../`, by captures that are not in the corpus yet.
fn has_scheme(address: &str) -> bool {
    address.contains(':') && !address.starts_with("./") && !address.starts_with("../")
}

/// What an address in the vault says, in the form that wikilinks have. None if it leads out of the vault: with a
/// `:`, see [`has_scheme`], or if there is nothing in it, or if a `%` in it is wrong.
///
/// The first is by `commonmark/links/918b44fcf3` alone, where `foo):` is no scheme that anyone knows, and by all
/// those that are one. The others are by `note-links/malformed-empty-target` and
/// `links/malformed-link-percent-in-destination`.
pub(crate) fn in_vault(address: &str) -> Result<Option<String>, Refusal> {
    let mut decoded = String::new();
    if address.is_empty() || has_scheme(address) || !decode(address, &mut decoded)? {
        return Ok(None);
    }
    if let Cow::Owned(normal) = normal(&decoded)? {
        decoded = normal;
    }
    trim(&mut decoded);
    Ok(Some(decoded))
}

/// The same for a picture. One with a wrong `%` is taken as it is written: `![x](100%.png)` shows that file, though a link with
/// one leads out of the vault. That it does so without such a file too is a guess.
pub(crate) fn file_in_vault(address: &str) -> Result<Option<String>, Refusal> {
    let found = in_vault(address)?;
    if found.is_some() || address.is_empty() || has_scheme(address) {
        return Ok(found);
    }
    let mut written = String::new();
    push(&mut written, &normal(address)?)?;
    trim(&mut written);
    Ok(Some(written))
}

/// Without the white space around it, also that of an entity or of `%20`, by captures that are not in the corpus yet.
pub(crate) fn trim(text: &mut String) {
    text.truncate(text.trim_end_matches(is_white_space).len());
    let blank = text.len() - text.trim_start_matches(is_white_space).len();
    text.drain(..blank);
}

/// As JavaScript's `decodeURI`: `%2F` and the like stay, by `note-links/boundary-encoded-slash-and-hash`. It is
/// false if one is wrong.
fn decode(address: &str, all: &mut String) -> Result<bool, Refusal> {
    let mut parts = address.split('%');
    push(all, parts.next().unwrap_or_default())?;
    // The bytes of a character that has more than one.
    let mut character = [0; 4];
    let mut length = 0;
    for part in parts {
        let digits = part
            .get(..2)
            .filter(|it| it.bytes().all(|it| it.is_ascii_hexdigit()));
        let byte = digits.and_then(|digits| u8::from_str_radix(digits, 16).ok());
        let (Some(byte), Some(place)) = (byte, character.get_mut(length)) else {
            return Ok(false);
        };
        *place = byte;
        length += 1;
        let rest = part.get(2..).unwrap_or_default();
        match std::str::from_utf8(character.get(..length).unwrap_or_default()) {
            Ok(text) if text.contains(|it| ";/?:@&=+$,#".contains(it)) => {
                push(all, "%")?;
                push(all, digits.unwrap_or_default())?;
                length = 0;
            }
            Ok(text) => {
                push(all, text)?;
                length = 0;
            }
            // More of its bytes can follow, but nothing else.
            Err(error) if error.error_len().is_none() && rest.is_empty() => continue,
            Err(_) => return Ok(false),
        }
        push(all, rest)?;
    }
    Ok(length == 0)
}

/// The text that a page shows for a link, without its markup.
pub(crate) fn shown<'s>(note: &Document<'s>, link: NodeId) -> Result<Cow<'s, str>, Refusal> {
    let mut children = note.children(link);
    if let (Some(text), Some(next)) = (children.next(), children.next()) {
        let source = note.source(text);
        let is_line = note.kind(text) == Kind::Text && !source.contains(['\n', '\r']);
        if is_line && note.kind(next) == Kind::Destination {
            return Ok(source.into());
        }
    }
    let mut all = String::new();
    each_shown(note, link, &mut |text| push(&mut all, text).map(|()| true))?;
    // A line ending at its end is none of it, by captures that are not in the corpus yet.
    if all.ends_with('\n') {
        all.pop();
    }
    Ok(all.into())
}

/// Whether a link starts with a text that is the same as an address on the page, in which only `&` is escaped. Behind it can be
/// anything that is no text. An entity or an escape is none, nor is what is behind a comment, and without strict line breaks what is
/// behind a line ending. By captures that are not in the corpus yet.
pub(crate) fn shows(note: &Document, link: NodeId, address: &str, is_strict: bool) -> bool {
    let is_comment = |id: &NodeId| note.kind(*id) == Kind::Comment;
    let mut parts = note.children(link).skip_while(is_comment).peekable();
    let Some(text) = parts.next_if(|id| note.kind(*id) == Kind::Text) else {
        return address.is_empty() && parts.all(|id| note.kind(id).is_part());
    };
    let text = note.source(text);
    let line = text.split(['\n', '\r']).next().unwrap_or_default();
    // If the line ending is the first thing, there is a text, but it is not the same as no address.
    if line.is_empty() || (is_strict && line.len() < text.len()) {
        return false;
    }
    let mut rest = address;
    for part in line.split_inclusive('&') {
        let plain = part.strip_suffix('&').unwrap_or(part);
        let after = rest.strip_prefix(plain);
        let after = match after {
            Some(after) if plain.len() < part.len() => after.strip_prefix("&amp;"),
            after => after,
        };
        let Some(after) = after else {
            return false;
        };
        rest = after;
    }
    rest.is_empty()
}

/// Of one in the vault its address, and of others the text without the size.
fn take_image(note: &Document, id: NodeId, take: &mut Take) -> Result<bool, Refusal> {
    let address = part(note, id, Kind::Destination);
    let address = address.map_or(Ok(String::new()), |it| meaning(note, it))?;
    if let Some(file) = file_in_vault(&address)? {
        return take(&file);
    }
    let alt = part(note, id, Kind::Alt).map_or(Ok(String::new()), |it| meaning(note, it))?;
    // White space before the `|` stays here, by a capture that is not in the corpus yet.
    let text = match size(&alt) {
        (_, Some(_)) => alt.rsplit_once('|').map_or("", |(text, _)| text),
        _ => &alt,
    };
    take(text)
}

/// Without the spaces before a line ending, by captures that are not in the corpus yet. A tab stays.
fn take_text(text: &str, take: &mut Take) -> Result<bool, Refusal> {
    for (line, is_ended) in lines(text) {
        let line = if is_ended {
            line.trim_end_matches(' ')
        } else {
            line
        };
        if !take(line)? || (is_ended && !take("\n")?) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn each_shown(note: &Document, link: NodeId, take: &mut Take) -> Result<bool, Refusal> {
    let mut above = std::iter::successors(note.parent(link), |id| note.parent(*id));
    // There, those within have their text in place, by a capture that is not in the corpus yet.
    let is_in_footnote = above.any(|id| note.kind(id) == Kind::InlineFootnote);
    let mut next = note.first_child(link);
    while let Some(id) = next {
        let kind = note.kind(id);
        let is_text = kind == Kind::Reference && note.definition(id).is_none();
        let goes_on = match kind {
            Kind::Wikilink => take(&Wikilink::of(note, id)?.shown)?,
            // Where it leads and not its text, by captures that are not in the corpus yet.
            Kind::Embed => take(&Wikilink::of(note, id)?.link)?,
            Kind::Image | Kind::ImageReference => take_image(note, id, take)?,
            Kind::HardBreak => take("\n")?,
            _ if is_text => take("[")?,
            Kind::Text => take_text(note.source(id), take)?,
            _ => take_meaning(note, id, take)?,
        };
        if !goes_on {
            return Ok(false);
        }
        // All of a footnote is elsewhere on the page.
        let is_hidden = matches!(
            kind,
            Kind::Comment | Kind::InlineHtml | Kind::Image | Kind::ImageReference
        );
        let is_link = matches!(kind, Kind::Wikilink | Kind::Embed);
        let is_hidden = is_hidden || (kind == Kind::InlineFootnote && !is_in_footnote);
        let has_more = !is_hidden && !is_link && !kind.is_part();
        next = note.first_child(id).filter(|_| has_more);
        let mut last = next.is_none().then_some(id);
        while let Some(id) = last.filter(|id| *id != link) {
            if note.kind(id) == Kind::Reference && note.definition(id).is_none() {
                let label = part(note, id, Kind::Label);
                let goes_on = take("]")?
                    && label.map_or(Ok(true), |label| {
                        Ok(take("[")? && each_meant(note, label, take)? && take("]")?)
                    })?;
                if !goes_on {
                    return Ok(false);
                }
            }
            next = note.next_sibling(id);
            last = note.parent(id).filter(|_| next.is_none());
        }
    }
    Ok(true)
}
