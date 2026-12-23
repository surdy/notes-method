//! The cases that may fail, one id per line, in a file for each candidate.

use crate::report::Results;
use anyhow::{Context, bail, ensure};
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
    // A field that only the candidate had is no case any more once it is gone.
    let notes: BTreeSet<&str> = results.cases.iter().map(|case| note(&case.id)).collect();
    for id in stale {
        if notes.contains(note(&id)) {
            verdict.promotable.push(id);
        } else {
            verdict.stale.push(id);
        }
    }
    verdict
}

/// The document that a case is about.
pub fn note(case: &str) -> &str {
    case.rsplit_once(" :: ").map_or("", |(note, _)| note)
}

/// Read what `passing` printed: `<candidate> <case>` on every line.
pub fn passed(text: &str) -> anyhow::Result<BTreeSet<String>> {
    text.lines().map(line).collect()
}

fn line(line: &str) -> anyhow::Result<String> {
    let (candidate, case) = line.split_once(' ').unwrap_or_default();
    let is_case = !candidate.is_empty() && !candidate.starts_with('#') && !note(case).is_empty();
    ensure!(is_case, "not a candidate and a case: {line:?}");
    Ok(line.to_string())
}

pub const DEMOTED: &str = "test-fixtures/obsidian-parity/demoted.txt";

/// The cases that a change gives up, which are the lines it adds to `DEMOTED`, from `before`
/// to `now`. Each paragraph starts with a comment that says why.
pub fn acknowledged(before: &str, now: &str) -> anyhow::Result<BTreeSet<String>> {
    let added = now
        .strip_prefix(before)
        .with_context(|| format!("{DEMOTED} is a history: only add lines at its end"))?;
    ensure!(
        before.is_empty() || before.ends_with('\n') || added.is_empty() || added.starts_with('\n'),
        "{DEMOTED}: the last line was changed"
    );
    let mut cases = BTreeSet::new();
    let mut has_reason = false;
    for text in added.lines() {
        if text.is_empty() {
            has_reason = false;
        } else if let Some(reason) = text.strip_prefix('#') {
            has_reason |= !reason.trim().is_empty();
        } else if has_reason {
            cases.insert(line(text).context(DEMOTED)?);
        } else {
            bail!("{DEMOTED}: no comment above says why: {text}");
        }
    }
    Ok(cases)
}

/// What passed before, and now fails or is gone, without being acknowledged.
pub fn demoted(
    all: &[Results],
    passed: &BTreeSet<String>,
    acknowledged: &BTreeSet<String>,
) -> Vec<String> {
    let passing: BTreeSet<String> = all.iter().flat_map(passing).collect();
    let lost = passed.difference(&passing);
    lost.filter(|line| !acknowledged.contains(*line))
        .cloned()
        .collect()
}

/// The cases that pass, as `passed` reads them. Empty ones are among them: they earn nothing,
/// but may not turn into failures unseen either.
pub fn passing(results: &Results) -> impl Iterator<Item = String> {
    let cases = results.cases.iter().filter(|case| case.passes());
    cases.map(|case| format!("{} {}", results.candidate, case.id))
}
