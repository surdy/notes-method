//! Refuses a change that touches both the parser and what judges it.
//!
//! A change is everything in a pull request, or everything in one push. CI asks the guard of
//! the state before it, so nothing here may assume that the newer tree is like this one.

use crate::known::ACKNOWLEDGED;
use anyhow::{Context, bail};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use toml::{Table, Value};

const JUDGE_CRATE: &str = "notesmith-parity";
const COMPARISON: &str = "crates/notesmith-parity/";
const CANDIDATES: &str = "crates/notesmith-parity/src/candidates/";
const REGISTRY: &str = "crates/notesmith-parity/src/candidates/mod.rs";
const MANIFEST: &str = "crates/notesmith-parity/Cargo.toml";
const FIXTURES: &str = "test-fixtures/obsidian-parity/";
const KNOWN_FAILURES: &str = "test-fixtures/obsidian-parity/known-failures/";

/// Captures, known failures, normalization rules, the comparison itself, and what makes or
/// runs them. A folder ends with `/`.
const JUDGE: [&str; 6] = [
    COMPARISON,
    FIXTURES,
    "tools/obsidian-parity/",
    "tools/obsidian-capture/",
    "tools/obsidian-fuzz/",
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
/// and Cargo.lock depend on what changed in them, see `sides_of_build`.
pub fn side(path: &str, crates: &BTreeSet<String>) -> Option<Side> {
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
    (crates.contains(name) && !inside.starts_with("tests/")).then_some(Side::Parser)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub parser: Vec<String>,
    pub judge: Vec<String>,
    /// Those of both that were not there before.
    pub added: BTreeSet<String>,
    /// Why both at once are fine this time.
    pub exception: Option<&'static str>,
}

impl Touched {
    pub fn allowed(&self) -> bool {
        self.parser.is_empty() || self.judge.is_empty() || self.exception.is_some()
    }
}

/// The files, one on each line. Only new fixtures are one line for a folder with many of them, so
/// that a new vault is not thousands. What is edited or deleted always has its name here.
pub fn by_folder(paths: &[String], added: &BTreeSet<String>) -> Vec<String> {
    const DEPTH: usize = 4; // as in test-fixtures/obsidian-parity/captures/gfm/
    const FEW: usize = 5;
    let mut folders = BTreeMap::<String, Vec<&String>>::new();
    let mut lines = Vec::new();
    for path in paths {
        if !path.starts_with(FIXTURES) || !added.contains(path) {
            lines.push(path.clone());
            continue;
        }
        let parts: Vec<_> = path.split_inclusive('/').collect();
        let folder = parts[..(parts.len() - 1).min(DEPTH)].concat();
        folders.entry(folder).or_default().push(path);
    }
    for (folder, paths) in folders {
        if paths.len() <= FEW {
            lines.extend(paths.into_iter().cloned());
        } else {
            lines.push(format!("{folder} ({} new files)", paths.len()));
        }
    }
    lines.sort();
    lines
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
        &["diff", "--name-status", "-z", "--no-renames", base, head],
    )?;

    let (before, after) = (Build::at(repository, base)?, Build::at(repository, head)?);
    let mut crates = candidate_crates(&before.lock).unwrap_or_default();
    crates.extend(candidate_crates(&after.lock).unwrap_or_default());

    let mut touched = Touched::default();
    let mut fields = changed.split('\0');
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        let sides = if matches!(path, "Cargo.toml" | "Cargo.lock") {
            sides_of_build(path, &before, &after, &crates)
        } else {
            side(path, &crates).into_iter().collect()
        };
        if status == "A" && !sides.is_empty() {
            touched.added.insert(path.into());
        }
        for side in sides {
            match side {
                Side::Parser => touched.parser.push(path.into()),
                Side::Judge => touched.judge.push(path.into()),
            }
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
            allowed.insert(ACKNOWLEDGED.to_string());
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

/// The crates of this workspace that the candidates are built from. Only they have any use for
/// one here, so it is all that the comparison depends on.
pub fn candidate_crates(lock: &str) -> anyhow::Result<BTreeSet<String>> {
    let packages = closure(lock, [JUDGE_CRATE])?.into_iter();
    let own = packages.filter(|package| package.source.is_none());
    let mut crates: BTreeSet<_> = own.map(|package| package.name).collect();
    crates.remove(JUDGE_CRATE);
    Ok(crates)
}

/// Whose build the change to Cargo.toml or Cargo.lock can reach. If that cannot be told, it
/// is the parser's.
fn sides_of_build(path: &str, base: &Build, head: &Build, crates: &BTreeSet<String>) -> Vec<Side> {
    // What the parser is built from, and what only the comparison is. That crate itself is
    // left out, because its Cargo.toml already says what it needs.
    let split = |lock: &str| {
        let parser = closure(lock, crates.iter().map(String::as_str))?;
        let mut judge = closure(lock, [JUDGE_CRATE])?;
        judge.retain(|package| package.name != JUDGE_CRATE && !parser.contains(package));
        anyhow::Ok((parser, judge))
    };
    let (Ok((before, judge_before)), Ok((after, judge_after))) =
        (split(&base.lock), split(&head.lock))
    else {
        return vec![Side::Parser];
    };
    if path == "Cargo.lock" {
        let changed = [
            (before != after, Side::Parser),
            (judge_before != judge_after, Side::Judge),
        ];
        return changed
            .into_iter()
            .filter_map(|(changed, side)| changed.then_some(side))
            .collect();
    }
    let names: BTreeSet<&str> = before
        .iter()
        .chain(&after)
        .map(|package| package.name.as_str())
        .chain(crates.iter().map(String::as_str))
        .collect();
    match (
        relevant(&base.manifest, &names),
        relevant(&head.manifest, &names),
    ) {
        (Ok(before), Ok(after)) if before == after => Vec::new(),
        _ => vec![Side::Parser],
    }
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

/// Every package in Cargo.lock that one of `roots` is built from. Those needed only by its
/// tests are among them, because Cargo.lock does not tell them apart.
fn closure<'a>(
    lock: &str,
    roots: impl IntoIterator<Item = &'a str>,
) -> anyhow::Result<BTreeSet<Package>> {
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
    for root in roots.into_iter().filter(|root| packages.contains_key(root)) {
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
