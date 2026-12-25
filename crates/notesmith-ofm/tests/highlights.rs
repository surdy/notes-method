//! Highlights, on the page and in the metadata. Names in comments are cases of the parity corpus. The others are
//! captured too, but not in the corpus yet, unless it says that they are a guess.

use notesmith_ofm::html::{Options, write};
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{NoFiles, parse};

/// `{` and `}` stand for the start and the end of a highlight.
#[track_caller]
fn check_page(source: &str, expected: &str) {
    let page = write(
        &parse(source).unwrap(),
        "a.md",
        &Options::default(),
        &NoFiles,
    );
    let page = page.unwrap();
    let page = page.replace("<mark data-highlight=\"\">", "{");
    let page = page.replace("</mark>", "}").replace(" dir=\"auto\"", "");
    assert_eq!(page, expected, "{source:?}");
}

/// The same for one paragraph.
#[track_caller]
fn check(source: &str, expected: &str) {
    check_page(source, &format!("<p>{expected}</p>"));
}

#[test]
fn marks_of_highlights() {
    check("a ==b== c\n", "a {b} c");
    check("==a== ==b\n", "{a} ==b");
    check("==a==b==c==\n", "{a}b{c}");
    check("b==a==c\n", "b{a}c");
    check("a = == b==\n", "a = == b==");
    check("==\n", "==");
    check("=a= b=\n", "=a= b=");
    // The last three of more than two start one, and the first two of them end it.
    check("===a===\n", "{=a}=");
    check("====a====\n", "={=a}==");
    check("=====a=====\n", "=={=a}===");
    check("====a==\n", "={=a}");
    check("==== b ==a==\n", "={= b ==a}");
    check("=== a==\n", "{= a}");
    check("==a===b==\n", "{a}=b==");
    check("==a ===b==\n", "{a =}b==");
    check("a ====== b\n", "a ====== b");
}

#[test]
fn white_space_beside_marks_of_highlights() {
    for space in [" ", "\t", "\u{2003}", "\u{feff}"] {
        for source in [format!("=={space}a=="), format!("==a{space}== b")] {
            check(&source, &source);
        }
    }
    check("==\u{a0}a==\n", "==&nbsp;a==");
    check("==\na==\n", "==<br>\na==");
    check("==a\n== b\n", "==a<br>\n== b");
    check("==a ==  b==\n", "{a ==  b}");
    check("== a==b==\n", "== a{b}");
    // These are none.
    check("==\u{200b}a\u{85}==\n", "{\u{200b}a\u{85}}");
    check("==&nbsp;a&nbsp;==\n", "{&nbsp;a&nbsp;}");
}

#[test]
fn highlights_end_with_the_block() {
    check("==a  \nb== c\n", "{a<br>\nb} c");
    check("==a\nb\nc== d\n", "{a<br>\nb<br>\nc} d");
    check_page("==a\n\nb==\n", "<p>==a</p>\n<p>b==</p>");
    check_page(
        "# ==a\nb==\n",
        "<h1 data-heading=\"==a\">==a</h1>\n<p>b==</p>",
    );
    check_page(
        "> ==a\nb== c\n",
        "<blockquote>\n<p>{a<br>\nb} c</p>\n</blockquote>",
    );
    check_page("- ==a\n- b==\n", "<ul>\n<li>==a</li>\n<li>b==</li>\n</ul>");
    check_page(
        "a ==b\n===\n\nc== d\n",
        "<h1 data-heading=\"a ==b\">a ==b</h1>\n<p>c== d</p>",
    );
    // A cell is one of its own.
    let page = |source| {
        let page = write(
            &parse(source).unwrap(),
            "a.md",
            &Options::default(),
            &NoFiles,
        );
        page.unwrap()
    };
    assert!(!page("| ==a | b== |\n| - | - |\n").contains("<mark"));
    let mark = "<mark data-highlight=\"\">a|b</mark>";
    assert!(page("| ==a\\|b== | c |\n| - | - |\n").contains(mark));
}

#[test]
fn escapes_and_highlights() {
    check("\\===a==\n", "={a}");
    check("\\====a==\n", "={=a}");
    check("=\\=a==\n", "==a==");
    check("==\\=a==\n", "{=a}");
    check("==a=\\= b==\n", "{a== b}");
    check("==a\\== b==\n", "{a\\} b==");
    check("==\\== b==\n", "{\\} b==");
    check("\\\\==a==\n", "\\{a}");
    check("&#61;=a==\n", "==a==");
    check("==a&#61;= b==\n", "{a== b}");
}

#[test]
fn what_starts_first_counts() {
    // The end of a highlight is looked for in all that is in it.
    check("==a `b`== c==\n", "{a <code>b</code>} c==");
    check("==a `b==` c==\n", "{a `b}` c==");
    check("==a [b== c](d) e==\n", "{a [b} c](d) e==");
    check("==a [[b==c]] d==\n", "{a [[b}c]] d==");
    check("==a $b== c$ d==\n", "{a $b} c$ d==");
    check("==a %%b== c%% d==\n", "{a %%b} c%% d==");
    check("==*a==*\n", "{*a}*");
    check("==a ~~b== c~~\n", "{a ~~b} c~~");
    check("==a *b ==c== d* e==\n", "{a *b ==c} d* e==");
    // And no other looks over a highlight.
    check("`a ==b` c==\n", "<code>a ==b</code> c==");
    check("%%a ==b%% c==\n", " c==");
    check("*==a*==\n", "<em>==a</em>==");
    check("**==a** b==\n", "<strong>==a</strong> b==");
    check("a*==b==*c\n", "a<em>{b}</em>c");
    check("*a ==b* c==\n", "<em>a ==b</em> c==");
}

#[test]
fn addresses_and_tags_in_highlights() {
    let link = |it: &str| format!("<a href=\"{it}\" class=\"external-link\"");
    let page = |source| {
        let page = write(
            &parse(source).unwrap(),
            "a.md",
            &Options::default(),
            &NoFiles,
        );
        page.unwrap()
    };
    assert!(page("==a https://b.c/d==\n").contains(&link("https://b.c/d")));
    assert!(page("==https://b.c/d==e\n").contains(&link("https://b.c/d")));
    assert!(page("==a http://b.c/?d==e f==\n").contains(&link("http://b.c/?d")));
    assert!(page("https://b.c/?a==b== c\n").contains(&link("https://b.c/?a==b==")));
    let tags = |source: &str| {
        let note = parse(source).unwrap();
        let tags = extract(&note, "a.md", &NoFiles).unwrap().tags;
        let tags = tags.iter().map(|it| it.tag.to_string());
        tags.collect::<Vec<_>>().join(" ")
    };
    assert_eq!(tags("==a #b==\n"), "#b");
    assert_eq!(tags("==a #b==c\n"), "#b");
    assert_eq!(tags("==#a==\n"), "#a");
    assert_eq!(tags("#a==b== c\n"), "#a");
}

#[test]
fn highlights_in_the_metadata() {
    let note = parse("# a ==b== c\n\n[==d==](e)\n\n==f== ^g\n").unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    assert_eq!(metadata.headings[0].heading, "a ==b== c");
    assert_eq!(metadata.links[0].shown, "d");
    assert_eq!(metadata.block_ids[0].id, "g");
}

/// A link around another one ends where that starts, and as for `<del>`, no browser starts the mark again. A guess.
#[test]
fn a_link_that_ends_in_a_highlight() {
    let page = |source| {
        let page = write(
            &parse(source).unwrap(),
            "a.md",
            &Options::default(),
            &NoFiles,
        );
        page.unwrap()
    };
    for (mark, source) in [
        ("mark", "[a ==b #c d== e](f)\n"),
        ("del", "[a ~~b #c d~~ e](f)\n"),
    ] {
        let page = page(source);
        assert_eq!(page.matches(&format!("<{mark}")).count(), 1, "{page}");
        assert_eq!(page.matches(&format!("</{mark}>")).count(), 1, "{page}");
    }
}
