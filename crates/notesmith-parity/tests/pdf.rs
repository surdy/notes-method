//! Embedded PDFs. The pages in tests/pdf are what Obsidian 1.16.2 made of the notes quoted
//! here. `one.pdf` has one page and `three.pdf` three, `broken.pdf` is no PDF, `locked.pdf` has a
//! password.
//!
//! The pages were captured with tools/obsidian-capture as it was at commit 1370895 (`capture.py`
//! has the SHA-256 febec1cf…), except html.html, copy.html and class.html: it rejects their notes.
//! These three are from the tool at commit 9d7c2d0 (b3f70c69…).

mod common;

use common::Repository;
use notesmith_parity::candidates::{Candidate, Renderer};
use notesmith_parity::corpus::{Document, Vault};
use notesmith_parity::html::{Tree, parse};
use notesmith_parity::metadata::Fields;
use notesmith_parity::pdf::empty_viewers;
use notesmith_parity::report::{self, Outcome};
use notesmith_parity::rules::{self, Counts};
use std::time::{Duration, Instant};

const TEXT: &str = include_str!("pdf/text.html");
const OPTIONS: &str = include_str!("pdf/options.html");
const PLACES: &str = include_str!("pdf/places.html");
const UNREADABLE: &str = include_str!("pdf/unreadable.html");
const MISSING: &str = include_str!("pdf/missing.html");
const HTML: &str = include_str!("pdf/html.html");
const COPY: &str = include_str!("pdf/copy.html");
const CLASS: &str = include_str!("pdf/class.html");
const NESTED: &str = include_str!("pdf/nested.html");
const NESTED_HEIGHT: &str = include_str!("pdf/nested_height.html");
const HTML_HEIGHT: &str = include_str!("pdf/html_height.html");
const UNREADABLE_HEIGHT: &str = include_str!("pdf/unreadable_height.html");

/// What is compared of Obsidian's page, and how many viewers were emptied.
fn obsidian(page: &str) -> (Tree, usize) {
    let mut counts = Counts::default();
    let html = empty_viewers(page, &mut counts);
    (parse(&html).unwrap(), counts.get(&rules::PDF))
}

fn embed(src: &str, more: &str) -> String {
    format!(r#"<span class="internal-embed pdf-embed is-loaded" src="{src}"{more}></span>"#)
}

fn right_text() -> String {
    // before ![[three.pdf]] after
    //
    // next
    let embed = embed("three.pdf", r#" alt="three.pdf""#);
    format!("<p dir=\"auto\">before {embed} after</p>\n<p dir=\"auto\">next</p>")
}

#[test]
fn the_embed_stays_where_it_is_in_the_text() {
    assert_eq!(obsidian(TEXT), (parse(&right_text()).unwrap(), 1));
}

#[test]
fn options_alias_and_size_are_compared() {
    // ![[three.pdf#page=2|My file]]
    // ![[three.pdf#height=300|400x300]]
    // ![alt|300](three.pdf)
    let page = |embeds: [String; 3]| {
        let lines = embeds.map(|embed| format!("<p dir=\"auto\">{embed}</p>"));
        parse(&lines.join("\n")).unwrap()
    };
    let right = || {
        [
            embed("three.pdf#page=2", r#" alt="My file""#),
            embed(
                "three.pdf#height=300",
                r#" alt="three.pdf#height=300" width="400" height="300""#,
            ),
            embed("three.pdf", r#" alt="alt" width="300""#),
        ]
    };
    let (expected, count) = obsidian(OPTIONS);
    assert_eq!((&expected, count), (&page(right()), 3));
    for (index, from, to) in [
        (0, "page=2", "page=3"),
        (0, "#page=2", ""),
        (0, "three.pdf", "one.pdf"),
        (0, "My file", "three.pdf"),
        (0, r#" alt="My file""#, ""),
        (
            1,
            r#""three.pdf#height=300" alt"#,
            r#""three.pdf#height=301" alt"#,
        ),
        (1, r#" width="400""#, r#" width="401""#),
        (1, r#" height="300""#, ""),
        (2, r#" width="300""#, ""),
    ] {
        let mut wrong = right();
        wrong[index] = wrong[index].replacen(from, to, 1);
        assert_ne!(wrong[index], right()[index], "{from}");
        assert_ne!(expected, page(wrong), "hidden: {from} -> {to}");
    }
}

#[test]
fn what_is_around_the_embed_is_compared() {
    // - ![[one.pdf]], > ![[one.pdf]], # ![[one.pdf]] and a table with it in the first cell
    let embed = embed("one.pdf", r#" alt="one.pdf""#);
    let right = format!(
        "<ul>\n<li dir=\"auto\">{embed}</li>\n</ul>\n\
         <blockquote dir=\"auto\">\n<p>{embed}</p>\n</blockquote>\n\
         <h1 data-heading=\"![[one.pdf]]\" dir=\"auto\">{embed}</h1>\n\
         <table>\n<thead>\n<tr>\n<th>{embed}</th>\n</tr>\n</thead>\n</table>"
    );
    let (expected, count) = obsidian(PLACES);
    assert_eq!((&expected, count), (&parse(&right).unwrap(), 4));
    for (from, to) in [
        (format!("<th>{embed}</th>"), format!("<td>{embed}</td>")),
        (format!("<p>{embed}</p>"), embed.clone()),
        (format!("{embed}</li>"), format!("</li>{embed}")),
        (format!("{embed}</h1>"), "</h1>".into()),
    ] {
        let wrong = right.replacen(&from, &to, 1);
        assert_ne!(wrong, right);
        assert_ne!(expected, parse(&wrong).unwrap(), "hidden: {from} -> {to}");
    }
}

#[test]
fn a_file_that_cannot_be_shown_is_still_embedded() {
    // ![[broken.pdf]]
    // ![[locked.pdf]]
    let line = |name: &str| {
        let embed = embed(name, &format!(r#" alt="{name}""#));
        format!("<p dir=\"auto\">{embed}</p>")
    };
    let right = format!("{}\n{}", line("broken.pdf"), line("locked.pdf"));
    assert_eq!(obsidian(UNREADABLE), (parse(&right).unwrap(), 2));
}

#[test]
fn a_missing_file_and_a_note_stay_as_they_are() {
    // ![[nope.pdf]]
    // ![[text]]
    let (page, count) = obsidian(MISSING);
    let right = parse(
        &(r#"<p dir="auto"><span class="internal-embed is-loaded file-embed mod-empty-attachment" src="nope.pdf" alt="nope.pdf">“nope.pdf” could not be found.</span></p>
<p dir="auto"><span class="internal-embed markdown-embed inline-embed is-loaded" src="text" alt="text"><div class="embed-title markdown-embed-title">text</div><div class="markdown-embed-content"><div class="markdown-preview-view markdown-rendered show-indentation-guide">"#
            .to_string()
            + &right_text()
            + "</div></div></span></p>"),
    )
    .unwrap();
    // Only the PDF in the embedded note is taken out.
    assert_eq!((&page, count), (&right, 1));
    let pdf = embed("nope.pdf", r#" alt="nope.pdf""#);
    let as_pdf = parse(&format!("<p dir=\"auto\">{pdf}</p>")).unwrap();
    assert_ne!(page[..as_pdf.len()], as_pdf);
}

#[test]
fn html_in_a_note_can_ask_for_a_viewer() {
    // a <span class="internal-embed mine" title="t" style="color: red" src="one.pdf">inside</span> b
    let right = r#"<p dir="auto">a <span class="internal-embed mine pdf-embed is-loaded" title="t" style="color: red;" src="one.pdf"></span> b</p>"#;
    let (expected, count) = obsidian(HTML);
    assert_eq!((&expected, count), (&parse(right).unwrap(), 1));
    for (from, to) in [
        ("color: red;", "color: blue;"),
        (r#" style="color: red;""#, ""),
        (" mine", ""),
        (r#" title="t""#, ""),
        ("></span>", ">inside</span>"),
    ] {
        let wrong = parse(&right.replacen(from, to, 1)).unwrap();
        assert_ne!(expected, wrong, "hidden: {from} -> {to}");
    }
}

#[test]
fn a_viewer_can_be_without_the_last_canvas() {
    // ![[one.pdf]]
    //
    // a <span class="internal-embed" style="height: 9px" src="one.pdf"></span> b
    //
    // Only the first has a `canvasWrapper` behind the container. The second viewer wrote its
    // own height over that from the note.
    assert!(HTML_HEIGHT.contains("</div></div></span> b</p>"));
    let right = format!(
        "<p dir=\"auto\">{}</p>\n<p dir=\"auto\">a {} b</p>",
        embed("one.pdf", r#" alt="one.pdf""#),
        embed("one.pdf", "")
    );
    assert_eq!(obsidian(HTML_HEIGHT), (parse(&right).unwrap(), 2));
}

#[test]
fn html_in_a_note_that_looks_like_a_viewer_is_compared_in_full() {
    // <span class="internal-embed pdf-embed is-loaded" src="broken.pdf">
    // <input class="pdf-page-input" max="0">mine</span>, and a copy of all that is in the
    // viewer of broken.pdf.
    for page in [CLASS, COPY] {
        assert!(page.contains(r#"class="internal-embed pdf-embed is-loaded""#));
        assert_eq!(obsidian(page), (parse(page).unwrap(), 0));
    }
}

#[test]
fn a_viewer_does_not_vouch_for_html_around_it() {
    // <div><span class="internal-embed pdf-embed is-loaded" src="broken.pdf"><div class="pdf-toolbar">
    //
    // hidden **text**
    //
    // </div><div class="pdf-container">
    //
    // ![[broken.pdf]]
    //
    // </div></span></div>
    //
    // And the same with one.pdf and style="height: 9px;".
    for (page, name, style) in [
        (NESTED, "broken.pdf", ""),
        (NESTED_HEIGHT, "one.pdf", r#" style="height: 9px;""#),
    ] {
        let outer = format!(
            r#"<span class="internal-embed pdf-embed is-loaded" src="{name}"{style}><div class="pdf-toolbar">"#
        );
        let inner = embed(name, &format!(r#" alt="{name}""#));
        let right = format!(
            "<div>{outer}\n<p dir=\"auto\">hidden <strong>text</strong></p>\n</div>\
             <div class=\"pdf-container\">\n<p dir=\"auto\">{inner}</p>\n</div></span></div>"
        );
        let (expected, count) = obsidian(page);
        assert_eq!((&expected, count), (&parse(&right).unwrap(), 1), "{name}");

        let mut wrong = vec![
            format!("<div>{}</div>", embed(name, "")),
            format!("<div>{}</div>", embed(name, style)),
            right.replacen("hidden ", "", 1),
            right.replacen("<strong>text</strong>", "text", 1),
            right.replacen(&inner, "", 1),
        ];
        if !style.is_empty() {
            wrong.push(right.replacen(style, "", 1));
        }
        for wrong in wrong {
            assert_ne!(wrong, right);
            assert_ne!(expected, parse(&wrong).unwrap(), "hidden: {wrong}");
        }
    }
}

#[test]
fn many_nested_embeds_are_searched_quickly() {
    let start =
        r#"<span class="internal-embed pdf-embed is-loaded" src="x"><div class="pdf-toolbar">"#;
    let page = format!("{}{}", start.repeat(3000), "</div></span>".repeat(3000));
    let started = Instant::now();
    assert!(left_alone(&page));
    // It takes a fraction of a second, and took over a minute when each embed was searched to
    // its end.
    assert!(started.elapsed() < Duration::from_secs(20));
}

fn left_alone(page: &str) -> bool {
    let mut counts = Counts::default();
    empty_viewers(page, &mut counts) == page && counts == Counts::default()
}

#[test]
fn only_a_whole_viewer_is_taken_out() {
    assert!(!left_alone(TEXT));
    for (from, to) in [
        ("internal-embed ", ""),
        ("pdf-embed ", ""),
        (" is-loaded", ""),
        (r#" src="three.pdf""#, ""),
        (
            r#"<div class="pdf-toolbar">"#,
            r#"x<div class="pdf-toolbar">"#,
        ),
        (
            r#"<div class="pdf-toolbar">"#,
            r#"<!--x--><div class="pdf-toolbar">"#,
        ),
        (
            r#"<div class="pdf-toolbar">"#,
            r#"<p></p><div class="pdf-toolbar">"#,
        ),
        (r#"<div class="pdf-toolbar">"#, r#"<div class="other">"#),
        (r#"<div class="pdf-container">"#, r#"<div class="other">"#),
        (
            r#"<div class="pdf-container">"#,
            r#"</div><div class="pdf-container">"#,
        ),
        ("</span> after", "<div></div></span> after"),
        ("</span> after", r#"<div class="other"></div></span> after"#),
        ("</span> after", "more</span> after"),
        ("</span> after", "</b> after"),
        ("</span> after", ""),
        (r#" autocorrect="off""#, ""),
        (r#" autocorrect="off""#, r#" autocorrect="on""#),
        (r#"<input autocapitalize"#, r#"<img autocapitalize"#),
        ("pdf-page-input", "other"),
        // Whole classes only.
        ("internal-embed ", "my-internal-embed "),
        ("pdf-embed ", "pdf-embedded "),
        ("pdf-page-input", "pdf-page-inputs"),
        // Each part is a div, and all are there.
        (r#"<div class="pdf-toolbar">"#, r#"<p class="pdf-toolbar">"#),
        (r#"<div class="canvasWrapper"><canvas role"#, "<canvas role"),
        (r#" max="3""#, ""),
        // End tags fit.
        ("</button>", "</b>"),
        // Both fields are where the viewer has them.
        ("pdf-findbar pdf-toolbar", "pdf-toolbar"),
        ("pdf-search-wrapper", "other"),
        ("pdf-content-container ", ""),
        ("search-input-container global", "global"),
        ("pdf-toolbar-left", "pdf-toolbar-right"),
        // Nothing in it is an embed.
        ("pdf-toolbar-left", "pdf-toolbar-left internal-embed"),
    ] {
        let other = TEXT.replacen(from, to, 1);
        assert_ne!(other, TEXT, "{from}");
        assert!(left_alone(&other), "{from} -> {to}");
    }
    let span = &TEXT[TEXT.find("<span").unwrap()..TEXT.find(" after").unwrap()];
    for (before, after) in [
        ("<!--", "-->"),
        ("<style>", "</style>"),
        ("<iframe>", "</iframe>"),
        ("<script>", "</script>"),
        ("<xmp>", "</xmp>"),
        ("<!-- <b>", "-->"),
    ] {
        assert!(left_alone(&format!("{before}{span}{after}")), "{before}");
    }
    // A `>` in an attribute does not end the tag.
    let page = TEXT.replacen(r#" alt="three.pdf""#, r#" alt="a>b""#, 1);
    assert_eq!(obsidian(&page).1, 1);
    // The search field deeper than the viewer has it.
    let start = TEXT.find("<input autocapitalize").unwrap();
    let end = start + TEXT[start..].find('>').unwrap() + 1;
    let (before, field, after) = (&TEXT[..start], &TEXT[start..end], &TEXT[end..]);
    assert!(left_alone(&format!("{before}<div>{field}</div>{after}")));
    // A part of the wrong kind, with the end tag that fits it.
    let canvas = TEXT.rfind(r#"<div class="canvasWrapper">"#).unwrap();
    let last = TEXT[canvas..]
        .replacen("<div", "<p", 1)
        .replacen("</div>", "</p>", 1);
    assert!(left_alone(&format!("{}{last}", &TEXT[..canvas])));
    // A viewer with nothing but the toolbar.
    let container = TEXT.find(r#"<div class="pdf-container">"#).unwrap();
    let end = canvas + TEXT[canvas..].find("</span>").unwrap();
    assert!(left_alone(&format!(
        "{}{}",
        &TEXT[..container],
        &TEXT[end..]
    )));
    assert!(left_alone(&format!(
        "<p title=\"{}\">",
        "<span class='pdf-embed'>"
    )));
}

#[test]
fn only_the_height_of_the_viewer_is_dropped() {
    let style = |style: &str| {
        let page = TEXT.replacen("height: 724px;", style, 1);
        assert_ne!(page, TEXT);
        let html = empty_viewers(&page, &mut Counts::default());
        let style = html.split_once("style=\"").map(|(_, rest)| rest);
        style.map(|rest| rest.split_once('"').unwrap().0.to_string())
    };
    assert_eq!(style("height: 371.333px;"), None);
    assert_eq!(style("color: red; height: 9px;").unwrap(), "color: red;");
    for kept in [
        "height: 50%;",
        "max-height: 9px;",
        "height: 9px; color: red;",
        "width: 9px;",
        "height: infpx;",
        "height: NaNpx;",
        "height: 1e3px;",
        "height: -5px;",
        "height: px;",
        "height: 5.px;",
        "",
    ] {
        assert_eq!(style(kept).unwrap(), kept);
    }
}

#[test]
fn an_unreadable_file_has_only_the_height_from_its_options() {
    // ![[broken.pdf#height=300]]
    let right = embed(
        "broken.pdf#height=300",
        r#" alt="broken.pdf &gt; height=300""#,
    );
    let right = parse(&format!("<p dir=\"auto\">{right}</p>")).unwrap();
    assert_eq!(obsidian(UNREADABLE_HEIGHT), (right, 1));

    let keeps = |options: &str, height: &str| {
        let page = UNREADABLE_HEIGHT
            .replacen(
                r##"src="broken.pdf#height=300""##,
                &format!(r#"src="broken.pdf{options}""#),
                1,
            )
            .replacen("height: 338px;", &format!("height: {height}px;"), 1);
        let mut counts = Counts::default();
        let html = empty_viewers(&page, &mut counts);
        assert_eq!(counts.get(&rules::PDF), 1);
        html.contains(&format!(r#" style="height: {height}px;""#))
    };
    for options in [
        "#height=300",
        "#height=300.5",
        "#height=300px",
        "#page=2&amp;height=300",
    ] {
        assert!(!keeps(options, "338"), "{options}");
        // Anything else is from the note.
        for height in ["9", "300", "339", "338.5"] {
            assert!(keeps(options, height), "{options}: {height}");
        }
    }
    for options in [
        "",
        "#",
        "#page=2",
        "#height=",
        "#height=abc",
        "#HEIGHT=300",
        "#height=4294967295",
    ] {
        assert!(keeps(options, "338"), "{options}");
    }
}

#[test]
fn cut_off_pages_do_not_panic() {
    for end in (0..TEXT.len()).step_by(17) {
        empty_viewers(&TEXT[..end], &mut Counts::default());
        empty_viewers(&TEXT[end..], &mut Counts::default());
    }
    for odd in [
        "<",
        "</",
        "<>",
        "< a",
        "<a b=\"",
        "<a b=c>",
        "</a b=\"c\">",
        "<!--",
        "é<é=\"é\">é",
    ] {
        assert_eq!(empty_viewers(odd, &mut Counts::default()), odd);
    }
}

struct Fixed(&'static str);

impl Candidate for Fixed {
    fn name(&self) -> &'static str {
        "fixed"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(Fixed(self.0))
    }
}

impl Renderer for Fixed {
    fn html(&self, _: &Document, _: bool) -> anyhow::Result<String> {
        Ok(self.0.into())
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(Fields::new())
    }
}

#[test]
fn the_report_counts_them_and_nobody_else_may_leave_the_inside_out() {
    let repository = Repository::new(&["a"]);
    for page in ["html/strict-off", "html/strict-on"] {
        repository.capture(&format!("{page}/a.html"), TEXT);
    }
    let vaults = repository.load();
    let run = |html: String| report::run(&vaults, &Fixed(html.leak()));

    let right = run(right_text());
    assert_eq!(right.cases[0].outcome, Outcome::Pass);
    assert_eq!(right.obsidian_rules.get(&rules::PDF), 2);
    let text = report::print(&[right], 0);
    let line = text
        .lines()
        .find(|line| line.starts_with("pdf-viewer"))
        .unwrap();
    assert_eq!(line.split_whitespace().nth(1), Some("2"));

    // Whatever a candidate puts into the embed counts, even if it is what Obsidian has there.
    let copy = run(TEXT.into());
    assert!(matches!(copy.cases[0].outcome, Outcome::Fail(_)));
    assert_eq!(copy.candidate_rules.get(&rules::PDF), 0);
    let missing = run(MISSING.into());
    assert!(matches!(missing.cases[0].outcome, Outcome::Fail(_)));
}
