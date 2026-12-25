//! Replacing a file of the vault that need not be a note, if it is still the expected one.

use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

use crate::{
    new_folder::create_folders,
    rename::rename_unless_taken,
    temp_file::{TempFile, lock_changes},
};

/// Give the file at `path` new content, or create it with the folders around it, if `may_change`
/// agrees to what is there now: the content, or `None` if there is no file. Returns whether the
/// file was changed.
///
/// The last look and the change are one step for everybody who uses this crate, also in another
/// process. Other programs can still save in between.
///
/// A link at `path` is replaced and not followed.
pub fn change_file(
    path: &Path,
    content: &[u8],
    may_change: impl Fn(Option<&[u8]>) -> bool,
) -> io::Result<bool> {
    change_file_with(path, content, may_change, || {})
}

/// [`change_file`], which calls `between` when the new content is written, but not in its place.
fn change_file_with(
    path: &Path,
    content: &[u8],
    may_change: impl Fn(Option<&[u8]>) -> bool,
    between: impl FnOnce(),
) -> io::Result<bool> {
    // Before anything is written, as a refused change must not create folders.
    let existing = read(path)?;
    if !may_change(existing.as_deref()) {
        return Ok(false);
    }
    if existing.is_some() {
        // Replacing a file needs no right to write to it, but this must not do more.
        fs::OpenOptions::new().write(true).open(path)?;
    } else if let Some(folder) = path.parent() {
        create_folders(folder)?;
    }
    let temp = TempFile::write(path, content)?;
    between();
    let _lock = lock_changes(path);
    let existing = read(path)?;
    if !may_change(existing.as_deref()) {
        return Ok(false);
    }
    if existing.is_some() {
        return temp.replace(path).map(|()| true);
    }
    match rename_unless_taken(temp.path(), path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        result => result.map(|()| true),
    }
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: Option<&[u8]> = Some(b"old");

    fn names(folder: &Path) -> Vec<String> {
        let names = fs::read_dir(folder).unwrap();
        let mut names: Vec<_> = names
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_is_changed_only_if_it_is_the_expected_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("n.md");
        fs::write(&file, "old").unwrap();
        assert!(!change_file(&file, b"new", |now| now.is_none()).unwrap());
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert!(change_file(&file, b"new", |now| now == OLD).unwrap());
        assert_eq!(fs::read(&file).unwrap(), b"new");

        let new = dir.path().join("a/b/n.md");
        assert!(!change_file(&new, b"new", |now| now.is_some()).unwrap());
        assert_eq!(names(dir.path()), ["n.md"], "no folder for a refused one");
        assert!(change_file(&new, b"new", |now| now.is_none()).unwrap());
        assert_eq!(fs::read(&new).unwrap(), b"new");
        assert_eq!(names(new.parent().unwrap()), ["n.md"]);
    }

    #[test]
    fn what_happens_while_the_new_content_is_written_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("n.md");
        for before in [Some("old"), None] {
            for meanwhile in [Some("theirs"), None] {
                if before.is_none() && meanwhile.is_none() {
                    continue;
                }
                let set = |content: Option<&str>| match content {
                    Some(content) => fs::write(&file, content).unwrap(),
                    None => {
                        let _ = fs::remove_file(&file);
                    }
                };
                set(before);
                let is_expected = |now: Option<&[u8]>| now == before.map(str::as_bytes);
                let changed = change_file_with(&file, b"new", is_expected, || set(meanwhile));
                assert!(!changed.unwrap());
                assert_eq!(fs::read_to_string(&file).ok().as_deref(), meanwhile);
                assert!(names(dir.path()).len() < 2, "nothing left behind");
            }
        }
    }

    /// A link that leads nowhere looks like no file at all.
    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_nowhere_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link.md");
        std::os::unix::fs::symlink("gone.md", &link).unwrap();
        assert!(!change_file(&link, b"new", |now| now.is_none()).unwrap());
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(names(dir.path()), ["link.md"]);
    }
}
