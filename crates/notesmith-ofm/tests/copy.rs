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
        "http://%31%32%37.0.0.1/",
        "http://localho\u{17f}t/",
        "http://a.example\\@127.0.0.1/",
        "http://ip6-localhost/",
        "http://[fe80::5efe:127.0.0.1]/",
        "https://",
        "mailto:",
    ] {
        check_text(&format!("[a](<{address}>)"), "a");
    }
    for address in [
        "https://127.example/",
        "http://localhost.example/",
        "http://93.184.216.34/",
        "HTTPS://a.example/",
        "tel:+1",
        // In the network of whoever reads it. Nothing goes there until somebody clicks on it.
        "http://computer/",
        "http://computer.local/",
        "http://192.168.1.5:27183/",
        "https://10.0.0.1/",
        "http://172.20.0.1/",
        "http://169.254.1.1/",
    ] {
        check_text(&format!("[a](<{address}>)"), &to(address, "a"));
    }
    for address in ["http://[fd12::1]/", "http://[fe80::1]:80/"] {
        check_text(&format!("<a href=\"{address}\">a</a>"), &to(address, "a"));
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
    for address in [
        "http://127.0.0.1:27183/a.png",
        "data:text/html,x",
        "file:///home/x.png",
        "//a.example/x",
        "http://%31%32%37.0.0.1:27183/private-action",
        "http://localho\u{17f}t/a.png",
        "http:/\t/127.0.0.1/a.png",
        "\nhttp://127.0.0.1/a.png",
        // It would load by itself, also from the network of whoever reads it.
        "http://computer/a.png",
        "http://nas.local/a.png",
        "http://192.168.1.5/a.png",
        "http://[fe80::1]/a.png",
    ] {
        let html = copy(&format!("a <img src=\"{address}\" alt=\"A cat\"> b"));
        assert!(!html.contains("<img") && html.contains("A cat"), "{html}");
    }
    // The link around it is one, and so is the address of a film.
    let html = copy(
        "<a href=\"http://nas.local/x\"><img src=\"http://nas.local/a.png\" alt=\"A cat\"></a>",
    );
    assert!(
        html.contains("<a href=\"http://nas.local/x\"") && html.contains("A cat"),
        "{html}"
    );
    assert!(!html.contains("a.png"), "{html}");
    for (address, is_link) in [
        ("http://nas.local/v.mp4", true),
        ("http://192.168.1.5/v.mp4", true),
        ("http://localhost/v.mp4", false),
        ("http://127.1/v.mp4", false),
    ] {
        for name in ["video", "audio"] {
            let html = copy(&format!("<{name} src=\"{address}\" controls></{name}>"));
            assert_eq!(
                html.contains(&format!("<a href=\"{address}\"")),
                is_link,
                "{html}"
            );
            assert!(!html.contains("src="), "{html}");
        }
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
        "<meter min=\"0\" max=\"10\" value=\"3\">SECRET <b>SECRET</b></meter>",
        "a <progress>SECRET</progress> b",
        "a <title>SECRET</title> b",
        "<audio src=\"https://a.example/SECRET\">SECRET</audio>",
        "<audio controls>SECRET</audio>",
        "a <template>SECRET</template><noscript>SECRET</noscript><iframe>SECRET</iframe> b",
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

/// The smallest one that is whole.
const GIF: &str = "GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\0;";
const GIF_IN_BASE64: &str = "R0lGODlhAQABAAAAACwAAAAAAQABAAACADs=";

/// One of so many bytes, most of them an `A`.
fn gif(length: usize) -> Vec<u8> {
    let (start, end) = GIF.as_bytes().split_at(GIF.len() - 2);
    let more = length - GIF.len();
    let mut gif = [start, "A".repeat(more / 66 * 66).as_bytes()].concat();
    if let Some(rest) = (more % 66).checked_sub(1) {
        assert!(rest > 0, "a block has a byte for its length");
        gif.push(rest as u8);
        gif.extend(vec![b'A'; rest]);
    }
    gif.extend(end);
    gif
}

/// Those of a note are looked at like files, whatever they are said to be, and count like them.
#[test]
fn pictures_in_the_note_itself() {
    let image = |address: &str| format!("a <img src=\"{address}\" alt=\"A cat\"> b");
    let in_text = |bytes: &[u8]| {
        let mut text = String::with_capacity(bytes.len());
        for it in bytes {
            match it {
                b'A' => text.push('A'),
                _ => text.push_str(&format!("%{it:02x}")),
            }
        }
        text
    };
    let there = format!("src=\"data:image/gif;base64,{GIF_IN_BASE64}\" alt=\"A cat\"");
    let (start, end) = GIF_IN_BASE64.split_at(8);
    for address in [
        format!("data:image/gif;base64,{GIF_IN_BASE64}"),
        format!("data:image/svg+xml;charset=x;BASE64,{start}\n{end}#x"),
        format!("data:image/png,{}", in_text(GIF.as_bytes())),
        format!(" data:image/png,GIF89a{}", in_text(&GIF.as_bytes()[6..])),
    ] {
        let html = copy(&image(&address));
        assert!(html.contains(&there), "{address}: {html}");
    }
    let drawing = |inside: &str| format!("<svg xmlns='http://www.w3.org/2000/svg'>{inside}</svg>");
    let html = copy(&image(&format!(
        "data:image/svg+xml,{}",
        in_text(drawing("<rect/>").as_bytes())
    )));
    assert!(html.contains("src=\"data:image/svg+xml;base64,"), "{html}");
    let moves = drawing("<rect><animate attributeName='fill' values='red;blue'/></rect>");
    let loads = drawing("<image href='https://a.example/x.png'/>");
    for address in [
        format!("data:image/svg+xml,{}", in_text(moves.as_bytes())),
        format!("data:image/png,{}", in_text(moves.as_bytes())),
        format!("data:image/svg+xml,{}", in_text(loads.as_bytes())),
        "data:image/png;base64,AAAA".to_string(),
        format!("data:image/gif;base64,{GIF_IN_BASE64}*"),
        "data:text/html,x".to_string(),
        format!("data:;base64,{GIF_IN_BASE64}"),
        // The page does not have these either.
        format!("DATA:image/gif;base64,{GIF_IN_BASE64}"),
    ] {
        let html = copy(&image(&address));
        assert!(
            !html.contains("<img") && html.contains(&name("A cat")),
            "{address}: {html}"
        );
    }
    // As many as fit, together with those of the vault.
    let large = |length| image(&format!("data:image/gif,{}", in_text(&gif(length))));
    let count = |source: &str| {
        let note = parse(source).unwrap();
        let bytes = |_: &str, _: usize| Some(gif(MOST_PICTURE));
        let options = Options {
            most_html: MOST_PICTURES * 2,
            ..Options::default()
        };
        let html = write_copy(&note, "a.md", &options, &Vault::new(&FILES), &bytes).unwrap();
        html.matches("<img").count()
    };
    assert_eq!(count(&large(MOST_PICTURE)), 1);
    assert_eq!(count(&large(MOST_PICTURE + 1)), 0);
    let four = "![[a.png]] ".repeat(MOST_PICTURES / MOST_PICTURE - 1);
    assert_eq!(
        count(&format!(
            "{four}\n\n{}\n\n{}",
            large(MOST_PICTURE),
            large(GIF.len())
        )),
        4
    );
}

/// The page can be in there as text, but no address of a file.
#[test]
fn markup_that_is_shown_as_text_has_no_folder() {
    for source in [
        "<textarea>\n\n![[a.png]] ![[v.mp4]] ![[m.mp3]] ![[a.pdf]]",
        "<title>\n\n![[a.png]]\n\n</title>",
        "<textarea>\n\n<img src=\"../secret/pictures/a.png\">",
        "<textarea>\n\n![[in]]",
    ] {
        let html = whole(
            source,
            &Vault::new(&[
                ("secret/pictures/a.png", ""),
                ("in.md", "![[a.png]]"),
                ("secret/v.mp4", ""),
                ("secret/m.mp3", ""),
                ("secret/a.pdf", ""),
            ]),
        );
        let html = html.replace("../secret/pictures", "");
        assert!(
            !html.contains("secret") && !html.contains("pictures"),
            "{html}"
        );
    }
    // Whoever writes such a mark gets no file.
    let source =
        "![[a.png]] <img src=\"copied-file:0:0\"> ![](copied-file:0:0) ![](<copied-file:0:0>)";
    let options = Options {
        footnotes: 7,
        ..Options::default()
    };
    let bytes = |_: &str, _: usize| Some(GIF.as_bytes().to_vec());
    let note = parse(source).unwrap();
    let html = write_copy(&note, "a.md", &options, &Vault::new(&FILES), &bytes).unwrap();
    assert_eq!(html.matches("<img").count(), 1, "{html}");
}

#[test]
fn what_nobody_can_see_is_left_out() {
    let hidden = [
        "opacity:0",
        "opacity: 0%",
        "OPACITY:.01 !important",
        "opacity:0;opacity:rgb(1 2 3)",
        "opacity:0!important;opacity:1",
        "font-size:0",
        "font-size:0.01em",
        "font-size:1px",
        "font-size:0;font-size:5",
        "font-size:0pt!important; font-size:20px",
        "font:0 serif",
        "font: italic 700 1px/1.5 serif",
        "font-size:0;font-size:5deg",
        "color:transparent;background:linear-gradient(red 0foo, blue) text",
        "color:transparent;text-shadow:0 0 0deg red",
        "color:transparent",
        "color: Transparent",
        "color:#0000",
        "color:#12345600",
        "color:rgb(0 0 0/0)",
        "color:rgb(0 0 0 / 1%)",
        "color:rgba(1,2,3,0)",
        "color:hsla(120deg, 50%, 50%, .0)",
        "color:color(srgb 1 1 1 / 0)",
        "color:oklch(1 0 0 / none)",
        "color:rgb(from red r g b / 0)",
        "color:rgb(from transparent r g b)",
        "color:rgb(from black r g b / r)",
        "color:color-mix(in srgb, red 0%, transparent)",
        "color:color-mix(in srgb, transparent, #0000)",
        "color:color-mix(in srgb, red 1%, blue 1%)",
        "color:light-dark(transparent, white)",
        "color:color-mix(in srgb, currentcolor, transparent);color:transparent",
        "color:transparent;color:nonsense",
        "color:transparent;color:rgb(1 2)",
        "color:transparent;text-shadow:0 0 1px transparent",
        "color:transparent;text-shadow:0 0 1px",
        "color:transparent;background:red",
        "color:rgb(0 0 0 / .2);opacity:.2",
    ];
    for style in hidden {
        for source in [
            format!("a <span style=\"{style}\" title=\"SECRET\">SECRET <b>SECRET</b></span> b"),
            format!("<div style=\"{style}\">\n\nSECRET *SECRET* `SECRET` ~~SECRET~~\n\n</div>"),
            format!("<label style=\"{style}\">SECRET</label>"),
            format!("<details><summary style=\"{style}\">SECRET</summary>in</details>"),
        ] {
            assert!(
                !copy(&source).contains("SECRET"),
                "{source}: {}",
                copy(&source)
            );
        }
    }
    // Several together, and what further in changes nothing.
    for source in [
        "<div style=\"opacity:.2\"><p style=\"opacity:.2\">SECRET</p></div>",
        "<div style=\"opacity:0\"><p style=\"opacity:1;color:red;font-size:20px\">SECRET</p> ![[a.png|SECRET]]</div>",
        "<div style=\"font-size:.3em\"><p style=\"font-size:.3em\">SECRET</p></div>",
        "<div style=\"font-size:0\"><p style=\"font-size:5em;color:red\">SECRET</p></div>",
        "<div style=\"color:transparent\"><p style=\"color:inherit;font-size:20px\">SECRET</p></div>",
        "<div style=\"color:transparent\"><font color=\"transparent\">SECRET</font></div>",
        "<a href=\"https://a.example\" style=\"color:transparent\">SECRET</a>",
        "a <b style=\"color:transparent\">![[m.mp3|SECRET]] ![[a.pdf|SECRET]]</b>",
        "<b style=\"color:transparent\">a <audio controls src=\"https://a.example/SECRET\"></audio></b>",
        "<h1 style=\"font-size:0\">SECRET</h1>",
        "<img src=\"https://a.example/SECRET.png\" style=\"width:0\">",
        "<img src=\"https://a.example/SECRET.png\" width=\"1\" height=\"1\">",
        "<img src=\"https://a.example/SECRET.png\" style=\"max-height:1px\">",
        "<div style=\"opacity:0\"><img src=\"https://a.example/SECRET.png\"></div>",
        "<img src=\"https://a.example/SECRET.png\" style=\"opacity:0\">",
    ] {
        assert!(
            !copy(source).contains("SECRET"),
            "{source}: {}",
            copy(source)
        );
    }
}

/// A style can take back what was said before it. What browsers have for these was looked up in Chromium and WebKit.
#[test]
fn what_is_taken_back_counts_as_a_browser_has_it() {
    let hidden = [
        ("font-size:0", "font-size:16px;font:revert"),
        ("font-size:0", "font-size:revert"),
        (
            "font-size:0",
            "font-size:16px!important;font:revert-layer!important",
        ),
        ("font-size:0", "font-size:16px;font:unset"),
        ("font-size:0", "font-size:math"),
        ("font-size:0", "font:16px serif,"),
        ("font-size:0", "font:bold bold 16px serif"),
        ("font-size:0", "font:16px inherit"),
        ("font-size:0", "font-size:5em;line-height:10"),
        ("font-size:0", "font-size:10lh"),
        ("color:transparent", "color:red;color:revert"),
        ("color:transparent", "color:rgb(1 2 a)"),
        ("color:transparent", "color:rgb(1, 2%, 3)"),
        ("color:transparent", "color:hsl(1, 2, 3)"),
        ("color:transparent", "color:color(nothing 1 1 1)"),
        ("color:transparent", "color:lab(50deg 1 1)"),
        (
            "color:transparent",
            "color:color-mix(in srgb, red 0%, blue 0%)",
        ),
        ("color:transparent", "color:device-cmyk(0 0 0 1)"),
        ("color:transparent", "color:rgb(from currentcolor r g b)"),
        ("color:red;text-shadow:0 0 1px", "color:transparent"),
        (
            "text-shadow:0 0 1px red",
            "color:transparent;text-shadow:initial",
        ),
        ("color:transparent", "text-shadow:0 red 0"),
        ("color:transparent", "text-shadow:0 0 1px red red"),
        ("color:transparent", "background:red text;background:blue"),
        (
            "color:transparent",
            "background:red text;background-color:#0000",
        ),
        ("color:transparent", "background:red text text blue"),
        (
            "color:transparent",
            "background:linear-gradient(red, foo) text",
        ),
        (
            "color:transparent",
            "background:linear-gradient(#0000 99%, red) text",
        ),
        (
            "color:transparent",
            "background:linear-gradient(red, red) 0 0/1px 1px no-repeat text",
        ),
        ("color:transparent;background:red text", "background:blue"),
        (
            "color:transparent;background:red text",
            "background-image:linear-gradient(red, blue)",
        ),
        // Not every browser knows these.
        ("color:transparent", "color:accentcolor"),
        ("font-size:0", "font-size:16px;font-size:revert-rule"),
    ];
    for (around, style) in hidden {
        let source = format!("<div style='{around}'><span style='{style}'>SECRET</span></div>");
        let copy = copy(&source);
        assert!(!copy.contains("SECRET"), "{source}: {copy}");
    }
    let seen = [
        ("font-size:20px", "font-size:0;font:revert"),
        ("font-size:20px", "font-size:revert"),
        ("font-size:0", "font-size:16px;font:16px inherit"),
        ("font-size:0", "font:16px a inherit"),
        ("font-size:0", "font:16px\"a\""),
        (
            "font-size:0",
            "font:oblique 10deg small-caps 700 condensed 16px/2 \"a, b\", c d",
        ),
        ("font-size:0", "font-size:initial"),
        ("color:transparent", "color:rgb(none 2% 3 / 50%)"),
        ("color:transparent", "color:hsl(.5turn 20% 30%)"),
        ("color:transparent", "color:oklch(from red l c h)"),
        (
            "color:transparent",
            "color:color-mix(in oklch longer hue, 20% red, #0000)",
        ),
        ("color:transparent", "color:windowtext"),
        ("color:transparent", "color:contrast-color(red)"),
        ("color:transparent", "text-shadow:0 0 1px#f00"),
        ("color:red", "color:transparent;color:revert"),
        (
            "color:transparent",
            "background:linear-gradient(red, blue)text",
        ),
        (
            "color:transparent",
            "background:linear-gradient(to right, red, blue) text, #fff",
        ),
        ("color:transparent;background:red text", "font-size:20px"),
        ("opacity:.5", "opacity:inherit"),
        ("opacity:.5", "opacity:0;opacity:revert"),
    ];
    for (around, style) in seen {
        let source = format!("<div style='{around}'><span style='{style}'>SEEN</span></div>");
        let copy = copy(&source);
        assert!(copy.contains("SEEN"), "{source}: {copy}");
    }
    // What the browser and the page have for the element itself.
    for (source, is_seen) in [
        (
            "<div style='font-size:0'><h1 style='font-size:revert'>TEXT</h1></div>",
            false,
        ),
        (
            "<div style='font-size:0'><h1 style='font-size:revert-layer'>TEXT</h1></div>",
            true,
        ),
        (
            "<div style='font-size:0'><button style='font:revert'>TEXT</button></div>",
            true,
        ),
        (
            "<div style='font-size:0'><button>TEXT</button></div>",
            false,
        ),
        (
            "<div style='font-size:0'><font size=5 style='font-size:revert'>TEXT</font></div>",
            false,
        ),
        (
            "<div style='font-size:0'><font size=5 style='font-size:revert-layer'>TEXT</font></div>",
            true,
        ),
        (
            "<div style='color:#0000'><font color=red style='color:revert'>TEXT</font></div>",
            false,
        ),
        (
            "<div style='color:#0000'><a href='https://a.example' style='color:revert'>TEXT</a></div>",
            true,
        ),
        (
            "<div style='color:#0000'><blockquote style='color:revert'>TEXT</blockquote></div>",
            false,
        ),
        (
            "<div style='color:#0000'><blockquote style='color:revert-layer'>TEXT</blockquote></div>",
            true,
        ),
        (
            "<div style='color:#0000;text-shadow:0 0 1px red'><button>TEXT</button></div>",
            false,
        ),
        // It has no box that could be paler.
        ("<slot style='opacity:0'>TEXT</slot>", true),
        (
            "<div style='color:#0000;background:red text'><mark style='color:inherit'>TEXT</mark></div>",
            false,
        ),
    ] {
        let copy = copy(source);
        assert_eq!(copy.contains("TEXT"), is_seen, "{source}: {copy}");
    }
    // The copy has it too: what the page says for the element is behind what the note takes back.
    let copy = copy("<div style='font-size:0'><h1 style='font-size:revert-layer'>TEXT</h1></div>");
    let style = "<h1 dir=\"auto\" style=\"font-size:revert-layer;font-size:16px!important\">TEXT";
    assert!(copy.contains(style), "{copy}");
}

/// In a link of a highlight with a colour, the page has the colour of the text around it.
#[test]
fn a_link_in_a_highlight_is_as_pale_as_its_text() {
    let link = "<b style='color:transparent'><a href='https://a.example'>SECRET</a></b>";
    for (start, is_seen) in [("a ==", true), ("a ==\u{1f534}", false)] {
        let copy = copy(&format!("{start}b {link}=="));
        assert!(copy.contains("<mark"), "{copy}");
        assert_eq!(copy.contains("SECRET"), is_seen, "{copy}");
    }
}

/// Only what the note says of the picture itself, or that a block around it has no width at all.
#[test]
fn pictures_that_surely_have_no_size_are_left_out() {
    let picture = |around: &str, style: &str| {
        let picture = "<img src='https://a.example/PICTURE.png'";
        format!("<div style='{around}'>{picture} style='{style}'></div>")
    };
    for (around, style) in [
        ("", "width:0"),
        ("", "width:0%"),
        ("", "width:0ch"),
        ("", "width:0;width:0deg"),
        ("", "width:2px"),
        ("", "width:.1em"),
        ("", "height:1pt"),
        ("", "max-width:1px"),
        ("", "max-height:0"),
        ("", "width:0;width:5"),
        ("", "width:0!important;width:50px"),
        ("", "height:1px;min-height:2px"),
        ("", "width:0;min-width:1px"),
        ("", "width:0;padding:10px"),
        ("font-size:0", "width:20em"),
        ("width:0", "width:100%"),
        ("width:0", "width:100px"),
        ("width:0", ""),
        ("width:0;padding:0 20px", ""),
        ("max-inline-size:0%", "width:50%"),
        ("width:0;width:nonsense!", ""),
    ] {
        let source = picture(around, style);
        let copy = copy(&source);
        assert!(!copy.contains("PICTURE"), "{source}: {copy}");
    }
    for (around, style) in [
        ("width:0", "max-width:none"),
        ("width:0", "max-width:50px"),
        ("width:0", "min-width:50px"),
        ("width:0;width:auto", ""),
        ("width:0;min-width:100px", ""),
        ("width:0;min-width:min-content", ""),
        ("width:0;width:revert", ""),
        ("width:0;width:revert-rule", ""),
        ("width:nonsense", ""),
        ("", "width:0;width:50px"),
        ("", "width:0;min-width:50px"),
        ("", "width:0;width:max-content"),
        ("", "width:0;width:stretch"),
        ("", "height:0;height:auto"),
        // A part of a height that nobody knows means nothing.
        ("", "height:0;height:1%"),
        ("", "max-height:.5%"),
        ("", "height:0%"),
        ("", "max-height:0%"),
        ("font-size:1px", "width:2em"),
        // Small, and not surely nothing. For these, all would have to be laid out.
        ("width:100px", "width:2%"),
        ("width:2px", ""),
        ("width:20px;padding:0 10px", ""),
        ("padding-left:100%", ""),
        ("margin:0 50%", ""),
        ("width:min-content", ""),
        ("", "width:20px;padding:10px"),
        ("", "width:.1ch"),
        // No sizes, so a browser takes none of these.
        ("", "width:0deg"),
        ("", "width:0s"),
        ("", "width:0x"),
        ("", "width:0px0"),
        ("", "width:-5px"),
        ("", "height:0deg"),
        ("", "max-width:0deg"),
        ("", "max-height:0fr"),
        ("width:0deg", ""),
        ("max-width:0foo", "width:100%"),
    ] {
        let source = picture(around, style);
        let copy = copy(&source);
        assert!(copy.contains("PICTURE"), "{source}: {copy}");
    }
    for (source, is_seen) in [
        (
            "<div style='width:0'><p><b><img src=PICTURE></b></p></div>",
            false,
        ),
        (
            "<div style='width:0'><img src=PICTURE width=100></div>",
            false,
        ),
        (
            "<div style='width:0'><div style='width:50px'><img src=PICTURE></div></div>",
            true,
        ),
        // A width means nothing for a part of a line.
        ("<span style='width:0'><img src=PICTURE></span>", true),
        (
            "<span style='width:0'><b><img src=PICTURE style='width:inherit'></b></span>",
            true,
        ),
        (
            "<div style='width:0'><img src=PICTURE style='max-width:none;width:inherit'></div>",
            false,
        ),
        ("<img src=PICTURE width='2%'>", true),
        ("<img src=PICTURE width='0%'>", false),
        ("<img src=PICTURE height='0%'>", true),
        ("<img src=PICTURE width=1>", false),
        ("<img src=PICTURE width=0 style='width:auto'>", true),
        // How wide these are goes by all that is in them.
        (
            "<table><tr><td style='width:0'><img src=PICTURE></table>",
            true,
        ),
        (
            "<table style='width:0'><tr><td><img src=PICTURE></table>",
            true,
        ),
        (
            "<div style='width:0'><table><tr><td><img src=PICTURE></table></div>",
            false,
        ),
        (
            "<div style='width:0'><button><img src=PICTURE></button></div>",
            true,
        ),
        (
            "<div style='width:0'><fieldset><img src=PICTURE></fieldset></div>",
            true,
        ),
        (
            "<div style='width:0'><video controls src=PICTURE></video></div>",
            false,
        ),
        (
            "<div style='width:9px'><audio controls src=PICTURE></audio></div>",
            true,
        ),
    ] {
        let source = source.replace("PICTURE", "'https://a.example/PICTURE.png'");
        let copy = copy(&source);
        assert_eq!(copy.contains("PICTURE"), is_seen, "{source}: {copy}");
    }
    let sound = |style: &str| {
        let source = format!("<div style='{style}'>\n\n![[m.mp3]]\n\n</div>");
        whole(&source, &Vault::new(&FILES)).contains("m.mp3")
    };
    assert!(sound("width:1px") && !sound("width:0"));
}

/// Nothing is laid out for a copy, so these stay, whatever the styles around them may do.
#[test]
fn pictures_in_tables_and_boxes_stay() {
    for source in [
        "<table><col width=1><col width=200><tr><td>x<td>PICTURE</table>",
        "<table><col width=200><col width=1><tr><td>PICTURE<td>x</table>",
        "<table><col style='width:1px'><col><tr><td>x<td>PICTURE</table>",
        "<table><tr><td width=1>x<td>PICTURE</table>",
        "<table><tr><td style='width:0'>x<tr><td>PICTURE</table>",
        "<table width=1><tr><td>PICTURE</table>",
        "<table style='width:150px;border-spacing:100px'><tr><td>PICTURE</table>",
        "<div style='width:min-content'>Visible PICTURE</div>",
        "<div style='width:fit-content'>PICTURE</div>",
        "<div style='width:100px'><blockquote style='margin:revert'>PICTURE</blockquote></div>",
        "<blockquote style='width:50px;padding:revert'>PICTURE</blockquote>",
        "<div style='width:20px'><ul><li>PICTURE</ul></div>",
        "<div style='width:30px;padding:10px'><figure>PICTURE</figure></div>",
    ] {
        let source = source.replace("PICTURE", "<img src='https://a.example/PICTURE.png'>");
        let copy = copy(&source);
        assert!(copy.contains("PICTURE.png"), "{source}: {copy}");
    }
}

/// Text runs out of what is too narrow for it, but for some elements that cut it off.
#[test]
fn text_that_is_cut_off_is_left_out() {
    for (source, is_seen) in [
        ("<div style='width:0'>TEXT</div>", true),
        ("<pre style='width:0'>TEXT</pre>", true),
        ("<pre style='width:0;padding:0'>TEXT</pre>", false),
        ("<pre style='width:0;padding:0 foo'>TEXT</pre>", true),
        ("<pre style='padding:0'>TEXT</pre>", true),
        (
            "<div style='width:0'><pre style='padding:0'>TEXT</pre></div>",
            false,
        ),
        // The page has such a box, but not by what a note says.
        ("<div class='table-scroll' style='width:0'>TEXT</div>", true),
        (
            "<span class='table-scroll' style='width:0'>TEXT</span>",
            true,
        ),
        ("<div class='math-block' style='width:0'>TEXT</div>", true),
        (
            "<div style='width:0;font-family:\"overflow-x\"'>TEXT</div>",
            true,
        ),
        ("<marquee style='width:0'>TEXT</marquee>", false),
        ("<marquee width=0>TEXT</marquee>", false),
        (
            "<marquee style='width:0;padding:0 50px'>TEXT</marquee>",
            true,
        ),
        ("<marquee style='width:5%'>TEXT</marquee>", true),
        ("<textarea style='width:0'>TEXT</textarea>", false),
        ("<div style='width:0'><textarea>TEXT</textarea></div>", true),
        (
            "<div style='width:0'><table><tr><td>TEXT</table></div>",
            false,
        ),
        (
            "<div style='width:0;padding:50px'><table><tr><td>TEXT</table></div>",
            false,
        ),
        (
            "<div style='width:1px'><table><tr><td>TEXT</table></div>",
            false,
        ),
        (
            "<div style='width:0;min-width:9px'><table><tr><td>TEXT</table></div>",
            true,
        ),
        (
            "<div style='width:1px'><pre style='padding:0'>TEXT</pre></div>",
            false,
        ),
        (
            "<div style='width:1px'><p><textarea style='width:100%'>TEXT</textarea></p></div>",
            false,
        ),
        (
            "<div style='width:1px'><div style='width:9px'><pre style='padding:0'>TEXT</pre></div></div>",
            true,
        ),
        (
            "<div style='width:1px'><div style='min-width:9px'><pre style='padding:0'>TEXT</pre></div></div>",
            true,
        ),
        (
            "<div style='width:1px'>x <table><tr><td>TEXT</table></div>",
            false,
        ),
        // The box around the outer table has room, and the inner one has none. But a block scrolls if it has nothing but a table.
        (
            "<table><tr><td><div style='width:0'>x <table><tr><td>TEXT</table></div></table>",
            true,
        ),
        (
            "<table><tr><td><div style='width:0'><table><tr><td>TEXT</table></div></table>",
            false,
        ),
        (
            "<table><tr><td><div style='width:0;padding:9px'><table><tr><td>TEXT</table></div></table>",
            true,
        ),
        (
            "<table style='width:0'><tr><td style='width:0'>TEXT</table>",
            true,
        ),
        ("<button style='width:0'>TEXT</button>", true),
        (
            "<select style='width:0;padding:0'><option>TEXT</select>",
            false,
        ),
    ] {
        let copy = copy(source);
        assert_eq!(copy.contains("TEXT"), is_seen, "{source}: {copy}");
    }
    for (padding, is_seen) in [
        ("padding:5px", true),
        ("padding:0 5px", true),
        ("padding:0 5px 0 1em", true),
        ("padding-inline:5px", true),
        ("padding-inline-start:5px;padding-inline-end:5px", true),
        ("padding-left:1rem;padding-right:1rem", true),
        ("padding:5px;padding:5", true),
        ("padding:5px;padding:0deg", true),
        ("padding:5px!important;padding:0", true),
        ("padding:0", false),
        ("padding:5px 0", false),
        ("padding:0 5px 0 0", false),
        ("padding:5px;padding-left:0", false),
        ("padding:1px", false),
        ("padding:5", false),
        ("padding:5deg", false),
        ("padding:5px 5px 5px 5px 5px", false),
        ("padding-top:5px", false),
        ("padding-left:5px", false),
        ("padding:5px;padding:initial", false),
        ("padding:5px;padding:inherit", false),
        // It goes by what is around it, which is not known here.
        ("padding:5%", false),
        (
            "padding-left:0;padding-right:5px;padding-inline-start:5px",
            false,
        ),
    ] {
        let source = format!("<textarea style='width:0;{padding}'>TEXT</textarea>");
        let copy = copy(&source);
        assert_eq!(copy.contains("TEXT"), is_seen, "{source}: {copy}");
    }
}

#[test]
fn a_padding_can_be_that_of_what_is_around() {
    for (around, inside, is_seen) in [
        ("<div style='padding:100px'>", "padding:inherit", true),
        (
            "<div style='padding:0 9px'><b style='padding:inherit'>",
            "padding:inherit",
            true,
        ),
        (
            "<div style='padding:9px'>",
            "padding-left:inherit;padding-right:9px",
            true,
        ),
        ("<div style='padding:9px'>", "padding-inline:inherit", true),
        ("<div style='padding:9px'>", "padding:unset", false),
        ("<blockquote>", "padding:inherit", true),
        ("<div class=callout>", "padding:inherit", true),
        ("<table><tr><td>", "padding:inherit", true),
        ("<pre>", "padding:inherit", true),
        ("<blockquote style='padding:0'>", "padding:inherit", false),
        (
            "<blockquote style='font-size:1px'>",
            "padding:inherit;font-size:20px",
            false,
        ),
        ("<div>", "padding:inherit", false),
        // That of the box inside of it.
        ("<details style='padding:9px'>", "padding:inherit", false),
        ("<div style='padding:9px'><b>", "padding:inherit", false),
        ("<div style='padding:0 9px 0 0'>", "padding:inherit", false),
        (
            "<div style='padding:0 9px 0 0'>",
            "padding-right:inherit;padding-left:9px",
            true,
        ),
        (
            "<div style='padding:0 9px 0 0'>",
            "padding-left:inherit;padding-right:9px",
            false,
        ),
        // The start is the right side here, also of what is around.
        (
            "<div dir=rtl style='padding:0 9px 0 0'>",
            "padding:inherit;padding-inline-start:9px",
            false,
        ),
        (
            "<div dir=rtl style='padding:0 0 0 9px'>",
            "padding-inline-start:inherit;padding-inline-end:9px",
            false,
        ),
        (
            "<div dir=rtl style='padding:0 9px 0 0'>",
            "padding:9px;padding-inline-start:inherit",
            false,
        ),
        (
            "<div dir=rtl style='padding-inline:0 9px'>",
            "padding-right:inherit;padding-left:9px",
            false,
        ),
        (
            "<div dir=rtl style='padding-inline:9px 0'>",
            "padding-left:inherit;padding-right:9px",
            false,
        ),
        (
            "<div dir=rtl>",
            "padding:0 9px 0 0;padding-inline-start:9px",
            false,
        ),
        // The page has a box without a padding around a table.
        (
            "<div style='padding:9px'><table style='padding:inherit'><tbody style='padding:inherit'><tr style='padding:inherit'><td style='padding:inherit'>",
            "padding:inherit",
            false,
        ),
    ] {
        for (start, end) in [("<textarea", "</textarea>"), ("<pre", "</pre>")] {
            let source = format!("{around}{start} style='width:0;{inside}'>TEXT{end}");
            let copy = copy(&source);
            assert_eq!(copy.contains("TEXT"), is_seen, "{source}: {copy}");
        }
    }
    // And around code.
    let many = "<b>TEXT</b>".repeat(200);
    let code_behind = format!("{many}<code>x</code>");
    for (inside, is_seen) in [
        ("TEXT", true),
        ("<b>TEXT</b>", true),
        // The app puts a box only around a `pre` that has it directly.
        ("<b><code>TEXT</code></b>", true),
        ("<b><br><code>x</code></b>TEXT", true),
        (&many, true),
        (&code_behind, false),
        ("TEXT<br><code>x</code>", false),
        ("<slot><code>TEXT</code></slot>", false),
        ("<code>TEXT</code>", false),
        ("TEXT <b>x</b><code>x</code>", false),
    ] {
        let source = format!(
            "<div style='padding:9px'><pre style='width:0;padding:inherit'>{inside}</pre><code>x</code></div>"
        );
        let copy = copy(&source);
        assert_eq!(copy.contains("TEXT"), is_seen, "{source}: {copy}");
    }
}

/// The app knows its own elements by these. In a note they mean no more than the styles that the page has for them.
#[test]
fn a_note_can_have_the_classes_of_the_app() {
    let classes = [
        "audio-embed",
        "callout-body",
        "callout-content",
        "callout-title",
        "callout-title-inner",
        "canvas-embed",
        "code-box",
        "copy-code-button",
        "embed-name",
        "embed-title",
        "external-link",
        "file-embed",
        "file-embed-title",
        "footnote-backref",
        "footnote-link",
        "footnotes",
        "frontmatter",
        "image-embed",
        "internal-embed",
        "internal-embed image-embed",
        "internal-embed markdown-embed-content",
        "internal-link",
        "is-collapsed",
        "markdown-embed-content",
        "markdown-preview-view",
        "math",
        "math math-block",
        "math-inline",
        "media-embed",
        "mermaid",
        "pdf-embed",
        "table-scroll",
        "tag",
        "task-list-item",
    ];
    let inside = "TEXT <img src=https://a.example/p.png>";
    for (name, style) in [
        ("div", "width:0"),
        ("div", "width:0;padding:0;white-space:nowrap"),
        ("div", "color:red"),
        ("span", "width:0"),
        ("p", "width:0;font-size:20px"),
        ("section", "color:red"),
        ("li", "color:red"),
        ("a", "color:red"),
        ("pre", "width:0"),
    ] {
        let source = |class: &str| {
            let one = format!("<{name} class='{class}' style='{style}'>{inside}</{name}>");
            // Also in a callout and in its title.
            format!("<div>{one}{one}</div>\n\n> [!note] {one}\n> {one}")
        };
        let plain = copy(&source("other"));
        for class in classes {
            assert_eq!(copy(&source(class)), plain, "{class}, {name}, {style}");
        }
    }
    // In one that looks like a callout.
    let source = |class: &str| {
        format!(
            "<div class='callout'><div class='{class}'>a</div><div class='{class}'>b</div></div>"
        )
    };
    for class in ["callout-title", "callout-title-inner", "callout-content"] {
        assert_eq!(copy(&source(class)), copy(&source("other")), "{class}");
    }
    // The page has a style for these.
    for (class, is_seen) in [
        ("callout", true),
        ("x\u{c}callout", true),
        ("mod-empty", true),
        ("other", false),
    ] {
        let copy = copy(&format!(
            "<div style='color:transparent'><div class='{class}'>TEXT</div></div>"
        ));
        assert_eq!(copy.contains("TEXT"), is_seen, "{class}: {copy}");
    }
    // What is in a row can be wider than that.
    let wide = copy(
        "<div class='callout-fold' style='width:0'><p><img src=https://a.example/SEEN></p></div>",
    );
    assert!(wide.contains("SEEN"), "{wide}");
    for class in ["markdown-embed", "callout-icon", "callout-fold"] {
        let copy = copy(&format!(
            "<span class='{class}' style='width:0'><textarea style='width:100%'>HIDDEN</textarea><b>SEEN</b></span>"
        ));
        assert!(copy.contains("SEEN") && !copy.contains("HIDDEN"), "{copy}");
    }
}

/// A browser gives these at least as much room as what is in them needs.
#[test]
fn a_box_of_fields_is_as_wide_as_what_is_in_it() {
    let copy =
        copy("<fieldset style='width:0'>SEEN <img src=https://a.example/PICTURE></fieldset>");
    assert!(
        copy.contains("<div style=\"min-width:min-content;width:0\">SEEN <img"),
        "{copy}"
    );
}

/// The reading view shows it by a style that the copy does not have for that element, or that it has otherwise.
#[test]
fn what_is_shown_has_a_colour_and_a_size_in_the_copy() {
    let hidden = "color:transparent;font-size:0";
    let check = |source: &str, expected: &str| {
        let source = format!("<div style='{hidden}'>{source}</div>");
        let copy = copy(&source);
        assert!(copy.contains(expected), "{source}: {copy}");
    };
    // With the style that the note has.
    let seen = "style='color:red;font-size:9px'";
    let of_note = "color:red;font-size:9px\">SEEN";
    for element in [
        "<div class='callout' STYLE>SEEN</div>",
        "<div class='callout'><div class='callout-title' STYLE>SEEN</div></div>",
        "<details STYLE>SEEN</details>",
        "<details><summary STYLE>SEEN</summary></details>",
        "<fieldset STYLE>SEEN</fieldset>",
        "<fieldset><legend STYLE>SEEN</legend></fieldset>",
        "<code STYLE>SEEN</code>",
        "<pre STYLE>SEEN</pre>",
        "<a href='https://a.example' STYLE>SEEN</a>",
        "<span class='math' STYLE>SEEN</span>",
        "<div class='markdown-embed-title' STYLE>SEEN</div>",
        "<table><tr><td STYLE>SEEN</table>",
        "<ul><li class='task-list-item' STYLE>SEEN</ul>",
    ] {
        let source = element.replace("STYLE", seen);
        let copy = copy(&format!("<div style='{hidden}'>{source}</div>"));
        let is_code = element.contains("math");
        assert!(
            copy.contains(of_note) || is_code && copy.contains("color:red"),
            "{copy}"
        );
    }
    check(
        "<div class='callout' style='color:initial;font-size:initial'>SEEN</div>",
        "color:initial;font-size:initial\">SEEN",
    );
    // These are not in a copy, and so their styles neither.
    let of_ours = "<span style=\"color:#1f2937;font-size:16px\">SEEN</span>";
    check(&format!("<button {seen}>SEEN</button>"), of_ours);
    check(&format!("<label {seen}>SEEN</label>"), of_ours);
    check(&format!("<marquee {seen}>SEEN</marquee>"), of_ours);
    check(
        &format!("<div class='callout-content' {seen}>SEEN</div>"),
        of_note,
    );
    check(&format!("<a {seen} href='app:x'>SEEN</a>"), of_ours);
    check(&format!("<select {seen}><option>SEEN</select>"), "SEEN");
    check(
        &format!("<button {seen}><span style='color:#0000'>NOT</span><b>SEEN</b></button>"),
        "<span style=\"color:#1f2937;font-size:16px\"><span style=\"color:#0000\"></span><b>SEEN</b></span>",
    );
    // A browser draws it without the colour of the text.
    check(
        "<input type=checkbox>",
        "<span style=\"color:#1f2937;font-size:16px\">\u{2610} </span>",
    );
    // Nor does it become seen in the copy only.
    let copy = copy(&format!(
        "<div style='{hidden}'><button>NOT</button> <code>NOT</code></div>"
    ));
    assert!(!copy.contains("NOT"), "{copy}");
}

/// Browsers show it only if they do not know the element around it.
#[test]
fn the_other_text_of_a_ruby_is_left_out() {
    let html = copy("<ruby>SEEN<rp>(SECRET</rp><rt>ABOVE</rt><rp>)</rp></ruby>");
    assert!(html.contains("<ruby>SEEN<rt>ABOVE</rt></ruby>"), "{html}");
}

/// Nothing that can be read goes, also if something around it says that it cannot.
#[test]
fn what_somebody_can_see_stays() {
    for style in [
        "opacity:.5",
        "opacity:0;opacity:1",
        "opacity:0 0",
        "font-size:8px",
        "font-size:0;font-size:small",
        "font-size:0px 1px",
        "font:0",
        "font:nonsense 0 serif",
        "font:12px/1.5 serif",
        "font-size:0deg",
        "font-size:0s",
        "font-size:0x",
        "font:0 serif;font:menu",
        "color:red",
        "color:#fff",
        "color:nonsense",
        "color:#00000",
        "color:#+000",
        "color:rgb(0 0 0)",
        "color:rgba(0,0,0,.5)",
        "color:rgb(from red r g b)",
        "color:color-mix(in srgb, red, transparent)",
        "color:light-dark(black, white)",
        "color:transparent;color:canvastext",
        "color:transparent;text-shadow:0 0 1px red",
        "color:transparent;background:linear-gradient(to right, red, #00f) text",
        "background:transparent;border-color:transparent",
    ] {
        let source = format!("a <span style=\"{style}\">SEEN</span> b");
        assert!(
            copy(&source).contains("SEEN"),
            "{source}: {}",
            copy(&source)
        );
    }
    for source in [
        "<div style=\"font-size:0\"><span style=\"font-size:16px\">SEEN</span></div>",
        "<div style=\"font-size:0\"><font size=\"3\">SEEN</font></div>",
        "<div style=\"color:transparent\"><b style=\"color:red\">SEEN</b></div>",
        "<div style=\"color:transparent\"><font color=\"red\">SEEN</font></div>",
        "<div style=\"opacity:.5\"><b style=\"opacity:.5\">SEEN</b></div>",
        "<div style=\"color:transparent\"><img src=\"https://a.example/SEEN.png\"></div>",
        "<div style=\"font-size:0\"><a href=\"https://a.example\"><img src=\"https://a.example/SEEN.png\"></a></div>",
        "<img src=\"https://a.example/SEEN.png\" width=\"100\" style=\"width:50%\">",
        "<img src=\"https://a.example/SEEN.png\" width=\"\">",
        "<audio src=\"https://a.example/SEEN\" controls></audio>",
    ] {
        assert!(copy(source).contains("SEEN"), "{source}: {}", copy(source));
    }
    // The page has a colour or a size of its own for these, and the copy has it then too.
    let html = copy(
        "<div style=\"color:transparent\">\n\n- SEEN\n\n> [!tip] SEEN\n> SEEN\n\n[SEEN](https://a.example) ==SEEN== no\n\n</div>",
    );
    assert_eq!(html.matches("SEEN").count(), 5, "{html}");
    let quote = copy("<div style=\"color:transparent\">\n\n> SEEN\n\n</div>");
    assert!(quote.contains("SEEN"), "{quote}");
    assert!(!html.contains("no"), "{html}");
    assert!(
        html.contains("<li dir=\"auto\" style=\"color:#1f2937\">SEEN"),
        "{html}"
    );
    let html = copy("<div style=\"font-size:0\">\n\n# SEEN\n\nno\n\n</div>");
    assert!(
        html.contains("<h1 dir=\"auto\" style=\"font-size:16px\">SEEN</h1>"),
        "{html}"
    );
    assert!(!html.contains("no<"), "{html}");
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

/// The copy of a note whose pictures all have these bytes, and which were asked for.
fn with_pictures(source: &str, bytes: &[u8]) -> (String, Vec<String>) {
    let asked = std::cell::RefCell::new(Vec::new());
    let pictures = |file: &str, most: usize| {
        asked.borrow_mut().push(file.to_string());
        (bytes.len() <= most).then(|| bytes.to_vec())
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
    let (html, asked) = with_pictures(source, GIF.as_bytes());
    let start = format!("<img src=\"data:image/gif;base64,{GIF_IN_BASE64}\"");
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
        b"GIF89a",
    ] {
        let (html, asked) = with_pictures("![[a.png]] ![[a.png|A cat]] ![[m.mp3]]", start);
        let names = [name("a.png"), name("A cat"), name("m.mp3")].join(" ");
        assert!(html.contains(&names) && !html.contains("<img"), "{html}");
        assert_eq!(asked, ["secret/pictures/a.png"]);
    }
}

/// Such as where a photo was taken.
#[test]
fn pictures_have_nothing_that_nobody_sees() {
    let (start, end) = GIF.as_bytes().split_at(13);
    let photo = [start, b"\x21\xfe\x06SECRET\0", end, b"SECRET"].concat();
    let drawing = "<svg xmlns='http://www.w3.org/2000/svg'><title>SECRET</title></svg>";
    for (bytes, expected) in [
        (photo, format!("gif;base64,{GIF_IN_BASE64}")),
        (drawing.into(), "svg+xml;base64,PHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnPjx0aXRsZT48L3RpdGxlPjwvc3ZnPg==".to_string()),
    ] {
        let expected = format!("<img src=\"data:image/{expected}\"");
        let (html, _) = with_pictures("![[a.png]]", &bytes);
        assert!(html.contains(&expected), "{html}");
        let in_text: String = bytes.iter().map(|it| format!("%{it:02x}")).collect();
        let html = copy(&format!("<img src=\"data:image/png,{in_text}\">"));
        assert!(html.contains(&expected), "{html}");
    }
}

#[test]
fn pictures_have_bounds() {
    let count = |note: &str, length| with_pictures(note, &gif(length)).0.matches("<img").count();
    assert_eq!(count("![[a.png]]", MOST_PICTURE), 1);
    assert_eq!(count("![[a.png]]", MOST_PICTURE + 1), 0);
    // The same one counts each time.
    let most = MOST_PICTURES / MOST_PICTURE;
    let many = "![[a.png]] ".repeat(most + 2);
    assert_eq!(count(&many, MOST_PICTURE), most);
    // And as it is in the vault, also if most of it is left out.
    let mut long = GIF.as_bytes().to_vec();
    long.resize(MOST_PICTURE, b' ');
    let (html, _) = with_pictures(&many, &long);
    assert_eq!(html.matches("<img").count(), most);
}
