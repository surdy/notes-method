//! Refuses a change that touches both the parser and what judges it.
//!
//! A change is everything in a pull request, or everything in one push.

use crate::known::DEMOTED;
use anyhow::{Context, bail};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use toml::{Table, Value};

const COMPARISON: &str = "crates/notesmith-parity/";
const CANDIDATES: &str = "crates/notesmith-parity/src/candidates/";
const REGISTRY: &str = "crates/notesmith-parity/src/candidates/mod.rs";
const MANIFEST: &str = "crates/notesmith-parity/Cargo.toml";
const KNOWN_FAILURES: &str = "test-fixtures/obsidian-parity/known-failures/";

/// Captures, known failures, normalization rules, the comparison itself, and what makes or
/// runs them. A folder ends with `/`.
const JUDGE: [&str; 5] = [
    COMPARISON,
    "test-fixtures/obsidian-parity/",
    "tools/obsidian-parity/",
    "tools/obsidian-capture/",
    ".github/workflows/ci.yml",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Decides what a candidate answers.
    Parser,
    /// Decides whether an answer is right.
    Judge,
}

/// Which side a file is on, given the crates that the candidates are built from. Cargo.toml
/// and Cargo.lock depend on what changed in them, see `is_other_build`.
pub fn side(path: &str, crates: &[&str]) -> Option<Side> {
    if path == "crates/notesmith-parity/README.md" {
        return None;
    }
    if path == "rust-toolchain.toml"
        || path.starts_with(".cargo/")
        || (path.starts_with(CANDIDATES) && path != REGISTRY)
    {
        return Some(Side::Parser);
    }
    if JUDGE.iter().any(|part| path.starts_with(part)) {
        return Some(Side::Judge);
    }
    let (name, inside) = path.strip_prefix("crates/")?.split_once('/')?;
    // Its tests do not change what the parser answers.
    (crates.contains(&name) && !inside.starts_with("tests/")).then_some(Side::Parser)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub parser: Vec<String>,
    pub judge: Vec<String>,
    /// Why both at once are fine this time.
    pub exception: Option<&'static str>,
}

impl Touched {
    pub fn allowed(&self) -> bool {
        self.parser.is_empty() || self.judge.is_empty() || self.exception.is_some()
    }
}

/// What changed from where `head` left `base`, up to `head`.
pub fn touched(
    repository: &Path,
    base: &str,
    head: &str,
    crates: &[&str],
) -> anyhow::Result<Touched> {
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
        match side(path, crates) {
            Some(Side::Parser) => touched.parser.push(path.into()),
            Some(Side::Judge) => touched.judge.push(path.into()),
            None if matches!(path, "Cargo.toml" | "Cargo.lock") => {
                let is_other = is_other_build(
                    path,
                    &Build::at(repository, base)?,
                    &Build::at(repository, head)?,
                    crates,
                );
                if is_other {
                    touched.parser.push(path.into());
                }
            }
            None => {}
        }
    }
    let is_in = |commit: &str, path: &str| exists(repository, commit, path);
    if !is_in(base, MANIFEST)? {
        touched.exception = Some("there was no comparison before");
    } else if is_registration(&touched, |path| is_in(base, path), |path| is_in(head, path))? {
        touched.exception = Some("it only adds or removes a whole candidate");
    }
    Ok(touched)
}

/// Whether all this does is add or remove whole candidates, each with its adapter and known
/// failures. A new one has no passing cases to lose, and its library was on neither side when
/// it came in. The cases of one that goes have to be acknowledged.
fn is_registration(
    touched: &Touched,
    was: impl Fn(&str) -> anyhow::Result<bool>,
    is: impl Fn(&str) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    let mut allowed = BTreeSet::from([REGISTRY.to_string(), MANIFEST.to_string()]);
    for path in &touched.parser {
        let name = path
            .strip_prefix(CANDIDATES)
            .and_then(|name| name.strip_suffix(".rs"));
        let Some(name) = name.filter(|name| !name.contains('/')) else {
            return Ok(false);
        };
        let known = format!("{KNOWN_FAILURES}{name}.txt");
        let is_added = !was(path)? && !was(&known)?;
        let is_removed = !is(path)? && !is(&known)?;
        if !is_added && !is_removed {
            return Ok(false);
        }
        if is_removed {
            allowed.insert(DEMOTED.to_string());
        }
        allowed.insert(known);
    }
    Ok(!touched.parser.is_empty() && touched.judge.iter().all(|path| allowed.contains(path)))
}

fn exists(repository: &Path, commit: &str, path: &str) -> anyhow::Result<bool> {
    let found = git(repository, &["ls-tree", "--name-only", commit, "--", path])?;
    Ok(!found.is_empty())
}

/// What cargo is told to build.
struct Build {
    manifest: String,
    lock: String,
}

impl Build {
    fn at(repository: &Path, commit: &str) -> anyhow::Result<Self> {
        let read = |path: &str| {
            if exists(repository, commit, path)? {
                git(repository, &["show", &format!("{commit}:{path}")])
            } else {
                Ok(String::new())
            }
        };
        Ok(Self {
            manifest: read("Cargo.toml")?,
            lock: read("Cargo.lock")?,
        })
    }
}

/// Whether the change to Cargo.toml or Cargo.lock can reach one of `crates`. If that cannot
/// be told, it can.
fn is_other_build(path: &str, base: &Build, head: &Build, crates: &[&str]) -> bool {
    let (Ok(before), Ok(after)) = (closure(&base.lock, crates), closure(&head.lock, crates)) else {
        return true;
    };
    if path == "Cargo.lock" {
        return before != after;
    }
    let names: BTreeSet<&str> = before
        .iter()
        .chain(&after)
        .map(|package| package.name.as_str())
        .chain(crates.iter().copied())
        .collect();
    let (Ok(before), Ok(after)) = (
        relevant(&base.manifest, &names),
        relevant(&head.manifest, &names),
    ) else {
        return true;
    };
    before != after
}

/// The root Cargo.toml without the list of members and without dependencies that are not
/// among `names`.
fn relevant(manifest: &str, names: &BTreeSet<&str>) -> anyhow::Result<Table> {
    let mut manifest: Table = manifest.parse()?;
    if let Some(Value::Table(workspace)) = manifest.get_mut("workspace") {
        workspace.remove("members");
        workspace.remove("exclude");
        if let Some(Value::Table(dependencies)) = workspace.get_mut("dependencies") {
            dependencies.retain(|key, value| {
                let package = value.get("package").and_then(Value::as_str);
                names.contains(key) || package.is_some_and(|name| names.contains(name))
            });
        }
    }
    Ok(manifest)
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Package {
    name: String,
    version: String,
    /// Not there for a crate of this workspace.
    source: Option<String>,
    checksum: Option<String>,
    /// Name and version of each.
    dependencies: BTreeSet<(String, String)>,
}

/// The crates of this workspace that `root` is built from, itself included.
pub fn workspace_crates(lock: &str, root: &str) -> anyhow::Result<BTreeSet<String>> {
    let packages = closure(lock, &[root])?.into_iter();
    let own = packages.filter(|package| package.source.is_none());
    Ok(own.map(|package| package.name).collect())
}

/// Every package in Cargo.lock that one of `roots` is built from. Those needed only by its
/// tests are among them, because Cargo.lock does not tell them apart.
fn closure(lock: &str, roots: &[&str]) -> anyhow::Result<BTreeSet<Package>> {
    let lock: Table = lock.parse()?;
    let mut packages: BTreeMap<&str, Vec<&Table>> = BTreeMap::new();
    for package in lock
        .get("package")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let package = package.as_table().context("not a package")?;
        let name = text(package, "name").context("a package without a name")?;
        packages.entry(name).or_default().push(package);
    }
    // `name`, or `name version` if there are several, or `name version (source)`.
    let find = |wanted: &str| -> anyhow::Result<&Table> {
        let mut parts = wanted.splitn(3, ' ');
        let name = parts.next().unwrap_or_default();
        let version = parts.next();
        let source = parts.next().map(|source| source.trim_matches(['(', ')']));
        let candidates = packages.get(name).into_iter().flatten();
        let mut fitting = candidates.filter(|package| {
            version.is_none_or(|version| text(package, "version") == Some(version))
                && source.is_none_or(|source| text(package, "source") == Some(source))
        });
        fitting
            .next()
            .copied()
            .with_context(|| format!("no package {wanted}"))
    };

    let mut found = BTreeSet::new();
    let mut open: Vec<&Table> = Vec::new();
    for root in roots.iter().filter(|root| packages.contains_key(*root)) {
        open.push(find(root)?);
    }
    while let Some(table) = open.pop() {
        let owned = |key: &str| text(table, key).map(String::from);
        let mut needs = Vec::new();
        for name in table
            .get("dependencies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            needs.push(find(name.as_str().context("not a name")?)?);
        }
        let id = |package: &Table| {
            let part = |key: &str| text(package, key).unwrap_or_default().to_string();
            (part("name"), part("version"))
        };
        let (name, version) = id(table);
        let package = Package {
            name,
            version,
            source: owned("source"),
            checksum: owned("checksum"),
            dependencies: needs.iter().map(|package| id(package)).collect(),
        };
        if found.insert(package) {
            open.extend(needs);
        }
    }
    Ok(found)
}

fn text<'a>(package: &'a Table, key: &str) -> Option<&'a str> {
    package.get(key).and_then(Value::as_str)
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
