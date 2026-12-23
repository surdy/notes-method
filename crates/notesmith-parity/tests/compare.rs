use notesmith_parity::compare::{self, Difference, html_diff};
use notesmith_parity::html::Tree;
use notesmith_parity::json::{self, Json};

fn parse(html: &str) -> Tree {
    notesmith_parity::html::parse(html).unwrap()
}

fn html(obsidian: &str, candidate: &str) -> Difference {
    compare::html(&parse(obsidian), &parse(candidate)).unwrap()
}

fn metadata(field: &str, obsidian: &str, candidate: &str) -> Difference {
    let json = |text: &str| (!text.is_empty()).then(|| json::parse(text).unwrap());
    compare::metadata(field, json(obsidian).as_ref(), json(candidate).as_ref()).unwrap()
}

#[test]
fn equal_trees_have_no_difference() {
    let page = "<ul><li>a</li></ul>\n";
    assert_eq!(compare::html(&parse(page), &parse(page)), None);
    assert_eq!(compare::html(&parse(""), &parse("")), None);
}

#[test]
fn an_attribute_that_differs_is_named() {
    let found = html(
        r#"<ul><li>a</li><li dir="auto" class="x">b</li></ul>"#,
        r#"<ul><li>a</li><li class="y">b</li></ul>"#,
    );
    assert_eq!(found.path, "ul:1 > li:2");
    assert_eq!(found.feature, "list");
    assert_eq!(found.group, "ul > li: attributes class, dir");
    assert_eq!(found.obsidian, r#"<li class="x" dir="auto">"#);
    assert_eq!(found.candidate, r#"<li class="y">"#);
}

#[test]
fn every_kind_of_difference_has_its_group() {
    for (obsidian, candidate, group) in [
        ("<p>a</p>", "<h1>a</h1>", "p: h1 instead"),
        ("<p>a</p>", "<p>b</p>", "p > #text: text"),
        ("<p>a<b>b</b></p>", "<p>a</p>", "p > b: missing"),
        ("<p>a</p>", "<p>a<b>b</b></p>", "p > b: not in Obsidian"),
        (
            "<p>a</p><p>b</p>",
            "<p>a<b>b</b></p>",
            "p > b: not in Obsidian",
        ),
        ("<p>a</p>\n", "<p>a</p>", "#text: missing"),
        ("", "<p>a</p>", "p: not in Obsidian"),
    ] {
        assert_eq!(html(obsidian, candidate).group, group);
    }
}

#[test]
fn positions_do_not_split_a_group() {
    let one = html("<p>a</p><p>b<i>c</i></p>", "<p>a</p><p>b</p>");
    let two = html("<p>b<i>c</i></p>", "<p>b</p>");
    assert_eq!(
        (one.path.as_str(), two.path.as_str()),
        ("p:2 > i:1", "p:1 > i:1")
    );
    assert_eq!((one.feature, one.group), (two.feature, two.group));
}

#[test]
fn the_feature_is_the_innermost_one_that_obsidian_marks() {
    for (page, feature) in [
        (r#"<div class="callout" data-x="1">"#, "callout"),
        (
            r#"<div class="callout"><div class="callout-title" data-x="1">"#,
            "callout",
        ),
        (r#"<p><span class="math math-inline" data-x="1">"#, "math"),
        (r#"<div class="mermaid" data-x="1">"#, "diagram"),
        (
            r#"<p><a class="internal-link" data-x="1">"#,
            "internal link",
        ),
        (
            r#"<p><a class="external-link" data-x="1">"#,
            "external link",
        ),
        (r#"<p><a class="tag" data-x="1">"#, "tag"),
        (r#"<p><span class="internal-embed" data-x="1">"#, "embed"),
        (r#"<sup class="footnote-ref" data-x="1">"#, "footnote"),
        (
            r#"<pre class="frontmatter language-yaml" data-x="1">"#,
            "frontmatter",
        ),
        (r#"<ul><li class="task-list-item" data-x="1">"#, "task"),
        (r#"<pre><code data-x="1">"#, "code"),
        (r#"<table><tbody><tr><td data-x="1">"#, "table"),
        (r#"<blockquote><p data-x="1">"#, "paragraph"),
        (r#"<p><mark data-x="1">"#, "highlight"),
        (r#"<video data-x="1">"#, "video"),
    ] {
        assert_eq!(
            html(page, &page.replace(" data-x=\"1\"", "")).feature,
            feature,
            "{page}"
        );
    }
    assert_eq!(
        html("<p>a</p>\n<p>b</p>", "<p>a</p><p>b</p>").feature,
        "white space between blocks"
    );
}

#[test]
fn long_text_is_shown_around_the_difference() {
    let start = "é".repeat(500);
    let found = html(&format!("<p>{start}x</p>"), &format!("<p>{start}y</p>"));
    assert!(
        found.obsidian.contains('x') && found.obsidian.chars().count() < 120,
        "{}",
        found.obsidian
    );
    assert!(found.candidate.contains('y'));
}

#[test]
fn metadata_differences_have_a_path_and_a_group() {
    for (field, obsidian, candidate, path, group) in [
        (
            "links",
            r#"[{"a": 1}, {"a": 1}]"#,
            r#"[{"a": 1}, {"a": 2}]"#,
            "links[1].a",
            "links[].a: value",
        ),
        (
            "links",
            r#"[{"a": 1}]"#,
            r#"[{"a": "1"}]"#,
            "links[0].a",
            "links[].a: text instead of number",
        ),
        (
            "links",
            r#"[{"a": 1}]"#,
            "[{}]",
            "links[0].a",
            "links[].a: missing",
        ),
        (
            "links",
            "[{}]",
            r#"[{"a": 1}]"#,
            "links[0].a",
            "links[].a: not in Obsidian",
        ),
        ("links", "[1, 2]", "[1]", "links[1]", "links[]: missing"),
        (
            "links",
            "[1]",
            "[1, 2]",
            "links[1]",
            "links[]: not in Obsidian",
        ),
        ("links", "[]", "", "links", "links: missing"),
        ("tags", "", "[1]", "tags", "tags: not in Obsidian"),
        (
            "frontmatter",
            r#"{"x": {"y": 1}}"#,
            r#"{"x": {"y": 2}}"#,
            "frontmatter.x.y",
            "frontmatter.*.*: value",
        ),
        (
            "blocks",
            r#"{"x": {"id": 1}}"#,
            r#"{"x": {"id": 2}}"#,
            "blocks.x.id",
            "blocks.*.id: value",
        ),
        (
            "unresolvedLinks",
            r#"{"x": 1}"#,
            r#"{"x": 2}"#,
            "unresolvedLinks.x",
            "unresolvedLinks.*: value",
        ),
    ] {
        let found = metadata(field, obsidian, candidate);
        assert_eq!((found.path.as_str(), found.group.as_str()), (path, group));
        assert_eq!(found.feature, field);
    }
}

#[test]
fn the_diff_shows_every_difference() {
    let diff = html_diff(
        &parse("<p>a</p><p>b</p><p>c</p>"),
        &parse("<p>x</p><p>b</p><p>y</p>"),
    );
    for line in ["-  \"a\"", "+  \"x\"", "   \"b\"", "-  \"c\"", "+  \"y\""] {
        assert!(diff.lines().any(|found| found == line), "{line} in\n{diff}");
    }
}

#[test]
fn very_deep_and_very_wide_trees_are_compared_in_bounded_time() {
    let deep = "<div>".repeat(500);
    assert!(compare::html(&parse(&deep), &parse(&(deep.clone() + "x"))).is_some());
    let wide = "<p>a</p>".repeat(20_000);
    assert!(compare::html(&parse(&wide), &parse(&(wide.clone() + "x"))).is_some());
}

#[test]
fn whatever_is_not_the_same_has_a_difference() {
    let twice = Json::object([("a", Json::integer(1)), ("a", Json::integer(2))]);
    for once in [r#"{"a": 1}"#, r#"{"a": 2}"#, r#"{"a": 1, "b": 1}"#] {
        let once = json::parse(once).unwrap();
        assert!(
            compare::metadata("blocks", Some(&once), Some(&twice)).is_some(),
            "{once}"
        );
        assert!(
            compare::metadata("blocks", Some(&twice), Some(&once)).is_some(),
            "{once}"
        );
    }
}
