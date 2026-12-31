//! What `failures` takes away of a page because it is approved, on pages as Obsidian 1.16.2 makes them.

use notesmith_parity::approved_page::{
    Notes, is_too_deep, lost_below_limit, reconcile, without_live_parts,
};
use notesmith_parity::html::{Data, Tree, parse};
use notesmith_parity::rules::{Counts, Recorded, normalize_html};

fn page(html: &str) -> Tree {
    let recorded = Recorded {
        vault_id: Some("1a"),
        ..Recorded::default()
    };
    normalize_html(parse(html).unwrap(), recorded, &mut Counts::default()).unwrap()
}

/// The rules that were needed, and the group of what is left.
fn compared(note: &str, obsidian: &str, candidate: &str) -> (Vec<String>, Option<String>) {
    compared_with(&[], note, obsidian, candidate)
}

/// With path and text of other notes.
fn compared_with(
    others: &[(&str, &str)],
    note: &str,
    obsidian: &str,
    candidate: &str,
) -> (Vec<String>, Option<String>) {
    let written = without_live_parts(obsidian);
    let others = others.iter().map(|(path, text)| (*path, (*text).into()));
    let notes = Notes {
        note: note.into(),
        others: others.collect(),
    };
    let left = reconcile(&notes, &written, page(&written.html), page(candidate));
    let approved = left.approved.iter();
    let approved = approved.map(|why| why.strip_prefix("approved: ").unwrap().to_string());
    (approved.collect(), left.difference.map(|left| left.group))
}

/// The rule is needed, explains all, and hides nothing else before, behind or around it.
fn assert_approved(note: &str, obsidian: &str, candidate: &str, why: &str) {
    assert_eq!(
        compared(note, obsidian, candidate),
        (vec![why.to_string()], None),
        "{note}"
    );
    for (before, after) in [
        ("", "\n<p>x</p>"),
        ("<p>x</p>\n", ""),
        ("<p>x</p>\n", "\n<h1>y</h1>\n<p>x</p>"),
    ] {
        let around = |page: &str| format!("{before}{page}{after}");
        let (obsidian, candidate) = (around(obsidian), around(candidate));
        let found = compared(note, &obsidian, &candidate);
        assert_eq!(found, (vec![why.to_string()], None), "{note}");
        let wrong = candidate.replace("<p>x</p>", "<p>z</p>");
        let (_, left) = compared(note, &obsidian, &wrong);
        assert_eq!(left.as_deref(), Some("p > #text: text"), "{note}");
        let wrong = candidate.replace("<p>x</p>", "");
        assert!(compared(note, &obsidian, &wrong).1.is_some(), "{note}");
    }
}

#[test]
fn elements_that_go() {
    let icon = "<svg class=\"svg-icon\"><path></path></svg>";
    for (note, obsidian, candidate, why) in [
        (
            "a <svg><g/></svg> b",
            "<p>a <svg><g></g></svg> b</p>",
            "<p>a  b</p>",
            "svg",
        ),
        ("<svg></svg>", "<p><svg></svg></p>", "<p></p>", "svg"),
        (
            "*a*<math>..",
            "<p><em>a</em><math><mi>x</mi></math> b</p>",
            "<p><em>a</em> b</p>",
            "math",
        ),
        (
            "a <template>..",
            "<p>a <template><b>x</b></template></p>",
            "<p>a </p>",
            "template",
        ),
        (
            "<form>\n\na\n\n</form>",
            "<form>\n<p>a <em>b</em></p>\n</form>",
            "\n<p>a <em>b</em></p>\n",
            "form",
        ),
        (
            "<dialog open>",
            "<dialog open=\"\">*a*</dialog>",
            "*a*",
            "dialog",
        ),
        (
            "![a|100](file:///x/b.png) c",
            "<p>b <img src=\"app://1a/x/b.png\" alt=\"a\" width=\"100\"> c</p>",
            "<p>b <img alt=\"a\" width=\"100\"> c</p>",
            "image with a file: address",
        ),
        (
            "![](<file:///x/b c%20d.png>)",
            "<p><img src=\"app://1a/x/b%20c%20d.png\"></p>",
            "<p><img></p>",
            "image with a file: address",
        ),
        (
            "![](FILE:///b.png)",
            "<p><img src=\"app://1a/b.png\"></p>",
            "<p><img></p>",
            "image with a file: address",
        ),
        (
            "![](File:)",
            "<p><img src=\"File:\"></p>",
            "<p><img></p>",
            "image with a file: address",
        ),
        (
            "a <iframe..",
            "<p>a <div class=\"webview-frame\"><webview partition=\"p\" src=\"https://example.com/\"></webview></div> b</p>",
            "<p>a <a href=\"https://example.com\" rel=\"noopener nofollow\" class=\"external-link\" target=\"_blank\">https://example.com</a> b</p>",
            "iframe",
        ),
        (
            "<iframe>",
            "<iframe src=\"https://example.com/a\"></iframe>",
            "<a href=\"https://example.com/a\" rel=\"noopener nofollow\" class=\"external-link\" target=\"_blank\">https://example.com/a</a>",
            "iframe",
        ),
    ] {
        assert_approved(note, obsidian, candidate, why);
        // What is wrong in the same block counts.
        let wrong = candidate.replace('b', "c").replace("*a*", "*c*");
        if wrong != candidate && why != "iframe" {
            assert!(compared(note, obsidian, &wrong).1.is_some(), "{note}");
        }
        // Nothing that the app draws, and nothing that is only text on the page.
        let app = format!("<p>{icon}a</p>");
        assert!(
            matches!(compared(note, &app, "<p>a</p>"), (approved, Some(_)) if approved.is_empty())
        );
        let text = "<p>&lt;svg&gt; &lt;iframe&gt; <a title=\"&lt;form&gt;\">a</a></p>";
        assert!(
            matches!(compared(note, text, "<p>b</p>"), (approved, Some(_)) if approved.is_empty())
        );
    }
    // Only the address may be missing.
    let image = "<p>b <img src=\"app://1a/b.png\" alt=\"a\" width=\"100\"> c</p>";
    for wrong in [
        "<p>b a c</p>",
        "<p>b  c</p>",
        "<p>b <img> c</p>",
        "<p>b <img alt=\"a\"> c</p>",
        "<p>b <img width=\"100\"> c</p>",
        "<p>b <img alt=\"b\" width=\"100\"> c</p>",
        "<p>b <img alt=\"a\" width=\"100\" title=\"a\"> c</p>",
        "<p>b <img src=\"\" alt=\"a\" width=\"100\"> c</p>",
        "<p>b <img src=\"app://1a/c.png\" alt=\"a\" width=\"100\"> c</p>",
        "<p>b <img src=\"file:///b.png\" alt=\"a\" width=\"100\"> c</p>",
        "<p>b <span alt=\"a\" width=\"100\"></span> c</p>",
        "<p>b <img alt=\"a\" width=\"100\"> d</p>",
    ] {
        let (_, left) = compared("![a|100](file:///b.png)", image, wrong);
        assert!(left.is_some(), "{wrong}");
    }
    // An image of the vault, one of another scheme, or one that the note does not say is a file.
    for (note, src) in [
        ("file:", "app://1a/vault/b.png"),
        ("a", "app://1a/b.png"),
        ("file:", "https://example.com/b.png"),
        ("file:", "data:"),
        ("file:", "b.png"),
        ("file:", "x-file:b"),
        // Another one is of a file.
        ("![](file:///c.png) ![a](/../b.png)", "app://1a/b.png"),
        ("![a](/../b.png) ![](<file:///c d.png>)", "app://1a/b.png"),
        ("file:", ""),
    ] {
        let image = format!("<p><img src=\"{src}\" alt=\"a\"></p>");
        let (approved, left) = compared(note, &image, "<p><img alt=\"a\"></p>");
        assert_eq!((approved, left.is_some()), (vec![], true), "{src}");
    }
    // More than a link, one to another page, or one that is not like the others.
    let frame = "<iframe src=\"https://example.com/a\"></iframe>";
    let right = "<a class=\"external-link\" href=\"https://example.com/a\" rel=\"noopener nofollow\" \
                 target=\"_blank\">https://example.com/a</a>";
    assert_eq!(compared("", frame, right), (vec!["iframe".into()], None));
    for (part, wrong) in [
        (
            "href=\"https://example.com/a",
            "href=\"https://example.com/b",
        ),
        (">https://example.com/a", ">https://example.com/b"),
        (">https://example.com/a", ">"),
        (">https://example.com/a", ">b"),
        (">https://example.com/a<", "><b>https://example.com/a</b><"),
        ("example.com/a</a>", "example.com/a<b>b</b></a>"),
        ("external-link", "tag"),
        ("external-link", ""),
        (" class=\"external-link\"", ""),
        (" rel=\"noopener nofollow\"", ""),
        (" target=\"_blank\"", ""),
        (" target", " id=\"b\" target"),
    ] {
        let wrong = right.replacen(part, wrong, 1);
        assert_ne!(wrong, right);
        assert_eq!(compared("", frame, &wrong).0, [""; 0], "{wrong}");
    }
    let compare = |src: &str, href: &str| {
        let (frame, link) = (
            format!("<iframe src=\"{src}\"></iframe>"),
            format!(
                "<a href=\"{href}\" rel=\"noopener nofollow\" class=\"external-link\" target=\"_blank\">{href}</a>"
            ),
        );
        compared("", &frame, &link).1.is_none()
    };
    assert!(compare("https://example.com/", "https://example.com"));
    for (src, href) in [
        ("https://example.com/a/", "https://example.com/a"),
        ("https://example.com/a", "https://example.com/a/"),
        ("https://example.com/?next=/", "https://example.com/?next="),
        ("https://example.com?next=/", "https://example.com?next="),
        ("https://example.com/#/", "https://example.com/#"),
        ("https://example.com//", "https://example.com"),
        ("https://example.com", "https://example.com/"),
    ] {
        assert!(!compare(src, href), "{src}");
        assert!(compare(src, src), "{src}");
    }
}

#[test]
fn attributes_that_go() {
    let [style, names, id] = [
        "style with other properties",
        "names of the app",
        "id or name of the app",
    ];
    for (obsidian, candidate, why) in [
        (
            "<b style=\"color: red; float: left\">",
            "<b style=\"color:red\">",
            style,
        ),
        ("<b style=\"float:left\">", "<b>", style),
        ("<b style=\"width: 1001px\">", "<b>", style),
        ("<b style=\"float: left !important\">", "<b>", style),
        ("<b style=\"color: rgb(-1 2 3)\">", "<b>", style),
        ("<b style=\"color: var(--x)\">", "<b>", style),
        (
            "<b style=\"font-family: 'a\\'; zoom: 1'; color: red; float: left\">",
            "<b style=\"font-family: &quot;a'; zoom: 1&quot;; color: red\">",
            style,
        ),
        (
            "<b style=\"color: red; zoom: 1; color:  blue; margin: 1px\">",
            "<b style=\"color:red; color: blue; margin: 1px\">",
            style,
        ),
        (
            "<b style=\"font-family: 'a  b'; zoom: 1\">",
            "<b style=\"font-family: 'a  b'\">",
            style,
        ),
        (
            "<b style=\"margin: -1px; COLOR: red\">",
            "<b style=\"color: red;\">",
            style,
        ),
        (
            "<a rel=\"next\" href=\"a\">",
            "<a rel=\"noopener nofollow\" href=\"a\">",
            "rel",
        ),
        (
            "<b class=\"x internal-link y\">",
            "<b class=\"x y\">",
            names,
        ),
        ("<b class=\"tag\">", "<b>", names),
        (
            "<a class=\"internal-link x\" href=\"a\">",
            "<a class=\"x\" href=\"a\">",
            names,
        ),
        ("<a data-href=\"a\">", "<a>", names),
        ("<b id=\"__a\">", "<b>", id),
        ("<i name=\"fn-1\">", "<i>", id),
        ("<img name=\"b\">", "<img>", "name of an image"),
    ] {
        let end = match &obsidian[1..2] {
            _ if obsidian.starts_with("<img") => String::new(),
            name => format!("</{name}>"),
        };
        assert_approved(
            obsidian,
            &format!("<p>{obsidian}a{end}</p>"),
            &format!("<p>{candidate}a{end}</p>"),
            why,
        );
        let other = candidate.replacen(['>'], " title=\"a\">", 1);
        let (_, left) = compared(obsidian, obsidian, &other);
        assert!(
            left.is_some_and(|left| left.ends_with("attributes title")),
            "{obsidian}"
        );
    }
    for (obsidian, candidate) in [
        // What the library keeps, or adds.
        ("<b style=\"color: red; float: left\">", "<b>"),
        (
            "<b style=\"color: red; float: left\">",
            "<b style=\"color: blue\">",
        ),
        (
            "<b style=\"color: red; float: left\">",
            "<b style=\"color: red; zoom: 1\">",
        ),
        ("<b style=\"font: 12px/1.5 'Old Font', serif\">", "<b>"),
        ("<b style=\"background-color: hsla(1 2% 3% / 0.5)\">", "<b>"),
        ("<img style=\"height: 1em\">", "<img>"),
        ("<audio style=\"height: 1em\">", "<audio>"),
        ("<b style=\"color: red !important\">", "<b>"),
        ("<b style=\"color: red!IMPORTANT\">", "<b>"),
        ("<b style=\"color: lab(50% 40 59.5)\">", "<b>"),
        ("<b style=\"color: hsl(120deg 1% 2%)\">", "<b>"),
        ("<b style=\"color: #123\">", "<b>"),
        ("<b style=\"font-family: a1\">", "<b>"),
        // Nothing is missing.
        ("<b style=\"color: red\">", "<b style=\"color:red\">"),
        // The order means something, and so does how often.
        (
            "<b style=\"color: red; color: blue; float: left;\">",
            "<b style=\"color: blue; color: red;\">",
        ),
        (
            "<b style=\"margin: 1px; zoom: 1; margin-top: 2px\">",
            "<b style=\"margin-top: 2px; margin: 1px\">",
        ),
        (
            "<b style=\"color: red; color: blue; color: red; zoom: 1\">",
            "<b style=\"color: red; color: blue\">",
        ),
        (
            "<b style=\"color: red; zoom: 1\">",
            "<b style=\"color: red; color: red\">",
        ),
        (
            "<b style=\"color: red; zoom: 1; float: left\">",
            "<b style=\"color: red; color: blue\">",
        ),
        // So do spaces in a text, and a `;` there ends nothing.
        (
            "<b style=\"font-family: 'a  b'; zoom: 1\">",
            "<b style=\"font-family: 'a b'\">",
        ),
        (
            "<b style=\"font-family: 'a\\'  b'; zoom: 1\">",
            "<b style=\"font-family: 'a\\' b'\">",
        ),
        (
            "<b style=\"font-family: 'a\\62'; zoom: 1\">",
            "<b style=\"font-family: 'a\\72'\">",
        ),
        (
            "<b style=\"font-family: 'a; zoom: 1'; color: red\">",
            "<b style=\"font-family: 'a; color: red\">",
        ),
        ("<b class=\"x y\">", "<b class=\"x\">"),
        ("<b class=\"internal-link x\">", "<b>"),
        ("<b class=\"x tag\">", "<b class=\"tag y\">"),
        ("<b class=\"Internal-Link\">", "<b>"),
        ("<b data-x=\"a\">", "<b>"),
        ("<b id=\"a__\">", "<b>"),
        ("<b name=\"a\">", "<b>"),
        ("<a rel=\"noopener nofollow\">", "<a rel=\"next\">"),
        ("<a rel=\"noopener nofollow\">", "<a>"),
        // Obsidian makes these of Markdown.
        (
            "<a class=\"internal-link\" href=\"a\" data-href=\"a\">",
            "<a class=\"internal-link\" href=\"a\">",
        ),
        ("<a class=\"tag\" href=\"#a\">", "<a href=\"#a\">"),
        ("<h1 data-heading=\"a\">", "<h1>"),
        (
            "<li class=\"task-list-item\" data-task=\"x\">",
            "<li class=\"task-list-item\">",
        ),
        ("<ul class=\"contains-task-list has-list-bullet\">", "<ul>"),
        ("<div class=\"callout-title\">", "<div>"),
        ("<mark data-highlight=\"\">", "<mark>"),
        (
            "<div class=\"mermaid node-insert-event\" style=\"position: relative;\">",
            "<div class=\"mermaid node-insert-event\">",
        ),
        (
            "<pre class=\"frontmatter language-yaml\" style=\"display: none;\">",
            "<pre class=\"frontmatter language-yaml\">",
        ),
        (
            "<li data-footnote-id=\"fn-1\" id=\"fn-1\">",
            "<li data-footnote-id=\"fn-1\">",
        ),
        ("<span class=\"math math-inline\">", "<span class=\"math\">"),
        (
            "<span class=\"internal-embed file-embed mod-empty is-loaded\">",
            "<span class=\"internal-embed mod-empty is-loaded\">",
        ),
    ] {
        let (approved, left) = compared(obsidian, obsidian, candidate);
        assert_eq!((approved, left.is_some()), (vec![], true), "{obsidian}");
    }
    // It is not from this note.
    let link = "<b class=\"x internal-link\">";
    assert_eq!(compared("[[a]]", link, "<b class=\"x\">").0, [""; 0]);
    for (note, is_approved) in [
        ("`internal-link`", false),
        ("<i class=\"x internal-link\">", false),
        ("<b title=\"internal-link\">", false),
        ("<b class=\"x internal-links\">", false),
        ("<b title=\">\"\nCLASS = 'internal&#45;link x'>", true),
        ("> <b\n> class='x internal-link'>", true),
        ("<b class=\"internal-link x\"\n>", true),
        ("<b class=\"internal-link\">", false),
        ("<b title=\"a\" class=\"x internal-link\">", true),
    ] {
        let found = compared(note, link, "<b class=\"x\">");
        assert_eq!(found.1.is_none(), is_approved, "{note}");
    }
}

#[test]
fn an_embedded_base_is_a_card() {
    let span = |class: &str, src: &str, inside: &str| {
        format!(
            "<p>a <span class=\"internal-embed {class}\" src=\"{src}\" alt=\"b\">{inside}</span> c</p>"
        )
    };
    let base = "<div class=\"bases-header\"><div><svg class=\"svg-icon\"></svg>7 results</div></div><div></div>";
    let obsidian = span(
        "bases-embed interactive-child is-loaded",
        "a/Fleet.base#b",
        base,
    );
    let card = |name: &str| {
        let icon = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" \
            stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" \
            class=\"svg-icon lucide-file\"><path d=\"M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 \
            3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z\"></path><path d=\"M14 2v5a1 1 0 0 0 1 1h5\"></path></svg>";
        let inside = format!(
            "<div class=\"file-embed-title\"><span class=\"file-embed-icon\">{icon}</span> {name}</div>"
        );
        span(
            "file-embed mod-generic is-loaded",
            "a/Fleet.base#b",
            &inside,
        )
    };
    assert_approved("", &obsidian, &card("Fleet.base"), "embedded base");
    assert!(compared("", &obsidian, &card("Fleet")).1.is_some());
}

#[test]
fn a_block_with_a_base_is_code() {
    let icon = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" \
        stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" \
        class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect>\
        <path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path></svg>";
    let code = |text: &str| {
        format!(
            "<pre class=\"language-base\"><code class=\"language-base is-loaded\">{text}</code>\
             <button class=\"copy-code-button\">{icon}</button></pre>"
        )
    };
    let base = "<div class=\"block-language-base bases-embed\"><div>81 results</div></div>";
    let quote = |inside: &str| format!("<blockquote>\n{inside}\n</blockquote>");
    let why = "block with a base";
    let note = "```base\nviews: []\n```";
    assert_approved(note, base, &code("views: []\n"), why);
    for wrong in [
        code(""),
        code("views: []\nviews: []\n"),
        code("views: []"),
        code("views: [1]\n"),
        code("&gt; views: []\n"),
        code("views: []\n").replace("-base", "-js"),
        code("views: []\n").replace("copy-code-button", "x"),
        code("views: []\n").replace("<button", "a<button"),
        "<pre><code class=\"language-base\"></code></pre>".to_string(),
        code("views: []\n")
            .replace("<pre", "<div")
            .replace("</pre", "</div"),
    ] {
        assert!(compared(note, base, &wrong).1.is_some(), "{wrong}");
    }
    for (note, text) in [
        ("```base\n```", ""),
        ("a\n\n~~~~ BASE x\na\n\n  b\n~~~~~\n\nb", "a\n\n  b\n"),
        ("```base\na", "a\n"),
    ] {
        assert_approved(note, base, &code(text), why);
        assert!(compared(note, base, &code("x\n")).1.is_some(), "{note}");
    }
    // It is not certain what the text is.
    for note in [
        "",
        "> ```base\na\n> ```",
        "- ```base\n a\n  ```",
        "-\t```base\n\ta\n\t```",
        "~~~~base\na\n~~~\n~~~~",
        "````\n```base\na\n```\n````\n```base\na\n```",
        "```base\na\n```\n```base\na\n```",
        "```base\na\n```\n```js\na\n```",
        "```js\na\n```\n```base\na\n```",
        "<!--\n```base\na\n```\n-->\n\n~~~base\nb\n~~~",
        "<!--\n```base\na\n```\n-->",
        "%%\n```base\na\n```\n%%",
        "$$\n```base\na\n```\n$$",
        "![[b]]\n\n```base\na\n```",
    ] {
        assert!(compared(note, base, &code("a\n")).1.is_some(), "{note}");
    }
    // In something else, spaces before the text can be of either.
    let item = |inside: &str| format!("<ul>\n<li>{inside}</li>\n</ul>");
    for (note, page, text) in [
        (">```base\n> a\n>```", quote(base), " a\n"),
        (">```base\n> a\n>```", quote(base), "a\n"),
        ("> ```base\n> a\n> ```", quote(base), "a\n"),
        ("- ```base\n  a\n  ```", item(base), "a\n"),
        (" ```base\n a\n ```", base.to_string(), "a\n"),
        ("```base\na\n```", quote(base), "a\n"),
    ] {
        let candidate = page.replace(base, &code(text));
        assert!(compared(note, &page, &candidate).1.is_some(), "{note}");
    }
    let both = format!("{base}\n{base}");
    let candidate = format!("{}\n{base}", code("a\n"));
    assert!(compared("```base\na\n```", &both, &candidate).1.is_some());
}

/// Difference 17 is for somebody to look at: nothing tells what is approved from a sign that is lost or doubled.
#[test]
fn an_address_in_capitals_on_a_further_line_counts() {
    let page = "a\nHTTP://a.bc<em>x</em>";
    for (note, around, texts) in [
        ("a\nHTTP://a.bc*x*", "", ["*x*", "*x"]),
        ("<em>a\nHTTP://a.bc*x*</em>", "em", ["*x*", "*x"]),
        ("**a\nHTTP://a.bc*x***", "strong", ["*x*", "*x***"]),
    ] {
        let paragraph = |inside: &str| match around {
            "" => format!("<p>{inside}</p>"),
            name => format!("<p><{name}>{inside}</{name}></p>"),
        };
        for text in texts {
            let candidate = paragraph(&format!("a\nHTTP://a.bc{text}"));
            let (approved, left) = compared(note, &paragraph(page), &candidate);
            assert_eq!((approved, left.is_some()), (vec![], true), "{candidate}");
        }
    }
}

/// Obsidian's page does not say enough to tell these from mistakes.
#[test]
fn broken_html_counts() {
    let link = "<a href=\"x\">";
    let blocks = "\n<p>c d</p>".repeat(9);
    let table = "<table><tbody><tr><td>t</td></tr></tbody></table>";
    let embed = |inside: &str| {
        let content = "<div class=\"markdown-embed-content\">";
        format!("<span class=\"internal-embed markdown-embed\">{content}{inside}</div></span>")
    };
    for (note, obsidian, candidates) in [
        (
            "a <form>b</form> c",
            "<p dir=\"auto\">a </p><form>b</form> c<p></p>".to_string(),
            vec![
                "<p dir=\"auto\">a b c</p>".to_string(),
                "<p dir=\"ltr\">a b c</p>".to_string(),
                "<p dir=\"auto\" class=\"callout\">a b c</p>".to_string(),
            ],
        ),
        (
            "a <dialog>b</dialog> c",
            "<p dir=\"auto\">a </p><dialog>b</dialog> c<p></p>".into(),
            vec!["<p>a b c</p>".into()],
        ),
        (
            "<a href=\"x\">safe</a> a <a href=\"x\">b",
            format!("<p>{link}safe</a> a {link}b</a></p>{link}{blocks}</a>"),
            vec![
                format!("<p>safe a {link}b</a></p>{link}{blocks}</a>"),
                format!("<p>{link}safe</a> a {link}b</a></p>{blocks}"),
            ],
        ),
        (
            "<a href=x>a<table><a href=y>b</a></table></a>",
            format!("<p>{link}a <a href=\"y\">b</a>{table}</a></p>"),
            vec![format!("<p>{link}a b{table}</a></p>")],
        ),
        (
            "<a href=x>a<marquee>b <a href=y>c</a></a>",
            format!("<p>{link}a<marquee>b <a href=\"y\">c</a></marquee></a></p>"),
            vec![format!("<p>{link}a<marquee>b c</marquee></a></p>")],
        ),
        (
            "![[d]]",
            format!("<p>{}</p>", embed("<center>a b</center>")),
            vec![
                format!("<p>{}</p>", embed("<center>ab</center>")),
                format!("<p>{}</p>", embed("a b")),
            ],
        ),
        (
            "<div title=\"a\n\nb\">c</div>",
            "<div title=\"a\n&lt;p&gt;b\">c</div><p></p>".into(),
            vec![
                "&lt;div title=\"a\n<p>b\"&gt;c</p>".into(),
                "&lt;div title=\"a\n<p>b\"&gt;&lt;/div&gt;</p>".into(),
            ],
        ),
    ] {
        for candidate in candidates {
            let (_, left) = compared(note, &obsidian, &candidate);
            assert!(left.is_some(), "{note}: {candidate}");
        }
    }
}

#[test]
fn a_dropdown_keeps_only_choices() {
    let note = "<select>..";
    let obsidian = "<p><select><option>a<b>c</b></option><option>d</option></select></p>";
    // The parser of the comparison may drop the `b` by itself.
    let (_, left) = compared(
        note,
        obsidian,
        "<p><select><option>ac</option><option>d</option></select></p>",
    );
    assert_eq!(left, None);
    for wrong in [
        "<option>a</option><option>d</option>",
        "<option>ac</option>",
        "acd",
    ] {
        let wrong = format!("<p><select>{wrong}</select></p>");
        assert!(compared(note, obsidian, &wrong).1.is_some());
    }
}

#[test]
fn too_deep() {
    let nested =
        |start: &str, end: &str, times| format!("{}a{}", start.repeat(times), end.repeat(times));
    for (start, end, most) in [
        ("<b>", "</b>", 399),
        ("<ul>", "</ul>", 200),
        ("<div class=\"callout\">", "</div>", 133),
    ] {
        assert!(!is_too_deep(&page(&nested(start, end, most))), "{start}");
        assert!(is_too_deep(&page(&nested(start, end, most + 2))), "{start}");
    }
    assert!(!is_too_deep(&page(
        &"<ul></ul><blockquote></blockquote>".repeat(500)
    )));
}

#[test]
fn a_markdown_image_whose_address_holds_another_file() {
    let image = |src: &str| format!("<p>b <img src=\"{src}\" alt=\"a\" width=\"10\"> c</p>");
    let ours = "<p>b <img alt=\"a\" width=\"10\"> c</p>";
    for src in [
        "data:",
        "data:,a",
        "data:text/html,a",
        "Data:%20image/png,a",
        "data:image",
        "data:imagex/a",
    ] {
        let note = format!("b ![a|10](<{src}>) c");
        assert_approved(
            &note,
            &image(src),
            ours,
            "Markdown image with a data: address that is no image",
        );
        for wrong in [
            "<p>b a c</p>",
            "<p>b <img alt=\"a\"> c</p>",
            "<p>b <img alt=\"b\" width=\"10\"> c</p>",
            "<p>b <img src=\"\" alt=\"a\" width=\"10\"> c</p>",
            "<p>b <img alt=\"a\" width=\"10\"> d</p>",
        ] {
            assert!(compared(&note, &image(src), wrong).1.is_some(), "{wrong}");
        }
    }
    let kept = |note: &str, obsidian: &str, ours: &str| {
        let (approved, left) = compared(note, obsidian, ours);
        assert_eq!(
            (approved, left.is_some()),
            (vec![], true),
            "{note} {obsidian}"
        );
    };
    // An image, or another scheme.
    for src in [
        "data:image/png;base64,AA==",
        "DATA:IMAGE/png,a",
        "xdata:,a",
        "https://example.com/data:,a",
        "",
    ] {
        kept("b ![a|10](data:,a) c", &image(src), ours);
    }
    // One of these images may be from HTML.
    for note in ["<img src=\"data:,a\">", "`<IMG`", "<image src=\"data:,a\">"] {
        kept(&format!("{note} ![a](data:,a)"), &image("data:,a"), ours);
    }
    let embed = "<p><span class=\"internal-embed markdown-embed\" src=\"d\"></span></p>";
    kept(
        "![[d]] ![a](data:,a)",
        &(image("data:,a") + embed),
        &(ours.to_string() + embed),
    );
    // Not an image.
    kept(
        "<video src=\"data:,a\">",
        "<video src=\"data:,a\"></video>",
        "<video></video>",
    );
}

/// Nothing is approved, and something is left.
fn assert_counts(note: &str, obsidian: &str, candidate: &str) {
    let (approved, left) = compared(note, obsidian, candidate);
    assert_eq!(
        (approved, left.is_some()),
        (vec![], true),
        "{note}: {candidate}"
    );
}

#[test]
fn a_frame_with_an_address_that_a_browser_changes() {
    let frame = |src: &str| {
        format!(
            "<div class=\"webview-frame\"><webview partition=\"p\" src=\"{src}\"></webview></div>"
        )
    };
    let link = |href: &str| {
        format!(
            "<a href=\"{href}\" rel=\"noopener nofollow\" class=\"external-link\" target=\"_blank\">{href}</a>"
        )
    };
    for (written, src) in [
        ("https://example.com/a b", "https://example.com/a%20b"),
        ("http://example.com/a b", "http://example.com/a%20b"),
        ("HTTPS://example.com/a b", "HTTPS://example.com/a%20b"),
        ("https://e- x.example.com/a", "https://e-%20x.example.com/a"),
        (
            "https://example.com/é?a=ß",
            "https://example.com/%C3%A9?a=%C3%9F",
        ),
    ] {
        let note = format!("<iframe src=\"{written}\">");
        assert_approved(&note, &frame(src), &link(written), "iframe");
        assert_counts(&note, &frame(src), &link("https://example.com/ab"));
        assert_counts(
            &note,
            &frame(src),
            &link(&written.replace(' ', "+").replace('é', "e")),
        );
    }
    for address in [
        "javascript:a()",
        "javascript:a( )",
        "javascript://example.com/a",
        "data:text/html,a",
        "file:///a",
        "ftp://example.com/a",
        "ahttps://example.com/a",
        "https",
        "a",
    ] {
        let theirs = format!("<iframe src=\"{}\"></iframe>", address.replace(' ', "%20"));
        assert_counts(
            &format!("<iframe src=\"{address}\">"),
            &theirs,
            &link(address),
        );
    }
    assert_counts(
        "",
        &frame("https://example.com/a%2Fb"),
        &link("https://example.com/a/b"),
    );
}

#[test]
fn a_link_that_the_note_wrote_like_one_of_the_app() {
    let link = |attributes: &str| format!("<p><a {attributes}>b</a></p>");
    let ours = link("href=\"c\"");
    for theirs in [
        "class=\"internal-link\" href=\"c\"",
        "class=\"internal-link\" data-href=\"d\" href=\"c\"",
    ] {
        let note = format!("[[c]] <a {theirs}>b</a>");
        assert_approved(&note, &link(theirs), &ours, "names of the app");
        assert_counts("[[c]]", &link(theirs), &ours);
        assert!(
            compared(&note, &link(theirs), &link("href=\"d\""))
                .1
                .is_some()
        );
    }
    // One of Markdown always has the same twice, or no address that works.
    for theirs in [
        "class=\"internal-link\" data-href=\"c\" href=\"c\"",
        "class=\"internal-link\" data-href=\"data:a\"",
    ] {
        let note = format!("<a {theirs}>b</a>");
        assert_counts(&note, &link(theirs), &ours);
        assert_counts(&note, &link(theirs), &link(""));
    }
}

/// Approved differences without a rule. The note only says that there is such a thing somewhere, not whether it is this
/// one.
#[test]
fn what_is_elsewhere_in_the_note_excuses_nothing() {
    // The value over a blank line is in code, and the element is another one.
    let code = "<pre><code>&lt;div title=\"a\n\nb\"&gt;c&lt;/div&gt;</code></pre>";
    assert_counts(
        "```\n<div title=\"a\n\nb\">c</div>\n```\n<div>c</div>",
        &format!("{code}<div>c</div>"),
        &format!("{code}<div>b\"&gt;c</div>"),
    );
    // The heading below the callout has a wrong text in Obsidian, the other one a right one.
    let callout = "<div class=\"callout\" data-callout=\"a\">";
    let note = "1. > [!a] b\n> ### Here\n\nlong text\n\n### ere";
    let page = |first: &str, second: &str| {
        let heading = |text: &str, show: &str| format!("<h3 data-heading=\"{text}\">{show}</h3>");
        let (first, second) = (heading(first, "Here"), heading(second, "ere"));
        format!("<ol><li>{callout}{first}</div></li></ol>{second}")
    };
    assert_counts(note, &page("ere", "ere"), &page("Here", "Here"));
    // The sign belongs to the text.
    let heading = |text: &str| format!("{callout}<h1 data-heading=\"{text}\">a#</h1></div>");
    assert_counts("1. > [!a] b\n> # a#\n\nlong", &heading("#"), &heading("a"));
    // The same text in another language, and an element of the note that looks like a query.
    let code = "<pre class=\"language-rust\"><code>c</code></pre>";
    let live = "<div class=\"internal-query\"><span class=\"internal-query-header-title\">c</span><p>x</p></div>";
    let page = |inside: &str| format!("{code}<div class=\"markdown-embed-content\">{inside}</div>");
    let note = "```rust\nc\n```\n![[#a]]\n# a\n```query\nc\n```";
    assert_counts(note, &page(live), &page(code));
}

/// Obsidian hides the paragraph. No rule can tell in few lines that ours is where it belongs, so it is looked at.
#[test]
fn a_paragraph_that_obsidian_hides_counts() {
    let hidden = |text: &str| format!("<p dir=\"auto\">{text}</p>");
    assert_counts("a <b <!-- c -->", "", &hidden("a &lt;b "));
    // It fell out of its list or its footnote.
    for (note, theirs) in [
        ("- x\n\n  a <b <!-- c -->", "<ul><li><p>x</p></li></ul>"),
        ("1. x\n\n   a <b <!-- c -->", "<ol><li><p>x</p></li></ol>"),
        (
            "[^1]: x\n\n    a <b <!-- c -->",
            "<section><ol><li><p>x</p></li></ol></section>",
        ),
    ] {
        assert_counts(note, theirs, &format!("{theirs}{}", hidden("a &lt;b")));
    }
    // In another place, or there twice, beside blocks without a letter that could tell.
    for (note, theirs, text) in [
        (
            "!!!\n\n</a <!-- c -->\n\n???",
            "<p>!!!</p>\n\n<p>???</p>",
            "&lt;/a ",
        ),
        (
            "    </ <!-- -->",
            "<pre><code>&lt;/ &lt;!-- --&gt;</code></pre>",
            "&lt;/ ",
        ),
    ] {
        assert_counts(note, theirs, &format!("{}\n{theirs}", hidden(text)));
        assert_counts(note, theirs, &format!("{theirs}\n{}", hidden(text)));
    }
    // A definition is shown as text.
    assert_counts(
        "[x]: y \"a <b <!-- c -->\"",
        "",
        &hidden("[x]: y \"a &lt;b \""),
    );
    assert_counts("[^1]: a <b <!-- c -->", "", &hidden("[^1]: a &lt;b "));
}

#[test]
fn a_frame_without_an_address() {
    const WHY: &str = "iframe without an address";
    for (note, obsidian) in [
        (
            "<iframe src=\"about:blank\">",
            "<iframe src=\"about:blank\" width=\"9\"></iframe>",
        ),
        ("<iframe>", "<iframe sandbox=\"\"></iframe>"),
        ("<IFRAME src>", "<iframe src=\"\"></iframe>"),
        ("a <iframe></iframe> b", "<p>a <iframe></iframe> b</p>"),
    ] {
        let ours = if note.starts_with('a') {
            "<p>a  b</p>"
        } else {
            ""
        };
        assert_approved(note, obsidian, ours, WHY);
        for more in [
            "<a class=\"external-link\">b</a>",
            "<div></div>",
            "about:blank",
        ] {
            let wrong = format!("{ours}{more}");
            assert!(compared(note, obsidian, &wrong).1.is_some(), "{note}");
        }
    }
    for (note, obsidian) in [
        (
            "<iframe src=\"https://example.com/a\">",
            "<iframe src=\"https://example.com/a\"></iframe>",
        ),
        ("<iframe src=\"a:\">", "<iframe src=\"a:\"></iframe>"),
        ("![a](b)", "<iframe></iframe>"),
    ] {
        assert_counts(note, obsidian, "");
    }
}

#[test]
fn a_name_that_the_browser_has() {
    const WHY: &str = "id or name of the browser";
    for (note, obsidian, ours) in [
        ("<b id=\"title\">a</b>", "<b>a</b>", "<b id=\"title\">a</b>"),
        (
            "<div ID='links' class=b>a",
            "<div class=\"b\">a</div>",
            "<div class=\"b\" id=\"links\">a</div>",
        ),
        ("<input name=action>", "<input>", "<input name=\"action\">"),
        (
            "<b id=\"title\" name=\"links\">a</b>",
            "<b>a</b>",
            "<b id=\"title\" name=\"links\">a</b>",
        ),
        (
            "<b>c</b> <b id=\"title\">a</b>",
            "<b>c</b> <b>a</b>",
            "<b>c</b> <b id=\"title\">a</b>",
        ),
    ] {
        assert_approved(note, obsidian, ours, WHY);
        if ours.contains("a</") {
            let wrong = ours.replace("a</", "e</");
            assert!(compared(note, obsidian, &wrong).1.is_some(), "{note}");
        }
    }
    let (plain, named) = ("<b>a</b>", "<b id=\"title\">a</b>");
    for (note, obsidian, ours) in [
        // Not a name of the browser, or not in this case.
        ("<b id=\"tide\">a</b>", plain, "<b id=\"tide\">a</b>"),
        ("<b id=\"Title\">a</b>", plain, "<b id=\"Title\">a</b>"),
        // Another attribute or value.
        (
            "<b class=\"title\">a</b>",
            "<b class=\"title\">a</b>",
            "<b class=\"title\" id=\"title\">a</b>",
        ),
        ("<b name=\"title\">a</b>", plain, named),
        ("<b id=\"title\">a</b>", plain, "<b class=\"title\">a</b>"),
        ("<b id=\"title\">a</b>", "<b id=\"c\">a</b>", named),
        ("<b id=\"links\">a</b>", plain, named),
        // On another element than in the note, or only in code or a comment.
        (
            "<b id=\"title\">a</b><b>a</b>",
            "<b>a</b><b>a</b>",
            "<b>a</b><b id=\"title\">a</b>",
        ),
        (
            "<i id=\"title\">c</i><b>a</b>",
            "<i>c</i><b>a</b>",
            "<i>c</i><b id=\"title\">a</b>",
        ),
        (
            "`<b id=\"title\">`<b>a</b>",
            "<code>&lt;b id=\"title\"&gt;</code><b>a</b>",
            "<code>&lt;b id=\"title\"&gt;</code><b id=\"title\">a</b>",
        ),
        ("%%<b id=\"title\">%%<b>a</b>", plain, named),
        ("<!-- <b id=\"title\"> --><b>a</b>", plain, named),
        // What Markdown makes.
        ("`<p id=\"title\">`", "<p>a</p>", "<p id=\"title\">a</p>"),
        (
            "`<span id=\"title\">`$a$",
            "<span class=\"math\">a</span>",
            "<span class=\"math\" id=\"title\">a</span>",
        ),
        // Only the candidate leaves it out.
        ("<b id=\"title\">a</b>", named, plain),
    ] {
        assert_counts(note, obsidian, ours);
    }
}

#[test]
fn an_attribute_that_acts_by_itself() {
    const WHY: &str = "attribute that acts by itself";
    let page = |attribute: &str| format!("<p>a <b class=\"x\"{attribute}>c</b></p>");
    let note = |attribute: &str| format!("a <b class=\"x\"{attribute}>c</b>");
    for attribute in [
        " autoplay=\"\"",
        " popovertarget=\"d\"",
        " popovertargetaction=\"show\"",
        " command=\"close\"",
        " commandfor=\"d\"",
        " usemap=\"#d\"",
        " ismap=\"\"",
        " pattern=\"d+\"",
        " for=\"d\"",
        " tabindex=\"1\"",
        " tabindex=\"-2\"",
        " tabindex=\"10\"",
        " tabindex=\"d\"",
        " tabindex=\"\"",
        " aria-live=\"polite\"",
        " aria-modal=\"true\"",
        " aria-owns=\"d\"",
        " role=\"alert\"",
        " role=\"log\"",
        " role=\"status\"",
        " role=\"timer\"",
        " role=\"marquee\"",
        " role=\"dialog\"",
        " role=\"alertdialog\"",
        " role=\"Application\"",
    ] {
        let (note, theirs) = (note(attribute), page(attribute));
        assert_approved(&note, &theirs, &page(""), WHY);
        // With another value it is no approved change, nor if more is gone, or if only Obsidian has it not.
        let other = page(" for=\"other\" role=\"other\" tabindex=\"5\"");
        assert!(compared(&note, &theirs, &other).1.is_some(), "{attribute}");
        assert_counts(&note, &page(""), &theirs);
        let (name, _) = attribute.split_once('=').unwrap();
        assert_counts(&note, &theirs, &page(&format!("{name}=\"7\"")));
        for wrong in [
            "<p>a <b>c</b></p>",
            "<p>a c</p>",
            "<p>a <b class=\"x\">d</b></p>",
        ] {
            assert!(
                compared(&note, &theirs, wrong).1.is_some(),
                "{attribute}: {wrong}"
            );
        }
        // The note does not have it.
        assert_counts("a **c**", &theirs, &page(""));
    }
    for attribute in [
        " tabindex=\"0\"",
        " tabindex=\"-1\"",
        " tabindex=\" +0\"",
        " tabindex=\"-01x\"",
        " role=\"note\"",
        " role=\"note alert\"",
        " aria-label=\"d\"",
        " aria-hidden=\"true\"",
        " title=\"for\"",
        " autofocus=\"\"",
        " lang=\"de\"",
        " width=\"1\"",
        " method=\"get\"",
    ] {
        assert_counts(&note(attribute), &page(attribute), &page(""));
    }
    // An element that Obsidian could have made itself.
    let task =
        |more: &str| format!("<input class=\"task-list-item-checkbox\"{more} type=\"checkbox\">");
    assert_counts(
        "- [ ] <i role=\"status\">",
        &task(" role=\"status\""),
        &task(""),
    );
}

#[test]
fn a_table_in_a_paragraph() {
    const WHY: &str = "table in a paragraph";
    let table = "<table><tbody><tr><td>b</td></tr></tbody></table>";
    let scrolls = "<p dir=\"auto\" style=\"overflow-x: auto;\">";
    for (obsidian, candidate) in [
        (
            format!("{scrolls}{table}</p>"),
            format!("<p dir=\"auto\"></p>{table}<p dir=\"auto\"></p>"),
        ),
        (
            format!("<p style=\"color: red; overflow-x: auto;\" dir=\"auto\">{table}</p>"),
            format!("<p dir=\"auto\" style=\"color:red\"></p>{table}<p dir=\"auto\"></p>"),
        ),
        (
            format!("<p dir=\"auto\">\n{table}\n</p>"),
            format!("<p dir=\"auto\">\n</p>{table}\n<p dir=\"auto\"></p>"),
        ),
        (
            format!("<p dir=\"auto\">a{table}c <b>d</b></p>"),
            format!("<p dir=\"auto\">a</p>{table}c <b>d</b><p dir=\"auto\"></p>"),
        ),
        (
            format!(
                "<ul><li><p dir=\"auto\" id=\"x\" style=\"overflow-x: auto;\">{table}</p></li></ul>"
            ),
            format!("<ul><li><p id=\"x\"></p>{table}<p></p></li></ul>"),
        ),
        (
            format!("<ul><li><p dir=\"ltr\" style=\"overflow-x: auto;\">{table}</p></li></ul>"),
            format!("<ul><li><p></p>{table}<p></p></li></ul>"),
        ),
        (
            format!("<ul><li><p dir=\"rtl\">a{table}</p></li></ul>"),
            format!("<ul><li><p dir=\"rtl\">a</p>{table}<p></p></li></ul>"),
        ),
        (
            format!("{scrolls}<table><tbody><tr><td>b</td><td><ul><li>a</li></ul></td></tr></tbody></table></p>"),
            "<p></p><table><tbody><tr><td>b</td><td><ul><li>a</li></ul></td></tr></tbody></table><p></p>".to_string(),
        ),
        (
            format!("<p dir=\"rtl\" style=\"overflow-x: auto;\">{table}</p>"),
            format!("<p dir=\"rtl\"></p>{table}<p></p>"),
        ),
        // Of Markdown.
        (
            format!("<p dir=\"auto\">a {table} c</p>"),
            format!("<p dir=\"auto\">a </p>{table} c<p></p>"),
        ),
        (
            format!("<p>{table}{table}</p>"),
            format!("<p></p>{table}{table}<p></p>"),
        ),
        (
            format!("<ul><li><p>a</p><p align=\"center\">{table}</p></li></ul>"),
            format!("<ul><li><p>a</p><p align=\"center\"></p>{table}<p></p></li></ul>"),
        ),
        (
            format!("{scrolls}<table><tbody><tr><td><p>a{table}</p></td></tr></tbody></table></p>"),
            format!(
                "<p dir=\"auto\"></p><table><tbody><tr><td><p>a</p>{table}<p></p></td></tr></tbody></table><p dir=\"auto\"></p>"
            ),
        ),
    ] {
        assert_approved("<p>a <table></table></p>", &obsidian, &candidate, WHY);
        for (right, wrong) in [
            ("<td>b</td>", "<td>c</td>"),
            ("<td>b</td>", "<td dir=\"ltr\">b</td>"),
            ("<table>", "<table class=\"x\">"),
        ] {
            let wrong = candidate.replacen(right, wrong, 1);
            assert_ne!(wrong, candidate);
            assert!(
                compared("<p>a <table></table></p>", &obsidian, &wrong).1.is_some(),
                "{wrong}"
            );
        }
        // The last paragraph has to be there, to be empty and to have nothing else.
        let (rest, last) = candidate.rsplit_once("<p").unwrap();
        let (_, behind) = last.split_once("></p>").unwrap();
        for wrong in ["<p id=\"x\"></p>", "<p dir=\"rtl\"></p>", "<p>x</p>"] {
            let wrong = format!("{rest}{wrong}{behind}");
            assert!(
                compared("<p>a <table></table></p>", &obsidian, &wrong).1.is_some(),
                "{wrong}"
            );
        }
        let gone = format!("{rest}{behind}");
        assert!(
            compared("<p>a <table></table></p>", &obsidian, &gone).1.is_some(),
            "{gone}"
        );
    }
    let empty = "<p dir=\"auto\"></p>";
    for (obsidian, candidate) in [
        // Something else ends the paragraph.
        (
            format!("<p dir=\"auto\"><pre>a</pre>{table}</p>"),
            format!("{empty}<pre>a</pre><p></p>{table}{empty}"),
        ),
        // A direction that the table has nothing to do with.
        (
            format!("<p dir=\"ltr\">a{table}</p>"),
            format!("<p>a</p>{table}<p></p>"),
        ),
        // The table is in something else in the paragraph, or in none.
        (
            format!("<p dir=\"auto\"><b>a{table}</b></p>"),
            format!("<p dir=\"auto\"><b>a</b></p>{table}{empty}"),
        ),
        (
            format!("<div>a{table}</div>"),
            format!("<div>a<p></p>{table}<p></p></div>"),
        ),
        (
            format!("<div>{table}</div>"),
            format!("<div>{table}{empty}</div>"),
        ),
        // It does not scroll for a table that is not all there is, and the rest of the style counts.
        (
            format!("{scrolls}a{table}</p>"),
            format!("<p dir=\"auto\">a</p>{table}{empty}"),
        ),
        (
            format!("<p dir=\"auto\" style=\"color: red; overflow-x: auto;\">{table}</p>"),
            format!("{empty}{table}{empty}"),
        ),
    ] {
        assert!(
            compared("<p>a <table></table></p>", &obsidian, &candidate)
                .1
                .is_some(),
            "{obsidian}"
        );
    }
}

#[test]
fn only_the_style_lets_a_paragraph_scroll() {
    let table = "<table><tbody><tr><td>b</td></tr></tbody></table>";
    let note = "<p title=\"keep; overflow-x: auto;\" style=\"color: red;\">";
    for title in ["keep; overflow-x: auto;", " style=", "overflow-x: auto;"] {
        for style in ["", "color: red; "] {
            let obsidian =
                format!("<p title=\"{title}\" style=\"{style}overflow-x: auto;\">{table}</p>");
            let candidate = |title: &str| {
                let style = if style.is_empty() {
                    ""
                } else {
                    " style=\"color: red;\""
                };
                format!("<p{title}{style}></p>{table}<p></p>")
            };
            let right = candidate(&format!(" title=\"{title}\""));
            assert_approved(note, &obsidian, &right, "table in a paragraph");
            for wrong in ["", " title=\"\"", " title=\"keep;\"", " title=\"keep\""] {
                let found = compared(note, &obsidian, &candidate(wrong));
                assert!(found.1.is_some(), "{obsidian}: {wrong}");
            }
        }
    }
}

#[test]
fn a_direction_is_only_lost_if_there_are_only_tables() {
    const WHY: &str = "table in a paragraph";
    let table = "<table><tbody><tr><td>b</td></tr></tbody></table>";
    let pages = |inside: &str| {
        (
            format!("<p dir=\"rtl\">{inside}</p>"),
            format!("<p></p>{inside}<p></p>"),
        )
    };
    let (obsidian, candidate) = pages(&format!("{table}{table}{table}"));
    assert_approved("<p><table>", &obsidian, &candidate, WHY);
    // The direction is one of the note.
    let found = compared("<p dir=rtl><table>", &obsidian, &candidate);
    assert!(found.1.is_some());
    let auto = obsidian.replace("rtl", "auto");
    assert_approved("<p dir=\"auto\"><table>", &auto, &candidate, WHY);
    assert_approved("<table dir=\"rtl\"><p><table>", &obsidian, &candidate, WHY);
    for between in ["text", " ", "<br>", "<b>c</b>", "<!-- c -->"] {
        for inside in [
            format!("{table}{between}{table}"),
            format!("{table}{between}{table}{table}"),
            format!("{table}{table}{between}{table}"),
        ] {
            let (obsidian, candidate) = pages(&inside);
            let found = compared("<p><table>", &obsidian, &candidate);
            assert!(found.1.is_some(), "{inside}");
            let right = candidate.replacen("<p>", "<p dir=\"rtl\">", 1);
            assert_approved("<p><table>", &obsidian, &right, WHY);
        }
    }
}

#[test]
fn an_attribute_that_acts_by_itself_and_stays_counts() {
    const LEFT: &str = "is still there";
    let video = |more: &str| {
        format!("<p>a <video{more} src=\"https://example.com/a.mp4\">clip</video></p>")
    };
    let note =
        "a <video autoplay=\"\" role=\"alert\" src=\"https://example.com/a.mp4\">clip</video>";
    let both = video(" autoplay=\"\" role=\"alert\"");
    assert_approved(note, &both, &video(""), "attribute that acts by itself");
    let is_left = |found: (Vec<String>, Option<String>), name: &str| {
        let group = found.1.expect(name);
        assert!(group.contains(name) && group.contains(LEFT), "{group}");
    };
    for (left, name) in [
        (" autoplay=\"\"", "autoplay"),
        (" role=\"alert\"", "role"),
        (" autoplay=\"\" role=\"alert\"", "autoplay"),
    ] {
        is_left(compared(note, &both, &video(left)), name);
    }
    // On another element, before and behind the one that is right.
    for name in ["autoplay=\"\"", "tabindex=\"3\"", "role=\"note  Alert\""] {
        let word = name.split('=').next().unwrap();
        let note = format!("a <i {name}>b</i> <b role=\"alert\">c</b> <u {name}>d</u>");
        let page =
            |i: &str, b: &str, u: &str| format!("<p>a <i{i}>b</i> <b{b}>c</b> <u{u}>d</u></p>");
        let kept = format!(" {name}");
        let role = " role=\"alert\"";
        is_left(
            compared(&note, &page(&kept, role, ""), &page(&kept, "", "")),
            word,
        );
        is_left(
            compared(&note, &page("", role, &kept), &page("", "", &kept)),
            word,
        );
    }
    for fine in [
        "tabindex=\"0\"",
        "tabindex=\"-1\"",
        "role=\"note\"",
        "aria-label=\"d\"",
        "title=\"autoplay\"",
    ] {
        let page = |more: &str| format!("<p>a <b {fine}{more}>c</b></p>");
        assert_approved(
            &format!("a <b {} role=\"alert\">", fine.replace("role=\"note\"", "")),
            &page(" role=\"alert\"").replace("role=\"note\" ", ""),
            &page("").replace("role=\"note\"", ""),
            "attribute that acts by itself",
        );
        assert_eq!(compared("", &page(""), &page("")), (vec![], None));
    }
}

/// What the note around it has says nothing about an embedded one.
#[test]
fn a_cause_in_an_embedded_note() {
    let table = "<table><tbody><tr><td>b</td></tr></tbody></table>";
    let embed = |src: &str, inside: &str| {
        format!(
            "<p>a</p><span class=\"internal-embed markdown-embed is-loaded\" src=\"{src}\">{inside}</span>"
        )
    };
    let theirs = format!("<p dir=\"rtl\">{table}</p>");
    let ours = format!("<p></p>{table}<p></p>");
    let plain = "<p id=\"d\">\n\n| b |\n| - |\n\n</p>";
    let named = "<p dir=\"rtl\">\n\n| b |\n| - |\n\n</p>";
    let approved = (vec!["table in a paragraph".to_string()], None);
    let is_approved = |others: &[(&str, &str)], note: &str, src: &str| {
        let (theirs, ours) = (embed(src, &theirs), embed(src, &ours));
        let found = compared_with(others, note, &theirs, &ours);
        assert!(found == approved || found.1.is_some());
        let right = ours.replacen("<p></p>", "<p dir=\"rtl\"></p>", 1);
        assert_eq!(compared_with(others, note, &theirs, &right), approved);
        found == approved
    };
    let folder = [("x/Child.md", plain), ("other.md", named)];
    for src in ["Child", "child", "x/Child.md", "Child#b", "Child#a#b"] {
        assert!(is_approved(&folder, "![[child]]", src), "{src}");
        assert!(!is_approved(&folder, named, src), "{src}");
        let lost = [("Child.md", plain), ("x/child.md", named)];
        assert!(!is_approved(&lost, "![[child]]", src), "{src}");
        assert!(!is_approved(&folder[1..], "![[child]]", src), "{src}");
    }
    assert!(is_approved(&[], "![[#b]]", "#b"));
    assert!(!is_approved(&[], named, "#b"));
    // A tag over several lines of a quote, and one that a parser does not see behind a `<title>` in code.
    for note in [
        "> <p\n> dir=rtl>",
        "`<title>` <P Dir='rtl'>",
        "<p title=\">\" dir=rtl>",
        "<p/dir=rtl>",
        "<p title='<b>' dir=rtl>",
        "<p a<b dir=rtl>",
        "<p>a</p> <p lang= \"<>\"\ndir=rtl>",
    ] {
        assert!(!is_approved(&[("child.md", note)], "", "child"), "{note}");
    }
    // On another element.
    for note in [
        "<p lang=\"de\"><table dir=\"rtl\">",
        "<p title='>'>it's</p> <b dir=\"rtl\">",
        "<pre dir=\"rtl\"> dir",
        "a dir <p>dir</p>",
    ] {
        assert!(is_approved(&[("child.md", note)], "", "child"), "{note}");
    }
    // In one in another one, both count.
    let deep = |inside: &str| embed("outer", &embed("inner", inside));
    for (outer, inner, is_right) in [
        (plain, plain, true),
        (named, plain, false),
        (plain, named, false),
    ] {
        let others = [("outer.md", outer), ("inner.md", inner)];
        let found = compared_with(&others, "![[outer]]", &deep(&theirs), &deep(&ours));
        assert_eq!(found == approved, is_right, "{outer} {inner}");
    }
    // One that is beside it.
    let beside = |inside: &str| format!("{}<div>{inside}</div>", embed("child", "<b>c</b>"));
    let others = [("child.md", named)];
    assert_eq!(
        compared_with(&others, "![[child]]", &beside(&theirs), &beside(&ours)),
        approved
    );
    // The note has the name only in code.
    let (theirs, ours) = ("<b>a</b>", "<b id=\"title\">a</b>");
    let note = "`<b id=\"title\">` ![[child]]";
    assert_counts(note, &embed("child", theirs), &embed("child", ours));
}

#[test]
fn what_was_to_go_and_stays_counts() {
    let role = "<i role=\"alert\">a</i>";
    let (with, without) = (
        |more: &str| format!("<p>{role}</p>{more}"),
        |more: &str| format!("<p><i>a</i></p>{more}"),
    );
    for (stays, name) in [
        (
            "<iframe src=\"https://example.com/a\"></iframe>",
            "iframe: the element",
        ),
        ("<svg><path></path></svg>", "svg:svg: the element"),
        ("<math><mi>x</mi></math>", "mathml:math: the element"),
        ("<template>a</template>", "template: the element"),
        ("<form>a</form>", "form: the element"),
        ("<dialog open=\"\">a</dialog>", "dialog: the element"),
        ("<b class=\"x internal-link\">a</b>", "b: attribute class"),
        (
            "<b style=\"float: left; color: red\">a</b>",
            "b: attribute style",
        ),
        (
            "<b style=\"color: red; height: 1px\">a</b>",
            "b: attribute style",
        ),
        (
            "<div class=\"x\" style=\"overflow-x: hidden\">a</div>",
            "div: attribute style",
        ),
        (
            "<b data-callout-fold=\"-\">a</b>",
            "b: attribute data-callout-fold",
        ),
        ("<b id=\"fn-1\">a</b>", "b: attribute id"),
        (
            "<b data-footnote-id=\"fn-2\" id=\"fn-1\">a</b>",
            "b: attribute data-footnote-id",
        ),
        ("<i name=\"__a\">a</i>", "i: attribute name"),
        ("<img name=\"a\">", "img: attribute name"),
        ("<a href=\"b\" rel=\"next\">a</a>", "a: attribute rel"),
        ("<img src=\"file:///a.png\">", "img: attribute src"),
        ("<b data-path=\"a\">a</b>", "b: attribute data-path"),
    ] {
        let (approved, left) = compared(role, &with(stays), &without(stays));
        assert_eq!(approved, ["attribute that acts by itself"], "{stays}");
        assert_eq!(left, Some(format!("{name} is still there")));
    }
    for fine in [
        "<svg class=\"svg-icon\"><path></path></svg>",
        "<b class=\"x\" style=\"color: red\" id=\"a\" name=\"b\" data-x=\"c\">a</b>",
        "<img style=\"height: 1px\" src=\"https://example.com/a.png\">",
        "<a class=\"tag\" href=\"#a\" rel=\"noopener nofollow\">a</a>",
        "<a class=\"internal-link\" data-href=\"a\" href=\"a\">a</a>",
        "<li data-footnote-id=\"fn-1\" id=\"fn-1\">a</li>",
        "<h1 data-heading=\"a\">a</h1>",
        "<div class=\"x\" style=\"color: red; overflow-x: auto\">a</div>",
        "<div class=\"callout is-collapsed\" data-callout=\"a\" data-callout-fold=\"-\">a</div>",
        "<sup class=\"x\" data-footnote-id=\"fnref-1\" id=\"fnref-1\">a</sup>",
        "<sup id=\"fnref-1\">a</sup>",
        "<div class=\"mermaid\"><svg><path></path></svg></div>",
    ] {
        let found = compared(role, &with(fine), &without(fine));
        assert_eq!(found, (vec!["attribute that acts by itself".into()], None));
    }
}

#[test]
fn a_cause_is_the_same_value() {
    for (note, obsidian, candidate) in [
        (
            "<b class=\"tag\">",
            "<b class=\"tag math\">a</b>",
            "<b>a</b>",
        ),
        ("<b id=\"__b\">", "<b id=\"__a\">a</b>", "<b>a</b>"),
        (
            "<b data-path=\"b\">",
            "<b data-path=\"a\">a</b>",
            "<b>a</b>",
        ),
        (
            "- [ ] `<input role=\"status\">`",
            "<input class=\"task-list-item-checkbox\" role=\"status\">",
            "<input class=\"task-list-item-checkbox\">",
        ),
    ] {
        assert_counts(note, obsidian, candidate);
    }
    let page = "<li data-footnote-id=\"fn-1\">a</li>";
    assert_eq!(
        compared("<li data-footnote-id=\"fn-2\">", page, page).1,
        None
    );
    assert!(
        compared("<li data-footnote-id=\"fn-1\">", page, page)
            .1
            .is_some()
    );
}

/// Obsidian lets what is around a table scroll, and with that a browser writes the style anew.
#[test]
fn a_style_that_is_written_anew() {
    let table = "<table><tbody><tr><td>b</td></tr></tbody></table>";
    let page = |style: &str| format!("<center style=\"{style}overflow-x: auto;\">{table}</center>");
    let (theirs, ours) = (
        page("outline-offset: 0px; margin: 1px; "),
        page("margin: 1px; "),
    );
    for note in [
        "<center style=\"outline-offset: 0; margin: 1px\">",
        "<center style='OUTLINE-OFFSET:0; MARGIN:1px'>",
    ] {
        assert_approved(note, &theirs, &ours, "style with other properties");
        assert_counts(note, &theirs, &page(""));
    }
    for note in [
        "<center style=\"margin: 1px\">",
        "<b style=\"outline-offset: 0\">",
        "<center title=\"outline-offset: 0\">",
    ] {
        assert_counts(note, &theirs, &ours);
    }
}

/// Whatever Obsidian has. What the library writes itself is right, but not if a tag of the note looks the same.
#[test]
fn what_stays_is_only_right_if_the_library_wrote_it() {
    let group = |note: &str, inside: &str| {
        let page = format!("<div>{inside}</div>");
        let (approved, left) = compared(note, &page, &page);
        assert_eq!(approved, [""; 0]);
        left
    };
    for (stays, name) in [
        ("<b id=\"notesmithCaptures\">A</b>", "b: attribute id"),
        ("<b name=\"requestIdleCallback\">A</b>", "b: attribute name"),
        (
            "<b data-toggle-task=\"1\">A</b>",
            "b: attribute data-toggle-task",
        ),
        ("<b data-ns-part=\"1\">A</b>", "b: attribute data-ns-part"),
        ("<sup id=\"__a\">A</sup>", "sup: attribute id"),
        (
            "<a class=\"tag\" href=\"#a\" rel=\"next\">A</a>",
            "a: attribute rel",
        ),
        ("<b style=\"width: 1001px\">A</b>", "b: attribute style"),
        ("<b style=\"color: var(--x)\">A</b>", "b: attribute style"),
        ("<noscript>A</noscript>", "noscript: the element"),
        ("<xmp>A</xmp>", "xmp: the element"),
        (
            "<select><option><i>A</i></option></select>",
            "i: the element",
        ),
    ] {
        assert_eq!(group("A", stays), Some(format!("{name} is still there")));
        assert!(group(stays, stays).is_some());
    }
    for (like_the_library, name) in [
        (
            "<div data-callout=\"note\" data-callout-fold=\"-\">A</div>",
            "div: attribute data-callout-fold",
        ),
        (
            "<svg class=\"svg-icon\"><text>A</text></svg>",
            "svg:svg: the element",
        ),
        (
            "<svg class=\"svg-icon\" viewBox=\"0 0 1 1\"><text>A</text></svg>",
            "svg:svg: the element",
        ),
        ("<sup id=\"fn-1\">A</sup>", "sup: attribute id"),
        (
            "<li data-footnote-id=\"a\">A</li>",
            "li: attribute data-footnote-id",
        ),
        ("<p style=\"overflow-x: auto\">A</p>", "p: attribute style"),
        (
            "<p style=\"color: red; overflow-x: auto\">A</p>",
            "p: attribute style",
        ),
        (
            "<a class=\"internal-link\" data-href=\"a\" href=\"a\">A</a>",
            "a: attribute class",
        ),
        (
            "<span class=\"math math-inline\">A</span>",
            "span: attribute class",
        ),
        (
            "<h1 data-heading=\"a\">A</h1>",
            "h1: attribute data-heading",
        ),
        (
            "<div class=\"callout-content\" style=\"display: none;\">A</div>",
            "div: attribute style",
        ),
    ] {
        let (start, _) = like_the_library.split_once(">").unwrap();
        let more = if name.contains("svg") {
            ""
        } else {
            " rel=\"noopener nofollow\" dir=\"auto\""
        };
        let ours = like_the_library.replacen(start, &format!("{start}{more}"), 1);
        let is_there = |note: &str| {
            let left = group(note, &ours);
            assert!(
                left.is_none() || left == Some(format!("{name} is still there")),
                "{left:?}"
            );
            left.is_some()
        };
        assert!(is_there(like_the_library), "{like_the_library}");
        // Also if more is written there, or in other ways.
        assert!(is_there(&format!("`<title>` <b\n{start}\n title='>'>")));
        assert!(is_there(
            &(start
                .replace(' ', "\n> ")
                .replace("class=\"", "CLASS=\"d ")
                .replacen('<', "> <", 1)
                + ">")
        ));
        for note in [
            "A".to_string(),
            start.to_string(),
            format!("<i{}>", start.split_once(' ').unwrap().1),
            format!("{}>", start.split_once(' ').unwrap().0),
        ] {
            assert!(!is_there(&note), "{note}");
        }
        // In the same way for a note that is embedded.
        let page =
            format!("<span class=\"internal-embed is-loaded\" src=\"x/child#a\">{ours}</span>");
        let left = |others: &[(&str, &str)]| compared_with(others, "![[child]]", &page, &page).1;
        assert_eq!(left(&[("d.md", like_the_library), ("Child.md", "A")]), None);
        assert!(left(&[("d.md", "A"), ("Child.md", like_the_library)]).is_some());
    }
}

#[test]
fn an_image_with_the_address_of_a_file_that_stays() {
    let left = |note: &str, src: &str| {
        let page = format!("<p><img src=\"{src}\"></p>");
        compared(note, &page, &page).1
    };
    let is_left = Some("img: attribute src is still there".to_string());
    for (note, src) in [
        ("<img src=\" FILE:a\">", " FILE:a"),
        ("![](file:///x/a.png \"t\")", "app://1a/x/a.png"),
        ("![](<file:///x/a (1).png>)", "app://1a/x/a%20(1).png"),
        ("![](file:///x/a_(1).png)", "app://1a/x/a_(1).png"),
        ("![](file:///x\\B.png)", "app://1a/x%5CB.png"),
        ("<img src='file:///a b).png'>", "app://1a/a%20b).png"),
        ("<img src=file:///a.png>", "app://1a/a.png"),
        ("![](file:///a.png?b#c)", "app://1a/a.png?b#c"),
        ("[a]: File:///a.png\n![a]", "app://1a/a.png"),
        ("![a](data:text/html,a)", "data:text/html,a"),
        ("![a](data:,b) <img src=\"data:,a\">", "data:,b"),
    ] {
        assert_eq!(left(note, src), is_left, "{note}");
    }
    for (note, src) in [
        ("![](file:///ab.png)", "app://1a/b.png"),
        ("![](file:///b.png)", "app://1a/ab.png"),
        ("![](file:///x/b.png)", "app://1a/b.png"),
        ("![](file:///b.png)", "app://1a/vault/b.png"),
        ("<img src=\"data:text/html,a\">", "data:text/html,a"),
        ("<image src=data:,a>", "data:,a"),
        ("![](data:image/png,a)", "data:image/png,a"),
    ] {
        assert_eq!(left(note, src), None, "{note}");
    }
    let page = "<span class=\"internal-embed\" src=\"b\"><img src=\"app://1a/a.png\"></span>";
    let found = compared_with(&[("b.md", "![](file:///a.png)")], "![[b]]", page, page);
    assert_eq!(found.1, is_left);
}

/// Whether the style may stay on this element, and whether it has to.
fn how_style_stays(element: &str, style: &str) -> (bool, bool) {
    let style = style.replace('"', "&quot;");
    let page = |style: &str| match element {
        "b" => format!("<b{style}>a</b>"),
        _ => format!("<{element}{style}>"),
    };
    let with = page(&format!(" style=\"{style}\""));
    let may_stay = compared(&with, &with, &with).1.is_none();
    let must_stay = compared(&with, &with, &page("")).1.is_some();
    (may_stay, must_stay)
}

/// Whether the style has to stay on this element. If not, it has to go.
fn is_style_kept(element: &str, style: &str) -> bool {
    let (may_stay, must_stay) = how_style_stays(element, style);
    assert_eq!(may_stay, must_stay, "{style}");
    may_stay
}

#[track_caller]
fn assert_styles(kept: bool, styles: &[&str]) {
    for style in styles {
        assert_eq!(is_style_kept("b", style), kept, "{style}");
    }
}

/// The largest sizes that stay, as the library reads "up to about 1,000 pixels".
#[test]
fn sizes_of_a_style() {
    for (name, unit, most) in [
        ("margin", "", 1000),
        ("margin", "px", 1000),
        ("margin", "q", 1040),
        ("margin", "pt", 750),
        ("margin", "mm", 260),
        ("margin", "ch", 120),
        ("margin", "ex", 120),
        ("margin", "pc", 62),
        ("margin", "em", 60),
        ("margin", "rem", 60),
        ("margin", "cm", 26),
        ("margin", "in", 10),
        ("margin", "lh", 6),
        ("margin", "%", 100),
        ("margin-inline-start", "%", 100),
        ("padding", "%", 100),
        ("width", "%", 100),
        ("max-width", "%", 100),
        ("min-height", "%", 100),
        ("inline-size", "%", 100),
        ("min-block-size", "%", 100),
        ("column-gap", "%", 100),
        ("letter-spacing", "%", 100),
        ("text-indent", "%", 100),
        ("border-radius", "%", 1000),
        ("text-shadow", "px", 20),
        ("text-shadow", "pt", 15),
        ("font-size", "%", 6000),
    ] {
        for unit in [unit.to_string(), unit.to_uppercase()] {
            for (size, stays) in [(most, true), (most + 1, false)] {
                let style = format!("{name}: 1px {size}{unit}");
                assert_eq!(is_style_kept("b", &style), stays, "{style}");
            }
        }
    }
    assert_styles(
        true,
        &[
            "Width:.5px",
            "width: +1px",
            "width: 1e2px",
            "width: 1E+2px",
            "width: 1 px",
        ],
    );
    assert_styles(
        false,
        &[
            "margin: -1px",
            "margin: 1px -.5em",
            "margin: -0",
            "width: 1e4px",
            "width: 1e999px",
            "width: 1vw",
            "width: 1dvh",
        ],
    );
}

/// Difference 2 in docs/obsidian-differences.md.
#[test]
fn styles_that_go() {
    assert_styles(
        false,
        &[
            "font-family: \"a\", 1vw",
            "float: left",
            "display: none",
            "zoom: 2",
            "aspect-ratio: 1",
            "outline: 1px solid",
            "outline-color: red",
            "box-shadow: none",
            "writing-mode: vertical-rl",
            "font-size-adjust: 1",
            "text-wrap: balance",
            "text-wrap: PRETTY",
            "text-wrap-style: pretty",
            "width: calc(1px)",
            "width: min(1px, 2px)",
            "color: var(--a)",
            "color: rgb(var(--a))",
            "color: rgb(calc(1) 2 3)",
            "color: hsl(-20deg 50% 50%)",
            "color: lab(50% -20 30)",
            "color: rgb(1vw 2 3)",
            "background: url(a)",
            "background: url('a')",
            "background: image-set('a' 1x)",
            "background: linear-gradient(red -1px, blue)",
            "background: linear-gradient(red 1001px, blue)",
            "background: linear-gradient(red 1vw, blue)",
            "background: linear-gradient(url(a), blue)",
            "background: linear-gradient(linear-gradient(red, blue), blue)",
            "background-color: linear-gradient(red, blue)",
            "list-style-image: linear-gradient(red, blue)",
            "list-style-type: symbols('a' 'b')",
            "-moz-box-shadow: none",
            "outline-offset: 1px",
            "color: url( a;b:/* )",
            "background: URL(a\\)b)",
        ],
    );
    let of =
        |start: &str, one: &str, times: usize| format!("{start}: {}", vec![one; times].join(", "));
    for (start, one) in [
        ("background", "linear-gradient(red, blue)"),
        ("background-image", "repeating-conic-gradient(red, blue)"),
        ("text-shadow", "1px 1px rgb(1, 2, 3)"),
    ] {
        assert!(is_style_kept("b", &of(start, one, 4)), "{one}");
        assert!(!is_style_kept("b", &of(start, one, 5)), "{one}");
    }
    for unit in ["em", "ex", "ch", "cap", "ic", "lh"] {
        assert!(
            !is_style_kept("b", &format!("text-shadow: 1px .1{unit} red")),
            "{unit}"
        );
    }
    for style in ["list-style", "list-style-type"] {
        assert!(is_style_kept(
            "b",
            &format!("{style}: '{}'", "é".repeat(20))
        ));
        assert!(!is_style_kept(
            "b",
            &format!("{style}: '{}'", "é".repeat(21))
        ));
        assert!(!is_style_kept(
            "b",
            &format!("{style}: '{}'", "\\e9 ".repeat(21))
        ));
    }
}

#[test]
fn heights_and_lines_of_a_style() {
    for name in ["height", "max-height", "block-size", "max-block-size"] {
        let style = format!("{name}: 5px");
        for element in ["img", "audio", "video", "hr", "input", "progress", "meter"] {
            assert!(is_style_kept(element, &style), "{element} {style}");
        }
        for element in ["b", "p", "textarea", "table"] {
            assert!(!is_style_kept(element, &style), "{element} {style}");
        }
    }
    assert_styles(
        true,
        &[
            "line-height: 1",
            "line-height: 1.5 !important",
            "line-height: 10",
            "line-height: NORMAL",
            "line-height: inherit",
            "font: 24px serif",
            "font: 900 12px/1.5 'é', serif",
            "font: 12px / 10 serif",
            "font: 12px/normal 'a/2px'",
        ],
    );
    assert_styles(
        false,
        &[
            "line-height: 0",
            "line-height: .9",
            "line-height: 10.1",
            "line-height: 24px",
            "line-height: 150%",
            "line-height: 1.5em",
            "font: 12px/.9 serif",
            "font: 12px/11 serif",
            "font: 12px/24px serif",
            "font: 12px / 150% serif",
        ],
    );
}

#[test]
fn styles_that_stay() {
    assert_styles(
        true,
        &[
            "color: #fff ! important",
            "color:rgb(1 2 3/50%)",
            "color: RGB(1 2 3)",
            "font-family: a, b, c, d, e, f",
            "color: rgb(999 1e1 +1)",
            "color: hsl(1turn 1% 2%)",
            "color: color-mix(in srgb, red 50%, hsl(1001deg 2% 3%))",
            "color: color(display-p3 1 0 0)",
            "color: light-dark(red, blue)",
            "background: linear-gradient(1001deg, red 10%, rgb(1 2 3)) 0 0 / 10px 10px",
            "background-image: RADIAL-gradient(circle at 5px 5px, red, blue)",
            "text-shadow: 1px 1px 2px red",
            "text-wrap: nowrap",
            "list-style: square inside",
            "list-style-type: '- '",
            "font-family: 'a:b', Möwe, a_b",
            "box-sizing: border-box",
            "border-start-start-radius: 1px",
            "gap: 1em 2em",
            "direction: rtl",
        ],
    );
}

/// Decided on 2026-12-30.
#[test]
fn columns_and_other_late_decisions() {
    assert_styles(
        true,
        &[
            "columns: 1",
            "columns: 4 !important",
            "columns: 2 200px",
            "columns: auto 3",
            "COLUMNS: 20em 2",
            "column-count: 4",
            "column-count: 2 !important",
            "object-fit: contain",
            "font-family: -apple-system",
            "font-family: --a, 'b'",
        ],
    );
    assert_styles(
        false,
        &[
            "columns: 5",
            "columns: 0",
            "columns: 1.5",
            "columns: -2",
            "columns: 200px",
            "columns: auto",
            "columns: auto auto",
            "columns: inherit",
            "columns: 2 2",
            "columns: 2 5px 5px",
            "columns: 2 1001px",
            "columns: 2 50%",
            "columns: 2%",
            "columns: 2 / 5px",
            "columns: 2 red",
            "columns: 2 0deg",
            "columns: 2 1x",
            "columns: 2.0",
            "columns: 2e0",
            "columns: +2",
            "columns: 2 !",
            "columns: 2 !red",
            "column-count: 2.0",
            "column-count: 2e0",
            "columns: calc(2)",
            "column-count: 5",
            "column-count: auto",
            "column-count: 2 200px",
            "-moz-columns: 2",
            "-webkit-column-count: 2",
            "column-width: 200px",
            "column-rule: 1px solid red",
            "column-rule-color: red",
            "column-fill: auto",
            "object-position: top",
            // These say the same as others that go.
            "background: \\75rl(a)",
            "width: 1\\76w",
            "margin: /* a */-1px",
            "width: 1-5",
            "fl/* a */oat: left",
            "fl\\6f at: left",
        ],
    );
}

/// Difference 28. They have to go, but what a browser reads has to stay.
#[test]
fn comments_and_backslashes_in_a_style() {
    let page = |style: &str| format!("<b style=\"{}\">x</b>", style.replace('"', "&quot;"));
    let plain = "style without its comments and backslashes";
    for (note, ours) in [
        ("color: red/* x */", "color: red"),
        ("color: red/* a -1px", "color: red"),
        ("/* a */color: red", "color:red"),
        ("color/* a */:/* b */red", "color : red"),
        (
            "color: /*; float: left */red; margin: 0",
            "color: red; margin: 0",
        ),
        ("color: r\\65 d", "color: red"),
        ("c\\6flor: red", "color: red"),
        ("C\\4fLOR: red", "color: red"),
        ("color: red !\\69mportant", "color: red !important"),
        ("color: #f\\66", "color: #ff"),
        ("width: 1\\70x", "width: 1px"),
        ("margin: 1px/**/2px", "margin: 1px 2px"),
        ("background: \\72 gb(1 2/**/3)", "background: rgb(1 2 3)"),
        ("background: \\000072gb(1 2 3)", "background: rgb(1 2 3)"),
        ("list-style-type: '\\2022'", "list-style-type: '•'"),
        ("font-family: 'a\\\nb'", "font-family: 'ab'"),
        ("font-family: 'a\\'b'", "font-family: \"a'b\""),
        ("font-family: '/*'/* a */", "font-family: '/*'"),
        ("color: r\\65 d; color: blue", "color: red; color: blue"),
        ("width: 50%/**/", "width: 50%"),
    ] {
        let with = page(note);
        assert_approved(&with, &with, &page(ours), plain);
        assert_counts("<b>x</b>", &with, &page(ours));
        assert_counts(&page(ours), &with, &page(ours));
        assert_counts(&with, &with, &page(""));
        assert_counts(&with, &with, &page(&format!("{ours}; margin: 5px")));
        assert_left(&with, &with, &with);
    }
    for (note, ours) in [
        ("color: red/* x */", "color: blue"),
        ("color: red/* x */", "color: red/* y */"),
        ("color: red/* x */; margin: 0", "color: red"),
        ("color: red/* x */; margin: 0", "margin: 0"),
        ("color: red/* x */; margin: 0", "margin: 0; color: red"),
        ("color: red/* x */; color: blue", "color: blue"),
        ("color: red/* ; */; margin: 0", "color: red; */; margin: 0"),
        ("margin: 1/**/px", "margin: 1px"),
        ("margin: 1px/**/2px", "margin: 1px2px"),
        ("color: rgb/**/(1, 2, 3)", "color: rgb(1, 2, 3)"),
        ("color: #/**/fff", "color: #fff"),
        ("color: \\#fff", "color: #fff"),
        ("width: \\31px", "width: 1px"),
        ("font-family: a\\ b", "font-family: a b"),
        ("font-family: a\\ b", "font-family: 'a b'"),
        ("font-family: a\\,b", "font-family: a,b"),
        ("font-family: 'a\\\\b'", "font-family: 'ab'"),
        ("font-family: '/* a */b'", "font-family: 'b'"),
        ("font-family: '/* a */b'", "font-family: b"),
        ("columns: 2.0/**/", "columns: 2"),
        ("color: red !/**/important", "color: red"),
        // An escaped `%` is the name of a unit that does not exist.
        ("width: 50\\%", "width: 50%"),
        ("width: 50\\25", "width: 50%"),
        ("width: 50\\000025", "width: 50%"),
        ("color: hsl(120deg 50\\% 50%)", "color: hsl(120deg 50% 50%)"),
        // Without the spaces no browser can read it.
        ("width: calc(1px/**/+/**/2px)", "width: calc(1px + 2px)"),
        ("width: calc(1px /**/-/**/2px)", "width: calc(1px - 2px)"),
        ("width: calc(1px/**/- 2px)", "width: calc(1px - 2px)"),
        // And here it can only read theirs.
        ("background: url(a\\ b)", "background: url(a b)"),
        ("background: url(a\\ )", "background: url(a )"),
        ("background: url(a\\(b)", "background: url(a(b)"),
        ("background: url(a\\'b)", "background: url(a'b)"),
        ("background: url(a\\1 b)", "background: url(a\u{1}b)"),
        ("background: url(a b)/**/", "background: url(ab)"),
        ("--A: r\\65 d", "--a: red"),
    ] {
        let with = page(note);
        assert_counts(&with, &with, &page(ours));
    }
    // These are the same, too, but have to go for another reason.
    for (note, ours) in [
        (
            "width: calc(1px /**/+/* a *//**/ 2px)",
            "width: calc(1px + 2px)",
        ),
        ("width: calc(1px/**/-2px)", "width: calc(1px -2px)"),
        ("background: url( \\61  )", "background: url(a)"),
        ("--A: r\\65 d", "--A: red"),
    ] {
        let with = page(note);
        let still_there = Some("b: attribute style is still there".to_string());
        assert_eq!(
            compared(&with, &with, &page(ours)),
            (vec![plain.to_string()], still_there)
        );
    }
    // Not on an element of the app, whatever the note has.
    let callout = |style: &str| {
        let style = page(style).replace("<b", "<div class=\"callout\" data-callout=\"a\"");
        style.replace("</b>", "</div>")
    };
    let with = callout("color: r\\65 d");
    assert_counts(&with, &with, &callout("color: red"));
    // What the library itself writes there is right, if the note has no such tag.
    assert_eq!(compared("<b>x</b>", &with, &with).1, None);
    assert_left(&with, &with, &with);
    // One of the reasons to go is another one.
    assert_approved(
        &page("color: r\\65 d; float: left"),
        &page("color: r\\65 d; float: left"),
        &page("color: red"),
        "style with other properties",
    );
    // In quotes it is a text, and stays.
    let text = page("font-family: '/* a */'");
    assert_eq!(compared(&text, &text, &text).1, None);
}

/// All that the document names in groups.
#[test]
fn rare_styles_that_go() {
    assert_styles(
        false,
        &[
            "position: absolute",
            "z-index: 1",
            "will-change: transform",
            "flex: 1",
            "FLEX-GROW: 1",
            "grid-gap: 5px",
            "-webkit-box-pack: center",
            "-webkit-box-sizing: border-box",
            "-ms-hyphens: auto",
            "-o-transition: none",
            "overflow-x: hidden",
            "content: 'a'",
            "text-emphasis: dot",
            "caret-color: red",
            "font-feature-settings: 'smcp'",
            "background-size: 5px",
            "--a: 1",
            "--A: red",
            "mso-list: none",
            "all: unset",
            "vertical-align: 5px",
            "vertical-align: 0",
            "text-decoration: underline 1px",
            "text-shadow: 21px 1px red",
            "text-shadow: 1px 1px 21px red",
            "text-shadow: 16pt 1px red",
            "text-shadow: 2rem 1px red",
            "width: -webkit-fill-available",
            "background: -webkit-linear-gradient(red, blue)",
            "margin: 1cqw",
            "margin: 1cap",
            "margin: 1rlh",
        ],
    );
    assert_styles(
        true,
        &[
            "vertical-align: super",
            "text-decoration: underline red",
            "text-shadow: 20px 1px 20px red",
            "text-shadow: 15pt 1px red",
            "text-shadow: 25% 1px red",
            "color: #12",
            "overflow-wrap: anywhere",
        ],
    );
}

/// They have no effect in Obsidian either.
#[test]
fn styles_that_no_browser_can_read() {
    assert_styles(
        false,
        &[
            "red",
            ": red",
            "\"",
            "color",
            "' a",
            "\"color:",
            "a b: red",
            "@a url(b)",
            "color:",
            "color: #",
            "color: #fg",
            "color: #ggg",
            "color: #1-",
            "color: #12g",
            "color: #fff-5",
            "color: a.b",
            "color: [a]",
            "color: red)",
            "color: (red)",
            "text-shadow: (1px, 1px, 1px, 1px, 1px)",
            "color: rgb(1px 2 3)",
            "margin: 1px - 2px",
            "margin: 1px [",
            "margin: 1fr",
            "margin: 1x",
            "margin: 1a",
            "margin: 5.px",
            "margin: 1px\\",
        ],
    );
}

/// The library drops these too, but the document does not say so. So they have to be told.
#[test]
fn styles_that_nobody_has_decided() {
    assert_styles(
        true,
        &[
            "font-family: \"a'b\"",
            "font-family: 'a(b'",
            "font-family: 'a<b'",
            "font-family: 'a;b'",
            "font-family: 'a",
            "color: rgb(1 2 3",
            "text-align: -webkit-center",
        ],
    );
}

/// The document says nothing about these, so they are told if the library drops them, and also if it does not.
#[test]
fn styles_that_are_open() {
    for style in [
        "opacit: 1",
        "-webkit-opacit: 1",
        "-a-color: red",
        "interactivity: auto",
        "color: {a}",
        "margin: -1px {",
        "float: {} color: red",
        "@a{-1px}color: red",
        "list-style: 'a\nb'",
        "list-style: \"a\nb\"",
        "'a\nb",
        // A quote is missing, and it takes one with it that could be read.
        "\";color: red",
        "'color: red",
        "\"a;color: red; ",
        "float: 'a;color: red",
        "background: url('a;color: red",
        "opacity: 1 'a;margin: 1px",
    ] {
        assert_eq!(how_style_stays("b", style), (false, true), "{style}");
    }
}

/// Where one style ends and the next begins, and which are the same.
#[test]
fn parts_of_a_style() {
    let page = |style: &str| format!("<b style=\"{}\">x</b>", style.replace('"', "&quot;"));
    // `float: left` goes in all of these.
    for (note, rest) in [
        ("color: red; float: left", "color: red"),
        ("float: left; color: red", "color:red;"),
        ("float: left; font-family: 'a\\", "font-family: 'a"),
        ("float: left; font-family: a\\", "font-family: a\u{fffd}"),
        ("float: '(\n;color: red", "color: red"),
        ("float: \"{&#13;\n;color: red", "color: red"),
        ("float: '\\\n(&#12;;color: red", "color: red"),
        ("background: url('(\n);color: red", "color: red"),
        ("background: url(a'(\\)\n;);color: red", "color: red"),
        ("color: /* ; */red; float: left", "color: red"),
        ("/* ; */color: red; float: left", "color: red"),
        ("color: red/* float: right; */; float: left", "color: red"),
        ("font-family: 'a;b'; float: left", "font-family: 'a;b'"),
        (
            "font-family: \"a';b\"; float: left",
            "font-family: \"a';b\"",
        ),
        ("font-family: \\41  B; float: left", "font-family: A B"),
        ("margin:1px   2px;;float: left", "margin: 1px 2px"),
        ("background: url(a;b); color: red", "color: red"),
        ("background: url('a;b'); color: red", "color: red"),
        ("background: URL(a'b); color: red", "color: red"),
        ("background: url( ')' ); color: red", "color: red"),
        ("background: url(\")\"); color: red", "color: red"),
        ("width: [-1px; b: c]; color: red", "color: red"),
        ("width: [-1px, ; b: c]; color: red", "color: red"),
        (
            "font-family: '\\0 a'; float: left",
            "font-family: '\u{fffd}a'",
        ),
    ] {
        let (with, without) = (page(note), page(rest));
        assert_approved(&with, &with, &without, "style with other properties");
        assert_counts(&with, &with, &page(""));
    }
    for (note, rest) in [
        ("font-family: \\41  B; float: left", "font-family: \\41 B"),
        ("font-family: \\41  B; float: left", "font-family: AB"),
        ("font-family: 'a  b'; float: left", "font-family: 'a b'"),
        ("font-family: 'a'; float: left", "font-family: a"),
        ("color: #ffe; float: left", "color: #fff"),
        ("margin: 1px 2px; float: left", "margin: 1px"),
        ("margin: 1px 2px; float: left", "margin: 1px 2em"),
        ("margin: 1 2px; float: left", "margin: 12px"),
        ("margin: 1px, 2px; float: left", "margin: 1px 2px"),
        ("color: red; float: left; color: blue", "color: red"),
        (
            "color: red; float: left; color: blue",
            "color: blue; color: red",
        ),
        ("--a: {b;color: red;c}; float: left", "color: red"),
        ("float: rgb(; color: red", "color: red"),
        ("float: left; --a: {b;c}", "--a: {b"),
        ("float: <!--url(a');color: red", ""),
        ("float: @url(a');float:');color: red", ""),
        ("float: '(\n;color: red", ""),
        ("float: \"[\n;color: red", ""),
        ("float: '/*&#13;;color: red", ""),
        ("background: url('(\n);color: red", ""),
    ] {
        let with = page(note);
        assert_counts(&with, &with, &page(rest));
    }
}

/// A line of a text that ends with a `\` goes on in the next one.
#[test]
fn a_marker_over_several_lines() {
    let marker = |letters: usize, end: &str| {
        let text = "a".repeat(letters);
        format!("list-style-type: '{text}\\{end}'")
    };
    for end in ["\n", "&#13;", "&#13;\n", "&#12;"] {
        assert!(how_style_stays("b", &marker(20, end)).1, "{end:?}");
        assert!(!how_style_stays("b", &marker(21, end)).1, "{end:?}");
    }
}

#[test]
fn a_frame_with_spaces_around_its_address() {
    let link = |href: &str, text: &str| {
        format!(
            "<a href=\"{href}\" rel=\"noopener nofollow\" class=\"external-link\" target=\"_blank\">{text}</a>"
        )
    };
    let address = "https://example.com/a";
    for (written, src) in [
        ("https://example.com/a ", address),
        (" https://example.com/a b\t", "https://example.com/a%20b"),
        ("https://example.com/\na", address),
    ] {
        let note = format!("<iframe src=\"{written}\">");
        for frame in [
            format!("<iframe src=\"{written}\"></iframe>"),
            format!("<div class=\"webview-frame\"><webview src=\"{src}\"></webview></div>"),
        ] {
            assert_approved(&note, &frame, &link(written, written), "iframe");
            assert_approved(&note, &frame, &link(written, written.trim()), "iframe");
            for wrong in [
                link(written, "a"),
                link(written, &format!("\n{written}")),
                link(written, ""),
                link(written, &format!("{written}b")),
                link("https://example.com/b ", "https://example.com/b"),
                link("https://example.com/b ", written),
            ] {
                assert_counts(&note, &frame, &wrong);
            }
        }
    }
}

#[test]
fn below_the_limit_no_text_is_lost() {
    let deep = |inside: &str| {
        page(&format!(
            "{}{inside}{}",
            "<ul>".repeat(201),
            "</ul>".repeat(201)
        ))
    };
    let theirs = deep("<b>US</b> 1, é");
    let is_right = |ours: &str| lost_below_limit(&theirs, &page(ours)).is_none();
    for right in [
        "US 1 é",
        "<ul><li>- - U S x*1*</li></ul>é",
        "US <i>1</i>, é b",
    ] {
        assert!(is_right(right), "{right}");
    }
    for wrong in [
        "",
        "us 1 é",
        "US 1 É",
        "US é",
        "US 1",
        "1 US é",
        "<b title=\"US 1 é\"></b>",
        "é 1 US",
    ] {
        assert!(!is_right(wrong), "{wrong}");
    }
    // Whether the note has this title, the pages do not tell.
    let theirs = deep(
        "<div class=\"callout\" data-callout=\"note\"><div class=\"callout-title-inner\">Note</div></div>",
    );
    let is_right = |ours: &str| lost_below_limit(&theirs, &page(ours)).is_none();
    assert!(is_right("[!note] Note"));
    for wrong in [
        "[!note] note",
        "<span>[!note]</span> note",
        "[!note]\nnote",
        "[!note]<br>note",
        // It is told although only Obsidian made the title.
        "[!note]",
    ] {
        assert!(!is_right(wrong), "{wrong}");
    }
}

/// Where an image could be of Markdown, none keeps such an address.
#[test]
fn an_address_of_data_only_stays_on_an_image_of_html() {
    let html = "<img alt=\"x\" src=\"data:text/html,a\">";
    let is_left = |note: &str, page: &str| compared(note, page, page).1.is_some();
    let with = |more: &str| html.replace('>', &format!(" {more}>"));
    for (note, page) in [
        (html.to_string(), html.to_string()),
        (format!("> `a` {html}\n> [b](c)!"), html.to_string()),
        (format!("{html} {html}"), format!("{html}{html}")),
        (
            with("autoplay usemap=\"#a\" name=\"b\" onerror=\"c()\""),
            html.to_string(),
        ),
        (
            with("class=\"a b\" style=\"width: 1px\""),
            with("class=\"b a\" style=\"width:1px\""),
        ),
    ] {
        assert!(!is_left(&note, &page), "{note}");
    }
    // The tag has not all of the image.
    for tag in [
        html.replace("alt=\"x\" ", ""),
        html.replace("\"x\"", "\"y\""),
    ] {
        assert!(is_left(&tag, html), "{tag}");
    }
    // Something of the tag is not there.
    for more in ["title=\"other\"", "class=\"a\"", "style=\"width: 1px\""] {
        assert!(is_left(&with(more), html), "{more}");
    }
    assert!(is_left(&with("class=\"a b\""), &with("class=\"a\"")));
    let (one, two) = ("style=\"width: 1px\"", "style=\"width: 1px; height: 1px\"");
    assert!(is_left(&with(two), &with(one)));
    let markdown = "![x](data:text/html,a)";
    for behind in [
        String::new(),
        html.to_string(),
        with("title=\"other\""),
        format!("`{html}`"),
        format!("\n````\nx ``` y\n{html}\n````"),
        format!("<!-- {html} -->"),
        format!("$${html}$$"),
    ] {
        assert!(is_left(&format!("{markdown} {behind}"), html), "{behind}");
    }
    let embed = format!("<span class=\"internal-embed\" src=\"b#c\">{html}</span>");
    let left =
        |outer: &str, inner: &str| compared_with(&[("a/B.md", inner)], outer, &embed, &embed).1;
    assert_eq!(left(markdown, html), None);
    assert!(left(html, markdown).is_some());
    // Which of two notes with this name is embedded, nothing tells. One with another name is not.
    for others in [
        [("a/B.md", markdown), ("a/C.md", html)],
        [("a/B.md", markdown), ("c/B.md", html)],
        [("a/C.md", "A"), ("a/D.md", html)],
    ] {
        assert!(compared_with(&others, "A", &embed, &embed).1.is_some());
    }
}

/// The library lets what is around a table scroll. That excuses nothing else.
#[test]
fn a_style_of_the_note_beside_one_of_the_library() {
    let table = "<table><tbody><tr><td>A</td></tr></tbody></table>";
    for class in ["language-rust", "callout-content", "x"] {
        for style in ["float: left", "color: red; float:left"] {
            let page =
                |style: &str| format!("<div class=\"{class}\" style=\"{style}\">{table}</div>");
            let note = page(style);
            let with = page(&format!("{style}; overflow-x: auto;"));
            assert!(compared(&note, &with, &with).1.is_some(), "{with}");
            let ours = format!("<div class=\"{class}\">{table}</div>");
            let own = page("overflow-x: auto;");
            if class == "language-rust" {
                assert_eq!(compared(&ours, &own, &own).1, None);
            }
            assert!(compared(&own, &own, &own).1.is_some());
        }
    }
    // The tag has no style, but the class is of the note.
    let page = |style: &str| format!("<div class=\"footnotes\"{style}>{table}</div>");
    let ours = page(" style=\"overflow-x: auto;\"");
    assert!(compared(&page(""), &ours, &ours).1.is_some());
    // Neither the note nor the library has the other style.
    let ours = format!("<div style=\"float: left; overflow-x: auto;\">{table}</div>");
    assert!(compared("A", &ours, &ours).1.is_some());
    // What the app writes, and the note does not.
    let hidden =
        "<div class=\"callout-content\" style=\"display: none; overflow-x: auto;\">A</div>";
    assert_eq!(compared("A", hidden, hidden).1, None);
}

/// Each approved rule with a note, Obsidian's page and the approved one. What else could be on the page is
/// made of these by code, and counts.
#[test]
fn nothing_near_an_approved_page_is_approved() {
    let table = "<table><tbody><tr><td>b</td></tr></tbody></table>";
    let link = "<a class=\"external-link\" href=\"https://example.com/d\" rel=\"noopener nofollow\" \
                target=\"_blank\">https://example.com/d</a>";
    let icon = |name: &str, inside: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" \
             fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" \
             stroke-linejoin=\"round\" class=\"svg-icon lucide-{name}\">{inside}</svg>"
        )
    };
    let copy = icon(
        "copy",
        "<rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" rx=\"2\" ry=\"2\"></rect>\
         <path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2\"></path>",
    );
    let file = icon(
        "file",
        "<path d=\"M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 \
         3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z\"></path><path d=\"M14 2v5a1 1 0 0 0 1 1h5\"></path>",
    );
    let pairs = [
        (
            "svg",
            "a<svg><g/></svg>b",
            "<p>a<svg><g></g></svg>b</p>",
            "<p>ab</p>",
        ),
        (
            "math",
            "<math>x</math>b",
            "<p><math>x</math>b</p>",
            "<p>b</p>",
        ),
        (
            "template",
            "a<template>x</template>b",
            "<p>a<template>x</template>b</p>",
            "<p>ab</p>",
        ),
        (
            "form",
            "<form action=\"d\">",
            "<form action=\"d\"><i lang=\"e\">a</i>b</form>",
            "<i lang=\"e\">a</i>b",
        ),
        (
            "dialog",
            "<dialog open>",
            "<dialog open=\"\"><i>a</i>b</dialog>",
            "<i>a</i>b",
        ),
        (
            "image with a file: address",
            "![a|9](file:///x/b.png)",
            "<p><img src=\"app://1a/x/b.png\" alt=\"a\" width=\"9\">c</p>",
            "<p><img alt=\"a\" width=\"9\">c</p>",
        ),
        (
            "Markdown image with a data: address that is no image",
            "![a|9](data:,b)",
            "<p><img src=\"data:,b\" alt=\"a\" width=\"9\">c</p>",
            "<p><img alt=\"a\" width=\"9\">c</p>",
        ),
        (
            "iframe",
            "<iframe src=\"https://example.com/d\">",
            "<p>a<iframe src=\"https://example.com/d\" title=\"e\"></iframe>b</p>",
            &format!("<p>a{link}b</p>"),
        ),
        (
            "iframe without an address",
            "<iframe src=\"about:blank\">",
            "<p>a<iframe src=\"about:blank\"></iframe>b</p>",
            "<p>ab</p>",
        ),
        (
            "block with a base",
            "```base\na\n```",
            "<div class=\"block-language-base bases-embed\"><div>8 results</div></div>",
            &format!(
                "<pre class=\"language-base\"><code class=\"language-base is-loaded\">a\n</code>\
                 <button class=\"copy-code-button\">{copy}</button></pre>"
            ),
        ),
        (
            "embedded base",
            "![[d.base]]",
            "<p><span class=\"internal-embed bases-embed is-loaded\" src=\"d.base\"><div>8</div></span></p>",
            &format!(
                "<p><span class=\"internal-embed file-embed mod-generic is-loaded\" src=\"d.base\">\
                 <div class=\"file-embed-title\"><span class=\"file-embed-icon\">{file}</span> d.base</div></span></p>"
            ),
        ),
        (
            "table in a paragraph",
            "<p class=\"d\">a<table>",
            &format!("<p class=\"d\">a{table}<i lang=\"e\">c</i></p>"),
            &format!("<p class=\"d\">a</p>{table}<i lang=\"e\">c</i><p></p>"),
        ),
        (
            "select with more than choices",
            "<select name=\"d\"><option><b>a",
            "<select name=\"d\"><hr><option value=\"e\"><b>a</b></option></select>",
            "<select name=\"d\"><hr><option value=\"e\">a</option></select>",
        ),
        (
            "style with other properties",
            "<b title=\"d\" style=\"color: red; float: left; width: 60em; margin: 1001px\">",
            "<b title=\"d\" style=\"color: red; float: left; width: 60em; margin: 1001px\">a</b>",
            "<b title=\"d\" style=\"color: red; width: 60em\">a</b>",
        ),
        (
            "style with other properties",
            "<b title=\"d\" style=\"zoom: 1\">",
            "<b title=\"d\" style=\"zoom: 1\">a</b>",
            "<b title=\"d\">a</b>",
        ),
        (
            "rel",
            "<a href=\"d\" rel=\"next\">",
            "<a href=\"d\" rel=\"next\">a</a>",
            "<a href=\"d\" rel=\"noopener nofollow\">a</a>",
        ),
        (
            "names of the app",
            "<b title=\"d\" class=\"d tag e\">",
            "<b title=\"d\" class=\"d tag e\">a</b>",
            "<b title=\"d\" class=\"d e\">a</b>",
        ),
        (
            "names of the app",
            "<b title=\"d\" data-toggle-task=\"d\">",
            "<b title=\"d\" data-toggle-task=\"d\">a</b>",
            "<b title=\"d\">a</b>",
        ),
        (
            "id or name of the app",
            "<b title=\"d\" id=\"notesmithCaptures\">",
            "<b title=\"d\" id=\"notesmithCaptures\">a</b>",
            "<b title=\"d\">a</b>",
        ),
        (
            "name of an image",
            "<img alt=\"a\" name=\"d\">",
            "<p><img alt=\"a\" name=\"d\">c</p>",
            "<p><img alt=\"a\">c</p>",
        ),
        (
            "attribute that acts by itself",
            "<b title=\"d\" autoplay>",
            "<b title=\"d\" autoplay=\"\">a</b>",
            "<b title=\"d\">a</b>",
        ),
        (
            "id or name of the browser",
            "<b lang=\"d\" id=\"title\">",
            "<b lang=\"d\">a</b>",
            "<b lang=\"d\" id=\"title\">a</b>",
        ),
    ];
    for (why, note, obsidian, candidate) in pairs {
        assert_approved(note, obsidian, candidate, why);
        // In other places there is the same without a cause.
        let more = "<p title=\"d\">a<u class=\"e\">b</u></p>";
        let around = |page: &str| parse(&format!("{more}{page}{more}")).unwrap();
        let (theirs, right) = (around(obsidian), around(candidate));
        let mut near = Vec::new();
        let mut add = |what: &str, tree: Tree| near.push((what.to_string(), tree));
        add("nothing done", theirs.clone());
        add("in front", {
            let mut moved = around(&format!("{candidate}{more}"));
            moved.drain(..parse(more).unwrap().len());
            moved
        });
        for at in 0..right.len() {
            let with = |change: &dyn Fn(&mut Data)| {
                let mut tree = right.clone();
                change(&mut tree[at].data);
                tree
            };
            let end = (at + 1..right.len()).find(|&end| right[end].depth <= right[at].depth);
            let mut lost = right.clone();
            lost.drain(at..end.unwrap_or(right.len()));
            add("lost", lost);
            let Data::Element { name, attrs } = &right[at].data else {
                add(
                    "other text",
                    with(&|data| *data = Data::Text("near".into())),
                );
                continue;
            };
            let mut only_text = right.clone();
            for node in &mut only_text[at..end.unwrap_or(right.len())] {
                node.depth = node.depth.saturating_sub(1);
            }
            only_text.remove(at);
            add("element lost", only_text);
            let set = |key: &str, value: Option<&str>| {
                with(&|data| {
                    if let Data::Element { attrs, .. } = data {
                        match value {
                            Some(value) => attrs.insert(key.into(), value.into()),
                            None => attrs.remove(key),
                        };
                    }
                })
            };
            add("another attribute", set("title", Some("near")));
            for (key, value) in attrs {
                add("attribute lost", set(key, None));
                add("other value", set(key, Some(&format!("{value}x"))));
                add("other value", set(key, Some("")));
            }
            // What Obsidian has there or on another element of this kind, one at a time.
            for node in &theirs {
                if let Data::Element {
                    name: other,
                    attrs: all,
                } = &node.data
                    && other == name
                {
                    for (key, value) in all {
                        add("stays", set(key, Some(value)));
                    }
                }
            }
        }
        let right = page(&html(&right));
        let mut count = 0;
        for (what, tree) in near {
            let near = html(&tree);
            let near_page = page(&near);
            // Of the names of a browser, Obsidian is the one that takes something away.
            let is_theirs = why == "id or name of the browser" && near_page == page(&html(&theirs));
            if near_page == right || is_theirs {
                continue;
            }
            count += 1;
            let left = compared(note, &html(&theirs), &near).1;
            assert!(left.is_some(), "{why}: {what}: {near}");
        }
        assert!(count > 20, "{why}: {count}");
    }
}

/// A tree as text again.
fn html(tree: &Tree) -> String {
    let mut html = String::new();
    let mut open: Vec<(usize, &str)> = Vec::new();
    let escaped = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;")
    };
    for node in tree {
        while let Some((_, name)) = open.last().filter(|(depth, _)| *depth >= node.depth) {
            html += &format!("</{name}>");
            open.pop();
        }
        match &node.data {
            Data::Element { name, attrs } => {
                let name = name.rsplit(':').next().unwrap();
                html += &format!("<{name}");
                for (key, value) in attrs {
                    html += &format!(" {key}=\"{}\"", escaped(value));
                }
                html += ">";
                if !matches!(name, "img" | "hr") {
                    open.push((node.depth, name));
                }
            }
            Data::Text(text) => html += &escaped(text),
            Data::Comment(_) => {}
        }
    }
    for (_, name) in open.into_iter().rev() {
        html += &format!("</{name}>");
    }
    html
}

/// Differences 25 and 2. Obsidian's browser writes the style of what is around a table anew.
#[test]
fn a_style_that_stays_as_it_was_written() {
    let page = |style: &str| {
        format!("<div style=\"{style}\"><table><tbody><tr><td>a</td></tr></tbody></table></div>")
    };
    let anew = "style that a browser writes anew";
    for (note, theirs, why) in [
        ("color:red", "color: red;", anew),
        ("border-top-width: 0", "border-top-width: 0px;", anew),
        ("border-radius: 0 5px", "border-radius: 0px 5px;", anew),
        ("padding-left:0", "padding-left: 0px;", anew),
        ("max-width: 0", "max-width: 0px;", anew),
        ("column-gap: 0", "column-gap: 0px;", anew),
        ("tab-size: 2.0", "tab-size: 2;", anew),
        ("opacity: 0", "opacity: 0px;", ""),
        ("line-height: 0", "line-height: 0px;", ""),
        ("tab-size: 0", "tab-size: 0px;", ""),
        ("border-color: 0", "border-color: 0px;", ""),
        ("color: rgb(0,0,0)", "color: rgb(0px, 0px, 0px);", ""),
        (
            "border: 0 solid rgb(0, 0, 0)",
            "border: 0px solid rgb(0px, 0, 0);",
            "",
        ),
        ("margin: 1.0em", "margin: -1em;", ""),
        ("margin: -1.0em", "margin: 1em;", ""),
        ("font-family: Aa", "font-family: aa;", ""),
        ("list-style-type: Aa", "list-style-type: aa;", ""),
        ("columns: 2.0", "columns: 2;", ""),
        ("a  b", "a b;", ""),
        ("--a: Red", "--a: red;", ""),
        (
            "background: linear-gradient(RED, blue)",
            "background: linear-gradient(red, blue);",
            "",
        ),
        ("COLOR: Red", "color: red;", anew),
        ("color: #888", "color: rgb(136, 136, 136);", anew),
        ("color: #8a0C1f", "color: rgb(138, 12, 31);", anew),
        ("color: #ffff", "color: rgb(255, 255, 255);", anew),
        ("color: #00000080", "color: rgba(0, 0, 0, 0.5);", anew),
        ("color: #0008", "color: rgba(0, 0, 0, 0.533);", anew),
        ("margin: 0 auto", "margin: 0px auto;", anew),
        ("margin: 1.0em", "margin: 1em;", anew),
        ("margin: 1.0em", "margin: 1.1em;", ""),
        ("margin: 1.0em", "margin: 1px;", ""),
        ("font-family: 'Aa', Bb", "font-family: Aa, Bb;", ""),
        ("font-family: 'A a',Bb", "font-family: 'A a', Bb;", anew),
        (
            "border: 1px solid #888; padding: 0 1em",
            "border: 1px solid rgb(136, 136, 136); padding: 0px 1em;",
            anew,
        ),
        ("color: #000000c8", "color: rgba(0, 0, 0, 0.784);", anew),
        ("color: #888", "color: rgb(136, 136, 137);", ""),
        ("color: #888", "color: rgb(136%, 136%, 136%);", ""),
        ("color: #888", "color: rgba(136, 136, 136, 0.5);", ""),
        ("color: #0008", "color: rgba(0, 0, 0, 0.5);", ""),
        ("color: #0008", "color: rgb(0, 0, 0);", ""),
        ("color: #88", "color: rgb(136, 136, 136);", ""),
        ("color: rgb(1 2 3)", "color: rgb(1, 2, 3);", ""),
        ("margin: 0 auto", "margin: 0em auto;", ""),
        ("margin: 1 auto", "margin: 1px auto;", ""),
        ("margin: 0px", "margin: 0;", ""),
        ("margin: 0 auto", "margin: 0px;", ""),
        ("margin: 0", "margin: 0px auto;", ""),
        ("margin: 0", "padding: 0px;", ""),
        ("margin: 0", "margin: 1px;", ""),
        ("opacity: 1", "opacity: 0;", ""),
        ("margin: 0; padding: 0", "padding: 0px; margin: 0px;", ""),
        ("--a: 0", "--a: 0px;", ""),
        ("color: red; margin: 0", "margin: 0px; color: red;", ""),
        ("color: red; margin: 0", "color: red;", ""),
        ("color: red", "color: red; margin: 0px;", ""),
    ] {
        let tag = format!("<div style=\"{note}\"><table>");
        let ours = page(&format!(
            "{}; overflow-x: auto;",
            note.trim_end_matches(';')
        ));
        let theirs = page(&format!("{theirs} overflow-x: auto;"));
        if why.is_empty() {
            assert_counts(&tag, &theirs, &ours);
        } else {
            assert_approved(&tag, &theirs, &ours, why);
            // Only what scrolls is written anew, and only Obsidian may let it.
            let own = format!("{tag}</table></div><p style=\"overflow: auto\">b</p>");
            assert_counts(&own, &theirs, &ours);
            let still = |page: &str| page.replace("overflow-x: auto;", "");
            assert_counts(&tag, &theirs, &still(&ours));
            assert_counts(&tag, &still(&theirs), &still(&ours));
        }
    }
    // The author wrote that it scrolls, and that is lost.
    assert_counts(
        "<div style=\"color: #888; overflow-x: auto\"><table>",
        &page("color: rgb(136, 136, 136); overflow-x: auto;"),
        &page("color: #888"),
    );
    // Not together with one that goes.
    assert_counts(
        "<div style=\"color: #888; float: left\"><table>",
        &page("color: rgb(136, 136, 136); float: left; overflow-x: auto;"),
        &page("color: #888; overflow-x: auto;"),
    );
    // The table has to be right inside, at the same place on both pages.
    let tag = "<div style=\"color: #888\">";
    let theirs = "<div style=\"color: rgb(136, 136, 136); overflow-x: auto;\">";
    let ours = "<div style=\"color: #888; overflow-x: auto;\">";
    let around = |start: &str, inside: &str| format!("{start}{inside}</div>");
    for inside in [format!("b{TABLE}"), format!("<b>b</b>{TABLE}c")] {
        let (theirs, ours) = (around(theirs, &inside), around(ours, &inside));
        assert_approved(tag, &theirs, &ours, anew);
    }
    for inside in ["b".to_string(), format!("<ul><li>{TABLE}</li></ul>")] {
        assert_counts(tag, &around(theirs, &inside), &around(ours, &inside));
        let next = |page: String| format!("{page}{TABLE}");
        assert_counts(
            tag,
            &next(around(theirs, &inside)),
            &next(around(ours, &inside)),
        );
    }
    let (with, without) = (around(theirs, &format!("b{TABLE}")), around(ours, TABLE));
    assert_counts(tag, &with, &without);
    let (theirs, ours) = (around(theirs, TABLE), around(ours, TABLE));
    assert_counts(tag, &theirs, &ours.replace("div", "section"));
    // Not on something of the app, and only if both let it scroll.
    let of_the_app =
        |page: &str| page.replacen("<div", "<div class=\"internal-embed\" src=\"b\"", 1);
    assert_counts(tag, &of_the_app(&theirs), &of_the_app(&ours));
    let other = |page: &str| page.replace("overflow-x: auto", "margin: 1px");
    assert_counts(tag, &other(&theirs), &ours);
    assert_counts(tag, &theirs, &other(&ours));
}

/// The spelling of another element is no proof, nor is it that the author lets something scroll.
#[test]
fn a_style_like_the_one_of_another_element() {
    let two = |tag: &str, inside: &str, first: &str, second: &str| {
        format!(
            "<{tag} style=\"{first}\">{inside}</{tag}><{tag} style=\"{second}\">{inside}</{tag}>"
        )
    };
    for (first, second) in [
        ("opacity:0px;overflow-x:auto", "opacity:0"),
        ("color:rgb(136,136,136);overflow-x:auto", "color:#888"),
        ("color:rgb(0px,0px,0px);overflow-x:auto", "color:rgb(0,0,0)"),
        ("margin:-1.0em;overflow-x:auto", "margin:1em"),
        ("margin:0px;overflow-x:auto", "margin:0"),
    ] {
        for inside in ["a", TABLE] {
            let page = two("div", inside, first, second);
            let scrolls = format!("{second};overflow-x:auto");
            for ours in [second, &scrolls] {
                assert_left(&page, &page, &two("div", inside, ours, second));
            }
        }
    }
}

/// What an author lets scroll does not have to, but a table does.
#[test]
fn a_table_that_does_not_scroll_any_more() {
    let page = |first: &str, inside: &str, second: &str| {
        format!("<div{first}>{inside}</div><div{second}>b</div>")
    };
    let style = |style: &str| format!(" style=\"{style}\"");
    let why = "style with other properties";
    let (author, gone) = (style("opacity:0;overflow-x:auto"), style("opacity:0"));
    for (tag, own, without) in [
        (
            style("color:red"),
            style("color: red; overflow-x: auto;"),
            style("color: red;"),
        ),
        (String::new(), style("overflow-x: auto;"), String::new()),
        (
            style("float:left"),
            style("float: left; overflow-x: auto;"),
            String::new(),
        ),
    ] {
        let note = page(&tag, TABLE, &author);
        let theirs = page(&own, TABLE, &author);
        assert_left(&note, &theirs, &page(&without, TABLE, &author));
        assert_left(&note, &theirs, &page(&without, TABLE, &gone));
        let theirs = page(&own, &format!("<b>c</b>{TABLE}"), &author);
        assert_left(
            &note,
            &theirs,
            &page(&without, &format!("<b>c</b>{TABLE}"), &gone),
        );
    }
    // Also if the author has it on this very element, or only in code.
    for own in [
        "overflow-x: auto; color: red;",
        "overflow: auto;",
        "overflow: auto hidden; color: red;",
    ] {
        let theirs = page(&style(own), TABLE, "");
        let color = if own.contains("color") {
            style("color: red;")
        } else {
            String::new()
        };
        assert_left(&theirs, &theirs, &page(&color, TABLE, ""));
    }
    let theirs = page(&style("overflow-x: auto;"), TABLE, "");
    assert_left(
        "`<div style=\"overflow-x: hidden\">`",
        &theirs,
        &page("", TABLE, ""),
    );
    // This is no scrolling.
    let own = style("overflow-wrap: anywhere; float: left;");
    let ours = page(&style("overflow-wrap: anywhere;"), TABLE, "");
    assert_approved(&page(&own, TABLE, ""), &page(&own, TABLE, ""), &ours, why);
    // The author's own goes, and what else goes may do so if the table still scrolls.
    let (tag, own) = (style("color:red"), style("color:red; overflow-x: auto;"));
    let ours = page(&own, TABLE, &gone);
    assert_approved(
        &page(&tag, TABLE, &author),
        &page(&own, TABLE, &author),
        &ours,
        why,
    );
    let (own, left) = ("float: left; overflow-x: auto;", style("overflow-x: auto;"));
    let note = page(&style("float:left"), TABLE, "");
    assert_approved(
        &note,
        &page(&style(own), TABLE, ""),
        &page(&left, TABLE, ""),
        why,
    );
    let note = page(&author, "a", "");
    assert_approved(&note, &note, &page(&gone, "a", ""), why);
}

/// A tag in code, or one of another element, says nothing about an element of Obsidian.
#[test]
fn what_another_tag_is_no_proof_for() {
    for (note, theirs, ours) in [
        (
            "`<a class=\"external-link\">` <a class=\"x\" href=\"https://example.com/\">w</a>",
            "<a class=\"x external-link\" href=\"https://example.com/\">w</a>",
            "<a class=\"x\" href=\"https://example.com/\">w</a>",
        ),
        (
            "> [!note]- a\n\n<div data-callout-fold=\"-\">b</div>",
            "<div data-callout-fold=\"-\" data-callout=\"note\" class=\"callout is-collapsible is-collapsed\">a</div>",
            "<div data-callout=\"note\" class=\"callout is-collapsible is-collapsed\">a</div>",
        ),
        (
            "```mermaid\na\n```\n\n`<svg>`",
            "<div class=\"mermaid\"><svg id=\"m1\"><g></g></svg></div>",
            "<div class=\"mermaid\"></div>",
        ),
        (
            "```mermaid\na\n```\n\n`<svg>`",
            "<div class=\"mermaid\"><svg><g></g></svg></div>",
            "<div class=\"mermaid\"></div>",
        ),
        (
            "$a$ `<math>`",
            "<p><span class=\"math math-inline is-loaded\"><math><mi>a</mi></math></span></p>",
            "<p><span class=\"math math-inline is-loaded\"></span></p>",
        ),
        (
            "<b class=\"tag\">a</b><b style=\"color:red\">b</b>",
            "<b class=\"tag\" style=\"color:red\">a</b>",
            "<b style=\"color:red\">a</b>",
        ),
        // The scrolling is not from the note.
        (
            "<b style=\"color:red\">a</b>",
            "<b style=\"color:red;overflow-x:auto\">a</b>",
            "<b style=\"color:red\">a</b>",
        ),
        ("<svg id=\"a\">", "<p>a<svg id=\"b\"></svg></p>", "<p>a</p>"),
        (
            "<svg id=\"a\">",
            "<p>a<svg id=\"a\" style=\"color:red\"></svg></p>",
            "<p>a</p>",
        ),
        (
            "<p style=\"float:left\">a</p><p id=\"b\">b</p>",
            "<p style=\"float:left\">a</p><p id=\"b\" style=\"float:left\">b</p>",
            "<p>a</p><p id=\"b\">b</p>",
        ),
    ] {
        assert_left(note, theirs, ours);
    }
    // Obsidian adds some, and writes some in another way.
    let names = "names of the app";
    for (note, theirs) in [
        (
            "<a class=\"x tag\">a</a>",
            "<a class=\"x tag\" rel=\"noopener nofollow\" target=\"_blank\">a</a>",
        ),
        (
            "<p class=\"x tag\">a</p>",
            "<p class=\"x tag\" dir=\"auto\">a</p>",
        ),
        (
            "<img class=\"x tag\" src=\"https://example.com/a.png\">",
            "<img class=\"x tag\" src=\"https://example.com/a.png\" referrerpolicy=\"no-referrer\">",
        ),
        (
            "<b class=\"x tag\" title=\"a  b\">a</b>",
            "<b class=\"x tag\" title=\"a b\">a</b>",
        ),
    ] {
        assert_approved(note, theirs, &theirs.replace("x tag", "x"), names);
    }
    let drawing = "<svg viewBox=\"0 0 1 1\"></svg>";
    assert_approved(drawing, &format!("<p>a{drawing}</p>"), "<p>a</p>", "svg");
    // The address can be another one, and the mark of a paragraph around a table is not of Obsidian.
    let note = "<a class=\"x tag\" href=\"https://example.com\">a</a>";
    let page = |class: &str| format!("<a class=\"{class}\" href=\"https://example.com/\">a</a>");
    assert_approved(note, &page("x tag"), &page("x"), names);
    let theirs = format!("<p class=\"x tag\">{TABLE}</p>");
    let (_, left) = compared(
        &theirs,
        &theirs,
        &format!("<p class=\"x\"></p>{TABLE}<p></p>"),
    );
    assert_eq!(left, None);
}

/// Difference 26.
#[test]
fn a_direction_that_does_not_exist() {
    let page = |dir: &str| format!("<span{dir}>a</span>");
    for dir in ["left", "", " rtl", "rtl<kbd"] {
        let with = page(&format!(" dir=\"{dir}\""));
        assert_approved(&with, &with, &page(""), "direction that does not exist");
        assert_counts("<b dir=\"left\">", &with, &page(""));
        let left = compared(&with, &with, &with).1;
        assert_eq!(left.as_deref(), Some("span: attribute dir is still there"));
    }
    for dir in ["ltr", "rtl", "auto", "RTL"] {
        let with = page(&format!(" dir=\"{dir}\""));
        assert_counts(&with, &with, &page(""));
        assert_eq!(compared(&with, &with, &with).1, None);
    }
    assert_counts(
        "<span dir=\"left\">",
        &page(" dir=\"left\""),
        &page(" dir=\"auto\""),
    );
}

/// Reason 23. Most of these are of a broken tag, which has the attributes of the one inside.
#[test]
fn attributes_without_an_effect() {
    let idle = "attribute without an effect";
    for (note, theirs, ours) in [
        (
            "<p align=\"center\"<img src=\"https://example.com/a.png\">a</p>",
            "<p align=\"center\" src=\"https://example.com/a.png\">a</p>",
            "<p align=\"center\">a</p>",
        ),
        (
            "<div href=\"b\">",
            "<div href=\"b\">a</div>",
            "<div>a</div>",
        ),
        ("<img href=\"b\">", "<img href=\"b\">", "<img>"),
        (
            "<a href=\"b\" src=\"c\">",
            "<a href=\"b\" src=\"c\">a</a>",
            "<a href=\"b\">a</a>",
        ),
    ] {
        assert_approved(note, theirs, ours, idle);
        assert_counts("a", theirs, ours);
        assert!(compared(note, theirs, theirs).1.is_some(), "{note}");
    }
    for (with, without) in [
        ("<a href=\"b\">a</a>", "<a>a</a>"),
        ("<audio src=\"b\"></audio>", "<audio></audio>"),
        ("<video src=\"b\"></video>", "<video></video>"),
        ("<img src=\"b\">", "<img>"),
        ("<p title=\"b\">a</p>", "<p>a</p>"),
    ] {
        assert_counts(with, with, without);
        assert_eq!(compared(with, with, with).1, None);
    }
    let of = |src: &str| format!("<p src=\"{src}\">a</p>");
    assert_counts(&of("b"), &of("b"), &of("c"));
    let diagram = "<div class=\"mermaid\"><svg><use href=\"#a\"></use></svg></div>";
    assert_eq!(compared("a", diagram, diagram).1, None);
    // Obsidian writes this for `![[b]]`.
    let embed = "<span class=\"internal-embed is-loaded\" src=\"b\">a</span>";
    assert_counts("![[b]]", embed, &embed.replace(" src=\"b\"", ""));
    let both = "![[b]] <span src=\"b\">";
    assert_counts(both, embed, &embed.replace(" src=\"b\"", ""));
    assert_eq!(compared("![[b]]", embed, embed).1, None);
}

/// Something is left. What without_live_parts does may be approved.
fn assert_left(note: &str, obsidian: &str, candidate: &str) {
    let left = compared(note, obsidian, candidate).1;
    assert!(left.is_some(), "{note}: {candidate}");
}

const TABLE: &str = "<table><tbody><tr><td>a</td></tr></tbody></table>";

/// `2.0` is as much as `2`, but no number of columns.
#[test]
fn a_number_of_columns_that_changes() {
    let page = |style: &str| format!("<b style=\"{style}\">x</b>");
    for (theirs, ours) in [
        ("column-count:2.0", "column-count:2"),
        ("column-count:2e0", "column-count:2"),
        ("column-count:+2", "column-count:2"),
        ("column-count:2", "column-count:2.0"),
        ("columns:2.0 5em", "columns:2 5em"),
        ("columns:2 5em", "columns:2e0 5em"),
    ] {
        for more in ["", ";float:left"] {
            let with = page(&format!("{theirs}{more}"));
            assert_left(&with, &with, &page(ours));
        }
        let around = |style: &str| format!("<div style=\"{style}\">{TABLE}</div>");
        assert_left(
            &around(ours),
            &around(&format!("{theirs}; overflow-x: auto;")),
            &around(&format!("{ours}; overflow-x: auto;")),
        );
    }
}

/// Approved, but Obsidian's page does not show it, and the note is not enough to tell the place. The README of the fuzz
/// tool lists these.
#[test]
fn what_a_person_has_to_look_at() {
    let link = "<a href=\"https://example.com/a\" rel=\"noopener nofollow\" class=\"external-link\" target=\"_blank\">https://example.com/a</a>";
    let frame = "<iframe src=\"https://example.com/a\"></iframe>";
    let tag = "<table><tr><td>a</td></tr></table>";
    for (note, theirs, ours) in [
        (
            format!("<details>{frame}</details>"),
            "<details><div class=\"webview-frame node-insert-event\"></div></details>".to_string(),
            format!("<details>{link}</details>"),
        ),
        (
            format!("<iframe src=\"https://example.com/a\">{frame}<p>b</p>"),
            "<p>b</p>".to_string(),
            format!("{link}<p>b</p>"),
        ),
        (
            "<p><table><b>a</b><tr><td>a</td></tr></table></p>".to_string(),
            format!("<p><b>a</b>{TABLE}</p>"),
            format!("<p></p><b>a</b>{TABLE}<p></p>"),
        ),
        (
            format!("<p>x{tag}"),
            format!("<p>x{TABLE}</p>"),
            format!("<p>x</p>{TABLE}"),
        ),
        (
            format!("<p dir=\"rtl\">{tag}</p>"),
            format!("<p dir=\"ltr\" style=\"overflow-x: auto;\">{TABLE}</p>"),
            format!("<p dir=\"rtl\"></p>{TABLE}<p></p>"),
        ),
        (
            format!("<p style=\"color: #888\">{tag}</p>"),
            format!(
                "<p dir=\"ltr\" style=\"color: rgb(136, 136, 136); overflow-x: auto;\">{TABLE}</p>"
            ),
            format!("<p style=\"color: #888\"></p>{TABLE}<p></p>"),
        ),
    ] {
        assert_left(&note, &theirs, &ours);
    }
}

/// The quote is missing, so it goes on to the next one, behind what Obsidian makes of the next lines. Ours is always the same.
#[test]
fn a_rel_that_runs_on() {
    let note = "<a href=\"https://example.com/\" rel=\"b>c</a>\n\n<b title=\"d\">e</b>";
    let page = |rel: &str| format!("<p><a href=\"https://example.com/\"{rel}>e</a></p>");
    let theirs = page(" rel=\"b&gt;c&lt;/a&gt;\n&lt;p&gt;&lt;b title=\"");
    let ours = page(" rel=\"noopener nofollow\"");
    assert_approved(note, &theirs, &ours, "rel");
    assert_counts(note, &theirs, &page(""));
    assert_counts(note, &theirs, &page(" rel=\"b\""));
    // Not only how one of the two lines starts.
    assert_counts(
        "<a href=\"https://example.com/\" rel=\"b>c</a\">e</a>",
        &theirs,
        &ours,
    );
    assert_counts(
        "<a href=\"https://example.com/\" rel=\"b>c</a>d\">e</a>",
        &theirs,
        &ours,
    );
    assert_counts(
        "<a href=\"https://example.com/\" rel=\"c\">e</a>",
        &theirs,
        &ours,
    );
    assert_counts("<a href=\"https://example.com/\">e</a>", &theirs, &ours);
}
