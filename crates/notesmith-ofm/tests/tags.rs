//! Tags, on the page and in the metadata.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{NoFiles, parse};

fn page(source: &str) -> String {
    let options = Options {
        strict_line_breaks: true,
        ..Options::default()
    };
    write(&parse(source).unwrap(), "a.md", &options, &NoFiles).unwrap()
}

/// The page of a paragraph, where `{#a}` stands for a tag.
fn check_paragraph(source: &str, expected: &str) {
    let mut inside = String::new();
    for part in expected.split_inclusive('}') {
        let Some((before, tag)) = part.strip_suffix('}').and_then(|it| it.split_once('{')) else {
            inside.push_str(part);
            continue;
        };
        inside.push_str(&format!(
            r#"{before}<a class="tag" href="{tag}" target="_blank" rel="noopener nofollow">{tag}</a>"#
        ));
    }
    let expected = format!(r#"<p dir="auto">{inside}</p>"#);
    assert_eq!(page(source), expected, "{source:?}");
}

/// What the metadata has, with the start and the end of each in the line, in UTF-16.
fn tags(source: &str) -> Vec<(&str, [u32; 3])> {
    let note = parse(source).unwrap();
    let tags = extract(&note, "a.md", &NoFiles).unwrap().tags;
    let place =
        |it: &notesmith_ofm::metadata::Position| [it.start.line, it.start.column, it.end.column];
    tags.iter()
        .map(|it| (it.tag, place(&it.position)))
        .collect()
}

#[test]
fn a_tag_goes_up_to_the_first_character_that_ends_it() {
    // tags/minimal-nested, boundary-slashes, boundary-dash-and-underscore, boundary-digits-nested
    check_paragraph("#one/two/three", "{#one/two/three}");
    check_paragraph("#a/ #/a #a//b", "{#a/} {#/a} {#a//b}");
    check_paragraph("#a-b_c #-a #_a #a- #a_", "{#a-b_c} {#-a} {#_a} {#a-} {#a_}");
    check_paragraph("#12/34 and #12/a", "{#12/34} and {#12/a}");
    // tags/boundary-before-punctuation, malformed-forbidden-characters
    check_paragraph("#one. #five: #seven)", "{#one}. {#five}: {#seven})");
    check_paragraph("#a+b #a@b #a'b", "{#a}+b {#a}@b {#a}'b");
    // tags/unicode-emoji-tags, unicode-punctuation, beside-text/tag--wide-marks
    check_paragraph(
        "#🚀 and #done✅ and #👩\u{200d}💻/home here",
        "{#🚀} and {#done✅} and {#👩}\u{200d}💻/home here",
    );
    check_paragraph(
        "#a’b #a… #「引用」 #a、b",
        "{#a}’b {#a}… {#「引用」} {#a、b}",
    );
    // Captured, but not in the corpus yet: boundary-sign-two-em-dash-section-ideographic-space
    check_paragraph("#a⸺b #a§b #a\u{3000}b", "{#a}⸺b {#a§b} {#a}\u{3000}b");
}

#[test]
fn a_number_is_no_tag() {
    // tags/boundary-numeric-and-not, unicode-other-digits
    check_paragraph(
        "#123 and #2024, but #123a and #1_0",
        "#123 and #2024, but {#123a} and {#1_0}",
    );
    check_paragraph("#١٢٣ #Ⅷ #½", "{#١٢٣} {#Ⅷ} {#½}");
    // Captured, but not in the corpus yet.
    check_paragraph(
        "Red is #ff0000, white is #fff and black is #000.",
        "Red is {#ff0000}, white is {#fff} and black is #000.",
    );
}

#[test]
fn a_tag_starts_after_white_space_or_where_a_text_starts() {
    // tags/boundary-after-letter, boundary-after-punctuation, unicode-after-cjk
    check_paragraph("a#tag", "a#tag");
    check_paragraph(
        "(#one) -#three ,#four /#five",
        "(#one) -#three ,#four /#five",
    );
    check_paragraph("文字#tag 。#tag", "文字#tag 。#tag");
    // No capture.
    check_paragraph("a\t#b", "a\t{#b}");
    // tags/boundary-adjacent, boundary-emphasised, in-emphasis/tag--plain-underscores
    check_paragraph("#one#two", "{#one}{#two}");
    check_paragraph("*#one* **#two**", "<em>{#one}</em> <strong>{#two}</strong>");
    check_paragraph(
        "It is __#visit time__ now.",
        "It is <strong>{#visit} time</strong> now.",
    );
    // in-tasks/tag--first has this in an item. `[x]` is a reference that leads nowhere.
    check_paragraph("[x]#urgent no space", "[x]{#urgent} no space");
    // Captured, but not in the corpus yet.
    check_paragraph("[#tag]", "[{#tag}]");
    check_paragraph("a/#tag", "a/#tag");
    check_paragraph("Topics:#one 🎉#two", "Topics:#one 🎉#two");
    check_paragraph("#one\n#two\n#three", "{#one}\n{#two}\n{#three}");
}

#[test]
fn an_escape_or_an_entity_makes_no_tag() {
    // tags/boundary-escaped, malformed-html-entity
    check_paragraph(r"\#tag", "#tag");
    check_paragraph("&#35;one &num;two", "#one #two");
    // An entity is text, as in remark-parse 8, also if it stands for a space.
    check_paragraph("a&#32;#b", "a #b");
}

#[test]
fn what_starts_before_a_tag_goes_first() {
    // tags/boundary-in-code-span, boundary-in-url, autolinks/boundary-followed-by-tag
    check_paragraph("`#hidden` #shown", "<code>#hidden</code> {#shown}");
    assert_eq!(tags("https://example.com/#tag\n"), []);
    assert_eq!(
        tags("https://example.com#tag https://example.com #tag\n"),
        [("#tag", [0, 44, 48])]
    );
    // tags/boundary-at-line-start-like-heading, in-headings/tag--right-after-hashes
    assert_eq!(tags("#tag text\n\n# heading #tag\n").len(), 2);
    let expected = [("#tower", [0, 3, 9]), ("#top", [2, 8, 12])];
    assert_eq!(tags("## #tower\n\n##tower #top\n"), expected);
}

#[test]
fn maths_and_code_in_a_task_have_no_tags() {
    // math/boundary-tag-inside, boundary-block-tag-inside, in-tasks/code-block--tildes-at-once
    assert_eq!(tags("$a #tag b$\n"), []);
    assert_eq!(tags("$$\n#tag\n$$\n"), []);
    assert_eq!(tags("- [ ] ~~~\n  #no-tag\n  ~~~\n"), []);
    // Captured, but not in the corpus yet: in a paragraph that is boundary-sign-box-and-fence-in-paragraph
    assert_eq!(tags("[ ] ```\n#a\n").len(), 1);
    assert_eq!(tags("- b\n\n  > [ ] ```\n  > #a\n").len(), 1);
    // Captured, but not in the corpus yet: where maths ends.
    assert_eq!(tags("$a\\$ #b\n#c$ #d").len(), 1);
    assert_eq!(tags("From $5 #a to $10, or US$3 and 4$ each. #b").len(), 1);
    // Nothing starts in it.
    assert_eq!(tags("$a $$1 b$ #c $$").len(), 1);
    // And a price alone is none.
    assert_eq!(tags("It costs $5 #a, not $ 6 #b or $$7 #c.").len(), 3);
}

#[test]
fn a_tag_ends_a_link_around_it() {
    // in-link-text/tag--wikilink-and-target
    check_paragraph(
        "[[Harbour#visit|#visit]] and [#visit](#visit)",
        r##"<a class="internal-link" href="Harbour#visit" data-href="Harbour#visit" aria-label="Harbour &gt; visit" data-tooltip-position="top" target="_blank" rel="noopener nofollow">#visit</a> and <a href="#visit" data-href="#visit" class="internal-link" target="_blank" rel="noopener nofollow"></a>{#visit}"##,
    );
    let source = "[[Harbour#visit|#visit]] and [#visit](#visit)";
    assert_eq!(tags(source), [("#visit", [0, 30, 36])]);
    let note = parse(source).unwrap();
    let links = extract(&note, "a.md", &NoFiles).unwrap().links;
    assert!(links.iter().all(|it| it.shown == "#visit"));
}

#[test]
fn the_metadata_has_all_tags_of_texts() {
    // tags/boundary-mixed-case, properties/minimal-tags-list, byte-order-mark/boundary-tag-first
    assert_eq!(tags("#Tag #tag #TAG\n").len(), 3);
    assert_eq!(tags("---\ntags:\n  - one\n---\n"), []);
    assert_eq!(tags("\u{feff}#tag\n"), [("#tag", [0, 0, 4])]);
    // tables/unicode-grid-link-and-tag-behind-emoji
    let source = "| é🎉 | b |\n| --- | --- |\n| 🎉 [[c]] | é #d |\n";
    assert_eq!(tags(source), [("#d", [2, 15, 17])]);
    // Captured, but not in the corpus yet: a cell that the page does not show.
    let source = "| a | b |\n| --- | --- |\n| c | d | [[target]] #e [f](g) |\n";
    assert_eq!(tags(source), [("#e", [2, 21, 23])]);
}
