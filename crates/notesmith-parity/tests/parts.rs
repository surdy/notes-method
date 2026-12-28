//! Putting a page together from its parts.

mod common;

use common::Repository;
use notesmith_parity::candidates::{Candidate, Renderer};
use notesmith_parity::corpus::{Document, Vault};
use notesmith_parity::html;
use notesmith_parity::metadata::Fields;
use notesmith_parity::parts::{Answer, Part, Parts};
use notesmith_parity::report::{self, Decided};
use notesmith_parity::waived;

/// The page itself, and then frame and content of the others.
fn page(html: &str, embeds: &[(&str, &str)]) -> Parts {
    let part = |(frame, html): &(&str, &str)| Part {
        frame: (*frame).into(),
        html: (*html).into(),
    };
    Parts {
        key: "k".into(),
        parts: [("", html)].iter().chain(embeds).map(part).collect(),
    }
}

const FRAME: &str =
    r#"<div class="title">t</div><div><div class="markdown-preview-view x"></div></div>"#;

#[track_caller]
fn same(parts: &Parts, page: &str) {
    assert_eq!(parts.tree().unwrap(), html::parse(page).unwrap());
}

/// It is the tree that the page was written from.
#[track_caller]
fn in_the_app(answer: &Answer, page: &str) {
    let ours = answer.in_the_app().unwrap();
    assert_eq!(ours, html::as_written(page));
}

#[test]
fn a_note_in_a_paragraph_is_as_obsidian_saves_it() {
    // The shape of links/embed-notes/note-in-html-block-with-blank-lines.
    let parts = page(
        "<div>\n<p dir=\"auto\"><span class=\"e\" src=\"b\" data-ns-part=\"k 1\"></span></p>\n</div>",
        &[(FRAME, "<p dir=\"auto\">b</p>")],
    );
    let obsidian = "<div>\n<p dir=\"auto\"><span class=\"e\" src=\"b\"><div class=\"title\">t</div><div>\
                    <div class=\"markdown-preview-view x\"><p dir=\"auto\">b</p></div></div></span></p>\n</div>";
    same(&parts, obsidian);
    in_the_app(&Answer::Parts(parts), obsidian);
}

#[test]
fn an_embed_in_another_place_is_found_though_the_page_reads_the_same() {
    let embed = |inside: &str| {
        let classes = "internal-embed markdown-embed";
        format!("<span class=\"{classes}\"{inside}</span>")
    };
    let ask = embed(" data-ns-part=\"k 1\">");
    let frame = "<div class=\"markdown-preview-view\"></div>";
    let whole = embed("><div class=\"markdown-preview-view\">b</div>");
    // The start tag of a `p` ends the one that is open, so both read as two beside each other.
    let ours = page(&format!("<p>a</p><p>{ask}</p>"), &[(frame, "b")]);
    let obsidian = format!("<p>a<p>{whole}</p></p>");
    let beside = format!("<p>a</p><p>{whole}</p><p></p>");
    assert_eq!(
        html::parse(&obsidian).unwrap(),
        html::parse(&beside).unwrap()
    );
    let ours = Answer::Parts(ours);
    let in_app = ours.in_the_app().unwrap().unwrap();
    assert_ne!(in_app, html::as_written(&obsidian).unwrap());
    in_the_app(&ours, &format!("<p>a</p><p>{whole}</p>"));
    // Only parts say where it is.
    assert!(Answer::Text(beside).in_the_app().is_none());
}

/// A capture where the note that is embedded embeds one more.
#[test]
fn an_embedded_note_in_the_text_of_a_part_is_no_page() {
    let capture = include_str!(
        "../../../test-fixtures/obsidian-parity/captures/links/html/strict-off/link-duplicates/in-embedded-note-one-folder-up.html"
    );
    let content = "<div class=\"markdown-preview-view markdown-rendered show-indentation-guide\">";
    let ends = "</div></div></span>";
    let start = capture.find("<span class=\"internal-embed").unwrap();
    let inside = start + capture[start..].find('>').unwrap();
    let note = inside + capture[inside..].find(content).unwrap() + content.len();
    let end = capture.rfind(ends).unwrap();
    let html = format!(
        "{} data-ns-part=\"k 1\"></span>{}",
        &capture[..inside],
        &capture[end + ends.len()..]
    );
    let frame = format!("{}</div></div>", &capture[inside + 1..note]);
    let deck = &capture[note..end];
    let inner = deck.find("<span class=\"internal-embed").unwrap();
    let inner_tag = inner + deck[inner..].find('>').unwrap();
    let inner_note = inner_tag + deck[inner_tag..].find(content).unwrap() + content.len();
    let inner_end = deck.rfind(ends).unwrap();
    let inner_frame = format!("{}</div></div>", &deck[inner_tag + 1..inner_note]);
    let asks = format!(
        "{} data-ns-part=\"k 2\"></span>{}",
        &deck[..inner_tag],
        &deck[inner_end + ends.len()..]
    );

    let hatch = &deck[inner_note..inner_end];
    let right = Answer::Parts(page(&html, &[(&frame, &asks), (&inner_frame, hatch)]));
    assert_eq!(right.tree(), Ok(html::parse(capture).unwrap()));
    in_the_app(&right, capture);

    let error = |parts: Parts| parts.tree().unwrap_err();
    let forgotten = error(page(&html, &[(&frame, deck)]));
    assert_eq!(forgotten, "part 1 has an embedded note that is no part");
    let none = error(page(capture, &[]));
    assert_eq!(none, "part 0 has an embedded note that is no part");
    let empty = error(page(&html.replace(" data-ns-part=\"k 1\"", ""), &[]));
    assert_eq!(empty, none);
    let in_frame = format!("{}{frame}", &deck[inner..inner_end + ends.len()]);
    let in_frame = in_frame.replacen("markdown-preview-view", "", 1);
    let in_frame = error(page(&html, &[(&in_frame, "Hatch")]));
    assert_eq!(in_frame, "the frame of part 1 has an embedded note");
    // Without parts nothing says that the app has another page than a browser that reads the text.
    assert!(Answer::Text(capture.into()).tree().is_ok());
}

#[test]
fn a_card_is_a_part_that_is_all_frame() {
    // The shape of links/embed-files/other-csv, on the page and in a note.
    let class = "internal-embed file-embed mod-generic is-loaded";
    let card =
        "<div class=\"file-embed-title\"><span class=\"file-embed-icon\"></span> b.csv</div>";
    let ask =
        |number| format!("<p><span class=\"{class}\" data-ns-part=\"k {number}\"></span></p>");
    let whole = format!("<p><span class=\"{class}\">{card}</span></p>");
    let parts = page(
        &format!("{}<span data-ns-part=\"k 2\"></span>", ask(1)),
        &[(card, ""), (FRAME, &ask(3)), (card, "")],
    );
    let note = FRAME.replace("x\">", &format!("x\">{whole}"));
    same(&parts, &format!("{whole}<span>{note}</span>"));

    let error = |html: &str, part| page(html, &[part]).tree().unwrap_err();
    // Content has to have a place, also if a browser shows nothing of it.
    for html in ["b", " ", "<!-- b -->"] {
        assert!(error(&ask(1), (card, html)).contains("no place"), "{html}");
    }
    for frame in ["", " ", "b", "<!doctype html>", "<!-- b -->", "</div>"] {
        assert!(error(&ask(1), (frame, "")).contains("no place"), "{frame}");
    }
    // An empty note is no card.
    let note = ask(1).replace("file-embed", "markdown-embed");
    let broken = FRAME.replace("markdown-preview-view", "");
    for frame in [card, &broken] {
        assert!(error(&note, (frame, "")).contains("no place"), "{frame}");
    }
    assert!(page(&note, &[(FRAME, "")]).tree().is_ok());
    let missing = page(&ask(1), &[(card, "")]).tree().unwrap();
    assert_ne!(missing, page(&ask(1), &[(FRAME, "")]).tree().unwrap());
}

#[test]
fn what_has_no_block_in_it_can_be_in_the_text() {
    for card in ["pdf-embed is-loaded", "file-embed mod-empty is-loaded"] {
        let card = format!("<p><span class=\"internal-embed {card}\" src=\"b\">b</span></p>");
        let parts = page(
            &format!("{card}<span data-ns-part=\"k 1\"></span>"),
            &[(FRAME, &card)],
        );
        let whole = FRAME.replace("x\">", &format!("x\">{card}"));
        same(&parts, &format!("{card}<span>{whole}</span>"));
        in_the_app(
            &Answer::Parts(parts),
            &format!("{card}<span>{whole}</span>"),
        );
    }
}

#[test]
fn what_is_wrong_in_one_part_stays_in_it() {
    let parts = page(
        r#"<p>a <span data-ns-part="k 1"></span> <b>c</b></p>"#,
        &[(FRAME, "</div></div></span><i>b<table><td>d")],
    );
    let whole = FRAME.replace(
        "x\">",
        "x\"><i>b<table><tbody><tr><td>d</td></tr></tbody></table></i>",
    );
    same(&parts, &format!("<p>a <span>{whole}</span> <b>c</b></p>"));
}

#[test]
fn a_part_can_have_parts_with_higher_numbers() {
    let parts = page(
        r#"<span data-ns-part="k 2"></span><span data-ns-part="k 1"></span>"#,
        &[
            (FRAME, "one"),
            (FRAME, r#"two <span data-ns-part="k 3"></span>"#),
            (FRAME, "three"),
        ],
    );
    let with = |content: &str| {
        format!(
            "<span>{}</span>",
            FRAME.replace("x\">", &format!("x\">{content}"))
        )
    };
    same(
        &parts,
        &format!("{}{}", with(&format!("two {}", with("three"))), with("one")),
    );
}

#[test]
fn the_marks_of_tasks_are_gone() {
    let parts = page(
        r#"<input type="checkbox" data-task="x" data-ns-mark="k 12"><span data-ns-part="k 1"></span>"#,
        &[(FRAME, r#"<input type="checkbox">"#)],
    );
    let whole = FRAME.replace("x\">", r#"x"><input type="checkbox">"#);
    same(
        &parts,
        &format!(r#"<input type="checkbox" data-task="x"><span>{whole}</span>"#),
    );
    let alone = page(r#"<input type="checkbox" data-ns-mark="k 12">"#, &[]);
    same(&alone, r#"<input type="checkbox">"#);
}

/// Being written and read once more changes nothing that parts do not.
#[test]
fn what_is_in_a_part_reads_as_it_would_alone() {
    for html in [
        "<pre>\n\na</pre>",
        "<pre>\na</pre>",
        "<textarea>\n\na</textarea>",
        "<style>a > b {}</style>",
        "<!-- a > b -->",
        "a&nbsp;&lt;b&gt; &amp;amp;",
        "<a title=\"&quot;<>&amp;\">b</a>",
        "<svg viewBox=\"0 0 1 1\"><foreignObject><p>a</p></foreignObject></svg>",
        "<math><mi>a</mi></math>",
        "<template><p>a</p></template>",
        "<table><tr><td>a</table>",
        "a<br>b<img src=\"c\"><wbr>",
    ] {
        let parts = page(
            &format!(r#"{html}<span data-ns-part="k 1"></span>"#),
            &[(FRAME, html)],
        );
        let whole = FRAME.replace("x\">", &format!("x\">{html}"));
        same(&parts, &format!("{html}<span>{whole}</span>"));
        same(&page(html, &[]), html);
    }
}

#[test]
fn parts_that_do_not_fit_are_no_page() {
    let ask = |mark: &str| format!(r#"<span data-ns-part="{mark}"></span>"#);
    let error = |parts: &Parts| parts.tree().unwrap_err();
    for (mark, why) in [
        ("k 2", "not there"),
        ("k 0", "not a later part"),
        ("j 1", "no number of this page"),
        ("k", "no number of this page"),
        ("k +1", "no number of this page"),
        ("k 1 ", "no number of this page"),
        ("k ", "no number of this page"),
        ("k 99999999999999999999999", "no number of this page"),
    ] {
        let error = error(&page(&ask(mark), &[(FRAME, "b")]));
        assert!(error.contains(why), "{mark}: {error}");
    }
    let twice = ask("k 1").repeat(2);
    let in_a_template = format!("<template>{FRAME}</template>");
    let in_itself = ask("k 1");
    for (html, embeds, why) in [
        (&*twice, vec![(FRAME, "b")], "used before"),
        ("a", vec![(FRAME, "b")], "nothing asks for part 1"),
        ("a", vec![(FRAME, &*in_itself)], "not a later part"),
        (
            "<p data-ns-part=\"k 1\"></p>",
            vec![(FRAME, "b")],
            "empty span",
        ),
        (
            "<span data-ns-part=\"k 1\">a</span>",
            vec![(FRAME, "b")],
            "empty span",
        ),
        ("a", vec![("<p></p>", "b")], "no place"),
        ("a", vec![(&*FRAME.repeat(2), "b")], "no place"),
        (
            "a",
            vec![("<p class=\"markdown-preview-view\">a</p>", "b")],
            "no place",
        ),
        ("a", vec![(&*in_itself, "b")], "has marks"),
        ("<p data-ns-mark=\"k 1\"></p>", vec![], "wrong mark"),
        // The app finds none of these.
        (
            "<template><p><span data-ns-part=\"k 1\"></span></p></template>",
            vec![(FRAME, "b")],
            "in a template",
        ),
        (
            "<template><input type=\"checkbox\" data-ns-mark=\"k 1\"></template>",
            vec![],
            "in a template",
        ),
        ("a", vec![(&*in_a_template, "b")], "in a template"),
        (
            "a",
            vec![("<template class=\"markdown-preview-view\"></template>", "b")],
            "in a template",
        ),
        (
            "<input type=\"checkbox\" data-ns-mark=\"j 1\">",
            vec![],
            "wrong mark",
        ),
        (
            "a",
            vec![(FRAME, "<input type=\"checkbox\" data-ns-mark=\"k 1\">")],
            "wrong mark",
        ),
    ] {
        let error = error(&page(html, &embeds));
        assert!(error.contains(why), "{html} {embeds:?}: {error}");
    }
    let mut parts = page("a", &[]);
    parts.parts[0].frame = "b".into();
    assert!(error(&parts).contains("has a frame"));
    parts.parts.clear();
    assert!(error(&parts).contains("without parts"));
}

#[test]
fn parts_in_parts_can_be_too_deep_together() {
    let deep = |inside: &str| format!("{}{inside}", "<div>".repeat(300));
    let one = page(&deep(""), &[]);
    assert_eq!(one.tree().unwrap().len(), 300);
    let two = page(
        &deep(r#"<span data-ns-part="k 1"></span>"#),
        &[(FRAME, &deep(""))],
    );
    assert!(two.tree().unwrap_err().contains("nested deeper"));
}

/// Its text is wrong, so only the parts can be right.
struct InParts(fn() -> anyhow::Result<Option<Parts>>);

impl Candidate for InParts {
    fn name(&self) -> &'static str {
        "parts"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(InParts(self.0))
    }
}

impl Renderer for InParts {
    fn html(&self, _: &Document, _: bool) -> anyhow::Result<String> {
        Ok("text".into())
    }

    fn parts(&self, _: &Document, _: bool) -> anyhow::Result<Option<Parts>> {
        (self.0)()
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(Fields::new())
    }
}

#[test]
fn a_candidate_with_parts_is_judged_by_them() {
    let repository = Repository::new(&["a"]);
    let vaults = repository.load();
    let of_pages = |parts| {
        let results = report::run(&vaults, &InParts(parts));
        let pages = results
            .cases
            .into_iter()
            .filter(|it| it.kind.starts_with("html/"));
        let shown = pages.map(|it| it.outcome.difference().map(|it| it.candidate.clone()));
        shown.collect::<Vec<_>>()
    };
    assert_eq!(of_pages(|| Ok(Some(page(common::PAGE, &[])))), [None, None]);
    let case = "notes/a.md :: html/strict-on";
    let right = InParts(|| Ok(Some(page(common::PAGE, &[]))));
    let diff =
        |candidate: &InParts| report::diff(repository.0.path(), &vaults, candidate, &[], case);
    assert_eq!(diff(&right).unwrap(), "Obsidian: no difference\n");

    for (parts, expected) in [
        ((|| Ok(None)) as fn() -> _, "text"),
        (|| Ok(Some(page("other", &[]))), "other"),
        (|| anyhow::bail!("refused"), "refused"),
        (|| Ok(Some(page("<p data-ns-mark></p>", &[]))), "wrong mark"),
    ] {
        for shown in of_pages(parts) {
            let shown = shown.expect("a difference");
            assert!(shown.contains(expected), "{shown}");
        }
    }
}

const NOTE: &str = r#"<span class="internal-embed markdown-embed"><div class="markdown-preview-view">b</div></span>"#;
const ASK_NOTE: &str = r#"<span class="internal-embed markdown-embed" data-ns-part="k 1"></span>"#;
const NOTE_FRAME: &str = r#"<div class="markdown-preview-view"></div>"#;
const CARD: &str =
    r#"<span class="internal-embed file-embed"><div class="file-embed-title">b</div></span>"#;
const ASK_CARD: &str = r#"<span class="internal-embed file-embed" data-ns-part="k 1"></span>"#;
const CARD_FRAME: &str = r#"<div class="file-embed-title">b</div>"#;

const VIEW: &str = r#"class="markdown-preview-view""#;

/// A page with nothing but one part. `VIEW` in the frame says where its content goes.
fn in_the_view(frame: &str, html: &str) -> anyhow::Result<Option<Parts>> {
    let ask = r#"<span data-ns-part="k 1"></span>"#;
    Ok(Some(page(ask, &[(&frame.replace("VIEW", VIEW), html)])))
}

/// Pages that read the same as Obsidian's, with something in another place in the app.
#[test]
fn what_is_in_another_place_in_the_app_fails_the_case() {
    type InPartsOf = fn() -> anyhow::Result<Option<Parts>>;
    let cases: Vec<(String, InPartsOf)> = vec![
        // The paragraph of the note is not in the other one.
        (format!("<p>a<p>{NOTE}</p></p>"), || {
            let html = format!("<p>a</p><p>{ASK_NOTE}</p><p></p>");
            Ok(Some(page(&html, &[(NOTE_FRAME, "b")])))
        }),
        // The page has one of two cards itself.
        (format!("<p>{CARD}</p>{CARD}"), || {
            let html = format!("<p>{CARD}</p>{ASK_CARD}");
            Ok(Some(page(&html, &[(CARD_FRAME, "")])))
        }),
        // It has the only one, so there are no other parts.
        (format!("<p>{CARD}</p>"), || {
            Ok(Some(page(&format!("<p>{CARD}</p>"), &[])))
        }),
        // It is not about embeds alone.
        (format!("<p>c<div>d</div></p>{NOTE}"), || {
            let html = format!("<p>c</p><div>d</div><p></p>{ASK_NOTE}");
            Ok(Some(page(&html, &[(NOTE_FRAME, "b")])))
        }),
        // What these get cannot be written: nothing may be in the first, and only text in the others.
        (format!("<span><input {VIEW}>b</span>"), || {
            in_the_view("<input VIEW>", "<p>b</p>")
        }),
        (
            format!("<span><iframe {VIEW}><p>b</p></iframe></span>"),
            || in_the_view("<iframe VIEW></iframe>", "<p>b</p>"),
        ),
        (
            format!("<span><noscript {VIEW}><p>b</p></noscript></span>"),
            || in_the_view("<noscript VIEW></noscript>", "<p>b</p>"),
        ),
        (
            format!("<span><style {VIEW}><p>b</p></style></span>"),
            || in_the_view("<style VIEW></style>", "<p>b</p>"),
        ),
        (
            format!("<span><textarea {VIEW}>&lt;p&gt;b&lt;/p&gt;</textarea></span>"),
            || in_the_view("<textarea VIEW></textarea>", "<p>b</p>"),
        ),
        // A link of HTML is none in a drawing.
        (
            format!("<span><svg><g {VIEW}><a>b</a></g></svg></span>"),
            || in_the_view("<svg><g VIEW></g></svg>", "<a>b</a>"),
        ),
    ];
    let case = "notes/a.md :: html/strict-on";
    let waiver = format!("# A class\n# Decided by the maintainer on 2026-12-26.\nparts {case}\n");
    for (expected, parts) in cases {
        let reads = parts().unwrap().unwrap().tree();
        assert_eq!(reads, html::parse(&expected), "{expected}");
        // Once as Obsidian's page, and once as the one that is decided instead.
        for capture in [&*expected, "<p>not this</p>"] {
            let is_decided = capture != expected;
            let repository = Repository::new(&["a"]);
            for mode in ["strict-off", "strict-on"] {
                repository.capture(&format!("html/{mode}/a.html"), capture);
            }
            repository.record(&["a"]);
            repository.write(&format!("{}/notes/a.md.html", waived::PAGES), &expected);
            let vaults = repository.load();
            let waivers = if is_decided { &*waiver } else { "" };
            let waivers = waived::parse(waivers).unwrap();
            let decided = Decided::read(repository.0.path(), &waivers, "parts").unwrap();

            let candidate = InParts(parts);
            let results = report::run_with(&vaults, &candidate, decided);
            let found = results.cases.iter().find(|it| it.id == case).unwrap();
            assert!(!found.passes() && !found.is_waived(), "{expected}");
            let difference = match &found.waived {
                Some(waived) => waived.other.as_ref(),
                None => found.outcome.difference(),
            };
            let group = &difference.unwrap().group;
            assert!(group.starts_with("in another place"), "{group}");
            let shown =
                report::diff(repository.0.path(), &vaults, &candidate, &waivers, case).unwrap();
            assert!(shown.contains("in another place"), "{shown}");
        }
    }
}

/// The part that is asked for has nothing to see, and the page has the card.
#[test]
fn a_part_cannot_stand_in_for_a_card() {
    let capture = include_str!(
        "../../../test-fixtures/obsidian-parity/captures/links/html/strict-off/embed-files/other-csv.html"
    );
    let start = capture.find("<div class=\"file-embed-title\"").unwrap();
    let end = capture.rfind("</span></p>").unwrap();
    let (before, card) = (&capture[..start - 1], &capture[start..end]);
    let rest = &capture[end + "</span></p>".len()..];
    let ask = format!("{before} data-ns-part=\"k 1\"></span></p>");
    let behind = format!("{ask}{card}<p></p>{rest}");
    for frame in [
        "<!doctype html>",
        "<!---->",
        " ",
        "<span></span>",
        "<b></b>",
    ] {
        let answer = Answer::Parts(page(&behind, &[(frame, "")]));
        assert_ne!(answer.tree(), html::parse(capture), "{frame}");
    }
    let right = Answer::Parts(page(&format!("{ask}{rest}"), &[(card, "")]));
    assert_eq!(right.tree(), html::parse(capture));
    in_the_app(&right, capture);
}
