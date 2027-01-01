//! Callouts: which quotes are some, on the page and in the metadata. Names in comments are cases of the parity corpus. What
//! has none was captured too, but is not in the corpus yet, unless it says that it is a guess.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::{Metadata, extract};
use notesmith_ofm::{DEEPEST_BLOCK, Fold, Kind, NoFiles, parse};

fn whole_page(source: &str, strict_line_breaks: bool) -> String {
    let note = parse(source).unwrap();
    let options = Options {
        strict_line_breaks,
        ..Options::default()
    };
    write(&note, "a.md", &options, &NoFiles).unwrap()
}

/// The name of an icon is in braces for all of it, and `dir="auto"` is `D`. `<C …>` is a callout, `<T>` its title, `<I>` the
/// text in that, `<F>` the arrow, and `<B>` what is below. All quotes are single ones.
fn page(source: &str) -> String {
    let mut page = whole_page(source, false);
    while let Some(start) = page.find("<svg ") {
        let end = start + page[start..].find("</svg>").unwrap() + "</svg>".len();
        let icon = page[start..end].split_once("svg-icon lucide-").unwrap().1;
        let icon = format!("{{{}}}", icon.split_once('"').unwrap().0);
        page.replace_range(start..end, &icon);
    }
    for (from, to) in [
        ("<div class=\"callout-title\"", "<T"),
        ("<div class=\"callout-title-inner\"", "<I"),
        ("<div class=\"callout-content\"", "<B"),
        ("<div class=\"callout-fold\"", "<F"),
        ("<div class=\"callout-fold is-collapsed\"", "<F-"),
        ("<div class=\"callout is-collapsible is-collapsed\"", "<C|-"),
        ("<div class=\"callout is-collapsible\"", "<C|"),
        ("<div class=\"callout\"", "<C"),
        (" data-callout-fold=\"\"", ""),
        (" data-callout-metadata=\"\"", ""),
        (" data-callout-", " "),
        (" data-callout=", " "),
        ("<div class=\"callout-icon\">{pencil}</div>", ""),
        (" dir=\"auto\"", " D"),
        ("\"", "'"),
    ] {
        page = page.replace(from, to);
    }
    page
}

#[track_caller]
fn check(source: &str, expected: &str) {
    assert_eq!(page(source), expected, "{source:?}");
}

fn with_metadata<T>(source: &str, look: impl FnOnce(&Metadata) -> T) -> T {
    look(&extract(&parse(source).unwrap(), "a.md", &NoFiles).unwrap())
}

fn is_callout(source: &str) -> bool {
    let note = parse(source).unwrap();
    let is_one = note
        .walk()
        .any(|id| matches!(note.kind(id), Kind::Callout(_)));
    // What is none has lost nothing.
    assert_eq!(whole_page(source, false).contains("callout"), is_one);
    is_one
}

#[test]
fn all_of_the_page() {
    // callouts/minimal-title, with other words
    let expected = concat!(
        r#"<div class="callout" data-callout="note" data-callout-fold="" data-callout-metadata="" dir="auto">"#,
        r#"<div class="callout-title"><div class="callout-icon"><svg xmlns="http://www.w3.org/2000/svg" width="24" "#,
        r#"height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" "#,
        r#"stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-pencil">"#,
        r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 "#,
        r#".623.622l4.353-1.32a2 2 0 0 0 .83-.497z"></path><path d="m15 5 4 4"></path></svg></div>"#,
        r#"<div class="callout-title-inner">a</div></div><div class="callout-content">"#,
        "\n<p dir=\"auto\">b</p>\n</div></div>",
    );
    assert_eq!(whole_page("> [!note] a\n> b\n", false), expected);
}

#[test]
fn with_and_without_a_title() {
    check(
        "> [!note] a\n> b\n",
        "<C 'note' D><T><I>a</div></div><B>\n<p D>b</p>\n</div></div>",
    );
    // callouts/minimal-title-only
    check("> [!note] a\n", "<C 'note' D><T><I>a</div></div></div>");
    // callouts/boundary-no-title-or-text: then the direction is elsewhere.
    check("> [!note]\n", "<C 'note'><T D><I>Note</div></div></div>");
    check(
        "> [!note]\n> b\n",
        "<C 'note'><T D><I>Note</div></div><B>\n<p D>b</p>\n</div></div>",
    );
    // One space is no title.
    check("> [!note] \n", "<C 'note'><T D><I>Note</div></div></div>");
    // Nor are more.
    check("> [!note]   \n", "<C 'note'><T D><I>Note</div></div></div>");
    check(
        "> [!note] \t \n",
        "<C 'note'><T D><I>Note</div></div></div>",
    );
    // But U+00A0 is one, by a trial capture.
    check(
        "> [!note] \u{a0}\n",
        "<C 'note' D><T><I>&nbsp;</div></div></div>",
    );
    // Nothing below but empty lines.
    check("> [!note] a\n>\n", "<C 'note' D><T><I>a</div></div></div>");
    // callouts/boundary-box-empty-line-below-title
    check(
        "> [!note] a\n>\n> b\n",
        "<C 'note' D><T><I>a</div></div><B>\n<p D>b</p>\n</div></div>",
    );
}

#[test]
fn where_the_mark_is() {
    assert!(is_callout(">[!note] a\n>b\n"));
    assert!(is_callout("  > [!note]\ta\n"));
    check(
        "> [!note]\u{a0}a\n",
        "<C 'note' D><T><I>a</div></div></div>",
    );
    // By a trial capture. That all other white space is the same is a guess.
    assert!(is_callout("> [!note]\u{2003}a\n"));
    for source in [
        // callouts/malformed-outside-quote, boundary-spaces-before-bracket, boundary-not-on-first-line, malformed-no-bang,
        // malformed-no-type, malformed-space-in-marker, unicode-fullwidth-brackets
        "[!note] a\n",
        ">  [!note] a\n",
        "> a\n> [!note] b\n",
        "> [note] a\n",
        "> [!] a\n",
        "> [ !note] a\n",
        "> ［!note］ a\n",
        ">\n> [!note] a\n",
        "> \\[!note] a\n",
        "> [\\!note] a\n",
        "> [^!note] a\n",
        ">     [!note] a\n",
        "> \u{a0}[!note] a\n",
        "> %%a%%\n> [!note] b\n",
        "> # [!note] a\n",
        "> - [!note] a\n",
        "- [!note] a\n",
        "> a\n[!note] b\n",
        // Its end
        "> [!note a\n",
        "> [!a\n> b] c\n",
        "> [!a\\]b] c\n",
        // callouts/malformed-title-touching, malformed-fold-after-space has a title that starts with `-`
        "> [!note]a\n",
        "> [!note](a) b\n",
        "> [!note]-a\n",
        "> [!note]+- a\n",
        "> [!note]-- a\n",
        "> [!note]* a\n",
    ] {
        assert!(!is_callout(source), "{source:?}");
    }
    // It wins over a definition of the same name, but not if it is one.
    assert!(is_callout("> [!note] a\n\n[!note]: c\n"));
    assert!(!is_callout("> [!note]: c\n"));
}

#[test]
fn kinds() {
    let name = |kind: &str| {
        let page = whole_page(&format!("> [!{kind}] a\n"), false);
        let name = page.split_once("data-callout=\"").expect(kind).1;
        name.split_once('"').unwrap().0.to_string()
    };
    // callouts/boundary-uppercase, boundary-type-with-space, unicode-type
    assert_eq!(name("WARNING"), "warning");
    assert_eq!(name(" My Kind "), "my-kind");
    assert_eq!(name("Größe"), "größe");
    assert_eq!(name("🎉"), "🎉");
    // Nothing is read in it.
    assert_eq!(name("a[b"), "a[b");
    assert_eq!(name("*a*"), "*a*");
    assert_eq!(name("`a`"), "`a`");
    assert_eq!(name("a&amp;b"), "a&amp;amp;b");
    assert_eq!(name("a\"b<c>&d"), "a&quot;b&lt;c&gt;&amp;d");
    assert_eq!(name(" "), "");
    assert_eq!(name("a--b_c"), "a--b_c");
    assert_eq!(name("a  b"), "a-b");
    assert_eq!(name("a\tb\u{a0}c"), "a-b-c");
    assert_eq!(name("a\\*b"), "a\\*b");
    // As in JavaScript.
    assert_eq!(name("ΑΣ"), "ας");
    assert_eq!(name("ΣΑ İ"), "σα-i\u{307}");
    // By a trial capture.
    assert_eq!(name("a - b"), "a---b");
    // The title that is not there.
    let title = |kind: &str| {
        let page = whole_page(&format!("> [!{kind}]\n"), false);
        let title = page.split_once("callout-title-inner\">").expect(kind).1;
        title.split_once("</div>").unwrap().0.to_string()
    };
    // callouts/boundary-box-own-type-with-dash
    assert_eq!(title("my-type"), "My type");
    assert_eq!(title("other_type"), "Other_type");
    assert_eq!(title("a--b_c"), "A  b_c");
    assert_eq!(title("MyKind"), "Mykind");
    assert_eq!(title("🎉"), "🎉");
    assert_eq!(title("<b>"), "&lt;b&gt;");
    // Only the first unit of UTF-16 changes, which is half of a character here.
    assert_eq!(title("\u{10400}a"), "\u{10428}a");
    assert_eq!(title("ßa"), "SSa");
    assert_eq!(title("İa"), "I\u{307}a");
    assert_eq!(title("ΑΣ"), "Ας");
    // A guess.
    assert_eq!(title(" "), "");
}

#[test]
fn icons() {
    // callouts/boundary-type-…
    for (icon, kinds) in [
        ("pencil", "note teapot n notes a--b"),
        ("info", "info Info"),
        ("check-circle-2", "todo"),
        ("alert-triangle", "warning caution attention"),
        ("flame", "tip hint important"),
        ("quote", "quote cite"),
        ("clipboard-list", "abstract summary tldr"),
        ("check", "success check done"),
        ("help-circle", "question help faq"),
        ("x", "failure fail missing"),
        ("zap", "danger error"),
        ("bug", "bug"),
        ("list", "example"),
    ] {
        for kind in kinds.split(' ') {
            let page = whole_page(&format!("> [!{kind}] a\n"), false);
            let class = format!("class=\"svg-icon lucide-{icon}\">");
            assert!(page.contains(&class), "{kind}: {page}");
        }
    }
}

#[test]
fn metadata_of_a_kind() {
    // callouts/boundary-metadata
    check(
        "> [!note|a|b] c\n",
        "<C 'note' metadata='a|b' D><T><I>c</div></div></div>",
    );
    check(
        "> [!note | a  b ] c\n",
        "<C 'note' metadata='a  b' D><T><I>c</div></div></div>",
    );
    check(
        "> [!note|a]\n",
        "<C 'note' metadata='a'><T D><I>Note</div></div></div>",
    );
    check(
        "> [!|a] c\n",
        "<C '' metadata='a' D><T><I>c</div></div></div>",
    );
    check("> [!note|] a\n", "<C 'note' D><T><I>a</div></div></div>");
    // It keeps its case.
    check(
        "> [!note|A&\"] a\n",
        "<C 'note' metadata='A&amp;&quot;' D><T><I>a</div></div></div>",
    );
}

#[test]
fn folds() {
    let arrow = "{chevron-down}</div>";
    // callouts/boundary-open, boundary-folded
    check(
        "> [!note]+ a\n> b\n",
        &format!(
            "<C| 'note' fold='+' D><T><I>a</div><F>{arrow}</div><B>\n<p D>b</p>\n</div></div>"
        ),
    );
    let hidden = "<B style='display: none;'>\n<p D>b</p>\n</div></div>";
    check(
        "> [!note]- a\n> b\n",
        &format!("<C|- 'note' fold='-' D><T><I>a</div><F->{arrow}</div>{hidden}"),
    );
    check(
        "> [!note]-\n> b\n",
        &format!("<C|- 'note' fold='-'><T D><I>Note</div><F->{arrow}</div>{hidden}"),
    );
    check(
        "> [!note|c]- a\n> b\n",
        &format!("<C|- 'note' fold='-' metadata='c' D><T><I>a</div><F->{arrow}</div>{hidden}"),
    );
    // There is nothing to fold.
    check(
        "> [!note]-\n",
        "<C| 'note' fold='-'><T D><I>Note</div></div></div>",
    );
    check(
        "> [!note]+ a\n",
        "<C| 'note' fold='+' D><T><I>a</div></div></div>",
    );
    // But if it is only not on the page, there is.
    for hidden in ["[b]: c", "%%\n> b\n> %%", "^b"] {
        let empty = "<B style='display: none;'>\n</div></div>";
        check(
            &format!("> [!note]- a\n> {hidden}\n"),
            &format!("<C|- 'note' fold='-' D><T><I>a</div><F->{arrow}</div>{empty}"),
        );
    }
    // callouts/malformed-fold-after-space
    check(
        "> [!note] -\n",
        "<C 'note' D><T><I><ul>\n<li D></li>\n</ul></div></div></div>",
    );
}

#[test]
fn titles_are_a_note_of_their_own() {
    let title = |source: &str| {
        let page = page(source);
        let title = page.split_once("<I>").expect(source).1.to_string();
        title.split_once("</div></div>").unwrap().0.to_string()
    };
    // Only one space is not part of it.
    assert_eq!(title("> [!note]   a   \n> b\n"), "  a   ");
    assert_eq!(title("> [!note]\ta\n"), "a");
    // Nothing goes on in the next line.
    assert_eq!(title("> [!note] a\\\n> b\n"), "a\\");
    assert_eq!(title("> [!note] a  \n> b\n"), "a  ");
    assert_eq!(title("> [!note] *a\n> b* c\n"), "*a");
    assert_eq!(title("> [!note] $a\n> b$ c\n"), "$a");
    assert_eq!(title("> [!note] a %%b\n> c%% d\n"), "a %%b");
    assert_eq!(title("> [!note] a [b] c] d\n"), "a [b] c] d");
    // It has inlines, and any block.
    assert_eq!(
        title("> [!note] **a** `b`\n"),
        "<strong>a</strong> <code>b</code>"
    );
    assert_eq!(title("> [!note] %%a%%\n"), "");
    assert_eq!(title("> [!note] a ^b\n"), "a ");
    assert_eq!(title("> [!note] # a\n"), "<h1 data-heading='a' D>a</h1>");
    assert!(title("> [!note] - [ ] a\n").starts_with("<ul class='contains-task-list'>\n<li "));
    assert_eq!(title("> [!note] [ ] a\n"), "[ ] a");
    assert_eq!(title("> [!note] ^b\n"), "");
    assert_eq!(title("> [!note] [a]: b\n"), "");
    // Without a line ending there is no maths.
    assert_eq!(title("> [!note] $$ a\n> b\n"), "$$ a");
    assert_eq!(title("> [!note] %% a\n> %%\n"), "");
    assert_eq!(title("> [!note] ***\n"), "<hr>");
    assert_eq!(
        title("> [!note] > a\n"),
        "<blockquote D>\n<p>a</p>\n</blockquote>"
    );
    assert_eq!(title("> [!note]    a\n"), "   a");
    assert!(title("> [!note]     a\n").starts_with("<pre><code>a\n</code>"));
    let nested = title("> [!note] > [!tip] a\n");
    assert!(nested.starts_with("<C 'tip' D><T>"), "{nested}");
}

#[test]
fn the_line_below_a_title_starts_a_block() {
    let content = |source: &str| {
        let page = page(source);
        page.split_once("<B>\n").expect(source).1.to_string()
    };
    assert_eq!(
        content("> [!note] a\n> ===\n> b\n"),
        "<p D>===<br>\nb</p>\n</div></div>"
    );
    assert!(content("> [!note] a\n> | b |\n> | - |\n").starts_with("<table>"));
    assert!(content("> [!note] a | b\n> - | -\n> c | d\n").starts_with("<ul>\n<li D>| -<br>\n"));
    // Below is a line that has no mark, as in any quote.
    assert_eq!(content("> [!note] a\nb\n"), "<p D>b</p>\n</div></div>");
    // callouts/boundary-box-two-without-blank-line
    assert_eq!(
        content("> [!note] a\n> [!tip] c\n"),
        "<p D>[!tip] c</p>\n</div></div>"
    );
    // callouts/boundary-box-heading-right-below, boundary-box-list-right-below
    assert!(
        page("> [!note] a\n> b\n# c\n").ends_with("</div></div>\n<h1 data-heading='c' D>c</h1>")
    );
    assert!(page("> [!note] a\n> b\n- c\n").ends_with("</div></div>\n<ul>\n<li D>c</li>\n</ul>"));
}

#[test]
fn callouts_in_other_blocks() {
    let callout = "<C 'note' D><T><I>a</div></div><B>\n<p D>b</p>\n</div></div>";
    check(
        "- > [!note] a\n  > b\n- c\n",
        &format!("<ul>\n<li D>\n{callout}\n</li>\n<li D>c</li>\n</ul>"),
    );
    // A title without anything below is no text that the item ends with.
    check(
        "- > [!note] a\n",
        "<ul>\n<li D>\n<C 'note' D><T><I>a</div></div></div>\n</li>\n</ul>",
    );
    check(
        "> c\n> > [!note] a\n> > b\n",
        &format!("<blockquote D>\n<p>c</p>\n{callout}\n</blockquote>"),
    );
    check(
        "> [!note] a\n> > b\n",
        "<C 'note' D><T><I>a</div></div><B>\n<blockquote D>\n<p>b</p>\n</blockquote>\n</div></div>",
    );
    // callouts/boundary-nested
    check(
        "> [!tip] c\n> > [!note] a\n> > b\n",
        &format!(
            "<C 'tip' D><T><div class='callout-icon'>{{flame}}</div><I>c</div></div><B>\n{callout}\n</div></div>"
        ),
    );
    // interactions/in-footnotes/callout--no-title-after-line: no line ending before it.
    let page = page("a[^1]\n\n[^1]: c\n    > [!note] a\n    > b\n");
    assert!(page.contains(&format!("<p>c</p>{callout}<a ")), "{page}");
}

#[test]
fn callouts_in_the_metadata() {
    let sections = |source: &str| {
        with_metadata(source, |it| {
            let sections = it.sections.iter().map(|it| {
                let (start, end) = (it.position.start, it.position.end);
                (
                    it.kind.name(),
                    [start.line, start.column, end.line, end.column],
                )
            });
            sections.collect::<Vec<_>>()
        })
    };
    assert_eq!(
        sections("> [!note] a\n> b\n\n> c\n"),
        [("callout", [0, 0, 1, 3]), ("blockquote", [3, 0, 3, 3])]
    );
    assert_eq!(sections("> [!note] a\nb\n"), [("callout", [0, 0, 1, 1])]);
    assert_eq!(sections("- > [!note] a\n"), [("list", [0, 0, 0, 13])]);
    // Its heading is none of the note, and what is in the title counts.
    let source = "> [!note] # [[a]] #b\n> - [ ] [[c]]\n> #d ^e\n\n> [!tip] - [x] f\n";
    with_metadata(source, |it| {
        assert!(it.headings.is_empty());
        let links: Vec<_> = it.links.iter().map(|it| &*it.link).collect();
        assert_eq!(links, ["a", "c"]);
        let column = it.links[0].position.start.column;
        assert_eq!(column, 12);
        let tags: Vec<_> = it.tags.iter().map(|it| it.tag).collect();
        assert_eq!(tags, ["#b", "#d"]);
        let items = it.list_items.iter().map(|it| {
            let (start, end) = (it.position.start, it.position.end);
            (start.line, start.column, end.column, it.parent, it.task)
        });
        let items: Vec<_> = items.collect();
        assert_eq!(items, [(1, 2, 7, -1, Some(' ')), (4, 9, 16, -4, Some('x'))]);
    });
    // interactions/in-callout-titles/block-id--with-digits-folded, callouts/boundary-block-id
    for source in [
        "> [!note] a ^b\n> c\n",
        "> [!note] a\n> c ^b\n",
        "> [!note] a\n\n^b\n",
    ] {
        with_metadata(source, |it| {
            let ids: Vec<_> = it.block_ids.iter().map(|it| it.id).collect();
            assert_eq!(ids, ["b"], "{source:?}");
            assert_eq!(it.block_ids[0].position.start.byte, 0);
        });
    }
}

#[test]
fn parts_have_their_places() {
    let source = "- > [! Tip | a ]+  b\n  >\n  > c\n";
    let note = parse(source).unwrap();
    let callout = note
        .walk()
        .find(|id| note.kind(*id) == Kind::Callout(Fold::Open));
    let parts = note.children(callout.unwrap());
    let parts: Vec<_> = parts.map(|id| (note.kind(id), note.source(id))).collect();
    assert_eq!(
        parts,
        [
            (Kind::CalloutKind, "Tip"),
            (Kind::CalloutMetadata, "a"),
            (Kind::CalloutTitle, " b"),
            (Kind::CalloutContent, "c"),
        ]
    );
}

#[test]
fn a_kind_of_white_space_has_a_place() {
    let note = parse("> [! | \u{a0}] a\n").unwrap();
    let callout = note.first_child(note.root()).unwrap();
    let spans: Vec<_> = note.children(callout).map(|id| note.span(id)).collect();
    assert_eq!(spans, [5..5, 9..9, 11..12]);
}

/// A callout needs room for its title, or that would be lost.
#[test]
fn nothing_is_lost_at_the_limit() {
    for depth in DEEPEST_BLOCK - 5..DEEPEST_BLOCK + 3 {
        let marks = ">".repeat(depth);
        let source = format!("{marks}[!a] bcd\n{marks}efg\n");
        let page = whole_page(&source, false);
        assert_eq!(page.contains("callout-title"), depth <= DEEPEST_BLOCK - 2);
        assert!(page.contains("bcd") && page.contains("efg"), "{depth}");
    }
}

/// What is too deep is a quote with text. No page is deeper than what a browser nests, which is 512 elements.
#[test]
fn callouts_have_a_limit() {
    let depth = |page: &str| {
        let (mut depth, mut most) = (0_usize, 0);
        for tag in page.split('<').skip(1) {
            match tag.as_bytes()[0] {
                b'/' => depth -= 1,
                _ if tag.starts_with("input ") || tag.starts_with("br>") => {}
                _ => depth += 1,
            }
            most = most.max(depth);
        }
        assert_eq!(depth, 0);
        most
    };
    let in_titles = "> [!a] ".repeat(500) + "b\n";
    let mut in_content = String::new();
    for level in 1..=500 {
        in_content += &format!("{}[!a] b\n", ">".repeat(level));
    }
    let in_both = "> [!a] - [ ] > ".repeat(200) + &"*".repeat(500) + "b\n";
    for source in [in_titles, in_content, in_both] {
        let page = whole_page(&source, false);
        let count = page.matches("callout-title-inner").count();
        assert!(count > DEEPEST_BLOCK / 8, "{count}");
        assert!(page.contains("[!a]"));
        let depth = depth(&page);
        assert!((DEEPEST_BLOCK..=510).contains(&depth), "{depth}");
        let note = parse(&source).unwrap();
        assert!(extract(&note, "a.md", &NoFiles).is_ok());
    }
}
