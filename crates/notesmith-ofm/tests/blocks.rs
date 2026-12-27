//! Which blocks and inlines a note has, and where. Names in comments are cases of the parity corpus, whose
//! captures of Obsidian say the same.

use notesmith_ofm::{
    Alignment, DEEPEST_BLOCK, DEEPEST_INLINE, Document, Kind, NodeId, THIRD_PARTY, parse,
};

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
    // frontmatter/boundary-closing-fence-with-tab, byte-order-mark/malformed-two-before-frontmatter
    check("---\na: 1\n---\t\n\nb\n", "a: 1", 13, &["b"]);
    let source = "\u{feff}\u{feff}---\na: 1\n---\n\nb\n";
    check(source, "a: 1", 18, &["b"]);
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
        "---  \na: 1\n---\n\nb\n",   // boundary-opening-fence-with-spaces
        "---\t\na: 1\n---\n\nb\n",   // boundary-opening-fence-with-tab
        "---\u{a0}\na: b\n---\nc\n", // unicode-nbsp-after-opening-fence
        "---\na: b\n---\u{a0}\nc\n", // unicode-nbsp-after-closing-fence
    ] {
        assert_eq!(frontmatter(source), None, "{source:?}");
    }
}

/// The tree in short: code blocks as `[info|content]`, code as `<content>`, wikilinks in `{}`,
/// headings as `(level content)`, lines across the page as `---`, quotes in `«»`, lists as
/// `-` or `1` with their items in `‹›`, twice if they are loose, escapes as `^` and the character, and line endings as `/`, or as `!/` if they are hard.
/// A table is its rows and the marks of its columns, each in `⟨⟩`. HTML is in `⟦⟧` as a block and in `⟨⟩` in a text, and what is shown of an address in `@()`. Links are
/// `⦅text→address"title"⦆`, comments are in `⟪⟫`, images the same after a `!`, references `⦅text⇒[label]⦆`, with `?` instead of the
/// arrow if there is no definition, and definitions `⦅[label]→address"title"⦆`. Blocks are apart by a space.
fn short(source: &str) -> String {
    let note = parse(source).unwrap();
    short_blocks(&note, note.root())
}

fn short_blocks(note: &Document, id: NodeId) -> String {
    let blocks = note.children(id).map(|id| short_node(note, id));
    blocks.collect::<Vec<_>>().join(" ")
}

fn short_node(note: &Document, id: NodeId) -> String {
    let text = note.source(id);
    let children = || -> String { note.children(id).map(|id| short_node(note, id)).collect() };
    match note.kind(id) {
        Kind::Paragraph => children(),
        Kind::Heading(level) => format!("({level} {})", children()),
        Kind::ThematicBreak => "---".to_string(),
        Kind::Quote => format!("«{}»", short_blocks(note, id)),
        Kind::List {
            is_ordered,
            is_loose,
        } => {
            let marker = if is_ordered { "1" } else { "-" };
            marker.repeat(1 + usize::from(is_loose)) + &children()
        }
        Kind::Item => format!("‹{}›", short_blocks(note, id)),
        Kind::Info => children() + "|",
        Kind::Table => children(),
        Kind::TableRow => {
            let cells = note.children(id).map(|id| short_node(note, id));
            format!("⟨{}⟩", cells.collect::<Vec<_>>().join("|"))
        }
        Kind::TableCell => children(),
        Kind::TableColumn(_) => format!("⟨{text}⟩"),
        Kind::IndentedCode | Kind::FencedCode => format!("[{}]", children()),
        Kind::CodeSpan => format!("<{}>", children()),
        Kind::Math { is_display: false } => format!("∑{}∑", children()),
        Kind::Math { is_display: true } => format!("∑∑{}∑∑", children()),
        Kind::MathBlock => format!("∫{}∫", children()),
        Kind::Escape => text.replace('\\', "^"),
        Kind::Entity => format!("‘{text}’"),
        Kind::Wikilink => format!("{{{}}}", children()),
        Kind::Embed => format!("!{{{}}}", children()),
        Kind::Fragment => format!("#{text}"),
        Kind::Alias => format!("|{text}"),
        Kind::HardBreak => "!/".to_string(),
        Kind::Html => format!("⟦{}⟧", children()),
        Kind::InlineHtml => format!("⟨{}⟩", children()),
        Kind::Address => format!("@({})", children()),
        Kind::Comment => format!("⟪{}⟫", children()),
        Kind::Tag => format!("‹{text}›"),
        Kind::BlockId => format!("‹{text}›"),
        Kind::Emphasis => format!("/{}/", children()),
        Kind::Strong => format!("+{}+", children()),
        Kind::Strikethrough => format!("-{}-", children()),
        Kind::FootnoteReference => format!("‹{text}›"),
        Kind::InlineFootnote => format!("‹^{}›", children()),
        Kind::FootnoteDefinition => format!("‹{} {}›", text.split(']').next().unwrap(), children()),
        Kind::Highlight => format!("={}=", children()),
        Kind::Link | Kind::Definition => format!("⦅{}⦆", children()),
        Kind::Image => format!("!⦅{}⦆", children()),
        Kind::Reference | Kind::ImageReference => {
            let mark = if note.kind(id) == Kind::Reference {
                ""
            } else {
                "!"
            };
            let arrow = if note.definition(id).is_some() {
                "⇒"
            } else {
                "?"
            };
            let is_label = |id: &NodeId| note.kind(*id) == Kind::Label;
            let of = |with_label: bool| -> String {
                let children = note.children(id).filter(|id| is_label(id) == with_label);
                children.map(|id| short_node(note, id)).collect()
            };
            format!("{mark}⦅{}{arrow}{}⦆", of(false), of(true))
        }
        Kind::Destination => format!("→{}", children()),
        Kind::Title => format!("\"{}\"", children()),
        Kind::Alt => children(),
        Kind::Label => format!("[{}]", children()),
        _ => text.replace("\r\n", "/").replace(['\r', '\n'], "/"),
    }
}

#[test]
fn headings_with_marks() {
    // commonmark/atx-headings
    assert_eq!(short("# a\n## a\n###### a\n"), "(1 a) (2 a) (6 a)");
    assert_eq!(short("####### foo\n"), "####### foo");
    assert_eq!(short("#5 bolt\n\n#hash\n"), "#5 bolt ‹#hash›");
    assert_eq!(short("\\## foo\n"), "^## foo");
    assert_eq!(short("#      foo     \n"), "(1 foo)");
    assert_eq!(
        short(" ### foo\n  ## foo\n   # foo\n"),
        "(3 foo) (2 foo) (1 foo)"
    );
    assert_eq!(short("    # foo\n"), "[# foo]");
    assert_eq!(short("foo\n    # bar\n"), "foo/    # bar");
    assert_eq!(short("## foo ##\n  ###   bar    ###\n"), "(2 foo) (3 bar)");
    assert_eq!(short("# foo ######\n##### foo ##\n"), "(1 foo) (5 foo)");
    assert_eq!(short("### foo ###     \n"), "(3 foo)");
    assert_eq!(short("### foo ### b\n"), "(3 foo ### b)");
    assert_eq!(short("# foo#\n"), "(1 foo#)");
    assert_eq!(
        short("### foo \\###\n## foo #\\##\n# foo \\#\n"),
        "(3 foo ^###) (2 foo #^##) (1 foo ^#)"
    );
    assert_eq!(short("****\n## foo\n****\n"), "--- (2 foo) ---");
    assert_eq!(
        short("Foo bar\n# baz\nBar foo\n"),
        "Foo bar (1 baz) Bar foo"
    );
    assert_eq!(short("## \n#\n### ###\n"), "(2 ) (1 ) (3 )");
    // tabs/d962da7297, headings/unicode-nbsp-after-marker, boundary-markdown-inside
    assert_eq!(short("#\tFoo\n"), "(1 Foo)");
    assert_eq!(short("#\u{a0}a\n"), "#\u{a0}a");
    assert_eq!(short("# *a* `b` [[target|d]]\n"), "(1 /a/ <b> {target|d})");
    // From remark-parse 8 alone.
    assert_eq!(short("# a # #"), "(1 a)");
    assert_eq!(short("# # # a # ##b## #"), "(1 # # a # ##b##)");
    assert_eq!(short("# # #\t#"), "(1 )");
    assert_eq!(short(" \t# a"), "(1 a)");
    assert_eq!(short("a\n\t# b\n \t# c"), "a/\t# b/ \t# c");
}

#[test]
fn headings_with_a_line_below() {
    // commonmark/setext-headings
    assert_eq!(short("Foo\n-------\n\nFoo\n=\n"), "(2 Foo) (1 Foo)");
    assert_eq!(
        short("   Foo\n---\n\n  Foo\n-----\n\n  Foo\n  ===\n"),
        "(2 Foo) (2 Foo)   Foo/  ==="
    );
    assert_eq!(short("    foo\n---\n"), "[foo] ---");
    assert_eq!(short("Foo\n   ----      \n"), "Foo ---");
    assert_eq!(short("Foo\n    ---\n"), "Foo/    ---");
    assert_eq!(short("Foo  \n-----\n"), "(2 Foo)");
    assert_eq!(short("`Foo\n----\n`\n"), "(2 `Foo) `");
    // It has only one line of text.
    assert_eq!(short("Foo\nBar\n---\n"), "Foo/Bar ---");
    assert_eq!(short("Foo\nBar\n===\n"), "Foo/Bar/===");
    assert_eq!(short("\n====\n"), "====");
    assert_eq!(short("\\> foo\n------\n"), "(2 ^> foo)");
    assert_eq!(short("Foo\nbar\n\\---\nbaz\n"), "Foo/bar/^---/baz");
    // indented-code-blocks/d2d798ba61, frontmatter/boundary-second-block
    let source = "# Heading\n    foo\nHeading\n------\n    foo\n----\n";
    assert_eq!(short(source), "(1 Heading) [foo] (2 Heading) [foo] ---");
    assert_eq!(
        short("---\na: 1\n---\n\n---\nb: 2\n---\nText\n"),
        "---/a: 1/--- --- (2 b: 2) Text"
    );
    // From remark-parse 8 alone.
    assert_eq!(short("a\n--- \nb\n=== \n"), "a --- b/=== ");
    assert_eq!(short("a\n-=\n\nb\n==-"), "a/-= b/==-");
    assert_eq!(short(" \ta \t\n="), "(1 \ta)");
    assert_eq!(short("a\\\n="), "(1 a\\)");
    assert_eq!(
        short("-a\n---\n1.a\n---\n1 a\n---"),
        "(2 -a) (2 1.a) (2 1 a)"
    );
}

#[test]
fn lines_across_the_page() {
    // commonmark/thematic-breaks
    assert_eq!(short("***\n---\n___\n"), "--- --- ---");
    assert_eq!(short("+++\n\n===\n\n--\n**\n__\n"), "+++ === --/**/__");
    assert_eq!(short(" ***\n  ***\n   ***\n"), "--- --- ---");
    assert_eq!(short("    ***\n"), "[***]");
    assert_eq!(short("Foo\n    ***\n"), "Foo/    ***");
    assert_eq!(
        short("- - -\n ** * ** * **\n-     -      -\n"),
        "--- --- ---"
    );
    assert_eq!(short("- - - -    \n"), "---");
    assert_eq!(
        short("_ _ _ _ a\n\na------\n\n---a---\n"),
        "_ _ _ _ a a------ ---a---"
    );
    assert_eq!(short(" *-*\n"), " /-/");
    assert_eq!(short("Foo\n***\nbar\n"), "Foo --- bar");
    // From remark-parse 8 alone.
    assert_eq!(short(" \t***"), "---");
    assert_eq!(short("_ _\t_\n\n*** \t"), "_ _\t_ *** \t");
    assert_eq!(short("---\n==="), "---  ===".replace("  ", " "));
}

#[test]
fn quotes() {
    // commonmark/block-quotes
    let heading = "«(1 Foo) bar/baz»";
    assert_eq!(short("> # Foo\n> bar\n> baz\n"), heading);
    assert_eq!(short("># Foo\n>bar\n> baz\n"), heading);
    assert_eq!(short("   > # Foo\n   > bar\n > baz\n"), heading);
    assert_eq!(short("> bar\nbaz\n> foo\n"), "«bar/baz/foo»");
    assert_eq!(short("> foo\n---\n"), "«foo» ---");
    assert_eq!(short(">     foo\n    bar\n"), "«[foo]» [bar]");
    assert_eq!(short("> ```\nfoo\n```\n"), "«[foo]» []");
    assert_eq!(short(">\n>  \n> \n"), "«»");
    assert_eq!(short("> foo\n\n> bar\n"), "«foo» «bar»");
    assert_eq!(short("> foo\n>\n> bar\n"), "«foo bar»");
    assert_eq!(short("foo\n> bar\n"), "foo «bar»");
    assert_eq!(short("> > > foo\nbar\n"), "«««foo/bar»»»");
    assert_eq!(short(">>> foo\n> bar\n>>baz\n"), "«««foo/bar/baz»»»");
    let source = ">     code\n\n>    not code\n";
    assert_eq!(short(source), "«[code]» «   not code»");
    // commonmark/tabs/5eea125561
    assert_eq!(short(">\t\tfoo\n"), "«[\tfoo]»");
}

#[test]
fn lists() {
    // commonmark/list-items
    assert_eq!(short("- one\n\n two\n"), "-‹one›  two");
    assert_eq!(short("- one\n\n  two\n"), "--‹one two›");
    assert_eq!(short(" -    one\n\n     two\n"), "--‹one two›");
    assert_eq!(short("-one\n\n2.two\n"), "-one 2.two");
    assert_eq!(short("- foo\n\n\n  bar\n"), "--‹foo bar›");
    assert_eq!(short("123456789. ok\n"), "1‹ok›");
    assert_eq!(short("- foo\n\n      bar\n"), "--‹foo [bar]›");
    assert_eq!(short("- foo\n-\n- bar\n"), "-‹foo›‹›‹bar›");
    assert_eq!(short("10) foo\n    - bar\n"), "1‹foo -‹bar››");
    let source = "- # Foo\n- Bar\n  ---\n  baz\n";
    assert_eq!(short(source), "-‹(1 Foo)›‹(2 Bar) baz›");
    // commonmark/lists
    assert_eq!(short("- foo\n- bar\n+ baz\n"), "-‹foo›‹bar› -‹baz›");
    let source = "- foo\n\n- bar\n\n\n- baz\n";
    assert_eq!(short(source), "--‹foo›‹bar›‹baz›");
    let source = "- a\n - b\n  - c\n   - d\n    - e\n";
    assert_eq!(short(source), "-‹a›‹b›‹c›‹d›‹e›");
    assert_eq!(short("* a\n*\n\n* c\n"), "--‹a›‹›‹c›");
    let source = "- a\n- ```\n  b\n\n\n  ```\n- c\n";
    assert_eq!(short(source), "--‹a›‹[b//]›‹c›");
    assert_eq!(short("* a\n  > b\n  >\n* c\n"), "-‹a «b»›‹c›");
    // setext-headings/ae93c15084
    assert_eq!(short("- Foo\n---\n"), "-‹Foo› ---");
}

/// From remark-parse 8 alone.
#[test]
fn what_starts_and_ends_a_container() {
    assert_eq!(short("a\n>b\n \t > c\n"), "a «b/c»");
    assert_eq!(short("a\n2. b\n10) c"), "a/2. b/10) c");
    assert_eq!(short("a\n1. b\n2. c"), "a 1‹b›‹c›");
    assert_eq!(short("a\n1)\n+\n"), "a 1‹› -‹›");
    assert_eq!(short("- a\n- - -\n- b"), "-‹a› --- -‹b›");
    assert_eq!(short("- 1. > a\nb"), "-‹1‹«a/b»››");
    assert_eq!(short("1) a\n2. b"), "1‹a› 1‹b›");
    // A list looks for less than a paragraph or a quote.
    assert_eq!(short("- a\n# b"), "-‹a› (1 b)");
    assert_eq!(short("- a\n~~~"), "-‹a› []");
    assert_eq!(short("- a\n> b"), "-‹a «b»›");
    assert_eq!(short("- a\nb\n==="), "-‹a/b/===›");
    assert_eq!(short("> a\nb\n==="), "«a» (1 b)");
    assert_eq!(short("> a\n2. b"), "«a/2. b»");
    assert_eq!(short("> a\n1) b"), "«a» 1‹b›");
    assert_eq!(short("> a\n\tb"), "«a» [b]");
    // Any white space ends them.
    assert_eq!(short("- a\n\u{a0}\nb"), "-‹a› \u{a0}/b");
    assert_eq!(short("> a\n\u{a0}\nb"), "«a» \u{a0}/b");
}

/// From remark-parse 8 alone. All lines of an item lose the same, and no more than its marker is long.
#[test]
fn what_is_taken_off_the_lines_of_an_item() {
    assert_eq!(short("-\n  a\n   b"), "-‹ a/  b›");
    assert_eq!(short("- a\n\n   b\n    c"), "--‹a  b/  c›");
    assert_eq!(short("- a\n      b\n c"), "-‹a/     b/c›");
    // A line without any does not count. In remark-parse 8 the others keep theirs because of it.
    assert_eq!(short("- a\n    b\nc"), "-‹a/  b/c›");
    assert_eq!(short("-\ta\n\tb\n\n\t\tc"), "--‹a/b [c]›");
    assert_eq!(short("-     a\n      b"), "-‹[a/b]›");
    // Of the first nine numbers, with a dot, one column more. That is an accident, but seen.
    assert_eq!(short("1. a\n\n    b"), "11‹a b›");
    assert_eq!(short("1) a\n\n    b"), "11‹a  b›");
    assert_eq!(short("10. a\n\n     b"), "11‹a  b›");
}

/// From remark-parse 8 alone. Where the content starts decides what goes on with an item.
#[test]
fn where_the_content_of_an_item_starts() {
    // More than four spaces after the marker are one, and code.
    assert_eq!(short("-     a\n\n  b"), "--‹[a] b›");
    // What is nearly a marker counts as if it was indentation.
    assert_eq!(short("- a\n\n *b"), "--‹a *b›");
    assert_eq!(short("- a\n\n b"), "-‹a›  b");
    // Only below ten is there a column more.
    assert_eq!(short("10.  a\n\n      b"), "11‹a  b›");
    assert_eq!(short("01.  a\n\n      b"), "11‹a b›");
}

/// From remark-parse 8 alone. Each of these is just at a limit.
#[test]
fn limits_of_items() {
    assert_eq!(short("- a\n* b"), "-‹a› -‹b›");
    assert_eq!(short("10000. a\n\n    b"), "1‹a› [b]");
    assert_eq!(short("10000. a\n\n     b"), "11‹a b›");
    assert_eq!(short("-    a\n\n     b"), "--‹a b›");
    assert_eq!(short("-    a\n\n    b"), "-‹a› [b]");
    assert_eq!(short("-     a\n\n     b"), "--‹[a]    b›");
    // A line of spaces is only blank if none is left.
    assert_eq!(short("- a\n     \n  b\n"), "-‹a b›");
    assert_eq!(short("- a\n  \n  b\n"), "--‹a b›");
    // What is taken off the lines does not depend on one with nothing but a space.
    assert_eq!(short("- a\n \n      b\n"), "--‹a [b]›");
    assert_eq!(short("1. a\n\n        b"), "11‹a [b]›");
    assert_eq!(short("1) a\n\n        b"), "11‹a [ b]›");
    assert_eq!(short("-\ta\n\n        b"), "--‹a [b]›");
    // Where an item ends that has a blank line after it: behind what the containers around it take.
    let ends = |source: &str| -> Vec<_> {
        let note = parse(source).unwrap();
        let items = note.walk().filter(|id| note.kind(*id) == Kind::Item);
        items.map(|id| note.span(id)).collect()
    };
    assert_eq!(ends("- a\n  \n- b\n"), [0..6, 7..10]);
    assert_eq!(ends("> - a\n>   \n> - b"), [2..10, 13..16]);
}

/// What is too deep is text, and none of it is lost.
#[test]
fn containers_have_a_limit() {
    let innermost = |source: &str| {
        let note = parse(source).unwrap();
        let mut last = note.root();
        let mut depth = 0;
        while let Some(child) = note.first_child(last) {
            if note.kind(child) == Kind::Paragraph {
                return (depth, note.source(child).to_string());
            }
            depth += 1;
            last = child;
        }
        panic!("no paragraph");
    };
    let quotes = |count| ">".repeat(count) + "a";
    assert_eq!(innermost(&quotes(400)), (400, "a".into()));
    assert_eq!(innermost(&quotes(403)), (400, ">>>a".into()));
    let lists = |count| "- ".repeat(count) + "a";
    assert_eq!(innermost(&lists(200)), (400, "a".into()));
    assert_eq!(innermost(&lists(202)), (400, "- - a".into()));
    // A list needs room for itself and for its item.
    assert_eq!(
        innermost(&(">".to_string() + &lists(201))),
        (399, "- - a".into())
    );
}

/// From remark-parse 8 alone. A fence that is not closed has the last line ending of its block, which a
/// quote does not have.
#[test]
fn line_endings_belong_to_the_block() {
    assert_eq!(short("> ```\n> a\n"), "«[a]»");
    assert_eq!(short("> ```\n> a\n>\n"), "«[a/]»");
    assert_eq!(short("- ```\n  a\n"), "-‹[a]›");
    assert_eq!(short("- ```\n  a\n\n- b\n"), "--‹[a/]›‹b›");
    // It goes up to the end of the block, though its text does not.
    assert_eq!(blocks("- ```\n  a\n  \n")[0].1, "- ```\n  a\n  ");
    let note = parse("- ```\n  a\n  \n").unwrap();
    let code = note.walk().find(|id| note.kind(*id) == Kind::FencedCode);
    assert_eq!(note.source(code.unwrap()), "```\n  a\n  ");
    // So white space at the end does not end a paragraph.
    assert_eq!(short(">\n> a\n>  \n"), "«a/ »");
}

/// What they say, and what the metadata has of them, is in `comments.rs`.
#[test]
fn comments_as_blocks() {
    // in-comments/heading--then-text-whole-block, comments/malformed-unclosed-block
    let source = "Above\n\n%%\n### Stairs\nText\n%%\n# Below\n";
    assert_eq!(short(source), "Above ⟪/### Stairs/Text/⟫ (1 Below)");
    assert_eq!(short("%%\na\n\n# b\n\n---\nc\n=\n"), "⟪/a//# b//---/c/=⟫");
    // in-comments/divider--stars-whole-block, task--numbered-with-blank-lines
    assert_eq!(short("%%\n***\n%%\n\n# b"), "⟪/***/⟫ (1 b)");
    assert_eq!(short("%%\n\n1. [ ] a\n\n%%\n\nb"), "⟪//1. ⦅ ?⦆ a//⟫ b");
    assert_eq!(short("%%\n\n%%\n\n# c\n---"), "⟪//⟫ (1 c) ---");
    // It ends right behind the next `%%`: comments/boundary-percent-marks-end-behind-heading,
    // in-comments/code-block--percents-in-code
    assert_eq!(short("%%\n# a %%\n# b"), "⟪/# a ⟫ (1 b)");
    assert_eq!(
        short("%%\n```\n%%\n```\nafter\n%%\n"),
        "⟪/```/⟫ [after/%%/]"
    );
    assert_eq!(short("%%\n\n\ta%%\n# b\n"), "⟪//\ta⟫ (1 b)");
    // Or with what it is in: comments/malformed-never-closed-in-quote, malformed-never-closed-in-item,
    // across-blocks/comment--from-one-list-to-the-next
    assert_eq!(short("> %%\n> a\n>\n> # b\n\n# d"), "«⟪/a//# b⟫» (1 d)");
    assert_eq!(
        short("- %%\n  a\n\n  # b\n\n  - c\n- d\n\n# e\n"),
        "--‹⟪/a//# b//- c⟫›‹d› (1 e)"
    );
    let source = "- iron\n- %% brass\n\nText\n\n- tin %%\n- lead";
    assert_eq!(short(source), "-‹iron›‹⟪ brass⟫› Text -‹tin %%›‹lead›");
    // comments/boundary-open-math-block-within
    assert_eq!(short("%%\n$$\nx\n%%\n\n# a"), "⟪/$$/x/⟫ (1 a)");
    // line-endings/boundary-crlf-comment
    assert_eq!(short("%%\r\na\r\n%%\r\nb\r\n"), "⟪/a/⟫ b");
}

#[test]
fn what_starts_a_comment_as_a_block() {
    // comments/boundary-percent-marks-text-beside-opening-mark, malformed-percent-marks-note-to-self,
    // boundary-indented-opening, boundary-percent-marks-dollar-on-opening-line
    let source = "%% TODO: check\nthe date\n%%\n\n# H\n\n- a";
    assert_eq!(short(source), "⟪ TODO: check/the date/⟫ (1 H) -‹a›");
    assert_eq!(short("%% note to self\n\n# H"), "⟪ note to self//# H⟫");
    assert_eq!(
        short("  %%\n  hidden\n  %%\nshown\n"),
        "⟪/  hidden/  ⟫ shown"
    );
    assert_eq!(short("%% 5 $\n# b\n"), "⟪ 5 $/# b⟫");
    // It interrupts a paragraph, a list and a table: comments/boundary-percent-marks-marks-below-text,
    // in-lists/comment--around-items, in-comments/table--between-rows
    assert_eq!(short("a\n%%\nx\n\n%%\n\n# H\n"), "a ⟪/x//⟫ (1 H)");
    assert_eq!(
        short("- iron\n%%\n- hidden\n%%\n- brass\n"),
        "-‹iron› ⟪/- hidden/⟫ -‹brass›"
    );
    let source = "|S|Y|\n|-|-|\n%%\n|T|1|\n%%\n|G|2|\n";
    assert_eq!(short(source), "⟨S|Y⟩⟨-⟩⟨-⟩ ⟪/|T|1|/⟫ |G|2|");
    // And a quote, which is a guess.
    assert_eq!(short("> a\n%%\n> b\n%%\n> c"), "«a» ⟪/> b/⟫ «c»");
    // Not with another `%` on its line, one is enough: malformed-percent-marks-one-percent-on-opening-line,
    // malformed-percent-marks-three-percent-then-two, malformed-five-percent
    assert_eq!(short("%% 5 % a\n# b\n%%"), "%% 5 % a (1 b) ⟪⟫");
    assert_eq!(short("%%%\n# a\n%%"), "%%% (1 a) ⟪⟫");
    assert_eq!(short("%%%%%\na\n%%\nb\n"), "⟪⟫%/a ⟪/b⟫");
    // Nor after text, or in code: malformed-percent-marks-opened-in-text-closed-below, in-comments/list--opened-in-item
    assert_eq!(short("a %% b\n%%\n\n# H\n"), "a %% b ⟪//# H⟫");
    assert_eq!(
        short("- iron %%\n- brass\n- tin %% end\n"),
        "-‹iron %%›‹brass›‹tin %% end›"
    );
    assert_eq!(short("    %%\n# a"), "[%%] (1 a)");
    // An indented line goes on with a paragraph. Not captured with `%%`.
    assert_eq!(short("a\n    %%\n# b"), "a/    %% (1 b)");
    assert_eq!(short("a\n   %%\n# b"), "a ⟪/# b⟫");
}

#[test]
fn a_block_can_start_right_after_a_comment() {
    // comments/boundary-heading-right-after-the-end, boundary-heading-stuck-to-the-end, boundary-text-after-closing
    assert_eq!(short("%%\na\n%% # b\n\nc\n"), "⟪/a/⟫ (1 b) c");
    assert_eq!(short("%%\na\n%%# b\n\nc\n"), "⟪/a/⟫ (1 b) c");
    assert_eq!(short("%%\nhidden\n%% shown\n"), "⟪/hidden/⟫  shown");
    // boundary-list-right-after-the-end, boundary-quote-right-after-the-end
    assert_eq!(short("%%\na\n%% - b\n- c\n"), "⟪/a/⟫ -‹b›‹c›");
    assert_eq!(short("%%\na\n%% > b\n> c\n"), "⟪/a/⟫ «b/c»");
    // The same names with -in-quote and -in-item.
    assert_eq!(short("> %%\n> a\n> %% # b\n>\n> c\n"), "«⟪/a/⟫ (1 b) c»");
    assert_eq!(short("> %%\n> a\n> %% - b\n> - c\n"), "«⟪/a/⟫ -‹b›‹c›»");
    assert_eq!(short("- %%\n  a\n  %% > b\n  > c\n"), "-‹⟪/a/⟫ «b/c»›");
    assert_eq!(short("- %%\n  a\n  %% - b\n  - c\n"), "-‹⟪/a/⟫ -‹b›‹c››");
    // No capture: any other block, also the next comment, and only white space.
    assert_eq!(short("%%\n%%```\na\n```\nb"), "⟪/⟫ [a] b");
    assert_eq!(short("%%\n%%    a\nb"), "⟪/⟫ [a] b");
    assert_eq!(short("%%\n%%|a|\n|-|\n|b|"), "⟪/⟫ ⟨a⟩⟨-⟩⟨b⟩");
    assert_eq!(short("%%\n%%a\n===\nb"), "⟪/⟫ (1 a) b");
    assert_eq!(short("%%\na%%%%b\nc\n%%d"), "⟪/a⟫ ⟪b/c/⟫ d");
    assert_eq!(short("%%\n%% %%a%% b"), "⟪/⟫  ⟪a⟫ b");
    assert_eq!(short("%%\n%%  \n\nb"), "⟪/⟫ b");
    assert_eq!(short("> %%\n> %%\nb"), "«⟪/⟫ b»");
    // The places are those in the file.
    let note = parse("%%\né\n%% # b\n").unwrap();
    let spans: Vec<_> = note.children(note.root()).map(|id| note.span(id)).collect();
    assert_eq!(spans, [0..8, 8..12]);
}

#[test]
fn comments_in_a_text() {
    // comments/minimal-inline, boundary-empty, boundary-space-only, boundary-two-in-line, unicode-touching-cjk
    assert_eq!(short("a %%hidden%% b"), "a ⟪hidden⟫ b");
    assert_eq!(short("a %%%% b"), "a ⟪⟫ b");
    assert_eq!(short("a %% %% b"), "a ⟪ ⟫ b");
    assert_eq!(short("%%a%% b %%c%% d"), "⟪a⟫ b ⟪c⟫ d");
    assert_eq!(short("文%%字%%列"), "文⟪字⟫列");
    // malformed-three-percent, beside-text/comment--percent-signs, malformed-single-percent
    assert_eq!(short("a %%%b%%% c"), "a ⟪%b⟫% c");
    assert_eq!(
        short("50%%% and 50 %% of 100 %% left"),
        "50⟪% and 50 ⟫ of 100 %% left"
    );
    assert_eq!(short("50% a %b% c"), "50% a %b% c");
    // boundary-percent-marks-closed-then-opened-in-line
    assert_eq!(short("%%a%% b %%c\n# d\n"), "⟪a⟫ b %%c (1 d)");
    // It ends on its line: boundary-across-lines, boundary-across-paragraphs
    assert_eq!(short("a %%hidden\nstill%% b"), "a %%hidden/still%% b");
    assert_eq!(short("a %%hidden\n\nstill%% b"), "a %%hidden still%% b");
    // in-comments/tag--plain-between-lines, highlight--word-in-line
    assert_eq!(short("One %%two\n#a\nb%% c"), "One %%two/‹#a›/b%% c");
    // In a heading, a cell, a link and emphasis: boundary-in-heading, boundary-in-link-text,
    // tables/boundary-comment-in-cell, in-emphasis/comment--word-italic
    assert_eq!(short("# a %%b%% c"), "(1 a ⟪b⟫ c)");
    assert_eq!(short("[a %%b%% c](d)"), "⦅a ⟪b⟫ c→d⦆");
    assert_eq!(
        short("|a %%x%%|b|\n|-|-|\n|%%c%%|d|"),
        "⟨a ⟪x⟫|b⟩⟨-⟩⟨-⟩⟨⟪c⟫|d⟩"
    );
    assert_eq!(short("*%%secret%%* with"), "/⟪secret⟫/ with");
    // in-tables/comment--over-two-cells
    assert_eq!(
        short("|A|B|\n|-|-|\n|a %%b|c%% d|"),
        "⟨A|B⟩⟨-⟩⟨-⟩⟨a %%b|c%% d⟩"
    );
}

#[test]
fn what_starts_first_counts_beside_a_comment() {
    // comments/malformed-closing-in-code, boundary-in-code, boundary-escaped
    assert_eq!(short("a %%b `%%` c"), "a ⟪b `⟫` c");
    assert_eq!(short("`%%a%%`"), "<%%a%%>");
    assert_eq!(short("\\%\\%a%% and \\%%b%%"), "^%^%a⟪ and \\⟫b%%");
    // emphasis/boundary-stars-star-in-comment, links/malformed-link-end-in-comment
    assert_eq!(short("*a %%b* c%% d* e"), "/a %%b/ c%% d* e");
    assert_eq!(short("[a %%b](c)%% d](e)"), "⦅a %%b→c⦆%% d](e)");
    // boundary-html-within, boundary-open-html-within, malformed-percent-marks-html-comment-across-the-end,
    // in-html/comment--in-attribute
    assert_eq!(short("a %%<b>c</b>%% d"), "a ⟪⟨<b>⟩c⟨</b>⟩⟫ d");
    assert_eq!(short("a %%<b>c%% d"), "a ⟪⟨<b>⟩c⟫ d");
    assert_eq!(short("%% <!-- %% --> x"), "⟪ <!-- ⟫ --> x");
    assert_eq!(
        short("<b c=\"%%x%%\">d</b> <!-- %%y -->e%%"),
        "⟨<b c=\"%%x%%\">⟩d⟨</b>⟩ ⟨<!-- %%y -->⟩e%%"
    );
    // What is in it does not go on over its end: in-comments/wikilink--closing-in-target. The others are guesses.
    assert_eq!(
        short("Go %%to [[Harb%%our]] now"),
        "Go ⟪to [[Harb⟫our]] now"
    );
    assert_eq!(short("%%a [b%%c](d) [e](f)"), "⟪a [b⟫c](d) ⦅e→f⦆");
    assert_eq!(short("%%*a%%b*"), "⟪*a⟫b*");
    assert_eq!(short("%% <b c=\"%%\"> d"), "⟪ <b c=\"⟫\"> d");
    assert_eq!(
        short("%% www.a.bc %% www.a.bc/%%"),
        "⟪ @(www.a.bc) ⟫ @(www.a.bc/%%)"
    );
    // Nor over its end that comes after what is in it: in-link-text/comment--with-spaces-wikilink
    assert_eq!(short("%%a [[b]]%% [[c|%% d %%]]"), "⟪a {b}⟫ {c|%% d %%}");
}

#[test]
fn what_ends_maths() {
    // math/boundary-heading-right-after-the-end, …-stuck-to-the-end, boundary-list-right-after-the-end: with
    // something after it, `$$` ends nothing.
    assert_eq!(short("$$\nx\n$$ # b\n\n# c"), "∫x/$$ # b//# c∫");
    assert_eq!(short("$$\nx\n$$# b\n\n# c"), "∫x/$$# b//# c∫");
    assert_eq!(short("$$\nx\n$$ - b\n- c\n"), "∫x/$$ - b/- c∫");
    assert_eq!(short("$$\nx\n$$ > b\n> c\n$$\n# d"), "∫x/$$ > b/> c∫ (1 d)");
    // Text before it is fine, by math/boundary-across-paragraphs. Spaces can follow, but no tab and no text:
    // boundary-dollar-marks-tab-after-end, malformed-dollar-marks-text-after-end.
    assert_eq!(short("$$a\n\nb$$\n# c"), "∫a//b∫ (1 c)");
    assert_eq!(short("$$\nx\n$$  \n# c"), "∫x∫ (1 c)");
    assert_eq!(short("$$\nx\n$$\t\n\n# c"), "∫x/$$\t//# c∫");
    assert_eq!(short("$$\nx\n$$ y\n\n# c"), "∫x/$$ y//# c∫");
    // math/malformed-never-closed-in-item
    assert_eq!(short("- $$\n  x\n\n  # b\n\n# e"), "--‹∫x//# b∫› (1 e)");
    // math/boundary-block-comment-across-the-end, comments/boundary-open-math-block-within: the first one counts.
    assert_eq!(short("$$\nx\n%%\n$$\n\n# a"), "∫x/%%∫ (1 a)");
    assert_eq!(short("$$\n\n%%\nx\n$$\n\n# a"), "∫/%%/x∫ (1 a)");
    assert_eq!(short("%%\n$$\n%%\n$$\n\n# a"), "⟪/$$/⟫ ∫/# a∫");
}

#[test]
fn what_starts_maths_as_a_block() {
    // math/boundary-dollar-marks-latex-beside-opening-mark, -percent-on-opening-line
    let source = "$$\\begin{aligned}\na &= b\n\\end{aligned}\n$$\n\n# H\n\n- a";
    let expected = "∫\\begin{aligned}/a &= b/\\end{aligned}∫ (1 H) -‹a›";
    assert_eq!(short(source), expected);
    assert_eq!(short("$$ 5 %\n# b"), "∫5 %/# b∫");
    // math/malformed-dollar-marks-opened-in-text-closed-below: text before it keeps it from that, so the last line
    // opens one.
    assert_eq!(short("So $$x\n= 1\n$$\n\n# H"), "So $$x/= 1 ∫/# H∫");
    // The same in quotes and lists, which end what is open.
    let source = "- $$x\n  > y\n  $$\n\n  # H\n- So $$x\n  $$\n\n  # y\n\n# I";
    let expected = "--‹∫x/> y∫ (1 H)›‹So $$x ∫/# y∫› (1 I)";
    assert_eq!(short(source), expected);
    // Not if its character is in the rest of the line, once is enough: math/malformed-empty-inline,
    // -uneven, -triple-dollars, malformed-dollar-marks-two-then-one-dollar, boundary-dollar-marks-block-in-line-then-text
    for (line, expected) in [
        ("$$x$$", "∑∑x∑∑"),
        ("$$ and $ $", "$$ and $ $"),
        ("$$x$ and $y$$", "∑∑x$ and $y∑∑"),
        ("$$$x$$$", "∑∑$x∑∑$"),
        ("$$a $b", "$$a $b"),
        ("$$x$$ and more", "∑∑x∑∑ and more"),
    ] {
        let below = short(&format!("{line}\n# b"));
        assert_eq!(below, format!("{expected} (1 b)"));
        let below = short(&format!("a\n{line}\n# b"));
        assert_eq!(below, format!("a/{expected} (1 b)"));
    }
    // math/malformed-dollar-marks-price-to-the-end
    assert_eq!(short("$$ 5\n\n# H\n\n- a"), "∫5//# H//- a∫");
    // math/boundary-text-around-block, tables/boundary-grid-then-math
    assert_eq!(short("a\n$$\nx\n$$\nb"), "a ∫x∫ b");
    assert_eq!(short("|a|\n|-|\n|b|\n$$\nx\n$$"), "⟨a⟩⟨-⟩⟨b⟩ ∫x∫");
    // But not in code: code-blocks/boundary-open-math-block-inside
    assert_eq!(short("```\n$$\n```\n# a"), "[$$] (1 a)");
    assert_eq!(short("    a\n    $$\n# a"), "[a/$$] (1 a)");
}

/// The list goes on, unlike below a comment. Captured, but not in the corpus yet.
#[test]
fn maths_ends_other_blocks() {
    assert_eq!(short("- a\n$$\nx\n$$\nb"), "-‹a ∫x∫ b›");
    assert_eq!(short("> a\n$$\nx\n$$\nb"), "«a» ∫x∫ b");
    assert_eq!(short("a\n    $$\nb"), "a/    $$/b");
}

#[test]
fn what_is_in_maths_as_a_block() {
    // math/boundary-block-heading-inside, -quote-inside and -list-inside
    assert_eq!(short("$$\n# c\n$$\n"), "∫# c∫");
    assert_eq!(short("$$\n> c\n$$\n"), "∫> c∫");
    assert_eq!(short("$$\n- c\n$$\n"), "∫- c∫");
    assert_eq!(short("$$\n%%\n- a\n$$\n- b"), "∫%%/- a∫ -‹b›");
    // math/malformed-empty-block
    assert_eq!(short("$$\n$$\na"), "∫∫ a");
    // math/boundary-dollar-marks-marks-below-text: a last line that is empty keeps its ending. It is alone.
    let source = "a\n$$\nx\n\n$$\n\n# b\n\n- c\n";
    assert_eq!(short(source), "a ∫x//∫ (1 b) -‹c›");
    // The spaces after the first mark go, but no others, and no tab. Those of an item are none of the maths.
    assert_eq!(short("$$ \t x \n  y \n z $$ \n"), "∫\t x /  y / z∫");
    assert_eq!(short("$$\n  x\n  y  $$\n"), "∫  x/  y∫");
    assert_eq!(short("$$\n\n\nx\n\n\ny$$\n"), "∫//x///y∫");
    assert_eq!(short("$$$$\n"), "∫∫");
    assert_eq!(short("- $$\n  x\n    y\n  $$\n"), "-‹∫x/  y∫›");
    // math/boundary-heading-right-after-the-end-in-quote
    assert_eq!(short("> $$\n> x\n> $$ # b\n>\n> c"), "«∫x/$$ # b//c∫»");
    assert_eq!(short("$$  \r\nx\r\n$$\r\n"), "∫x∫");
}

#[test]
fn maths_in_a_text() {
    // math/minimal-in-sentence, boundary-inside-word, -block-in-line, beside-text/math-block--one-line-between-words
    assert_eq!(short("Let $x$ be."), "Let ∑x∑ be.");
    assert_eq!(short("a$x$b"), "a∑x∑b");
    assert_eq!(short("one$$s = vt$$two"), "one∑∑s = vt∑∑two");
    // math/boundary-space-after-opening, -space-before-closing, malformed-unclosed-inline
    for source in ["$ x$", "$x $", "$x", "$", "$$", "a $\tx$", "a $x\t$", "$$$"] {
        assert_eq!(short(&format!("a c{source} b\n")), format!("a c{source} b"));
    }
    // beside-text/inline-math--digit-after, math/boundary-prices
    assert_eq!(short("$x$2 and $x$y and a$x$"), "∑x$2 and $x∑y and a∑x∑");
    assert_eq!(short("It costs $5 or $10."), "It costs $5 or $10.");
    // math/boundary-escaped-dollars
    assert_eq!(
        short("\\$x$ and $x\\$ and $x\\$y$"),
        "^$x$ and ∑x\\$ and $x\\$y∑"
    );
    // Nothing is read in it: math/boundary-code-inside, -emphasis-inside, -comment-inside, -wikilink-inside, -html-inside
    for inside in [
        "a `c` b",
        "a *c* b",
        "a %%c%% b",
        "a [[c]] b",
        "a <b>c</b> b",
        "a #c ^d",
    ] {
        assert_eq!(
            short(&format!("${inside}$ %%d%%")),
            format!("∑{inside}∑ ⟪d⟫")
        );
    }
    // What starts first counts: math/boundary-in-code, -in-emphasis, -open-comment-within
    assert_eq!(short("`a $b` c$"), "<a $b> c$");
    assert_eq!(short("*a $x*y$ b*"), "/a $x/y$ b*");
    assert_eq!(short("$x %% y$ a %% b"), "∑x %% y∑ a %% b");
    assert_eq!(short("a %%$x%% b$ c"), "a ⟪$x⟫ b$ c");
    // comments/boundary-open-math-within: what is in a comment has its end there, and the tag behind it counts.
    assert_eq!(short("%%a $b%% #tag c$ #t2"), "⟪a $b⟫ ‹#tag› c$ ‹#t2›");
    // It ends with what it is in: in-emphasis/inline-math--with-underscores-bold, in-link-text/inline-math--simple-note-link,
    // in-tables/inline-math--pipe-escaped, math-block--pipes-bare
    assert_eq!(
        short("**the $a_1 * b_1 * c$ key**"),
        "+the ∑a_1 * b_1 * c∑ key+"
    );
    assert_eq!(short("[by $h = 2r$](a)"), "⦅by ∑h = 2r∑→a⦆");
    assert_eq!(
        short("|a|b|\n|-|-|\n|$\\|x\\|$|$$|x|$$|"),
        "⟨a|b⟩⟨-⟩⟨-⟩⟨∑\\|x\\|∑|$$|x|$$⟩"
    );
    assert_eq!(short("*$a* $b$"), "/$a/ ∑b∑");
}

/// Captured, but not in the corpus yet.
#[test]
fn maths_from_a_trial() {
    assert_eq!(short("a ($x$), \"$y$\": $z$."), "a (∑x∑), \"∑y∑\": ∑z∑.");
    assert_eq!(short("a $x +\ny$ b"), "a ∑x +/y∑ b");
    assert_eq!(short("$$x\n+ y$$\n\n# a"), "∫x/+ y∫ (1 a)");
    let prices = "From $5 to $10, or US$3 and 4$ each.";
    assert_eq!(short(prices), "From ∑5 to $10, or US$3 and 4∑ each.");
    assert_eq!(
        short("It costs $5 and $x$ is a."),
        "It costs ∑5 and $x∑ is a."
    );
    assert_eq!(short("$x = \\$5$ a"), "∑x = \\$5∑ a");
    assert_eq!(
        short("a \\(x^2\\) and \\[y^2\\] b"),
        "a ^(x^2^) and ^[y^2^] b"
    );
    assert_eq!(short("[[target|a $x$ b]]"), "{target|a $x$ b}");
    assert_eq!(short("$x\n+ y$"), "$x -‹y$›");
    assert_eq!(short("- $$x$$\n- a $$y$$ b"), "-‹∑∑x∑∑›‹a ∑∑y∑∑ b›");
}

/// Captured, but not in the corpus yet, except where it says otherwise.
#[test]
fn blank_lines_at_the_end_of_maths() {
    // How many line endings there are then, behind a text and without one.
    for (blank, behind, alone) in [
        (0, 0, 0),
        (1, 2, 1),
        (2, 2, 1),
        (3, 4, 3),
        (4, 4, 3),
        (5, 6, 5),
        (6, 6, 5),
    ] {
        let lines = "\n".repeat(blank);
        let [behind, alone] = [behind, alone].map(|it| "/".repeat(it));
        for source in [
            format!("$$\nx\n{lines}$$\n"),
            format!("$$\nx\n{lines}"),
            format!("$$ x\n{lines}$$\n"),
            format!("$$\r\nx\r\n{}$$", lines.replace('\n', "\r\n")),
        ] {
            assert_eq!(short(&source), format!("∫x{behind}∫"), "{source:?}");
        }
        assert_eq!(short(&format!("$$\n{lines}$$\n")), format!("∫{alone}∫"));
        // Not captured: one never closed, and one in an item.
        assert_eq!(short(&format!("$$\n{lines}")), format!("∫{alone}∫"));
        let item = short(&format!("- $$\n  x\n{lines}  $$\n"));
        assert!(item.ends_with(&format!("-‹∫x{behind}∫›")), "{item}");
    }
    // One with spaces is not blank.
    assert_eq!(short("$$\nx\n  \n$$\n"), "∫x/  ∫");
    assert_eq!(short("$$\nx\n\t\n\n$$\n"), "∫x/\t//∫");
    assert_eq!(short("$$\nx\t$$\n"), "∫x\t∫");
}

/// Captured, but not in the corpus yet, except where it says otherwise.
#[test]
fn as_many_marks_end_maths() {
    assert_eq!(short("$$$$\nx\n$$\ny\n"), "∫x/$$/y∫");
    assert_eq!(short("$$$$\nx\n$$$\ny\n"), "∫x/$$$/y∫");
    assert_eq!(short("$$$$\nx\n$$$$\ny\n"), "∫x∫ y");
    assert_eq!(short("$$$$  \nx\n"), "∫x∫");
    assert_eq!(short("$$$\nx\n$$$\ny\n"), "∫x∫ y");
    assert_eq!(short("$$$\nx\n$$\nz\n$$$\ny\n"), "∫x/$$/z∫ y");
    assert_eq!(short("$$$ x\ny\n$$$\nz\n"), "∫x/y∫ z");
    assert_eq!(short("$$\nx\n$$$$\ny\n"), "∫x∫ y");
    assert_eq!(short("$$$$$\nx\n"), "∫x∫");
    assert_eq!(short("$$$\n"), "∫∫");
    assert_eq!(short("a\n$$$$\n"), "a ∫∫");
    assert_eq!(short("$$\nx$$$\ny\n"), "∫x∫ y");
    assert_eq!(short("$$$\nx$$\ny\n"), "∫x$$/y∫");
}

/// Captured, but not in the corpus yet, except where it says otherwise.
#[test]
fn more_maths_in_a_text() {
    // White space next to `$$` is a part of it.
    assert_eq!(short("a $$ x $$ b"), "a ∑∑ x ∑∑ b");
    // One mark can start where two have no end. Two can have nothing in them.
    assert_eq!(short("$$x$ y"), "$∑x∑ y");
    assert_eq!(short("a $$$$ b$$"), "a ∑∑∑∑ b$$");
    // A line ending is no white space.
    assert_eq!(short("a $x\n$ b"), "a ∑x/∑ b");
    assert_eq!(short("a $\nx$ b"), "a ∑/x∑ b");
    // `\\$` is escaped too.
    assert_eq!(short("$x\\\\$ b$"), "∑x\\\\∑ b$");
    assert_eq!(short("$$\\$$ a"), "$∑\\$∑ a");
    assert_eq!(short("$$x\\\\$$ a"), "∑∑x\\\\∑∑ a");
    // The end of a link counts first.
    assert_eq!(short("[a $](b) c$"), "⦅a $→b⦆ c$");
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

#[test]
fn emphasis() {
    // commonmark/emphasis-and-strong-emphasis: 7c896f04ac, 73ea2a452a, 19bf944e04, 09907cc663, 208bd8bd3f
    assert_eq!(short("*foo bar*\n"), "/foo bar/");
    assert_eq!(short("_foo bar_\n"), "/foo bar/");
    assert_eq!(short("**foo**\n"), "+foo+");
    assert_eq!(short("***foo***\n"), "+/foo/+");
    assert_eq!(short("a *foo\nbar*\n"), "a /foo/bar/");
    // Where white space is does not count: c329781d3e, 3687b9afc1, 8ad6c528c8, 4ed74a3cb0, 0901eac63b
    assert_eq!(short("a * foo bar*\n"), "a / foo bar/");
    assert_eq!(short("_foo bar _\n"), "/foo bar /");
    assert_eq!(short("__foo bar __\n"), "+foo bar +");
    // But for nothing else: 7a2934d3bd, handwritten/emphasis/unicode-only-nbsp
    assert_eq!(short("**** is\n"), "**** is");
    assert_eq!(short("*\u{a0}*\n"), "*\u{a0}*");
    // From remark-parse 8 alone, also over lines.
    assert_eq!(short("a _\n_ b"), "a _/_ b");
    assert_eq!(short("a __\n__ b"), "a __/__ b");
    // In a word: 4ee9d01971, f2c2505614, dc4a75953c, ee3fb3c25d, 00dda6d076
    assert_eq!(short("*foo*bar\n"), "/foo/bar");
    assert_eq!(short("5_6_78\n"), "5_6_78");
    assert_eq!(short("5__6__78\n"), "5+6+78");
    assert_eq!(short("_foo_bar\n"), "_foo_bar");
    assert_eq!(short("_\u{43f}_\u{441}\n"), "/\u{43f}/\u{441}");
    // The next marker ends it: 88af0d83da, 7de419143a, b2c5956ae9, 267fc5743d, 285753ce20, 62be71b5bb
    assert_eq!(short("*foo *bar baz*\n"), "/foo /bar baz*");
    assert_eq!(
        short("*foo **bar *baz* bim** bop*\n"),
        "/foo **bar /baz/ bim** bop/"
    );
    assert_eq!(short("**foo **bar baz**\n"), "+foo +bar baz**");
    assert_eq!(short("*foo _bar* baz_\n"), "/foo _bar/ baz_");
    assert_eq!(short("*foo****\n"), "*foo****");
    assert_eq!(short("**foo***\n"), "+foo*+");
    // Runs: da6c9ff9c5, e4880d2677, 54e999d378, 076b20c47a, handwritten/emphasis/boundary-strong-after-two-stars
    assert_eq!(short("****foo****\n"), "*+*foo**+");
    assert_eq!(short("****foo*\n"), "*/**foo/");
    assert_eq!(short("a ******foo******\n"), "a +**+foo+**+");
    assert_eq!(short("foo******bar*********baz\n"), "foo+**+bar++*++baz");
    assert_eq!(short("** ***a**\n"), "+ *+a**");
    // Escapes: 69fecc3e72, 17a9c31ccd
    assert_eq!(short("foo *\\**\n"), "foo *^**");
    assert_eq!(short("foo **\\***\n"), "foo +^*+");
    // Not over two blocks: interactions/across-blocks/emphasis--quote-and-text
    assert_eq!(short("> **old\n\niron**\n"), "«**old» iron**");
}

/// The first end counts, whatever it is in.
#[test]
fn emphasis_and_other_inlines() {
    // commonmark/emphasis-and-strong-emphasis: a55f8bf1e0, 086818ff6f, 8c3cbca219
    assert_eq!(short("*a `*`*\n"), "/a `/`*");
    assert_eq!(short("**<a href=\"**\">\n"), "+<a href=\"+\">");
    assert_eq!(
        short("*<img src=\"foo\" title=\"*\"/>\n"),
        "/<img src=\"foo\" title=\"/\"/>"
    );
    // interactions/in-emphasis/external-link--angle-brackets-bold, html--unclosed-italic
    assert_eq!(
        short("a **the <https://b.c/x> key**\n"),
        "a +the @(https://b.c/x) key+"
    );
    assert_eq!(short("a *<u>open* with\n"), "a /⟨<u>⟩open/ with");
    // What starts before it counts first: handwritten/strikethrough/boundary-in-code
    assert_eq!(short("`~~a~~`\n"), "<~~a~~>");
    // handwritten/emphasis/boundary-stars-star-in-wikilink
    assert_eq!(short("*a [[b* c]] d*\n"), "/a [[b/ c]] d*");
    // From remark-parse 8 alone. What is after the end counts for nothing inside, and for all after it.
    assert_eq!(short("*a `b* c` `d`"), "/a `b/ c< >d`");
    assert_eq!(short("a *<b c* d>*<e>*"), "a /<b c/ d>/⟨<e>⟩/");
    assert_eq!(short("a **&lt**; &lt;"), "a +‘&lt’+; ‘&lt;’");
    assert_eq!(short("a **b  \nc\\\n**d"), "a +b!/c!/+d");
    assert_eq!(short("a *<!--* --> *b*"), "a /<!--/ --> /b/");
    assert_eq!(short("a *<?* <?b?>"), "a /<?/ ⟨<?b?>⟩");
    assert_eq!(short("a *``b`* ``"), "a /`<b>/ ``");
}

#[test]
fn strikethrough() {
    // handwritten/strikethrough: minimal-word, malformed-uneven, malformed-three-tildes-in-line,
    // boundary-escaped, boundary-escaped-tilde-before-end, malformed-unclosed, malformed-across-paragraphs
    assert_eq!(short("~~a~~\n"), "-a-");
    assert_eq!(short("~~a~ ~b~~\n"), "-a~ ~b-");
    assert_eq!(short("a ~~~b~~~ c\n"), "a -~b-~ c");
    assert_eq!(short("\\~~a~~ ~~b\\~~\n"), "^~~a~~ -b\\-");
    assert_eq!(short("~~a\\~~b\n"), "-a\\-b");
    assert_eq!(short("~~a\n"), "~~a");
    assert_eq!(short("~~a\n\nb~~\n"), "~~a b~~");
    // handwritten/strikethrough/boundary-around-strong
    assert_eq!(
        short("~~a **b** c~~ **a ~~b~~ c**\n"),
        "-a +b+ c- +a -b- c+"
    );
    // strikethrough/boundary-tildes-spaces-at-edges. The last three are captured, but not in the corpus.
    assert_eq!(short("~~ a~~ b ~~c ~~ d\n"), "~~ a~~ b ~~c ~~ d");
    assert_eq!(short("a ~~ b~~\n"), "a ~~ b~~");
    assert_eq!(short("a ~~b ~~~ c\n"), "a -b ~- c");
    assert_eq!(short("a ~~~~ b\n"), "a -- b");
    // From remark-parse 8 alone: at the start of a line there is white space before them, so they end nothing.
    assert_eq!(short("~~a\n~~"), "~~a/~~");
    assert_eq!(short(">~~a\n>~~"), "«~~a/~~»");
    assert_eq!(short("~~a\nb ~~~"), "-a/b ~-");
}

#[test]
fn hard_breaks() {
    // commonmark/hard-line-breaks/a85b657a03, 75256cad4d, line-breaks/boundary-hard-then-line-with-tab
    assert_eq!(short("foo\\\nbar\n"), "foo!/bar");
    assert_eq!(short("foo  \nbaz\n"), "foo!/baz");
    assert_eq!(short("a  \n\t\nb\n"), "a!/\t/b");
    // line-endings/boundary-crlf-hard-break
    assert_eq!(short("a  \r\nb\\\r\nc\r\n"), "a!/b!/c");
    // commonmark/hard-line-breaks/a2c773f368, soft-line-breaks/6e4a0bfa3f
    assert_eq!(short("foo  \n"), "foo  ");
    assert_eq!(short("foo \n baz\n"), "foo / baz");
    // Captured, but not in the corpus: nothing is lost of what follows, but the spaces.
    assert_eq!(short("a  \n_ b_"), "a!// b/");
    assert_eq!(short("a _b  \n_ c"), "a /b!// c");
    assert_eq!(short("a  \n*b* c"), "a!//b/ c");
    // From remark-parse 8 alone.
    assert_eq!(short("a \t   \nb"), "a \t!/b");
    assert_eq!(short("a  \t\nb"), "a  \t/b");
    assert_eq!(short("`a`  \nb"), "<a>!/b");
    assert_eq!(short("a\\  \nb"), "a\\!/b");
    let note = parse("a    \r\nb").unwrap();
    let breaks = note.walk().filter(|id| note.kind(*id) == Kind::HardBreak);
    let breaks: Vec<_> = breaks.map(|id| note.source(id)).collect();
    assert_eq!(breaks, ["    \r\n"]);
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
fn entities() {
    // commonmark/entity-and-numeric-character-references/e745966d02, 9ef3149410, 548f863c4a, 01bc8f6592
    let source = "&nbsp &x; &#; &#x;\n&#87654321;\n&#abcdef0;\n&ThisIsNotDefined; &hi?;";
    let expected = "‘&nbsp’ &x; &#; &#x;/‘&#87654321;’/&#abcdef0;/&ThisIsNotDefined; &hi?;";
    assert_eq!(short(source), expected);
    assert_eq!(short("`f&ouml;&ouml;`"), "<f&ouml;&ouml;>");
    assert_eq!(short("    f&ouml;f&ouml;"), "[f&ouml;f&ouml;]");
    assert_eq!(short("&#42;foo&#42;"), "‘&#42;’foo‘&#42;’");
    // Nothing starts with what an entity stands for: .../db346234be, tags/malformed-html-entity
    assert_eq!(short("&#42; foo\n\n* foo"), "‘&#42;’ foo -‹foo›");
    assert_eq!(short("&#35; a"), "‘&#35;’ a");
    assert_eq!(
        short("&#96;a&#96; &lt;b&gt;"),
        "‘&#96;’a‘&#96;’ ‘&lt;’b‘&gt;’"
    );
    // commonmark/backslash-escapes/6be0cfe089, raw-html/513c5a54ea, headings/boundary-html-inside
    assert_eq!(short("\\&ouml; not"), "^&ouml; not");
    assert_eq!(short("a <a href=\"&ouml;\">"), "a ⟨<a href=\"&ouml;\">⟩");
    assert_eq!(short("# a &amp; b"), "(1 a ‘&amp;’ b)");
    // links/link-characters/ampersand-entity
    assert_eq!(short("[[Q&amp;A (draft)]]"), "{Q&amp;A (draft)}");
    assert_eq!(
        short("[[a#b&amp;|c&amp;]] ![[&amp;]]"),
        "{a#b&amp;|c&amp;} !{&amp;}"
    );
    // entities/malformed-no-semicolon, malformed-last-letter-missing, malformed-names-that-do-not-exist
    assert_eq!(
        short("&#65 &#x41 &notit; &copyb"),
        "‘&#65’ ‘&#x41’ ‘&not’it; ‘&copy’b"
    );
    assert_eq!(
        short("&cop; &par; &no; &am; &l; &copy; &!"),
        "&cop; ‘&par;’ &no; &am; &l; ‘&copy;’ &!"
    );
    assert_eq!(short("&am\np; &copy\\;"), "&am/p; ‘&copy’^;");
    assert_eq!(short("> &#\n> 65; &&lt;"), "«&#/65; &‘&lt;’»");
}

#[test]
fn entities_after_a_fence_and_in_addresses() {
    // commonmark/entity-and-numeric-character-references/977eed4b55
    let source = "``` f&ouml;&ouml;\nfoo\n```";
    assert_eq!(short(source), "[f‘&ouml;’‘&ouml;’|foo]");
    // A link takes an address for itself.
    assert_eq!(short("[a](<https://a.b>)"), "⦅a→https://a.b⦆");
    // Without that, each is one.
    assert_eq!(short("a <https://a.b/|c>"), "a @(https://a.b/|c)");
    assert_eq!(short("a <b c=\"%%\"> d"), "a ⟨<b c=\"%%\">⟩ d");
    // As entities/boundary-escaped-in-language: no escape is read before an entity. The addresses are as
    // malformed-no-semicolon-in-angle.
    assert_eq!(short("~~~ \\&amp; \\\\&lt \\a&"), "[^&amp; ^^‘&lt’ \\a&|]");
    assert_eq!(
        short("~~~ &\\#38; \\&a; &amp\\;"),
        "[&^#38; ^&a; ‘&amp’^;|]"
    );
    assert_eq!(
        short("<a://b?c&amp;d&copy=e>"),
        "@(a://b?c‘&amp;’d‘&copy’=e)"
    );
    assert_eq!(short("<mailto:a&#64;b@c>"), "@(a‘&#64;’b@c)");
    assert_eq!(short("<a://b\\&amp;>"), "@(a://b\\‘&amp;’)");
    // What makes it an address has to stand there as such.
    assert_eq!(short("<a&colon;//b>"), "<a‘&colon;’//b>");
    assert_eq!(short("&lt;a://b>"), "‘&lt;’a://b>");
}

#[test]
fn wikilinks() {
    // wikilinks/, link-nested-headings/then-block
    assert_eq!(short("a [[b]] [[ c # d | e ]]."), "a {b} {c # d|e}.");
    assert_eq!(short("[[Tools#Shelf#^same]]"), "{Tools#Shelf#^same}");
    assert_eq!(short("[[a|**b** `c`]]"), "{a|**b** `c`}");
    assert_eq!(short("[[[a]]]"), "{[a}]");
    assert_eq!(short("\\[[a]] [\\[a]] [[a\\]]"), "^[⦅a?⦆] ⦅^[a?⦆] {a}");
    assert_eq!(short("[[]] [[|]] [[ ]]"), "[[]] {|} {}");
    assert_eq!(short("[[a\n|b]]"), "[⦅a/|b?⦆]");
    assert_eq!(short("[[a|b [[c]] d]]"), "[[a|b {c} d]]");
    // Whichever starts first counts.
    assert_eq!(short("`[[a]]` [[b `c]] d`"), "<[[a]]> {b `c} d`");
    assert_eq!(short("    [[a]]"), "[[[a]]]");
    assert_eq!(short("| a |\n| b |\n| [[b|c]] |"), "| a |/| b |/| {b|c} |");
    // note-links/malformed-wikilink-inside, wikilinks/boundary-followed-by-parentheses
    assert_eq!(short("[a]([[b]])"), "⦅a→[[b]]⦆");
    assert_eq!(short("[[a]]([[b]]) ]([[c]])"), "{a}({b}) ]({c})");
    // An embed has the same parts. links/embed-…, interactions/in-link-text/embed--image-in-wikilink
    assert_eq!(short("![[a]] !![[a#b|c]] ! [[b]]"), "!{a} !!{a#b|c} ! {b}");
    assert_eq!(short("[[a|![[b]]]]"), "[[a|!{b}]]");
    // embed-missing/nothing. The next two are guesses.
    assert_eq!(short("![[]] ![[a ![[b]] ![[ ]]"), "![[]] ![[a !{b} !{}");
    assert_eq!(short("![[a\nb]]"), "![⦅a/b?⦆]");
    assert_eq!(short("\\![[a]]"), "^!{a}");
}

/// In remark-parse 8 the rules are the same but where the comments say so. Names without a folder are from
/// commonmark/links, and those with `link-` and `picture-` from handwritten/links.
#[test]
fn links() {
    // 98c7160db5, 30292b6e74, boundary-link-empty-angle-brackets
    assert_eq!(short("[link](/uri \"title\")"), "⦅link→/uri\"title\"⦆");
    assert_eq!(short("[link](/uri)"), "⦅link→/uri⦆");
    assert_eq!(short("[a](<>) [b]( \"c\")"), "⦅a→⦆ ⦅b→\"c\"⦆");
    // note-links/malformed-raw-space, malformed-space-before-target, malformed-unclosed
    for source in [
        "[a](Two words.md)",
        "[a] (b)",
        "[a](b",
        "[a]b)",
        "[](",
        "a](b)",
    ] {
        assert!(!short(source).contains('→'), "{source}");
    }
    // minimal-with-spaces: spaces and line endings are only between the parts.
    assert_eq!(short("[a](\nb\n\"c\"\n)"), "⦅a→b\"c\"⦆");
    // Parentheses: 17e86ccfd6, 986dc12a66, boundary-open-parenthesis-then-space, 61267f5511, 918b44fcf3
    assert_eq!(short("[link](foo(and(bar)))"), "⦅link→foo(and(bar))⦆");
    assert_eq!(
        short("[link](foo(and(bar))"),
        "[link](foo(and(bar))".replace("[link]", "⦅link?⦆")
    );
    assert_eq!(short("[a](b(c ) d"), "⦅a→b(c⦆ d");
    assert_eq!(short("[link](<foo(and(bar)>)"), "⦅link→foo(and(bar)⦆");
    assert_eq!(short("[a](<b)c>)"), "⦅a→b)c⦆");
    assert_eq!(short("[link](\\(foo\\))"), "⦅link→^(foo^)⦆");
    assert_eq!(short("[link](foo\\)\\:)"), "⦅link→foo^)^:⦆");
    assert_eq!(short("[a](b\\ c)"), "⦅a→b\\ c⦆");
    // links/boundary-link-line-ending-in-destination, the next from remark-parse 8 alone
    assert_eq!(short("[a](b\\\nc)"), "⦅a→b^\nc⦆");
    assert_eq!(short("[a](\\\nb c)"), "⦅a?⦆(!/b c)");
    // An angle bracket is one only at the start, but white space can be before it.
    assert_eq!(short("[a](b<c)"), "⦅a→b<c⦆");
    assert_eq!(short("[a](b<c d>)"), "⦅a?⦆(b⟨<c d>⟩)");
    assert_eq!(short("[a]( \n <b c>)"), "⦅a→b c⦆");
    // In angle brackets nothing but the `>` counts, on the same line. From remark-parse 8 alone, but for the last,
    // 1b0bb6f1ab.
    assert_eq!(short("[a](<b\\>)"), "⦅a→b\\⦆");
    assert_eq!(short("[a](<b>c)"), "⦅a?⦆(⟨<b>⟩c)");
    assert_eq!(short("[a](<b>\"c\")"), "⦅a?⦆(⟨<b>⟩\"c\")");
    assert_eq!(short("[a](<b\nc>)"), "⦅a?⦆(⟨<b/c>⟩)");
    // Titles: 8c2a9b279a, a707482bb1, malformed-title-without-space. The rest is from remark-parse 8 alone.
    assert_eq!(short("[a](b 'c\"d')"), "⦅a→b\"c\"d\"⦆");
    assert_eq!(short("[a](b (c\nd) )"), "⦅a→b\"c/d\"⦆");
    assert_eq!(short("[a](b\"t\")"), "⦅a→b\"t\"⦆");
    assert_eq!(short("[a](b \"c\\\"d\")"), "⦅a→b\"c^\"d\"⦆");
    for title in ["\"c", "\"c\"d", "\"c\"d\"", "'c\"", "(c", "c"] {
        let source = format!("[a](b {title})");
        assert!(!short(&source).contains('→'), "{source}");
    }
    assert_eq!(short("[a](b (c(d)))"), "⦅a→b\"c(d\"⦆)");
    // U+00A0 ends an address, and can be before a title: a707482bb1 and boundary-nbsp-…
    assert_eq!(short("[a](b\u{a0}\"c\")"), "⦅a→b\"c\"⦆");
    // entity: edee7d56b1. Without `;` it counts in the title only, by a capture that is not in the corpus.
    assert_eq!(
        short("[a](b&auml;&copy=c \"&copy \")"),
        "⦅a→b‘&auml;’&copy=c\"‘&copy’ \"⦆"
    );
}

/// Which text a link has.
#[test]
fn text_of_links() {
    // d890c9c73e, note-links/boundary-empty-text
    assert_eq!(
        short("[link *foo **bar** `#`*](/uri)"),
        "⦅link /foo +bar+ <#>/→/uri⦆"
    );
    assert_eq!(short("[](target.md)"), "⦅→target.md⦆");
    assert_eq!(short("[a\\\nb  \nc](d)"), "⦅a!/b!/c→d⦆");
    // Brackets in it have to match, but for those with a backslash.
    assert_eq!(short("[link [foo [bar]]](/uri)"), "⦅link [foo [bar]]→/uri⦆");
    assert_eq!(short("[link] bar](/uri)"), "⦅link?⦆ bar](/uri)");
    assert_eq!(short("[link \\[bar](/uri)"), "⦅link ^[bar→/uri⦆");
    assert_eq!(short("[a\\](b) c](d)"), "⦅a^](b) c→d⦆");
    // A link in a link is text, and so is an address or a reference: boundary-link-around-in-text,
    // boundary-link-address-in-text, boundary-link-reference-in-text, 7420a83fd4
    assert_eq!(short("[a [b](c) d](e)"), "⦅a [b](c) d→e⦆");
    assert_eq!(short("[<https://a.b/c>](d)"), "⦅<https://a.b/c>→d⦆");
    assert_eq!(short("[a [b] c](d)\n\n[b]: e"), "⦅a [b] c→d⦆ ⦅[b]→e⦆");
    assert_eq!(
        short("[foo *[bar [baz](/uri)](/uri)*](/uri) [a](b)"),
        "⦅foo /[bar [baz](/uri)](/uri)/→/uri⦆ ⦅a→b⦆"
    );
    // malformed-closing-link-tag-around-link: this switches them on again, and only there.
    assert_eq!(
        short("[a </a> [b](c) d](e) [f](g)"),
        "⦅a ⟨</a>⟩ ⦅b→c⦆ d→e⦆ ⦅f→g⦆"
    );
    assert_eq!(short("[a <a b> c](d) [e](f)"), "⦅a ⟨<a b>⟩ c→d⦆ ⦅e→f⦆");
    // boundary-link-wikilink-in-text, and without a look at brackets: link-markdown/wiki-brackets-in-text
    assert_eq!(short("[a [[b]] c](d)"), "⦅a {b} c→d⦆");
    assert_eq!(short("[[[a]]](b)"), "{[a}](b)");
    // What is in it does not count for where it ends: malformed-link-end-in-code, malformed-link-end-in-comment,
    // 41b0dc3b28
    assert_eq!(short("[a `b](c)` d](e)"), "⦅a `b→c⦆` d](e)");
    assert_eq!(short("[a %%b](c)%% d](e)"), "⦅a %%b→c⦆%% d](e)");
    assert_eq!(
        short("[foo <bar attr=\"](baz)\">"),
        "⦅foo <bar attr=\"→baz⦆\">"
    );
    // What starts before it counts first: 9610a61cdc, a4d7355a77, emphasis/malformed-stars-crossing-link
    assert_eq!(short("*[foo*](/uri)"), "/[foo/](/uri)");
    assert_eq!(short("[foo *bar](baz*)"), "⦅foo *bar→baz*⦆");
    assert_eq!(short("*a [b* c](d) e"), "/a [b/ c](d) e");
    assert_eq!(short("`[a`](b)"), "<[a>](b)");
    // From remark-parse 8 alone.
    assert_eq!(short("*[a](b \"c* d\") e"), "/⦅a?⦆(b \"c/ d\") e");
    assert_eq!(short("**[a](b)** ~~[c](d)~~"), "+⦅a→b⦆+ -⦅c→d⦆-");
}

/// A link that is not there is worse than one that is missed.
#[test]
fn footnotes_are_no_links() {
    // Captured, but not in the corpus yet, for `[a][^1]` and `![^1]`: the first is text, and the second a footnote.
    for source in ["[a][^1]", "![^1]", "[a][^1]\n\n[a]: b"] {
        let source = format!("{source}\n\n[^1]: b");
        let note = parse(&source).unwrap();
        let mut kinds = note.walk().map(|id| note.kind(id));
        assert!(!kinds.any(|it| matches!(it, Kind::Reference | Kind::ImageReference)));
    }
    let source = "a[^1] b^[c] ^[d](e)\n\n[^1]: f\n\n[c]: g";
    assert_eq!(short(source), "a‹[^1]› b‹^c› ‹^d›(e) ‹[^1 f› ⦅[c]→g⦆");
    assert_eq!(short("a\\^[d](e)"), "a^^⦅d→e⦆");
}

#[test]
fn images() {
    // embed-images/other-site, commonmark/images: 98cc18486c. boundary-picture-markup-in-text
    assert_eq!(short("![a](b \"c\")"), "!⦅a→b\"c\"⦆");
    assert_eq!(short("a!![](b)"), "a!!⦅→b⦆");
    assert_eq!(
        short("![*a* `b` [c](d) \\* &amp;](e)"),
        "!⦅*a* `b` [c](d) ^* ‘&amp;’→e⦆"
    );
    // d978774efa, 8e5c110a9a, boundary-picture-in-text
    assert_eq!(short("\\![a](b) !\\[a](b)"), "^!⦅a→b⦆ !^[a](b)");
    assert_eq!(short("[![a](b)](c)"), "⦅!⦅a→b⦆→c⦆");
    // An embed counts first, by a guess, but not what only looks like one.
    assert_eq!(short("![[a]](b) ![[a](b)](c)"), "!{a}(b) !⦅[a](b)→c⦆");
    // Images are also in links that a tag has opened. From remark-parse 8 alone.
    assert_eq!(short("a <a b> ![c](d) ![e]"), "a ⟨<a b>⟩ !⦅c→d⦆ !⦅e?⦆");
}

#[test]
fn references() {
    let with = |source: &str| {
        let blocks = short(&format!("{source}\n\n[ref]: /uri\n"));
        blocks.strip_suffix(" ⦅[ref]→/uri⦆").unwrap().to_string()
    };
    // 84e73092bc, 7bb75f4e51, bfd5dd0741 and others
    assert_eq!(
        with("[a][ref] [ref][] [ref]."),
        "⦅a⇒[ref]⦆ ⦅ref⇒[]⦆ ⦅ref⇒⦆."
    );
    assert_eq!(with("\\[ref]"), "^[ref]");
    assert_eq!(
        with("![a][ref] ![ref][] ![ref]"),
        "!⦅a⇒[ref]⦆ !⦅ref⇒[]⦆ !⦅ref⇒⦆"
    );
    // Without a definition they are text: malformed-link-undefined-reference
    assert_eq!(with("[a][b] [c][] [d] ![e]"), "⦅a?[b]⦆ ⦅c?[]⦆ ⦅d?⦆ !⦅e?⦆");
    // malformed-link-space-before-label, c3f3a49614
    assert_eq!(with("[a] [ref]"), "⦅a?⦆ ⦅ref⇒⦆");
    assert_eq!(with("[ref]\n[]"), "⦅ref⇒⦆/[]");
    // Upper and lower case, and white space: 78ede73302, 5c784fba5e. An escape is not read: 518b64ce9f
    assert_eq!(with("[a][ReF]"), "⦅a⇒[ReF]⦆");
    assert_eq!(
        short("[a \t\n b]: c\n\n[A\u{a0}b]"),
        "⦅[a \t/ b]→c⦆ ⦅A\u{a0}b⇒⦆"
    );
    assert_eq!(short("[a\\!]: b\n\n[a!] [a\\!]"), "⦅[a\\!]→b⦆ ⦅a!?⦆ ⦅a^!⇒⦆");
    // unicode-link-label-in-other-case, 54ed134ae0
    let source = "[ÄÖ] [ẞ] [Σ]\n\n[äö]: a\n\n[ss]: b\n\n[ς]: c\n";
    assert_eq!(short(source), "⦅ÄÖ⇒⦆ ⦅ẞ⇒⦆ ⦅Σ⇒⦆ ⦅[äö]→a⦆ ⦅[ss]→b⦆ ⦅[ς]→c⦆");
    // The text can have what a link can, but only with a label of its own: d00b85e897, 10879de303, 232fd1d8ef,
    // b09b1501c0, 28d681b42e
    assert_eq!(with("[a [b [c]]][ref]"), "⦅a [b [c]]⇒[ref]⦆");
    assert_eq!(with("[a [ref]]"), "[a ⦅ref⇒⦆]");
    assert_eq!(with("[a [ref]][]"), "[a ⦅ref⇒⦆][]");
    assert_eq!(with("[a \\[b][ref]"), "⦅a ^[b⇒[ref]⦆");
    assert_eq!(with("[a [b](/c)][ref]"), "⦅a [b](/c)⇒[ref]⦆");
    assert_eq!(with("[a][b][ref]"), "⦅a?[b]⦆⦅ref⇒⦆");
    assert_eq!(with("[a *b [c][ref]*][ref]"), "⦅a /b [c][ref]/⇒[ref]⦆");
    // The first pair counts: b3a943d854, ccd3b1e6b7, 58567e9cd6, 950cb57459
    assert_eq!(with("*[a*][ref]"), "/[a/]⦅ref⇒⦆");
    assert_eq!(with("[a`][ref]`"), "⦅a`⇒[ref]⦆`");
    // What is no address is one more text: 7bf001f4dd
    assert_eq!(with("[ref](not a link)"), "⦅ref⇒⦆(not a link)");
    // A bracket ends the label, and is dropped: a411cc890b. From remark-parse 8 alone: so is an open one.
    assert_eq!(with("[a][ref[]"), "⦅a?⦆ref[]");
    let note = parse("[a][b").unwrap();
    let reference = note.walk().nth(2).unwrap();
    assert_eq!(
        (note.kind(reference), note.source(reference)),
        (Kind::Reference, "[a][")
    );
    // From remark-parse 8 alone.
    assert_eq!(with("[] [][] [][ref]"), "[] ⦅?[]⦆ ⦅⇒[ref]⦆");
    assert_eq!(with("a <a b> [ref]"), "a ⟨<a b>⟩ [ref]");
}

/// Names without a folder are from commonmark/link-reference-definitions.
#[test]
fn definitions() {
    // 0b987aefea, 301738ee30, e892c63798, ca265f7803
    assert_eq!(short("[foo]: /url \"title\""), "⦅[foo]→/url\"title\"⦆");
    assert_eq!(
        short("   [foo]: \n      /url  \n           'the title'  \n\na"),
        "⦅[foo]→/url\"the title\"⦆ a"
    );
    assert_eq!(short("[a b]:\n<my url>\n'c'"), "⦅[a b]→my url\"c\"⦆");
    assert_eq!(short("[\nfoo\n]: /url\nbar"), "⦅[/foo/]→/url⦆ bar");
    // handwritten/links/malformed-definition-label-over-blank-line
    assert_eq!(short("[a\n\nb]: c\n\n[a b]"), "⦅[a//b]→c⦆ ⦅a b⇒⦆");
    // From remark-parse 8 alone: a backslash at the end of a line is only for the line ending.
    assert_eq!(short("[a\\\n]: b"), "⦅[a\\/]→b⦆");
    // Several, of which the first counts: a39691dad4
    assert_eq!(
        short("[a]: b\n[A]: c 'd'\n[a]: e"),
        "⦅[a]→b⦆ ⦅[A]→c\"d\"⦆ ⦅[a]→e⦆"
    );
    let note = parse("[a]\n\n[A]: b\n[a]: c").unwrap();
    let find = |kind| note.walk().find(|id| note.kind(*id) == kind);
    let definition = note.definition(find(Kind::Reference).unwrap());
    assert_eq!(definition, find(Kind::Definition));
    assert_eq!(note.definition(note.root()), None);
    // Not in a comment over blank lines, where other blocks are none either.
    assert!(!short("%% a\n\n[b]: c\n\n%%\n\nd").contains('→'));
    // What is none: 19f9880256, 4ad5f7b9a7, f7bb8a7975, af2f9f8e36, 534a57c2ad, b0deed711e, cf51c35cd4, and
    // handwritten/links/malformed-link-text-after-definition-title
    for source in [
        "[a]: <>",
        "[a]:",
        "[a]: <b>(c)",
        "[a]: b\n\"c\" d",
        "[a]: b \"c\\\"d\"",
        "[a]: b '\nc\n'",
        "[a]: b 'c\n\nd'",
        "[a]: b \"c\" d",
        // From remark-parse 8 alone.
        "[]: b",
        "[a] : b",
        "[a\\]: b",
        "[a]: b[c",
        "[a]: <b",
        "[a]: <b[c>",
        "[a]: b c",
        "[a]: b \"c",
        "[a]: b\n'c' d",
    ] {
        assert!(!short(source).contains('→'), "{source}");
    }
    // It interrupts nothing: e6ed7b7244, boundary-link-definition-below-text. Others come first: 35be8a2631,
    // 1576b2462c, 535af0199a
    assert_eq!(short("a\n[b]: c"), "a/⦅b?⦆: c");
    assert_eq!(short("[a]: b\n==="), "(1 ⦅a?⦆: b)");
    assert_eq!(short("    [a]: b"), "[[a]: b]");
    // In containers: 91b49669ed, commonmark/lists/6afee84cac, boundary-link-definition-in-item-and-quote
    assert_eq!(short("> [a]: b\n\n[a]"), "«⦅[a]→b⦆» ⦅a⇒⦆");
    assert_eq!(short("- [a]: b\n\n[a]"), "-‹⦅[a]→b⦆› ⦅a⇒⦆");
    assert_eq!(
        short("> [a\n> b]:\n> c '\n> d'\n> e"),
        "«⦅[a/b]→c\"/d\"⦆ e»"
    );
    // From remark-parse 8 alone.
    assert_eq!(short("[a]: <>b"), "⦅[a]→b⦆");
    assert_eq!(short("[a]: <b\n\nc>"), "⦅[a]→b//c⦆");
    assert_eq!(short("[a]: b 'c\n \nd'\te"), "⦅a?⦆: b 'c d'\te");
    assert_eq!(short("[a]: b 'c\n \nd'\t\ne"), "⦅[a]→b\"c/ /d\"⦆ e");
    assert_eq!(short("[a]: b&copy=c '&copy'"), "⦅[a]→b&copy=c\"‘&copy’\"⦆");
    assert_eq!(short("[a]: b\\*c '\\*\\\nd'"), "⦅[a]→b^*c\"^*^\nd\"⦆");
    // A comment hides them: the rule is that of blocks, see `comments_as_blocks`.
    assert_eq!(short("%%\n[a]: b\n%%"), "⟪/⦅a?⦆: b/⟫");
}

/// The columns and the rows, with a `|` between cells.
#[test]
fn tables() {
    // tables/minimal-two-by-two, minimal-one-column, minimal-no-body, boundary-no-outer-pipes,
    // boundary-grid-only-pipes-behind, boundary-grid-only-pipes-in-front, boundary-grid-one-column-pipe-behind
    let small = "⟨a|b⟩⟨---⟩⟨---⟩⟨c|d⟩";
    assert_eq!(short("| a | b |\n| --- | --- |\n| c | d |\n"), small);
    assert_eq!(short("| a |\n| --- |\n| b |\n"), "⟨a⟩⟨---⟩⟨b⟩");
    assert_eq!(short("| a |\n| --- |"), "⟨a⟩⟨---⟩");
    assert_eq!(short("a | b\n--- | ---\nc | d\n"), small);
    assert_eq!(short("a | b |\n--- | --- |\nc | d |\n"), small);
    assert_eq!(short("| a | b\n| --- | ---\n| c | d\n"), small);
    assert_eq!(short("a |\n--- |\nb |\n"), "⟨a⟩⟨---⟩⟨b⟩");
    // Three columns: boundary-alignment, boundary-grid-short-delimiters-with-colons, malformed-colons-only,
    // malformed-grid-space-after-colon, malformed-grid-space-between-dashes, boundary-grid-tabs-in-delimiter-row,
    // unicode-grid-nbsp-in-delimiter-row
    let columns = |line: &str| {
        let is_first = line.trim_start().starts_with('|');
        let first = if is_first { "|" } else { "" };
        let source = format!("{first}a|\n{line}");
        let note = parse(&source).unwrap();
        let columns = note.walk().filter_map(|id| match note.kind(id) {
            Kind::TableColumn(alignment) => Some((alignment, note.source(id).to_string())),
            _ => None,
        });
        columns.collect::<Vec<_>>()
    };
    let expect = |line: &str, expected: &[(Alignment, &str)]| {
        let expected: Vec<_> = expected
            .iter()
            .map(|(a, it)| (*a, it.to_string()))
            .collect();
        assert_eq!(columns(line), expected, "{line:?}");
    };
    use Alignment::{Center, Left, None as Plain, Right};
    let all = [
        (Left, ":--"),
        (Center, ":-:"),
        (Right, "--:"),
        (Plain, "---"),
    ];
    expect("| :-- | :-: | --: | --- |", &all);
    expect(
        "|:-:|:-|-:|",
        &[(Center, ":-:"), (Left, ":-"), (Right, "-:")],
    );
    expect("| : |", &[(Left, ":")]);
    expect("| : -- |", &[(Left, ": --")]);
    expect("| - - |", &[(Plain, "- -")]);
    expect("|\t---\t|", &[(Plain, "---")]);
    expect("|\u{a0}---\u{a0}|", &[(Plain, "---")]);
    // From remark-parse 8 alone.
    expect(
        "| :: | --:- | :-:: |",
        &[(Center, "::"), (Right, "--:-"), (Left, ":-::")],
    );
    expect(" |-", &[(Plain, "-")]);
    expect("-\u{2028}|", &[(Plain, "-")]);
    // malformed-letters-in-delimiter, malformed-grid-text-behind-delimiter-row,
    // malformed-grid-escaped-pipe-in-delimiter-row, and from remark-parse 8 alone.
    for line in [
        "| --- | x |",
        "| --- | x",
        "| --- \\|",
        "|",
        "| |",
        "||-|",
        "|-||",
        "---",
        "|-|\u{85}",
    ] {
        expect(line, &[]);
    }
}

/// Either all lines of a table start with a `|`, or none does. Captured, but not in the corpus yet, except for
/// `gfm/tables/d9f084a5a0`.
#[test]
fn lines_of_a_table_start_alike() {
    let is_text = |source: &str| assert_eq!(short(source), source.replace('\n', "/"));
    is_text("| abc | defghi |\n:-: | -----------:\nbar | baz");
    for delimiters in [
        ":-: | --:",
        ":-: | --: |",
        "--- | ---",
        "--- | --- |",
        "--- | --:",
    ] {
        is_text(&format!("| a | b |\n{delimiters}\nc | d"));
    }
    is_text("| a | b\n:-: | --:\nc | d");
    is_text("| a | b |\n:-: | --:\n| c | d |");
    is_text("a | b\n| --- | --- |\nc | d");
    // Colons do not matter.
    let row = "⟨a|b⟩⟨:-:⟩⟨--:⟩";
    let source = "| a | b |\n|:-: | --:|\nc | d";
    assert_eq!(short(source), format!("{row} c | d"));
    let source = "a | b\n:-: | --:\nc | d";
    assert_eq!(short(source), format!("{row}⟨c|d⟩"));
    // The first row that is not like the others is a paragraph below them.
    let row = "⟨a|b⟩⟨---⟩⟨---⟩";
    let source = "| a | b |\n| --- | --- |\n| c | d |\ne | f";
    assert_eq!(short(source), format!("{row}⟨c|d⟩ e | f"));
    let source = "| a | b |\n| --- | --- |\nc | d |";
    assert_eq!(short(source), format!("{row} c | d |"));
    let source = "a | b\n--- | ---\n| c | d |\ne | f";
    assert_eq!(short(source), format!("{row} | c | d |/e | f"));
    let source = "a | b\n--- | ---\nc | d\n# e | f";
    assert_eq!(short(source), format!("{row}⟨c|d⟩⟨# e|f⟩"));

    // Spaces and tabs before the `|` make no difference: tables/boundary-grid-tabs-around-pipes,
    // boundary-grid-then-row-indented-four, and guesses for the first lines. Nor do quotes and lists.
    assert_eq!(short("|a|\n|-|\n\t|b|\n    |c|"), "⟨a⟩⟨-⟩⟨b⟩⟨c⟩");
    assert_eq!(short("  |a|\n|-|\n |b|"), "⟨a⟩⟨-⟩⟨b⟩");
    assert_eq!(short("|a|\n   |-|\nb|"), "⟨a⟩⟨-⟩ b|");
    // From remark-parse 8 alone: a line with no column is not the second one of a table.
    assert_eq!(short("|a|\n |"), "|a|/ |");
    is_text("|a|\n -|\n|b|");
    is_text("a|\n |-|\n|b|");
    assert_eq!(short("> |a|\n>|-|\n>  |b|\n> c|"), "«⟨a⟩⟨-⟩⟨b⟩ c|»");
    assert_eq!(short("> a|\n> -|\n> |b|"), "«⟨a⟩⟨-⟩ |b|»");
    assert_eq!(short("- |a|\n  |-|\n  b|\n  |c|"), "-‹⟨a⟩⟨-⟩ b|/|c|›");
    // A lazy line belongs to what is around the table, whether or not it is a row.
    assert_eq!(short("> |a|\n> |-|\n|b|"), "«⟨a⟩⟨-⟩⟨b⟩»");
    assert_eq!(short("> |a|\n> |-|\nb|"), "«⟨a⟩⟨-⟩ b|»");
    assert_eq!(short("- a|\n  -|\n|b|"), "-‹⟨a⟩⟨-⟩ |b|›");
    // What ends a table can start the next one. A guess.
    assert_eq!(short("a|\n-|\n|b|\n|-|\n|c|"), "⟨a⟩⟨-⟩ ⟨b⟩⟨-⟩⟨c⟩");
}

/// A `|` counts before all else, but not after a backslash.
#[test]
fn cells_of_tables() {
    let row = |line: &str| {
        let is_first = line.trim_start().starts_with('|');
        let first = if is_first { "|" } else { "" };
        let page = short(&format!("{first}a|b\n{first}-|-\n{line}"));
        page.strip_prefix("⟨a|b⟩⟨-⟩⟨-⟩").expect(&page).to_string()
    };
    // tables/boundary-empty-cells, boundary-fewer-cells, boundary-grid-two-pipes-together
    assert_eq!(row("| | |"), "⟨|⟩");
    assert_eq!(row("| c |"), "⟨c⟩");
    assert_eq!(row("| d | e | f |"), "⟨d|e|f⟩");
    assert_eq!(row("| c || d |"), "⟨c||d⟩");
    // boundary-escaped-pipe, boundary-grid-two-backslashes-and-pipe, boundary-grid-three-backslashes-and-pipe,
    // boundary-grid-escaped-pipe-at-end-of-row, boundary-grid-backslash-then-space
    assert_eq!(row("| a \\| b | `c \\| d` |"), "⟨a ^| b|<c \\| d>⟩");
    assert_eq!(row("| c \\\\| d |"), "⟨c ^^|d⟩");
    assert_eq!(row("| b \\|"), "⟨b ^|⟩");
    assert_eq!(row("c\\ | d"), "⟨c\\|d⟩");
    // Captured, but not in the corpus yet.
    for space in [" ", "  ", "\t"] {
        assert_eq!(row(&format!("e\\{space}| f")), "⟨e\\|f⟩");
        assert_eq!(row(&format!("e | f\\{space}")), "⟨e|f\\⟩");
    }
    // boundary-pipe-in-code, boundary-grid-pipe-in-destination, malformed-grid-marks-over-two-cells,
    // boundary-grid-wikilinks-in-later-row, in-tables/wikilink--shown-text-bare-pipe
    assert_eq!(row("| `c | d` | e |"), "⟨`c|d`|e⟩");
    assert_eq!(row("| [c](d|e) | f |"), "⟨⦅c?⦆(d|e)|f⟩");
    assert_eq!(row("| **c | d** |"), "⟨**c|d**⟩");
    assert_eq!(row("| [[d|e]] | [[f\\|g]] |"), "⟨[[d|e]]|{f|g}⟩");
    // boundary-grid-tabs-around-pipes, unicode-grid-nbsp-around-text
    assert_eq!(row("\t| c\t|\td |"), "⟨c|d⟩");
    assert_eq!(row("|\u{a0}c\u{a0}| d |"), "⟨\u{a0}c\u{a0}|d⟩");
    // Not blocks: boundary-grid-cells-like-blocks, boundary-grid-cell-like-fence
    assert_eq!(row("| > c | 1. d |"), "⟨> c|1. d⟩");
    assert_eq!(row("| ``` | c |"), "⟨```|c⟩");
    // From remark-parse 8 alone.
    assert_eq!(row("c | d \\"), "⟨c|d \\⟩");
    assert_eq!(row("c | \t"), "⟨c⟩");
    assert_eq!(row("|| c"), "⟨|c⟩");
    assert_eq!(row(" ||"), "⟨⟩");
    // What ends in one cell does not end in another: in batch 5 of #309, so not in the corpus yet.
    assert_eq!(row("| <?|<?> c |"), "⟨<?|<?> c⟩");
}

/// Its rows and cells need no levels of their own.
#[test]
fn tables_at_the_last_level() {
    let count = |depth: usize| {
        let marks = ">".repeat(depth);
        let source = format!("{marks}a|b\n{marks}-|-\n{marks}c|d");
        let note = parse(&source).unwrap();
        note.walk()
            .filter(|id| note.kind(*id) == Kind::TableCell)
            .count()
    };
    assert_eq!(count(DEEPEST_BLOCK - 1), 4);
}

#[test]
fn where_tables_start_and_end() {
    let table = "| a |\n| --- |\n| b |\n";
    let after = |text: &str| {
        let page = short(&format!("{table}{text}"));
        page.strip_prefix("⟨a⟩⟨---⟩⟨b⟩").expect(&page).to_string()
    };
    // tables/boundary-ended-by-text, boundary-ended-by-quote, boundary-grid-then-heading, -then-item, -then-rule,
    // -then-fence, -then-spaces, -then-tab, -then-row-indented-four
    assert_eq!(after("text\n\nmore"), " text more");
    assert_eq!(after("> c"), " «c»");
    assert_eq!(after("# x"), " (1 x)");
    assert_eq!(after("- x"), " -‹x›");
    assert_eq!(after("***"), " ---");
    assert_eq!(after("```\nx\n```"), " [x]");
    assert_eq!(after("  \n| e |"), " | e |");
    assert_eq!(after("\t\n| e |"), " | e |");
    assert_eq!(after("    | e | f |"), "⟨e|f⟩");
    // From remark-parse 8 alone: all lines that start alike, with a `|` that is not their first character, go on.
    let after_plain = |text: &str| {
        let page = short(&format!("a|\n-|\n{text}"));
        page.strip_prefix("⟨a⟩⟨-⟩").expect(&page).to_string()
    };
    assert_eq!(after_plain("> c | d"), "⟨> c|d⟩");
    assert_eq!(after_plain("# c |"), "⟨# c⟩");
    assert_eq!(after_plain("- c |"), "⟨- c⟩");
    assert_eq!(after("|c"), " |c");
    assert_eq!(after(" |c"), "⟨c⟩");
    // boundary-grid-right-below-text, -right-below-two-lines, -right-below-heading, boundary-indented-four,
    // boundary-indented-three
    assert_eq!(short(&format!("x\n{table}")), "x/| a |/| --- |/| b |");
    assert_eq!(short(&format!("# x\n{table}")), "(1 x) ⟨a⟩⟨---⟩⟨b⟩");
    assert_eq!(short("    | a |\n    | --- |"), "[| a |/| --- |]");
    assert_eq!(short("   | a |\n   | --- |\n   | b |"), "⟨a⟩⟨---⟩⟨b⟩");
    // boundary-in-quote, boundary-in-list, malformed-grid-row-without-quote-mark, malformed-grid-row-out-of-item
    assert_eq!(short("> | a |\n> | - |\n> | b |"), "«⟨a⟩⟨-⟩⟨b⟩»");
    assert_eq!(short("- | a |\n  | - |\n  | b |"), "-‹⟨a⟩⟨-⟩⟨b⟩›");
    assert_eq!(short("> | a |\n> | - |\n| b |"), "«⟨a⟩⟨-⟩⟨b⟩»");
    assert_eq!(short("- | a |\n  | - |\n| b |"), "-‹⟨a⟩⟨-⟩⟨b⟩›");
    // line-endings, boundary-grid-crlf
    assert_eq!(short("| a |\r\n| - |\r| b |\r\n\r\nx"), "⟨a⟩⟨-⟩⟨b⟩ x");
}

/// A backslash in the label of a reference takes the next character with it. From remark-parse 8 alone.
#[test]
fn escapes_in_labels() {
    assert_eq!(short("[a][b\\]c]\n\n[b\\]c]: d"), "⦅a⇒[b\\]c]⦆ ⦅[b\\]c]→d⦆");
    assert_eq!(short("[a][b\\[c]\n\n[b\\[c]: d"), "⦅a⇒[b\\[c]⦆ ⦅[b\\[c]→d⦆");
    assert_eq!(short("[a][b\\]"), "⦅a?⦆b^]");
}

/// More than one level needs a tag that switches links on again.
#[test]
fn links_have_a_limit() {
    let nested = |depth: usize, inside: &str| {
        let note = format!(
            "{}{inside}{}",
            "[a </a> ".repeat(depth),
            "](b)".repeat(depth)
        );
        short(&note)
    };
    for (inside, expected) in [
        ("[c](d)", "⦅c→d⦆"),
        ("![c](d)", "!⦅c→d⦆"),
        ("[c]", "⦅c?⦆"),
        ("`c`", "<c>"),
        ("[[c]]", "{c}"),
        ("$c$", "∑c∑"),
        ("<c>", "⟨<c>⟩"),
        ("<c://d>", "@(c://d)"),
        ("www.c.d", "@(www.c.d)"),
        ("*c*", "/c/"),
        ("**c**", "+c+"),
        ("~~c~~", "-c-"),
        ("%%c%%", "⟪c⟫"),
    ] {
        for depth in [2, DEEPEST_INLINE] {
            let last = format!("⦅a ⟨</a>⟩ {expected}→b⦆");
            assert!(nested(depth, inside).contains(&last), "{depth} {inside}");
        }
        let text = nested(DEEPEST_INLINE + 1, inside);
        assert!(!text.contains(expected), "{text}");
        assert_eq!(text.matches('⦅').count(), DEEPEST_INLINE + 1, "{text}");
        if inside == "%%c%%" {
            // It stays hidden, but nothing in it is read.
            assert!(text.contains("⦅a </a> ⟪⟫→b⦆"), "{text}");
            continue;
        }
        // The tag before it needs room too.
        assert!(text.contains(&format!("⦅a </a> {inside}→b⦆")), "{text}");
    }
}

#[test]
fn blocks_of_html() {
    // raw-html/minimal-block, malformed-unclosed-block, boundary-markdown-after-blank-line
    assert_eq!(short("<div>a</div>\n"), "⟦<div>a</div>⟧");
    assert_eq!(short("<div>a\n\nb\n"), "⟦<div>a⟧ b");
    assert_eq!(short("<div>\n\n**a**\n\n</div>\n"), "⟦<div>⟧ +a+ ⟦</div>⟧");
    // commonmark/html-blocks: 347dd16e9f, 58d4d52900, 1c68e2513c, b291af4f25, 7d1e913c6f, 5f7af7116d
    assert_eq!(
        short("<div *???-&&&-<---\n*foo*\n"),
        "⟦<div *???-&&&-<---/*foo*⟧"
    );
    assert_eq!(
        short(" <div>\n  *hello*\n         <foo><a>\n"),
        "⟦ <div>/  *hello*/         <foo><a>⟧"
    );
    assert_eq!(short("  <div>\n\n    <div>\n"), "⟦  <div>⟧ [<div>]");
    assert_eq!(short("<div class\nfoo\n"), "⟦<div class/foo⟧");
    assert_eq!(
        short("<!-- foo -->*bar*\n*baz*\n"),
        "⟦<!-- foo -->*bar*⟧ /baz/"
    );
    assert_eq!(
        short("<style>p{color:red;}</style>\n*foo*\n"),
        "⟦<style>p{color:red;}</style>⟧ /foo/"
    );
    // The same: 20712ec4d4, fb3c96334d. raw-html/boundary-block-comment, boundary-uppercase
    assert_eq!(
        short("<?php\n\n  echo '>';\n\n?>\nokay\n"),
        "⟦<?php//  echo '>';//?>⟧ okay"
    );
    assert_eq!(
        short("<style\n  type=\"text/css\">\n\nfoo\n"),
        "⟦<style/  type=\"text/css\">//foo/⟧"
    );
    assert_eq!(short("<!--\na\n\n**b**\n-->\nc\n"), "⟦<!--/a//**b**/-->⟧ c");
    assert_eq!(short("<DIV>a</DIV>\n"), "⟦<DIV>a</DIV>⟧");
    // From remark-parse 8 alone.
    assert_eq!(
        short("<PRE>\n\na</Script >\nb</STYLE>c\nd"),
        "⟦<PRE>//a</Script >/b</STYLE>c⟧ d"
    );
    assert_eq!(short("<!a\n\nb>\nc"), "⟦<!a//b>⟧ c");
    assert_eq!(short("<![CDATA[\n\n]]>\nc"), "⟦<![CDATA[//]]>⟧ c");
    assert_eq!(short("<div>\n  \na\n\nb"), "⟦<div>/  /a⟧ b");
    assert_eq!(short("</pre>\n\n<pre/>\na"), "⟦</pre>⟧ ⟦<pre/>/a⟧");
    assert_eq!(
        short("<hr/>a\n\n<hr/ >a\n\n<div\u{a0}"),
        "⟦<hr/>a⟧ <hr/ >a ⟦<div\u{a0}⟧"
    );
    assert_eq!(
        short("</script >\n\n<pre-x a\n\nb"),
        "⟦</script >⟧ <pre-x a b"
    );
    assert_eq!(
        short("<![cdata[a]]>\n\n<blockquotes a"),
        "<![cdata⦅a?⦆]> <blockquotes a"
    );
}

#[test]
fn a_line_with_a_single_tag() {
    // commonmark/html-blocks: 3991831724, 919360d7e9, e669ce10fe, 9ba931c978, d4750c156d
    assert_eq!(short("</ins>\n*bar*\n"), "⟦</ins>/*bar*⟧");
    assert_eq!(
        short("<i class=\"foo\">\n*bar*\n</i>\n"),
        "⟦<i class=\"foo\">/*bar*/</i>⟧"
    );
    assert_eq!(
        short("<Warning>\n*bar*\n</Warning>\n"),
        "⟦<Warning>/*bar*/</Warning>⟧"
    );
    assert_eq!(short("<del>*foo*</del>\n"), "⟨<del>⟩/foo/⟨</del>⟩");
    assert_eq!(
        short("<del>\n\n*foo*\n\n</del>\n"),
        "⟦<del>⟧ /foo/ ⟦</del>⟧"
    );
    // The same: a4f5ef05ef. commonmark/raw-html: 6135b1bc49, 7a00e204dd
    assert_eq!(
        short("Foo\n<a href=\"bar\">\nbaz\n"),
        "Foo/⟨<a href=\"bar\">⟩/baz"
    );
    assert_eq!(
        short("<a  /><b2\ndata=\"foo\" >\n"),
        "⟨<a  />⟩⟨<b2/data=\"foo\" >⟩"
    );
    assert_eq!(short("<a href=\"\\\"\">\n"), "<a href=\"^\"\">");
    // From remark-parse 8 alone.
    assert_eq!(
        short("  <b a='>' c>\u{a0}\t\nd"),
        "⟦  <b a='>' c>\u{a0}\t/d⟧"
    );
    assert_eq!(short("<b\nc>\n"), "⟨<b/c>⟩");
}

#[test]
fn what_html_interrupts() {
    // From remark-parse 8 alone.
    for start in ["<div>", "</p", "<pre>", "<!--", "<?", "<!a", "<![CDATA["] {
        assert_eq!(
            short(&format!("a\n  {start}\n")).split(' ').next(),
            Some("a")
        );
        assert!(
            short(&format!("> a\n{start}")).starts_with("«a» ⟦"),
            "{start}"
        );
        // Not a list, and not where code would be.
        assert!(
            short(&format!("- a\n{start}")).starts_with("-‹a"),
            "{start}"
        );
        assert!(
            short(&format!("a\n    {start}")).starts_with("a/    "),
            "{start}"
        );
    }
    assert_eq!(short("> a\n<b>\n"), "«a/⟨<b>⟩»");
    // commonmark/html-blocks/4a764245a6
    assert_eq!(short("- <div>\n- foo\n"), "-‹⟦<div>⟧›‹foo›");
}

#[test]
fn html_in_comments_is_no_block() {
    // No capture has this. It follows from the headings and lists there.
    assert_eq!(
        short("%%\n<div>\n\n<b>\n%%\n\n<b>"),
        "⟪/⟨<div>⟩//⟨<b>⟩/⟫ ⟦<b>⟧"
    );
}

#[test]
fn html_in_a_text() {
    // raw-html/minimal-inline, minimal-comment, malformed-space-after-bracket, malformed-unclosed-tag
    assert_eq!(short("a <b>c</b> d\n"), "a ⟨<b>⟩c⟨</b>⟩ d");
    assert_eq!(short("a <!-- b --> c\n"), "a ⟨<!-- b -->⟩ c");
    assert_eq!(short("a < b>c</ b>\n"), "a < b>c</ b>");
    assert_eq!(short("a <b c\n"), "a <b c");
    // raw-html/boundary-custom-element, unicode-tag-name, boundary-processing-instruction-over-two-lines
    assert_eq!(short("<my-tag>a</my-tag>\n"), "⟨<my-tag>⟩a⟨</my-tag>⟩");
    assert_eq!(short("<größe>a</größe>\n"), "<größe>a</größe>");
    assert_eq!(short("x <? a\nb ?> y\n"), "x <? a/b ?> y");
    // commonmark/raw-html: 236d4faaea, 25767fd99d, 3e3abd76e9, 441786061c, 53a63359ef, ac8da9c499,
    // c3a0c91449, d21429b45e, d8e288c488, de37f31200, edf1f270e2, eec99f6108
    assert_eq!(
        short("<a foo=\"bar\" bam = 'baz <em>\"</em>'\n_boolean zoop:33=zoop:33 />\n"),
        "⟨<a foo=\"bar\" bam = 'baz <em>\"</em>'/_boolean zoop:33=zoop:33 />⟩"
    );
    for text in [
        "<a h*#ref=\"hi\">",
        "<a href=\"hi'> <a href=hi'>",
        "< a>< foo><bar/ > <foo bar=baz bim!bop />",
        "foo <!--> foo -->",
        "foo <!---> foo -->",
        "<33> <__>",
        "</a href=\"foo\">",
        "foo <!-- this is a -- comment - with hyphens -->",
    ] {
        assert_eq!(short(text), text);
    }
    assert_eq!(short("foo <![CDATA[>&<]]>\n"), "foo ⟨<![CDATA[>&<]]>⟩");
    assert_eq!(short("<a/><b2/>\n"), "⟨<a/>⟩⟨<b2/>⟩");
    assert_eq!(short("foo <a href=\"\\*\">\n"), "foo ⟨<a href=\"\\*\">⟩");
    assert_eq!(short("foo <?php echo $a; ?>\n"), "foo ⟨<?php echo $a; ?>⟩");
    // From remark-parse 8 alone.
    assert_eq!(short("a <!b \nc> <!b>"), "a ⟨<!b /c>⟩ <!b>");
    assert_eq!(short("a <!---->b"), "a ⟨<!---->⟩b");
    assert_eq!(short("a <!--b--->c"), "a <!--b--->c");
    assert_eq!(short("a <? b\u{2028} ?> <??>"), "a <? b\u{2028} ?> ⟨<??>⟩");
    assert_eq!(short("> a <b\n> c='\n> d'>"), "«a ⟨<b/c='/d'>⟩»");
    assert_eq!(short("\\<b> `<b>` <b `c`>"), "^<b> <<b>> <b <c>>");
    for text in ["a <b 1>", "a <b c=>", "a <b c=\u{1}>", "a <b c='d'e>"] {
        assert_eq!(short(text), text);
    }
    assert_eq!(short("a <b c=\u{a0}>"), "a ⟨<b c=\u{a0}>⟩");
    // A value without quotes can have white space that is not of ASCII, and it can also end there.
    assert_eq!(short("a <b c=d\u{a0}e>"), "a ⟨<b c=d\u{a0}e>⟩");
    assert_eq!(short("a <b c=d\u{a0}e=f>"), "a ⟨<b c=d\u{a0}e=f>⟩");
    assert_eq!(short("a <b c=d\u{a0}1=f>"), "a <b c=d\u{a0}1=f>");
    assert_eq!(short("a <b c=de=f>"), "a <b c=de=f>");
    assert_eq!(short("a <b c= \u{a0}d=f>"), "a <b c= \u{a0}d=f>");
    assert_eq!(
        short("a <b c=\u{a0}\u{a0}d=f>"),
        "a ⟨<b c=\u{a0}\u{a0}d=f>⟩"
    );
}

#[test]
fn addresses_in_brackets() {
    // commonmark/autolinks: 01d978b2c7, 49b65b08da, 503aabe95d, eb89a9f38e; what is none there:
    // 4267cdbee3, 5c2bb42ee7, 5dcee6924c, 69eb323da8, c297dc2972, d3df01f41b, eac84d7d8d
    assert_eq!(short("<http://foo.bar.baz>\n"), "@(http://foo.bar.baz)");
    assert_eq!(short("<foo@bar.example.com>\n"), "@(foo@bar.example.com)");
    assert_eq!(short("<https://../>\n"), "@(https://../)");
    let source = "<https://example.com/\\[\\>\n";
    assert_eq!(short(source), "@(https://example.com/\\[\\)");
    for text in [
        "<a+b+c:d>",
        "<m:abc>",
        "<localhost:5001/foo>",
        "<>",
        "<foo.bar.baz>",
    ] {
        assert_eq!(short(text), text);
    }
    // What is left is one without markers.
    for (text, expected) in [
        ("< https://foo.bar >", "< @(https://foo.bar) >"),
        ("<https://foo.bar/baz bim>", "<@(https://foo.bar/baz) bim>"),
        // autolinks/malformed-unclosed-angle
        ("<https://example.com\n", "<@(https://example.com)"),
    ] {
        assert_eq!(short(text), expected);
    }
    // autolinks/boundary-custom-scheme-in-brackets
    assert_eq!(
        short("<obsidian://open?vault=x> <made-up:thing> <a@example.com>\n"),
        "@(obsidian://open?vault=x) <made-up:thing> @(a@example.com)"
    );
    // From remark-parse 8 alone.
    assert_eq!(short("<MailTo:a@b> <mailto:a>"), "@(a@b) <mailto:a>");
    assert_eq!(
        short("<é://x> </a://b> <!x@y>"),
        "@(é://x) @(/a://b) @(!x@y)"
    );
    assert_eq!(short("<a://> <a@> <@b> <://b>"), "@(a://) <a@> <@b> <://b>");
    assert_eq!(short("<a:/b@c> <a:b@c>"), "<a:/b@c> @(a:b@c)");
    assert_eq!(short("<a://b\nc>"), "<a://b/c>");
}

#[test]
fn an_open_link_ends_addresses() {
    let address = "<x://y>";
    // The rule is that of raw-html/malformed-unclosed-link-tag, malformed-link-tag-closed-as-block and
    // boundary-link-tag-with-tab. They have it for `[c](d)`.
    for (before, is_link) in [
        ("a <a href=\"x\"> b\n\n", false),
        ("a <A href=\"x\"> b\n\n", false),
        ("a <a href=\"x\"> b\n\n</a>\n\n", false),
        ("a <a href=\"x\"> b</a>\n\n", true),
        ("a <a href=\"x\"> b</A>\n\n", true),
        ("a <a\thref=\"x\">\n\n", true),
        ("a <a>\n\n", true),
        ("a <abbr title=\"x\">\n\n", true),
        ("<a href=\"x\">\n\n", true),
    ] {
        let expected = if is_link { "@(x://y)" } else { address };
        assert!(
            short(&format!("{before}{address} [[a]]")).ends_with(&format!("{expected} {{a}}")),
            "{before:?}"
        );
    }
    // comments/boundary-percent-marks-closing-tag-then-link: a comment can switch them on again, too.
    let blocks = short(&format!("a <a href=\"x\"> %%</a>%% {address} [[a]]"));
    assert!(blocks.ends_with("@(x://y) {a}"), "{blocks}");
    // comments/boundary-link-tag-within-then-link, boundary-block-link-tag-within-then-link: also from a comment,
    // which nobody sees. Shown there with `[b](…)`.
    for before in ["a %%<a href=\"x\">%%", "%%\n<a href=\"x\">\n%%\n\n"] {
        let blocks = short(&format!("{before} {address} [[a]]"));
        assert!(blocks.ends_with(&format!("{address} {{a}}")), "{blocks}");
    }
}

#[test]
fn the_notices_are_there() {
    for text in [
        "Titus Wormer",
        "Christopher Jeffrey",
        "TJ Holowaychuk",
        "## remark-parse 8.0.3",
        "## markdown-escapes 1.0.4",
        "## parse-entities 2.0.0",
        "## character-entities 1.2.4, character-entities-legacy 1.1.4, character-reference-invalid 1.1.4",
        "## collapse-white-space 1.0.6",
        "## trim 0.0.1",
        "## trim-trailing-lines 1.1.4",
    ] {
        assert!(THIRD_PARTY.contains(text), "{text}");
    }
}
