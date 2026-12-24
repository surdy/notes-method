//! Classes of characters. Mixing them up changes rules: blocks go by [`is_blank`], and trimming
//! by [`is_white_space`].

/// Only spaces and tabs.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/blank-line.js`, © Titus Wormer, © Christopher
/// Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported, without a regular expression.
pub(crate) fn is_blank(line: &str) -> bool {
    line.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

/// What `\s` matches in JavaScript. Unlike `char::is_whitespace`, this has U+FEFF and lacks U+0085.
pub(crate) fn is_white_space(character: char) -> bool {
    character == '\u{feff}' || (character != '\u{85}' && character.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_space_is_that_of_javascript() {
        let all: Vec<u32> = (char::MIN..=char::MAX)
            .filter(|c| is_white_space(*c))
            .map(u32::from)
            .collect();
        let mut expected = vec![9, 10, 11, 12, 13, 0x20, 0xa0, 0x1680];
        expected.extend(0x2000..=0x200a);
        expected.extend([0x2028, 0x2029, 0x202f, 0x205f, 0x3000, 0xfeff]);
        assert_eq!(all, expected);
    }

    #[test]
    fn only_spaces_and_tabs_are_blank() {
        assert!(is_blank(" \t"));
        assert!(!is_blank("\u{a0}"));
        assert!(!is_blank("\u{b}"));
    }
}
