//! What `failures` takes away of a page because it is approved, on pages as Obsidian 1.16.2 makes them.

use notesmith_parity::approved_page::{is_too_deep, reconcile, without_live_parts};
use notesmith_parity::html::{Tree, parse};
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
    compared_with(false, note, obsidian, candidate)
}

fn compared_with(
    is_strict: bool,
    note: &str,
    obsidian: &str,
    candidate: &str,
) -> (Vec<String>, Option<String>) {
    let written = without_live_parts(obsidian);
    let left = reconcile(
        note,
        is_strict,
        &written,
        page(&written.html),
        page(candidate),
    );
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
            "<p>a <a href=\"https://example.com\" rel=\"noopener nofollow\">example.com</a> b</p>",
            "iframe",
        ),
        (
            "<iframe>",
            "<iframe src=\"https://example.com/a\"></iframe>",
            "<a href=\"https://example.com/a\">b</a>",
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
        ("file:", ""),
    ] {
        let image = format!("<p><img src=\"{src}\" alt=\"a\"></p>");
        let (approved, left) = compared(note, &image, "<p><img alt=\"a\"></p>");
        assert_eq!((approved, left.is_some()), (vec![], true), "{src}");
    }
    // More than a link, or one to another page.
    let frame = "<iframe src=\"https://example.com/a\"></iframe>";
    for wrong in [
        "<a href=\"https://example.com/b\">b</a>",
        "<a href=\"https://example.com/a\"></a>",
        "<a href=\"https://example.com/a\"><b>b</b></a>",
        "<a href=\"https://example.com/a\">b<b>b</b></a>",
        "<a href=\"https://example.com/a\" class=\"tag\">b</a>",
        "<a href=\"https://example.com/a\" id=\"b\">b</a>",
    ] {
        assert_eq!(compared("", frame, wrong).0, [""; 0]);
    }
    let compare = |src: &str, href: &str| {
        let (frame, link) = (
            format!("<iframe src=\"{src}\"></iframe>"),
            format!("<a href=\"{href}\">b</a>"),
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
            "<b style=\"color: red; position: fixed\">",
            "<b style=\"color:red\">",
            style,
        ),
        ("<b style=\"float:left\">", "<b>", style),
        ("<b style=\"width: 1001px\">", "<b>", style),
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
            "<b style=\"color: red; top: 1px\">",
        ),
        ("<b style=\"font: 12px/1.5 'Old Font', serif\">", "<b>"),
        ("<b style=\"background-color: hsla(1 2% 3% / 0.5)\">", "<b>"),
        ("<img style=\"height: 1em\">", "<img>"),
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
    assert_eq!(compared("`internal-link`", link, "<b class=\"x\">").1, None);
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
fn an_address_in_capitals_on_a_further_line() {
    let why = "address in capitals on a further line";
    let internal = r#"<a class="internal-link" href="b" data-href="b">b</a>"#;
    let external = r#"<a class="external-link" href="http://a.">http://a.</a>"#;
    let math = r#"<span class="math math-inline is-loaded">x</span>"#;
    let item = |inside: &str| format!("<ul>\n<li>{inside}</li>\n</ul>");
    let right = [
        (
            "a\nHTTP://a.bc*x*",
            "<p>a\nHTTP://a.bc<em>x</em></p>".to_string(),
            "<p>a\nHTTP://a.bc*x*</p>".to_string(),
        ),
        (
            "a\r\nHttp://a.bc**x** *b*",
            "<p>a\nHttp://a.bc<strong>x</strong> <em>b</em></p>".into(),
            "<p>a\nHttp://a.bc**x** <em>b</em></p>".into(),
        ),
        (
            "a\nb\rHTTPS://a.bc==x==c d",
            "<p>a\nb\nHTTPS://a.bc<mark>x</mark>c d</p>".into(),
            "<p>a\nb\nHTTPS://a.bc==x==c d</p>".into(),
        ),
        (
            "a\nHTTP://a.bc[[b]]\nc",
            format!("<p>a\nHTTP://a.bc{internal}\nc</p>"),
            "<p>a\nHTTP://a.bc[[b]]\nc</p>".into(),
        ),
        (
            "a\nHTTP://a.bc$x$<br>b",
            format!("<p>a\nHTTP://a.bc{math}<br>b</p>"),
            "<p>a\nHTTP://a.bc$x$<br>b</p>".into(),
        ),
        (
            "<em>a\nHTTP://a.bc*x*</em>",
            "<p><em>a\nHTTP://a.bc<em>x</em></em></p>".into(),
            "<p><em>a\nHTTP://a.bc*x*</em></p>".into(),
        ),
        (
            "_\nHTTP://a./http://a.) b_",
            format!("<p><em>\nHTTP://a./{external}) b</em></p>"),
            "<p><em>\nHTTP://a./http://a.) b</em></p>".into(),
        ),
        (
            "a\nHTTP://a.bc*x*\nHTTP://a.bc*x*",
            "<p>a\nHTTP://a.bc<em>x</em>\nHTTP://a.bc<em>x</em></p>".into(),
            "<p>a\nHTTP://a.bc*x*\nHTTP://a.bc*x*</p>".into(),
        ),
        (
            "> - a\n>   HTTP://a.bc`x`",
            item("a\nHTTP://a.bc<code>x</code>"),
            item("a\nHTTP://a.bc`x`"),
        ),
        (
            "> a\n> HTTP://a.bc~~x~~",
            "<blockquote><p>a\nHTTP://a.bc<del>x</del></p></blockquote>".into(),
            "<blockquote><p>a\nHTTP://a.bc~~x~~</p></blockquote>".into(),
        ),
    ];
    for (note, obsidian, candidate) in &right {
        let found = compared_with(true, note, obsidian, candidate);
        assert_eq!(found, (vec![why.to_string()], None), "{note}");
        // Only with the setting.
        let found = compared_with(false, note, obsidian, candidate);
        assert_eq!((found.0, found.1.is_some()), (vec![], true), "{note}");
        // All else counts, also in the part itself.
        for (one, other) in [
            ("a\n", "z\n"),
            ("a\n", "a "),
            ("a\n", "a<br>\n"),
            ("://a", "://b"),
            ("x", "z"),
            ("x", "x "),
            ("*x*", "x"),
            // A sign at the end is lost, or one too many is there.
            ("x*<", "x<"),
            ("x**<", "x*<"),
            ("x**<", "x<"),
            ("x~~<", "x~<"),
            ("x`<", "x<"),
            ("x*<", "x**<"),
            (")<", ")_<"),
            ("**x**", "*x*"),
            ("[[b]]", "[[b]"),
            (")", ""),
            (" d", " e"),
            (" d", ""),
            ("\nc", " c"),
            ("<br>b", "<br>c"),
            ("<br>b", "b"),
            ("<em>b</em>", "b"),
            ("</p>", "z</p>"),
            ("<p>", "<h1>"),
        ] {
            let wrong = candidate.replacen(one, other, 1);
            if wrong != *candidate {
                let (_, left) = compared_with(true, note, obsidian, &wrong);
                assert!(left.is_some(), "{note}: {wrong}");
            }
        }
    }
    // Every single character of the text counts.
    for (note, obsidian, candidate) in &right {
        let mut is_tag = false;
        for (at, char) in candidate.char_indices() {
            is_tag |= char == '<';
            if !is_tag && !char.is_whitespace() {
                let (before, behind) = (&candidate[..at], &candidate[at + char.len_utf8()..]);
                for wrong in [
                    format!("{before}{behind}"),
                    format!("{before}{char}{char}{behind}"),
                ] {
                    let (_, left) = compared_with(true, note, obsidian, &wrong);
                    assert!(left.is_some(), "{note}: {wrong}");
                }
            }
            is_tag &= char != '>';
        }
    }
    // With a sign left over at the end, also the one of the element around it, a lost one could not be told from it.
    for (note, obsidian, candidate) in [
        (
            "_\nHTTP://a./http://a.)_",
            format!("<p><em>\nHTTP://a./{external})</em></p>"),
            "<p><em>\nHTTP://a./http://a.)</em></p>",
        ),
        (
            "**a\nHTTP://a.bc*x***",
            "<p><strong>a\nHTTP://a.bc<em>x</em></strong></p>".into(),
            "<p><strong>a\nHTTP://a.bc*x*</strong></p>",
        ),
        (
            "<em>a\nHTTP://a.bc*x*</em>",
            "<p><em>a\nHTTP://a.bc<em>x</em></em></p>".into(),
            "<p><em>a\nHTTP://a.bc*x</em></p>",
        ),
    ] {
        let (approved, left) = compared_with(true, note, &obsidian, candidate);
        assert_eq!((approved, left.is_some()), (vec![], true), "{note}");
    }
    let (_, obsidian, candidate) = &right[0];
    for note in [
        // On another line, or after a break.
        "HTTP://a.bc*x*",
        "a\n\nHTTP://a.bc*x*",
        "a  \nHTTP://a.bc*x*",
        "a\\\nHTTP://a.bc*x*",
        "a<br>\nHTTP://a.bc*x*",
        "a\n HTTP://a.bc*x*",
        "- a\n\n a\n  HTTP://a.bc*x*",
        "a\nb HTTP://a.bc*x*",
        "a\nHTTP://a.bc*x*y",
        // It could be the other one.
        "a\nHTTP://a.bc*x*\n\n<!--\nHTTP://a.bc_x_ -->",
        "a\nHTTP://a.bc*x* HTTP://a.bc",
        "a\nhttp://a.bc*x*",
        "a\n",
    ] {
        let (approved, left) = compared_with(true, note, obsidian, candidate);
        assert_eq!((approved, left.is_some()), (vec![], true), "{note}");
    }
    for (note, obsidian, candidate) in [
        (
            "a\nhttp://a.bc*x*",
            "<p>a\nhttp://a.bc<em>x</em></p>",
            "<p>a\nhttp://a.bc*x*</p>",
        ),
        (
            "a\nFTP://a.bc*x*",
            "<p>a\nFTP://a.bc<em>x</em></p>",
            "<p>a\nFTP://a.bc*x*</p>",
        ),
        (
            "a\nHTTP://a.bc*x*",
            "<p>a<br>\nHTTP://a.bc<em>x</em></p>",
            "<p>a<br>\nHTTP://a.bc*x*</p>",
        ),
        (
            "a\nHTTP://a.bc*x*",
            "<p>a\nHTTP://a.bc<em>y</em></p>",
            "<p>a\nHTTP://a.bc*x*</p>",
        ),
        (
            "a\nHTTP://a.bc*x*",
            "<p>a\nHTTP://a.bc<b>x</b></p>",
            "<p>a\nHTTP://a.bc*x*</p>",
        ),
        (
            "a\nHTTP://a.bc*x*",
            "<p>a\nHTTP://a.bcx</p>",
            "<p>a\nHTTP://a.bc*x*</p>",
        ),
        (
            "a\nHTTP://a.bc[x y](z)",
            "<p>a\nHTTP://a.bc<a href=\"z\">x y</a></p>",
            "<p>a\nHTTP://a.bc[x y](z)</p>",
        ),
    ] {
        let (approved, left) = compared_with(true, note, obsidian, candidate);
        assert_eq!((approved, left.is_some()), (vec![], true), "{obsidian}");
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
