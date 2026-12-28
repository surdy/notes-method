//! `[[target#heading|alias]]`, from the captures of Obsidian.

use crate::chars::is_white_space;
use crate::source::Steps;
use crate::{Document, NodeId, Refusal};
use std::borrow::Cow;
use std::ops::Range;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_canonical};
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

/// Where the parts are in the text of a link. All of them can be empty.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Parts {
    pub(crate) target: Range<usize>,
    pub(crate) fragment: Option<Range<usize>>,
    pub(crate) alias: Option<Range<usize>>,
}

/// How long the link at the start of a line's rest is, with its brackets.
///
/// It ends at the first `]]` that has something before it, be it a `]`, and has no other `[[` before that, and no U+2028 or U+2029, by
/// captures that are not in the corpus yet. So a line of open links is read once: each search ends where the next link could start.
pub(crate) fn length(text: &[u8], steps: &mut Steps) -> Option<usize> {
    let inside = text.strip_prefix(b"[[")?;
    let mut pairs = inside.windows(2).enumerate();
    let end = pairs.position(|(at, pair)| {
        pair == b"[[" || (pair == b"]]" && at > 0) || starts_with_separator(inside.get(at..))
    });
    steps.add(end.unwrap_or(inside.len()));
    let end = end.filter(|end| inside.get(*end) == Some(&b']'))?;
    Some(end + 4)
}

/// U+2028 or U+2029, which end a line in JavaScript.
pub(crate) fn starts_with_separator(text: Option<&[u8]>) -> bool {
    matches!(text, Some([0xe2, 0x80, 0xa8 | 0xa9, ..]))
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
    // White space before it goes too, also U+00A0, by captures that are not in the corpus yet.
    let whole = trimmed(link, whole.start..whole.end - usize::from(is_escape));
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
        Self::read(source.strip_prefix('!').unwrap_or(source))
    }

    /// All of the text is the link, with its brackets.
    pub(crate) fn read(source: &'s str) -> Result<Self, Refusal> {
        let parts = parts(source);
        let end = parts.fragment.map_or(parts.target.end, |it| it.end);
        let link = source.get(parts.target.start..end).unwrap_or_default();
        let (shown, hidden) = match parts.alias {
            Some(alias) => {
                let link = normal(link)?;
                let hidden = with_arrows(&link)?.map_or(link, Cow::Owned);
                let alias = source.get(alias).unwrap_or_default();
                (Cow::Borrowed(alias), Some(hidden))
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
    let is_normal = || is_nfc_quick(text.chars()) == IsNormalized::Yes && !text.contains('\u{a0}');
    if text.is_ascii() || has_many_marks(text) || is_normal() {
        return Ok(text.into());
    }
    let mut normal = String::new();
    let mut cluster = Cluster::default();
    for character in text.chars() {
        let mut parts = ['\0'; MOST_PARTS];
        let mut free = parts.iter_mut();
        decompose_canonical(character, |part| {
            if let Some(place) = free.next() {
                *place = part;
            }
        });
        let count = MOST_PARTS - free.len();
        for part in parts.into_iter().take(count) {
            cluster.add(part, &mut normal)?;
        }
    }
    cluster.end(&mut normal)?;
    Ok(normal.into())
}

/// A character of Unicode has no more of them, which a test holds.
const MOST_PARTS: usize = 4;

/// A letter and its marks. This is Unicode's form C as `nfc` makes it, but `nfc` asks for memory in a way that can abort the
/// program if a letter has more than a few marks.
#[derive(Default)]
struct Cluster {
    letter: Option<char>,
    /// With their classes, in the order of these.
    marks: [(u8, char); MOST_MARKS],
    count: usize,
}

impl Cluster {
    /// The next of the parts of a text.
    fn add(&mut self, part: char, text: &mut String) -> Result<(), Refusal> {
        let class = canonical_combining_class(part);
        if class != 0 {
            // There is always room, see `has_many_marks`.
            let before = self.marks.iter().take(self.count);
            let at = before.take_while(|(it, _)| *it <= class).count();
            if let Some(places) = self.marks.get_mut(at..=self.count) {
                places.rotate_right(1);
                if let Some(place) = places.first_mut() {
                    *place = (class, part);
                }
                self.count += 1;
            }
            return Ok(());
        }
        let is_apart = self.join();
        let joined = self.letter.filter(|_| !is_apart);
        if let Some(joined) = joined.and_then(|letter| compose(letter, part)) {
            self.letter = Some(joined);
            return Ok(());
        }
        self.end(text)?;
        self.letter = Some(part);
        Ok(())
    }

    /// Makes one of the letter and each mark that it can have, and says whether any mark is left. Of marks with the same
    /// class, a later one cannot go before one that is left.
    fn join(&mut self) -> bool {
        let mut left = 0;
        let mut last = 0;
        for index in 0..self.count {
            let (class, mark) = self.marks.get(index).copied().unwrap_or_default();
            let letter = self.letter.filter(|_| class != last);
            if let Some(joined) = letter.and_then(|letter| compose(letter, mark)) {
                self.letter = Some(joined);
                continue;
            }
            last = class;
            if let Some(place) = self.marks.get_mut(left) {
                *place = (class, mark);
            }
            left += 1;
        }
        self.count = left;
        left > 0
    }

    fn end(&mut self, text: &mut String) -> Result<(), Refusal> {
        self.join();
        let marks = self.marks.iter().take(self.count).map(|(_, mark)| *mark);
        for character in self.letter.take().into_iter().chain(marks) {
            push(text, spaced(character).encode_utf8(&mut [0; 4]))?;
        }
        self.count = 0;
        Ok(())
    }
}

/// The same for the paths of a vault, for which memory cannot be refused.
pub(crate) fn normal_characters(text: &str) -> impl Iterator<Item = char> {
    text.nfc().map(spaced)
}

fn spaced(character: char) -> char {
    if character == '\u{a0}' {
        ' '
    } else {
        character
    }
}

const MOST_MARKS: usize = 30;

/// More accents on one letter than any text has. Normalizing sorts them, so such a link stays as it is.
fn has_many_marks(text: &str) -> bool {
    let mut marks = 0;
    text.chars().any(|character| {
        // One that is no mark itself can be made of them, such as U+0F73.
        decompose_canonical(character, |part| {
            let is_mark = canonical_combining_class(part) != 0;
            marks = if is_mark { marks + 1 } else { 0 };
        });
        marks > MOST_MARKS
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
        check("[[a \\]]", "a", None, None);
        check("[[a \\\\]]", "a \\", None, None);
        check("[[a#b\u{a0}\\|c]]", "a", Some("b"), Some("c"));
    }

    #[test]
    fn is_form_c() {
        let check = |text: &str| {
            let expected: String = normal_characters(text).collect();
            assert_eq!(
                normal(text).unwrap(),
                expected,
                "{:?}",
                text.escape_unicode().to_string()
            );
        };
        let mut most = 0;
        let mut changing = Vec::new();
        for character in '\0'..=char::MAX {
            let mut count = 0;
            decompose_canonical(character, |_| count += 1);
            most = most.max(count);
            let class = canonical_combining_class(character);
            if count > 1 || (class != 0 && changing.len() % 3 == 0) {
                changing.push(character);
            }
            check(&character.to_string());
            check(&format!("a{character}\u{301}\u{323}"));
        }
        assert_eq!(most, MOST_PARTS);
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        // Letters and marks that many go together with, and the parts of Hangul, which are letters that do.
        const COMMON: [char; 16] = [
            'a', 'e', 'o', ' ', '\u{a0}', '\u{300}', '\u{301}', '\u{302}', '\u{308}', '\u{31b}',
            '\u{323}', '\u{327}', '\u{345}', '\u{1100}', '\u{1161}', '\u{11a8}',
        ];
        for _ in 0..200_000 {
            let any = |next: &mut dyn FnMut(usize) -> usize| match next(4) {
                0 => changing[next(changing.len())],
                _ => COMMON[next(COMMON.len())],
            };
            let text: String = (0..next(12)).map(|_| any(&mut next)).collect();
            check(&text);
        }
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
