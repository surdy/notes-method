//! For every rule: what it removes, and that it hides nothing that means something.

use notesmith_parity::html::Tree;
use notesmith_parity::json::{self, Json};
use notesmith_parity::metadata::{keys_in_order, reordered, same};
use notesmith_parity::rules::{
    self, Counts, Offsets, Recorded, Rule, normalize_field, normalize_html,
};

const ID: &str = "0029d2c2b51f216705e5";

fn parse(html: &str) -> Tree {
    notesmith_parity::html::parse(html).unwrap()
}

fn html(text: &str, vault_id: Option<&str>) -> (Tree, Counts) {
    let mut counts = Counts::default();
    let recorded = Recorded {
        is_obsidian: vault_id.is_some(),
        vault_id,
        mermaid: None,
    };
    (
        normalize_html(parse(text), recorded, &mut counts).unwrap(),
        counts,
    )
}

/// `obsidian` matches `same` and none of `different`; the rule is counted `times` for it.
fn check(rule: &Rule, times: usize, obsidian: &str, same: &str, different: &[&str]) {
    let (expected, counts) = html(obsidian, Some(ID));
    assert_ne!(parse(obsidian), parse(same), "the rule is not needed here");
    assert_eq!(expected, html(same, None).0);
    assert_eq!(counts.get(rule), times);
    for other in different {
        assert_ne!(expected, html(other, None).0, "hidden: {other}");
    }
}

#[test]
fn vault_id_hides_only_the_recorded_id() {
    check(
        &rules::VAULT_ID,
        1,
        &format!(r#"<img src="app://{ID}/vault/a.png?1">"#),
        r#"<img src="app://vault-id/vault/a.png?1">"#,
        &[
            r#"<img src="app://vault-id/vault/b.png?1">"#,
            r#"<img src="app://vault-id/vault/a.png?2">"#,
            r#"<img src="app://ffffffffffffffffffff/vault/a.png?1">"#,
            r#"<img src="a.png">"#,
        ],
    );
    let other = r#"<img src="app://ffffffffffffffffffff/a.png">"#;
    assert_eq!(html(other, Some(ID)).0, parse(other));
    let prose = format!("<p>app://{ID}/</p>");
    assert_eq!(html(&prose, Some(ID)).0, parse(&prose));
}

#[test]
fn footnote_id_hides_only_the_random_number() {
    let page = |a: &str, b: &str, n: &str, m: &str| {
        format!(
            "<sup data-footnote-id=\"fnref-{n}-{a}\" id=\"fnref-{n}-{a}\"><a href=\"#fn-{n}-{a}\">1</a></sup>\
             <li data-footnote-id=\"fn-{m}-{b}\" id=\"fn-{m}-{b}\">x</li>"
        )
    };
    let (one, two) = ("f888ef9fbdbdbceb", "0123456789abcdef");
    check(
        &rules::FOOTNOTE_ID,
        5,
        &page(one, one, "1", "1"),
        &page(two, two, "1", "1"),
        &[
            &page(two, one, "1", "1"), // the reference leads nowhere
            &page(two, two, "2", "2"),
            &page(two, two, "1", "2"),
            &page("x", "x", "1", "1"),
        ],
    );
    let undeclared = format!("<a href=\"#fn-1-{one}\">1</a> {one}");
    assert_eq!(html(&undeclared, None).0, parse(&undeclared));
}

#[test]
fn math_source_hides_only_the_drawing() {
    let drawn = |tag: &str, class: &str, source: &str| {
        format!(
            "<{tag} class=\"math {class} is-loaded\"><mjx-container class=\"MathJax\"><mjx-math data-latex=\"{source}\">\
             <mjx-mi data-latex=\"a\"><mjx-c>𝑎</mjx-c></mjx-mi></mjx-math></mjx-container></{tag}>"
        )
    };
    let plain = |tag: &str, class: &str, source: &str| {
        format!("<{tag} class=\"math {class} is-loaded\">{source}</{tag}>")
    };
    check(
        &rules::MATH,
        1,
        &drawn("span", "math-inline", "a &lt; b "),
        &plain("span", "math-inline", "a &lt; b "),
        &[
            &plain("span", "math-inline", "a &lt; b"),
            &plain("span", "math-inline", "a &lt; c "),
            &plain("span", "math-block", "a &lt; b "),
            &plain("div", "math-inline", "a &lt; b "),
            &drawn("span", "math-inline", "a &gt; b "),
            "a &lt; b ",
        ],
    );
    // An empty formula is an empty container.
    assert_eq!(
        html(&drawn("div", "math-block", ""), None).0,
        parse(&plain("div", "math-block", ""))
    );
    // Without the source nothing is taken away.
    let unknown =
        r#"<span class="math"><mjx-container><mjx-math>a</mjx-math></mjx-container></span>"#;
    assert_eq!(html(unknown, None).0, parse(unknown));
}

#[test]
fn math_source_wants_nothing_beside_the_drawing() {
    let math = r#"<mjx-math data-latex="a"><mjx-mi>a</mjx-mi></mjx-math>"#;
    for inside in [
        format!("<mjx-container>{math}</mjx-container> b"),
        format!("<mjx-container>{math}</mjx-container><b>b</b>"),
        format!("<mjx-container>{math}b</mjx-container>"),
        format!("<mjx-container>{math}{math}</mjx-container>"),
        format!("b<mjx-container>{math}</mjx-container>"),
    ] {
        let page = format!(r#"<span class="math">{inside}</span>"#);
        assert_eq!(html(&page, None).0, parse(&page), "{inside}");
    }
}

fn diagrams(page: &str, sources: &[&str]) -> Result<Tree, String> {
    let sources: Vec<_> = sources.iter().map(|source| Some(*source)).collect();
    recorded_diagrams(page, &sources)
}

/// `None` is an element that the note contains as HTML.
fn recorded_diagrams(page: &str, sources: &[Option<&str>]) -> Result<Tree, String> {
    let sources: Vec<_> = sources
        .iter()
        .map(|source| source.map(String::from))
        .collect();
    let recorded = Recorded {
        is_obsidian: true,
        vault_id: None,
        mermaid: Some(&sources),
    };
    normalize_html(parse(page), recorded, &mut Counts::default())
}

#[test]
fn mermaid_source_hides_only_the_drawing() {
    let drawn = r#"<div class="mermaid node-insert-event"><svg><g>A</g></svg></div>"#;
    let plain = |source: &str| format!(r#"<div class="mermaid node-insert-event">{source}</div>"#);
    let page = format!("{drawn}<p>x</p><ul><li>{drawn}</li></ul>");
    let expected = diagrams(&page, &["A--&gt;B\n".replace("&gt;", ">").as_str(), "C"]).unwrap();
    let candidate = |a: &str, b: &str| {
        html(
            &format!("{}<p>x</p><ul><li>{}</li></ul>", plain(a), plain(b)),
            None,
        )
        .0
    };
    assert_eq!(expected, candidate("A--&gt;B\n", "C"));
    for (a, b) in [
        ("A--&gt;B", "C"),
        ("C", "A--&gt;B\n"),
        ("A--&gt;B\n", ""),
        ("A--&gt;B\n", "<b>C</b>"),
    ] {
        assert_ne!(expected, candidate(a, b), "hidden: {a:?}, {b:?}");
    }
    let as_code = "<pre><code>C</code></pre>";
    assert_ne!(diagrams(drawn, &["C"]).unwrap(), parse(as_code));
    assert_ne!(
        diagrams(drawn, &["C"]).unwrap(),
        parse("<div class=\"mermaid\">C</div>")
    );
    assert_eq!(diagrams(drawn, &[""]).unwrap(), parse(&plain("")));

    // A candidate has no record, so what it writes is compared as it is.
    assert_eq!(html(drawn, None).0, parse(drawn));

    let mut counts = Counts::default();
    let sources = [Some("C".to_string())];
    let recorded = Recorded {
        is_obsidian: true,
        vault_id: None,
        mermaid: Some(&sources),
    };
    normalize_html(parse(drawn), recorded, &mut counts).unwrap();
    assert_eq!(counts.get(&rules::MERMAID), 1);
}

#[test]
fn mermaid_source_leaves_alone_what_the_note_has_as_html() {
    let written = r#"<div class="mermaid">A <b>b</b><svg><g>c</g></svg></div>"#;
    let drawn = r#"<div class="mermaid"><svg></svg></div>"#;
    // Between two diagrams, and around one: each keeps its own source.
    let page = format!(r#"{drawn}{written}<div class="mermaid">d{drawn}</div>{drawn}"#);
    let sources = [Some("1"), None, None, Some("2"), Some("3")];
    let plain = |source: &str| format!(r#"<div class="mermaid">{source}</div>"#);
    let expected = format!(
        r#"{}{written}<div class="mermaid">d{}</div>{}"#,
        plain("1"),
        plain("2"),
        plain("3")
    );
    let obsidian = recorded_diagrams(&page, &sources).unwrap();
    assert_eq!(obsidian, html(&expected, None).0);

    // Nothing that a candidate writes instead is taken for it.
    let obsidian = recorded_diagrams(written, &[None]).unwrap();
    assert_eq!(obsidian, html(written, None).0);
    for other in [
        plain(""),
        plain("A b"),
        plain("A <b>b</b>"),
        plain("A <b>b</b><svg></svg>"),
        "<div>A <b>b</b><svg><g>c</g></svg></div>".into(),
        String::new(),
    ] {
        assert_ne!(obsidian, html(&other, None).0, "hidden: {other}");
    }

    // Only a recorded source counts as a use of the rule.
    let mut counts = Counts::default();
    let recorded = Recorded {
        is_obsidian: true,
        vault_id: None,
        mermaid: Some(&[None]),
    };
    normalize_html(parse(written), recorded, &mut counts).unwrap();
    assert_eq!(counts.get(&rules::MERMAID), 0);

    for wrong in [&[][..], &[None, None]] {
        recorded_diagrams(written, wrong).unwrap_err();
    }
}

#[test]
fn mermaid_source_hides_only_the_style_of_a_drawing() {
    let with = |style: &str, inside: &str| {
        format!("<div class=\"mermaid node-insert-event\" {style}>{inside}</div>")
    };
    let of_drawing = r#"style="position: relative;""#;
    let plain = parse(&with("", "C"));
    let drawn = |style: &str| diagrams(&with(style, "<svg></svg>"), &["C"]).unwrap();
    assert_eq!(drawn(of_drawing), plain);
    assert_eq!(drawn(""), plain);

    // Only exactly this one goes.
    for kept in [
        r#"style="position: relative""#,
        r#"style="position: absolute;""#,
        r#"style="position: relative; color: red;""#,
        r#"style="""#,
        r#"title="position: relative;""#,
    ] {
        assert_eq!(drawn(kept), parse(&with(kept, "C")), "{kept}");
        assert_ne!(drawn(kept), plain, "hidden: {kept}");
    }
    let more = format!("{of_drawing} id=\"a\"");
    assert_eq!(drawn(&more), parse(&with("id=\"a\"", "C")));

    // It stays on what the note has as HTML, on what is around a drawing, and with a candidate.
    let written = with(of_drawing, "C");
    let obsidian = recorded_diagrams(&written, &[None]).unwrap();
    assert_eq!(obsidian, parse(&written));
    assert_eq!(html(&written, None).0, parse(&written));
    let around = |inside: &str| format!("<div {of_drawing}>{inside}<p {of_drawing}>x</p></div>");
    let page = around(&with(of_drawing, "<svg></svg>"));
    assert_eq!(
        diagrams(&page, &["C"]).unwrap(),
        parse(&around(&with("", "C")))
    );
    assert_ne!(diagrams(&page, &["C"]).unwrap(), parse(&with("", "C")));
}

#[test]
fn a_diagram_without_its_source_is_an_error() {
    let drawn = r#"<div class="mermaid node-insert-event"><svg></svg></div>"#;
    for (page, sources) in [
        (drawn.to_string(), &[][..]),
        (drawn.repeat(2), &["A"]),
        (drawn.to_string(), &["A", "B"]),
        ("<p>x</p>".into(), &["A"]),
    ] {
        let error = diagrams(&page, sources).unwrap_err();
        assert!(error.contains("diagram"), "{error}");
    }
}

#[test]
fn code_highlighting_hides_only_the_token_spans() {
    let code = |class: &str, inside: &str| {
        format!("<pre><code class=\"{class} is-loaded\">{inside}</code><button>Copy</button></pre>")
    };
    check(
        &rules::HIGHLIGHTING,
        3,
        &code(
            "language-js",
            r#"<span class="token a"><span class="token">let</span></span> x <span class="token b">=</span> 1"#,
        ),
        &code("language-js", "let x = 1"),
        &[
            &code("language-js", "let x  = 1"),
            &code("language-ts", "let x = 1"),
            &code("language-js", "let <b>x</b> = 1"),
            &code("language-js", "let <span>x</span> = 1"),
            &code(
                "language-js",
                r#"let <span class="token" id="i">x</span> = 1"#,
            ),
            "<pre><code class=\"language-js is-loaded\">let x = 1</code></pre>",
        ],
    );
    for kept in [
        r#"<p><span class="token">x</span></p>"#,
        r#"<pre><code><span class="token">x</span></code></pre>"#,
    ] {
        assert_eq!(html(kept, None).0, parse(kept));
    }
}

#[test]
fn code_highlighting_hides_the_title_of_an_entity() {
    let code = |inside: &str| format!("<pre><code class=\"language-md\">{inside}</code></pre>");
    // What stands for nothing has its own text.
    for (title, text) in [
        ("&amp;", "&amp;amp;"),
        ("&lt;", "&amp;lt;"),
        ("&amp;", "&amp;#x26;"),
        ("1", "&amp;#49;"),
        ("&amp;a;", "&amp;a;"),
        // Mermaid's own.
        ("#a;", "#a;"),
        ("#35;", "#35;"),
    ] {
        let page = |title: &str| {
            code(&format!(
                r#"<span class="token entity" title="{title}">{text}</span>"#
            ))
        };
        assert_eq!(html(&page(title), Some(ID)).0, parse(&code(text)), "{text}");
        for other in ["", "&amp;amp;", "&gt;", "a"] {
            assert_eq!(
                html(&page(other), Some(ID)).0,
                parse(&page(other)),
                "{text}"
            );
        }
    }
    let entity = r#"<span class="token entity named-entity" title="&amp;a;">&amp;a;</span>"#;
    let inside = format!(r#"%{entity} <span class="token b">x{entity}</span>"#);
    check(
        &rules::HIGHLIGHTING,
        3,
        &code(&inside),
        &code("%&amp;a; x&amp;a;"),
        &[
            &code("% x&amp;a;"),
            &code("%&amp;b; x&amp;a;"),
            &code("%&amp;amp;a; x&amp;a;"),
            // We must not write it.
            &code(&inside),
            &code(&format!("%{entity} x&amp;a;")),
        ],
    );
    let kept = |page: &str| assert_eq!(html(page, Some(ID)).0, parse(page), "{page}");
    kept(&format!("<p>{entity}</p>"));
    kept(&format!("<pre><code>{entity}</code></pre>"));
    kept(&format!("<pre class=\"language-md\">{entity}</pre>"));
    for (from, to) in [
        (" entity", ""),
        ("token ", ""),
        ("token entity", "entity token"),
        ("title=\"&amp;a;\"", "title=\"a\""),
        ("title=\"&amp;a;\"", "title=\"\""),
        ("title=", "id="),
        ("title=", "id=\"i\" title="),
        ("&amp;a;<", "&amp;a;x<"),
        (">&amp;a;<", "><b>&amp;a;</b><"),
        (">&amp;a;<", ">&amp;a;<b></b><"),
        ("&amp;a;<", "<"),
        ("span", "b"),
    ] {
        let other = entity.replace(from, to);
        assert_ne!(other, entity);
        kept(&code(&other));
    }
}

fn field(file: &[u8], value: &str) -> (Json, Counts) {
    let mut counts = Counts::default();
    let value = normalize_field(
        json::parse(value).unwrap(),
        &Offsets::new(file),
        &mut counts,
    );
    (value, counts)
}

fn position(start: [usize; 3], end: [usize; 3]) -> String {
    let point = |[line, col, offset]: [usize; 3]| {
        format!(r#"{{"line": {line}, "col": {col}, "offset": {offset}}}"#)
    };
    format!(
        r#"[{{"position": {{"end": {}, "start": {}}}}}]"#,
        point(end),
        point(start)
    )
}

#[test]
fn utf16_offsets_become_byte_offsets() {
    // é is 1 unit and 2 bytes, 😀 is 2 units and 4 bytes.
    let file = "é😀\r\n[[a]]".as_bytes();
    let (value, counts) = field(file, &position([1, 0, 5], [1, 5, 10]));
    assert_eq!(value.to_string(), "[{position: {start: 8, end: 13}}]");
    assert_eq!(counts.get(&rules::OFFSETS), 2);

    // Every other offset gives something else, so none is hidden.
    let all: Vec<_> = (0..=10).map(|unit| Offsets::new(file).byte(unit)).collect();
    assert_eq!(
        all,
        [
            Some(0),
            Some(2),
            None,
            Some(6),
            Some(7),
            Some(8),
            Some(9),
            Some(10),
            Some(11),
            Some(12),
            Some(13)
        ]
    );
}

#[test]
fn utf16_offsets_start_after_a_byte_order_mark_and_survive_broken_utf8() {
    let marked = Offsets::new("\u{feff}ab".as_bytes());
    assert_eq!(
        (marked.byte(0), marked.byte(2), marked.byte(3)),
        (Some(3), Some(5), None)
    );
    // Obsidian shows one U+FFFD for each of the two bytes.
    let broken = Offsets::new(b"\xff\xfeab");
    assert_eq!(
        (broken.byte(1), broken.byte(2), broken.byte(4)),
        (Some(1), Some(2), Some(4))
    );
}

/// `points` are all that Obsidian 1.16.2 has in the cache of the note, as line, column and
/// offset, in order.
fn check_lines(note: &str, points: &[[usize; 3]]) {
    let offsets = Offsets::new(note.as_bytes());
    for &[line, col, offset] in points {
        let point = [line, col, offset];
        let (value, counts) = field(note.as_bytes(), &position(point, point));
        let byte = offsets.byte(offset).unwrap();
        assert_eq!(
            value.to_string(),
            format!("[{{position: {{start: {byte}, end: {byte}}}}}]"),
            "{note:?} {point:?}"
        );
        assert_eq!(counts.get(&rules::LINE_AND_COLUMN), 2);
        for wrong in [[line + 1, col, offset], [line, col + 1, offset]] {
            let (value, _) = field(note.as_bytes(), &position(wrong, wrong));
            assert_eq!(value, json::parse(&position(wrong, wrong)).unwrap());
        }
    }
}

#[test]
fn a_line_ends_at_lf_cr_lf_or_a_lone_cr() {
    // From handwritten/line-endings: malformed-mixed, malformed-lf-cr, malformed-crcrlf and
    // unicode-line-separator.
    check_lines(
        "a\nb\r\nc\rd\r\n\n\re\n",
        &[[0, 0, 0], [3, 1, 8], [6, 0, 12], [6, 1, 13]],
    );
    check_lines(
        "a\n\rb\n\rc\n",
        &[
            [0, 0, 0],
            [0, 1, 1],
            [2, 0, 3],
            [2, 1, 4],
            [4, 0, 6],
            [4, 1, 7],
        ],
    );
    check_lines(
        "a\r\r\nb\r\r\n",
        &[[0, 0, 0], [0, 1, 1], [2, 0, 4], [2, 1, 5]],
    );
    check_lines(
        "a\u{2028}b\u{2029}c\n\nd\n",
        &[[0, 0, 0], [0, 5, 5], [2, 0, 7], [2, 1, 8]],
    );
    // The rest is from notes that are not in the corpus.
    check_lines(
        "[[a]]\r[[b]]\r\n[[c]]\n\r[[d]]\r\r\n[[e]]\n[[f]]\r",
        &[
            [0, 0, 0],
            [0, 5, 5],
            [1, 0, 6],
            [1, 5, 11],
            [2, 0, 13],
            [2, 5, 18],
            [4, 0, 20],
            [4, 5, 25],
            [6, 0, 28],
            [6, 5, 33],
            [7, 0, 34],
            [7, 5, 39],
        ],
    );
}

#[test]
fn a_line_end_at_the_end_of_the_note_starts_a_line() {
    // A code block that is not closed goes on to there.
    check_lines("```\nx\n", &[[0, 0, 0], [2, 0, 6]]);
    check_lines("```\r\nx\r\n", &[[0, 0, 0], [2, 0, 8]]);
    check_lines("```\rx\r", &[[0, 0, 0], [2, 0, 6]]);
    check_lines("```\nx\r\r\n", &[[0, 0, 0], [3, 0, 8]]);
    check_lines("```\nx\n\r", &[[0, 0, 0], [3, 0, 7]]);
}

#[test]
fn lines_are_counted_beside_wide_characters_and_a_byte_order_mark() {
    check_lines(
        "😀\r😀 [[x]]\r\r# 😀 é\r\n\r\n#t 😀\r",
        &[
            [0, 0, 0],
            [1, 3, 6],
            [1, 8, 11],
            [3, 0, 13],
            [3, 6, 19],
            [5, 0, 23],
            [5, 2, 25],
            [5, 5, 28],
        ],
    );
    check_lines(
        "\u{feff}a\r[[x]]\r\r# b 😀\r",
        &[[0, 0, 0], [1, 0, 2], [1, 5, 7], [3, 0, 9], [3, 6, 15]],
    );
    check_lines(
        "\u{feff}a\r\n\r\r\n# b\n\r[[y]]",
        &[
            [0, 0, 0],
            [0, 1, 1],
            [3, 0, 6],
            [3, 3, 9],
            [5, 0, 11],
            [5, 5, 16],
        ],
    );
}

#[test]
fn offsets_that_make_no_sense_are_left_alone() {
    for bad in [
        position([0, 1, 1], [0, 2, 2]),
        position([0, 0, 0], [0, 9, 9]),
    ] {
        let (value, counts) = field("😀".as_bytes(), &bad);
        assert_eq!(value, json::parse(&bad).unwrap());
        assert_eq!(counts, Counts::default());
    }
}

#[test]
fn line_and_column_go_only_if_they_repeat_the_offset() {
    let file = b"ab\ncd";
    let (value, counts) = field(file, &position([0, 1, 1], [1, 2, 5]));
    assert_eq!(value.to_string(), "[{position: {start: 1, end: 5}}]");
    assert_eq!(counts.get(&rules::LINE_AND_COLUMN), 2);
    for wrong in [
        position([1, 1, 1], [1, 2, 5]),
        position([0, 1, 1], [1, 1, 5]),
    ] {
        let (value, counts) = field(file, &wrong);
        assert_eq!(value, json::parse(&wrong).unwrap());
        assert_eq!(counts.get(&rules::LINE_AND_COLUMN), 0);
    }
}

#[test]
fn key_order_hides_no_key_value_or_list_order() {
    let json = |text: &str| json::parse(text).unwrap();
    let expected = json(r#"{"a": [1, 2], "b": {"c": 1, "d": 2}}"#);
    assert!(same(
        &expected,
        &json(r#"{"b": {"d": 2, "c": 1}, "a": [1, 2]}"#)
    ));
    for other in [
        r#"{"a": [2, 1], "b": {"c": 1, "d": 2}}"#,
        r#"{"a": [1, 2], "b": {"c": 2, "d": 1}}"#,
        r#"{"a": [1, 2]}"#,
        r#"{"a": [1, 2], "b": {"c": 1, "d": 2}, "e": null}"#,
        r#"{"a": [1, 2], "b": {"c": 1, "d": "2"}}"#,
    ] {
        assert!(!same(&expected, &json(other)), "hidden: {other}");
    }
}

#[test]
fn key_order_is_counted_once_for_each_object() {
    let count = |a: &str, b: &str| reordered(&json::parse(a).unwrap(), &json::parse(b).unwrap());
    let sorted = r#"{"a": [{"c": 1, "d": 2}], "b": 1}"#;
    assert_eq!(count(sorted, sorted), 0);
    assert_eq!(count(sorted, r#"{"b": 1, "a": [{"d": 2, "c": 3}]}"#), 2);
    assert_eq!(count(sorted, r#"{"x": 0, "a": [], "b": 1}"#), 0);
}

#[test]
fn key_order_of_frontmatter_is_a_field_of_its_own() {
    let order = |text: &str| keys_in_order(&json::parse(text).unwrap());
    assert_ne!(order(r#"{"a": 1, "b": 2}"#), order(r#"{"b": 2, "a": 1}"#));
    assert_ne!(
        order(r#"{"x": {"a": 1, "b": 2}}"#),
        order(r#"{"x": {"b": 2, "a": 1}}"#)
    );
    assert_eq!(order(r#"{"a": 1, "b": 2}"#), order(r#"{"a": 5, "b": [6]}"#));
}

#[test]
fn every_rule_is_explained_and_has_its_own_name() {
    let mut names: Vec<_> = rules::ALL.iter().map(|rule| rule.id).collect();
    names.dedup();
    assert_eq!(names.len(), 11);
    let readme = include_str!("../README.md");
    for rule in rules::ALL {
        assert!(!rule.why.is_empty() && !rule.blind_to.is_empty());
        assert!(
            readme.contains(&format!("`{}`", rule.id)),
            "{} is not in README.md",
            rule.id
        );
    }
}
