//! The adapter for today's renderer and extraction.

mod common;

use common::Repository;
use notesmith_parity::candidates;
use notesmith_parity::metadata::Fields;
use notesmith_parity::report::{self, Outcome};
use std::time::{Duration, Instant};

fn metadata(note: &str) -> Fields {
    let vaults = Repository::with(&["a", "b"], |name| {
        if name == "a" { note.into() } else { "x".into() }
    })
    .load();
    let current = candidates::all().remove(0);
    current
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
        "---\nn: 1.0\nl: \"[[b|é]]\"\ntags: [t]\n---\né [[b#c|x]] [[#d]] ![[z.png]] [s](https://e.org) #u\n- [x] t\ntext ^id\n",
    );
    assert_eq!(
        shown(&fields, "frontmatter"),
        r#"{l: "[[b|é]]", n: 1, tags: ["t"]}"#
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
    assert_eq!(shown(&fields, "tags"), r##"[{tag: "#t"}, {tag: "#u"}]"##);
    assert_eq!(
        shown(&fields, "listItems"),
        r#"[{position: {start: 92, end: 99}, task: "x"}]"#
    );
    assert_eq!(
        shown(&fields, "blocks"),
        r#"{id: {id: "id", position: {start: 100, end: 108}}}"#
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
    let results = report::run(&vaults, candidates::all()[0].as_ref());
    for case in &results.cases {
        let refused =
            matches!(&case.outcome, Outcome::Fail(found) if found.candidate.contains("UTF-8"));
        assert_eq!(refused, case.id.starts_with("notes/bad.md"), "{}", case.id);
    }
    assert_eq!(
        shown(&metadata("---\na: [\n---\n[[b"), "frontmatter"),
        "nothing"
    );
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
    let results = report::run(&vaults, candidates::all()[0].as_ref());
    report::print(
        &[report::run(&vaults, candidates::all()[0].as_ref())],
        usize::MAX,
    );
    for case in &results.cases {
        if let Outcome::Fail(found) = &case.outcome {
            assert_ne!(
                found.feature, "no answer",
                "{}: {}",
                case.id, found.candidate
            );
        }
    }
    assert!(started.elapsed() < Duration::from_secs(60));
}
