//! Replacing files that need not be notes.

use std::{
    fs,
    io::{self, ErrorKind, Seek, Write},
    path::{Path, PathBuf},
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

/// Give the file at `path` new content, or create it with the folder around it. Nobody ever reads
/// half of it, and after an error, such as a full disk, the old content is still there.
///
/// This is for files that people keep where they like: if `path` is a link, it stays one, and the
/// file that it leads to is replaced. A file that can be written but not replaced is written over.
/// If that fails, it gets its old content back, but a stop in the middle leaves a part of it.
pub fn replace_file(path: &Path, content: &[u8]) -> io::Result<()> {
    replace_file_by(path, content, |temp, file| {
        // The new name can reach the disk before the content. After a power failure the file
        // would be empty. No test sees this.
        fs::OpenOptions::new()
            .write(true)
            .open(temp.path())?
            .sync_all()?;
        temp.replace(file)
    })
}

fn replace_file_by(
    path: &Path,
    content: &[u8],
    replace: impl FnOnce(TempFile, &Path) -> io::Result<()>,
) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        create_folders(folder)?;
    }
    let file = follow_links(path)?;
    let exists = match fs::OpenOptions::new().write(true).open(&file) {
        // Replacing a file needs no right to write to it, but this must not do more.
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        opened => opened.is_ok(),
    };
    match TempFile::write(&file, content).and_then(|temp| replace(temp, &file)) {
        // The file may be written, but not replaced: its folder is read-only, or the file is
        // mounted by itself, as in a container.
        Err(error)
            if exists
                && matches!(
                    error.kind(),
                    ErrorKind::PermissionDenied
                        | ErrorKind::ReadOnlyFilesystem
                        | ErrorKind::ResourceBusy
                ) =>
        {
            write_over(&file, content, |mut file, content| file.write_all(content))
        }
        result => result,
    }
}

/// Keep a copy of the file at `path` as `copy`, for the same users, unless there is a file already.
pub fn copy_file(path: &Path, copy: &Path) -> io::Result<()> {
    let temp = TempFile::write_like(path, copy, &fs::read(path)?)?;
    rename_unless_taken(temp.path(), copy)
}

fn write_over(
    path: &Path,
    content: &[u8],
    mut write: impl FnMut(&fs::File, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let old = fs::read(path)?;
    let mut file = fs::OpenOptions::new().write(true).open(path)?;
    // Not emptied first: others could take that space, and the old content would not fit again.
    let mut put = |content: &[u8]| {
        file.rewind()?;
        write(&file, content)?;
        file.set_len(content.len() as u64)?;
        file.sync_all()
    };
    put(content).map_err(|error| match put(&old) {
        Ok(()) => error,
        Err(second) => io::Error::new(
            error.kind(),
            format!(
                "{error}. The file is damaged, as its old content could not be put back: {second}"
            ),
        ),
    })
}

/// The file that `path` leads to, which need not exist.
fn follow_links(path: &Path) -> io::Result<PathBuf> {
    /// As many as Linux follows.
    const MAX_LINKS: usize = 40;

    let mut file = path.to_path_buf();
    for _ in 0..=MAX_LINKS {
        let Ok(target) = fs::read_link(&file) else {
            return Ok(file);
        };
        // The target of a relative link counts from the folder of the link.
        file = file.parent().unwrap_or(Path::new("")).join(target);
    }
    Err(io::Error::other("too many links"))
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

    #[test]
    fn a_replaced_file_is_whole_and_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a/b/config.toml");
        for content in ["old and long", "new"] {
            replace_file(&file, content.as_bytes()).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), content);
            assert_eq!(names(file.parent().unwrap()), ["config.toml"]);
        }
    }

    /// Whoever has the old file open reads all of it. Written in place, it would change.
    #[test]
    fn a_replaced_file_is_another_one() {
        use std::io::Read;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, "old").unwrap();
        let mut open = fs::File::open(&file).unwrap();
        replace_file(&file, b"new").unwrap();
        let mut read = String::new();
        open.read_to_string(&mut read).unwrap();
        assert_eq!(read, "old");
    }

    #[test]
    fn a_file_keeps_its_content_when_the_disk_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, "old").unwrap();
        let full = |_, _: &Path| Err(ErrorKind::StorageFull.into());
        let error = replace_file_by(&file, b"new", full).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull);
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(names(dir.path()), ["config.toml"]);
    }

    #[test]
    fn a_file_that_cannot_be_replaced_is_written_in_place() {
        for kind in [
            ErrorKind::PermissionDenied,
            ErrorKind::ReadOnlyFilesystem,
            ErrorKind::ResourceBusy,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("config.toml");
            let refuse = |_, _: &Path| Err(kind.into());
            replace_file_by(&file, b"new", refuse).unwrap_err();
            assert!(names(dir.path()).is_empty(), "there is none to write to");
            fs::write(&file, "old").unwrap();
            replace_file_by(&file, b"new", refuse).unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"new");
            assert_eq!(names(dir.path()), ["config.toml"]);
        }
    }

    #[test]
    fn a_file_that_cannot_be_written_over_gets_its_old_content_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for old in ["short", "an old content that is longer"] {
            fs::write(&path, old).unwrap();
            let mut writes = 0;
            let error = write_over(&path, b"the new content", |mut file, content| {
                writes += 1;
                if writes > 1 {
                    return file.write_all(content);
                }
                file.write_all(&content[..8])?;
                Err(ErrorKind::StorageFull.into())
            })
            .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::StorageFull);
            assert!(!error.to_string().contains("damaged"), "{error}");
            assert_eq!(fs::read_to_string(&path).unwrap(), old);

            let full = |_: &fs::File, _: &[u8]| Err(ErrorKind::StorageFull.into());
            let error = write_over(&path, b"new", full).unwrap_err();
            assert!(error.to_string().contains("damaged"), "{error}");

            write_over(&path, b"new", |mut file, content| file.write_all(content)).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        for mode in [0o600, 0o664] {
            fs::write(&file, "old").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            replace_file(&file, b"new").unwrap();
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                mode
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_one_when_its_file_is_replaced() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        fs::create_dir_all(path("dotfiles")).unwrap();
        fs::create_dir(path("app")).unwrap();
        // One link leads to the other, and at first the last one leads nowhere.
        symlink("../dotfiles/link.toml", path("app/config.toml")).unwrap();
        symlink("real.toml", path("dotfiles/link.toml")).unwrap();
        for content in ["first", "second"] {
            replace_file(&path("app/config.toml"), content.as_bytes()).unwrap();
            assert_eq!(
                fs::read_to_string(path("dotfiles/real.toml")).unwrap(),
                content
            );
            assert!(
                fs::symlink_metadata(path("app/config.toml"))
                    .unwrap()
                    .is_symlink()
            );
            assert_eq!(names(&path("app")), ["config.toml"]);
            assert_eq!(names(&path("dotfiles")), ["link.toml", "real.toml"]);
        }

        symlink("circle.toml", path("circle.toml")).unwrap();
        replace_file(&path("circle.toml"), b"new").unwrap_err();
        assert!(
            fs::symlink_metadata(path("circle.toml"))
                .unwrap()
                .is_symlink()
        );
    }
}
