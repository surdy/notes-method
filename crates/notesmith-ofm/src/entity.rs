//! Entities, such as `&copy;` and `&#169;`: where they end, and what they stand for.
//!
//! Based on parse-entities 2.0.0, `index.js`, and on character-reference-invalid 1.1.4, `index.json`,
//! © Titus Wormer, MIT, see THIRD-PARTY.md. Changed: ported, one entity at a time. In parse-entities an `&`
//! that starts none can repeat the character of the entity before it, as in `&copy; &!`. Here it does not.

use crate::Refusal;
use crate::entities::{NAMES, OLD_NAMES};
use crate::source::Steps;
use std::borrow::Cow;

/// What counts depends on the place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rules {
    /// Numbers and the names from old HTML count without `;` too.
    Text,
    /// The same, but escapes are read before entities. So `\&copy\;` is one.
    Unescaped,
    /// Each has its `;`, so that `?a=b&copy=c` stays.
    Address,
}

/// What an entity stands for: one or two characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Meaning {
    Name(&'static str),
    Number(char),
}

impl Meaning {
    pub(crate) fn characters(self) -> impl Iterator<Item = char> {
        let (name, number) = match self {
            Self::Name(text) => (text, None),
            Self::Number(character) => ("", Some(character)),
        };
        name.chars().chain(number)
    }
}

/// The length and the meaning of the entity at the start of a text.
pub(crate) fn find(text: &str, rules: Rules, steps: &mut Steps) -> Option<(usize, Meaning)> {
    let bytes = text.as_bytes();
    let after = |marker: u8, at: usize| match bytes.get(at..)? {
        [first, ..] if *first == marker => Some(at + 1),
        [b'\\', second, ..] if *second == marker && rules == Rules::Unescaped => Some(at + 2),
        _ => None,
    };
    let start = after(b'&', 0)?;
    let (start, radix) = match after(b'#', start) {
        Some(at) if matches!(bytes.get(at), Some(b'x' | b'X')) => (at + 1, Some(16)),
        Some(at) => (at, Some(10)),
        None => (start, None),
    };
    let is_part = |byte: &&u8| match radix {
        Some(radix) => char::from(**byte).is_digit(radix),
        None => byte.is_ascii_alphanumeric(),
    };
    let length = bytes.get(start..)?.iter().take_while(is_part).count();
    steps.add(length + 1);
    let name = text.get(start..start + length)?;
    let end = after(b';', start + length);
    if name.is_empty() || (end.is_none() && rules == Rules::Address) {
        return None;
    }
    if let Some(radix) = radix {
        let number = Meaning::Number(number(name, radix));
        return Some((end.unwrap_or(start + length), number));
    }
    if let Some((end, text)) = end.zip(meaning(NAMES, name, steps)) {
        return Some((end, Meaning::Name(text)));
    }
    // The longest that is at the start of the name, whatever comes after it.
    (LENGTHS_OF_OLD_NAMES.0..=LENGTHS_OF_OLD_NAMES.1.min(length))
        .rev()
        .find_map(|length| {
            let text = meaning(OLD_NAMES, name.get(..length)?, steps)?;
            Some((start + length, Meaning::Name(text)))
        })
}

/// The shortest and the longest.
const LENGTHS_OF_OLD_NAMES: (usize, usize) = (2, 6);

fn meaning(names: &[(&str, &'static str)], name: &str, steps: &mut Steps) -> Option<&'static str> {
    steps.add(names.len().checked_ilog2().unwrap_or(0) as usize);
    let index = names.binary_search_by_key(&name, |(name, _)| name).ok()?;
    names.get(index).map(|(_, text)| *text)
}

/// Some are not those of Unicode but of Windows-1252, as browsers have it.
fn number(digits: &str, radix: u32) -> char {
    let digits = digits.chars().filter_map(|digit| digit.to_digit(radix));
    let number = digits.fold(0_u32, |number, digit| {
        number.saturating_mul(radix).saturating_add(digit)
    });
    match number {
        128 => '€',
        130 => '‚',
        131 => 'ƒ',
        132 => '„',
        133 => '…',
        134 => '†',
        135 => '‡',
        136 => 'ˆ',
        137 => '‰',
        138 => 'Š',
        139 => '‹',
        140 => 'Œ',
        142 => 'Ž',
        145 => '‘',
        146 => '’',
        147 => '“',
        148 => '”',
        149 => '•',
        150 => '–',
        151 => '—',
        152 => '˜',
        153 => '™',
        154 => 'š',
        155 => '›',
        156 => 'œ',
        158 => 'ž',
        159 => 'Ÿ',
        0 => char::REPLACEMENT_CHARACTER,
        number => char::from_u32(number).unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

/// The text with the meaning of its entities, read once: what they give is not read again. Does not read
/// escapes.
pub(crate) fn decoded(text: &str, rules: Rules) -> Result<Cow<'_, str>, Refusal> {
    let mut result = String::new();
    let mut push = |text: &str| {
        let room = result.try_reserve(text.len());
        room.map(|()| result.push_str(text))
            .map_err(|_| Refusal::OutOfMemory)
    };
    let mut start = 0;
    let mut at = 0;
    while let Some(plain) = text.get(at..).and_then(|rest| rest.find('&')) {
        at += plain;
        let rest = text.get(at..).unwrap_or_default();
        let Some((length, meaning)) = find(rest, rules, &mut Steps::default()) else {
            at += 1;
            continue;
        };
        push(text.get(start..at).unwrap_or_default())?;
        for character in meaning.characters() {
            push(character.encode_utf8(&mut [0; 4]))?;
        }
        at += length;
        start = at;
    }
    if start == 0 {
        return Ok(Cow::Borrowed(text));
    }
    push(text.get(start..).unwrap_or_default())?;
    Ok(Cow::Owned(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, rules: Rules) -> Option<(usize, String)> {
        let found = find(text, rules, &mut Steps::default());
        found.map(|(length, meaning)| (length, meaning.characters().collect()))
    }

    fn check(text: &str, rules: Rules, expected: Option<(&str, &str)>) {
        let expected = expected.map(|(source, meaning)| {
            assert!(text.starts_with(source));
            (source.len(), meaning.to_string())
        });
        assert_eq!(found(text, rules), expected, "{text:?} {rules:?}");
    }

    #[test]
    fn the_tables_are_sorted_and_fit() {
        for names in [NAMES, OLD_NAMES] {
            assert!(names.is_sorted_by(|a, b| a.0 < b.0));
            for (name, text) in names {
                assert!((1..=2).contains(&text.chars().count()), "{name}");
                check(
                    &format!("&{name};"),
                    Rules::Text,
                    Some((&format!("&{name};"), text)),
                );
            }
        }
        assert_eq!((NAMES.len(), OLD_NAMES.len()), (2222, 106));
        let lengths = || OLD_NAMES.iter().map(|(name, _)| name.len());
        let lengths = (lengths().min().unwrap(), lengths().max().unwrap());
        assert_eq!(lengths, LENGTHS_OF_OLD_NAMES);
        for (name, text) in OLD_NAMES {
            check(
                &format!("&{name}"),
                Rules::Text,
                Some((&format!("&{name}"), text)),
            );
        }
    }

    #[test]
    fn names() {
        use Rules::{Address, Text};
        // commonmark/entity-and-numeric-character-references/8e3c96f687, 73732cbadc, e745966d02
        for rules in [Text, Address] {
            check("&ngE; a", rules, Some(("&ngE;", "\u{2267}\u{338}")));
            check("&MadeUpEntity;", rules, None);
            check("&x;", rules, None);
            check("&hi?;", rules, None);
        }
        check("&nbsp &x;", Text, Some(("&nbsp", "\u{a0}")));
        check("&nbsp &x;", Address, None);
        // From remark-parse 8 alone.
        for rules in [Text, Address] {
            check("&notit;", rules, Some(("&not", "¬")));
            check("&notin;", rules, Some(("&notin;", "∉")));
            check("&hellip", rules, None);
            check("&COPY;", rules, Some(("&COPY;", "©")));
            check("&Copy;", rules, None);
            check("&\u{e9};", rules, None);
            check("\\&copy;", rules, None);
            check("&copy\\;", rules, (rules == Text).then_some(("&copy", "©")));
            for text in ["&", "&;", "& copy;", "&&copy;", "a&copy;", ""] {
                check(text, rules, None);
            }
        }
        check("&notin", Text, Some(("&not", "¬")));
        check("&frac123", Text, Some(("&frac12", "½")));
        check("&copy=1", Address, None);
        check("&notin", Address, None);
    }

    #[test]
    fn numbers() {
        use Rules::{Address, Text};
        for rules in [Text, Address] {
            // commonmark/entity-and-numeric-character-references/c72d2fa2ca, 89e0f0f6cf, e745966d02
            check("&#1234;", rules, Some(("&#1234;", "Ӓ")));
            check("&#XD06;", rules, Some(("&#XD06;", "ആ")));
            check("&#xcab;", rules, Some(("&#xcab;", "ಫ")));
            check("&#0;", rules, Some(("&#0;", "\u{fffd}")));
            check("&#87654321;", rules, Some(("&#87654321;", "\u{fffd}")));
            for text in ["&#;", "&#x;", "&#abcdef0;"] {
                check(text, rules, None);
            }
            // From remark-parse 8 alone.
            check("&#150;", rules, Some(("&#150;", "–")));
            check("&#x81;", rules, Some(("&#x81;", "\u{81}")));
            check("&#xD7FF;", rules, Some(("&#xD7FF;", "\u{d7ff}")));
            for number in ["xD800", "xDFFF", "x110000", "x100000041"] {
                let text = format!("&#{number};");
                check(&text, rules, Some((&text, "\u{fffd}")));
            }
            check("&#x10FFFF;", rules, Some(("&#x10FFFF;", "\u{10ffff}")));
            let long = format!("&#{}65;", "0".repeat(1_000));
            check(&long, rules, Some((&long, "A")));
            let long = format!("&#{};", "9".repeat(1_000));
            check(&long, rules, Some((&long, "\u{fffd}")));
        }
        check("&#65a", Text, Some(("&#65", "A")));
        check("&#x41g;", Text, Some(("&#x41", "A")));
        check("&#65a;", Address, None);
    }

    #[test]
    fn escapes_can_be_read_first() {
        // From remark-parse 8 alone.
        let all = |text| check(text, Rules::Unescaped, Some((text, "&")));
        all("&amp;");
        all("\\&amp;");
        all("&amp\\;");
        all("\\&\\#38\\;");
        all("&\\#x26;");
        check("\\\\&amp;", Rules::Unescaped, None);
        check("&amp\\\\;", Rules::Unescaped, Some(("&amp", "&")));
        check("&\\amp;", Rules::Unescaped, None);
        check("&#\\x26;", Rules::Unescaped, None);
    }

    #[test]
    fn texts_are_read_once() {
        let check = |text, in_text: &str, address: &str| {
            assert_eq!(decoded(text, Rules::Text).unwrap(), in_text);
            assert_eq!(decoded(text, Rules::Address).unwrap(), address);
        };
        check("é & a", "é & a", "é & a");
        check("é&lt;b&gt;🎉", "é<b>🎉", "é<b>🎉");
        check("&amp;lt; &amp;#60;", "&lt; &#60;", "&lt; &#60;");
        check("&copy=1&copy;", "©=1©", "&copy=1©");
        // Not as in parse-entities, see above.
        check("&copy;&!", "©&!", "©&!");
        check("a?b&amp;c&d", "a?b&c&d", "a?b&c&d");
    }
}
