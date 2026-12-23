#![allow(dead_code)] // Not every test file needs all of it.

use notesmith_parity::corpus::{self, Vault};
use std::fs;
use tempfile::TempDir;

pub const PAGE: &str = r#"<p dir="auto">a</p>"#;
const METADATA: &str =
    r#"{"cache": {"tags": [{"tag": "\#x"}], "v": 2}, "resolvedLinks": {}, "unresolvedLinks": {}}"#;

/// A repository with one vault, `notes`, and a capture of each of its documents.
pub struct Repository(pub TempDir);

impl Repository {
    pub fn new(documents: &[&str]) -> Self {
        Self::with(documents, |_| b"#x".to_vec())
    }

    /// `note` gives the contents of each document.
    pub fn with(documents: &[&str], note: impl Fn(&str) -> Vec<u8>) -> Self {
        let repository = Self(TempDir::new().unwrap());
        repository.write("test-fixtures/obsidian-parity/vaults.txt", "vaults/notes\n");
        for document in documents {
            repository.write(&format!("vaults/notes/{document}.md"), note(document));
            for page in ["html/strict-off", "html/strict-on"] {
                repository.capture(&format!("{page}/{document}.html"), PAGE);
            }
            repository.capture(
                &format!("metadata/{document}.json"),
                &METADATA.replace("\\#", "#"),
            );
        }
        let documents: Vec<_> = documents
            .iter()
            .map(|document| {
                format!(
                    r#"{{"path": "{document}.md", "new": 1, "captures":
                        {{"html/strict-off": {{"empty": false}}, "html/strict-on": {{"new": 1}}, "metadata": {{}}}}}}"#
                )
            })
            .collect();
        let hash = corpus::tree_sha256(&repository.0.path().join("vaults/notes")).unwrap();
        repository.capture(
            "capture.json",
            &format!(
                r#"{{"new": {{}}, "corpus_sha256": "{hash}", "documents": [{}]}}"#,
                documents.join(",")
            ),
        );
        repository
    }

    pub fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.0.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn capture(&self, path: &str, text: &str) {
        self.write(
            &format!("test-fixtures/obsidian-parity/captures/notes/{path}"),
            text,
        );
    }

    pub fn load(&self) -> Vec<Vault> {
        corpus::load(self.0.path()).unwrap()
    }
}
