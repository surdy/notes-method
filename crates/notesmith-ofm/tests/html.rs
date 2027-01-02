//! Pages, as in the captures. Names in comments are cases of the parity corpus.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
mod common;

use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{Document, Kind, NoFiles, NodeId, Refusal, parse};

const BUTTON: &str = r#"<button class="copy-code-button"><svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-copy"><rect x="8" y="8" width="14" height="14" rx="2" ry="2"></rect><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"></path></svg></button>"#;

fn page(source: &str, strict_line_breaks: bool) -> String {
    let options = Options {
        strict_line_breaks,
        ..Options::default()
    };
    write(&parse(source).unwrap(), "a.md", &options, &NoFiles).unwrap()
}

/// Both settings, with `§` for the copy button.
fn pages(source: &str) -> [String; 2] {
    [true, false].map(|strict| page(source, strict).replace(BUTTON, "§"))
}

/// The same page with either setting.
fn check(source: &str, expected: &str) {
    assert_eq!(pages(source), [expected, expected], "{source:?}");
}

/// The inside of a paragraph with strict line breaks and without.
fn check_paragraph(source: &str, strict: &str, loose: &str) {
    let expected = [strict, loose].map(|inside| format!("<p dir=\"auto\">{inside}</p>"));
    assert_eq!(pages(source), expected, "{source:?}");
}

#[test]
fn blocks_are_on_lines_of_their_own() {
    // commonmark/paragraphs/58a20202a2, line-breaks/malformed-only-spaces
    check(
        "aaa\n\nbbb\n",
        "<p dir=\"auto\">aaa</p>\n<p dir=\"auto\">bbb</p>",
    );
    check("   \n  \n", "");
    check("", "");
}

#[test]
fn quotes() {
    // commonmark/block-quotes, commonmark/list-items/e80751e632
    check(
        "> foo\n>\n> # bar\n",
        "<blockquote dir=\"auto\">\n<p>foo</p>\n<h1 data-heading=\"bar\" dir=\"auto\">bar</h1>\n</blockquote>",
    );
    check(">\n", "<blockquote dir=\"auto\">\n</blockquote>");
    let source = "> > a\nb\n\nc";
    let quote = "<blockquote dir=\"auto\">";
    let inside = |text| {
        format!(
            "{quote}\n{quote}\n<p>{text}</p>\n</blockquote>\n</blockquote>\n<p dir=\"auto\">c</p>"
        )
    };
    assert_eq!(pages(source), [inside("a\nb"), inside("a<br>\nb")]);
}

#[test]
fn lists() {
    // commonmark/lists/feb7f01950, 880e9f978e, 821463cb7b
    let item = "<li dir=\"auto\">";
    let list = |inside: &str| format!("<ul>\n{}\n</ul>", inside.replace("<li>", item));
    check("- a\n- b", &list("<li>a</li>\n<li>b</li>"));
    check(
        "* a\n*\n\n* c",
        &list("<li>\n<p>a</p>\n</li>\n<li></li>\n<li>\n<p>c</p>\n</li>"),
    );
    check(
        "- a\n  - b\n\n    c\n- d",
        &list(&format!(
            "<li>\n<p>a</p>\n{}\n</li>\n<li>\n<p>d</p>\n</li>",
            list("<li>\n<p>b</p>\n<p>c</p>\n</li>")
        )),
    );
    // Not captured: a heading as the last block, after a text without its element.
    check(
        "- a\n  # b",
        &list("<li>a\n<h1 data-heading=\"b\" dir=\"auto\">b</h1>\n</li>"),
    );
    // Without blank lines, what is before and after a text is what is between it and other blocks.
    check(
        "- # a\n  b\n- c\n  - d\n- ***\n",
        &list(&format!(
            "<li>\n<h1 data-heading=\"a\" dir=\"auto\">a</h1>\nb</li>\n<li>c\n{}\n</li>\n<li>\n<hr>\n</li>",
            list("<li>d</li>")
        )),
    );
    let quote = "<li>\n<blockquote dir=\"auto\">\n<p>a</p>\n</blockquote>\n</li>";
    check("- > a", &list(quote));
}

#[test]
fn ordered_lists_have_their_number() {
    // commonmark/list-items/41478337dc, 29628a214e. Zeros before the number are not captured.
    let list = |source: &str, attribute: &str| {
        check(
            source,
            &format!("<ol{attribute}>\n<li dir=\"auto\">a</li>\n</ol>"),
        );
    };
    list("1. a", "");
    list("01) a", "");
    list(" 0. a", " start=\"0\"");
    list("003. a", " start=\"3\"");
    list("123456789) a", " start=\"123456789\"");
    // lists/malformed-start-of-seventeen-digits, malformed-start-of-thirty-digits
    list("123456789012345) a", " start=\"123456789012345\"");
    list("12345678901234567. a", " start=\"12345678901234568\"");
    let source = "123456789012345678901234567890) a";
    list(source, " start=\"1.2345678901234568e+29\"");
    // From the rules of JavaScript alone.
    let long = |digits: &str| format!(" start=\"{digits}\"");
    list("999999999999999999999. a", &long("1e+21"));
    list("100000000000000000000. a", &long("100000000000000000000"));
    list(&format!("1{}. a", "0".repeat(400)), &long("Infinity"));
}

#[test]
fn white_space_at_the_ends_of_lines() {
    check_paragraph("a\nb\nc\n", "a\nb\nc", "a<br>\nb<br>\nc");
    // commonmark/soft-line-breaks/6e4a0bfa3f, paragraphs/9d9a280293, line-breaks/boundary-at-end-of-paragraph
    check_paragraph("foo \n baz\n", "foo\nbaz", "foo<br>\nbaz");
    check_paragraph("   aaa\nbbb\n", "   aaa\nbbb", "   aaa<br>\nbbb");
    check_paragraph("a  \n\n", "a  ", "a  ");
    // tabs/boundary-at-line-end, line-breaks/unicode-nbsp-at-end
    check_paragraph("a\t\nb\t\t\nc\n", "a\nb\nc", "a\t<br>\nb\t\t<br>\nc");
    let nbsp = ["a&nbsp;&nbsp;\nb", "a&nbsp;&nbsp;<br>\nb"];
    check_paragraph("a\u{a0}\u{a0}\nb\n", nbsp[0], nbsp[1]);
    // byte-order-mark/malformed-second-line
    let source = "a\n\u{feff}# b\n";
    check_paragraph(source, "a\n\u{feff}# b", "a<br>\n# b");
    // line-endings/malformed-mixed
    check_paragraph("a\nb\r\nc\rd\r\n", "a\nb\nc\nd", "a<br>\nb<br>\nc<br>\nd");
}

#[test]
fn emphasis() {
    // handwritten/emphasis/minimal-in-turn, commonmark/emphasis-and-strong-emphasis/f88cfd56bf,
    // handwritten/strikethrough/malformed-three-tildes-in-line
    let html = "<em>a <strong>b c</strong> d</em>";
    check_paragraph("*a **b c** d*", html, html);
    let html = "<em>&nbsp;a&nbsp;</em>";
    check_paragraph("*\u{a0}a\u{a0}*", html, html);
    let html = "a <del>~b</del>~ c";
    check_paragraph("a ~~~b~~~ c", html, html);
    // commonmark/emphasis-and-strong-emphasis/208bd8bd3f
    check_paragraph("*foo\nbar*", "<em>foo\nbar</em>", "<em>foo<br>\nbar</em>");
    // The first three are captured, but not in the corpus. The last is a guess, on the list of what needs a
    // capture.
    let html = "a<br>\n<em>b</em>";
    check_paragraph("a  \n_ b_", html, html);
    let html = "a <em>b<br>\n</em> c";
    check_paragraph("a _b  \n_ c", html, html);
    let html = "a<br>\n<em>b</em> c";
    check_paragraph("a  \n_ b_ c", html, html);
    check_paragraph("a\n_ b_", "a\n<em> b</em>", "a<br>\n<em>b</em>");
    let html = "a <em>b<br>\n</em> c";
    check_paragraph("a _b  \n_ c", html, html);
    check_paragraph("a _b\n_ c", "a <em>b\n</em> c", html);
    // Only from the next text, also if there is nothing else in it.
    let html = "a<br>\n<em> b</em>";
    check_paragraph("a  \n\u{a0}_ b_", html, html);
}

#[test]
fn hard_breaks() {
    // commonmark/hard-line-breaks/a85b657a03
    check_paragraph("foo\\\n     bar\n", "foo<br>\nbar", "foo<br>\nbar");
    check_paragraph("foo \\\n\\*", "foo <br>\n*", "foo <br>\n*");
    // line-breaks/boundary-hard-then-line-with-tab, boundary-hard-space-then-code, unicode-hard-nbsp-then-code
    check_paragraph("a  \n\t\nb\n", "a<br>\nb", "a<br>\n<br>\nb");
    let code = "a<br>\n<code>b</code>";
    check_paragraph("a  \n `b`\n", code, code);
    check_paragraph("a  \n\u{a0}`b`\n", code, code);
    // White space goes only from the next node, which for text ends at an escape or at code.
    check_paragraph("a\\\n    \\* b", "a<br>\n* b", "a<br>\n* b");
    let code = "a<br>\n<code> b</code>";
    check_paragraph("a\\\n    ` b`", code, code);
    check_paragraph("a\\\n \t\nb", "a<br>\nb", "a<br>\n<br>\nb");
}

#[test]
fn code_in_a_line() {
    // commonmark/code-spans
    let source = "``\nfoo\nbar  \nbaz\n``\n";
    let expected = "<code>foo bar   baz</code>";
    check_paragraph(source, expected, expected);
    // 01307bea03: after a line break its white space goes, too.
    let source = "`\u{a0}`\n`  `\n";
    let strict = "<code>&nbsp;</code>\n<code>  </code>";
    check_paragraph(source, strict, "<code>&nbsp;</code><br>\n<code></code>");
}

#[test]
fn blocks_of_code() {
    // lists/boundary-six-spaces-after-blank-line, boundary-six-spaces-then-one-space
    for (after, code) in [("c", "b"), (" c", " b")] {
        let list = "<ul>\n<li dir=\"auto\">\n<p>a</p>\n<pre><code>";
        let rest = "\n</code>§</pre>\n<p>c</p>\n</li>\n</ul>";
        check(
            &format!("- a\n\n      b\n{after}\n"),
            &format!("{list}{code}{rest}"),
        );
    }
    // code-blocks/unicode-no-break-space-in-c-plus-plus
    let start = r#"<pre class="language-none"><code class="language-c++ language-none is-loaded">"#;
    check(
        "```c++\na\u{a0}b\n```\n",
        &format!("{start}a b\n</code>§</pre>"),
    );
    // commonmark/fenced-code-blocks, indented-code-blocks
    check(
        "```\n<\n >\n```\n",
        "<pre><code>&lt;\n &gt;\n</code>§</pre>",
    );
    check("```\n", "<pre><code></code>§</pre>");
    check(
        "```\naaa\n    ```\n",
        "<pre><code>aaa\n    ```\n\n</code>§</pre>",
    );
    check(
        "    chunk1\n      \n      chunk2\n",
        "<pre><code>chunk1\n  \n  chunk2\n</code>§</pre>",
    );
    // code-blocks/unicode-invisible
    let source = "```\na\u{200b}b\u{a0}c\u{feff}d\n```\n";
    let expected = "<pre><code>a\u{200b}b&nbsp;c\u{feff}d\n</code>§</pre>";
    check(source, expected);
    // code-blocks/unicode-nbsp-in-coloured-code
    let start = "<pre class=\"language-js\"><code class=\"language-js is-loaded\">";
    let expected = format!("{start}a b\n</code>§</pre>\n<p dir=\"auto\">c&nbsp;d</p>");
    check("```js\na\u{a0}b\n```\nc\u{a0}d", &expected);
    // Not captured: the source of a diagram is not coloured.
    let expected = "<div class=\"mermaid node-insert-event\">a&nbsp;b\n</div>";
    check("```mermaid\na\u{a0}b\n```\n", expected);
}

#[test]
fn languages_are_classes() {
    let check = |info: &str, language: &str, code: &str| {
        let start = format!("<pre class=\"{language}\"><code class=\"{code} is-loaded\">");
        check(
            &format!("~~~{info}\n~~~\n"),
            &format!("{start}</code>§</pre>"),
        );
    };
    // code-blocks/boundary-info-string, commonmark/fenced-code-blocks/405a0f88da
    check("js title=\"a\" {1,3}", "language-js", "language-js");
    check(" aa ``` ~~~", "language-aa", "language-aa");
    // Not captured. What is after the space does not count, also if it is an escape.
    check("js \\*a", "language-js", "language-js");
    // Not captured. Both are word characters for Prism.
    check(
        "Objective_C-2",
        "language-objective_c-2",
        "language-objective_c-2",
    );
    // diagrams/boundary-uppercase-language
    check("Mermaid", "language-mermaid", "language-mermaid");
    // commonmark/backslash-escapes/a3023fddf3, code-blocks/unicode-language
    let none = |info, class: &str| check(info, "language-none", &format!("{class} language-none"));
    none(" foo\\+bar", "language-foo+bar");
    none("größe", "language-größe");
    // code-blocks/malformed-language-with-form-feed, unicode-language-with-nbsp
    check("a\u{c}b", "language-a", "b language-a");
    check("a\u{a0}b", "language-a", "&nbsp;b language-a");
    // Guesses, by how a browser reads a list of classes.
    check("A\u{c}\u{c}b\u{c}\u{c}", "language-a", "b language-a");
    check("a\u{c}", "language-a", "language-a");
    none("a+\u{c}b\u{c}", "language-a+ b");
    none("\u{a0}a", "language-&nbsp;a");
    none("&#12;a", "language- a");
    // Not captured. No text can leave the attribute.
    none("\"><img/src=x>", "language-&quot;&gt;&lt;img/src=x&gt;");
    none("a\0&amp;quot;", "language-a\u{fffd}&amp;quot;");
}

#[test]
fn the_caller_can_allow_less() {
    let note = parse("abc").unwrap();
    let length_of = |most_html| {
        let options = Options {
            most_html,
            ..Options::default()
        };
        write(&note, "a.md", &options, &NoFiles).map(|page| page.len())
    };
    let length = "<p dir=\"auto\">abc</p>".len();
    assert_eq!(length_of(usize::MAX), Ok(length));
    assert_eq!(length_of(length), Ok(length));
    assert_eq!(length_of(length - 1), Err(Refusal::TooMuchHtml));
    assert_eq!(length_of(0), Err(Refusal::TooMuchHtml));
}

#[test]
fn diagrams_are_their_source() {
    // diagrams/minimal-flowchart, boundary-empty, after the rule `mermaid-source` of the judge
    let start = "<div class=\"mermaid node-insert-event\">";
    check(
        "```mermaid\nflowchart LR\n  a --> b\n```\n",
        &format!("{start}flowchart LR\n  a --&gt; b\n</div>"),
    );
    check("```mermaid\n```\n", &format!("{start}</div>"));
}

#[test]
fn wikilinks() {
    let link = |address: &str, more: &str, text: &str| {
        format!(
            "<a class=\"internal-link\" href=\"{address}\" data-href=\"{address}\"{more} \
             target=\"_blank\" rel=\"noopener nofollow\">{text}</a>"
        )
    };
    let check = |source: &str, address: &str, text: &str| {
        let expected = link(address, "", text);
        check_paragraph(source, &expected, &expected);
    };
    // link-nested-headings/whole-way, empty-part, link-headings/spaces-around, link-same-note/hash-only
    check("[[A#B#^c]]", "A#B#^c", "A &gt; B &gt; ^c");
    check("[[A##B]]", "A##B", "A &gt; B");
    check("[[A # B ]]", "A # B", "A  &gt;  B");
    check("[[#]]", "#", "");
    // wikilinks/unicode-nbsp, boundary-escaped, link-accents/decomposed-to-decomposed
    check("[[Two\u{a0}words]]", "Two words", "Two&nbsp;words");
    check("[[target\\]]", "target", "target\\");
    check("[[Bu\u{308}cher]]", "B\u{fc}cher", "Bu\u{308}cher");
    // link-characters/ampersand-entity
    check(
        "[[a&amp;\"<b>]]",
        "a&amp;amp;&quot;&lt;b&gt;",
        "a&amp;amp;\"&lt;b&gt;",
    );
    check("[[a\0b]]", "a\u{fffd}b", "ab");
    // link-blocks and wikilinks/malformed-empty-parts, in-link-text/emphasis--both-wikilink-whole
    let label = |text: &str| format!(" aria-label=\"{text}\" data-tooltip-position=\"top\"");
    let expected = link("A#B", &label("A &gt; B"), "***c***");
    check_paragraph("[[A#B|***c***]]", &expected, &expected);
    let expected = link("a", &label("a"), "");
    check_paragraph("[[a|]]", &expected, &expected);
    // wikilinks/unicode-square-brackets-nbsp-with-shown-text, malformed-square-brackets-only-spaces-before-pipe
    let expected = link("a b", &label("a b"), "c&nbsp;d");
    check_paragraph("[[a\u{a0}b|c\u{a0}d]]", &expected, &expected);
    let expected = link("a b#c d", &label("a b &gt; c d"), "e");
    check_paragraph("[[a\u{a0}b#c\u{a0}d|e]]", &expected, &expected);
    check("[[ |a]]", "|a", "|a");
    // White space around it, and a link as the next node after a line break
    let [a, b] = ["a", "b"].map(|it| link(it, "", it));
    let source = "[[a]] \n [[b]]\\\n [[a]] c";
    let end = format!("{b}<br>\n{a} c");
    check_paragraph(source, &format!("{a}\n{end}"), &format!("{a}<br>\n{end}"));
}

/// As raw-html/boundary-javascript-link and boundary-data-url-link, where Obsidian does the same.
#[test]
fn addresses_that_are_programs_are_left_out() {
    for address in [
        "javascript:alert(1)",
        "JavaScript:alert(1)//#x",
        "\u{1}java\tscript\u{b}:alert(1)",
        "vbscript:x",
        " \tja\u{1f}va script:x",
        "data:text/html,x",
    ] {
        let page = page(&format!("[[{address}]] [[{address}|a]]"), true);
        assert!(!page.contains(" href="), "{page}");
        assert_eq!(page.matches(" data-href=").count(), 2, "{page}");
    }
    let page = page(
        "[[javascript]] [[On data: a talk]] [[https://example.com]]",
        true,
    );
    assert_eq!(page.matches(" href=").count(), 3, "{page}");
    // Only for this may an address of a wikilink have control characters: they are written as they stand.
    assert!(self::page("[[a\tb\u{1}]]", true).contains(" href=\"a\tb\u{1}\""));
}

#[test]
fn frontmatter() {
    let check = |source: &str, yaml: &str| {
        let start = "<pre class=\"frontmatter language-yaml\" style=\"display: none;\">\
                     <code class=\"language-yaml is-loaded\">";
        check(source, &format!("{start}{yaml}</code>§</pre>"));
    };
    // line-endings/boundary-crlf-properties, frontmatter/boundary-empty, unicode-nbsp-before-value
    check(
        "---\r\ntags:\r\n  - one\rb: <\r\n---\r\n",
        "tags:\n  - one\nb: &lt;",
    );
    check("---\n---\n", "");
    check("---\n\n---\n", "");
    check("---\na:\u{a0}b\nc:\u{a0}d\n---\n", "a: b\nc: d");
}

#[test]
fn headings() {
    // headings/minimal-all-levels, malformed-empty, boundary-html-inside, tabs/d962da7297
    for level in 1..=6 {
        let source = format!("{} a\n", "#".repeat(level));
        let expected = format!("<h{level} data-heading=\"a\" dir=\"auto\">a</h{level}>");
        check(&source, &expected);
    }
    check("#\n", "<h1 data-heading=\"\" dir=\"auto\"></h1>");
    check(
        "# a &amp; \"d\" \\# `b`\n",
        "<h1 data-heading=\"a &amp;amp; &quot;d&quot; \\# `b`\" dir=\"auto\">\
         a &amp; \"d\" # <code>b</code></h1>",
    );
    // indented-code-blocks/d2d798ba61, atx-headings/041272438c
    check(
        "a\n***\nb  \n---\nc",
        "<p dir=\"auto\">a</p>\n<hr>\n<h2 data-heading=\"b\" dir=\"auto\">b</h2>\n\
         <p dir=\"auto\">c</p>",
    );
    // headings/boundary-title-setext-after-space-and-tab
    check(" \ta\n=", "<h1 data-heading=\"a\" dir=\"auto\">\ta</h1>");
    // Not captured.
    check(
        "# a\0\u{a0}<\n",
        "<h1 data-heading=\"a\u{fffd}&nbsp;&lt;\" dir=\"auto\">a&nbsp;&lt;</h1>",
    );
}

/// Obsidian shows it as HTML. Until it is made safe (#322) the page has it as text.
#[test]
fn addresses_in_brackets() {
    let check = |source: &str, attributes: &str, shown: &str| {
        let expected = attributes.split_once('|').unwrap();
        let expected = format!(
            "<a{} class=\"external-link\" rel=\"noopener nofollow\"{} target=\"_blank\">{shown}</a>",
            expected.0, expected.1
        );
        check_paragraph(source, &expected, &expected);
    };
    let encoded = |href: &str| {
        format!(" href=\"{href}\"| aria-label=\"{href}\" data-tooltip-position=\"top\"")
    };
    // autolinks/minimal-angle-brackets, commonmark/autolinks/def40dc25d and eb89a9f38e
    let source = "https://example.com";
    check(
        &format!("<{source}>"),
        &format!(" href=\"{source}\"|"),
        source,
    );
    let source = "https://foo.bar.baz/test?q=hello&id=22&boolean";
    let escaped = source.replace('&', "&amp;");
    check(
        &format!("<{source}>"),
        &format!(" href=\"{escaped}\"|"),
        &escaped,
    );
    check(
        "<https://example.com/\\[\\>",
        &encoded("https://example.com/%5C%5B%5C"),
        "https://example.com/\\[\\",
    );
    // commonmark/autolinks/49b65b08da
    check(
        "<foo@bar.example.com>",
        &encoded("mailto:foo@bar.example.com"),
        "foo@bar.example.com",
    );
    // Not captured. The characters are encoded as in autolinks/unicode-path and boundary-after-punctuation.
    check("<MAILTO:a@b>", &encoded("MAILTO:a@b"), "a@b");
    check(
        "<x://é\"%zz%2f'>",
        &encoded("x://%C3%A9%22%25zz%2f'"),
        "x://é\"%zz%2f'",
    );
    check("<x://a@b>", " href=\"x://a@b\"|", "x://a@b");
    // Encoded, a control character is a part of the name of a file.
    check(
        "<\u{1}JavaScript://a>",
        &encoded("%01JavaScript://a"),
        "\u{1}JavaScript://a",
    );
    // autolinks/boundary-javascript-in-angle-brackets, and ours, as for wikilinks
    for address in [
        "javascript://%0aalert(1)",
        "JavaScript://a",
        "data://a",
        "vbscript://a",
    ] {
        let page = page(&format!("a <{address}>"), true);
        assert!(!page.contains(" href="), "{page}");
        assert!(page.contains("<a class=\"external-link\""), "{page}");
    }
}

#[test]
fn text_is_escaped() {
    // line-breaks/malformed-null-character, commonmark/backslash-escapes/6be0cfe089
    check_paragraph("a\0b", "ab", "ab");
    let source = "\\<br/> <!-- & &amp; &amp;amp; &lt;b&gt; \"&quot;'";
    let expected = "&lt;br/&gt; &lt;!-- &amp; &amp; &amp;amp; &lt;b&gt; \"\"'";
    check_paragraph(source, expected, expected);
    check_paragraph(
        "`</code>`",
        "<code>&lt;/code&gt;</code>",
        "<code>&lt;/code&gt;</code>",
    );
    let control = "a\u{1}\u{8}\u{b}\u{1b}\u{7f}\u{85}\u{202e}b";
    check_paragraph(control, control, control);
}

#[test]
fn entities() {
    let check = |source, expected| check_paragraph(source, expected, expected);
    // commonmark/entity-and-numeric-character-references/c72d2fa2ca, 89e0f0f6cf, c7b2cecd14, 01bc8f6592
    check("&#35; &#1234; &#992; &#0;\n", "# Ӓ Ϡ \u{fffd}");
    check("&#X22; &#XD06; &#xcab;\n", "\" ആ ಫ");
    check("foo&#10;&#10;bar\n", "foo\n\nbar");
    check_paragraph("&#42;foo&#42;\n*foo\n", "*foo*\n*foo", "*foo*<br>\n*foo");
    // .../8e3c96f687
    let source = "&nbsp; &amp; &copy; &AElig; &Dcaron;\n&frac34; &HilbertSpace; &DifferentialD;\n\
                  &ClockwiseContourIntegral; &ngE;\n";
    let strict = "&nbsp; &amp; © Æ Ď\n¾ ℋ ⅆ\n∲ ≧\u{338}";
    check_paragraph(source, strict, &strict.replace('\n', "<br>\n"));
    // .../e745966d02
    check("&nbsp &x; &#; &#x;", "&nbsp; &amp;x; &amp;#; &amp;#x;");
    // Decoded once, whatever it gives.
    check("&amp;lt;b&amp;#62;", "&amp;lt;b&amp;#62;");
    check("&lt;b onclick=&quot;a&quot;>", "&lt;b onclick=\"a\"&gt;");
    // An entity is a text of its own: only right after a break, its white space goes. Of these, that with
    // `&nbsp;` is entities/boundary-space-after-hard-break, and the next two are captured, but not in the corpus.
    check_paragraph("a\n&#32;b", "a\n b", "a<br>\nb");
    check("a  \n&nbsp; b", "a<br>\n b");
    check("a  \n&#32;&#32;b", "a<br>\n b");
    check("a  \n &#32;b", "a<br>\n b");
    check_paragraph("a&#32; \nb", "a \nb", "a <br>\nb");
}

#[test]
fn languages_can_have_entities() {
    let check = |source: &str, classes: [&str; 2]| {
        let [pre, code] = classes;
        let expected = format!("<pre class=\"{pre}\"><code class=\"{code}\">a\n</code>§</pre>");
        check(&format!("```{source}\na\n```"), &expected);
    };
    // commonmark/entity-and-numeric-character-references/977eed4b55
    let classes = ["language-none", "language-föö language-none is-loaded"];
    check(" f&ouml;&ouml;", classes);
    // A guess. The rules are those of a language without entities.
    check(
        "&#82;ust&#32;b",
        ["language-rust", "language-rust is-loaded"],
    );
    let classes = ["language-a", "b language-a is-loaded"];
    check("a&nbsp;b".replace("&nbsp;", "&NewLine;").as_str(), classes);
    // entities/boundary-escaped-in-language, boundary-number-in-language, boundary-space-in-language: no escape
    // is read before an entity, and a space ends the language at its start too.
    let copy = [
        "language-none",
        "language-&amp;copy; language-none is-loaded",
    ];
    check("\\&copy;", copy);
    check("&#99;pp", ["language-cpp", "language-cpp is-loaded"]);
    // From remark-parse 8 alone: a tab ends it like a space.
    check("a\tb", ["language-a", "language-a is-loaded"]);
    self::check("```&#32;a\na\n```", "<pre><code>a\n</code>§</pre>");
    let classes = [
        "language-none",
        "language-&quot;&gt;&lt;b&gt; language-none is-loaded",
    ];
    check("&quot;&gt;&lt;b&gt;", classes);
}

#[test]
fn links() {
    let in_vault = |address: &str, title: &str, text: &str| {
        format!(
            "<a href=\"{address}\" data-href=\"{address}\" class=\"internal-link\"{title} \
             target=\"_blank\" rel=\"noopener nofollow\">{text}</a>"
        )
    };
    let to_note = |source: &str, address: &str| {
        let expected = in_vault(address, "", "a");
        check_paragraph(&format!("[a]({source})"), &expected, &expected);
    };
    // handwritten/note-links: boundary-only-heading, boundary-encoded-space, unicode-decomposed,
    // unicode-encoded, boundary-encoded-slash-and-hash. links/boundary-link-without-scheme
    to_note("#Part", "#Part");
    to_note("Two%20words.md", "Two words.md");
    to_note("gro\u{308}\u{df}e.md", "gr\u{f6}\u{df}e.md");
    to_note("gr%C3%B6%c3%9fe.md", "gr\u{f6}\u{df}e.md");
    to_note("shared%2Ftarget.md%23Part", "shared%2Ftarget.md%23Part");
    to_note("//example.com/d", "//example.com/d");
    // 5aa3dac9d5
    to_note(" \"&amp;\"", "&quot;&amp;&quot;");
    // From how JavaScript reads them.
    to_note("%F0%9F%8E%89%3B%2f%09%00", "\u{1f389}%3B%2f\t\u{fffd}");
    // note-links/boundary-title
    let expected = in_vault("b", " title=\"&lt;c&gt; &quot;\"", "a");
    check_paragraph("[a](b '&lt;c> \"')", &expected, &expected);
    check_paragraph(
        "[a](b \"\")",
        &in_vault("b", "", "a"),
        &in_vault("b", "", "a"),
    );

    let out = |href: &str, title: &str, label: &str, text: &str| {
        format!(
            "<a{href}{title} class=\"external-link\" rel=\"noopener nofollow\" aria-label=\"{label}\" \
             data-tooltip-position=\"top\" target=\"_blank\">{text}</a>"
        )
    };
    let to_site = |source: &str, address: &str| {
        let expected = out(&format!(" href=\"{address}\""), "", address, "a");
        check_paragraph(&format!("[a]({source})"), &expected, &expected);
        // All references are such links: note-links/boundary-reference
        let source = format!("[a]\n\n[a]: <{source}>");
        if !address.is_empty() {
            check_paragraph(&source, &expected, &expected);
        }
    };
    // links/malformed-link-percent-in-destination, boundary-link-empty-angle-brackets, boundary-link-file-address,
    // boundary-link-mail-and-telephone, commonmark/links/918b44fcf3
    to_site("b%zz", "b%25zz");
    to_site("", "");
    to_site("file:///x", "file:///x");
    to_site("MAILTO:a@b.c", "MAILTO:a@b.c");
    to_site("foo):".replace(')', "\\)").as_str(), "foo):");
    to_site(
        "https://a.b/c%20d%C3?e&amp;f",
        "https://a.b/c%20d%C3?e&amp;f",
    );
    // Not a character, by itself or cut off.
    for wrong in [
        "b%", "b%4", "b%C3", "b%C3c", "b%C3%zz", "b%FF", "b%C3%28", "b%\u{e9}",
    ] {
        let page = page(&format!("[a]({wrong})"), true);
        assert!(page.contains("external-link"), "{page}");
    }
    let expected = out(" href=\"target.md\"", " title=\"t\"", "target.md", "a");
    let source = "[a][b]\n\n[b]: target.md 't'";
    check_paragraph(source, &expected, &expected);
    // Without a definition: links/malformed-link-undefined-reference, 518b64ce9f, a411cc890b
    let text = "[a][b\\!] [c][] [*d*] ![e&amp;][f] ![g]";
    let expected = "[a][b\\!] [c][] [<em>d</em>] ![e&amp;][f] ![g]";
    check_paragraph(text, expected, expected);
    check_paragraph("[a][b[]", "[a]b[]", "[a]b[]");
    // Its line ending is no line break, by a guess.
    check_paragraph("[a][b\nc]", "[a][b\nc]", "[a][b\nc]");
}

#[test]
fn definitions_are_not_shown() {
    // commonmark/link-reference-definitions/0b987aefea, 5032fff72f, links/boundary-link-definition-in-item-and-quote
    check("[a]: b\n", "");
    check(
        "# c\n[a]: b\n> d\n> \n> [e]: f\n\n[g]: h",
        "<h1 data-heading=\"c\" dir=\"auto\">c</h1>\n<blockquote dir=\"auto\">\n<p>d</p>\n</blockquote>",
    );
    check(
        "- [a]: b\n\n> [c]: d",
        "<ul>\n<li dir=\"auto\"></li>\n</ul>\n<blockquote dir=\"auto\">\n</blockquote>",
    );
}

/// By links/boundary-link-javascript-address, -in-definition, -written-otherwise, boundary-picture-other-schemes.
/// However it is written, and wherever: the address is read as a whole before it is asked.
#[test]
fn addresses_of_links_that_are_programs_are_left_out() {
    let programs = [
        "javascript:x",
        "JavaScript:x",
        "java&#115;cript:x",
        "&#x6A;avascript&colon;x",
        "javascript\\:x",
        "vbscript:x",
        "data:text/html,x",
        "DATA:text/html,x",
    ];
    for address in programs {
        for link in [
            format!("[a]({address})"),
            format!("[a](<{address}> \"b\")"),
            format!("[a]\n\n[a]: {address}"),
            format!("[a][b]\n\n[b]: <{address}> 'c'"),
            format!("![a]({address})"),
            format!("![a]\n\n[a]: {address}"),
        ] {
            let page = page(&link, true);
            assert!(
                !page.contains(" href=") && !page.contains(" src="),
                "{page}"
            );
            assert!(
                page.contains("external-link") || page.contains("<img alt="),
                "{page}"
            );
        }
    }
    // These are names of files, or only look like a program. A `%3A` is no `:`.
    for (address, expected) in [
        ("<java\tscript:x>", " href=\"java%09script:x\""),
        ("<&#1;javascript:x>", " href=\"%01javascript:x\""),
        ("&Tab;javascript:x", " href=\"%09javascript:x\""),
        ("javascript%3Ax", " href=\"javascript%3Ax\""),
        ("<java&NewLine;script>", " href=\"java\nscript\""),
        ("javascript", " href=\"javascript\""),
    ] {
        let page = page(&format!("[a]({address})"), true);
        assert!(page.contains(expected), "{page}");
    }
    // A picture is one in an image only: raw-html/boundary-image-data-url
    let page = page(
        "![a](data:image/png,b) ![](data:Image/svg+xml,b) [a](data:image/png,b)",
        true,
    );
    assert_eq!(
        (
            page.matches(" src=").count(),
            page.matches(" href=").count()
        ),
        (2, 0),
        "{page}"
    );
}

#[test]
fn images() {
    let check = |source: &str, attributes: &str| {
        let expected = format!("<img {attributes} referrerpolicy=\"no-referrer\">");
        check_paragraph(source, &expected, &expected);
    };
    // links/boundary-picture-by-reference, boundary-picture-markup-in-text
    let src = "src=\"x:c\"";
    let expected = format!("{src} alt=\"b\" title=\"d\"");
    check("![b][a]\n\n[a]: x:c \"d\"", &expected);
    check("![b](x:c \"d\")", &expected);
    check(
        "![*a* &quot;\\*\n<b>](x:c)",
        &format!("{src} alt=\"*a* &quot;*\n&lt;b&gt;\""),
    );
    // By reference also if it is in the vault. For a file that is there, see `embeds.rs`.
    check("![b]\n\n[b]: c.png", "src=\"c.png\" alt=\"b\"");
    // links/boundary-picture-with-size, embed-images/markdown-text-and-size, width-zero, width-upper-x,
    // width-with-unit, height-only
    let size = |text: &str, attributes: &str| {
        check(&format!("![{text}](x:c)"), &format!("{src}{attributes}"))
    };
    size("a|100", " alt=\"a\" width=\"100\"");
    size("a|30x40", " alt=\"a\" width=\"30\" height=\"40\"");
    size("a|b|30", " alt=\"a|b\" width=\"30\"");
    size("100x50", " alt=\"\" width=\"100\" height=\"50\"");
    size("a|b", " alt=\"a|b\"");
    size("a|0", " alt=\"a\"");
    for text in ["a|30X40", "a|30px", "a|x30", "a|30x", "a|", "a|3x4x5"] {
        size(text, &format!(" alt=\"{text}\""));
    }
    size("", "");
    // links/boundary-picture-other-schemes, where Obsidian has an address of its own for the file.
    let without = [
        ("file:///x.png", ""),
        ("FILE:x.png", ""),
        ("files:x.png", " src=\"files:x.png\""),
    ];
    for (address, src) in without {
        let attributes = format!("{src} alt=\"a\"");
        check(&format!("![a]({address})"), attributes.trim_start());
    }
}

/// A browser would do the same to them, so that the page is what it is without that.
#[test]
fn a_link_ends_where_another_one_starts() {
    let check = |source: &str, expected: &str| {
        let page = page(source, true);
        let page = page.strip_prefix("<p dir=\"auto\">").unwrap();
        let mut short = String::new();
        for part in page.strip_suffix("</p>").unwrap().split_inclusive('>') {
            let start = part.find("<a ");
            short += &start.map_or(part.to_string(), |start| part[..start].to_string() + "<a>");
        }
        assert_eq!(short, expected, "{source}");
    };
    // links/boundary-link-wikilink-in-text, malformed-closing-link-tag-around-link
    check("[a [[b]] c](d) [e](f)", "<a>a </a><a>b</a> c <a>e</a>");
    // From the rules of HTML.
    check(
        "[a *b **c [[d]] e** f* g](h)",
        "<a>a <em>b <strong>c </strong></em></a><em><strong><a>d</a> e</strong> f</em> g",
    );
    check(
        "[a *b ~~c [[d]] [[e]]~~ f* g](h)",
        "<a>a <em>b <del>c </del></em></a><em><a>d</a> <a>e</a> f</em> g",
    );
    check(
        "[a ~~b [c [[d]]](e)~~](f) ~~g~~",
        "<a>a <del>b [c </del></a><a>d</a>](e) <del>g</del>",
    );
    check("**[a [[b]]](c)**", "<strong><a>a </a><a>b</a></strong>");
}

/// The address is on the page for each reference, which only the length of the page limits.
#[test]
fn a_definition_can_have_many_references() {
    let many = |reference: &str, count: usize, address: &str| {
        let source = format!("{}\n\n[a]: {address}", reference.repeat(count));
        let page = write(
            &parse(&source).unwrap(),
            "a.md",
            &Options::default(),
            &NoFiles,
        );
        page.map(|page| page.matches(address).count())
    };
    let address = format!("https://example.com/{}", "b".repeat(40));
    assert_eq!(many("[a] ", 40_000, &address), Ok(80_000));
    let picture = format!("data:image/png;base64,{}", "c".repeat(600_000));
    assert_eq!(many("![][a] ", 5, &picture), Ok(5));
    assert_eq!(many("![][a] ", 300, &picture), Err(Refusal::TooMuchHtml));
    // Each is as the first, also if others are in between, and links and images do not have the same.
    let definitions =
        "\n\n[a]: https://x.y/?&lt;\u{e9} '\"b\"'\n[b]: javascript:c\n[c]: file:d 'e'\n[d]: f";
    let one = |reference: &str| {
        let page = page(&format!("{reference}{definitions}"), true);
        let page = page.strip_prefix("<p dir=\"auto\">").unwrap();
        page.strip_suffix("</p>").unwrap().to_string()
    };
    let mut references = Vec::new();
    for name in ["a", "b", "c", "d", "a", "c", "b", "a", "d"] {
        references.push(format!("![x|20][{name}]"));
        references.push(format!("[*y*][{name}]"));
        references.push(format!("![][{name}]"));
    }
    let expected: Vec<_> = references.iter().map(|it| one(it)).collect();
    assert_eq!(one(&references.join(" ")), expected.join(" "));
}

/// The address is read as a whole before it is asked whether it runs a program, and only once.
#[test]
fn addresses_with_entities() {
    let link = |source: &str| {
        let page = page(source, true);
        let start = page.find("<a ").expect(&page);
        page[start..]
            .split_inclusive("</a>")
            .next()
            .unwrap()
            .to_string()
    };
    let address = |source: &str| {
        let link = link(source);
        let href = link.strip_prefix("<a href=\"");
        href.map(|rest| rest.split('"').next().unwrap().to_string())
    };
    // entities/boundary-in-angle, malformed-no-semicolon-in-angle. How it is written is from
    // autolinks/unicode-path.
    let some = |href: &str| Some(href.to_string());
    assert_eq!(address("<x://a?b&amp;c>"), some("x://a?b&amp;c"));
    assert_eq!(
        address("<x://a?b&copy=c&auml;>"),
        some("x://a?b&amp;copy=c%C3%A4")
    );
    assert_eq!(
        address("<x://a?b&amp;amp;c&#38;lt;>"),
        some("x://a?b&amp;amp;c&amp;lt;")
    );
    assert_eq!(
        address("<x://&quot;&gt;&Tab;&#0;>"),
        some("x://%22%3E%09%EF%BF%BD")
    );
    assert_eq!(address("<x://%&#52;1>"), some("x://%41"));
    assert_eq!(address("<a&#58;b@c>"), some("mailto:a:b@c"));
    assert_eq!(
        address("<https://example.com/?d&copy=e&auml;>"),
        some("https://example.com/?d&amp;copy=e%C3%A4")
    );
    assert!(
        link("<https://example.com/?d&copy=e&auml;>").ends_with(">https://example.com/?d©=eä</a>")
    );
    assert_eq!(address("<x://a?d&amp;e&f>"), some("x://a?d&amp;e&amp;f"));
    assert_eq!(address("<é://x>"), some("%C3%A9://x"));
    assert_eq!(address("a <!x@y>"), some("mailto:!x@y"));
    // If the text shows something else, or the note has an entity, the address is there for the pointer:
    // entities/boundary-in-angle, commonmark/autolinks/def40dc25d.
    let label = "aria-label=";
    assert!(link("<x://a?b&amp;c>").contains(label));
    assert!(!link("<x://a?b&c>").contains(label));
    assert!(link("<x://a?b&copy=c>").contains(label));
    assert!(link("<x://a?b&copy=c>").ends_with(">x://a?b©=c</a>"));

    // A guess: after a line break, white space at the start of what it shows stays.
    assert!(link("a  \n<&nbsp;x://b>").ends_with(">&nbsp;x://b</a>"));

    for program in [
        "&#106;avascript://%0aalert(1)",
        "&#x6A;&#x41;vascript://a",
        "&#0000000106;avascript://a",
        "javascript&colon;//a?b://c",
        "javascript&#58;//a?b://c",
        "javascript&#x3a;alert('://')",
        "vb&#115;cript://a",
        "&#100;ata&colon;text/html,://",
    ] {
        assert_eq!(address(&format!("<{program}>")), None, "{program}");
        assert_eq!(address(&format!("> - a <{program}>")), None, "{program}");
    }
    // Obsidian keeps these. They run nothing, only because what a browser would ignore is encoded.
    for (source, expected) in [
        ("java&Tab;script://b", "java%09script://b"),
        ("java&#9;script&#13;://a", "java%09script%0D://a"),
        ("&NewLine;java&NewLine;script://a", "%0Ajava%0Ascript://a"),
        ("&#1;&#32;javascript://a", "%01%20javascript://a"),
        ("&nbsp;&#127;data://a", "%C2%A0%7Fdata://a"),
    ] {
        assert_eq!(address(&format!("<{source}>")), some(expected));
    }
    for number in 0..=0x20 {
        for source in [
            format!("<java&#{number};script://a>"),
            format!("<&#{number};javascript://a&#{number};>"),
        ] {
            let href = address(&source).unwrap();
            assert!(
                href.bytes().all(|byte| (b'!'..=b'~').contains(&byte)),
                "{href}"
            );
        }
    }
    // The meaning of an entity is not read again, here or by the browser. So these run nothing.
    for (source, expected) in [
        ("&amp;#106;avascript://a", "&amp;#106;avascript://a"),
        ("&#38;#106;avascript://a", "&amp;#106;avascript://a"),
        ("&amp;amp;#106;avascript://a", "&amp;amp;#106;avascript://a"),
        ("java&amp;Tab;script://a", "java&amp;Tab;script://a"),
        (
            "javascript&amp;colon;//a?b://c",
            "javascript&amp;colon;//a?b://c",
        ),
        // Without `;` it is none in an address.
        ("&#106avascript://a", "&amp;#106avascript://a"),
        ("java&Tabscript://a", "java&amp;Tabscript://a"),
    ] {
        assert_eq!(address(&format!("<{source}>")), some(expected));
    }
}

/// links/link-characters/ampersand-entity: Obsidian does not decode them there. So the page has to say that
/// they are none.
#[test]
fn wikilinks_have_no_entities() {
    for target in [
        "&#106;avascript:alert(1)",
        "javascript&colon;alert(1)",
        "java&Tab;script:a",
        "java&NewLine;script:a",
        "&amp;#106;avascript:a",
    ] {
        let page = page(&format!("[[{target}]] [[{target}|{target}]]"), true);
        let escaped = target.replace('&', "&amp;");
        assert_eq!(page.matches(&format!(" href=\"{escaped}\"")).count(), 2);
        assert!(page.contains(&format!(">{escaped}</a>")), "{page}");
        // Between the target and its heading there is a `>`.
        let other = page.replace("&amp;", "").replace("&gt;", "");
        assert!(!other.contains('&'), "{page}");
    }
    let program = page("[[javascript:&amp;]]", true);
    assert!(!program.contains(" href="), "{program}");
}

/// Takes away the only tags there can be, and gives the text.
fn text_of(page: &str) -> String {
    let mut text = String::new();
    let mut rest = page;
    while let Some(start) = rest.find(['<', '&', '>']) {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let characters = [
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&amp;", '&'),
            ("&nbsp;", '\u{a0}'),
        ];
        if let Some((entity, character)) = characters.iter().find(|(it, _)| rest.starts_with(it)) {
            text.push(*character);
            rest = &rest[entity.len()..];
            continue;
        }
        let tags = [
            BUTTON,
            "<p dir=\"auto\">",
            "<p>",
            "</p>",
            "<blockquote dir=\"auto\">",
            "</blockquote>",
            "<ul>",
            "<ul class=\"contains-task-list\">",
            "</ul>",
            "<ol>",
            "<ol class=\"contains-task-list\">",
            "</ol>",
            "<input class=\"task-list-item-checkbox\" type=\"checkbox\">",
            "<input class=\"task-list-item-checkbox\" type=\"checkbox\" checked=\"\">",
            "<li dir=\"auto\">",
            "</li>",
            "<hr>",
            "<br>",
            "<pre>",
            "<pre class=\"frontmatter language-yaml\" style=\"display: none;\">",
            "</pre>",
            "<code>",
            "</code>",
            "<em>",
            "</em>",
            "<strong>",
            "</strong>",
            "<del>",
            "<mark data-highlight=\"\">",
            "</mark>",
            "</del>",
            "<table>",
            "</table>",
            "<thead>",
            "</thead>",
            "<tbody>",
            "</tbody>",
            "<tr>",
            "</tr>",
            "</th>",
            "</td>",
            "<div class=\"mermaid node-insert-event\">",
            "<div class=\"math math-block is-loaded\">",
            "</div>",
            "<span class=\"math math-block is-loaded\">",
            "<span class=\"math math-inline is-loaded\">",
            "</span>",
            "</sup>",
            "</section>",
        ];
        if let Some(tag) = tags.iter().find(|tag| rest.starts_with(**tag)) {
            rest = &rest[tag.len()..];
            continue;
        }
        if let Some(cell) = rest.strip_prefix("<th").or(rest.strip_prefix("<td")) {
            let (attributes, after) = cell.split_once('>').unwrap();
            let is_known = |it: &str| {
                let known = [
                    "align=\"left\"",
                    "align=\"center\"",
                    "align=\"right\"",
                    "dir=\"ltr\"",
                    "dir=\"rtl\"",
                    "dir=\"auto\"",
                ];
                known.contains(&it)
            };
            assert!(
                attributes.split(' ').skip(1).all(is_known),
                "{attributes:?}"
            );
            rest = after;
            continue;
        }
        let heading = ('1'..='6').find_map(|level| {
            let end = rest.strip_prefix(&format!("</h{level}>"));
            let start = rest.strip_prefix(&format!("<h{level} data-heading=\""));
            let start = start.and_then(|rest| {
                let (heading, rest) = rest.split_once('"')?;
                assert!(!heading.contains(['<', '>', '\0']), "{heading:?}");
                rest.strip_prefix(" dir=\"auto\">")
            });
            end.or(start)
        });
        if let Some(after) = heading {
            rest = after;
            continue;
        }
        if let Some(link) = rest.strip_prefix("<a ").or(rest.strip_prefix("<img ")) {
            let (attributes, after) = link.split_once('>').unwrap();
            check_attributes(rest.starts_with("<img"), attributes);
            rest = after;
            continue;
        }
        if let Some(embed) = rest.strip_prefix("<span class=\"internal-embed ") {
            let (class, after) = embed.split_once('"').unwrap();
            let is_plain = |it: char| it.is_ascii_lowercase() || matches!(it, ' ' | '-');
            assert!(class.chars().all(is_plain), "{class}");
            let (attributes, after) = after.split_once('>').unwrap();
            check_names(attributes, &[&["src", "alt", "width", "height"]]);
            rest = after;
            continue;
        }
        if let Some(callout) = rest.strip_prefix("<div class=\"callout") {
            rest = after_callout(callout);
            continue;
        }
        // Within a footnote that has its text in place, a reference has its label there.
        let named = rest.strip_prefix("<sup id=\"fnref-");
        if let Some(named) = named.or(rest.strip_prefix("<li id=\"fn-")) {
            let (label, after) = named.split_once('"').unwrap();
            assert!(!label.contains(['<', '>']), "{label}");
            let after = after.strip_prefix(" dir=\"auto\"").unwrap_or(after);
            rest = after.strip_prefix('>').unwrap();
            continue;
        }
        // Those of footnotes, with nothing in them that is from the note.
        let footnote = [
            "<sup class=\"footnote-ref\"",
            "<section class=\"footnotes\">",
            "<div class=\"footnotes\">",
            "<li data-footnote-id=\"fn-",
        ];
        if footnote.iter().any(|tag| rest.starts_with(tag)) {
            let (tag, after) = rest.split_once('>').unwrap();
            let is_plain =
                |it: char| it.is_ascii_alphanumeric() || matches!(it, '<' | ' ' | '=' | '"' | '-');
            assert!(tag.chars().all(is_plain), "{tag}");
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("</a>") {
            rest = after;
            continue;
        }
        if let Some(list) = rest.strip_prefix("<ol start=\"") {
            let (number, after) = list.split_once('"').unwrap();
            assert!(!number.is_empty() && number.bytes().all(|it| it.is_ascii_digit()));
            let class = after.strip_prefix(" class=\"contains-task-list\"");
            rest = class.unwrap_or(after).strip_prefix('>').unwrap();
            continue;
        }
        if let Some(task) = rest.strip_prefix("<li class=\"task-list-item") {
            let task = task.strip_prefix(" is-checked").unwrap_or(task);
            let mark = task.strip_prefix("\" data-task=\"").unwrap();
            let (mark, after) = mark.split_once('"').unwrap();
            let is_one = mark.starts_with('&') || mark.chars().count() <= 1;
            assert!(is_one && !mark.contains(['<', '>', '\0']), "{mark:?}");
            rest = after.strip_prefix(" dir=\"auto\">").unwrap();
            continue;
        }
        let class = rest.strip_prefix("<pre class=\"");
        let is_code = class.is_none();
        let class = class.or_else(|| rest.strip_prefix("<code class=\""));
        let (class, after) = class.expect(rest).split_once('"').unwrap();
        assert!(!class.contains(['<', '>', '\0']), "{class:?}");
        // After a form feed, the language of code can give it any class, as in Obsidian.
        assert!(is_code || class.starts_with("language-") && !class.contains(' '));
        assert!(!is_code || class.ends_with(" is-loaded"));
        rest = after.strip_prefix('>').expect("another attribute");
    }
    text + rest
}

/// What is behind the start of one of the elements of a callout, and behind all of an icon.
fn after_callout(rest: &str) -> &str {
    if let Some(icon) = rest
        .strip_prefix("-icon\">")
        .or(rest.strip_prefix("-fold\">"))
        .or(rest.strip_prefix("-fold is-collapsed\">"))
    {
        let (icon, after) = icon.split_once("</svg>").unwrap();
        let icon = icon.strip_prefix("<svg xmlns=\"http://www.w3.org/2000/svg\" ");
        for shape in icon.unwrap().split('<').skip(1) {
            let name = shape.trim_start_matches('/').split([' ', '>']).next();
            assert!(matches!(name, Some("path" | "rect" | "circle")), "{shape}");
        }
        return after;
    }
    let plain = [
        "-title\">",
        "-title\" dir=\"auto\">",
        "-title-inner\">",
        "-content\">",
        "-content\" style=\"display: none;\">",
    ];
    if let Some(after) = plain.iter().find_map(|it| rest.strip_prefix(it)) {
        return after;
    }
    let rest = rest.strip_prefix(" is-collapsible").unwrap_or(rest);
    let rest = rest.strip_prefix(" is-collapsed").unwrap_or(rest);
    let mut rest = rest.strip_prefix('"').unwrap();
    for name in ["data-callout", "data-callout-fold", "data-callout-metadata"] {
        let value = rest.strip_prefix(&format!(" {name}=\"")).unwrap();
        let (value, after) = value.split_once('"').unwrap();
        assert!(!value.contains(['<', '>', '\0']), "{value:?}");
        rest = after;
    }
    rest.strip_prefix(" dir=\"auto\"")
        .unwrap_or(rest)
        .strip_prefix('>')
        .unwrap()
}

/// Only these are there, in this order, each once, and in between nothing that could be another.
fn check_names<'a>(attributes: &'a str, known: &[&[&str]]) -> Vec<(&'a str, &'a str)> {
    let mut parts = attributes.split('"');
    let mut names = Vec::new();
    while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
        let name = name.trim().strip_suffix('=').expect(attributes);
        assert!(!value.contains(['<', '\0']), "{value:?}");
        names.push((name, value));
    }
    let is_known = |known: &&[&str]| {
        let mut known = known.iter();
        names.iter().all(|(name, _)| known.any(|it| it == name))
    };
    assert!(known.iter().any(is_known), "{names:?}");
    names
}

/// No address is a program either.
fn check_attributes(is_image: bool, attributes: &str) {
    let known: [&[&str]; 7] = [
        &["class", "href", "data-footref", "target", "rel"],
        &["href", "class", "target", "rel"],
        &[
            "class",
            "href",
            "data-href",
            "aria-label",
            "data-tooltip-position",
            "target",
            "rel",
        ],
        &["href", "data-href", "class", "title", "target", "rel"],
        &[
            "href",
            "title",
            "class",
            "rel",
            "aria-label",
            "data-tooltip-position",
            "target",
        ],
        &["src", "alt", "title", "width", "height", "referrerpolicy"],
        // Of an embed.
        &["alt", "width", "height", "src"],
    ];
    let known = if is_image { &known[5..] } else { &known[..5] };
    for (name, value) in check_names(attributes, known) {
        if matches!(name, "href" | "src") {
            // As a browser reads it.
            let address = value.replace("&amp;", "&").to_ascii_lowercase();
            let address: String = address.chars().filter(|it| *it > ' ').collect();
            let mut is_program = ["javascript:", "vbscript:", "data:"]
                .iter()
                .any(|scheme| address.starts_with(scheme));
            is_program &= !(is_image && address.starts_with("data:image/"));
            assert!(!is_program, "{attributes}");
        }
    }
}

/// All elements end, in the right order, and no link is in another one. A browser would change the page
/// otherwise.
fn check_elements(page: &str) {
    let mut open = Vec::new();
    for tag in page.split('<').skip(1) {
        let (tag, _) = tag.split_once('>').unwrap();
        let name = tag.split(' ').next().unwrap();
        match name.strip_prefix('/') {
            Some(name) => assert_eq!(open.pop(), Some(name), "{page}"),
            None if matches!(name, "br" | "hr" | "img" | "input") => {}
            None => {
                assert!(name != "a" || !open.contains(&"a"), "{page}");
                open.push(name);
            }
        }
    }
    assert_eq!(open, [""; 0], "{page}");
}

/// Each link to a footnote leads to one, but for those in the second list, which does not have what only it refers to.
/// And no id is there twice, but for those of references in the second list, which is a guess.
fn check_footnotes(page: &str) {
    let second = page.find("<div class=\"footnotes\">");
    let (above, _) = page.split_at(second.unwrap_or(page.len()));
    let all_in = |page: &str, start: &str| -> Vec<String> {
        let found = page.split(start).skip(1);
        let mut found: Vec<_> = found
            .map(|it| it.split_once('"').unwrap().0.to_string())
            .collect();
        found.sort_unstable();
        found
    };
    // What a definition has is there again in the second list.
    let ids = all_in(above, " id=\"");
    // One by its label can lead nowhere, and be there several times.
    let by_number = |it: &&String| it.ends_with("-0000000000000000");
    let mut once = ids.iter().filter(by_number);
    let mut last = "";
    assert!(
        once.all(|it| std::mem::replace(&mut last, it) != it),
        "{page}"
    );
    let addresses = all_in(above, " href=\"#fn-");
    for address in addresses.iter().filter(by_number) {
        let id = format!("fn-{address}");
        assert!(ids.binary_search(&id).is_ok(), "{address}\n{page}");
    }
}

#[test]
fn hostile_footnotes() {
    const PIECES: [&str; 32] = [
        "[^1]",
        "[^1]",
        "[^2]",
        "[^<b>\"]",
        "^[",
        "^[",
        "^[",
        "]",
        "]",
        "\n\n[^1]: ",
        "\n\n[^2]: ",
        "\n[^<b>\"]: ",
        "\n    ",
        "\n\n    ",
        "\n",
        "\n- ",
        "\n> ",
        "\n\n",
        "[",
        "](c)",
        "[[d]]",
        "*",
        "~~",
        "`",
        "%%",
        "==",
        "$",
        "<b c='`'>",
        "|",
        "\n|-\n",
        "a",
        "\\",
    ];
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut both = 0;
    for _ in 0..20_000 {
        let source: String = (0..2 + next(24))
            .map(|_| PIECES[next(PIECES.len())])
            .collect();
        if has_html(&source) {
            continue;
        }
        let page = page(&source, false);
        text_of(&page);
        check_elements(&page);
        check_footnotes(&page);
        both += usize::from(page.contains("<div class=\"footnotes\">"));
    }
    assert!(both > 100, "{both}");
}

/// Of those that are in these tests.
fn meaning(entity: &str) -> &'static str {
    let meanings = [
        ("&lt", "<"),
        ("&gt", ">"),
        ("&#60", "<"),
        ("&#x26", "&"),
        ("&nbsp", "\u{a0}"),
        ("&nGt", "≫\u{20d2}"),
        ("&CounterClockwise", "∳"),
        ("&#32", " "),
        ("&copy", "©"),
        ("&amp;", "&"),
        ("&not", "¬"),
        ("&NewLine;", "\n"),
        ("&Tab;", "\t"),
        ("&colon;", ":"),
        ("&#106", "j"),
        // A long number, or one of many.
        ("&#1", "\u{1}"),
    ];
    let known = meanings.iter().find(|(start, _)| entity.starts_with(start));
    let (_, meaning) = known.expect(entity);
    if entity.len() > 1_000 {
        "\u{fffd}"
    } else {
        meaning
    }
}

/// No file is there in these tests.
fn text_of_embed(note: &Document, id: NodeId) -> String {
    let metadata = extract(note, "a.md", &NoFiles).unwrap();
    let start = note.span(id).start;
    let mut embeds = metadata.embeds.iter();
    let embed = embeds.find(|it| it.position.start.byte as usize == start);
    let link = &embed.unwrap().link;
    let path = link.split('#').next().unwrap();
    let name = path.rsplit('/').next().unwrap();
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    if ending.is_empty() || ending.eq_ignore_ascii_case("md") {
        format!("\u{201c}{link}\u{201d} is not created yet. Click to create.")
    } else {
        format!("\u{201c}{link}\u{201d} could not be found.")
    }
}

/// What the tree says that the text is, without what the page may leave out.
fn text_in(note: &Document, id: NodeId) -> String {
    let text = note.source(id);
    let children = |kinds: &[Kind], are_in: bool| -> String {
        let children = note.children(id);
        let children = children.filter(|id| kinds.contains(&note.kind(*id)) == are_in);
        children.map(|id| text_in(note, id)).collect()
    };
    let of = |kind| children(&[kind], true);
    let parts = [Kind::Destination, Kind::Title, Kind::Label];
    match note.kind(id) {
        Kind::Text | Kind::Tag | Kind::Yaml => text.to_string(),
        Kind::Escape => text[1..].to_string(),
        Kind::Entity => meaning(text).to_string(),
        Kind::Info | Kind::Definition | Kind::BlockId | Kind::Comment | Kind::TaskMark => {
            String::new()
        }
        Kind::Link => children(&parts, false),
        Kind::CalloutKind | Kind::CalloutMetadata => String::new(),
        Kind::Callout(_) => {
            let title = children(&[Kind::CalloutTitle], true);
            let has_title = note
                .children(id)
                .any(|id| note.kind(id) == Kind::CalloutTitle);
            let kind = note.source(note.first_child(id).unwrap());
            let name = kind.to_lowercase().replace('-', "");
            let mut letters = name.chars();
            let first = letters.next().map(|it| it.to_uppercase().to_string());
            let name = first.unwrap_or_default() + letters.as_str();
            let content = children(&[Kind::CalloutContent], true);
            (if has_title { title } else { name }) + &content
        }
        Kind::TableRow => {
            // Those without a column are not shown.
            let table = note.parent(id).unwrap();
            let is_column = |id: &NodeId| matches!(note.kind(*id), Kind::TableColumn(_));
            let columns = note.children(table).filter(is_column).count();
            let cells = note.children(id).take(columns);
            cells.map(|id| text_in(note, id)).collect()
        }
        Kind::TableColumn(_) => String::new(),
        Kind::Image => {
            let address = of(Kind::Destination);
            let mut codes = address.split('%').skip(1);
            let is_code = |code: &str| {
                let is_digit = |at: usize| matches!(code.as_bytes().get(at), Some(it) if it.is_ascii_hexdigit());
                is_digit(0) && is_digit(1)
            };
            let is_wrong = !codes.all(is_code);
            if address.is_empty() || address.contains(':') || is_wrong {
                String::new()
            } else {
                text_of_embed(note, id)
            }
        }
        Kind::ImageReference | Kind::Reference => {
            let is_defined = note.definition(id).is_some();
            let is_image = note.kind(id) == Kind::ImageReference;
            let inside = children(&parts, false);
            let has_label = note.children(id).any(|id| note.kind(id) == Kind::Label);
            match (is_defined, is_image) {
                (true, true) => String::new(),
                (true, false) => inside,
                (false, _) => {
                    let mark = if is_image { "!" } else { "" };
                    let label = if has_label {
                        format!("[{}]", of(Kind::Label))
                    } else {
                        String::new()
                    };
                    format!("{mark}[{inside}]{label}")
                }
            }
        }
        Kind::Embed => text_of_embed(note, id),
        Kind::Wikilink => {
            let is_space = |c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}';
            let inside = text[2..text.len() - 2].trim_matches(is_space);
            match inside
                .split_once('|')
                .filter(|(target, _)| !target.is_empty())
            {
                Some((_, alias)) => alias.to_string(),
                None if inside.contains('#') => {
                    let parts: Vec<_> = inside.split('#').filter(|part| !part.is_empty()).collect();
                    parts.join(">")
                }
                None => inside.to_string(),
            }
        }
        _ => note.children(id).map(|id| text_in(note, id)).collect(),
    }
}

fn text_of_note(source: &str) -> String {
    let note = parse(source).unwrap();
    text_in(&note, note.root())
}

/// Then more is to be said about the page, see the tests of `notesmith-ofm-browser`.
fn has_html(source: &str) -> bool {
    let note = parse(source).unwrap();
    let is_html = |id: &NodeId| matches!(note.kind(*id), Kind::Html | Kind::InlineHtml);
    let mut open = vec![note.root()];
    while let Some(id) = open.pop() {
        if is_html(&id) {
            return true;
        }
        open.extend(note.children(id));
    }
    false
}

fn visible(text: &str) -> String {
    let is_left_out = |c: &char| c.is_whitespace() || matches!(c, '\0' | '\u{feff}');
    text.chars().filter(|c| !is_left_out(c)).collect()
}

#[test]
fn hostile_notes_stay_text() {
    const PIECES: [&str; 98] = [
        "\n> [!",
        "\n> [!a]- ",
        "\n> [!<b>\"|\0&]+\n",
        "\n> [!a|",
        "\n\n> [!-\u{a0}]",
        "]+ ",
        "\n> ",
        "- [ ] ",
        "\n- [x] ",
        "\n- [\"] ",
        "\n1. [<] ",
        "\n- [&] ",
        "\n- [\0] ",
        "&#x26;",
        "&#106;avascript",
        "&#106",
        "&Tab;",
        "&NewLine;",
        "&colon;",
        "&nbsp",
        "\n# ",
        "<https://",
        "<javascript://",
        "<mailto:a@b",
        "\n<div>",
        "\n<script>",
        "<!--",
        "-->",
        "<?",
        "?>",
        "<![CDATA[",
        "]]>",
        "<a href=\"",
        "</a>",
        "\n===\n",
        "***",
        "[[",
        "[[",
        "]]",
        "]]",
        "|",
        "#",
        "![[",
        "[[javascript:a]]",
        "[",
        "]",
        "](",
        "](",
        ")",
        "![",
        "[a]",
        "\n\n[a]: ",
        "](data:image/svg,",
        "](data:text/html,",
        "%",
        "%%",
        "%41",
        "*",
        "<",
        ">",
        "\"",
        "'",
        "&",
        "&lt;",
        "&#60;",
        "</p>",
        "</code>",
        "</pre>",
        "<script>",
        "-->",
        "<img src=x onerror=alert(1)>",
        "\" onclick=\"",
        "javascript:",
        "\0",
        "\u{c}",
        "\u{b}",
        "\u{1b}",
        "\u{a0}",
        "\u{feff}",
        "\u{2028}",
        "\u{202e}",
        "\\",
        "`",
        "``",
        "```",
        "~~~",
        "\n```",
        "\n~~~",
        "\n---\n",
        "\n",
        "\n\n",
        "\r",
        "\r\n",
        "\n    ",
        "\t",
        " ",
        "a",
        "mermaid",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for round in 0..50_000 {
        let mut source = ["", "---\n", "```", "~~~ a", "`", "[["][round % 6].to_string();
        for _ in 0..next(20) {
            source.push_str(PIECES[next(PIECES.len())]);
        }
        if has_html(&source) {
            continue;
        }
        let expected = visible(&text_of_note(&source));
        for strict in [true, false] {
            let page = page(&source, strict);
            assert_eq!(visible(&text_of(&page)), expected, "{source:?}\n{page}");
            check_elements(&page);
            assert!(!page.contains(['\r', '\0']));
        }
    }
}

#[test]
fn hard_patterns() {
    for (_, source) in [common::all(3_000), common::deep(3_000)].concat() {
        if has_html(&source) {
            continue;
        }
        let page = page(&source, false);
        let text = visible(&text_of(&page));
        // That of footnotes is elsewhere on the page.
        if !source.contains("[^") && !source.contains("^[") {
            assert_eq!(text, visible(&text_of_note(&source)));
        }
        check_elements(&page);
        check_footnotes(&page);
    }
}

/// Captured, but not in the corpus yet, unless it says something else.
#[test]
fn an_address_that_is_the_text_has_no_label() {
    let href = |address: &str| {
        format!("<a href=\"{address}\" class=\"external-link\" rel=\"noopener nofollow\"")
    };
    let end = " target=\"_blank\">";
    let label =
        |address: &str| format!(" aria-label=\"{address}\" data-tooltip-position=\"top\"{end}");
    let check = |source: &str, expected: &[String]| {
        check_paragraph(source, &expected.concat(), &expected.concat());
    };
    let to = "https://example.com/a";
    let plain = [href(to), end.into(), to.into(), "</a>".into()];
    check(&format!("[{to}]({to})"), &plain);
    let source = "[https://example.com/a]\n\n[https://example.com/a]: https://example.com/b";
    let other = "https://example.com/b";
    check(
        source,
        &[href(other), label(other), to.into(), "</a>".into()],
    );

    // Guesses: of a reference, and the address as the page has it.
    check(&format!("[{to}]\n\n[{to}]: {to}"), &plain);
    let (address, on_page) = ("a:b?c&d&e", "a:b?c&amp;d&amp;e");
    let same = [href(on_page), end.into(), format!("{on_page}</a>")].concat();
    check(
        &format!("[{address}]({address})"),
        std::slice::from_ref(&same),
    );
    let other = |text: &str| [href(on_page), label(on_page), format!("{text}</a>")].concat();
    for text in ["a:b?c&d", "a:b?c&d&e.", "a:b?c&d&f", "a:b?c"] {
        check(
            &format!("[{text}]({address})"),
            &[other(&text.replace('&', "&amp;"))],
        );
    }
    // Of several references each can have it or not, whichever is first.
    let is_same = |same: &str, text: &str| {
        let source = format!("{same}\n\n[1]: {address}");
        check_paragraph(&source, text, text);
    };
    let (a, b) = (format!("[{address}][1]"), "[z][1]");
    is_same(
        &format!("{a} {a} {b} {b}"),
        &[&same, &same, &other("z"), &other("z")]
            .map(|it| it.as_str())
            .join(" "),
    );
    is_same(
        &format!("{b} {b} {a} {a}"),
        &[&other("z"), &other("z"), &same, &same]
            .map(|it| it.as_str())
            .join(" "),
    );
    // One that runs a program is only in the label, and nowhere if the text says the same.
    let program = "javascript:a";
    let only = |text: &str| {
        let end = label(program);
        let end = if text == program {
            " target=\"_blank\">"
        } else {
            &end
        };
        format!("<a class=\"external-link\" rel=\"noopener nofollow\"{end}{text}</a>")
    };
    let source = format!("[{program}] [z][{program}] [{program}]\n\n[{program}]: {program}");
    let expected = [only(program), only("z"), only(program)].join(" ");
    check_paragraph(&source, &expected, &expected);
}

/// Captured, but not in the corpus yet.
#[test]
fn a_definition_in_an_item_leaves_nothing() {
    check("- [a]: b\nc", "<ul>\n<li dir=\"auto\">c</li>\n</ul>");
}

/// A table with these cells, each the attributes, `>` and the text. The first row is the head.
fn table(rows: &[&[&str]]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            let name = if row == 0 { "th" } else { "td" };
            let cells: String = cells
                .iter()
                .map(|it| format!("<{name}{it}</{name}>\n"))
                .collect();
            format!("<tr>\n{cells}</tr>\n")
        })
        .collect();
    let body = match &rows[1..] {
        [] => String::new(),
        rows => format!("<tbody>\n{}</tbody>\n", rows.concat()),
    };
    format!("<table>\n<thead>\n{}</thead>\n{body}</table>", rows[0])
}

#[test]
fn tables() {
    const A: &str = " dir=\"ltr\">a";
    const B: &str = " dir=\"ltr\">b";
    const EMPTY: &str = " dir=\"auto\">";
    // tables/minimal-no-body, boundary-empty-cells, boundary-alignment
    check("| a | b |\n| --- | --- |\n", &table(&[&[A, B]]));
    check(
        "| a | |\n| --- | --- |\n| | |\n",
        &table(&[&[A, EMPTY], &[EMPTY, EMPTY]]),
    );
    let aligned = ["left", "center", "right"].map(|it| format!(" align=\"{it}\" dir=\"auto\">1"));
    let [left, center, right] = aligned.each_ref().map(|it| it.as_str());
    check("1|1|1|a\n:-|:-:|-:|-", &table(&[&[left, center, right, A]]));
    // boundary-grid-aligned-with-other-cell-counts, boundary-fewer-cells, malformed-grid-more-delimiters-than-cells
    let end = " align=\"right\" dir=\"auto\">";
    let expected = table(&[
        &[left, end],
        &[left, end],
        &[left, " align=\"right\" dir=\"ltr\">b"],
    ]);
    check("1|\n:-|-:\n1|\n1|b|c [d](e)|f", &expected);
    // The next row is not lost, nor is what follows the table.
    check(
        "a|\n-|\na|b\na|b\n\nc",
        &(table(&[&[">a"], &[">a"], &[">a"]]) + "\n<p dir=\"auto\">c</p>"),
    );
    // White space at the ends: unicode-grid-nbsp-around-text
    let expected = table(&[&[" dir=\"ltr\">&nbsp;a&nbsp;"]]);
    check("|\u{a0}a\u{a0}|\n|-|", &expected);
    // At the start of a row it is nothing, also without a `|` there. Captured too.
    let expected = table(&[&[A, A], &[" dir=\"ltr\">b", " dir=\"ltr\">c"]]);
    check("a|a\n-|-\n\u{a0}b|c", &expected);
    // Captured, but not in the corpus yet: before the first `|` of any line it is nothing.
    // boundary-lines-nbsp-before-pipe-first-line, -delimiter-line, -later-line
    let expected = table(&[&[A], &[" dir=\"ltr\">b"]]);
    for source in [
        "\u{a0}|a|\n|-|\n|b|",
        "|a|\n\u{a0}|-|\n|b|",
        "|a|\n|-|\n\u{a0}|b|",
        // A guess.
        "\u{3000}|a|\n|-|\n \u{feff}|b|",
    ] {
        check(source, &expected);
    }
}

/// What a block before the table leaves out at its start stays in a cell.
#[test]
fn cells_start_anew() {
    let start = "<h1 data-heading=\"\" dir=\"auto\"></h1>\n";
    check(
        "#\n|\u{a0}a|\n|-|",
        &(start.to_string() + &table(&[&[">&nbsp;a"]])),
    );
}

/// By `tables/unicode-cells` and `unicode-nbsp-cells`, if they do not say something else.
#[test]
fn cells_have_the_direction_of_their_first_letter() {
    let check_cell = |text: &str, shown: &str, direction: &str| {
        let cell = format!(" dir=\"{direction}\">{shown}");
        let source = format!("{text}|\n-|\n{text}|");
        check(&source, &table(&[&[&cell], &[&cell]]));
    };
    check_cell("\u{e9}", "\u{e9}", "ltr");
    check_cell("\u{65e5}\u{672c}", "\u{65e5}\u{672c}", "ltr");
    check_cell("\u{1f389}", "\u{1f389}", "auto");
    check_cell("\u{5e9}\u{5dc}", "\u{5e9}\u{5dc}", "rtl");
    // Captured, but not in the corpus yet: what is shown counts, also after an entity and of a wikilink.
    check_cell("&copy; \u{5d0}", "\u{a9} \u{5d0}", "rtl");
    check_cell("1 \u{5d0}", "1 \u{5d0}", "rtl");
    let link = |text: &str, direction: &str| {
        let page = page(&format!("|[[target{text}]]|\n|-|"), false);
        assert!(
            page.contains(&format!("<th dir=\"{direction}\"><a ")),
            "{page}"
        );
    };
    link("", "ltr");
    link("\\|\u{5d0}", "rtl");
    // The same for marks. A guess.
    check_cell("1 **\u{5e9}** a", "1 <strong>\u{5e9}</strong> a", "rtl");
    check_cell("&lt; \u{627}", "&lt; \u{627}", "rtl");
    check_cell("**1** < 2", "<strong>1</strong> &lt; 2", "auto");

    // Nor have attributes.
    let page_of = |text: &str| page(&format!("{text}|\n-|"), false);
    let link = page_of("[1](https://b.c/>d \"e>f\") [[g\\|2]]");
    assert!(link.contains("<th dir=\"auto\"><a "), "{link}");
    let link = page_of("[1](https://b.c/>d \"e>f\") \u{5d0}");
    assert!(link.contains("<th dir=\"rtl\"><a "), "{link}");

    // Only if the page has nothing else. A definition is not on it, by a capture that is not in
    // the corpus yet.
    let (alone, not) = (table(&[&[" dir=\"ltr\">a"]]), table(&[&[">a"]]));
    check("a|\n-|\n\n[b]: c", &alone);
    // boundary-ended-by-quote, boundary-grid-right-below-heading, boundary-in-quote
    check(
        "a|\n-|\n> c",
        &(not.clone() + "\n<blockquote dir=\"auto\">\n<p>c</p>\n</blockquote>"),
    );
    check(
        "> a|\n> -|",
        &format!("<blockquote dir=\"auto\">\n{not}\n</blockquote>"),
    );
    check("a|\n-|\n\na|\n-|", &format!("{not}\n{not}"));
    // Captured, but not in the corpus yet.
    let page = page("---\na: 1\n---\na|\n-|", false);
    assert!(page.ends_with(&not), "{page}");
}

/// Each row gets all columns, so a page can grow by the square of the note. Its limit ends that in the row.
#[test]
fn missing_cells_have_a_limit() {
    let note = |columns: usize, rows: usize| {
        let head = format!("{}\n{}\n", "|".repeat(columns + 1), "|-".repeat(columns));
        head + &"||\n".repeat(rows)
    };
    let write = |note: &str, most_html| {
        let options = Options {
            most_html,
            ..Options::default()
        };
        write(&parse(note).unwrap(), "", &options, &NoFiles)
    };
    let (small, large) = (note(100, 100), note(20_000, 20_000));
    let length = write(&small, usize::MAX).unwrap().len();
    assert_eq!(write(&small, length).unwrap().len(), length);
    assert_eq!(write(&small, length - 1), Err(Refusal::TooMuchHtml));
    assert_eq!(write(&large, 1 << 20), Err(Refusal::TooMuchHtml));
}

/// What a definition gives is on the page once, and copied from there. The directions are only known later.
#[test]
fn directions_do_not_move_what_is_copied() {
    let title = "t".repeat(40);
    let source =
        format!("a|b|c\n-|-|-\n[x][1]|[y][1]|\u{5d0}\n[x][1]|[y][1]|1\n\n[1]: d \"{title}\"");
    let page = page(&source, false);
    let of = |text: &str| page.matches(&format!(">{text}</a></td>")).count();
    assert_eq!((of("x"), of("y")), (2, 2), "{page}");
    let link = page.split_once("<a ").unwrap().1.split_once('>').unwrap().0;
    assert_eq!(page.matches(link).count(), 4, "{page}");
    assert_eq!(page.matches("dir=\"rtl\">\u{5d0}<").count(), 1, "{page}");
    assert_eq!(page.matches("dir=\"auto\">1<").count(), 1, "{page}");
}

/// A `p` and an `li` have one if the element right around them has none, or else only that of the note. Others have it always or only
/// that of the note. Captured, but not in the corpus yet, with a `form` and a `dialog`, which are not on our page.
#[test]
fn directions_by_parents() {
    for (source, expected) in [
        (
            "> <div>\n>\n> a",
            "<blockquote dir=\"auto\">\n<div>\n<p dir=\"auto\">a</p>\n</div></blockquote>",
        ),
        (
            "- <div>\n\n  a",
            "<ul>\n<li dir=\"auto\">\n<div>\n<p dir=\"auto\">a</p>\n</div></li>\n</ul>",
        ),
        (
            "> <summary>\n>\n> a",
            "<blockquote dir=\"auto\">\n<summary>\n<p dir=\"auto\">a</p>\n</summary></blockquote>",
        ),
        (
            "> <h2>\n>\n> a",
            "<blockquote dir=\"auto\">\n<h2 dir=\"auto\">\n<p>a</p>\n</h2></blockquote>",
        ),
        (
            "<div dir=\"ltr\"><p class=\"callout\">b</p></div>",
            "<div dir=\"ltr\"><p class=\"callout\" dir=\"auto\">b</p></div>",
        ),
        (
            "<div dir=\"ltr\"><ul dir=\"ltr\"><li class=\"callout\">b</li></ul></div>",
            "<div dir=\"ltr\"><ul dir=\"ltr\"><li class=\"callout\" dir=\"auto\">b</li></ul></div>",
        ),
        (
            "<div dir=\"ltr\"><p class=\"callout\" dir=\"rtl\">b</p></div>",
            "<div dir=\"ltr\"><p class=\"callout\" dir=\"auto\">b</p></div>",
        ),
        (
            "<form><div dir=\"ltr\"><p>a</p></div></form>",
            "<div dir=\"ltr\"><p>a</p></div>",
        ),
        (
            "<div dir=\"ltr\"><form><p>a</p></form></div>",
            "<div dir=\"ltr\"><p dir=\"auto\">a</p></div>",
        ),
        (
            "<div dir=\"ltr\"><form><p>a</p><div dir=\"ltr\"><p>b</p></div></form></div>",
            "<div dir=\"ltr\"><p dir=\"auto\">a</p><div dir=\"ltr\"><p>b</p></div></div>",
        ),
        (
            "<div dir=\"ltr\"><div><form>a</div><div dir=\"ltr\"><p>b</p></div></div>",
            "<div dir=\"ltr\"><div>a</div><div dir=\"ltr\"><p>b</p></div></div>",
        ),
        (
            "<div dir=\"ltr\"><div><form>a</form></div><div dir=\"ltr\"><p>b</p></div></div>",
            "<div dir=\"ltr\"><div>a</div><div dir=\"ltr\"><p>b</p></div></div>",
        ),
        (
            "<form><div dir=\"ltr\"><div dir=\"ltr\"><p>a</p></div></div></form>",
            "<div dir=\"ltr\"><div dir=\"ltr\"><p>a</p></div></div>",
        ),
        (
            "<div dir=\"ltr\"><div><dialog>a</div><div dir=\"ltr\"><p>b</p></div></div>",
            "<div dir=\"ltr\"><div>a</div><div dir=\"ltr\"><p>b</p></div></div>",
        ),
        (
            "<div dir=\"ltr\"><div><dialog><p>a</p></div><div dir=\"ltr\"><p>b</p></div></div>",
            "<div dir=\"ltr\"><div><p dir=\"auto\">a</p></div><div dir=\"ltr\"><p>b</p></div></div>",
        ),
        ("<h2>\n\na", "<h2 dir=\"auto\">\n<p>a</p></h2>"),
        ("<li>\n\na", "<li dir=\"auto\">\n<p>a</p></li>"),
        (
            "<blockquote>\n\na\n\n</blockquote>",
            "<blockquote dir=\"auto\">\n<p>a</p>\n</blockquote>",
        ),
        (
            "<div class=\"callout\" data-callout=\"note\">a\n\nb",
            "<div class=\"callout\" data-callout=\"note\" dir=\"auto\">a\n<p>b</p></div>",
        ),
        (
            "<div class=\"callout\"><div>\n\nb",
            "<div class=\"callout\" dir=\"auto\"><div>\n<p dir=\"auto\">b</p></div></div>",
        ),
        (
            "> a <li>b",
            "<blockquote dir=\"auto\">\n<p>a </p><li>b<p dir=\"auto\"></p>\n</li></blockquote>",
        ),
        (
            "# a <li>b",
            "<h1 data-heading=\"a &lt;li&gt;b\" dir=\"auto\">a <li>b</li></h1>",
        ),
        (
            "> <li>\n>\n> - a\n>\n> </li>",
            "<blockquote dir=\"auto\">\n<li>\n<ul>\n<li dir=\"auto\">a</li>\n</ul>\n</li>\n</blockquote>",
        ),
        (
            "- <li>b",
            "<ul>\n<li dir=\"auto\">\n</li><li dir=\"auto\">b\n</li>\n</ul>",
        ),
        (
            "<li><div><p>b",
            "<li dir=\"auto\"><div><p dir=\"auto\">b</p></div></li>",
        ),
        (
            "<h2><b><p>a</p></b></h2>",
            "<h2 dir=\"auto\"><b><p dir=\"auto\">a</p></b></h2>",
        ),
        (
            "<h2><b>x<p>a</p>y</b>z</h2>",
            "<h2 dir=\"auto\"><b>x<p dir=\"auto\">a</p>y</b>z</h2>",
        ),
        (
            "> [!note]\n> <h2>\n>\n> a",
            "<div class=\"callout\" data-callout=\"note\" data-callout-fold=\"\" data-callout-metadata=\"\"><div class=\"callout-title\" dir=\"auto\"><div class=\"callout-icon\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-pencil\"><path d=\"M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z\"></path><path d=\"m15 5 4 4\"></path></svg></div><div class=\"callout-title-inner\">Note</div></div><div class=\"callout-content\">\n<h2 dir=\"auto\">\n<p>a</p>\n</h2></div></div>",
        ),
        (
            "> </p>",
            "<blockquote dir=\"auto\">\n<p></p>\n</blockquote>",
        ),
        ("<h2></p>", "<h2 dir=\"auto\"><p></p></h2>"),
        (
            "> <div></p>",
            "<blockquote dir=\"auto\">\n<div><p dir=\"auto\"></p>\n</div></blockquote>",
        ),
        (
            "<table><tr><td><p>a",
            "<table><tbody><tr><td dir=\"ltr\"><p>a</p></td></tr></tbody></table>",
        ),
        (
            "<table><tr><td class=\"callout\">a",
            "<table><tbody><tr><td class=\"callout\" dir=\"auto\">a</td></tr></tbody></table>",
        ),
        (
            "<div dir=\"ltr\">\n\na",
            "<div dir=\"ltr\">\n<p>a</p></div>",
        ),
        (
            "<div dir=\"ltr\">\n\n- a",
            "<div dir=\"ltr\">\n<ul>\n<li dir=\"auto\">a</li>\n</ul></div>",
        ),
        (
            "<ul dir=\"ltr\"><li>a</ul>",
            "<ul dir=\"ltr\"><li>a</li></ul>",
        ),
        ("<p dir=\"rtl\">a</p>", "<p dir=\"auto\">a</p>"),
        (
            "<div dir=\"auto\"><p dir=\"rtl\">a</p></div>",
            "<div dir=\"auto\"><p dir=\"rtl\">a</p></div>",
        ),
        (
            "<li><p dir=\"rtl\">a</p></li>",
            "<li dir=\"auto\"><p dir=\"rtl\">a</p></li>",
        ),
        (
            "<h2><li dir=\"rtl\">a</li></h2>",
            "<h2 dir=\"auto\"><li dir=\"rtl\">a</li></h2>",
        ),
        (
            "<div dir=\"ltr\"><h3 dir=\"rtl\">a</h3></div>",
            "<div dir=\"ltr\"><h3 dir=\"auto\">a</h3></div>",
        ),
        (
            "<div dir=\"ltr\"><blockquote dir=\"rtl\">a</blockquote></div>",
            "<div dir=\"ltr\"><blockquote dir=\"auto\">a</blockquote></div>",
        ),
        (
            "<div class=\"callout\" dir=\"rtl\">a</div>",
            "<div class=\"callout\" dir=\"auto\">a</div>",
        ),
        (
            "<h2><b><p dir=\"rtl\">a</p></b></h2>",
            "<h2 dir=\"auto\"><b><p dir=\"auto\">a</p></b></h2>",
        ),
        (
            "<table><tr><td dir=\"rtl\">a</td></tr></table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "> <form>\n>\n> a\n>\n> </form>\n>\n> b",
            "<blockquote dir=\"auto\">\n\n<p dir=\"auto\">a</p>\n\n<p>b</p>\n</blockquote>",
        ),
        (
            "- <form>\n\n  a\n\n  </form>\n\n  b",
            "<ul>\n<li dir=\"auto\">\n\n<p dir=\"auto\">a</p>\n\n<p>b</p>\n</li>\n</ul>",
        ),
        (
            "<blockquote><form><p dir=\"rtl\">a</p></form></blockquote>",
            "<blockquote dir=\"auto\"><p dir=\"auto\">a</p></blockquote>",
        ),
        (
            "<blockquote><dialog><li>a</li></dialog></blockquote>",
            "<blockquote dir=\"auto\"><li dir=\"auto\">a</li></blockquote>",
        ),
        (
            "> <div><form>\n>\n> a\n>\n> </div>\n>\n> b",
            "<blockquote dir=\"auto\">\n<div>\n<p dir=\"auto\">a</p>\n</div>\n<p>b</p>\n</blockquote>",
        ),
        (
            "> <form><div>\n>\n> a",
            "<blockquote dir=\"auto\">\n<div>\n<p dir=\"auto\">a</p>\n</div></blockquote>",
        ),
        (
            "<h2><custom-tag><p>a</p></custom-tag></h2>",
            "<h2 dir=\"auto\"><p>a</p></h2>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
    // It moves before the table, into the quote.
    let found = page("> <table>\n>\n> a", false);
    assert!(found.contains("\n<p>a</p><table>\n"), "{found}");
    let found = page("<table dir=\"rtl\">\n\na", false);
    assert!(
        found.starts_with("<p dir=\"auto\">a</p><table dir=\"rtl\">\n"),
        "{found}"
    );
    // The empty paragraph is there because of a table or something else.
    assert!(page("a <table><tr><td>b</td></tr></table>", false).ends_with("</table><p></p>"));
    assert!(page("a <div>b</div>", false).ends_with("</div><p dir=\"auto\"></p>"));
    assert!(page("a <table></table><div>b</div>", false).ends_with("</div><p dir=\"auto\"></p>"));
}

/// Before anything is asked about them.
#[test]
fn values_are_judged_without_white_space_around_them() {
    for (source, expected) in [
        (
            "<a href=\" javascript:a\">b</a>",
            "<a target=\"_blank\" rel=\"noopener nofollow\">b</a>",
        ),
        (
            "<a href=\"\u{a0}javascript:a\">b</a>",
            "<a target=\"_blank\" rel=\"noopener nofollow\">b</a>",
        ),
        (
            "<a href=\"&nbsp;&#9;javascript:a\">b</a>",
            "<a target=\"_blank\" rel=\"noopener nofollow\">b</a>",
        ),
        (
            "<img src=\"\u{feff}javascript:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        ("<b id=\" __TAURI__\">b</b>", "<b>b</b>"),
        ("<b id=\"\u{a0}fn-1\">b</b>", "<b>b</b>"),
        (
            "<a name=\"\u{2003}fnref-1\">b</a>",
            "<a target=\"_blank\" rel=\"noopener nofollow\">b</a>",
        ),
        ("<b class=\"\u{a0}copy-code-button\">b</b>", "<b>b</b>"),
        ("<b style=\"\u{a0}position: fixed\">b</b>", "<b>b</b>"),
        ("<b title=\"\u{a0}a  b \">b</b>", "<b title=\"a  b\">b</b>"),
    ] {
        let page = page(&format!("a {source}"), false);
        assert_eq!(
            page,
            format!("<p dir=\"auto\">a {expected}</p>"),
            "{source:?}"
        );
    }
}

/// The attributes of each tag, sorted, because Obsidian has another order.
fn sorted(page: &str) -> String {
    let tags = page.split('<').map(|part| {
        let Some((tag, text)) = part.split_once('>') else {
            return part.to_string();
        };
        let mut parts: Vec<&str> = tag.split_inclusive("\" ").map(str::trim).collect();
        let first = parts.remove(0);
        let (name, first) = first.split_once(' ').unwrap_or((first, ""));
        parts.push(first);
        parts.sort_unstable();
        format!("{name} {}>{text}", parts.join(" "))
    });
    tags.collect::<Vec<_>>().join("<")
}

/// A value that ends with ` dir=` is no direction, and the same for a class and a style. Captured, but not in the corpus yet.
#[test]
fn values_that_look_like_attributes() {
    for (source, expected) in [
        (
            "<div data-dir=\"ltr\">\n\nمرحبا\n\n</div>",
            "<div data-dir=\"ltr\">\n<p dir=\"auto\">مرحبا</p>\n</div>",
        ),
        (
            "<div data-dir=\"ltr\"><p>مرحبا</p></div>",
            "<div data-dir=\"ltr\"><p dir=\"auto\">مرحبا</p></div>",
        ),
        (
            "<div data-style=\"a\"><table><tr><td>a</td></tr></table></div>",
            "<div data-style=\"a\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<pre data-class=\"b\"><code class=\"language-js\">a</code></pre>",
            "<pre data-class=\"b\" class=\"language-js\"><code class=\"language-js is-loaded\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<pre><code data-class=\"b\" class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\"><code data-class=\"b\" class=\"language-js is-loaded\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<div data-class=\"b\" class=\"c\"><table><tr><td>a</td></tr></table></div>",
            "<div data-class=\"b\" class=\"c\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div title=\"a dir=\">\n\nمرحبا\n\n</div>",
            "<div title=\"a dir=\">\n<p dir=\"auto\">مرحبا</p>\n</div>",
        ),
        (
            "<div title=\"a dir=\"><p>مرحبا</p></div>",
            "<div title=\"a dir=\"><p dir=\"auto\">مرحبا</p></div>",
        ),
        (
            "<p title=\"a dir=\">مرحبا</p>",
            "<p title=\"a dir=\" dir=\"auto\">مرحبا</p>",
        ),
        (
            "<div class=\"x dir=\">\n\nمرحبا\n\n</div>",
            "<div class=\"x dir=\">\n<p dir=\"auto\">مرحبا</p>\n</div>",
        ),
        (
            "<div class=\"x dir=\"><p>مرحبا</p></div>",
            "<div class=\"x dir=\"><p dir=\"auto\">مرحبا</p></div>",
        ),
        (
            "<p class=\"x dir=\">مرحبا</p>",
            "<p class=\"x dir=\" dir=\"auto\">مرحبا</p>",
        ),
        (
            "<div id=\"a dir=\">\n\nمرحبا\n\n</div>",
            "<div id=\"a dir=\">\n<p dir=\"auto\">مرحبا</p>\n</div>",
        ),
        (
            "<div id=\"a dir=\"><p>مرحبا</p></div>",
            "<div id=\"a dir=\"><p dir=\"auto\">مرحبا</p></div>",
        ),
        (
            "<p id=\"a dir=\">مرحبا</p>",
            "<p id=\"a dir=\" dir=\"auto\">مرحبا</p>",
        ),
        (
            "<div data-x=\" dir=\">\n\nمرحبا\n\n</div>",
            "<div data-x=\"dir=\">\n<p dir=\"auto\">مرحبا</p>\n</div>",
        ),
        (
            "<div data-x=\" dir=\"><p>مرحبا</p></div>",
            "<div data-x=\"dir=\"><p dir=\"auto\">مرحبا</p></div>",
        ),
        (
            "<p data-x=\" dir=\">مرحبا</p>",
            "<p data-x=\"dir=\" dir=\"auto\">مرحبا</p>",
        ),
        (
            "<div title=\"a dir=\" dir=\"ltr\">\n\nمرحبا\n\n</div>",
            "<div title=\"a dir=\" dir=\"ltr\">\n<p>مرحبا</p>\n</div>",
        ),
        (
            "<div title=\"a dir=\" dir=\"ltr\"><p>مرحبا</p></div>",
            "<div title=\"a dir=\" dir=\"ltr\"><p>مرحبا</p></div>",
        ),
        (
            "<p title=\"a dir=\" dir=\"ltr\">مرحبا</p>",
            "<p title=\"a dir=\" dir=\"auto\">مرحبا</p>",
        ),
        (
            "<div title=\"a dir=&quot;ltr&quot;\">\n\nمرحبا\n\n</div>",
            "<div title=\"a dir=&quot;ltr&quot;\">\n<p dir=\"auto\">مرحبا</p>\n</div>",
        ),
        (
            "<div title=\"a dir=&quot;ltr&quot;\"><p>مرحبا</p></div>",
            "<div title=\"a dir=&quot;ltr&quot;\"><p dir=\"auto\">مرحبا</p></div>",
        ),
        (
            "<p title=\"a dir=&quot;ltr&quot;\">مرحبا</p>",
            "<p title=\"a dir=&quot;ltr&quot;\" dir=\"auto\">مرحبا</p>",
        ),
        (
            "<div title='a dir=\"ltr\"'>\n\nمرحبا\n\n</div>",
            "<div title=\"a dir=&quot;ltr&quot;\">\n<p dir=\"auto\">مرحبا</p>\n</div>",
        ),
        (
            "<div title='a dir=\"ltr\"'><p>مرحبا</p></div>",
            "<div title=\"a dir=&quot;ltr&quot;\"><p dir=\"auto\">مرحبا</p></div>",
        ),
        (
            "<p title='a dir=\"ltr\"'>مرحبا</p>",
            "<p title=\"a dir=&quot;ltr&quot;\" dir=\"auto\">مرحبا</p>",
        ),
        (
            "<div title=\"a style=\"><table><tr><td>a</td></tr></table></div>",
            "<div title=\"a style=\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div title=\"a class=\"><table><tr><td>a</td></tr></table></div>",
            "<div title=\"a class=\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div title=\"a style=\" style=\"color: red\"><table><tr><td>a</td></tr></table></div>",
            "<div title=\"a style=\" style=\"color: red; overflow-x: auto;\" dir=\"ltr\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div title=\"a class=\" class=\"b\"><table><tr><td>a</td></tr></table></div>",
            "<div title=\"a class=\" class=\"b\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<pre title=\"a class=\"><code class=\"language-js\">a</code></pre>",
            "<pre title=\"a class=\" class=\"language-js\"><code class=\"language-js is-loaded\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<pre title=\"a class=\" class=\"b\"><code class=\"language-js\">a</code></pre>",
            "<pre title=\"a class=\" class=\"b language-js\"><code class=\"language-js is-loaded\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<pre title=\"a class=\" class=\"language-css b\"><code class=\"language-js\">a</code></pre>",
            "<pre title=\"a class=\" class=\"b language-js\"><code class=\"language-js is-loaded\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<pre><code title=\"a class=\" class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\"><code title=\"a class=\" class=\"language-js is-loaded\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<pre><code title=\"a class=language-css\">a</code></pre>",
            "<pre><code title=\"a class=language-css\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<pre><code title=\"language-css is-loaded\">a</code></pre>",
            "<pre><code title=\"language-css is-loaded\">a</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<table><tr><td class=\"callout\" title=\"a class=\">a</td></tr></table>",
            "<table><tbody><tr><td class=\"callout\" title=\"a class=\" dir=\"auto\">a</td></tr></tbody></table>",
        ),
        (
            "<div title=\"a class=callout\" class=\"b\"><table><tr><td>a</td></tr></table></div>",
            "<div title=\"a class=callout\" class=\"b\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
    ] {
        let page = page(source, false);
        assert_eq!(sorted(&page), sorted(expected), "{source:?}\n{page}");
    }
}

/// White space that does not count in a scheme, U+FEFF, which does, and posters. Captured, but not in the corpus yet.
#[test]
fn programs_in_html() {
    for (source, expected) in [
        (
            "<video poster=\"data:image/png,a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<video poster=\"a.png\"></video>",
            "<p dir=\"auto\"><video poster=\"a.png\"></video></p>",
        ),
        (
            "<video poster=\"data:text/html,a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<a href=\"java\u{a0}script:a\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"java\u{a0}script:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"java\u{a0}script:a\">a</blockquote>",
            "<blockquote dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"java\u{a0}script:a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<img srcset=\"java\u{a0}script:a 2x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\"as\u{a0}cript:a\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"as\u{a0}cript:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"as\u{a0}cript:a\">a</blockquote>",
            "<blockquote dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"as\u{a0}cript:a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<img srcset=\"as\u{a0}cript:a 2x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\"ascript\u{a0}:a\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"ascript\u{a0}:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"ascript\u{a0}:a\">a</blockquote>",
            "<blockquote dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"ascript\u{a0}:a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<img srcset=\"ascript\u{a0}:a 2x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\"da\u{a0}ta:a\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"da\u{a0}ta:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"da\u{a0}ta:a\">a</blockquote>",
            "<blockquote dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"da\u{a0}ta:a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<img srcset=\"da\u{a0}ta:a 2x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\"java\u{200b}script:a\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"java\u{200b}script:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"java\u{200b}script:a\">a</blockquote>",
            "<blockquote dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"java\u{200b}script:a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<img srcset=\"java\u{200b}script:a 2x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\"java\u{3000}script:a\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"java\u{3000}script:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"java\u{3000}script:a\">a</blockquote>",
            "<blockquote dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"java\u{3000}script:a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<img srcset=\"java\u{3000}script:a 2x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\"java\u{feff}script:a\">a</a>",
            "<p dir=\"auto\"><a href=\"java\u{feff}script:a\" target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"java\u{feff}script:a\">",
            "<img src=\"java\u{feff}script:a\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"java\u{feff}script:a\">a</blockquote>",
            "<blockquote cite=\"java\u{feff}script:a\" dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"java\u{feff}script:a\"></video>",
            "<p dir=\"auto\"><video poster=\"java\u{feff}script:a\"></video></p>",
        ),
        (
            "<img srcset=\"java\u{feff}script:a 2x\">",
            "<img srcset=\"java\u{feff}script:a 2x\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\"java script:a\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<img src=\"java script:a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<blockquote cite=\"java script:a\">a</blockquote>",
            "<blockquote dir=\"auto\">a</blockquote>",
        ),
        (
            "<video poster=\"java script:a\"></video>",
            "<p dir=\"auto\"><video></video></p>",
        ),
        (
            "<img srcset=\"java script:a 2x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
    ] {
        let page = page(source, false);
        assert_eq!(sorted(&page), sorted(expected), "{source:?}\n{page}");
    }
}

/// The link that stands for a frame leads nowhere if the frame has a program.
#[test]
fn frames_with_programs() {
    for address in [
        "javascript:b",
        "java\u{a0}script:b",
        "DATA:text/html,b",
        " vbscript:b",
    ] {
        let page = page(&format!("a <iframe src=\"{address}\"></iframe>"), false);
        let shown = address.trim_matches(' ').replace('\u{a0}', "&nbsp;");
        assert_eq!(
            page,
            format!(
                "<p dir=\"auto\">a <a class=\"external-link\" target=\"_blank\" rel=\"noopener nofollow\">{shown}</a></p>"
            )
        );
    }
}

/// Code of Markdown has its button already. Captured, but not in the corpus yet.
#[test]
fn code_of_markdown_beside_html() {
    for (source, expected) in [
        (
            "<b>a</b>\n\n```js\nb\n```",
            "<p dir=\"auto\"><b>a</b></p>\n<pre class=\"language-js\"><code class=\"language-js is-loaded\">b\n</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<b>a</b>\n\n```\nb\n```",
            "<p dir=\"auto\"><b>a</b></p>\n<pre><code>b\n</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<b>a</b>\n\n    b",
            "<p dir=\"auto\"><b>a</b></p>\n<pre><code>b\n</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "<div>a</div>\n\n```js\nb\n```\n\n<pre><code>c</code></pre>",
            "<div>a</div>\n<pre class=\"language-js\"><code class=\"language-js is-loaded\">b\n</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>\n<pre><code>c</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>",
        ),
        (
            "> <b>a</b>\n>\n> ```js\n> b\n> ```",
            "<blockquote dir=\"auto\">\n<p><b>a</b></p>\n<pre class=\"language-js\"><code class=\"language-js is-loaded\">b\n</code><button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button></pre>\n</blockquote>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// An element with a table and nothing else scrolls, and it and the cells have a direction. Captured, but not in the corpus yet.
#[test]
fn tables_alone_in_an_element() {
    for (source, expected) in [
        (
            "<div><table><tr><td>a</td></tr></table></div><table><tr><td>a</td></tr></table>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div><table><tbody><tr><td>a</td></tr></tbody></table>",
        ),
        (
            "<div><table><tr><td>a</td></tr></table></div><div>b</div><table><tr><td>a</td></tr></table>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div><div>b</div><table><tbody><tr><td>a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td>a</td></tr></table><div><table><tr><td>a</td></tr></table></div><table><tr><td>a</td></tr></table>",
            "<table><tbody><tr><td>a</td></tr></tbody></table><div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div><table><tbody><tr><td>a</td></tr></tbody></table>",
        ),
        (
            "<div><table><tr><td>a</td></tr></table></div><div><table><tr><td>a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div><div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>a</td></tr></table></div><div><table><tr><td>a</td></tr></table>b</div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div><div><table><tbody><tr><td>a</td></tr></tbody></table>b</div>",
        ),
        (
            "<div><table><tr><td>a</td><td>ב</td></tr></table></div><table><tr><td>a</td></tr></table>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td><td dir=\"rtl\">ב</td></tr></tbody></table></div><table><tbody><tr><td>a</td></tr></tbody></table>",
        ),
        (
            "<div><table><tr><td>1</td><td>2</td><td>ב</td><td>a</td></tr></table></div>",
            "<div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\">2</td><td dir=\"rtl\">ב</td><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<table><tr><td>1</td><td>2</td><td>ב</td><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\">2</td><td dir=\"rtl\">ב</td><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td><table><tr><td>1</td><td>2</td><td>ב</td><td>a</td></tr></table></td><td>3</td><td>c</td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\">2</td><td dir=\"rtl\">ב</td><td dir=\"ltr\">a</td></tr></tbody></table></td><td dir=\"auto\">3</td><td dir=\"ltr\">c</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td><table><tr><td>1</td><td>2</td><td>ב</td><td>a</td></tr></table></td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\">2</td><td dir=\"rtl\">ב</td><td dir=\"ltr\">a</td></tr></tbody></table></td></tr></tbody></table>",
        ),
        (
            "<div><table><tr><td><table><tr><td>1</td><td>2</td><td>ב</td><td>a</td></tr></table></td></tr></table></div>",
            "<div dir=\"rtl\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\">2</td><td dir=\"rtl\">ב</td><td dir=\"ltr\">a</td></tr></tbody></table></td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td><table><tr><td>1</td><td>2</td><td>ב</td><td>a</td></tr></table></td><td>c</td></tr></table></div>",
            "<div dir=\"rtl\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\">2</td><td dir=\"rtl\">ב</td><td dir=\"ltr\">a</td></tr></tbody></table></td><td dir=\"ltr\">c</td></tr></tbody></table></div>",
        ),
        (
            "<table><tr><td><table><tr><td>1</td><td>a</td></tr></table></td><td>c</td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"ltr\">a</td></tr></tbody></table></td><td dir=\"ltr\">c</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td><table><tr><td>1</td><td>2</td></tr></table></td><td>c</td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\">2</td></tr></tbody></table></td><td dir=\"ltr\">c</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td><table><tr><td></td><td>ב</td></tr></table></td><td>c</td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\"></td><td dir=\"rtl\">ב</td></tr></tbody></table></td><td dir=\"ltr\">c</td></tr></tbody></table>",
        ),
        (
            "<div><table><tr><td>1</td><td>a</td></tr></table></div>",
            "<div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td></td><td>a</td></tr></table></div>",
            "<div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\"></td><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td></td></tr><tr><td>a</td></tr></table></div>",
            "<div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\"></td></tr><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<table><tr><td><div><table><tr><td>1</td><td>ב</td></tr></table></div></td><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"rtl\"><div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"rtl\">ב</td></tr></tbody></table></div></td><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td><table><tr><td>1</td><td><table><tr><td>2</td><td>ב</td></tr></table></td></tr></table></td><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">2</td><td dir=\"rtl\">ב</td></tr></tbody></table></td></tr></tbody></table></td><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td>x<table><tr><td>1</td><td>ב</td></tr></table></td><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"ltr\">x<table><tbody><tr><td dir=\"auto\">1</td><td dir=\"rtl\">ב</td></tr></tbody></table></td><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td><b></b><table><tr><td>1</td><td>ב</td></tr></table></td><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"rtl\"><b></b><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"rtl\">ב</td></tr></tbody></table></td><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td dir=\"rtl\"><table><tr><td>1</td><td>a</td></tr></table></td></tr></table>",
            "<table><tbody><tr><td dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"ltr\">a</td></tr></tbody></table></td></tr></tbody></table>",
        ),
        (
            "<table><tr><td><table><tr><td>1</td><td>ב</td></tr></table><br></td><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"rtl\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"rtl\">ב</td></tr></tbody></table><br></td><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<div><table><tr><td><div><table><tr><td>1</td><td>ב</td></tr></table></div></td></tr></table></div>",
            "<div dir=\"rtl\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"rtl\"><div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"rtl\">ב</td></tr></tbody></table></div></td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<li><table><tr><td>a</td></tr></table></li>",
            "<li dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></li>",
        ),
        (
            "<h2><table><tr><td>a</td></tr></table></h2>",
            "<h2 dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></h2>",
        ),
        (
            "<details><table><tr><td>a</td></tr></table></details>",
            "<details dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></details>",
        ),
        (
            "<ul><table><tr><td>a</td></tr></table></ul>",
            "<ul dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></ul>",
        ),
        (
            "<pre><table><tr><td>a</td></tr></table></pre>",
            "<pre dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></pre>",
        ),
        (
            "<div><table><tr><td>a</td></tr></table> </div>",
            "<div><table><tbody><tr><td>a</td></tr></tbody></table> </div>",
        ),
        (
            "<div>\n<table><tr><td>a</td></tr></table></div>",
            "<div>\n<table><tbody><tr><td>a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>a</td></tr></table><table><tr><td>a</td></tr></table></div>",
            "<div><table><tbody><tr><td>a</td></tr></tbody></table><table><tbody><tr><td>a</td></tr></tbody></table></div>",
        ),
        (
            "<div>a<table><tr><td>a</td></tr></table></div>",
            "<div>a<table><tbody><tr><td>a</td></tr></tbody></table></div>",
        ),
        (
            "<div>&nbsp;<table><tr><td>a</td></tr></table></div>",
            "<div>&nbsp;<table><tbody><tr><td>a</td></tr></tbody></table></div>",
        ),
        (
            "<div><b></b><table><tr><td>a</td></tr></table></div>",
            "<div><b></b><table><tbody><tr><td>a</td></tr></tbody></table></div>",
        ),
        (
            "<div><!--a--><table><tr><td>a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><script></script><table><tr><td>a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><div><table><tr><td>a</td></tr></table></div></div>",
            "<div><div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div></div>",
        ),
        (
            "<div><span><table><tr><td>a</td></tr></table></span></div>",
            "<div><span dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></span></div>",
        ),
        (
            "<div><table></table></div>",
            "<div style=\"overflow-x: auto;\"><table></table></div>",
        ),
        (
            "<div><table> </table></div>",
            "<div style=\"overflow-x: auto;\"><table> </table></div>",
        ),
        (
            "<div><table><tr><td></td></tr></table></div>",
            "<div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\"></td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>\u{5d0}</td></tr></table></div>",
            "<div dir=\"rtl\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"rtl\">\u{5d0}</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>\u{5d0}</td><td>a</td></tr></table></div>",
            "<div dir=\"rtl\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"rtl\">\u{5d0}</td><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><th>a</th></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><th dir=\"ltr\">a</th></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>1</td></tr></table></div>",
            "<div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>1</td><td>b</td></tr></table></div>",
            "<div dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"auto\">1</td><td dir=\"ltr\">b</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>a</td><td>1</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td><td dir=\"auto\">1</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td>a<table><tr><td>b</td></tr></table></td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a<table><tbody><tr><td dir=\"ltr\">b</td></tr></tbody></table></td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td><table><tr><td>b</td></tr></table></td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">b</td></tr></tbody></table></td></tr></tbody></table></div>",
        ),
        (
            "<div><table>b<tr><td>a</td></tr></table></div>",
            // The text moves before the table, as in a browser.
            "<div>b<table><tbody><tr><td>a</td></tr></tbody></table></div>",
        ),
        (
            "<table><tr><td dir=\"auto\">a",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<div><table><tr><td dir=\"rtl\">a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table dir=\"rtl\"><tr><td>a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table dir=\"rtl\"><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><caption>a</caption></table></div>",
            "<div style=\"overflow-x: auto;\"><table><caption>a</caption></table></div>",
        ),
        (
            "<div><table><tr><td class=\"callout\">a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td class=\"callout\" dir=\"auto\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td><p>a</p></td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\"><p>a</p></td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td><p dir=\"rtl\">a</p></td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\"><p dir=\"rtl\">a</p></td></tr></tbody></table></div>",
        ),
        (
            "<div><table><tr><td><li>a</li></td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\"><li>a</li></td></tr></tbody></table></div>",
        ),
        (
            "<div dir=\"rtl\"><table><tr><td>a</td></tr></table></div>",
            "<div dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div class=\"callout\"><table><tr><td>a</td></tr></table></div>",
            "<div class=\"callout\" dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div class=\"callout\" dir=\"rtl\"><table><tr><td>a</td></tr></table></div>",
            "<div class=\"callout\" dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div class=\"x\" id=\"y\"><table><tr><td>a</td></tr></table></div>",
            "<div class=\"x\" id=\"y\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<h2 dir=\"rtl\"><table><tr><td>a</td></tr></table></h2>",
            "<h2 dir=\"auto\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></h2>",
        ),
        (
            "<div align=\"center\"><table><tr><td>a</td></tr></table></div>",
            "<div align=\"center\" dir=\"ltr\" style=\"overflow-x: auto;\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<div style=\"\"><table><tr><td>a</td></tr></table></div>",
            "<div style=\"overflow-x: auto;\" dir=\"ltr\"><table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table></div>",
        ),
        (
            "<table><tr><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td>a</td></tr></table>\n<x>",
            "<table><tbody><tr><td>a</td></tr></tbody></table>\n",
        ),
        (
            "<table><tr><td>a</td></tr></table><x>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td>a</td></tr></table>\n",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td>a</td></tr></table>\n\na",
            "<table><tbody><tr><td>a</td></tr></tbody></table>\n<p dir=\"auto\">a</p>",
        ),
        (
            "<table><tr><td>a</td></tr></table>\n<!--a-->",
            "<table><tbody><tr><td>a</td></tr></tbody></table>\n",
        ),
        (
            "<!--a--><table><tr><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<!--a-->\n\n<table><tr><td>a</td></tr></table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<x>\n<table><tr><td>a</td></tr></table>",
            "\n<table><tbody><tr><td>a</td></tr></tbody></table>",
        ),
        (
            "> <table><tr><td>a</td></tr></table>",
            "<blockquote dir=\"auto\">\n<table><tbody><tr><td>a</td></tr></tbody></table>\n</blockquote>",
        ),
        (
            "- <table><tr><td>a</td></tr></table>",
            "<ul>\n<li dir=\"auto\">\n<table><tbody><tr><td>a</td></tr></tbody></table>\n</li>\n</ul>",
        ),
        (
            "<details><summary>s</summary><table><tr><td>a</td></tr></table></details>",
            "<details><summary>s</summary><table><tbody><tr><td>a</td></tr></tbody></table></details>",
        ),
        (
            "<center>\n<table><tr><td>a</td></tr></table>\n</center>",
            "<center>\n<table><tbody><tr><td>a</td></tr></tbody></table>\n</center>",
        ),
        (
            "<div>\n\n|a|\n|-|\n\n</div>",
            "<div>\n<table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n</table>\n</div>",
        ),
        (
            "<table><tr><td>\n\n|a|\n|-|\n\n</td></tr></table>",
            "<table><tbody><tr><td dir=\"ltr\">\n<table>\n<thead>\n<tr>\n<th dir=\"ltr\">a</th>\n</tr>\n</thead>\n</table>\n</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td>a</td></tr></table>\n\n[^1]: a",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
    ] {
        let page = page(source, false);
        assert_eq!(sorted(&page), sorted(expected), "{source:?}\n{page}");
    }
    // By the same rule, with what stays of the styles.
    let table = "<table><tr><td>a</td></tr></table>";
    for (style, expected) in [
        ("color: red", "color: red; overflow-x: auto;"),
        ("color: red;", "color: red; overflow-x: auto;"),
        (
            "color: red; position: fixed",
            "color: red; overflow-x: auto;",
        ),
        ("overflow: hidden", "overflow-x: auto;"),
    ] {
        let page = page(&format!("<div style=\"{style}\">{table}</div>"), false);
        let start = format!("<div style=\"{expected}\" dir=\"ltr\"><table>");
        assert!(page.starts_with(&start), "{page}");
    }
    let found = page(&format!("<h2><li>{table}</li></h2>"), false);
    assert!(
        found.contains("<li style=\"overflow-x: auto;\" dir=\"ltr\">"),
        "{found}"
    );
}

/// `COPY` is the button that copies code.
fn page_with_button(source: &str) -> String {
    let mut page = page(source, false);
    while let Some((before, rest)) = page.split_once("<button class=\"copy") {
        page = format!("{before}COPY{}", rest.split_once("</button>").unwrap().1);
    }
    page
}

/// The cells of a table have directions if nothing is beside it, and what a browser has not in the body is nothing.
#[test]
fn tables_behind_html_that_leaves_nothing() {
    let page =
        |before: &str, after: &str| page(&format!("{before}\n\n|a|\n|-|\n|\u{5d1}|{after}"), false);
    for before in [
        "<!-- a --><!-- b -->",
        "<!-- a -->\n<!-- b -->",
        "<!-- a -->\n\n<!-- b -->",
        "<!DOCTYPE html>",
        "<?a?>",
        "<script>a</script>",
        "<style>a</style>",
        "</b>",
        "</div>",
        "<!-- a --> ",
        "<!-- a -->\n\n%%\nb\n%%",
        "[x]: y\n\n<!-- a -->",
        "<!-- a -->\n\n[x]: y",
        "<!-- a -->\n\n^id",
        "<!---->",
        "<!-->",
        "<!--->",
        "</p>",
        "<link href=\"a\">",
        "<meta name=\"a\">",
        "<title>a</title>",
        "<html>",
        "<head></head>",
        "<base href=\"a\">",
        "<![CDATA[a]]>",
        "<!a>",
    ] {
        let page = page(before, "");
        assert!(page.starts_with("<table>"), "{page}");
        assert!(page.contains("<th dir=\"ltr\">a</th>"), "{page}");
        assert!(page.contains("<td dir=\"rtl\">\u{5d1}</td>"), "{page}");
        assert_eq!(page, self::page("|a|\n|-|\n|\u{5d1}|", false), "{before:?}");
    }
    for before in [
        "<b></b>",
        "<!-- a -->&nbsp;",
        "<!-- a -->b",
        "%%b%%\n<!-- a -->",
        "<!-- a -->\n%%b%%",
        "<form></form>",
        "<form>",
        "</br>",
        "<x></x>",
        "<x>",
        "<body>",
        "<template>a</template>",
        "<noscript>a</noscript>",
        "<object></object>",
        "<select></select>",
        "<wbr>",
        "<span></span>",
        "<iframe></iframe>",
        "<tr>",
        "<td>",
        "<!-- a -->\n\n<!-- c --> <b></b>",
        " <!-- a -->",
    ] {
        let page = page(before, "");
        assert!(page.contains("<th>a</th>"), "{before:?}: {page}");
    }
    for after in ["\n<!-- b -->", "\n\nb", "\n\n%%b%%", "[^1]\n\n[^1]: b"] {
        let page = page("<!-- a -->", after);
        assert!(page.contains("<th>a</th>"), "{after:?}: {page}");
    }
}

/// The buttons in a code with a language go again, so they do not make the page too long.
#[test]
fn buttons_count_only_where_they_stay() {
    let write = |note: &str| {
        let options = Options {
            most_html: 20_000,
            ..Options::default()
        };
        write(&parse(note).unwrap(), "a.md", &options, &NoFiles)
    };
    let code = "<pre><code>a</code></pre>".repeat(100);
    assert_eq!(write(&code), Err(Refusal::TooMuchHtml));
    let page = write(&format!("<div><code class=language-js>{code}</code></div>"));
    let expected = format!(
        "<code class=\"language-js is-loaded\">{}</code>",
        "a".repeat(100)
    );
    assert_eq!(page.unwrap(), format!("<div>{expected}</div>"));
}

/// The start of the paragraph is in the comment. Its end does nothing before the body, and later it makes an empty one.
#[test]
fn comments_that_end_in_a_paragraph() {
    let empty = "<p dir=\"auto\"></p>";
    for (note, expected) in [
        (
            "<!-- a --> <!-- b\n\n-->\n\nc",
            "<p dir=\"auto\">c</p>".to_owned(),
        ),
        (
            "<!-- a --><!-- b\n\n*c* -->\n\ne",
            "<p dir=\"auto\">e</p>".to_owned(),
        ),
        ("<!-- a --> <!-- b\n\n--> c", format!("c{empty}")),
        (
            "<!-- a --> <!-- b\n\nc --> d\n\ne",
            format!("d{empty}\n<p dir=\"auto\">e</p>"),
        ),
        ("<!-- a --> <!-- b\n\nc", String::new()),
    ] {
        assert_eq!(page(note, false), expected, "{note:?}");
    }
}

/// Two texts that come together stay what they were, also if they would be an entity then.
#[test]
fn texts_around_what_goes_are_no_entities() {
    for (text, expected) in [
        ("<div>&<x>lt;</x></div>", "<div>&amp;lt;</div>"),
        ("<div><<x>b></x></div>", "<div>&lt;b></div>"),
        ("<div>&<!-- c -->lt;</div>", "<div>&amp;lt;</div>"),
        ("<div>&lt<!-- c -->;</div>", "<div>&lt;;</div>"),
        ("<div>&notit<x>;</x></div>", "<div>&not;it;</div>"),
        (
            "<div>&#<x>65;</x> &#6<x>5;</x> &hellip<x>;</x> &notin<x>;</x></div>",
            "<div>&amp;#65; &#6;5; &amp;hellip; &not;in;</div>",
        ),
        ("<div>&<b>lt;</b></div>", "<div>&amp;<b>lt;</b></div>"),
        ("<div>a&b & c</div>", "<div>a&b & c</div>"),
    ] {
        assert_eq!(page(text, false), expected, "{text:?}");
    }
}

/// Obsidian colours the text of the code, and puts that there instead of all that the note has in it.
#[test]
fn code_with_a_language_has_only_text() {
    for (text, page) in [
        (
            "<pre><code class=\"language-js\"><b>a</b></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">a<br>b<!-- c --></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">ab</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">&lt;b&gt; <i>c</i></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">&lt;b&gt; c</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">&nbsp;&amp;nbsp;<b>a</b></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\"> &amp;nbsp;a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">&nbsp;a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\"> a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\"><b></b></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\"><b></b></code>COPY</pre>",
        ),
        (
            "a <code class=\"language-js\"><b> </b></code>",
            "<p dir=\"auto\">a <code class=\"language-js is-loaded\"> </code></p>",
        ),
        (
            "a <code class=\"language-js\">*b* [[c]] `d`</code> *e*",
            "<p dir=\"auto\">a <code class=\"language-js is-loaded\">b c d</code> <em>e</em></p>",
        ),
        (
            "<pre><code class=\"language-js\"><table><tr><td>a</td></tr></table></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\" style=\"overflow-x: auto;\" dir=\"ltr\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">a</code></pre>\n<pre><code><b>a</b></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>\n<pre><code><b>a</b></code>COPY</pre>",
        ),
        (
            "<code class=\"language-js\">a<code class=\"language-js\"><b>b</b></code></code><b>c</b>",
            "<p dir=\"auto\"><code class=\"language-js is-loaded\">ab</code><b>c</b></p>",
        ),
        (
            "<pre class=\"language-js\"><code><b>a</b></code></pre>",
            "<pre class=\"language-js\"><code><b>a</b></code>COPY</pre>",
        ),
        (
            "<samp class=\"language-js\"><b>a</b></samp>",
            "<p dir=\"auto\"><samp class=\"language-js\"><b>a</b></samp></p>",
        ),
        (
            "<samp class=\"language-js is-loaded\"><b>a</b></samp><code>b</code>",
            "<p dir=\"auto\"><samp class=\"language-js is-loaded\"><b>a</b></samp><code>b</code></p>",
        ),
        (
            "<pre><code class=\"language-js\">&<b>amp;</b></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">&amp;amp;</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">&#<b>65;</b></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">&amp;#65;</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">&#160;a&nbsp</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\"> a </code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js is-loaded\"><b>a</b></code></pre>",
            "<pre><code class=\"language-js is-loade&#100;\"><b>a</b></code>COPY</pre>",
        ),
        (
            "a <code class=\"language-js is-loaded\"><b>a</b>&nbsp;b</code>",
            "<p dir=\"auto\">a <code class=\"language-js is-loade&#100;\"><b>a</b>&nbsp;b</code></p>",
        ),
        (
            "<pre><code class=\"is-loaded language-JS\"><b>a</b></code></pre>",
            "<pre><code class=\"is-loaded language-JS\"><b>a</b></code>COPY</pre>",
        ),
        (
            "<pre class=\"language-css\"><code class=\"language-js is-loaded\">a</code></pre>",
            "<pre class=\"language-css\"><code class=\"language-js is-loade&#100;\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js Is-Loaded\"><b>a</b></code></pre>",
            "<pre class=\"language-js\"><code class=\"Is-Loaded language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "a <code class=\"language-js\">\u{a0}b</code>",
            "<p dir=\"auto\">a <code class=\"language-js is-loaded\"> b</code></p>",
        ),
        (
            "<pre><code class=\"language-js\">\u{a0}a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\"> a</code>COPY</pre>",
        ),
        (
            "<div><code class=language-js>a&#13;b&#0;c</code></div>",
            "<div><code class=\"language-js is-loaded\">a\nb\u{fffd}c</code></div>",
        ),
        (
            "<div><code class=language-js>&#13;&#10;</code></div>",
            "<div><code class=\"language-js is-loaded\">\n</code></div>",
        ),
        (
            "<div><code class=language-js>a&#xD;&#xA;&#13;b&#0;</code></div>",
            "<div><code class=\"language-js is-loaded\">a\n\nb\u{fffd}</code></div>",
        ),
        (
            "<div><code class=language-js>&#13;<b>&#10;</b>a&#13;<b>b</b>\nc</code></div>",
            "<div><code class=\"language-js is-loaded\">\na\nb\nc</code></div>",
        ),
    ] {
        assert_eq!(page_with_button(text), page, "{text:?}");
    }
}

/// Captured, but not in the corpus yet.
#[test]
fn languages_of_code_in_html() {
    for (source, expected) in [
        (
            "<pre><code class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre class=\"x\"><code class=\"language-js\">a</code></pre>",
            "<pre class=\"x language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre class=\"language-x\"><code class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre class=\"language-js\"><code class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre class=\"language-js\"><code>a</code></pre>",
            "<pre class=\"language-js\"><code>a</code>COPY</pre>",
        ),
        (
            "<pre class=\"language-js\">a</pre>",
            "<pre class=\"language-js\">a</pre>",
        ),
        (
            "<code class=\"language-js\">a</code>",
            "<p dir=\"auto\"><code class=\"language-js is-loaded\">a</code></p>",
        ),
        (
            "<code class=\"language-zzz\">a</code>",
            "<p dir=\"auto\"><code class=\"language-zzz is-loaded\">a</code></p>",
        ),
        (
            "<pre><code class=\"language-zzz\">a</code></pre>",
            "<pre class=\"language-zzz\"><code class=\"language-zzz is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<code class=\"js\">a</code>",
            "<p dir=\"auto\"><code class=\"js\">a</code></p>",
        ),
        (
            "<pre><code class=\"js\">a</code></pre>",
            "<pre><code class=\"js\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"lang-js\">a</code></pre>",
            "<pre><code class=\"lang-js\">a</code>COPY</pre>",
        ),
        (
            "<code class=\"lang-js\">a</code>",
            "<p dir=\"auto\"><code class=\"lang-js\">a</code></p>",
        ),
        (
            "<pre><code class=\"x language-js y\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"x y language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js language-css\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"LANGUAGE-JS\">a</code></pre>",
            "<pre><code class=\"LANGUAGE-JS\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-JS\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-\">a</code></pre>",
            "<pre class=\"language-none\"><code class=\"language- language-none is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><b><code class=\"language-js\">a</code></b></pre>",
            "<pre><b><code class=\"language-js is-loaded\">a</code></b></pre>",
        ),
        (
            "<pre>x<code class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\">x<code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">a</code>x</pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>xCOPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\">a</code><code class=\"language-css\">b</code></pre>",
            "<pre class=\"language-css\"><code class=\"language-js is-loaded\">a</code><code class=\"language-css is-loaded\">b</code>COPY</pre>",
        ),
        (
            "<pre><code>b</code><code class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\"><code>b</code><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<div class=\"language-js\"><code>a</code></div>",
            "<div class=\"language-js\"><code>a</code></div>",
        ),
        (
            "<div><code class=\"language-js\">a</code></div>",
            "<div><code class=\"language-js is-loaded\">a</code></div>",
        ),
        (
            "<pre class=\"language-js\"><b>a</b></pre>",
            "<pre class=\"language-js\"><b>a</b></pre>",
        ),
        (
            "<pre id=\"x\"><code class=\"language-js\" id=\"y\">a</code></pre>",
            "<pre id=\"x\" class=\"language-js\"><code class=\"language-js is-loaded\" id=\"y\">a</code>COPY</pre>",
        ),
        (
            "<div class=\"language-js\">a</div>",
            "<div class=\"language-js\">a</div>",
        ),
        (
            "<b class=\"language-js\">a</b>",
            "<p dir=\"auto\"><b class=\"language-js\">a</b></p>",
        ),
        (
            "<div class=\"language-js\"><pre><code>a</code></pre></div>",
            "<div class=\"language-js\"><pre><code>a</code>COPY</pre></div>",
        ),
        (
            // A browser drops the line ending.
            "<pre>\n<code class=\"language-js\">a</code></pre>",
            "<pre class=\"language-js\">\n<code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js\"></code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\"></code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-js x\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"x language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\" language-js \">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"language-js is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"language-c++\">a</code></pre>",
            "<pre class=\"language-none\"><code class=\"language-c++ language-none is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"a-language-js\">a</code></pre>",
            "<pre class=\"language-none\"><code class=\"a-language-js language-none is-loaded\">a</code>COPY</pre>",
        ),
        (
            "<div class=\"language-js\"><p><code>a</code></p></div>",
            "<div class=\"language-js\"><p dir=\"auto\"><code>a</code></p></div>",
        ),
        (
            "<p class=\"language-js\"><code>a</code></p>",
            "<p class=\"language-js\" dir=\"auto\"><code>a</code></p>",
        ),
        (
            "a <code class=\"language-js\">b</code>",
            "<p dir=\"auto\">a <code class=\"language-js is-loaded\">b</code></p>",
        ),
        (
            "<pre><span class=\"language-js\"><code>a</code></span></pre>",
            "<pre><span class=\"language-js\"><code>a</code></span></pre>",
        ),
        (
            "<samp class=\"language-js\">a</samp>",
            "<p dir=\"auto\"><samp class=\"language-js\">a</samp></p>",
        ),
        (
            "<pre><code class=\"nohighlight\">a</code></pre>",
            "<pre><code class=\"nohighlight\">a</code>COPY</pre>",
        ),
        (
            "<pre><code class=\"no-highlight language-js\">a</code></pre>",
            "<pre class=\"language-js\"><code class=\"no-highlight language-js is-loaded\">a</code>COPY</pre>",
        ),
    ] {
        assert_eq!(page_with_button(source), expected, "{source:?}");
    }
}

/// Captured, but not in the corpus yet.
#[test]
fn sources_of_pictures() {
    for (source, expected) in [
        (
            "<picture><source srcset=\"b.png\" media=\"(prefers-color-scheme: dark)\"><img src=\"c.png\"></picture>",
            "<p dir=\"auto\"><picture><source srcset=\"b.png\" media=\"(prefers-color-scheme: dark)\"><img src=\"c.png\" referrerpolicy=\"no-referrer\"></picture></p>",
        ),
        (
            "<picture><source srcset=\"https://a.b/c 2x, https://a.b/d 1x\" media=\"print\"><img src=\"https://a.b/c\"></picture>",
            "<p dir=\"auto\"><picture><source srcset=\"https://a.b/c 2x, https://a.b/d 1x\" media=\"print\"><img src=\"https://a.b/c\" referrerpolicy=\"no-referrer\"></picture></p>",
        ),
        (
            "<source media=\"print\" srcset=\"b.png\">",
            "<source media=\"print\" srcset=\"b.png\">",
        ),
        (
            "<video><source src=\"a.mp4\" media=\"print\"></video>",
            "<p dir=\"auto\"><video><source src=\"a.mp4\" media=\"print\"></video></p>",
        ),
        (
            "<picture><source srcset=\"a.png\"><img></picture>",
            "<p dir=\"auto\"><picture><source srcset=\"a.png\"><img referrerpolicy=\"no-referrer\"></picture></p>",
        ),
        (
            "<picture><source SRCSET=\" b.png \" MEDIA=\" print \"><img></picture>",
            "<p dir=\"auto\"><picture><source srcset=\"b.png\" media=\"print\"><img referrerpolicy=\"no-referrer\"></picture></p>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
    for source in [
        "<source srcset=\"a.png 1x, javascript:a 2x\">",
        "<source media=\"url('a')\">",
    ] {
        assert_eq!(page(source, false), "<source>", "{source:?}");
    }
}

/// It ends at the first `-->`, also in what the writer wrote, where that is `--&gt;`. Captured, but not in the corpus yet.
#[test]
fn comments_that_go_on_over_blank_lines() {
    for (source, expected) in [
        (
            "<div>\n<!-- b\n\nc --> w1\n</div>\n\nw2 w3",
            "<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p dir=\"auto\">w2 w3</p>",
        ),
        (
            "<!-- b\n\nc --> w1\n\nw2 w3",
            "w1\n<p dir=\"auto\">w2 w3</p>",
        ),
        (
            "> <div>\n> <!-- b\n> \n> c --> w1\n> </div>\n> \n> w2 w3\n\nw4",
            "<blockquote dir=\"auto\">\n<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p>w2 w3</p>\n</blockquote>\n<p dir=\"auto\">w4</p>",
        ),
        (
            "- <div>\n  <!-- b\n\n  c --> w1\n  </div>\n\n  w2 w3\n- w4\n\nw5",
            "<ul>\n<li dir=\"auto\">\n<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p>w2 w3</p>\n</li>\n<li dir=\"auto\">\n<p>w4</p>\n</li>\n</ul>\n<p dir=\"auto\">w5</p>",
        ),
        (
            "<div>\n<!-- b\n\nw6\n\n# w7\n\nc --> w1\n</div>\n\nw2 w3",
            "<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p dir=\"auto\">w2 w3</p>",
        ),
        (
            "<div>\n<!-- b\n\nc --!> w1\n</div>\n\nw2 w3",
            "<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p dir=\"auto\">w2 w3</p>",
        ),
        ("<!-- b\n\nc --!> w1\n\nw2 w3", "w1\n\nw2 w3"),
        (
            "> <div>\n> <!-- b\n> \n> c --!> w1\n> </div>\n> \n> w2 w3\n\nw4",
            "<blockquote dir=\"auto\">\n<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p>w2 w3</p>\n</blockquote>\n<p dir=\"auto\">w4</p>",
        ),
        (
            "- <div>\n  <!-- b\n\n  c --!> w1\n  </div>\n\n  w2 w3\n- w4\n\nw5",
            "<ul>\n<li dir=\"auto\">\n<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p>w2 w3</p>\n</li>\n<li dir=\"auto\">\n<p>w4</p>\n</li>\n</ul>\n<p dir=\"auto\">w5</p>",
        ),
        (
            "<div>\n<!-- b\n\nw6\n\n# w7\n\nc --!> w1\n</div>\n\nw2 w3",
            "<div>\n w1<p dir=\"auto\"></p>\n</div>\n<p dir=\"auto\">w2 w3</p>",
        ),
        (
            "<div>\n<!-- b\n\nc -->d\n</div>",
            "<div>\nd<p dir=\"auto\"></p>\n</div>",
        ),
        (
            "<div><!-- b\n\n# c\n\nd --> e",
            "<div> e<p dir=\"auto\"></p></div>",
        ),
        (
            "<div><!-- b\n\n`c --> d` e",
            "<div> d e<p dir=\"auto\"></p></div>",
        ),
        (
            "<div><!-- b\n\n[c --> d](e) f",
            "<div> d f<p dir=\"auto\"></p></div>",
        ),
        (
            "<div><!-- b\n\nc --&gt; d",
            "<div> d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div><!-- b\n\nc ---> d",
            "<div> d<p dir=\"auto\"></p></div>",
        ),
        ("<div><!-- b\n\nc -*->* d", "<div></div>"),
        (
            "<div><!-- b\n\n<b>c --> d</b> e",
            "<div> d e<p dir=\"auto\"></p></div>",
        ),
        ("<div><!-- b --&gt; c --> d", "<div> d</div>"),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// A note goes on where something ends that goes over blank lines, whatever that is, and what it is in.
#[test]
fn what_is_behind_such_html_is_there() {
    let hidden = [
        ("<!-- b", "c -->"),
        ("<!-- b", "c --!>"),
        ("<!--b", "`c` *d* -->"),
        ("<!-- b", "[[c]] [d](e) -->"),
        ("<b title=\"b", "c\">"),
        ("<b title='b", "c'>"),
        ("<b title=b", "c>"),
        ("<b", "c>"),
        ("</b x", "c>"),
        ("<![CDATA[b", "c]]>"),
        ("<?b", "c?>"),
        ("<!X b", "c>"),
        ("<style>b", "c</style>"),
        ("<script>b", "c</script>"),
        ("<textarea>b", "c</textarea>"),
        ("<title>b", "c</title>"),
        ("<svg><style>b", "c</style></svg>"),
        ("<svg>b", "c</svg>"),
        ("<math>b", "c</math>"),
        ("<iframe>b", "c</iframe>"),
        ("<xmp>b", "c</xmp>"),
        ("<template>b", "c</template>"),
        ("<select>b", "c</select>"),
        ("<object>b", "c</object>"),
    ];
    let between = [
        "",
        "- d\n\n",
        "# d\n\n",
        "> d\n\n",
        "|d|\n|-|\n\n",
        "```\nd\n```\n\n",
    ];
    let containers = [
        ["", ""],
        ["> ", "> "],
        ["- ", "  "],
        ["> [!note]\n> ", "> "],
        ["a[^1]\n\n[^1]: ", "    "],
    ];
    for (start, end) in hidden {
        for between in between {
            // A heading has its text in a value, where a quote or a `>` can end something else.
            for [first, rest] in containers {
                let inside = format!(
                    "x1\n\n<div>\n{start}\n\n{between}{end} x2\n</div>\n\nx3\n\n# x4\n\n- x5"
                );
                let mut source = first.to_string() + &inside.replace('\n', &format!("\n{rest}"));
                source += "\n\nx6 y";
                let page = page(&source, false);
                for word in ["x1", "x3", "x4", "x5", "x6 y"] {
                    assert!(page.contains(word), "{word} of {source:?}\n{page}");
                }
                assert!(
                    between.contains('#') || page.contains("x2"),
                    "{source:?}\n{page}"
                );
            }
        }
    }
}

/// No block of a note goes because of HTML of the note that is before it and ends.
#[test]
fn no_block_goes_with_html_before_it() {
    let hidden = [
        "<!-- h\n\nh -->",
        "<!-- h\n\n- `h`\n- h -->",
        "<!-- h\n\n```\nh\n```\n\nh --!>",
        "<b title='h\n\nh'>",
        "<b\n\nclass=h>",
        "<![CDATA[h\n\nh]]>",
        "<?h\n\nh?>",
        "<!H h\n\nh>",
        "<style>h\n\nh</style>",
        "<script>h\n\n- h\n\nh</script>",
        "<iframe>h\n\nh</iframe>",
        "<textarea>h\n\nh</textarea>",
        "<title>h\n\nh</title>",
        "<svg><style>h\n\nh</style></svg>",
        "<noscript>h\n\nh</noscript>",
        "<template>h\n\nh</template>",
        "<button is=h>h\n\nh</button>",
    ];
    let blocks = [
        "@",
        "@ *@* `@`",
        "# @",
        "- @\n- @",
        "> @\n> @",
        "> [!note] @\n> @",
        "|@|@|\n|-|-|\n|@|@|",
        "```\n@\n```",
        "1. @\n\n   @",
        "<div>\n@\n\n@\n</div>",
    ];
    let mut state = 323_u32;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % below
    };
    for _ in 0..3000 {
        let mut inside = String::new();
        for _ in 0..=random(5) {
            if random(2) == 0 {
                let html = hidden[random(hidden.len())];
                let is_open = ["div", "section", "blockquote"][random(3)];
                inside += &format!("<{is_open}>\n{html}\n</{is_open}>\n\n");
            }
            inside += &(blocks[random(blocks.len())].to_string() + "\n\n");
        }
        let mut words = 0;
        let mut source = String::new();
        for part in inside.trim_end().split_inclusive('@') {
            source += &part.replace('@', &format!("w{words}w"));
            words += usize::from(part.ends_with('@'));
        }
        let [first, rest] = [["", ""], ["> ", "> "], ["- ", "  "]][random(3)];
        let source = first.to_string() + &source.replace('\n', &format!("\n{rest}")) + "\n\nlast";
        let page = page(&source, false);
        let mut from = 0;
        for word in (0..words)
            .map(|it| format!("w{it}w"))
            .chain(["last".into()])
        {
            let found = page[from..].find(&word);
            from += found.unwrap_or_else(|| panic!("{word} of {source:?}\n{page}"));
        }
    }
}

/// Captured, but not in the corpus yet, but for the direction in the value, which Obsidian adds later.
#[test]
fn tags_that_go_on_over_blank_lines() {
    let value = page("<div title='a\n\nb' >c", false);
    assert!(
        value.ends_with("b\">c<p dir=\"auto\"></p></div>"),
        "{value}"
    );
    // In HTML of the note itself it ends nothing.
    assert_eq!(
        page("<div title=a &gt; x>c</div>", false),
        "<div title=\"a\">c</div>"
    );
    // Obsidian also keeps `x` and `y`, which mean something in a drawing only.
    for (source, expected) in [
        (
            "<div title='a\n\nb'x>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y=1>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y= >c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y=>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb'>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y='1'>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' />c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y/>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y=1/>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' class=x>c d",
            "<div title=\"a\n&lt;p&gt;b\" class=\"x\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' class=x&gt;>c d",
            "<div title=\"a\n&lt;p&gt;b\" class=\"x\">&gt;c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' y\\>c d",
            "<div title=\"a\n&lt;p&gt;b\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' id=\\>c d",
            "<div title=\"a\n&lt;p&gt;b\" id=\"\">c d<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title='a\n\nb' id=1 >c d",
            "<div title=\"a\n&lt;p&gt;b\" id=\"1\">c d<p dir=\"auto\"></p></div>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
    // The comment is in HTML of the note first, and ends in its text.
    let comment = page("<div><!-- b\n\nc <i>--> d", false);
    assert_eq!(comment, "<div> d<p dir=\"auto\"></p></div>");
}

/// It is at the end of a `pre` that has code directly in it. Captured, but not in the corpus yet.
#[test]
fn copy_buttons_of_code_in_html() {
    for (source, expected) in [
        (
            "b <pre>`a`</pre>",
            "<p dir=\"auto\">b </p><pre><code>a</code>COPY</pre><p dir=\"auto\"></p>",
        ),
        (
            "b <pre>`a` c</pre>",
            "<p dir=\"auto\">b </p><pre><code>a</code> cCOPY</pre><p dir=\"auto\"></p>",
        ),
        (
            "b <pre>c `a`</pre>",
            "<p dir=\"auto\">b </p><pre>c <code>a</code>COPY</pre><p dir=\"auto\"></p>",
        ),
        (
            "b <pre>*`a`*</pre>",
            "<p dir=\"auto\">b </p><pre><em><code>a</code></em></pre><p dir=\"auto\"></p>",
        ),
        ("<pre>`a`</pre>", "<pre>`a`</pre>"),
        (
            "b <pre><code>a</code></pre>",
            "<p dir=\"auto\">b </p><pre><code>a</code>COPY</pre><p dir=\"auto\"></p>",
        ),
        (
            "> <pre>`a`</pre>",
            "<blockquote dir=\"auto\">\n<pre>`a`</pre>\n</blockquote>",
        ),
        (
            "b <pre>`a`",
            "<p dir=\"auto\">b </p><pre><code>a</code><p dir=\"auto\"></p>COPY</pre>",
        ),
        (
            "# <pre>`a`</pre>",
            "<h1 data-heading=\"&lt;pre&gt;`a`&lt;/pre&gt;\" dir=\"auto\"><pre><code>a</code>COPY</pre></h1>",
        ),
        (
            "- <pre>`a`</pre>",
            "<ul>\n<li dir=\"auto\">\n<pre>`a`</pre>\n</li>\n</ul>",
        ),
        ("<div>\n\n<pre>`a`</pre>", "<div>\n<pre>`a`</pre></div>"),
        (
            "b <pre>`a``c`</pre>",
            "<p dir=\"auto\">b </p><pre><code>a``c</code>COPY</pre><p dir=\"auto\"></p>",
        ),
        (
            "b <pre>[a](b)</pre>",
            "<p dir=\"auto\">b </p><pre><a href=\"b\" data-href=\"b\" class=\"internal-link\" target=\"_blank\" rel=\"noopener nofollow\">a</a></pre><p dir=\"auto\"></p>",
        ),
        // Its start is in the comment.
        (
            "<div><!-- b\n\n```\nc --> d\n```\ne",
            "<div> d\n\n<p dir=\"auto\">e</p></div>",
        ),
    ] {
        assert_eq!(page_with_button(source), expected, "{source:?}");
    }
    let page = page_with_button("<button>a <pre><code>b</code></pre></button>");
    assert!(!page.contains("COPY"), "{page}");
}

/// Captured, but not in the corpus yet.
#[test]
fn starts_of_tags_at_the_end() {
    for (source, expected) in [
        ("c</", "<p dir=\"auto\">c&lt;/</p>"),
        ("<div>c</", "<div>c&lt;/</div>"),
        ("<b>c</", "<p dir=\"auto\"><b>c&lt;/</b></p>"),
        (
            "- <b>c</",
            "<ul>\n<li dir=\"auto\"><b>c&lt;/</b></li><b>\n</b></ul>",
        ),
        (
            "> c</",
            "<blockquote dir=\"auto\">\n<p>c&lt;/</p>\n</blockquote>",
        ),
        ("<ol><li>></", "<ol><li dir=\"auto\">>&lt;/</li></ol>"),
        ("<div>\nc</\n</div>", "<div>\nc</div>"),
        ("c</ ", "<p dir=\"auto\">c&lt;/ </p>"),
        ("<div>c</ ", "<div>c</div>"),
        ("<div>c</\n\nd", "<div>cd<p dir=\"auto\"></p></div>"),
        ("<div>c<", "<div>c&lt;</div>"),
        ("<div>c<!", "<div>c</div>"),
        ("<div>c<?", "<div>c</div>"),
        ("<div>c</a", "<div>c</div>"),
        ("<div>c</>", "<div>c</div>"),
        ("c</>d", "<p dir=\"auto\">c&lt;/&gt;d</p>"),
        ("<div>c</>d", "<div>cd</div>"),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// By captures of a `div` that are not in the corpus yet, as all of the next test.
const KEPT: &str = "accept align alt aria-describedby aria-hidden aria-label autocapitalize autocomplete bgcolor border capture \
    cellpadding cellspacing checked cite clear cols colspan color controls controlslist coords crossorigin \
    data-x datetime decoding default direction disabled disablepictureinpicture disableremoteplayback download \
    draggable enterkeyhint exportparts face frame frameborder headers height hidden high hreflang id inert \
    inputmode integrity kind label lang list loop low max maxlength media min minlength multiple muted name \
    noshade nowrap open optimum part placeholder playsinline popover preload readonly required rev reversed role \
    rows rowspan scope selected shape size sizes slot span spellcheck start step summary title \
    translate type valign version width wrap xmlns";

const NOT_KEPT: &str = "abbr accept-charset accesskey alink as async autocorrect autofocus axis behavior blocking bordercolor char \
    charoff charset classid closedby compact content contenteditable data defer dirname elementtiming \
    fetchpriority for form formaction formenctype formmethod formnovalidate formtarget hspace http-equiv \
    imagesizes imagesrcset interestfor itemid itemprop itemref itemscope itemtype language leftmargin link \
    longdesc lowsrc marginheight marginwidth noresize object onclick ping prompt pseudo referrerpolicy results \
    rules scheme scrollamount scrolldelay scrolling security shadowrootmode standby target text topmargin \
    truespeed typemustmatch virtualkeyboardpolicy vlink vspace writingsuggestions xml:lang zzz";

/// Any element can have them, whatever they are for.
#[test]
fn attributes_of_all_elements() {
    for (names, is_kept) in [(KEPT, true), (NOT_KEPT, false)] {
        for name in names.split_whitespace() {
            let tag = format!("<div {name}=\"x\">a</div>");
            let expected = if is_kept { &tag } else { "<div>a</div>" };
            assert_eq!(page(&tag, false), expected);
        }
    }
    for (source, expected) in [
        (
            "<a target=\"_self\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<a ping=\"https://a.b\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<a type=\"x\">a</a>",
            "<p dir=\"auto\"><a type=\"x\" target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<a hreflang=\"en\">a</a>",
            "<p dir=\"auto\"><a hreflang=\"en\" target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<a referrerpolicy=\"origin\">a</a>",
            "<p dir=\"auto\"><a target=\"_blank\" rel=\"noopener nofollow\">a</a></p>",
        ),
        (
            "<table summary=\"x\"></table>",
            "<table summary=\"x\"></table>",
        ),
        (
            "<table align=\"left\"></table>",
            "<table align=\"left\"></table>",
        ),
        (
            "<kbd role=\"x\">a</kbd>",
            "<p dir=\"auto\"><kbd role=\"x\">a</kbd></p>",
        ),
        (
            "<kbd aria-label=\"x\">a</kbd>",
            "<p dir=\"auto\"><kbd aria-label=\"x\">a</kbd></p>",
        ),
        (
            "<q cite=\"https://a.b/c\">a</q>",
            "<p dir=\"auto\"><q cite=\"https://a.b/c\">a</q></p>",
        ),
        (
            "<q cite=\"javascript:a\">a</q>",
            "<p dir=\"auto\"><q>a</q></p>",
        ),
        (
            "<blockquote cite=\"x\">a</blockquote>",
            "<blockquote cite=\"x\" dir=\"auto\">a</blockquote>",
        ),
        (
            "<del cite=\"x\">a</del>",
            "<p dir=\"auto\"><del cite=\"x\">a</del></p>",
        ),
        (
            "<video poster=\"https://a.b/c.png\">a</video>",
            "<p dir=\"auto\"><video poster=\"https://a.b/c.png\">a</video></p>",
        ),
        (
            "<video poster=\"a.png\">a</video>",
            "<p dir=\"auto\"><video poster=\"a.png\">a</video></p>",
        ),
        (
            "<video preload=\"auto\">a</video>",
            "<p dir=\"auto\"><video preload=\"auto\">a</video></p>",
        ),
        (
            "<video playsinline=\"\">a</video>",
            "<p dir=\"auto\"><video playsinline=\"\">a</video></p>",
        ),
        (
            "<audio preload=\"none\">a</audio>",
            "<p dir=\"auto\"><audio preload=\"none\">a</audio></p>",
        ),
        (
            "<button form=\"x\">a</button>",
            "<p dir=\"auto\"><button>a</button></p>",
        ),
        (
            "<button formaction=\"https://a.b\">a</button>",
            "<p dir=\"auto\"><button>a</button></p>",
        ),
        (
            "<label form=\"x\">a</label>",
            "<p dir=\"auto\"><label>a</label></p>",
        ),
        ("<td axis=\"x\">a</td>", "a"),
        (
            "<b color=\"red\">a</b>",
            "<p dir=\"auto\"><b color=\"red\">a</b></p>",
        ),
        (
            "<b start=\"2\">a</b>",
            "<p dir=\"auto\"><b start=\"2\">a</b></p>",
        ),
        (
            "<b colspan=\"2\">a</b>",
            "<p dir=\"auto\"><b colspan=\"2\">a</b></p>",
        ),
        ("<div width=\"9\">a</div>", "<div width=\"9\">a</div>"),
        ("<div height=\"9\">a</div>", "<div height=\"9\">a</div>"),
        ("<div type=\"a\">a</div>", "<div type=\"a\">a</div>"),
        ("<div longdesc=\"https://a.b/c\">a</div>", "<div>a</div>"),
        ("<div data=\"javascript:a\">a</div>", "<div>a</div>"),
        (
            "<meter form=\"x\">a</meter>",
            "<p dir=\"auto\"><meter>a</meter></p>",
        ),
        (
            "<div aria-label=\"javascript:a\">a</div>",
            "<div aria-label=\"javascript:a\">a</div>",
        ),
        ("<input list=\"a\">", "<input list=\"a\">"),
        ("<input autocomplete=\"on\">", "<input autocomplete=\"on\">"),
        ("<input autofocus=\"\">", "<input>"),
        ("<input form=\"x\">", "<input>"),
        ("<input formaction=\"https://a.b\">", "<input>"),
        ("<input accept=\"a\">", "<input accept=\"a\">"),
        ("<input alt=\"a\">", "<input alt=\"a\">"),
        ("<input name=\"a\">", "<input name=\"a\">"),
        ("<input width=\"3\">", "<input width=\"3\">"),
        ("<input inputmode=\"none\">", "<input inputmode=\"none\">"),
        ("<input minlength=\"1\">", "<input minlength=\"1\">"),
        ("<input multiple=\"\">", "<input multiple=\"\">"),
        ("<input dirname=\"a\">", "<input>"),
        (
            "<b title=\"&nbsp;a\">a</b>",
            "<p dir=\"auto\"><b title=\"a\">a</b></p>",
        ),
        (
            "<table rules=\"all\"><tr><td>a</table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table hspace=\"1\" vspace=\"2\"><tr><td>a</table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<table bordercolor=\"red\"><tr><td char=\".\" charoff=\"2\">a</table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr></tbody></table>",
        ),
        (
            "<details open name=\"x\">a</details>",
            "<details open=\"\" name=\"x\">a</details>",
        ),
        (
            "<time datetime=\"2026\">a</time>",
            "<p dir=\"auto\"><time datetime=\"2026\">a</time></p>",
        ),
        (
            "<data value=\"1\">a</data>",
            "<p dir=\"auto\"><data value=\"1\">a</data></p>",
        ),
        (
            "<video src=\"a.mp4\" controls playsinline disablepictureinpicture disableremoteplayback width=\"3\"></video>",
            "<p dir=\"auto\"><video src=\"a.mp4\" controls=\"\" playsinline=\"\" disablepictureinpicture=\"\" disableremoteplayback=\"\" width=\"3\"></video></p>",
        ),
        (
            "<b aria-roledescription=\"x\" aria-keyshortcuts=\"Control+A\" aria-braillelabel=\"x\" aria-description=\"y\">a</b>",
            "<p dir=\"auto\"><b aria-roledescription=\"x\" aria-keyshortcuts=\"Control+A\" aria-braillelabel=\"x\" aria-description=\"y\">a</b></p>",
        ),
        (
            "<b ARIA-LABEL=\" x \">a</b>",
            "<p dir=\"auto\"><b aria-label=\"x\">a</b></p>",
        ),
        (
            "<button type=\"menu\" value=\"1\" name=\"b\">a</button>",
            "<p dir=\"auto\"><button type=\"menu\" value=\"1\" name=\"b\">a</button></p>",
        ),
        (
            "<input type=\"text\" list=\"a\" autocomplete=\"cc-number\">",
            "<input type=\"text\" list=\"a\" autocomplete=\"cc-number\">",
        ),
        ("<b inert>a</b>", "<p dir=\"auto\"><b inert=\"\">a</b></p>"),
        (
            "<b part=\"a\" exportparts=\"b\">a</b>",
            "<p dir=\"auto\"><b part=\"a\" exportparts=\"b\">a</b></p>",
        ),
        (
            "<font size=\"7\" color=\"red\" face=\"a\">a</font>",
            "<p dir=\"auto\"><font size=\"7\" color=\"red\" face=\"a\">a</font></p>",
        ),
        (
            "<optgroup label=\"a\" disabled>b</optgroup>",
            "<optgroup label=\"a\" disabled=\"\">b</optgroup>",
        ),
        (
            "<meter min=\"0\" max=\"9\" low=\"2\" high=\"7\" optimum=\"5\" value=\"4\">a</meter>",
            "<p dir=\"auto\"><meter min=\"0\" max=\"9\" low=\"2\" high=\"7\" optimum=\"5\" value=\"4\">a</meter></p>",
        ),
        (
            "<progress max=\"9\" value=\"4\">a</progress>",
            "<p dir=\"auto\"><progress max=\"9\" value=\"4\">a</progress></p>",
        ),
        (
            "<b cite=\"https://a.b\">a</b>",
            "<p dir=\"auto\"><b cite=\"https://a.b\">a</b></p>",
        ),
        ("<b poster=\"data:a\">a</b>", "<p dir=\"auto\"><b>a</b></p>"),
        ("<q cite=\"data:a\">a</q>", "<p dir=\"auto\"><q>a</q></p>"),
        (
            "<b version=\"a:b\">a</b>",
            "<p dir=\"auto\"><b version=\"a:b\">a</b></p>",
        ),
        (
            "<b label=\"a:b\">a</b>",
            "<p dir=\"auto\"><b label=\"a:b\">a</b></p>",
        ),
        (
            "<b alt=\"a:b\">a</b>",
            "<p dir=\"auto\"><b alt=\"a:b\">a</b></p>",
        ),
        (
            "<b placeholder=\"vbscript:a\">a</b>",
            "<p dir=\"auto\"><b placeholder=\"vbscript:a\">a</b></p>",
        ),
        (
            "<b start=\"a:b\">a</b>",
            "<p dir=\"auto\"><b start=\"a:b\">a</b></p>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// Obsidian keeps them, and we do not, see `ANYWHERE`, `ARIA` and `ROLES`.
#[test]
fn attributes_that_do_something() {
    for attribute in [
        "action=a",
        "allow=a",
        "aria-live=assertive",
        "aria-modal=true",
        "aria-owns=a",
        "autoplay",
        "background=a",
        "command=close",
        "commandfor=a",
        "enctype=a",
        "href=a",
        "ismap",
        "method=post",
        "nonce=a",
        "novalidate",
        "pattern=(a+)+$",
        "popovertarget=a",
        "popovertargetaction=hide",
        "poster=a",
        "rel=opener",
        "role=alert",
        "role='button  Dialog'",
        "role=APPLICATION",
        "role=status",
        "sandbox=a",
        "src=a",
        "srcset=a",
        "tabindex=1",
        "tabindex=2",
        "tabindex=5",
        "poster='data:image/png,a'",
        "tabindex=+0",
        "tabindex=a",
        "tabindex=-2",
        "usemap=#a",
        "aria-zzz=a",
        "aria-=a",
        "aria=a",
        "cite=javascript:a",
        "size='java script:a'",
    ] {
        let page = page(&format!("<i {attribute}>b</i>"), false);
        assert_eq!(page, "<p dir=\"auto\"><i>b</i></p>", "{attribute}");
    }
    let label = page(
        "<label for=b>a</label><i tabindex=0>c</i><i tabindex=-1>c</i>",
        false,
    );
    let rest = "<i tabindex=\"0\">c</i><i tabindex=\"-1\">c</i>";
    assert_eq!(label, format!("<p dir=\"auto\"><label>a</label>{rest}</p>"));
}

/// Captured, but not in the corpus yet.
#[test]
fn directions_of_the_writer_in_tags_of_the_note() {
    for (source, expected) in [
        (
            "<div\n\na > b c",
            "<div>a &gt; b c<p dir=\"auto\"></p></div>",
        ),
        (
            "<div title=a\n\nb>c",
            "<div title=\"a\">b&gt;c<p dir=\"auto\"></p></div>",
        ),
        (
            "<div\n\nclass=\"a\">b",
            "<div>class=\"a\"&gt;b<p dir=\"auto\"></p></div>",
        ),
        ("<div dir=\"auto\">b</div>", "<div dir=\"auto\">b</div>"),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// Difference 21 of `docs/obsidian-differences.md`: Obsidian hides all of such a paragraph.
#[test]
fn text_beside_a_comment_stays() {
    for (source, expected) in [
        ("I <3 this <!-- c -->", "<p dir=\"auto\">I &lt;3 this </p>"),
        ("a <_b <!-- c -->", "<p dir=\"auto\">a &lt;_b </p>"),
        (
            "- a <3 <!-- c -->",
            "<ul>\n<li dir=\"auto\">a &lt;3 </li>\n</ul>",
        ),
        (
            "# a <3 <!-- c -->",
            "<h1 data-heading=\"a &lt;3 &lt;!-- c --&gt;\" dir=\"auto\">a &lt;3 </h1>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// Difference 22, and those of difference 8.
#[test]
fn names_that_browsers_have_too_stay() {
    for name in [
        "title", "name", "links", "images", "part", "location", "document",
    ] {
        let source = format!("a <b id=\"{name}\">b</b>");
        assert_eq!(
            page(&source, false),
            format!("<p dir=\"auto\">{source}</p>")
        );
    }
    for name in [
        "__TAURI__",
        "notesmithCaptures",
        "requestIdleCallback",
        " requestIdleCallback ",
    ] {
        for attribute in ["id", "name"] {
            let page = page(&format!("a <b {attribute}=\"{name}\">b</b>"), false);
            assert_eq!(page, "<p dir=\"auto\">a <b>b</b></p>", "{name}");
        }
    }
}

/// Difference 1. A frame with any other address is a link, but it leads nowhere if the address is a program.
#[test]
fn frames_without_an_address_show_nothing() {
    for attributes in [
        "",
        " src",
        " src=\"\"",
        " src=\" \"",
        " src=about:blank",
        " src=\" About:BLANK#a \"",
        " src=\"ab&#9;out:blank\"",
        " src=about:srcdoc srcdoc=b",
        " srcdoc=b",
    ] {
        let page = page(&format!("a <iframe{attributes}>c</iframe> d"), false);
        assert_eq!(page, "<p dir=\"auto\">a  d</p>", "{attributes}");
    }
    let page = page("a <iframe src=\"https://a.b/about:blank\"></iframe>", false);
    assert!(page.contains("href=\"https://a.b/about:blank\""), "{page}");
}

/// Obsidian drops them with all that is in them. Difference 24, decided on 2026-12-28.
#[test]
fn names_of_drawings_outside_of_them() {
    for (source, expected) in [
        ("copy <path> to", "<p dir=\"auto\">copy  to</p>"),
        (
            "a <text>b *c*</text> d",
            "<p dir=\"auto\">a b <em>c</em> d</p>",
        ),
        ("a <line>b", "<p dir=\"auto\">a b</p>"),
        ("a <view>b</view>", "<p dir=\"auto\">a b</p>"),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// The directions of all cells on a page, `-` for one without.
fn directions(page: &str) -> String {
    let cells = page.split("<t").skip(1);
    let cells = cells.filter(|it| it.starts_with(['d', 'h']) && it[1..].starts_with([' ', '>']));
    let direction = |cell: &str| {
        let tag = cell.split('>').next().unwrap();
        let value = tag.split_once(" dir=\"").map(|(_, rest)| rest);
        value
            .map_or("-", |it| it.split('"').next().unwrap())
            .to_string()
    };
    cells.map(direction).collect::<Vec<_>>().join(" ")
}

/// For Obsidian the table is in the paragraph, and on our page behind it. Captured, but not in the corpus yet.
#[test]
fn cells_of_a_table_that_is_all_of_its_paragraph() {
    for (source, expected) in [
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "<div><p><table><tr><td>a</td><td>b</td></tr></table></p></div>",
            "ltr ltr",
        ),
        (
            "<p style=\"color:red\" class=\"k\"><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "<p dir=\"rtl\"><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        ("<p><table><tr><td>a</td><td>b</td></tr></table>", "ltr ltr"),
        (
            "<p><!--c--><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><!--c--></p>",
            "ltr ltr",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><script>x</script></p>",
            "ltr ltr",
        ),
        (
            "<p></b><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "- <p><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "> <p><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "a <p><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><div>x</div></p>",
            "ltr ltr",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><p>x</p>",
            "ltr ltr",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><hr>",
            "ltr ltr",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table></p>x",
            "ltr ltr",
        ),
        (
            "<p><p><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr",
        ),
        (
            "<p><b><table><tr><td>a</td><td>b</td></tr></table></b></p>",
            "ltr ltr",
        ),
        (
            "<p><b><table><tr><td>a</td><td>b</td></tr></table></b>x</p>",
            "ltr ltr",
        ),
        (
            "<p><b><i><table><tr><td>a</td><td>b</td></tr></table></i></b></p>",
            "ltr ltr",
        ),
        (
            "<p><b><table><tr><td>a</td><td>b</td></tr></table>",
            "ltr ltr",
        ),
        (
            "<b><table><tr><td>a</td><td>b</td></tr></table></b>",
            "ltr ltr",
        ),
        (
            "<span><table><tr><td>a</td><td>b</td></tr></table></span>",
            "ltr ltr",
        ),
        (
            "<a href=\"x\"><table><tr><td>a</td><td>b</td></tr></table></a>",
            "ltr ltr",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table></p><p><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr ltr ltr",
        ),
        (
            "<div><p><table><tr><td>a</td><td>b</td></tr></table></p><p><table><tr><td>a</td><td>b</td></tr></table></p></div>",
            "ltr ltr ltr ltr",
        ),
        (
            "x <p><table><tr><td>a</td><td>b</td></tr></table></p> y <p><table><tr><td>a</td><td>b</td></tr></table></p>",
            "ltr ltr ltr ltr",
        ),
        ("<p><table>\n<tr>\n<td>b</td>\n</tr>\n</table></p>", "ltr"),
        (
            "<p><table><tr><td dir=\"rtl\">a</td><td dir=\"auto\">b</td><td dir=\"x\">c</td></tr></table></p>",
            "ltr ltr ltr",
        ),
        (
            "<p><table><tr><td></td><td>b</td></tr></table></p>",
            "auto ltr",
        ),
        (
            "<p><table><thead><tr><th>1</th><th>b</th></tr></thead><tbody><tr><td>\u{5d0}</td><td>d</td></tr></tbody></table></p>",
            "auto ltr rtl ltr",
        ),
        (
            "<p><table><tr><td><p><table><tr><td>a</td><td>b</td></tr></table></p></td><td>1</td></tr></table></p>",
            "ltr ltr ltr auto",
        ),
        (
            "<p><table><tr><td><p>a <table><tr><td>a</td><td>b</td></tr></table></p></td><td>1</td></tr></table></p>",
            "ltr ltr ltr auto",
        ),
        (
            "q\n\n<table><tr><td><p><table><tr><td>a</td><td>b</td></tr></table></p></td></tr></table>",
            "- ltr ltr",
        ),
        ("<p><table><caption>x</caption></table></p>", ""),
        ("<p><table><tr><td>a</td></tr></p></table>", "-"),
        ("<p><b><table><tr><td>a</td></tr></p></table></b>", "-"),
        ("<p><table><tr><td>a</td></p></tr></table>", "-"),
        (
            "<p><table><table><tr><td>a</td></tr></table></table></p>",
            "-",
        ),
        (
            "<p><table><tr><table><tr><td>a</td></tr></table></tr></table></p>",
            "-",
        ),
        (
            "<table><tr><td><p><table><tr><td>a</td></tr></table><td>b</td></tr></table>",
            "ltr ltr ltr",
        ),
        (
            "<table><tr><td>x<p><table><tr><td>a</td></tr></table><td>b</td></tr></table>",
            "ltr ltr ltr",
        ),
        (
            "x<table><tr><td><p><table><tr><td>a</td></tr></table><td>b</td></tr></table>",
            "- ltr -",
        ),
        (
            "<table><tr><td>x<p><table><tr><td>a</td></tr></table></p><td>b</td></tr></table>",
            "ltr ltr ltr",
        ),
        (
            "x<table><caption><p><table><tr><td>a</td></tr></table><tr><td>b</td></tr></table>",
            "ltr -",
        ),
        (
            "<p><table><tr><td>&#1488;</td></tr><tr><td>1&#1488;</td></tr></table></p>",
            "rtl rtl",
        ),
        (
            "<p><table><tr><td>&nbsp;1</td><td>&amp;</td><td>&eacute;</td></tr></table></p>",
            "auto auto ltr",
        ),
        (
            "<table><caption>x</caption><tr><td><!--c--></tr><p><table><tr><td>1</td></tr><tr><td dir=\"rtl\"><table><tr><th>b </td></table></p>",
            "- - rtl -",
        ),
        (
            "<p>a <table><tr><td>a</td><td>b</td></tr></table></p>",
            "- -",
        ),
        (
            "<p> <table><tr><td>a</td><td>b</td></tr></table></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table> </p>",
            "- -",
        ),
        (
            "<p>\n<table><tr><td>a</td><td>b</td></tr></table></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table>\n</p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table> b</p>",
            "- -",
        ),
        (
            "<p><b></b><table><tr><td>a</td><td>b</td></tr></table></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><i></i></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><br></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><wbr></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><img></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><table><tr><td>a</td><td>b</td></tr></table></p>",
            "- - - -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table><!--c--><table><tr><td>a</td><td>b</td></tr></table></p>",
            "- - - -",
        ),
        (
            "<p><b>x<table><tr><td>a</td><td>b</td></tr></table></b></p>",
            "- -",
        ),
        (
            "<p><table><tr><td>a</td><td>b</td></tr></table>\n\nb",
            "- -",
        ),
        ("<p><table>a<tr><td>b</table></p>", "-"),
        (
            "<p><table><tr><td>a</table><table><tr><td>b</table></p>",
            "- -",
        ),
        (
            "q\n\n<table><tr><td><p>a <table><tr><td>a</td><td>b</td></tr></table></p></td></tr></table>",
            "- - -",
        ),
    ] {
        let page = page(source, false);
        assert_eq!(directions(&page), expected, "{source:?}: {page}");
        assert!(!page.contains(['\t']) && !page.contains(" >"), "{page}");
    }
}

/// If the page is a table of Markdown, all cells of tables in it have a direction, whatever is beside them, and if not, only those of
/// a table that is alone. An embed counts as the text of a link in its place, and of a formula what is drawn. Captured, but not in the corpus yet.
#[test]
fn cells_in_cells_of_markdown() {
    for (source, expected) in [
        (
            "| x | y |\n|---|---|\n| <table><tr><td>a</td><td>b</td></tr></table> | c |",
            "ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>a</td><td>b</td></tr></table> | c |",
            "ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>a</td><td>b</td></tr></table> \u{5d0} | c |",
            "ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <p><table><tr><td>a</td><td>b</td></tr></table></p> | c |",
            "ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <div><table><tr><td>a</td><td>b</td></tr></table></div><div><table><tr><td>a</td><td>b</td></tr></table></div> | c |",
            "ltr ltr ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>a</td><td>b</td></tr></table><table><tr><td>a</td><td>b</td></tr></table> | c |",
            "ltr ltr ltr ltr ltr ltr ltr ltr",
        ),
        (
            "<!--c-->\n\n| x | y |\n|---|---|\n| a <table><tr><td>a</td><td>b</td></tr></table> | c |",
            "ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>a</td><td>b</td></tr></table> | c |\n\n[a]: b",
            "ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <td>b | c |",
            "ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <table dir=\"rtl\"><caption>x</caption><tr><td>1<td>\u{5d0}</table> | c |",
            "ltr ltr auto auto rtl ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>a</td><td>b</td></tr></table> <td>c | c |",
            "ltr ltr ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <td dir=\"rtl\">b | c |",
            "ltr ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <td><p><table><tr><td>a</td><td>b</td></tr></table></p></td> | c |",
            "ltr ltr auto ltr ltr ltr ltr",
        ),
        ("| x | y |\n|---|---|\n| a <th>b</th> c | c |", "- - - - -"),
        ("| x | y |\n|---|---|\n| a </table> b | c |", "- - -"),
        ("| x | y |\n|---|---|\n| <tr> b | c |", "- - - -"),
        (
            "a\n\n| x | y |\n|---|---|\n| <table><tr><td>a</td><td>b</td></tr></table> | c |",
            "- - ltr ltr ltr -",
        ),
        (
            "a\n\n| x | y |\n|---|---|\n| a <table><tr><td>a</td><td>b</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "a\n\n| x | y |\n|---|---|\n| <p><table><tr><td>a</td><td>b</td></tr></table></p> | c |",
            "- - - ltr ltr -",
        ),
        (
            "a\n\n| x | y |\n|---|---|\n| <div>a <table><tr><td>a</td><td>b</td></tr></table></div> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>a</td><td>b</td></tr></table> | c |\n\n<!--c-->",
            "- - - - - -",
        ),
        (
            "<b></b>\n\n| x | y |\n|---|---|\n| a <table><tr><td>a</td><td>b</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "a\n\n| x | y |\n|---|---|\n| <table><tr><td></td><td>b</td></tr></table> | c |",
            "- - auto auto ltr -",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![[lamp.png]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![[lamp.png]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![[lamp.png]]</td><td>1</td></tr></table></b> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![[lamp.png]]</td><td>1</td></tr></table> | c |",
            "- - ltr ltr auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![[lamp.png]]</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![[lamp.png]] | <b>d</b> |",
            "ltr ltr ltr ltr",
        ),
        (
            "a <b><table><tr><td>![[lamp.png]]</td><td>1</td></tr></table></b>",
            "ltr auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![[lamp.png|100]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![[lamp.png|100]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![[lamp.png|100]]</td><td>1</td></tr></table></b> | c |",
            "ltr ltr ltr ltr auto auto",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![[lamp.png|100]]</td><td>1</td></tr></table> | c |",
            "- - ltr ltr auto auto",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![[lamp.png|100]]</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![[lamp.png|100]] | <b>d</b> |",
            "ltr ltr ltr auto",
        ),
        (
            "a <b><table><tr><td>![[lamp.png|100]]</td><td>1</td></tr></table></b>",
            "auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![[lamp.png|\u{5d0}]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![[lamp.png|\u{5d0}]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![[lamp.png|\u{5d0}]]</td><td>1</td></tr></table></b> | c |",
            "ltr ltr ltr ltr rtl auto",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![[lamp.png|\u{5d0}]]</td><td>1</td></tr></table> | c |",
            "- - ltr ltr rtl auto",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![[lamp.png|\u{5d0}]]</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![[lamp.png|\u{5d0}]] | <b>d</b> |",
            "ltr ltr ltr rtl",
        ),
        (
            "a <b><table><tr><td>![[lamp.png|\u{5d0}]]</td><td>1</td></tr></table></b>",
            "rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![x](lamp.png)</td><td>1</td></tr></table> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![x](lamp.png)</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![x](lamp.png)</td><td>1</td></tr></table></b> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![x](lamp.png)</td><td>1</td></tr></table> | c |",
            "- - auto auto auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![x](lamp.png)</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![x](lamp.png) | <b>d</b> |",
            "ltr ltr auto ltr",
        ),
        (
            "a <b><table><tr><td>![x](lamp.png)</td><td>1</td></tr></table></b>",
            "auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![[1.png]] \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![[1.png]] \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![[1.png]] \u{5d0}</td><td>1</td></tr></table></b> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![[1.png]] \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - ltr ltr auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![[1.png]] \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![[1.png]] \u{5d0} | <b>d</b> |",
            "ltr ltr ltr ltr",
        ),
        (
            "a <b><table><tr><td>![[1.png]] \u{5d0}</td><td>1</td></tr></table></b>",
            "ltr auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![[Harbour|1]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![[Harbour|1]]</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![[Harbour|1]]</td><td>1</td></tr></table></b> | c |",
            "ltr ltr ltr ltr auto auto",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![[Harbour|1]]</td><td>1</td></tr></table> | c |",
            "- - ltr ltr auto auto",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![[Harbour|1]]</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![[Harbour|1]] | <b>d</b> |",
            "ltr ltr ltr auto",
        ),
        (
            "a <b><table><tr><td>![[Harbour|1]]</td><td>1</td></tr></table></b>",
            "auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![x](https://example.com/a.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![x](https://example.com/a.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![x](https://example.com/a.png) \u{5d0}</td><td>1</td></tr></table></b> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![x](https://example.com/a.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - rtl rtl auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![x](https://example.com/a.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![x](https://example.com/a.png) \u{5d0} | <b>d</b> |",
            "ltr ltr rtl ltr",
        ),
        (
            "a <b><table><tr><td>![x](https://example.com/a.png) \u{5d0}</td><td>1</td></tr></table></b>",
            "rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>![x](lamp.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>![x](lamp.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>![x](lamp.png) \u{5d0}</td><td>1</td></tr></table></b> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>![x](lamp.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - rtl rtl auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>![x](lamp.png) \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| ![x](lamp.png) \u{5d0} | <b>d</b> |",
            "ltr ltr rtl ltr",
        ),
        (
            "a <b><table><tr><td>![x](lamp.png) \u{5d0}</td><td>1</td></tr></table></b>",
            "rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>$\\frac12$</td><td>1</td></tr></table> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>$\\frac12$</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>$\\frac12$</td><td>1</td></tr></table></b> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>$\\frac12$</td><td>1</td></tr></table> | c |",
            "- - auto auto auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>$\\frac12$</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| $\\frac12$ | <b>d</b> |",
            "ltr ltr auto ltr",
        ),
        (
            "a <b><table><tr><td>$\\frac12$</td><td>1</td></tr></table></b>",
            "auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>$\\frac12$ \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>$\\frac12$ \u{5d0}</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>$\\frac12$ \u{5d0}</td><td>1</td></tr></table></b> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>$\\frac12$ \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - rtl rtl auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>$\\frac12$ \u{5d0}</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| $\\frac12$ \u{5d0} | <b>d</b> |",
            "ltr ltr rtl ltr",
        ),
        (
            "a <b><table><tr><td>$\\frac12$ \u{5d0}</td><td>1</td></tr></table></b>",
            "rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>$\\alpha$</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>$\\alpha$</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>$\\alpha$</td><td>1</td></tr></table></b> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>$\\alpha$</td><td>1</td></tr></table> | c |",
            "- - ltr ltr auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>$\\alpha$</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| $\\alpha$ | <b>d</b> |",
            "ltr ltr ltr ltr",
        ),
        (
            "a <b><table><tr><td>$\\alpha$</td><td>1</td></tr></table></b>",
            "ltr auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>$\\text{\u{5d0}}$</td><td>1</td></tr></table> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>$\\text{\u{5d0}}$</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>$\\text{\u{5d0}}$</td><td>1</td></tr></table></b> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>$\\text{\u{5d0}}$</td><td>1</td></tr></table> | c |",
            "- - rtl rtl auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>$\\text{\u{5d0}}$</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| $\\text{\u{5d0}}$ | <b>d</b> |",
            "ltr ltr rtl ltr",
        ),
        (
            "a <b><table><tr><td>$\\text{\u{5d0}}$</td><td>1</td></tr></table></b>",
            "rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>$$\\frac12$$</td><td>1</td></tr></table> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>$$\\frac12$$</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>$$\\frac12$$</td><td>1</td></tr></table></b> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>$$\\frac12$$</td><td>1</td></tr></table> | c |",
            "- - auto auto auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>$$\\frac12$$</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| $$\\frac12$$ | <b>d</b> |",
            "ltr ltr auto ltr",
        ),
        (
            "a <b><table><tr><td>$$\\frac12$$</td><td>1</td></tr></table></b>",
            "auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td><img alt=\"a\" src=\"lamp.png\"></td><td>1</td></tr></table> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td><img alt=\"a\" src=\"lamp.png\"></td><td>1</td></tr></table> | c |",
            "ltr ltr ltr auto auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td><img alt=\"a\" src=\"lamp.png\"></td><td>1</td></tr></table></b> | c |",
            "ltr ltr auto auto auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td><img alt=\"a\" src=\"lamp.png\"></td><td>1</td></tr></table> | c |",
            "- - auto auto auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td><img alt=\"a\" src=\"lamp.png\"></td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| <img alt=\"a\" src=\"lamp.png\"> | <b>d</b> |",
            "ltr ltr auto ltr",
        ),
        (
            "a <b><table><tr><td><img alt=\"a\" src=\"lamp.png\"></td><td>1</td></tr></table></b>",
            "auto auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>&#1488;</td><td>1</td></tr></table> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>&#1488;</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>&#1488;</td><td>1</td></tr></table></b> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>&#1488;</td><td>1</td></tr></table> | c |",
            "- - rtl rtl auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>&#1488;</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| &#1488; | <b>d</b> |",
            "ltr ltr rtl ltr",
        ),
        (
            "a <b><table><tr><td>&#1488;</td><td>1</td></tr></table></b>",
            "rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>&alef;</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>&alef;</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>&alef;</td><td>1</td></tr></table></b> | c |",
            "ltr ltr ltr ltr auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>&alef;</td><td>1</td></tr></table> | c |",
            "- - ltr ltr auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>&alef;</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| &alef; | <b>d</b> |",
            "ltr ltr ltr ltr",
        ),
        (
            "a <b><table><tr><td>&alef;</td><td>1</td></tr></table></b>",
            "ltr auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>`\u{5d0}`</td><td>1</td></tr></table> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| a <table><tr><td>`\u{5d0}`</td><td>1</td></tr></table> | c |",
            "ltr ltr ltr rtl auto ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <b><table><tr><td>`\u{5d0}`</td><td>1</td></tr></table></b> | c |",
            "ltr ltr rtl rtl auto ltr",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| <table><tr><td>`\u{5d0}`</td><td>1</td></tr></table> | c |",
            "- - rtl rtl auto -",
        ),
        (
            "q\n\n| x | y |\n|---|---|\n| a <table><tr><td>`\u{5d0}`</td><td>1</td></tr></table> | c |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| `\u{5d0}` | <b>d</b> |",
            "ltr ltr rtl ltr",
        ),
        (
            "a <b><table><tr><td>`\u{5d0}`</td><td>1</td></tr></table></b>",
            "rtl auto",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td>&#1488;</td></tr></table> | b |",
            "ltr ltr rtl rtl ltr",
        ),
    ] {
        let page = page(source, false);
        assert_eq!(directions(&page), expected, "{source:?}: {page}");
        assert!(
            !page.contains(['\t']) && !page.contains("<span  "),
            "{page}"
        );
    }
}

/// What a note says of a cell stays, wherever it is, but in a table that is alone. Captured, but not in the corpus yet.
#[test]
fn own_directions_of_cells() {
    for (source, expected) in [
        (
            "<table><tr><td dir=\"rtl\">\u{5d0}</td><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table><tr><td dir=\"rtl\">\u{5d0}</td><td>b</td></tr></table>",
            "- - - - rtl -",
        ),
        (
            "<table><tr><td dir=\"rtl\">\u{5d0}</td><td>b</td></tr></table>",
            "rtl ltr",
        ),
        (
            "<table><tr><td dir=\"rtl\">\u{5d0}</td><td>b</td></tr></table>\n\n<table><tr><td dir=\"rtl\">\u{5d0}</td><td>b</td></tr></table>",
            "rtl - rtl -",
        ),
        (
            "a\n\n<table><tr><td dir=\"rtl\">\u{5d0}</td><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl - - - - -",
        ),
        (
            "<div><table><tr><td dir=\"rtl\">\u{5d0}</td><td>b</td></tr></table></div>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl ltr - - - -",
        ),
        (
            "<table><tr><td dir=\"auto\">\u{5d0}</td><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "auto - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table><tr><td dir=\"auto\">\u{5d0}</td><td>b</td></tr></table>",
            "- - - - auto -",
        ),
        (
            "<table><tr><td dir=\"auto\">\u{5d0}</td><td>b</td></tr></table>",
            "rtl ltr",
        ),
        (
            "<table><tr><td dir=\"auto\">\u{5d0}</td><td>b</td></tr></table>\n\n<table><tr><td dir=\"auto\">\u{5d0}</td><td>b</td></tr></table>",
            "auto - auto -",
        ),
        (
            "a\n\n<table><tr><td dir=\"auto\">\u{5d0}</td><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "auto - - - - -",
        ),
        (
            "<div><table><tr><td dir=\"auto\">\u{5d0}</td><td>b</td></tr></table></div>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl ltr - - - -",
        ),
        (
            "<table><tr><th dir=\"rtl\">\u{5d0}</th><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table><tr><th dir=\"rtl\">\u{5d0}</th><td>b</td></tr></table>",
            "- - - - rtl -",
        ),
        (
            "<table><tr><th dir=\"rtl\">\u{5d0}</th><td>b</td></tr></table>",
            "rtl ltr",
        ),
        (
            "<table><tr><th dir=\"rtl\">\u{5d0}</th><td>b</td></tr></table>\n\n<table><tr><th dir=\"rtl\">\u{5d0}</th><td>b</td></tr></table>",
            "rtl - rtl -",
        ),
        (
            "a\n\n<table><tr><th dir=\"rtl\">\u{5d0}</th><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl - - - - -",
        ),
        (
            "<div><table><tr><th dir=\"rtl\">\u{5d0}</th><td>b</td></tr></table></div>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl ltr - - - -",
        ),
        (
            "<table><tr><td>\u{5d0}</td><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "- - - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table><tr><td>\u{5d0}</td><td>b</td></tr></table>",
            "- - - - - -",
        ),
        (
            "<table><tr><td>\u{5d0}</td><td>b</td></tr></table>",
            "rtl ltr",
        ),
        (
            "<table><tr><td>\u{5d0}</td><td>b</td></tr></table>\n\n<table><tr><td>\u{5d0}</td><td>b</td></tr></table>",
            "- - - -",
        ),
        (
            "a\n\n<table><tr><td>\u{5d0}</td><td>b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "- - - - - -",
        ),
        (
            "<div><table><tr><td>\u{5d0}</td><td>b</td></tr></table></div>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl ltr - - - -",
        ),
        (
            "<table><tr dir=\"rtl\"><td>a</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "- - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table><tr dir=\"rtl\"><td>a</td></tr></table>",
            "- - - - -",
        ),
        ("<table><tr dir=\"rtl\"><td>a</td></tr></table>", "ltr"),
        (
            "<table dir=\"rtl\"><tr><td>a</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "- - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table dir=\"rtl\"><tr><td>a</td></tr></table>",
            "- - - - -",
        ),
        ("<table dir=\"rtl\"><tr><td>a</td></tr></table>", "ltr"),
        (
            "<table><tr><td>a</td><td dir=\"rtl\">b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "- rtl - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table><tr><td>a</td><td dir=\"rtl\">b</td></tr></table>",
            "- - - - - rtl",
        ),
        (
            "<table><tr><td>a</td><td dir=\"rtl\">b</td></tr></table>",
            "ltr ltr",
        ),
        (
            "<table><thead><tr><th dir=\"rtl\">a</th></tr></thead><tr><td dir=\"ltr\">b</td></tr></table>\n\n| x | y |\n|---|---|\n| a | b |",
            "rtl ltr - - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a | b |\n\n<table><thead><tr><th dir=\"rtl\">a</th></tr></thead><tr><td dir=\"ltr\">b</td></tr></table>",
            "- - - - rtl ltr",
        ),
        (
            "<table><thead><tr><th dir=\"rtl\">a</th></tr></thead><tr><td dir=\"ltr\">b</td></tr></table>",
            "ltr ltr",
        ),
        ("| x | y |\n|---|---|\n| a </table> b | c |", "- - -"),
        ("| a </table> b | y |\n|---|---|\n| b | c |", "-"),
        (
            "| x | y |\n|---|---|\n| <td dir=\"rtl\">b | c |",
            "ltr ltr auto ltr ltr",
        ),
        (
            "| <td dir=\"rtl\">b | y |\n|---|---|\n| b | c |",
            "auto ltr ltr ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| </td><td dir=\"rtl\">q</td> b | c |",
            "- - - rtl -",
        ),
        (
            "| </td><td dir=\"rtl\">q</td> b | y |\n|---|---|\n| b | c |",
            "- rtl - - -",
        ),
        (
            "| x | y |\n|---|---|\n| <tr><td dir=\"rtl\">q</td></tr> b | c |",
            "- - - rtl -",
        ),
        (
            "| <tr><td dir=\"rtl\">q</td></tr> b | y |\n|---|---|\n| b | c |",
            "- rtl - - -",
        ),
        (
            "| x | y |\n|---|---|\n| a </table><table><tr><td dir=\"rtl\">q</td></tr></table> b | c |",
            "- - - rtl",
        ),
        (
            "| a </table><table><tr><td dir=\"rtl\">q</td></tr></table> b | y |\n|---|---|\n| b | c |",
            "- rtl",
        ),
        (
            "| x | y |\n|---|---|\n| <td dir=\"rtl\">b</td></table> c | c |",
            "- - - rtl",
        ),
        (
            "| <td dir=\"rtl\">b</td></table> c | y |\n|---|---|\n| b | c |",
            "- rtl",
        ),
        (
            "| x | y |\n|---|---|\n| <table><tr><td dir=\"rtl\">q</td></tr></table></table> b | c |",
            "- - ltr ltr",
        ),
        (
            "| <table><tr><td dir=\"rtl\">q</td></tr></table></table> b | y |\n|---|---|\n| b | c |",
            "ltr ltr",
        ),
        (
            "| x | y |\n|---|---|\n| <td dir=\"ltr\">b</td></table> c | c |",
            "- - - ltr",
        ),
        (
            "| <td dir=\"ltr\">b</td></table> c | y |\n|---|---|\n| b | c |",
            "- ltr",
        ),
    ] {
        let page = page(source, false);
        assert_eq!(directions(&page), expected, "{source:?}: {page}");
        assert!(!page.contains(" >"), "{page}");
    }
}

/// An element around a lone table has its direction, whatever the note says of it. In the end the rule for items by what is around
/// them still counts. Captured, but not in the corpus yet.
#[test]
fn items_around_a_lone_table_have_its_direction() {
    let direction = |tag: &str| {
        let own = tag.split_once(" dir=\"").map(|(_, it)| it);
        own.and_then(|it| it.split('"').next())
            .unwrap_or("-")
            .to_owned()
    };
    for (source, expected) in [
        (
            "<ul dir=\"rtl\"><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></ul>",
            "auto ltr",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"auto\"><table><tr><td>a</td></tr></table></div></div>",
            "rtl ltr ltr",
        ),
        (
            "<div><div dir=\"auto\"><table><tr><td>a</td></tr></table></div></div>",
            "- ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"rtl\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"rtl\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"rtl\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul><li dir=\"rtl\"><table><tr><td>a</td></tr></table></li></ul>",
            "auto ltr",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"rtl\"><table><tr><td>a</td></tr></table></div></div>",
            "rtl ltr ltr",
        ),
        (
            "<div><div dir=\"rtl\"><table><tr><td>a</td></tr></table></div></div>",
            "- ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"ltr\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"ltr\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"ltr\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul><li dir=\"ltr\"><table><tr><td>a</td></tr></table></li></ul>",
            "auto ltr",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"ltr\"><table><tr><td>a</td></tr></table></div></div>",
            "rtl ltr ltr",
        ),
        (
            "<div><div dir=\"ltr\"><table><tr><td>a</td></tr></table></div></div>",
            "- ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "auto rtl ltr",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></div></div>",
            "rtl rtl rtl ltr",
        ),
        (
            "<div><div dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></div></div>",
            "- rtl rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"rtl\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"rtl\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"rtl\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul><li dir=\"rtl\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "auto rtl ltr",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"rtl\"><table><tr><td>א</td><td>a</td></tr></table></div></div>",
            "rtl rtl rtl ltr",
        ),
        (
            "<div><div dir=\"rtl\"><table><tr><td>א</td><td>a</td></tr></table></div></div>",
            "- rtl rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"ltr\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"ltr\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"ltr\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul><li dir=\"ltr\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "auto rtl ltr",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"ltr\"><table><tr><td>א</td><td>a</td></tr></table></div></div>",
            "rtl rtl rtl ltr",
        ),
        (
            "<div><div dir=\"ltr\"><table><tr><td>א</td><td>a</td></tr></table></div></div>",
            "- rtl rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"auto\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"auto\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul><li dir=\"auto\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"auto\"><table><tr><td></td></tr></table></div></div>",
            "rtl auto auto",
        ),
        (
            "<div><div dir=\"auto\"><table><tr><td></td></tr></table></div></div>",
            "- auto auto",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"rtl\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"rtl\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"rtl\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul><li dir=\"rtl\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"rtl\"><table><tr><td></td></tr></table></div></div>",
            "rtl auto auto",
        ),
        (
            "<div><div dir=\"rtl\"><table><tr><td></td></tr></table></div></div>",
            "- auto auto",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"ltr\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul dir=\"ltr\"><li dir=\"ltr\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul dir=\"auto\"><li dir=\"ltr\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul><li dir=\"ltr\"><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<div dir=\"rtl\"><div dir=\"ltr\"><table><tr><td></td></tr></table></div></div>",
            "rtl auto auto",
        ),
        (
            "<div><div dir=\"ltr\"><table><tr><td></td></tr></table></div></div>",
            "- auto auto",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\" class=\"callout\"><table><tr><td>a</td></tr></table></li></ul>",
            "auto ltr",
        ),
        (
            "<ul dir=\"rtl\"><li class=\"callout\"><table><tr><td>a</td></tr></table></li></ul>",
            "auto ltr",
        ),
        (
            "<ul dir=\"rtl\"><x-y><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></x-y></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><x-y><li><table><tr><td>a</td></tr></table></li></x-y></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><x-y><li dir=\"rtl\"><table><tr><td>a</td></tr></table></li></x-y></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><form><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></form></ul>",
            "auto ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\">x <table><tr><td>a</td></tr></table></li></ul>",
            "auto -",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\" style=\"color:red\"><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\"><div dir=\"auto\"><table><tr><td>a</td></tr></table></div></li></ul>",
            "auto ltr ltr",
        ),
        (
            "- <ul dir=\"rtl\"><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></ul>",
            "auto ltr ltr",
        ),
        (
            "| x |\n|---|\n| <ul dir=\"rtl\"><li dir=\"auto\"><table><tr><td>a</td></tr></table></li></ul> |",
            "ltr ltr ltr ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\" class=\"callout\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "auto rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><li class=\"callout\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "auto rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><x-y><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></x-y></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><x-y><li><table><tr><td>א</td><td>a</td></tr></table></li></x-y></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><x-y><li dir=\"rtl\"><table><tr><td>א</td><td>a</td></tr></table></li></x-y></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><form><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></form></ul>",
            "auto rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\">x <table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "auto - -",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\" style=\"color:red\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "rtl rtl ltr",
        ),
        (
            "<ul dir=\"rtl\"><li dir=\"auto\"><div dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></div></li></ul>",
            "auto rtl rtl ltr",
        ),
        (
            "- <ul dir=\"rtl\"><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></ul>",
            "auto rtl rtl ltr",
        ),
        (
            "| x |\n|---|\n| <ul dir=\"rtl\"><li dir=\"auto\"><table><tr><td>א</td><td>a</td></tr></table></li></ul> |",
            "ltr rtl rtl rtl ltr",
        ),
        (
            "<ul><li><table><tr><td>a</td></tr></table></li></ul>",
            "auto ltr",
        ),
        (
            "<ul dir=\"rtl\"><li><table><tr><td>a</td></tr></table></li></ul>",
            "ltr ltr",
        ),
        (
            "<ul><li><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
        (
            "<ul dir=\"rtl\"><li><table><tr><td></td></tr></table></li></ul>",
            "auto auto",
        ),
    ] {
        let page = page(source, false);
        let tags = page
            .split('<')
            .filter_map(|it| it.split_once('>').map(|(it, _)| it));
        let is_asked = |it: &&str| matches!(it.split(' ').next(), Some("li" | "div" | "td" | "th"));
        let directions: Vec<String> = tags.filter(is_asked).map(direction).collect();
        assert_eq!(directions.join(" "), expected, "{source:?}: {page}");
        assert!(
            !page.contains(" >") && !page.contains("\t>") && !page.contains(" d "),
            "{page}"
        );
    }
}

/// What does not belong into a table, a browser moves before it, but not white space. That goes for all of a text up to the next tag or
/// comment, also if that is gone. By captures that are not in the corpus yet, as all of these.
#[test]
fn white_space_beside_text_that_moves_out_of_a_table() {
    let row = "<tr><td>a</td></tr>";
    // If something is gone that was between them, a browser would take both for one text. So what moves is written before the table.
    for (inside, before, stays) in [
        ("\n<!-- c --> b", " b", "\n"),
        ("b<!-- c -->\n", "b", "\n"),
        ("b<!-- c -->\n<!-- c -->d", "bd", "\n"),
        ("\n</td>b", "b", "\n"),
        ("b</td>\n", "b", "\n"),
        ("\n<script>x</script>b", "b", "\n"),
        ("\n<?a?>b", "b", "\n"),
        // One text, or two that go to the same place.
        ("\nb\n", "\nb\n", ""),
        ("b\n<!-- c -->d", "b\nd", ""),
        ("b <!-- c --> d", "b  d", ""),
        (" <!-- c --> ", "", "  "),
        // Elements move too, and all stays in order.
        ("\n<!-- c --><b>b</b>", "<b>b</b>", "\n"),
        ("c<!-- c -->\n<b>b</b> d", "c<b>b</b> d", "\n"),
        ("</p>\n<!-- c -->b", "<p dir=\"auto\"></p>b", "\n"),
        ("<b>b</td></b>\n<!-- c -->d", "<b>b</b>d", "\n"),
        (
            "<br>\n<img>\n<select><option>b\n</select>\n<!-- c -->d",
            "<br><img referrerpolicy=\"no-referrer\"><select><option>b\n</option></select>d",
            "\n\n\n",
        ),
        // A `<` that starts no tag is text.
        (" < b", " &lt; b", ""),
        (" <!-- c --> < b", " &lt; b", " "),
        (" < <!-- c --> ", " &lt; ", " "),
        // White space in an element that is gone moves with that.
        ("<x>\n</x>b", "\nb", ""),
        ("<x>\n</x>", "\n", ""),
        ("<x>b\n</x>", "b\n", ""),
        ("b<x>\n</x>", "b\n", ""),
        ("<x>b</x>\n", "b", "\n"),
        ("<x>\n<X>\n</x>\n</x>b", "\n\n\nb", ""),
        ("<x>\n</y>b</x>\n", "\nb", "\n"),
        ("<x>b</td>\n</x>", "b\n", ""),
        // These are over at once, or not even there.
        ("<form>\n</td>b</form>", "b", "\n"),
        ("<param>\n</td>b", "b", "\n"),
    ] {
        let expected = format!("{before}<table><tbody>{row}{stays}</tbody></table>")
            .replace("<td>", "<td dir=\"ltr\">");
        let found = page(&format!("<div><table>{row}{inside}</table></div>"), false);
        // Whether the table is alone in the element is not asked here.
        let found = found.replace(" style=\"overflow-x: auto;\" dir=\"ltr\"", "");
        let found = found.replace("<td>", "<td dir=\"ltr\">");
        assert_eq!(found, format!("<div>{expected}</div>"), "{inside:?}");
    }
    for (source, expected) in [
        (
            "<table><tr><td>a</td>b</td>\n<td>c</td></tr></table>",
            "b<table><tbody><tr><td>a</td>\n<td>c</td></tr></tbody></table>",
        ),
        (
            "<table>\n<tr>\n<td<b>a</b></td>\n</tr>\n</table>",
            "a\n<table>\n<tbody><tr>\n</tr>\n</tbody></table>",
        ),
        (
            "<table><tr><x>\nb</x>\n<td>a</td></tr></table>",
            "\nb<table><tbody><tr>\n<td>a</td></tr></tbody></table>",
        ),
        // Then the table is not alone any more, so its cells have no direction.
        (
            "<table><tr><td>a</td></tr><foo>\n</foo></table>",
            "\n<table><tbody><tr><td>a</td></tr></tbody></table>",
        ),
        (
            "<table><tr><td>a</td></tr>\n</foo></table>",
            "<table><tbody><tr><td dir=\"ltr\">a</td></tr>\n</tbody></table>",
        ),
        // Another row ends what does not belong there.
        (
            "<table><tr><x>b</tr>\n</td>c<tr><td>a</td></tr></table>",
            "bc<table><tbody><tr></tr>\n<tr><td>a</td></tr></tbody></table>",
        ),
        // And a row that starts, too.
        (
            "<table><tr><td>a</td></tr><x>b<tr>\n<!-- c -->d<td>e</td></tr></table>",
            "bd<table><tbody><tr><td>a</td></tr><tr>\n<td>e</td></tr></tbody></table>",
        ),
        // It moves before the innermost table.
        (
            "<table><tr><td>z<table><tr><td>a</td></tr>\n<!-- c --> b</table></td><td>x</td></tr>y</table>",
            "y<table><tbody><tr><td>z b<table><tbody><tr><td>a</td></tr>\n</tbody></table></td><td>x</td></tr></tbody></table>",
        ),
        // The cells around it are as ever.
        (
            "<table><tr><td>z<table><tr><td>a</td></tr>\n<!-- c --> b</table></td><td>x</td></tr></table>",
            "<table><tbody><tr><td dir=\"ltr\">z b<table><tbody><tr><td dir=\"ltr\">a</td></tr>\n</tbody></table></td><td dir=\"ltr\">x</td></tr></tbody></table>",
        ),
        // Something else in one of them says nothing of the other.
        (
            "<table><tr><td><table><i>a</i></table></td></tr>\n<!-- c -->b</table>",
            "b<table><tbody><tr><td><i>a</i><table></table></td></tr>\n</tbody></table>",
        ),
        // Where something starts again before a text.
        (
            "<p><b>a</p><table>c</b>d<tr><td>e</td></tr></table>",
            "<p dir=\"auto\"><b>a</b></p><b>c</b>d<table><tbody><tr><td>e</td></tr></tbody></table>",
        ),
        (
            "<table><b>b</b><tr><td><table><i>a</i></table><table><i>a</i></table></td></tr>\n<!-- c -->d</table>",
            "<b>b</b>d<table><tbody><tr><td><i>a</i><table></table><i>a</i><table></table></td></tr>\n</tbody></table>",
        ),
        (
            "<table><tr><td><table><i>a</i></table><table><i>a</i></table></td></tr><b>b</b>\n<!-- c -->d</table>",
            "<b>b</b>d<table><tbody><tr><td><i>a</i><table></table><i>a</i><table></table></td></tr>\n</tbody></table>",
        ),
        // An empty paragraph in a cell stays there.
        (
            "<table><tr><td></p></td></tr>\n<!-- c -->b</table>",
            "b<table><tbody><tr><td><p dir=\"auto\"></p></td></tr>\n</tbody></table>",
        ),
        // In a cell and a caption nothing moves.
        (
            "<table><caption>\n<!-- c -->b</caption><tr><td>\n<!-- c -->b\n</td></tr></table>",
            "<table><caption>\nb</caption><tbody><tr><td dir=\"ltr\">\nb\n</td></tr></tbody></table>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// White space that moves out of a table is something beside it, so its cells have no direction.
#[test]
fn a_table_with_white_space_that_moves_is_not_alone() {
    for source in [
        "<table>\n<tr>\n<td>a</td>\n<td<img src=\"lamp.png\"/></td>\n</tr>\n</table>",
        "<table>\n<tr>\n<tha b</th>\n<th>c</th>\n</tr>\n</table>",
        "<table>\n<caption&copy; a</caption>\n<tr><td>a</td></tr>\n</table>",
    ] {
        let found = page(source, false);
        assert!(
            found.contains("<t") && !found.contains("dir="),
            "{source:?}: {found}"
        );
    }
}

/// What moves before a table in a cell says nothing of the element around the outer one.
#[test]
fn an_element_around_such_a_table_is_as_ever() {
    for text in [" b", "\n<!-- c --> b"] {
        let inner = format!("<table><tr><td>a</td></tr>{text}</table>");
        let found = page(
            &format!("<div><table><tr><td>{inner}</td></tr></table></div>"),
            false,
        );
        assert!(
            found.starts_with("<div style=\"overflow-x: auto;\" dir=\"ltr\"><table>"),
            "{found}"
        );
        // This one is not alone.
        let source = format!("<div><table><tr><td>{inner}</td></tr></table> c</div>");
        let found = page(&source, false);
        assert!(found.starts_with("<div><table>"), "{found}");
    }
}

/// A sign beside the table is text beside it.
#[test]
fn a_table_with_a_sign_beside_it_is_not_alone() {
    let source = "<table><tr><td>a</td></tr> < </table>";
    let expected = " &lt; <table><tbody><tr><td>a</td></tr></tbody></table>";
    assert_eq!(page(source, false), expected);
}

/// A value without its second quotation mark goes on to the next one of the page, and Obsidian has no directions there yet. By captures
/// that are not in the corpus yet.
#[test]
fn quotation_marks_that_go_on_behind_a_block() {
    let end = ">e<p dir=\"auto\"></p></main>";
    for (source, title) in [
        (
            "b>c</main>\n\nx",
            "b&gt;c&lt;/main&gt;\n&lt;p&gt;x&lt;/p&gt;\n&lt;p&gt;&lt;b title=",
        ),
        (
            "b>c</main>\n\n- x\n- y",
            "b&gt;c&lt;/main&gt;\n&lt;ul&gt;\n&lt;li&gt;x&lt;/li&gt;\n&lt;li&gt;y&lt;/li&gt;\n&lt;/ul&gt;\n&lt;p&gt;&lt;b title=",
        ),
        (
            "b>c</main>\n\n> x",
            "b&gt;c&lt;/main&gt;\n&lt;blockquote&gt;\n&lt;p&gt;x&lt;/p&gt;\n&lt;/blockquote&gt;\n&lt;p&gt;&lt;b title=",
        ),
    ] {
        let source = format!("<main title=\"{source}\n\n<b title=\"d\">e</b>");
        let expected = format!("<main title=\"{title}\"{end}");
        assert_eq!(page(&source, false), expected, "{source:?}");
    }
    let source = "<main title='b>c</main>\n\nx\n\n<b title='d'>e</b>";
    let title = "b&gt;c&lt;/main&gt;\n&lt;p&gt;x&lt;/p&gt;\n&lt;p&gt;&lt;b title=";
    assert_eq!(page(source, false), format!("<main title=\"{title}\"{end}"));
    // A direction that the note says is a part of it.
    let source = "<main title='b>c</main>\n\n<p dir=\"auto\">x</p>\n\n<b title='d'>e</b>";
    let title =
        "b&gt;c&lt;/main&gt;\n&lt;p dir=&quot;auto&quot;&gt;x&lt;/p&gt;\n&lt;p&gt;&lt;b title=";
    assert_eq!(page(source, false), format!("<main title=\"{title}\"{end}"));
    // Out of a callout.
    let source = "> [!note] a\n> <main title=\"b>c</main>\n\nx <b title=\"d\">e</b>";
    let title = "b&gt;c&lt;/main&gt;\n&lt;/div&gt;&lt;/div&gt;\n&lt;p&gt;x &lt;b title=";
    let found = page(source, false);
    assert!(
        found.contains(&format!("<main title=\"{title}\"{end}</div></div>")),
        "{found}"
    );
    // That of the note is one like any other, and so is one that the tag itself takes.
    for (source, expected) in [
        (
            "<main title=\"b>c</main>\n\n<p dir=\"auto\">x</p>",
            "<main title=\"b&gt;c&lt;/main&gt;\n&lt;p dir=\">x<p dir=\"auto\"></p></main>",
        ),
        (
            "<main title=\"b>c</main>\n\n# x",
            "<main title=\"b&gt;c&lt;/main&gt;\n&lt;h1 data-heading=\">x</main>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// All that is no tag. In a value no `<` and no `>` stays as it is.
fn shown_text(page: &str) -> String {
    let parts = page.split('<').map(|it| it.rsplit('>').next().unwrap());
    parts.collect()
}

/// It would take all that is behind it, as in Obsidian. By the list of broken HTML in `docs/obsidian-differences.md` it does not. The quotation
/// marks of the writer's own tags end nothing either.
#[test]
fn a_quotation_mark_that_is_never_closed_does_not_take_the_note() {
    for behind in [
        "c",
        "- c\n- d",
        "c [[link]] d",
        "c [link](http://e.com) d",
        "c [link](b.md \"title\") d",
        "## c",
        "- [ ] c",
        "> [!note] c\n> d",
        "c ![[n0]] d",
        "```js\nc\n```",
        "```\nc\n```",
        "c #tag d",
        "| c | d |\n| --- | :-: |\n| e | f |",
        // Nothing of the writer has this one, and all is gone with it, in Obsidian too.
        "c it\u{2019}s d",
    ] {
        for open in [
            "<div title=\"a\n\nb\n\n",
            "> [!note] a\n> <div title=\"a\n\nb\n\n",
        ] {
            let source = format!("{open}{behind}\n\ne");
            let found = page(&source, false);
            check_elements(&found);
            let text = shown_text(&found);
            let words = ["b", "c", "link", "d", "e"];
            for word in words
                .iter()
                .filter(|it| behind.contains(**it) || ["b", "e"].contains(it))
            {
                assert!(text.contains(word), "{word} of {source:?}: {found}");
            }
        }
    }
    // Links, headings and the like behind it are still what they are.
    for (behind, element) in [
        ("[[link]]", "<a class=\"internal-link\""),
        ("## c", "<h2 "),
        ("- [ ] c", "<ul class=\"contains-task-list\""),
        ("```js\nc\n```", "<pre class=\"language-js\""),
        ("![[n0]]", "class=\"internal-embed"),
    ] {
        let found = page(&format!("<div title=\"a\n\nb\n\n{behind}\n\ne"), false);
        assert!(found.contains(element), "{behind:?}: {found}");
    }
}

/// Whatever way the author typed it. By captures that are not in the corpus yet.
#[test]
fn an_escaped_quotation_mark_ends_an_open_value_too() {
    for sign in ["\"", "&quot;", "&#34;", "\\\""] {
        let source = format!("<div title=\"a\n\nb\n\nx {sign} y\n\nc");
        let expected =
            "<div title=\"a\n&lt;p&gt;b&lt;/p&gt;\n&lt;p&gt;x\">\n<p dir=\"auto\">c</p></div>";
        assert_eq!(page(&source, false), expected, "{source:?}");
    }
}

/// The author typed it, so it is no direction that Obsidian does not have yet.
#[test]
fn a_direction_in_a_text_is_a_text() {
    for (source, expected) in [
        // It ends the value.
        (
            "<div title=\"a\n\nb dir=\"auto\" c\n\nd \"e\" f",
            "<div title=\"a\n&lt;p&gt;b dir=\">\n<p dir=\"auto\">d \"e\" f</p></div>",
        ),
        // With the other quotation marks it stays in it, and that of the paragraph does not.
        (
            "<div title='a\n\nb dir=\"auto\" c' d>e</div>",
            "<div title=\"a\n&lt;p&gt;b dir=&quot;auto&quot; c\">e</div><p dir=\"auto\"></p>",
        ),
        // Straight behind HTML of the note, with a direction of the writer before that.
        (
            "<div title=\"a\n\n<i>b</i>\"c",
            "<div title=\"a\n&lt;p&gt;&lt;i&gt;b&lt;/i&gt;\"></div>",
        ),
        // A tag that goes on up to there takes it.
        (
            "<div title=\"a\n\nb \" dir=\"auto\" lang=\"de\">c",
            "<div title=\"a\n&lt;p&gt;b\" lang=\"de\" dir=\"auto\">c<p></p></div>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// Notes of parts with a value that is never closed before them. In Obsidian the text is lost up to the first quotation mark, whoever wrote it, but for
/// directions. Here it may never be more, and if the writer wrote that one, or nobody, nothing is lost.
#[test]
fn an_open_value_takes_no_more_than_in_obsidian() {
    #[derive(Clone, Copy, PartialEq)]
    enum By {
        Nobody,
        Author,
        Writer,
    }
    const PARTS: [(&str, By); 24] = [
        ("W", By::Nobody),
        ("- W\n- x", By::Nobody),
        ("> W", By::Nobody),
        ("*W* it's", By::Nobody),
        ("1. W", By::Nobody),
        ("<i>W</i>", By::Nobody),
        ("W dir=auto", By::Nobody),
        ("say \"x\" W", By::Author),
        ("x dir=\"auto\" W", By::Author),
        (" dir=\"auto\"", By::Author),
        ("<b title=\"x\">W</b>", By::Author),
        ("<p dir=\"auto\">W</p>", By::Author),
        ("- \"W", By::Author),
        ("> [!note] W", By::Writer),
        ("# W", By::Writer),
        ("[[W]]", By::Writer),
        ("[W](http://x.com)", By::Writer),
        ("- [ ] W", By::Writer),
        ("#W", By::Writer),
        ("```js\nW\n```", By::Writer),
        ("![[W]] W", By::Writer),
        ("$x$ W", By::Writer),
        ("[[x\"y]] W", By::Writer),
        ("[W](b.md \"x\")", By::Writer),
    ];
    const OPEN: [&str; 6] = [
        "<div title=\"a",
        "x <b title=\"a",
        "> [!note] x\n> <div title=\"a",
        "- <span class=\"a",
        "<div><a href=\"a",
        "<p dir=\"rtl\" title = \"a",
    ];
    let mut random = 1_u64;
    let mut next = |below: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % below as u64) as usize
    };
    let mut counts = [0; 3];
    for _ in 0..if cfg!(debug_assertions) {
        20_000
    } else {
        200_000
    } {
        let parts: Vec<_> = (0..1 + next(7)).map(|_| PARTS[next(PARTS.len())]).collect();
        let mut source = OPEN[next(OPEN.len())].to_string();
        for (index, (part, _)) in parts.iter().enumerate() {
            source.push_str("\n\n");
            source.push_str(&part.replace('W', &format!("word{index}")));
        }
        let first = parts.iter().position(|it| it.1 != By::Nobody);
        let by = first.map_or(By::Nobody, |it| parts[it].1);
        counts[by as usize] += 1;
        // What is in the part that ends the value can be in the tag still.
        let from = first.filter(|_| by == By::Author).map_or(0, |it| it + 1);
        let found = page(&source, false);
        check_elements(&found);
        let text = shown_text(&found);
        for (index, (part, _)) in parts.iter().enumerate().skip(from) {
            let word = format!("word{index}");
            assert!(
                !part.contains('W') || text.contains(&word),
                "{word} of {source:?}: {found}"
            );
        }
    }
    assert!(counts.iter().all(|it| *it > 500), "{counts:?}");
}

/// Obsidian has the table in the paragraph, so the first `</p>` ends that. Only what is behind it makes another one.
#[test]
fn a_second_end_of_a_paragraph_with_a_table() {
    let empty = "<p dir=\"auto\"></p>";
    for (inside, cell, count) in [
        ("a", "a", 1),
        ("\n\na", "\n<p>a</p>", 2),
        ("a\n\nb", "a\n<p>b</p>", 2),
        ("\n\na\n\n", "\n<p>a</p>\n", 1),
    ] {
        let source = format!("<p><table><tr><td>{inside}</td></tr></table></p>");
        let table = format!("<table><tbody><tr><td dir=\"ltr\">{cell}</td></tr></tbody></table>");
        let expected = format!("{empty}{table}{}", empty.repeat(count));
        assert_eq!(page(&source, false), expected, "{source:?}");
    }
}

/// The value of the first attribute with this name, as a browser reads it.
fn value_in(page: &str, name: &str) -> Option<String> {
    let mut tags = page.split('<').filter_map(|it| Some(it.split_once('>')?.0));
    let start = format!(" {name}=\"");
    let value = tags.find_map(|it| it.split_once(&start)?.1.split('"').next())?;
    let value = value.replace("&lt;", "<").replace("&gt;", ">");
    Some(value.replace("&quot;", "\"").replace("&amp;", "&"))
}

/// Where a value ends and what a style means are two questions: the style is that of the value that any other attribute would have there.
#[test]
fn a_style_without_its_end_is_read_as_any_value() {
    const STYLES: [&str; 14] = [
        "color: red; ",
        "color: r\\65 d; ",
        "color: red/* a */; ",
        "color: r\\65 d; /* ",
        "c\\6flor: red; font-family: 'a",
        "font-family: 'a\\27 b'; ",
        "color: red; \\",
        "color: red; po\\73ition: fixed; ",
        "color: red; position: fixed; /* ",
        "color: red; width: calc(",
        "color: red; background: u\\72l(",
        "color: red; background: url(",
        "/*",
        "\\",
    ];
    const BEHIND: [&str; 12] = [
        "b",
        "b \" c",
        "b; font-size: 2em \" c",
        "b */; font-size: 2em; po\\73ition: fixed \" c",
        "b */ font-size: 2\\65m; \"position: fixed",
        "b'; font-size: 2em; \" c",
        "b); font-size: 2em; \" c",
        "# b */; font-size: 2em \" c",
        "[[b]] */; font-size: 2em \" c",
        "<i style=\"font-size: 2\\65m\">b</i>",
        "b dir=\"auto\" */; font-size: 2em \" c",
        "- b \\\" c",
    ];
    // The style, and what is behind the blank line.
    const AROUND: [[&str; 2]; 14] = [
        ["<div style=\"", ""],
        ["<div>x <b style=\"", ""],
        ["<div style='", ""],
        ["<div title=\"a\" style=\"", ""],
        ["> [!note] x\n> <div style=\"", ""],
        ["<div><img height=\"1\" style=\"", ""],
        // Twice: the first one counts.
        ["<div style=\"width: 1\\px\" style=\"", ""],
        [
            "<div style=\"",
            " <b style=\"c\\olor: blue\" style=\"position: fixed\">",
        ],
        // Tables, whole and broken.
        ["<table style=\"", ""],
        ["<table><tr><td style=\"", ""],
        ["<table><tr><td<b>a</b></td><td style=\"", ""],
        ["<table><tr><td>a</td><b style=\"", "</td></tr></table>"],
        ["<table><tr></td style=\"color: blue\"><td/style=\"", ""],
        ["<table\n<tr style=\"", ""],
    ];
    let mut counts = [0; 2];
    for [before, after] in AROUND {
        let mut count = 0;
        for style in STYLES {
            for behind in BEHIND {
                let source = format!("{before}{style}\n\n{behind}{after}\n\ne");
                let found = page(&source, false);
                check_elements(&found);
                // With another name, the value is there as it was read.
                let plain = page(
                    &source
                        .replace("title=", "lang=")
                        .replace("style=", "title="),
                    false,
                );
                let Some(read) = value_in(&plain, "title") else {
                    // Without a second `'` all is gone, as in Obsidian.
                    assert_eq!(value_in(&found, "style"), None, "{source:?}: {found}");
                    continue;
                };
                count += 1;
                let signs = [
                    ("&", "&amp;"),
                    ("<", "&lt;"),
                    (">", "&gt;"),
                    ("\"", "&quot;"),
                ];
                let closed = signs
                    .iter()
                    .fold(read.clone(), |it, (from, to)| it.replace(from, to));
                let name = if before.contains("<img") { "img" } else { "b" };
                let expected = value_in(
                    &page(&format!("<{name} style=\"{closed}\">"), false),
                    "style",
                );
                let own = value_in(&found, "style").map(|it| it.replace("overflow-x: auto;", ""));
                let own = own.map(|it| it.trim_end_matches("; ").to_string());
                // The next `style` of the page, if this one has nothing left.
                if expected.is_some() {
                    assert_eq!(own, expected, "{source:?} {read:?}: {found}");
                }
                counts[usize::from(expected.is_some())] += 1;
                for tag in found
                    .split('<')
                    .filter_map(|it| Some(it.split_once('>')?.0))
                {
                    let Some((_, value)) = tag.split_once(" style=\"") else {
                        continue;
                    };
                    let value = value.split('"').next().unwrap();
                    let is_bad = |it: &&str| value.contains(*it);
                    let bad = ["\\", "/*", "position", "url", "calc", "<", "&lt;"];
                    assert_eq!(
                        bad.iter().find(|it| is_bad(it)),
                        None,
                        "{source:?}: {found}"
                    );
                }
            }
        }
        assert!(count > 20, "{before:?}: {count}");
    }
    assert!(counts.iter().all(|it| *it > 100), "{counts:?}");
}

#[test]
fn styles_beside_values_that_are_left_open() {
    let end = "<p dir=\"auto\"></p>";
    for (source, expected) in [
        // Behind such a value, in the same tag and in the next one.
        (
            "<div title=\"a\n\nb\" style=\"c\\6flor: red/* */; po\\sition: fixed\">c</div>",
            format!("<div title=\"a\n&lt;p&gt;b\" style=\"color: red\">c</div>{end}"),
        ),
        (
            "<div title=\"a\n\n<b style=\"c\\6flor: red\">c</b>",
            format!("<div title=\"a\n&lt;p&gt;&lt;b style=\">c{end}</div>"),
        ),
        // In one that is ended by nothing, the next style is its own.
        (
            "<div title=\"a\n\n[[b]]\n\n<b style=\"c\\6flor: red\">c</b>",
            "<div title=\"a\n&lt;p dir=\"><a class=\"internal-link\" href=\"b\" data-href=\"b\" target=\"_blank\" rel=\"noopener nofollow\">b</a><p dir=\"auto\"></p>\n<p dir=\"auto\"><b style=\"color: red\">c</b></p></div>".to_string(),
        ),
        // The first style is the one that takes the text.
        (
            "<div style=\"color: r\\65 d; /*\n\nb\" style=\"color: blue\">c</div>",
            format!("<div style=\"color: red\">c</div>{end}"),
        ),
        (
            "<div style=\"color: r\\65 d\" style=\"color: blue; /*\n\nb\">c</div>",
            format!("<div style=\"color: red\">c</div>{end}"),
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}
