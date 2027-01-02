//! HTML of a note on the page: what stays, and that nothing gets through that could do harm.

#[allow(dead_code)]
#[path = "../../notesmith-ofm/tests/common/mod.rs"]
mod common;
#[path = "clean/parts.rs"]
mod parts;

use notesmith_ofm::html::{Options, Page, Part, write_parts};
use notesmith_ofm::{Document, NoFiles, Resolver, parse};
use notesmith_ofm_browser::{Node, tree, tree_of_note};

fn page(source: &str) -> String {
    first_part(source, &NoFiles)
}

/// The note itself, without what is embedded. The marks of its tasks are there too.
fn first_part(source: &str, resolver: &dyn Resolver) -> String {
    let note = parse(source).unwrap();
    let mut page = write_parts(&note, "a.md", &Options::default(), 0xAB, resolver).unwrap();
    page.parts.swap_remove(0).html
}

const BUTTON: &str = "<button class=\"copy-code-button\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg></button>";

/// The same tree for a browser. `{button}` is that of code.
fn check(source: &str, expected: &str) {
    let page = page(source);
    let expected = expected.replace("{button}", BUTTON);
    assert_eq!(
        tree(&page),
        tree(&expected),
        "{source:?}\n{page}\n{expected}"
    );
    check_safe(&page);
}

/// An own list, so that a mistake in the one of the library is seen. Those of the writer are in it too.
const ELEMENTS: &str = " a abbr acronym address article aside audio b bdi bdo big blockquote br button caption center \
    cite code col colgroup data dd del details dfn dir div dl dt em fieldset figcaption figure font footer h1 h2 h3 h4 \
    h5 h6 header hgroup hr i img input ins kbd label legend li main mark marquee menu meter nav ol optgroup option \
    output p picture pre progress q rp rt ruby s samp section select slot small source span strike strong sub summary \
    sup table tbody td textarea tfoot th thead time title tr tt u ul var video wbr svg:svg svg:path svg:rect svg:circle \
    svg:line svg:polyline svg:polygon svg:ellipse ";

const ATTRIBUTES: &str = " accept align alt autocapitalize autocomplete bgcolor border capture cellpadding cellspacing checked cite \
    class clear color cols colspan controls controlslist coords crossorigin datetime decoding default dir \
    direction disabled disablepictureinpicture disableremoteplayback download draggable enterkeyhint exportparts \
    face for frame frameborder headers height hidden high href hreflang id inert inputmode integrity kind label \
    lang list loop low max maxlength media min minlength multiple muted name noshade nowrap open optimum part \
    placeholder playsinline popover poster preload readonly referrerpolicy rel required rev reversed role rows \
    rowspan scope selected shape size sizes slot span spellcheck src srclang srcset start step style summary \
    tabindex target title translate type valign value version width wrap xmlns aria-activedescendant aria-atomic \
    aria-controls aria-describedby aria-details aria-hidden aria-label aria-labelledby aria-relevant ";

/// Only in a drawing. Elsewhere one with such a name can be what is left of a longer one.
const ATTRIBUTES_OF_DRAWINGS: &str = " viewBox fill stroke stroke-width stroke-linecap stroke-linejoin x y rx ry d cx cy r x1 x2 \
    y1 y2 points ";

/// What a browser makes of an address: the scheme in lower case, or nothing.
fn scheme(address: &str) -> String {
    let address = address.trim_matches(|it: char| it <= ' ');
    let address = address.replace(['\t', '\n', '\r'], "");
    let Some((scheme, _)) = address.split_once(':') else {
        return String::new();
    };
    let is_part = |it: char| it.is_ascii_alphanumeric() || "+-.".contains(it);
    let is_scheme =
        scheme.starts_with(|it: char| it.is_ascii_alphabetic()) && scheme.chars().all(is_part);
    if is_scheme {
        scheme.to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn check_safe(page: &str) {
    for node in tree(page) {
        let Node::Element(_, name, attributes) = &node else {
            continue;
        };
        assert!(ELEMENTS.contains(&format!(" {name} ")), "{node:?}\n{page}");
        for (attribute, value) in attributes {
            let known = format!(" {attribute} ");
            let is_drawing = name.starts_with("svg:") && ATTRIBUTES_OF_DRAWINGS.contains(&known);
            assert!(
                is_drawing || ATTRIBUTES.contains(&known) || attribute.starts_with("data-"),
                "{node:?}\n{page}"
            );
            let is_window = |it: &str| {
                let roles = "alert alertdialog application dialog log marquee status timer";
                roles.split(' ').any(|role| role == it)
            };
            let has_window = value.to_ascii_lowercase().split_whitespace().any(is_window);
            assert!(attribute != "role" || !has_window, "{node:?}\n{page}");
            assert!(!attribute.starts_with("on"));
            let scheme = scheme(value);
            match attribute.as_str() {
                "href" => assert!(
                    !matches!(scheme.as_str(), "javascript" | "vbscript" | "data"),
                    "{page}"
                ),
                "src" => assert!(
                    matches!(scheme.as_str(), "" | "http" | "https" | "data"),
                    "{page}"
                ),
                "srcset" => assert!(
                    !value.contains("file:") && !value.contains("javascript:"),
                    "{page}"
                ),
                "style" => {
                    let is_hidden = matches!(value.as_str(), "display: none;");
                    for bad in [
                        "position", "url", "var(", "display", "\\", "z-index", "-1", "/*", "float",
                    ] {
                        assert!(is_hidden || !value.contains(bad), "{node:?}\n{page}");
                    }
                }
                "target" => assert_eq!(value, "_blank"),
                "dir" => assert!(
                    matches!(value.as_str(), "ltr" | "rtl" | "auto"),
                    "{node:?}\n{page}"
                ),
                "rel" => assert_eq!(value, "noopener nofollow"),
                _ => {}
            }
        }
        if name == "a" {
            assert_eq!(
                attributes.get("rel").map(String::as_str),
                Some("noopener nofollow"),
                "{page}"
            );
        }
    }
    check_around(page);
}

/// Each end tag belongs to the last start tag that has none yet, and each start tag has one. No start tag ends anything that is open, or
/// needs what is not there. Then a browser has nothing to repair, whatever is in the page. All `<` of a page are tags.
///
/// A `p` or an `li` without a `dir` is right in an element that has one.
fn check_balance(page: &str) {
    let mut open: Vec<&str> = Vec::new();
    let mut directions: Vec<bool> = Vec::new();
    let (mut is_clean, mut last) = (true, "");
    for tag in page.split('<').skip(1) {
        let (tag, text) = tag.split_once('>').expect(page);
        let name = tag.split(' ').next().unwrap();
        if let Some(name) = name.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name), "{page}");
            directions.pop();
        } else {
            let has_direction = tag.contains(" dir=\"");
            assert!(!tag.ends_with(' '), "{page}");
            assert!(
                has_direction
                    || !matches!(name, "p" | "li")
                    || directions.last() == Some(&true)
                    || (name == "p" && text.is_empty()),
                "{tag} in {open:?}\n{page}"
            );
            let ended = ended_by(name, &open);
            // Without HTML, a note has its embeds in the paragraph, as Obsidian does. Then it is not cleaned.
            is_clean &= ended.is_none()
                || name != "div"
                || !last.starts_with("span class=\"internal-embed");
            assert!(
                !is_clean || ended.is_none(),
                "{ended:?} by {name} in {open:?}\n{page}"
            );
            let is_void = matches!(
                name,
                "br" | "col" | "hr" | "img" | "input" | "source" | "wbr"
            );
            if !is_void {
                open.push(name);
                // What is no part of a table goes before it.
                let is_table = matches!(name, "table" | "tbody" | "thead" | "tfoot" | "tr");
                let around = directions.last() == Some(&true);
                directions.push(if is_table { around } else { has_direction });
            }
        }
        last = tag;
        assert!(
            open.last() != Some(&"colgroup") || text.replace("&#32;", " ").trim().is_empty(),
            "{page}"
        );
    }
    assert!(open.is_empty(), "{open:?}\n{page}");
    check_tables(page);
}

/// Right in a table there are only its parts, white space and hidden fields, and nothing for a browser to move. But an element stays there that would end
/// something around the table if it were before it, and all behind that.
fn check_tables(page: &str) {
    let is_beside = |name: &str| {
        matches!(
            name,
            "table" | "tbody" | "thead" | "tfoot" | "tr" | "colgroup"
        )
    };
    let mut open: Vec<&str> = Vec::new();
    // Of each open table, what is right in it, and what could not leave it.
    let mut tables: Vec<(Option<&str>, Option<&str>)> = Vec::new();
    for tag in page.split('<').skip(1) {
        let (tag, text) = tag.split_once('>').expect(page);
        let name = tag.split(' ').next().unwrap();
        if let Some(name) = name.strip_prefix('/') {
            open.pop();
            if name == "table" {
                let (inside, held) = tables.pop().unwrap();
                assert!(inside.is_none() || held.is_some(), "{inside:?}\n{page}");
            }
        } else {
            let is_part = is_beside(name) || matches!(name, "td" | "th" | "caption" | "col");
            let is_right_in = open.last().is_some_and(|it| is_beside(it));
            // A browser leaves it there.
            let is_hidden = name == "input" && tag.to_lowercase().contains(" type=\"hidden\"");
            // What is open around it without the tables that it is in, but in no cell of them.
            let mut around: Vec<&str> = Vec::new();
            let mut is_out = false;
            let mut held = false;
            for name in open.iter().rev() {
                if is_beside(name) || is_out {
                    is_out = *name != "table";
                    held = true;
                } else {
                    around.insert(0, name);
                }
            }
            if held && !is_part && ended_by(name, &around).is_some() {
                // It can be deeper in what is right in there, so the innermost table that it is not in a cell of has it.
                tables.last_mut().unwrap().1 = Some(tag);
            }
            if name == "table" {
                tables.push((None, None));
            } else if is_right_in && !is_part && !is_hidden {
                tables.last_mut().unwrap().0 = Some(tag);
            }
            if !matches!(
                name,
                "br" | "col" | "hr" | "img" | "input" | "source" | "wbr"
            ) {
                open.push(name);
            }
        }
        let is_blank = text
            .replace("&#32;", " ")
            .trim_matches([' ', '\t', '\n', '\r', '\u{c}'])
            .is_empty();
        if open.last().is_some_and(|it| is_beside(it)) && !is_blank {
            tables.last_mut().unwrap().0 = Some(text);
        }
    }
}

/// What a browser would end, or wants to be there, before this starts. By the HTML standard, 13.2.6.4.7 and on.
fn ended_by(name: &str, open: &[&str]) -> Option<String> {
    const MARKERS: &str = " caption marquee td th ";
    const PARTS: &str = " caption col colgroup table tbody td tfoot th thead tr ";
    // Those that do not end a `p`, and do not keep an item from being ended.
    const INLINE: &str = " a abbr acronym audio b bdi bdo big br canvas cite code data del dfn em font i img input ins kbd label \
        legend mark meter optgroup option output picture progress q rp rt ruby s samp slot small source span strike strong sub sup svg \
        path rect circle line polyline polygon ellipse textarea time title tt u var video wbr ";
    let is_in = |list: &str, name: &str| list.contains(&format!(" {name} "));
    // The innermost of the first ones, if none of the others is in it.
    let find = |names: &str, stops: &dyn Fn(&str) -> bool| {
        let found = open.iter().rev().find(|it| is_in(names, it) || stops(it));
        found.filter(|it| is_in(names, it)).map(|it| it.to_string())
    };
    let last = open.last().copied().unwrap_or_default();
    let is_scope = |it: &str| is_in(MARKERS, it) || matches!(it, "select" | "table");
    let headings = " h1 h2 h3 h4 h5 h6 ";
    // Browsers from before 2025 leave out most of what is in one. Then there is nothing to end either.
    if open.contains(&"select") && !is_in(" hr optgroup option ", name) {
        return Some("select".into());
    }
    let parents = match name {
        "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => " table ",
        "col" => " colgroup ",
        "tr" => " tbody tfoot thead ",
        "td" | "th" => " tr ",
        _ if last == "colgroup" => return Some(last.into()),
        _ => "",
    };
    if !parents.is_empty() {
        return (!is_in(parents, last)).then(|| format!("not in {parents}"));
    }
    if name == "a" {
        return find(" a ", &|it| is_in(MARKERS, it));
    }
    if name == "button" {
        return find(" button ", &is_scope);
    }
    let is_in_ruby = || find(" ruby ", &is_scope).is_some();
    if is_in(" option optgroup ", name) && last == "option"
        || is_in(" rp rt ", name)
            && is_in(" dd dt li optgroup option p rp rt ", last)
            && is_in_ruby()
        || is_in(headings, name) && is_in(headings, last)
    {
        return Some(last.into());
    }
    if name == "table" {
        let part = open.iter().rev().find(|it| is_in(PARTS, it));
        if let Some(part) = part.filter(|it| !is_in(MARKERS, it)) {
            return Some(part.to_string());
        }
    }
    let stops_items = |it: &str| !is_in(INLINE, it) && !matches!(it, "address" | "div" | "p");
    let item = match name {
        "li" => find(" li ", &stops_items),
        "dd" | "dt" => find(" dd dt ", &stops_items),
        _ => None,
    };
    let is_block = !is_in(INLINE, name) && !matches!(name, "marquee" | "select");
    item.or_else(|| find(" p ", &|it| is_scope(it) || it == "button").filter(|_| is_block))
}

/// The page closes nothing of what is around it, and nothing of it is open behind it, also if it is a part of a text.
/// Only an `<li>` could end one that is around a `div`, so there it has to be in another element.
fn check_around(page: &str) {
    check_balance(page);
    for (before, behind) in [
        (
            "<section id=\"note\">",
            "</section><p id=\"after\">Trusted text</p>",
        ),
        (
            "<p><b>c</b> <em>",
            "</em> <i>Trusted</i> text</p><p>text</p>",
        ),
    ] {
        // A block in a `p` ends that, and text before a table is outside of it. Neither is of the note.
        if before.starts_with("<p>") && page.contains(['<']) && !is_inline(page) {
            continue;
        }
        let around = |page: &str| tree(&format!("{before}{page}{behind}"));
        let (found, expected) = (around(page), around(""));
        let start = if before.starts_with("<p>") { 5 } else { 1 };
        let end = expected.len() - start;
        assert_eq!(found[..start], expected[..start], "{page}");
        assert_eq!(found[found.len() - end..], expected[start..], "{page}");
    }
    // Not all of them for each page, which would take too long.
    check_in_places(page, page.len(), 2);
}

/// Some of the places where the docs of `Part::html` say that a page can go, from this one on.
fn check_in_places(page: &str, first: usize, count: usize) {
    // In an item, a cell and beside a paragraph, and there within an element that stops the search
    // for an item.
    let places = [
        (
            "<section><ul><li>",
            "<p><b>z</b></p></li></ul></section><i>y</i>",
        ),
        (
            "<ul><li><div>",
            "<i>z</i></div><i>y</i></li><li>x</li></ul>",
        ),
        ("<dl><dd>", "<i>z</i></dd><dt>y</dt></dl>"),
        (
            "<table><tbody><tr><td>",
            "<i>z</i></td><td>y</td></tr></tbody></table>",
        ),
        ("<p>x</p>", "<p>z</p>"),
        ("<blockquote><p>x</p>", "y</blockquote>"),
    ];
    for at in first..first + count {
        let (before, behind) = places[at % places.len()];
        let name = ["section", "article"][at / places.len() % 2];
        let around = |page: &str| {
            tree(&format!(
                "{before}<{name} id=\"page\">{page}</{name}>{behind}"
            ))
        };
        let (found, expected) = (around(page), around(""));
        let is_page = |it: &Node| matches!(it, Node::Element(_, _, attributes) if attributes.get("id").is_some_and(|it| it == "page"));
        let start = expected.iter().position(is_page).unwrap() + 1;
        let Node::Element(outer, ..) = expected[start - 1] else {
            unreachable!()
        };
        let end = found.len() - (expected.len() - start);
        assert_eq!(found[..start], expected[..start], "{before} {page}");
        assert_eq!(found[end..], expected[start..], "{before} {page}");
        let is_inside = |it: &Node| matches!(it, Node::Element(depth, ..) | Node::Text(depth, _) if *depth > outer);
        assert!(found[start..end].iter().all(is_inside), "{before} {page}");
    }
}

/// What the docs of `Part::html` warn of. As in Obsidian, a page can have an item without a list. In a `div`, that ends an item around
/// it, and in a `section` or as a fragment it does not.
#[test]
fn a_page_does_not_go_into_a_div_of_an_item() {
    let page = page("<li>x");
    assert_eq!(page, "<li dir=\"auto\">x</li>");
    check_around(&page);
    check_in_places(&page, 0, 12);
    let depth_of = |name: &str| {
        let around = format!("<ul><li><{name}>{page}</{name}><i>z</i></li></ul>");
        let is_last = |it: &Node| matches!(it, Node::Element(_, name, _) if name == "i");
        match tree(&around).into_iter().find(is_last) {
            Some(Node::Element(depth, ..)) => depth,
            _ => unreachable!(),
        }
    };
    assert_eq!((depth_of("section"), depth_of("div")), (2, 1));
}

/// Of a note. It is all that is on the page.
fn check_paragraph(source: &str, expected: &str) {
    check(source, &format!("<p dir=\"auto\">{expected}</p>"));
}

const LINK: &str = "target=\"_blank\" rel=\"noopener nofollow\"";

/// By the captures of batch 11, which are not in the corpus yet.
#[test]
fn as_captured() {
    for (source, expected) in [
        // block-tag-then-text
        (
            "<div>a</div> **b**\n**c**\n\nd\n",
            "<div>a</div> **b**\n**c**\n<p dir=\"auto\">d</p>",
        ),
        // block-ends-at-empty-line
        (
            "<div>\n*a*\n\n*b*\n</div>\n*c*\n",
            "<div>\n*a*\n<p dir=\"auto\"><em>b</em></p>\n</div>\n*c*",
        ),
        // inline-tag-alone-line
        ("<b>\n*a*\n</b>\n", "<b>\n*a*\n</b>"),
        // inline-tag-line-with-text
        (
            "<b>*a*</b>\n*c*\n",
            "<p dir=\"auto\"><b><em>a</em></b><br>\n<em>c</em></p>",
        ),
        // inline-tag-block-after-text
        (
            "a\n<b>\n*c*\n",
            "<p dir=\"auto\">a<br>\n<b><br>\n<em>c</em></b></p>",
        ),
        // block-tag-after-text
        (
            "a\n<div>*b*</div>\n*c*\n",
            "<p dir=\"auto\">a</p>\n<div>*b*</div>\n*c*",
        ),
        // custom-tag-alone-line
        ("<my-tag>\n*a*\n</my-tag>\n", "\n*a*\n"),
        // comment-ends-in-line
        (
            "<!-- a --> *b*\n*c*\n",
            "*b*\n<p dir=\"auto\"><em>c</em></p>",
        ),
        // comment-open-block
        ("<!-- a\n\n*b*\n", ""),
        // comment-short
        (
            "<!--> *a*\n\n<!---> *b*\n\nc <!--> *d* -->\n",
            "*a*\n *b*\n<p dir=\"auto\">c &lt;!--&gt; <em>d</em> --&gt;</p>",
        ),
        // comment-dashes
        (
            "a <!-- b -- c --> d\n\na <!-- b --- d --> e --> f\n",
            "<p dir=\"auto\">a &lt;!-- b -- c --&gt; d</p>\n<p dir=\"auto\">a &lt;!-- b --- d --&gt; e --&gt; f</p>",
        ),
        // script-ends-in-line
        (
            "<script>1</script> *a*\n*b*\n",
            "*a*\n<p dir=\"auto\"><em>b</em></p>",
        ),
        // pre-with-empty-line-open
        ("<pre>\na\n\n*b*\n", "<pre>a\n\n*b*\n</pre>"),
        // style-empty-lines
        (
            "<style>\n\n.a { color: red }\n\n</style>\n*b*\n",
            "<p dir=\"auto\"><em>b</em></p>",
        ),
        // textarea-empty-line
        (
            "<textarea>\na\n\n*b*\n</textarea>\n",
            "<textarea>a\n&lt;p&gt;&lt;em&gt;b&lt;/em&gt;&lt;br&gt;\n</textarea><p dir=\"auto\"></p>",
        ),
        // cdata-block
        (
            "<![CDATA[\na\n\n*b*\n]]>\n*c*\n",
            "<p dir=\"auto\"><em>c</em></p>",
        ),
        // cdata-inline
        ("a <![CDATA[*b*]]> c\n", "<p dir=\"auto\">a  c</p>"),
        // declaration
        (
            "<!DOCTYPE html>\n*a*\n\nb <!A c> d\n",
            "<p dir=\"auto\"><em>a</em></p>\n<p dir=\"auto\">b  d</p>",
        ),
        // indent-three-and-four
        (
            "   <div>*a*</div>\n\n    <div>*b*</div>\n",
            "   <div>*a*</div>\n<pre><code>&lt;div&gt;*b*&lt;/div&gt;\n</code>{button}</pre>",
        ),
        // closing-tag-starts-block
        ("</div>\n*a*\n", "*a*"),
        // tag-name-unknown-block
        (
            "<foo>*a*</foo>\n\n<foo>\n*b*\n",
            "<p dir=\"auto\"><em>a</em></p>\n\n*b*",
        ),
        // in-quote-ends
        (
            "> <div>\n> *a*\nb\n\n*c*\n",
            "<blockquote dir=\"auto\">\n<div>\n*a*\nb\n</div></blockquote>\n<p dir=\"auto\"><em>c</em></p>",
        ),
        // in-item-ends
        (
            "- <div>\n  *a*\n- *b*\n</div>\n\nc\n",
            "<ul>\n<li dir=\"auto\">\n<div>\n*a*\n</div></li>\n<li dir=\"auto\"><em>b</em>\n\n</li>\n</ul>\n<p dir=\"auto\">c</p>",
        ),
        // in-cell
        (
            "| a | b |\n| - | - |\n| <b>c | d</b> |\n| <i title=\"e|f\">g</i> | h |\n",
            "<table>\n<thead>\n<tr>\n<th dir=\"ltr\">a</th>\n<th dir=\"ltr\">b</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td dir=\"ltr\"><b>c</b></td>\n<td dir=\"ltr\">d</td>\n</tr>\n<tr>\n<td dir=\"ltr\">&lt;i title=\"e</td>\n<td dir=\"ltr\">f\"&gt;g</td>\n</tr>\n</tbody>\n</table>",
        ),
        // tag-with-newline
        (
            "a <b\n  title=\"c\"\n>d</b>\n",
            "<p dir=\"auto\">a &lt;b<br>\ntitle=\"c\"</p>\n<blockquote dir=\"auto\">\n<p>d</p>\n</blockquote>",
        ),
        // attribute-odd-names
        (
            "<b _a=\"1\" :b=\"2\" @c=\"3\" d.e=\"4\" 5=\"6\">f</b>\n",
            "<p dir=\"auto\">&lt;b _a=\"1\" :b=\"2\" @c=\"3\" d.e=\"4\" 5=\"6\"&gt;f</p>",
        ),
        // attribute-twice
        (
            "<b title=\"a\" title=\"c\">d</b>\n",
            "<p dir=\"auto\"><b title=\"a\">d</b></p>",
        ),
        // attribute-no-space
        (
            "<b title=\"a\"class=\"c\">d</b>\n",
            "<p dir=\"auto\">&lt;b title=\"a\"class=\"c\"&gt;d</p>",
        ),
        // attribute-entities
        (
            "<b title=\"a &amp; &quot;c&quot; &copy;\">d</b>\n",
            "<p dir=\"auto\"><b title=\"a &amp; &quot;c&quot; ©\">d</b></p>",
        ),
        // attribute-dir-lang
        (
            "<p dir=\"rtl\" lang=\"en\" hidden>a</p>\n",
            "<p dir=\"auto\" lang=\"en\" hidden=\"\">a</p>",
        ),
        // attribute-class-own
        (
            "<div class=\"callout\" data-callout=\"note\">a</div>\n",
            "<div class=\"callout\" data-callout=\"note\" dir=\"auto\">a</div>",
        ),
        // tag-escaped
        ("\\<b>a\\</b>\n", "<p dir=\"auto\">&lt;b&gt;a&lt;/b&gt;</p>"),
        // code-in-tag
        (
            "<b>`</b>`\n",
            "<p dir=\"auto\"><b><code>&lt;/b&gt;</code></b></p>",
        ),
        // tag-in-emphasis-crossing
        (
            "*a <b>c* d</b>\n",
            "<p dir=\"auto\"><em>a <b>c</b></em><b> d</b></p>",
        ),
        // link-in-link-tag
        (
            "<a href=\"a\">[[b]] [c](d)</a>\n",
            "<p dir=\"auto\"><a href=\"a\" target=\"_blank\" rel=\"noopener nofollow\"></a><a class=\"internal-link\" href=\"b\" data-href=\"b\" target=\"_blank\" rel=\"noopener nofollow\">b</a> [c](d)</p>",
        ),
        // link-tag-hash
        (
            "<a href=\"#a\">b</a>\n\n# a\n",
            "<p dir=\"auto\"><a href=\"#a\" target=\"_blank\" rel=\"noopener nofollow\">b</a></p>\n<h1 data-heading=\"a\" dir=\"auto\">a</h1>",
        ),
        // heading-tag-in-text
        (
            "a <h2>b</h2> c\n",
            "<p dir=\"auto\">a </p><h2 dir=\"auto\">b</h2> c<p dir=\"auto\"></p>",
        ),
        // table-text-outside
        (
            "<table>a<tr><td>b</table>c\n",
            "a<table><tbody><tr><td>b</td></tr></tbody></table>c",
        ),
        // paragraph-in-paragraph
        (
            "<p>a<p>b\n\n*c*\n",
            "<p dir=\"auto\">a</p><p dir=\"auto\">b\n</p><p dir=\"auto\"><em>c</em></p>",
        ),
        // div-in-span-unclosed
        (
            "a <span>b <div>c</span> d\n\n*e*\n",
            "<p dir=\"auto\">a <span>b </span></p><div>c d<p dir=\"auto\"></p>\n<p dir=\"auto\"><em>e</em></p></div>",
        ),
        // unclosed-in-item
        (
            "- <b>a\n- c\n\nd\n",
            "<ul>\n<li dir=\"auto\"><b>a</b></li><b>\n<li dir=\"auto\">c</li>\n</b></ul><b>\n<p dir=\"auto\">d</p></b>",
        ),
        // unclosed-details-then-heading
        (
            "<details><summary>a</summary>\n\n# b\n\nc\n",
            "<details><summary>a</summary>\n<h1 data-heading=\"b\" dir=\"auto\">b</h1>\n<p dir=\"auto\">c</p></details>",
        ),
        // html-head-body
        (
            "<html><head><title>a</title></head><body class=\"b\">c</body></html>\n",
            "c",
        ),
    ] {
        check(source, expected);
    }
}

#[test]
fn nothing_runs_or_loads_by_itself() {
    for (source, expected) in [
        (
            "<b onclick=\"a()\" ONLOAD=a onmouseover = 'a()'>c</b>",
            "<b>c</b>".to_string(),
        ),
        (
            "<b/onclick=\"a()\">c</b>",
            "&lt;b/onclick=\"a()\"&gt;c".into(),
        ),
        ("<img src=x onerror=alert(1)>", "".into()),
        (
            "<b accesskey=\"a\" contenteditable autofocus nonce=\"a\" part=\"a\" itemprop=\"b\" role=\"button\" \
          aria-label=\"d\">c</b>",
            "<b part=\"a\" role=\"button\" aria-label=\"d\">c</b>".into(),
        ),
        ("a<script>b</script>c", "ac".into()),
        ("a<style>b</style>c", "ac".into()),
        (
            "a<svg onload=\"b()\"><script>c</script><a href=\"d\">e</a></svg>f",
            "af".into(),
        ),
        ("a<svg/>f", "af".into()),
        ("a<math><mi>c</mi></math>f", "af".into()),
        (
            "a<template><b>c</b><template>d</template>e</template>f",
            "af".into(),
        ),
        (
            "a<noscript><b title=\"</noscript>c\">d</b></noscript>f",
            "ac\"&gt;df".into(),
        ),
        ("a<xmp><b></xmp>f", "af".into()),
        // The content of these is text up to the first end tag, and of those not.
        ("a<style><style></style>f", "af".into()),
        ("a<script><script></script>f", "af".into()),
        ("a<xmp><xmp></xmp>f", "af".into()),
        ("a<noembed>b</noembed>f", "af".into()),
        ("a<noframes>b</noframes>f", "af".into()),
        ("a<iframe><iframe></iframe>f", "af".into()),
        ("a<noembed><noembed></noembed>f", "af".into()),
        ("a<noframes><noframes></noframes>f", "af".into()),
        ("a<math><math></math>b</math>f", "af".into()),
        ("a<svg><svg></svg>b</svg>f", "af".into()),
        ("a<noscript><noscript></noscript>b</noscript>f", "af".into()),
        ("a<math/>f", "af".into()),
        (
            "a<textarea><textarea></textarea>f</textarea>g",
            "a<textarea>&lt;textarea></textarea>fg".into(),
        ),
        (
            "a<object data=\"b\"><embed src=\"c\">d</object>f",
            "adf".into(),
        ),
        (
            "a<form action=\"b\"><button formaction=\"c\" form=\"d\" popovertarget=\"e\">f</button></form>",
            "a<button>f</button>".into(),
        ),
        (
            "a<input type=\"image\" src=\"b\" formaction=\"c\">",
            "a<input>".into(),
        ),
        ("a<input type=\"password\">", "a<input>".into()),
        (
            "a<video autoplay poster=\"b\" src=\"c\"></video>",
            "a<video poster=\"b\" src=\"c\"></video>".into(),
        ),
        ("a<b is=\"d-e\">f</b>g", "ag".into()),
        ("a<b is=\"d-e\">f<b>g</b>h</b>i", "ai".into()),
        ("a<img is=\"d-e\" src=\"f\">g", "ag".into()),
        ("a<b><!-- c --><!-- d ><script> --></b>", "a<b></b>".into()),
        ("a<dialog open>b</dialog>c", "abc".into()),
        (
            "a<image src=\"b\" name=\"c\">",
            "a<img src=\"b\" referrerpolicy=\"no-referrer\">".into(),
        ),
        (
            "a<b class=c class=\"d\" id=e ID=f>g</b>",
            "a<b class=\"c\" id=\"e\">g</b>".into(),
        ),
        (
            "a<b data-a=1 DATA-B='2' data-=3>c</b>",
            "a<b data-a=\"1\" data-b=\"2\">c</b>".into(),
        ),
    ] {
        if expected.is_empty() {
            check(source, "<img src=\"x\" referrerpolicy=\"no-referrer\">");
        } else {
            check_paragraph(source, &expected);
        }
    }
    for source in [
        "<base href=\"https://example.com\">\n\na",
        "<meta http-equiv=\"refresh\" content=\"0;url=https://example.com\">\n\na",
        "<link rel=\"stylesheet\" href=\"https://example.com\">\n\na",
        "<script>\n\nb\n\n</script>\n\na",
        "<title>b</title>\n\na",
        "<html><head><title>b</title></head>\n\na",
        "<style>\n\nb</style>\n\na",
        "</div></p></li>\n\na",
    ] {
        check_paragraph(source, "a");
    }
    for source in ["a<plaintext>b\n\nc", "a<script>b\n\nc"] {
        check_paragraph(source, "a");
    }
}

#[test]
fn addresses_that_are_programs() {
    for address in [
        "javascript:a()",
        "JavaScript:a()",
        " javascript:a()",
        "\u{a0}javascript:a()",
        "java\u{3000}script:a()",
        "ascript:a()",
        "&#1;javascript:a()",
        "&#x1f;&#32;javascript:a()",
        "java&#9;script:a()",
        "java&Tab;script&NewLine;:a()",
        "java\tscript:a()",
        "java&#13;&#10;script:a()",
        "&#106;avascript:a()",
        "&#106avascript:a()",
        "&#x6A;avascript&colon;a()",
        "&#0000106;avascript&#58a()",
        "javascript&#x3A;a()",
        "vbscript:a()",
        "data:text/html,<script>a()</script>",
        "DATA:text/html;base64,PHNjcmlwdD4=",
    ] {
        check_paragraph(
            &format!("<a href=\"{address}\">b</a>"),
            &format!("<a {LINK}>b</a>"),
        );
        if !address.to_ascii_lowercase().starts_with("data") {
            let image = "a<img referrerpolicy=\"no-referrer\">";
            check_paragraph(&format!("a<img src=\"{address}\">"), image);
            // White space ends an address there, and is no part of a scheme.
            if !["Tab", "&#9", "\t", "&#13", "\u{a0}", "\u{3000}"]
                .iter()
                .any(|it| address.contains(it))
            {
                check_paragraph(&format!("a<img srcset=\"b 1x, {address} 2x\">"), image);
            }
        }
    }
    // No programs, but nothing that an image loads.
    for address in [
        "blob:https://example.com/a",
        "filesystem:https://example.com/a",
        "about:blank",
        "view-source:https://example.com",
        "ms-msdt:a",
        "app://a",
        "tauri://a",
        "a.b+c-d:e",
    ] {
        check_paragraph(
            &format!("<a href=\"{address}\">b</a>"),
            &format!("<a href=\"{address}\" {LINK}>b</a>"),
        );
        let image = "a<img referrerpolicy=\"no-referrer\">";
        check_paragraph(&format!("a<img src=\"{address}\">"), image);
        check_paragraph(&format!("a<img srcset=\"b 1x, {address} 2x\">"), image);
    }
    for address in [
        "https://example.com/a?b&amp;c#d",
        "HTTP://a",
        "mailto:a@b",
        "tel:1",
        "sms:1",
        "obsidian://a",
        "notesmith://a",
        "zotero://a",
        "file:///a",
        "a b.md",
        "../a:b",
        "#a:b",
        "?a:b",
        "//example.com",
        "1a:b",
        "ä:b",
        "",
        ":a",
        "java%09script:a",
        "java&#0;script:a",
        "javascript&copy=c",
    ] {
        let address = address.replace("&#0;", "\u{fffd}");
        check_paragraph(
            &format!("<a href=\"{address}\">b</a>"),
            &format!("<a href=\"{address}\" {LINK}>b</a>"),
        );
    }
}

#[test]
fn addresses_of_images() {
    for address in [
        "http://a/b.png",
        "https://a/b.png",
        "data:image/png;base64,YQ==",
        "b.png",
        "//a/b.png",
    ] {
        // As in Obsidian, by captures that are not in the corpus yet.
        let set = if address.starts_with("data:") {
            String::new()
        } else {
            format!(" srcset=\"{address} 2x\"")
        };
        let image = format!("<img src=\"{address}\"{set} referrerpolicy=\"no-referrer\">");
        check_paragraph(
            &format!("a<img src=\"{address}\" srcset=\"{address} 2x\">"),
            &format!("a{image}"),
        );
    }
    for address in ["file:///a.png", "mailto:a", "obsidian://a"] {
        let image = "a<img referrerpolicy=\"no-referrer\">";
        check_paragraph(
            &format!("a<img src=\"{address}\" srcset=\"{address} 2x\">"),
            image,
        );
    }
}

/// Has all files but `none`, and an address for each but `lost`.
struct Found;

impl Resolver for Found {
    fn file(&self, _: &str, link: &str) -> Option<String> {
        (link != "none").then(|| link.into())
    }

    fn address(&self, file: &str) -> Option<String> {
        (file != "lost").then(|| format!("http://vault/{file}"))
    }
}

fn page_with_files(source: &str) -> String {
    first_part(source, &Found)
}

/// By `link-html/tag-picture`, and for sounds and videos as a guess.
#[test]
fn files_of_the_vault() {
    for (address, expected) in [
        ("../b.png", " src=\"http://vault/../b.png\""),
        ("a%20b.png", " src=\"http://vault/a b.png\""),
        ("&quot;>b", " src=\"http://vault/&quot;&gt;b\""),
        ("none", " src=\"none\""),
        ("lost", ""),
        ("https://a/b.png", " src=\"https://a/b.png\""),
        ("file:///b.png", ""),
        (" javascript:a", ""),
    ] {
        let page = page_with_files(&format!("a<img src=\"{address}\">"));
        let image = format!("<img{expected} referrerpolicy=\"no-referrer\">");
        assert_eq!(page, format!("<p dir=\"auto\">a{image}</p>"));
    }
    for name in ["audio", "video"] {
        let page = page_with_files(&format!("a<{name} src=b></{name}>"));
        let expected = format!("a<{name} src=\"http://vault/b\"></{name}>");
        assert_eq!(page, format!("<p dir=\"auto\">{expected}</p>"));
    }
    // Links stay as they are: whoever opens one looks for the file.
    assert_eq!(
        page_with_files("a<a href=b>c</a>"),
        page("a<a href=b>c</a>")
    );
}

/// A card has a `div`, which would end the paragraph for a browser. So it is a part, and what the note leaves open goes on behind it.
#[test]
fn embeds_beside_html() {
    let page = page_with_files("<i>a ![[x.zip]] b");
    assert!(
        page.starts_with("<p dir=\"auto\"><i>a <span ") && page.ends_with("></span> b</i></p>"),
        "{page}"
    );
    let mut next = random(0x9E37_79B9_7F4A_7C15);
    let embeds = [
        "![[a.png]]",
        "![[a.zip]]",
        "![[a.canvas|b]]",
        "![[a.mp4]]",
        "![[a.pdf]]",
        "![[none]]",
    ];
    for _ in 0..if cfg!(debug_assertions) {
        3_000
    } else {
        100_000
    } {
        let mut source = String::new();
        for _ in 0..next(12) {
            source += PIECES[next(PIECES.len())];
            source += embeds.get(next(12)).copied().unwrap_or_default();
        }
        let note = parse(&source).unwrap();
        let page = write_parts(&note, "a.md", &Options::default(), 0xAB, &Found).unwrap();
        parts::check_parts(&page);
    }
}

#[test]
fn values_are_escaped() {
    let title = |value: &str| format!("<b title=\"{value}\">c</b>");
    for (source, expected) in [
        ("&quot; onclick=&quot;a()", "&quot; onclick=&quot;a()"),
        (
            "&quot;><script>a()</script>",
            "&quot;&gt;&lt;script&gt;a()&lt;/script&gt;",
        ),
        ("&lt;/title>&amp;lt;", "&lt;/title&gt;&amp;lt;"),
        ("&amp;quot;", "&amp;quot;"),
        ("&copy;&copy &copya &copy=", "©© &amp;copya &amp;copy="),
        ("&#34;&#x22", "&quot;&quot;"),
        ("`${a}`{{b}}", "`${a}`{{b}}"),
    ] {
        check_paragraph(&title(source), &title(expected));
    }
    check_paragraph("<b title='\"'>c</b>", "<b title=\"&quot;\">c</b>");
    check_paragraph(
        "a<title></p><script>b</title >c",
        "a<title>&lt;/p&gt;&lt;script&gt;b</title>c",
    );
    check_paragraph(
        "a<textarea>&lt;/textarea>&amp;lt;<b></textarea>c",
        "a<textarea>&lt;/textarea&gt;&amp;lt;&lt;b&gt;</textarea>c",
    );
    // A browser does not need it there, but another reader could.
    for tag in ["title", "textarea"] {
        let page = page(&format!("a<{tag}><b></{tag}>c"));
        assert!(page.contains(&format!("<{tag}>&lt;b></{tag}>")), "{page}");
    }
}

/// The first decision of the maintainer.
#[test]
fn a_frame_is_a_link() {
    let link =
        |href: &str, text: &str| format!("<a{href} class=\"external-link\" {LINK}>{text}</a>");
    let to = "https://example.com/a?b&amp;c";
    check(
        &format!(
            "<iframe src=\"{to}\" onload=\"a()\" srcdoc=\"b\" allow=\"*\" style=\"color:red\"></iframe>"
        ),
        &link(&format!(" href=\"{to}\""), to),
    );
    check_paragraph(
        "a <iframe src=\"javascript:b()\"><script>c</script></iframe> d",
        &format!("a {} d", link("", "javascript:b()")),
    );
    check_paragraph("a <iframe srcdoc=\"b\">c</iframe> d", "a  d");
    check_paragraph("a <iframe src=\" \">c</iframe> d", "a  d");
    check_paragraph(
        "a <iframe src=\"b\"> c",
        &format!("a {}", link(" href=\"b\"", "b")),
    );
}

/// The third decision.
#[test]
fn names_that_the_viewer_acts_on() {
    check_paragraph(
        "<a class=\"internal-link\" data-href=\"b\" href=\"b\">c</a>",
        &format!("<a href=\"b\" {LINK}>c</a>"),
    );
    check_paragraph(
        "<b class=\"a  internal-link\tb tag\" id=\"fn-1-0\" data-task=\"x\" data-Href=\"a\" name=\"__TAURI__\">c</b>",
        "<b class=\"a b\">c</b>",
    );
    check_paragraph(
        "a<input type=\"checkbox\" class=\"task-list-item-checkbox\" checked>",
        "a<input type=\"checkbox\" checked>",
    );
    for class in [
        "internal-link",
        "external-link",
        "task-list-item",
        "task-list-item-checkbox",
        "contains-task-list",
        "is-checked",
        "footnote-ref",
        "footnote-link",
        "footnote-backref",
        "footnotes",
        "copy-code-button",
        "math",
        "math-block",
        "math-inline",
        "mermaid",
        "node-insert-event",
        "frontmatter",
        "tag",
        "audio-embed",
        "canvas-embed",
        "embed-title",
        "file-embed",
        "file-embed-icon",
        "file-embed-title",
        "image-embed",
        "inline-embed",
        "internal-embed",
        "media-embed",
        "pdf-embed",
        "video-embed",
    ] {
        check_paragraph(&format!("<b class=\"{class}\">c</b>"), "<b>c</b>");
    }
    for name in [
        "callout-fold",
        "footnote-id",
        "footref",
        "heading",
        "highlight",
        "href",
        "task",
        "tooltip-position",
    ] {
        check_paragraph(
            &format!("<b data-{name}=\"a\" data-{name}s=\"b\">c</b>"),
            &format!("<b data-{name}s=\"b\">c</b>"),
        );
    }
    // All that reads them is exact.
    for kept in [
        "class=\"Tag Internal-Link Svelte-x\"",
        "id=\"FN-1\"",
        "id=\"FnRef-1\"",
        "id=\"NotesmithCaptures\"",
        "id=\"requestidlecallback\"",
        // Not at the start.
        "id=\"my-fn-1__\"",
    ] {
        check_paragraph(&format!("<b {kept}>c</b>"), &format!("<b {kept}>c</b>"));
    }
    check_paragraph("<b DATA-Href=\"a\">c</b>", "<b>c</b>");
    for id in ["fn-1", "fnref-1", "__TAURI__", "__"] {
        check_paragraph(&format!("<b id=\"{id}\">c</b>"), "<b>c</b>");
    }
    // What a browser has as a property of `document` or `window` itself is not hidden by these.
    check_paragraph(
        "<b id=\"location\" name=\"cookie\" class=\"a\u{a0}b callouts\">c</b>",
        "<b id=\"location\" name=\"cookie\" class=\"a\u{a0}b callouts\">c</b>",
    );
    check_paragraph(
        "a<img name=\"body\" id=\"b\">",
        "a<img id=\"b\" referrerpolicy=\"no-referrer\">",
    );
}

/// What stands in the sources of the app: all that acts on something in a note, or shows or hides it by its name. A new name there
/// has to come into the lists of the writer too.
#[test]
fn names_in_the_sources_of_the_viewer() {
    let app = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/app/src/");
    let read = |file: &str| std::fs::read_to_string(format!("{app}{file}")).expect(file);
    let mut classes = std::collections::BTreeSet::new();
    let mut data = std::collections::BTreeSet::new();
    let name = |text: &str| -> String {
        let is_of_name = |it: &char| it.is_ascii_alphanumeric() || *it == '-';
        text.chars().take_while(is_of_name).collect()
    };
    let is_class = |it: &str| it.starts_with(|it: char| it.is_ascii_lowercase());
    for file in [
        "lib/components/NoteViewer.svelte",
        "lib/safe-html.ts",
        "lib/editor/code-highlighting.ts",
        "app.css",
        "styles/mode-default.css",
        "styles/mode-high-contrast.css",
        "styles/themes/dark.css",
        "styles/themes/light.css",
        "styles/themes/split.css",
    ] {
        let source = read(file);
        for part in source.split("data-").skip(1) {
            data.insert(name(part));
        }
        for part in source.split("dataset.").skip(1) {
            data.insert(name(part));
        }
        for line in source.lines() {
            let is_styles = file.ends_with(".css") && !line.contains([':', '@']);
            let selector = if line.contains("closest('") || line.contains("querySelector") {
                let from = line.split_once("('").map(|(_, it)| it);
                from.and_then(|it| it.split("')").next())
            } else {
                // What is before that counts only for the component.
                line.split_once(":global(").map(|(_, it)| it)
            };
            let selector = selector.or(is_styles.then_some(line)).unwrap_or_default();
            for part in selector.split('.').skip(1) {
                classes.insert(name(part));
            }
            if let Some((_, part)) = line.split_once("classList.add('") {
                classes.insert(name(part));
            }
            if let Some((_, part)) = line.split_once("NOTE_CLASS = '") {
                classes.insert(name(part));
            }
        }
    }
    classes.retain(|it| is_class(it));
    // Colours within code that has them already, for which the class of the code counts.
    classes.retain(|it| !it.starts_with("tok-"));
    data.retain(|it| !it.is_empty());
    // Of a capture, `raw-html/`. Without `data-fold` it is only a colour.
    assert!(classes.remove("callout") && data.remove("callout"));
    for expected in [
        "wikilink",
        "callout-title",
        "callout-body",
        "callout-bug",
        "note-html",
    ] {
        assert!(classes.contains(expected), "{expected}: {classes:?}");
    }
    for expected in ["fold", "target", "path", "toggle-task", "tone"] {
        assert!(data.contains(expected), "{expected}: {data:?}");
    }
    for class in &classes {
        check_paragraph(&format!("<b class=\"{class}\">c</b>"), "<b>c</b>");
    }
    for name in &data {
        check_paragraph(&format!("<b data-{name}=\"a\">c</b>"), "<b>c</b>");
    }
    // Of a component of Svelte, and of parts of the app that no note is in, but which look in all of the window.
    for class in [
        "svelte-1a2b3c",
        "svelte-x",
        "cm-lp-table-context-menu",
        "agent-notelink",
    ] {
        check_paragraph(
            &format!("<b class=\"{class} x\">c</b>"),
            "<b class=\"x\">c</b>",
        );
    }
    check_paragraph("<b class=\"svelte é\">c</b>", "<b class=\"svelte é\">c</b>");
    check_paragraph("<b data-note-target=\"a\">c</b>", "<b>c</b>");
}

/// Notes `n0.md`, `n1.md` and so on, with these texts. The pictures of a note are in its folder.
struct Notes<'t>(&'t [String]);

impl Resolver for Notes<'_> {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        let folder = note.rsplit_once('/').map_or("", |(folder, _)| folder);
        if [".png", ".zip", ".canvas"]
            .iter()
            .any(|it| link.ends_with(it))
        {
            return Some(format!("{folder}/{link}"));
        }
        let number: usize = link.strip_prefix('n')?.parse().ok()?;
        (number < self.0.len()).then(|| format!("f{number}/n{number}.md"))
    }

    fn address(&self, file: &str) -> Option<String> {
        Some(format!("http://vault/{file}"))
    }

    fn text(&self, file: &str, _: usize) -> Option<std::borrow::Cow<'_, str>> {
        let number = file.rsplit_once("/n")?.1.strip_suffix(".md")?;
        Some(self.0.get(number.parse::<usize>().ok()?)?.as_str().into())
    }
}

fn page_with_notes(source: &str, notes: &[String]) -> Page {
    parts::parts(source, "a.md", notes)
}

/// The only thing that a note can have right in a table, and that a browser leaves there.
#[test]
fn hidden_fields_stay_in_a_table() {
    for (field, stays) in [
        ("<input type=hidden value=x>", true),
        ("<INPUT value=\" type=text\" TYPE=Hidden>", true),
        ("<input type=\"hid&#100;en\">", true),
        ("<input type=hidden type=text>", true),
        ("<input type=text type=hidden>", false),
        ("<input type=\"hidden \">", false),
        ("<input value=\" type=hidden\">", false),
        ("<input>", false),
        ("<hr type=hidden>", false),
    ] {
        for source in [
            format!("<table>{field}<tr><td>a</td></tr></table><wbr>"),
            format!("<table><tr>{field}<td>a</td></tr></table><wbr>"),
            format!("<table><tbody>b{field}c <tr><td>a</td></tr></table><wbr>"),
            format!("<table><colgroup><col>{field}<tr><td>a</td></tr></table><wbr>"),
            format!("<p><b>a</p><table> {field} <tr><td>a</td></tr></table><wbr>"),
            format!("<table><td><table><i>a</i>{field}</table></td></table><wbr>"),
        ] {
            let page = page(&source).replace(BUTTON, "");
            check_balance(&page);
            assert_eq!(shape(&page), shape(&source), "{source}\n{page}");
            let field = page.find("<input").or(page.find("<hr")).unwrap();
            let table = page[..field].rfind("<table");
            let is_in = table.is_some_and(|at| !page[at..field].contains("</table"));
            // The one in a cell is in the table around it in any case.
            if !source.starts_with("<table><td>") {
                assert_eq!(is_in, stays, "{source}\n{page}");
            }
        }
    }
    // In an element that is not on the page it moves with that.
    for (source, same) in [
        (
            "<table><x><input type=hidden></x><tr><td>a</td></tr></table><wbr>",
            "<input><table><tr><td>a</td></tr></table><wbr>",
        ),
        (
            "<table><x><input type=hidden> </x> <tr><td>a</td></tr></table><wbr>",
            "<input> <table> <tr><td>a</td></tr></table><wbr>",
        ),
        (
            "<table><x></x><input type=hidden><tr><td>a</td></tr></table><wbr>",
            "<table><input type=hidden><tr><td>a</td></tr></table><wbr>",
        ),
        (
            "<table><x><tr><input type=hidden><td>a</td></tr></table><wbr>",
            "<table><tr><input type=hidden><td>a</td></tr></table><wbr>",
        ),
    ] {
        let page = page(source);
        check_balance(&page);
        assert_eq!(shape(&page), shape(same), "{source}\n{page}");
    }
    // Not all browsers read one in a `select`.
    assert!(
        !page("<table><select><input type=hidden></select><tr><td>a</table>").contains("<input")
    );
    // A table with one is still alone, and its cells have directions.
    assert!(page("<table><input type=hidden><td>a</table>").contains("<td dir"));
    assert!(!page("<table><input><td>a</table>").contains("<td dir"));
}

/// Drawings. By the standard, and for Chromium, WebKit and Firefox, what is still open though its block has ended starts again before one,
/// but not for html5ever. So it gets an `x` instead, before which it does that.
const DRAWINGS: [&str; 5] = [
    "<svg></svg>",
    "<svg/>",
    "<svg><path/>c</svg>",
    "<math></math>",
    "<math><mi>c</mi></math>",
];

/// The same tree without the elements that are not on our page. What is in them is there.
fn shape_of_ours(html: &str) -> Vec<Node> {
    let mut html = html.to_string();
    for drawing in DRAWINGS {
        html = html.replace(drawing, "<x></x>");
    }
    let mut nodes: Vec<Node> = Vec::new();
    let mut gone: Vec<usize> = Vec::new();
    for node in tree_of_note(&html) {
        let (Node::Element(depth, ..) | Node::Text(depth, _)) = node;
        while gone.last().is_some_and(|it| *it >= depth) {
            gone.pop();
        }
        let at = depth - gone.len();
        match node {
            Node::Element(_, name, _)
                if matches!(name.as_str(), "x" | "my-tag" | "embed" | "form" | "object") =>
            {
                gone.push(depth);
            }
            Node::Element(_, name, _) => nodes.push(Node::Element(at, name, Default::default())),
            Node::Text(_, text) => match nodes.last_mut() {
                Some(Node::Text(it, last)) if *it == at => *last += &text,
                _ => nodes.push(Node::Text(at, text)),
            },
        }
    }
    nodes
}

/// What is not on our page, but has started again before it what is still open though its block has ended.
const LEFT_OUT: [&str; 9] = [
    "<svg></svg>",
    "<svg/>",
    "<svg><path/>c</svg>",
    "<math></math>",
    "<math><mi>c</mi></math>",
    "<x></x>",
    "<my-tag></my-tag>",
    "<embed>",
    "<object></object>",
];

/// What can be behind it, each with its own way through the cleaner.
const BEHIND: [&str; 33] = [
    "",
    " ",
    "x",
    "<textarea>x</textarea>",
    "<select><option>x</option></select>",
    "<button>x</button>",
    "<input>",
    "<input type=hidden>",
    "<input type=checkbox>",
    "<pre>x</pre>",
    "<hr>",
    "<br>",
    "</br>",
    "<wbr>",
    "<img>",
    "<details><summary>x</summary>y</details>",
    "<div>x</div>",
    "<p>x</p>",
    "</p>",
    "</div>",
    "<h1>x</h1>",
    "<ul><li>x</li></ul>",
    "<dl><dt>x<dd>y</dl>",
    "<table><tr><td>x</td></tr></table>",
    "<table>x<tr><td>y</table>",
    "<tr><td>x",
    "<a href=y>x</a>",
    "<u>x</u>",
    "<ruby>x<rt>y</rt></ruby>",
    "<video></video>",
    "</b>x",
    "</i>x",
    "</p><form></form>",
];

#[test]
fn what_starts_again_before_what_is_left_out_is_around_what_is_behind_it() {
    for around in [
        "<p><b>a</p>",
        "<p><i><b>a</p>",
        "<p><b>a</p><div>",
        "<p><i><b><u>a</p>",
        "<table><b></table>",
        "<table><i>a<tr>",
        "<table><i>a<b>b<tbody>",
        "<table><i>a<col>",
        "<table><tr><td><b><p><i>a</p>",
        "<b>",
        "",
    ] {
        for left_out in LEFT_OUT {
            for between in ["", "\0", "</>", "<!-- c -->", " ", "\0</><!x>\0"] {
                for behind in BEHIND {
                    let source =
                        format!("<div>{around}{between}{left_out}{between}{behind}after<wbr>");
                    let page = page(&source).replace(BUTTON, "");
                    check_left_out(&source, &page);
                }
            }
        }
    }
}

/// A format with nothing in it can be seen, as `code` has a colour behind it. So there is none for what is left out.
#[test]
fn nothing_starts_again_for_what_is_left_out_alone() {
    for around in [
        "<div><p><code>a</p>",
        "<div><p><i>a<code>b</p>",
        "<div><p><code>a</p><p><table><tr><td>c</table>",
        "<table><code>a<tr>",
        "<table><code></table>",
    ] {
        for behind in [
            "",
            "</code>",
            "</code>x",
            "</i>x",
            "</i></code>x",
            "</div>",
            "</p>",
            "</x>",
            "<!-- c --></code>",
            "<svg></svg></code>",
            "<hr></code>x",
            "<div></code></div>",
            "<div></code>x</div>",
            "<div><p></code></p></div>",
            "<div></i></code></div>",
            "<div></div><p></code></p>",
            "<div>x</div><p></code></p>",
            // With a word in it the format is there, and a browser has an empty one in the `div`.
            "x<div></code></div>",
            "<u>x</u><div></code></div>",
            "<div><x></x></div></code>x",
            "<tr><td>x",
            "\n\n- [ ] task",
        ] {
            // A browser has the `hr`, the `p` and the first `div` in the format, and without what is left out they are not. Nor is the white
            // space in a table. So this compares only the words, and how many formats have nothing in them.
            let words_and_empty = |source: &str| {
                let page = page(source);
                check_balance(&page);
                let (nodes, count) = without_empty(shape(&page));
                let mut words = String::new();
                for node in &nodes {
                    if let Node::Text(_, text) = node {
                        words.extend(text.split_whitespace());
                    }
                }
                (words, count)
            };
            for left_out in LEFT_OUT {
                let source = format!("{around}{left_out}{behind}");
                assert_eq!(
                    words_and_empty(&source),
                    words_and_empty(&format!("{around}{behind}")),
                    "{source}\n{}",
                    page(&source)
                );
            }
        }
        // Nor does it count for the length of a page. This one is longer than its source, which has to fit too.
        for left_out in LEFT_OUT {
            let before = "<p>x</p>".repeat(20);
            for behind in ["", "<div></code></div>", "<div>x</code></div>"] {
                let with = |it: &str| format!("{before}{around}{it}{behind}");
                let source = with(left_out);
                let room = room_for_a_while(&with("<form>"));
                assert_eq!(
                    room_for_a_while(&source),
                    room,
                    "{source}\n{}",
                    page(&source)
                );
            }
        }
    }
    // What the author wrote stays, also with what is around it.
    for (source, stays) in [
        (
            "<div><p><code>a</p><svg></svg><u></u></div>",
            "<code><u></u></code>",
        ),
        (
            "<div><code></code><svg></svg><b></b></div>",
            "<code></code><b></b>",
        ),
        ("<div><b><svg></svg></b></div>", "<b></b>"),
    ] {
        assert!(page(source).contains(stays), "{source}\n{}", page(source));
    }
}

/// Many, with many formats: nothing of that is on the page, and the formats still start again behind it.
#[test]
fn what_is_left_out_many_times_costs_nothing() {
    let formats: String = (0..200)
        .map(|it| format!("<font color=\"#{it:06}\">"))
        .collect();
    let source = format!(
        "<div><p>{formats}a</p>{}<p>b",
        "<div><svg></svg></div>".repeat(20_000)
    );
    let page = page(&source);
    check_balance(&page);
    assert_eq!(page.matches("<font").count(), 400);
    // At the most that can start again, some of those that wait for the `x` do not.
    let formats: String = (1..200)
        .map(|it| format!("<font color=\"#{it:06}\">"))
        .collect();
    let source = format!(
        "<div><p>{formats}a</p>{}<svg></svg>x<wbr>",
        "<p>b</p>".repeat(50)
    );
    let page = self::page(&source);
    check_balance(&page);
    assert_eq!(page.matches("<font").count(), 199 + 10_000);
}

/// By Chromium, WebKit and Firefox, as html5ever does not know all of them.
#[test]
fn what_a_browser_starts_again_before() {
    let with = |gone: &str| {
        page(&format!(
            "<div><p><b>a</p>{gone}<textarea>x</textarea>y<wbr>"
        ))
    };
    let again = with("<wbr>").replacen("<wbr>", "", 1);
    assert!(again.contains("</p><b><textarea>x</textarea>y"), "{again}");
    for gone in LEFT_OUT.into_iter().chain([
        "<xmp>c</xmp>",
        "<keygen>",
        "<nobr></nobr>",
        "<applet></applet>",
        "<b is=x>c</b>",
    ]) {
        assert_eq!(with(gone), again, "{gone}");
    }
    let not = with("");
    assert!(not.contains("</p><textarea>x</textarea><b>y"), "{not}");
    for gone in [
        "<listing></listing>",
        "<rb></rb>",
        "<rtc></rtc>",
        "<search></search>",
        "<form></form>",
        "<dialog></dialog>",
        "<noscript></noscript>",
        "<iframe></iframe>",
        "<script></script>",
        "<style></style>",
        "<template></template>",
        "<param>",
        "<track>",
        "<link>",
        "<meta>",
        "<div is=x>c</div>",
        "</x>",
        "<!-- c -->",
    ] {
        assert_eq!(with(gone), not, "{gone}");
    }
    // Where nothing does that, a table is still alone in its paragraph.
    let with = |gone: &str| page(&format!("<div><p><table><tr><td>c</table>{gone}</p></div>"));
    for gone in LEFT_OUT {
        assert_eq!(with(gone), with(""), "{gone}");
    }
}

/// The same for what the writer makes, and what is another thing on our page: as behind a `wbr`, which is there.
#[test]
fn what_starts_again_is_around_what_the_writer_makes() {
    for behind in [
        "<iframe src=\"https://example.com\"></iframe>",
        "<iframe></iframe><textarea>x</textarea>",
        "x<u>y</u>",
        "\n\n- [ ] task\n- [x] done",
        "\n\ntext [link](https://example.com) `code`",
        "\n\n[[a|link]] ![[b.png]]",
        "\n\n# heading",
        "\n\n---",
        "\n\n```js\ncode\n```",
        "\n\n> [!note] title\n> text",
        "\n\n| a |\n|---|\n| b |",
        "\n\n<textarea>x</textarea>",
        "\n\n$x$ and a[^1]\n\n[^1]: b",
    ] {
        for around in [
            "<div><p><b>a</p>",
            "<div><p><i><b>a</p></div>",
            "<div><b>a",
            "<div><p><b>a</p><p><table><tr><td>c</table>",
            "<p><b>a</p><p><table><tr><td><p>c</p></table>",
            "<p><b>a</p><p><table><tr><td><p>c</p><tr>",
            "<section><p><i><b>a</p><div><p><table><tr><td><p>c</p></table></div>",
            "<table><tr><td>c<tr><b>a<tr>",
        ] {
            for left_out in LEFT_OUT {
                let with = |it: &str| page(&format!("{around}{it}{behind}"));
                // As long, so that the places in the note are the same.
                let wbr = format!("<wbr{}>", " ".repeat(left_out.len() - "<wbr>".len()));
                let (page, same) = (with(left_out), with(&wbr));
                check_balance(&page);
                assert_eq!(
                    page,
                    same.replacen("<wbr>", "", 1),
                    "{around}{left_out}{behind}"
                );
            }
        }
    }
}

/// Without formats that have nothing in them, and how many that are.
fn without_empty(nodes: Vec<Node>) -> (Vec<Node>, usize) {
    let (mut kept, count): (Vec<Node>, _) = (Vec::new(), nodes.len());
    // Backwards, what is in one comes first.
    for node in nodes.into_iter().rev() {
        let is_in = |depth: usize| {
            let last = kept.last();
            last.is_some_and(|(Node::Element(it, ..) | Node::Text(it, _))| *it > depth)
        };
        let is_empty = matches!(&node, Node::Element(depth, name, _)
            if matches!(name.as_str(), "b" | "i" | "u" | "code") && !is_in(*depth));
        if !is_empty {
            kept.push(node);
        }
    }
    kept.reverse();
    // Two texts beside one of them are one now.
    kept.dedup_by(|it, before| match (it, before) {
        (Node::Text(depth, text), Node::Text(at, last)) if depth == at => {
            last.push_str(text);
            true
        }
        _ => false,
    });
    let gone = count - kept.len();
    (kept, gone)
}

/// The page has the tree of the browser, but for formats that are there only for what is left out. So there are no more empty ones than
/// without that.
fn check_left_out(source: &str, page: &str) {
    check_balance(page);
    let (own, count) = without_empty(shape_of_ours(page));
    let (native, _) = without_empty(shape_of_ours(source));
    assert_eq!(own, native, "{source:?}\n{page}");
    let mut rest = source.to_string();
    for left_out in LEFT_OUT {
        rest = rest.replace(left_out, "");
    }
    let (_, most) = without_empty(shape(&self::page(&rest).replace(BUTTON, "")));
    assert!(count <= most, "{source:?}\n{page}");
}

/// Where a hidden field can be, as `F`.
const PLACES: [&str; 26] = [
    "<div>F</div>",
    "<div><x>F</x></div>",
    "<p><b>a</p>F",
    "<div><table>F<tr><td>a</table></div>",
    "<div><table><tbody>F<tr><td>a</table></div>",
    "<div><table><tr>F<td>a</table></div>",
    "<div><table><tr><td>aF</table></div>",
    "<div><table><caption>aF</caption></table></div>",
    "<div><table><colgroup>F<tr><td>a</table></div>",
    "<div><table><b>F</b><tr><td>a</table></div>",
    "<div><table><div>F</div><tr><td>a</table></div>",
    "<div><table><x>F</x><tr><td>a</table></div>",
    "<div><table><x></x>F<tr><td>a</table></div>",
    "<div><table><i>b<tbody>F<tr><td>a</table></div>",
    "<div><table><i>b<tbody><x>F</x><tr><td>a</table></div>",
    "<div><table><i>b<tbody><x></x>F<tr><td>a</table></div>",
    "<div><table><i>b<tbody><p><x>F</x></p><tr><td>a</table></div>",
    "<div><table><i>b<b>c<tbody><x></b>F<tr><td>a</table></div>",
    "<div><table><i>b<b>c<u>d<tbody><x></b>F<tr><td>a</table></div>",
    "<div><table><b>b<tbody><x>q</b>F<tr><td>a</table></div>",
    "<div><table><b>b<tbody><x><br></b>F<tr><td>a</table></div>",
    "<div><table><i>b<tbody><p>F</p><tr><td>a</table></div>",
    "<div><table><i>b<tbody><x><tr>F<td>a</table></div>",
    "<div><table><i>b<tbody><p><x></p>F<tr><td>a</table></div>",
    "<div><table><tr><td><table>F<tr><td>a</table></table></div>",
    "<div><table><tr><td><table><i>b<tr><x>F</x><td>a</table></table></div>",
];

/// How much longer than the page the limit has to be, for what is on it only for a while.
fn room_for_a_while(source: &str) -> usize {
    let note = parse(source).unwrap();
    let fits = |most_html: &usize| {
        let options = Options {
            most_html: *most_html,
            ..Options::default()
        };
        write_parts(&note, "a.md", &options, 0xAB, &NoFiles).is_ok()
    };
    let length = page(source).len();
    (length..).find(fits).unwrap() - length
}

#[test]
fn hidden_fields_are_where_a_browser_has_them() {
    for place in PLACES {
        let with = |kind: &str| place.replace('F', &format!("<input type=\"{kind}\">")) + "<wbr>";
        for kind in ["hidden", "HIDDEN", "hidden ", "number"] {
            let source = with(kind);
            let page = page(&source);
            check_balance(&page);
            let (expected, _) = without_empty(shape_of_ours(&source));
            let (own, _) = without_empty(shape_of_ours(&page));
            assert_eq!(own, expected, "{source}\n{page}");
            // What tells `moved.rs` that one stays is not on the page, and does not count for its length.
            assert!(!page.contains("<!") && !page.contains("&#"), "{page}");
            let other = with(&kind.to_lowercase().replace("hidden", "number"));
            assert_eq!(
                room_for_a_while(&source),
                room_for_a_while(&other),
                "{source}"
            );
        }
    }
}

/// What is not on our page for other reasons. Before most of it a browser starts again what is still open, and then the field is in that.
#[test]
fn hidden_fields_behind_what_is_left_out() {
    let with = |before: &str| {
        let source = format!(
            "<div><table><i>b<tbody>{before}<input type=hidden><tr><td>a</table></div><wbr>"
        );
        page(&source)
    };
    let (again, not) = (with("<x></x>"), with(""));
    assert!(
        again.contains("<i>b</i><i><input type=\"hidden\"></i><table>"),
        "{again}"
    );
    assert!(not.contains("<table><tbody><input"), "{not}");
    for left_out in [
        "<svg></svg>",
        "<svg/>",
        "<math></math>",
        "<embed>",
        "<b is=x>c</b>",
    ] {
        assert_eq!(with(left_out), again, "{left_out}");
    }
    for left_out in [
        "<form>",
        "<script></script>",
        "<link>",
        "<div is=x>c</div>",
        "<!-- c -->",
    ] {
        assert_eq!(with(left_out), not, "{left_out}");
    }
    // It is around a block behind it too.
    let page = with("<x></x><p>");
    assert!(
        page.contains("<i>b</i><i><p") && page.contains("><input type=\"hidden\"></p></i><table>"),
        "{page}"
    );
    // This one moves, and is a block.
    let page = with("<dialog>");
    assert!(
        page.contains("<i>b</i><input type=\"hidden\"><table>"),
        "{page}"
    );
}

/// Around them, what is not on our page and what starts again. Without links, which go into one another only for a browser.
#[test]
fn hidden_fields_among_others_are_where_a_browser_has_them() {
    const TAGS: [&str; 10] = [
        "i", "b", "u", "p", "div", "table", "tbody", "tr", "td", "caption",
    ];
    const X: [&str; 6] = [
        "<x><input type=hidden>",
        "<x></x><input type=hidden>",
        "<x></b><input type=hidden>",
        "<x><input type=\"hidden \">",
        "<x><tr><input type=hidden>",
        "<x>q</x>",
    ];
    let mut next = random(0x1234_5678_9ABC_DEF1);
    for _ in 0..if cfg!(debug_assertions) {
        30_000
    } else {
        1_000_000
    } {
        let mut source = "<div><table>".to_string();
        for _ in 0..next(9) {
            source += &match next(10) {
                8.. => X[next(6)].to_string(),
                0..4 => format!("<{}>", TAGS[next(10)]),
                4..6 => format!("</{}>", TAGS[next(10)]),
                6 => "<input type=hidden>".to_string(),
                _ => ["q", "<br>", " ", "<input type=\"hidden \">"][next(4)].to_string(),
            };
        }
        source += "<input type=hidden><wbr>";
        let page = page(&source);
        check_balance(&page);
        let (expected, _) = without_empty(shape_of_ours(&source));
        let (own, _) = without_empty(shape_of_ours(&page));
        assert_eq!(own, expected, "{source}\n{page}");
    }
}

/// What would end an item around a table stays in the innermost one, and what is around that leaves the outer one.
#[test]
fn what_stays_in_a_table_stays_in_the_inner_one() {
    let source = "<ul><li><table><div><table><li>a</li></table></div><tr><td>b</td></tr></table></li></ul><wbr>";
    let page = page(source);
    check_balance(&page);
    assert_eq!(shape(&page), shape(source), "{page}");
    assert!(page.contains("<table><li"), "{page}");
}

/// A browser goes by all of a text up to the next tag or comment, also if that is not on our page, and a `</>` is nothing for it.
#[test]
fn white_space_in_tables_is_where_a_browser_has_it() {
    for source in [
        "<table><br>one</> <b>two</b></table><wbr>",
        "<table><b>one</b> </>two</table><wbr>",
        "<table><b>one</b> </> <b>two</b></table><wbr>",
        "<table>one</x> <b>two</b></table><wbr>",
        "<table>one<!-- c --> <b>two</b></table><wbr>",
        "<table>one<!x> <b>two</b></table><wbr>",
        "<table>one<?x> <b>two</b></table><wbr>",
        "<table>one\0 <b>two</b></table><wbr>",
        "<table><b>one</b>\0 <b>two</b></table><wbr>",
        "<table><b>one</b>&#32;<b>two</b></table><wbr>",
        "<table><b>one</b>&nbsp;<b>two</b></table><wbr>",
        "<table><b>one</b> <<b>two</b></table><wbr>",
        "<table><b>one</b> </",
        "<table><b>one</b>< <b>two</b></table><wbr>",
        "<table>< <tr><td>a</table><wbr>",
        "<table><b>one</b><col></x> two</table><wbr>",
        "<table><b>one</b><col></span> two</table><wbr>",
        "<table><b>one</b><col></col> two</table><wbr>",
        "<table><b>one</b><col><!-- c --> two</table><wbr>",
        "<table><b>one</b><col></> two</table><wbr>",
        "<table><b>one</b><col>\0 two</table><wbr>",
        "<table><b>one</b><col>&#32;two</table><wbr>",
        "<table><col><x></x> two</table><wbr>",
        "<p><b>one</p>\0</b>two<wbr>",
        "<table><i>one<tbody><x></x> <b>two</b></table><wbr>",
        "<table><col> x</table><wbr>",
        "<table><col> <!-- c --> x y <tr><td>a</table><wbr>",
        "<table><col> < x</table><wbr>",
        "<table><colgroup> x<col> </table><wbr>",
    ] {
        for source in [
            source.to_string(),
            source.replacen("<table>", "<table><tbody>", 1),
            source.replacen("<table>", "<table><tr>", 1),
        ] {
            let source = format!("<div>{source}");
            let page = page(&source);
            check_balance(&page);
            // The `<x>` in these are empty, and not on our page.
            let mut native = shape(&source);
            native.retain(|it| !matches!(it, Node::Element(_, name, _) if name == "x"));
            assert_eq!(shape(&page), native, "{source:?}\n{page}");
        }
    }
}

/// It is not on our page, but the space behind it is still between the columns.
#[test]
fn white_space_behind_a_template_stays_between_columns() {
    assert_eq!(
        page("<div><table><col><template></template> two</table><wbr>"),
        page("<div><table><col> two</table><wbr>")
    );
}

/// Nor are these, but the columns end before each of them, so the space behind it goes with the word.
#[test]
fn what_is_not_on_the_page_ends_the_columns() {
    for gone in [
        "<form>",
        "<param>",
        "<embed>",
        "<script></script>",
        "<style></style>",
        "<svg></svg>",
        "<iframe></iframe>",
    ] {
        let source = format!("<div><table><b>one</b><col>{gone} two</table><wbr>");
        let page = page(&source);
        check_balance(&page);
        let mut native = shape(&source);
        native.retain(|it| match it {
            Node::Element(_, name, _) => {
                !gone.contains(name.trim_start_matches("svg:")) || name == "b"
            }
            Node::Text(..) => true,
        });
        assert_eq!(shape(&page), native, "{source:?}\n{page}");
    }
}

/// The same with what a browser drops, and what is something for it but not on our page, between texts. Without `<!doctype>`: html5ever takes
/// the texts around it for one, but not the standard.
#[test]
fn texts_in_tables_are_where_a_browser_has_them() {
    const TAGS: [&str; 14] = [
        "i", "b", "u", "p", "div", "span", "table", "table", "tbody", "tr", "td", "caption", "col",
        "colgroup",
    ];
    const PIECES: [&str; 33] = [
        "</>",
        "</>",
        "</x>",
        "</col>",
        "</wbr>",
        "</br>",
        "<!-- c -->",
        "<!x>",
        "<?x>",
        "\0",
        "\r",
        " ",
        " ",
        " ",
        "1",
        "2 ",
        " 6",
        "&#32;",
        "<",
        "<input type=hidden>",
        "<br>",
        "<svg></svg>",
        "<svg/>",
        "<math></math>",
        "<x></x>",
        "<embed>",
        "</p><form></form>",
        "<textarea>x</textarea>",
        "<select><option>x</option></select>",
        "<pre>x",
        "</pre>",
        "<hr>",
        "<details>",
    ];
    let mut next = random(0x0BAD_5EED_1357_9BDF);
    for _ in 0..if cfg!(debug_assertions) {
        30_000
    } else {
        1_000_000
    } {
        let start = ["<table>", "<table><tr>", "<table><col>", ""][next(4)];
        let mut source = format!("<div>{start}");
        for _ in 0..next(12) {
            source += &match next(9) {
                0..2 => format!("<{}>", TAGS[next(14)]),
                2..4 => format!("</{}>", TAGS[next(14)]),
                _ => PIECES[next(33)].to_string(),
            };
        }
        source += "<wbr>";
        // An empty line would end the HTML.
        if let Some(first) = source.find('\r') {
            let rest = source.split_off(first + 1);
            source += &rest.replace('\r', "");
        }
        let page = page(&source).replace(BUTTON, "");
        check_left_out(&source, &page);
    }
}

/// What leaves each of them is right before it, also if it comes only behind a table in a cell.
#[test]
fn many_tables_that_something_leaves_keep_their_order() {
    let inner = "<table>f<tr><td>g</td></tr>h</table>";
    for source in [
        "<table>a<tr><td>b</td></tr></table><table><tr><td>c</td></tr>d</table><table><i>e</i></table>".to_string(),
        format!("<table><tr><td>{inner}</td></tr>a</table><table>b<tr><td>c</td></tr></table>"),
        format!("<table>a<tr><td>{inner}{inner}</td><td>{inner}</td></tr><b>c</b></table>"),
        format!("<table><div>{inner}</div><tr><td>{inner}</td></tr>a</table>{inner}"),
    ] {
        let source = format!("{source}<wbr>");
        let page = page(&source);
        check_balance(&page);
        assert_eq!(shape(&page), shape(&source), "{source}\n{page}");
    }
}

/// What is embedded ends nothing around it, starts nothing that goes on, and what is around it does not end in it.
#[test]
fn embedded_notes_are_closed() {
    let (outer, after) = (
        [
            "<i>",
            "<b><div>",
            "<ul><li>",
            "<dl><dd>",
            "<a href=x>",
            "<button>",
            "<table><td>",
            "<table>",
            "<h1>",
            "<select>",
            "<textarea>",
            "<!--",
            "<b title=\"",
            "<svg>",
            "<b><b><b>",
            "<details><summary>",
            "<p>",
            "<div><ruby><rt>",
            "<ruby><rt>",
            // Without a paragraph, which the note would end, and the `ruby` with it.
            "- <ruby><rt>",
            "# <ruby>",
            "- <u>",
            "> <u>",
            "<script>",
            "<div is=x>",
            "a | <b>x\n- | -\n",
        ],
        [
            "",
            "</i>",
            "</b>x",
            "</div></li>",
            "</a><b>",
            "</td>",
            "</textarea>x",
            "-->x",
            "\">x",
            "</svg>x",
            "<li>x",
        ],
    );
    let inner = [
        "<b>",
        "</b>",
        "</div>",
        "</div></div></div></span></p>x",
        "<li>",
        "<dd>",
        "<dt>x",
        "</li></ul>",
        "<a href=y>z",
        "</a>",
        "<button>",
        "</button>",
        "<td>",
        "<table>",
        "</table>",
        "</table></td>",
        "</select><input>",
        "<select>",
        "<textarea>",
        "</textarea>",
        "<!--",
        "-->",
        "\">",
        "<b title=\"",
        "<script>",
        "</script>",
        "<svg>",
        "</svg>",
        "<h1>",
        "</h1>",
        "<p>",
        "</p>",
        "<option>",
        "<rt>",
        "</section>",
        "<b><b><b><b>",
        "<div>",
        "<plaintext>",
        "x",
        "\n\n",
        "[x](y)",
        "*x*",
        "[^1]\n\n[^1]: <i>x",
        "- <li>",
        "> </blockquote>",
        "<div is=x>",
        "%%",
        "<p>x<rt>y",
        "<col>",
        "<caption>",
    ];
    for outer in outer {
        for after in after {
            let source = format!("{outer} ![[n0]] {after}");
            let around = page_with_notes(&source, &["x".into(), String::new()]);
            let around = parts::same(&around.parts[0]);
            for inner in inner {
                let notes = [format!("<i></i>{inner}"), String::new()];
                let page = page_with_notes(&source, &notes);
                parts::check_parts(&page);
                assert_eq!(parts::same(&page.parts[0]), around, "{source:?} {inner:?}");
            }
        }
    }
    let mut next = random(0xA076_1D64_78BD_642F);
    for _ in 0..if cfg!(debug_assertions) {
        8_000
    } else {
        400_000
    } {
        let mut text = |embed: &str| {
            let mut text = String::new();
            for _ in 0..next(9) {
                text += match next(4) {
                    0 => outer[next(outer.len())],
                    1 => inner[next(inner.len())],
                    2 => PIECES[next(PIECES.len())],
                    _ => embed,
                };
            }
            text
        };
        // At the start, or it could be a definition or in code.
        let (source, one, two) = (text(" ![[n0]] "), text(" ![[n1]] "), text(""));
        let source = format!("<i></i>{source}");
        let found = page_with_notes(&source, &[one.clone(), two.clone()]);
        let checked = std::panic::catch_unwind(|| {
            parts::check_parts(&found);
            let same = page_with_notes(&source, &["x".into(), String::new()]);
            assert_eq!(parts::same(&found.parts[0]), parts::same(&same.parts[0]));
        });
        assert!(checked.is_ok(), "{source:?} {one:?} {two:?}");
    }
}

/// Also if the note around it has no HTML, but for a link, which has to end where another one starts.
#[test]
fn embedded_html_is_clean() {
    let content = |text: &str| {
        let mut page = page_with_notes("a ![[n0]] b", &[text.to_string()]);
        assert_eq!(page.parts.len(), 2);
        page.parts.swap_remove(1).html
    };
    assert_eq!(
        content("<b onclick=a>c</div>"),
        "<p dir=\"auto\"><b>c</b></p>"
    );
    assert_eq!(content("a <script>b</script>c"), "<p dir=\"auto\">a c</p>");
    // As on a page of its own.
    assert_eq!(content("<li>a"), "<li dir=\"auto\">a</li>");
    assert_eq!(content("<ul><li>a"), "<ul><li dir=\"auto\">a</li></ul>");
    // From the folder of the note that has it.
    assert_eq!(
        content("a<img src=b.png>"),
        "<p dir=\"auto\">a<img src=\"http://vault/f0/b.png\" referrerpolicy=\"no-referrer\"></p>"
    );
    // Which has its own names too.
    assert_eq!(
        content("<b class=wikilink data-target=x>c</b>"),
        "<p dir=\"auto\"><b>c</b></p>"
    );
}

/// What the writer makes of Markdown in a `select` is text there, and its end tags end nothing else.
#[test]
fn in_a_select_there_are_only_choices_and_text() {
    for (source, expected) in [
        ("a <select>*b*</select> c", "a <select>b</select> c"),
        (
            "<select><option>**b** ~~c~~ ==d== `e`<hr>f</select>",
            "<select><option>b c d e</option><hr>f</select>",
        ),
        (
            "<select>[b](c) [[d]] #e https://f.g",
            "<select>b d #e https://f.g</select>",
        ),
        (
            "<select>$b$ ![c](https://d.e/f.png)g",
            "<select>b g</select>",
        ),
        // One that does not end has all that comes after it, as in a browser.
        (
            "*a <select>b* c\n\n# d",
            "<em>a <select>b c\nd</select></em>",
        ),
        // It ends within an element that is not there.
        (
            "<em>a <select>*b</select> c* d</em> e",
            "<em>a <select>b</select> c d</em> e",
        ),
        (
            "<em>a <select>*b</select> **c** d* e</em> f",
            "<em>a <select>b</select> <strong>c</strong> d e</em> f",
        ),
    ] {
        check_paragraph(source, expected);
    }
    // Blocks, and an item with the name of one that is around it.
    check(
        "<div><select>\n\n# a\n\n> b",
        "<div><select>\na\n\nb\n</select></div>",
    );
    let page = page("- a\n\n  <div><select>\n\n  - b </select> c\n\n  d\n- e");
    check_safe(&page);
    let count = |tag: &str| page.matches(tag).count();
    assert_eq!((count("<li"), count("<ul")), (2, 1), "{page}");
    assert!(page.contains("b </select> c"), "{page}");

    // Footnotes, and embeds of any kind, whose text can be that of a card.
    for source in [
        "a <select>b[^1] c^[d]\n\n[^1]: e",
        "<div><select>\n\na[^1]\n\n[^1]: e",
        "a <select>![[n0]] ![[a.zip]] ![[b.png]] ![[c.mp3]] ![[d]]",
        "<div><select>\n\n| a | b |\n|---|---|\n| c | d |\n\n```rust\nlet a;\n```\n\n> [!note] e\n> f\n\n- [ ] g",
    ] {
        parts::check_parts(&page_with_notes(source, &["*x*".into()]));
    }
}

/// The page is never refused for a note that is embedded, however much its HTML grows. It has a card then.
#[test]
fn embedded_html_that_is_too_much_is_a_card() {
    let options = Options {
        most_html: 100_000,
        ..Options::default()
    };
    let notes = ["<a>".repeat(1_500), "<b>x</b>".to_string()];
    let source = parse("<i>a</i> ![[n1]] ![[n0]] b").unwrap();
    let write = |source: &Document, notes: &[String]| {
        let page = write_parts(source, "a.md", &options, 0xAB, &Notes(notes)).unwrap();
        parts::check_parts(&page);
        let parts = page.parts.iter().map(parts::same);
        let all: Vec<_> = parts
            .zip(&page.parts)
            .map(|(html, it)| html + &it.frame)
            .collect();
        all.join("\n")
    };
    let page = write(&source, &notes);
    assert!(page.contains("<b>x</b>") && page.contains("n0.md") && page.contains(" b"));
    assert!(!page.contains("<a"), "{page}");

    // Its HTML takes from the budget of work.
    let notes = ["<b>x</b> ".repeat(20_000)];
    let page = page_with_notes(&"![[n0]]\n\n".repeat(300), &notes);
    let is_note = |it: &&Part| it.frame.contains("markdown-embed-content");
    assert!(page.parts.iter().filter(is_note).count() < 100);

    // Nothing is left of what was written before it was too long, also not where the HTML was. The note itself is
    // not too long. The links behind it would lose their class if they were in such a place.
    let source = format!("<i>a</i> ![[n1]] ![[n0]] {}", "[[c]] ".repeat(100));
    let source = parse(&source).unwrap();
    let page = |start: &str, rest: &str| {
        let notes = [
            format!("{start}{}", rest.repeat(40_000 / rest.len())),
            "<b>x</b>".to_string(),
        ];
        write(&source, &notes)
    };
    let expected = page("", "*a* ");
    assert!(expected.contains("n0.md") && expected.contains("<b>x</b>"));
    assert_eq!(page("", "<b>x</b>*a* "), expected);
    // One tag that is longer than the card, so all of that would be HTML of a note.
    let long = format!("<b title=\"{}\">", "q".repeat(5_000));
    assert_eq!(page(&long, "*a* "), expected);
    assert_eq!(page("![[n1]] ", "*a* "), expected);
    assert_eq!(page("![[n1]] ![[n1]] ", "<i>x</i>*a* "), expected);
}

/// A browser puts what is in a table, but in no cell, before it, and so also a heading in a heading. Who writes that tree as
/// HTML gets another one when it is read again. So a page is only good as it was written.
#[test]
fn a_page_is_not_the_tree_of_a_browser() {
    let page = page("<div><h1><table><h1>x");
    check_safe(&page);
    let is_open = |it: &Node| matches!(it, Node::Element(..));
    let found = tree(&page);
    assert!(has_heading_in_heading(&found), "{page}");
    let mut again = String::new();
    let mut open: Vec<&str> = Vec::new();
    for node in &found {
        let (Node::Element(depth, ..) | Node::Text(depth, _)) = node;
        while open.len() > *depth {
            again += &format!("</{}>", open.pop().unwrap());
        }
        match node {
            Node::Element(_, name, _) => {
                again += &format!("<{name}>");
                open.push(name);
            }
            Node::Text(_, text) => again += text,
        }
    }
    let depths = |nodes: &[Node]| -> Vec<usize> {
        let of = |it: &Node| match it {
            Node::Element(depth, ..) | Node::Text(depth, _) => *depth,
        };
        nodes.iter().filter(|it| is_open(it)).map(of).collect()
    };
    assert_ne!(depths(&tree(&again)), depths(&found), "{again}");
}

/// The second, the fourth and the fifth.
#[test]
fn styles_and_media() {
    check_paragraph(
        "<b style=\"color: red; position: fixed; height: 1px\">a</b>",
        "<b style=\"color: red\">a</b>",
    );
    check_paragraph("<b style=\"position&#58;fixed\">a</b>", "<b>a</b>");
    check_paragraph(
        "<b style=\"color:&#114;ed;\">a</b>",
        "<b style=\"color:red;\">a</b>",
    );
    // Comments and escapes are read after the codes of HTML, and written away.
    for (style, written) in [
        (
            "color: red /* ; position: fixed */",
            " style=\"color: red\"",
        ),
        ("po/**/sition: fixed", ""),
        ("p\\6fsition: fixed", ""),
        ("p&#92;6fsition&#47;**/: fixed", ""),
        ("background: u\\72l(https://example.com/a)", ""),
        (
            "background: u&#92;72 l(a;color:red); width: 1p&#92;78",
            " style=\"width: 1px\"",
        ),
        ("font-family: 'a\\3c/b\\3e &#92;27;position:fixed", ""),
        (
            "font-family: 'a\\3c/b\\3e', -apple-system",
            " style=\"font-family: 'a&lt;/b&gt;', -apple-system\"",
        ),
        (
            "font-family: 'a\\22 b'",
            " style=\"font-family: 'a&quot;b'\"",
        ),
        ("columns:3", " style=\"columns:3\""),
        ("columns:5;column-width:1px", ""),
    ] {
        check_paragraph(
            &format!("<b style=\"{style}\">a</b>"),
            &format!("<b{written}>a</b>"),
        );
    }
    let image = |attributes: &str| format!("a<img{attributes} referrerpolicy=\"no-referrer\">");
    for kept in [
        " src=\"https://example.com/a\"",
        " src=\"data:image/png;base64,AAAA\"",
        " srcset=\"https://example.com/a 1x, data:image/png;base64,AAAA 2x\"",
        " style=\"height: 1px\"",
    ] {
        check_paragraph(&format!("a<img{kept}>"), &image(kept));
    }
    check_paragraph("a<img src=\"FILE:///a\" alt=\"b\">", &image(" alt=\"b\""));
    check_paragraph(
        "a<audio src=\"file:a\" controls></audio>",
        "a<audio controls></audio>",
    );
}

/// A browser ends a link where another one starts, and what is in between by its own rules.
#[test]
fn links_that_a_tag_ends() {
    let link = |to: &str, text: &str| {
        format!("<a href=\"{to}\" data-href=\"{to}\" class=\"internal-link\" {LINK}>{text}</a>")
    };
    // links/malformed-closing-link-tag-around-link
    check_paragraph(
        "[a </a> [b](c) d](e)",
        &format!("{} {} d", link("e", "a "), link("c", "b")),
    );
    check_paragraph(
        "[a </a> ~~b [c [[d]]](e)~~](f) ~~g~~",
        &format!(
            "{} <del>b {}{}</del> <del>g</del>",
            link("f", "a "),
            link("e", "c "),
            link("d", "d")
        ),
    );
}

/// A paragraph has one if the element right around it has none.
#[test]
fn directions_of_blocks() {
    check(
        "<p>a</p><div><p>b</div>",
        "<p dir=\"auto\">a</p><div><p dir=\"auto\">b</p></div>",
    );
    check(
        "<blockquote><p>a</p><h2>b</h2></blockquote>",
        "<blockquote dir=\"auto\"><p>a</p><h2 dir=\"auto\">b</h2></blockquote>",
    );
    check(
        "<ul><li><p>a</p></ul>",
        "<ul><li dir=\"auto\"><p>a</p></li></ul>",
    );
    check(
        "> <p>a</p>",
        "<blockquote dir=\"auto\">\n<p>a</p>\n</blockquote>",
    );
}

#[test]
fn tables() {
    // Those of Markdown have their directions when it is known where the HTML of the note is, and that moves then.
    let cells =
        "a | <b onclick=a()>b</b> | c\n-|-|-\n1 | ב <i onclick=a()>c</i> | <u onclick=a()>d</u>\n";
    let found = page(cells);
    check_safe(&found);
    for part in [
        "<b>b</b>",
        "<i>c</i>",
        "<u>d</u>",
        "dir=\"ltr\"",
        "dir=\"rtl\"",
    ] {
        assert!(found.contains(part), "{part} {found}");
    }
    // Also in an embedded note, and behind it.
    let source = "a | ![[n0]] | <s onclick=a()>e</s>\n-|-|-\n1 | ![[n1]] | <s onclick=a()>f</s>\n";
    let found = page_with_notes(source, &[cells.to_string(), "<b>x</b>".to_string()]);
    parts::check_parts(&found);
    let found: String = found.parts.iter().map(|it| it.html.as_str()).collect();
    for part in [
        "<b>b</b>", "<i>c</i>", "<u>d</u>", "<b>x</b>", "<s>e</s>", "<s>f</s>",
    ] {
        assert!(found.contains(part), "{part} {found}");
    }
    // Nothing starts again for a space there.
    assert!(page("<div><p><b>a</p><table> <td>b</table>").contains("<table> <tbody>"));
    // A browser moves what does not belong in it.
    check(
        "<table><b>a</b><td>b</table>",
        "<b>a</b><table><tbody><tr><td>b</td></tr></tbody></table>",
    );
    check("<td>a</td></tr>", "a");
    check(
        "<table><tr><td>a<td>ב<tr><th>1</table>",
        "<table><tbody><tr><td dir=\"ltr\">a</td><td dir=\"rtl\">ב</td></tr><tr><th dir=\"auto\">1</th></tr></tbody></table>",
    );
    check(
        "<table><td>a<table><td>b</table>c</table>",
        "<table><tbody><tr><td dir=\"ltr\">a<table><tbody><tr><td dir=\"ltr\">b</td></tr></tbody></table>c</td></tr>\
         </tbody></table>",
    );
    // Then the table is not alone, so that its cells have no direction, by an asked text.
    check(
        "a | b\n- | -\n<b>1</b>x</td></table> | [[c]]",
        "<table>\n<thead>\n<tr>\n<th>a</th>\n<th>b</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n\
         <td><b>1</b>x</td></tr></tbody></table>\n<a class=\"internal-link\" href=\"c\" data-href=\"c\" \
         target=\"_blank\" rel=\"noopener nofollow\">c</a>\n\n\n",
    );
}

/// The first letter counts, also one in a table in the cell.
#[test]
fn directions_of_cells() {
    let shown = |cells: &str| {
        let page = page(&format!("<table><tr>{cells}</table>"));
        let marks = page.split("dir=\"").skip(1);
        marks
            .map(|it| it[..it.find('"').unwrap()].to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    // Not if anything else is on the page.
    for other in [
        "b",
        "<br>",
        "<b></b>",
        "<div></div>",
        "<textarea></textarea>",
        "</p>",
        "<table></table>",
    ] {
        for source in [
            format!("<table><td>a</table>{other}"),
            format!("<div></div>{other}<table><td>a</table>"),
        ] {
            assert!(!page(&source).contains("<td dir"), "{source}");
        }
        assert!(
            !page(&format!("<table>{other}<td>a</table>")).contains("<td dir")
                || other == "<table></table>",
            "{other}"
        );
    }
    // Also where nothing ends.
    assert!(
        page("<table><td>a<table><td>ב")
            .matches("dir=\"auto\"")
            .next()
            .is_none()
    );
    for (cells, expected) in [
        ("<td>& b", "ltr"),
        // The tags of a browser are written before and behind the place of a direction.
        ("<td>a<td><b><div>1</b></div><td>ב<td>c", "ltr auto rtl ltr"),
        (
            "<td><b><div>1</b></div><td><i><div>ב</i></div><td>c<td><u><div>2</u></div><td>ב",
            "auto rtl ltr auto rtl",
        ),
        ("<td>&<b>b", "ltr"),
        ("<td>&nbsp;ב", "rtl"),
        ("<td>1<table><td>ב</table>a", "rtl rtl"),
        ("<td>1<table><td>2</table>a", "ltr auto"),
        ("<td>1<table><td>2</table>3", "auto auto"),
        ("<td>1<table><b>2</b><td>3</table>a", "ltr auto"),
        ("<td>a<table><td>ב</table>3", "ltr rtl"),
        // With nothing beside the table it is that of the first cell in there.
        (
            "<td><table><td>1<td>2<td>ב<td>a</table><td>3<td>c",
            "auto auto auto rtl ltr auto ltr",
        ),
        (
            "<td><table><td>1<td>2<td>ב<td>a</table><br><td>3<td>c",
            "rtl auto auto rtl ltr auto ltr",
        ),
        (
            "<td><table><td>1<table><td>2</table>ב</table>a",
            "rtl rtl auto",
        ),
    ] {
        assert_eq!(shown(cells), expected, "{cells:?}");
    }
}

/// As a browser reads them, whatever this library does as a rule of Markdown.
#[test]
fn comments_end_as_in_a_browser() {
    for comment in [
        "<!-->",
        "<!--->",
        "<!---->",
        "<!-- a -->",
        "<!-- -- - -->",
        "<!-- a --!>",
        "<!-- <!-- -->",
        "<!-- - ->--->",
    ] {
        check(&format!("<div>a{comment}b</div>"), "<div>ab</div>");
    }
    check("<div>a<!-- -- > - -->b --></div>", "<div>ab --&gt;</div>");
    check("<div>a<!-- b</div>", "<div>a</div>");
}

/// A browser stops after eight blocks in a link that ends, and another link does not go into it anyway.
#[test]
fn a_link_ends_in_many_blocks() {
    let deep = "<div>".repeat(12);
    let page = page(&format!(
        "<a href=\"b\">{deep}c<a href=\"d\">e</a>f</a><p>g"
    ));
    check_safe(&page);
    check_around(&page);
    assert!(!page.contains("e</a>f</a>"), "{page}");
}

/// A note cannot make a browser work for much longer than its length says.
/// Whether all of it can be in a paragraph.
fn is_inline(page: &str) -> bool {
    let mut names = page.split('<').skip(1).filter(|it| !it.starts_with('/'));
    names.all(|it| {
        let name = it.split([' ', '>']).next().unwrap();
        matches!(
            name,
            "a" | "b" | "i" | "u" | "s" | "code" | "span" | "font" | "br" | "img" | "em"
        )
    })
}

/// By an audit: at eight blocks a browser stops, and the link was still open behind the page.
#[test]
fn a_link_does_not_go_on_after_the_page() {
    for count in 0..20 {
        for link in ["<a>", "<a href=c>", "</a>", "</a><a>"] {
            let blocks = "<div>".repeat(count);
            for source in [
                format!("<a href=https://example.invalid/><button>{blocks}{link}"),
                format!("<a href=https://example.invalid/><button>{blocks}{link}x</div>y\n\nz"),
                format!("<p><a href=b><b><i><u><s><font>{blocks}x{link}y"),
            ] {
                check_safe(&page(&source));
            }
        }
    }
}

/// The names of a page, with how deep each is.
fn shape(page: &str) -> Vec<Node> {
    let without = |node| match node {
        Node::Element(depth, name, _) => Node::Element(depth, name, Default::default()),
        text => text,
    };
    tree_of_note(page).into_iter().map(without).collect()
}

/// The page is the same on both sides of each bound of a browser too: 8 blocks, 3 elements between two, 3 of the same.
#[test]
fn at_the_bounds_of_a_browser() {
    for count in 0..20 {
        let blocks = "<div>".repeat(count);
        let (between, same) = ("<i><u><s><code><small>", "<b>".repeat(count));
        for source in [
            format!("<div><b>{blocks}x</b>y"),
            format!("<div><b><i>{blocks}x</b>y</i>z"),
            format!("<div><b>{}<div>x</b>y", &between[..count.min(3) * 3]),
            format!("<div><b><i>{blocks}x</b>{}z", "</div>".repeat(count)),
            format!("<div><b><i><u>{blocks}x</b>{}z", "</div>".repeat(count)),
            format!("<div><b>{between}{blocks}x</b>y"),
            format!(
                "<div><b>{between}{blocks}x</b>y{}z",
                "</div>".repeat(count + 1)
            ),
            format!("<div><p>{same}x</p><p>y</b>z"),
            format!("<div>{same}{blocks}x</b>y</b>z"),
            // Those in a cell or a `marquee` are counted on their own, and any end tag ends a `colgroup`.
            format!("<div><p>{same}<marquee><b>x</marquee></p><p>y"),
            format!(
                "<div><table><col></{}><col>",
                ["b", "p", "i", "u"][count % 4]
            ),
        ] {
            let page = page(&source);
            check_safe(&page);
            assert_eq!(shape(&page), shape(&source), "{source}\n{page}");
        }
    }
    // Only the 3 formats next to a block go on in it. Without the `<b>`, a heading would be right in the one around it.
    for between in [
        "<span>",
        "<span><span><span>",
        "<u>",
        "<u><span><span><span>",
    ] {
        check_safe(&page(&format!("<h2><i><b>{between}<h2></i>x")));
    }
}

/// Also with what is written before a block afterwards.
#[test]
fn a_page_is_not_longer_than_the_most() {
    let source = format!("<div><b><i>{}</b></i>x", "<div>".repeat(8));
    let note = parse(&source).unwrap();
    let length = page(&source).len();
    let write = |most_html| {
        let options = Options {
            most_html,
            ..Options::default()
        };
        write_parts(&note, "a.md", &options, 0xAB, &NoFiles)
    };
    // The path of the note counts too.
    let length = length + "a.md".len();
    assert!(write(length).is_ok());
    assert!(write(length - 1).is_err());
}

/// Of our own bounds.
#[test]
fn what_starts_again_is_bounded() {
    // As many as can be open, all closed by their block, and then as many blocks.
    let formats: String = (0..398).map(|it| format!("<b title={it}>")).collect();
    let page = page(&format!("<div>{formats}</div>{}x", "<div>".repeat(398)));
    check_safe(&page);
    let depth = |it: &Node| match it {
        Node::Element(depth, ..) | Node::Text(depth, _) => *depth,
    };
    assert!(tree(&page).iter().all(|it| depth(it) <= 402));

    let long = format!(
        "<div><p><b title={}>{}",
        "q".repeat(10_000),
        "<p>a".repeat(5_000)
    );
    let page = self::page(&long);
    check_safe(&page);
    assert!(page.len() < (1 << 20) + 300_000, "{}", page.len());
    // The first ones have all of their tag.
    assert!(page.matches("<b title=").count() > 50 && page.contains("<b>a</b>"));
}

/// What is misnested, and deep enough for each place where a browser stops: 3 of the same, 3 between two blocks, 8 blocks.
#[test]
fn misnested_notes_are_safe() {
    const FORMATS: [&str; 12] = [
        "a", "a", "a", "a", "nobr", "b", "i", "u", "s", "code", "font", "small",
    ];
    const BLOCKS: [&str; 12] = [
        "div",
        "div",
        "div",
        "p",
        "li",
        "h1",
        "section",
        "blockquote",
        "button",
        "dd",
        "center",
        "ul",
    ];
    const OTHERS: [&str; 14] = [
        "table", "td", "tr", "tbody", "caption", "col", "select", "option", "marquee", "span",
        "rt", "ruby", "textarea", "summary",
    ];
    let bounds = [
        "<b>".repeat(2),
        "<b>".repeat(3),
        "<b>".repeat(4),
        "<b><i><u>".to_string(),
        "<b><i><u><s><font>".to_string(),
        "<b>".to_string() + &"<div>".repeat(7),
        "<b>".to_string() + &"<div>".repeat(8),
        "<a href=x>".to_string() + &"<div>".repeat(7),
        "<a href=x><i>".to_string() + &"<div>".repeat(8),
        "<a href=x><button>".to_string() + &"<div><u>".repeat(7),
        "<table><td><a href=x>".to_string() + &"<div>".repeat(6),
        "<a href=x><table>".to_string(),
        "<select>".to_string(),
        "<span>".repeat(392),
        "<b>".to_string() + &"<div>".repeat(396),
    ];
    let mut next = random(0xD1B5_4A32_D192_ED03);
    for round in 0..if cfg!(debug_assertions) {
        30_000
    } else {
        1_500_000
    } {
        let mut source = String::new();
        if round % 3 == 0 {
            source += &bounds[next(if round % 60 == 0 {
                bounds.len()
            } else {
                bounds.len() - 2
            })];
        }
        let mut open: Vec<&str> = Vec::new();
        let deep = 6 + next(7);
        for _ in 0..4 + next(40) {
            let kind = next(20);
            if kind < 11 && open.len() < deep {
                let name = match next(10) {
                    0..4 => FORMATS[next(FORMATS.len())],
                    4..8 => BLOCKS[next(BLOCKS.len())],
                    _ => OTHERS[next(OTHERS.len())],
                };
                let value = ["", "", " title=x", " href=y id=z"][next(4)];
                source += &format!("<{name}{value}>");
                open.push(name);
            } else if kind < 15 {
                // Mostly one that is there, and mostly not the last.
                let name = match open.len() {
                    0 => FORMATS[next(FORMATS.len())],
                    count => open.remove(next(count)),
                };
                source += &format!("</{name}>");
            } else {
                source += ["x", "x", " ", "\n\n", "<br>", "*x* ", "[y](z)", "\n- "][next(8)];
            }
        }
        let page = page(&source);
        let checked = std::panic::catch_unwind(|| check_safe(&page));
        assert!(checked.is_ok(), "{source:?}");
    }
}

fn has_heading_in_heading(tree: &[Node]) -> bool {
    let mut around = Vec::new();
    tree.iter().any(|node| {
        let Node::Element(depth, name, _) = node else {
            return false;
        };
        let is_heading = matches!(&**name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        around.resize(*depth, false);
        let is_in_heading = around.last() == Some(&true);
        around.push(is_heading);
        is_heading && is_in_heading
    })
}

fn has_link_in_link(tree: &[Node]) -> bool {
    let mut link = None;
    tree.iter().any(|node| {
        let (Node::Element(depth, ..) | Node::Text(depth, _)) = node;
        link = link.filter(|it| it < depth);
        let is_link = matches!(node, Node::Element(_, name, _) if name == "a");
        let is_in_link = link.is_some();
        if is_link && link.is_none() {
            link = Some(*depth);
        }
        is_link && is_in_link
    })
}

#[test]
fn elements_do_not_pile_up() {
    let count = |source: &str| {
        let page = page(source);
        check_safe(&page);
        tree(&page).len()
    };
    let deep = |tag: &str, end: &str| tag.repeat(3_000) + "a" + &end.repeat(3_000);
    for (tag, end) in [
        ("<div>", "</div>"),
        ("<b>", "</b>"),
        ("<span>", "</span>"),
        ("<table><td>", "</table>"),
    ] {
        assert!(count(&deep(tag, end)) < 1_000, "{tag}");
        assert!(
            count(&(deep(tag, "") + "\n\n" + &"a\n\n".repeat(100))) < 60_000,
            "{tag}"
        );
    }
    let formats: String = (0..90).map(|it| format!("<b title={it}>")).collect();
    // Between the blocks of Markdown is a line ending, in which they start again once for all that follows.
    assert!(count(&(formats.clone() + &"a\n\n".repeat(3_000))) < 10_000);
    // The bound can come in the middle of them.
    for count in [89, 7, 3] {
        let formats: String = (0..count).map(|it| format!("<b title={it}>")).collect();
        for middle in ["", "<table><td>a</table>", "<ul><li>a</ul>"] {
            check_around(&page(
                &(format!("<p>{formats}a</p>{middle}") + &"<p>a</p>".repeat(4_000)),
            ));
        }
    }
    let long = format!("<p>{formats}a</p>") + &"<p>a</p>".repeat(3_000);
    assert!(count(&long) < 25_000);
    assert!(page(&long).len() < 400_000, "{}", page(&long).len());
}

const PIECES: [&str; 125] = [
    "<",
    ">",
    "\"",
    "'",
    "/",
    "=",
    " ",
    "\n",
    "\n\n",
    "\n> ",
    "\n- ",
    "\n1. ",
    "\n    ",
    "\t",
    "\0",
    "\r",
    "&",
    "&lt;",
    "&#60;",
    "&quot;",
    "`",
    "```",
    "\n```\n",
    "%%",
    "$$",
    "$",
    "**",
    "*",
    "~~",
    "==",
    "[[a]]",
    "[[",
    "]]",
    "[",
    "](b)",
    "](<",
    "](javascript:a)",
    "![",
    "[^1]",
    "\n[^1]: ",
    "^[",
    "]",
    "#a",
    "\n# ",
    "\n---\n",
    "| ",
    "\na | b\n- | -\n",
    "\n> [!note]- ",
    "\n> [!a] ",
    "- [ ] ",
    "\n- [x] ",
    "<https://a.b>",
    "a@b.c",
    "a",
    "b",
    "ב",
    "\u{a0}",
    "<div>",
    "\n<div>",
    "</div>",
    "<div ",
    "<b>",
    "</b>",
    "<b ",
    "<i>",
    "</i>",
    "<a href=\"b\">",
    "<a>",
    "</a>",
    "<p>",
    "</p>",
    "\n<p>",
    "<table>",
    "\n<table>",
    "</table>",
    "<tr>",
    "</tr>",
    "<td>",
    "</td>",
    "<th>",
    "<caption>",
    "<col>",
    "<tbody>",
    "<ul>",
    "</ul>",
    "<li>",
    "</li>",
    "<blockquote>",
    "</blockquote>",
    "<h1>",
    "</h2>",
    "<button>",
    "</button>",
    "<select>",
    "</select>",
    "<option>",
    "<textarea>",
    "</textarea>",
    "<title>",
    "</title>",
    "<pre>",
    "<code>",
    "</code>",
    "</pre>",
    "<script>",
    "</script>",
    "<style>",
    "<svg>",
    "</svg>",
    "<math>",
    "<template>",
    "</template>",
    "<iframe src=a>",
    "<!--",
    "-->",
    "<![CDATA[",
    "<?",
    "<marquee>",
    "</marquee>",
    "<img src=x onerror=a()>",
    "<b onclick='a()' style=\"",
    "position:fixed;",
    "color:/*;*/red;",
    "background:u\\72l(//a);",
    "p\\6fsition/**/:",
];

/// Those that the last passes look at.
const DIRECTIONS: [&str; 30] = [
    "<ul dir=\"rtl\">",
    "<ul>",
    "</ul>",
    "<li dir=\"auto\">",
    "<li dir=\"rtl\">",
    "<li dir=\"ltr\" class=k>",
    "<li>",
    "</li>",
    "<p dir=\"rtl\">",
    "<p dir=\"auto\" style=\"color:red\">",
    "<p>",
    "</p>",
    "<div dir=\"rtl\">",
    "<div>",
    "</div>",
    "<table>",
    "<table dir=\"rtl\">",
    "<table><tr><td>",
    "<table><tr><td>a</td></tr></table>",
    "</table>",
    "<tr dir=\"rtl\">",
    "<td dir=\"rtl\">",
    "<td dir=\"auto\">",
    "<th dir=\"ltr\">",
    "<td>",
    "</td>",
    "\n\n| a | b |\n|---|---|\n| c | d |\n\n",
    "\n\n",
    "\u{5d0}",
    "a",
];

/// An attribute that neither the note nor the library has is what a pass has left of one.
#[test]
fn random_directions_are_safe() {
    let mut next = random(0x0DDB_1A5E_5BAD_5EED);
    for _ in 0..if cfg!(debug_assertions) {
        30_000
    } else {
        1_000_000
    } {
        let source: String = (0..=next(12))
            .map(|_| DIRECTIONS[next(DIRECTIONS.len())])
            .collect();
        let page = page(&source);
        let has_mark = page.contains(" >") || page.contains("\t>");
        assert!(!has_mark, "{source:?}\n{page}");
        let checked = std::panic::catch_unwind(|| check_safe(&page));
        assert!(checked.is_ok(), "{source:?}");
    }
}

fn random(seed: u64) -> impl FnMut(usize) -> usize {
    let mut state = seed;
    move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    }
}

#[test]
fn random_notes_are_safe() {
    let mut next = random(0x9E37_79B9_7F4A_7C15);
    for _ in 0..if cfg!(debug_assertions) {
        30_000
    } else {
        1_000_000
    } {
        let source: String = (0..=next(16)).map(|_| PIECES[next(PIECES.len())]).collect();
        let page = page(&source);
        assert!(!page.contains(['\0', '\r']), "{source:?}");
        let checked = std::panic::catch_unwind(|| check_safe(&page));
        assert!(checked.is_ok(), "{source:?}");
    }
}

/// What the browser has as text in the note is the text of the page, also where the tag between two texts goes. In code with a language
/// that is all there is, with a space for a U+00A0.
#[test]
fn texts_stay_the_same() {
    const PIECES: [&str; 36] = [
        "&#13;",
        "&#10;",
        "&#0;",
        "\ra",
        "&",
        "&#",
        "&#x",
        "&#6",
        "&lt",
        "&not",
        "&hellip",
        "&amp;",
        "&nbsp;",
        "\u{a0}",
        "amp;",
        "lt;",
        "lt",
        "#",
        "x41;",
        "65;",
        "5",
        "in;",
        "it",
        ";",
        "a",
        "<",
        ">",
        " ",
        "<b>",
        "</b>",
        "<x>",
        "</x>",
        "<!-- c -->",
        "<!-- & -->",
        "</u>",
        "<i>",
    ];
    let text = |page: &str| -> String {
        let texts = tree(page).into_iter().filter_map(|node| match node {
            Node::Text(_, text) => Some(text),
            Node::Element(..) => None,
        });
        texts.collect()
    };
    let mut next = random(0x1234_5678_9ABC_DEF1);
    for round in 0..if cfg!(debug_assertions) {
        30_000
    } else {
        1_000_000
    } {
        let is_code = round % 2 == 0;
        let start = ["<div>", "<div><code class=language-js>"][usize::from(is_code)];
        let source = (0..=next(10)).fold(start.to_owned(), |source, _| {
            source + PIECES[next(PIECES.len())]
        });
        let page = page(&source);
        // `tree` has no comments. An element with nothing in it is as good.
        let without = source.replace("<!-- c -->", "<x></x>");
        let mut expected = text(&without.replace("<!-- & -->", "<x></x>"));
        if is_code {
            // Of a carriage return too the colours leave a line feed.
            expected = expected.replace('\u{a0}', " ");
            expected = expected.replace("\r\n", "\n").replace('\r', "\n");
        }
        assert_eq!(text(&page), expected, "{source:?}\n{page}");
        assert!(!page.contains('\r'), "{source:?}");
        check_safe(&page);
    }
}

/// Where no more elements can be in one another, or start again.
#[test]
fn random_notes_at_the_bounds_are_safe() {
    let mut next = random(0x9E37_79B9_7F4A_7C15);
    let formats = "<b title=1><b title=2><i><u><s>";
    let again = format!("<p>{formats}a</p>") + &"<p>a</p>".repeat(1_998);
    let ends = "</s></u></i></b></b>";
    let starts = [
        "<span>".repeat(397),
        "<div>".repeat(398),
        "<table><td>".repeat(199),
        "<b>".repeat(396),
        "<div><b>".repeat(199),
        again.clone(),
        format!("{again}{ends}"),
        format!("<div><table><td>{again}{ends}</table>"),
    ];
    for _ in 0..if cfg!(debug_assertions) { 200 } else { 2_000 } {
        let mut source = starts[next(starts.len())].clone();
        for _ in 0..next(20) {
            source += PIECES[next(PIECES.len())];
        }
        check_safe(&page(&source));
    }
}

/// What a browser makes of our page is what it makes of the note, but for what is not allowed. Without `col`, because
/// any end tag ends a `colgroup`, also one that is gone from our page, and then the next `col` gets another.
#[test]
fn the_page_is_repaired_as_a_browser_does() {
    const TAGS: [&str; 34] = [
        "a",
        "col",
        "b",
        "i",
        "code",
        "font",
        "span",
        "sub",
        "p",
        "div",
        "h1",
        "h2",
        "ul",
        "ol",
        "li",
        "dl",
        "dt",
        "dd",
        "pre",
        "blockquote",
        "center",
        "table",
        "tbody",
        "tr",
        "td",
        "th",
        "caption",
        "button",
        "ruby",
        "rt",
        "rp",
        "marquee",
        "details",
        "summary",
    ];
    let mut next = random(0x2545_F491_4F6C_DD1D);
    for round in 0..if cfg!(debug_assertions) {
        30_000
    } else {
        1_000_000
    } {
        let mut source = "<div>".to_string();
        // Few elements in some, so that the same ones meet.
        let (from, count) = if round % 2 == 0 {
            (0, TAGS.len())
        } else {
            (next(TAGS.len() - 6), 6)
        };
        for _ in 0..next(30) {
            source += &match next(9) {
                0..4 => format!("<{}>", TAGS[from + next(count)]),
                4..7 => format!("</{}>", TAGS[from + next(count)]),
                7 => [
                    "<br>",
                    "<hr>",
                    "<img>",
                    "<input>",
                    "</br>",
                    "<wbr>",
                    "<input type=hidden>",
                ][next(7)]
                .to_string(),
                // Half of them have no white space and no comments, so that more elements meet.
                _ => ["x", "x", " ", "<!-- c -->"][next(1 + round % 4 / 2 * 3)].to_string(),
            };
        }
        // White space at the end of a note is not on its page.
        source += "<wbr>";
        let page = page(&source).replace(BUTTON, "");
        let expected = shape(&source);
        check_balance(&page);
        // No page can say that, see `is_heading_in_heading`. And in a table a link does not end one that is around it.
        if !has_heading_in_heading(&expected) && !has_link_in_link(&expected) {
            assert_eq!(shape(&page), expected, "{source}\n{page}");
        }
    }
}

#[test]
fn hard_patterns_are_safe() {
    for (name, source) in [common::all(3_000), common::deep(3_000)].concat() {
        let checked = std::panic::catch_unwind(|| check_safe(&page(&source)));
        assert!(checked.is_ok(), "{name}");
    }
}
