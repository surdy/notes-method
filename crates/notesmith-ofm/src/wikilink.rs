//! `[[target#heading|alias]]`, from the captures of Obsidian.

use crate::chars::is_white_space;
use crate::source::Steps;
use crate::{Document, Kind, NodeId};
use std::borrow::Cow;
use std::ops::Range;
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
    let inside = 2..link.len().saturating_sub(2);
    let text = link.get(inside.clone()).unwrap_or_default();
    // One at the start belongs to the target.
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

/// What a [`Kind::Wikilink`] says.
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
    pub(crate) fn of(note: &Document<'s>, id: NodeId) -> Self {
        let source = note.source(id);
        let start = note.span(id).start;
        let find = |kind| note.children(id).find(|child| note.kind(*child) == kind);
        let target = find(Kind::Target).map_or(0..0, |id| note.span(id));
        let end = find(Kind::Fragment).map_or(target.end, |id| note.span(id).end);
        let link = source
            .get(target.start.saturating_sub(start)..end.saturating_sub(start))
            .unwrap_or_default();
        let (shown, hidden) = match find(Kind::Alias) {
            Some(alias) => (Cow::Borrowed(note.source(alias)), Some(shown(link))),
            None => {
                // Here a backslash at the end stays.
                let inside = trimmed(source, 2..source.len().saturating_sub(2));
                (shown(source.get(inside).unwrap_or_default()), None)
            }
        };
        Self {
            link: normal(link),
            shown,
            hidden,
        }
    }
}

/// `note#one##two` as `note > one > two`.
fn shown(link: &str) -> Cow<'_, str> {
    if !link.contains('#') {
        return link.into();
    }
    let parts = link.split('#').filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" > ").into()
}

/// How Obsidian writes links and paths: in Unicode's form C, and with a space for each U+00A0.
pub(crate) fn normal(text: &str) -> Cow<'_, str> {
    let text = if is_nfc(text) {
        Cow::Borrowed(text)
    } else {
        text.nfc().collect::<String>().into()
    };
    if text.contains('\u{a0}') {
        return text.replace('\u{a0}', " ").into();
    }
    text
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
}
