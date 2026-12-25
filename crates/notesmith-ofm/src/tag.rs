//! Obsidian's tags. remark-parse 8 has none, so all of this is from captures, see "Tags" in
//! `plans/ofm-parser-design.md`.

use crate::chars::is_white_space;
use crate::source::Steps;

/// How long the tag is that starts with this `#`, or `None`. What is before it is not looked at here.
pub(crate) fn length(text: &str, steps: &mut Steps) -> Option<usize> {
    let name = text.strip_prefix('#')?;
    let end = name.find(ends).unwrap_or(name.len());
    steps.add(end + 1);
    let name = name.get(..end)?;
    // Only those of ASCII, by `tags/unicode-other-digits`. With a `/` it is a tag, by `tags/boundary-digits-nested`.
    // It has these when it is empty, too.
    let is_number = name.bytes().all(|byte| byte.is_ascii_digit());
    (!is_number).then_some(1 + end)
}

/// All of General Punctuation, of which six characters are captured, but not the punctuation of other blocks, by
/// `tags/unicode-punctuation`.
fn ends(character: char) -> bool {
    match character {
        '-' | '_' | '/' => false,
        '\u{2000}'..='\u{206f}' => true,
        _ => character.is_ascii_punctuation() || is_white_space(character),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(text: &str) -> &str {
        let length = length(text, &mut Steps::default()).unwrap_or_default();
        &text[..length]
    }

    #[test]
    fn ascii_punctuation_ends_a_tag_but_for_three_characters() {
        let all = (0..=0x7f_u8).map(char::from);
        let inside: String = all.filter(|it| tag(&format!("#a{it}")).len() > 2).collect();
        let others: String = inside
            .chars()
            .filter(|it| !it.is_ascii_alphanumeric())
            .collect();
        let controls: String = (0..9_u8).chain(14..32).map(char::from).collect();
        assert_eq!(others, controls + "-/_\u{7f}");
    }

    #[test]
    fn numbers_are_no_tags() {
        for none in [
            "#", "#1", "#2024 a", "#12.a", "##a", "# a", "#.a", "#\u{a0}a",
        ] {
            assert_eq!(tag(none), "", "{none}");
        }
        for all in [
            "#1a", "#a1", "#1_0", "#12/34", "#2024-01", "#\u{661}", "#½", "#/a", "#a//b",
        ] {
            assert_eq!(tag(all), all);
        }
    }

    #[test]
    fn punctuation_of_other_blocks_is_part_of_a_tag() {
        for all in [
            "#「引用」",
            "#a、b",
            "#oil。",
            "#a\u{ad}b",
            "#🚀",
            "#done✅",
            "#e\u{301}",
        ] {
            assert_eq!(tag(all), all);
        }
        for end in "\u{200b}\u{200d}\u{2014}\u{2019}\u{2026}\u{2060}\u{a0}\u{feff}\u{3000}".chars()
        {
            assert_eq!(tag(&format!("#a{end}b")), "#a", "{end:?}");
        }
    }
}
