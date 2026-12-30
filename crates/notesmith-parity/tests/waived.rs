//! What a waiver hides, and what it must not.

mod common;

use common::Repository;
use notesmith_parity::candidates::{Candidate, Renderer};
use notesmith_parity::corpus::{Document, Vault};
use notesmith_parity::json;
use notesmith_parity::metadata::Fields;
use notesmith_parity::parts::{Part, Parts};
use notesmith_parity::report::{self, Decided, Results};
use notesmith_parity::waived::{self, Waiver};
use std::cell::Cell;
use std::collections::BTreeSet;

const HEAD: &str = "# 1. A class\n# Decided by the maintainer on 2026-12-26.\n";
const OFF: &str = "notes/a.md :: html/strict-off";
const ON: &str = "notes/a.md :: html/strict-on";

fn waivers(cases: &[&str]) -> Vec<Waiver> {
    let lines: String = cases.iter().map(|case| format!("fake {case}\n")).collect();
    waived::parse(&format!("{HEAD}{lines}")).unwrap()
}

#[test]
fn a_waiver_has_a_class_a_decision_and_a_page() {
    let text = format!(
        "# About the file.\n\n{HEAD}ofm {OFF}\nofm {ON}\n\n{}ofm notes/b c.md :: html/strict-on\n",
        HEAD.replace("1. A", "2. Another")
    );
    let all = waived::parse(&text).unwrap();
    let cases: Vec<_> = all
        .iter()
        .map(|it| (&it.class[..2], &it.case[..]))
        .collect();
    assert_eq!(
        cases,
        [
            ("1.", OFF),
            ("1.", ON),
            ("2.", "notes/b c.md :: html/strict-on")
        ]
    );
    assert_eq!(all[0].candidate, "ofm");
    assert!(waived::parse("").unwrap().is_empty());

    let good = format!("{HEAD}ofm {OFF}\n");
    assert!(waived::parse(&good).is_ok());
    for (from, to) in [
        (
            "# 1. A class\n# Decided by the maintainer on 2026-12-26.\n",
            "",
        ),
        ("# 1. A class\n", "#\n"),
        ("the maintainer", "me"),
        ("2026-12-26", "a day"),
        ("2026-12-26", "2026-12-2x"),
        ("12-26.\n", "12-26.\n\n"),
        ("ofm notes", "notes"),
        (" :: html/strict-off", ""),
        ("html/strict-off", "tags"),
        (
            "strict-off\n",
            "strict-off\nofm notes/a.md :: html/strict-off\n",
        ),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good, "{from}");
        assert!(waived::parse(&bad).is_err(), "{bad}");
    }
    // Also in another class.
    assert!(waived::parse(&format!("{good}\n{good}")).is_err());
}

/// Gives the same page and the same tags for each note.
struct Fake(&'static str, &'static str);

impl Candidate for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(Fake(self.0, self.1))
    }
}

impl Renderer for Fake {
    fn html(&self, _: &Document, _: bool) -> anyhow::Result<String> {
        anyhow::ensure!(!self.0.is_empty(), "no page");
        Ok(self.0.into())
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(Fields::from([(
            "tags".to_string(),
            Some(json::parse(self.1)?),
        )]))
    }
}

/// The page that is decided for both cases of `a`.
const DECIDED: &str = "<p>a</p>\n";

fn run(page: &'static str, waivers: &[Waiver]) -> Results {
    let repository = Repository::new(&["a", "b"]);
    repository.write(&format!("{}/notes/a.md.html", waived::PAGES), DECIDED);
    let vaults = repository.load();
    let fake = Fake(page, "[]");
    let decided = Decided::read(repository.0.path(), waivers, "fake").unwrap();
    report::run_with(&vaults, &fake, decided)
}

#[test]
fn only_the_page_that_is_decided_is_waived() {
    for (page, is_waived) in [
        ("<p>a</p>", true),
        // As with a page of Obsidian, how it is written does not matter.
        ("<P >&#97;</p>", true),
        ("<p dir=ltr>a</p>", false),
        ("<p class=a>a</p>", false),
        ("<p>a</p><p>b</p>", false),
        ("<p>a <a href=b>c</a></p>", false),
        ("<p><b>a</b></p>", false),
        ("<p>b</p>", false),
        ("<div>a</div>", false),
        ("a", false),
        ("", false),
    ] {
        let results = run(page, &waivers(&[OFF]));
        let pages = results
            .cases
            .iter()
            .filter(|it| it.kind.starts_with("html"));
        for case in pages {
            assert!(!case.passes());
            let expected = is_waived && case.id == OFF;
            assert_eq!(case.is_waived(), expected, "{page} {}", case.id);
        }
    }
    // One that is as in Obsidian needs none, and that is for `check` to say.
    let results = run(common::PAGE, &waivers(&[OFF]));
    assert!(results.cases.iter().all(|case| case.waived.is_none()));
    // Nor does one for another candidate count.
    let mut waivers = waivers(&[OFF]);
    waivers[0].candidate = "other".into();
    let results = run("<p>a</p>", &waivers);
    assert!(results.cases.iter().all(|case| case.waived.is_none()));
}

#[test]
fn the_report_counts_waived_and_failing_apart() {
    let line = |text: &str, start: &str| {
        let line = text.lines().find(|line| line.starts_with(start)).unwrap();
        line.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let text = report::print(&[run("<p>a</p>", &waivers(&[OFF]))], 5);
    assert_eq!(
        line(&text, "html/strict-off"),
        "html/strict-off 0/2 1 waived 1 failing"
    );
    assert_eq!(
        line(&text, "html/strict-on"),
        "html/strict-on 0/2 2 failing"
    );
    assert_eq!(line(&text, "all waived"), "all waived 1");
    // With `metadata/tags` of both notes.
    assert_eq!(line(&text, "all failing"), "all failing, with extra 5");
    assert_eq!(
        line(&text, "notes "),
        "notes 0/4 1 waived 3 failing, 0/2 2 failing"
    );
    assert_eq!(line(&text, "    1  1. A"), "1 1. A class");
    // It is no difference to look into.
    assert!(!text.contains(OFF) && text.contains(ON), "{text}");

    let text = report::print(&[run("<p>b</p>", &waivers(&[OFF]))], 5);
    assert_eq!(line(&text, "all waived"), "all waived 0");
    assert_eq!(line(&text, "    0  1. A"), "0 1. A class");
    assert!(
        text.contains(&format!("not {OFF}\n           what is decided differs in")),
        "{text}"
    );
}

/// Right only when it is asked again.
struct Second(Cell<bool>);

impl Candidate for Second {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        let is_first = self.0.replace(false);
        Box::new(Fake(
            if is_first { "<p>wrong</p>" } else { "<p>a</p>" },
            "[]",
        ))
    }
}

#[test]
fn the_verdict_and_the_waiver_are_about_one_answer() {
    let repository = Repository::new(&["a"]);
    repository.write(&format!("{}/notes/a.md.html", waived::PAGES), DECIDED);
    let decided = Decided::read(repository.0.path(), &waivers(&[OFF]), "fake").unwrap();
    let candidate = Second(Cell::new(true));
    let results = report::run_with(&repository.load(), &candidate, decided);
    let case = results.cases.iter().find(|it| it.id == OFF).unwrap();
    assert!(case.waived.is_some() && !case.is_waived());
}

/// Such as that of 300 callouts, which is too deep.
#[test]
fn a_waiver_does_not_need_the_capture() {
    let repository = Repository::new(&["a"]);
    repository.write(&format!("{}/notes/a.md.html", waived::PAGES), DECIDED);
    let mut vaults = repository.load();
    let page = vaults[0].documents[0].pages[0].as_mut().unwrap();
    page.html = "<div>".repeat(514);
    for (page, is_waived) in [("<p>a</p>", true), ("<p>b</p>", false)] {
        let decided = Decided::read(repository.0.path(), &waivers(&[OFF]), "fake").unwrap();
        let results = report::run_with(&vaults, &Fake(page, "[]"), decided);
        let case = results.cases.iter().find(|it| it.id == OFF).unwrap();
        assert!(!case.passes());
        assert_eq!(case.is_waived(), is_waived);
    }
}

#[test]
fn a_page_that_cannot_be_compared_is_a_mistake() {
    let repository = Repository::new(&["a"]);
    let page = format!("{}a{}", "<div>".repeat(514), "</div>".repeat(514));
    repository.write(&format!("{}/notes/a.md.html", waived::PAGES), &page);
    let found = waived::unmatched(repository.0.path(), &waivers(&[OFF])).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("nested deeper"), "{found:?}");
}

#[test]
fn what_only_notesmith_has_can_be_waived() {
    let repository = Repository::new(&["a", "b"]);
    repository.write(&format!("{}/notes/a.md.html", waived::PAGES), DECIDED);
    let mut vaults = repository.load();
    for document in &mut vaults[0].documents {
        document.pages[0].as_mut().unwrap().html.clear();
    }
    let decided = Decided::read(repository.0.path(), &waivers(&[OFF]), "fake").unwrap();
    let results = report::run_with(&vaults, &Fake("<p>a</p>", "[]"), decided);
    let text = report::print(&[results], 0);
    let line = text.lines().find(|it| it.starts_with("html/strict-off"));
    let line: Vec<_> = line.unwrap().split_whitespace().collect();
    assert_eq!(line.join(" "), "html/strict-off 0/0 1 extra 1 waived extra");
}

#[test]
fn a_waiver_is_for_a_known_failure() {
    let known: BTreeSet<_> = [OFF, "notes/z.md :: html/strict-on"]
        .map(String::from)
        .into();
    let mistakes = |page, cases: &[&str]| {
        let waivers = waivers(cases);
        waived::mistakes(&waivers, &run(page, &[]), &known)
    };
    assert_eq!(mistakes("<p>a</p>", &[OFF]), [""; 0]);
    // The parser of today may have other mistakes there. The report shows them.
    assert_eq!(mistakes("<p>b</p>", &[OFF]), [""; 0]);
    assert_eq!(mistakes(common::PAGE, &[OFF]), [format!("{OFF} passes")]);
    assert_eq!(
        mistakes("<p>a</p>", &[OFF, ON, "notes/z.md :: html/strict-on"]),
        [
            format!("{ON} is not on the list of known failures"),
            "notes/z.md :: html/strict-on is no case".to_string()
        ]
    );
    let waivers = waivers(&[OFF]);
    assert_eq!(waived::of_nobody(&waivers, &["fake", "other"]), [""; 0]);
    assert_eq!(
        waived::of_nobody(&waivers, &["other"]),
        [format!("fake {OFF}")]
    );
    // Those of another candidate are not looked at.
    let mut other = run(common::PAGE, &[]);
    other.candidate = "other".into();
    assert_eq!(waived::mistakes(&waivers, &other, &known), [""; 0]);
}

#[test]
fn each_waiver_has_a_page_and_each_page_a_waiver() {
    let repository = Repository::new(&["a", "b"]);
    let path = repository.0.path();
    let write = |file: &str, page: &str| {
        repository.write(&format!("{}/notes/{file}", waived::PAGES), page);
    };
    let unmatched = |cases: &[&str]| waived::unmatched(path, &waivers(cases)).unwrap();
    assert_eq!(unmatched(&[]), [""; 0]);
    let none = |case: &str| format!("{case} has no page in {}", waived::PAGES);
    assert_eq!(unmatched(&[OFF, ON]), [none(OFF), none(ON)]);

    // One for each case.
    write("a.md.strict-on.html", "on\n\n");
    assert_eq!(unmatched(&[OFF, ON]), [none(OFF)]);
    write("a.md.strict-off.html", "off\r\n");
    assert_eq!(unmatched(&[OFF, ON]), [""; 0]);
    assert_eq!(waived::page(path, ON).unwrap(), "on\n");
    assert_eq!(waived::page(path, OFF).unwrap(), "off");
    assert_eq!(
        unmatched(&[ON]),
        ["notes/a.md.strict-off.html is the page of no case"]
    );
    // One for both too, and then it is not clear which one counts.
    write("a.md.html", "both");
    let two = unmatched(&[ON, OFF]);
    assert_eq!(two.len(), 2);
    assert!(two[0].contains("two pages"), "{two:?}");

    write("c/b.md.html", "");
    write("b.html", "");
    assert_eq!(
        unmatched(&[ON, OFF])[2..],
        [
            "notes/b.html is the page of no case",
            "notes/c/b.md.html is the page of no case"
        ]
    );
}

#[test]
fn a_waiver_without_its_page_is_an_error() {
    let repository = Repository::new(&["a"]);
    assert!(Decided::read(repository.0.path(), &waivers(&[OFF]), "fake").is_err());
}

#[test]
fn metadata_can_be_waived_too() {
    const CASE: &str = "notes/a.md :: metadata/tags";
    let repository = Repository::new(&["a", "b"]);
    let path = repository.0.path();
    let waivers = waivers(&[CASE]);
    assert_eq!(waived::unmatched(path, &waivers).unwrap().len(), 1);
    let file = format!("{}/notes/a.md.tags.json", waived::PAGES);
    repository.write(&file, "[{\"tag\": \"#y\"}]\n");
    assert_eq!(waived::unmatched(path, &waivers).unwrap(), [""; 0]);
    let vaults = repository.load();
    let run = |tags| {
        let fake = Fake(common::PAGE, tags);
        let decided = Decided::read(path, &waivers, "fake").unwrap();
        let results = report::run_with(&vaults, &fake, decided);
        let found = results.cases.iter().filter(|it| it.is_waived());
        let found: Vec<_> = found.map(|it| it.id.clone()).collect();
        let diff = report::diff(path, &vaults, &fake, &waivers, CASE).unwrap();
        (found, diff)
    };
    let (found, diff) = run(r##"[{"tag": "#y"}]"##);
    assert_eq!(found, [CASE]);
    assert!(diff.ends_with("What is decided: no difference\n"), "{diff}");
    for tags in [
        "[]",
        r##"[{"tag": "#z"}]"##,
        r##"[{"tag": "#y"}, {"tag": "#y"}]"##,
        // As in Obsidian, which needs no waiver.
        r##"[{"tag": "#x"}]"##,
    ] {
        let (found, diff) = run(tags);
        assert_eq!(found, [""; 0], "{tags}");
        assert!(diff.contains("- What is decided\n+ fake\n"), "{diff}");
    }
    // No JSON is a mistake in the file.
    repository.write(&file, "[");
    assert_eq!(waived::unmatched(path, &waivers).unwrap().len(), 1);
    assert!(Decided::read(path, &waivers, "fake").is_err());
}

/// A note in a paragraph, of which the last part has the text.
struct InParts(&'static str);

impl Candidate for InParts {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(InParts(self.0))
    }
}

impl Renderer for InParts {
    fn html(&self, _: &Document, _: bool) -> anyhow::Result<String> {
        Ok("not this".into())
    }

    fn parts(&self, _: &Document, _: bool) -> anyhow::Result<Option<Parts>> {
        let part = |frame: &str, html: &str| Part {
            frame: frame.into(),
            html: html.into(),
        };
        Ok(Some(Parts {
            key: "k".into(),
            parts: vec![
                part("", r#"<p>a <span data-ns-part="k 1"></span></p>"#),
                part(r#"<div class="markdown-preview-view"></div>"#, self.0),
            ],
        }))
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(Fields::new())
    }
}

#[test]
fn a_waiver_is_for_the_whole_page_that_comes_in_parts() {
    let repository = Repository::new(&["a"]);
    // As Obsidian saves such a page, which does not read back like that.
    repository.write(
        &format!("{}/notes/a.md.html", waived::PAGES),
        "<p>a <span><div class=\"markdown-preview-view\"><p>b</p></div></span></p>\n",
    );
    let vaults = repository.load();
    let waivers = waivers(&[OFF]);
    for (part, is_waived) in [("<p>b</p>", true), ("<p>c</p>", false), ("", false)] {
        let candidate = InParts(part);
        let decided = Decided::read(repository.0.path(), &waivers, "fake").unwrap();
        let results = report::run_with(&vaults, &candidate, decided);
        for case in results
            .cases
            .iter()
            .filter(|it| it.kind.starts_with("html"))
        {
            assert!(!case.passes());
            assert_eq!(case.is_waived(), is_waived && case.id == OFF, "{part}");
        }
        let text = report::diff(repository.0.path(), &vaults, &candidate, &waivers, OFF).unwrap();
        let ends = text.ends_with("\nWhat is decided: no difference\n");
        assert_eq!(ends, is_waived, "{text}");
    }
}

/// A saved page has a line break at the start of a `pre` as it was there. HTML that is still to be read needs one more.
#[test]
fn a_line_break_at_the_start_of_a_pre_counts() {
    let embed = |html: &str| {
        format!("<p>a <span><div class=\"markdown-preview-view\">{html}</div></span></p>")
    };
    let given = [
        "<pre>\n\nb</pre>",
        "<pre>\nb</pre>",
        "<pre>b</pre>",
        "<pre>\n\n\nb</pre>",
        "<pre>\n\nc</pre>",
        "<pre>\n\n b</pre>",
    ];
    for (saved, same) in [
        ("<pre>\nb</pre>", &given[..1]),
        ("<PRE>\nb</PRE>", &given[..1]),
        ("<pre>&#10;b</pre>", &given[..1]),
        ("<pre>\r\nb</pre>", &given[..1]),
        ("<pre>b</pre>", &given[1..3]),
    ] {
        let repository = Repository::new(&["a"]);
        repository.capture("html/strict-off/a.html", &embed(saved));
        repository.capture("html/strict-on/a.html", saved);
        repository.write(&format!("{}/notes/a.md.html", waived::PAGES), saved);
        let vaults = repository.load();
        let passes = |candidate: &dyn Candidate, waivers: &[Waiver], id: &str| {
            let decided = Decided::read(repository.0.path(), waivers, "fake").unwrap();
            let results = report::run_with(&vaults, candidate, decided);
            let case = results.cases.iter().find(|case| case.id == id).unwrap();
            (case.passes(), case.is_waived())
        };
        for html in given {
            let is_same = same.contains(&html);
            // In parts, as a text, and against the page that is decided instead.
            assert_eq!(
                passes(&InParts(html), &[], OFF).0,
                is_same,
                "{saved:?} {html:?}"
            );
            assert_eq!(
                passes(&Fake(html, "[]"), &[], ON).0,
                is_same,
                "{saved:?} {html:?}"
            );
            let waived = passes(&Fake(html, "[]"), &waivers(&[OFF]), OFF);
            assert_eq!(waived, (false, is_same), "{saved:?} {html:?}");
        }
    }
}

/// The elements of SVG have the same names, but nothing is left out there. One in a note goes, so it is
/// an icon of the app.
#[test]
fn a_line_break_at_the_start_of_an_element_of_svg_counts() {
    let repository = Repository::new(&["a"]);
    repository.capture(
        "html/strict-off/a.html",
        "<svg class=\"svg-icon\"><textarea>\nx</textarea></svg>",
    );
    repository.capture("html/strict-on/a.html", "<p>a</p>");
    let vaults = repository.load();
    for (html, is_same) in [
        (
            "<svg class=\"svg-icon\"><textarea>\nx</textarea></svg>",
            true,
        ),
        (
            "<svg class=\"svg-icon\"><textarea>\n\nx</textarea></svg>",
            false,
        ),
        (
            "<svg class=\"svg-icon\"><textarea>x</textarea></svg>",
            false,
        ),
    ] {
        let decided = Decided::read(repository.0.path(), &[], "fake").unwrap();
        let results = report::run_with(&vaults, &Fake(html, "[]"), decided);
        let case = results.cases.iter().find(|case| case.id == OFF).unwrap();
        assert_eq!(case.passes(), is_same, "{html:?}");
    }
}

#[test]
fn diff_shows_both_pages() {
    let repository = Repository::new(&["a"]);
    repository.write(&format!("{}/notes/a.md.html", waived::PAGES), DECIDED);
    let vaults = repository.load();
    let diff = |page: &'static str, waivers: &[Waiver]| {
        let fake = Fake(page, "[]");
        report::diff(repository.0.path(), &vaults, &fake, waivers, OFF).unwrap()
    };
    let waivers = waivers(&[OFF]);
    let text = diff("<p>a</p>", &waivers);
    assert!(text.starts_with("- Obsidian\n+ fake\n"), "{text}");
    assert!(
        text.ends_with("\nWhat is decided: no difference\n"),
        "{text}"
    );
    let text = diff("<p>b</p>", &waivers);
    let decided = text.split_once("- What is decided\n+ fake\n");
    assert!(decided.is_some_and(|(_, it)| it.contains('b')), "{text}");
    let mut of_another = waivers.clone();
    of_another[0].candidate = "other".into();
    for waivers in [&[][..], &of_another] {
        let text = diff("<p>b</p>", waivers);
        assert!(!text.contains("decided"), "{text}");
    }
}
