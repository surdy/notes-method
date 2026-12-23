//! The check that CI makes, on the real captures. Fails when a case that passed no longer
//! does, or when a fixture has changed since Obsidian saw it.

use notesmith_parity::{candidates, corpus, known, report};
use std::path::PathBuf;

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn fixtures_are_what_obsidian_saw() {
    let vaults = corpus::load(&repository()).unwrap();
    assert!(!vaults.is_empty());
    for vault in vaults {
        assert_eq!(
            vault.drift, [""; 0],
            "{}: see crates/notesmith-parity/README.md",
            vault.name
        );
    }
}

#[test]
fn nothing_fails_that_is_not_a_known_failure() {
    let vaults = corpus::load(&repository()).unwrap();
    for candidate in candidates::all() {
        let known = known::read(&known::path(&repository(), candidate.name())).unwrap();
        let verdict = known::judge(&report::run(&vaults, candidate.as_ref()), &known);
        assert_eq!(verdict.regressed, [""; 0]);
        assert_eq!(verdict.stale, [""; 0]);
    }
}

#[test]
fn results_do_not_change_from_run_to_run() {
    let vaults = corpus::load(&repository()).unwrap();
    for candidate in candidates::all() {
        let print = || report::print(&[report::run(&vaults, candidate.as_ref())], usize::MAX);
        assert_eq!(print(), print());
    }
}
