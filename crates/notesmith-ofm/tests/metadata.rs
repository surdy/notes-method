//! Metadata, as in the captures. Names in comments are cases of the parity corpus.

use notesmith_ofm::metadata::{ListItem, Position, extract};
use notesmith_ofm::{Files, NoFiles, Refusal, Resolver, parse};
use std::cell::RefCell;

/// Line, column and offset of the start and of the end.
type Place = [[u32; 3]; 2];

fn place(position: Position) -> Place {
    [position.start, position.end].map(|point| [point.line, point.column, point.offset])
}

fn check(source: &str, expected: &[(&str, Place)]) {
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let sections: Vec<_> = metadata
        .sections
        .iter()
        .map(|section| (section.kind.name(), place(section.position)))
        .collect();
    assert_eq!(sections, expected, "{source:?}");
    // The bytes are those of the tree.
    for (section, id) in metadata.sections.iter().zip(note.children(note.root())) {
        let bytes = section.position.start.byte as usize..section.position.end.byte as usize;
        assert_eq!(bytes, note.span(id));
    }
}

#[test]
fn sections() {
    // commonmark/code-spans/ebd629bf53, diagrams/boundary-two
    let source = "``\nfoo\nbar  \nbaz\n``\n";
    check(source, &[("paragraph", [[0, 0, 0], [4, 2, 19]])]);
    let diagram = "```mermaid\nflowchart LR\n  a --> b\n```\n";
    check(
        &format!("{diagram}\n{}", diagram.replace("LR", "TD")),
        &[
            ("code", [[0, 0, 0], [3, 3, 37]]),
            ("code", [[5, 0, 39], [8, 3, 76]]),
        ],
    );
    // diagrams/unicode-emoji-label: UTF-16
    let source = "```mermaid\nflowchart LR\n  a[🎉] --> b\n```\n";
    check(source, &[("code", [[0, 0, 0], [3, 3, 41]])]);
    // commonmark/tabs/d0429a6c01
    check("\tfoo\tbaz\t\tbim\n", &[("code", [[0, 0, 0], [0, 13, 13]])]);
    // commonmark/html-blocks/58d4d52900, fb3c96334d: without an end, it has the last line ending too.
    let source = " <div>\n  *hello*\n         <foo><a>\n";
    check(source, &[("html", [[0, 0, 0], [2, 17, 34]])]);
    let source = "<style\n  type=\"text/css\">\n\nfoo\n";
    check(source, &[("html", [[0, 0, 0], [4, 0, 31]])]);
    // tables/boundary-grid-then-div, minimal-no-body
    let source = "| a | b |\n| --- | --- |\n| c | d |\n<div>x</div>\n";
    let html = ("html", [[3, 0, 34], [3, 12, 46]]);
    check(source, &[("table", [[0, 0, 0], [2, 9, 33]]), html]);
    let source = "| a | b |\n| --- | --- |\n";
    check(source, &[("table", [[0, 0, 0], [1, 13, 23]])]);
    // Nothing at all: line-breaks/malformed-only-newlines, byte-order-mark/boundary-only
    check("\n\n\n", &[]);
    check("\u{feff}", &[]);
}

#[test]
fn headings() {
    // headings/boundary-closing-hashes, boundary-markdown-inside, setext-headings/a904ea1f04
    let source = "\u{feff}## 🎉 *b* \\#  ##  \n***\n   Foo \n---\n    # c\n#";
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let headings: Vec<_> = metadata
        .headings
        .iter()
        .map(|it| (it.heading, it.level, place(it.position)))
        .collect();
    let expected = [
        ("🎉 *b* \\#", 2, [[0, 0, 0], [0, 18, 18]]),
        ("Foo", 2, [[2, 0, 23], [3, 3, 34]]),
        ("", 1, [[5, 0, 43], [5, 1, 44]]),
    ];
    assert_eq!(headings, expected);
    let kinds: Vec<_> = metadata.sections.iter().map(|it| it.kind.name()).collect();
    assert_eq!(
        kinds,
        ["heading", "thematicBreak", "heading", "code", "heading"]
    );
}

/// The start and the end of each item, and its parent.
fn list_items(source: &str) -> Vec<(u32, u32, i32)> {
    let note = parse(source).unwrap();
    let items = extract(&note, "a.md", &NoFiles).unwrap().list_items;
    let numbers = |item: &ListItem| {
        let Position { start, end } = item.position;
        (start.offset, end.offset, item.parent)
    };
    items.iter().map(numbers).collect()
}

#[test]
fn items_of_lists() {
    assert_eq!(list_items("a"), []);
    // The first line of the note is its line 0.
    assert_eq!(list_items("- a\n- b\n"), [(0, 3, -1), (4, 7, -1)]);
    assert_eq!(list_items("a\n- a\n- b\n"), [(2, 5, -1), (6, 9, -1)]);
    assert_eq!(list_items("a\n\n\n- a\n- b\n"), [(4, 7, -3), (8, 11, -3)]);
    // An item with one block has the line ending before a blank line.
    assert_eq!(list_items("- a\n\n- b\n"), [(0, 4, -1), (5, 8, -1)]);
    assert_eq!(list_items("- a\n\n  b\n\n- c"), [(0, 8, -1), (10, 13, -1)]);
    // lists/boundary-plain-line-below-nested-item
    assert_eq!(list_items("- a\n  - b\nc\n"), [(0, 3, -1), (6, 11, 0)]);
    // An item ends before the list in it, and the items of that are below it.
    let source = "\n\n- a\n  - b\n    - c\n  - d\n- e\n";
    let expected = [
        (2, 5, -2),
        (8, 11, 2),
        (16, 19, 3),
        (22, 25, 2),
        (26, 29, -2),
    ];
    assert_eq!(list_items(source), expected);
    // But not if it has nothing else, or something after it.
    assert_eq!(
        list_items("- - a\n  - b\n"),
        [(0, 11, -1), (2, 5, -1), (8, 11, -1)]
    );
    let source = "\n- a\n  - b\n\n  c\n  > - d\n";
    assert_eq!(list_items(source), [(1, 23, -1), (7, 10, -2), (20, 23, -5)]);
}

#[test]
fn each_line_ending_counts_as_a_line() {
    // line-endings/malformed-mixed, malformed-crcrlf
    check(
        "a\nb\r\nc\rd\r\n\n\re\n",
        &[
            ("paragraph", [[0, 0, 0], [3, 1, 8]]),
            ("paragraph", [[6, 0, 12], [6, 1, 13]]),
        ],
    );
    check(
        "a\r\r\nb\r\r\n",
        &[
            ("paragraph", [[0, 0, 0], [0, 1, 1]]),
            ("paragraph", [[2, 0, 4], [2, 1, 5]]),
        ],
    );
}

#[test]
fn a_second_byte_order_mark_counts() {
    // As byte-order-mark/malformed-two
    let source = "\u{feff}\u{feff}a\n";
    check(source, &[("paragraph", [[0, 1, 1], [0, 2, 2]])]);
    // malformed-marks-two-before-list, malformed-start-marks-two-before-one-item, -item-with-paragraph, boundary-list
    let ends = |source: &str| -> Vec<_> {
        let items = extract(&parse(source).unwrap(), "a.md", &NoFiles)
            .unwrap()
            .list_items;
        let ends = items.iter().map(|it| it.position.end);
        ends.map(|it| [it.line, it.column, it.offset]).collect()
    };
    let two = "\u{feff}\u{feff}";
    assert_eq!(ends(&format!("{two}- a\n  - b\n")), [[0, 3, 3], [1, 5, 10]]);
    assert_eq!(ends(&format!("{two}- a\n")), [[0, 4, 4]]);
    assert_eq!(ends(&format!("{two}- a\n\n  b\n")), [[2, 3, 9]]);
    assert_eq!(ends("\u{feff}- a\n  - b\n"), [[0, 3, 3], [1, 5, 9]]);
    let source = format!("{two}- \u{e9}\n  - b\n");
    let items = extract(&parse(&source).unwrap(), "a.md", &NoFiles)
        .unwrap()
        .list_items;
    assert_eq!(items[0].position.end.byte, 8);
    // A guess: that of a paragraph with a second line is right.
    assert_eq!(ends(&format!("{two}- a\n  b\n  - c\n"))[0], [1, 3, 8]);
}

#[test]
fn links() {
    // wikilinks/boundary-spaces-inside, link-headings/spaces-around, link-characters/hash,
    // link-accents/missing-in-both-ways, wikilinks/malformed-empty
    let source = "\u{feff}🎉 [[ target | text ]]\n\n`[[no]]` [[Harbour # Boats ]] [[C# notes]] \
                  [[Ho\u{308}hle]] [[H\u{f6}hle]] [[ ]] [[#a#b]]";
    let note = parse(source).unwrap();
    let files = Files::new(["x/Target.md", "Harbour.md"]);
    let metadata = extract(&note, "own.md", &files).unwrap();
    let links: Vec<_> = metadata
        .links
        .iter()
        .map(|link| {
            (
                &*link.link,
                link.original,
                &*link.shown,
                place(link.position),
            )
        })
        .collect();
    assert_eq!(
        links[0],
        (
            "target",
            "[[ target | text ]]",
            "text",
            [[0, 3, 3], [0, 22, 22]]
        )
    );
    let rest: Vec<_> = links[1..].iter().map(|link| (link.0, link.2)).collect();
    assert_eq!(
        rest,
        [
            ("Harbour # Boats", "Harbour  >  Boats"),
            ("C# notes", "C >  notes"),
            ("H\u{f6}hle", "Ho\u{308}hle"),
            ("H\u{f6}hle", "H\u{f6}hle"),
            ("", ""),
            ("#a#b", "a > b"),
        ]
    );
    let expected = [("own.md".to_string(), 2), ("x/Target.md".to_string(), 1)];
    assert_eq!(metadata.resolved_links, expected);
    let expected = [("C", 1), ("Harbour ", 1), ("H\u{f6}hle", 2)];
    let expected = expected.map(|(path, count)| (path.to_string(), count));
    assert_eq!(metadata.unresolved_links, expected);
}

#[test]
fn links_with_an_address() {
    let read = |source: &str| {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        [metadata.links, metadata.embeds].map(|list| {
            let texts = |it: &notesmith_ofm::metadata::Link| {
                let place = it.position.start.byte as usize..it.position.end.byte as usize;
                assert_eq!(it.original, &source[place]);
                format!("{}|{}", it.link, it.shown)
            };
            list.iter().map(texts).collect::<Vec<_>>().join(", ")
        })
    };
    let links = |source, expected: &str| assert_eq!(read(source), [expected, ""], "{source}");
    let embeds = |source, expected: &str| assert_eq!(read(source), ["", expected], "{source}");
    // note-links/boundary-encoded-space, boundary-title, boundary-only-heading, boundary-empty-text
    links(
        "[a](Two%20words.md 't') [b](#c) [](d)",
        "Two words.md|a, #c|b, d|",
    );
    // A guess: a hard line break is a line ending.
    links("[a  \nb](c)", "c|a\nb");
    // Behind a `</a>` references are read, too. One without a definition is text. A guess.
    links("[</a>[b][c&amp;] [d]](e)", "e|[b][c&amp;] [d]");
    links("[</a>[b][c]](e)\n\n[c]: f", "e|b");
    // links/boundary-link-emphasis-and-others-in-text, boundary-link-address-in-text, boundary-link-wikilink-in-text
    // Highlights are not read yet.
    links("[==a== ~~b~~ $c$](d)", "d|a b c");
    links("[<https://example.com/c>](d)", "d|<https://example.com/c>");
    links("[a [[b]] c](d)", "d|a b c, b|b");
    links("[a `b` &amp; \\* <u>\nc](d)", "d|a b & * \nc");
    links("[[e] [f][g] ](d)", "d|[e] [f][g] ");
    // Not what leads out of the vault, nor references: links/malformed-link-percent-in-destination,
    // note-links/malformed-empty-target, boundary-reference
    links(
        "[a](b%zz) [a]() [a](b:c) [d] [e](https://a.b)\n\n[d]: d.md",
        "",
    );
    // embed-images/markdown, markdown-text-and-size
    embeds(
        "![a|100](b.png) ![](c.png \"t\") ![*d*](e)",
        "b.png|a|100, c.png|, e|*d*",
    );
    embeds(
        "![a](https://a.b/c.png) ![a](data:image/png,x) ![b]\n\n[b]: b.png",
        "",
    );
    assert_eq!(read("[![a](b)](c)"), ["c|b", "b|a"]);
}

#[test]
fn definitions() {
    // commonmark/link-reference-definitions/301738ee30, a39691dad4, entity-and-numeric-character-references/8175453722,
    // backslash-escapes/1a4c9971ad, links/boundary-link-definition-in-item-and-quote. The case stays by
    // obsidian-sandbox/Formatting/Links
    let source =
        "[B k]: \\*&ouml;%20 \"t\"  \n[b K]: e\n\n- [a\u{a0}\\*]: b\n\n> [c\n> d]: <>\n> e\n";
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let definitions: Vec<_> = metadata
        .reference_links
        .iter()
        .map(|it| (&*it.id, &*it.link, place(it.position)))
        .collect();
    assert_eq!(
        definitions,
        [
            ("B k", "*\u{f6}%20", [[0, 0, 0], [0, 24, 24]]),
            ("b K", "e", [[1, 0, 25], [1, 8, 33]]),
            ("a\u{a0}\\*", "b", [[3, 2, 37], [3, 11, 46]]),
        ]
    );
    let note = parse("> [c\n> d]: b\n").unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    // From remark-parse 8 alone.
    assert_eq!(metadata.reference_links[0].id, "c\nd");
    let sections = |source: &str| {
        let sections = extract(&parse(source).unwrap(), "a.md", &NoFiles).unwrap();
        let names = sections.sections.iter().map(|it| it.kind.name());
        names.collect::<Vec<_>>().join(" ")
    };
    assert_eq!(
        sections("[a]: b\n[c]: d\n\ne"),
        "definition definition paragraph"
    );
}

#[test]
fn notes_that_are_not_there_have_no_extension() {
    // note-links/boundary-encoded-slash-and-hash, link-extensions/other-extension, note-links/boundary-query,
    // embed-missing/markdown-note. Wikilinks and `.MD` are by trial captures.
    let source = "[a](b.md) [a](b) [[b.md#c]] [a](c.txt) [a](d.md%23e) [a](d.md?e) [a](./f.md) ![a](b.md) [[g.MD]]";
    let metadata_of = parse(source).unwrap();
    let metadata = extract(&metadata_of, "a.md", &NoFiles).unwrap();
    let names: Vec<_> = metadata
        .unresolved_links
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    assert_eq!(
        names,
        ["./f 1", "b 4", "c.txt 1", "d.md%23e 1", "d.md?e 1", "g 1"]
    );
}

/// Each has the text of all that are in it.
#[test]
fn links_in_links_have_a_budget() {
    let extract = |text: &str, times: usize| {
        let nested = format!("{}{text}{}\n\n", "[</a>".repeat(90), "](b)".repeat(90));
        let note = nested.repeat(times);
        let result = extract(&parse(&note).unwrap(), "a.md", &NoFiles).map(|it| it.links.len());
        (note.len(), result)
    };
    assert_eq!(extract("a", 1).1, Ok(90));
    assert_eq!(extract(&"a".repeat(50_000), 1).1, Ok(90));
    assert_eq!(
        extract(&"a".repeat(200_000), 1).1,
        Err(Refusal::TooMuchMetadata)
    );
    assert_eq!(extract("a", 1_000).1, Err(Refusal::TooMuchMetadata));
}

/// A caller may have to look into a database for each answer.
#[test]
fn asks_once_for_each_file() {
    struct Asked(RefCell<Vec<String>>);
    impl Resolver for Asked {
        fn file(&self, note: &str, link: &str) -> Option<String> {
            assert_eq!(note, "a.md");
            self.0.borrow_mut().push(link.to_string());
            Some("one.md".to_string())
        }
    }
    let asked = Asked(RefCell::default());
    let note = parse("[[a]] [[b#c]] [[a#d]] [[b]] ![[a#e]] ![[e]]").unwrap();
    let metadata = extract(&note, "a.md", &asked).unwrap();
    assert_eq!(asked.0.into_inner(), ["a", "b", "e"]);
    assert_eq!(metadata.resolved_links, [("one.md".to_string(), 6)]);
}

#[test]
fn frontmatter() {
    let of = |source: &'static str| {
        let note = parse(source).unwrap();
        let frontmatter = extract(&note, "a.md", &NoFiles).unwrap().frontmatter?;
        Some((frontmatter.yaml, place(frontmatter.position)))
    };
    // byte-order-mark/boundary-crlf, frontmatter/boundary-closing-fence-with-spaces, boundary-empty
    let source = "\u{feff}---\r\na: 1\r\n---\r\n# b\r\n";
    assert_eq!(of(source), Some(("a: 1", [[0, 0, 0], [2, 3, 14]])));
    let source = "---\nstatus: open\n---   \n\nText after the fence\n";
    assert_eq!(of(source), Some(("status: open", [[0, 0, 0], [2, 6, 23]])));
    assert_eq!(of("---\n---\nText\n"), Some(("", [[0, 0, 0], [1, 3, 7]])));
    // byte-order-mark/malformed-two-before-frontmatter: the second mark counts.
    let source = "\u{feff}\u{feff}---\na: 1\n---\n\nb\n";
    assert_eq!(of(source), Some(("a: 1", [[0, 1, 1], [2, 3, 13]])));
    assert_eq!(of("Text\n"), None);
    check(
        "---\n---\nText\n",
        &[
            ("yaml", [[0, 0, 0], [1, 3, 7]]),
            ("paragraph", [[2, 0, 8], [2, 4, 12]]),
        ],
    );
}

/// They are not on the page. Captured, but not in the corpus yet.
#[test]
fn links_beyond_the_last_column_count() {
    let note = parse("| a | b |\n| --- | --- |\n| c | d | [[target]] #e [f](g) |\n").unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let links = metadata.links.iter();
    let links: Vec<_> = links.map(|it| (it.original, place(it.position))).collect();
    let expected = [
        ("[[target]]", [[2, 10, 34], [2, 20, 44]]),
        ("[f](g)", [[2, 24, 48], [2, 30, 54]]),
    ];
    assert_eq!(links, expected);
}

/// Where each item starts and ends, and after `<` its parent. All by captures that are not in the corpus yet.
///
/// An item is the parent of all lists that stand together at its end, if they are not all that it has.
#[test]
fn items_and_their_parents() {
    let items = |source: &str| {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        let items = metadata.list_items.iter().map(|item| {
            let (start, end) = (item.position.start, item.position.end);
            format!(
                "{}:{}-{}:{}<{}",
                start.line, start.column, end.line, end.column, item.parent
            )
        });
        items.collect::<Vec<_>>().join(" ")
    };
    for (source, expected) in [
        ("- - a\n", "0:0-0:5<-1 0:2-0:5<-1"),
        ("- - - a\n", "0:0-0:7<-1 0:2-0:7<-1 0:4-0:7<-1"),
        ("- - a\n  - b\n", "0:0-1:5<-1 0:2-0:5<-1 1:2-1:5<-1"),
        (
            "- - a\n  - b\n- c\n",
            "0:0-1:5<-1 0:2-0:5<-1 1:2-1:5<-1 2:0-2:3<-1",
        ),
        ("b\n\n- - a\n", "2:0-2:5<-2 2:2-2:5<-2"),
        ("- x\n- - a\n", "0:0-0:3<-1 1:0-1:5<-1 1:2-1:5<-1"),
        ("- [ ] - a\n", "0:0-0:9<-1 0:6-0:9<0"),
        ("- [ ] - [ ] - a\n", "0:0-0:15<-1 0:6-0:15<0 0:12-0:15<0"),
        ("b\n\n- [ ] - a\n", "2:0-2:9<-2 2:6-2:9<2"),
        ("- - [ ] a\n", "0:0-0:9<-1 0:2-0:9<-1"),
        ("- - [ ] - a\n", "0:0-0:11<-1 0:2-0:11<-1 0:8-0:11<0"),
        ("b\n\n- - - a\n", "2:0-2:7<-2 2:2-2:7<-2 2:4-2:7<-2"),
        ("- a\n  - b\n", "0:0-0:3<-1 1:2-1:5<0"),
        ("c\n\n- a\n  - b\n", "2:0-2:3<-2 3:2-3:5<2"),
        ("- a\n  - b\n  - c\n", "0:0-0:3<-1 1:2-1:5<0 2:2-2:5<0"),
        ("- a\n  - b\n    - c\n", "0:0-0:3<-1 1:2-1:5<0 2:4-2:7<1"),
        ("- a\n\n  - b\n", "0:0-0:3<-1 2:2-2:5<0"),
        ("- a\n\n  - b\n  - c\n", "0:0-0:3<-1 2:2-2:5<0 3:2-3:5<0"),
        ("- a\n  - b\n\n  - c\n", "0:0-0:3<-1 1:2-2:0<0 3:2-3:5<0"),
        ("- a\n  - b\n\n    - c\n", "0:0-0:3<-1 1:2-1:5<0 3:4-3:7<1"),
        ("- a\n\n  - b\n    - c\n", "0:0-0:3<-1 2:2-2:5<0 3:4-3:7<2"),
        ("d\n\n- a\n\n  - b\n", "2:0-2:3<-2 4:2-4:5<2"),
        ("- a\n\n\n  - b\n", "0:0-0:3<-1 3:2-3:5<0"),
        ("- a\n\n- b\n  - c\n", "0:0-1:0<-1 2:0-2:3<-1 3:2-3:5<2"),
        ("- a\n\n  b\n  - c\n", "0:0-2:3<-1 3:2-3:5<0"),
        ("- a\n\n  b\n\n  - c\n", "0:0-2:3<-1 4:2-4:5<0"),
        (
            "- a\n  - b\n\n  c\n  - d\n",
            "0:0-3:3<-1 1:2-1:5<-1 4:2-4:5<0",
        ),
        ("- a\nb\n  - c\n", "0:0-1:1<-1 2:2-2:5<0"),
        ("- a\n  b\n  - c\n", "0:0-1:3<-1 2:2-2:5<0"),
        ("- a\n  - b\n  * c\n", "0:0-0:3<-1 1:2-1:5<0 2:2-2:5<0"),
        ("- a\n  # b\n  - c\n", "0:0-1:5<-1 2:2-2:5<0"),
        ("- a\n  ```\n  b\n  ```\n  - c\n", "0:0-3:5<-1 4:2-4:5<0"),
        ("- a\n  %%b%%\n  - c\n", "0:0-1:7<-1 2:2-2:5<0"),
        ("-\n  - a\n", "0:0-1:5<-1 1:1-1:5<-1"),
        ("- # a\n  - b\n", "0:0-0:5<-1 1:2-1:5<0"),
        ("- > a\n  - b\n", "0:0-0:5<-1 1:2-1:5<0"),
        ("- a\n  > - b\n", "0:0-1:7<-1 1:4-1:7<-1"),
        (
            "- a\n  > - b\n  >   - c\n",
            "0:0-2:9<-1 1:4-1:7<-1 2:6-2:9<1",
        ),
        (
            "- a\n- b\n  - c\n    - d\n- e\n",
            "0:0-0:3<-1 1:0-1:3<-1 2:2-2:5<1 3:4-3:7<2 4:0-4:3<-1",
        ),
        ("- a\n\t- b\n", "0:0-0:3<-1 1:1-1:4<0"),
        ("1. a\n   1. b\n", "0:0-0:4<-1 1:3-1:7<0"),
        ("- [x] a\n\n  - [ ] b\n", "0:0-0:7<-1 2:2-2:9<0"),
        (
            "- a\n  - b\n    - c\n- d\n  - e\n",
            "0:0-0:3<-1 1:2-1:5<0 2:4-2:7<1 3:0-3:3<-1 4:2-4:5<3",
        ),
        ("> - a\n>   - b\n", "0:2-0:5<-1 1:4-1:7<0"),
        ("> a\n> - b\n>   - c\n", "1:2-1:5<-1 2:4-2:7<1"),
        ("> - a\n>\n>   - b\n", "0:2-0:5<-1 2:4-2:7<0"),
        ("> - - a\n", "0:2-0:7<-1 0:4-0:7<-1"),
        ("> - [ ] - a\n", "0:2-0:11<-1 0:8-0:11<0"),
        ("> [!note] a\n> - b\n>   - c\n", "1:2-1:5<-1 2:4-2:7<1"),
        ("> [!note] a\n> - b\n>\n>   - c\n", "1:2-1:5<-1 3:4-3:7<1"),
        ("> [!note] a\n> - - b\n", "1:2-1:7<-1 1:4-1:7<-1"),
        ("> [!note] - a\n> - b\n", "0:10-0:13<-1 1:2-1:5<-1"),
        ("> [!note] - - a\n", "0:10-0:15<-1 0:12-0:15<-1"),
        ("a[^1]\n\n[^1]: - b\n      - c\n", "2:6-2:9<-2 3:6-3:9<2"),
        (
            "a[^1]\n\n[^1]: b\n    - c\n      - d\n",
            "3:4-3:7<-3 4:6-4:9<3",
        ),
        ("a[^1]\n\n[^1]: - b\n\n      - c\n", "2:6-2:9<-2 4:6-4:9<2"),
        ("a[^1]\n\n[^1]: - - b\n", "2:6-2:11<-2 2:8-2:11<-2"),
        (
            "- a\n  > [!note] b\n  > - c\n  >   - d\n",
            "0:0-3:9<-1 2:4-2:7<-2 3:6-3:9<2",
        ),
        (
            "- a\n\nb\n\n- c\n  - d\n",
            "0:0-0:3<-1 4:0-4:3<-4 5:2-5:5<4",
        ),
        ("---\na: b\n---\n- c\n  - d\n", "3:0-3:3<-3 4:2-4:5<3"),
        ("x\n\n- a\n  - b\n\n  > c\n", "2:0-5:5<-2 3:2-3:5<-3"),
        ("x\n\n- a\n  - b\n\n  ^c\n", "2:0-5:4<-2 3:2-3:5<-3"),
        ("x\n\n- a\n  - b\n\n  [c]: d\n", "2:0-5:8<-2 3:2-3:5<-3"),
        ("x\n\n- a\n  - b\n\n  %%c%%\n", "2:0-5:7<-2 3:2-3:5<-3"),
        (
            "x\n\n- a\n  - b\n\n  <!-- c -->\n",
            "2:0-5:12<-2 3:2-3:5<-3",
        ),
        ("x\n\n- a\n  - b\n\n  ***\n", "2:0-5:5<-2 3:2-3:5<-3"),
        (
            "x\n\n- a\n  - b\n\n  ```\n  c\n  ```\n",
            "2:0-7:5<-2 3:2-3:5<-3",
        ),
        ("x\n\n- [ ] - a\n\n  b\n", "2:0-4:3<-2 2:6-2:9<-2"),
        ("x\n\n- [ ]\n  - a\n", "2:0-2:5<-2 3:2-3:5<2"),
        ("x\n\n- [ ] \n  - a\n", "2:0-3:5<-2 3:2-3:5<2"),
        ("x\n\n- - a\n  * b\n", "2:0-3:5<-2 2:2-2:5<2 3:2-3:5<2"),
        ("x\n\n- - a\n\n  b\n", "2:0-4:3<-2 2:2-2:5<-2"),
        (
            "x\n\n- - a\n\n  b\n  - c\n",
            "2:0-4:3<-2 2:2-2:5<-2 5:2-5:5<2",
        ),
        ("x\n\n- [a]: b\n  - c\n", "2:0-2:8<-2 3:2-3:5<2"),
        ("x\n\n- %%a%%\n  - b\n", "2:0-2:7<-2 3:2-3:5<2"),
        ("x\n\n- ^a\n  - b\n", "2:0-2:4<-2 3:2-3:5<2"),
        ("x\n\n- <!-- a -->\n  - b\n", "2:0-2:12<-2 3:2-3:5<2"),
        ("x\n\n-\n  - [ ] a\n", "2:0-3:9<-2 3:1-3:9<-3"),
        (
            "x\n\n- a\n  - b\n\n  c\n  - d\n  * e\n",
            "2:0-5:3<-2 3:2-3:5<-3 6:2-6:5<2 7:2-7:5<2",
        ),
    ] {
        assert_eq!(items(source), expected, "{source:?}");
    }
}
