//! Which blocks a note has, and where. Names in comments are cases of the parity corpus, whose
//! captures of Obsidian say the same.

use notesmith_ofm::{Kind, THIRD_PARTY, parse};

/// The kind and the text of each block.
fn blocks(source: &str) -> Vec<(Kind, &str)> {
    let note = parse(source);
    note.children(note.root())
        .map(|id| (note.kind(id), note.source(id)))
        .collect()
}

fn paragraphs(source: &str) -> Vec<&str> {
    let blocks = blocks(source);
    assert!(blocks.iter().all(|(kind, _)| *kind == Kind::Paragraph));
    blocks.into_iter().map(|(_, text)| text).collect()
}

/// The YAML, if there is frontmatter, its end, and what comes after it.
fn frontmatter(source: &str) -> Option<(&str, usize, Vec<&str>)> {
    let note = parse(source);
    let mut blocks = note.children(note.root());
    let first = blocks.next()?;
    if note.kind(first) != Kind::Frontmatter {
        return None;
    }
    let yaml = note.first_child(first).map_or("", |id| note.source(id));
    let rest = blocks.map(|id| note.source(id)).collect();
    Some((yaml, note.span(first).end, rest))
}

#[test]
fn blank_lines_separate_paragraphs() {
    assert_eq!(paragraphs("a\nb\n\n \t\nc\n"), ["a\nb", "c"]);
    assert_eq!(paragraphs(" a\n   b"), [" a\n   b"]);
    assert_eq!(paragraphs(""), [""; 0]);
    // tabs/malformed-only-tabs
    assert_eq!(paragraphs("\t\t\n\t\n"), [""; 0]);
}

/// From remark-parse 8 alone, and on the list of what needs a capture.
#[test]
fn lines_with_only_white_space() {
    assert_eq!(paragraphs("a\n    \nb"), ["a", "b"]);
    assert_eq!(paragraphs("a\n\t\nb"), ["a\n\t\nb"]);
    assert_eq!(paragraphs("a\n \t\n\nb"), ["a\n \t", "b"]);
    assert_eq!(paragraphs("a\n  "), ["a\n  "]);
    // It ends a paragraph, but is not blank.
    assert_eq!(paragraphs("a\n\u{a0}\nb"), ["a", "\u{a0}\nb"]);
    assert_eq!(paragraphs("a\n\u{b}\nb"), ["a", "\u{b}\nb"]);
}

#[test]
fn line_endings() {
    // line-endings/malformed-mixed, malformed-crcrlf, malformed-lf-cr
    assert_eq!(paragraphs("a\nb\r\nc\rd\r\n\n\re\n"), ["a\nb\r\nc\rd", "e"]);
    assert_eq!(paragraphs("a\r\r\nb\r\r\n"), ["a", "b"]);
    assert_eq!(paragraphs("a\n\rb\n\rc\n"), ["a", "b", "c"]);
    // line-endings/unicode-line-separator, unicode-next-line
    let text = "a\u{2028}b\u{2029}c\u{85}d";
    assert_eq!(paragraphs(text), [text]);
}

#[test]
fn texts_have_their_place_in_the_file() {
    let note = parse("\u{feff}é🎉\r\n b\n");
    let nodes: Vec<_> = note
        .walk()
        .map(|id| (note.kind(id), note.span(id)))
        .collect();
    assert_eq!(
        nodes,
        [
            (Kind::Document, 0..14),
            (Kind::Paragraph, 3..13),
            (Kind::Text, 3..9),
            (Kind::LineEnding, 9..11),
            (Kind::Text, 11..13),
        ]
    );
}

#[test]
fn byte_order_marks() {
    // byte-order-mark/boundary-only, malformed-inside-line
    assert_eq!(paragraphs("\u{feff}"), [""; 0]);
    assert_eq!(paragraphs("a\u{feff}b"), ["a\u{feff}b"]);
    // As in byte-order-mark/malformed-two, where Obsidian counts the second.
    assert_eq!(paragraphs("\u{feff}\u{feff}a"), ["a"]);
}

#[test]
fn frontmatter_ends_at_its_fence() {
    let check = |source, yaml, end, rest: &[&str]| {
        assert_eq!(frontmatter(source), Some((yaml, end, rest.to_vec())));
    };
    // frontmatter/minimal-one-property, minimal-only, boundary-no-newline-at-end
    check("---\ntitle: One\n---\nText\n", "title: One", 18, &["Text"]);
    check("---\na: 1\n---\n", "a: 1", 12, &[]);
    check("---\na: 1\n---", "a: 1", 12, &[]);
    // frontmatter/boundary-empty, boundary-blank-line-inside, boundary-closing-fence-with-spaces
    check("---\n---\nText", "", 7, &["Text"]);
    check("---\n\n---\nText", "", 8, &["Text"]);
    check(
        "---\nstatus: open\n---   \n\nText",
        "status: open",
        23,
        &["Text"],
    );
    // frontmatter/boundary-dashes-inside-value
    let yaml = "a: |\n  one\n  ---\n  two";
    check(
        "---\na: |\n  one\n  ---\n  two\n---\nText",
        yaml,
        30,
        &["Text"],
    );
    // byte-order-mark/boundary-crlf, line-endings/malformed-crlf-opening-lf-closing
    check("\u{feff}---\r\na: 1\r\n---\r\nb", "a: 1", 17, &["b"]);
    check("---\r\na: 1\n---\nb", "a: 1", 13, &["b"]);
}

#[test]
fn what_is_no_frontmatter() {
    for source in [
        "\n---\na: 1\n---\nText",         // boundary-blank-line-before
        "----\na: 1\n----\nText",         // boundary-four-dashes
        "---\nstatus: open\n...\n\nText", // boundary-dots-terminator
        "---\na: 1\n---Text\n\nMore",     // boundary-text-right-after-fence
        "---\na: 1\nText",                // malformed-unclosed
        "\n\u{feff}---\na: 1\n---",       // malformed-after-newline-before-frontmatter
        "\u{2060}---\na: 1\n---",         // unicode-word-joiner-frontmatter
        "---",
    ] {
        assert_eq!(frontmatter(source), None, "{source:?}");
    }
}

#[test]
fn the_notices_are_there() {
    for holder in ["Titus Wormer", "Christopher Jeffrey", "TJ Holowaychuk"] {
        assert!(THIRD_PARTY.contains(holder));
    }
}
