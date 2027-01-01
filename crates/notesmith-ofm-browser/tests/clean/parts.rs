//! A page in parts: each is as safe as a page of its own, and they go together as the app does it, in the tree.

use super::{Notes, PIECES, check_safe, random};
use notesmith_ofm::html::{
    Asked, At, Options, Page, Part, write_copy, write_parts, write_parts_for,
};
use notesmith_ofm::{Files, Resolver, parse};
use notesmith_ofm_browser::{Node, tree};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

const KEY: &str = "00000000000000ab";

pub fn parts(source: &str, path: &str, notes: &[String]) -> Page {
    let note = parse(source).unwrap();
    write_parts(&note, path, &Options::default(), 0xAB, &Notes(notes)).unwrap()
}

/// What `data-ns-part` or `data-ns-mark` says. Nothing but the writer can say it, so it has to have the key.
fn mark(node: &Node, of: &str) -> Option<usize> {
    let Node::Element(_, name, attributes) = node else {
        return None;
    };
    for (attribute, value) in attributes {
        if attribute.starts_with("data-ns-") {
            let element = match attribute.as_str() {
                "data-ns-part" => "span",
                "data-ns-mark" => "input",
                _ => panic!("{node:?}"),
            };
            assert_eq!(name, element, "{node:?}");
            let value = value.strip_prefix(KEY).and_then(|it| it.strip_prefix(' '));
            let value = value.expect("no key").parse().expect("no number");
            if attribute == of {
                return Some(value);
            }
        }
    }
    None
}

fn deeper(node: Node, by: usize) -> Node {
    match node {
        Node::Element(depth, name, attributes) => Node::Element(depth + by, name, attributes),
        Node::Text(depth, text) => Node::Text(depth + by, text),
    }
}

/// The tree of the app, as `plans/viewer-switch.md` says: each part is read alone, and put into its place by its number. `shown` says which are there.
fn together(page: &Page, number: usize, shown: &mut Vec<usize>) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut empty = None;
    for node in tree(&page.parts[number].html) {
        let (Node::Element(depth, ..) | Node::Text(depth, _)) = node;
        // Nothing of a note is in the place of another one.
        assert!(empty.take().is_none_or(|it| depth <= it), "{page:?}");
        let part = mark(&node, "data-ns-part");
        nodes.push(node);
        let Some(part) = part else {
            continue;
        };
        empty = Some(depth);
        assert!(part > number && part < page.parts.len(), "{page:?}");
        assert!(!shown.contains(&part), "{page:?}");
        shown.push(part);
        for of_frame in tree(&page.parts[part].frame) {
            let content = match &of_frame {
                Node::Element(depth, _, attributes) => {
                    let class = attributes.get("class").map_or("", String::as_str);
                    class.starts_with("markdown-preview-view").then_some(*depth)
                }
                Node::Text(..) => None,
            };
            nodes.push(deeper(of_frame, depth + 1));
            if let Some(inner) = content {
                let content = together(page, part, shown).into_iter();
                nodes.extend(content.map(|it| deeper(it, depth + inner + 2)));
            }
        }
    }
    nodes
}

/// The frame is two `div`s beside each other, with the title in the first and one more in the second.
fn check_frame(frame: &str) {
    let found = tree(frame);
    let mut classes = Vec::new();
    for node in &found {
        match node {
            Node::Element(depth, name, attributes) => {
                assert_eq!(name, "div");
                let class = attributes["class"].split(' ').next_back().unwrap();
                classes.push((*depth, class));
            }
            Node::Text(depth, _) => assert_eq!((*depth, classes.len()), (1, 1), "{frame}"),
        }
    }
    assert_eq!(classes[0], (0, "markdown-embed-title"), "{frame}");
    assert_eq!(classes[1], (0, "markdown-embed-content"), "{frame}");
    assert!(classes.len() == 3 && classes[2].0 == 1, "{frame}");
}

/// One box, and no place for a content, so the reader does not look for any.
fn check_card(part: &Part) {
    assert_eq!(part.html, "", "{part:?}");
    check_safe(&part.frame);
    let found = tree(&part.frame);
    let outermost = found
        .iter()
        .filter(|it| matches!(it, Node::Element(0, ..) | Node::Text(0, _)));
    assert_eq!(outermost.count(), 1, "{part:?}");
    assert!(
        matches!(&found[0], Node::Element(0, name, _) if name == "div"),
        "{part:?}"
    );
}

pub fn check_parts(page: &Page) {
    for (number, part) in page.parts.iter().enumerate() {
        check_safe(&part.html);
        let marks = tree(&part.html);
        let marks = marks.iter().filter_map(|it| mark(it, "data-ns-mark"));
        assert!(number == 0 || marks.count() == 0, "{page:?}");
        if number > 0 {
            // The card of a file, or of a note that is too deep, is all in its frame.
            if part.frame.contains("\"markdown-preview-view") {
                check_frame(&part.frame);
            } else {
                check_card(part);
            }
        } else {
            assert_eq!(part.frame, "");
        }
    }
    let mut shown = Vec::new();
    together(page, 0, &mut shown);
    // Also none that nothing asks for.
    shown.sort_unstable();
    let all: Vec<_> = (1..page.parts.len()).collect();
    assert_eq!(shown, all, "{page:?}");
}

/// Without what is another one for each page: the ends of the ids of footnotes, and the numbers of parts and tasks.
pub fn same(part: &Part) -> String {
    let mut text = String::new();
    for (at, piece) in part.html.split(" data-ns-").enumerate() {
        // In a `textarea` that does not end, the tag is text.
        let quotes = ["\"", "&quot;"].into_iter();
        let rest = piece
            .split_once('=')
            .filter(|_| at > 0)
            .and_then(|(_, value)| {
                let mut quoted = quotes.filter_map(|it| value.strip_prefix(it)?.split_once(it));
                quoted.next()
            });
        text += rest.map_or(piece, |(_, rest)| rest);
    }
    let is_digit = |it: char| it.is_ascii_hexdigit() && !it.is_ascii_uppercase();
    let mut result = String::new();
    for (at, piece) in text.split('-').enumerate() {
        let is_end = at > 0 && piece.len() >= 16 && piece.chars().take(16).all(is_digit);
        result += if at > 0 { "-" } else { "" };
        result += if is_end { &piece[16..] } else { piece };
    }
    result
}

/// The copy for other programs, in one text. What is in it, and that nothing gets out of its element: not a note out of the page, and no embedded
/// note out of its `section`.
fn check_copy(source: &str, path: &str, resolver: &dyn Resolver) -> String {
    const ELEMENTS: &str = " a abbr acronym address article aside b bdi bdo big blockquote br caption center cite code col colgroup dd del dfn dir \
        div dl dt em figcaption figure font footer h1 h2 h3 h4 h5 h6 header hgroup hr i img ins kbd li main mark menu nav ol p pre q rp rt ruby \
        s samp section small span strike strong sub sup table tbody td tfoot th thead time tr tt u ul var wbr ";
    const ATTRIBUTES: &str = " align alt bgcolor border cellpadding cellspacing color colspan dir face height href id lang reversed rowspan \
        scope size span src start style title valign value width ";
    let note = parse(source).unwrap();
    let copy = write_copy(&note, path, &Options::default(), resolver, &|_, _| {
        Some(b"GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\0;".to_vec())
    })
    .unwrap();
    let (_, body) = copy.split_once("<body>").unwrap();
    let body = body.strip_suffix("</body>\n</html>").unwrap();
    let mut outermost = 0;
    for node in tree(body) {
        let Node::Element(depth, name, attributes) = &node else {
            assert!(!matches!(node, Node::Text(0, _)), "{copy}");
            continue;
        };
        outermost += usize::from(*depth == 0);
        assert!(ELEMENTS.contains(&format!(" {name} ")), "{node:?}\n{copy}");
        for (attribute, value) in attributes {
            let is_known = ATTRIBUTES.contains(&format!(" {attribute} "));
            assert!(is_known, "{node:?}\n{copy}");
            let address = match attribute.as_str() {
                "href" => ["http://", "https://", "mailto:", "tel:", "sms:", "#fn"].as_slice(),
                "src" => ["http://", "https://", "data:image/"].as_slice(),
                "id" => ["fn-", "fnref-"].as_slice(),
                _ => continue,
            };
            let value = value.to_ascii_lowercase();
            let is_allowed = address.iter().any(|it| value.starts_with(it));
            assert!(
                is_allowed && !value.contains("//vault/"),
                "{node:?}\n{copy}"
            );
        }
    }
    assert_eq!(outermost, 1, "{copy}");
    body.to_string()
}

/// What was the reason for parts: the `div`s of an embedded note are in the paragraph, as in Obsidian.
#[test]
fn an_embedded_note_is_in_its_paragraph() {
    let page = parts("<div>\n\n![[n0]]\n\n</div>\n", "a.md", &["b".into()]);
    check_parts(&page);
    let mut shown = Vec::new();
    let nodes = together(&page, 0, &mut shown);
    assert_eq!(shown, [1]);
    let names: Vec<_> = nodes
        .iter()
        .filter_map(|it| match it {
            Node::Element(depth, name, _) => Some((*depth, name.as_str())),
            Node::Text(depth, text) if !text.trim().is_empty() => Some((*depth, text)),
            Node::Text(..) => None,
        })
        .collect();
    let expected = [
        (0, "div"),
        (1, "p"),
        (2, "span"),
        (3, "div"),
        (4, "n0"),
        (3, "div"),
        (4, "div"),
        (5, "p"),
        (6, "b"),
    ];
    assert_eq!(names, expected);
}

/// A part is the page of its note, whatever is around it, and the page around it is the same whatever the note says.
#[test]
fn parts_do_not_change_one_another() {
    const MORE: [&str; 30] = [
        "<i>",
        "<b><div>",
        "<ul><li>",
        "<li>",
        "<dd>",
        "<a href=x>",
        "<button>",
        "<table><td>",
        "<table>",
        "<h1>",
        "<select>",
        "</select>",
        "<textarea>",
        "</textarea>",
        "<!--",
        "-->",
        "<b title=\"",
        "<svg>",
        "<b><b><b>",
        "</div></div></span>",
        "</p>",
        "</section>",
        "- <u>",
        "> ",
        "a | b\n- | -\n",
        "\n- [ ] ",
        "[^1]",
        "\n[^1]: ",
        "<span data-ns-part=\"00000000000000ab 1\">",
        "<input data-ns-mark='00000000000000ab 1' type=checkbox>",
    ];
    let mut next = random(0xD6E8_FEB8_6659_FD93);
    let mut count = 0;
    for _ in 0..if cfg!(debug_assertions) {
        6_000
    } else {
        100_000
    } {
        let mut text = |embeds: &[&str]| -> String {
            let mut text = String::new();
            for _ in 0..next(9) {
                text += match next(4) {
                    0 | 1 => MORE[next(MORE.len())],
                    2 => PIECES[next(PIECES.len())],
                    _ => embeds[next(embeds.len())],
                };
            }
            text
        };
        let source = text(&[" ![[n0]] ", "![[n1]]", " ![[n2]]\n\n"]);
        let notes = [
            text(&[" ![[n1]] ", "![[n2]]"]),
            text(&["![[n2]]"]),
            text(&["x"]),
        ];
        let page = parts(&source, "a.md", &notes);
        count += page.parts.len() - 1;
        let checked = std::panic::catch_unwind(|| {
            check_parts(&page);
            check_copy(&source, "a.md", &Notes(&notes));
            let others = ["<b>y".into(), String::new(), "</div>".into()];
            assert_eq!(
                same(&page.parts[0]),
                same(&parts(&source, "a.md", &others).parts[0])
            );
            for part in &page.parts[1..] {
                let number: usize = part.file[1..2].parse().unwrap();
                let alone = parts(&notes[number], &part.file, &notes);
                assert_eq!(same(part), same(&alone.parts[0]));
            }
        });
        assert!(checked.is_ok(), "{source:?} {notes:?}");
    }
    assert!(count > 1_000, "{count}");
}

/// The deepest ones are cards.
#[test]
fn parts_of_notes_that_embed_themselves() {
    let mut next = random(0x9E37_79B9_7F4A_7C15);
    let mut cards = 0;
    for _ in 0..if cfg!(debug_assertions) {
        2_000
    } else {
        60_000
    } {
        let mut text = || -> String {
            let embeds = [" ![[n0]] ", "![[n1]]", "\n\n![[n0]]\n\n", "![[n1#a]]"];
            let pieces = (0..next(5)).map(|_| match next(3) {
                0 => PIECES[next(PIECES.len())],
                _ => embeds[next(embeds.len())],
            });
            pieces.collect()
        };
        let (source, notes) = (text(), [text(), text()]);
        let page = parts(&source, "a.md", &notes);
        check_parts(&page);
        let is_card = |part: &&Part| !part.frame.contains("\"markdown-preview-view");
        cards += page.parts[1..].iter().filter(is_card).count();
    }
    assert!(cards > 100, "{cards}");
}

/// The elements that a text says, each with how deep it is: what is between a start tag and its end tag is in it. None if the tags
/// do not match.
fn meant(html: &str) -> Option<Vec<(usize, String)>> {
    const VOID: [&str; 9] = [
        "area", "br", "col", "hr", "img", "input", "source", "track", "wbr",
    ];
    let mut open = Vec::new();
    let mut elements = Vec::new();
    // A `<` and a `>` that are none of a tag are always escaped.
    for tag in html.split('<').skip(1) {
        let (tag, _) = tag.split_once('>')?;
        if let Some(name) = tag.strip_prefix('/') {
            if open.pop() != Some(name) {
                return None;
            }
            continue;
        }
        let (name, _) = tag.split_once(' ').unwrap_or((tag, ""));
        elements.push((open.len(), name.to_string()));
        if !VOID.contains(&name) {
            open.push(name);
        }
    }
    open.is_empty().then_some(elements)
}

/// Whether a browser reads the tree that was meant. Then nothing ended an element too early, as a `div` does with a paragraph, and
/// the tree can be written and read again.
fn is_as_meant(html: &str) -> bool {
    let read = tree(html);
    let elements = read.iter().filter_map(|node| match node {
        Node::Element(depth, name, _) => Some((
            *depth,
            name.strip_prefix("svg:").unwrap_or(name).to_string(),
        )),
        Node::Text(..) => None,
    });
    meant(html).is_some_and(|it| it == elements.collect::<Vec<_>>())
}

/// With HTML that is valid where it is, and any Markdown.
#[test]
fn random_parts_and_copies_are_the_trees_that_were_meant() {
    const VALID: [&str; 28] = [
        " ![[n0]] ",
        "![[n1]]",
        "\n\n![[n2]]\n\n",
        "![[f.zip]]",
        "![[f.canvas]]",
        "![[lost]]",
        "[^1]",
        "\n[^1]: ",
        "^[a ![[n2]]]",
        "\n- [ ] ",
        "\n- ",
        "\n> ",
        "\n> [!n]- ",
        "\na | ![[f.zip]]\n- | -\n",
        "|",
        "*",
        "**",
        "==",
        "$$",
        "`",
        "\n```\n",
        "\n# ",
        "\n\n",
        "<b>x</b>",
        "<span title=\"a\">x<br></span>",
        "\n\n<div>x</div>\n\n",
        "\n\n<div>\n\n![[n1]]\n\n</div>\n\n",
        "\n\n<table><tr><td>x</td></tr></table>\n\n",
    ];
    let mut next = random(0x9E37_79B9_7F4A_7C15);
    let mut count = 0;
    for _ in 0..if cfg!(debug_assertions) {
        3_000
    } else {
        30_000
    } {
        let mut text = || -> String { (0..next(12)).map(|_| VALID[next(VALID.len())]).collect() };
        let source = text();
        let notes = [text(), text(), text()];
        for part in parts(&source, "a.md", &notes).parts {
            count += usize::from(!part.frame.is_empty());
            for html in [&part.html, &part.frame] {
                assert!(is_as_meant(html), "{source:?} {notes:?}\n{html}");
            }
        }
        let copy = check_copy(&source, "a.md", &Notes(&notes));
        assert!(is_as_meant(&copy), "{source:?} {notes:?}\n{copy}");
    }
    assert!(count > 1_000, "{count}");
}

/// A vault of the corpus.
struct Folder {
    files: Files,
    root: PathBuf,
}

impl Resolver for Folder {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.files.file(note, link)
    }

    fn text(&self, file: &str, _: usize) -> Option<Cow<'_, str>> {
        let bytes = std::fs::read(self.root.join(file)).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned().into())
    }
}

fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn each_part_and_copy_is_the_tree_that_was_meant() {
    let corpus =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-fixtures/obsidian-parity/corpus");
    let mut count = 0;
    for vault in std::fs::read_dir(corpus).unwrap() {
        let root = vault.unwrap().path();
        if !root.is_dir() {
            continue;
        }
        let mut paths = Vec::new();
        walk(&root, &mut paths);
        let paths = paths.iter().map(|it| it.strip_prefix(&root).unwrap());
        let paths: Vec<String> = paths
            .map(|it| it.to_str().unwrap().replace('\\', "/"))
            .collect();
        let vault = Folder {
            files: Files::new(paths.iter().map(String::as_str)),
            root,
        };
        for path in paths.iter().filter(|it| it.ends_with(".md")) {
            let source = vault.text(path, 0).unwrap();
            let Ok(note) = parse(&source) else {
                continue;
            };
            let Ok(page) = write_parts(&note, path, &Options::default(), 0xAB, &vault) else {
                continue;
            };
            let copy = check_copy(&source, path, &vault);
            assert!(is_as_meant(&copy), "{path}: {copy}");
            for (number, part) in page.parts.iter().enumerate() {
                for html in [&part.html, &part.frame] {
                    count += 1;
                    assert!(is_as_meant(html), "{path} {number} {}: {html}", part.file);
                }
            }
        }
    }
    assert!(count > 4_000, "{count}");
}

/// How much text a browser has from the element with the place to the first `rocket`.
fn before_the_hit(html: &str) -> Option<usize> {
    let mut nodes = tree(html).into_iter();
    let is_place =
        |node: &Node| matches!(node, Node::Element(_, _, it) if it.contains_key("data-ns-at"));
    // Without it, from the start of the page.
    if html.contains("data-ns-at") {
        nodes.find(is_place)?;
    }
    let texts = nodes.filter_map(|it| match it {
        Node::Text(_, text) => Some(text),
        Node::Element(..) => None,
    });
    let text: String = texts.collect();
    let at = text.find("rocket")?;
    Some(text[..at].encode_utf16().count())
}

fn page_with_hit(source: &str, notes: &[String]) -> Page {
    let note = parse(source).unwrap();
    let asked = Asked {
        at: source.find("rocket").map(At::Byte),
        has_headings: true,
    };
    write_parts_for(
        &note,
        "a.md",
        &Options::default(),
        0xAB,
        &Notes(notes),
        asked,
    )
    .unwrap()
}

/// In a table a browser moves text, and white space that is in an element with it. Where that is not known, there is no number.
#[test]
fn a_hit_in_a_table_is_where_a_browser_has_it() {
    const PIECES: [&str; 26] = [
        "<table>",
        "</table>",
        "<tr>",
        "<td>",
        "</td>",
        "</tr>",
        "<tbody>",
        "<caption>",
        "</caption>",
        "<b>",
        "</b>",
        "<i>",
        "</i>",
        "<p>",
        "<div>",
        "</div>",
        "<x>",
        "</x>",
        "<br>",
        " ",
        "\n",
        "a",
        "b ",
        " < ",
        "&amp;",
        "<b> </b>",
    ];
    let mut next = random(0x2545_F491_4F6C_DD1D);
    let mut counts = [0, 0];
    for _ in 0..if cfg!(debug_assertions) {
        20_000
    } else {
        1_000_000
    } {
        let mut text = |count| -> String {
            (0..next(count))
                .map(|_| PIECES[next(PIECES.len())])
                .collect()
        };
        let source = format!("<div>{}<table>{}rocket{}", text(4), text(12), text(10));
        let page = page_with_hit(&source, &[]);
        counts[usize::from(page.before.is_some())] += 1;
        if page.before.is_some() {
            let html = &page.parts[0].html;
            assert_eq!(page.before, before_the_hit(html), "{source:?}\n{html}");
        }
    }
    assert!(counts[1] > counts[0] / 4, "{counts:?}");
}

/// Nothing on the page says that somebody asked for a place, but the marks, and nothing shows them.
#[test]
fn marks_are_nowhere_but_in_their_attributes() {
    const MORE: [&str; 13] = [
        "\n\n# a\n\n",
        "\n\n- [ ] b\n\n",
        "\n\n![[n0]]\n\n",
        "<textarea>",
        "</textarea>",
        "<div title='",
        "<div title=\"",
        "<div title=",
        "\n\n# <div title=\n\n",
        " data-ns-heading=c",
        " data-ns-mark=\"d\"",
        "<pre><code class=language-js>",
        "rocket",
    ];
    let mut next = random(0x9E37_79B9_7F4A_7C15);
    for _ in 0..if cfg!(debug_assertions) {
        20_000
    } else {
        1_000_000
    } {
        let mut text = || -> String {
            (0..next(12))
                .map(|_| {
                    if next(2) == 0 {
                        MORE[next(MORE.len())]
                    } else {
                        PIECES[next(PIECES.len())]
                    }
                })
                .collect()
        };
        let (source, notes) = (text(), [text(), text(), text()]);
        for part in page_with_hit(&source, &notes).parts {
            for html in [part.html, part.frame] {
                for node in tree(&html) {
                    let is_bad = match &node {
                        Node::Text(_, text) => text.contains(KEY),
                        Node::Element(_, _, all) => all.iter().any(|(name, value)| {
                            !name.starts_with("data-ns-") && value.contains(KEY)
                        }),
                    };
                    assert!(!is_bad, "{source:?} {notes:?}\n{html}");
                }
            }
        }
    }
}
