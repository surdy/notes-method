//! What `failures` takes away of a page because it is approved, on pages as Obsidian 1.16.2 makes them.

use notesmith_parity::approved_page::{Notes, is_too_deep, reconcile, without_live_parts};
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
        note,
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
            "<b style=\"color: red; position: fixed\">",
            "<b style=\"color:red\">",
            style,
        ),
        ("<b style=\"float:left\">", "<b>", style),
        ("<b style=\"width: 1001px\">", "<b>", style),
        ("<b style=\"position: fixed !important\">", "<b>", style),
        ("<b style=\"color: rgb(-1 2 3)\">", "<b>", style),
        ("<b style=\"color: var(--x)\">", "<b>", style),
        ("<b style=\"font-family: 'a;b'\">", "<b>", style),
        (
            "<b style=\"font-family: 'a\\'; top: 1px'; color: red; left: 1px\">",
            "<b style=\"color: red\">",
            style,
        ),
        (
            "<b style=\"color: red; top: 1px; color:  blue; margin: 1px\">",
            "<b style=\"color:red; color: blue; margin: 1px\">",
            style,
        ),
        (
            "<b style=\"font-family: 'a  b'; top: 1px\">",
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
            "<b style=\"color: red; top: 1px\">",
        ),
        ("<b style=\"font: 12px/1.5 'Old Font', serif\">", "<b>"),
        ("<b style=\"background-color: hsla(1 2% 3% / 0.5)\">", "<b>"),
        ("<img style=\"height: 1em\">", "<img>"),
        ("<audio style=\"height: 1em\">", "<audio>"),
        ("<b style=\"color: red !important\">", "<b>"),
        ("<b style=\"color: red!IMPORTANT\">", "<b>"),
        ("<b style=\"color: lab(50% 40 59.5)\">", "<b>"),
        ("<b style=\"color: hsl(120deg 1% 2%)\">", "<b>"),
        ("<b style=\"color: #1\">", "<b>"),
        ("<b style=\"font-family: a1\">", "<b>"),
        // Nothing is missing.
        ("<b style=\"color: red\">", "<b style=\"color:red\">"),
        // The order means something, and so does how often.
        (
            "<b style=\"color: red; color: blue; position: fixed;\">",
            "<b style=\"color: blue; color: red;\">",
        ),
        (
            "<b style=\"margin: 1px; top: 1px; margin-top: 2px\">",
            "<b style=\"margin-top: 2px; margin: 1px\">",
        ),
        (
            "<b style=\"color: red; color: blue; color: red; top: 1px\">",
            "<b style=\"color: red; color: blue\">",
        ),
        (
            "<b style=\"color: red; top: 1px\">",
            "<b style=\"color: red; color: red\">",
        ),
        (
            "<b style=\"color: red; top: 1px; left: 1px\">",
            "<b style=\"color: red; color: blue\">",
        ),
        // So do spaces in a text, and a `;` there ends nothing.
        (
            "<b style=\"font-family: 'a  b'; top: 1px\">",
            "<b style=\"font-family: 'a b'\">",
        ),
        (
            "<b style=\"font-family: 'a\\'  b'; top: 1px\">",
            "<b style=\"font-family: 'a\\' b'\">",
        ),
        (
            "<b style=\"font-family: 'a\\62'; top: 1px\">",
            "<b style=\"font-family: 'a\\72'\">",
        ),
        (
            "<b style=\"font-family: 'a; top: 1px'; color: red\">",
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
        " src=\"d\"",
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
        assert_approved("<p>a <table>", &obsidian, &candidate, WHY);
        for (right, wrong) in [
            ("<td>b</td>", "<td>c</td>"),
            ("<td>b</td>", "<td dir=\"ltr\">b</td>"),
            ("<table>", "<table class=\"x\">"),
        ] {
            let wrong = candidate.replacen(right, wrong, 1);
            assert_ne!(wrong, candidate);
            assert!(
                compared("<p>a <table>", &obsidian, &wrong).1.is_some(),
                "{wrong}"
            );
        }
        // The last paragraph has to be there, to be empty and to have nothing else.
        let (rest, last) = candidate.rsplit_once("<p").unwrap();
        let (_, behind) = last.split_once("></p>").unwrap();
        for wrong in ["<p id=\"x\"></p>", "<p dir=\"rtl\"></p>", "<p>x</p>"] {
            let wrong = format!("{rest}{wrong}{behind}");
            assert!(
                compared("<p>a <table>", &obsidian, &wrong).1.is_some(),
                "{wrong}"
            );
        }
        let gone = format!("{rest}{behind}");
        assert!(
            compared("<p>a <table>", &obsidian, &gone).1.is_some(),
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
            compared("<p>a <table>", &obsidian, &candidate).1.is_some(),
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
            "a <b role=\"alert\">",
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
            "<b style=\"position: fixed; color: red\">a</b>",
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
