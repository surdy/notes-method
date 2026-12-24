//! Creating notes without ever replacing a file.
//!
//! Looking whether a name is free and then writing leaves a moment in which another request
//! can take it. Here the file system decides, in one step.

use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use notesmith_core::{NotesmithError, VaultPath};

use crate::engine::write_error;

/// Where [`create_note`] put a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedNote {
    pub path: VaultPath,
    /// The hash of the content, as from `VaultEngine::write`.
    pub hash: String,
}

/// Save `content` as a new note at `path`; [`NotesmithError::AlreadyExists`] if there is
/// anything at that name.
pub fn create_note_at(
    root: &Path,
    path: &VaultPath,
    content: &str,
) -> Result<CreatedNote, NotesmithError> {
    let destination = path.resolve_for_writing(root)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| write_error(error, path))?;
    }
    match create_file(&destination, content.as_bytes()) {
        Ok(()) => Ok(CreatedNote {
            path: path.clone(),
            hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
        }),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            Err(NotesmithError::AlreadyExists { path: path.clone() })
        }
        Err(error) => Err(write_error(error, path)),
    }
}

/// Save `content` as a new note at `path`, or at `name (1).md`, `name (2).md`, … if the name
/// is taken. An existing file stays as it is, also when several requests arrive at once.
pub fn create_note(
    root: &Path,
    path: &VaultPath,
    content: &str,
) -> Result<CreatedNote, NotesmithError> {
    let mut candidate = path.clone();
    let mut number = 0u64;
    loop {
        match create_note_at(root, &candidate, content) {
            Err(NotesmithError::AlreadyExists { .. }) => {
                number += 1;
                candidate = numbered(path, number);
            }
            result => return result,
        }
    }
}

/// `path` with a number behind the name, for a name that is taken.
pub fn numbered(path: &VaultPath, number: u64) -> VaultPath {
    let stem = path.as_str().strip_suffix(".md").unwrap_or(path.as_str());
    VaultPath::new(format!("{stem} ({number}).md"))
}

/// Create `destination` with `content`; `AlreadyExists` if there is anything at that name.
fn create_file(destination: &Path, content: &[u8]) -> io::Result<()> {
    // A link to a finished file appears at once, so nobody reads half a note.
    let temp = temp_path(destination);
    let linked = write_new(&temp, content).and_then(|()| fs::hard_link(&temp, destination));
    let _ = fs::remove_file(&temp);
    match linked {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => {
            // Some file systems have no hard links.
            write_new(destination, content)
        }
        result => result,
    }
}

/// Write a file that must not exist yet, and leave no part of it behind on failure.
pub(crate) fn write_new(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(content).inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

/// A hidden name next to `destination` that no other call uses.
pub(crate) fn temp_path(destination: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    destination.with_file_name(format!(
        ".new-note.notesmith-{}-{}-{}.tmp",
        std::process::id(),
        chrono::Utc::now().timestamp_micros(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Barrier, thread};

    use super::*;

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let root = tempfile::tempdir().unwrap();
        let path = VaultPath::new("In/A v1.2.md");
        let created: Vec<_> = ["one", "two", "three"]
            .map(|text| create_note(root.path(), &path, text).unwrap())
            .into();
        assert_eq!(
            created
                .iter()
                .map(|note| note.path.as_str())
                .collect::<Vec<_>>(),
            ["In/A v1.2.md", "In/A v1.2 (1).md", "In/A v1.2 (2).md"]
        );
        for (note, text) in created.iter().zip(["one", "two", "three"]) {
            let content = fs::read_to_string(root.path().join(note.path.as_str())).unwrap();
            assert_eq!(content, text);
            assert_eq!(
                note.hash,
                blake3::hash(text.as_bytes()).to_hex().to_string()
            );
        }
        assert_eq!(files(&root.path().join("In")).len(), 3, "no leftovers");
    }

    #[test]
    fn a_note_at_one_place_is_not_created_twice() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("folder.md")).unwrap();
        let create = |path: &str, text| create_note_at(root.path(), &VaultPath::new(path), text);
        assert_eq!(create("In/A.md", "one").unwrap().path.as_str(), "In/A.md");
        for path in ["In/A.md", "folder.md"] {
            let error = create(path, "two").unwrap_err();
            assert!(
                matches!(&error, NotesmithError::AlreadyExists { path: taken } if taken.as_str() == path),
                "{error}"
            );
        }
        assert_eq!(
            fs::read_to_string(root.path().join("In/A.md")).unwrap(),
            "one"
        );
        assert_eq!(files(root.path()), ["In", "folder.md"], "no leftovers");
    }

    #[test]
    fn refused_paths_leave_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), "x").unwrap();
        let absolute = dir.path().join("abs/n.md");
        let long = format!("{}.md", "n".repeat(300));
        for path in [
            "../n.md",
            "a/../../n.md",
            absolute.to_str().unwrap(),
            ".git/n.md",
            ".notesmith/scripts/n.md",
            "a/.obsidian/n.md",
            "a/hook.sh",
            "a/n.md/.",
            "file/n.md",
            &long,
        ] {
            let result = create_note(&root, &VaultPath::new(path), "x");
            assert!(
                matches!(result, Err(NotesmithError::InvalidPath { .. })),
                "{path}: {result:?}"
            );
        }
        assert_eq!(files(dir.path()), ["vault"]);
        assert_eq!(files(&root), ["file"]);
    }

    #[test]
    fn requests_at_the_same_instant_all_keep_their_text() {
        const REQUESTS: usize = 16;
        let root = tempfile::tempdir().unwrap();
        let path = VaultPath::new("A.md");
        let start = Barrier::new(REQUESTS);
        let texts: HashSet<String> = thread::scope(|scope| {
            let threads: Vec<_> = (0..REQUESTS)
                .map(|number| {
                    let (start, path, root) = (&start, &path, root.path());
                    scope.spawn(move || {
                        start.wait();
                        create_note(root, path, &format!("text {number}")).unwrap()
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|thread| {
                    let note = thread.join().unwrap();
                    fs::read_to_string(root.path().join(note.path.as_str())).unwrap()
                })
                .collect()
        });
        assert_eq!(texts.len(), REQUESTS);
        assert_eq!(files(root.path()).len(), REQUESTS, "no leftovers");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_nowhere_also_takes_a_name() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere.md");
        std::os::unix::fs::symlink(&elsewhere, root.path().join("A.md")).unwrap();
        let created = create_note(root.path(), &VaultPath::new("A.md"), "text").unwrap();
        assert_eq!(created.path.as_str(), "A (1).md");
        assert!(!elsewhere.exists());
    }

    /// What is used on a file system without hard links.
    #[test]
    fn writing_directly_does_not_replace_a_file_either() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("A.md");
        write_new(&path, b"one").unwrap();
        let error = write_new(&path, b"two").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"one");
    }
}
