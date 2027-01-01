//! Footnotes: which there are, on the page and in the metadata. Names in comments are cases of the parity corpus. The others
//! are there under another name, in `handwritten/footnotes`, unless it says that they are a guess.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::{Metadata, Named, Position, extract};
use notesmith_ofm::{DEEPEST_BLOCK, DEEPEST_INLINE, Kind, NoFiles, parse};

const BUTTON: &str = r#"<button class="copy-code-button"><svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-copy"><rect x="8" y="8" width="14" height="14" rx="2" ry="2"></rect><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"></path></svg></button>"#;

fn page(source: &str) -> String {
    let note = parse(source).unwrap();
    write(&note, "a.md", &Options::default(), &NoFiles).unwrap()
}

/// `(1)` stands for a reference, `(1:a)` with its label if that is another one, `(?a)` for one that leads nowhere, and
/// `|` for the start of the list. In that, `<1>` starts a footnote, and `^1` leads back.
fn short(source: &str) -> String {
    let mut rest = page(source);
    let end = "-0000000000000000";
    let link = r#" target="_blank" rel="noopener nofollow">"#;
    let mut short = String::new();
    while let Some(at) = rest.find(['<', '\n']) {
        short.push_str(&rest[..at]);
        rest.replace_range(..at, "");
        let mut parts = rest.splitn(2, '>');
        let tag = parts.next().unwrap().to_string();
        if tag.starts_with("<sup class=\"footnote-ref\"") {
            let all = rest.split_once("</sup>").unwrap().0.to_string();
            let shown = all.split_once(link).unwrap().1.split_once('<').unwrap().0;
            let label = all.split_once("data-footref=\"");
            let label = label.map_or("", |(_, it)| it.split_once('"').unwrap().0);
            let number = shown.split('-').next().unwrap();
            if all.contains(" href=") {
                let id = format!("fnref-{shown}{end}");
                let expected = format!(
                    "<sup class=\"footnote-ref\" data-footnote-id=\"{id}\" id=\"{id}\"><a class=\"footnote-link\" href=\"#fn-{number}{end}\""
                );
                assert!(all.starts_with(&expected), "{all}");
                if label == number {
                    short.push_str(&format!("({shown})"));
                } else {
                    short.push_str(&format!("({shown}:{label})"));
                }
            } else {
                assert_eq!(shown, label);
                assert!(!all.contains(" id="), "{all}");
                short.push_str(&format!("(?{label})"));
            }
            rest.replace_range(..all.len() + "</sup>".len(), "");
        } else if let Some(after) =
            rest.strip_prefix("\n\n\n<section class=\"footnotes\"><hr><ol>\n")
        {
            short.push('|');
            rest = after.to_string();
        } else if let Some(after) = rest.strip_prefix("</li>\n</ol></section>") {
            rest = after.to_string();
        } else if tag.starts_with("<li data-footnote-id=") {
            let number = tag.split('-').nth(3).unwrap();
            let id = format!("fn-{number}{end}");
            let expected = format!("<li data-footnote-id=\"{id}\" id=\"{id}\" dir=\"auto\"");
            assert_eq!(tag, expected);
            short.push_str(&format!("<{number}>"));
            rest.replace_range(..=tag.len(), "");
        } else if tag.starts_with("<a class=\"footnote-backref footnote-link\"") {
            let number = tag.split("fnref-").nth(1).unwrap();
            let number = number.split_once(&end[..17]).unwrap().0;
            short.push_str(&format!("^{number}"));
            let after = rest.split_once("\u{21a9}\u{fe0e}</a>").unwrap().1;
            rest = after.to_string();
        } else {
            short.push(rest.remove(0));
        }
    }
    (short + &rest).replace(" dir=\"auto\"", "")
}

#[track_caller]
fn check(source: &str, expected: &str) {
    assert_eq!(short(source), expected, "{source:?}");
}

fn at(position: &Position) -> String {
    let (start, end) = (position.start, position.end);
    format!(
        "{}:{}-{}:{}",
        start.line, start.column, end.line, end.column
    )
}

/// Definitions and those in the text, then references, then the last sections.
fn metadata(source: &str) -> String {
    with_metadata(source, |it| {
        let list = |list: &[notesmith_ofm::metadata::Footnote]| {
            let all = list
                .iter()
                .map(|it| format!("{} {}", it.id, at(&it.position)));
            all.collect::<Vec<_>>().join(", ")
        };
        let sections = it.sections.iter().skip_while(|it| it.kind.name() != "text");
        let sections = sections.map(|it| format!("{} {}", it.kind.name(), at(&it.position)));
        let sections = sections.collect::<Vec<_>>().join(", ");
        [list(&it.footnotes), list(&it.footnote_references), sections].join("; ")
    })
}

fn with_metadata<T>(source: &str, look: impl FnOnce(&Metadata) -> T) -> T {
    look(&extract(&parse(source).unwrap(), "a.md", &NoFiles).unwrap())
}

#[test]
fn labels() {
    let is_one = |label: &str| {
        let source = format!("a[^{label}]\n\n[^{label}]: b\n");
        let note = parse(&source).unwrap();
        note.walk().any(|id| note.footnote(id).is_some())
    };
    let long = "b".repeat(1100);
    for label in [
        "1",
        "b[c",
        "*b*",
        "b`c`",
        "b\u{a0}c",
        "b\u{2003}c",
        "&amp;",
        "^b",
        "__proto__",
        "b[[c",
        &long,
    ] {
        assert!(is_one(label), "{label}");
    }
    for label in ["", "b c", "b\tc", "b\nc"] {
        assert!(!is_one(label), "{label}");
    }
    check("a[^]\n\n[^]: b\n", "<p>a[^]</p>\n<p>[^]: b</p>");
    // The label of the first one would end behind the emphasis, and the second is empty.
    check("*[^b*[^]\n", "<p><em>[^b</em>[^]</p>");
    // The first `]` ends one, also behind a backslash.
    check("a[^b\\]c]\n", "<p>a(?b\\)c]</p>");
    check("a[^&amp;]\n", "<p>a(?&amp;amp;)</p>");
    // Lower case, and no more than that.
    check(
        "a[^\u{c4}] b[^SS] c[^\u{df}]\n\n[^\u{e4}]: d\n[^ss]: e\n",
        "<p>a(1:\u{e4}) b(2:ss) c(?\u{df})</p>|<1><p>d^1</p></li>\n<2><p>e^2</p>",
    );
    check(
        "a[^\u{130}]\n\n[^i\u{307}]: b\n",
        "<p>a(1:i\u{307})</p>|<1><p>b^1</p>",
    );
}

/// Nothing is lost if there is no level left for one.
#[test]
fn a_definition_that_is_too_deep_is_text() {
    let is_one = |depth: usize| {
        let source = format!("{}[^1]: b\n", ">".repeat(depth));
        let note = parse(&source).unwrap();
        let has = |kind, text: &str| {
            note.walk()
                .any(|id| note.kind(id) == kind && note.source(id) == text)
        };
        let is_one = has(Kind::FootnoteDefinition, "[^1]: b");
        assert!(is_one != has(Kind::Paragraph, "[^1]: b"), "{depth}");
        is_one
    };
    let found: Vec<_> = (DEEPEST_BLOCK - 3..=DEEPEST_BLOCK).map(is_one).collect();
    assert!(found[0] && !found[3], "{found:?}");
}

#[test]
fn a_reference_that_is_too_deep_is_text() {
    let is_one = |depth: usize| {
        let source = format!("{}[^1]{}\n", "^[".repeat(depth), "]".repeat(depth));
        let note = parse(&source).unwrap();
        note.walk()
            .any(|id| note.kind(id) == Kind::FootnoteReference)
    };
    assert!(is_one(DEEPEST_INLINE));
    assert!(!is_one(DEEPEST_INLINE + 1));
}

#[test]
fn references() {
    check(
        "a[^2] b[^1]\n\n[^1]: c\n[^2]: d\n",
        "<p>a(1:2) b(2:1)</p>|<1><p>d^1</p></li>\n<2><p>c^2</p>",
    );
    check(
        "a[^1] b[^1] c[^1]\n\n[^1]: d\n",
        "<p>a(1) b(1-1) c(1-2)</p>|<1><p>d^1^1-1^1-2</p>",
    );
    check("a[^1]: b\n", "<p>a(?1): b</p>");
    check("\\[^1] a\n\n[^1]: b\n", "<p>[^1] a</p>");
    check("a![^1] b\n\n[^1]: c\n", "<p>a!(1) b</p>|<1><p>c^1</p>");
    // A link counts before one, but a reference of a link does not.
    assert!(!short("a[^1](b)\n\n[^1]: d\n").contains('|'));
    assert!(short("a[^1][b] c\n\n[^1]: d\n\n[b]: e\n").starts_with("<p>a(1)<a "));
    check(
        "a[^1][^2]\n\n[^1]: b\n[^2]: c\n",
        "<p>a(1)(2)</p>|<1><p>b^1</p></li>\n<2><p>c^2</p>",
    );
    // Where the label of a link would be, it is text.
    check("[a][^1]\n\n[^1]: b\n", "<p>[a][^1]</p>");
    assert!(!short("[a][^1]\n\n[^1]: b\n\n[a]: c\n").contains('|'));
    // A guess: without a `[`, it is one.
    check("a][^1]\n\n[^1]: b\n", "<p>a](1)</p>|<1><p>b^1</p>");
    // It is counted in a comment, but not shown. In code and maths there is none.
    check(
        "%%a[^1]%% b[^2]\n\n[^1]: c\n[^2]: d\n",
        "<p> b(2)</p>|<1><p>c^1</p></li>\n<2><p>d^2</p>",
    );
    check("`a[^1]`\n\n[^1]: c\n", "<p><code>a[^1]</code></p>");
    assert!(!short("$a[^1]$\n\n[^1]: c\n").contains('|'));
    // Of two definitions the last counts, whatever it is in.
    check(
        "a[^b]\n\n[^B]: c\n\n[^b]: d\n",
        "<p>a(1:b)</p>|<1><p>d^1</p>",
    );
    check(
        "a[^1]\n\n[^1]: b\n\n> [^1]: c\n",
        "<p>a(1)</p>\n<blockquote>\n</blockquote>|<1><p>c^1</p>",
    );
}

/// A browser ends a link where the one in it starts, and with it the element around that.
#[test]
fn references_in_links() {
    let page = page("[a[^1] b](c)\n\n[^1]: d\n");
    let end = "0000000000000000";
    let expected = format!(
        "a<sup class=\"footnote-ref\" data-footnote-id=\"fnref-1-{end}\" id=\"fnref-1-{end}\"></sup></a><a class=\"footnote-link\" href=\"#fn-1-{end}\" data-footref=\"1\" target=\"_blank\" rel=\"noopener nofollow\">1</a> b</p>"
    );
    assert!(page.contains(&expected), "{page}");
    for (source, shown) in [
        ("[a[^1]](b)\n\n[^1]: c\n", "a"),
        ("[a^[b]](c)\n", "a"),
        ("[*a^[b [d](e)]* c](f)\n", "a c"),
    ] {
        with_metadata(source, |it| assert_eq!(it.links[0].shown, shown));
    }
}

#[test]
fn where_definitions_start() {
    let shown = "<p>a(1)</p>|<1><p>b^1</p>";
    for source in [
        "   [^1]: b",
        "[^1]:b",
        "[^1]:\tb",
        "[^1]:    b",
        "[^1]:\n    b",
        "[^1]:\n\n    b",
        "[^1]:\n\tb",
        "[^1]: \nb",
    ] {
        check(&format!("a[^1]\n\n{source}\n"), shown);
    }
    check("a[^1]\n\n[^1]:     b\n", "<p>a(1)</p>|<1><p> b^1</p>");
    check("a[^1]\n\n[^1]:\nb\n", "<p>a(1)</p>\n<p>b</p>|<1>^1");
    // White space that is further in than the text belongs to it, and is not blank.
    check(
        "a[^1]\n\n[^1]: b\n    \nc\n",
        "<p>a(1)</p>\n<p>c</p>|<1><p>b^1</p>",
    );
    check(
        "a[^1]\n\n[^1]: b\n     \nc\n",
        "<p>a(1)</p>|<1><p>b</p><p>c^1</p>",
    );
    check("a[^1]\n\n[^1] : b\n", "<p>a(?1)</p>\n<p>(?1) : b</p>");
    assert!(short("a[^1]\n\n    [^1]: b\n").starts_with("<p>a(?1)</p>\n<pre>"));
    // Not in a paragraph.
    check("a[^1]\n[^1]: b\n", "<p>a(?1)<br>\n(?1): b</p>");
    check(
        "- a[^1]\n[^1]: b\n",
        "<ul>\n<li>a(?1)<br>\n(?1): b</li>\n</ul>",
    );
    // But right below other blocks.
    assert!(short("# a[^1]\n[^1]: b\n").ends_with("a(1)</h1>|<1><p>b^1</p>"));
    assert!(short("| a[^1] |\n| - |\n[^1]: b\n").ends_with("</table>|<1><p>b^1</p>"));
    // A heading takes it: `[^1]: b` with a line of `=` below.
    assert!(short("a[^1]\n\n[^1]: b\n===\nc\n").contains(">(?1): b</h1>"));
}

#[test]
fn what_goes_on_with_a_definition() {
    // Right below: whatever could not end a paragraph.
    let shown = |inside: &str, after: &str| format!("<p>a(1)</p>{after}|<1>{inside}");
    let check = |lines: &str, expected: &str| check(&format!("a[^1]\n\n[^1]: {lines}\n"), expected);
    for line in ["c", "   c", "    c", "        c"] {
        check(&format!("b\n{line}"), &shown("<p>b<br>\nc^1</p>", ""));
    }
    check("b\n2. c", &shown("<p>b<br>\n2. c^1</p>", ""));
    check("b\n%%\nc\n%%", &shown("<p>b</p>^1", ""));
    check("- b\nc", &shown("<ul>\n<li>b<br>\nc</li>\n</ul>^1", ""));
    check(
        "# b\nc",
        &shown("<h1 data-heading=\"b\">b</h1><p>c^1</p>", ""),
    );
    check("***\nc", &shown("<hr><p>c^1</p>", ""));
    check("b\n    ===", &shown("<h1 data-heading=\"b\">b</h1>^1", ""));
    // What ends it.
    let below = |after: &str| shown("<p>b^1</p>", &format!("\n{after}"));
    check("b\n- c", &below("<ul>\n<li>c</li>\n</ul>"));
    check("b\n1. c", &below("<ol>\n<li>c</li>\n</ol>"));
    check("b\n> c", &below("<blockquote>\n<p>c</p>\n</blockquote>"));
    check("b\n# c", &below("<h1 data-heading=\"c\">c</h1>"));
    check(
        "b\nc\n---\nd",
        &below("<h2 data-heading=\"c\">c</h2>\n<p>d</p>"),
    );
    check("b\n***\nc", &below("<hr>\n<p>c</p>"));
    check(
        "b\n$$\nc\n$$",
        &below("<div class=\"math math-block is-loaded\">c</div>"),
    );
    check("b\n[c]: d\n\nc", &below("<p>c</p>"));
    for block in ["```\nc\n```", "| c |\n| - |", "<div>c</div>"] {
        let short = short(&format!("a[^1]\n\n[^1]: b\n{block}\n"));
        assert!(short.ends_with("|<1><p>b^1</p>"), "{short}");
    }
    // Behind blank lines, a line has to be further in.
    check(
        "b\n   c\n\n   d",
        &shown("<p>b<br>\nc^1</p>", "\n<p>   d</p>"),
    );
    check(
        "b\n\n\n\n    c\n\n\n    d",
        &shown("<p>b</p><p>c</p><p>d^1</p>", ""),
    );
    check("b\n\n  \tc", &shown("<p>b</p><p>c^1</p>", ""));
    check("b\n\n     c", &shown("<p>b</p><p> c^1</p>", ""));
    check("b\n\n    c\nd", &shown("<p>b</p><p>c<br>\nd^1</p>", ""));
    check("%%\nb\n\nc %% d", &shown("^1", "\n<p>c %% d</p>"));
    let open = |code: &str| shown("<pre><code>b\n\n</code>", code);
    let button = |source: &str| short(source).replace(BUTTON, "");
    assert_eq!(
        button("a[^1]\n\n[^1]: ```\nb\n\nc\n"),
        open("\n<p>c</p>").replace("</code>", "</code></pre>^1")
    );
    assert_eq!(
        button("a[^1]\n\n[^1]: ```\n    b\n    ```\n"),
        open("").replace("\n\n</code>", "\n</code></pre>^1")
    );
    // Other code has its one line ending, and so has an open fence without any text. Guesses.
    let code = |source: &str| button(&format!("a[^1]\n\n[^1]: {source}\n"));
    assert!(code("b\n\n        c").ends_with("<p>b</p><pre><code>c\n</code></pre>^1"));
    assert!(code("~~~js").ends_with("is-loaded\"></code></pre>^1"));
    // Fences that are not further in end it, and start code of their own.
    check(
        "$$\nb\n$$\nc",
        &shown(
            "<div class=\"math math-block is-loaded\">b</div>^1",
            "\n<div class=\"math math-block is-loaded\">c</div>",
        ),
    );
    check(
        "$$\n    b\n    $$\nc",
        &shown(
            "<div class=\"math math-block is-loaded\">b</div><p>c^1</p>",
            "",
        ),
    );
}

#[test]
fn definitions_in_other_blocks() {
    check(
        "a[^1] b[^2]\n\n[^1]: c\n\n    [^2]: d\n",
        "<p>a(1) b(2)</p>|<1><p>c</p>^1</li>\n<2><p>d^2</p>",
    );
    check(
        "a[^1]\n\n- [^1]: b\n  c\n\n  d\n",
        "<p>a(1)</p>\n<ul>\n<li>\n<p>d</p>\n</li>\n</ul>|<1><p>b<br>\nc^1</p>",
    );
    check(
        "a[^1]\n\n> [^1]: b\n>\n>     c\n",
        "<p>a(1)</p>\n<blockquote>\n</blockquote>|<1><p>b</p><p>c^1</p>",
    );
    check(
        "a[^1]\n\n[^1]: b[^2]\n[^2]: c[^3]\n[^3]: d[^1]\n",
        "<p>a(1)</p>|<1><p>b(2)^1^1-1</p></li>\n<2><p>c(3)^2</p></li>\n<3><p>d(1-1)^3</p>",
    );
    // One that nothing leads to is not shown, but what it refers to is.
    check("a\n\n[^1]: b[^2]\n\n[^2]: c\n", "<p>a</p>|<1><p>c^1</p>");
    check("a\n\n[^1]: b[^1]\n", "<p>a</p>|<1><p>b(1)^1</p>");
    check("a\n\n[^1]: b\n", "<p>a</p>");
}

#[test]
fn footnotes_in_the_text() {
    let one = |inside: &str, after: &str| format!("<p>a(1:[inline0){after}</p>|<1>{inside}^1");
    for (source, inside, after) in [
        ("a^[b `]` c] d", "b <code>]</code> c", " d"),
        ("a^[b ``]`` c] d", "b <code>]</code> c", " d"),
        (
            "a^[b ``c]`` `d]` ``e]`` `f]` g] h",
            "b <code>c]</code> <code>d]</code> <code>e]</code> <code>f]</code> g",
            " h",
        ),
        ("a^[b \\] c] d", "b ] c", " d"),
        ("a^[b \\[ c] d", "b [ c", " d"),
        ("a^[b [c](d]e) f] g", "b [c](d", "e) f] g"),
        ("a^[b [[c]d]] e] f", "b [[c]d]", " e] f"),
        ("a^[*b] c*", "*b", " c*"),
        ("a^[b $]$ c] d", "b $", "$ c] d"),
        ("a^[b %%]%% c] d", "b %%", "%% c] d"),
        ("a^[b](c) d", "b", "(c) d"),
        ("a^[ b ] c", " b ", " c"),
        ("a^[b\nc] d", "b<br>\nc", " d"),
        ("a^[==b== c]", "<mark data-highlight=\"\">b</mark> c", ""),
    ] {
        check(&format!("{source}\n"), &one(inside, after));
    }
    check("a^^[b]\n", "<p>a^(1:[inline0)</p>|<1>b^1");
    for text in ["a^[b [c] d", "a\\^[b] c", "a^[b `c] d", "a ^b] c"] {
        check(
            &format!("{text}\n"),
            &format!("<p>{}</p>", text.replace('\\', "")),
        );
    }
    // The line break before it on the page is none of its own.
    assert!(short("a^[ b]\n    ").contains("<1> b^1"));
    check("*a^[b* c] d\n", "<p><em>a^[b</em> c] d</p>");
    check("a^[b\n\nc]\n", "<p>a^[b</p>\n<p>c]</p>");
    check("a^[b\n- c] d\n", "<p>a^[b</p>\n<ul>\n<li>c] d</li>\n</ul>");
    check("a^[]b\n", "<p>a(1:)b</p>|<1>^1");
    // The name has the number, less one.
    check(
        "a^[b] c[^1] d^[e]\n\n[^1]: f\n",
        "<p>a(1:[inline0) c(2:1) d(3:[inline2)</p>|<1>b^1</li>\n<2><p>f^2</p></li>\n<3>e^3",
    );
    check("a[^9] b^[c]\n", "<p>a(?9) b(1:[inline0)</p>|<1>c^1");
    check(
        "a[^1] b^[c]\n\n[^1]: d^[e]\n",
        "<p>a(1) b(2:[inline1)</p>|<1><p>d(3:[inline2)^1</p></li>\n<2>c^2</li>\n<3>e^3",
    );
    // A table is not alone then: footnotes/boundary-note-reference-in-cell
    let table = "<table>\n<thead>\n<tr>\n<th>a(1)</th>\n</tr>\n</thead>\n</table>";
    check(
        "| a[^1] |\n| - |\n\n[^1]: b\n",
        &format!("{table}|<1><p>b^1</p>"),
    );
    // Each block has its own count of how often its brackets are read again.
    let blocks: String = (0..10).map(|at| format!("a^[note{at}]\n\n")).collect();
    assert_eq!(page(&blocks).matches("<li").count(), 10);
    assert!(short("| a^[b\\|c] |\n| - |\n").ends_with("|<1>b|c^1"));
}

/// The second footnote is behind a backtick that a tag took for itself, so the brackets are read again for it. After a
/// good many times, that ends.
#[test]
fn backticks_that_are_no_code() {
    let count = |times: usize| {
        let source = "<a b='`'>^[c]</a>".repeat(times);
        let note = parse(&source).unwrap();
        note.walk()
            .filter(|id| note.kind(*id) == Kind::InlineFootnote)
            .count()
    };
    assert_eq!([1, 2, 8].map(count), [1, 2, 8]);
    // 8 times for the next one, and then for every other one.
    assert_eq!(count(1000), 8 + (1000 - 8) / 2);
}

/// In a second list, which has other elements.
#[test]
fn footnotes_in_footnotes_in_the_text() {
    let inner = "<sup id=\"fnref-1\"><a href=\"#fn-1\" class=\"footnote-ref\" target=\"_blank\" rel=\"noopener nofollow\">1</a></sup>";
    let list = |text: &str| {
        format!(
            "\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">{text}<a href=\"#fnref-1\" class=\"footnote-backref\" target=\"_blank\" rel=\"noopener nofollow\">\u{21a9}</a></li>\n</ol>\n</div>"
        )
    };
    check(
        "a^[b[^1]] c\n\n[^1]: d\n",
        &format!("<p>a(1:[inline0) c</p>|<1>b{inner}^1{}", list("d")),
    );
    check(
        "a^[b^[c] d] e\n",
        &format!("<p>a(1:[inline0) e</p>|<1>b{inner} d^1{}", list("c")),
    );
    // More than one block has its elements, and the last paragraph has the links. A guess.
    let blocks = |text: &str| list(text).replace("</a></li>", "</a></p>\n</li>");
    check(
        "a^[b[^1]]\n\n[^1]: c\n\n    d\n",
        &format!(
            "<p>a(1:[inline0)</p>|<1>b{inner}^1{}",
            blocks("\n<p>c</p>\n<p>d")
        ),
    );
    // By a trial capture. The link of the second list has a paragraph.
    let items = "<ul>\n<li>d</li>\n</ul>";
    check(
        "a[^1] b^[c[^1]]\n\n[^1]: - d\n",
        &format!(
            "<p>a(1) b(2:[inline1)</p>|<1>{items}^1</li>\n<2>c{inner}^2{}",
            blocks(&format!("\n{items}\n^1\n<p>"))
        ),
    );
    // Guesses: without links of the first list, and with nothing in it.
    check(
        "b^[c[^1]]\n\n[^1]: - d\n",
        &format!(
            "<p>b(1:[inline0)</p>|<1>c{inner}^1{}",
            blocks(&format!("\n{items}\n<p>"))
        ),
    );
    check(
        "b^[c[^1]]\n\n[^1]: [d]: e\n",
        &format!("<p>b(1:[inline0)</p>|<1>c{inner}^1{}", blocks("\n<p>")),
    );
    let source = "b^[c[^1]]\n\n[^1]: - d\n\n    [x]: y\n\n    e\n";
    check(
        source,
        &format!(
            "<p>b(1:[inline0)</p>|<1>c{inner}^1{}",
            blocks(&format!("\n{items}\n<p>e"))
        ),
    );
    // large-inputs/boundary-nested-inline-footnotes-300: only the first list adds to the second.
    let second = inner.replace("-1\"", "-2\"").replace(">1<", ">2<");
    check(
        "a^[^[^[b]]]\n",
        &format!("<p>a(1:[inline0)</p>|<1>{inner}^1{}", list(&second)),
    );
    assert_eq!(
        metadata("a^[b[^1]] c\n\n[^1]: d\n"),
        "[inline0 0:3-0:8, 1 2:0-2:7; ; text 3:0-3:0, element 3:0-3:0"
    );
    assert_eq!(
        metadata("a^[b^[c] d] e\n"),
        "[inline0 0:3-0:10; ; text 1:0-1:0, element 1:0-1:0"
    );
    // In both lists. By a single capture, it leads back to both references in the second one.
    let source = "a^[b[^1]] c[^1]\n\n[^1]: d\n";
    let expected = "<p>a(1:[inline0) c(2:1)</p>|<1>b{}^1</li>\n<2><p>d^2</p>{}";
    let expected = expected
        .replacen("{}", inner, 1)
        .replacen("{}", &list("d^2"), 1);
    check(source, &expected);
    // One that leads nowhere is the same, but not in the second list.
    let nowhere = inner.replace("-1\"", "-9\"").replace(">1<", ">9<");
    check(
        "a^[b[^9]]\n",
        &format!("<p>a(1:[inline0)</p>|<1>b{nowhere}^1"),
    );
}

#[test]
fn footnotes_in_the_metadata() {
    let below = |line| format!("; text {line}:0-{line}:0, element {line}:0-{line}:0");
    for (source, expected, line) in [
        ("a[^B]\n\n   [^b]: c\n", "b 2:0-2:10; b 0:1-0:5", 3),
        ("a[^1]\n\n[^1]:\n    b\n", "1 2:0-3:5; 1 0:1-0:5", 4),
        (
            "a[^1] b[^2]\n\n[^1]: c\n\n    [^2]: d\n",
            "1 2:0-4:11, 2 4:4-4:11; 1 0:1-0:5, 2 0:7-0:11",
            5,
        ),
        (
            "a[^1] b^[c]\n\n[^1]: d^[e]\n",
            "[inline1 0:9-0:10, 1 2:0-2:11, [inline2 2:9-2:10; 1 0:1-0:5",
            3,
        ),
        (
            "%%a[^1]%% b^[c]\n\n[^1]: d\n",
            "[inline1 0:13-0:14, 1 2:0-2:7; 1 0:3-0:7",
            3,
        ),
        ("a^[] b^[c]\n", "[inline1 0:8-0:9;  0:1-0:4", 1),
        ("a[^1]\n\n[^1]: b\n\n\n", "1 2:0-2:7; 1 0:1-0:5", 3),
        ("a[^1]\n\n[^1]: b", "1 2:0-2:7; 1 0:1-0:5", 3),
    ] {
        assert_eq!(
            metadata(source),
            expected.to_string() + &below(line),
            "{source:?}"
        );
    }
    // The id below is no section, but counts.
    // footnotes/boundary-note-definition-then-block-id-alone: the offset is that behind the id, and the line is below it.
    with_metadata("a[^1]\n\n[^1]: b\n\n^c\n", |it| {
        let last = it.sections.last().unwrap().position;
        assert_eq!((last.start.byte, last.start.line), (18, 5));
    });
    let below = "; text 5:0-5:0, element 5:0-5:0";
    let source = "a[^1]\n\n[^1]: b\n\n^c\n";
    assert_eq!(metadata(source), format!("1 2:0-2:7; 1 0:1-0:5{below}"));
    assert_eq!(metadata("a[^9]\n\n[^1]: b\n"), "1 2:0-2:7; 9 0:1-0:5; ");
    // What is in one counts, but no heading does.
    with_metadata(
        "a[^1]\n\n[^1]: # b\n\n    [[c]] #d ^[ #e [[f]] ]\n\n    - g\n",
        |it| {
            assert_eq!(
                (it.links.len(), it.tags.len(), it.headings.len()),
                (2, 2, 0)
            );
            assert_eq!(it.list_items[0].parent, -6);
        },
    );
}

#[test]
fn ids_in_footnotes() {
    let ids = |source| {
        with_metadata(source, |it| {
            let name = |block| match block {
                Named::Section(at) => it.sections[at].kind.name(),
                Named::Item(_) => "item",
            };
            let all = it.block_ids.iter();
            let all = all.map(|it| format!("{} {} {}", it.id, name(it.block), at(&it.position)));
            all.collect::<Vec<_>>().join(", ")
        })
    };
    assert_eq!(
        ids("a[^1]\n\n[^1]: b ^c\n"),
        "c footnoteDefinition 2:0-2:10, c element 3:0-3:0"
    );
    assert_eq!(
        ids("a[^1]\n\n[^1]: b\n\n^c\n"),
        "c footnoteDefinition 2:0-2:7"
    );
    assert_eq!(
        ids("a[^1]\n\n[^1]: b\n\n    ^c\n"),
        "c footnoteDefinition 2:0-4:6, c element 5:0-5:0"
    );
    // Of two in one, the last. Guesses, and the next one is too.
    assert_eq!(
        ids("a[^1]\n\n[^1]: b ^c\n\n    d ^e\n"),
        "e footnoteDefinition 2:0-4:8, e element 5:0-5:0"
    );
    assert_eq!(ids("a[^1]\n\n[^1]: b^[c ^d]\n"), "d element 3:0-3:0");
    assert_eq!(ids("a\n\n[^1]: b ^c\n"), "c footnoteDefinition 2:0-2:10");
    assert_eq!(
        ids("a[^1] b[^2]\n\n[^1]: c ^d\n[^2]: e ^f\n"),
        "d footnoteDefinition 2:0-2:10, f footnoteDefinition 3:0-3:10, f element 4:0-4:0"
    );
    assert_eq!(
        ids("a^[b ^c] d ^e\n"),
        "e paragraph 0:0-0:13, c element 1:0-1:0"
    );
    assert_eq!(ids("- a^[b ^c]\n"), "c element 1:0-1:0");
    // As at the start of other inlines, by `block-ids/boundary-caret-in-strong`. A guess.
    assert_eq!(ids("a^[^b]\n"), "b element 1:0-1:0");
}

/// The second list has inlines without a paragraph. Each still sees what is before it. By `entities/boundary-space-after-hard-break`
/// and `footnotes/boundary-inline-across-lines`, which have the two parts of it.
#[test]
fn a_line_break_in_an_inline_footnote_takes_the_space_behind_it() {
    for (text, expected) in [
        ("b  \n&nbsp;c", "b<br>\nc<"),
        ("b  \n`  c  `", "b<br>\n<code>c </code><"),
        ("b\n&nbsp;c", "b<br>\nc<"),
    ] {
        let of_text = page(text);
        let of_note = page(&format!("a^[{text}]"));
        let of_definition = page(&format!(
            "a^[d[^1]]\n\n[^1]: {}",
            text.replace('\n', "\n    ")
        ));
        for page in [of_text, of_note, of_definition] {
            assert!(page.contains(expected), "{text:?} {page}");
        }
    }
    // But not over the end of a footnote.
    assert!(page("a^[b  \n] c^[&nbsp;d]").contains(">&nbsp;d<"));
}
