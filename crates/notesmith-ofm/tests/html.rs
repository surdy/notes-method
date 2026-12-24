//! Pages, as in the captures. Names in comments are cases of the parity corpus.

mod common;

use notesmith_ofm::html::{Options, write};
use notesmith_ofm::{Document, Kind, NoFiles, Refusal, parse};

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
    // Guesses, on the list of what needs a capture.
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
    // Not captured. No text can leave the attribute or add a class.
    none("\"><img/src=x>", "language-&quot;&gt;&lt;img/src=x&gt;");
    none(
        "a\u{c}copy-code-button",
        "language-a\u{fffd}copy-code-button",
    );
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
fn html_is_text() {
    check_paragraph(
        "a <b onclick=\"x()\">c</b>",
        "a &lt;b onclick=\"x()\"&gt;c&lt;/b&gt;",
        "a &lt;b onclick=\"x()\"&gt;c&lt;/b&gt;",
    );
    check(
        "<script>x()</script>\n\n- <div>\n\n  a",
        "<p dir=\"auto\">&lt;script&gt;x()&lt;/script&gt;</p>\n<ul>\n<li dir=\"auto\">\n\
         <p>&lt;div&gt;</p>\n<p>a</p>\n</li>\n</ul>",
    );
}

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
    let classes = [
        "language-none",
        "language-a\u{fffd}b language-none is-loaded",
    ];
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
            "</ul>",
            "<ol>",
            "</ol>",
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
            "</del>",
            "<div class=\"mermaid node-insert-event\">",
            "</div>",
        ];
        if let Some(tag) = tags.iter().find(|tag| rest.starts_with(**tag)) {
            rest = &rest[tag.len()..];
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
        if let Some(link) = rest.strip_prefix("<a class=\"internal-link\"") {
            let (attributes, after) = link.split_once('>').unwrap();
            // Only these, and in between nothing that could be another.
            let mut parts = attributes.split('"');
            let mut names = Vec::new();
            while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
                assert!(!value.contains(['<', '\0', '\n', '\r']), "{value:?}");
                assert!(name != " href=" || !value.trim().starts_with("javascript"));
                names.push(name);
            }
            names.retain(|name| {
                ![" href=", " aria-label=", " data-tooltip-position="].contains(name)
            });
            assert_eq!(names, [" data-href=", " target=", " rel="]);
            let (shown, after) = after.split_once("</a>").unwrap();
            let characters = [
                ("&lt;", "<"),
                ("&gt;", ">"),
                ("&nbsp;", " "),
                ("&amp;", "&"),
            ];
            let shown = characters
                .iter()
                .fold(shown.to_string(), |text, (from, to)| text.replace(from, to));
            text.push_str(&shown);
            rest = after;
            continue;
        }
        if let Some(link) = rest.strip_prefix("<a ") {
            let (attributes, after) = link.split_once('>').unwrap();
            let mut parts = attributes.split('"');
            let mut names = Vec::new();
            while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
                assert!(
                    value.is_ascii() && !value.contains(['<', '\0', '\n']),
                    "{value:?}"
                );
                let value = value.trim().to_ascii_lowercase();
                assert!(
                    name != "href=" || !value.starts_with("javascript"),
                    "{link}"
                );
                names.push(name.trim());
            }
            names.retain(|name| !["href=", "aria-label=", "data-tooltip-position="].contains(name));
            assert_eq!(names, ["class=", "rel=", "target="]);
            // What it shows is text, and that is read as all other.
            let (shown, _) = after.split_once("</a>").unwrap();
            assert!(!shown.contains('<'), "{shown:?}");
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("</a>") {
            rest = after;
            continue;
        }
        if let Some(list) = rest.strip_prefix("<ol start=\"") {
            let (number, after) = list.split_once("\">").unwrap();
            assert!(!number.is_empty() && number.bytes().all(|it| it.is_ascii_digit()));
            rest = after;
            continue;
        }
        let class = rest
            .strip_prefix("<pre class=\"")
            .or_else(|| rest.strip_prefix("<code class=\""));
        let (class, after) = class.expect(rest).split_once('"').unwrap();
        assert!(!class.contains(['<', '>', '\0']), "{class:?}");
        let mut classes = class.split_ascii_whitespace();
        assert!(classes.all(|it| it.starts_with("language-") || it == "is-loaded"));
        rest = after.strip_prefix('>').expect("another attribute");
    }
    text + rest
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

/// What the tree says that the text is, without what the page may leave out.
fn text_in(note: &Document) -> String {
    let info = |id| {
        note.parent(id)
            .is_some_and(|id| note.kind(id) == Kind::Info)
    };
    let texts = note.walk().filter(|id| !info(*id)).map(|id| {
        let text = note.source(id);
        match note.kind(id) {
            Kind::Text | Kind::Yaml => text.to_string(),
            Kind::Escape => text[1..].to_string(),
            Kind::Entity => meaning(text).to_string(),
            Kind::Wikilink => {
                let is_space = |c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}';
                let inside = text[2..text.len() - 2].trim_matches(is_space);
                match inside
                    .split_once('|')
                    .filter(|(target, _)| !target.is_empty())
                {
                    Some((_, alias)) => alias.to_string(),
                    None if inside.contains('#') => {
                        let parts: Vec<_> =
                            inside.split('#').filter(|part| !part.is_empty()).collect();
                        parts.join(">")
                    }
                    None => inside.to_string(),
                }
            }
            _ => String::new(),
        }
    });
    texts.collect()
}

fn visible(text: &str) -> String {
    let is_left_out = |c: &char| c.is_whitespace() || matches!(c, '\0' | '\u{feff}');
    text.chars().filter(|c| !is_left_out(c)).collect()
}

#[test]
fn hostile_notes_stay_text() {
    const PIECES: [&str; 71] = [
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
        let expected = visible(&text_in(&parse(&source).unwrap()));
        for strict in [true, false] {
            let page = page(&source, strict);
            assert_eq!(visible(&text_of(&page)), expected, "{source:?}\n{page}");
            assert!(!page.contains(['\r', '\0']));
        }
    }
}

#[test]
fn hard_patterns() {
    for (_, source) in [common::all(3_000), common::deep(3_000)].concat() {
        let expected = visible(&text_in(&parse(&source).unwrap()));
        assert_eq!(visible(&text_of(&page(&source, false))), expected);
    }
}
