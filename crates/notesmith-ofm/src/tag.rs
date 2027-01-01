//! Obsidian's tags and block ids. remark-parse 8 has none, so all of this is from captures, see "Tags" and "Block ids"
//! in `plans/ofm-parser-design.md`.

use crate::chars::is_white_space;
use crate::source::Steps;

/// How long the tag is that starts with this `#`, or `None`. What is before it is not looked at here.
pub(crate) fn length(text: &str, steps: &mut Steps) -> Option<usize> {
    let name = text.strip_prefix('#')?;
    let end = name.find(ends).unwrap_or(name.len());
    steps.add(end + 1);
    is_no_number(name.get(..end)?).then_some(1 + end)
}

/// Whether all of this could be a tag behind a `#`.
pub(crate) fn is_name(text: &str) -> bool {
    is_no_number(text) && !text.contains(ends)
}

fn is_no_number(name: &str) -> bool {
    // Only those of ASCII, by `tags/unicode-other-digits`. With a `/` it is a tag, by `tags/boundary-digits-nested`.
    // It has these when it is empty, too.
    !name.bytes().all(|byte| byte.is_ascii_digit())
}

/// All of General Punctuation and of Supplemental Punctuation, of which seven characters and one are captured, but not the
/// punctuation of other blocks, by `tags/unicode-punctuation` and `tags/boundary-sign-two-em-dash-section-ideographic-space`.
fn ends(character: char) -> bool {
    match character {
        '-' | '_' | '/' => false,
        '\u{2000}'..='\u{206f}' | '\u{2e00}'..='\u{2e7f}' => true,
        _ => character.is_ascii_punctuation() || is_white_space(character),
    }
}

/// Whether this is `^id`, and nothing else.
pub(crate) fn is_block_id(text: &str, steps: &mut Steps) -> bool {
    let Some(id) = text.strip_prefix('^').map(str::as_bytes) else {
        return false;
    };
    let is_part = |byte: &&u8| byte.is_ascii_alphanumeric() || **byte == b'-';
    let length = id.iter().take_while(is_part).count();
    steps.add(length + 1);
    length > 0 && length == id.len()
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
    fn a_block_id_has_letters_digits_and_dashes() {
        let is_id = |text: &str| is_block_id(text, &mut Steps::default());
        for id in ["^id", "^ID", "^3f9a1c", "^all-small-things", "^-"] {
            assert!(is_id(id), "{id}");
        }
        for none in [
            "", "^", "id", "^my_id", "^id.", "^id ", "^ id", "^日本", "^größe", "^^id",
        ] {
            assert!(!is_id(none), "{none}");
        }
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
