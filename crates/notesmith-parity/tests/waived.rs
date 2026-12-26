//! What a waiver hides, and what it must not.

mod common;

use common::Repository;
use notesmith_parity::candidates::{Candidate, Renderer};
use notesmith_parity::corpus::{Document, Vault};
use notesmith_parity::html;
use notesmith_parity::metadata::Fields;
use notesmith_parity::report::{self, Results};
use notesmith_parity::waived::{self, Part, Waiver};
use std::collections::BTreeSet;

const HEAD: &str = "# 1. A class\n# Decided by the maintainer on 2026-12-26.\nwithout: p[dir]\n";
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
            .replace("p[dir]", "iframe, around form, img[src]")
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
    assert_eq!(
        all[2].parts,
        [
            Part::Whole("iframe".into()),
            Part::Around("form".into()),
            Part::Attribute("img".into(), "src".into())
        ]
    );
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
        ("without: p[dir]\n", ""),
        ("p[dir]", ""),
        ("p[dir]", "p[]"),
        ("p[dir]", "p, "),
        ("p[dir]", "around p[dir]"),
        ("p[dir]", "*"),
        ("without: p[dir]\n", "without: p[dir]\n\n"),
        ("ofm notes", "notes"),
        (" :: html/strict-off", ""),
        ("html/strict-off", "metadata/tags"),
        ("ofm notes/a.md :: html/strict-off\n", ""),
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

#[test]
fn only_what_is_waived_is_left_out() {
    for (page, parts, expected) in [
        ("a<i>b<b>c</b></i>d", "i", "ad"),
        ("a<i>b<b>c</b></i>d", "around i", "ab<b>c</b>d"),
        ("<i><i>a</i>b</i><u>c</u>", "around i", "ab<u>c</u>"),
        (
            "<div><i><b>a</b></i></div>b",
            "around i, around div",
            "<b>a</b>b",
        ),
        ("<i>a</i><u>b</u>", "i, around u", "b"),
        (
            "<i id=a class=b>c</i><b id=a>d</b>",
            "i[id]",
            "<i class=b>c</i><b id=a>d</b>",
        ),
        ("<b>a</b>", "i, around u, b[id]", "<b>a</b>"),
        ("<p>a</p><i>x</i><p>b</p>", "i", "<p>a</p><p>b</p>"),
    ] {
        let text = HEAD.replace("p[dir]", parts) + "fake a :: html/strict-on\n";
        let parts = &waived::parse(&text).unwrap()[0].parts;
        let rest = waived::rest(&html::parse(page).unwrap(), parts);
        assert_eq!(rest, html::parse(expected).unwrap(), "{page} {parts:?}");
    }
}

/// Gives the same page for each note.
struct Fake(&'static str);

impl Candidate for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(Fake(self.0))
    }
}

impl Renderer for Fake {
    fn html(&self, _: &Document, _: bool) -> anyhow::Result<String> {
        anyhow::ensure!(!self.0.is_empty(), "no page");
        Ok(self.0.into())
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(Fields::new())
    }
}

fn run(page: &'static str, waivers: &[Waiver]) -> Results {
    let vaults = Repository::new(&["a", "b"]).load();
    let mut results = report::run(&vaults, &Fake(page));
    results.waive(&vaults, &Fake(page), waivers).unwrap();
    results
}

#[test]
fn a_page_with_another_difference_is_not_waived() {
    for (page, is_waived) in [
        ("<p>a</p>", true),
        ("<p dir=ltr>a</p>", true),
        ("<p>b</p>", false),
        ("<p id=a>a</p>", false),
        ("<div>a</div>", false),
        ("", false),
    ] {
        let results = run(page, &waivers(&[OFF]));
        for case in results
            .cases
            .iter()
            .filter(|it| it.kind.starts_with("html"))
        {
            assert!(!case.passes());
            assert_eq!(
                case.is_waived(),
                is_waived && case.id == OFF,
                "{page} {}",
                case.id
            );
        }
    }
    // One that is as in Obsidian needs none, and that is for `check` to say.
    let results = run(common::PAGE, &waivers(&[OFF]));
    assert!(results.cases.iter().all(|case| !case.is_waived()));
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
        text.contains(&format!("not {OFF}\n           it also differs in")),
        "{text}"
    );
}

#[test]
fn a_waiver_is_for_a_known_failure() {
    let known: BTreeSet<_> = [OFF, "notes/z.md :: html/strict-on"]
        .map(String::from)
        .into();
    let mistakes = |page, cases: &[&str]| {
        let waivers = waivers(cases);
        waived::mistakes(&waivers, &run(page, &waivers), &known)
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
