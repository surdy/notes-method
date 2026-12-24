//! Emphasis, strong and strikethrough. The library searches each text once. Here is remark-parse 8 as it is
//! written, where each marker reads on from its own place, and both have to say the same.

use notesmith_ofm::{DEEPEST_INLINE, Kind, parse};

type Found = (Kind, usize, usize);

/// All of them, outer ones first.
fn ours(source: &str) -> Vec<Found> {
    let note = parse(source).unwrap();
    let is_mark = |kind| matches!(kind, Kind::Emphasis | Kind::Strong | Kind::Strikethrough);
    note.walk()
        .filter(|id| is_mark(note.kind(*id)))
        .map(|id| (note.kind(id), note.span(id).start, note.span(id).end))
        .collect()
}

/// `text` is from byte `start` on, and all of it is ASCII.
fn theirs(text: &[u8], start: usize, found: &mut Vec<Found>) {
    let mut at = 0;
    while let Some(rest) = text.get(at..).filter(|rest| !rest.is_empty()) {
        if rest[0] == b'\\' && rest.get(1).is_some_and(|next| b"\\*_~".contains(next)) {
            at += 2;
            continue;
        }
        let kinds = [
            (Kind::Strong, 2, strong(rest)),
            (Kind::Emphasis, 1, emphasis(rest)),
            (Kind::Strikethrough, 2, strikethrough(rest)),
        ];
        let first = kinds
            .into_iter()
            .find_map(|(kind, marker, end)| Some((kind, marker, end?)));
        let Some((kind, marker, end)) = first else {
            at += 1;
            continue;
        };
        found.push((kind, start + at, start + at + end + marker));
        theirs(&rest[marker..end], start + at + marker, found);
        at += end + marker;
    }
}

/// `emphasis.js`: where the marker at the end is.
fn emphasis(text: &[u8]) -> Option<usize> {
    let marker = text[0];
    if !b"*_".contains(&marker) {
        return None;
    }
    let mut previous = None;
    let mut at = 1;
    while at < text.len() {
        let mut character = Some(text[at]);
        if character == Some(marker) {
            at += 1;
            character = text.get(at).copied();
            if character != Some(marker) {
                if text[1..at - 1].trim_ascii().is_empty() || previous == Some(marker) {
                    return None;
                }
                if marker == b'_' && character.is_some_and(|it| it.is_ascii_alphanumeric()) {
                    previous = character;
                    // It goes on with this character, which is no marker and no line ending.
                    if character != Some(b'\\') {
                        at += 1;
                    }
                    continue;
                }
                return Some(at - 1);
            }
        }
        if character == Some(b'\\') {
            at += 1;
            character = text.get(at).copied();
        }
        previous = character;
        at += 1;
    }
    None
}

/// `strong.js`: where the two markers at the end are.
fn strong(text: &[u8]) -> Option<usize> {
    let marker = text[0];
    if !b"*_".contains(&marker) || text.get(1) != Some(&marker) {
        return None;
    }
    let mut at = 2;
    while at < text.len() {
        let is_end = text[at] == marker
            && text.get(at + 1) == Some(&marker)
            && text.get(at + 2) != Some(&marker);
        if is_end {
            return (!text[2..at].trim_ascii().is_empty()).then_some(at);
        }
        at += if text[at] == b'\\' { 2 } else { 1 };
    }
    None
}

/// `delete.js`: where the two markers at the end are.
fn strikethrough(text: &[u8]) -> Option<usize> {
    let is_space = |byte: &u8| byte.is_ascii_whitespace();
    if !text.starts_with(b"~~") || text.get(2).is_none_or(is_space) {
        return None;
    }
    (3..text.len())
        .map(|at| at - 1)
        .find(|at| text[*at..].starts_with(b"~~") && (*at == 2 || !is_space(&text[at - 1])))
}

/// The text is one paragraph that starts with an `a`.
fn check(text: &str) {
    let paragraph = text.trim_end_matches([' ', '\n']);
    let mut expected = Vec::new();
    theirs(paragraph.as_bytes(), 0, &mut expected);
    assert_eq!(ours(text), expected, "{text:?}");
}

#[test]
fn all_short_texts() {
    for (pieces, length) in [
        (&["*", "_", "~", "\\", " ", "a"][..], 6),
        (&["*", " ", "a", "\\"], 8),
        (&["_", " ", "a", "\\"], 8),
        (&["~", " ", "a", "\\"], 8),
    ] {
        for number in 0..pieces.len().pow(length) {
            let mut rest = number;
            let mut text = "a".to_string();
            for _ in 0..length {
                text.push_str(pieces[rest % pieces.len()]);
                rest /= pieces.len();
            }
            check(&text);
        }
    }
}

#[test]
fn random_texts() {
    const PIECES: [&str; 20] = [
        "*", "*", "**", "**", "***", "****", "_", "__", "___", "~", "~~", "~~", "~~~", "\\", " ",
        " ", "\nb", "  \nb", "a", "b1",
    ];
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for _ in 0..100_000 {
        let length = next(60);
        let pieces = (0..length).map(|_| PIECES[next(PIECES.len())]);
        check(&("a".to_string() + &pieces.collect::<String>()));
    }
}

/// A run of markers is strong in strong. What is too deep is text, and the text after it is read as before.
#[test]
fn only_so_many_in_one_another() {
    let stars = |pairs: usize| format!("a{} *b*", "**".repeat(pairs));
    let kinds = |source: &str| -> Vec<_> { ours(source).iter().map(|(kind, ..)| *kind).collect() };
    let strong = |count| [vec![Kind::Strong; count], vec![Kind::Emphasis]].concat();
    // Two pairs are around the rest of the run.
    let most = DEEPEST_INLINE + 1;
    assert_eq!(kinds(&stars(2 * most - 1)), strong(most - 1));
    assert_eq!(kinds(&stars(2 * most + 1)), strong(most));
    assert_eq!(kinds(&stars(10 * most)), strong(most));

    // Text with more in it is never deep, as the next marker of the same kind ends each.
    assert_eq!(
        kinds("a *b **c _d __e ~~f~~ e__ d_ c** b*"),
        [
            Kind::Emphasis,
            Kind::Strong,
            Kind::Emphasis,
            Kind::Strong,
            Kind::Strikethrough
        ]
    );
}
