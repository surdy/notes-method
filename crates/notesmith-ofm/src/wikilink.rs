//! `[[target#heading|alias]]`, from the captures of Obsidian.

use crate::chars::is_white_space;
use crate::source::Steps;
use crate::{Document, Kind, NodeId, Refusal};
use std::borrow::Cow;
use std::ops::Range;
use unicode_normalization::char::{canonical_combining_class, decompose_canonical};
use unicode_normalization::{UnicodeNormalization, is_nfc};

/// Where the parts are in the text of a link. All of them can be empty.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Parts {
    pub(crate) target: Range<usize>,
    pub(crate) fragment: Option<Range<usize>>,
    pub(crate) alias: Option<Range<usize>>,
}

/// How long the link at the start of a line's rest is, with its brackets.
///
/// It ends at the first `]]`, and has no other `[[` before that. So a line of open links is read
/// once: each search ends where the next link could start.
pub(crate) fn length(text: &[u8], steps: &mut Steps) -> Option<usize> {
    let inside = text.strip_prefix(b"[[")?;
    let end = inside
        .windows(2)
        .position(|pair| matches!(pair, b"[[" | b"]]"));
    steps.add(end.unwrap_or(inside.len()));
    let end = end.filter(|end| *end > 0 && inside.get(*end) == Some(&b']'))?;
    Some(end + 4)
}

/// The parts of a link of this length.
pub(crate) fn parts(link: &str) -> Parts {
    let inside = trimmed(link, 2..link.len().saturating_sub(2));
    let text = link.get(inside.clone()).unwrap_or_default();
    // One at the start belongs to the target, even after spaces.
    let pipe = text.find('|').filter(|at| *at > 0);
    let alias = pipe.map(|at| trimmed(link, inside.start + at + 1..inside.end));
    let whole = trimmed(
        link,
        inside.start..pipe.map_or(inside.end, |at| inside.start + at),
    );
    // It may be there to keep a `|` out of the cells of a table. Obsidian drops it in any case.
    let is_escape = link.get(whole.clone()).unwrap_or_default().ends_with('\\');
    let whole = whole.start..whole.end - usize::from(is_escape);
    let hash = link.get(whole.clone()).unwrap_or_default().find('#');
    let hash = hash.map(|at| whole.start + at);
    Parts {
        target: whole.start..hash.unwrap_or(whole.end),
        fragment: hash.map(|at| at + 1..whole.end),
        alias,
    }
}

fn trimmed(text: &str, range: Range<usize>) -> Range<usize> {
    let inside = text.get(range.clone()).unwrap_or_default();
    let start = range.end - inside.trim_start_matches(is_white_space).len();
    let end = range.start + inside.trim_end_matches(is_white_space).len();
    start..end.max(start)
}

/// What a [`Kind::Wikilink`] or a [`Kind::Embed`] says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wikilink<'s> {
    /// The target with its fragment, as Obsidian writes it: see [`normal`].
    pub(crate) link: Cow<'s, str>,
    /// The text to show, as it stands in the note but for the `#`.
    pub(crate) shown: Cow<'s, str>,
    /// What the text would be without the alias, if there is one.
    pub(crate) hidden: Option<Cow<'s, str>>,
}

impl<'s> Wikilink<'s> {
    pub(crate) fn of(note: &Document<'s>, id: NodeId) -> Result<Self, Refusal> {
        let source = note.source(id);
        // Without the mark of an embed.
        let source = source.strip_prefix('!').unwrap_or(source);
        let start = note.span(id).end - source.len();
        let find = |kind| note.children(id).find(|child| note.kind(*child) == kind);
        let target = find(Kind::Target).map_or(0..0, |id| note.span(id));
        let end = find(Kind::Fragment).map_or(target.end, |id| note.span(id).end);
        let link = source
            .get(target.start.saturating_sub(start)..end.saturating_sub(start))
            .unwrap_or_default();
        let (shown, hidden) = match find(Kind::Alias) {
            Some(alias) => {
                let link = normal(link)?;
                let hidden = with_arrows(&link)?.map_or(link, Cow::Owned);
                (Cow::Borrowed(note.source(alias)), Some(hidden))
            }
            None => {
                // Here a backslash at the end stays.
                let inside = trimmed(source, 2..source.len().saturating_sub(2));
                let text = source.get(inside).unwrap_or_default();
                (with_arrows(text)?.map_or(text.into(), Cow::Owned), None)
            }
        };
        Ok(Self {
            link: normal(link)?,
            shown,
            hidden,
        })
    }
}

/// `note#one##two` as `note > one > two`, and nothing if there is no `#`.
fn with_arrows(link: &str) -> Result<Option<String>, Refusal> {
    if !link.contains('#') {
        return Ok(None);
    }
    let mut shown = String::new();
    for part in link.split('#').filter(|part| !part.is_empty()) {
        if !shown.is_empty() {
            push(&mut shown, " > ")?;
        }
        push(&mut shown, part)?;
    }
    Ok(Some(shown))
}

/// How Obsidian writes links and paths: in Unicode's form C, and with a space for each U+00A0.
pub(crate) fn normal(text: &str) -> Result<Cow<'_, str>, Refusal> {
    // The marks come first, because `is_nfc` sorts them too.
    if text.is_ascii() || has_many_marks(text) || (is_nfc(text) && !text.contains('\u{a0}')) {
        return Ok(text.into());
    }
    let mut normal = String::new();
    for character in normal_characters(text) {
        push(&mut normal, character.encode_utf8(&mut [0; 4]))?;
    }
    Ok(normal.into())
}

pub(crate) fn normal_characters(text: &str) -> impl Iterator<Item = char> {
    let space = |character| {
        if character == '\u{a0}' {
            ' '
        } else {
            character
        }
    };
    text.nfc().map(space)
}

/// More accents on one letter than any text has. Normalizing sorts them, in a list that is made
/// without asking for memory, so such a link stays as it is. For fewer, that is some hundred bytes.
fn has_many_marks(text: &str) -> bool {
    let mut marks = 0;
    text.chars().any(|character| {
        // One that is no mark itself can be made of them, such as U+0F73.
        decompose_canonical(character, |part| {
            let is_mark = canonical_combining_class(part) != 0;
            marks = if is_mark { marks + 1 } else { 0 };
        });
        marks > 30
    })
}

/// Adds to a text that can be as long as the note.
pub(crate) fn push(text: &mut String, more: &str) -> Result<(), Refusal> {
    text.try_reserve(more.len())
        .map_err(|_| Refusal::OutOfMemory)?;
    text.push_str(more);
    Ok(())
}

/// The part of a link that names a file, which is empty for a link to the note itself.
pub(crate) fn path(link: &str) -> &str {
    link.split_once('#').map_or(link, |(path, _)| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_at_the_first_brackets() {
        let check = |text: &str, expected: Option<&str>| {
            let found =
                length(text.as_bytes(), &mut Steps::default()).map(|length| &text[..length]);
            assert_eq!(found, expected, "{text}");
        };
        // wikilinks/boundary-bracket-inside, boundary-three-brackets, malformed-empty
        check("[[a]b]] c]]", Some("[[a]b]]"));
        check("[[[a]]]", Some("[[[a]]"));
        check("[[]]", None);
        check("[[ ]]", Some("[[ ]]"));
        check("[[a]", None);
        check("[[a", None);
        check("[[", None);
        check("[a]]", None);
        // in-link-text/wikilink--in-wikilink
        check("[[a|b [[c]] d]]", None);
    }

    #[test]
    fn has_parts() {
        let check = |link: &str, target, fragment, alias| {
            let parts = parts(link);
            let text = |range: Range<usize>| &link[range];
            assert_eq!(text(parts.target), target, "{link}");
            assert_eq!(parts.fragment.map(text), fragment, "{link}");
            assert_eq!(parts.alias.map(text), alias, "{link}");
        };
        check("[[a]]", "a", None, None);
        check("[[ a # b # c | d|e ]]", "a ", Some(" b # c"), Some("d|e"));
        check("[[#^id]]", "", Some("^id"), None);
        check("[[#]]", "", Some(""), None);
        check("[[a#|]]", "a", Some(""), Some(""));
        check("[[ ]]", "", None, None);
        // wikilinks/malformed-empty-parts, boundary-escaped-pipe, boundary-escaped
        check("[[|a]]", "|a", None, None);
        check("[[a\\|b]]", "a", None, Some("b"));
        check("[[a\\]]", "a", None, None);
        check("[[\\]]", "", None, None);
    }

    /// Ours, not Obsidian's.
    #[test]
    fn a_letter_with_very_many_marks_stays_as_it_is() {
        let marks = |count| format!("a\u{a0}{}", "\u{301}\u{323}".repeat(count));
        assert_eq!(normal(&marks(15)).unwrap().chars().nth(1), Some(' '));
        assert_eq!(normal(&marks(16)).unwrap(), marks(16));
        // The last that is normalized has 30, whatever they are written as.
        let accents = |count| format!("a\u{a0}e{}", "\u{301}".repeat(count));
        assert_eq!(normal(&accents(30)).unwrap().chars().nth(2), Some('\u{e9}'));
        assert_eq!(normal(&accents(31)).unwrap(), accents(31));
        // Each is two marks, although its own class is that of a letter.
        for vowel in ["\u{f73}", "\u{f75}", "\u{f81}"] {
            let vowels = |count| format!("a\u{a0}{}", vowel.repeat(count));
            assert_eq!(normal(&vowels(15)).unwrap().chars().nth(1), Some(' '));
            assert_eq!(normal(&vowels(16)).unwrap(), vowels(16));
        }
    }
}
