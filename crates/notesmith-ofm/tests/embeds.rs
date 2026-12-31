//! Files of the vault in a page. Names in comments are cases of `links` in the parity corpus.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::{Options, encoded, media_type};
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{Files, NoFiles, Refusal, Resolver, parse};
use std::cell::RefCell;
use std::collections::BTreeSet;

/// Says where a page finds the files.
struct Vault(Files);

impl Resolver for Vault {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.0.file(note, link)
    }

    fn address(&self, file: &str) -> Option<String> {
        Some(format!("app:{}?1", encoded(file)))
    }
}

const FILES: [&str; 16] = [
    "a.md",
    "shared/buoy.png",
    "shared/Mast.PNG",
    "shared/Sea chart.png",
    "shared/bell.mp3",
    "shared/beam.mp4",
    "shared/logbook.pdf",
    "shared/Plan.canvas",
    "shared/prices.csv",
    "shared/Makefile",
    "shared/Trunk.md",
    "shared/x.y/README",
    "a.heic",
    "a.opus",
    "a.tiff",
    "a.xyz",
];

fn page_with(source: &str, resolver: &dyn Resolver) -> String {
    let page = write(
        &parse(source).unwrap(),
        "a.md",
        &Options::default(),
        resolver,
    );
    let page = page.unwrap();
    let inside = page.strip_prefix("<p dir=\"auto\">");
    let inside = inside.and_then(|it| it.strip_suffix("</p>"));
    inside.unwrap_or(&page).to_string()
}

fn page(source: &str) -> String {
    page_with(source, &Vault(Files::new(FILES)))
}

/// An embed with these attributes, and what is in it.
fn embed(class: &str, attributes: &str, inside: &str) -> String {
    format!("<span class=\"internal-embed {class}\" {attributes}>{inside}</span>")
}

#[test]
fn pictures() {
    let check = |source: &str, attributes: &str, of_picture: &str| {
        let picture = format!("<img {of_picture}src=\"app:shared/buoy.png?1\">");
        let class = "media-embed image-embed is-loaded";
        assert_eq!(page(source), embed(class, attributes, &picture), "{source}");
    };
    let same = |source: &str, attributes: &str| {
        let (_, of_picture) = attributes.split_once(' ').unwrap();
        check(source, attributes, &format!("{of_picture} "));
    };
    // embed-images/plain, with-fragment, alternative-text, pipe-only
    same("![[buoy.png]]", "src=\"buoy.png\" alt=\"buoy.png\"");
    same(
        "![[buoy.png#outline]]",
        "src=\"buoy.png#outline\" alt=\"buoy.png &gt; outline\"",
    );
    same(
        "![[buoy.png|a red buoy]]",
        "src=\"buoy.png\" alt=\"a red buoy\"",
    );
    check("![[buoy.png|]]", "src=\"buoy.png\" alt=\"\"", "");
    // embed-images/width, width-and-height, text-and-width, picture-spaces-around-pipe, width-zero
    let size = |alias: &str, attributes: &str| {
        let attributes = format!("src=\"buoy.png\" {attributes}");
        same(&format!("![[buoy.png{alias}]]"), &attributes);
    };
    size("|30", "alt=\"buoy.png\" width=\"30\"");
    size("|30x40", "alt=\"buoy.png\" width=\"30\" height=\"40\"");
    size("|a red buoy|30", "alt=\"a red buoy\" width=\"30\"");
    size(" | 30", "alt=\"buoy.png\" width=\"30\"");
    size("|0", "alt=\"buoy.png\"");
    // From here on by trial captures, but for the infinite one.
    let nines = "9".repeat(20);
    size("|030", "alt=\"buoy.png\" width=\"30\"");
    size("|30x0", "alt=\"buoy.png\" width=\"30\"");
    size("|0x40", "alt=\"buoy.png\" height=\"40\"");
    size("|30 x 40", "alt=\"buoy.png\" width=\"30\" height=\"40\"");
    size("|a | 30", "alt=\"a\" width=\"30\"");
    size(
        &format!("|{nines}"),
        "alt=\"buoy.png\" width=\"100000000000000000000\"",
    );
    let infinite = "alt=\"buoy.png\" width=\"1e+21\" height=\"Infinity\"";
    size(&format!("|{nines}9x{}", nines.repeat(20)), infinite);
    // height-only, width-with-x-only, width-upper-x, width-with-unit, picture-width-and-text
    for text in ["x30", "30x", "30X40", "30px", "30|a red buoy"] {
        size(&format!("|{text}"), &format!("alt=\"{text}\""));
    }
    // embed-images/markdown-text-and-size, picture-markdown-title, picture-markdown-width-only,
    // picture-markdown-pipe-and-width-only
    let size = |alt: &str, attributes: &str| {
        let attributes = format!("src=\"shared/buoy.png\" {attributes}");
        same(&format!("![{alt}](shared/buoy.png 'title')"), &attributes);
    };
    size("buoy|30x40", "alt=\"buoy\" width=\"30\" height=\"40\"");
    size("30", "alt=\"shared/buoy.png\" width=\"30\"");
    size("|30", "alt=\"shared/buoy.png\" width=\"30\"");
    // By a trial capture: only white space is no text.
    check("![ ](buoy.png)", "src=\"buoy.png\" alt=\"\"", "");
    // Also of a picture from elsewhere, a guess.
    let image = page("![a | 30](https://b.c/d.png)");
    assert!(image.contains("alt=\"a\" width=\"30\""), "{image}");
    // Trial captures have the first, with this name in the form C. By reference it is a guess.
    let files = Files::new(["100%u\u{308}.png"]);
    let of_file = "src=\"app:100%25%C3%BC.png?1\"";
    let image = page_with("![x](100%u\u{308}.png)", &Vault(files.clone()));
    assert!(
        image.contains(of_file) && image.contains(" image-embed "),
        "{image}"
    );
    let image = page_with("![x][y]\n\n[y]: 100%u\u{308}.png", &Vault(files.clone()));
    assert!(image.contains(of_file), "{image}");
    let note = parse("![x](100%u\u{308}.png)").unwrap();
    let metadata = extract(&note, "a.md", &files).unwrap();
    assert_eq!(metadata.embeds[0].link, "100%\u{fc}.png");
    // From commonmark/images/bea6f60d2c, where there is no file.
    check("![](buoy.png)", "src=\"buoy.png\"", "");
    // embed-images/upper-case-extension, link-case/picture, embed-images/picture-markdown-percent-code
    assert!(
        page("![[MAST.png]]")
            .ends_with("<img alt=\"MAST.png\" src=\"app:shared/Mast.PNG?1\"></span>")
    );
    let chart = page("![a](Sea%20chart.png)");
    let expected = "src=\"Sea chart.png\" alt=\"a\"><img alt=\"a\" src=\"app:shared/Sea%20chart.png?1\"></span>";
    assert!(chart.ends_with(expected), "{chart}");
}

#[test]
fn sounds_and_films() {
    // embed-audio/sound-from-a-second, embed-video/from-a-second, film-width
    let sound =
        "<audio controls=\"\" controlslist=\"nodownload\" src=\"app:shared/bell.mp3?1\"></audio>";
    assert_eq!(
        page("![[bell.mp3#t=0.2]]"),
        embed(
            "media-embed audio-embed is-loaded",
            "src=\"bell.mp3#t=0.2\" alt=\"bell.mp3 &gt; t=0.2\"",
            sound
        )
    );
    // By trial captures, `oga` is a sound, but `m4v`, `ico` and `apng` have cards.
    let files = Files::new(["a.md", "b.oga", "b.m4v", "b.ico", "b.apng"]);
    for (ending, is_sound) in [
        ("oga", true),
        ("m4v", false),
        ("ico", false),
        ("apng", false),
    ] {
        let source = format!("![[b.{ending}]]");
        let page = write(
            &parse(&source).unwrap(),
            "a.md",
            &Options::default(),
            &files,
        )
        .unwrap();
        let class = if is_sound {
            "audio-embed"
        } else {
            "file-embed mod-generic"
        };
        assert!(page.contains(class), "{page}");
    }
    let film = "<video controls=\"\" preload=\"metadata\" src=\"app:shared/beam.mp4?1#t=0.001\" style=\"\"></video>";
    assert_eq!(
        page("![[beam.mp4#t=0.2|40]]"),
        embed(
            "media-embed video-embed is-loaded",
            "src=\"beam.mp4#t=0.2\" alt=\"beam.mp4#t=0.2\" width=\"40\"",
            film
        )
    );
}

#[test]
fn other_files() {
    // embed-pdf/page, height, width-and-height, and the README of `notesmith-parity`
    let pdf = |source: &str, attributes: &str| {
        assert_eq!(page(source), embed("pdf-embed is-loaded", attributes, ""));
    };
    pdf(
        "![[logbook.pdf#page=2]]",
        "src=\"logbook.pdf#page=2\" alt=\"logbook.pdf &gt; page=2\"",
    );
    pdf(
        "![[logbook.pdf#height=300|400x300]]",
        "src=\"logbook.pdf#height=300\" alt=\"logbook.pdf#height=300\" width=\"400\" height=\"300\"",
    );
    let check =
        |source: &str, attributes: &str, class: &str, title: &str, icon: &str, name: &str| {
            let page = page(source);
            let start = embed(class, attributes, "");
            let start = start.strip_suffix("</span>").unwrap();
            let inside = page.strip_prefix(start).expect(&page);
            let icon = format!("class=\"svg-icon lucide-{icon}\"><");
            let title = format!("<div class=\"{title}\"><span class=\"file-embed-icon\"><svg ");
            assert!(inside.starts_with(&title) && inside.contains(&icon));
            let end = format!("</svg></span> {name}</div></span>");
            assert!(inside.ends_with(&end), "{inside}");
        };
    // embed-files/other-canvas, other-csv
    let class = "canvas-embed inline-embed is-loaded";
    let attributes = "src=\"Plan.canvas\" alt=\"Plan.canvas\"";
    let icon = "layout-dashboard";
    check(
        "![[Plan.canvas]]",
        attributes,
        class,
        "embed-title",
        icon,
        "Plan",
    );
    let card = |source: &str, attributes: &str, name: &str| {
        let class = "file-embed mod-generic is-loaded";
        check(source, attributes, class, "file-embed-title", "file", name);
    };
    card(
        "![[prices.csv]]",
        "src=\"prices.csv\" alt=\"prices.csv\"",
        "prices.csv",
    );
    // By trial captures, and the last one is a guess.
    for name in ["a.heic", "a.tiff", "a.xyz"] {
        card(
            &format!("![[{name}]]"),
            &format!("src=\"{name}\" alt=\"{name}\""),
            name,
        );
    }
    assert!(page("![[a.opus]]").contains("<audio "));
}

#[test]
fn files_that_are_not_there() {
    let note = |source: &str, attributes: &str, link: &str| {
        let text = format!("\u{201c}{link}\u{201d} is not created yet. Click to create.");
        let class = "is-loaded file-embed mod-empty";
        assert_eq!(page(source), embed(class, attributes, &text), "{source}");
    };
    // embed-missing/note-with-heading, note-with-text, markdown-note, embed-blocks/without-hash
    note(
        "![[Cellar#Door]]",
        "src=\"Cellar#Door\" alt=\"Cellar &gt; Door\"",
        "Cellar#Door",
    );
    note(
        "![[Cellar|the cellar]]",
        "src=\"Cellar\" alt=\"the cellar\"",
        "Cellar",
    );
    note(
        "![cellar](Cellar.md)",
        "src=\"Cellar.md\" alt=\"cellar\"",
        "Cellar.md",
    );
    // From here on by trial captures: the text can be a size also without an alias, and what counts as an end.
    note("![[30]]", "src=\"30\" alt=\"30\" width=\"30\"", "30");
    for name in [
        "Makefile",
        "v1.2 notes",
        "a.",
        "z.MD",
        "a.canvas",
        "a.base",
        "a.b-c",
        "a.b c",
    ] {
        note(
            &format!("![[{name}]]"),
            &format!("src=\"{name}\" alt=\"{name}\""),
            name,
        );
    }
    note("![[a^b]]", "src=\"a^b\" alt=\"a^b\"", "a^b");
    note("![](/url)", "src=\"/url\"", "/url");
    let file = |source: &str, attributes: &str, link: &str| {
        let text = format!("\u{201c}{link}\u{201d} could not be found.");
        let class = "is-loaded file-embed mod-empty-attachment";
        assert_eq!(page(source), embed(class, attributes, &text), "{source}");
    };
    // embed-missing/picture-with-width, pdf, embed-images/picture-web-address
    file(
        "![[cellar.png|40]]",
        "src=\"cellar.png\" alt=\"cellar.png\" width=\"40\"",
        "cellar.png",
    );
    let address = "https://example.com/buoy.png";
    file(
        &format!("![[{address}]]"),
        &format!("src=\"{address}\" alt=\"{address}\""),
        address,
    );
    // embed-missing/nothing
    assert_eq!(page("![[]]"), "![[]]");
    // Text stays text.
    note(
        "![[\"<b>&]]",
        "src=\"&quot;&lt;b&gt;&amp;\" alt=\"&quot;&lt;b&gt;&amp;\"",
        "\"&lt;b&gt;&amp;",
    );
}

#[test]
fn beside_other_things() {
    let short = |source: &str| {
        let page = page(source);
        let start = "<span class=\"internal-embed media-embed image-embed is-loaded\" src=\"buoy.png\" alt=\"buoy.png\">";
        let picture = "<img alt=\"buoy.png\" src=\"app:shared/buoy.png?1\"></span>";
        page.replace(&format!("{start}{picture}"), "§")
    };
    // embed-images/picture-touching-text, picture-text-right-below, interactions/in-link-text/embed--image-in-markdown-link
    assert_eq!(short("see![[buoy.png]]now"), "see§now");
    assert_eq!(short("![[buoy.png]]\n The buoy."), "§<br>\nThe buoy.");
    assert_eq!(short("a\n ![[buoy.png]]"), "a<br>\n§");
    // The space behind it stays, also at the start of a line.
    assert_eq!(short("a\n![[buoy.png]] b"), "a<br>\n§ b");
    assert!(short("a\n![[b.png]] b").ends_with(" could not be found.</span> b"));
    let linked = short("[![[buoy.png]] a](https://example.com)");
    assert!(linked.ends_with(" target=\"_blank\">§ a</a>"), "{linked}");
    // interactions/in-comments/embed--image-in-line, embed-notes/escaped-mark
    assert_eq!(short("a %%![[buoy.png]]%% b"), "a  b");
    assert!(short("\\![[buoy.png]]").starts_with("!<a "));
    let heading = short("## Buoy ![[buoy.png]]");
    assert_eq!(
        heading,
        "<h2 data-heading=\"Buoy ![[buoy.png]]\" dir=\"auto\">Buoy §</h2>"
    );
    // embed-images/link-not-embed
    assert!(short("[[buoy.png]]").starts_with("<a class=\"internal-link\""));
}

/// Ours: a resolver need not have any text.
#[test]
fn a_note_without_text_is_a_card() {
    let page = page("a ![[Trunk#b|c]]");
    let start = "a <span class=\"internal-embed file-embed mod-generic is-loaded\" src=\"Trunk#b\" alt=\"c\">";
    assert!(page.starts_with(start), "{page}");
    assert!(
        page.ends_with("</svg></span> Trunk.md</div></span>"),
        "{page}"
    );
}

#[test]
fn pictures_by_reference() {
    // link-markdown/by-reference-embedded. That each reference has the same is a guess.
    let source = "![b][a] ![b][a]\n\n[a]: ../shared/buoy.png#c";
    let picture = "<img src=\"app:shared/buoy.png?1\" alt=\"b\" referrerpolicy=\"no-referrer\">";
    assert_eq!(page(source), format!("{picture} {picture}"));
    let metadata = extract(&parse(source).unwrap(), "a.md", &NoFiles).unwrap();
    assert!(metadata.embeds.is_empty() && metadata.unresolved_links.is_empty());
    // One to the note itself is none, by a capture that is not in the corpus yet.
    let here = "<img src=\"#b\" alt=\"b\" referrerpolicy=\"no-referrer\">";
    assert_eq!(page("![b][a]\n\n[a]: #b"), here);
    // They are looked for from this note, and once for all references together.
    struct Asked(RefCell<Vec<[String; 2]>>);
    impl Resolver for Asked {
        fn file(&self, note: &str, link: &str) -> Option<String> {
            self.0.borrow_mut().push([note.into(), link.into()]);
            None
        }
    }
    let asked = Asked(RefCell::default());
    page_with(source, &asked);
    assert_eq!(asked.0.take(), [["a.md", "../shared/buoy.png"]]);
}

/// Ours, and not Obsidian's, which knows them all.
#[test]
fn a_resolver_without_addresses() {
    let files = Files::new(FILES);
    let source =
        "![[buoy.png]]![[bell.mp3]]![a][b] ![a][b] ![a][c]\n\n[b]: buoy.png\n[c]: gone.png";
    let page = page_with(source, &files);
    assert!(page.contains("<img alt=\"buoy.png\"></span>"), "{page}");
    assert!(
        page.contains("controlslist=\"nodownload\"></audio>"),
        "{page}"
    );
    // The one that is not there keeps what the note says.
    let of_buoy = "<img alt=\"a\" referrerpolicy=\"no-referrer\">";
    let gone = "<img src=\"gone.png\" alt=\"a\" referrerpolicy=\"no-referrer\">";
    assert!(
        page.ends_with(&format!("{of_buoy} {of_buoy} {gone}")),
        "{page}"
    );
}

#[test]
fn addresses_of_files() {
    assert_eq!(encoded("a/b c.png"), "a/b%20c.png");
    // By trial captures.
    assert_eq!(
        encoded("a+b,c;d=e@f$!'~&(1).png"),
        "a+b,c;d=e@f$!'%7E&(1).png"
    );
    assert_eq!(
        encoded("100%#?\"<>&\u{e9}.png"),
        "100%25%23%3F%22%3C%3E&%C3%A9.png"
    );
    // Whatever the resolver says, it stays in its attribute.
    struct Hostile;
    impl Resolver for Hostile {
        fn file(&self, _: &str, _: &str) -> Option<String> {
            Some("a.png".into())
        }
        fn address(&self, _: &str) -> Option<String> {
            Some("\"><script>&".into())
        }
    }
    let page = page_with("![[a]]", &Hostile);
    assert!(
        page.ends_with(" src=\"&quot;&gt;&lt;script&gt;&amp;\"></span>"),
        "{page}"
    );
}

/// Whatever the note says and whichever file it finds, what is an attribute stays one, and all elements end.
#[test]
fn hostile_embeds_stay_text() {
    const PIECES: [&str; 22] = [
        "![[",
        "![[",
        "]]",
        "]]",
        "![",
        "](",
        ")",
        "|",
        "|30x40",
        "#",
        "\"",
        "'",
        ">",
        "<b>",
        "&",
        "\0",
        " onload=x ",
        ".png",
        ".mp4",
        ".mp3",
        ".canvas",
        "a",
    ];
    /// Finds everything, at the address that the note says.
    struct Found;
    impl Resolver for Found {
        fn file(&self, _: &str, link: &str) -> Option<String> {
            Some(link.into())
        }
        fn address(&self, file: &str) -> Option<String> {
            Some(file.into())
        }
    }
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut kinds = BTreeSet::new();
    for _ in 0..20_000 {
        let pieces = (0..next(24)).map(|_| PIECES[next(PIECES.len())]);
        let source = format!("![[{}", pieces.collect::<String>());
        let page = page_with(&source, &Found);
        // That is for `embeds_beside_html` of `notesmith-ofm-browser`.
        if page.contains("<b>") {
            continue;
        }
        let page = page.strip_suffix("</p>").unwrap_or(&page);
        let mut open = Vec::new();
        for tag in page.split('<').skip(1) {
            let (tag, _) = tag.split_once('>').expect(page);
            let mut parts = tag.split('"');
            let first = parts.next().unwrap();
            let (name, mut attribute) = first.split_once(' ').unwrap_or((first, ""));
            while let Some(value) = parts.next() {
                let attribute = std::mem::replace(&mut attribute, parts.next().unwrap());
                let is_plain = |it: char| it.is_ascii_alphanumeric() || " -=:".contains(it);
                assert!(
                    attribute.ends_with('=') && attribute.chars().all(is_plain),
                    "{source}\n{page}"
                );
                assert!(!attribute.contains("onload"), "{source}\n{page}");
                assert!(!value.contains('\0'), "{source}");
            }
            match name.strip_prefix('/') {
                Some(name) => assert_eq!(open.pop(), Some(name), "{source}\n{page}"),
                None if matches!(name, "img" | "br") => {}
                None => open.push(name),
            }
            kinds.insert(name.to_string());
        }
        assert!(open.is_empty(), "{source}\n{page}");
    }
    for name in ["img", "audio", "video", "div", "svg", "span"] {
        assert!(kinds.contains(name), "{name}");
    }
}

/// They are short in the note, and long on the page.
#[test]
fn a_page_of_embeds_has_a_limit() {
    let note = "![[a.xyz]]\n".repeat(300_000);
    let page = write(
        &parse(&note).unwrap(),
        "a.md",
        &Options::default(),
        &Vault(Files::new(FILES)),
    );
    assert_eq!(page, Err(Refusal::TooMuchHtml));
}

#[test]
fn metadata() {
    let source = "![[ buoy.png#a | 30 ]] %%![[Two\u{a0}words\\|b|c]]%% ![d|4](Trunk.md) [[e]] ![[Trunk]] ![[#f]]";
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &Files::new(FILES)).unwrap();
    let embeds: Vec<_> = metadata
        .embeds
        .iter()
        .map(|it| {
            let (start, end) = (
                it.position.start.byte as usize,
                it.position.end.byte as usize,
            );
            assert_eq!(it.original, &source[start..end]);
            (&*it.link, it.original, &*it.shown)
        })
        .collect();
    // embed-images/picture-spaces-around-pipe, interactions/in-tables/embed--image-width-escaped-pipe,
    // embed-images/markdown-text-and-size
    let expected = [
        ("buoy.png#a", "![[ buoy.png#a | 30 ]]", "30"),
        ("Two words", "![[Two\u{a0}words\\|b|c]]", "b|c"),
        ("Trunk.md", "![d|4](Trunk.md)", "d|4"),
        ("Trunk", "![[Trunk]]", "Trunk"),
        ("#f", "![[#f]]", "f"),
    ];
    assert_eq!(embeds, expected);
    let counts = |list: &[(String, u32)]| {
        let counts = list.iter().map(|(path, count)| format!("{path} {count}"));
        counts.collect::<Vec<_>>().join(", ")
    };
    assert_eq!(
        counts(&metadata.resolved_links),
        "a.md 1, shared/Trunk.md 2, shared/buoy.png 1"
    );
    assert_eq!(counts(&metadata.unresolved_links), "Two words 1, e 1");
    // By a trial capture. Its own is by interactions/in-link-text.
    let note = parse("[a ![[b.png]] c](d)").unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    assert_eq!(metadata.links[0].shown, "a b.png c");
    // A picture can have a wrong `%`, but not a link, and the end of a note can be in any case. By trial captures.
    let note = parse("![x](100%.png) [x](100%.png) ![[a.MD]] ![[b.png]]").unwrap();
    let metadata = extract(&note, "a.md", &Files::new(["100%.png"])).unwrap();
    let links: Vec<_> = metadata.embeds.iter().map(|it| &*it.link).collect();
    assert_eq!(links, ["100%.png", "a.MD", "b.png"]);
    assert!(metadata.links.is_empty());
    assert_eq!(counts(&metadata.resolved_links), "100%.png 1");
    assert_eq!(counts(&metadata.unresolved_links), "a 1, b.png 1");
    // link-properties/embed
    let note = parse("---\na: '![[b]]'\n---\n").unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    assert!(metadata.embeds.is_empty() && metadata.frontmatter_links.is_empty());
}

/// Whoever sends the files goes by the types, so they have to be there for just what a page loads.
#[test]
fn what_a_page_loads_has_a_type() {
    for ending in
        "avif bmp gif jpeg jpg png svg webp 3gp flac m4a mp3 oga ogg opus wav mkv mov mp4 ogv webm \
        md pdf canvas base html js txt heic ico apng m4v"
            .split_whitespace()
    {
        for file in [
            format!("b.{ending}"),
            format!("b.{}", ending.to_uppercase()),
        ] {
            let page = page_with(&format!("![[{file}]]"), &Vault(Files::new([file.as_str()])));
            let kind = ["image", "audio", "video"]
                .into_iter()
                .find(|kind| page.contains(&format!("media-embed {kind}-embed")));
            let of_type = media_type(&file).map(|it| it.split_once('/').unwrap().0);
            assert_eq!(of_type, kind, "{file}");
            assert_eq!(page.contains("app:"), kind.is_some(), "{file}: {page}");
        }
    }
    for file in ["", "png", ".png", "a/.png", "b.png/c", "b.png ", "b.png."] {
        assert_eq!(media_type(file), None, "{file:?}");
    }
}

/// Obsidian colours the code before it loads what is embedded, so there is only the text that a link would have. By captures that are not
/// in the corpus yet.
#[test]
fn embeds_in_code_with_a_language_are_text() {
    let code = |inside: &str| format!("<code class=\"language-js is-loaded\">{inside}</code>");
    for (embed, text) in [
        ("a ![[Keel]] b", "a Keel b"),
        // A card.
        ("a ![[Trunk]] ![[prices.csv]] b", "a Trunk prices.csv b"),
        ("![[Keel]]", "Keel"),
        ("![[Keel|x &amp; y]]", "x &amp;amp; y"),
        ("![[Keel#b#c]]", "Keel &gt; b &gt; c"),
        ("![[missing]] ![[buoy.png]]", "missing buoy.png"),
        ("![[buoy.png|100]]", "100"),
        ("![[buoy.png|100x50]]", "100x50"),
        ("![[buoy.png|x|100]]", "x|100"),
        (
            "![[bell.mp3]] ![[missing.pdf#page=2]]",
            "bell.mp3 missing.pdf &gt; page=2",
        ),
        ("<b>![[Keel]]</b> c", "Keel c"),
        // One with an address is a picture, which has none.
        ("a ![b](shared/buoy.png)", "a "),
    ] {
        let source = format!("<code class=\"language-js\">{embed}</code>");
        assert_eq!(page(&source), code(text), "{embed}");
    }
    // Without any text all stays.
    let picture = page("<code class=\"language-js\">![b](shared/buoy.png)</code>");
    assert!(picture.contains("<img"), "{picture}");
    // Each code has its own.
    let two = "<code class=\"language-js\">a ![[Keel]] z</code> b <code class=\"language-js\">![[Keel|c]] d</code>";
    let expected = format!("{} b {}", code("a Keel z"), code("c d"));
    assert_eq!(page(two), expected);
    // In code that starts again.
    let found = page("<pre><code class=\"language-js\">a</pre>\n\n![[Keel]]");
    assert!(found.ends_with(&code("\nKeel")), "{found}");
    // Without a language nothing is coloured.
    assert!(page("<code>![[buoy.png]]</code>").contains("<img"));
}
