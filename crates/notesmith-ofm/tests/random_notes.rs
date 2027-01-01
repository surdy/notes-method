//! What random notes brought to light. Obsidian 1.16.2 gave each page and what is found in it here, by captures of just these
//! texts that are not in the corpus yet.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::{Link, Named, Position, extract};
use notesmith_ofm::{Kind, NoFiles, parse};

/// Without what is there each time.
fn page(source: &str, strict_line_breaks: bool) -> String {
    let options = Options {
        strict_line_breaks,
        ..Options::default()
    };
    let mut page = write(&parse(source).unwrap(), "a.md", &options, &NoFiles).unwrap();
    for (part, short) in [
        (" dir=\"auto\"", ""),
        ("-0000000000000000", ""),
        (" target=\"_blank\"", ""),
        (" rel=\"noopener nofollow\"", ""),
        (" class=\"external-link\"", ""),
        (" class=\"footnote-ref\"", ""),
        (" class=\"math math-inline is-loaded\"", " class=\"$\""),
        (" class=\"math math-block is-loaded\"", " class=\"$$\""),
        ("<section class=\"footnotes\"><hr><ol>\n", "|"),
        ("\n</ol></section>", ""),
    ] {
        page = page.replace(part, short);
    }
    // The button of code and the symbols of embeds.
    while let Some((before, rest)) = page.split_once("<button") {
        page = format!("{before}{}", rest.split_once("</button>").unwrap().1);
    }
    page
}

/// Links with their text, tags, references, footnotes, items and ids, each with its place.
fn found(source: &str) -> String {
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let at = |it: &Position| format!("@{}-{}", it.start.offset, it.end.offset);
    let link = |it: &Link| format!("{}={}{}", it.original, it.shown, at(&it.position));
    let mut all: Vec<_> = metadata.links.iter().map(link).collect();
    all.extend(metadata.embeds.iter().map(link));
    let tags = metadata.tags.iter();
    all.extend(tags.map(|it| format!("{}{}", it.tag, at(&it.position))));
    let references = metadata.footnote_references.iter();
    all.extend(references.map(|it| format!("(^{}){}", it.id, at(&it.position))));
    let footnotes = metadata.footnotes.iter();
    all.extend(footnotes.map(|it| format!("{}:{}", it.id, at(&it.position))));
    let items = metadata.list_items.iter();
    all.extend(items.map(|it| format!("item{}", at(&it.position))));
    let ids = metadata.block_ids.iter();
    all.extend(ids.map(|it| format!("^{}{}", it.id, at(&it.position))));
    all.join(", ")
}

#[track_caller]
fn check(source: &str, expected: &str, expected_found: &str) {
    assert_eq!(page(source, true), expected, "{source:?}");
    assert_eq!(found(source), expected_found, "{source:?}");
}

/// A label without a definition is shown as it is, and known in lower case.
#[test]
fn labels_of_references_are_shown_as_written() {
    check(
        "[^A]",
        "<p><sup><a class=\"footnote-link\" data-footref=\"a\">A</a></sup></p>",
        "(^a)@0-4",
    );
    check(
        "[^A][^a]",
        "<p><sup><a class=\"footnote-link\" data-footref=\"a\">A</a></sup><sup><a class=\"footnote-link\" data-footref=\"a\">a</a></sup></p>",
        "(^a)@0-4, (^a)@4-8",
    );
    check(
        "[^A]\n\n[^a]: x",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"a\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>x<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^a)@0-4, a:@6-13",
    );
    check(
        "[^A] [^B]\n\n[^B]: x",
        "<p><sup><a class=\"footnote-link\" data-footref=\"a\">A</a></sup> <sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"b\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>x<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^a)@0-4, (^b)@5-9, b:@11-18",
    );
}

/// An id needs a space before it, or to be the start of a text.
#[test]
fn ids_behind_other_nodes() {
    check("[1]^a", "<p>[1]</p>", "^a@0-5");
    check("`x`^a", "<p><code>x</code></p>", "^a@0-5");
    check(
        "[[a]]^a",
        "<p><a class=\"internal-link\" href=\"a\" data-href=\"a\">a</a></p>",
        "[[a]]=a@0-5, ^a@0-7",
    );
    check("x^a", "<p>x^a</p>", "");
    check("[1]^a%%z%%", "<p>[1]^a</p>", "");
    check("[1]^a y", "<p>[1]^a y</p>", "");
    check("[1]^a-b", "<p>[1]</p>", "^a-b@0-7");
    check("[1]^a_b", "<p>[1]^a_b</p>", "");
    check("`x`^é", "<p><code>x</code>^é</p>", "");
    check(
        "| `x`^a |\n|-|",
        "<table>\n<thead>\n<tr>\n<th dir=\"ltr\"><code>x</code></th>\n</tr>\n</thead>\n</table>",
        "^a@0-13",
    );
    check("%%x%%^a", "<p></p>", "^a@0-7");
    check(
        "- [1]^a\n- b",
        "<ul>\n<li>[1]</li>\n<li>b</li>\n</ul>",
        "item@0-7, item@8-11, ^a@0-7",
    );
    check("`x`^a\n^b", "<p><code>x</code>^a\n</p>", "^b@0-8");
}

/// Only an empty line makes it name what is before it.
#[test]
fn ids_on_their_own_line() {
    check("^1\n", "<p>^1</p>", "");
    check("^1\n\ny", "<p>^1</p>\n<p>y</p>", "");
    check("^1\n \ny", "<p></p>\n<p>y</p>", "^1@0-2");
    check("^1\n ", "<p>^1\n</p>", "");
    check("^1\ny", "<p>^1\ny</p>", "");
    check("a\n\n^1\n \n", "<p>a</p>\n<p></p>", "^1@3-5");
    check("a\n\n^1", "<p>a</p>", "^1@0-1");
    check(
        "- ^1\n   \n  b",
        "<ul>\n<li>\nb</li>\n</ul>",
        "item@0-12, ^1@0-12",
    );
    check(
        "- ^1\n  \n  b",
        "<ul>\n<li>\n<p>b</p>\n</li>\n</ul>",
        "item@0-11, ^1@0-11",
    );
}

#[test]
fn addresses_with_a_scheme_in_upper_case() {
    check(
        "`a`HTTP://EXAMPLE.COM",
        "<p><code>a</code><a href=\"HTTP://EXAMPLE.COM\">HTTP://EXAMPLE.COM</a></p>",
        "",
    );
    check("a HTTP://EXAMPLE.COM", "<p>a HTTP://EXAMPLE.COM</p>", "");
    check(
        "a  \nHTTP://EXAMPLE.COM",
        "<p>a<br>\n<a href=\"HTTP://EXAMPLE.COM\">HTTP://EXAMPLE.COM</a></p>",
        "",
    );
    check("a\nHTTP://EXAMPLE.COM", "<p>a\nHTTP://EXAMPLE.COM</p>", "");
    check(
        "# a\nHTTP://EXAMPLE.COM",
        "<h1 data-heading=\"a\">a</h1>\n<p><a href=\"HTTP://EXAMPLE.COM\">HTTP://EXAMPLE.COM</a></p>",
        "",
    );
    check(
        "> a\n> HTTP://EXAMPLE.COM",
        "<blockquote>\n<p>a\nHTTP://EXAMPLE.COM</p>\n</blockquote>",
        "",
    );
}

/// Without strict line breaks a line starts a text, so there upper case counts, and the address takes what follows like any other.
/// The metadata of Obsidian is the same with both settings and goes with that page, and so does the tree.
#[test]
fn addresses_with_a_scheme_in_upper_case_below_a_line() {
    // The page says the address of the link too if it is not the shown one.
    let address = |href: &str, shown: &str| {
        let label = if href == shown {
            String::new()
        } else {
            format!(" aria-label=\"{href}\" data-tooltip-position=\"top\"")
        };
        format!("<a href=\"{href}\"{label}>{shown}</a>")
    };
    let all = address("HTTP://a.bc%5B%5Bb%5D%5D", "HTTP://a.bc[[b]]");
    for (source, expected) in [
        ("a\nHTTP://a.bc", address("HTTP://a.bc", "HTTP://a.bc")),
        (
            "a\nHTTP://a.bc b",
            address("HTTP://a.bc", "HTTP://a.bc") + " b",
        ),
        ("a\nHTTP://a.bc[[b]]", all),
        (
            "a\nHTTP://a.bc`x`",
            address("HTTP://a.bc%60x%60", "HTTP://a.bc`x`"),
        ),
        (
            "a\nHTTP://a.bc*x*",
            address("HTTP://a.bc*x", "HTTP://a.bc*x") + "*",
        ),
        ("a\n HTTP://a.bc", "HTTP://a.bc".into()),
    ] {
        assert_eq!(
            page(source, false),
            format!("<p>a<br>\n{expected}</p>"),
            "{source:?}"
        );
        assert_eq!(found(source), "", "{source:?}");
    }
    assert_eq!(found("a HTTP://a.bc[[b]]"), "[[b]]=b@13-18");
    // Lower case counts with both settings. That of `https` is not from a capture, nor is the last one: there `!` is before it as in
    // `!HTTP://a.bc`, which is one.
    for lower in ["http://a.bc", "https://a.bc"] {
        let link = address(lower, lower);
        check(&format!("a\n{lower}"), &format!("<p>a\n{link}</p>"), "");
    }
    check("!HTTP://a.bc", "<p>!HTTP://a.bc</p>", "");
    assert_eq!(page("a\n!HTTP://a.bc", false), "<p>a<br>\n!HTTP://a.bc</p>");
}

/// A line loses as many as there are before the first mark, but none behind an empty line.
#[test]
fn spaces_in_maths() {
    check(" $$\n  x\n $$", "<div class=\"$$\"> x</div>", "");
    check("  $$\n  x\n$$", "<div class=\"$$\">x</div>", "");
    check(" $$\n    x\n$$", "<div class=\"$$\">   x</div>", "");
    check(" $$\n\tx\n$$", "<div class=\"$$\">\tx</div>", "");
    check("$$  \nx\n  $$", "<div class=\"$$\">x</div>", "");
    check("$$\n  x\n$$", "<div class=\"$$\">  x</div>", "");
    check(" $$\n\n  x\n$$", "<div class=\"$$\">\n  x</div>", "");
    check(" $$\n\n x\n$$", "<div class=\"$$\">\n x</div>", "");
    check("   $$\n\n    x\n$$", "<div class=\"$$\">\n    x</div>", "");
    check(" $$\n  x", "<div class=\"$$\"> x</div>", "");
    check(" $$\n  ", "<div class=\"$$\"> </div>", "");
}

#[test]
fn empty_lines_in_maths() {
    check("$$\n\n$$", "<div class=\"$$\">\n</div>", "");
    check("$$\n\n\n$$", "<div class=\"$$\">\n</div>", "");
    check("$$\n\n\n\n$$", "<div class=\"$$\">\n\n\n</div>", "");
    check("$$\n\nx\n$$", "<div class=\"$$\">\nx</div>", "");
    check("$$\n\n\nx\n$$", "<div class=\"$$\">\n\nx</div>", "");
    check("$$\nx\n\n$$", "<div class=\"$$\">x\n\n</div>", "");
    check("$$\n\n", "<div class=\"$$\">\n</div>", "");
    check("$$\n\n\n", "<div class=\"$$\">\n</div>", "");
    check("$$\n\n\n\n", "<div class=\"$$\">\n\n\n</div>", "");
    check(" $$\n \n$$", "<div class=\"$$\"></div>", "");
    check(" $$\n\n", "<div class=\"$$\">\n</div>", "");
}

#[test]
fn where_maths_ends() {
    check("$$\na$b $$\nc", "<div class=\"$$\">a$b $$\nc</div>", "");
    check("$$\na\\$$\nc", "<div class=\"$$\">a\\</div>\n<p>c</p>", "");
    check("$$\nx$$  \ny", "<div class=\"$$\">x</div>\n<p>y</p>", "");
    check("$$\nx $$\ny", "<div class=\"$$\">x</div>\n<p>y</p>", "");
    check("$$\nx\t$$\ny", "<div class=\"$$\">x\t</div>\n<p>y</p>", "");
    check("$$\nx$$\t\ny", "<div class=\"$$\">x$$\t\ny</div>", "");
    check("$$\nx $$ y\nz", "<div class=\"$$\">x $$ y\nz</div>", "");
    check("$$\na$$$\nc", "<div class=\"$$\">a</div>\n<p>c</p>", "");
    check("$$\nx\n   $$", "<div class=\"$$\">x</div>", "");
    check("$$\t\nx\n$$", "<div class=\"$$\">\t\nx</div>", "");
    check("\t$$x$$", "<pre><code>$$x$$\n</code></pre>", "");
    check(
        " \t$$\na\n$$",
        "<p> \t<span class=\"$$\">\na\n</span></p>",
        "",
    );
    check(" \t%%a\nb%%", "<p> \t%%a\nb%%</p>", "");
    check(
        "[^1]\n\n[^1]: $$\n     x",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><div class=\"$$\"> x</div><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-21",
    );
    check(
        "[^1]\n\n[^1]: $$\nx",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><div class=\"$$\">x</div><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-16",
    );
}

#[test]
fn line_endings_behind_maths_in_a_text() {
    check("$$x$$ \na", "<p><span class=\"$$\">x</span>a</p>", "");
    check("$$x$$\t\na", "<p><span class=\"$$\">x</span>a</p>", "");
    check("$$x$$\n a", "<p><span class=\"$$\">x</span> a</p>", "");
    check(
        "a$$x$$\n|b|\n|-|",
        "<p>a<span class=\"$$\">x</span>|b|\n|-|</p>",
        "",
    );
    check(
        "$$x$$\n \na",
        "<p><span class=\"$$\">x</span></p>\n<p>a</p>",
        "",
    );
    check("$$x$$\n%%c%%", "<p><span class=\"$$\">x</span></p>", "");
}

/// All of it has its true place. Obsidian has what is in its first line too far at the front, which is difference 14 of docs/obsidian-differences.md.
#[test]
fn what_is_found_in_a_comment_that_is_a_block() {
    check("%%[[a]]", "", "[[a]]=a@2-7");
    check("%% [[a]]", "", "[[a]]=a@3-8");
    check("%%x [[a]]", "", "[[a]]=a@4-9");
    check("   %%[[a]]", "", "[[a]]=a@5-10");
    check("%%![[a]]", "", "![[a]]=a@2-8");
    check("%%#a", "", "#a@2-4");
    check("%%[^1]", "", "(^1)@2-6");
    check(
        "%%^[x]",
        "\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">x<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@4-5",
    );
    check("%%[[a]]\n[[b]]", "", "[[a]]=a@2-7, [[b]]=b@8-13");
    check("%%[[a]]\n\n%%", "", "[[a]]=a@2-7");
    check(
        "x %%[[a]]",
        "<p>x %%<a class=\"internal-link\" href=\"a\" data-href=\"a\">a</a></p>",
        "[[a]]=a@4-9",
    );
    check("%%[[a]]%%", "<p></p>", "[[a]]=a@2-7");
    check(
        "%%x%% [[a]]",
        "<p> <a class=\"internal-link\" href=\"a\" data-href=\"a\">a</a></p>",
        "[[a]]=a@6-11",
    );
    check(
        "- %%[[a]]",
        "<ul>\n<li></li>\n</ul>",
        "[[a]]=a@4-9, item@0-9",
    );
    check("> %%[[a]]", "<blockquote>\n</blockquote>", "[[a]]=a@4-9");
    check(
        "- x %%[[a]]\n\n[[b]]",
        "<ul>\n<li>x %%<a class=\"internal-link\" href=\"a\" data-href=\"a\">a</a></li>\n</ul>\n<p><a class=\"internal-link\" href=\"b\" data-href=\"b\">b</a></p>",
        "[[a]]=a@6-11, [[b]]=b@13-18, item@0-11",
    );
    check(
        "%%\n^[#a] #b\n%%",
        "\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"tag\" href=\"#a\">#a</a><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "#b@9-11, #a@5-7, [inline0:@5-7",
    );
}

/// They go by their labels, and have a second list.
#[test]
fn references_in_footnotes_with_their_text() {
    check(
        "^[[^1]]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@2-6",
    );
    check(
        "^[[^A]]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-a\"><a href=\"#fn-a\">A</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@2-6",
    );
    check(
        "^[[^1][^1]]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@2-10",
    );
    check(
        "^[[x [^1]](b)]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a href=\"b\" data-href=\"b\" class=\"internal-link\">x <sup id=\"fnref-1\"></sup></a><a href=\"#fn-1\">1</a><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[x [^1]](b)=x @2-13, [inline0:@2-13",
    );
    check(
        "^[[^1]]\n\n[^1]: d",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">d<a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-6, 1:@9-16",
    );
    check(
        "^[[^1]] [^1]\n\n[^1]: d",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> <sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"1\">2</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\"><p>d<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a></p></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">d<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "(^1)@8-12, [inline0:@2-6, 1:@14-21",
    );
    check(
        "^[a [^1]] b [^1] c ^[d]\n\n[^1]: e",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> b <sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"1\">2</a></sup> c <sup data-footnote-id=\"fnref-3\" id=\"fnref-3\"><a class=\"footnote-link\" href=\"#fn-3\" data-footref=\"[inline2\">3</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">a <sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\"><p>e<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a></p></li>\n<li data-footnote-id=\"fn-3\" id=\"fn-3\">d<a class=\"footnote-backref footnote-link\" href=\"#fnref-3\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">e<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "(^1)@12-16, [inline0:@2-8, [inline2:@21-22, 1:@25-32",
    );
    check(
        "^[[^A]]\n\n[^a]: d",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-a\"><a href=\"#fn-a\">A</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-a\">d<a href=\"#fnref-a\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-6, a:@9-16",
    );
    check(
        "^[[^1]]\n\n[^1]: d [^2]\n[^2]: e",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\"><p>e<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a></p></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">d <sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"2\">2</a></sup><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "(^2)@17-21, [inline0:@2-6, 1:@9-21, 2:@22-29",
    );
    check(
        "[^1]\n\n[^1]: d ^[[^2]]\n[^2]: e",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>d <sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"[inline1\">2</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\"><sup id=\"fnref-2\"><a href=\"#fn-2\">2</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-2\">e<a href=\"#fnref-2\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "(^1)@0-4, 1:@6-21, [inline1:@16-20, 2:@22-29",
    );
    check(
        "^[^[^[x]]]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\"><sup id=\"fnref-2\"><a href=\"#fn-2\">2</a></sup><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-9",
    );
    check(
        "^[a ^[[^1]] b]\n\n[^1]: d",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">a <sup id=\"fnref-2\"><a href=\"#fn-2\">2</a></sup> b<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-2\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a href=\"#fnref-2\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-13, 1:@16-23",
    );
    check(
        "^[[a ^[x]](b)]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a href=\"b\" data-href=\"b\" class=\"internal-link\">a <sup id=\"fnref-1\"></sup></a><a href=\"#fn-1\">1</a><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">x<a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[a ^[x]](b)=a x@2-13, [inline0:@2-13",
    );
    check(
        "^[^[a]]\n\n[^01]: c",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">a<a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-6, 01:@9-17",
    );
    check(
        "^[^[a]]\n\n[^1]: c\n[^2]: d",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-3\"><a href=\"#fn-3\">3</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-3\">a<a href=\"#fnref-3\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-6, 1:@9-16, 2:@17-24",
    );
    check(
        "^[[^1]]\n\n[^1]: a\n[^1]: b",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">a<a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-6, 1:@9-16, 1:@17-24",
    );
    check(
        "^[[^é b]]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">[^é b]<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@2-8",
    );
    check(
        "^[[^<b>]]\n\n[^<b>]: x",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-&lt;b&gt;\"><a href=\"#fn-&lt;b&gt;\">&lt;b&gt;</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-&lt;b&gt;\">x<a href=\"#fnref-%3Cb%3E\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "[inline0:@2-8, <b>:@11-20",
    );
    check(
        "^[[^1] [^2]] [^2]\n\n[^1]: d\n[^2]: e",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> <sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"2\">2</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup> <sup id=\"fnref-2\"><a href=\"#fn-2\">2</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\"><p>e<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a></p></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">d<a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n<li id=\"fn-2\">e<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a><a href=\"#fnref-2\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "(^2)@13-17, [inline0:@2-11, 1:@19-26, 2:@27-34",
    );
    check(
        "^[[^1]] [^2]\n\n[^2]: d\n[^1]: e",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> <sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"2\">2</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\"><p>d<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩︎</a></p></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">e<a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></li>\n</ol>\n</div>",
        "(^2)@8-12, [inline0:@2-6, 2:@14-21, 1:@22-29",
    );
}

#[test]
fn wikilinks_that_start_with_a_bracket() {
    check(
        "[[]]]",
        "<p><a class=\"internal-link\" href=\"]\" data-href=\"]\">]</a></p>",
        "[[]]]=]@0-5",
    );
    check(
        "[[]]]]",
        "<p><a class=\"internal-link\" href=\"]\" data-href=\"]\">]</a>]</p>",
        "[[]]]=]@0-5",
    );
    check(
        "[[]]]a",
        "<p><a class=\"internal-link\" href=\"]\" data-href=\"]\">]</a>a</p>",
        "[[]]]=]@0-5",
    );
    check(
        "![[]]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"]\" alt=\"]\">“]” is not created yet. Click to create.</span></p>",
        "![[]]]=]@0-6",
    );
    check(
        "[[]b]]]",
        "<p><a class=\"internal-link\" href=\"]b\" data-href=\"]b\">]b</a>]</p>",
        "[[]b]]=]b@0-6",
    );
    check(
        "[[a]]]",
        "<p><a class=\"internal-link\" href=\"a\" data-href=\"a\">a</a>]</p>",
        "[[a]]=a@0-5",
    );
    check(
        "[[[]]]",
        "<p><a class=\"internal-link\" href=\"[\" data-href=\"[\">[</a>]</p>",
        "[[[]]=[@0-5",
    );
    check(
        "[[a|b]]]",
        "<p><a class=\"internal-link\" href=\"a\" data-href=\"a\" aria-label=\"a\" data-tooltip-position=\"top\">b</a>]</p>",
        "[[a|b]]=b@0-7",
    );
    check(
        "[[|]]]",
        "<p><a class=\"internal-link\" href=\"|\" data-href=\"|\">|</a>]</p>",
        "[[|]]=|@0-5",
    );
    check(
        "[[]]](b)",
        "<p><a class=\"internal-link\" href=\"]\" data-href=\"]\">]</a>(b)</p>",
        "[[]]]=]@0-5",
    );
}

/// A task without a paragraph ends with its last block.
#[test]
fn ends_of_items() {
    check(
        "- [x] # a\n\n- z",
        "<ul class=\"contains-task-list\">\n<li class=\"task-list-item is-checked\" data-task=\"x\">\n<input class=\"task-list-item-checkbox\" type=\"checkbox\" checked=\"\">\n<h1 data-heading=\"a\">a</h1>\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-9, item@11-14",
    );
    check(
        "- # a\n\n- z",
        "<ul>\n<li>\n<h1 data-heading=\"a\">a</h1>\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-6, item@7-10",
    );
    check(
        "- [x] > a\n\n- z",
        "<ul class=\"contains-task-list\">\n<li class=\"task-list-item is-checked\" data-task=\"x\">\n<input class=\"task-list-item-checkbox\" type=\"checkbox\" checked=\"\">\n<blockquote>\n<p>a</p>\n</blockquote>\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-9, item@11-14",
    );
    check(
        "- > a\n\n- z",
        "<ul>\n<li>\n<blockquote>\n<p>a</p>\n</blockquote>\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-6, item@7-10",
    );
    check(
        "- [x] ***\n\n- z",
        "<ul class=\"contains-task-list\">\n<li class=\"task-list-item is-checked\" data-task=\"x\">\n<input class=\"task-list-item-checkbox\" type=\"checkbox\" checked=\"\">\n<hr>\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-9, item@11-14",
    );
    check(
        "- [x] a\n\n- z",
        "<ul class=\"contains-task-list\">\n<li class=\"task-list-item is-checked\" data-task=\"x\">\n<p><input class=\"task-list-item-checkbox\" type=\"checkbox\" checked=\"\">a</p>\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-8, item@9-12",
    );
    check(
        "- [x] [a]: b\n\n- z",
        "<ul class=\"contains-task-list\">\n<li class=\"task-list-item is-checked\" data-task=\"x\">\n<input class=\"task-list-item-checkbox\" type=\"checkbox\" checked=\"\">\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-12, item@14-17",
    );
    check(
        "- [x] ```\n\n- z",
        "<ul class=\"contains-task-list\">\n<li class=\"task-list-item is-checked\" data-task=\"x\">\n<input class=\"task-list-item-checkbox\" type=\"checkbox\" checked=\"\">\n<pre><code></code></pre>\n</li>\n<li>\n<p>z</p>\n</li>\n</ul>",
        "item@0-10, item@11-14",
    );
}

#[test]
fn white_space_before_the_list_of_footnotes() {
    check(
        "%%^[a]",
        "\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">a<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@4-5",
    );
    check(
        "%%\n^[a]\n%%",
        "\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">a<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@5-6",
    );
    check(
        "%%^[a]%%\nb",
        "<p>\nb</p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">a<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@4-5",
    );
    check(
        "[a]: b\n[^1]: ^[x]\n[c]: d",
        "\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">x<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "1:@7-17, [inline0:@15-16",
    );
    check(
        "%%^[]%%",
        "<p></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^)@2-5",
    );
    check(
        "---\na: 1\n---\n%%^[a]\n",
        "<pre class=\"frontmatter language-yaml\" style=\"display: none;\"><code class=\"language-yaml is-loaded\">a: 1</code></pre>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">a<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[inline0:@17-18",
    );
}

#[test]
fn texts_of_links_with_images() {
    check(
        "[![h](a)](m)",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\"><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"a\" alt=\"h\">“a” is not created yet. Click to create.</span></a></p>",
        "[![h](a)](m)=a@0-12, ![h](a)=h@1-8",
    );
    check(
        "[![h]](m)",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\">![h]</a></p>",
        "[![h]](m)=h@0-9",
    );
    check(
        "[![h][]](m)",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\">![h][]</a></p>",
        "[![h][]](m)=h@0-11",
    );
    check(
        "[![h]](m)\n\n[h]: z\n\n[x]: https://a.bc",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\"><img src=\"z\" alt=\"h\" referrerpolicy=\"no-referrer\"></a></p>",
        "[![h]](m)=h@0-9",
    );
    check(
        "[![[N#c]]](m)",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\"><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"N#c\" alt=\"N &gt; c\">“N#c” is not created yet. Click to create.</span></a></p>",
        "[![[N#c]]](m)=N#c@0-13, ![[N#c]]=N > c@1-9",
    );
    check(
        "[![[N|b]]](m)",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\"><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"N\" alt=\"b\">“N” is not created yet. Click to create.</span></a></p>",
        "[![[N|b]]](m)=N@0-13, ![[N|b]]=b@1-9",
    );
    check(
        "[![h](https://a.bc)](m)",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\"><img src=\"https://a.bc\" alt=\"h\" referrerpolicy=\"no-referrer\"></a></p>",
        "[![h](https://a.bc)](m)=h@0-23",
    );
    check(
        "[![](a%20b)](m)",
        "<p><a href=\"m\" data-href=\"m\" class=\"internal-link\"><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"a b\">“a b” is not created yet. Click to create.</span></a></p>",
        "[![](a%20b)](m)=a b@0-15, ![](a%20b)=@1-11",
    );
}

#[test]
fn titles_and_texts_of_images_without_white_space_around() {
    check(
        "[x](a \" \")",
        "<p><a href=\"a\" data-href=\"a\" class=\"internal-link\" title=\"\">x</a></p>",
        "[x](a \" \")=x@0-10",
    );
    check(
        "[x](a \"  b  \")",
        "<p><a href=\"a\" data-href=\"a\" class=\"internal-link\" title=\"b\">x</a></p>",
        "[x](a \"  b  \")=x@0-14",
    );
    check(
        "[x](https://a.bc \"\ta\")",
        "<p><a href=\"https://a.bc\" title=\"a\" aria-label=\"https://a.bc\" data-tooltip-position=\"top\">x</a></p>",
        "",
    );
    check(
        "![x](https://a.bc \" \")",
        "<p><img src=\"https://a.bc\" alt=\"x\" title=\"\" referrerpolicy=\"no-referrer\"></p>",
        "",
    );
    check(
        "![x](https://a.bc \"  b  \")",
        "<p><img src=\"https://a.bc\" alt=\"x\" title=\"b\" referrerpolicy=\"no-referrer\"></p>",
        "",
    );
    check(
        "![ ](https://a.bc)",
        "<p><img src=\"https://a.bc\" alt=\"\" referrerpolicy=\"no-referrer\"></p>",
        "",
    );
    check(
        "![  a ](https://a.bc)",
        "<p><img src=\"https://a.bc\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        "",
    );
    check(
        "![ a|100](https://a.bc)",
        "<p><img src=\"https://a.bc\" alt=\"a\" width=\"100\" referrerpolicy=\"no-referrer\"></p>",
        "",
    );
}

#[test]
fn addresses_with_a_colon_in_the_vault() {
    check(
        "![x](./a:b)",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"./a:b\" alt=\"x\">“./a:b” is not created yet. Click to create.</span></p>",
        "![x](./a:b)=x@0-11",
    );
    check(
        "![x](../a:b)",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"../a:b\" alt=\"x\">“../a:b” is not created yet. Click to create.</span></p>",
        "![x](../a:b)=x@0-12",
    );
    check(
        "![x](./https://a.bc)",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty-attachment\" src=\"./https://a.bc\" alt=\"x\">“./https://a.bc” could not be found.</span></p>",
        "![x](./https://a.bc)=x@0-20",
    );
    check(
        "![x](.a:b)",
        "<p><img src=\".a:b\" alt=\"x\" referrerpolicy=\"no-referrer\"></p>",
        "",
    );
    check(
        "![x](.:a)",
        "<p><img src=\".:a\" alt=\"x\" referrerpolicy=\"no-referrer\"></p>",
        "",
    );
    check(
        "![x](./a#b:c)",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"./a#b:c\" alt=\"x\">“./a#b:c” is not created yet. Click to create.</span></p>",
        "![x](./a#b:c)=x@0-13",
    );
    check(
        "[x](./a:b)",
        "<p><a href=\"./a:b\" data-href=\"./a:b\" class=\"internal-link\">x</a></p>",
        "[x](./a:b)=x@0-10",
    );
    check(
        "[x](a:b)",
        "<p><a href=\"a:b\" aria-label=\"a:b\" data-tooltip-position=\"top\">x</a></p>",
        "",
    );
}

#[test]
fn names_that_start_with_a_dot() {
    check(
        "![[.png]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\".png\" alt=\".png\">“.png” is not created yet. Click to create.</span></p>",
        "![[.png]]=.png@0-9",
    );
    check(
        "![[.a.png]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty-attachment\" src=\".a.png\" alt=\".a.png\">“.a.png” could not be found.</span></p>",
        "![[.a.png]]=.a.png@0-11",
    );
    check(
        "![[..png]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty-attachment\" src=\"..png\" alt=\"..png\">“..png” could not be found.</span></p>",
        "![[..png]]=..png@0-10",
    );
    check(
        "![[.png#b]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\".png#b\" alt=\".png &gt; b\">“.png#b” is not created yet. Click to create.</span></p>",
        "![[.png#b]]=.png > b@0-11",
    );
    check(
        "![x](<.2>)",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\".2\" alt=\"x\">“.2” is not created yet. Click to create.</span></p>",
        "![x](<.2>)=x@0-10",
    );
    check(
        "![[.md]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\".md\" alt=\".md\">“.md” is not created yet. Click to create.</span></p>",
        "![[.md]]=.md@0-8",
    );
}

#[test]
fn ids_in_a_list_of_a_footnote() {
    check("[^1]: - b ^a", "", "1:@0-12, item@6-12, ^a@0-12");
    check(
        "- [^1]: - b ^a",
        "<ul>\n<li></li>\n</ul>",
        "1:@2-14, item@0-14, item@8-14, ^a@8-14",
    );
    check(
        "[^1]\n\n> - [^1]: - b ^a",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n<blockquote>\n<ul>\n<li></li>\n</ul>\n</blockquote>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><ul>\n<li>b </li>\n</ul><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@10-22, item@8-22, item@16-22, ^a@6-22, ^a@22-22",
    );
}

#[test]
fn labels_with_white_space_around() {
    check(
        "[^\u{a0}1]",
        "<p><sup><a class=\"footnote-link\" data-footref=\"1\">&nbsp;1</a></sup></p>",
        "(^\u{a0}1)@0-5",
    );
    check(
        "[^1\u{a0}]",
        "<p><sup><a class=\"footnote-link\" data-footref=\"1\">1&nbsp;</a></sup></p>",
        "(^1\u{a0})@0-5",
    );
    check(
        "[^\u{3000}a]",
        "<p><sup><a class=\"footnote-link\" data-footref=\"a\">\u{3000}a</a></sup></p>",
        "(^\u{3000}a)@0-5",
    );
    check(
        "[^\u{feff}a]",
        "<p><sup><a class=\"footnote-link\" data-footref=\"a\">\u{feff}a</a></sup></p>",
        "(^\u{feff}a)@0-5",
    );
    check(
        "[^\u{3000}a]\n\n[^a]: b",
        "<p><sup><a class=\"footnote-link\" data-footref=\"a\">\u{3000}a</a></sup></p>",
        "(^\u{3000}a)@0-5, a:@7-14",
    );
}

/// Without strict line breaks, it loses its white space at the start, like any node there.
#[test]
fn maths_behind_a_line_break() {
    assert_eq!(
        page("a\n$$ x $$", false),
        "<p>a<br>\n<span class=\"$$\">x </span></p>"
    );
    assert_eq!(
        page("a  \n$$ x $$", false),
        "<p>a<br>\n<span class=\"$$\">x </span></p>"
    );
    assert_eq!(
        page("a\n$$\tx$$", false),
        "<p>a<br>\n<span class=\"$$\">x</span></p>"
    );
    assert_eq!(
        page("a\n$$ $$ b", false),
        "<p>a<br>\n<span class=\"$$\"></span> b</p>"
    );
    assert_eq!(
        page("a\n $$ x $$", false),
        "<p>a<br>\n<span class=\"$$\"> x </span></p>"
    );
    assert_eq!(
        page("a\n*$$ x $$*", false),
        "<p>a<br>\n<em><span class=\"$$\"> x </span></em></p>"
    );
    assert_eq!(
        page("a\n%%c%%$$ x $$", false),
        "<p>a<br>\n<span class=\"$$\"> x </span></p>"
    );
    assert_eq!(
        page("a\n$$\u{a0}x$$", false),
        "<p>a<br>\n<span class=\"$$\">x</span></p>"
    );
}

#[test]
fn texts_of_links_that_end_with_a_line_ending() {
    check(
        "[a\n](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">a\n</a></p>",
        "[a\n](b)=a@0-7",
    );
    check(
        "[a  \n](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">a<br>\n</a></p>",
        "[a  \n](b)=a@0-9",
    );
    check(
        "[\n](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">\n</a></p>",
        "[\n](b)=@0-6",
    );
    check(
        "[\\\n](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\"><br>\n</a></p>",
        "[\\\n](b)=@0-7",
    );
    check(
        "[*a*\n](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\"><em>a</em>\n</a></p>",
        "[*a*\n](b)=a@0-9",
    );
    check(
        "[\na](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">\na</a></p>",
        "[\na](b)=\na@0-7",
    );
    check(
        "[a\n b](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">a\nb</a></p>",
        "[a\n b](b)=a\n b@0-9",
    );
    check(
        "[ a ](b)",
        "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\"> a </a></p>",
        "[ a ](b)= a @0-8",
    );
}

#[test]
fn places_behind_a_character_of_two_units() {
    check("%%🙂 #a", "", "#a@5-7");
    check("%%🙂[[a]]", "", "[[a]]=a@4-9");
    check("  %%🙂[[a]]", "", "[[a]]=a@6-11");
    check(" %%🙂[[a]]", "", "[[a]]=a@5-10");
}

/// A text loses its white space also as the first of what is in the next node, but no further in.
#[test]
fn first_nodes_behind_a_line_break() {
    assert_eq!(page("a\n_ b_", false), "<p>a<br>\n<em>b</em></p>");
    assert_eq!(
        page("a\n[ b](c)", false),
        "<p>a<br>\n<a href=\"c\" data-href=\"c\" class=\"internal-link\">b</a></p>"
    );
    assert_eq!(page("a\n*&nbsp;b*", false), "<p>a<br>\n<em>b</em></p>");
    assert_eq!(
        page("a\n*** b***", false),
        "<p>a<br>\n<strong><em> b</em></strong></p>"
    );
    assert_eq!(
        page("a\n==_ b_==", false),
        "<p>a<br>\n<mark data-highlight=\"\"><em> b</em></mark></p>"
    );
    assert_eq!(
        page("a\n*` b`*", false),
        "<p>a<br>\n<em><code> b</code></em></p>"
    );
    assert_eq!(
        page("a\n*[ b](c)*", false),
        "<p>a<br>\n<em><a href=\"c\" data-href=\"c\" class=\"internal-link\"> b</a></em></p>"
    );
    assert_eq!(
        page("a\n[* b*](c)", false),
        "<p>a<br>\n<a href=\"c\" data-href=\"c\" class=\"internal-link\"><em> b</em></a></p>"
    );
    assert_eq!(page("a\n*\u{a0}b*", false), "<p>a<br>\n<em>b</em></p>");
    assert_eq!(
        page("a\n***\u{a0}b***", false),
        "<p>a<br>\n<strong><em>&nbsp;b</em></strong></p>"
    );
    assert_eq!(page("a\n*%%c%% b*", false), "<p>a<br>\n<em>b</em></p>");
}

#[test]
fn texts_of_links_without_spaces_at_line_endings() {
    check(
        "[a \nb](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\">a\nb</a></p>",
        "[a \nb](c)=a\nb@0-9",
    );
    check(
        "[a\t\nb](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\">a\nb</a></p>",
        "[a\t\nb](c)=a\t\nb@0-9",
    );
    check(
        "[ \nb](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\">\nb</a></p>",
        "[ \nb](c)=\nb@0-8",
    );
    check(
        "[a \n ](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\">a\n</a></p>",
        "[a \n ](c)=a\n @0-9",
    );
    check(
        "[*a \nb*](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\"><em>a\nb</em></a></p>",
        "[*a \nb*](c)=a\nb@0-11",
    );
}

#[test]
fn texts_of_links_without_the_size_of_images() {
    check(
        "[![x|100](https://a.bc)](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\"><img src=\"https://a.bc\" alt=\"x\" width=\"100\" referrerpolicy=\"no-referrer\"></a></p>",
        "[![x|100](https://a.bc)](c)=x@0-27",
    );
    check(
        "[![100](https://a.bc)](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\"><img src=\"https://a.bc\" alt=\"\" width=\"100\" referrerpolicy=\"no-referrer\"></a></p>",
        "[![100](https://a.bc)](c)=@0-25",
    );
    check(
        "[![x|y](https://a.bc)](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\"><img src=\"https://a.bc\" alt=\"x|y\" referrerpolicy=\"no-referrer\"></a></p>",
        "[![x|y](https://a.bc)](c)=x|y@0-25",
    );
    check(
        "[![x |100](https://a.bc)](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\"><img src=\"https://a.bc\" alt=\"x\" width=\"100\" referrerpolicy=\"no-referrer\"></a></p>",
        "[![x |100](https://a.bc)](c)=x @0-28",
    );
    check(
        "[![x|100][d]](c)\n\n[d]: b",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\"><img src=\"b\" alt=\"x\" width=\"100\" referrerpolicy=\"no-referrer\"></a></p>",
        "[![x|100][d]](c)=x@0-16",
    );
    check(
        "[![x|100]](c)",
        "<p><a href=\"c\" data-href=\"c\" class=\"internal-link\">![x|100]</a></p>",
        "[![x|100]](c)=x@0-13",
    );
}

#[test]
fn ends_of_names_that_are_digits() {
    check(
        "![[a.5]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"a.5\" alt=\"a.5\">“a.5” is not created yet. Click to create.</span></p>",
        "![[a.5]]=a.5@0-8",
    );
    check(
        "![[b 2.5]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"b 2.5\" alt=\"b 2.5\">“b 2.5” is not created yet. Click to create.</span></p>",
        "![[b 2.5]]=b 2.5@0-10",
    );
    check(
        "![[a.5b]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty-attachment\" src=\"a.5b\" alt=\"a.5b\">“a.5b” could not be found.</span></p>",
        "![[a.5b]]=a.5b@0-9",
    );
    check(
        "![[a.0x]]",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty-attachment\" src=\"a.0x\" alt=\"a.0x\">“a.0x” could not be found.</span></p>",
        "![[a.0x]]=a.0x@0-9",
    );
    check(
        "![x](a.5)",
        "<p><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"a.5\" alt=\"x\">“a.5” is not created yet. Click to create.</span></p>",
        "![x](a.5)=x@0-9",
    );
}

#[test]
fn lines_of_a_definition_of_a_footnote() {
    check(
        "[^1]\n\n[^1]:\nb",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n<p>b</p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-11",
    );
    check(
        "[^1]\n\n[^1]: \nb",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>b<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-14",
    );
    check(
        "[^1]\n\n[^1]:\n\n    b",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>b<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-18",
    );
    check(
        "[^1]\n\n[^1]:\n    ",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-11",
    );
    check(
        "[^1]\n\n[^1]:\n\t ",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-14",
    );
    check(
        "[^1]\n\n[^1]: b\n    \nc",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n<p>c</p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>b<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-13",
    );
    check(
        "[^1]\n\n[^1]: b\n     \nc",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>b</p><p>c<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-21",
    );
    check(
        "[^1]\n\n[^1]: b\n\u{a0}\nc",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>b</p><p>&nbsp;\nc<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-17",
    );
    check(
        "[^1]\n\n[^1]: b\n     \n",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>b<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-19",
    );
    check(
        "[^1]\n\n[^1]:```\n    a",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><pre><code>a\n</code></pre><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-20",
    );
    check(
        "[^1]\n\n[^1]: ```\n    a\n",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><pre><code>a\n\n</code></pre><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-21",
    );
}

#[test]
fn tables_below_a_definition_of_a_footnote() {
    check(
        "[^1]\n\n[^1]:\na|b\n-|-",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n<table>\n<thead>\n<tr>\n<th>a</th>\n<th>b</th>\n</tr>\n</thead>\n</table>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "(^1)@0-4, 1:@6-11",
    );
    check(
        "[^1]\n\n[^1]:a\n |\n|-|",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>a\n|\n|-|<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-19",
    );
    check(
        "[^1]\n\n[^1]: a\n  |a|\n|-|",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n<table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n</table>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>a<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-13",
    );
    check(
        "[^1]\n\n[^1]: a\n ||\n|-|",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n<table>\n<thead>\n<tr>\n<th></th>\n</tr>\n</thead>\n</table>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>a<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></p></li>",
        "(^1)@0-4, 1:@6-13",
    );
}

#[test]
fn links_beside_a_refused_reference() {
    check("[a][^1](u)", "<p>[a][^1](u)</p>", "");
    check("[a][^1]()", "<p>[a][^1]()</p>", "");
    check("[a][^](u)", "<p>[a][^](u)</p>", "");
    check(
        "[a] [^1](u)",
        "<p>[a] <a href=\"u\" data-href=\"u\" class=\"internal-link\"></a></p>",
        "[^1](u)=@4-11, ^1@0-11",
    );
    check(
        "^[`](b)",
        "<p>^<a href=\"b\" data-href=\"b\" class=\"internal-link\">`</a></p>",
        "[`](b)=`@1-7",
    );
    check("^[`a]", "<p>^[`a]</p>", "");
    check("^[`] c`", "<p>^[`] c`</p>", "");
}

#[test]
fn what_is_in_footnotes_with_their_text_comes_last() {
    check(
        "^[[[a]]] [[b]]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> <a class=\"internal-link\" href=\"b\" data-href=\"b\">b</a></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"internal-link\" href=\"a\" data-href=\"a\">a</a><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "[[b]]=b@9-14, [[a]]=a@2-7, [inline0:@2-7",
    );
    check(
        "^[#a] #b",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> <a class=\"tag\" href=\"#b\">#b</a></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"tag\" href=\"#a\">#a</a><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "#b@6-8, #a@2-4, [inline0:@2-4",
    );
    check(
        "^[![[a]]] ![[b]]",
        "<p><sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> <span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"b\" alt=\"b\">“b” is not created yet. Click to create.</span></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"a\" alt=\"a\">“a” is not created yet. Click to create.</span><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩︎</a></li>",
        "![[b]]=b@10-16, ![[a]]=a@2-8, [inline0:@2-8",
    );
}

#[test]
fn directions_of_cells_with_embeds() {
    check(
        "|![[a.pdf]]|\n|-|",
        "<table>\n<thead>\n<tr>\n<th dir=\"ltr\"><span class=\"internal-embed is-loaded file-embed mod-empty-attachment\" src=\"a.pdf\" alt=\"a.pdf\">“a.pdf” could not be found.</span></th>\n</tr>\n</thead>\n</table>",
        "![[a.pdf]]=a.pdf@1-11",
    );
    check(
        "|![[1]]|\n|-|",
        "<table>\n<thead>\n<tr>\n<th><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"1\" alt=\"1\" width=\"1\">“1” is not created yet. Click to create.</span></th>\n</tr>\n</thead>\n</table>",
        "![[1]]=1@1-7",
    );
    check(
        "|![[N\\|\u{5d0}]]|\n|-|",
        "<table>\n<thead>\n<tr>\n<th dir=\"rtl\"><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"N\" alt=\"\u{5d0}\">“N” is not created yet. Click to create.</span></th>\n</tr>\n</thead>\n</table>",
        "![[N\\|\u{5d0}]]=\u{5d0}@1-10",
    );
    check(
        "|![\u{5d0}](a)|\n|-|",
        "<table>\n<thead>\n<tr>\n<th><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"a\" alt=\"\u{5d0}\">“a” is not created yet. Click to create.</span></th>\n</tr>\n</thead>\n</table>",
        "![\u{5d0}](a)=\u{5d0}@1-8",
    );
    check(
        "|![[N\\|100]]|\n|-|",
        "<table>\n<thead>\n<tr>\n<th><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"N\" alt=\"N\" width=\"100\">“N” is not created yet. Click to create.</span></th>\n</tr>\n</thead>\n</table>",
        "![[N\\|100]]=100@1-12",
    );
    check(
        "|![[a]] \u{5d0}|\n|-|",
        "<table>\n<thead>\n<tr>\n<th dir=\"ltr\"><span class=\"internal-embed is-loaded file-embed mod-empty\" src=\"a\" alt=\"a\">“a” is not created yet. Click to create.</span> \u{5d0}</th>\n</tr>\n</thead>\n</table>",
        "![[a]]=a@1-7",
    );
    check(
        "|![x](https://a.bc) \u{5d0}|\n|-|",
        "<table>\n<thead>\n<tr>\n<th dir=\"rtl\"><img src=\"https://a.bc\" alt=\"x\" referrerpolicy=\"no-referrer\"> \u{5d0}</th>\n</tr>\n</thead>\n</table>",
        "",
    );
}

/// And so has the metadata. Obsidian's places there are wrong, and whoever changes the note needs the right ones.
#[test]
fn the_tree_has_the_true_places_in_a_comment() {
    let note_of = |source: &str, kind: Kind| {
        let note = parse(source).unwrap();
        let found = note.walk().find(|id| note.kind(*id) == kind).unwrap();
        note.source(found).to_string()
    };
    let original = |source: &str| {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        metadata.links.first().unwrap().original.to_string()
    };
    for source in ["%%[[a]]", "  %% x [[a]] b", "> %%x\n> [[a]]"] {
        assert_eq!(note_of(source, Kind::Wikilink), "[[a]]", "{source:?}");
        assert_eq!(original(source), "[[a]]", "{source:?}");
    }
    assert_eq!(note_of("%%#a", Kind::Tag), "#a");
}

/// Right below the title of a callout that is in something else, Obsidian's places are wrong, or below zero. Here they are the
/// true ones, as decided: the design says why.
#[test]
fn places_below_the_title_of_a_callout_in_something() {
    for source in [
        ">>[!a] a\n[[l]]",
        ">>[!a] a\n>[[l]]",
        ">>[!a] a\n>>[[l]]",
        "- >[!a] a\n  >[[l]]",
    ] {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        let link = metadata.links.first().unwrap();
        assert_eq!(link.original, "[[l]]", "{source:?}");
        let start = source.find("[[l").unwrap();
        assert_eq!(link.position.start.byte as usize, start, "{source:?}");
    }
}

/// A comment right behind the opening marks is nothing, so a line ending or a space can follow.
#[test]
fn a_comment_is_the_first_in_emphasis() {
    check("*%%c%%\na*", "<p><em>\na</em></p>", "");
    check("***%%c%%\na***", "<p><strong><em>\na</em></strong></p>", "");
    check("x\n** a**", "<p>x\n<strong> a</strong></p>", "");
    for (source, expected) in [
        ("*%%c%%\na*", "<p><em><br>\na</em></p>"),
        ("***%%c%%\na***", "<p><strong><em><br>\na</em></strong></p>"),
        ("x\n*%%c%% a*", "<p>x<br>\n<em>a</em></p>"),
        ("x\n** a**", "<p>x<br>\n<strong>a</strong></p>"),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// A text of the properties that is a link, with where it leads and its text. Nothing in it is an escape or a mark.
#[test]
fn links_in_the_properties() {
    for (value, expected) in [
        ("[a](b) [c](d)", Some(("b)", "a"))),
        ("[a](b) and [c](d)", Some(("d", "a](b) and [c"))),
        ("[a](b c d)", None),
        ("[a](b  c)", Some(("b", "a"))),
        ("[*x*](a)", Some(("a", "*x*"))),
        ("[a]b](c)", Some(("c", "a]b"))),
        ("[a\\u2028b](c)", None),
        ("[a\\u2029b](c)", None),
        ("[a](c\\u2028d)", Some(("c", "a"))),
        ("[[a]](b)", Some(("b", "[a]"))),
        ("[](a(b)", Some(("a(b", ""))),
        ("[a]()", None),
        ("[a]( b)", Some(("b", "a"))),
        ("[a](b%zz(d)", Some(("b%zz(d", "a"))),
        ("[a](b%20c(d)", Some(("b c(d", "a"))),
        ("[a](<b c)", Some(("<b", "a"))),
        ("[a](https://x.y(z)", None),
        ("[&amp;](b(c)", Some(("b(c", "&amp;"))),
        ("[a](b\\nc)", Some(("b", "a"))),
        ("[a\\nb](c(d)", None),
        ("[a](<b>c)", Some(("<b>c", "a"))),
        ("[a](<b> c)", Some(("b", "a"))),
        ("[a](b \\\"c d\\\")", Some(("b", "a"))),
        ("[a](b (c d))", Some(("b", "a"))),
        ("[a](b \\\"c d)", None),
        ("[a](b \\\"c\\\" d)", None),
        ("[a](b \\\"c \\\"d\\\")", None),
        ("[a](b\\\"c d\\\")", None),
        ("[a](<b c> \\\"d e\\\")", Some(("b c", "a"))),
        ("[a](<>)", None),
        ("[a](b c](d)", Some(("b", "a"))),
        ("[a](b (c)", Some(("b", "a"))),
        ("[a](\\\"b\\\")", None),
        ("[[a]] [[b]]", Some(("a]] [[b", "a]] [[b"))),
        ("[[a[[b]]", Some(("a[[b", "a[[b"))),
        ("[[a]]b]]", Some(("a]]b", "a]]b"))),
        ("[[a\\nb]]", Some(("a\nb", "a\nb"))),
        ("[[]]", None),
        ("[[]]]", Some(("]", "]"))),
        ("[a](b)\\n", None),
    ] {
        let source = format!("---\na: \"{value}\"\n---\nx");
        let note = parse(&source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        let mut links = metadata.frontmatter_links.iter();
        let found = links.next().map(|it| (&*it.link, &*it.shown));
        assert_eq!(found, expected, "{value:?}");
    }
}

#[test]
fn a_name_that_is_only_an_end_keeps_it() {
    for (source, name) in [("![[.md]]", ".md"), ("![[a.md]]", "a")] {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        assert_eq!(metadata.unresolved_links, [(name.to_string(), 1)]);
    }
}

/// An address that is all of the first text of its link is not said again, without a label. Below a line only without strict
/// line breaks, in which a line has a text of its own.
#[test]
fn labels_of_links_that_start_with_their_address() {
    for (source, has_label) in [
        ("[]()", [false, false]),
        ("[%%c%%]()", [false, false]),
        ("[a:b^[]](a:b)", [false, false]),
        ("[^[]a:b](a:b)", [true, true]),
        ("[`a:b`](a:b)", [true, true]),
        ("[a:b\nc](a:b)", [true, false]),
        ("[a:b  \nc](a:b)", [false, false]),
        ("[*a:b*](a:b)", [true, true]),
        ("[a:b*c*](a:b)", [false, false]),
        ("[*c*a:b](a:b)", [true, true]),
        ("[a%%c%%:b](a:b)", [true, true]),
        ("[%%c%%a:b](a:b)", [false, false]),
        ("[%%c%%`x`]()", [true, true]),
        ("[a:b[c]](a:b)", [true, true]),
        ("[a&#58;b](a:b)", [true, true]),
        ("[a\\:b](a:b)", [true, true]),
        ("[a:b==c==](a:b)", [false, false]),
        ("[[c]a:b](a:b)", [true, true]),
        ("[a:b ![[x]]](a:b)", [true, true]),
        ("[a:b![[x]]](a:b)", [false, false]),
        ("[a:b`c`d](a:b)", [false, false]),
        ("[](a:b)", [true, true]),
        ("[%%c%%](a:b)", [true, true]),
        ("[a:b[c][d]](a:b)", [true, true]),
        ("[a:b[c][]](a:b)", [true, true]),
        ("[a:b\nc&amp;d](a:b)", [true, false]),
        ("[a:b\n&amp;](a:b)", [true, false]),
        ("[a:b\n[c]](a:b)", [true, false]),
        ("[a:b\\*](a:b)", [false, false]),
        ("[a:b&amp;](a:b)", [false, false]),
        ("[a:b?c&d][x]\n\n[x]: a:b?c&d", [false, false]),
        ("[a:b*c*][x]\n\n[x]: a:b", [false, false]),
    ] {
        let label = |strict| page(source, strict).contains(" aria-label=");
        assert_eq!([label(true), label(false)], has_label, "{source:?}");
    }
}

/// The text of a footnote starts at `^[`, also behind a `!`, and no image does.
#[test]
fn a_reference_behind_an_exclamation_mark() {
    for (source, expected) in [
        (
            "![^a][b]\n\n[b]: c",
            "<p>!<sup><a class=\"footnote-link\" data-footref=\"a\">a</a></sup><a href=\"c\" aria-label=\"c\" data-tooltip-position=\"top\">b</a></p>",
        ),
        (
            "![^[a]][b]\n\n[b]: c",
            "<p>!<sup><a class=\"footnote-link\" data-footref=\"[a\">[a</a></sup>]<a href=\"c\" aria-label=\"c\" data-tooltip-position=\"top\">b</a></p>",
        ),
        (
            "![^[a]][]\n\n[^[a]]: c",
            "<p>!<sup><a class=\"footnote-link\" data-footref=\"[a\">[a</a></sup>][]</p>\n<p><sup><a class=\"footnote-link\" data-footref=\"[a\">[a</a></sup>]: c</p>",
        ),
        (
            "![^ a][b]\n\n[b]: c",
            "<p>![^ a]<a href=\"c\" aria-label=\"c\" data-tooltip-position=\"top\">b</a></p>",
        ),
    ] {
        assert_eq!(page(source, true), expected, "{source:?}");
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// A comment that is not shown is still a part of a footnote in the second list.
#[test]
fn comments_below_a_definition_of_a_footnote() {
    for (source, expected) in [
        (
            "a[^1] b^[c[^1]]\n\n[^1]: d\n%%\ne",
            "<p>a<sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup> b<sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"[inline1\">2</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>d</p><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\">c<sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩\u{fe0e}</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">\n<p>d</p>\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></p>\n</li>\n</ol>\n</div>",
        ),
        (
            "a[^1] b^[c[^1]]\n\n[^1]: d\n%%\ne\n%%\n\nf",
            "<p>a<sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup> b<sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"[inline1\">2</a></sup></p>\n<p>f</p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>d</p><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\">c<sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩\u{fe0e}</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">\n<p>d</p>\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></p>\n</li>\n</ol>\n</div>",
        ),
        (
            "a^[b[^1]] c[^1]\n\n[^1]: d\n%%\ne",
            "<p>a<sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup> c<sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"1\">2</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">b<sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\"><p>d</p><a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩\u{fe0e}</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">\n<p>d</p>\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></p>\n</li>\n</ol>\n</div>",
        ),
        (
            "a b^[c[^1]]\n\n[^1]: d\n%%\ne",
            "<p>a b<sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"[inline0\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\">c<sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">\n<p>d</p>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></p>\n</li>\n</ol>\n</div>",
        ),
        (
            "a[^1]\n\n[^1]: d\n%%\ne",
            "<p>a<sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><p>d</p><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a></li>",
        ),
        (
            "a[^1] b^[c[^1]]\n\n[^1]: %%\nd",
            "<p>a<sup data-footnote-id=\"fnref-1\" id=\"fnref-1\"><a class=\"footnote-link\" href=\"#fn-1\" data-footref=\"1\">1</a></sup> b<sup data-footnote-id=\"fnref-2\" id=\"fnref-2\"><a class=\"footnote-link\" href=\"#fn-2\" data-footref=\"[inline1\">2</a></sup></p>\n\n\n|<li data-footnote-id=\"fn-1\" id=\"fn-1\"><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a></li>\n<li data-footnote-id=\"fn-2\" id=\"fn-2\">c<sup id=\"fnref-1\"><a href=\"#fn-1\">1</a></sup><a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">↩\u{fe0e}</a></li>\n<div class=\"footnotes\">\n<hr>\n<ol>\n<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">↩\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></p>\n</li>\n</ol>\n</div>",
        ),
    ] {
        assert_eq!(page(source, true), expected, "{source:?}");
    }
}

/// White space of JavaScript at the end of the name of a language is not in its class.
#[test]
fn languages_that_end_with_white_space() {
    for (source, class) in [
        ("```\u{a0}\nx\n```", "language- language-none is-loaded"),
        (
            "```\u{a0}a\nx\n```",
            "language-&nbsp;a language-none is-loaded",
        ),
        ("```a\u{a0}\nx\n```", "language-a is-loaded"),
        ("```a\u{a0}b\nx\n```", "&nbsp;b language-a is-loaded"),
        (
            "```\u{a0}\u{a0}\nx\n```",
            "language- language-none is-loaded",
        ),
        ("```\u{3000}\nx\n```", "language- language-none is-loaded"),
        (
            "```é\u{a0}b\nx\n```",
            "language-é&nbsp;b language-none is-loaded",
        ),
        ("```é\u{a0}\nx\n```", "language-é language-none is-loaded"),
        (
            "```é\u{3000}b\nx\n```",
            "language-é\u{3000}b language-none is-loaded",
        ),
        ("```\u{feff}\nx\n```", "language- language-none is-loaded"),
        (
            "```é\u{feff}b\nx\n```",
            "language-é\u{feff}b language-none is-loaded",
        ),
        ("```\u{a0} a\nx\n```", "language- language-none is-loaded"),
        (
            "```{\u{a0}}\nx\n```",
            "language-{&nbsp;} language-none is-loaded",
        ),
        (
            "```\u{a0}\u{a0}é\nx\n```",
            "language-&nbsp;&nbsp;é language-none is-loaded",
        ),
    ] {
        let page = page(source, true);
        let code = page.split_once("<code").unwrap().1;
        let found = code
            .split_once("class=\"")
            .map(|(_, rest)| rest.split_once('"').unwrap().0);
        assert_eq!(found.unwrap_or_default(), class, "{source:?}");
    }
}

/// Behind a byte order mark, a `---` starts the document in the properties, and does not end them.
#[test]
fn byte_order_marks_in_the_properties() {
    for (source, expected) in [
        ("---\n\u{feff}---\nb: 2\n---\nx", Some("b")),
        ("---\n\u{feff}---\n:\n---", Some("")),
        ("---\n\u{feff}---\n---\nx", None),
        ("---\n\u{feff}--- \nb: 2\n---\nx", Some("b")),
        ("---\n\u{feff}--- \n:\n---", Some("")),
        ("---\n\u{feff}--- \n---\nx", None),
        ("---\n\u{feff}---\t\nb: 2\n---\nx", Some("b")),
        ("---\n\u{feff}---\t\n:\n---", Some("")),
        ("---\n\u{feff}---\t\n---\nx", None),
        ("---\n\u{feff}--- # c\nb: 2\n---\nx", Some("b")),
        ("---\n\u{feff}--- # c\n:\n---", Some("")),
        ("---\n\u{feff}--- # c\n---\nx", None),
        ("---\n\u{feff}--- a\nb: 2\n---\nx", None),
        ("---\n\u{feff}--- a\n:\n---", None),
        ("---\n\u{feff}--- a\n---\nx", None),
        ("---\n\u{feff}---a\nb: 2\n---\nx", None),
        ("---\n\u{feff}---a\n:\n---", None),
        ("---\n\u{feff}---a\n---\nx", None),
        ("---\n\u{feff} ---\nb: 2\n---\nx", None),
        ("---\n\u{feff} ---\n:\n---", None),
        ("---\n\u{feff} ---\n---\nx", None),
        ("---\n\u{feff}...\nb: 2\n---\nx", None),
        ("---\n\u{feff}...\n:\n---", None),
        ("---\n\u{feff}...\n---\nx", None),
        ("---\n\u{feff}%YAML 1.2\n---\nb: 2\n---\nx", None),
        ("---\n\u{feff}%YAML 1.2\n---\n:\n---", None),
        ("---\n\u{feff}%YAML 1.2\n---\n---\nx", None),
        ("---\n\u{feff}# c\nb: 2\n---\nx", Some("b")),
        ("---\n\u{feff}# c\n:\n---", Some("")),
        ("---\n\u{feff}# c\n---\nx", None),
        ("---\n\u{feff}# c\n---\nb: 2\n---\nx", None),
        ("---\n\u{feff}# c\n---\n:\n---", None),
        ("---\n\u{feff}# c\n---\n---\nx", None),
        ("---\n\u{feff}\n---\nb: 2\n---\nx", None),
        ("---\n\u{feff}\n---\n:\n---", None),
        ("---\n\u{feff}\n---\n---\nx", None),
        ("---\n\u{feff}\nb: 2\n---\nx", Some("b")),
        ("---\n\u{feff}\n:\n---", Some("")),
        ("---\n\u{feff}\n---\nx", None),
        ("---\n\u{feff}\u{feff}---\nb: 2\n---\nx", None),
        ("---\n\u{feff}\u{feff}---\n:\n---", None),
        ("---\n\u{feff}\u{feff}---\n---\nx", None),
        ("---\n\n\u{feff}---\nb: 2\n---\nx", Some("b")),
        ("---\n\n\u{feff}---\n:\n---", Some("")),
        ("---\n\n\u{feff}---\n---\nx", None),
        ("---\n# c\n\u{feff}---\nb: 2\n---\nx", Some("b")),
        ("---\n# c\n\u{feff}---\n:\n---", Some("")),
        ("---\n# c\n\u{feff}---\n---\nx", None),
        ("---\na: 1\n\u{feff}---\nb: 2\n---\nx", None),
        ("---\na: 1\n\u{feff}---\n:\n---", None),
        ("---\na: 1\n\u{feff}---\n---\nx", None),
        ("---\n\u{feff}a: 1\n---\nb: 2\n---\nx", Some("a")),
        ("---\n\u{feff}a: 1\n---\n:\n---", Some("a")),
        ("---\n\u{feff}a: 1\n---\n---\nx", Some("a")),
        ("---\n\u{feff}|\nb: 2\n---\nx", None),
        ("---\n\u{feff}|\n:\n---", None),
        ("---\n\u{feff}|\n---\nx", None),
        ("---\n\u{feff}[a]\nb: 2\n---\nx", None),
        ("---\n\u{feff}[a]\n:\n---", None),
        ("---\n\u{feff}[a]\n---\nx", None),
        (
            "---\n\u{feff}---\nb: \"[[c]]\"\ntags: [d]\naliases: e\n---\nx",
            Some("b,tags,aliases"),
        ),
        ("---\r\n\u{feff}---\r\nb: 2\r\n---\r\nx", Some("b")),
        ("---\n\u{feff}--- [a]\n---\nx", None),
        ("---\n\u{feff}--- {a: 1}\n---\nx", Some("a")),
        ("---\n\u{feff}--- a: 1\n---\nx", None),
        ("---\n\u{feff}--- |\n  a\n---\nx", None),
        ("---\n\u{feff}--- {a: 1,\n  b: 2}\n---\nx", Some("a,b")),
        ("---\n\u{feff}--- &x\na: 1\n---\nx", Some("a")),
        ("---\n\u{feff}--- !!map\na: 1\n---\nx", Some("a")),
        ("---\n\u{feff}--- \"a\"\n---\nx", None),
        ("---\n\u{feff}---\n\n# c\na: 1\n---\nx", Some("a")),
        ("---\n\u{feff}---\n...\n\n---\nx", None),
        ("---\n\u{feff}---\n%A\n---\nx", None),
        ("---\n\u{feff}# c\n\u{feff}---\na: 1\n---\nx", Some("a")),
        ("---\r\u{feff}---\ra: 1\r---\rx", Some("a")),
        ("---\n\n\u{feff}# c\n\u{feff}---\na: 1\n---\nx", Some("a")),
        ("---\n\n\u{feff}\n\u{feff}---\na: 1\n---\nx", Some("a")),
        ("---\n\n\u{feff}# c\na: 1\n---\nx", Some("a")),
        ("---\n\u{feff}---a: 1\n---\nx", Some("---a")),
        ("---\n\u{feff}---a: 1\nb: 2\n---\nx", Some("---a,b")),
    ] {
        assert_eq!(names(source).as_deref(), expected, "{source:?}");
    }
}

/// Lists and mappings in brackets that are names, with comments in them.
#[test]
fn comments_in_names_in_brackets() {
    for (name, expected) in [
        (
            "[a::: # n\n  , b]",
            Some("[\n  {\n      \"a::\": # n\n    },\n  b\n]"),
        ),
        ("[a, b,&! # n:\n  ]", Some("[\n  a,\n  b,\n  &! # n:\n]")),
        (
            "[a: # n\n  , b]",
            Some("[\n  {\n      a: # n\n    },\n  b\n]"),
        ),
        ("[a # n\n  , b]", Some("[\n  a, # n\n  b\n]")),
        ("[a, # n\n  b]", Some("[\n  a, # n\n  b\n]")),
        ("[a, b # n\n  ]", Some("[\n  a,\n  b # n\n]")),
        ("[ # n\n  a]", Some("[\n  # n\n  a\n]")),
        ("{a: 1 # n\n  }", Some("{\n  a: 1 # n\n}")),
        ("{a: # n\n  }", Some("{\n  a: # n\n}")),
        ("[a:: # n\n  ]", Some("[\n  {\n      \"a:\": # n\n    }\n]")),
        ("[a, &x # n\n  ]", Some("[\n  a,\n  &x # n\n]")),
        ("[a, ! # n\n  ]", Some("[\n  a,\n  ! \"\" # n\n]")),
        ("[a, &x # n:\n  ]", Some("[\n  a,\n  &x # n:\n]")),
        ("[a, & # n\n  ]", None),
        ("[a, &! # n\n  ]", Some("[\n  a,\n  &! # n\n]")),
        ("[a, !!str # n\n  ]", Some("[\n  a,\n  !!str \"\" # n\n]")),
        (
            "[a: b # n: c\n  ]",
            Some("[\n  {\n      a: b # n: c\n    }\n]"),
        ),
        ("[a, 'b' # n\n  ]", Some("[\n  a,\n  'b' # n\n]")),
        ("[\"a\" # n\n  , b]", Some("[\n  \"a\", # n\n  b\n]")),
        (
            "[a: 1, # n\n  b: 2]",
            Some("[\n  { a: 1 }, # n\n  { b: 2 }\n]"),
        ),
        (
            "[[a # n\n  ], b]",
            Some("[\n  [\n      a # n\n    ],\n  b\n]"),
        ),
        (
            "[a, {b: c # n\n  }]",
            Some("[\n  a,\n  {\n      b: c # n\n    }\n]"),
        ),
        (
            "[a::: # n\n  ]",
            Some("[\n  {\n      \"a::\": # n\n    }\n]"),
        ),
        ("[a::::, b]", Some("[ { \"a:::\": }, b ]")),
        ("[a:::\n  , b]", Some("[ { \"a::\": }, b ]")),
        ("[a, &!\n  ]", Some("[ a, &!  ]")),
        ("[a, &! ]", Some("[ a, &!  ]")),
        (
            "[a: # n: m\n  , b]",
            Some("[\n  {\n      a: # n: m\n    },\n  b\n]"),
        ),
        ("[a #n\n  ]", Some("[\n  a #n\n]")),
        ("[a, b,&! #\n  ]", Some("[\n  a,\n  b,\n  &! #\n]")),
        ("{a: # n\n  , b: 1}", Some("{\n  a:, # n\n  b: 1\n}")),
        ("{a: &x # n\n  }", Some("{\n  a: &x # n\n}")),
        ("{a: 1 # n\n  , b}", Some("{\n  a: 1, # n\n  b\n}")),
        ("[a: b\n  # n\n  , c]", Some("[\n  { a: b }, # n\n  c\n]")),
        (
            "[a: b # n\n  # m\n  , c]",
            Some("[\n  {\n      a: b # n\n    }, # m\n  c\n]"),
        ),
        (
            "[a: &x # n\n  , c]",
            Some("[\n  {\n      a: &x # n\n    },\n  c\n]"),
        ),
        ("[a: b, # n\n  c]", Some("[\n  { a: b }, # n\n  c\n]")),
        (
            "[a: b # n\n  , c # m\n  ]",
            Some("[\n  {\n      a: b # n\n    },\n  c # m\n]"),
        ),
        (
            "[a: b # n\n  , # m\n  c]",
            Some("[\n  {\n      a: b # n\n    }, # m\n  c\n]"),
        ),
        (
            "[a: \"b\" # n\n  ]",
            Some("[\n  {\n      a: \"b\" # n\n    }\n]"),
        ),
        (
            "[{a: b # n\n  }, c]",
            Some("[\n  {\n      a: b # n\n    },\n  c\n]"),
        ),
        ("{a: b\n  # n\n  }", Some("{ a: b }")),
        ("{a: # n\n  b}", Some("{\n  a:\n    # n\n    b\n}")),
        (
            "[a: # n\n  b]",
            Some("[\n  {\n      a:\n        # n\n        b\n    }\n]"),
        ),
        (
            "[a:\n  # n\n  , b]",
            Some("[\n  {\n      a: # n\n    },\n  b\n]"),
        ),
        (
            "[? a # n\n  : b]",
            Some("[\n  {\n      a:\n        # n\n        b\n    }\n]"),
        ),
        ("[? a: b # n\n  ]", Some("[\n  {\n      a: b # n\n    }\n]")),
        ("{a # n\n  }", Some("{\n  a # n\n}")),
        ("{a # n\n  : b}", Some("{\n  a:\n    # n\n    b\n}")),
        ("[!!map # n\n  ]", Some("[\n  !!map \"\" # n\n]")),
        ("{? a # n\n  }", Some("{\n  a # n\n}")),
        (
            "[[a: b] # n\n  , c]",
            Some("[\n  [ { a: b } ], # n\n  c\n]"),
        ),
        ("[a: b\n  # n\n  ]", Some("[ { a: b } ]")),
    ] {
        let source = format!("---\n? {name}\n: 1\n---\nx");
        assert_eq!(names(&source).as_deref(), expected, "{name:?}");
    }
}

/// Of the properties, if they are ones.
fn names(source: &str) -> Option<String> {
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let properties = metadata.frontmatter?.properties.ok()?;
    let names: Vec<_> = properties
        .iter()
        .filter_map(|(name, _)| name.text())
        .collect();
    Some(names.join(","))
}

/// Behind the text of a reference, `[^a]` is its label, and never leads anywhere. By captures, like all below.
#[test]
fn a_label_that_starts_like_a_footnote() {
    for (source, shown, expected) in [
        (
            "[][^]#a",
            "<p>[][^]<a class=\"tag\" href=\"#a\">#a</a></p>",
            "#a",
        ),
        ("![\u{2009}#a][^]", "<p>![\u{2009}#a][^]</p>", ""),
        (
            "[][^ ]#a",
            "<p>[][^ ]<a class=\"tag\" href=\"#a\">#a</a></p>",
            "#a",
        ),
        (
            "![b][^]#a",
            "<p>![b][^]<a class=\"tag\" href=\"#a\">#a</a></p>",
            "#a",
        ),
        (
            "[#a][^]",
            "<p>[<a class=\"tag\" href=\"#a\">#a</a>][^]</p>",
            "#a",
        ),
        ("![b #a][^c]", "<p>![b #a][^c]</p>", ""),
        ("![b *c* #a][^]", "<p>![b *c* #a][^]</p>", ""),
        ("![b [[c]]][^]", "<p>![b [[c]]][^]</p>", ""),
        (
            "[b][^ a]\n\n[^ a]: c",
            "<p>[b][^ a]</p>\n<p>[^ a]: c</p>",
            "",
        ),
        ("[b [c](d)][^e]", "<p>[b [c](d)][^e]</p>", ""),
        (
            "[b [[c]]][^e]",
            "<p>[b <a class=\"internal-link\" href=\"c\" data-href=\"c\">c</a>][^e]</p>",
            "[[c]]",
        ),
        (
            "[b [^1]][^e]",
            "<p>[b <sup><a class=\"footnote-link\" data-footref=\"1\">1</a></sup>][^e]</p>",
            "(^1)",
        ),
        (
            "[b [c][^d]][^e]",
            "<p>[b [c]<sup><a class=\"footnote-link\" data-footref=\"d\">d</a></sup>][^e]</p>",
            "(^d)",
        ),
        ("[*b*][^e]", "<p>[<em>b</em>][^e]</p>", ""),
        ("[b][^e](c)", "<p>[b][^e](c)</p>", ""),
        (
            "[b][^e][c]\n\n[c]: d",
            "<p>[b][^e]<a href=\"d\" aria-label=\"d\" data-tooltip-position=\"top\">c</a></p>",
            "",
        ),
        (
            "[b][^e][^c]",
            "<p>[b][^e]<sup><a class=\"footnote-link\" data-footref=\"c\">c</a></sup></p>",
            "(^c)",
        ),
        ("![b^[c]][^e]", "<p>![b^[c]][^e]</p>", ""),
        (
            "[^e][b][^c]",
            "<p><sup><a class=\"footnote-link\" data-footref=\"e\">e</a></sup>[b][^c]</p>",
            "(^e)",
        ),
        (
            "[^1][^2]",
            "<p><sup><a class=\"footnote-link\" data-footref=\"1\">1</a></sup><sup><a class=\"footnote-link\" data-footref=\"2\">2</a></sup></p>",
            "(^1), (^2)",
        ),
        ("[b][^e\nf]", "<p>[b][^e\nf]</p>", ""),
    ] {
        assert_eq!(page(source, true), shown, "{source:?}");
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        let mut found: Vec<_> = metadata
            .links
            .iter()
            .map(|it| it.original.to_string())
            .collect();
        found.extend(metadata.embeds.iter().map(|it| it.original.to_string()));
        found.extend(metadata.tags.iter().map(|it| it.tag.to_string()));
        found.extend(
            metadata
                .footnote_references
                .iter()
                .map(|it| format!("(^{})", it.id)),
        );
        assert_eq!(found.join(", "), expected, "{source:?}");
    }
}

/// In a comment that a line ending ends, an id counts at the end of something in it, but not at its own end.
#[test]
fn ids_at_the_end_of_something_in_a_comment() {
    for (source, expected) in [
        ("%%~~^1~~\n", &["1"]),
        ("^a1\n%%~~^a1~~\n", &["a1"]),
        ("%%~~^1~~", &["1"]),
        ("%%*^1*\n", &["1"]),
        ("%%**^1**\nx", &["1"]),
        ("%%==^1==\n", &["1"]),
        ("%%a ~~^1~~\n", &["1"]),
        ("%%~~a ^1~~\n", &["1"]),
        ("%%\n~~^1~~\n", &["1"]),
        ("%%~~^1~~\n%%", &["1"]),
        ("%%`^1`\n", &[]),
        ("%%~~^1~~ b\n", &["1"]),
        ("%%[^1](a)\n", &["1"]),
        ("%%[a ^1](a)\n", &["1"]),
        ("%%~~^1~~\n\nb", &["1"]),
        ("%%^1\n", &[]),
        ("%%a ^1\n", &[]),
        ("%%^[a ^1]\n", &["1"]),
        ("%%a %%b ^1\n", &["1"]),
        ("%%==a== ^1\n", &[]),
        ("%%~~a\n^1~~\nb", &["1"]),
        ("> %%~~^1~~\n> b", &["1"]),
        ("- %%~~^1~~\n- b", &["1"]),
        ("- %%~~^1~~\n  b", &["1"]),
        ("%%[^1][a]\n", &[]),
        ("%%<b>^1</b>\n", &[]),
        ("%%$^1$\n", &[]),
        ("%%~~*^1*~~\n", &["1"]),
        ("%%~~^1~~ ~~^2~~\n", &["2"]),
        ("%%~~^1~~\n\n^2", &["2"]),
        ("- a\n  %%~~^1~~\n", &["1"]),
    ] as [(&str, &[&str]); _]
    {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        let mut ids: Vec<_> = metadata.block_ids.iter().map(|it| it.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids, expected, "{source:?}");
    }
}

/// If one footnote of the second list has more than one part, all in the list have lines of their own.
#[test]
fn lines_in_the_second_list_of_footnotes() {
    for (source, expected) in [
        (
            "[^1]^[[^1]]\n\n[^1]:",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1] ^[[^1]]\n\n[^1]:",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[b[^1]]\n\n[^1]:",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]: ",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]:\n",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]: b",
            "<li id=\"fn-1\">b<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]:",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]][^1]\n\n[^1]:",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]:\n\nb",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]: %%b%%",
            "<li id=\"fn-1\"><a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]: %%\nb",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]: [b]: c",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]: <!-- b -->",
            "<li id=\"fn-1\">\n\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1][^2]]\n\n[^1]:\n[^2]:",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<p><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "a[^2]^[[^1]]\n\n[^1]:\n[^2]: b",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "a[^2]^[[^1]]\n\n[^1]:\n\n[^2]: b",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]:\n",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]:\n\nb",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]:\n[^2]:",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^2]]\n\n[^1]:\n[^2]:",
            "<li id=\"fn-2\"><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1][^2]]\n\n[^1]:\n[^2]:",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n<li id=\"fn-2\"><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: [b]: c",
            "<li id=\"fn-1\">\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: %%\nb",
            "<li id=\"fn-1\">\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: <!-- b -->",
            "<li id=\"fn-1\">\n\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1][^2]]\n\n[^1]:\n\n[^2]:",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n<li id=\"fn-2\"><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^2][^1]]\n\n[^1]:\n[^2]:",
            "<li id=\"fn-2\"><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></li>\n<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "[^1]^[[^2]]\n\n[^1]:\n[^2]:",
            "<li id=\"fn-2\"><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "[^1]^[[^2]]\n\n[^1]: a\n[^2]:",
            "<li id=\"fn-2\"><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]] a\n\n[^1]:",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[b[^1]]\n\n[^1]:",
            "<li id=\"fn-1\"><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1][^2]]\n\n[^1]: b\n[^2]: - c",
            "<li id=\"fn-1\">\n<p>b<a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<ul>\n<li>c</li>\n</ul>\n<p><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1][^2]]\n\n[^1]:\n[^2]: b",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<p>b<a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]^[b]]\n\n[^1]: - c",
            "<li id=\"fn-1\">\n<ul>\n<li>c</li>\n</ul>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<p>b<a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[^[b][^1]]\n\n[^1]: - c",
            "<li id=\"fn-2\">\n<p>b<a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-1\">\n<ul>\n<li>c</li>\n</ul>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^2]^[[^1][^2]^[x]]\n\n[^1]: b\n[^2]:",
            "<li id=\"fn-1\">\n<p>b<a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-3\">\n<p>x<a href=\"#fnref-3\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]^[x]]\n\n[^1]: b",
            "<li id=\"fn-1\">b<a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n<li id=\"fn-2\">x<a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1][^2]]\n\n[^1]: b\n[^2]: c\n\n    d",
            "<li id=\"fn-1\">\n<p>b<a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<p>c</p>\n<p>d<a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1][^2]^[[^1][^2]]\n\n[^1]: b\n[^2]: c\n\n    d",
            "<li id=\"fn-1\">\n<p>b<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<p>c</p>\n<p>d<a class=\"footnote-backref footnote-link\" href=\"#fnref-2\">\u{21a9}\u{fe0e}</a><a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: b\n\n    ^x",
            "<li id=\"fn-1\">\n<p>b</p>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: b\n\n    [c]: d",
            "<li id=\"fn-1\">\n<p>b</p>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: b\n    %%\n    c",
            "<li id=\"fn-1\">\n<p>b</p>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]:\n    b",
            "<li id=\"fn-1\">b<a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: # b",
            "<li id=\"fn-1\">\n<h1 data-heading=\"b\">b</h1>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]]\n\n[^1]: ^x",
            "<li id=\"fn-1\">\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1]^[[^1]]\n\n[^1]: ^x",
            "<li id=\"fn-1\">\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "[^1][^1]^[[^1]]\n\n[^1]: - b",
            "<li id=\"fn-1\">\n<ul>\n<li>b</li>\n</ul>\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1\">\u{21a9}\u{fe0e}</a>\n<a class=\"footnote-backref footnote-link\" href=\"#fnref-1-1\">\u{21a9}\u{fe0e}</a>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1]^[ x ]]\n\n[^1]: - c",
            "<li id=\"fn-1\">\n<ul>\n<li>c</li>\n</ul>\n<p><a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n<li id=\"fn-2\">\n<p> x <a href=\"#fnref-2\" class=\"footnote-backref\">\u{21a9}</a></p>\n</li>\n",
        ),
        (
            "^[[^1][^3]]\n\n[^1]: b",
            "<li id=\"fn-1\">b<a href=\"#fnref-1\" class=\"footnote-backref\">\u{21a9}</a></li>\n",
        ),
    ] {
        let page = page(source, true);
        let list = page.split_once("<hr>\n<ol>\n").unwrap().1;
        let list = list.strip_suffix("</ol>\n</div>");
        assert_eq!(list, Some(expected), "{source:?}");
    }
}

/// After a line break, maths loses its white space at the start, also line endings. By captures, like all below.
#[test]
fn line_endings_in_maths_behind_a_line_break() {
    for (source, expected) in [
        ("b\n$\n$", ["\n", ""]),
        ("$\n$", ["\n", "\n"]),
        ("b $\n$ c", ["\n", "\n"]),
        ("b\n$\na$", ["\na", "a"]),
        ("b\n$a\n$", ["a\n", "a\n"]),
        ("b\n$\na\n$", ["\na\n", "a\n"]),
        ("b\n$\n$ c", ["\n", ""]),
        ("b  \n$\n$", ["", ""]),
        ("b\n*$\n$*", ["\n", "\n"]),
        ("# b\n$\n$", ["\n", "\n"]),
        ("b\n%%c%%$\n$", ["\n", "\n"]),
        ("b\n $\n$", ["\n", "\n"]),
        ("b\n$\n\u{a0}a$", ["\n&amp;nbsp;a", "a"]),
        ("b\n$\n\u{a0}$", ["\n&amp;nbsp;", ""]),
    ] {
        for (strict, expected) in [(true, expected[0]), (false, expected[1])] {
            let page = page(source, strict);
            let maths = page.split_once(" class=\"$\">").unwrap().1;
            assert_eq!(
                maths.split_once("</span>").unwrap().0,
                expected,
                "{source:?}"
            );
        }
    }
}

/// With a line below that makes a heading or a table of it, a line that opens a comment is not in the definition above.
#[test]
fn comments_that_could_be_headings_below_a_footnote() {
    for (source, end, sections) in [
        ("[^1]:%\n%%\n-", 6, "comment"),
        ("[^1]:%\n%%\n- a", 9, "list"),
        ("[^1]:a\n%%\n-", 6, "comment"),
        ("[^1]: a\n%%\n- b", 10, "list"),
        ("[^1]: a\n%%\n\n- b", 10, "list"),
        ("[^1]: a\n%%\nb", 12, ""),
        ("[^1]: %\n%%\n-", 7, "comment"),
        ("[^1]:\n%%\n- b", 5, "comment"),
        ("[^1]: a\n%%\n    - b", 18, ""),
        ("[^1]: a\n%%\n%%\n- b", 13, "list"),
        ("[^1]: a\n%% %%\n- b", 13, "list"),
        ("[^1]: a\n%%\n# b", 10, "heading"),
        ("[^1]: a\n%%\n> b", 10, "blockquote"),
        ("[^1]: a\n%%\n```\nb", 10, "code"),
        ("[^1]: a\n\n%%\n- b", 7, "comment"),
        ("[^1]: a\n%%\n1. b", 10, "list"),
        ("[^1]: a\n%%\n---", 7, "comment"),
        ("[^1]: a\n%%\n[^2]: b", 10, "footnoteDefinition"),
        ("[^1]: a\nb\n%%\n- c", 12, "list"),
        ("[^1]:%\n%%", 9, ""),
        ("[^1]:%\n%%\n", 9, ""),
        ("[^1]: a\n%%\n-\n- c", 7, "comment"),
        ("[^1]: a\n%%a|b\n-|-", 7, "comment"),
        ("[^1]: a\n%%a\n---", 7, "comment"),
        ("[^1]: a\n%%\n===", 7, "comment"),
        ("[^1]: a\n%%\n  -", 10, "list"),
        ("[^1]: a\n%%\n    ---", 18, ""),
        ("[^1]: a\n%%\n%%\n---", 10, "comment"),
        ("[^1]: a\n%%\n-\n%%\nb", 7, "comment paragraph"),
        ("[^1]: a\n%%\n=", 7, "comment"),
        ("[^1]: a\n  %%\n---", 7, "comment"),
        ("[^1]: a\n    %%\n---", 14, "thematicBreak"),
        ("[^1]: a\n    %%\n    ---", 22, ""),
        ("[^1]: a\n%%\n- -", 10, "list"),
        ("[^1]: a\n%%\n***", 10, "thematicBreak"),
        ("[^1]:\n    a\n%%\n-", 11, "comment"),
    ] {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        assert_eq!(metadata.footnotes[0].position.end.offset, end, "{source:?}");
        let kinds: Vec<_> = metadata
            .sections
            .iter()
            .skip(1)
            .map(|it| it.kind.name())
            .collect();
        assert_eq!(kinds.join(" "), sections, "{source:?}");
    }
}

/// Of two byte order marks the second counts. Obsidian finds all in the first line of a list, a quote or a footnote one too early, which is
/// difference 14.
#[test]
fn places_behind_two_byte_order_marks() {
    for (source, expected) in [
        ("\u{feff}\u{feff}- [^a]", "footnoteRefs@3-7 listItems@1-7"),
        ("\u{feff}- [^a]", "footnoteRefs@2-6 listItems@0-6"),
        ("\u{feff}\u{feff}- a [^a]", "footnoteRefs@5-9 listItems@1-9"),
        ("\u{feff}\u{feff}[^a]", "footnoteRefs@1-5"),
        ("\u{feff}\u{feff}- [[a]]", "links@3-8 listItems@1-8"),
        ("\u{feff}\u{feff}- #a", "tags@3-5 listItems@1-5"),
        ("\u{feff}\u{feff}- ^[a]", "footnotes@5-6 listItems@1-7"),
        ("\u{feff}\u{feff}- [^a] b", "footnoteRefs@3-7 listItems@1-9"),
        (
            "\u{feff}\u{feff}- b\n- [^a]",
            "footnoteRefs@7-11 listItems@1-4 listItems@5-11",
        ),
        ("\u{feff}\u{feff}> [^a]", "footnoteRefs@3-7"),
        ("\u{feff}\u{feff}# [^a]", "footnoteRefs@3-7"),
        ("\u{feff}\u{feff}\u{feff}- [^a]", "footnoteRefs@4-8"),
        ("\u{feff}\u{feff}1. [^a]", "footnoteRefs@4-8 listItems@1-8"),
        ("\u{feff}\u{feff}- ![[a]]", "embeds@3-9 listItems@1-9"),
        ("\u{feff}\u{feff}- a ^b", "listItems@1-7"),
        (
            "\u{feff}\u{feff}- [ ] [^a]",
            "footnoteRefs@7-11 listItems@1-11",
        ),
        (
            "\u{feff}\u{feff}- - [^a]",
            "footnoteRefs@5-9 listItems@1-9 listItems@3-9",
        ),
        (
            "\u{feff}\u{feff}- [^a]\n  [^b]",
            "footnoteRefs@3-7 footnoteRefs@10-14 listItems@1-14",
        ),
        ("\u{feff}\u{feff}- a [[b]] c", "links@5-10 listItems@1-12"),
        ("\u{feff}\u{feff}> - a", "listItems@3-6"),
        (
            "\u{feff}\u{feff}- - - a",
            "listItems@1-8 listItems@3-8 listItems@5-8",
        ),
        ("\u{feff}\u{feff}> > [[a]]", "links@5-10"),
        ("\u{feff}\u{feff}- > [^a]", "footnoteRefs@5-9 listItems@1-9"),
        ("\u{feff}\u{feff}[^1]: [[a]]", "links@7-12 footnotes@1-12"),
        ("\u{feff}\u{feff}> [!a] [[b]]", "links@8-13"),
        ("\u{feff}\u{feff}- %%[[a]]", "links@5-10 listItems@1-10"),
        ("\u{feff}\u{feff}- %%[[a]]\n%%", "links@5-10 listItems@1-10"),
        ("\u{feff}\u{feff}%%[[a]]", "links@3-8"),
        (
            "\u{feff}\u{feff}- [a]: b",
            "referenceLinks@3-9 listItems@1-9",
        ),
        ("\u{feff}\u{feff}- # [[a]]", "links@5-10 listItems@1-10"),
        ("\u{feff}\u{feff}- é[[a]]", "links@4-9 listItems@1-9"),
        (
            "\u{feff}\u{feff}- - a\n  - b",
            "listItems@1-12 listItems@3-6 listItems@9-12",
        ),
        ("\u{feff}\u{feff}> a\n> [[b]]", "links@7-12"),
        ("\u{feff}\u{feff}  - [[a]]", "links@5-10 listItems@1-10"),
        ("\u{feff}\u{feff}-\n  [[a]]", "links@5-10 listItems@1-10"),
        ("\u{feff}\u{feff}- %%[[a]]%%", "links@5-10 listItems@1-12"),
        ("\u{feff}\u{feff}[^1]: - a", "footnotes@1-10 listItems@7-10"),
        (
            "\u{feff}\u{feff}- a\n\n  [[b]]",
            "links@8-13 listItems@1-13",
        ),
        ("\u{feff}\u{feff}> a ^b", ""),
        ("\u{feff}\u{feff}- - a ^b", "listItems@1-9 listItems@3-9"),
        (
            "\u{feff}\u{feff}[^1]: [a]: b",
            "footnotes@1-13 referenceLinks@7-13",
        ),
        ("\u{feff}\u{feff}> [a]: b", "referenceLinks@3-9"),
        ("\u{feff}\u{feff}* - [ ] a", "listItems@1-10 listItems@3-10"),
    ] {
        assert_eq!(places(source), expected, "{source:?}");
    }
}

/// An id there finds its item. Both have their true places.
#[test]
fn ids_of_items_behind_two_byte_order_marks() {
    let note = parse("\u{feff}\u{feff}- - a ^b").unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let id = metadata.block_ids[0];
    assert_eq!((id.id, id.block), ("b", Named::Item(1)));
    assert_eq!((id.position.start.offset, id.position.end.offset), (3, 9));
}

/// What starts with `[^` is never the text of a link that has a label behind it, also if it is no footnote.
#[test]
fn labels_behind_what_is_no_footnote() {
    for (source, expected) in [
        ("[^a b][c]\n\n[c]: d", r#"[^a b]<a "#),
        ("[^][c]\n\n[c]: d", r#"[^]<a "#),
        ("![^a b][c]\n\n[c]: d", r#"![^a b]<a "#),
        ("[^a b][^c]\n\n[^c]: d", r#"[^a b]<sup "#),
        ("[^a b][c]", "[^a b][c]</p>"),
        ("[^a b][^c d]", "[^a b][^c d]</p>"),
    ] {
        let page = page(source, true);
        assert!(page.contains(&format!(">{expected}")), "{source:?}: {page}");
    }
}

/// All that is found, with its places.
fn places(source: &str) -> String {
    let note = parse(source).unwrap();
    let it = extract(&note, "a.md", &NoFiles).unwrap();
    let at = |name: &str, it: &Position| format!("{name}@{}-{}", it.start.offset, it.end.offset);
    let mut found: Vec<_> = it
        .links
        .iter()
        .map(|it| at("links", &it.position))
        .collect();
    found.extend(it.embeds.iter().map(|it| at("embeds", &it.position)));
    found.extend(it.tags.iter().map(|it| at("tags", &it.position)));
    found.extend(
        it.footnote_references
            .iter()
            .map(|it| at("footnoteRefs", &it.position)),
    );
    found.extend(it.footnotes.iter().map(|it| at("footnotes", &it.position)));
    found.extend(
        it.reference_links
            .iter()
            .map(|it| at("referenceLinks", &it.position)),
    );
    found.extend(it.list_items.iter().map(|it| at("listItems", &it.position)));
    found.join(" ")
}

/// The letters of a formula that say the direction of a cell are those that are drawn. By captures, like all below.
#[test]
fn directions_of_cells_with_maths() {
    for (source, expected) in [
        ("$\\frac{}{}$", "auto"),
        ("$\\frac{a}{}$", "ltr"),
        ("$\\frac{1}{2}$", "auto"),
        ("$\\frac{1}{2}$ א", "rtl"),
        ("$\\alpha$ א", "ltr"),
        ("$\\infty$ א", "rtl"),
        ("$\\infty$", "auto"),
        ("$\\sin$", "ltr"),
        ("$\\nosuch$ א", "ltr"),
        ("$\\text{א}$", "rtl"),
        ("$$\\frac{}{}$$", "auto"),
        ("$$a$$", "ltr"),
        ("$1$ $\\infty$ א", "rtl"),
        ("*$\\infty$* א", "rtl"),
        ("1 $\\alpha$", "ltr"),
        ("$a\\infty$", "ltr"),
        ("$1<2$", "auto"),
        ("$1>2$ א", "rtl"),
        ("$1\\&2$ א", "rtl"),
        ("$\\%$", "auto"),
        ("$1%a$", "auto"),
        ("$\\\\$", "auto"),
        ("$\\\\1$", "auto"),
        ("$\\{$ א", "rtl"),
        ("$\\}\\{$ א", "rtl"),
        ("$\\frac{1}{2$ א", "ltr"),
        ("$\\frac{1}{$ א", "ltr"),
        ("$}$", "auto"),
        ("$\\color{red}{1}$", "auto"),
        ("$\\hspace {1em}1$", "auto"),
        ("$\\rule{1em}{2em}$ א", "rtl"),
        ("$\\kern-1em1$ א", "rtl"),
        ("$\\hskip 2pt 1$ א", "rtl"),
        ("$\\begin{matrix}1\\end{matrix}$", "auto"),
        ("$\\begin{array}{cc}1\\end{array}$ א", "rtl"),
        ("$\\sqrt[n]{2}$", "ltr"),
        ("$\\left(1\\right)$ א", "rtl"),
        ("`\\frac{}{}`", "ltr"),
        ("$\\%\\alpha$", "ltr"),
        ("$\\\\\\alpha$", "ltr"),
        ("$\\{\\infty$", "auto"),
        ("$\\\\{\\infty}$", "auto"),
        ("$\\infty\\}$ א", "rtl"),
    ] {
        let page = page(&format!("|{source}|\n|-|"), true);
        // `page` leaves `auto` out.
        let expected = match expected {
            "auto" => "<th>".to_string(),
            _ => format!("<th dir=\"{expected}\">"),
        };
        assert!(page.contains(&expected), "{source}: {page}");
    }
}

/// An image whose address leads to the note itself has that address, not that of the file.
#[test]
fn images_by_reference_to_the_note() {
    for (source, expected) in [
        ("![A]\n\n[A]:#", "#"),
        ("![A]\n\n[A]:#a", "#a"),
        ("![A]\n\n[A]:#^a", "#%5Ea"),
        ("![A]\n\n[A]:&num;a", "#a"),
        ("![A]\n\n[A]:./#", "./#"),
        ("![A]\n\n[A]:a#b", "a#b"),
        ("![A]\n\n[A]:# 'x'", "#"),
    ] {
        let page = page(source, true);
        assert!(
            page.contains(&format!(" src=\"{expected}\"")),
            "{source:?}: {page}"
        );
    }
}

/// White space before a backslash at the end goes with it, but stays in the text.
#[test]
fn links_with_a_backslash_behind_white_space() {
    for (source, link, text) in [
        ("[[a\u{a0}\\]]", "a", "a&nbsp;\\"),
        ("[[a \\]]", "a", "a \\"),
        ("[[ \\]]", "", "\\"),
        ("[[a\u{a0}\u{a0}\\]]", "a", "a&nbsp;&nbsp;\\"),
        ("[[a\u{3000}\\]]", "a", "a\u{3000}\\"),
        ("[[a \\|b]]", "a", "b"),
        ("[[a\u{a0}\\|b]]", "a", "b"),
        ("[[a#b\u{a0}\\]]", "a#b", "a &gt; b&nbsp;\\"),
        ("[[a#b \\|c]]", "a#b", "c"),
        ("[[a# \\]]", "a#", "a &gt;  \\"),
        ("[[a \\\\]]", "a \\", "a \\\\"),
        ("[[a\u{a0}\\#b]]", "a \\#b", "a&nbsp;\\ &gt; b"),
        ("[[a|b \\]]", "a", "b \\"),
    ] {
        let page = page(source, true);
        let link = format!(" data-href=\"{link}\"");
        assert!(
            page.contains(&link) && page.contains(&format!(">{text}</a>")),
            "{source:?}: {page}"
        );
    }
}

/// If a number is a reference to nothing before a footnote with its own text gets it, that is in the second list twice, with two links back.
#[test]
fn footnotes_that_are_in_the_second_list_twice() {
    for (source, expected) in [
        ("^[[^1]^[]]", "1:{1}{1} 1:{1}{1}"),
        ("^[^[][^1]]", "1:{1}"),
        ("^[[^1]^[a]]", "1:a{1}{1} 1:a{1}{1}"),
        ("^[[^1][^1]^[]]", "1:{1}{1} 1:{1}{1}"),
        ("^[[^2]^[a]^[b]]", "2:b{2}{2} 1:a{1} 2:b{2}{2}"),
        ("^[[^2]^[a]]", "1:a{1}"),
        (
            "^[[^1][^2]^[a]^[b]]",
            "1:a{1}{1} 2:b{2}{2} 1:a{1}{1} 2:b{2}{2}",
        ),
        ("^[^[a][^2]^[b]]", "1:a{1} 2:b{2}{2} 2:b{2}{2}"),
        ("^[[^01]^[a]]", "1:a{1}"),
        ("^[[^1\u{a0}]^[a]]", "1:a{1}"),
        ("^[[^a]^[b]]", "1:b{1}"),
        ("^[[^1]^[a^[b]]]", "1:a2{1}{1} 1:a3{1}{1}"),
        ("^[[^1]^[a^[b]^[c]]]", "1:a23{1}{1} 1:a45{1}{1}"),
        ("^[[^1]^[a[^1]]]", "1:a1{1}{1} 1:a1{1}{1}"),
        ("^[[^2]^[a[^2]^[b]]]", "1:a22{1}"),
        ("^[[^1]]^[^[a]]", "1:a{1}{1} 1:a{1}{1}"),
        ("^[^[a]]^[[^1]]", "1:a{1}"),
        ("^[[^2]^[a]]\n\n[^1]: c", "2:a{2}{2} 2:a{2}{2}"),
        ("^[[^1]^[a]]\n\n[^2]: c", "1:a{1}{1} 1:a{1}{1}"),
        (
            "^[[^1]^[a][^b]]\n\n[^b]: - c",
            "1:a{1}{1} 1:a{1}{1} b:c\n\n{b}",
        ),
        ("a[^1]\n\n[^1]: b^[[^2]^[]]", "2:{2}{2} 2:{2}{2}"),
        ("^[[^2]^[a^[b]]]", "1:a2{1}"),
        ("^[[^4294967296]^[a]]", "1:a{1}"),
    ] {
        assert_eq!(second_list(source), expected, "{source:?}");
    }
}

/// The ids of its footnotes, and what is in each, with `{id}` for a link back.
fn second_list(source: &str) -> String {
    let page = page(source, true);
    let list = page.split_once("<div class=\"footnotes\">").unwrap().1;
    let mut found = Vec::new();
    for footnote in list.split("<li id=\"fn-").skip(1) {
        let (id, rest) = footnote.split_once('"').unwrap();
        let mut text = String::new();
        for part in rest.split_once('>').unwrap().1.split('<') {
            let (tag, after) = part.split_once('>').unwrap_or(("", part));
            if tag.contains("footnote-backref") {
                let id = tag
                    .split_once("#fnref-")
                    .unwrap()
                    .1
                    .split_once('"')
                    .unwrap()
                    .0;
                text.push_str(&format!("{{{id}}}"));
            }
            text.push_str(after.trim_start_matches('\u{21a9}'));
        }
        found.push(format!("{id}:{}", text.trim()));
    }
    found.join(" ")
}

/// In the ids, a label has no white space at its end, but in a link back it has.
#[test]
fn labels_with_white_space_in_the_ids_of_the_second_list() {
    for (source, id, back) in [
        ("^[[^\u{a0}]]\n\n[^\u{a0}]: a", "", "%C2%A0"),
        ("^[[^a\u{a0}]]\n\n[^a\u{a0}]: a", "a", "a%C2%A0"),
    ] {
        let page = page(source, true);
        for part in [
            format!("<sup id=\"fnref-{id}\"><a href=\"#fn-{id}\""),
            format!("<li id=\"fn-{id}\""),
            format!("<a href=\"#fnref-{back}\""),
        ] {
            assert!(page.contains(&part), "{source:?}: {page}");
        }
    }
    let page = page("^[[^\u{a0}a\u{a0}]]", true);
    assert!(page.contains("<sup id=\"fnref-&nbsp;a\">"), "{page}");
}

/// What is in the first line of a list, a quote or a footnote has its true place if the line starts with the end of a comment. Obsidian has
/// it two too early there, which is difference 14 of docs/obsidian-differences.md.
#[test]
fn places_behind_the_end_of_a_comment() {
    for (source, expected) in [
        ("%%\n%%- b\n\t- ", "listItems@5-8 listItems@10-12"),
        ("%%\n%%- [[a]]", "links@7-12 listItems@5-12"),
        (
            "%%\n%%- [[a]] c\n  - d",
            "links@7-12 listItems@5-14 listItems@17-20",
        ),
        ("%%\n%%> #a", "tags@7-9"),
        ("%%\n%%> [!a] [[b]]", "links@12-17"),
        ("%%\n%%> a\n> [[b]]", "links@11-16"),
        ("%%\n%%[[a]]", "links@5-10"),
        ("%%\n%%# [[a]]", "links@7-12"),
        ("%%\n%%[^1]: [[a]]", "links@11-16 footnotes@5-16"),
        ("%%\n%%[^1]: - a", "footnotes@5-14 listItems@11-14"),
        ("%%\n%%- - a", "listItems@5-10 listItems@7-10"),
        (
            "%%\n%%- - - a",
            "listItems@5-12 listItems@7-12 listItems@9-12",
        ),
        (
            "%%\n%%- - a\n  - b",
            "listItems@5-16 listItems@7-10 listItems@13-16",
        ),
        ("%%\n%%- > - a", "listItems@5-12 listItems@9-12"),
        ("%%\n%%- a ^b", "listItems@5-11"),
        ("%%\n%%- %%[[a]]", "links@9-14 listItems@5-14"),
        ("%%\n%%- a %%b%% [[c]]", "links@15-20 listItems@5-20"),
        ("%%\n%%- a\n\n  b\n  - c", "listItems@5-13 listItems@16-19"),
        (
            "%%\n%%- a\n- b\n  - c",
            "listItems@5-8 listItems@9-12 listItems@15-18",
        ),
        ("%%\n%%\n- a\n  - b", "listItems@6-9 listItems@12-15"),
        ("%%\n%%- 🙂[[a]]", "links@9-14 listItems@5-14"),
        ("%%\n%%  - [[a]]", "links@9-14 listItems@5-14"),
        ("%%\n%% > - a", "listItems@8-11"),
        ("%%\n%%- ^[a]", "footnotes@9-10 listItems@5-11"),
        ("%%\n%%- ![[a]]", "embeds@7-13 listItems@5-13"),
        ("%%\n%%- [^a]", "footnoteRefs@7-11 listItems@5-11"),
        ("%%\n%%- [a]: b", "referenceLinks@7-13 listItems@5-13"),
        ("%%\nb %%- [[a]]", "links@9-14 listItems@7-14"),
        ("%%\n  %%- [[a]]", "links@9-14 listItems@7-14"),
        ("> %%\n> %%- - a", "listItems@9-14 listItems@11-14"),
        (
            "- %%\n  %%- a\n    - b",
            "listItems@0-9 listItems@9-12 listItems@17-20",
        ),
        (
            "%%\n%%- - a\n%%\n%%- - b",
            "listItems@5-10 listItems@7-10 listItems@16-21 listItems@18-21",
        ),
        (
            "\u{feff}\u{feff}%%\n%%- - a",
            "listItems@6-11 listItems@8-11",
        ),
        ("%%a%%\n- [[a]]", "links@8-13 listItems@6-13"),
        ("%%\n%% %%b%%- [[a]]", "links@13-18"),
        // Behind another comment in the item.
        (
            "%%\n%%- %%[[a]]\n  %%- - b",
            "links@9-14 listItems@5-19 listItems@19-24 listItems@21-24",
        ),
        (
            "%%\n%%- a\n  %%\n  %%- - [[b]]",
            "links@22-27 listItems@5-18 listItems@18-27 listItems@20-27",
        ),
    ] {
        assert_eq!(places(source), expected, "{source:?}");
    }
    let page = page("%%\n%%- # [[a]]", true);
    assert!(page.contains(" data-heading=\"[[a]]\""), "{page}");
}

/// `[…]` with a `^` in it before another pair of brackets.
#[test]
fn footnotes_that_look_like_images_and_links() {
    for (source, text, expected) in [
        ("- ![^a][a]", "!a[a]", "footnoteRefs@3-7 listItems@0-10"),
        ("![^[]][a]", "![][a]", "footnoteRefs@1-5"),
        (
            "![^[]#a][a]#a",
            "![#a][a]#a",
            "tags@5-7 tags@11-13 footnoteRefs@1-5",
        ),
        ("![^[ ]][a]", "![1][a]", "footnotes@4-5"),
        ("[][^]#a", "[][^]#a", "tags@5-7"),
    ] {
        let page = page(source, true);
        let shown = page.split("\n\n\n").next().unwrap();
        let shown: String = shown
            .split('<')
            .map(|part| part.split_once('>').map_or(part, |it| it.1))
            .collect();
        assert_eq!(
            (shown.trim(), places(source).as_str()),
            (text, expected),
            "{source:?}"
        );
    }
}

/// Any scheme of letters that ends with `script` and has others before that is no address, like `javascript:`.
#[test]
fn addresses_with_schemes_that_end_with_script() {
    for (source, expected) in [
        (
            "[a](ascript:b)",
            "<p><a aria-label=\"ascript:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ASCRIPT:b)",
            "<p><a aria-label=\"ASCRIPT:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ascript:)",
            "<p><a aria-label=\"ascript:\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](script:b)",
            "<p><a href=\"script:b\" aria-label=\"script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](xyzscript:)",
            "<p><a aria-label=\"xyzscript:\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ascripts:b)",
            "<p><a href=\"ascripts:b\" aria-label=\"ascripts:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](a1script:b)",
            "<p><a href=\"a1script:b\" aria-label=\"a1script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](1ascript:b)",
            "<p><a href=\"1ascript:b\" aria-label=\"1ascript:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](a-script:b)",
            "<p><a href=\"a-script:b\" aria-label=\"a-script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](a.script:b)",
            "<p><a href=\"a.script:b\" aria-label=\"a.script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](a_script:b)",
            "<p><a href=\"a_script:b\" aria-label=\"a_script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](éscript:b)",
            "<p><a href=\"%C3%A9script:b\" aria-label=\"%C3%A9script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](a:script:b)",
            "<p><a href=\"a:script:b\" aria-label=\"a:script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ascript:script:b)",
            "<p><a aria-label=\"ascript:script:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](#ascript:b)",
            "<p><a href=\"#ascript:b\" aria-label=\"#ascript:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ascript&colon;b)",
            "<p><a aria-label=\"ascript:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ascript%3Ab)",
            "<p><a href=\"ascript%3Ab\" data-href=\"ascript%3Ab\" class=\"internal-link\">a</a></p>",
        ),
        (
            "[a](&Tab;ascript:b)",
            "<p><a href=\"%09ascript:b\" aria-label=\"%09ascript:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ascript&#1;:b)",
            "<p><a href=\"ascript%01:b\" aria-label=\"ascript%01:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](data:b)",
            "<p><a aria-label=\"data:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](Data:b)",
            "<p><a aria-label=\"Data:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](datas:b)",
            "<p><a href=\"datas:b\" aria-label=\"datas:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[a](ascript:b.md)",
            "<p><a aria-label=\"ascript:b.md\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "![a](ascript:b)",
            "<p><img alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](script:b)",
            "<p><img src=\"script:b\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](ascripts:b)",
            "<p><img src=\"ascripts:b\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](a1script:b)",
            "<p><img src=\"a1script:b\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](ASCRIPT:b)",
            "<p><img alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "[a]\n\n[a]:ascript:b",
            "<p><a aria-label=\"ascript:b\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "![a]\n\n[a]:ascript:b",
            "<p><img alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        ("<ascript://b>", "<p><a>ascript://b</a></p>"),
        (
            "<ASCRIPT://example.com>",
            "<p><a>ASCRIPT://example.com</a></p>",
        ),
        (
            "<ascripts://example.com>",
            "<p><a href=\"ascripts://example.com\">ascripts://example.com</a></p>",
        ),
        (
            "<script://example.com>",
            "<p><a href=\"script://example.com\">script://example.com</a></p>",
        ),
        ("<a href=\"ascript:b\">a</a>", "<p><a>a</a></p>"),
        (
            "<img src=\"ascript:b\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// In the vault, more characters do not count in a scheme than white space.
#[test]
fn blanks_in_schemes_of_wikilinks() {
    for (source, expected) in [
        (
            "[[ascript:b]]",
            "<p><a class=\"internal-link\" data-href=\"ascript:b\">ascript:b</a></p>",
        ),
        (
            "[[ascript :b]]",
            "<p><a class=\"internal-link\" data-href=\"ascript :b\">ascript :b</a></p>",
        ),
        (
            "[[as\u{1}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{1}cript:b\">as\u{1}cript:b</a></p>",
        ),
        (
            "[[a script:b]]",
            "<p><a class=\"internal-link\" data-href=\"a script:b\">a script:b</a></p>",
        ),
        (
            "[[a1ascript:b]]",
            "<p><a class=\"internal-link\" href=\"a1ascript:b\" data-href=\"a1ascript:b\">a1ascript:b</a></p>",
        ),
        (
            "[[a\\script:b]]",
            "<p><a class=\"internal-link\" href=\"a\\script:b\" data-href=\"a\\script:b\">a\\script:b</a></p>",
        ),
        (
            "[[as\u{a0}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as cript:b\">as&nbsp;cript:b</a></p>",
        ),
        (
            "[[as\u{200b}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{200b}cript:b\">as\u{200b}cript:b</a></p>",
        ),
        (
            "[[as\u{3000}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{3000}cript:b\">as\u{3000}cript:b</a></p>",
        ),
        (
            "[[as\u{2003}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{2003}cript:b\">as\u{2003}cript:b</a></p>",
        ),
        (
            "[[as\u{7f}cript:b]]",
            "<p><a class=\"internal-link\" href=\"as\u{7f}cript:b\" data-href=\"as\u{7f}cript:b\">as\u{7f}cript:b</a></p>",
        ),
        (
            "[[as\u{feff}cript:b]]",
            "<p><a class=\"internal-link\" href=\"as\u{feff}cript:b\" data-href=\"as\u{feff}cript:b\">as\u{feff}cript:b</a></p>",
        ),
        (
            "[[as\u{180e}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{180e}cript:b\">as\u{180e}cript:b</a></p>",
        ),
        (
            "[[as\u{1680}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{1680}cript:b\">as\u{1680}cript:b</a></p>",
        ),
        (
            "[[as\u{ad}cript:b]]",
            "<p><a class=\"internal-link\" href=\"as\u{ad}cript:b\" data-href=\"as\u{ad}cript:b\">as\u{ad}cript:b</a></p>",
        ),
        (
            "[[as\u{1f}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{1f}cript:b\">as\u{1f}cript:b</a></p>",
        ),
        (
            "[[as\u{202f}cript:b]]",
            "<p><a class=\"internal-link\" href=\"as\u{202f}cript:b\" data-href=\"as\u{202f}cript:b\">as\u{202f}cript:b</a></p>",
        ),
        (
            "[[as\u{205f}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{205f}cript:b\">as\u{205f}cript:b</a></p>",
        ),
        (
            "[[as\u{200d}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{200d}cript:b\">as\u{200d}cript:b</a></p>",
        ),
        (
            "[[as\u{2060}cript:b]]",
            "<p><a class=\"internal-link\" href=\"as\u{2060}cript:b\" data-href=\"as\u{2060}cript:b\">as\u{2060}cript:b</a></p>",
        ),
        (
            "[[as\u{200e}cript:b]]",
            "<p><a class=\"internal-link\" data-href=\"as\u{200e}cript:b\">as\u{200e}cript:b</a></p>",
        ),
        (
            "[[as\u{202e}cript:b]]",
            "<p><a class=\"internal-link\" href=\"as\u{202e}cript:b\" data-href=\"as\u{202e}cript:b\">as\u{202e}cript:b</a></p>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// One that runs a program has no label either if its text says the same.
#[test]
fn texts_of_links_that_are_programs() {
    for (source, expected) in [
        ("[javascript:b](javascript:b)", "<p><a>javascript:b</a></p>"),
        (
            "[javascript:b b](javascript:b)",
            "<p><a aria-label=\"javascript:b\" data-tooltip-position=\"top\">javascript:b b</a></p>",
        ),
        (
            "[*javascript:b*](javascript:b)",
            "<p><a aria-label=\"javascript:b\" data-tooltip-position=\"top\"><em>javascript:b</em></a></p>",
        ),
        (
            "[javascript:b][a] [b][a] [javascript:b][a] [c][a]\n\n[a]: javascript:b",
            "<p><a>javascript:b</a> <a aria-label=\"javascript:b\" data-tooltip-position=\"top\">b</a> <a>javascript:b</a> <a aria-label=\"javascript:b\" data-tooltip-position=\"top\">c</a></p>",
        ),
        (
            "[b][a] [javascript:b][a]\n\n[a]: javascript:b 'c'",
            "<p><a title=\"c\" aria-label=\"javascript:b\" data-tooltip-position=\"top\">b</a> <a title=\"c\">javascript:b</a></p>",
        ),
        (
            "[javascript:b\nb](javascript:b)",
            "<p><a>javascript:b<br>\nb</a></p>",
        ),
        (
            "[\njavascript:b](javascript:b)",
            "<p><a aria-label=\"javascript:b\" data-tooltip-position=\"top\"><br>\njavascript:b</a></p>",
        ),
        (
            "[](javascript:b)",
            "<p><a aria-label=\"javascript:b\" data-tooltip-position=\"top\"></a></p>",
        ),
        (
            "[javascript:bé](javascript:bé)",
            "<p><a aria-label=\"javascript:b%C3%A9\" data-tooltip-position=\"top\">javascript:bé</a></p>",
        ),
        ("[ascript:b](ascript:b)", "<p><a>ascript:b</a></p>"),
        (
            "[ascript:b b](ascript:b)",
            "<p><a aria-label=\"ascript:b\" data-tooltip-position=\"top\">ascript:b b</a></p>",
        ),
        (
            "[*ascript:b*](ascript:b)",
            "<p><a aria-label=\"ascript:b\" data-tooltip-position=\"top\"><em>ascript:b</em></a></p>",
        ),
        (
            "[ascript:b][a] [b][a] [ascript:b][a] [c][a]\n\n[a]: ascript:b",
            "<p><a>ascript:b</a> <a aria-label=\"ascript:b\" data-tooltip-position=\"top\">b</a> <a>ascript:b</a> <a aria-label=\"ascript:b\" data-tooltip-position=\"top\">c</a></p>",
        ),
        (
            "[b][a] [ascript:b][a]\n\n[a]: ascript:b 'c'",
            "<p><a title=\"c\" aria-label=\"ascript:b\" data-tooltip-position=\"top\">b</a> <a title=\"c\">ascript:b</a></p>",
        ),
        (
            "[ascript:b\nb](ascript:b)",
            "<p><a>ascript:b<br>\nb</a></p>",
        ),
        (
            "[\nascript:b](ascript:b)",
            "<p><a aria-label=\"ascript:b\" data-tooltip-position=\"top\"><br>\nascript:b</a></p>",
        ),
        (
            "[](ascript:b)",
            "<p><a aria-label=\"ascript:b\" data-tooltip-position=\"top\"></a></p>",
        ),
        (
            "[ascript:bé](ascript:bé)",
            "<p><a aria-label=\"ascript:b%C3%A9\" data-tooltip-position=\"top\">ascript:bé</a></p>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// A line ending at the start of the text is something, so the empty address is not the same.
#[test]
fn links_without_an_address_that_start_with_a_line_ending() {
    for (source, expected) in [
        (
            "[\n]()",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\n</a></p>",
        ),
        ("[]()", "<p><a href=\"\"></a></p>"),
        (
            "[ ]()",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"> </a></p>",
        ),
        (
            "[\n](<>)",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\n</a></p>",
        ),
        (
            "[\na]()",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\na</a></p>",
        ),
        (
            "[\n%%a%%]()",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\n</a></p>",
        ),
        (
            "[%%a%%\n]()",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\n</a></p>",
        ),
        ("[%%a%%]()", "<p><a href=\"\"></a></p>"),
        (
            "[a]()",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\">a</a></p>",
        ),
        (
            "[\r\n]()",
            "<p><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\n</a></p>",
        ),
        (
            "x[\n]()y",
            "<p>x<a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\n</a>y</p>",
        ),
        (
            "- [\n  ]()",
            "<ul>\n<li><a href=\"\" aria-label=\"\" data-tooltip-position=\"top\"><br>\n</a></li>\n</ul>",
        ),
        (
            "[\n](https://example.com)",
            "<p><a href=\"https://example.com\" aria-label=\"https://example.com\" data-tooltip-position=\"top\"><br>\n</a></p>",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// Only `data:` in small letters is an image.
#[test]
fn images_with_their_data_in_the_address() {
    for (source, expected) in [
        (
            "![a](Data:Image/png;base64,AA==)",
            "<p><img alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](data:image/png;base64,AA==)",
            "<p><img src=\"data:image/png;base64,AA==\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](data:Image/png;base64,AA==)",
            "<p><img src=\"data:Image/png;base64,AA==\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](DATA:IMAGE/PNG;base64,AA==)",
            "<p><img alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a](data&colon;image/png,a)",
            "<p><img src=\"data:image/png,a\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a]\n\n[a]: Data:Image/png;base64,AA==",
            "<p><img alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "![a]\n\n[a]: data:image/png;base64,AA==",
            "<p><img src=\"data:image/png;base64,AA==\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
        ),
        (
            "<img src=\"Data:Image/png;base64,AA==\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\"data:image/png;base64,AA==\">",
            "<img src=\"data:image/png;base64,AA==\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\"data:Image/png;base64,AA==\">",
            "<img src=\"data:Image/png;base64,AA==\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\"DATA:IMAGE/PNG;base64,AA==\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\"data:text/html,a\">",
            "<img src=\"data:text/html,a\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\"data:\">",
            "<img src=\"data:\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\"\u{200b}data:image/png,a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\"da\tta:image/png,a\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<audio src=\"Data:audio/mp3,a\"></audio>",
            "<p><audio></audio></p>",
        ),
        (
            "<audio src=\"data:audio/mp3,a\"></audio>",
            "<p><audio src=\"data:audio/mp3,a\"></audio></p>",
        ),
        (
            "<video><source src=\"Data:video/mp4,a\"></video>",
            "<p><video><source></video></p>",
        ),
        (
            "<img srcset=\"data:image/png,a 1x\">",
            "<img referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img srcset=\"b.png 1x, data:image/png,a 2x\">",
            "<img srcset=\"b.png 1x, data:image/png,a 2x\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img srcset=\"https://example.com/data:a 1x\">",
            "<img srcset=\"https://example.com/data:a 1x\" referrerpolicy=\"no-referrer\">",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// White space around a value of HTML goes, but not in `value`.
#[test]
fn white_space_around_values() {
    for (source, expected) in [
        ("<b title=\" a b \">x</b>", "<p><b title=\"a b\">x</b></p>"),
        (
            "<b title=\"\u{a0}a\u{a0}b\u{a0}\">x</b>",
            "<p><b title=\"a&nbsp;b\">x</b></p>",
        ),
        (
            "<b data-a=\"\u{200b}a\">x</b>",
            "<p><b data-a=\"\u{200b}a\">x</b></p>",
        ),
        (
            "<b title=\"\u{202f}a\u{202f}b\u{202f}\">x</b>",
            "<p><b title=\"a\u{202f}b\">x</b></p>",
        ),
        (
            "<b data-a=\"\u{1f}a\">x</b>",
            "<p><b data-a=\"\u{1f}a\">x</b></p>",
        ),
        (
            "<b data-a=\"\u{3000}a\">x</b>",
            "<p><b data-a=\"a\">x</b></p>",
        ),
        ("<b id=\"\u{feff}a\">x</b>", "<p><b id=\"a\">x</b></p>"),
        (
            "<img src=\" b.png\">",
            "<img src=\"b.png\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<img src=\" data:image/png,a\">",
            "<img src=\"data:image/png,a\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<a href=\" https://example.com \">a</a>",
            "<p><a href=\"https://example.com\">a</a></p>",
        ),
        ("<input value=\" a \">", "<input value=\" a \">"),
        ("<b title=\" \">a</b>", "<p><b title=\"\">a</b></p>"),
        (
            "<b title=\"&#32;a&nbsp;\">a</b>",
            "<p><b title=\"a\">a</b></p>",
        ),
        (
            "<img srcset=\" b.png 1x, c.png 2x \">",
            "<img srcset=\"b.png 1x, c.png 2x\" referrerpolicy=\"no-referrer\">",
        ),
        ("<div dir=\" rtl \">a</div>", "<div dir=\"rtl\">a</div>"),
        ("<b class=\"a  b\">a</b>", "<p><b class=\"a  b\">a</b></p>"),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
    }
}

/// White space around an address in the vault goes, however it is written, but that of others stays.
#[test]
fn white_space_around_addresses_in_the_vault() {
    for (source, expected, links) in [
        (
            "[a](%20b)",
            "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">a</a></p>",
            "links=b",
        ),
        (
            "[a](b%20)",
            "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">a</a></p>",
            "links=b",
        ),
        (
            "[a](%20)",
            "<p><a href=\"\" data-href=\"\" class=\"internal-link\">a</a></p>",
            "links=",
        ),
        (
            "[a](%0Ab)",
            "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">a</a></p>",
            "links=b",
        ),
        (
            "[a](&nbsp;%20b)",
            "<p><a href=\"b\" data-href=\"b\" class=\"internal-link\">a</a></p>",
            "links=b",
        ),
        (
            "[a](&nbsp;b#c&nbsp;)",
            "<p><a href=\"b#c\" data-href=\"b#c\" class=\"internal-link\">a</a></p>",
            "links=b#c",
        ),
        (
            "[a](b#&nbsp;c)",
            "<p><a href=\"b# c\" data-href=\"b# c\" class=\"internal-link\">a</a></p>",
            "links=b# c",
        ),
        (
            "[a](b&nbsp;#c)",
            "<p><a href=\"b #c\" data-href=\"b #c\" class=\"internal-link\">a</a></p>",
            "links=b #c",
        ),
        (
            "[a](&nbsp;b:c)",
            "<p><a href=\"%C2%A0b:c\" aria-label=\"%C2%A0b:c\" data-tooltip-position=\"top\">a</a></p>",
            "",
        ),
        (
            "[a](&nbsp;./b:c)",
            "<p><a href=\"%C2%A0./b:c\" aria-label=\"%C2%A0./b:c\" data-tooltip-position=\"top\">a</a></p>",
            "",
        ),
        (
            "[a](&nbsp;%zz)",
            "<p><a href=\"%C2%A0%25zz\" aria-label=\"%C2%A0%25zz\" data-tooltip-position=\"top\">a</a></p>",
            "",
        ),
        (
            "[a](<\u{a0}>)",
            "<p><a href=\"\" data-href=\"\" class=\"internal-link\">a</a></p>",
            "links=",
        ),
        (
            "[a](&#1;b)",
            "<p><a href=\"\u{1}b\" data-href=\"\u{1}b\" class=\"internal-link\">a</a></p>",
            "links=\u{1}b",
        ),
        (
            "[a](&Tab;b&Tab;c)",
            "<p><a href=\"b\tc\" data-href=\"b\tc\" class=\"internal-link\">a</a></p>",
            "links=b\tc",
        ),
        (
            "[a](&#8203;)",
            "<p><a href=\"\u{200b}\" data-href=\"\u{200b}\" class=\"internal-link\">a</a></p>",
            "links=\u{200b}",
        ),
        (
            "![a](&nbsp;b:c)",
            "<p><img src=\"%C2%A0b:c\" alt=\"a\" referrerpolicy=\"no-referrer\"></p>",
            "",
        ),
        (
            "[a]\n\n[a]: &nbsp;b",
            "<p><a href=\"%C2%A0b\" aria-label=\"%C2%A0b\" data-tooltip-position=\"top\">a</a></p>",
            "",
        ),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
        assert_eq!(addresses(source), links, "{source:?}");
    }
}

/// U+2028 and U+2029 cannot be in a wikilink, in a comment on a line or in the box of a task.
#[test]
fn lines_that_javascript_ends() {
    for (source, expected, links) in [
        ("[[a\u{2028}]]", "<p>[[a\u{2028}]]</p>", ""),
        ("[[a|b\u{2028}c]]", "<p>[[a|b\u{2028}c]]</p>", ""),
        ("[[a]\u{2028}]", "<p>[[a]\u{2028}]</p>", ""),
        ("![[a\u{2029}b]]", "<p>![[a\u{2029}b]]</p>", ""),
        (
            "[[a\u{2028}b]] [[c]]",
            "<p>[[a\u{2028}b]] <a class=\"internal-link\" href=\"c\" data-href=\"c\">c</a></p>",
            "links=c",
        ),
        (
            "[[a\u{2028}b [[c]] d]]",
            "<p>[[a\u{2028}b <a class=\"internal-link\" href=\"c\" data-href=\"c\">c</a> d]]</p>",
            "links=c",
        ),
        (
            "[[a]]\u{2028}]]",
            "<p><a class=\"internal-link\" href=\"a\" data-href=\"a\">a</a>\u{2028}]]</p>",
            "links=a",
        ),
        (
            "[[a\u{2028}#b]]",
            "<p>[[a\u{2028}<a class=\"tag\" href=\"#b\">#b</a>]]</p>",
            "",
        ),
        ("%%a\u{2028}b%%", "<p>%%a\u{2028}b%%</p>", ""),
        ("%%[[a\u{2028}b]]%%", "<p>%%[[a\u{2028}b]]%%</p>", ""),
        (
            "[[a\u{85}b]]",
            "<p><a class=\"internal-link\" href=\"a\u{85}b\" data-href=\"a\u{85}b\">a\u{85}b</a></p>",
            "links=a\u{85}b",
        ),
        ("- [\u{2028}] a", "<ul>\n<li>[\u{2028}] a</li>\n</ul>", ""),
    ] {
        assert_eq!(page(source, false), expected, "{source:?}");
        assert_eq!(addresses(source), links, "{source:?}");
    }
}

/// Where the links and the embeds lead.
fn addresses(source: &str) -> String {
    let metadata = extract(&parse(source).unwrap(), "a.md", &NoFiles).unwrap();
    let links = metadata.links.iter().map(|it| format!("links={}", it.link));
    let embeds = metadata
        .embeds
        .iter()
        .map(|it| format!("embeds={}", it.link));
    links.chain(embeds).collect::<Vec<_>>().join(" ")
}

/// Whatever a note starts with, what is found says where it is: at its place there is its own text. That is difference 14.
#[test]
fn all_places_are_true() {
    let mut state = 14_u32;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % below
    };
    let parts = [
        "%%", "%%", "\u{feff}", "- ", "> ", "> [!a] ", "[^1]: ", "1. ", "# ", " ", "\n", "\n",
        "\n\n", "é", "🙂", "a ", "[[l]]", "[[l]] ", "![[l]]", "#t ", "[^r]", "^[i]", "[u](l)",
        "- [ ] ", "|", "`c`", "\r\n", "  ",
    ];
    let mut found = 0;
    for _ in 0..40_000 {
        let mut source = ["", "\u{feff}", "\u{feff}\u{feff}", "%%\n%%"][random(4)].to_string();
        for _ in 0..=random(9) {
            source += parts[random(parts.len())];
        }
        let note = parse(&source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        // The first byte order mark does not count.
        let counted = source.strip_prefix('\u{feff}').unwrap_or(&source);
        let units: Vec<u16> = counted.encode_utf16().collect();
        let check = |position: notesmith_ofm::metadata::Position,
                     is_right: &dyn Fn(&str) -> bool| {
            let (start, end) = (position.start, position.end);
            let bytes = &source[start.byte as usize..end.byte as usize];
            let text = String::from_utf16(&units[start.offset as usize..end.offset as usize]);
            assert_eq!(text.unwrap(), bytes, "{source:?}");
            assert!(is_right(bytes), "{bytes:?} of {source:?}");
        };
        for link in metadata.links.iter().chain(&metadata.embeds) {
            check(link.position, &|it| it == &*link.original);
            found += 1;
        }
        for tag in &metadata.tags {
            check(tag.position, &|it| it == &*tag.tag);
            found += 1;
        }
        for reference in &metadata.footnote_references {
            check(reference.position, &|it| {
                it.starts_with("[^") && it.ends_with(']')
            });
            found += 1;
        }
        for item in &metadata.list_items {
            check(item.position, &|it| it.trim_start().starts_with(['-', '1']));
            found += 1;
        }
    }
    assert!(found > 20_000, "{found}");
}
