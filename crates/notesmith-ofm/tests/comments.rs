//! Comments, on the page and in the metadata. Which ones there are is in `blocks.rs`. Names in comments are cases of the
//! parity corpus.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::{Metadata, Position, extract};
use notesmith_ofm::{NoFiles, parse};

/// With and without strict line breaks.
fn pages(source: &str) -> [String; 2] {
    [true, false].map(|strict_line_breaks| {
        let options = Options {
            strict_line_breaks,
            ..Options::default()
        };
        write(&parse(source).unwrap(), "a.md", &options, &NoFiles).unwrap()
    })
}

/// A `¶` stands for a paragraph right below the note.
fn check_pages(source: &str, strict: &str, not_strict: &str) {
    let expected = [strict, not_strict].map(|it| it.replace('¶', "<p dir=\"auto\">"));
    assert_eq!(pages(source), expected, "{source:?}");
}

fn check_page(source: &str, expected: &str) {
    check_pages(source, expected, expected);
}

fn with_metadata(source: &str, look: impl FnOnce(&Metadata)) {
    look(&extract(&parse(source).unwrap(), "a.md", &NoFiles).unwrap());
}

fn place(position: &Position) -> String {
    let (start, end) = (position.start, position.end);
    let [from, to] = [start, end].map(|it| format!("{}:{}", it.line, it.column));
    format!("{from}-{to}")
}

/// What Obsidian calls each section, with its place.
fn sections(source: &str) -> String {
    let mut all = String::new();
    with_metadata(source, |it| {
        let sections = it.sections.iter();
        let texts = sections.map(|it| format!("{} {}", it.kind.name(), place(&it.position)));
        all = texts.collect::<Vec<_>>().join(", ");
    });
    all
}

/// The links, the tags and the ids, each with its place. That of an id is the place of what it names.
fn found(source: &str) -> String {
    let mut all = Vec::new();
    with_metadata(source, |it| {
        let links = it.links.iter().chain(&it.embeds);
        all.extend(links.map(|it| format!("{} {}", it.original, place(&it.position))));
        let tags = it.tags.iter();
        all.extend(tags.map(|it| format!("{} {}", it.tag, place(&it.position))));
        let ids = it.block_ids.iter();
        all.extend(ids.map(|it| format!("^{} {}", it.id, place(&it.position))));
    });
    all.join(", ")
}

#[test]
fn a_page_has_none() {
    // comments/minimal-inline, boundary-empty, boundary-two-in-line, malformed-five-percent
    check_page("a %%hidden%% b\n", "¶a  b</p>");
    check_page("a %%%% b\n", "¶a  b</p>");
    check_page("%%a%% b %%c%% d\n", "¶ b  d</p>");
    check_pages("%%%%%\na\n%%\nb\n", "¶%\na</p>", "¶%<br>\na</p>");
    // links/shared/Comment only, comments/minimal-block, boundary-text-after-closing
    check_page("%%\nnobody sees this\n%%\n", "");
    check_page("%%\nhidden\n%%\n\nshown\n", "¶shown</p>");
    check_page("%%\nhidden\n%% shown\n", "¶ shown</p>");
    // boundary-in-heading: the heading is known by all of its text.
    let heading = r#"<h1 data-heading="a %%b%% c" dir="auto">a  c</h1>"#;
    check_page("# a %%b%% c\n", heading);
    // comments/boundary-html-within, in-emphasis/comment--word-italic
    check_page("a %%<b>c</b>%% d\n", "¶a  d</p>");
    check_page("*%%secret%%* with\n", "¶<em></em> with</p>");
}

#[test]
fn comments_beside_other_blocks_on_a_page() {
    let item = |inside: &str| format!("<li dir=\"auto\">{inside}</li>\n");
    let list = |items: &[&str]| -> String {
        let items: String = items.iter().map(|it| item(it)).collect();
        format!("<ul>\n{items}</ul>")
    };
    // comments/boundary-in-list-item, malformed-never-closed-in-quote
    check_page("- a %%x%%\n- %%x%%\n- c\n", &list(&["a ", "", "c"]));
    let quote = "<blockquote dir=\"auto\">\n</blockquote>\n¶d</p>";
    check_page("> %%\n> a\n>\n> # b\n\nd\n", quote);
    // Of an item, the first block that is shown decides. boundary-quote-right-after-the-end-in-item
    let source = "- %%\n  a\n  %% > b\n  > c\n";
    let inside =
        |br: &str| format!("\n<blockquote dir=\"auto\">\n<p>b{br}\nc</p>\n</blockquote>\n");
    let expected = [inside(""), inside("<br>")].map(|it| list(&[&it]));
    check_pages(source, &expected[0], &expected[1]);
    check_page("- %%\n  a\n  %%\n  b\n", &list(&["b"]));
    // tables/boundary-grid-then-comment: the table is all that is on the page, so its cells have a direction.
    let table = "|a|\n|-|\n|%%b%%|\n%%\nx\n%%\n";
    let expected = "<table>\n<thead>\n<tr>\n<th dir=\"ltr\">a</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td dir=\"auto\"></td>\n</tr>\n</tbody>\n</table>";
    check_page(table, expected);
}

#[test]
fn line_breaks_beside_comments() {
    // Captured, but not in the corpus yet: comments/boundary-hidden-at-end-of-item-line
    let source = "- a %%b%%\n- c\n  %%d%%\n- e\n";
    let page = |br: &str| {
        let items = ["a ".to_string(), format!("c{br}\n"), "e".to_string()];
        let items: String = items
            .iter()
            .map(|it| format!("<li dir=\"auto\">{it}</li>\n"))
            .collect();
        format!("<ul>\n{items}</ul>")
    };
    check_pages(source, &page(""), &page("<br>"));
    // tables/boundary-grid-right-below-comment
    check_pages("%%x%%\n| a |\n", "¶\n| a |</p>", "¶<br>\n| a |</p>");
    // A guess: the comment is the node after the line break, so the space after it stays.
    check_pages("a\n%%x%% b\n", "¶a\n b</p>", "¶a<br>\n b</p>");
    check_page("a  \n%%x%% b\n", "¶a<br>\n b</p>");
}

#[test]
fn a_comment_is_a_section() {
    // comments/minimal-block, malformed-unclosed-block, boundary-indented-opening
    let sections_of = |source, expected| assert_eq!(sections(source), expected, "{source:?}");
    sections_of("%%\na\n%%\n\nb\n", "comment 0:0-2:2, paragraph 4:0-4:1");
    sections_of("%%\na\n\n# b\n", "comment 0:0-4:0");
    sections_of("  %%\n  a\n  %%\nb\n", "comment 0:0-2:4, paragraph 3:0-3:1");
    // boundary-heading-right-after-the-end, boundary-text-after-closing: the space belongs to what follows.
    sections_of("%%\na\n%% # b\n", "comment 0:0-2:2, heading 2:2-2:6");
    sections_of("%%\na\n%% b\n", "comment 0:0-2:2, paragraph 2:2-2:4");
    // Captured, but not in the corpus yet: comments/boundary-hidden-last-in-note
    sections_of("a\n\n%%\nb\n%%", "paragraph 0:0-0:1, comment 2:0-4:2");
    // One in a text is none.
    sections_of("%%a%%\n", "paragraph 0:0-0:5");
}

#[test]
fn links_and_tags_in_comments_count() {
    // comments/boundary-with-markdown, in-comments/embed--image-in-line
    assert_eq!(
        found("%%**a** [[target]] #tag ^id%% b\n"),
        "[[target]] 0:8-0:18, #tag 0:19-0:23, ^id 0:0-0:31"
    );
    let embed = "Seen %%not ![a](b.png) here%% by all.\n";
    assert_eq!(found(embed), "![a](b.png) 0:11-0:22");
    // across-blocks/comment--never-closed-after-list
    assert_eq!(
        found("- iron\n\n%%\n\n- tin\n\n[[Harbour]] #hidden\n"),
        "[[Harbour]] 6:0-6:11, #hidden 6:12-6:19"
    );
    // Of blocks there is nothing: in-comments/task--numbered-with-blank-lines, footnote--definition-inside
    let source = "%%\n# a\n\n1. [ ] b\n\n[c]: d\n%%\n\n[c]\n";
    with_metadata(source, |it| {
        assert!(it.headings.is_empty() && it.list_items.is_empty());
        assert!(it.reference_links.is_empty() && it.links.is_empty());
    });
    // in-tables/comment--over-two-cells, links/malformed-link-end-in-comment
    assert_eq!(found("[a %%b](c)%% d](e)\n"), "[a %%b](c) 0:0-0:10");
    // What a link shows, without the comment. A guess.
    with_metadata("[a%%b%%c](d)", |it| assert_eq!(it.links[0].shown, "ac"));
}

#[test]
fn ids_beside_comments() {
    // Captured, but not in the corpus yet: comments/boundary-hidden-block-then-block-id
    assert_eq!(found("%%\na\n%%\n\n^id\n"), "^id 0:0-2:2");
    // in-comments/block-id--at-the-end-in-line
    assert_eq!(found("Seen %%not stairs ^stairs here%% by all.\n"), "");
    // comments/boundary-around-id-at-the-end-within, -id-then-line-ending-within, -id-in-one-never-closed
    assert_eq!(found("%%\na ^id%%\n\nb\n"), "^id 0:0-1:7");
    assert_eq!(found("%%\na ^id\n%%\n"), "");
    assert_eq!(found("%%\na ^id\n"), "");
    // boundary-around-id-alone-within-at-start, -id-alone-within-behind-text
    assert_eq!(found("%% ^id%% b\n"), "^id 0:0-0:10");
    assert_eq!(found("c %%^id%%\n"), "^id 0:0-0:9");
    // boundary-around-id-behind: in a paragraph of its own.
    assert_eq!(found("%%\na\n%% ^id\n"), "^id 2:2-2:6");
    // Guesses: in a comment in an item, and with emphasis.
    assert_eq!(found("- %%a ^id%% b\n"), "^id 0:0-0:13");
    assert_eq!(found("*%%a ^id%%* b\n"), "^id 0:0-0:13");
    assert_eq!(found("%%*a ^id*%% b\n"), "^id 0:0-0:13");
}

#[test]
fn a_link_tag_in_a_comment_switches_links_off() {
    // comments/boundary-link-tag-within-then-link, boundary-block-link-tag-within-then-link,
    // boundary-percent-marks-div-on-own-line
    assert_eq!(
        found("a %%<a href=\"x\">%% [b](c) [[d]]"),
        "[[d]] 0:26-0:31"
    );
    assert_eq!(
        found("%%\n<a href=\"x\">\n%%\n\n[b](c) [[d]]\n"),
        "[[d]] 4:7-4:12"
    );
    assert_eq!(found("%%\n<div>\n%%\n\n[a](b)\n"), "[a](b) 4:0-4:6");
}
