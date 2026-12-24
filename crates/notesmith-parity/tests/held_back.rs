//! Scoring the cases that are kept outside the repository, which must not say what they are.

mod common;

use common::PAGE;
use notesmith_parity::{corpus, held_back};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// Whatever is held back has this in its name, its text and its capture.
const SECRET: &str = "sesame";

struct Set(TempDir);

impl Set {
    fn new() -> Self {
        let set = Self(TempDir::new().unwrap());
        fs::create_dir_all(set.folder()).unwrap();
        let mut files = Vec::new();
        let paths = [format!("{SECRET}/a-{SECRET}.md"), "shared/target.md".into()];
        for path in &paths {
            set.write(&format!("vaults/{SECRET}/{path}"), &format!("#{SECRET}"));
            let stem = path.strip_suffix(".md").unwrap();
            files.push((format!("html/strict-off/{stem}.html"), PAGE.to_string()));
            files.push((format!("html/strict-on/{stem}.html"), PAGE.to_string()));
            let metadata = format!(r##"{{"cache": {{"tags": [{{"tag": "#{SECRET}"}}]}}}}"##);
            files.push((format!("metadata/{stem}.json"), metadata));
        }
        for (path, text) in &files {
            set.write(&format!("captures/{SECRET}/{path}"), text);
        }
        let capture = set.folder().join("captures").join(SECRET);
        let hashes: Vec<_> = corpus::file_hashes(&capture)
            .unwrap()
            .iter()
            .map(|(path, hash)| format!(r#""{path}": "{hash}""#))
            .collect();
        let documents = paths.map(|path| {
            format!(r#"{{"path": "{path}", "captures": {{"html/strict-off": {{}}, "html/strict-on": {{}}}}}}"#)
        });
        let notes = corpus::tree_sha256(&set.folder().join("vaults").join(SECRET)).unwrap();
        set.write(
            &format!("captures/{SECRET}/capture.json"),
            &format!(
                r#"{{"corpus_sha256": "{notes}", "files": {{{}}}, "documents": [{}]}}"#,
                hashes.join(","),
                documents.join(",")
            ),
        );
        set.write("key", "random");
        set.seal();
        set
    }

    fn repository(&self) -> PathBuf {
        self.0.path().join("repository")
    }

    fn folder(&self) -> PathBuf {
        self.0.path().join("held-back")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.folder().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn seal(&self) {
        let seal = self.repository().join(held_back::SEAL);
        fs::create_dir_all(seal.parent().unwrap()).unwrap();
        fs::write(seal, corpus::tree_sha256(&self.folder()).unwrap() + "\n").unwrap();
    }

    /// Whether it worked, and all that it printed.
    fn score(&self, folder: &Path) -> (bool, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_notesmith-parity"))
            .args(["held-back", "--root"])
            .arg(self.repository())
            .env(held_back::VARIABLE, folder)
            .env("RUST_BACKTRACE", "1")
            .output()
            .unwrap();
        let text =
            String::from_utf8(output.stdout).unwrap() + &String::from_utf8(output.stderr).unwrap();
        assert!(!text.contains(SECRET), "{text}");
        (output.status.success(), text)
    }
}

#[test]
fn prints_only_numbers_and_leaves_out_what_is_shared() {
    let set = Set::new();
    let (ok, text) = set.score(&set.folder());
    assert!(ok, "{text}");
    assert_eq!(
        text,
        "current\n\
         html/strict-off                0/1\n\
         html/strict-on                 0/1\n\
         metadata, single fields        1/1\n\
         metadata, whole notes          1/1\n\
         extra                          0\n\
         notes without a capture        0\n"
    );
}

#[test]
fn a_missing_folder_is_not_a_score() {
    let set = Set::new();
    let (ok, text) = set.score(&set.folder().join("elsewhere"));
    assert!(!ok);
    assert!(
        text.contains("not at") && text.contains(held_back::VARIABLE),
        "{text}"
    );
}

#[test]
fn the_version_that_the_seal_is_of_is_found_beside_the_folder() {
    for end in ["new", "previous"] {
        let set = Set::new();
        let beside = set.0.path().join(format!("held-back.{end}"));
        fs::rename(set.folder(), beside).unwrap();
        assert!(set.score(&set.folder()).0, "the folder is gone, {end}");
        set.write("key", "other");
        assert!(set.score(&set.folder()).0, "the folder is another, {end}");
    }
}

#[test]
fn hidden_files_are_no_vaults() {
    let set = Set::new();
    set.write("vaults/.DS_Store", "x");
    set.write(".seal", "x");
    let (ok, text) = set.score(&set.folder());
    assert!(ok, "{text}");
}

#[test]
fn the_hash_is_that_of_corpus_py() {
    // test_corpus.py has the same files and the same hash.
    let folder = TempDir::new().unwrap();
    fs::create_dir_all(folder.path().join("a/.hidden")).unwrap();
    for path in ["b", "a/\u{fc} \u{1f600}.md", ".DS_Store", "a/.hidden/x"] {
        fs::write(folder.path().join(path), "x").unwrap();
    }
    let executable = fs::Permissions::from_mode(0o755);
    fs::set_permissions(folder.path().join("b"), executable).unwrap();
    assert_eq!(
        corpus::tree_sha256(folder.path()).unwrap(),
        "ea4fc7978f7bb1af94539cdcc2f46ce84034738bc613172de440f5c97d549338"
    );
}

#[test]
fn a_changed_set_is_refused_and_so_is_one_that_obsidian_has_not_seen() {
    let note = format!("vaults/{SECRET}/{SECRET}/a-{SECRET}.md");
    let added = format!("vaults/{SECRET}/{SECRET}/new.md");
    let capture = format!("captures/{SECRET}/html/strict-on/{SECRET}/a-{SECRET}.html");
    for path in [&note, &added, &capture] {
        let set = Set::new();
        set.write(path, "easier");
        let (ok, text) = set.score(&set.folder());
        assert!(!ok && text.contains("not those of this checkout"), "{text}");
        set.seal();
        let (ok, text) = set.score(&set.folder());
        assert!(!ok && text.contains("has not seen"), "{text}");
    }
    let set = Set::new();
    set.write(&format!("captures/{SECRET}/capture.json"), SECRET);
    set.seal();
    let (ok, text) = set.score(&set.folder());
    assert!(!ok && text.contains("cannot be read"), "{text}");
}

#[test]
fn is_in_the_data_folder_unless_told_otherwise() {
    let folder = |set: &'static [(&str, &str)]| {
        held_back::folder(|name| {
            let found = set.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| OsString::from(value))
        })
    };
    let name = "notesmith-parity-held-back";
    assert_eq!(
        folder(&[("HOME", "/h")]).unwrap(),
        Path::new("/h/.local/share").join(name)
    );
    let data = folder(&[("HOME", "/h"), ("XDG_DATA_HOME", "/d")]);
    assert_eq!(data.unwrap(), Path::new("/d").join(name));
    let own = folder(&[("XDG_DATA_HOME", "/d"), (held_back::VARIABLE, "/own")]);
    assert_eq!(own.unwrap(), Path::new("/own"));
    assert!(folder(&[("HOME", "")]).is_err());
}
