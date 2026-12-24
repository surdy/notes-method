//! What the parts of links mean: their addresses, titles and labels, and the text that they show.

use crate::entity::{self, Rules};
use crate::source::{Steps, lines};
use crate::wikilink::{normal, push};
use crate::{Document, Kind, NodeId, Refusal};
use std::borrow::Cow;

/// The text of a [`Kind::Destination`], a [`Kind::Title`], a [`Kind::Alt`] or a [`Kind::Label`], with what its
/// escapes and entities stand for.
pub(crate) fn meaning(note: &Document, part: NodeId) -> Result<String, Refusal> {
    let mut meaning = String::new();
    for id in note.children(part) {
        push_meaning(&mut meaning, note, id)?;
    }
    Ok(meaning)
}

/// Of a text, an escape or an entity. Others have none.
fn push_meaning(all: &mut String, note: &Document, id: NodeId) -> Result<(), Refusal> {
    let source = note.source(id);
    let text = match note.kind(id) {
        Kind::Text => source,
        Kind::Escape => source.get(1..).unwrap_or_default(),
        Kind::Entity => {
            // An address has none without `;`, where both rules are the same.
            let found = entity::find(source, Rules::Text, &mut Steps::default());
            let characters = found.into_iter().flat_map(|(_, it)| it.characters());
            for character in characters {
                push(all, character.encode_utf8(&mut [0; 4]))?;
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    for (line, is_ended) in lines(text) {
        push(all, line)?;
        push(all, if is_ended { "\n" } else { "" })?;
    }
    Ok(())
}

/// The child of this kind, which a link has after its text.
pub(crate) fn part(note: &Document, id: NodeId, kind: Kind) -> Option<NodeId> {
    note.children(id).find(|id| note.kind(*id) == kind)
}

/// What an address in the vault says, in the form that wikilinks have. None if it leads out of the vault: with a
/// `:`, or if there is nothing in it, or if a `%` in it is wrong.
///
/// The first is by `commonmark/links/918b44fcf3` alone, where `foo):` is no scheme that anyone knows, and by all
/// those that are one. The others are by `note-links/malformed-empty-target` and
/// `links/malformed-link-percent-in-destination`.
pub(crate) fn in_vault(address: &str) -> Result<Option<String>, Refusal> {
    let mut decoded = String::new();
    if address.is_empty() || address.contains(':') || !decode(address, &mut decoded)? {
        return Ok(None);
    }
    if let Cow::Owned(normal) = normal(&decoded)? {
        decoded = normal;
    }
    Ok(Some(decoded))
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
