//! The check that CI makes, on the real captures. Fails when a case that passed no longer
//! does, or when a fixture has changed since Obsidian saw it.

use notesmith_parity::corpus::{self, Document, SHARED, Vault};
use notesmith_parity::report::{self, Case, Results, Single};
use notesmith_parity::{candidates, known, waived};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

static VAULTS: LazyLock<Vec<Vault>> = LazyLock::new(|| corpus::load(&repository()).unwrap());
/// One for each candidate.
static RESULTS: LazyLock<Vec<Results>> = LazyLock::new(run);

fn run() -> Vec<Results> {
    with_large_stack(|| {
        let candidates = candidates::all().into_iter();
        candidates
            .map(|candidate| report::run(&VAULTS, candidate.as_ref()))
            .collect()
    })
}

/// The threads of tests have 2 MiB, too little for `notesmith-html` with 10,000 emphases in one
/// another. The command line has 8 MiB.
fn with_large_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(8 << 20);
        thread.spawn_scoped(scope, work).unwrap().join().unwrap()
    })
}

#[test]
fn fixtures_are_what_obsidian_saw() {
    assert!(!VAULTS.is_empty());
    for vault in VAULTS.iter() {
        assert_eq!(
            vault.drift, [""; 0],
            "{}: see crates/notesmith-parity/README.md",
            vault.name
        );
    }
}

#[test]
fn nothing_fails_that_is_not_a_known_failure() {
    for results in RESULTS.iter() {
        let known = known::read(&known::path(&repository(), &results.candidate)).unwrap();
        let verdict = known::judge(results, &known);
        assert_eq!(verdict.regressed, [""; 0]);
        assert_eq!(verdict.stale, [""; 0]);
    }
}

#[test]
fn waivers_are_for_known_failures() {
    let waivers = waived::read(&repository()).unwrap();
    let names: Vec<_> = RESULTS.iter().map(|it| it.candidate.as_str()).collect();
    assert_eq!(waived::of_nobody(&waivers, &names), [""; 0]);
    let unmatched = waived::unmatched(&repository(), &waivers).unwrap();
    assert_eq!(unmatched, [""; 0]);
    for results in RESULTS.iter() {
        let known = known::read(&known::path(&repository(), &results.candidate)).unwrap();
        assert_eq!(waived::mistakes(&waivers, results, &known), [""; 0]);
    }
}

#[test]
fn results_do_not_change_from_run_to_run() {
    let again = run();
    assert_eq!(
        report::print(&RESULTS, usize::MAX),
        report::print(&again, usize::MAX)
    );
}

/// What `failures` tells of a note has to be what `cases` finds.
#[test]
fn one_note_alone_fails_as_it_does_among_all() {
    let used = report::used(&VAULTS);
    let alone = || {
        let candidates = candidates::all().into_iter();
        candidates
            .map(|candidate| {
                let of_vault = |vault| {
                    let single = Single::new(vault, candidate.as_ref(), &used);
                    let notes = vault.documents.iter().filter(|note| vault.is_case(note));
                    failing(
                        &notes
                            .flat_map(|note| single.cases(note))
                            .collect::<Vec<_>>(),
                    )
                };
                VAULTS.iter().flat_map(of_vault).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let among_all = RESULTS.iter().map(|results| failing(&results.cases));
    let among_all: Vec<_> = among_all.collect();
    assert!(among_all.iter().all(|cases| !cases.is_empty()));
    let alone = with_large_stack(alone);
    for (alone, among_all) in alone.iter().zip(&among_all) {
        let differs = alone.iter().zip(among_all).find(|(a, b)| a != b);
        assert_eq!(differs, None);
        assert_eq!(alone.len(), among_all.len());
    }
}

fn failing(cases: &[Case]) -> Vec<(String, String)> {
    let failing = cases
        .iter()
        .filter_map(|case| Some((case.id.clone(), format!("{:?}", case.outcome.difference()?))));
    failing.collect()
}

/// Which kind a case is, where a person chose it.
const KINDS: [&str; 4] = ["minimal", "boundary", "malformed", "unicode"];

#[test]
fn the_corpus_is_named_as_its_readme_says() {
    let vault = |name: &str| VAULTS.iter().find(|vault| vault.name == name).unwrap();
    for (name, by_hash) in [
        ("commonmark", true),
        ("gfm", true),
        ("fuzz", true),
        ("handwritten", false),
    ] {
        let vault = vault(name);
        assert!(vault.by_feature);
        let mut kinds: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let shared = |document: &&Document| vault.feature(document) == Some(SHARED);
        for document in vault.documents.iter().filter(|it| !shared(it)) {
            let parts: Vec<_> = document.path.split('/').collect();
            let [feature, file] = parts[..] else {
                panic!("{name}/{}: not <feature>/<case>.md", document.path)
            };
            let case = file.strip_suffix(".md").unwrap();
            if by_hash {
                let hash = Sha256::digest(document.file.as_ref().unwrap());
                let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
                assert_eq!(case, &hash[..10], "{name}/{}", document.path);
            } else if vault.is_case(document) {
                let kind = KINDS
                    .iter()
                    .find(|kind| case.starts_with(&format!("{kind}-")));
                let kind = kind.unwrap_or_else(|| panic!("{}: which kind?", document.path));
                kinds.entry(feature).or_default().insert(kind);
            }
        }
        for (feature, kinds) in kinds {
            assert_eq!(kinds, KINDS.into(), "{name}/{feature}");
        }
    }
}
