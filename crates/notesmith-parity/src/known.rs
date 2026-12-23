//! The cases that may fail, one id per line, in a file for each candidate.

use crate::report::Results;
use anyhow::Context;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const HEADER: &str = "# Cases that may fail. Do not edit; see crates/notesmith-parity/README.md\n";

pub fn path(repository: &Path, candidate: &str) -> PathBuf {
    repository
        .join("test-fixtures/obsidian-parity/known-failures")
        .join(format!("{candidate}.txt"))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Fails, and may not.
    pub regressed: Vec<String>,
    /// May fail, and passes.
    pub promotable: Vec<String>,
    /// Is not a case at all.
    pub stale: Vec<String>,
}

pub fn read(path: &Path) -> anyhow::Result<BTreeSet<String>> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    Ok(text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("# "))
        .map(String::from)
        .collect())
}

pub fn write(path: &Path, cases: &BTreeSet<String>) -> anyhow::Result<()> {
    let mut text = String::from(HEADER);
    for case in cases {
        text.push_str(case);
        text.push('\n');
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, text).with_context(|| path.display().to_string())
}

pub fn judge(results: &Results, known: &BTreeSet<String>) -> Verdict {
    let mut verdict = Verdict::default();
    let mut stale = known.clone();
    for case in &results.cases {
        match (stale.remove(&case.id), case.passes()) {
            (true, true) => verdict.promotable.push(case.id.clone()),
            (false, false) => verdict.regressed.push(case.id.clone()),
            _ => {}
        }
    }
    verdict.stale.extend(stale);
    verdict
}

/// Cases that have to pass and do not, or are gone.
pub fn missing(results: &Results, must_pass: &BTreeSet<String>) -> Vec<String> {
    let passing: BTreeSet<_> = results
        .cases
        .iter()
        .filter(|case| case.passes())
        .map(|case| &case.id)
        .collect();
    must_pass
        .iter()
        .filter(|id| !passing.contains(id))
        .cloned()
        .collect()
}
