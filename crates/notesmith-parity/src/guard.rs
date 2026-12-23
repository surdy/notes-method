//! Refuses a change that touches both the parser and what judges it.
//!
//! A change is everything in a pull request, or everything in one push.

use anyhow::{Context, bail};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// Whatever decides what a candidate answers. A folder ends with `/`.
pub const PARSER: [&str; 5] = [
    "crates/notesmith-html/",
    "crates/notesmith-vault/",
    "crates/notesmith-index/",
    "crates/notesmith-core/",
    "crates/notesmith-parity/src/candidates/current.rs",
];
/// Tests of the parser do not change its answers.
const PARSER_TESTS: &str = "/tests/";
/// Dependencies that parse. Looked up in Cargo.toml and Cargo.lock.
pub const PARSER_DEPENDENCIES: [&str; 3] = ["comrak", "regex", "serde_yaml"];

/// Captures, known failures, normalization rules and the comparison itself.
pub const JUDGE: [&str; 2] = ["test-fixtures/obsidian-parity/", "crates/notesmith-parity/"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub parser: Vec<String>,
    pub judge: Vec<String>,
}

impl Touched {
    pub fn allowed(&self) -> bool {
        self.parser.is_empty() || self.judge.is_empty()
    }
}

/// What changed from where `head` left `base`, up to `head`.
pub fn touched(repository: &Path, base: &str, head: &str) -> anyhow::Result<Touched> {
    // A name that starts with `-` would be an option.
    for name in [base, head] {
        git(
            repository,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{name}^{{commit}}"),
            ],
        )?;
    }
    let base = git(repository, &["merge-base", base, head])
        .with_context(|| format!("{base} and {head} have no common history"))?;
    let base = base.trim();
    let changed = git(
        repository,
        &["diff", "--name-only", "-z", "--no-renames", base, head],
    )?;

    let mut touched = Touched::default();
    for path in changed.split('\0').filter(|path| !path.is_empty()) {
        // First the parser: the adapter of a candidate is inside the comparison's folder.
        if let Some(part) = PARSER.iter().find(|part| path.starts_with(*part)) {
            // Something new has no passing cases to lose.
            let is_new = git(repository, &["ls-tree", "--name-only", base, "--", part])?.is_empty();
            if !path.contains(PARSER_TESTS) && !is_new {
                touched.parser.push(path.into());
            }
        } else if JUDGE.iter().any(|part| path.starts_with(part)) {
            touched.judge.push(path.into());
        } else if matches!(path, "Cargo.toml" | "Cargo.lock") {
            let at = |commit: &str| {
                git(repository, &["show", &format!("{commit}:{path}")]).unwrap_or_default()
            };
            if dependencies(&at(base)) != dependencies(&at(head)) {
                touched.parser.push(path.into());
            }
        }
    }
    Ok(touched)
}

/// What Cargo.toml or Cargo.lock says about the dependencies that parse.
fn dependencies(text: &str) -> BTreeSet<&str> {
    let in_manifest = text.lines().filter(|line| {
        let name = line.split(['=', '.']).next().unwrap_or_default().trim();
        PARSER_DEPENDENCIES.contains(&name)
    });
    let in_lock = text.split("[[package]]").filter(|package| {
        PARSER_DEPENDENCIES
            .iter()
            .any(|name| package.starts_with(&format!("\nname = \"{name}\"\n")))
    });
    in_manifest.chain(in_lock.map(str::trim)).collect()
}

fn git(repository: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .output()
        .context("git")?;
    if !output.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
