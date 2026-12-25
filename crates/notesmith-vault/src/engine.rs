use crate::{
    parse_note,
    rename::{rename_over, rename_unlocked},
    rename_new,
    temp_file::{TempFile, lock_changes},
};
use notesmith_core::{
    Note, NotesmithError, VaultEngine, VaultName, VaultPath, WriteResult, is_markdown_file_name,
    is_reserved_folder, traits::Result,
};
use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};
use walkdir::{DirEntry, WalkDir};

pub struct NativeVaultEngine;

impl VaultEngine for NativeVaultEngine {
    fn scan(&self, root: &Path) -> Result<Vec<Note>> {
        let vault_name = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(VaultName::new)
            .unwrap_or_else(|| VaultName::new("vault"));

        let mut notes = WalkDir::new(root)
            .into_iter()
            .filter_entry(|entry| !should_skip_entry(entry))
            .filter_map(|entry| match entry {
                Ok(entry) => Some(entry),
                Err(err) => {
                    tracing::warn!("skipping unreadable entry: {err}");
                    None
                }
            })
            .filter(|entry| is_markdown_file(entry.path()))
            .filter_map(|entry| {
                // Per ADR 0009, a single unreadable/malformed note (e.g. a
                // non-UTF-8 file) must not abort the whole vault scan. Skip it
                // with a structured warning and keep indexing the rest.
                match load_note(root, &vault_name, entry.path()) {
                    Ok(note) => Some(note),
                    Err(err) => {
                        tracing::warn!(
                            note = %entry.path().display(),
                            stage = "read",
                            reason = %err,
                            "skipping note that failed to load during scan"
                        );
                        None
                    }
                }
            })
            .collect::<Vec<_>>();

        notes.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));
        Ok(notes)
    }

    fn read(&self, root: &Path, path: &VaultPath) -> Result<String> {
        read_note_file(&path.resolve_file(root)?, path)
    }

    fn write(
        &self,
        root: &Path,
        path: &VaultPath,
        expected_hash: Option<&str>,
        content: &str,
    ) -> Result<WriteResult> {
        let destination = path.resolve_for_writing(root)?;
        // Before anything is written, as a refused save must not create folders.
        if let Some(conflict) = conflict(&destination, path, expected_hash)? {
            return Ok(conflict);
        }
        refuse_read_only(&destination, path)?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|err| write_error(err, path))?;
        }
        let temp = TempFile::write(&destination, content.as_bytes())
            .map_err(|err| write_error(err, path))?;
        {
            // Of several saves with the same hash only one may succeed.
            let _lock = lock_changes(&destination);
            if let Some(conflict) = conflict(&destination, path, expected_hash)? {
                return Ok(conflict);
            }
            temp.replace(&destination)
                .map_err(|err| write_error(err, path))?;
        }

        Ok(WriteResult::Written {
            hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
        })
    }

    fn delete(&self, root: &Path, path: &VaultPath) -> Result<()> {
        let note = path.resolve_for_writing(root)?;
        let _lock = lock_changes(&note);
        fs::remove_file(note).map_err(|err| read_error(err, path))
    }

    fn move_path(&self, root: &Path, from: &VaultPath, to: &VaultPath) -> Result<()> {
        let from_abs = from.resolve_for_writing(root)?;
        let to_abs = to.resolve_for_writing(root)?;
        if from_abs.is_dir() {
            return Err(refused(from, "it is a folder, not a note"));
        }
        let metadata = fs::symlink_metadata(&from_abs).map_err(|err| read_error(err, from))?;
        // The target of a relative link counts from the folder of the link. In another folder
        // the link would lead elsewhere, possibly out of the vault.
        if metadata.is_symlink()
            && from_abs.parent() != to_abs.parent()
            && fs::read_link(&from_abs).is_ok_and(|target| target.is_relative())
        {
            return Err(refused(
                from,
                "it is a relative link, which cannot move to another folder",
            ));
        }
        if let Some(parent) = to_abs.parent() {
            fs::create_dir_all(parent).map_err(|err| write_error(err, to))?;
        }
        rename_new(&from_abs, &to_abs).map_err(|err| move_error(err, from, to))
    }

    fn move_changed(
        &self,
        root: &Path,
        from: &VaultPath,
        to: &VaultPath,
        expected_hash: &str,
        content: &str,
        replace: bool,
    ) -> Result<WriteResult> {
        let from_abs = from.resolve_for_writing(root)?;
        let to_abs = to.resolve_for_writing(root)?;
        if from_abs.is_dir() {
            return Err(refused(from, "it is a folder, not a note"));
        }
        // Before a folder is created for a move that is refused.
        if let Some(conflict) = conflict(&from_abs, from, Some(expected_hash))? {
            return Ok(conflict);
        }
        refuse_read_only(&from_abs, from)?;
        if replace {
            refuse_read_only(&to_abs, to)?;
        }
        if let Some(parent) = to_abs.parent() {
            fs::create_dir_all(parent).map_err(|err| write_error(err, to))?;
        }
        // All that is slow, or that a full disk stops, comes before anything changes.
        let temp = TempFile::write_like(&from_abs, &to_abs, content.as_bytes())
            .map_err(|err| write_error(err, to))?;
        {
            // Nobody may save the note between the look at it and the second rename. If this process ends there, the note has moved with
            // its old text, and the same change can be asked for again at its new place.
            let _lock = lock_changes(&from_abs);
            if let Some(conflict) = conflict(&from_abs, from, Some(expected_hash))? {
                return Ok(conflict);
            }
            let rename = if replace {
                rename_over
            } else {
                rename_unlocked
            };
            rename(&from_abs, &to_abs).map_err(|err| move_error(err, from, to))?;
            temp.replace(&to_abs).map_err(|err| {
                if let Err(error) = rename_unlocked(&to_abs, &from_abs) {
                    tracing::error!("{from} is now {to}, without its changes: {error}");
                }
                write_error(err, to)
            })?;
        }
        Ok(WriteResult::Written {
            hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
        })
    }
}

/// Fails if there is a note that nobody may write to. Replacing it would need no such right.
fn refuse_read_only(note: &Path, path: &VaultPath) -> Result<()> {
    match fs::metadata(note) {
        Ok(file) if file.is_file() && file.permissions().readonly() => {
            Err(NotesmithError::ReadOnly { path: path.clone() })
        }
        _ => Ok(()),
    }
}

/// Whether a save must be refused, as the note is not the one that the caller has read.
fn conflict(
    note: &Path,
    path: &VaultPath,
    expected_hash: Option<&str>,
) -> Result<Option<WriteResult>> {
    let Some(expected) = expected_hash else {
        return Ok(None);
    };
    let actual = match fs::read(note) {
        Ok(existing) => blake3::hash(&existing).to_hex().to_string(),
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(write_error(err, path)),
    };
    Ok((actual != expected).then(|| WriteResult::Conflict {
        expected: expected.to_string(),
        actual,
    }))
}

fn refused(path: &VaultPath, reason: &'static str) -> NotesmithError {
    NotesmithError::InvalidPath {
        path: path.to_string(),
        reason,
    }
}

/// An error of a file that should be there. A folder, or a path below a file, is no note.
fn read_error(err: io::Error, path: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory => {
            NotesmithError::NoteNotFound { path: path.clone() }
        }
        _ => name_error(err, path),
    }
}

/// An error of a note that should get another path.
fn move_error(err: io::Error, from: &VaultPath, to: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::AlreadyExists => NotesmithError::AlreadyExists { path: to.clone() },
        ErrorKind::NotFound => NotesmithError::NoteNotFound { path: from.clone() },
        ErrorKind::CrossesDevices => refused(
            to,
            "it is on another disk or file system, and notes cannot be moved between them",
        ),
        _ => write_error(err, to),
    }
}

/// An error of a file that should be created or replaced.
pub(crate) fn write_error(err: io::Error, path: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::NotADirectory | ErrorKind::AlreadyExists => {
            refused(path, "one of its folders is a file")
        }
        ErrorKind::IsADirectory => refused(path, "a folder has this name"),
        // The folder was there or was created just before.
        ErrorKind::NotFound => NotesmithError::FolderGone { path: path.clone() },
        _ => name_error(err, path),
    }
}

fn name_error(err: io::Error, path: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::InvalidFilename => refused(path, "a name in it is too long for this system"),
        _ => err.into(),
    }
}

fn load_note(root: &Path, vault_name: &VaultName, absolute_path: &Path) -> Result<Note> {
    let path = relative_vault_path(root, absolute_path)?;
    let content = read_note_file(absolute_path, &path)?;
    Ok(parse_note(vault_name, &path, &content))
}

fn read_note_file(path: &Path, vault_path: &VaultPath) -> Result<String> {
    fs::read_to_string(path).map_err(|err| read_error(err, vault_path))
}

fn relative_vault_path(root: &Path, absolute_path: &Path) -> Result<VaultPath> {
    absolute_path
        .strip_prefix(root)
        .map(|relative| VaultPath::new(relative.to_string_lossy().replace('\\', "/")))
        .map_err(|err| NotesmithError::Other(err.to_string()))
}

fn should_skip_entry(entry: &DirEntry) -> bool {
    entry.file_type().is_dir()
        && entry.depth() > 0
        && is_reserved_folder(&entry.file_name().to_string_lossy())
}

fn is_markdown_file(path: &Path) -> bool {
    is_markdown_file_name(path) && path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};
    use std::{fs, path::Path};
    use tempfile::TempDir;
    use walkdir::WalkDir;

    fn write_file(root: &TempDir, relative: &str, content: &str) {
        let path = root.path().join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn find_entry(root: &Path, name: &str) -> DirEntry {
        WalkDir::new(root)
            .into_iter()
            .filter_map(std::result::Result::ok)
            .find(|entry| entry.file_name().to_str() == Some(name))
            .unwrap()
    }

    #[test]
    fn scan_skips_unreadable_note_and_keeps_the_rest() {
        // Per ADR 0009, a single unreadable/malformed note must not abort the
        // whole vault scan (which historically propagated up and killed daemon
        // startup). A non-UTF-8 `.md` file makes `read_to_string` fail; scan
        // must skip+warn it and still return the well-formed notes.
        let root = TempDir::new().unwrap();
        write_file(&root, "good.md", "# Good\n");
        let bad = root.path().join("bad.md");
        fs::write(&bad, [0xff, 0xfe, 0x00, 0x9f, 0x92, 0xa9]).unwrap();

        let engine = NativeVaultEngine;
        let notes = engine.scan(root.path()).unwrap();
        let paths: Vec<_> = notes.iter().map(|note| note.path.as_str()).collect();

        assert_eq!(paths, vec!["good.md"]);
    }

    #[test]
    fn scan_finds_markdown_files() {
        let root = TempDir::new().unwrap();
        write_file(&root, "alpha.md", "# Alpha\n");
        write_file(&root, "nested/beta.MD", "# Beta\n");
        write_file(&root, "nested/ignore.txt", "ignore\n");

        let engine = NativeVaultEngine;
        let notes = engine.scan(root.path()).unwrap();
        let paths: Vec<_> = notes.iter().map(|note| note.path.as_str()).collect();

        assert_eq!(paths, vec!["alpha.md", "nested/beta.MD"]);
    }

    #[test]
    fn scan_skips_notesmith_and_obsidian_dirs() {
        let root = TempDir::new().unwrap();
        write_file(&root, "visible.md", "# Visible\n");
        write_file(&root, ".notesmith/internal.md", "# Internal\n");
        write_file(&root, ".obsidian/workspace.md", "# Workspace\n");
        write_file(&root, "sub/.git/refs/heads/branch.md", "0\n");

        let engine = NativeVaultEngine;
        let notes = engine.scan(root.path()).unwrap();
        let paths: Vec<_> = notes.iter().map(|note| note.path.as_str()).collect();

        assert_eq!(paths, vec!["visible.md"]);
    }

    #[test]
    fn read_returns_content() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("note.md");
        write_file(&root, path.as_str(), "# Hello\n");

        let engine = NativeVaultEngine;
        let content = engine.read(root.path(), &path).unwrap();

        assert_eq!(content, "# Hello\n");
    }

    #[test]
    fn read_returns_not_found_for_missing() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("missing.md");

        let engine = NativeVaultEngine;
        let err = engine.read(root.path(), &path).unwrap_err();

        assert!(matches!(err, NotesmithError::NoteNotFound { path: missing } if missing == path));
    }

    #[test]
    fn write_creates_file() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("created.md");
        let content = "# Created\n";

        let engine = NativeVaultEngine;
        let result = engine.write(root.path(), &path, None, content).unwrap();

        assert!(
            matches!(result, WriteResult::Written { hash } if hash == blake3::hash(content.as_bytes()).to_hex().to_string())
        );
        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            content
        );
    }

    #[test]
    fn write_creates_parent_dirs() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("sub/dir/note.md");

        let engine = NativeVaultEngine;
        engine.write(root.path(), &path, None, "nested\n").unwrap();

        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            "nested\n"
        );
    }

    #[test]
    fn write_conflict_detection_hash_mismatch() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("conflict.md");
        let existing = "old content\n";
        let expected = blake3::hash(b"different content\n").to_hex().to_string();
        let actual = blake3::hash(existing.as_bytes()).to_hex().to_string();
        write_file(&root, path.as_str(), existing);

        let engine = NativeVaultEngine;
        let result = engine
            .write(root.path(), &path, Some(&expected), "new content\n")
            .unwrap();

        assert_eq!(result, WriteResult::Conflict { expected, actual });
        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            existing
        );
    }

    #[test]
    fn write_conflict_detection_hash_match() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("conflict.md");
        let existing = "old content\n";
        let updated = "new content\n";
        let expected = blake3::hash(existing.as_bytes()).to_hex().to_string();
        write_file(&root, path.as_str(), existing);

        let engine = NativeVaultEngine;
        let result = engine
            .write(root.path(), &path, Some(&expected), updated)
            .unwrap();

        assert_eq!(
            result,
            WriteResult::Written {
                hash: blake3::hash(updated.as_bytes()).to_hex().to_string(),
            }
        );
        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            updated
        );
    }

    #[test]
    fn write_conflict_detection_file_not_found() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("missing.md");
        let expected = "expected-hash".to_string();

        let engine = NativeVaultEngine;
        let result = engine
            .write(root.path(), &path, Some(&expected), "content\n")
            .unwrap();

        assert_eq!(
            result,
            WriteResult::Conflict {
                expected,
                actual: String::new(),
            }
        );
        assert!(!root.path().join(path.as_str()).exists());
    }

    #[test]
    fn delete_removes_file() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("delete-me.md");
        write_file(&root, path.as_str(), "bye\n");

        let engine = NativeVaultEngine;
        engine.delete(root.path(), &path).unwrap();

        assert!(!root.path().join(path.as_str()).exists());
    }

    #[test]
    fn delete_returns_not_found() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("missing.md");

        let engine = NativeVaultEngine;
        let err = engine.delete(root.path(), &path).unwrap_err();

        assert!(matches!(err, NotesmithError::NoteNotFound { path: missing } if missing == path));
    }

    #[test]
    fn move_path_renames_file() {
        let root = TempDir::new().unwrap();
        let from = VaultPath::new("from.md");
        let to = VaultPath::new("to.md");
        write_file(&root, from.as_str(), "moved\n");

        let engine = NativeVaultEngine;
        engine.move_path(root.path(), &from, &to).unwrap();

        assert!(!root.path().join(from.as_str()).exists());
        assert_eq!(
            fs::read_to_string(root.path().join(to.as_str())).unwrap(),
            "moved\n"
        );
    }

    #[test]
    fn move_path_creates_parent_dirs() {
        let root = TempDir::new().unwrap();
        let from = VaultPath::new("from.md");
        let to = VaultPath::new("nested/dir/to.md");
        write_file(&root, from.as_str(), "moved\n");

        let engine = NativeVaultEngine;
        engine.move_path(root.path(), &from, &to).unwrap();

        assert!(!root.path().join(from.as_str()).exists());
        assert_eq!(
            fs::read_to_string(root.path().join(to.as_str())).unwrap(),
            "moved\n"
        );
    }

    #[test]
    fn every_function_refuses_paths_that_leave_the_vault() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("note.md"), "note\n").unwrap();
        fs::write(root.join(".git/n.md"), "git\n").unwrap();
        let outside = dir.path().join("outside.md");
        fs::write(&outside, "outside\n").unwrap();
        let note = VaultPath::new("note.md");
        let engine = NativeVaultEngine;

        let absolute = outside.to_str().unwrap();
        for path in ["../outside.md", "a/../../outside.md", absolute, ".git/n.md"] {
            let path = VaultPath::new(path);
            let results = [
                engine.read(&root, &path).map(drop),
                engine.write(&root, &path, None, "x").map(drop),
                engine.write(&root, &path, Some("hash"), "x").map(drop),
                engine.delete(&root, &path),
                engine.move_path(&root, &path, &VaultPath::new("moved.md")),
                engine.move_path(&root, &note, &path),
            ];
            for (index, result) in results.into_iter().enumerate() {
                assert!(
                    matches!(result, Err(NotesmithError::InvalidPath { .. })),
                    "{path} {index}"
                );
            }
        }
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside\n");
        assert_eq!(fs::read_to_string(root.join(".git/n.md")).unwrap(), "git\n");
        assert!(root.join("note.md").exists());
    }

    #[test]
    fn only_notes_are_written_or_moved() {
        let root = TempDir::new().unwrap();
        write_file(&root, "scripts/hook.sh", "true\n");
        write_file(&root, "Folder/n.md", "n\n");
        let engine = NativeVaultEngine;
        let refused = |result: Result<()>| {
            assert!(matches!(result, Err(NotesmithError::InvalidPath { .. })));
        };

        let script = VaultPath::new("scripts/hook.sh");
        let note = VaultPath::new("Folder/n.md");
        refused(engine.write(root.path(), &script, None, "x").map(drop));
        refused(engine.delete(root.path(), &script));
        refused(engine.read(root.path(), &"Folder/n.md/.".into()).map(drop));
        refused(engine.move_path(root.path(), &script, &"hook.md".into()));
        refused(engine.delete(root.path(), &"Folder/n.md/.".into()));
        refused(engine.move_path(root.path(), &note, &script));
        refused(engine.move_path(root.path(), &"Folder".into(), &"Other.md".into()));
        fs::create_dir(root.path().join("folder.md")).unwrap();
        refused(engine.move_path(root.path(), &"folder.md".into(), &"Other.md".into()));
        // A file in the place of a folder, and a folder in the place of a note.
        refused(
            engine
                .write(root.path(), &"Folder/n.md/x.md".into(), None, "x")
                .map(drop),
        );
        fs::create_dir(root.path().join("dir.md")).unwrap();
        refused(
            engine
                .write(root.path(), &"dir.md".into(), None, "x")
                .map(drop),
        );
        for path in ["dir.md", "Folder/n.md/x.md"] {
            let result = engine.read(root.path(), &path.into());
            assert!(matches!(result, Err(NotesmithError::NoteNotFound { .. })));
        }

        assert_eq!(engine.read(root.path(), &script).unwrap(), "true\n");
    }

    #[test]
    fn names_as_long_as_the_system_allows_can_be_written() {
        let root = TempDir::new().unwrap();
        let engine = NativeVaultEngine;
        let longest = VaultPath::new(format!("{}.md", "l".repeat(252)));
        engine.write(root.path(), &longest, None, "x").unwrap();
        assert_eq!(engine.read(root.path(), &longest).unwrap(), "x");

        let too_long = VaultPath::new(format!("{}.md", "l".repeat(253)));
        for result in [
            engine.write(root.path(), &too_long, None, "x").map(drop),
            engine.read(root.path(), &too_long).map(drop),
        ] {
            assert!(matches!(result, Err(NotesmithError::InvalidPath { .. })));
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_keep_their_target() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
        fs::write(dir.path().join("elsewhere/n.md"), "linked\n").unwrap();
        fs::write(root.join("note.md"), "note\n").unwrap();
        symlink(dir.path().join("elsewhere"), root.join("Linked")).unwrap();
        symlink(dir.path().join("elsewhere/n.md"), root.join("sub/abs.md")).unwrap();
        symlink("../note.md", root.join("sub/rel.md")).unwrap();
        let engine = NativeVaultEngine;
        let read = |path: &str| engine.read(&root, &path.into());

        assert_eq!(read("Linked/n.md").unwrap(), "linked\n");
        engine
            .write(&root, &"Linked/new.md".into(), None, "x")
            .unwrap();
        assert!(dir.path().join("elsewhere/new.md").exists());
        engine
            .move_path(&root, &"sub/abs.md".into(), &"abs.md".into())
            .unwrap();
        assert_eq!(read("abs.md").unwrap(), "linked\n");
        engine
            .move_path(&root, &"sub/rel.md".into(), &"sub/same.md".into())
            .unwrap();
        assert_eq!(read("sub/same.md").unwrap(), "note\n");

        // From here `../note.md` would lead out of the vault.
        let result = engine.move_path(&root, &"sub/same.md".into(), &"same.md".into());
        assert!(matches!(result, Err(NotesmithError::InvalidPath { .. })));
        assert_eq!(read("sub/same.md").unwrap(), "note\n");
    }

    #[test]
    fn should_skip_entry_skips_notesmith_and_obsidian_dirs() {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join(".notesmith")).unwrap();
        fs::create_dir_all(root.path().join(".obsidian")).unwrap();
        fs::create_dir_all(root.path().join("notes")).unwrap();

        let notesmith = find_entry(root.path(), ".notesmith");
        let obsidian = find_entry(root.path(), ".obsidian");
        let notes = find_entry(root.path(), "notes");

        assert!(should_skip_entry(&notesmith));
        assert!(should_skip_entry(&obsidian));
        assert!(!should_skip_entry(&notes));
    }

    #[test]
    fn is_markdown_file_checks_extension_case_insensitively() {
        let root = TempDir::new().unwrap();
        let lower = root.path().join("lower.md");
        let upper = root.path().join("upper.MD");
        let text = root.path().join("note.txt");
        let dir = root.path().join("folder.md");
        fs::write(&lower, "lower\n").unwrap();
        fs::write(&upper, "upper\n").unwrap();
        fs::write(&text, "text\n").unwrap();
        fs::create_dir_all(&dir).unwrap();

        assert!(is_markdown_file(&lower));
        assert!(is_markdown_file(&upper));
        assert!(!is_markdown_file(&text));
        assert!(!is_markdown_file(&dir));
    }
}
