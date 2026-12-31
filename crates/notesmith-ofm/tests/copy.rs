//! The page of a note for other programs, by `html::write_copy`. Obsidian has none, so these are our own texts.

use notesmith_ofm::html::{MOST_PICTURE, MOST_PICTURES, Options, write_copy, write_parts};
use notesmith_ofm::{Files, NoFiles, Refusal, Resolver, parse};
use std::borrow::Cow;

/// It has an address for each file, as the daemon has.
struct Vault(Files, Vec<(&'static str, &'static str)>);

impl Vault {
    fn new(files: &[(&'static str, &'static str)]) -> Self {
        Self(
            Files::new(files.iter().map(|(path, _)| *path)),
            files.to_vec(),
        )
    }
}

impl Resolver for Vault {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.0.file(note, link)
    }

    fn text(&self, file: &str, _: usize) -> Option<Cow<'_, str>> {
        let text = self.1.iter().find(|(path, _)| *path == file);
        text.map(|(_, text)| Cow::Borrowed(*text))
    }

    fn address(&self, file: &str) -> Option<String> {
        Some(format!("/api/v/work/file/{file}?k=TOKEN"))
    }
}

const FILES: [(&str, &str); 9] = [
    (
        "b.md",
        "*In* b, with [w](https://b.example) and [[c]].\n\n> [!tip]- T\n> x",
    ),
    ("h.md", "<b class=\"k\" id=\"i\" data-x=\"1\">H</b> ![[b]]"),
    ("list.md", "<li>x</li>"),
    ("secret/pictures/a.png", ""),
    ("a.pdf", ""),
    ("c.canvas", ""),
    ("x.zip", ""),
    ("m.mp3", ""),
    ("v.mp4", ""),
];

const START: &str = concat!(
    "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body><article style=\"",
    "color:#1f2937;background:#ffffff;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;",
    "font-size:16px;line-height:1.6\">"
);

fn whole(source: &str, resolver: &dyn Resolver) -> String {
    let note = parse(source).unwrap();
    write_copy(
        &note,
        "folder/a.md",
        &Options::default(),
        resolver,
        &|_, _| None,
    )
    .unwrap()
}

/// What is in the document. Whatever the note is, this holds.
fn copy(source: &str) -> String {
    let html = whole(source, &Vault::new(&FILES));
    let body = html.strip_prefix(START).expect(&html);
    let body = body
        .strip_suffix("</article></body>\n</html>")
        .expect(&html);
    for piece in body.split('<').skip(1) {
        let (tag, _) = piece.split_once('>').expect(body);
        for never in [" class=", " data-", " src=\"/", "TOKEN", "file:", " on"] {
            assert!(!tag.contains(never), "{never} in {body}");
        }
    }
    body.to_string()
}

#[track_caller]
fn check(source: &str, expected: &str) {
    assert_eq!(copy(source), expected, "{source}");
}

/// In a paragraph of its own.
#[track_caller]
fn check_text(source: &str, expected: &str) {
    check(source, &format!("<p dir=\"auto\">{expected}</p>"));
}

const LINK: &str = "style=\"color:#2563eb\"";
const CODE: &str = "font-family:Consolas,Menlo,monospace";

fn name(name: &str) -> String {
    format!("<span style=\"color:#57606a\">{name}</span>")
}

#[test]
fn text() {
    check(
        "---\ntags: [secret]\n---\n# A *b*\n\nc ~~d~~ **e** %%no%%\nf",
        "\n<h1 dir=\"auto\">A <em>b</em></h1>\n<p dir=\"auto\">c <del>d</del> <strong>e</strong> <br>\nf</p>",
    );
    check_text(
        "==a== ==🔴b==",
        "<mark style=\"background:#fff3a3\">a</mark> <mark style=\"background:#ffc9c9\">b</mark>",
    );
    check_text("#tag/x", &format!("<span {LINK}>#tag/x</span>"));
    check(
        "> a\n\n***",
        "<blockquote dir=\"auto\" style=\"margin:1em 0;padding:0.25em 1em;border-left:4px solid #cbd5e1;color:#475569\">\n\
         <p>a</p>\n</blockquote>\n<hr style=\"border:0;border-top:1px solid #d0d7de\">",
    );
}

#[test]
fn links() {
    let to = |address: &str, text: &str| format!("<a href=\"{address}\" {LINK}>{text}</a>");
    check_text(
        "[a](https://a.example/?b=1&c=2)",
        &to("https://a.example/?b=1&amp;c=2", "a"),
    );
    check_text("a@b.example", &to("mailto:a@b.example", "a@b.example"));
    // Only their text: other notes, places, other programs, and what is on the computer itself.
    check_text("[[b]] [[b#H|c d]] [[#H]] [e](b.md) [f](#H)", "b c d H e f");
    for address in [
        "obsidian://open?vault=v",
        "notesmith://x",
        "file:///home/x",
        "ftp://a.example",
        "//a.example/x",
        "/api/v/work/file/a.png?k=x",
        "http://localhost:27183/x",
        "http://LOCALHOST./x",
        "http://a.localhost/",
        "http://127.0.0.1:27183/api/v/work/file/a.png?k=x",
        "http://u:p@127.0.0.1/",
        "http:///127.0.0.1/",
        "http://127.1/",
        "http://0177.0.0.1/",
        "http://0x7f000001/",
        "http://2130706433/",
        "http://0.0.0.0/",
        "http://[::1]:80/",
        "http://[::ffff:127.0.0.1]/",
        "https://",
        "mailto:",
    ] {
        check_text(&format!("[a](<{address}>)"), "a");
    }
    for address in [
        "https://127.example/",
        "http://localhost.example/",
        "http://10.0.0.1/",
        "HTTPS://a.example/",
        "tel:+1",
    ] {
        check_text(&format!("[a](<{address}>)"), &to(address, "a"));
    }
}

#[test]
fn lists_and_tasks() {
    check(
        "- [ ] a\n- [x] b\n- [/] c\n- d",
        "<ul>\n<li dir=\"auto\" style=\"list-style-type:none\">\u{2610} a</li>\n\
         <li dir=\"auto\" style=\"list-style-type:none\">\u{2611} b</li>\n\
         <li dir=\"auto\" style=\"list-style-type:none\">\u{2611} c</li>\n<li dir=\"auto\">d</li>\n</ul>",
    );
    check("3. a", "<ol start=\"3\">\n<li dir=\"auto\">a</li>\n</ol>");
}

#[test]
fn callouts_are_open_and_have_their_colour() {
    let box_of = |line: &str, back: &str, title: &str, rest: &str| {
        format!(
            "<div dir=\"auto\" style=\"margin:1em 0;padding:0.75em 1em;border-left:4px solid {line};background:{back}\">\
             <div style=\"font-weight:600;color:{line}\">{title}</div>{rest}</div>"
        )
    };
    check(
        "> [!warning]- A *b*\n> c",
        &box_of(
            "#b45309",
            "#fffbeb",
            "A <em>b</em>",
            "\n<p dir=\"auto\">c</p>\n",
        ),
    );
    check(
        "> [!own kind]",
        &box_of("#1d4ed8", "#eff6ff", "Own kind", "").replacen(" dir=\"auto\"", "", 1),
    );
}

#[test]
fn code_formulas_and_diagrams() {
    let pre = format!(
        "<pre style=\"padding:1em;border:1px solid #d0d7de;background:#f6f8fa;{CODE};font-size:0.9em;white-space:pre-wrap\"><code>"
    );
    check(
        "```js\na < b\n```",
        &format!("{pre}a &lt; b\n</code></pre>"),
    );
    check(
        "```mermaid\na --> b\n```",
        &format!("{pre}a --&gt; b\n</code></pre>"),
    );
    check_text(
        "`a` $b$",
        &format!(
            "<code style=\"padding:0.1em 0.3em;background:#f3f4f6;{CODE};font-size:0.9em\">a</code> \
             <code style=\"{CODE}\">b</code>"
        ),
    );
    check(
        "$$\nx\ny\n$$",
        &format!(
            "<div style=\"margin:1em 0;text-align:center\"><code style=\"{CODE};white-space:pre-wrap\">x\ny</code></div>"
        ),
    );
}

#[test]
fn tables() {
    let cell = "padding:0.4em 0.75em;border:1px solid #d0d7de";
    let html = copy("| a | b |\n|:-:|---|\n| c | d |");
    assert!(
        html.starts_with("<table style=\"border-collapse:collapse\">"),
        "{html}"
    );
    let head = format!("style=\"{cell};background:#f6f8fa\">a</th>");
    assert!(
        html.contains(&head) && html.contains(" align=\"center\""),
        "{html}"
    );
    let head = format!("style=\"{cell};background:#f6f8fa;text-align:left\">b</th>");
    assert!(html.contains(&head), "{html}");
    assert!(html.contains(&format!("style=\"{cell}\">d</td>")), "{html}");
}

#[test]
fn footnotes_lead_to_their_places() {
    let html = copy("a[^1] ^[b]\n\n[^1]: c");
    let ids: Vec<_> = html
        .split(" id=\"")
        .skip(1)
        .map(|it| it.split('"').next().unwrap())
        .collect();
    let links: Vec<_> = html
        .split(" href=\"#")
        .skip(1)
        .map(|it| it.split('"').next().unwrap())
        .collect();
    assert_eq!(ids.len(), 4, "{html}");
    assert_eq!(links.len(), 4, "{html}");
    assert!(links.iter().all(|it| ids.contains(it)), "{html}");
}

#[test]
fn files_are_their_names() {
    for (source, shown) in [
        ("![[a.png]]", "a.png"),
        ("![[secret/pictures/a.png]]", "a.png"),
        ("![[secret/pictures/a.png|A cat|100]]", "A cat"),
        ("![A cat](../secret/pictures/a.png)", "A cat"),
        ("![](../secret/pictures/a.png)", "a.png"),
        ("![[a.pdf#page=2]]", "a.pdf"),
        ("![[c.canvas]]", "c.canvas"),
        ("![[x.zip]]", "x.zip"),
        ("![[m.mp3]]", "m.mp3"),
        ("![[v.mp4]]", "v.mp4"),
        ("![[far/gone]]", "gone"),
        ("![[gone.png]]", "gone.png"),
    ] {
        check_text(source, &name(shown));
    }
    for source in [
        "<img src=\"../secret/pictures/a.png\">",
        "<video src=\"/v.mp4\"></video>",
    ] {
        let html = copy(source);
        assert!(
            html.contains(&name("a.png")) || html.contains(&name("v.mp4")),
            "{html}"
        );
    }
}

#[test]
fn pictures_of_the_web_stay() {
    let start = "<img src=\"https://a.example/r.png\"";
    let html = copy("![A cat|100](https://a.example/r.png)");
    assert!(html.contains(start), "{html}");
    for part in [
        " alt=\"A cat\"",
        " width=\"100\"",
        " style=\"max-width:100%\"",
    ] {
        assert!(html.contains(part), "{part} in {html}");
    }
    assert!(
        copy("<img src=\"data:image/png;base64,AAAA\">")
            .contains("src=\"data:image/png;base64,AAAA\"")
    );
    for address in [
        "http://127.0.0.1:27183/a.png",
        "data:text/html,x",
        "file:///home/x.png",
        "//a.example/x",
    ] {
        let html = copy(&format!("a <img src=\"{address}\" alt=\"A cat\"> b"));
        assert!(!html.contains("<img") && html.contains("A cat"), "{html}");
    }
}

const TIP: &str = "<div dir=\"auto\" style=\"margin:1em 0;padding:0.75em 1em;border-left:4px solid #0f766e;background:#f0fdfa\">\
                   <div style=\"font-weight:600;color:#0f766e\">T</div>\n<p dir=\"auto\">x</p>\n</div>";

fn embedded(name: &str, content: &str) -> String {
    format!(
        "<section style=\"margin:1em 0;padding:0 0 0 1em;border-left:3px solid #d0d7de\">\
         <div style=\"font-weight:600\">{name}</div>{content}</section>"
    )
}

#[test]
fn embedded_notes_are_in_the_copy() {
    let b = embedded(
        "b",
        &format!(
            "<p dir=\"auto\"><em>In</em> b, with <a href=\"https://b.example\" {LINK}>w</a> and c.</p>\n{TIP}"
        ),
    );
    // A paragraph would end before it.
    check(
        "a ![[b]] c",
        &format!("<div dir=\"auto\" style=\"margin:1em 0\">a {b} c</div>"),
    );
    let h = embedded(
        "h",
        &format!("<div dir=\"auto\" style=\"margin:1em 0\"><b>H</b> {b}</div>"),
    );
    check(
        "![[h]]\n\nd",
        &format!("<div dir=\"auto\" style=\"margin:1em 0\">{h}</div>\n<p dir=\"auto\">d</p>"),
    );
    // No link is in a link.
    let html = copy("[x ![[b]]](https://a.example)");
    assert_eq!(html.matches("<a ").count(), 1, "{html}");
    assert!(html.contains(", with w and c."), "{html}");
    // An item without a list has to stay in its note, and the text behind that in the item around it.
    let list = embedded("list", "<li dir=\"auto\">x</li>");
    check(
        "- a ![[list]] b",
        &format!("<ul>\n<li dir=\"auto\">a {list} b</li>\n</ul>"),
    );
}

#[test]
fn html_of_a_note() {
    check(
        "<div class=\"k\" id=\"q\" title=\"t\" style=\"color:red\" data-x=\"1\" onclick=\"x()\">a <kbd>K</kbd></div>",
        "<div dir=\"auto\" title=\"t\" style=\"color:red\">a <kbd>K</kbd></div>"
            .replace(" dir=\"auto\"", "")
            .as_str(),
    );
    let html = copy("<details><summary>S</summary>in</details>");
    assert!(
        html.contains("<div><div style=\"font-weight:600\">S</div>in</div>"),
        "{html}"
    );
    for source in [
        "<p hidden>SECRET</p>",
        "a <span hidden>SECRET <b>SECRET</b></span> b",
        "<div popover>SECRET</div>",
        "<input value=\"SECRET\">",
        "<style>SECRET</style>",
        "<svg><text>SECRET</text></svg>",
        "<video src=\"/SECRET\">SECRET</video>",
        "a <!-- SECRET --> b",
    ] {
        assert!(!copy(source).contains("SECRET"), "{}", copy(source));
    }
    let html = copy(
        "a <button>b</button> <select><option>c<option>d</select> <marquee>e</marquee> <textarea>f</textarea>",
    );
    for tag in ["<button", "<select", "<option", "<marquee", "<textarea"] {
        assert!(!html.contains(tag), "{html}");
    }
    assert!(
        html.contains('b') && html.contains("c d") && html.contains('e') && html.contains('f'),
        "{html}"
    );
    let html = copy("<video src=\"https://a.example/v.mp4\" controls>no</video>");
    assert!(
        html.contains(&format!(
            "<a href=\"https://a.example/v.mp4\" {LINK}>https://a.example/v.mp4</a>"
        )),
        "{html}"
    );
    // These classes mean something only where the page has them itself.
    assert!(copy("<div class=\"callout-icon\">a</div>").contains('a'));
}

/// The page and the copy have a bound each.
#[test]
fn a_copy_that_is_too_long_is_refused() {
    let note = parse("`a` `b` `c`").unwrap();
    let options = |most_html| Options {
        most_html,
        ..Options::default()
    };
    let page = write_parts(&note, "a.md", &options(usize::MAX), 0, &NoFiles).unwrap();
    let copy = write_copy(&note, "a.md", &options(usize::MAX), &NoFiles, &|_, _| None).unwrap();
    assert!(page.parts[0].html.len() < copy.len());
    let length_of =
        |most| write_copy(&note, "a.md", &options(most), &NoFiles, &|_, _| None).map(|it| it.len());
    assert_eq!(length_of(copy.len()), Ok(copy.len()));
    assert_eq!(length_of(copy.len() - 1), Err(Refusal::TooMuchHtml));
    assert_eq!(length_of(0), Err(Refusal::TooMuchHtml));
}

/// The copy of a note that has pictures of so many bytes, and which were asked for.
fn with_pictures(source: &str, start: &'static [u8], length: usize) -> (String, Vec<String>) {
    let asked = std::cell::RefCell::new(Vec::new());
    let pictures = |file: &str, most: usize| {
        asked.borrow_mut().push(file.to_string());
        let mut bytes = start.to_vec();
        bytes.resize(length.max(start.len()), b' ');
        (bytes.len() <= most).then_some(bytes)
    };
    let note = parse(source).unwrap();
    let options = Options {
        most_html: 10_000,
        ..Options::default()
    };
    let vault = Vault::new(&FILES);
    let html = write_copy(&note, "folder/a.md", &options, &vault, &pictures).unwrap();
    (html, asked.take())
}

#[test]
fn pictures_of_the_vault_are_in_the_copy() {
    let source = "![[secret/pictures/a.png|A cat|100x50]] ![[secret/pictures/a.png]] ![x](../secret/pictures/a.png)\n\n\
                  <img src=\"../secret/pictures/a.png\" class=\"k\">";
    let (html, asked) = with_pictures(source, b"GIF89a", 0);
    let start = "<img src=\"data:image/gif;base64,R0lGODlh\"";
    let end = "style=\"max-width:100%\">";
    let first = format!("{start} alt=\"A cat\" width=\"100\" height=\"50\" {end}");
    let others = format!("{start} alt=\"a.png\" {end} {start} alt=\"x\" {end}</p>");
    assert!(html.contains(&format!("{first} {others}")), "{html}");
    assert!(html.contains(&format!("{start} {end}")), "{html}");
    assert_eq!(asked, ["secret/pictures/a.png"; 4]);
    assert!(!html.contains("secret"), "{html}");
}

#[test]
fn what_is_no_picture_is_there_by_its_name_and_read_once() {
    for start in [
        b"<html>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script/></svg>",
    ] {
        let (html, asked) = with_pictures("![[a.png]] ![[a.png|A cat]] ![[m.mp3]]", start, 0);
        let names = [name("a.png"), name("A cat"), name("m.mp3")].join(" ");
        assert!(html.contains(&names) && !html.contains("<img"), "{html}");
        assert_eq!(asked, ["secret/pictures/a.png"]);
    }
}

#[test]
fn pictures_have_bounds() {
    let count = |note: &str, length| {
        with_pictures(note, b"GIF89a", length)
            .0
            .matches("<img")
            .count()
    };
    assert_eq!(count("![[a.png]]", MOST_PICTURE), 1);
    assert_eq!(count("![[a.png]]", MOST_PICTURE + 1), 0);
    // The same one counts each time.
    let most = MOST_PICTURES / MOST_PICTURE;
    assert_eq!(count(&"![[a.png]] ".repeat(most + 2), MOST_PICTURE), most);
}
