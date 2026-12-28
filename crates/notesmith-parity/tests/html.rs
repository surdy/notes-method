use notesmith_parity::html::{MAX_DEPTH, Node, Tree, subtree_ends};
use std::time::{Duration, Instant};

fn parse(html: &str) -> Tree {
    notesmith_parity::html::parse(html).unwrap()
}

fn outline(html: &str) -> Vec<String> {
    parse(html)
        .iter()
        .map(|node| format!("{}{node}", "  ".repeat(node.depth)))
        .collect()
}

#[test]
fn a_tree_has_elements_attributes_text_and_comments() {
    assert_eq!(
        outline("<p dir=auto class='a b'>x &amp; <b>y</b></p>\n<!--c-->"),
        [
            r#"<p class="a b" dir="auto">"#,
            r#"  "x & ""#,
            "  <b>",
            r#"    "y""#,
            r#""\n""#,
            "<!--c-->",
        ]
    );
}

/// It is read otherwise only at the start of a `pre`, and there it has all that was written.
#[test]
fn a_page_that_a_browser_has_written() {
    let written = |html: &str| notesmith_parity::html::parse_written(html).unwrap();
    for (html, same) in [
        ("<pre>\na</pre>", "<pre>\n\na</pre>"),
        ("<pre>\n\na</pre>b", "<pre>\n\n\na</pre>b"),
        (
            "<p>\n</p>\n<pre class=\"a>b\">\n<b>\nc</b></pre>\n<pre>\n</pre>",
            "<p>\n</p>\n<pre class=\"a>b\">\n\n<b>\nc</b></pre>\n<pre>\n\n</pre>",
        ),
        ("<textarea>\na</textarea>", "<textarea>\n\na</textarea>"),
        ("<listing>\na</listing>", "<listing>\n\na</listing>"),
        // Not at the start, not in such an element, and no tag.
        ("<pre>a\nb</pre>\nc", "<pre>a\nb</pre>\nc"),
        ("<pre> \na</pre>", "<pre> \na</pre>"),
        ("<pre><b></b>\na</pre>", "<pre><b></b>\na</pre>"),
        ("<pre></pre>\na", "<pre></pre>\na"),
        ("<div>\na</div>", "<div>\na</div>"),
        ("<!--<pre>\na-->", "<!--<pre>\na-->"),
        ("<style><pre>\na</style>", "<style><pre>\na</style>"),
        ("<style><pre>\na</style>b", "<style><pre>\na</style>b"),
        (
            "<textarea><pre>\na</textarea>",
            "<textarea><pre>\na</textarea>",
        ),
        ("a", "a"),
        // However it is spelled.
        ("<PRE>\na</PRE>", "<pre>\n\na</pre>"),
        ("<pre\n>&#10;a</pre>", "<pre>\n\na</pre>"),
        ("<pre>\r\na</pre>", "<pre>\n\na</pre>"),
        ("<pre>\ra</pre>", "<pre>\n\na</pre>"),
        ("<textarea>&#xA;a</textarea>", "<textarea>\n\na</textarea>"),
        // Where a browser reads it by itself: the first of these is another element, and the second ends the `math`.
        (
            "<svg><textarea>\na</textarea></svg>",
            "<svg><textarea>\na</textarea></svg>",
        ),
        (
            "<math><listing>\na</listing></math>",
            "<math></math><listing>\n\na</listing>",
        ),
        // Where one of HTML is in SVG, also below a `style`, which is no text there.
        (
            "<svg><style><foreignObject><pre>\na</pre></foreignObject></style></svg>",
            "<svg><style><foreignObject><pre>\n\na</pre></foreignObject></style></svg>",
        ),
        (
            "<table><tr><td><pre>\na</pre></td></tr></table>",
            "<table><tr><td><pre>\n\na</pre></td></tr></table>",
        ),
        (
            "<template><pre>\na</pre></template>",
            "<template><pre>\n\na</pre></template>",
        ),
        (
            "<pre><pre>\na</pre>\nb</pre>",
            "<pre><pre>\n\na</pre>\nb</pre>",
        ),
    ] {
        assert_eq!(written(html), parse(same), "{html}");
    }
    assert_ne!(written("<pre>\na</pre>"), written("<pre>a</pre>"));
}

#[test]
fn a_page_as_it_was_written() {
    let outline = |html: &str| {
        let tree = notesmith_parity::html::as_written(html).unwrap();
        let line = |node: &Node| format!("{}{node}", " ".repeat(node.depth));
        tree.iter().map(line).collect::<Vec<_>>().join("\n")
    };
    for (html, tree) in [
        (
            "<p>a<div>b</div><p>c</p></p>d",
            "<p>\n \"a\"\n <div>\n  \"b\"\n <p>\n  \"c\"\n\"d\"",
        ),
        ("<table><b>a</b></table>", "<table>\n <b>\n  \"a\""),
        ("<b><b></b></b><a><a></a></a>", "<b>\n <b>\n<a>\n <a>"),
        (
            "<p>a<br>b<img src=\"c\">d</p>",
            "<p>\n \"a\"\n <br>\n \"b\"\n <img src=\"c\">\n \"d\"",
        ),
        ("<pre>\na</pre>", "<pre>\n \"\\na\""),
        (
            "<style>a > b {} </p>&amp;</style>",
            "<style>\n \"a > b {} </p>&amp;\"",
        ),
        (
            "<!-- <p> --><a title=\"<b> &amp; &quot;\">&lt;p&gt;</a>",
            "<!-- <p> -->\n<a title=\"<b> & \\\"\">\n \"<p>\"",
        ),
        (
            "<svg><path d=\"M0\"></path></svg><x-y></x-y>",
            "<svg:svg>\n <svg:path d=\"M0\">\n<x-y>",
        ),
    ] {
        assert_eq!(outline(html), tree, "{html}");
    }
}

/// Where SVG and MathML start and end, as a browser reads it.
#[test]
fn a_page_as_it_was_written_says_which_elements_are_of_a_drawing() {
    for html in [
        "<svg><style>a &gt; b</style><g><a>b</a></g></svg><a>c</a>",
        "<svg><foreignobject><div><svg><path></path></svg><b>a</b></div></foreignobject><path></path></svg>",
        "<svg><style><g>a</g>&lt;</style><script>b</script></svg><style>&lt;<b></b></style>",
        "<svg><title><b>a</b></title><desc><i>b</i></desc><title></title></svg>",
        "<math><mi><b>a</b></mi><mrow><mi>b</mi></mrow><mtext><svg><g></g></svg></mtext></math>",
        "<math><annotation-xml encoding=\"text/html\"><p>a</p></annotation-xml></math>",
        "<math><annotation-xml><mi>a</mi></annotation-xml></math>",
    ] {
        let names = |tree: notesmith_parity::html::Tree| {
            let name = |node: &Node| node.to_string().to_ascii_lowercase();
            tree.iter().map(name).collect::<Vec<_>>()
        };
        let written = notesmith_parity::html::as_written(html).unwrap();
        assert_eq!(names(written), names(parse(html)), "{html}");
    }
}

#[test]
fn a_page_that_no_browser_wrote_is_refused() {
    for html in [
        "<p>a",
        "a</p>",
        "<p><b>a</p></b>",
        "<p><b>a</p>",
        "<br></br>",
        "<br/>",
        "<p/>",
        "<iframe>a",
        "a < b",
        "a <3",
        "<!doctype html>",
        "<!-- a",
        "a<!-- b --><p title=\"c",
        "<svg><path></svg>",
    ] {
        assert!(notesmith_parity::html::as_written(html).is_err(), "{html}");
    }
    for html in ["", "a > b", "a<!-- <b> --> c<!-- d -->", "<x-y></x-y><wbr>"] {
        assert!(notesmith_parity::html::as_written(html).is_ok(), "{html}");
    }
}

#[test]
fn spellings_that_a_browser_reads_as_the_same_are_the_same() {
    for (a, b) in [
        ("<br />", "<br>"),
        (r#"<input checked="" type="x">"#, "<input type=x checked>"),
        ("&quot;&#39;", "\"'"),
        ("<P>a", "<p>a</p>"),
    ] {
        assert_eq!(parse(a), parse(b));
    }
}

#[test]
fn anything_a_browser_can_tell_apart_differs() {
    for (a, b) in [
        ("<p>a</p>", "<p>a </p>"),
        ("<p>a</p>\n", "<p>a</p>"),
        ("<p>a</p>", "<div>a</div>"),
        ("<p>a</p>", "<p dir=\"auto\">a</p>"),
        ("<p class=\"a b\"></p>", "<p class=\"b a\"></p>"),
        ("<i>a<b>b</b></i>", "<i>a</i><b>b</b>"),
        ("<template><p></template>", "<template></template>"),
        ("<svg><a></a></svg>", "<svg></svg><a></a>"),
        ("<!--a-->", "<!--b-->"),
    ] {
        assert_ne!(parse(a), parse(b), "{a} and {b}");
    }
}

#[test]
fn elements_of_a_drawing_are_marked_as_such() {
    assert_eq!(
        outline(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewbox="0"><a xlink:href="#x"></a></svg>"##
        ),
        [
            r#"<svg:svg viewBox="0" xmlns="http://www.w3.org/2000/svg">"#,
            r##"  <svg:a xlink:href="#x">"##,
        ]
    );
}

#[test]
fn a_subtree_ends_before_the_next_sibling() {
    let tree = parse("<ul><li><b>x</b></li><li>y</li></ul>z");
    assert_eq!(
        tree.iter().map(Node::name).collect::<Vec<_>>(),
        ["ul", "li", "b", "#text", "li", "#text", "#text"]
    );
    assert_eq!(subtree_ends(&tree), [6, 4, 4, 4, 6, 6, 7]);
    assert_eq!(subtree_ends(&[]), [0; 0]);
}

#[test]
fn broken_and_very_deep_html_is_parsed_in_bounded_time() {
    assert_eq!(parse("<p <<</ b><a href='").len(), 1);
    parse(&"<b><p>".repeat(300));
    parse(&"<a><table>".repeat(300));
}

#[test]
fn a_page_nested_deeper_than_browsers_allow_is_refused_soon() {
    assert_eq!(parse(&"<div>".repeat(MAX_DEPTH)).len(), MAX_DEPTH);
    let started = Instant::now();
    for deep in [
        "<div>".repeat(MAX_DEPTH + 1),
        "<div>".repeat(1_000_000),
        "<b><i>".repeat(200_000) + "x",
        "<table>".to_string() + &"<div>".repeat(1_000_000),
        "<template>".repeat(100_000),
        "<div>".repeat(1_000) + &"</div>".repeat(1_000) + "<p>x</p>",
    ] {
        assert!(notesmith_parity::html::parse(&deep).is_err());
    }
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn long_pages_are_read_whole() {
    let page = "<p>é&amp;<b class=\"x\">😀</b></p>\n".repeat(100_000);
    let started = Instant::now();
    let tree = parse(&page);
    assert!(started.elapsed() < Duration::from_secs(30));
    let one = parse("<p>é&amp;<b class=\"x\">😀</b></p>\n");
    assert_eq!(tree.len(), one.len() * 100_000);
    assert!(tree.chunks(one.len()).all(|chunk| chunk == one));
}
