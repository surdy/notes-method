//! The committed captures, together with the documents they were made from.

use anyhow::{Context, ensure};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use walkdir::{DirEntry, WalkDir};

/// One vault per line, as a path from the root of the repository.
pub const VAULTS: &str = "test-fixtures/obsidian-parity/vaults.txt";
pub const CAPTURES: &str = "test-fixtures/obsidian-parity/captures";
/// The vaults in here have a folder for each feature, and in it a note for each case.
pub const CORPUS: &str = "test-fixtures/obsidian-parity/corpus/";
/// Except this folder, whose files are there for cases to link to.
pub const SHARED: &str = "shared";
/// How many notes of each folder a partial capture makes again, though nothing about them changed.
const SAMPLE: usize = 2;
/// Notes that git cannot carry, by their path. The capture tool makes them for Obsidian.
const MADE_NOTES: &str = ".made-notes.json";

/// Obsidian's name for each setting of "Strict line breaks", and whether it is on.
pub const PAGES: [(&str, bool); 2] = [("html/strict-off", false), ("html/strict-on", true)];

pub struct Vault {
    pub name: String,
    /// Whether its folders are features.
    pub by_feature: bool,
    pub documents: Vec<Document>,
    /// The path of every file, for candidates to resolve links. Not those in `made`.
    pub files: Vec<String>,
    /// Path and text of notes that are no files here, but were there for Obsidian.
    pub made: BTreeMap<String, String>,
    /// Documents that the capture tool could not capture, with the reason.
    pub rejected: Vec<(String, String)>,
    /// Ways in which the vault is no longer what was captured.
    pub drift: Vec<String>,
}

/// What could not be read is an error that costs this document its cases, not the run.
pub struct Document {
    pub path: String,
    pub file: Result<Vec<u8>, String>,
    /// In the order of `PAGES`.
    pub pages: [Result<Page, String>; 2],
    pub metadata: Result<String, String>,
}

pub struct Page {
    pub html: String,
    pub vault_id: Option<String>,
    /// What Obsidian gave Mermaid, for each `.mermaid` element on the page. `None` for one
    /// that the note contains as HTML, which Obsidian leaves alone.
    pub mermaid: Vec<Option<String>>,
}

// The capture tool may add to this file, so unknown fields are fine.
#[derive(Deserialize)]
struct Record {
    /// Of a capture of all notes at once, which has no `runs`.
    #[serde(flatten)]
    only: Option<Run>,
    /// Of one that `tools/obsidian-parity/partial.py` made, the oldest first.
    #[serde(default)]
    runs: Vec<Run>,
    /// Every file of the capture but capture.json itself.
    files: Option<BTreeMap<String, String>>,
    documents: Vec<Captured>,
    #[serde(default)]
    rejected: Vec<Rejected>,
}

/// One run of the capture tool, and the vault that it saw.
#[derive(Deserialize)]
struct Run {
    corpus_sha256: String,
    made_notes_sha256: Option<String>,
    #[serde(default)]
    tool_sha256: BTreeMap<String, String>,
    #[serde(default)]
    obsidian: Value,
    #[serde(default)]
    environment: Value,
    #[serde(default)]
    settings: Value,
    sample: Option<Sample>,
}

/// Older notes that this run captured again to see whether they are still the same.
#[derive(Deserialize)]
struct Sample {
    seed: String,
    same: Vec<String>,
}

#[derive(Deserialize)]
struct Captured {
    path: String,
    run: Option<usize>,
    captures: BTreeMap<String, Capture>,
}

#[derive(Deserialize, Default)]
struct Capture {
    vault_id: Option<String>,
    #[serde(default)]
    mermaid: Vec<Option<String>>,
}

#[derive(Deserialize)]
struct Rejected {
    path: String,
    reason: String,
}

pub fn load(repository: &Path) -> anyhow::Result<Vec<Vault>> {
    let path = repository.join(VAULTS);
    let vaults = fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    let mut names = BTreeSet::new();
    vaults
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let name = line.rsplit('/').next().unwrap_or(line);
            ensure!(names.insert(name), "two vaults are called {name}");
            let capture = repository.join(CAPTURES).join(name);
            load_vault(
                name,
                &repository.join(line),
                &capture,
                line.starts_with(CORPUS),
            )
            .with_context(|| format!("the capture of {line}"))
        })
        .collect()
}

/// The hash that `capture.py` calls `corpus_sha256`: of all files below `root`, with their
/// paths, but not of hidden ones and not of folders.
pub fn tree_sha256(root: &Path) -> anyhow::Result<String> {
    let mut entries = Vec::new();
    for entry in visible(root) {
        let entry = entry?;
        let path = slashed(entry.path(), root);
        let kind = entry.file_type();
        if kind.is_dir() {
            continue;
        }
        let mut fields = vec![path];
        if kind.is_symlink() {
            fields.push("link".into());
            fields.push(fs::read_link(entry.path())?.to_string_lossy().into_owned());
        } else {
            let executable = entry.metadata()?.permissions().mode() & 0o111 != 0;
            fields.push(if executable { "executable" } else { "file" }.into());
            fields.push(hex(&Sha256::digest(fs::read(entry.path())?)));
        }
        entries.push(fields);
    }
    entries.sort();
    // As Python's `json.dumps` writes it.
    let entries: Vec<_> = entries
        .iter()
        .map(|fields| {
            let fields: Vec<_> = fields.iter().map(|field| python_string(field)).collect();
            format!("[{}]", fields.join(", "))
        })
        .collect();
    Ok(hex(&Sha256::digest(format!("[{}]", entries.join(", ")))))
}

/// The SHA-256 of every file below `folder`, by its path.
pub fn file_hashes(folder: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    let mut hashes = BTreeMap::new();
    for entry in WalkDir::new(folder) {
        let entry = entry?;
        if !entry.file_type().is_dir() {
            let hash = hex(&Sha256::digest(fs::read(entry.path())?));
            hashes.insert(slashed(entry.path(), folder), hash);
        }
    }
    Ok(hashes)
}

/// Files of a capture that are not as the capture tool wrote them.
fn edited(
    capture: &Path,
    recorded: Option<&BTreeMap<String, String>>,
) -> anyhow::Result<Vec<String>> {
    let Some(recorded) = recorded else {
        return Ok(vec!["capture.json has no hashes of the files".into()]);
    };
    let mut present = file_hashes(capture)?;
    present.remove("capture.json");
    let changed = present
        .iter()
        .filter(|(path, hash)| recorded.get(*path) != Some(*hash))
        .map(|(path, _)| format!("{path}: not what the capture tool wrote"));
    let gone = recorded
        .keys()
        .filter(|path| !present.contains_key(*path))
        .map(|path| format!("{path}: gone from the capture"));
    Ok(changed.chain(gone).collect())
}

fn read_record(capture: &Path) -> anyhow::Result<Record> {
    let record = fs::read_to_string(capture.join("capture.json")).context("capture.json")?;
    serde_json::from_str(&record).context("capture.json")
}

/// How many documents of a committed vault come from each run of the capture tool. More than one
/// run is a capture that was not made of all notes at once.
pub fn runs(repository: &Path, vault: &Vault) -> anyhow::Result<Vec<usize>> {
    let record = read_record(&repository.join(CAPTURES).join(&vault.name))?;
    let mut counts = vec![0; record.runs.len().max(1)];
    for document in &record.documents {
        if let Some(count) = counts.get_mut(document.run.unwrap_or_default()) {
            *count += 1;
        }
    }
    Ok(counts)
}

/// Why the runs that a capture was made in do not add up to one of all notes at once.
fn mixed(record: &Record) -> Vec<String> {
    let (runs, documents) = (&record.runs, &record.documents);
    let mut wrong = Vec::new();
    if runs.is_empty() {
        return wrong;
    }
    for document in documents {
        if document.run.is_none_or(|run| run >= runs.len()) {
            wrong.push(format!("{}: from no run in capture.json", document.path));
        }
    }
    // The sample shows whether another capture.py matters. The others decide what Obsidian does.
    let others = |run: &Run| {
        let mut tool = run.tool_sha256.clone();
        tool.remove("capture.py");
        tool
    };
    let given = |value: &Value| value.as_object().is_some_and(|fields| !fields.is_empty());
    for (number, run) in runs.iter().enumerate() {
        let (tool, first) = (others(run), &runs[0]);
        for (what, known, same) in [
            (
                "version of Obsidian",
                given(&run.obsidian),
                run.obsidian == first.obsidian,
            ),
            (
                "environment",
                given(&run.environment),
                run.environment == first.environment,
            ),
            (
                "settings",
                given(&run.settings),
                run.settings == first.settings,
            ),
            (
                "tool, apart from capture.py",
                !tool.is_empty(),
                tool == others(first),
            ),
        ] {
            // Otherwise two runs that both say nothing would be the same.
            if !known {
                wrong.push(format!("run {number}: does not say which {what}"));
            } else if !same {
                wrong.push(format!("run {number}: not the same {what} as run 0"));
            }
        }
        let Some(taken) = &run.sample else {
            if number > 0 {
                wrong.push(format!("run {number}: no sample of the older notes"));
            }
            continue;
        };
        // Which notes were older is only known of the last run. Those before it were the last
        // one when they were checked.
        let older = documents
            .iter()
            .filter(|document| document.run.is_some_and(|run| run < number));
        if taken.seed != run.corpus_sha256
            || number + 1 == runs.len()
                && taken.same != sample(&taken.seed, older.map(|document| &document.path))
        {
            wrong.push(format!(
                "run {number}: not the sample that the notes ask for"
            ));
        }
    }
    wrong
}

/// As `sample` in partial.py: some notes of each folder, chosen by the hash of the vault.
fn sample<'a>(seed: &str, notes: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut folders: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for note in notes {
        let folder = note.split_once('/').map_or("", |(folder, _)| folder);
        let order = Sha256::digest(format!("{seed}\n{note}"));
        folders.entry(folder).or_default().push((order, note));
    }
    let mut chosen = Vec::new();
    for mut notes in folders.into_values() {
        notes.sort();
        chosen.extend(notes.into_iter().take(SAMPLE).map(|(_, note)| note.clone()));
    }
    chosen.sort();
    chosen
}

pub(crate) fn load_vault(
    name: &str,
    root: &Path,
    capture: &Path,
    by_feature: bool,
) -> anyhow::Result<Vault> {
    let record = read_record(capture)?;
    let mut drift = mixed(&record);
    let last = record.runs.last().or(record.only.as_ref());
    let last = last.context("capture.json: no run")?;
    if tree_sha256(root)? != last.corpus_sha256 {
        drift.push("the files are not the ones that were captured".to_string());
    }
    let made = match fs::read(root.join(MADE_NOTES)) {
        Ok(made) => Some(made),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error).context(MADE_NOTES),
    };
    if made.as_ref().map(|made| hex(&Sha256::digest(made))) != last.made_notes_sha256 {
        drift.push(format!("{MADE_NOTES}: not what was captured"));
    }
    let made = made.map(|made| serde_json::from_slice(&made)).transpose();
    drift.extend(edited(capture, record.files.as_ref())?);
    let captured = record.documents.iter().map(|document| &document.path);
    let rejected = record.rejected.iter().map(|entry| &entry.path);
    let expected: BTreeSet<_> = captured.chain(rejected).cloned().collect();
    let files: BTreeSet<_> = visible(root)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| slashed(entry.path(), root))
        .collect();
    let notes = files.iter().cloned();
    let present: BTreeSet<_> = notes
        .filter(|path| path.to_lowercase().ends_with(".md"))
        .collect();
    drift.extend(
        present
            .difference(&expected)
            .map(|path| format!("{path}: not captured")),
    );
    drift.extend(
        expected
            .difference(&present)
            .map(|path| format!("{path}: captured, but gone")),
    );
    Ok(Vault {
        name: name.to_string(),
        by_feature,
        documents: record
            .documents
            .iter()
            .map(|document| load_document(document, root, capture))
            .collect(),
        files: files.into_iter().collect(),
        made: made.context(MADE_NOTES)?.unwrap_or_default(),
        rejected: record
            .rejected
            .into_iter()
            .map(|entry| (entry.path, entry.reason))
            .collect(),
        drift,
    })
}

impl Vault {
    /// What a document is a case of.
    pub fn feature<'a>(&self, document: &'a Document) -> Option<&'a str> {
        let (feature, _) = document.path.split_once('/')?;
        self.by_feature.then_some(feature)
    }

    /// The notes `<feature>/<feature>.md`, which are no cases. A case that got such a name by
    /// mistake would be missing without a word.
    pub fn helpers(&self) -> impl Iterator<Item = &str> {
        let documents = self.documents.iter();
        documents
            .filter(|document| !self.is_case(document) && self.feature(document) != Some(SHARED))
            .map(|document| document.path.as_str())
    }

    /// Whether it is compared. Notes for others to link to are not: those in `shared`, and
    /// `<feature>/<feature>.md`, which is for the cases in the same folder.
    pub fn is_case(&self, document: &Document) -> bool {
        self.feature(document).is_none_or(|feature| {
            let own = format!("{feature}/{feature}.md");
            feature != SHARED && document.path != own
        })
    }
}

fn load_document(document: &Captured, root: &Path, folder: &Path) -> Document {
    let stem = document.path.strip_suffix(".md").unwrap_or(&document.path);
    let read = |path: String| {
        fs::read_to_string(folder.join(&path)).map_err(|error| format!("{path}: {error}"))
    };
    let page = |(name, _): (&str, bool)| {
        let recorded = document.captures.get(name);
        let capture = recorded.ok_or_else(|| format!("{name} is not in capture.json"))?;
        Ok(Page {
            html: read(format!("{name}/{stem}.html"))?,
            vault_id: capture.vault_id.clone(),
            mermaid: capture.mermaid.clone(),
        })
    };
    Document {
        path: document.path.clone(),
        file: fs::read(root.join(&document.path))
            .map_err(|error| format!("{}: {error}", document.path)),
        pages: PAGES.map(page),
        metadata: read(format!("metadata/{stem}.json")),
    }
}

/// Everything below `root` that is not hidden, as the capture tool copies it.
fn visible(root: &Path) -> impl Iterator<Item = walkdir::Result<DirEntry>> {
    WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
}

pub(crate) fn slashed(path: &Path, root: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.to_string_lossy().into_owned()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

fn python_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for unit in text.encode_utf16() {
        match u8::try_from(unit) {
            Ok(b'"') => quoted.push_str("\\\""),
            Ok(b'\\') => quoted.push_str("\\\\"),
            Ok(b'\n') => quoted.push_str("\\n"),
            Ok(b'\r') => quoted.push_str("\\r"),
            Ok(b'\t') => quoted.push_str("\\t"),
            Ok(0x08) => quoted.push_str("\\b"),
            Ok(0x0c) => quoted.push_str("\\f"),
            Ok(byte @ b' '..=b'~') => quoted.push(byte.into()),
            _ => {
                let _ = write!(quoted, "\\u{unit:04x}");
            }
        }
    }
    quoted + "\""
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sample_is_the_one_that_the_tool_takes() {
        // The same in tools/obsidian-parity/test_partial.py.
        let notes = [
            "top.md",
            "a/1.md",
            "a/2.md",
            "a/3.md",
            "a/deep/4.md",
            "b/\u{e9}.md",
        ];
        let notes = notes.map(String::from);
        let expected = ["a/1.md", "a/3.md", "b/\u{e9}.md", "top.md"];
        assert_eq!(super::sample(&"0".repeat(64), notes.iter()), expected);
    }
}
