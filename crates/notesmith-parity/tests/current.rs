//! The adapter for today's renderer and extraction.

mod common;

use common::Repository;
use notesmith_parity::candidates::{self, Candidate};
use notesmith_parity::corpus::Vault;
use notesmith_parity::metadata::Fields;
use notesmith_parity::report::{self, Outcome};
use std::time::{Duration, Instant};

fn current() -> Box<dyn Candidate> {
    let mut all = candidates::all().into_iter();
    all.find(|candidate| candidate.name() == "current").unwrap()
}

fn metadata(note: &str) -> Fields {
    let vaults = Repository::with(&["a", "b"], |name| {
        if name == "a" { note.into() } else { "x".into() }
    })
    .load();
    current()
        .open(&vaults[0])
        .metadata(&vaults[0].documents[0])
        .unwrap()
}

fn shown(fields: &Fields, name: &str) -> String {
    fields[name]
        .as_ref()
        .map_or("nothing".into(), |value| value.to_string())
}

#[test]
fn has_what_the_parser_and_the_index_extract_with_offsets_into_the_file() {
    let fields = metadata(
        "---\nn: 1.0\nl: \"[[b|é]]\"\ntagz: [t]\n---\né [[b#c|x]] [[#d]] ![[z.png]] [s](https://e.org) #u\n- [x] t\n\ntext ^id\n",
    );
    assert_eq!(
        shown(&fields, "frontmatter"),
        r#"{l: "[[b|é]]", n: 1, tagz: ["t"]}"#
    );
    assert_eq!(
        shown(&fields, "frontmatterLinks"),
        r#"[{link: "b", displayText: "é"}]"#
    );
    assert_eq!(
        shown(&fields, "links"),
        r##"[{link: "b", original: "[[b#c|x]]", position: {start: 42, end: 51}, displayText: "x"}, {link: "#d", original: "[[#d]]", position: {start: 52, end: 58}}]"##
    );
    assert_eq!(
        shown(&fields, "embeds"),
        r#"[{link: "z.png", original: "![[z.png]]", position: {start: 59, end: 69}}]"#
    );
    assert_eq!(shown(&fields, "tags"), r##"[{tag: "#u"}]"##);
    assert_eq!(
        shown(&fields, "listItems"),
        r#"[{position: {start: 92, end: 99}, task: "x"}]"#
    );
    assert_eq!(
        shown(&fields, "blocks"),
        r#"{id: {id: "id", position: {start: 101, end: 109}}}"#
    );
    assert_eq!(shown(&fields, "unresolvedLinks"), "{z.png: 1}");
}

#[test]
fn a_note_without_any_of_it_has_nothing() {
    let fields = metadata("x");
    for name in [
        "frontmatter",
        "frontmatterLinks",
        "links",
        "embeds",
        "tags",
        "listItems",
        "blocks",
    ] {
        assert_eq!(shown(&fields, name), "nothing");
    }
    assert_eq!(shown(&fields, "unresolvedLinks"), "{}");
}

/// Notes that git cannot hold were there for Obsidian.
#[test]
fn a_link_leads_to_a_note_that_is_no_file_of_the_corpus() {
    let repository = Repository::with(&["a"], |_| b"[[Made]] [[Missing]]".to_vec());
    let mut vault = repository.load().remove(0);
    let unresolved = |vault: &Vault| {
        let current = current();
        let fields = current.open(vault).metadata(&vault.documents[0]).unwrap();
        shown(&fields, "unresolvedLinks")
    };
    assert_eq!(unresolved(&vault), "{Made: 1, Missing: 1}");
    vault.made.insert("Made.md".into(), String::new());
    assert_eq!(unresolved(&vault), "{Missing: 1}");
}

#[test]
fn a_malformed_note_costs_only_itself() {
    let vaults = Repository::with(&["bad", "good"], |name| {
        if name == "bad" {
            b"---\na: [\n---\n\xff [[".to_vec()
        } else {
            b"x".to_vec()
        }
    })
    .load();
    let results = report::run(&vaults, current().as_ref());
    for case in &results.cases {
        let found = case.outcome.difference();
        let refused = found.is_some_and(|found| found.candidate.contains("UTF-8"));
        assert_eq!(refused, case.id.starts_with("notes/bad.md"), "{}", case.id);
    }
    assert_eq!(
        shown(&metadata("---\na: [\n---\n[[b"), "frontmatter"),
        "nothing"
    );
}

#[test]
fn a_field_with_the_same_key_twice_fails() {
    // The note gives two blocks one id.
    let repository = Repository::with(&["a"], |_| "first ^x\n\nsecond ^x\n".into());
    repository.capture(
        "metadata/a.json",
        r#"{"cache": {"blocks": {"x": {"id": "x", "position": {"start": {"line": 2, "col": 0, "offset": 10}, "end": {"line": 2, "col": 9, "offset": 19}}}}}}"#,
    );
    let results = report::run(&repository.load(), current().as_ref());
    let case = results
        .cases
        .iter()
        .find(|case| case.id.ends_with("blocks"))
        .unwrap();
    let Outcome::Fail(found) = &case.outcome else {
        panic!("{:?}", case.outcome)
    };
    assert!(found.group.contains("twice"), "{}", found.group);
}

#[test]
fn pathological_notes_do_not_panic_and_finish() {
    let notes = [
        "```\n".to_string() + &"[[".repeat(2_000),
        "> ".repeat(300) + "x",
        "- ".repeat(300) + "x",
        "---\na: ".to_string() + &"[".repeat(2_000) + "\n---\n",
        "\u{feff}---\r\na: 1\r\n---\r\n%%\r\n==".into(),
        "<div>".repeat(1_000),
        "|".repeat(2_000) + "\n" + &"|-".repeat(1_000),
        "\0{{{{%%`^".repeat(300),
        String::new(),
    ];
    let names: Vec<_> = (0..notes.len()).map(|index| index.to_string()).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let started = Instant::now();
    let vaults = Repository::with(&names, |name| {
        notes[name.parse::<usize>().unwrap()].clone().into()
    })
    .load();
    let results = report::run(&vaults, current().as_ref());
    report::print(&[report::run(&vaults, current().as_ref())], usize::MAX);
    for case in &results.cases {
        let unanswered = case
            .outcome
            .difference()
            .filter(|found| found.feature == "no answer");
        let is_too_deep = case.id.starts_with("notes/5.md :: html/");
        assert_eq!(
            unanswered.is_some(),
            is_too_deep,
            "{}: {unanswered:?}",
            case.id
        );
    }
    assert!(started.elapsed() < Duration::from_secs(60));
}
