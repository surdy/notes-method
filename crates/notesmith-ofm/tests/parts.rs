//! The page of a note in parts. `notesmith-ofm-browser` puts them together, as the app does.

use notesmith_ofm::html::{
    Asked, At, LONGEST_HEADING, MOST_HEADINGS, MOST_PARTS, Options, Page, Part, write, write_parts,
    write_parts_at, write_parts_for,
};
use notesmith_ofm::{Files, Refusal, Resolver, parse};
use std::borrow::Cow;
use std::cell::RefCell;

struct Vault {
    files: Files,
    texts: Vec<(&'static str, String)>,
    asked: RefCell<usize>,
}

impl Vault {
    fn new(notes: &[(&'static str, &str)]) -> Self {
        let texts = notes.iter().map(|(path, text)| (*path, text.to_string()));
        Self {
            files: Files::new(notes.iter().map(|(path, _)| *path)),
            texts: texts.collect(),
            asked: RefCell::default(),
        }
    }

    fn page_with(&self, source: &str, options: Options) -> Result<Page, Refusal> {
        write_parts(&parse(source).unwrap(), "a.md", &options, KEY, self)
    }

    fn page(&self, source: &str) -> Vec<Part> {
        self.page_with(source, Options::default()).unwrap().parts
    }

    fn text(&self, source: &str, options: Options) -> String {
        write(&parse(source).unwrap(), "a.md", &options, self).unwrap()
    }
}

impl Resolver for Vault {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.files.file(note, link)
    }

    fn text(&self, file: &str, _: usize) -> Option<Cow<'_, str>> {
        *self.asked.borrow_mut() += 1;
        let (_, text) = self.texts.iter().find(|(path, _)| *path == file)?;
        Some(Cow::Borrowed(text))
    }
}

const KEY: u64 = 0xAB;

fn frame(title: &str, more: &str) -> String {
    format!(
        "<div class=\"embed-title markdown-embed-title\">{title}</div><div class=\"markdown-embed-content\">\
         <div class=\"markdown-preview-view markdown-rendered show-indentation-guide{more}\"></div></div>"
    )
}

fn span(link: &str, number: usize) -> String {
    format!(
        "<span class=\"internal-embed markdown-embed inline-embed is-loaded\" src=\"{link}\" alt=\"{link}\" \
         data-ns-part=\"00000000000000ab {number}\"></span>"
    )
}

fn part(file: &str, frame: String, html: &str) -> Part {
    Part {
        file: file.into(),
        frame,
        html: html.into(),
    }
}

/// It has a `div`, and nothing else.
#[test]
fn a_card_is_a_part() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("b.zip", ""),
        ("c.canvas", ""),
        ("d.pdf", ""),
        ("e.png", ""),
    ]);
    let page = vault.page("f ![[b.zip|g]] ![[c.canvas]] h\n");
    let place = |classes: &str, link: &str, alt: &str, number| {
        format!(
            "<span class=\"internal-embed {classes} is-loaded\" src=\"{link}\" alt=\"{alt}\" \
             data-ns-part=\"00000000000000ab {number}\"></span>"
        )
    };
    let expected = format!(
        "<p dir=\"auto\">f {} {} h</p>",
        place("file-embed mod-generic", "b.zip", "g", 1),
        place("canvas-embed inline-embed", "c.canvas", "c.canvas", 2)
    );
    assert_eq!(page[0].html, expected);
    assert_eq!(page.len(), 3);
    for (part, file, class, name) in [
        (&page[1], "b.zip", "file-embed-title", "b.zip"),
        (&page[2], "c.canvas", "embed-title", "c"),
    ] {
        assert_eq!((&part.file[..], &part.html[..]), (file, ""));
        assert!(
            part.frame.starts_with(&format!(
                "<div class=\"{class}\"><span class=\"file-embed-icon\"><svg"
            )),
            "{part:?}"
        );
        assert!(
            part.frame.ends_with(&format!("</svg></span> {name}</div>")),
            "{part:?}"
        );
    }
    // These have none.
    assert_eq!(
        vault.page("![[d.pdf]] ![[e.png]] ![[f]] ![[g.zip]]").len(),
        1
    );
    // Nor is one in the memory of a page that has no room for it.
    let with = |most_html| {
        let options = Options {
            most_html,
            ..Options::default()
        };
        vault
            .page_with("![[b.zip]]\n", options)
            .map(|it| it.parts.len())
    };
    let whole: usize = vault
        .page("![[b.zip]]\n")
        .iter()
        .map(|it| it.file.len() + it.frame.len() + it.html.len())
        .sum();
    assert_eq!(with(whole), Ok(2));
    assert_eq!(with(whole - 1), Err(Refusal::TooMuchHtml));
}

/// Its `span` is not there, and so the others count without it.
#[test]
fn a_part_without_a_place_is_none() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("b.md", "![[d]]"),
        ("c.md", "<select>![[d]]</select>\n\n![[d]]"),
        ("d.md", "d"),
    ]);
    let files = |source| -> Vec<_> {
        let parts = vault.page(source).into_iter();
        parts.map(|it| it.file).collect()
    };
    assert_eq!(files("![[b]]\n"), ["a.md", "b.md", "d.md"]);
    assert_eq!(files("<select>![[b]]</select>\n"), ["a.md"]);
    let source = "<select>![[b]]</select>\n\n![[c]]\n\n![[d]]\n";
    assert_eq!(files(source), ["a.md", "c.md", "d.md", "d.md"]);
    let page = vault.page(source);
    let html = format!(
        "<p dir=\"auto\">{}</p>\n<p dir=\"auto\">{}</p>",
        span("c", 1),
        span("d", 3)
    );
    assert!(page[0].html.ends_with(&html), "{}", page[0].html);
    let html = format!("<p dir=\"auto\">{}</p>", span("d", 2));
    assert!(page[1].html.ends_with(&html), "{}", page[1].html);
    // There it is a text.
    assert_eq!(files("<textarea>![[b]]"), ["a.md"]);
    // A value can look like one.
    let page = vault.page("<select>![[b]]</select> ![[d|&quot; data-ns-part=&quot;0 7]]\n");
    assert_eq!(page.len(), 2);
}

/// The blank-line note of `links/embed-notes`: the `span` ends no paragraph, whatever HTML is around it.
#[test]
fn an_embedded_note_is_a_part() {
    let vault = Vault::new(&[("a.md", ""), ("x/Trunk.md", "A *trunk*.\n")]);
    let trunk = part(
        "x/Trunk.md",
        frame("Trunk", ""),
        "<p dir=\"auto\">A <em>trunk</em>.</p>",
    );
    let first = |html: String| part("a.md", String::new(), &html);
    for (source, before, behind) in [
        ("a ![[Trunk]] b", "<p dir=\"auto\">a ", " b</p>"),
        (
            "<div>\n\n![[Trunk]]\n\n</div>\n",
            "<div>\n<p dir=\"auto\">",
            "</p>\n</div>",
        ),
        // links/embed-notes/note-bold-tag-never-closed-around-it
        (
            "a <b>b ![[Trunk]] c\n\nd\n",
            "<p dir=\"auto\">a <b>b ",
            " c</b></p><b>\n<p dir=\"auto\">d</p></b>",
        ),
    ] {
        let expected = first(format!("{before}{}{behind}", span("Trunk", 1)));
        assert_eq!(vault.page(source), [expected, trunk.clone()], "{source:?}");
    }
    // The number is that in the list, and there is one for each time.
    let two = vault.page("![[Trunk]] ![[Trunk]]");
    let html = format!(
        "<p dir=\"auto\">{} {}</p>",
        span("Trunk", 1),
        span("Trunk", 2)
    );
    assert_eq!(two, [first(html), trunk.clone(), trunk]);
}

#[test]
fn a_part_can_have_parts() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("b.md", "b ![[c]] ![[d]]"),
        ("c.md", "c ![[d]]"),
        ("d.md", "d"),
    ]);
    let parts = vault.page("![[b]] ![[d]]");
    let files: Vec<_> = parts.iter().map(|it| it.file.as_str()).collect();
    assert_eq!(files, ["a.md", "b.md", "c.md", "d.md", "d.md", "d.md"]);
    let has = |of: usize, link: &str, number: usize| {
        assert!(parts[of].html.contains(&span(link, number)), "{parts:?}");
    };
    has(0, "b", 1);
    has(0, "d", 5);
    has(1, "c", 2);
    has(1, "d", 4);
    has(2, "d", 3);
    // Five are in one another, and the last has a card.
    let own = vault.page("e ![[b]]").len();
    assert_eq!(own, 5);
    let circle = Vault::new(&[("a.md", "")]).page("a ![[a]]");
    assert_eq!(circle.len(), 7);
    assert!(circle[5].html.contains("mod-generic"));
    assert!(circle[6].frame.ends_with(" a.md</div>") && circle[6].html.is_empty());
    assert!(!circle[4].html.contains("mod-generic"));
}

/// Of a table, and of frontmatter.
#[test]
fn a_frame_knows_its_content() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("left.md", "|a|\n|-|"),
        ("right.md", "|\u{5d0}|\n|-|"),
        ("yaml.md", "---\nb: c\n---\n"),
    ]);
    let alone = |direction: &str| format!("\" dir=\"{direction}\" style=\"overflow-x: auto;");
    let page = |name: &str| vault.page(&format!("![[{name}]]")).remove(1);
    assert_eq!(page("left").frame, frame("left", &alone("ltr")));
    assert_eq!(page("right").frame, frame("right", &alone("rtl")));
    assert!(page("right").html.contains("<th dir=\"rtl\">"));
    assert_eq!(page("yaml").frame, frame("yaml", " mod-frontmatter mod-ui"));
    // The first letter can be in another part, or behind one that has none.
    let deep = Vault::new(&[
        ("a.md", ""),
        ("1.md", "|![[2]]a|\n|-|"),
        ("2.md", "|![[3]]![[4]]|\n|-|"),
        ("3.md", "3"),
        ("4.md", "\u{5d0}"),
    ]);
    assert_eq!(deep.page("![[1]]")[1].frame, frame("1", &alone("rtl")));
    assert_eq!(deep.page("![[2]]")[1].frame, frame("2", &alone("rtl")));
    // Or behind the place of a part, or in the name of one.
    let names = Vault::new(&[
        ("a.md", ""),
        ("1.md", "|![[3]]\u{5d0}|\n|-|"),
        ("2.md", "|![[\u{5d0}]]|\n|-|"),
        ("3.md", "3"),
        ("\u{5d0}.md", "a"),
    ]);
    assert_eq!(names.page("![[1]]")[1].frame, frame("1", &alone("rtl")));
    assert_eq!(names.page("![[2]]")[1].frame, frame("2", &alone("rtl")));
    // The title is text.
    let named = Vault::new(&[("a.md", ""), ("b<i>&.md", "")]).page("![[b<i>&]]");
    assert_eq!(named[1].frame, frame("b&lt;i&gt;&amp;", ""));
}

/// A page is one part, the same as in one text, if nothing is embedded that has a `div`.
#[test]
fn a_page_without_embedded_notes_is_the_same() {
    let vault = Vault::new(&[
        ("a.md", ""),
        ("b.png", ""),
        ("c.pdf", ""),
        ("d.mp3", ""),
        ("d.mp4", ""),
    ]);
    for source in [
        "",
        "a *b* [[c]]\n\n# d\n",
        "a <b onclick=c>d\n\ne</div>",
        "<li>a",
        "![[b.png]] ![[c.pdf]] ![[d.mp3]] ![[d.mp4]] ![[none]] ![[none.zip]] <i>x",
        "|a|\n|-|\n|\u{5d0}|",
    ] {
        let page = vault.page(source);
        let html = vault.text(source, Options::default());
        assert_eq!(page, [part("a.md", String::new(), &html)], "{source:?}");
    }
}

/// `{` stands for the mark of a task, and says where its character is in the file.
#[test]
fn tasks_have_marks() {
    let vault = Vault::new(&[("a.md", ""), ("b.md", "- [ ] of b")]);
    for source in [
        "- [ ] a\n- [x] b\n",
        "\u{feff}---\nx: \u{e9}\n---\r\n* [/] \u{1f600}\r\n  1. [?] b\r\n",
        "- [ ] - [ ] b",
        "> [!note] - [ ] a\n> - [ ] b",
        "- [x] # b\n- [ ] ![[b]]\n",
        "<i>x</i>\n\n- [ ] a <input type=checkbox data-ns-mark=\"00000000000000ab 3\">\n",
    ] {
        let page = vault.page(source);
        let first = &page[0].html;
        let mut marks = Vec::new();
        for mark in first.split(" data-ns-mark=\"00000000000000ab ").skip(1) {
            marks.push(mark.split('"').next().unwrap().parse::<usize>().unwrap());
        }
        let expected = source.match_indices('[').filter_map(|(at, _)| {
            let is_box =
                source[at + 1..].chars().nth(1) == Some(']') && !source[..at].ends_with('[');
            is_box.then_some(at + 1)
        });
        assert_eq!(marks, expected.collect::<Vec<_>>(), "{source:?}\n{first}");
        let boxes = first.matches("task-list-item-checkbox").count();
        assert_eq!(boxes, marks.len(), "{source:?}");
        // Nothing else is different, and the page in one text has none.
        let without = |html: &str| -> String {
            let mut parts = html.split(" data-ns-mark=\"");
            let mut text = parts.next().unwrap().to_string();
            parts.for_each(|it| text += it.split_once('"').unwrap().1);
            text
        };
        let text = vault.text(source, Options::default());
        // But for that of the note, which only goes in parts.
        let of_note = " data-ns-mark=\"00000000000000ab 3\"";
        let text = text.replacen(of_note, "", source.matches("data-ns-mark").count());
        assert!(!text.contains("data-ns-"), "{text}");
        if page.len() == 1 {
            assert_eq!(without(first), text);
        }
        for other in &page[1..] {
            assert!(!other.html.contains("data-ns-"), "{other:?}");
        }
    }
    // One in a footnote that is in both lists is there twice.
    let page = &vault.page("a[^1] b^[c[^1]]\n\n[^1]: - [ ] d")[0].html;
    assert_eq!(
        page.matches("data-ns-mark=\"00000000000000ab 26\"").count(),
        2,
        "{page}"
    );
}

/// Whatever the HTML of a note says, in the note itself and in one that it embeds.
/// The app adds a proof to each address, so that nobody else can make one.
#[test]
fn addresses_of_files_are_those_of_the_resolver() {
    struct Proofs(Files);
    impl Resolver for Proofs {
        fn file(&self, note: &str, link: &str) -> Option<String> {
            self.0.file(note, link)
        }
        fn address(&self, file: &str) -> Option<String> {
            Some(format!("/file/{file}?k=a+b/c==&t=\"1\""))
        }
    }
    let vault = Proofs(Files::new(["p.png", "s.mp3", "f.mp4", "b.md"]));
    let page = |source: &str| {
        let page = write_parts(
            &parse(source).unwrap(),
            "a.md",
            &Options::default(),
            KEY,
            &vault,
        );
        page.unwrap().parts.remove(0).html
    };
    let good =
        |file: &str, end: &str| format!(" src=\"/file/{file}?k=a+b/c==&amp;t=&quot;1&quot;{end}\"");
    // HTML elsewhere in the note has all of the page looked at again.
    for html in ["", "\n\n<b title=\"x\">x</b>"] {
        for (source, file, end) in [
            ("![[p.png]]", "p.png", ""),
            ("![[s.mp3]]", "s.mp3", ""),
            ("![[f.mp4]]", "f.mp4", "#t=0.001"),
            ("![x](p.png)", "p.png", ""),
            ("![x][r]\n\n[r]: p.png", "p.png", ""),
            ("<img src=\"p.png\">", "p.png", ""),
            ("<audio src=\"s.mp3\"></audio>", "s.mp3", ""),
            ("<video controls src=\"f.mp4\"></video>", "f.mp4", ""),
            (
                "<video controls><source src=\"f.mp4\"></video>",
                "f.mp4",
                "",
            ),
        ] {
            let page = page(&format!("{source}{html}"));
            assert!(page.contains(&good(file, end)), "{source}: {page}");
            assert_eq!(page.matches("k=").count(), 1, "{page}");
        }
        // The reader sees that picture too.
        let video = page(&format!("<video poster=\"p.png\"></video>{html}"));
        let poster = good("p.png", "").replace("src", "poster");
        assert!(video.contains(&poster), "{video}");
        assert_eq!(video.matches("k=").count(), 1, "{video}");
        // What a note writes as an address itself gets no proof.
        for source in [
            "![x](/file/p.png)",
            "<img src=\"/file/p.png\">",
            "<img srcset=\"p.png 2x, /file/p.png 3x\">",
            "<video poster=\"/file/p.png\"></video>",
            "<img data-src=\"p.png\" title=\"p.png\">",
            "[x](p.png) [[p.png]] <a href=\"p.png\">x</a>",
            "![[gone.png]]",
            "![x](p.png?key=own)",
        ] {
            let page = page(&format!("{source}{html}"));
            assert!(!page.contains("k="), "{source}: {page}");
        }
    }
}

/// A poster has the address that an image with the same `src` has, and so no other file and no proof that this one has not.
#[test]
fn posters_have_the_addresses_of_images() {
    struct Proofs(Files);
    impl Resolver for Proofs {
        fn file(&self, note: &str, link: &str) -> Option<String> {
            self.0.file(note, link)
        }
        fn address(&self, file: &str) -> Option<String> {
            // Only what can be sent has one, as in the daemon.
            let is_picture = file.ends_with(".png");
            is_picture.then(|| format!("/file/{file}?k=1"))
        }
        fn text(&self, file: &str, _: usize) -> Option<std::borrow::Cow<'_, str>> {
            (file == "sub/b.md").then(|| "<video poster=\"./q.png\"></video>".into())
        }
    }
    let vault = Proofs(Files::new([
        "p.png",
        "q.png",
        "sub/q.png",
        "sub/b.md",
        "sub/c.txt",
    ]));
    let parts = |source: &str, path: &str| {
        let note = parse(source).unwrap();
        write_parts(&note, path, &Options::default(), KEY, &vault)
            .unwrap()
            .parts
    };
    let address = |html: &str, name: &str| {
        let (_, rest) = html.split_once(&format!(" {name}=\""))?;
        Some(rest.split_once('"')?.0.to_string())
    };
    for (written, note, expected) in [
        ("p.png", "a.md", Some("/file/p.png?k=1")),
        ("q.png", "a.md", Some("/file/q.png?k=1")),
        ("q.png", "sub/b.md", Some("/file/q.png?k=1")),
        ("./q.png", "sub/b.md", Some("/file/sub/q.png?k=1")),
        ("sub/q.png", "a.md", Some("/file/sub/q.png?k=1")),
        // Never out of the vault.
        ("../q.png", "sub/b.md", Some("/file/q.png?k=1")),
        ("../../../gone.png", "sub/b.md", None),
        ("../../etc/passwd", "sub/b.md", None),
        // A folder, a note, and a file that is not sent.
        ("sub", "a.md", None),
        ("sub/", "a.md", None),
        ("sub/b.md", "a.md", None),
        ("sub/c.txt", "a.md", None),
        // The addresses of the daemon, with this vault or another one.
        ("/file/p.png", "a.md", None),
        ("/file/p.png?k=2", "a.md", None),
        ("/api/v/other/file/p.png", "a.md", None),
        ("../other/p2.png", "a.md", None),
        ("obsidian://open?vault=other&file=p.png", "a.md", None),
        ("file:///p.png", "a.md", None),
        ("app://local/p.png", "a.md", None),
        ("javascript:p.png", "a.md", None),
        ("data:image/png,p.png", "a.md", None),
        ("https://example.com/p.png", "a.md", None),
        ("//example.com/p.png", "a.md", None),
    ] {
        let video = parts(&format!("<video poster=\"{written}\"></video>"), note);
        let poster = address(&video[0].html, "poster");
        let proven = poster.as_deref().filter(|it| it.ends_with("?k=1"));
        assert_eq!(proven, expected, "{written} in {note}: {poster:?}");
        // But `data:` is only for images.
        if !written.starts_with("data:") {
            let image = parts(&format!("<img src=\"{written}\">"), note);
            assert_eq!(
                poster,
                address(&image[0].html, "src"),
                "{written} in {note}"
            );
        }
    }
    // In an embedded note it is the file that this note means.
    let parts = parts("![[sub/b]]\n\n<video poster=\"./q.png\"></video>", "a.md");
    let posters: Vec<_> = parts.iter().map(|it| address(&it.html, "poster")).collect();
    let expected = ["/file/q.png?k=1", "/file/sub/q.png?k=1"];
    assert_eq!(posters, expected.map(|it| Some(it.to_string())));
}

#[test]
fn a_note_cannot_have_the_attributes() {
    let source = "<b data-ns-part=\"00000000000000ab 1\" DATA-NS-MARK='00000000000000ab 1' data-ns-at=1 data-nsx=2 data-ns->a</b>";
    let vault = Vault::new(&[("a.md", ""), ("b.md", source)]);
    let page = vault.page(&format!("{source} ![[b]]"));
    let cleaned = "<b data-nsx=\"2\">a</b>";
    assert!(page[0].html.contains(cleaned));
    assert_eq!(page[0].html.matches("data-ns-").count(), 1, "{page:?}");
    assert_eq!(page[1].html, format!("<p dir=\"auto\">{cleaned}</p>"));
    // In one text nothing of the writer has such a name, and so a note can.
    assert_eq!(
        vault.text("<i data-ns-a=x>y</i>", Options::default()),
        "<p dir=\"auto\"><i data-ns-a=\"x\">y</i></p>"
    );
    let html = vault.text("![[b]]", Options::default());
    let kept = "<b data-ns-part=\"00000000000000ab 1\" data-ns-mark=\"00000000000000ab 1\" data-ns-at=\"1\" data-nsx=\"2\" data-ns-=\"\">a</b>";
    assert!(
        html.contains(&format!("<p dir=\"auto\">{kept}</p>")),
        "{html}"
    );
    // Nor in a name or a text of its own.
    let page = vault.page("![[b|x\" data-ns-part=\"1]] `data-ns-part=\"1\"`");
    assert!(
        page[0]
            .html
            .contains("alt=\"x&quot; data-ns-part=&quot;1\"")
    );
}

fn length(page: &Page) -> usize {
    let parts = page.parts.iter();
    parts
        .map(|it| it.file.len() + it.frame.len() + it.html.len())
        .sum()
}

/// On each way that a text of a note can go into a part.
#[test]
fn no_part_has_an_attribute_of_a_note() {
    const NAME: &str = "<b data-ns-part='00000000000000ab 1'>";
    const HTML: &str =
        "<b data-ns-part='00000000000000ab 1' data-ns-mark='00000000000000ab 3'>x</b>";
    let of = |text: &str| text.replace("HTML", HTML);
    let zip = format!("{NAME}.zip");
    let vault = Vault::new(&[
        ("a.md", ""),
        ("b.md", &of("HTML ![[c]]")),
        (
            "c.md",
            &of("<table><tr><td>HTML</table>\n\n# d\n\nHTML\n\n- HTML ^e"),
        ),
        ("f.md", &of("|HTML|\n|-|")),
        ("g.md", "![[b]]"),
        ("<b data-ns-part='00000000000000ab 1'>.md", HTML),
        ("<b data-ns-part='00000000000000ab 1'>.zip", ""),
        ("<b data-ns-part='00000000000000ab 1'>.canvas", ""),
    ]);
    for (source, own, count) in [
        // The first part, with and without a table, which is cleaned twice.
        ("HTML", 0, 1),
        ("x <table><tr><td>HTML ![[c]]</table>", 1, 2),
        ("- [ ] HTML", 1, 1),
        // One in it, one in that, and parts of a note.
        ("![[c]]", 1, 2),
        ("![[b]]", 2, 3),
        ("![[g]]", 3, 4),
        ("![[c#d]] ![[c#^e]]", 2, 3),
        ("![[f]]", 1, 2),
        (
            "<div>\n\n![[c]]\n\n</div>\n\n[^1]\n\n[^1]: HTML ![[f]]",
            2,
            3,
        ),
        // Titles, cards and names.
        (
            &format!("![[{NAME}]] ![[{zip}]] ![[{NAME}.canvas]] ![[{NAME}x]]"),
            3,
            4,
        ),
        (&format!("[[{NAME}]] #a{NAME} `{NAME}` $${NAME}$$"), 0, 1),
    ] {
        let page = vault.page(&of(source));
        assert_eq!(page.len(), count, "{source}: {page:?}");
        // The writer has double quotes, and a name or a text has them escaped. Those of the notes here are single ones.
        let found = |text: &str| -> usize {
            let names = ["part", "mark"].map(|it| format!(" data-ns-{it}=\""));
            names.iter().map(|it| text.matches(it).count()).sum()
        };
        let all: usize = page.iter().map(|it| found(&it.html)).sum();
        assert_eq!(all, own, "{source}: {page:?}");
        assert!(
            page.iter().all(|it| found(&it.frame) == 0),
            "{source}: {page:?}"
        );
    }
}

/// All parts together are as long as a page may be, to the byte.
#[test]
fn parts_share_the_length() {
    let big = "word ".repeat(20_000);
    let vault = Vault::new(&[
        ("a.md", ""),
        ("big.md", &big),
        ("b.md", "small <i>x"),
        ("c.md", "![[big]] c"),
    ]);
    let with = |source: &str, most_html: usize| {
        let options = Options {
            most_html,
            ..Options::default()
        };
        vault.page_with(source, options)
    };
    let files = |page: Page| -> Vec<String> { page.parts.into_iter().map(|it| it.file).collect() };
    let source = "![[b]] ![[c]] ![[b]]";
    // More than half of the page is not for embedded notes. None comes after that, or each would be tried.
    assert_eq!(
        files(with(source, 300_000).unwrap()),
        ["a.md", "b.md", "c.md", "big.md", "b.md"]
    );
    let page = with(source, 150_000).unwrap();
    for (number, name) in [(3, "big.md"), (4, "b.md")] {
        let card = &page.parts[number];
        assert!(card.frame.ends_with(&format!("</span> {name}</div>")) && card.html.is_empty());
    }
    assert_eq!(files(page), ["a.md", "b.md", "c.md", "big.md", "b.md"]);
    // Of the page itself.
    for source in ["![[b]] x", "![[c]] ![[b]] x <b>", &format!("![[b]] {big}")] {
        let whole = with(source, usize::MAX).unwrap();
        let (mut fits, mut is_less) = (0, 0);
        for most in (length(&whole).saturating_sub(300)..).take(600) {
            match with(source, most) {
                Ok(page) => {
                    assert!(length(&page) <= most);
                    fits += usize::from(page == whole);
                    is_less += usize::from(page != whole);
                }
                Err(refusal) => assert_eq!(refusal, Refusal::TooMuchHtml),
            }
        }
        assert!(fits + is_less > 0, "{fits} {is_less}");
    }
    assert_eq!(with(&big, 1000), Err(Refusal::TooMuchHtml));
    assert_eq!(with("", 3), Err(Refusal::TooMuchHtml));
    assert_eq!(with("", 4).map(|it| it.parts.len()), Ok(1));
}

/// What is a card then costs nothing more.
#[test]
fn there_are_not_too_many_parts() {
    let vault = Vault::new(&[("a.md", ""), ("b.md", "b"), ("c.md", "![[b]]![[b]]![[b]]")]);
    let page = vault.page(&"![[b]]\n".repeat(MOST_PARTS + 100));
    assert_eq!(page.len(), MOST_PARTS);
    assert_eq!(page[0].html.matches("data-ns-part").count(), MOST_PARTS - 1);
    // The others have no `div`, or they would end their paragraph.
    assert_eq!(page[0].html.matches("mod-generic").count(), 101);
    assert!(!page[0].html.contains("<div"));
    assert_eq!(*vault.asked.borrow(), MOST_PARTS - 1);
    // Also if the last ones are in others.
    let page = vault.page(&"![[c]]\n".repeat(MOST_PARTS));
    assert_eq!(page.len(), MOST_PARTS);
    let count = |name: &str| -> usize {
        let parts = page.iter();
        parts.map(|it| it.html.matches(name).count()).sum()
    };
    assert_eq!(count("data-ns-part"), MOST_PARTS - 1);
    // Those in a note that does not fit do not count.
    let text = format!(
        "{}{}",
        "![[b]]\n".repeat(MOST_PARTS - 10),
        "word ".repeat(1_000_000)
    );
    let vault = Vault::new(&[("a.md", ""), ("b.md", "b"), ("c.md", &text)]);
    let options = Options {
        most_html: 8_000_000,
        ..Options::default()
    };
    let page = vault
        .page_with(&"![[c]]\n".repeat(100), options)
        .unwrap()
        .parts;
    assert_eq!(page.len(), 101);
    assert!(page[100].frame.ends_with(" c.md</div>"));
}

/// As for a page in one text, and with all that can be asked for. Nothing takes more if the note is deeper.
#[test]
fn little_stack_is_needed() {
    let text = "> [!note] ![[a]] *b*\n> - ![[a#^c]] d ^c\n\n|![[a]]|\n|-|\n\ne[^1]\n\n[^1]: ![[a]]";
    let around = |start: &str, count: usize, end: &str| {
        let (start, end) = (start.repeat(count), end.repeat(count));
        format!("{start}rocket{end}\n\n![[a]]\n\n# a\n")
    };
    let mut texts = vec![(text.to_string(), 100)];
    for count in [99, 101, 199, 201, 2_000] {
        texts.extend(
            [
                around("> ", count, ""),
                around("- ", count, ""),
                around("> - ", count / 2, ""),
                around("*a ", count, " a*"),
                around("^[a ", count, "]"),
                around("[", count, "](x)"),
                around("<div>", count, "</div>"),
                around("<b><i>", count, ""),
                around("<ul><li><table><td>", count, ""),
                around("> - *a <div>", count / 2, ""),
            ]
            .map(|text| (text, 1)),
        );
    }
    let run = move || {
        for (text, least) in &texts {
            let vault = Vault::new(&[("a.md", "")]);
            let asked = Asked {
                at: text.find("rocket").map(At::Byte),
                has_headings: true,
            };
            let note = parse(text).unwrap();
            let page = write_parts_for(&note, "a.md", &Options::default(), KEY, &vault, asked);
            assert!(page.unwrap().parts.len() >= *least);
        }
    };
    let thread = std::thread::Builder::new().stack_size(64 << 10);
    thread.spawn(run).unwrap().join().unwrap();
}

/// Where the stack is when the writer asks for a file, which it does in each of the notes that are in one another.
#[derive(Default)]
struct Deep(RefCell<Vec<usize>>);

#[inline(never)]
fn stack() -> usize {
    let here = 0_u8;
    std::ptr::from_ref(std::hint::black_box(&here)).addr()
}

impl Resolver for Deep {
    fn file(&self, _: &str, _: &str) -> Option<String> {
        self.0.borrow_mut().push(stack());
        Some("a.md".to_string())
    }

    fn text(&self, _: &str, _: usize) -> Option<Cow<'_, str>> {
        None
    }
}

/// How much of a small stack is left depends on the computer, so the one above can end well on one and not on another one. This is the
/// same everywhere.
#[test]
fn notes_in_one_another_take_little_stack() {
    let note = parse("> [!note] a\n> - ![[a]]").unwrap();
    let vault = Deep::default();
    let start = stack();
    let asked = Asked {
        at: Some(At::Byte(10)),
        has_headings: true,
    };
    write_parts_for(&note, "a.md", &Options::default(), KEY, &vault, asked).unwrap();
    let all: Vec<_> = vault.0.borrow().iter().map(|it| start - it).collect();
    // The page, and five notes. Without optimization it is 24,480 bytes, with 4,000 for each note. To read the innermost note takes 24,000 more.
    assert_eq!(all.len(), 6);
    assert!(all[5] < 28 << 10, "{all:?}");
    let most = all.windows(2).map(|it| it[1] - it[0]).max();
    assert!(most < Some(4_500), "{all:?}");
}

/// The page in one text. That is only the same as long as no note has HTML.
fn joined(parts: &[Part], number: usize) -> String {
    let mut text = String::new();
    let mut rest = parts[number].html.as_str();
    while let Some((before, behind)) = rest.split_once(" data-ns-part=\"00000000000000ab ") {
        let (number, behind) = behind.split_once("\">").unwrap();
        let number: usize = number.parse().unwrap();
        let Part { frame, html, .. } = &parts[number];
        if frame.contains("mod-generic") || !frame.contains("markdown-preview-view") {
            assert_eq!(html, "");
            text += &format!("{before}>{frame}");
            rest = behind;
            continue;
        }
        let (start, end) = frame.split_once("</div></div>").unwrap();
        assert!(start.contains("</div><div") && end.is_empty());
        text += &format!("{before}>{start}{}</div></div>", joined(parts, number));
        rest = behind;
    }
    text + rest
}

/// Nothing of the text is lost, and each part is in the right place.
#[test]
fn the_parts_make_the_page() {
    const PIECES: [&str; 26] = [
        "![[d.zip]]",
        "![[e.canvas]]",
        "![[b]]",
        "![[a]]",
        "![[c]]",
        "![[b#c]]",
        "![[#^d]]",
        "[^1]",
        "\n[^1]: ",
        "^[",
        "]",
        "\n\n",
        "\n",
        "\n# c\n",
        " ^d\n",
        "\n- ",
        "\n- [ ] ",
        "\n> ",
        "\n> [!n] ",
        "|",
        "\n|-|-|\n",
        "\u{5d0}",
        "*",
        "`",
        "[",
        "](x)",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut count = 0;
    for _ in 0..if cfg!(debug_assertions) {
        2_000
    } else {
        20_000
    } {
        let mut text = || -> String { (0..next(14)).map(|_| PIECES[next(PIECES.len())]).collect() };
        let (of_a, of_b, of_c) = (text(), text(), text());
        let vault = Vault::new(&[
            ("a.md", ""),
            ("b.md", &of_b),
            ("c.md", &of_c),
            ("d.zip", ""),
            ("e.canvas", ""),
        ]);
        let whole = vault.text(&of_a, Options::default());
        let mut page = vault.page(&of_a);
        // The page in one text goes on.
        if page.len() == MOST_PARTS {
            continue;
        }
        count += page.len() - 1;
        let marks = page[0].html.split(" data-ns-mark=\"");
        page[0].html = marks
            .enumerate()
            .map(|(at, it)| {
                if at == 0 {
                    it
                } else {
                    it.split_once('"').unwrap().1
                }
            })
            .collect();
        let joined = joined(&page, 0);
        let at = joined
            .bytes()
            .zip(whole.bytes())
            .take_while(|(a, b)| a == b);
        let at = at.count().saturating_sub(100);
        let (ours, theirs) = (joined.get(at..), whole.get(at..));
        assert!(
            joined == whole,
            "{of_a:?} {of_b:?} {of_c:?}\n{ours:?}\n{theirs:?}"
        );
    }
    assert!(count > 1_000, "{count}");
}

/// The page with the place, and what is there without it.
fn at(source: &str, name: &str) -> String {
    let vault = Vault::new(&[("b.md", "# One\n\ntext ^id\n")]);
    let note = parse(source).unwrap();
    let options = Options::default();
    let page = write_parts_at(&note, "a.md", &options, KEY, &vault, Some(name)).unwrap();
    let mark = " data-ns-at=\"00000000000000ab\"";
    let plain = vault.page(source);
    for (number, (part, plain)) in page.parts.iter().zip(&plain).enumerate() {
        let html = part
            .html
            .replace("<span data-ns-at=\"00000000000000ab\"></span>", "");
        assert_eq!(html.replace(mark, ""), plain.html, "{source:?}");
        assert!(number == 0 || !part.html.contains("data-ns-at"));
    }
    assert_eq!(page.parts.len(), plain.len());
    let html = &page.parts[0].html;
    assert!(html.matches(mark).count() < 2, "{html}");
    let Some(place) = html.find(mark) else {
        return String::new();
    };
    let start = html[..place].rfind('<').unwrap();
    let text = &html[start..];
    // The tag without the place, and the start of what is in it.
    let text = text.replacen(mark, "", 1);
    text.chars().take(60).collect::<String>().replace('\n', "~")
}

#[test]
fn the_place_of_a_link_is_marked() {
    let note = "# One\n\ntext\n\n## Two\n\n### Deep\n\n## two?\n\n### Deep\n\n> # In a quote\n";
    for (name, starts) in [
        ("One", "<h1 data-heading=\"One\""),
        ("one", "<h1 data-heading=\"One\""),
        ("Two", "<h2 data-heading=\"Two\""),
        ("One#Two", "<h2 data-heading=\"Two\""),
        ("Deep", "<h3 data-heading=\"Deep\""),
        ("In a quote", ""),
        ("Three", ""),
        ("", ""),
        ("#", ""),
        ("^one", ""),
    ] {
        let found = at(note, name);
        assert!(found.starts_with(starts), "{name}: {found}");
        assert_eq!(found.is_empty(), starts.is_empty(), "{name}: {found}");
    }
    // The first of two, and the second behind another one.
    let two = "# A\n\n## X\n\none\n\n# B\n\n## X\n\ntwo\n";
    assert!(
        at(two, "X").contains("~<p dir=\"auto\">one"),
        "{}",
        at(two, "X")
    );
    assert!(at(two, "B#X").contains("~<p dir=\"auto\">two"));
}

/// It was looked at again for each heading, which took minutes here.
#[test]
fn a_long_name_is_read_once() {
    let note: String = (0..20_000).map(|it| format!("# a {it}\n")).collect();
    let start = std::time::Instant::now();
    assert_eq!(at(&note, &"a".repeat(1 << 20)), "");
    assert_eq!(at(&note, &format!("a 9#{}", "b ".repeat(1 << 19))), "");
    assert!(!at(&note, "A  19999").is_empty());
    let seconds = start.elapsed().as_secs();
    assert!(seconds < 60, "{seconds}");
}

/// Of each kind of block.
#[test]
fn the_place_of_a_block_is_marked() {
    for (block, starts) in [
        ("text ^id", "<p dir=\"auto\">text"),
        ("- a\n- b ^id\n- c", "<li dir=\"auto\">b"),
        ("- a\n\n- b ^id\n\n- c", "<li dir=\"auto\">"),
        ("- [ ] a ^id", "<li class=\"task-list-item\""),
        ("- a\n- b\n\n^id", "<ul>"),
        ("3. a\n4. b\n\n^id", "<ol start=\"3\""),
        ("> a\n\n^id", "<blockquote dir=\"auto\">"),
        ("> [!note] a\n> b\n\n^id", "<div class=\"callout\""),
        ("|a|\n|-|\n|b|\n\n^id", "<table>"),
        ("```\na\n```\n\n^id", "<pre><code>"),
        ("```js\na\n```\n\n^id", "<pre class=\"language-js\">"),
        ("```c++\na\n```\n\n^id", "<pre class=\"language-none\">"),
        ("```mermaid\na\n```\n\n^id", "<div class=\"mermaid"),
        ("$$\na\n$$\n\n^id", "<div class=\"math math-block"),
        ("---\n\n^id", "<hr>"),
        ("<div>a</div>\n\n^id", "<span></span>"),
        // Its text is an embedded note, whose own place does not count.
        ("![[b]] ^id", "<p dir=\"auto\"><span class=\"internal-embed"),
        ("a\n\n![[b]]", ""),
        ("%%a%%\n\n^id", "<p dir=\"auto\"></p>"),
        ("a[^1]\n\n[^1]: b ^id", ""),
    ] {
        let source = format!("before\n\n{block}\n\nafter\n");
        let found = at(&source, "^id");
        assert!(found.starts_with(starts), "{block}: {found}");
        assert_eq!(found.is_empty(), starts.is_empty(), "{block}: {found}");
        assert_eq!(at(&source, "^ID"), found);
    }
    // Behind two byte order marks and in a list, where Obsidian says another place than the true one.
    let found = at("\u{feff}\u{feff}- - a ^id\n  - b\n", "^id");
    assert!(found.starts_with("<li dir=\"auto\">a"), "{found}");
}

/// Whatever HTML is around the place, the rest of the page stays the same, which [`at`] looks at.
#[test]
fn a_place_changes_nothing_else() {
    for note in [
        "<!-- a -->\n\n^id\n\n|a|\n|-|\n|b|",
        " <!-- a -->\n\n^id\n\n|a|\n|-|\n|b|",
        "<table><tr><td>a</td></tr></table>\n\n^id",
        "<div>\n\n<table><tr><td>a</td></tr></table>\n\n^id",
    ] {
        assert!(!at(note, "^id").is_empty(), "{note:?}");
    }
    const PIECES: [&str; 48] = [
        "![[b]]",
        "$a$",
        ">",
        "\"",
        "\n\n^id\n\n",
        "\n\n^id\n\n",
        "\n\n^id\n\n",
        " ^id\n\n",
        "\n\n",
        "\n\n",
        "\n",
        " ",
        "a",
        "&",
        "lt;",
        "\u{5d0}",
        "- ",
        "> ",
        "# ",
        "|a|\n|-|\n|b|",
        "```js\na\n```",
        "%%a%%",
        "<!-- a -->",
        "<!--",
        "-->",
        "<div>",
        "<div>",
        "</div>",
        "<p>",
        "</p>",
        "<b>",
        "</b>",
        "<a href=x>",
        "<table>",
        "<table><tr><td>",
        "<tr>",
        "<td>",
        "</table>",
        "<table><tr><td>a</td></tr></table>",
        "<pre>",
        "<code class=language-js>",
        "</code>",
        "<select>",
        "</select>",
        "<textarea>",
        "<style>",
        "</style>",
        "<svg>",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut count = 0;
    for _ in 0..if cfg!(debug_assertions) {
        20_000
    } else {
        400_000
    } {
        let note: String = (0..next(12)).map(|_| PIECES[next(PIECES.len())]).collect();
        count += usize::from(!at(&note, "^id").is_empty());
    }
    assert!(count > 4_000, "{count}");
}

#[test]
fn a_note_cannot_have_the_mark_of_a_place() {
    let vault = Vault::new(&[]);
    let source = "<p data-ns-at=\"00000000000000ab\" data-x=\"1\">a</p>\n\n# One\n";
    let page = vault.page(source);
    assert!(page[0].html.contains("data-x"), "{}", page[0].html);
    assert!(!page[0].html.contains("data-ns-at"));
}

/// With or without parts, in an embedded note a comment before a table is something beside it.
#[test]
fn a_table_behind_a_comment_in_an_embedded_note() {
    let table = "|a|\n|-|\n|b|";
    let vault = Vault::new(&[("b.md", &format!("<!-- c -->\n{table}"))]);
    let page = vault.page("![[b]]");
    assert!(page[1].html.contains("<td>b</td>"), "{page:?}");
    let page = vault.text("![[b]]", Options::default());
    assert!(page.contains("<td>b</td>"), "{page}");
}

fn asked(source: &str, asked: Asked) -> Page {
    let vault = Vault::new(&[("b.md", "# Inner\n\nrocket\n")]);
    let note = parse(source).unwrap();
    write_parts_for(&note, "a.md", &Options::default(), KEY, &vault, asked).unwrap()
}

#[test]
fn the_headings_are_listed_as_they_are_shown() {
    let source = "---\na: b\n---\n# One *two* `a  b` $x$ ==c== [[b|link]] [d](e) \\* &amp; %%no%% <b>f</b>\n\n\
        One\n===\n\n## Same\n\n## Same\n\n> # Quote #tag\n\n- # Item\n\n> [!note]- T\n> ## Callout\n\n\
        ![[b]]\n\n<h2>html</h2>\n\n#\n\n```\n# code\n```\n\na[^1]\n\n[^1]: # Foot\n\n# [[b#c]]\n";
    let page = asked(
        source,
        Asked {
            has_headings: true,
            ..Asked::default()
        },
    );
    let found: Vec<_> = page
        .headings
        .iter()
        .map(|it| (it.level, it.text.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            (1, "One two a  b x c link d * &  f"),
            (1, "One"),
            (2, "Same"),
            (2, "Same"),
            (1, "Quote #tag"),
            (1, "Item"),
            (2, "Callout"),
            (1, ""),
            (1, "Foot"),
            (1, "b > c"),
        ]
    );
    let mut html = page.parts[0].html.clone();
    for heading in &page.headings {
        let mark = format!(" data-ns-heading=\"00000000000000ab {}\"", heading.start);
        assert!(html.contains(&mark), "{heading:?}");
        html = html.replace(&mark, "");
        assert!(source.is_char_boundary(heading.start));
    }
    // All else is the same, and embedded notes have none.
    let plain = asked(source, Asked::default());
    assert_eq!(html, plain.parts[0].html);
    assert_eq!(page.parts[1..], plain.parts[1..]);
    assert!(plain.headings.is_empty());
}

#[test]
fn many_and_long_headings_have_a_limit() {
    let source = format!("# {}\n\n{}", "ä".repeat(5_000), "# a\n".repeat(12_000));
    let page = asked(
        &source,
        Asked {
            has_headings: true,
            ..Asked::default()
        },
    );
    assert_eq!(page.headings.len(), MOST_HEADINGS);
    assert_eq!(page.headings[0].text, "ä".repeat(LONGEST_HEADING / 2));
}

/// The start of the element for the first `rocket`, and how much text is before it there.
fn hit(source: &str) -> (String, Option<usize>) {
    let at = source.find("rocket").unwrap();
    let page = asked(
        source,
        Asked {
            at: Some(At::Byte(at)),
            has_headings: false,
        },
    );
    assert_eq!(page.at, Some(at));
    let plain = asked(source, Asked::default());
    let mark = " data-ns-at=\"00000000000000ab\"";
    let html = &page.parts[0].html;
    let without = html.replace("<span data-ns-at=\"00000000000000ab\"></span>", "");
    assert_eq!(without.replace(mark, ""), plain.parts[0].html, "{source:?}");
    let tag = html.split_once(mark).map(|(before, _)| {
        let (_, tag) = before.rsplit_once('<').unwrap();
        tag.to_string()
    });
    (tag.unwrap_or_default(), page.before)
}

#[test]
fn a_place_in_the_text_is_found() {
    for (source, tag, before) in [
        ("a rocket", "p", Some(2)),
        (
            "one\n\ntwo\n\n*x* 😀 &amp; \\* a rocket\n\nb",
            "p",
            Some(11),
        ),
        ("one\ntwo rocket", "p", Some(8)),
        ("# a rocket", "h1", Some(2)),
        ("> [!note]- T\n> a\n>\n> b rocket", "p", Some(2)),
        ("> [!note]- a rocket\n> b", "div", Some(2)),
        ("- a\n- b\n  - [ ] c rocket", "li", Some(2)),
        ("|a|b|\n|-|-|\n|c|d rocket|", "table", Some(15)),
        ("```js\nlet a;\nrocket()\n```", "pre", Some(7)),
        ("```\na\u{a0}<b>\nrocket\n```", "pre", Some(6)),
        ("    a\n    rocket", "pre", Some(2)),
        ("a `b rocket`", "p", Some(4)),
        ("$$\na rocket\n$$", "div", Some(2)),
        ("a [[b|my rocket]]", "p", Some(5)),
        ("a #rocket", "p", Some(3)),
        ("a [[b#rocket]]", "p", Some(6)),
        ("a [[ro#ro#rocket]]", "p", Some(12)),
        ("a [[b# c # rocket]] b", "p", Some(13)),
        ("a [[b#rocket|c]]", "p", None),
        ("a [[rocket|b]]", "p", None),
        ("a <b title='>'>x</b> rocket", "p", Some(4)),
        ("a[^1]\n\nb\n\n[^1]: c rocket", "p", Some(2)),
        // In what the page does not show: the block before it or around it.
        ("a\n\nb %%rocket%% c", "p", None),
        ("a\n\n%%\nrocket\n%%\n\nb", "p", None),
        ("a [b](rocket)", "p", None),
        ("a\n\n[b]: rocket\n", "p", None),
        ("%%rocket%%", "p", None),
        // From the start of the page, as no element has the place.
        ("---\na: rocket\n---\n\nb", "", Some(3)),
        // Not in the note that is embedded.
        ("![[b]]\n\nrocket", "p", Some(0)),
        ("a\n\n<div>b <i>rocket</i></div>", "span", Some(2)),
        ("a\n\n<!-- rocket -->\n\nb", "span", None),
    ] {
        assert_eq!(hit(source), (tag.to_string(), before), "{source:?}");
    }
}

/// Where the length in the note is another one than on the page.
#[test]
fn the_text_before_a_place_counts_as_it_is_shown() {
    let entities = "&#65;".repeat(20);
    let mut wrong = Vec::new();
    for (source, tag, before) in [
        (
            format!("<p>{entities}rocket then rocket</p>"),
            "span",
            Some(20),
        ),
        (format!("{entities}rocket"), "p", Some(20)),
        // Without a `;`, one that is none, one of two characters, and one that makes one again.
        ("<p>&amp &#x1F600 &nbspx rocket</p>".into(), "span", Some(8)),
        ("<p>&nix; &a rocket</p>".into(), "span", Some(9)),
        (
            "<p>&fjlig; &NotEqualTilde; rocket</p>".into(),
            "span",
            Some(6),
        ),
        ("<p>&amp;lt; rocket</p>".into(), "span", Some(5)),
        ("<p>&<x>lt;</x> rocket</p>".into(), "span", Some(5)),
        ("<p>&#0; &#128; rocket</p>".into(), "span", Some(4)),
        // It is a part of the name in the note, but on the page it is behind an `&`.
        ("<p>&rocket</p>".into(), "span", Some(1)),
        ("<p>&notinrocket</p>".into(), "span", Some(3)),
        // In a character reference, which is not shown.
        ("<p>a &rocket; b</p>".into(), "span", Some(3)),
        // Code with colours is read again.
        (
            "<pre><code class=\"language-js\">\n&#13;\r\na<b>&amp;</b> rocket</code></pre>".into(),
            "span",
            Some(5),
        ),
        // Signs of two units, and one that is made of several.
        (
            "<p>\u{1f600}\u{1f469}\u{200d}\u{1f680} rocket</p>".into(),
            "span",
            Some(8),
        ),
        // Line endings.
        ("<p>a\r\nb\r\nrocket</p>".into(), "span", Some(4)),
        ("a\r\nb rocket".into(), "p", Some(4)),
        ("<pre>\nab\nrocket</pre>".into(), "span", Some(3)),
        ("<pre>\r\nab\r\nrocket</pre>".into(), "span", Some(3)),
        ("<pre>&#10;ab rocket</pre>".into(), "span", Some(3)),
        ("<pre>&#13;ab rocket</pre>".into(), "span", Some(4)),
        ("<textarea>\na</textarea>rocket".into(), "span", Some(1)),
        // What is not on the page, or has another tag there.
        (
            "<p>a<!-- <b>x</b> & -->b rocket</p>".into(),
            "span",
            Some(3),
        ),
        ("<p>a<!-- > -->b rocket</p>".into(), "span", Some(3)),
        (
            "<div><style>p > a { }</style>b rocket</div>".into(),
            "span",
            Some(2),
        ),
        (
            "<div><script>'<p>'</script>b rocket</div>".into(),
            "span",
            Some(2),
        ),
        (
            "<p>a<x-y title=\"a > b\">b</x-y> rocket</p>".into(),
            "span",
            Some(3),
        ),
        ("<p title='&#65;>'>a\0b rocket</p>".into(), "span", Some(3)),
        ("<p>a < b > c rocket</p>".into(), "span", Some(10)),
        (
            "<p>a<svg><text>xyz</text></svg> rocket</p>".into(),
            "span",
            Some(2),
        ),
        ("<p><b>a<p>b rocket".into(), "span", Some(3)),
        ("a <b title='rocket'>x</b>".into(), "p", None),
        ("a <script>rocket</script>".into(), "p", None),
        ("<div>a <!-- rocket --></div>".into(), "span", None),
        // A browser moves text that is in a table and in none of its cells, and the page has it there.
        (
            "<table><tr><td>a</td><td>rocket</td></tr></table>".into(),
            "span",
            Some(1),
        ),
        (
            "<table>x<tr><td>a</td><td>rocket</td></tr></table>".into(),
            "span",
            Some(2),
        ),
        (
            "<table><tr><td>a</td><td>rocket</td></tr>x</table>".into(),
            "span",
            Some(2),
        ),
        (
            "<table><tr><td>a</td></tr>rocket</table>".into(),
            "span",
            Some(0),
        ),
        (
            "<table><tr><td>rocket</td></tr><textarea>x</textarea></table>".into(),
            "span",
            Some(1),
        ),
        (
            "<table><tr><td>rocket</td></tr> < </table>".into(),
            "span",
            Some(3),
        ),
        ("<table>x</table><p>rocket</p>".into(), "span", Some(1)),
        (
            "a <table><tr><td>b</td></tr>c rocket</table>".into(),
            "p",
            Some(4),
        ),
        (
            "<table><tr><td>a</td></tr>b &amp rocket d<tr><td>e</td></tr></table>".into(),
            "span",
            Some(4),
        ),
        (
            "<table><tr><td>a</td></tr>b< rocket<tr><td>c</td></tr></table>".into(),
            "span",
            Some(3),
        ),
        (
            "<table><tr><td>a</td></tr><x-y> <x-y>b</x-y> </x-y><tr><td>rocket</td></tr></table>"
                .into(),
            "span",
            Some(4),
        ),
        (
            // White space in an element that goes before the table goes with it, and so does the element with the place.
            "<table>a<caption>rocket</caption><b> </b></table>".into(),
            "span",
            Some(2),
        ),
        (
            "<table><i>\n\nb</i> <tr><td>rocket</table>".into(),
            "p",
            Some(2),
        ),
        (
            "<table><caption>a rocket</caption>b</table>".into(),
            "span",
            Some(3),
        ),
        (
            "<table>b<caption>a</caption><tr><td>c</td></tr>rocket</table>".into(),
            "span",
            Some(1),
        ),
        (
            "<table><tr><td>a</td></tr>rocket<b>x</b></table>".into(),
            "span",
            Some(0),
        ),
        // In the cell of another table.
        (
            "<table><tr><td>a<table><tr><td>b</td></tr>rocket</table></td></tr></table>".into(),
            "span",
            Some(1),
        ),
        (
            "<table><tr><td>a<table><tr><td>rocket</td></tr>b</table></td></tr></table>".into(),
            "span",
            Some(2),
        ),
        (
            "<table>c<tr><td>a<table><tr><td>rocket</td></tr>b</table></td></tr></table>".into(),
            "span",
            Some(3),
        ),
        // Elements move before the table too.
        (
            "<table><b>a</b>rocket<tr><td>b</td></tr></table>".into(),
            "span",
            Some(1),
        ),
        (
            "<table><tr><td>rocket</td></tr><b>a</b> b</table>".into(),
            "span",
            Some(3),
        ),
        (
            "<table><tr><td>rocket</td></tr><b>a</b><tr><x-y> </x-y></tr></table>".into(),
            "span",
            Some(2),
        ),
        (
            "<table><b>a</b>c<tr><td>b<table>d<tr><td>rocket</td></tr></table></td></tr></table>"
                .into(),
            "span",
            Some(4),
        ),
        (
            "<table><tr><td>rocket</td></tr><b></b><x-y> </x-y></table>".into(),
            "span",
            Some(1),
        ),
        // This would end the heading around the table if it were before it. So it stays, and all behind it, and the browser has another order.
        (
            "<h1><table><h2>a</h2>b<tr><td>rocket</td></tr></table></h1>".into(),
            "span",
            None,
        ),
        // The element of the place is in a value, so it counts from the start of the page. A cell that starts within the tag of another one, and quotation marks without an end.
        (
            "<table><tr><td<b>a rocket</td></tr></table>".into(),
            "span",
            Some(2),
        ),
        ("<p>a</p><p title=\"b\n\nc rocket".into(), "", Some(3)),
        ("<p title=\"b\n\nc\">d rocket</p>".into(), "", Some(2)),
        (
            "<div title=\"b\n\n# c\n\nd\">e rocket</div>".into(),
            "p",
            Some(5),
        ),
        (
            "ab\n\n<table><tr>\n\nb rocket\n\n</tr></table>".into(),
            "p",
            Some(2),
        ),
    ] {
        let found = hit(&source);
        if found != (tag.to_string(), before) {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_text_in_a_character_reference_is_not_on_the_page() {
    for source in ["<p>&amp; amp</p>", "&amp; amp", "<p>&ampx amp</p>"] {
        let at = Some(At::Byte(source.find("amp").unwrap()));
        let page = asked(
            source,
            Asked {
                at,
                has_headings: false,
            },
        );
        assert_eq!(page.before, None, "{source:?}");
        assert!(!page.parts[0].html.contains('\0'), "{source:?}");
    }
}

/// The mark is never a text of the page, and a text that looks like it is none.
#[test]
fn a_place_right_behind_a_tag_is_marked_once() {
    const MARK: &str = "data-ns-at=\"00000000000000ab\"";
    let long = format!("a\n\n<p>x {MARK}></span> y</p> a rocket");
    let code = format!("<pre><code class=\"language-js\">x {MARK} rocket</code></pre>");
    for (source, before) in [
        ("a[^1]\n\n[^1]: <!--x--> rocket then rocket\n", 1),
        ("a[^1]\n\n[^1]: <p>x</p> rocket then rocket\n", 2),
        ("a[^1]\n\n[^1]: x\n\n    <!--x--> rocket\n", 1),
        ("- <!--x--> rocket", 1),
        ("- <div>a rocket</div>", 2),
        ("1. a\n2. <div>a rocket</div>", 2),
        ("> <div>a rocket</div>", 2),
        ("> [!note] T\n> <div>a rocket</div>", 2),
        (long.as_str(), 37),
        (code.as_str(), 32),
    ] {
        let page = asked(
            source,
            Asked {
                at: source.find("rocket").map(At::Byte),
                has_headings: false,
            },
        );
        assert_eq!(page.before, Some(before), "{source:?}");
        let html = &page.parts[0].html;
        let span = format!("<span {MARK}></span>");
        assert_eq!(html.matches(&span).count(), 1, "{html}");
        let plain = asked(source, Asked::default());
        assert_eq!(html.replace(&span, ""), plain.parts[0].html);
    }
}

/// Whatever can be asked for changes nothing but the marks, also where a tag of the note goes on into what the writer has marked.
#[test]
fn a_page_is_the_same_with_all_that_is_asked_for() {
    const MARKS: [&str; 4] = ["heading", "mark", "at", "part"];
    let sources = [
        "<td title=\"a\n\n# b\n\nc rocket\">d</td>",
        "<div title=\"a\n\n# b\n\n- [ ] c\n\n# d\n\ne rocket",
        "<div title=\"a\n\n# b\n\n`c` rocket",
        "<div title='a\n\n# b\n\n- [ ] c\n\n# d' lang=x>e rocket</div>",
        "<div title=\"a\n\n# b\" lang=x>c rocket",
        "<div\n\n# b\n\nc>d rocket",
        "<div title=\n\n# b\n\nc>d rocket",
        "<div title=\"a\n\n- [ ] c\n\n# d\" lang=x>e rocket",
        "<div title=\"a\n\n# b\n",
        "<table><tr><td>\n\n# a\n\n</td></tr>b rocket\n\n# c\n\n- [ ] d\n\n</table>",
        "<table><tr>\n\n# a\n\n- [ ] b rocket\n\n<td>c</td></tr></table>",
        "<pre><code class=\"language-js\">a ![[b]] rocket\n\n# c\n\n</code></pre>",
        "<table>a<td<b>![[b]] rocket</table>\n\n# c",
        // A style is written anew from what is left of its value.
        "<div style='c\\6flor: red; /*\n\n# b\n\n- [ ] c\n\n# d\n\n*/ font-size: 2\\65m' lang=x>e rocket</div>",
        "<div style='font-family: \"a\n\n# b\n\n- [ ] c\"; color: r\\65 d'>d rocket</div>",
        "<div style=\"color: r\\65 d; /*\n\n# b\n\n- [ ] c rocket\" lang=x>e",
        // The author typed what looks like a mark.
        "<div title='a\n\n# b data-ns-heading=foo\n\nc'>rocket",
        "<div title='a\n\n# b data-ns-mark=\"foo\" data-ns-heading=\"\n\n- [ ] c'>rocket",
        "<textarea>a\n\n# b data-ns-heading=\"foo\"\n\n- [ ] c rocket",
        "<select><option>a\n\n# b\n\n- [ ] c rocket",
        "<title>a\n\n# b\n\n- [ ] c rocket</title>",
        "<textarea>a\n\n![[b]]\n\n# b rocket",
        "<div title='a\n\n![[b]]\n\n# b'>rocket",
    ];
    for source in sources {
        let without = |html: &str| {
            let mut left = html.replace("<span data-ns-at=\"00000000000000ab\"></span>", "");
            for mark in MARKS {
                let start = format!(" data-ns-{mark}=\"00000000000000ab");
                while let Some(at) = left.find(&start) {
                    let end = at + start.len() + left[at + start.len()..].find('"').unwrap() + 1;
                    left.replace_range(at..end, "");
                }
            }
            left
        };
        let plain = asked(source, Asked::default());
        let vault = Vault::new(&[("b.md", "# Inner\n\nrocket\n")]);
        for at in source.char_indices().map(|(at, _)| at) {
            let page = asked(
                source,
                Asked {
                    at: Some(At::Byte(at)),
                    has_headings: true,
                },
            );
            let html = &page.parts[0].html;
            assert_eq!(
                without(html),
                without(&plain.parts[0].html),
                "{source:?} {at}"
            );
            assert!(!without(html).contains("00000000000000ab"), "{html}");
            assert!(!html.contains('\0'), "{html}");
        }
        if !source.contains("![[") {
            // Neither do the marks that a page in parts always has.
            let whole = vault.text(source, Options::default());
            assert_eq!(without(&plain.parts[0].html), whole, "{source:?}");
        }
    }
}

/// The value of an attribute has all that the author typed, and nothing of the marks.
#[test]
fn a_typed_mark_is_text() {
    for typed in [
        "data-ns-heading=foo",
        "data-ns-mark=foo",
        "data-ns-heading",
        "data-ns-part=\"0 1\"",
        "dir=auto",
        "dir=\"auto\"",
    ] {
        let source = format!("<div title='a\n\n# b {typed}\n\nc'>d");
        let value = format!("&quot;b {}&quot;", typed.replace('"', "&quot;"));
        let html = asked(
            &source,
            Asked {
                at: None,
                has_headings: true,
            },
        )
        .parts[0]
            .html
            .clone();
        assert!(html.contains(&value), "{value}\n{html}");
        assert!(!html.contains("00ab"), "{html}");
    }
}

/// A `<` that is only a sign is written as an entity.
#[test]
fn a_sign_is_found() {
    for (source, before) in [
        ("<p>a < b < c</p>", Some(2)),
        ("<table><tr><td>a</td></tr>b < c < d</table>", Some(2)),
        ("<table><b>x</b><tr><td>a</td></tr>b < c</table>", Some(3)),
        // White space counts that moves with an element, or in a text, and not what stays in the table.
        (
            "<table> <b> x </b> <tr><td>a</td></tr> b < c</table>",
            Some(6),
        ),
        (
            "<table><x> \n</x><tr><td>a</td></tr>\n<!-- d -->< c</table>",
            Some(2),
        ),
        // One heading cannot be in another one on a page, so all of this stays in the table.
        (
            "<h1><table><h2>x</h2><tr><td>a</td></tr>b < c</table>",
            None,
        ),
    ] {
        let at = source.find("< ").map(At::Byte);
        let page = asked(
            source,
            Asked {
                at,
                has_headings: false,
            },
        );
        assert_eq!(page.before, before, "{source:?}");
        assert!(!page.parts[0].html.contains('\0'), "{source:?}");
    }
}

/// Four times as many typed marks take four times as long, and not sixteen times.
#[test]
fn typed_marks_are_read_once() {
    let time = |count: usize| {
        let typed = "\" data-ns-heading=x".repeat(count);
        let source = format!("<div title='a\n\n# b{typed}\n\nc'>d");
        let run = || {
            let started = std::time::Instant::now();
            asked(&source, Asked::default());
            started.elapsed()
        };
        (0..3).map(|_| run()).min().unwrap()
    };
    let is_quadratic = (0..3).all(|_| time(16_000) > time(4_000) * 9);
    assert!(!is_quadratic);
}
