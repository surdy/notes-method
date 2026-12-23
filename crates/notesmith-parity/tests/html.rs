use notesmith_parity::html::{Node, parse, subtree_end};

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
    assert_eq!(subtree_end(&tree, 0), 6);
    assert_eq!(subtree_end(&tree, 1), 4);
    assert_eq!(subtree_end(&tree, 6), 7);
}

#[test]
fn broken_and_very_deep_html_is_parsed_in_bounded_time() {
    assert_eq!(parse("<p <<</ b><a href='").len(), 1);
    assert_eq!(parse(&"<div>".repeat(5_000)).len(), 5_000);
    parse(&"<b><p>".repeat(300));
    parse(&"<a><table>".repeat(300));
}
