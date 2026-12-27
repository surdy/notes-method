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
    let written = without_live_parts(obsidian);
    let left = reconcile(note, &written, page(&written.html), page(candidate));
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
            "<p>b a c</p>",
            "image with a file: address",
        ),
        (
            "![](FILE:///b.png)",
            "<p><img src=\"app://1a/b.png\"></p>",
            "<p></p>",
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
        if wrong != candidate && why != "image with a file: address" && why != "iframe" {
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
    // An image of the vault, or one that the note does not say is a file.
    for (note, src) in [
        ("file:", "app://1a/vault/b.png"),
        ("a", "app://1a/b.png"),
        ("file:", "https://example.com/b.png"),
    ] {
        let image = format!("<p><img src=\"{src}\" alt=\"a\"></p>");
        assert_eq!(compared(note, &image, "<p>a</p>").0, [""; 0]);
    }
    // A link to another page.
    let frame = "<iframe src=\"https://example.com/a\"></iframe>";
    assert_eq!(
        compared("", frame, "<a href=\"https://example.com/b\">b</a>").0,
        [""; 0]
    );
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
    let note = "> ```base\n> views: []\n> ```";
    let right = quote(&code("views: []\n"));
    assert_approved(note, &quote(base), &right, why);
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
        assert!(
            compared(note, &quote(base), &quote(&wrong)).1.is_some(),
            "{wrong}"
        );
    }
    for (note, text) in [
        ("```base\n```", ""),
        ("~~~~ BASE x\na\n~~~\n\n  b\n~~~~~", "a\n~~~\n\n  b\n"),
        ("```base\na", "a\n"),
        ("- ```base\n  a\n\n    b\n  ```", "a\n\n  b\n"),
        ("````\n```base\nx\n```\n````\n```base\na\n```", "a\n"),
    ] {
        assert_approved(note, base, &code(text), why);
        assert!(compared(note, base, &code("x\n")).1.is_some(), "{note}");
    }
    // It is not certain what the text is.
    for note in [
        "> ```base\na\n> ```",
        "- ```base\n a\n  ```",
        "-\t```base\n\ta\n\t```",
        "",
    ] {
        assert!(compared(note, base, &code("a\n")).1.is_some(), "{note}");
    }
    let note = "```base\na\n```\n```base\nb\n```";
    let both = |a: &str, b: &str| format!("{a}\n{b}");
    let obsidian = both(base, base);
    assert_eq!(
        compared(note, &obsidian, &both(&code("a\n"), &code("b\n"))).1,
        None
    );
    assert!(
        compared(note, &obsidian, &both(&code("b\n"), &code("a\n")))
            .1
            .is_some()
    );
}

#[test]
fn html_that_nobody_can_predict_takes_its_block_with_it() {
    let link = "<a href=\"x\">";
    let blocks = |count| "\n<p>c d</p>".repeat(count);
    let open = |count| format!("<p>a {link}b</a></p>{link}{}</a>", blocks(count));
    let table = "<table><tbody><tr><td>t</td></tr></tbody></table>";
    for (note, obsidian, candidate, why) in [
        (
            "a <form>b</form> c",
            "<p>a </p><form>b</form> c<p></p>".to_string(),
            "<p>a b c</p>".to_string(),
            "form in a paragraph",
        ),
        (
            "> <dialog>*b*</dialog>",
            "<blockquote>\n<p></p><dialog><em>b</em></dialog><p></p>\n<h2>x</h2></blockquote>"
                .to_string(),
            "<blockquote>\n<p><em>b</em></p>\n<h2>x</h2></blockquote>".to_string(),
            "dialog in a paragraph",
        ),
        (
            "<a href=x>a<table><a href=y>b</a></table></a>",
            format!("<p>{link}a <a href=\"y\">b</a>{table}</a></p>"),
            format!("<p>{link}a b{table}</a></p>"),
            "link in a link",
        ),
        (
            "<a href=x>a<marquee>b <a href=y>c</a></a>",
            format!("<p>{link}a<marquee>b <a href=\"y\">c</a></marquee></a></p>"),
            format!("<p>{link}a<marquee>b c</marquee></a></p>"),
            "link in a link",
        ),
        (
            "a <a href=x>b",
            open(9),
            open(9).replace(link, "").replace("</a>", ""),
            "link that is not closed around many blocks",
        ),
    ] {
        assert_approved(
            note,
            &obsidian,
            &candidate,
            &format!("{why}, so without the block"),
        );
        // Nothing but these tags may be different.
        for (one, other) in [
            ("a ", "a"),
            ("c d", "cd"),
            ("b", "e"),
            ("<p>c d</p></a>", "<h2>c d</h2></a>"),
            ("\n<p>c d</p>", ""),
            ("<h2>x</h2>", "<h1>x</h1>"),
            ("<td>t", "<td title=\"t\">t"),
            ("<marquee>", "<marquee title=\"t\">"),
            ("</p>", "<a href=\"z\">z</a></p>"),
            ("\"x\"", "\"z\""),
        ] {
            let wrong = candidate.replacen(one, other, 1);
            if wrong != candidate {
                assert!(
                    compared(note, &obsidian, &wrong).1.is_some(),
                    "{note}: {wrong}"
                );
            }
        }
    }
    for (note, obsidian, candidate) in [
        ("", open(8), open(8).replace(link, "<a>")),
        (
            "a <form>",
            "<form>b</form>\n<p>a</p>".into(),
            "<b>b</b>\n<p>a</p>".into(),
        ),
        // Both links stay.
        (
            "<marquee></marquee>",
            format!("{link}<marquee><a href=\"y\">c</a></marquee></a>"),
            format!("{link}<marquee>c</marquee></a>"),
        ),
        (
            "",
            format!("{link}<table><tr><td><a href=\"y\">c</a></td></tr></table></a>"),
            format!("{link}<table><tr><td>c</td></tr></table></a>"),
        ),
        // Two paragraphs became one.
        (
            "> a <form>b</form>\n> \n> c",
            "<blockquote><p>a </p><form>b</form><p></p>\n<p>c</p></blockquote>".into(),
            "<blockquote><p>a b\nc</p></blockquote>".into(),
        ),
    ] {
        let (approved, left) = compared(note, &obsidian, &candidate);
        assert!(left.is_some(), "{note}");
        assert!(
            !approved
                .iter()
                .any(|why| why.ends_with("without the block")),
            "{approved:?}"
        );
    }
}

/// Obsidian's page does not say enough to tell them from mistakes.
#[test]
fn other_broken_html_counts() {
    let embed = |inside: &str| {
        let content = "<div class=\"markdown-embed-content\">";
        format!("<span class=\"internal-embed markdown-embed\">{content}{inside}</div></span>")
    };
    for (note, obsidian, candidate) in [
        (
            "a <b>c ![[d]] e\n\nf",
            format!("<p>a <b>c {} e</b></p><b>\n<p>f</p></b>", embed("<p>d</p>")),
            format!(
                "<p>a <b>c {} e</b></p><b>\n<h2>f</h2></b>",
                embed("<p>d</p>")
            ),
        ),
        (
            "![[d]]",
            format!("<p>{}</p>", embed("<center>a b</center>")),
            format!("<p>{}</p>", embed("<center>ab</center>")),
        ),
        (
            "![[d]]",
            format!("<p>{}</p>", embed("<center>d</center>")),
            format!("<p>{}</p>", embed("d")),
        ),
        (
            "<div title=\"a\n\nb\">c</div>",
            "<div title=\"a\n&lt;p&gt;b\">c</div><p></p>".into(),
            "&lt;div title=\"a\n<p>b\"&gt;&lt;/div&gt;</p>".into(),
        ),
        (
            "<div title=\"a\n\nb\">c</div>",
            "<div title=\"a\n&lt;p&gt;b\">c</div><p></p>".into(),
            "&lt;div title=\"a\n<p>b\"&gt;c</p>".into(),
        ),
    ] {
        let (approved, left) = compared(note, &obsidian, &candidate);
        assert_eq!((approved, left.is_some()), (vec![], true), "{note}");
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
