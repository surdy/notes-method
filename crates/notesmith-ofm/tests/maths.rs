//! Maths, on the page and in the metadata. Which there is is in `blocks.rs`. Names in comments are cases of the parity
//! corpus. What Obsidian draws is compared there by its LaTeX.

use notesmith_ofm::html::{Options, write};
use notesmith_ofm::metadata::{Metadata, extract};
use notesmith_ofm::{NoFiles, parse};

/// An `¶` stands for a paragraph right below the note, an `∑` for the start of maths in a line.
#[track_caller]
fn check_pages(source: &str, strict: &str, not_strict: &str) {
    for (strict_line_breaks, expected) in [(true, strict), (false, not_strict)] {
        let options = Options {
            strict_line_breaks,
            ..Options::default()
        };
        let page = write(&parse(source).unwrap(), "a.md", &options, &NoFiles).unwrap();
        let expected = expected
            .replace('¶', "<p dir=\"auto\">")
            .replace("∑∑", "<span class=\"math math-block is-loaded\">")
            .replace('∑', "<span class=\"math math-inline is-loaded\">")
            .replace('∫', "<div class=\"math math-block is-loaded\">");
        assert_eq!(page, expected, "{source:?}");
    }
}

#[track_caller]
fn check_page(source: &str, expected: &str) {
    check_pages(source, expected, expected);
}

fn with_metadata(source: &str, look: impl FnOnce(&Metadata)) {
    look(&extract(&parse(source).unwrap(), "a.md", &NoFiles).unwrap());
}

/// What Obsidian calls each section, and its lines and columns.
fn sections(source: &str) -> String {
    let mut all = String::new();
    with_metadata(source, |it| {
        let texts = it.sections.iter().map(|it| {
            let (start, end) = (&it.position.start, &it.position.end);
            let [from, to] = [start, end].map(|it| format!("{}:{}", it.line, it.column));
            format!("{} {from}-{to}", it.kind.name())
        });
        all = texts.collect::<Vec<_>>().join(", ");
    });
    all
}

#[test]
fn maths_on_the_page() {
    // math/minimal-in-sentence, boundary-block-in-line, minimal-block
    check_page("Let $x$ be.\n", "¶Let ∑x</span> be.</p>");
    check_page("a $$x$$ b\n", "¶a ∑∑x</span> b</p>");
    check_page("$$\nx^2\n$$\n", "∫x^2</div>");
    // math/boundary-text-around-block, malformed-empty-block
    check_page("a\n$$\nx\n$$\nb\n", "¶a</p>\n∫x</div>\n¶b</p>");
    check_page("$$\n$$\n", "∫</div>");
    // math/boundary-in-list: it does not make a paragraph of the text before it.
    let list = "<ul>\n<li dir=\"auto\">a\n∫x\ny</div>\n</li>\n</ul>";
    check_page("- a\n  $$\n  x\n  y\n  $$\n", list);
    // All of it is text, and line endings are none that break a line: math/boundary-html-inside, line-endings/boundary-crlf-math
    let escaped = "∑&lt;b&gt;c&lt;/b&gt; &amp;amp; \"</span>";
    check_page("$<b>c</b> &amp; \"$\n", &format!("¶{escaped}</p>"));
    check_page("$$\r\n<b>\r\n&\r\n$$\r\n", "∫&lt;b&gt;\n&amp;</div>");
    check_page("a $x\n  y$ b\n", "¶a ∑x\n  y</span> b</p>");
    check_page("a $x  \ny$ b\n", "¶a ∑x  \ny</span> b</p>");
    // Captured, but not in the corpus yet: it is as if Obsidian wrote U+00A0 out twice.
    check_page("a $x\u{a0}y$ b\n", "¶a ∑x&amp;nbsp;y</span> b</p>");
    check_page("a $$x\u{a0}y$$ b\n", "¶a ∑∑x&amp;nbsp;y</span> b</p>");
    check_page("$$\n\u{a0}x\n$$\n", "∫&amp;nbsp;x</div>");
    // The white space after a line break goes from the next node, which it is. A guess.
    check_pages(
        "a\n$x$ b\n",
        "¶a\n∑x</span> b</p>",
        "¶a<br>\n∑x</span> b</p>",
    );
    check_page("a  \n $x$ b\n", "¶a<br>\n∑x</span> b</p>");
    // After maths, text is as elsewhere. By the rules of text.
    check_pages(
        "$x$ a\nb\n",
        "¶∑x</span> a\nb</p>",
        "¶∑x</span> a<br>\nb</p>",
    );
    check_page("$x$ a\u{a0}b\n", "¶∑x</span> a&nbsp;b</p>");
    // Without a line ending of its own block it is text. Blank lines at the end of an item are not part of that.
    check_page(
        "- $$\n\n\n\n\n\n\n\n",
        "<ul>\n<li dir=\"auto\">$$</li>\n</ul>",
    );
    // Guesses: so it is elsewhere, and in the middle of a paragraph.
    check_page("$$ a", "¶$$ a</p>");
    check_page(
        "> $$ a\n",
        "<blockquote dir=\"auto\">\n<p>$$ a</p>\n</blockquote>",
    );
    // Nor does it end a quote then, by a trial capture. With a line below it does.
    let list = |text: &str| {
        format!("<ul>\n<li dir=\"auto\">\n<blockquote dir=\"auto\">\n<p>{text}</li>\n</ul>")
    };
    check_pages(
        "- > a\n  $$ b\n",
        &list("a\n$$ b</p>\n</blockquote>\n"),
        &list("a<br>\n$$ b</p>\n</blockquote>\n"),
    );
    let quote = "<blockquote dir=\"auto\">\n<p>a</p>\n</blockquote>\n∫b</div>";
    check_page("> a\n$$ b\n", quote);
    check_page(
        "- > a\n  $$ b\n  c\n",
        &list("a</p>\n</blockquote>\n∫b\nc</div>\n"),
    );
    check_pages("a\n$$ b", "¶a\n$$ b</p>", "¶a<br>\n$$ b</p>");
    // The line ending behind `$$…$$` goes, by obsidian-sandbox/Benches/Bicycle stand.
    check_pages(
        "a\n$$x$$\nb\n",
        "¶a\n∑∑x</span>b</p>",
        "¶a<br>\n∑∑x</span>b</p>",
    );
    // Guesses: also in the middle of a line, but only that ending, and not behind a space.
    check_page("a $$x$$\n$$y$$\n", "¶a ∑∑x</span>∑∑y</span></p>");
    check_pages(
        "$$x$$ \nb\n",
        "¶∑∑x</span>\nb</p>",
        "¶∑∑x</span><br>\nb</p>",
    );
    check_pages(
        "*$$x$$*\nb\n",
        "¶<em>∑∑x</span></em>\nb</p>",
        "¶<em>∑∑x</span></em><br>\nb</p>",
    );
    // One `$` does not end `$$`, also not at the end of a line. A guess.
    check_pages("$$a$\nb\n", "¶$∑a</span>\nb</p>", "¶$∑a</span><br>\nb</p>");
    // Nor is the next item. A guess, as is LaTeX behind the mark.
    let two = "<ul>\n<li dir=\"auto\">$$</li>\n<li dir=\"auto\">$$</li>\n</ul>";
    check_page("- $$\n- $$\n", two);
    check_page("- $$ x\n", "<ul>\n<li dir=\"auto\">$$ x</li>\n</ul>");
    // In a quote they are part of it.
    let quote = "<blockquote dir=\"auto\">\n∫\n\n\n\n\n</div>\n</blockquote>";
    check_page(&format!("> $$\n{}", ">\n".repeat(7)), quote);
    // A line with spaces is not blank, by a capture that is not in the corpus yet.
    check_page("$$\nx\n  \n$$\n", "∫x\n  </div>");
}

#[test]
fn no_maths_comment_or_highlight_in_the_code_of_a_task() {
    // in-tasks/code-block--tildes-at-once
    let options = Options::default();
    let note = parse("- [ ] ~~~\n  $a$ %%b%% ==c==\n  ~~~\n").unwrap();
    let page = write(&note, "a.md", &options, &NoFiles).unwrap();
    assert!(
        page.contains("<pre><code>$a$ %%b%% ==c==\n</code>"),
        "{page}"
    );
}

#[test]
fn text_after_a_block_of_maths_is_text() {
    check_pages(
        "$$\nx\n$$\na  b\n c",
        "∫x</div>\n¶a  b\nc</p>",
        "∫x</div>\n¶a  b<br>\nc</p>",
    );
}

#[test]
fn maths_in_the_metadata() {
    // math/minimal-block, malformed-unclosed-block, boundary-dollar-marks-spaces-after-end
    assert_eq!(sections("$$\nx^2\n$$\n"), "math 0:0-2:2");
    assert_eq!(sections("$$\nx\n\na\n"), "math 0:0-4:0");
    assert_eq!(
        sections("$$\nx\n$$  \n# h\n"),
        "math 0:0-2:4, heading 3:0-3:3"
    );
    // math/boundary-block-in-line
    assert_eq!(sections("a $$x$$ b\n"), "paragraph 0:0-0:9");
    // math/boundary-block-wikilink-inside, -block-id-inside, boundary-tag-inside
    for source in ["$[[a]] ![[a]] #b ^c$", "$$\n[[a]] ![[a]]\n# d\n- #b ^c\n$$"] {
        with_metadata(source, |it| {
            assert!(it.links.is_empty() && it.embeds.is_empty() && it.tags.is_empty());
            assert!(it.block_ids.is_empty() && it.headings.is_empty() && it.list_items.is_empty());
        });
    }
    // Captured, but not in the corpus yet.
    with_metadata("$$\nx\n$$\n^id\n", |it| {
        assert_eq!(
            (it.block_ids[0].id, it.block_ids[0].position.end.line),
            ("id", 2)
        );
    });
    // in-link-text/inline-math--simple-note-link, in-headings/inline-math--with-braces-in-the-middle
    with_metadata("[by $h = 2r$](a)", |it| {
        assert_eq!(it.links[0].shown, "by h = 2r")
    });
    with_metadata("# The $x$ room", |it| {
        assert_eq!(it.headings[0].heading, "The $x$ room")
    });
}
