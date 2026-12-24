//! Which blocks and inlines a note has, and where. Names in comments are cases of the parity corpus, whose
//! captures of Obsidian say the same.

use notesmith_ofm::{Document, Kind, NodeId, THIRD_PARTY, parse};

/// The kind and the text of each block.
fn blocks(source: &str) -> Vec<(Kind, &str)> {
    let note = parse(source).unwrap();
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
    let note = parse(source).unwrap();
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
    assert_eq!(paragraphs("a\n    \u{a0}\nb"), ["a\n    \u{a0}\nb"]);
    // It ends a paragraph, but is not blank.
    assert_eq!(paragraphs("a\n   \u{a0}\nb"), ["a", "   \u{a0}\nb"]);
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
    let note = parse("\u{feff}é🎉\r\n b\n").unwrap();
    let nodes: Vec<_> = note
        .walk()
        .map(|id| (note.kind(id), note.span(id)))
        .collect();
    assert_eq!(
        nodes,
        [
            (Kind::Document, 0..14),
            (Kind::Paragraph, 3..13),
            (Kind::Text, 3..13),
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
        "----\na: 1\n---\nText",
        "--- a\nb: 1\n---\nText",
        " ---\na: 1\n---\nText",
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

/// The tree in short: code blocks as `[info|content]`, code as `<content>`, wikilinks in `{}`, escapes as `^` and
/// the character, and line endings as `/`, or as `!/` if they are hard. Blocks are apart by a space.
fn short(source: &str) -> String {
    let note = parse(source).unwrap();
    let blocks = note.children(note.root()).map(|id| short_node(&note, id));
    blocks.collect::<Vec<_>>().join(" ")
}

fn short_node(note: &Document, id: NodeId) -> String {
    let text = note.source(id);
    let children = || -> String { note.children(id).map(|id| short_node(note, id)).collect() };
    match note.kind(id) {
        Kind::Paragraph => children(),
        Kind::Info => children() + "|",
        Kind::IndentedCode | Kind::FencedCode => format!("[{}]", children()),
        Kind::CodeSpan => format!("<{}>", children()),
        Kind::Escape => text.replace('\\', "^"),
        Kind::Wikilink => format!("{{{}}}", children()),
        Kind::Fragment => format!("#{text}"),
        Kind::Alias => format!("|{text}"),
        Kind::HardBreak => "!/".to_string(),
        _ => text.replace("\r\n", "/").replace(['\r', '\n'], "/"),
    }
}

#[test]
fn indented_code() {
    // commonmark/indented-code-blocks
    assert_eq!(short("    foo\nbar\n"), "[foo] bar");
    assert_eq!(short("Foo\n    bar\n\n"), "Foo/    bar");
    assert_eq!(short("        foo\n    bar\n"), "[    foo/bar]");
    assert_eq!(
        short("    chunk1\n      \n      chunk2\n"),
        "[chunk1/  /  chunk2]"
    );
    let source = "    chunk1\n\n    chunk2\n  \n \n \n    chunk3\n";
    assert_eq!(short(source), "[chunk1//chunk2////chunk3]");
    assert_eq!(blocks(source), [(Kind::IndentedCode, source.trim_end())]);
    // From remark-parse 8 alone.
    assert_eq!(short("\ta\n \tb"), "[a]  \tb");
    assert_eq!(blocks("    a\n    \n")[0].1, "    a\n    ");
    assert_eq!(blocks("    a\n    ")[0].1, "    a");
}

#[test]
fn fenced_code() {
    // commonmark/fenced-code-blocks
    assert_eq!(short("```\n<\n >\n```\n"), "[</ >]");
    assert_eq!(short("```\n```\n"), "[]");
    // Only spaces may be before the last fence. From remark-parse 8 alone.
    assert_eq!(short("```\na\n\t```\n```\n"), "[a/\t```]");
    assert_eq!(short("```\na\n \t```"), "[a/ \t```]");
    assert_eq!(short("foo\n```\nbar\n```\nbaz\n"), "foo [bar] baz");
    assert_eq!(short("~~~\naaa\n```\n~~~\n"), "[aaa/```]");
    assert_eq!(short("````\naaa\n```\n``````\n"), "[aaa/```]");
    assert_eq!(short("```\n``` aaa\n```\n"), "[``` aaa]");
    assert_eq!(short("~~~ aa ``` ~~~\nfoo\n~~~\n"), "[aa ``` ~~~|foo]");
    assert_eq!(
        short("   ```\n   aaa\n    aaa\n  aaa\n   ```\n"),
        "[aaa/ aaa/aaa]"
    );
    assert_eq!(short("    ```\n    aaa\n    ```\n"), "[```/aaa/```]");
    // commonmark/backslash-escapes/a3023fddf3, b6410d1d19
    assert_eq!(short("``` foo\\+bar\nfoo\n```\n"), "[foo^+bar|foo]");
    assert_eq!(short("~~~\n\\[\\]\n~~~\n"), "[\\[\\]]");
    // code-blocks/malformed-backtick-in-info
    assert_eq!(short("``` a`b\nc\n```\n"), "``< a>b/c []");
}

#[test]
fn fenced_code_without_an_end_has_the_last_line_ending() {
    // commonmark/fenced-code-blocks/47c06c561d, 0eff7ac7a3, 788fc9a01c
    assert_eq!(short("```\n"), "[]");
    assert_eq!(short("`````\n\n```\naaa\n"), "[/```/aaa/]");
    assert_eq!(short("```\naaa\n    ```\n"), "[aaa/    ```/]");
    for source in ["```", "```\n", "```\naaa", "```\r\naaa\r\n", "~~~\n\n\n"] {
        assert_eq!(blocks(source), [(Kind::FencedCode, source)]);
    }
}

#[test]
fn code_spans() {
    // commonmark/code-spans
    assert_eq!(short("`foo`\n"), "<foo>");
    assert_eq!(short("` foo `` bar `\n"), "<foo `` bar>");
    assert_eq!(short("`  ``  `\n"), "< `` >");
    assert_eq!(short("` a`\n"), "< a>");
    assert_eq!(short("`\u{a0}`\n`  `\n"), "<\u{a0}>/<  >");
    assert_eq!(short("``\nfoo\nbar  \nbaz\n``\n"), "<foo/bar  /baz>");
    assert_eq!(short("`foo\\`bar`\n"), "<foo\\>bar`");
    assert_eq!(short("```foo``\n"), "`<foo>");
    assert_eq!(short("`foo\n"), "`foo");
    assert_eq!(short("`foo``bar``\n"), "`foo<bar>");
}

#[test]
fn all_punctuation_of_ascii_can_be_escaped() {
    for character in '\0'..='\u{7f}' {
        let can = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~".contains(character);
        let source = format!("a\\{character}b");
        let note = parse(&source).unwrap();
        let escapes = note.walk().filter(|id| note.kind(*id) == Kind::Escape);
        assert_eq!(escapes.count(), usize::from(can), "{character:?}");
        let source = format!("~~~a\\{character}\n~~~");
        let note = parse(&source).unwrap();
        let escapes = note.walk().filter(|id| note.kind(*id) == Kind::Escape);
        assert_eq!(
            escapes.count(),
            usize::from(can),
            "{character:?} after a fence"
        );
    }
}

/// Texts are only apart where something is left out.
#[test]
fn text_goes_across_lines() {
    let texts = |source: &str| {
        let note = parse(source).unwrap();
        let texts = note.walk().filter(|id| note.kind(*id) == Kind::Text);
        let texts: Vec<_> = texts.map(|id| note.source(id).to_string()).collect();
        texts
    };
    assert_eq!(texts("a\r\n b\nc"), ["a\r\n b\nc"]);
    assert_eq!(texts("```\na\n\nb\n```"), ["a\n\nb"]);
    assert_eq!(texts("\ta\n\tb\n"), ["a\n", "b"]);
    assert_eq!(texts("` a\nb `"), ["a\nb"]);
}

#[test]
fn escapes() {
    // commonmark/backslash-escapes/653ad325a3, 212ac5d827, 55c259af11
    let source = "\\\t\\A\\a\\ \\3\\φ\\«";
    assert_eq!(short(source), source);
    assert_eq!(short("`` \\[\\` ``\n"), "<\\[\\`>");
    assert_eq!(short("foo\\\nbar\n"), "foo!/bar");
    // From remark-parse 8 alone.
    assert_eq!(short("\\\\`a`\\``b`"), "^^<a>^`<b>");
    assert_eq!(short("a\\\r\n\\"), "a!/\\");
}

#[test]
fn wikilinks() {
    // wikilinks/, link-nested-headings/then-block
    assert_eq!(short("a [[b]] [[ c # d | e ]]."), "a {b} {c # d|e}.");
    assert_eq!(short("[[Tools#Shelf#^same]]"), "{Tools#Shelf#^same}");
    assert_eq!(short("[[a|**b** `c`]]"), "{a|**b** `c`}");
    assert_eq!(short("[[[a]]]"), "{[a}]");
    assert_eq!(short("\\[[a]] [\\[a]] [[a\\]]"), "^[[a]] [^[a]] {a}");
    assert_eq!(short("[[]] [[|]] [[ ]]"), "[[]] {|} {}");
    assert_eq!(short("[[a\n|b]]"), "[[a/|b]]");
    assert_eq!(short("[[a|b [[c]] d]]"), "[[a|b {c} d]]");
    // Whichever starts first counts.
    assert_eq!(short("`[[a]]` [[b `c]] d`"), "<[[a]]> {b `c} d`");
    assert_eq!(short("    [[a]]"), "[[[a]]]");
    // In tables, comments and addresses, whose syntax is not read yet.
    // in-tables/wikilink--shown-text-bare-pipe, in-quotes/table--with-link-at-once
    let source = "| a |\n| :-: |\n| [[b|c]] [[b\\|c]] [[d]] |";
    assert_eq!(short(source), "| a |/| :-: |/| [[b|c]] {b|c} {d} |");
    assert_eq!(short("| a |\n| b |\n| [[b|c]] |"), "| a |/| b |/| {b|c} |");
    // in-comments/wikilink--closing-in-target, comments/boundary-with-markdown,
    // in-link-text/comment--with-spaces-wikilink
    assert_eq!(short("%%a [[b%%c]] d"), "%%a [[b%%c]] d");
    assert_eq!(short("%%a [[b]]%% [[c|%% d %%]]"), "%%a {b}%% {c|%% d %%}");
    // note-links/malformed-wikilink-inside, wikilinks/boundary-followed-by-parentheses
    assert_eq!(short("[a]([[b]])"), "[a]([[b]])");
    assert_eq!(short("[[a]]([[b]]) ]([[c]])"), "{a}({b}) ]({c})");
    // An embed is no link, and is still text.
    assert_eq!(short("![[a]] !![[a]] ! [[b]]"), "![[a]] !![[a]] ! {b}");
    assert_eq!(short("\\![[a]]"), "^!{a}");
}

#[test]
fn the_notices_are_there() {
    for text in [
        "Titus Wormer",
        "Christopher Jeffrey",
        "TJ Holowaychuk",
        "## remark-parse 8.0.3",
        "## markdown-escapes 1.0.4",
        "## trim 0.0.1",
        "## trim-trailing-lines 1.1.4",
    ] {
        assert!(THIRD_PARTY.contains(text), "{text}");
    }
}
