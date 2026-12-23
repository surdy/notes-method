//! The command, on ways to get rid of a case that passes.

mod common;

use common::Repository;
use std::process::{Command, Output};

const PASSING: &str = "current notes/a.md :: metadata/tags\n";

fn run(repository: &Repository, args: &[&str]) -> (bool, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_notesmith-parity"))
        .arg("--root")
        .arg(repository.0.path())
        .args(args)
        .env_remove("GITHUB_ACTIONS")
        .output()
        .unwrap();
    let text = String::from_utf8(stdout).unwrap() + &String::from_utf8(stderr).unwrap();
    (status.success(), text)
}

/// Two notes. The current candidate has no positions for tags, so `note` gives both sides none.
fn repository() -> Repository {
    let repository = Repository::with(&["a", "b"], |_| b"[[x|y]]".to_vec());
    for document in ["a", "b"] {
        repository.capture(
            &format!("metadata/{document}.json"),
            r#"{"cache": {"links": [{"position": {"start": {"line": 0, "col": 0, "offset": 0},
                "end": {"line": 0, "col": 7, "offset": 7}}, "link": "x", "original": "[[x|y]]", "displayText": "y"}]}}"#,
        );
    }
    repository.record(&["a", "b"]);
    assert!(run(&repository, &["accept"]).0);
    repository
}

#[test]
fn a_judge_cannot_lose_a_passing_case_without_saying_so() {
    let repository = repository();
    let (ok, passing) = run(&repository, &["passing"]);
    let case = "current notes/a.md :: metadata/links";
    assert!(ok && passing.lines().any(|line| line == case), "{passing}");
    repository.write("passing", &passing);
    repository.write("before", "");
    let passing = repository.0.path().join("passing");
    let before = repository.0.path().join("before");
    let compared = [
        "check",
        "--must-pass",
        passing.to_str().unwrap(),
        "--demoted-before",
        before.to_str().unwrap(),
    ];
    let (ok, text) = run(&repository, &compared);
    assert!(ok, "{text}");

    // A capture is edited, its hash as well, and the case accepted as a known failure.
    repository.capture("metadata/a.json", r#"{"cache": {"links": [1]}}"#);
    let (ok, text) = run(&repository, &["check"]);
    assert!(!ok && text.contains("metadata/a.json: not"), "{text}");
    repository.record(&["a", "b"]);
    assert!(run(&repository, &["accept"]).0);
    assert!(run(&repository, &["check"]).0, "the list alone cannot tell");
    let (ok, text) = run(&repository, &compared);
    assert!(
        !ok && text.contains(case) && !text.contains("notes/b.md"),
        "{text}"
    );

    let demoted = "test-fixtures/obsidian-parity/demoted.txt";
    repository.write(demoted, format!("{case}\n"));
    assert!(!run(&repository, &compared).0, "no reason");
    repository.write(demoted, format!("# Obsidian was asked again.\n{case}\n"));
    let (ok, text) = run(&repository, &compared);
    assert!(ok && text.contains(case), "{text}");
    repository.write("before", format!("# Obsidian was asked again.\n{case}\n"));
    assert!(
        !run(&repository, &compared).0,
        "it was for an earlier change"
    );
}

#[test]
fn a_vault_cannot_disappear() {
    let repository = repository();
    let passing = run(&repository, &["passing"]).1;
    repository.write("passing", &passing);
    repository.write("test-fixtures/obsidian-parity/vaults.txt", "");
    assert!(run(&repository, &["accept"]).0);
    assert!(run(&repository, &["check"]).0);
    let path = repository.0.path().join("passing");
    let (ok, text) = run(
        &repository,
        &["check", "--must-pass", path.to_str().unwrap()],
    );
    assert!(!ok);
    assert!(passing.lines().all(|line| text.contains(line)), "{text}");
}

#[test]
fn a_list_of_passing_cases_that_cannot_be_used_is_an_error() {
    let repository = repository();
    let path = repository.0.path().join("passing");
    for (list, message) in [
        ("other notes/a.md :: metadata/links\n", "other notes/a.md"),
        ("nonsense\n", "nonsense"),
        (PASSING, "notes/a.md :: metadata/tags"),
    ] {
        repository.write("passing", list);
        let (ok, text) = run(
            &repository,
            &["check", "--must-pass", path.to_str().unwrap()],
        );
        assert!(!ok && text.contains(message), "{text}");
    }
    assert!(!run(&repository, &["check", "--must-pass", "/nonexistent"]).0);
}
