//! The cases that are kept outside the repository, to see whether the score there keeps up with
//! the score here. Whoever works on the parser is not told more than numbers.

use crate::corpus::{self, Vault};
use crate::report::{self, Outcome, Results};
use anyhow::{Context, anyhow, bail, ensure};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// The hash of the folder, as `tools/obsidian-parity/corpus.py` left it. The folder holds a
/// random key, so nobody can confirm a guess about the rest of it with this.
pub const SEAL: &str = "test-fixtures/obsidian-parity/held-back.sha256";
pub const VARIABLE: &str = "NOTESMITH_PARITY_HELD_BACK";
const NAME: &str = "notesmith-parity-held-back";

/// Where the cases are, given how to read an environment variable.
pub fn folder(variable: impl Fn(&str) -> Option<OsString>) -> anyhow::Result<PathBuf> {
    let path = |name: &str| variable(name).filter(|value| !value.is_empty());
    if let Some(folder) = path(VARIABLE) {
        return Ok(folder.into());
    }
    let data = path("XDG_DATA_HOME").map(PathBuf::from);
    let home = || path("HOME").map(|home| Path::new(&home).join(".local/share"));
    let data = data.or_else(home);
    Ok(data
        .with_context(|| format!("set {VARIABLE}, there is no home folder"))?
        .join(NAME))
}

/// Fails without a word about what is in the folder.
pub fn load(repository: &Path, folder: &Path) -> anyhow::Result<Vec<Vault>> {
    let seal = fs::read_to_string(repository.join(SEAL)).with_context(|| SEAL.to_string())?;
    ensure!(
        folder.is_dir(),
        "the held-back cases are not at {}; set {VARIABLE} if they are elsewhere",
        folder.display()
    );
    let hash = corpus::tree_sha256(folder).map_err(|_| unreadable())?;
    if hash != seal.trim() {
        bail!("the held-back cases have changed since they were sealed in {SEAL}");
    }
    let vaults = vaults(folder).map_err(|_| unreadable())?;
    ensure!(!vaults.is_empty(), "there are no held-back cases");
    ensure!(
        vaults.iter().all(|vault| vault.drift.is_empty()),
        "Obsidian has not seen the held-back cases as they are; run tools/obsidian-parity/corpus.py capture"
    );
    Ok(vaults)
}

fn unreadable() -> anyhow::Error {
    anyhow!("the held-back cases cannot be read")
}

fn vaults(folder: &Path) -> anyhow::Result<Vec<Vault>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder.join("vaults"))? {
        let name = entry?.file_name().into_string();
        names.push(name.map_err(|_| unreadable())?);
    }
    names.sort();
    let vault = |name: &String| {
        let capture = folder.join("captures").join(name);
        corpus::load_vault(name, &folder.join("vaults").join(name), &capture, true)
    };
    names.iter().map(vault).collect()
}

/// Nothing but numbers.
pub fn score(vaults: &[Vault], mut results: Results) -> String {
    // These are in the repository as well.
    let is_shared = |feature: &Option<String>| feature.as_deref() == Some(corpus::SHARED);
    results.cases.retain(|case| !is_shared(&case.feature));
    let score = |start: &str| {
        let cases = results.cases.iter();
        report::passing(cases.filter(|case| case.kind.starts_with(start)))
    };
    let cases = results.cases.iter();
    let extra = cases.filter(|case| matches!(case.outcome, Outcome::Extra(_)));
    let rejected: usize = vaults.iter().map(|vault| vault.rejected.len()).sum();
    [
        ("html/strict-off", score("html/strict-off")),
        ("html/strict-on", score("html/strict-on")),
        ("metadata, single fields", score("metadata")),
        ("metadata, whole notes", report::whole_notes(&results)),
        ("extra", extra.count().to_string()),
        ("notes without a capture", rejected.to_string()),
    ]
    .iter()
    .map(|(name, value)| format!("{name:<30} {value}\n"))
    .collect()
}
