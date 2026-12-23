//! Scoring, on small captures made up here. The real ones are in `repository.rs`.

mod common;

use common::{PAGE, Repository};
use notesmith_parity::candidates::{Candidate, Renderer};
use notesmith_parity::corpus::{self, Document, Vault};
use notesmith_parity::metadata::Fields;
use notesmith_parity::report::{self, Outcome, Results};
use notesmith_parity::{json, known};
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
            "notes/a.md :: metadata/links",
            "notes/a.md :: metadata/tags",
            "notes/b/c.md :: html/strict-off",
            "notes/b/c.md :: html/strict-on",
            "notes/b/c.md :: metadata/links",
            "notes/b/c.md :: metadata/tags",
        ]
    );
    assert_eq!(failing(&results), BTreeSet::new());
    assert_eq!(
        results.cases[2].outcome,
        Outcome::Pass {
            empty: true,
            unseen: false
        }
    );
    assert_eq!(
        results.cases[3].outcome,
        Outcome::Pass {
            empty: false,
            unseen: false
        }
    );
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

    let must_pass = known(&[
        off,
        "notes/b.md :: html/strict-on",
        "notes/gone.md :: metadata/tags",
    ]);
    assert_eq!(
        known::missing(&results, &must_pass),
        [off, "notes/gone.md :: metadata/tags"]
    );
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
    assert_eq!(line("html/strict-off"), "html/strict-off 2/2 0/2");
    assert_eq!(
        line("metadata/links"),
        "metadata/links 2/2 (2 empty) 2/2 (2 empty)"
    );
    assert_eq!(line("    4  "), "4 paragraph: p: attributes dir");
    assert!(text.contains("notes/a.md :: html/strict-off") && text.contains("3 more"));
}

#[test]
fn one_case_can_be_shown_in_full() {
    let vaults = Repository::new(&["a"]).load();
    let fake = Fake(|_: &Document| Some("<p>b</p>".to_string()));
    let text = report::diff(&vaults, &fake, "notes/a.md :: html/strict-on").unwrap();
    assert!(
        text.contains("-<p dir=\"auto\">\n") && text.contains("+  \"b\"\n"),
        "{text}"
    );
    assert!(
        report::diff(&vaults, &fake, "notes/a.md :: metadata/tags")
            .unwrap()
            .contains("no difference")
    );
    assert!(report::diff(&vaults, &fake, "notes/z.md :: html/strict-on").is_err());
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
