//! The cases that may fail, one id per line, in a file for each candidate.

use crate::report::Results;
use anyhow::{Context, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};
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

/// For `<candidate> <case>` whether it passes.
pub type Verdicts = BTreeMap<String, bool>;

/// The verdicts, as `verdicts` reads them. The check of a later change calls this one's to
/// see what there was before, and the other way round, so the format has to stay. Empty
/// cases pass: they earn nothing, but may not turn into failures unseen either.
pub fn cases(results: &Results) -> impl Iterator<Item = String> {
    results.cases.iter().map(|case| {
        let verdict = if case.passes() { "pass" } else { "fail" };
        format!("{verdict} {} {}", results.candidate, case.id)
    })
}

pub fn verdicts(text: &str) -> anyhow::Result<Verdicts> {
    let mut verdicts = Verdicts::new();
    for text in text.lines() {
        let (passes, case) = match text.split_once(' ') {
            Some(("pass", case)) => (true, case),
            Some(("fail", case)) => (false, case),
            _ => bail!("not a verdict: {text:?}"),
        };
        let is_new = verdicts.insert(line(case)?, passes).is_none();
        ensure!(is_new, "there twice: {case:?}");
    }
    Ok(verdicts)
}

fn line(line: &str) -> anyhow::Result<String> {
    let (candidate, case) = line.split_once(' ').unwrap_or_default();
    let is_case = !candidate.is_empty() && !candidate.starts_with('#') && !note(case).is_empty();
    ensure!(is_case, "not a candidate and a case: {line:?}");
    Ok(line.to_string())
}

pub const ACKNOWLEDGED: &str = "test-fixtures/obsidian-parity/acknowledged.txt";

/// The cases whose change of verdict is intended, which are the lines it adds to `ACKNOWLEDGED`, from `before`
/// to `now`. Each paragraph starts with a comment that says why.
pub fn acknowledged(before: &str, now: &str) -> anyhow::Result<BTreeSet<String>> {
    let added = now
        .strip_prefix(before)
        .with_context(|| format!("{ACKNOWLEDGED} is a history: only add lines at its end"))?;
    ensure!(
        before.is_empty() || before.ends_with('\n') || added.is_empty() || added.starts_with('\n'),
        "{ACKNOWLEDGED}: the last line was changed"
    );
    let mut cases = BTreeSet::new();
    let mut has_reason = false;
    for text in added.lines() {
        if text.is_empty() {
            has_reason = false;
        } else if let Some(reason) = text.strip_prefix('#') {
            has_reason |= !reason.trim().is_empty();
        } else if has_reason {
            cases.insert(line(text).context(ACKNOWLEDGED)?);
        } else {
            bail!("{ACKNOWLEDGED}: no comment above says why: {text}");
        }
    }
    Ok(cases)
}

/// Cases with another verdict than before.
#[derive(Debug, Default)]
pub struct Changes {
    /// Passed, and now fail or are gone.
    pub lost: BTreeSet<String>,
    /// Failed, and now pass.
    pub won: BTreeSet<String>,
}

pub fn changes(before: &Verdicts, after: &Verdicts) -> Changes {
    let mut changes = Changes::default();
    for (case, passed) in before {
        match (passed, after.get(case)) {
            (true, None | Some(false)) => changes.lost.insert(case.clone()),
            (false, Some(true)) => changes.won.insert(case.clone()),
            _ => false,
        };
    }
    changes
}

impl Changes {
    /// What the change has to acknowledge and does not. With the same parser as before, a
    /// case can only be won because it is judged differently.
    pub fn unexplained(&self, acknowledged: &BTreeSet<String>, same_parser: bool) -> Changes {
        Changes {
            lost: &self.lost - acknowledged,
            won: if same_parser {
                &self.won - acknowledged
            } else {
                BTreeSet::new()
            },
        }
    }

    /// Acknowledged, but nothing happened to them.
    pub fn pointless(&self, acknowledged: &BTreeSet<String>) -> BTreeSet<String> {
        &(acknowledged - &self.lost) - &self.won
    }
}
