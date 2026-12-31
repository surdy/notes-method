//! Block ids, on the page and in the metadata.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::{Named, extract};
use notesmith_ofm::{Kind, NoFiles, parse};

/// With line breaks as Obsidian has them at first.
fn page(source: &str) -> String {
    let note = parse(source).unwrap();
    write(&note, "a.md", &Options::default(), &NoFiles).unwrap()
}

/// What has each id: `s` for a section and `i` for an item, its number, and its lines and columns.
fn ids(source: &str) -> Vec<(&str, String)> {
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let ids = metadata.block_ids.iter().map(|it| {
        let (kind, at, position) = match it.block {
            Named::Section(at) => ("s", at, metadata.sections[at].position),
            Named::Item(at) => ("i", at, metadata.list_items[at].position),
        };
        assert_eq!(it.position, position);
        let (start, end) = (it.position.start, it.position.end);
        let place = format!(
            "{}:{}-{}:{}",
            start.line, start.column, end.line, end.column
        );
        (it.id, format!("{kind}{at} {place}"))
    });
    ids.collect()
}

fn check(source: &str, expected: &[(&str, &str)]) {
    let found = ids(source);
    let found: Vec<_> = found.iter().map(|(id, it)| (*id, it.as_str())).collect();
    assert_eq!(found, expected, "{source:?}");
}

#[test]
fn an_id_at_the_end_names_the_block() {
    // block-ids/minimal-paragraph, boundary-two, boundary-heading, unicode-nbsp-before, unicode-text-before
    check("a ^id\n", &[("id", "s0 0:0-0:5")]);
    assert_eq!(page("a ^id\n"), r#"<p dir="auto">a </p>"#);
    check("a ^one ^two\n", &[("two", "s0 0:0-0:11")]);
    assert_eq!(page("a ^one ^two\n"), r#"<p dir="auto">a ^one </p>"#);
    check("# a ^id\n", &[("id", "s0 0:0-0:7")]);
    let expected = r#"<h1 data-heading="a ^id" dir="auto">a </h1>"#;
    assert_eq!(page("# a ^id\n"), expected);
    check("a\u{a0}^id\n", &[("id", "s0 0:0-0:5")]);
    check("日本🎉 ^id\n", &[("id", "s0 0:0-0:8")]);
    // tables/boundary-grid-block-id-in-cell
    let source = "| a | b |\n| --- | --- |\n| c ^d | e |\n";
    check(source, &[("d", "s0 0:0-2:12")]);
    assert!(page(source).contains("<td dir=\"ltr\">c </td>"));
    // Captured, but not in the corpus yet.
    check("a ^3f9a1c\n", &[("3f9a1c", "s0 0:0-0:9")]);
    let picture = "![a](https://example.com/b.png) ^id\n";
    check(picture, &[("id", "s0 0:0-0:35")]);
}

#[test]
fn anywhere_else_it_is_text() {
    // block-ids/boundary-alone, boundary-end-of-first-line, boundary-mid-line, boundary-trailing-space, malformed-*
    for source in [
        "^id\n",
        "a ^id\nb\n",
        "a ^id b\n",
        "a ^id  \n",
        "a ^\n",
        "a^id\n",
        "a ^ id\n",
        "a ^my_id\n",
        "a ^größe\n",
        "a ^id.\n",
        "$$\nc ^id\n$$\n",
        "```\na ^b\n```\n",
        // in-emphasis/block-id--with-digits-underscores
        "It is __count them ^step-99 time__ now.\n",
        // comments/boundary-around-id-in-one-never-closed
        "a\n\n%%\nb ^c\n",
    ] {
        check(source, &[]);
        let is_shown = page(source).contains('^');
        assert!(is_shown || source.contains("%%"), "{source:?}");
    }
    // Something follows it in its comment.
    check("%%\n\na\n\n^b\n\n%%\n", &[]);
    // Captured, but not in the corpus yet: only right before the mark at the end.
    for source in ["%%\na ^b\n%%\n", "%%\na ^b\n", "- a\n  %%\n  b ^c\n\n- d\n"] {
        check(source, &[]);
    }
    // Or at the end of one never closed, if no line ending of the note, or of the item, is behind it.
    check("%%\na ^b", &[("b", "s0 0:0-1:4")]);
    check("%%\n\n^e", &[("e", "s0 0:0-2:2")]);
    check("- a\n  %%\n  b ^c\n", &[("c", "i0 0:0-2:6")]);
    check("> %%\n> a ^b\n\nc\n", &[("b", "s0 0:0-1:6")]);
    check("> %%\n> a ^b\n>\n", &[]);
    // At the end of something in it, one counts before a line ending too, by a capture that is not in the corpus yet.
    check("a\n\n%%\n**b ^c**\n", &[("c", "s1 2:0-4:0")]);
    check("%%\na ^b%%\n", &[("b", "s0 0:0-1:6")]);
    for source in ["c %%^a%%\n", "c %% ^a%%\n", "%% ^a%% b\n"] {
        assert_eq!(ids(source).len(), 1, "{source:?}");
    }
}

/// Those of `block-ids/boundary-caret-…` that this file names are captured, but not in the corpus yet.
#[test]
fn an_id_at_the_end_of_what_is_in_an_inline_names_the_block() {
    // boundary-caret-in-strong, -in-emphasis, -in-link-text
    check("**a ^b**\n", &[("b", "s0 0:0-0:8")]);
    assert_eq!(
        page("**a ^b**\n"),
        "<p dir=\"auto\"><strong>a </strong></p>"
    );
    check("*a ^b*\n", &[("b", "s0 0:0-0:6")]);
    check("[a ^b](c)\n", &[("b", "s0 0:0-0:9")]);
    // Right at the start of the text of a link, although it looks like a footnote.
    check("[^b](c)\n", &[("b", "s0 0:0-0:7")]);
    let shown = |source| {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        metadata.links[0].shown.to_string()
    };
    assert_eq!(shown("[a ^b](c)\n"), "a ");
    // Captured too: with text behind it, and in more than one.
    check("**a ^b** c\n", &[("b", "s0 0:0-0:10")]);
    check("**a [b ^c](d)**\n", &[("c", "s0 0:0-0:15")]);
    check("*a ^b* c ^d\n", &[("d", "s0 0:0-0:11")]);
    check("*a ^b\n c*\n", &[]);
    check("**^b** c\n", &[("b", "s0 0:0-0:8")]);
}

#[test]
fn an_id_behind_only_white_space_has_a_paragraph() {
    // boundary-caret-space-at-start, -space-after-frontmatter
    check(" ^id\n", &[("id", "s0 0:0-0:4")]);
    assert_eq!(page(" ^id\n"), "<p dir=\"auto\"> </p>");
    check("---\na: 1\n---\n ^b\n", &[("b", "s1 3:0-3:3")]);
    // -indented-after-paragraph, -indented-after-item
    check("a\n\n  ^b\n", &[("b", "s1 2:0-2:4")]);
    assert_eq!(
        page("a\n\n  ^b\n"),
        "<p dir=\"auto\">a</p>\n<p dir=\"auto\">  </p>"
    );
    // boundary-caret-space-in-quote, -space-in-quote-after-blank
    check(">  ^b\n", &[("b", "s0 0:0-0:5")]);
    let expected = "<blockquote dir=\"auto\">\n<p> </p>\n</blockquote>";
    assert_eq!(page(">  ^b\n"), expected);
    check("> a\n>\n>  ^b\n", &[("b", "s0 0:0-2:5")]);
    assert_eq!(page("> a\n>\n>  ^b\n").matches("<p").count(), 2);
    // Guesses.
    check("a\n\n\u{a0}^id\n", &[("id", "s1 2:0-2:4")]);
    check("a\n\n^b \n", &[]);
}

#[test]
fn an_id_can_be_all_of_a_heading_an_item_or_a_cell() {
    // boundary-caret-above-underline, -space-above-underline
    check("^id\n===\n", &[("id", "s0 0:0-1:3")]);
    let expected = "<h1 data-heading=\"^id\" dir=\"auto\"></h1>";
    assert_eq!(page("^id\n===\n"), expected);
    // boundary-caret-start-of-item, -in-item-after-blank, -start-of-cell
    check("- ^b\n", &[("b", "i0 0:0-0:4")]);
    assert_eq!(page("- ^b\n"), "<ul>\n<li dir=\"auto\"></li>\n</ul>");
    check("- a\n\n  ^b\n", &[("b", "i0 0:0-2:4")]);
    let source = "| ^b |\n| - |\n";
    check(source, &[("b", "s0 0:0-1:5")]);
    assert!(page(source).contains("<th dir=\"auto\"></th>"));
}

#[test]
fn an_id_behind_the_last_cell_is_in_none() {
    // boundary-caret-behind-last-cell
    let source = "| a |\n| - |\n| b | ^id\n";
    check(source, &[("id", "s0 0:0-2:9")]);
    assert!(!page(source).contains('^'));
    let note = parse(source).unwrap();
    let cells = note.walk().filter(|id| note.kind(*id) == Kind::TableCell);
    assert_eq!(cells.count(), 2);
    let with_more = "| a | d |\n| - | - |\n| b | ^id\n";
    assert_eq!(page(with_more).matches("<td").count(), 2);
    // Captured: something else there is a cell, and so is an id without a `|` before it.
    assert_eq!(page("a|b\n-|-\nc| ^d e\n").matches("<td").count(), 2);
    check("a|b\n-|-\n^c|d\n", &[("c", "s0 0:0-2:4")]);
}

#[test]
fn of_several_ids_of_a_block_the_last_counts() {
    // boundary-caret-in-two-cells, -in-two-header-cells, -two-in-one-quote
    check("| a ^x | b ^y |\n| - | - |\n", &[("y", "s0 0:0-1:9")]);
    check("> a ^b\n>\n> c ^d\n", &[("d", "s0 0:0-2:6")]);
}

/// Captured, but not in the corpus yet.
#[test]
fn of_several_ids_of_an_item_the_first_counts() {
    check("- a ^b\n\n  c ^d\n", &[("b", "i0 0:0-2:6")]);
    check("- > a ^b\n  >\n  > c ^d\n", &[("b", "i0 0:0-2:8")]);
    let source = "- a ^b\n  - c ^d\n\n  e ^f\n";
    check(source, &[("b", "i0 0:0-3:6"), ("d", "i1 1:2-1:8")]);
}

/// Captured, but not in the corpus yet.
#[test]
fn an_id_alone_at_the_start_of_a_quote_or_an_item_has_no_paragraph() {
    check("> ^b\n", &[("b", "s0 0:0-0:4")]);
    assert_eq!(page("> ^b\n"), "<blockquote dir=\"auto\">\n</blockquote>");
    check("> ^b\n>\n> a\n", &[("b", "s0 0:0-2:3")]);
    let expected = "<blockquote dir=\"auto\">\n<p>a</p>\n</blockquote>";
    assert_eq!(page("> ^b\n>\n> a\n"), expected);
    check("- ^b\n\n  a\n", &[("b", "i0 0:0-2:3")]);
    let expected = "<ul>\n<li dir=\"auto\">\n<p>a</p>\n</li>\n</ul>";
    assert_eq!(page("- ^b\n\n  a\n"), expected);
    // With more white space than the item has, it is in a paragraph there.
    check("- a\n\n   ^b\n", &[("b", "i0 0:0-2:5")]);
    assert!(page("- a\n\n   ^b\n").contains("<p> </p>"));
}

/// Captured, but not in the corpus yet.
#[test]
fn an_id_on_the_last_line_leaves_its_line_break() {
    check("a\n^id\n", &[("id", "s0 0:0-1:3")]);
    assert_eq!(page("a\n^id\n"), "<p dir=\"auto\">a<br>\n</p>");
    check("a\nb ^id\n", &[("id", "s0 0:0-1:5")]);
    assert_eq!(page("a\nb ^id\n"), "<p dir=\"auto\">a<br>\nb </p>");
    check("> a\n^id\n", &[("id", "s0 0:0-1:3")]);
    let expected = "<blockquote dir=\"auto\">\n<p>a<br>\n</p>\n</blockquote>";
    assert_eq!(page("> a\n^id\n"), expected);
}

#[test]
fn an_id_in_an_item_names_that_item() {
    // in-lists/block-id--each-item
    let source = "- iron ^iron\n- brass ^brass\n    - bolt ^bolt\n";
    let expected = [
        ("iron", "i0 0:0-0:12"),
        ("brass", "i1 1:0-1:14"),
        ("bolt", "i2 2:2-2:16"),
    ];
    check(source, &expected);
    // Captured, but not in the corpus yet.
    check("- a\n- b\n^id\n", &[("id", "i1 1:0-2:3")]);
    let expected = "<ul>\n<li dir=\"auto\">a</li>\n<li dir=\"auto\">b<br>\n</li>\n</ul>";
    assert_eq!(page("- a\n- b\n^id\n"), expected);
    check("- a\n  ^id\n- b\n", &[("id", "i0 0:0-1:5")]);
    check(
        "- a ^one\n  - b ^two\n",
        &[("one", "i0 0:0-0:8"), ("two", "i1 1:2-1:10")],
    );
    let expected = "<ul>\n<li dir=\"auto\">a \n<ul>\n<li dir=\"auto\">b </li>\n</ul>\n</li>\n</ul>";
    assert_eq!(page("- a ^one\n  - b ^two\n"), expected);
}

#[test]
fn an_id_alone_names_the_block_before_it() {
    // block-ids/boundary-after-code, boundary-after-list, boundary-after-quote, tables/boundary-block-id
    let expected = [("id", "s0 0:0-2:3")];
    check("```\na\n```\n^id\n", &expected);
    check("- a\n- b\n\n^id\n", &[("id", "s0 0:0-1:3")]);
    check("> a\n\n^id\n", &[("id", "s0 0:0-0:3")]);
    let expected = "<blockquote dir=\"auto\">\n<p>a</p>\n</blockquote>";
    assert_eq!(page("> a\n\n^id\n"), expected);
    let table = "| a |\n| --- |\n| b |\n^table\n";
    check(table, &[("table", "s0 0:0-2:5")]);
    // block-ids/boundary-caret-after-frontmatter, boundary-caret-after-frontmatter-and-blank
    for source in ["---\na: 1\n---\n^b\n", "---\na: 1\n---\n\n^b\n"] {
        check(source, &[("b", "s0 0:0-2:3")]);
        assert!(!page(source).contains('^'));
    }
    // It is not on the page, so the table is alone there.
    assert!(page(table).ends_with("<td dir=\"ltr\">b</td>\n</tr>\n</tbody>\n</table>"));
    // tables/boundary-grid-then-block-id-after-blank-line: and it is no section.
    let source = "| a | b |\n| --- | --- |\n| c | d |\n\n^x\n\ny ^z\n";
    check(source, &[("x", "s0 0:0-2:9"), ("z", "s1 6:0-6:4")]);
    // Captured, but not in the corpus yet.
    check("a\n\n---\n\n^id\n", &[("id", "s1 2:0-2:3")]);
    assert_eq!(page("a\n\n---\n\n^id\n"), "<p dir=\"auto\">a</p>\n<hr>");
}

#[test]
fn ids_of_sections_come_before_those_of_items() {
    let expected = [("b", "s1 3:0-3:4"), ("a", "i0 0:0-0:6")];
    check("- a ^a\n\n\nb ^b\n", &expected);
}

/// Which one of them counts is for the user of the list to say, see `Metadata::block_ids`.
#[test]
fn ids_that_are_the_same_are_all_there() {
    // block-ids/malformed-duplicate, boundary-uppercase
    let expected = [("id", "s0 0:0-0:5"), ("ID", "s1 2:0-2:5")];
    check("a ^id\n\nb ^ID\n", &expected);
}
