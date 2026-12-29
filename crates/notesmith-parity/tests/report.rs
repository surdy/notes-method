//! Scoring, on small captures made up here. The real ones are in `repository.rs`.

mod common;

use common::{PAGE, Repository};
use notesmith_parity::candidates::{Candidate, Renderer};
use notesmith_parity::corpus::{self, Document, Vault};
use notesmith_parity::metadata::Fields;
use notesmith_parity::report::{self, Case, Outcome, Results, Single};
use notesmith_parity::{json, known};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Gives the right answer to everything, except where `spoil` says otherwise.
struct Fake<F>(F);

impl<F: Fn(&Document) -> Option<String>> Candidate for Fake<F> {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(Open(&self.0))
    }
}

struct Open<'a, F>(&'a F);

impl<F: Fn(&Document) -> Option<String>> Renderer for Open<'_, F> {
    fn html(&self, document: &Document, _: bool) -> anyhow::Result<String> {
        Ok((self.0)(document).unwrap_or(PAGE.into()))
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(Fields::from([
            ("tags".into(), Some(json::parse(r##"[{"tag": "#x"}]"##)?)),
            ("links".into(), None),
        ]))
    }
}

fn run(vaults: &[Vault], spoil: impl Fn(&Document) -> Option<String>) -> Results {
    report::run(vaults, &Fake(spoil))
}

fn failing(results: &Results) -> BTreeSet<String> {
    results
        .cases
        .iter()
        .filter(|case| !case.passes())
        .map(|case| case.id.clone())
        .collect()
}

#[test]
fn a_right_answer_passes_everywhere() {
    let results = run(&Repository::new(&["a", "b/c"]).load(), |_| None);
    let ids: Vec<_> = results.cases.iter().map(|case| case.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "notes/a.md :: html/strict-off",
            "notes/a.md :: html/strict-on",
            "notes/a.md :: metadata/resolvedLinks",
            "notes/a.md :: metadata/tags",
            "notes/a.md :: metadata/unresolvedLinks",
            "notes/b/c.md :: html/strict-off",
            "notes/b/c.md :: html/strict-on",
            "notes/b/c.md :: metadata/resolvedLinks",
            "notes/b/c.md :: metadata/tags",
            "notes/b/c.md :: metadata/unresolvedLinks",
        ]
    );
    assert_eq!(failing(&results), BTreeSet::new());
    assert_eq!(results.cases[2].outcome, Outcome::Empty);
    assert_eq!(results.cases[3].outcome, Outcome::Pass);
}

#[test]
fn altered_output_fails_only_the_cases_it_is_in() {
    let vaults = Repository::new(&["a", "b"]).load();
    for altered in [
        r#"<p dir="auto">a </p>"#,
        r#"<p dir="ltr">a</p>"#,
        r#"<p>a</p>"#,
        r#"<p dir="auto"><b>a</b></p>"#,
        r#"<p dir="auto">a</p><p></p>"#,
        "",
    ] {
        let results = run(&vaults, |document| {
            (document.path == "a.md").then(|| altered.into())
        });
        assert_eq!(
            failing(&results),
            [
                "notes/a.md :: html/strict-off",
                "notes/a.md :: html/strict-on"
            ]
            .map(String::from)
            .into(),
            "{altered}"
        );
    }
}

#[test]
fn an_altered_capture_fails_too() {
    let repository = Repository::new(&["a", "b"]);
    repository.capture("html/strict-on/a.html", "<p dir=\"auto\">A</p>");
    repository.capture(
        "metadata/b.json",
        r#"{"cache": {"tags": [], "links": [1], "headings": [1]}}"#,
    );
    assert_eq!(
        failing(&run(&repository.load(), |_| None)),
        [
            "notes/a.md :: html/strict-on",
            "notes/b.md :: metadata/headings",
            "notes/b.md :: metadata/links",
            "notes/b.md :: metadata/tags",
        ]
        .map(String::from)
        .into()
    );
}

#[test]
fn a_panic_costs_one_document() {
    let vaults = Repository::new(&["a", "b"]).load();
    let results = run(&vaults, |document| {
        assert!(document.path != "a.md", "boom");
        None
    });
    assert_eq!(failing(&results).len(), 2);
    let Outcome::Fail(found) = &results.cases[0].outcome else {
        panic!()
    };
    assert_eq!(found.group, "panicked");
    assert!(found.candidate.contains("boom"));
}

#[test]
fn unusable_captures_cost_one_case_and_are_never_dropped() {
    let repository = Repository::new(&["a", "b", "c"]);
    repository.capture("metadata/a.json", "{ not json");
    repository.write(
        "test-fixtures/obsidian-parity/captures/notes/html/strict-off/b.html",
        b"\xff",
    );
    fs::remove_file(
        repository
            .0
            .path()
            .join("test-fixtures/obsidian-parity/captures/notes/metadata/c.json"),
    )
    .unwrap();
    assert_eq!(
        failing(&run(&repository.load(), |_| None)),
        [
            "notes/a.md :: metadata",
            "notes/b.md :: html/strict-off",
            "notes/c.md :: metadata"
        ]
        .map(String::from)
        .into()
    );
}

#[test]
fn a_lone_surrogate_in_the_metadata_does_not_matter() {
    let repository = Repository::new(&["a"]);
    repository.capture(
        "metadata/a.json",
        r##"{"cache": {"tags": [{"tag": "#x"}], "frontmatter": {"\ud83d": "\ud83d", "n": {"$number": "NaN"}}}}"##,
    );
    assert_eq!(
        failing(&run(&repository.load(), |_| None)),
        ["notes/a.md :: metadata/frontmatter".to_string()].into()
    );
}

#[test]
fn changed_added_and_removed_documents_are_drift() {
    let repository = Repository::new(&["a", "b"]);
    assert_eq!(repository.load()[0].drift, [""; 0]);
    repository.write("vaults/notes/.hidden/x.md", "ignored");
    assert_eq!(repository.load()[0].drift, [""; 0]);

    repository.write("vaults/notes/a.md", "other");
    assert_eq!(repository.load()[0].drift.len(), 1);
    let repository = Repository::new(&["a"]);
    repository.write("vaults/notes/new.md", "x");
    assert!(
        repository.load()[0]
            .drift
            .iter()
            .any(|line| line.contains("new.md"))
    );
    let repository = Repository::new(&["a", "b"]);
    fs::remove_file(repository.0.path().join("vaults/notes/b.md")).unwrap();
    assert!(
        repository.load()[0]
            .drift
            .iter()
            .any(|line| line.contains("b.md"))
    );
}

#[test]
fn the_folder_hash_is_the_one_capture_py_computes() {
    let folder = TempDir::new().unwrap();
    let write = |path: &str| {
        let path = folder.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    };
    write("a/é \"q\"\\\u{7f}\t.md");
    write("a/😀.md");
    write("a.md");
    write("a-b/run.sh");
    write(".hidden/x");
    fs::create_dir(folder.path().join("empty")).unwrap(); // git has no such thing
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        folder.path().join("a-b/run.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    // From `tree_sha256(folder, folders=False)` in capture.py, for a copy of the same folder without hidden files.
    assert_eq!(
        corpus::tree_sha256(folder.path()).unwrap(),
        "21085760b93af2b2ba7541b7c0cfd53121cd87ead8817e2d706bccdbc1d0d6c4"
    );
}

#[test]
fn known_failures_are_judged() {
    let vaults = Repository::new(&["a", "b"]).load();
    let results = run(&vaults, |document| {
        (document.path == "a.md").then(String::new)
    });
    let known = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<BTreeSet<_>>();
    let (off, on) = (
        "notes/a.md :: html/strict-off",
        "notes/a.md :: html/strict-on",
    );

    assert_eq!(
        known::judge(&results, &known(&[off, on])),
        known::Verdict::default()
    );
    let verdict = known::judge(
        &results,
        &known(&[off, "notes/b.md :: metadata/tags", "notes/z.md :: metadata"]),
    );
    assert_eq!(verdict.regressed, [on]);
    assert_eq!(verdict.promotable, ["notes/b.md :: metadata/tags"]);
    assert_eq!(verdict.stale, ["notes/z.md :: metadata"]);
}

#[test]
fn a_fixed_field_of_the_candidates_own_can_be_promoted() {
    // The case is gone with the field, but the note is not.
    let vaults = Repository::new(&["a"]).load();
    let results = run(&vaults, |_| None);
    let known = [
        "notes/a.md :: metadata/made up".to_string(),
        "notes/z.md :: metadata/tags".to_string(),
    ]
    .into();
    let verdict = known::judge(&results, &known);
    assert_eq!(verdict.promotable, ["notes/a.md :: metadata/made up"]);
    assert_eq!(verdict.stale, ["notes/z.md :: metadata/tags"]);
}

#[test]
fn what_changed_has_to_be_acknowledged_and_nothing_else() {
    let before = known::verdicts(
        "pass x a :: lost\npass x a :: gone\nfail x a :: won\npass x a :: right\n\
         fail x a :: wrong\nfail x a :: left\npass y a :: removed\n",
    )
    .unwrap();
    let after = known::verdicts(
        "fail x a :: lost\npass x a :: won\npass x a :: right\nfail x a :: wrong\n\
         pass x a :: new\nfail x a :: also new\n",
    )
    .unwrap();
    let lost = ["x a :: gone", "x a :: lost", "y a :: removed"];
    let changes = known::changes(&before, &after);
    assert_eq!(changes.lost, lost.map(String::from).into());
    assert_eq!(changes.won, ["x a :: won".to_string()].into());

    let open = |lines: &[&str], same_parser| {
        let lines = lines.iter().map(|line| line.to_string()).collect();
        let open = changes.unexplained(&lines, same_parser);
        (
            open.lost.len(),
            open.won.len(),
            changes.pointless(&lines).len(),
        )
    };
    assert_eq!(open(&[], true), (3, 1, 0));
    // A better parser is what wins are for.
    assert_eq!(open(&[], false), (3, 0, 0));
    assert_eq!(open(&["x a :: gone", "x a :: won"], true), (2, 0, 0));
    for unchanged in [
        "x a :: right",
        "x a :: wrong",
        "x a :: left",
        "x a :: new",
        "z a :: x",
    ] {
        assert_eq!(open(&[unchanged], true), (3, 1, 1), "{unchanged}");
    }
}

#[test]
fn verdicts_are_read_as_they_are_written() {
    let vaults = Repository::new(&["a"]).load();
    let results = run(&vaults, |_| Some("x".into()));
    let text: String = known::cases(&results).map(|line| line + "\n").collect();
    let verdicts = known::verdicts(&text).unwrap();
    assert_eq!(verdicts.len(), results.cases.len());
    assert!(!verdicts["fake notes/a.md :: html/strict-off"]);
    // Neither side has anything there.
    assert!(verdicts["fake notes/a.md :: metadata/resolvedLinks"]);

    for text in [
        "fake a.md :: x\n",
        "maybe fake a.md :: x\n",
        "pass fake\n",
        "pass a.md :: x\n",
        "pass fake a.md\n",
        "pass # x\n",
        "pass fake  :: x\n",
        "pass  a.md :: x\n",
        "pass fake a.md :: x\nfail fake a.md :: x\n",
    ] {
        assert!(known::verdicts(text).is_err(), "{text:?}");
    }
    assert!(known::verdicts("").unwrap().is_empty());
}

#[test]
fn an_acknowledgement_has_a_reason_and_counts_only_in_the_change_that_adds_it() {
    let (a, b) = (
        "fake notes/a.md :: html/strict-off",
        "fake notes/b.md :: html/strict-off",
    );
    let before = format!("# Why.\n{a}\n");
    let lines = |now: &str| {
        known::acknowledged(&before, now).map(|lines| lines.into_iter().collect::<Vec<_>>())
    };
    assert_eq!(lines(&before).unwrap(), [""; 0]);
    assert_eq!(lines(&format!("{before}\n# Another.\n{b}\n")).unwrap(), [b]);
    assert_eq!(lines(&format!("{before}\n# Again.\n{a}\n")).unwrap(), [a]);
    assert!(lines(&format!("{before}\n{b}\n")).is_err(), "no reason");
    assert!(
        lines(&format!("{before}\n#\n{b}\n")).is_err(),
        "an empty reason"
    );
    assert!(lines(&format!("{before}\n# Why.\nnonsense\n")).is_err());
    assert!(lines("").is_err(), "the history was changed");
}

#[test]
fn known_failures_survive_being_written_and_read() {
    let folder = TempDir::new().unwrap();
    let path = known::path(folder.path(), "fake");
    assert!(known::read(&path).is_err());
    let cases: BTreeSet<_> = [
        "b :: metadata".to_string(),
        "a b/#c.md :: html/strict-on".to_string(),
    ]
    .into();
    known::write(&path, &cases).unwrap();
    assert_eq!(known::read(&path).unwrap(), cases);
}

#[test]
fn the_report_shows_candidates_side_by_side_and_groups_their_differences() {
    let vaults = Repository::new(&["a", "b"]).load();
    let right = run(&vaults, |_| None);
    let mut wrong = run(&vaults, |_| Some("<p>a</p>".into()));
    wrong.candidate = "other".into();
    let text = report::print(&[right, wrong], 1);
    let line = |start: &str| {
        let found = text
            .lines()
            .find(|line| line.starts_with(start))
            .unwrap_or_else(|| panic!("{start} in\n{text}"));
        found.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert_eq!(line("html/strict-off"), "html/strict-off 2/2 0/2 2 failing");
    assert_eq!(
        line("metadata/resolvedLinks"),
        "metadata/resolvedLinks 0/0 2 empty 0/0 2 empty"
    );
    assert_eq!(line("    4  "), "4 paragraph: p: attributes dir");
    assert!(text.contains("notes/a.md :: html/strict-off") && text.contains("3 more"));
}

#[test]
fn a_single_note_has_the_same_failures_as_in_a_run() {
    let vaults = Repository::new(&["a", "b", "c"]).load();
    let fake = Fake(|document: &Document| match &*document.path {
        "b.md" => Some("<p>b</p>".to_string()),
        "c.md" => panic!("no"),
        _ => None,
    });
    let failures = |cases: &[Case]| -> Vec<(String, String)> {
        let failing = cases
            .iter()
            .filter_map(|case| Some((case.id.clone(), case.outcome.difference()?.group.clone())));
        failing.collect()
    };
    let used = report::used(&vaults);
    let single = Single::new(&vaults[0], &fake, &used);
    let cases = vaults[0].documents.iter().map(|note| single.cases(note));
    let one_by_one: Vec<_> = cases.flat_map(|cases| failures(&cases)).collect();
    assert_eq!(one_by_one.len(), 4);
    assert_eq!(one_by_one, failures(&report::run(&vaults, &fake).cases));
}

/// Has the links as the note has them, and no other.
struct Links(&'static str);

impl Candidate for Links {
    fn name(&self) -> &'static str {
        "links"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(Links(self.0))
    }
}

impl Renderer for Links {
    fn html(&self, _: &Document, _: bool) -> anyhow::Result<String> {
        Ok("<p>other</p>".into())
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(Fields::from([("links".into(), Some(json::parse(self.0)?))]))
    }
}

#[test]
fn what_is_approved_is_still_a_failure() {
    let repository = Repository::with(&["a"], |_| b"> >[!n] a\n[[l]]".to_vec());
    repository.capture(
        "metadata/a.json",
        r#"{"cache": {"tags": [1], "links": [{"link": "l", "original": "> >[!n] a\n[[", "position":
            {"start": {"line": 1, "col": 2, "offset": 12}, "end": {"line": 1, "col": 7, "offset": -1}}}]}}"#,
    );
    let page = r#"<blockquote><div class="callout" data-callout="n"></div></blockquote>"#;
    repository.capture("html/strict-off/a.html", page);
    let vaults = repository.load();
    let used = report::used(&vaults);
    let approved = |links| {
        let links = Links(links);
        let single = Single::new(&vaults[0], &links, &used);
        let cases = single.cases(&vaults[0].documents[0]);
        assert_eq!(cases.iter().filter(|case| !case.passes()).count(), 4);
        let approved = cases.iter().filter(|case| {
            single
                .without_approved(&vaults[0].documents[0], case)
                .0
                .is_none()
        });
        approved.map(|case| case.kind.clone()).collect::<Vec<_>>()
    };
    let right = r#"[{"link": "l", "original": "[[l]]", "position": {"start": 10, "end": 15}}]"#;
    assert_eq!(approved(right), ["metadata/links"]);
    // There is another difference in it as well.
    for (one, other) in [("\"l\"", "\"m\""), ("[[l]]", "[[l]"), ("10", "11")] {
        let wrong = right.replace(one, other).leak();
        assert_ne!(wrong, right);
        assert_eq!(approved(wrong), [""; 0]);
    }
}

#[test]
fn one_case_can_be_shown_in_full() {
    let vaults = Repository::new(&["a"]).load();
    let fake = Fake(|_: &Document| Some("<p>b</p>".to_string()));
    let text = report::diff(
        Path::new(""),
        &vaults,
        &fake,
        &[],
        "notes/a.md :: html/strict-on",
    )
    .unwrap();
    assert!(
        text.contains("-<p dir=\"auto\">\n") && text.contains("+  \"b\"\n"),
        "{text}"
    );
    assert!(
        report::diff(
            Path::new(""),
            &vaults,
            &fake,
            &[],
            "notes/a.md :: metadata/tags"
        )
        .unwrap()
        .contains("no difference")
    );
    assert!(
        report::diff(
            Path::new(""),
            &vaults,
            &fake,
            &[],
            "notes/z.md :: html/strict-on"
        )
        .is_err()
    );
}

#[test]
fn a_missing_capture_of_a_whole_vault_is_an_error() {
    let repository = Repository::new(&["a"]);
    repository.write(
        "test-fixtures/obsidian-parity/vaults.txt",
        "vaults/notes\nvaults/other\n",
    );
    assert!(corpus::load(repository.0.path()).is_err());
    assert!(corpus::load(Path::new("/nonexistent")).is_err());
}

fn cases(results: &Results, wanted: fn(&Outcome) -> bool) -> Vec<&str> {
    let cases = results.cases.iter().filter(|case| wanted(&case.outcome));
    cases.map(|case| case.id.as_str()).collect()
}

/// Has the right tags, and whatever else it is given.
struct Extra(Fields);

impl Candidate for Extra {
    fn name(&self) -> &'static str {
        "extra"
    }

    fn open<'a>(&'a self, _: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(ExtraOpen(self))
    }
}

struct ExtraOpen<'a>(&'a Extra);

impl Renderer for ExtraOpen<'_> {
    fn html(&self, _: &Document, _: bool) -> anyhow::Result<String> {
        Ok(PAGE.into())
    }

    fn metadata(&self, _: &Document) -> anyhow::Result<Fields> {
        Ok(self.0.0.clone())
    }
}

#[test]
fn a_candidate_cannot_change_what_it_is_scored_on() {
    let vaults = Repository::new(&["a", "b"]).load();
    let results = |fields: Fields| report::run(&vaults, &Extra(fields));
    let tags = || Some(json::parse(r##"[{"tag": "#x"}]"##).unwrap());
    let plain = results([("tags".to_string(), tags())].into());
    // Fields that Obsidian never uses, and that have nothing in them, earn nothing.
    let mut many: Fields = (0..50).map(|n| (format!("made up {n}"), None)).collect();
    many.insert("tags".into(), tags());
    many.insert("resolvedLinks".into(), Some(json::parse("{}").unwrap()));
    let many = results(many);
    let ids = |results: &Results| {
        results
            .cases
            .iter()
            .map(|case| case.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&plain), ids(&many));
    let same_cells = |results: &Results| report::print(std::slice::from_ref(results), 0);
    assert_eq!(same_cells(&plain), same_cells(&many));
    // One that fails at everything has the same cases, too.
    let nothing = run(&vaults, |_| panic!("boom"));
    assert_eq!(ids(&plain), ids(&nothing));
}

#[test]
fn what_obsidian_does_not_have_fails_but_is_not_in_the_total() {
    let vaults = Repository::new(&["a"]).load();
    let results = report::run(
        &vaults,
        &Extra(
            [
                ("made up".to_string(), Some(json::parse("[1]").unwrap())),
                (
                    "unresolvedLinks".to_string(),
                    Some(json::parse(r#"{"z": 1}"#).unwrap()),
                ),
            ]
            .into(),
        ),
    );
    assert_eq!(
        cases(&results, |outcome| matches!(outcome, Outcome::Extra(_))),
        [
            "notes/a.md :: metadata/made up",
            "notes/a.md :: metadata/unresolvedLinks"
        ]
    );
    assert_eq!(
        cases(&results, |outcome| matches!(outcome, Outcome::Fail(_))),
        ["notes/a.md :: metadata/tags"]
    );
    assert_eq!(failing(&results).len(), 3);
    let text = report::print(&[results], 1);
    assert!(text.contains("made up: made up: not in Obsidian"), "{text}");
    let line = text.lines().find(|line| line.starts_with("all failing"));
    assert_eq!(line.unwrap().split_whitespace().last(), Some("3"));
    let line = text
        .lines()
        .find(|line| line.starts_with("metadata/made up"))
        .unwrap();
    assert!(line.contains("0/0") && line.contains("1 extra"), "{line}");
}

#[test]
fn a_page_that_is_empty_on_both_sides_is_not_a_match() {
    let repository = Repository::new(&["a", "b"]);
    repository.capture("html/strict-off/a.html", "");
    repository.capture("html/strict-off/b.html", "");
    let results = run(&repository.load(), |document| {
        (document.path == "a.md").then(String::new)
    });
    assert_eq!(results.cases[0].outcome, Outcome::Empty);
    let b = results
        .cases
        .iter()
        .find(|case| case.id == "notes/b.md :: html/strict-off")
        .unwrap();
    assert!(matches!(b.outcome, Outcome::Extra(_)));
}

#[test]
fn a_page_nested_too_deep_fails_alone() {
    let vaults = Repository::new(&["a", "b"]).load();
    let results = run(&vaults, |document| {
        (document.path == "a.md").then(|| "<i>".repeat(100_000))
    });
    assert_eq!(failing(&results).len(), 2);
    let Outcome::Fail(found) = &results.cases[0].outcome else {
        panic!()
    };
    assert!(found.candidate.contains("nested"), "{}", found.candidate);
}

#[test]
fn diagram_sources_come_from_the_capture() {
    let drawn = r#"<div class="mermaid node-insert-event"><svg></svg></div>"#;
    let plain = r#"<div class="mermaid node-insert-event">a</div>"#;
    let outcome_of = |mermaid: &str, answer: &str| {
        let repository = Repository::new(&["a"]);
        repository.capture("html/strict-off/a.html", drawn);
        let record = "test-fixtures/obsidian-parity/captures/notes/capture.json";
        let text = fs::read_to_string(repository.0.path().join(record)).unwrap();
        repository.write(
            record,
            text.replacen(
                r#""empty": false"#,
                &format!(r#""empty": false{mermaid}"#),
                1,
            ),
        );
        run(&repository.load(), |_| Some(answer.into()))
            .cases
            .remove(0)
            .outcome
    };
    let outcome = |mermaid: &str| outcome_of(mermaid, plain);
    assert_eq!(outcome(r#", "mermaid": ["a"]"#), Outcome::Pass);
    assert!(
        matches!(outcome(r#", "mermaid": ["b"]"#), Outcome::Fail(found) if found.group == "div > #text: text")
    );
    // The note contains it as HTML, so it is compared as it is.
    let as_html = r#", "mermaid": [null]"#;
    assert_eq!(outcome_of(as_html, drawn), Outcome::Pass);
    assert!(matches!(outcome(as_html), Outcome::Fail(found) if found.group != "unusable"));
    for unusable in [
        "",
        r#", "mermaid": []"#,
        r#", "mermaid": ["a", "b"]"#,
        r#", "mermaid": [null, "a"]"#,
        r#", "mermaid": [null, null]"#,
    ] {
        assert!(
            matches!(outcome(unusable), Outcome::Fail(found) if found.group == "unusable"),
            "{unusable}"
        );
    }
}

#[test]
fn a_capture_edited_by_hand_is_noticed() {
    type Edit = fn(&Repository);
    let edits: [(&str, Edit); 4] = [
        ("html/strict-on/a.html: not", |r| {
            r.capture("html/strict-on/a.html", "<p>a</p>")
        }),
        ("metadata/a.json: not", |r| {
            r.capture("metadata/a.json", "{}")
        }),
        ("html/new.html: not", |r| r.capture("html/new.html", "")),
        ("metadata/a.json: gone", |r| {
            fs::remove_file(
                r.0.path()
                    .join("test-fixtures/obsidian-parity/captures/notes/metadata/a.json"),
            )
            .unwrap();
        }),
    ];
    for (expected, edit) in edits {
        let repository = Repository::new(&["a"]);
        edit(&repository);
        let drift = &repository.load()[0].drift;
        assert!(
            drift.len() == 1 && drift[0].starts_with(expected),
            "{expected}: {drift:?}"
        );
    }
}

#[test]
fn notes_that_git_cannot_carry_are_known_and_checked() {
    let repository = Repository::new(&["a"]);
    repository.write("vaults/notes/picture.png", "x");
    repository.record(&["a"]);
    assert_eq!(repository.load()[0].drift, [""; 0]);

    let made = r#"{"Bu\u0308cher.md": "text"}"#;
    repository.write("vaults/notes/.made-notes.json", made);
    let vault = &repository.load()[0];
    let note = ("Bu\u{308}cher.md".to_string(), "text".to_string());
    assert_eq!(vault.made, [note].into());
    assert_eq!(vault.files, ["a.md", "picture.png"]);
    assert_eq!(vault.drift, [".made-notes.json: not what was captured"]);

    let record = "test-fixtures/obsidian-parity/captures/notes/capture.json";
    let text = fs::read_to_string(repository.0.path().join(record)).unwrap();
    let hash = &corpus::file_hashes(&repository.0.path().join("vaults/notes")).unwrap()[".made-notes.json"];
    let with_hash = format!(r#"{{"made_notes_sha256": "{hash}","#);
    repository.write(record, text.replacen('{', &with_hash, 1));
    assert_eq!(repository.load()[0].drift, [""; 0]);
    fs::remove_file(repository.0.path().join("vaults/notes/.made-notes.json")).unwrap();
    assert_eq!(repository.load()[0].drift.len(), 1);
}

#[test]
fn a_capture_without_hashes_is_out_of_date() {
    let repository = Repository::new(&["a"]);
    let record = "test-fixtures/obsidian-parity/captures/notes/capture.json";
    let text = fs::read_to_string(repository.0.path().join(record)).unwrap();
    repository.write(record, text.replace(r#""files""#, r#""other""#));
    assert!(
        repository.load()[0]
            .drift
            .iter()
            .any(|line| line.contains("hashes"))
    );
}

#[test]
fn shared_notes_of_the_corpus_are_no_cases() {
    // `tags/tags` is for the cases in `tags` to link to.
    let repository = Repository::new(&["tags/a", "shared/deep/target", "tags/tags"]);
    for note in ["shared/deep/target", "tags/tags"] {
        repository.capture(
            &format!("metadata/{note}.json"),
            r#"{"cache": {"onlyHere": [1]}}"#,
        );
    }
    let mut vaults = repository.load();
    let features = |results: &Results| -> BTreeSet<_> {
        let ids = results.cases.iter().map(|case| case.id.clone());
        ids.filter(|id| !id.contains("tags/a.md") || id.contains("onlyHere"))
            .collect()
    };
    assert!(
        !features(&run(&vaults, |_| None)).is_empty(),
        "elsewhere it is a folder"
    );
    vaults[0].by_feature = true;
    let helpers: Vec<_> = vaults[0].helpers().collect();
    assert_eq!(helpers, ["tags/tags.md"]);
    let results = run(&vaults, |_| None);
    assert_eq!(features(&results), BTreeSet::new());
    assert!(!results.cases.is_empty());
}

#[test]
fn scores_the_corpus_by_feature_and_can_be_limited_to_one() {
    let mut vaults = Repository::new(&["tables/a", "tags/a", "tags/b"]).load();
    let results = run(&vaults, |_| None);
    assert!(results.cases.iter().all(|case| case.feature.is_none()));

    vaults[0].by_feature = true;
    let mut results = run(&vaults, |document| {
        (document.path == "tags/b.md").then(String::new)
    });
    let text = report::print(std::slice::from_ref(&results), 0);
    for (name, scores) in [
        ("notes", "4/6 2 failing, 3/3"),
        ("tables", "2/2, 1/1"),
        ("tags", "2/4 2 failing, 2/2"),
    ] {
        let line = format!("{name:<40} {scores}");
        assert!(text.lines().any(|found| found == line), "{line}\n{text}");
    }

    results.only("tags");
    assert_eq!(results.cases.len(), 10);
    results.only("notes");
    assert_eq!(results.cases.len(), 10);
    results.only("tables");
    assert_eq!(results.cases.len(), 0);
}

#[test]
fn a_capture_from_several_runs_must_add_up_to_one() {
    let repository = Repository::new(&["a/1", "a/2", "a/3", "a/deep/4", "b/\u{e9}", "top", "new"]);
    let record = "test-fixtures/obsidian-parity/captures/notes/capture.json";
    let text = fs::read_to_string(repository.0.path().join(record)).unwrap();
    let full: Value = serde_json::from_str(&text).unwrap();
    let mut mixed = full.clone();
    let run = |tool: &str, seed: &str| {
        json!({"corpus_sha256": seed, "obsidian": {"app": "1"}, "environment": {"theme": "light"},
               "settings": {"strict": false},
               "tool_sha256": {"capture.py": tool, "driver.py": "1"}})
    };
    let runs = || corpus::runs(repository.0.path(), &repository.load()[0]).unwrap();
    let seed = full["corpus_sha256"].as_str().unwrap();
    mixed["runs"] = json!([run("1", "before"), run("2", seed)]);
    mixed.as_object_mut().unwrap().remove("corpus_sha256");
    for document in mixed["documents"].as_array_mut().unwrap() {
        document["run"] = json!(usize::from(document["path"] == "new.md"));
    }
    let drift = |record_now: &Value| {
        repository.write(record, record_now.to_string());
        repository.load().remove(0).drift
    };
    assert_eq!(drift(&mixed), ["run 1: no sample of the older notes"]);

    // Any sample but one is refused, so the right one is among all that take two of four.
    let rest = ["b/\u{e9}.md", "top.md"];
    let of_a = ["a/1.md", "a/2.md", "a/3.md", "a/deep/4.md"];
    let mut right = Vec::new();
    for (at, one) in of_a.iter().enumerate() {
        for other in &of_a[at + 1..] {
            let mut sampled = mixed.clone();
            sampled["runs"][1]["sample"] =
                json!({"seed": seed, "same": [one, other, rest[0], rest[1]]});
            let lines = drift(&sampled);
            if lines.is_empty() {
                right.push(sampled);
            } else {
                assert_eq!(lines, ["run 1: not the sample that the notes ask for"]);
            }
        }
    }
    let [right] = &right[..] else {
        panic!("{} samples pass", right.len())
    };
    assert_eq!(drift(right), [""; 0]);
    assert_eq!(runs(), [6, 1]);

    let wrong = |pointer: &str, value: Value| {
        let mut wrong = right.clone();
        *wrong.pointer_mut(pointer).unwrap() = value;
        drift(&wrong)
    };
    for (pointer, value, what) in [
        ("obsidian", json!({"app": "2"}), "version of Obsidian"),
        ("environment", json!({"theme": "dark"}), "environment"),
        ("settings", json!({"strict": true}), "settings"),
        (
            "tool_sha256/driver.py",
            json!("2"),
            "tool, apart from capture.py",
        ),
    ] {
        let expected = format!("run 1: not the same {what} as run 0");
        assert_eq!(wrong(&format!("/runs/1/{pointer}"), value), [expected]);
    }
    // Two runs that say nothing are not the same.
    for (field, what) in [
        ("obsidian", "version of Obsidian"),
        ("environment", "environment"),
        ("settings", "settings"),
        ("tool_sha256", "tool, apart from capture.py"),
    ] {
        let mut silent = right.clone();
        for run in silent["runs"].as_array_mut().unwrap() {
            run.as_object_mut().unwrap().remove(field);
        }
        let expected = [0, 1].map(|run| format!("run {run}: does not say which {what}"));
        assert_eq!(drift(&silent), expected);
    }
    assert_eq!(
        wrong("/runs/1/sample/seed", json!("chosen")),
        ["run 1: not the sample that the notes ask for"]
    );
    for run in [json!(2), json!(null)] {
        let lines = wrong("/documents/6/run", run);
        assert!(lines.contains(&"new.md: from no run in capture.json".to_string()));
    }

    drift(&full);
    assert_eq!(runs(), [7]);
}

#[test]
fn the_seed_of_a_sample_is_the_hash_of_the_vault() {
    // With one older note, every seed takes the same sample.
    let repository = Repository::new(&["a/old", "a/new"]);
    let record = "test-fixtures/obsidian-parity/captures/notes/capture.json";
    let text = fs::read_to_string(repository.0.path().join(record)).unwrap();
    let mut mixed: Value = serde_json::from_str(&text).unwrap();
    let seed = mixed["corpus_sha256"].clone();
    let run = json!({"corpus_sha256": seed, "obsidian": {"app": "1"}, "environment": {"theme": "light"},
                     "settings": {"strict": false}, "tool_sha256": {"driver.py": "1"}});
    mixed["runs"] = json!([run, run]);
    mixed["documents"][0]["run"] = json!(0);
    mixed["documents"][1]["run"] = json!(1);
    for (seed, expected) in [
        (seed, vec![]),
        (
            json!("chosen"),
            vec!["run 1: not the sample that the notes ask for"],
        ),
    ] {
        mixed["runs"][1]["sample"] = json!({"seed": seed, "same": ["a/old.md"]});
        repository.write(record, mixed.to_string());
        assert_eq!(repository.load()[0].drift, expected);
    }
}

#[test]
fn an_attribute_that_was_to_go_is_a_difference_also_if_obsidian_has_it() {
    let results = |attribute: &str| {
        let page = format!("<p>a <b{attribute}>c</b></p>");
        let repository = Repository::new(&["a"]);
        repository.capture("html/strict-off/a.html", &page);
        let vaults = repository.load();
        let fake = Fake(move |_: &Document| Some(page.clone()));
        let results = report::run(&vaults, &fake);
        let case = results
            .cases
            .into_iter()
            .find(|case| case.kind == "html/strict-off")
            .unwrap();
        let text = report::diff(Path::new(""), &vaults, &fake, &[], &case.id).unwrap();
        let used = report::used(&vaults);
        let (left, approved) =
            Single::new(&vaults[0], &fake, &used).without_approved(&vaults[0].documents[0], &case);
        assert_eq!(approved, [""; 0]);
        assert_eq!(left.as_ref(), case.outcome.difference());
        (left.map(|left| left.group), text)
    };
    for attribute in [" autoplay=\"\"", " tabindex=\"1\"", " role=\"alert\""] {
        let (left, text) = results(attribute);
        let name = attribute.trim().split('=').next().unwrap();
        let group = format!("b: attribute {name} is still there");
        assert_eq!(left.as_ref(), Some(&group));
        assert!(text.contains(&format!("p:1 > b:1: {group}")), "{text}");
    }
    for attribute in ["", " tabindex=\"0\"", " role=\"note\""] {
        let (left, text) = results(attribute);
        assert_eq!(left, None);
        assert!(text.contains("no difference"), "{text}");
    }
}

/// The rest of a page of Obsidian's and of an answer to it for the note `a`, beside which there is a note `b`.
fn left_of(b: &str, page: &str, answer: &str) -> (Option<String>, Vec<String>) {
    let repository = Repository::with(&["a", "b"], |name| match name {
        "b" => b.into(),
        _ => b"![[b]]".to_vec(),
    });
    repository.capture("html/strict-off/a.html", page);
    let vaults = repository.load();
    let fake = Fake(|document: &Document| (document.path == "a.md").then(|| answer.to_string()));
    let results = report::run(&vaults, &fake);
    let id = "notes/a.md :: html/strict-off";
    let case = results.cases.iter().find(|case| case.id == id).unwrap();
    let used = report::used(&vaults);
    let documents = &vaults[0].documents;
    let document = documents.iter().find(|it| it.path == "a.md").unwrap();
    let (left, approved) = Single::new(&vaults[0], &fake, &used).without_approved(document, case);
    (left.map(|left| left.group), approved)
}

#[test]
fn what_an_embedded_note_wrote_like_the_library_counts() {
    let page = "<span class=\"internal-embed\" src=\"b\"><sup id=\"fn-1\">a</sup></span>";
    assert_eq!(left_of("x", page, page), (None, vec![]));
    let (left, _) = left_of("<sup id=\"fn-1\">a</sup>", page, page);
    let left = left.unwrap();
    assert!(left.ends_with("sup: attribute id is still there"), "{left}");
}

#[test]
fn a_page_beyond_the_limits_has_to_have_its_text() {
    let page = format!("{}text{}", "<ul>".repeat(201), "</ul>".repeat(201));
    let why = vec!["approved: limit of nesting".to_string()];
    assert_eq!(left_of("x", &page, "<p>- - text</p>"), (None, why.clone()));
    for lost in ["", "<p>- - ext</p>"] {
        let (left, approved) = left_of("x", &page, lost);
        assert!(left.is_some());
        assert_eq!(approved, why);
    }
}
