//! Notes, sections and blocks within a page. Names in comments are cases of `links` in the parity corpus. "Trial captures" are
//! outputs of Obsidian for texts that the corpus does not have.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::{Options, write_parts};
use notesmith_ofm::{Files, Refusal, Resolver, parse};
use std::borrow::Cow;
use std::cell::RefCell;

/// Notes with their texts, and files without.
struct Vault {
    files: Files,
    texts: Vec<(&'static str, String)>,
    /// What was asked for.
    asked: RefCell<Vec<String>>,
}

impl Vault {
    fn new(notes: &[(&'static str, &str)]) -> Self {
        Self {
            files: Files::new(notes.iter().map(|(path, _)| *path)),
            texts: notes
                .iter()
                .map(|(path, text)| (*path, text.to_string()))
                .collect(),
            asked: RefCell::default(),
        }
    }

    fn page_with(&self, source: &str, options: Options) -> Result<String, Refusal> {
        write(&parse(source).unwrap(), "a.md", &options, self)
    }

    fn page(&self, source: &str) -> String {
        self.page_with(source, Options::default()).unwrap()
    }
}

impl Resolver for Vault {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.files.file(note, link)
    }

    fn address(&self, file: &str) -> Option<String> {
        Some(format!("app:{file}"))
    }

    fn text(&self, file: &str, _: usize) -> Option<Cow<'_, str>> {
        self.asked.borrow_mut().push(file.into());
        let (_, text) = self.texts.iter().find(|(path, _)| *path == file)?;
        Some(Cow::Borrowed(text))
    }
}

const CLASSES: &str = "markdown-preview-view markdown-rendered show-indentation-guide";

/// The element of an embedded note, with a shorter form of what is always the same.
fn short(page: &str) -> String {
    page.replace(
        "class=\"internal-embed markdown-embed inline-embed is-loaded\"",
        "NOTE",
    )
    .replace("<div class=\"embed-title markdown-embed-title\">", "[")
    .replace("</div><div class=\"markdown-embed-content\">", "]")
    .replace(&format!("<div class=\"{CLASSES}"), "{")
    .replace("</div></div></span>", "}")
    .replace(" dir=\"auto\"", "")
}

/// What the page has for an embed of this part of `b.md`, without the elements around it.
fn part(text: &str, part: &str) -> String {
    let vault = Vault::new(&[("a.md", ""), ("b.md", text)]);
    let page = short(&vault.page(&format!("![[b{part}]]")));
    let (_, inside) = page.split_once("{\">").expect(&page);
    inside.strip_suffix("}</p>").expect(&page).to_string()
}

#[test]
fn whole_notes() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("x/Trunk.md", "A *trunk*.\n"),
        ("Blank.md", ""),
        ("Crew.md", "---\nb: c\n---\n# Crew\n"),
        ("Table.md", "|a|\n|-|\n"),
    ]);
    let check = |source: &str, expected: &str| assert_eq!(short(&vault.page(source)), expected);
    let trunk = "<span NOTE src=\"Trunk\" alt=\"Trunk\">[Trunk]{\"><p>A <em>trunk</em>.</p>}";
    // embed-notes/plain, in-text, whole-touching-text, whole-text-right-below, whole-in-heading, whole-in-quote, in-list
    check("![[Trunk]]", &format!("<p>{trunk}</p>"));
    check("a ![[Trunk]] b", &format!("<p>a {trunk} b</p>"));
    check("a![[Trunk]]b", &format!("<p>a{trunk}b</p>"));
    check("![[Trunk]]\nb", &format!("<p>{trunk}<br>\nb</p>"));
    check(
        "## a ![[Trunk]]",
        &format!("<h2 data-heading=\"a ![[Trunk]]\">a {trunk}</h2>"),
    );
    check(
        "> ![[Trunk]]",
        &format!("<blockquote>\n<p>{trunk}</p>\n</blockquote>"),
    );
    check(
        "- ![[Trunk]]\n- b",
        &format!("<ul>\n<li>{trunk}</li>\n<li>b</li>\n</ul>"),
    );
    // folder-and-extension, shown-text: the title is the name of the file
    check(
        "![[x/Trunk.md]]",
        "<p><span NOTE src=\"x/Trunk.md\" alt=\"x/Trunk.md\">[Trunk]{\"><p>A <em>trunk</em>.</p>}</p>",
    );
    check(
        "![c](x/Trunk.md)",
        "<p><span NOTE src=\"x/Trunk.md\" alt=\"c\">[Trunk]{\"><p>A <em>trunk</em>.</p>}</p>",
    );
    // no-text
    check(
        "![[Blank]]",
        "<p><span NOTE src=\"Blank\" alt=\"Blank\">[Blank]{\">}</p>",
    );
    // with-properties
    let crew = short(&vault.page("![[Crew]]"));
    assert!(
        crew.contains("]{ mod-frontmatter mod-ui\"><pre class=\"frontmatter"),
        "{crew}"
    );
    assert!(
        crew.ends_with("<h1 data-heading=\"Crew\">Crew</h1>}</p>"),
        "{crew}"
    );
    // embed-blocks/table, and for a note a trial capture
    let table = "]{\" dir=\"ltr\" style=\"overflow-x: auto;\"><table>\n<thead>\n<tr>\n<th dir=\"ltr\">a</th>";
    let page = short(&vault.page("![[Table]]"));
    assert!(page.contains(table), "{page}");
    // By a trial capture. That the first letter counts is a guess.
    for (row, direction) in [
        ("|\u{5d0}|", "rtl"),
        ("|1|\u{5d0}|a|", "rtl"),
        ("|a|\u{5d0}|", "ltr"),
        ("|1|", "ltr"),
    ] {
        let line = "|-".repeat(row.matches('|').count() - 1);
        let vault = Vault::new(&[("a.md", ""), ("b.md", &format!("{row}\n{line}|"))]);
        let page = short(&vault.page("![[b]] \u{5d0}"));
        let expected = format!("]{{\" dir=\"{direction}\" style=\"overflow-x: auto;\"><table>");
        assert!(page.contains(&expected), "{page}");
        // HTML in the note around it has the page read again, and it does not get these twice.
        let page = short(&vault.page("![[b]] \u{5d0}\n\n<b>c</b>"));
        assert!(page.contains(&expected), "{page}");
    }
}

/// The page is of a text that may not be saved, also if the resolver says its path in another form.
#[test]
fn a_part_of_the_note_itself() {
    let vault = Vault::new(&[("Caf\u{e9}.md", "# b\n\nsaved")]);
    let note = parse("![[#b]]\n\n# b\n\nshown").unwrap();
    let page = write(&note, "Cafe\u{301}.md", &Options::default(), &vault).unwrap();
    assert_eq!(page.matches("shown").count(), 2, "{page}");
    assert!(!page.contains("saved"), "{page}");
}

#[test]
fn sections() {
    const TEXT: &str = "Start\n\n# Harbour\n\none\n\n## Boats\n\ntwo\n\n### Paint\n\nthree\n\n## Cranes\n\nfour\n\n### Paint\n\n\
        five\n\n#### Primer\n\nsix\n\n> ## Quoted\n\n- # Listed\n";
    let all = part(TEXT, "");
    let section = |name: &str| {
        let html = part(TEXT, name);
        let end = html.rsplit("<p>").next().unwrap().to_string();
        let start = html.split_once('>').unwrap().1;
        let start = start.split_once('<').unwrap().0.to_string();
        (start, end.replace("</p>", ""))
    };
    let from_to = |start: &str, end: &str| (start.to_string(), end.to_string());
    // embed-sections/with-deeper-ones, whole-note-by-title, deepest
    assert_eq!(section("#Boats"), from_to("Boats", "three"));
    assert_eq!(
        section("#Cranes#Paint"),
        from_to(
            "Paint",
            "six\n<blockquote>\n<h2 data-heading=\"Quoted\">Quoted</h2>\n</blockquote>\n<ul>\n<li>\n<h1 data-heading=\"Listed\">Listed</h1>\n</li>\n</ul>"
        )
    );
    assert_eq!(section("#Paint"), from_to("Paint", "three"));
    assert_eq!(section("#Harbour").0, "Harbour");
    // nested-wrong-parent
    assert_eq!(section("#Boats#Primer").0, "Primer");
    // empty, missing, in-quote, in-list. From here on by trial captures: a name is only looked for behind the one before, and deeper.
    for name in [
        "#",
        "##",
        "#Cellar",
        "#Quoted",
        "#Listed",
        "#Harbour#Cellar",
        "#Cranes#Boats",
        "#Boats#Cranes",
        "#Boats#Cranes#Paint",
        "#Cellar#Boats",
        "#Paint#Boats",
    ] {
        assert_eq!(part(TEXT, name), all, "{name}");
    }
    // An empty name is none. That one of no words is none either is a guess.
    for name in ["##Boats", "#Boats#", "##Boats#:"] {
        assert_eq!(part(TEXT, name), part(TEXT, "#Boats"), "{name}");
    }
    assert_eq!(part(TEXT, "#Boats##Paint"), part(TEXT, "#Boats#Paint"));
    assert_eq!(part(TEXT, "#Bo ats"), all);
    // colon-as-space, markup-in-heading, link-in-heading, tag-in-heading, many-spaces, other-letters, question-mark
    for (heading, name) in [
        ("Open: 9 to 5", "open 9 TO 5"),
        ("*No* entry `today`", "No entry today"),
        ("To [[Tower]] and", "To Tower and"),
        ("Mind the #gap", "Mind the gap"),
        ("Way   out", "Way out"),
        ("Größe 灯台", "größe 灯台"),
        ("Gro\u{308}ße", "Größe"),
        ("What?", "What"),
        ("What", "What?"),
        // By trial captures.
        ("a_b & c", "a_b & c"),
        ("a_b & c", "a_b c"),
        ("it's 2.5", "it's 2.5"),
        ("«a» – b", "«a» – b"),
    ] {
        let html = part(&format!("a\n\n## {heading}\n\nb"), &format!("#{name}"));
        assert!(
            html.starts_with("<h2") && html.ends_with("<p>b</p>"),
            "{html}"
        );
    }
    for (heading, name) in [
        ("Keep-left", "Keep left"),
        ("Keep-left", "Keepleft"),
        ("it's 2.5", "it s 2 5"),
        ("it's 2.5", "its 25"),
        ("a_b & c", "a b c"),
        ("«a» – b", "a b"),
    ] {
        let html = part(&format!("a\n\n## {heading}\n\nb"), &format!("#{name}"));
        assert!(html.starts_with("<p>a</p>"), "{html}");
    }
    let html = part("a\n\nB c\n===\n\nd\n\ne\n---\n\nf\n\n# g", "#b c");
    assert!(
        html.starts_with("<h1") && html.ends_with("<p>f</p>"),
        "{html}"
    );
    // A page has all of the note for a heading that is not there, but still no title.
    let vault = Vault::new(&[("a.md", ""), ("b.md", "c")]);
    let expected = "<p><span NOTE src=\"b#d\" alt=\"b &gt; d\">[]{\"><p>c</p>}</p>";
    assert_eq!(short(&vault.page("![[b#d]]")), expected);
}

#[test]
fn blocks() {
    const TEXT: &str = "one\ntwo ^one\n\n- a ^a\n- b\n    - c ^c\n    - d\n\n^list\n\n> e ^e\n\n```\nf\n```\n\n^f\n\n1. g\n2. h ^h\n\n\
        ## i ^i\n\nj ^same\n\nk ^same\n\n    l\n\n^l\n\n|m|\n|-|\n\n^m\n\n[^1]: n ^n\n\no[^1]\n";
    let all = part(TEXT, "");
    let check = |id: &str, expected: &str| assert_eq!(part(TEXT, &format!("#^{id}")), expected);
    // embed-blocks/in-text, nested-item, whole-list, one-quote, code, one-numbered-item, heading, two-with-one-id
    check("one", "<p>one<br>\ntwo </p>");
    check("a", "<ul>\n<li>a </li>\n</ul>");
    check("c", "<ul>\n<li>c </li>\n</ul>");
    check(
        "list",
        "<ul>\n<li>a </li>\n<li>b\n<ul>\n<li>c </li>\n<li>d</li>\n</ul>\n</li>\n</ul>",
    );
    check("e", "<blockquote>\n<p>e </p>\n</blockquote>");
    assert!(part(TEXT, "#^f").starts_with("<pre><code>f\n</code><button"));
    check("h", "<ol start=\"2\">\n<li>h </li>\n</ol>");
    check("i", "<h2 data-heading=\"i ^i\">i </h2>");
    check("same", "<p>k </p>");
    // Its indentation belongs to it.
    assert!(part(TEXT, "#^l").starts_with("<pre><code>l\n</code>"));
    // missing
    check("nothing", &all);
    // From here on by trial captures. One in a footnote shows nothing. Behind a heading, there are only headings.
    check("n", "");
    check("", &all);
    check("same#i", &all);
    assert_eq!(part(TEXT, "#x#^same"), all);
    assert_eq!(part(TEXT, "#^same#x"), all);
    assert_eq!(
        part("a ^b\n\n# c\n\n## b\n\nd", "#c#^b"),
        "<h2 data-heading=\"b\">b</h2>\n<p>d</p>"
    );
    check("SAME", "<p>k </p>");
    // An id below indented code, but none in it.
    let code = |id: &str| part(&format!("a\n\n    b{id}"), "#^c");
    for id in ["\n\n^c\n\nd", "\n^c\n\nd"] {
        assert!(code(id).starts_with("<pre><code>b\n</code>"), "{id:?}");
    }
    assert!(code(" ^c\n\nd").starts_with("<p>a</p>"));
    // Of items the first, wherever a block with the same id is, and of blocks the last.
    let item = "<ul>\n<li>a </li>\n</ul>";
    for text in [
        "- a ^c\n\nb ^c",
        "b ^c\n\n- a ^c",
        "- a ^c\n- b ^c",
        "- a ^C\n- b ^c",
    ] {
        assert_eq!(part(text, "#^c"), item, "{text}");
    }
    assert_eq!(part("a ^c\n\nb ^c", "#^c"), "<p>b </p>");
}

/// An item has what is in it, by trial captures. That the lines of that are as far in as in a list of its own is a guess.
#[test]
fn items_with_more_in_them() {
    let nested = "- a\n    - b ^b\n\n      c\n      - d\n    - e\n";
    let expected = "<ul>\n<li>\n<p>b </p>\n<p>c</p>\n<ul>\n<li>d</li>\n</ul>\n</li>\n</ul>";
    assert_eq!(part(nested, "#^b"), expected);
    let with_tabs = nested.replace("    ", "\t");
    assert_eq!(part(&with_tabs, "#^b"), expected);
    // All of a quote, and nothing around that.
    let in_quote = "> - a\n>     - b ^b\n>\n>       c\n>       - d\n>     - e\n";
    let around = format!("f\n\n{in_quote}\ng");
    assert_eq!(part(&around, "#^b"), part(in_quote, "").replace("^b", ""));
    let callout = in_quote.replace("> - a", "> [!n]\n> - a");
    assert_eq!(part(&callout, "#^b"), part(&callout, "").replace("^b", ""));
    // A quote in an item is no block of its own, but it is on the first line of the item.
    let in_both = "- a\n\n  > - b ^b\n  >\n  >   c\n  >   - d\n";
    let quoted = format!("<blockquote>\n{expected}\n</blockquote>");
    assert_eq!(part(in_both, "#^b"), quoted);
    // And so are the items that start there, but not a quote or an item that starts above.
    let item = "<ul>\n<li>b </li>\n</ul>";
    let quote = format!("<blockquote>\n{item}\n</blockquote>");
    for (text, expected) in [
        ("- a\n  >- b ^b\n  >- c", quote.clone()),
        ("- a\n  > - b ^b", quote.clone()),
        (
            "-\t>- b ^b\n\t>- c",
            format!("<ul>\n<li>\n{quote}\n</li>\n</ul>"),
        ),
        (
            "- - b ^b\n  - c",
            format!("<ul>\n<li>\n{item}\n</li>\n</ul>"),
        ),
        ("- a\n\t- b ^b", item.into()),
    ] {
        assert_eq!(part(text, "#^b"), expected, "{text}");
    }
    // Each letter of code shows it.
    let code = "- >> - ~~~\n  >>   a\n  >>    b\n  >>   ~~~\n  >>   ^c\n";
    assert!(part(code, "#^c").contains("<code>a\n b\n</code>"));
    for code in [
        "- a\n\t- ~~~\n\t  a\n\t   b\n\t  ~~~\n\t  ^c\n",
        "- a\n\t- ~~~\n      a\n       b\n      ~~~\n      ^c\n",
    ] {
        let html = part(code, "#^c");
        assert!(html.contains("<code>a\n b\n</code>"), "{html}");
    }
    let same_line = "- - b ^b\n    - c\n";
    let expected = "<ul>\n<li>b\n<ul>\n<li>c</li>\n</ul>\n</li>\n</ul>";
    let expected = format!("<ul>\n<li>\n{expected}\n</li>\n</ul>");
    assert_eq!(part(same_line, "#^b").replace("b \n", "b\n"), expected);
}

/// What a note defines is not known in a part of it, as if that was all there is. By trial captures.
#[test]
fn definitions_outside_of_a_part() {
    let text = "# a\n\n[b] c[^1]\n\n# d\n\n[b]: e\n[^1]: f\n";
    let html = part(text, "#a");
    assert_eq!(
        html,
        "<h1 data-heading=\"a\">a</h1>\n<p>[b] c<sup class=\"footnote-ref\"><a class=\"footnote-link\" data-footref=\"1\" target=\"_blank\" rel=\"noopener nofollow\">1</a></sup></p>"
    );
}

#[test]
fn notes_in_one_another() {
    // embed-cycles/chain-of-twelve, note-that-embeds-itself, ring-of-two-from-the-other-side, sections-of-one-note
    let names = ["1.md", "2.md", "3.md", "4.md", "5.md", "6.md", "7.md"];
    let texts: Vec<_> = (2..9).map(|it| format!("![[{it}]]")).collect();
    let mut notes: Vec<_> = names
        .into_iter()
        .zip(texts.iter().map(String::as_str))
        .collect();
    notes.push(("a.md", ""));
    notes.push(("Hermit.md", "![[Hermit]]"));
    notes.push(("Ebb.md", "![[Flood]]"));
    notes.push(("Flood.md", "![[Ebb]]"));
    notes.push(("Halves.md", "# b\n\n![[#c]]\n\n# c\n\n![[Halves#b]]"));
    let vault = Vault::new(&notes);
    for (source, last) in [
        ("![[1]]", "6.md"),
        ("![[Hermit]]", "Hermit.md"),
        ("![[Ebb]]", "Flood.md"),
        ("![[Halves#b]]", "Halves.md"),
    ] {
        let page = vault.page(source);
        assert_eq!(page.matches("markdown-embed-content").count(), 5, "{page}");
        assert_eq!(page.matches("file-embed mod-generic").count(), 1, "{page}");
        assert!(page.contains(&format!("</span> {last}</div>")), "{page}");
        assert_eq!(
            page.matches("<span").count(),
            page.matches("</span>").count()
        );
    }
    // By trial captures, the innermost has a card for any file, but not for one that is not there.
    let vault = Vault::new(&[
        ("a.md", ""),
        ("b.md", "![[b]] ![[c.png]] ![[d.pdf]] ![[e.png]]"),
        ("c.png", ""),
        ("d.pdf", ""),
    ]);
    let page = vault.page("![[b]]");
    assert_eq!(page.matches("<img").count(), 4, "{page}");
    assert_eq!(page.matches("pdf-embed is-loaded").count(), 4);
    assert_eq!(page.matches("file-embed mod-generic").count(), 3);
    assert_eq!(page.matches("mod-empty-attachment").count(), 5);
    let vault = Vault::new(&notes);
    // same-twice-is-no-cycle
    let page = vault.page("![[Hermit]]\n\n![[Hermit]]");
    assert_eq!(page.matches("mod-generic").count(), 2);
    // itself-in-a-line, own-block-from-within, link-same-note/block-embedded. Nobody is asked for the text of this note, because only
    // the caller knows the one that is shown.
    vault.asked.borrow_mut().clear();
    let page = vault.page("a ![[a]] ![[#^b]] c ^b");
    assert_eq!(
        page.matches("<p dir=\"auto\">a ").count(),
        1 + 2 + 4 + 8 + 16 + 32
    );
    assert!(vault.asked.borrow().is_empty());
}

#[test]
fn links_start_at_the_embedded_note() {
    // link-duplicates/in-embedded-note
    let vault = Vault::new(&[
        ("a.md", ""),
        ("w/one.md", "of w"),
        ("x/b.md", "![[one]] ![[pic.png]]"),
        ("x/one.md", "of x"),
        ("w/pic.png", ""),
        ("x/pic.png", ""),
    ]);
    let page = vault.page("![[b]] ![[one]] ![[pic.png]]");
    let places: Vec<_> = ["of x", "app:x/pic.png", "of w", "app:w/pic.png"]
        .into_iter()
        .map(|it| page.find(it).expect(it))
        .collect();
    assert!(places.is_sorted(), "{page}");
}

#[test]
fn footnotes_of_each_note() {
    // embed-notes/with-own-footnote. The same note has other ids the second time, by a trial capture.
    let vault = Vault::new(&[("a.md", ""), ("b.md", "b[^1]\n\n[^1]: c")]);
    let page = vault.page("a[^1] ![[b]] ![[b]]\n\n[^1]: d ![[b]]");
    let ids = page.split(" id=\"fn-").skip(1);
    let mut ids: Vec<_> = ids.map(|it| it.split_once('"').unwrap().0).collect();
    assert_eq!(ids.len(), 4, "{page}");
    for id in &ids {
        assert_eq!(page.matches(&format!("href=\"#fn-{id}\"")).count(), 1);
    }
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 4);
    // The list of a note is within its element.
    let end = "\n<li data-footnote-id=\"fn-";
    let first = page.split(end).nth(1).unwrap();
    assert!(first.contains("</section></div></div></span>"), "{page}");
}

/// The note that is shown decides about line breaks, and names are only text.
#[test]
fn what_embedded_notes_share() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("R&D <b>.md", "a\nb"),
        ("t.md", "|a[^1]|\n|-|\n\n[^1]: b"),
    ]);
    let options = Options {
        strict_line_breaks: true,
        ..Options::default()
    };
    let page = vault.page_with("![[R&D <b>]]", options).unwrap();
    assert!(
        page.contains(">R&amp;D &lt;b&gt;</div>") && page.contains(">a\nb</p>"),
        "{page}"
    );
    // As for a page of its own, where a table with footnotes is not alone. By a trial capture.
    assert!(!vault.page("![[t]]").contains("overflow-x"));
}

#[test]
fn cells_in_cells_have_directions() {
    let table = |cell: &str| format!("|a|b|\n|-|-|\n|{cell}|\u{5d0}|");
    let vault = Vault::new(&[("a.md", ""), ("b.md", &table("1"))]);
    let page = vault.page(&table("![[b]]"));
    let cells: Vec<_> = page
        .split("<t")
        .filter_map(|it| it.strip_prefix("d dir=\"").or(it.strip_prefix("h dir=\"")))
        .map(|it| it.split_once('"').unwrap().0)
        .collect();
    let inner = ["ltr", "ltr", "auto", "rtl"];
    // The first letter of a cell counts, also in a note within it. A guess.
    let expected = [&["ltr", "ltr", "ltr"][..], &inner, &["rtl"]].concat();
    assert_eq!(cells, expected, "{page}");
}

/// In a table of HTML too an embed counts as the text of a link, and not with what is in it. The cells of a note have what they have in
/// a page of their own, see `cells_in_cells_of_markdown` in `html.rs`. Captured, but not in the corpus yet.
#[test]
fn embeds_in_cells_of_html() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("lamp.png", ""),
        ("b.md", "\u{5d0}"),
        ("alone.md", "|a|\n|-|\n|\u{5d0}|"),
        ("table.md", "|a|\n|-|\n|b|\n\nc"),
        ("html.md", "<table><tr><td>1</td></tr></table>\n\nc"),
        (
            "div.md",
            "<div><table><tr><td>1</td></tr></table></div>\n\nc",
        ),
        ("file.pdf", ""),
        ("file.zip", ""),
        ("file.canvas", ""),
    ]);
    for (embed, own, inner) in [
        ("![[lamp.png]]", "ltr", ""),
        ("![[lamp.png\\|\u{5d0}]]", "rtl", ""),
        ("![a](lamp.png)", "auto", ""),
        ("![[b]]", "ltr", ""),
        ("![[b\\|1]]", "auto", ""),
        ("![a](b.md)", "auto", ""),
        ("![a](b.md) \u{5d0}", "rtl", ""),
        ("![[alone]]", "ltr", " ltr rtl"),
        ("![[table]]", "ltr", " - -"),
        ("![[html]]", "ltr", " -"),
        ("![[div]]", "ltr", " auto"),
        ("![[missing\\|1]]", "auto", ""),
        ("<p>![[file.pdf\\|1]]</p>", "auto", ""),
        ("<p>![[file.zip\\|1]]</p>", "auto", ""),
        ("<p>![[file.canvas\\|1]]</p>", "auto", ""),
        ("<p>![[table]]</p>", "ltr", " - -"),
        ("<p>![a](table.md)</p>", "auto", " - -"),
        ("<p>![a](table.md) \u{5d0}</p>", "rtl", " - -"),
    ] {
        for (before, around) in [("", own), ("a ", "ltr")] {
            let source =
                format!("|c|\n|-|\n|{before}<table><tr><td>{embed}</td><td>2</td></tr></table>|");
            let page = vault.page(&source);
            let cells = page.split("<t").filter(|it| {
                it.starts_with(['d', 'h']) && it.get(1..2).is_some_and(|it| it == " " || it == ">")
            });
            let cells: Vec<_> = cells
                .map(|it| it.split_once('>').unwrap().0)
                .map(|it| it.split_once("dir=\"").map_or("-", |(_, it)| it))
                .map(|it| it.split('"').next().unwrap())
                .collect();
            let expected = format!("ltr {around} {own}{inner} auto");
            assert_eq!(cells.join(" "), expected, "{source:?}: {page}");
            // It has been read before, and has what it gets.
            assert!(!page.contains("auto; overflow"), "{page}");
            assert!(
                !page.contains("<span  ") && !page.contains(['\t']),
                "{page}"
            );
        }
    }
}

/// For the cleaner the writer marks each embed with white space, which is on no page, also if the HTML of the note is on none.
#[test]
fn marks_of_embeds_go() {
    let html = "<b>x</b>";
    let vault = Vault::new(&[
        ("a.md", ""),
        ("b.md", "b ![[\u{5d0}]] ![[c]] ![](d)"),
        ("c.md", &format!("{html} ![[\u{5d0}]] ![](d) ![[e]]")),
        (
            "e.md",
            &format!("|![[\u{5d0}]]|\n|-|\n|a|{html}|\n\n![[f.canvas]]"),
        ),
        ("f.canvas", ""),
    ]);
    for embeds in ["![[b]]", "![[c]]", "![[e]]", "![[\u{5d0}]] ![[d]] ![](d)"] {
        for source in [
            embeds.to_string(),
            format!("{embeds} {html}"),
            format!("{html} {embeds}"),
            // A row has no more cells than the first one.
            format!("|{embeds}|\n|-|\n|a|{html}|"),
            format!("{embeds}\n\n[^1]: {html}"),
        ] {
            let page = vault.page(&source);
            let note = parse(&source).unwrap();
            let parts = write_parts(&note, "a.md", &Options::default(), 1, &vault).unwrap();
            let parts = parts.parts.iter().flat_map(|it| [&it.frame, &it.html]);
            for html in parts.chain([&page]) {
                let mut spans = html.split("<span").skip(1);
                assert!(
                    spans.all(|it| it.starts_with('>') || it.starts_with(" class=\"")),
                    "{source:?}: {html}"
                );
            }
        }
    }
}

/// Ours: whatever does not fit is a card, and the page is as if it had never been tried.
#[test]
fn a_page_has_a_limit() {
    let big = "word ".repeat(20_000);
    let vault = Vault::new(&[
        ("a.md", ""),
        ("big.md", &big),
        ("b.md", "small"),
        ("c.md", "![[big]] c"),
    ]);
    let options = Options {
        most_html: 150_000,
        ..Options::default()
    };
    let page = |source: &str| vault.page_with(source, options).unwrap();
    // It is more than half of the page.
    let of_big = page("a ![[b]] ![[big]] d");
    assert!(of_big.len() < 3000 && of_big.contains("</span> big.md</div></span> d</p>"));
    assert!(of_big.contains("small"));
    assert_eq!(page("![[c]]").matches("markdown-embed-content").count(), 1);
    // None comes after that, or each would be tried.
    let after = page("![[big]] ![[b]]");
    assert!(after.contains("</span> b.md</div>"), "{after}");
    // That counts for all of the page, wherever it was.
    let after = page("![[c]] ![[b]]");
    assert!(after.contains("</span> b.md</div>"), "{after}");
    // What was tried leaves no directions of cells.
    let table = format!("|\u{5d0}|1|\n|-|-|\n|{big}|2|");
    let mut of_table = Vault::new(&[("a.md", ""), ("t.md", &table)]);
    let after = of_table
        .page_with("|![[t]]|\u{5d0}|\n|-|-|", options)
        .unwrap();
    assert_eq!(after.matches("dir=\"rtl\"").count(), 1, "{after}");
    of_table.texts.clear();
    let without_text = of_table.page_with("|![[t]]|\u{5d0}|\n|-|-|", options);
    assert_eq!(Ok(after), without_text);
    // But those of the cells before it stay.
    let bad = Vault::new(&[("a.md", ""), ("bad.md", &"BIG ".repeat(40_000))]);
    let after = bad.page_with("|\u{5d0}|![[bad]]|\n|-|-|", options).unwrap();
    assert!(after.contains("<th dir=\"rtl\">\u{5d0}</th>"), "{after}");
    // The page itself can still be refused.
    assert_eq!(
        vault.page_with(&big.repeat(2), options),
        Err(Refusal::TooMuchHtml)
    );
}

/// Without a limit each of these has a page that nobody could keep. `examples/vault.rs` has more, and how long they take.
#[test]
fn hostile_vaults_end() {
    let embeds = |count: usize| "![[b]]\n".repeat(count);
    // The first are stopped by the length of the page, the others by the work.
    for (text, most_notes) in [
        (embeds(10), 20_000),
        (embeds(1_000), 10),
        ("a\n\n".repeat(100_000), 100),
    ] {
        let vault = Vault::new(&[("a.md", ""), ("b.md", &text)]);
        let page = vault.page(&embeds(2_000));
        assert!(page.len() < 80 << 20, "{}", page.len());
        assert!(page.ends_with("</span></p>"));
        let notes = page.matches("markdown-embed-content").count();
        assert!((1..most_notes).contains(&notes), "{notes}");
        // What does not fit is not asked for again and again.
        let asked = vault.asked.borrow().len();
        assert!(asked <= notes + 2_000, "{asked} {notes}");
    }
}

/// A page calls the writer again for each embedded note, but not more than five times in one another.
#[test]
fn little_stack_is_needed() {
    let text = "> [!note] ![[a]] *b*\n> - ![[a#^c]] d ^c\n\n|![[a]]|\n|-|\n\ne[^1]\n\n[^1]: ![[a]]";
    let run = move || {
        let vault = Vault::new(&[("a.md", "")]);
        assert!(vault.page(text).matches("mod-generic").count() > 100);
    };
    let thread = std::thread::Builder::new().stack_size(64 << 10);
    thread.spawn(run).unwrap().join().unwrap();
}

/// Whatever the notes say, all elements end where they should.
#[test]
fn random_notes_stay_whole() {
    const PIECES: [&str; 26] = [
        "![[b]]",
        "![[a]]",
        "![[b#c]]",
        "![[b#^d]]",
        "![[#^d]]",
        "![[b#c#e]]",
        "![x](b.md)",
        "[^1]",
        "\n[^1]: ",
        "\n\n",
        "\n",
        "\n# c\n",
        "\n## e\n",
        " ^d\n",
        "\n- ",
        "\n    - ",
        "\n> ",
        "\n> [!n] ",
        "|",
        "\n|-|-|\n",
        "*",
        "`",
        "%%",
        "[",
        "](x)",
        "f",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut notes = 0;
    for _ in 0..2_000 {
        let mut text = || -> String { (0..next(16)).map(|_| PIECES[next(PIECES.len())]).collect() };
        let (of_a, of_b) = (text(), text());
        let vault = Vault::new(&[("a.md", ""), ("b.md", &of_b)]);
        let options = Options {
            most_html: 1 << 20,
            ..Options::default()
        };
        let page = vault.page_with(&of_a, options).unwrap();
        notes += page.matches("markdown-embed-content").count();
        let mut open = Vec::new();
        for tag in page.split('<').skip(1) {
            let tag = tag.split_once('>').unwrap().0;
            let name = tag.split(' ').next().unwrap();
            match name.strip_prefix('/') {
                Some(name) => assert_eq!(open.pop(), Some(name), "{of_a:?} {of_b:?}\n{page}"),
                None if matches!(name, "br" | "hr" | "input" | "img") => {}
                None => open.push(name),
            }
        }
        assert!(open.is_empty(), "{of_a:?} {of_b:?}");
    }
    assert!(notes > 10_000, "{notes}");
}

/// Captured, but not in the corpus yet.
#[test]
fn what_an_embedded_note_leaves_open_stays_in_it() {
    let nothing = "<div>\n</div>";
    for (html, end, expected) in [
        (
            "<!-- b",
            "c --> w1",
            "<div>\n w1<p></p>\n</div>\n<p>w2 w3</p>",
        ),
        ("<!-- b", "c w1", nothing),
        (
            "<style>b",
            "c</style> w1",
            "<div>\n w1<p></p>\n</div>\n<p>w2 w3</p>",
        ),
        ("<style>b", "c w1", nothing),
        ("<?b", "c w1", "<div>\nc w1<p></p>\n</div>\n<p>w2 w3</p>"),
        (
            "<![CDATA[b",
            "c w1",
            "<div>\nc w1<p></p>\n</div>\n<p>w2 w3</p>",
        ),
    ] {
        let text = format!("<div>\n{html}\n\n{end}\n</div>\n\nw2 w3");
        let vault = Vault::new(&[("a.md", ""), ("b.md", &text)]);
        let page = short(&vault.page("x1\n\n![[b]]\n\nx2"));
        let expected = format!(
            "<p>x1</p>\n<p><span NOTE src=\"b\" alt=\"b\">[b]{{\">{expected}}}</p>\n<p>x2</p>"
        );
        assert_eq!(page, expected, "{text:?}");
    }
    // A comment of the note around it does not end in it: it takes the embed with it, as it does with text.
    let text = "a --> <b title=\"-->\">b\n\n<div>\n- c";
    let vault = Vault::new(&[("a.md", ""), ("b.md", text)]);
    let page = short(&vault.page("<div>\n<!-- x\n\n![[b]]\n</div>\n\nx2"));
    assert_eq!(page, nothing);
}

/// By captures that are not in the corpus yet.
#[test]
fn a_note_in_code_with_a_language_is_its_link() {
    // A link without a text has nothing to colour, so all stays, and the note is there.
    let vault = Vault::new(&[("a.md", ""), ("b.md", "c d")]);
    let page = vault.page("<code class=\"language-js\">![[b|]]</code>");
    assert!(page.contains("c d"), "{page}");
    // Beside another text it has none, nor has what is in it. A heading can have all of a note in it.
    for text in ["c ![[d|e]]", "c <i>![[d|e]]</i>"] {
        let vault = Vault::new(&[("a.md", ""), ("b.md", text), ("d.md", "f")]);
        let page = vault.page("<div><code class=\"language-js\">\n\n# ![[b|]]\n\nx");
        assert_eq!(
            page,
            "<div><code class=\"language-js is-loaded\">\n\nx</code></div>"
        );
    }
    let code = |inside: &str| format!("<code class=\"language-js is-loaded\">{inside}</code>");
    for text in [
        "",
        "c",
        "# c\n\n![[d]]",
        "<div>c</div>\n\n<span>d",
        "<code class=\"language-js\">![[d]]</code>",
    ] {
        let vault = Vault::new(&[("a.md", ""), ("b.md", text), ("d.md", "e"), ("f.csv", "")]);
        let page = vault.page("<div><code class=\"language-js\">\n\n![[b]] ![[b#c]]\n\n![[f.csv]]");
        let expected = format!("<div>{}</div>", code("\nb b &gt; c\nf.csv"));
        assert_eq!(page, expected, "{text:?}");
        // In a line, and what is behind it stays.
        let page = vault.page("<code class=\"language-js\">a ![[b|<b>]] b</code> ![[d]]");
        let start = format!("<p dir=\"auto\">{} <span ", code("a &lt;b&gt; b"));
        assert!(page.starts_with(&start), "{page}");
        assert!(page.contains("<p dir=\"auto\">e</p>"), "{page}");
        // In code that starts again.
        let parts = vault.page("<pre><code class=\"language-js\">a</pre>\n\n![[b]]");
        assert!(parts.ends_with(&code("\nb")), "{parts}");
    }
}

/// A quotation mark that is left open in an embedded note takes nothing of the note around it, and one in that nothing behind its page.
/// The embedded note is read alone, before the page has it.
/// A quotation mark that is only in an embedded note ends no value of the note around it.
#[test]
fn an_embedded_note_ends_no_value_around_it() {
    for text in [
        "in \"x\" y",
        "<b title=\"x\">in</b>",
        "in dir=\"auto\"",
        "<div title=\"in",
        "\"",
        "in",
    ] {
        let vault = Vault::new(&[("a.md", ""), ("b.md", text)]);
        for open in [
            "<div title=\"a\n\none",
            "> [!note] x\n> <div title=\"a\n\none",
        ] {
            let page = vault.page(&format!("{open}\n\n![[b]]\n\ntwo"));
            let (before, after) = page.split_once("internal-embed").expect(&page);
            assert!(before.contains(">one<"), "{text:?} {open:?}: {page}");
            assert!(after.contains(">two</p>"), "{text:?} {open:?}: {page}");
            // One of the note itself does, but not beyond the embed.
            let page = vault.page(&format!("{open} \"\n\nbetween\n\n![[b]]\n\ntwo"));
            assert!(!page.contains(">one"), "{text:?} {open:?}: {page}");
            assert!(page.contains(">between</p>"), "{text:?} {open:?}: {page}");
            assert!(page.contains(">two</p>"), "{text:?} {open:?}: {page}");
        }
    }
}

#[test]
fn an_open_value_stays_in_its_note() {
    for open in [
        "<div title=\"",
        "<div title='",
        "<a href=\"",
        "<div title=\"x\n\n<b title=\"",
        "<div title='\n\ny \"",
        "<div title=\"\n\n> [!note] y\n> z",
        "> [!note] <b title=\"y\n> <div class='",
        "- [ ] x <b title=\"\n\ny",
        "<!-- \" --><div title=",
        "<div title=\"> <img src=x onerror=\"alert(1)",
        "<code class=\"language-js\"><div title=\"\n\n",
        "<table><tr><td title=\"a\n\nb",
    ] {
        for text in [
            open.to_string(),
            format!("{open}\n\nin"),
            format!("in\n\n{open}"),
        ] {
            let vault = Vault::new(&[("a.md", ""), ("b.md", &text)]);
            for source in [
                "one\n\n![[b]]\n\ntwo \"three\" [[four]]",
                "<div>\n\none\n\n![[b]]\n\ntwo \"three\" [[four]]\n\n</div>\n\nfive",
                "> [!note] one\n> ![[b]]\n> two\n\nthree \"four\"",
                "<i>one</i> ![[b]] <b title=\"two\">three</b>\n\nfour",
            ] {
                let page = vault.page(source);
                let without = Vault::new(&[("a.md", ""), ("b.md", "in")]).page(source);
                // What is behind the embed is there as if it said something else.
                let behind = |page: &str| page.rsplit_once("two").map(|it| it.1.to_string());
                assert_eq!(
                    behind(&page),
                    behind(&without),
                    "{text:?} {source:?}: {page}"
                );
                assert!(page.contains("one") && !page.contains("<img"), "{page}");
                let count = |sign: &str| page.matches(sign).count();
                for name in ["div", "span", "p", "b", "a", "table", "code", "li"] {
                    let start = count(&format!("<{name} ")) + count(&format!("<{name}>"));
                    assert_eq!(
                        start,
                        count(&format!("</{name}>")),
                        "{name} {text:?}: {page}"
                    );
                }
            }
        }
    }
}
