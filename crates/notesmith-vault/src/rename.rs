//! Moving files and folders without ever replacing one.
//!
//! `fs::rename` replaces the target without a word, and looking for it first leaves a moment
//! in which another request can create it. Here the file system decides, in one step.

use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

use crate::temp_file::{TempFile, lock_changes, temp_path, write_new};

/// Move `from` to `to`; `AlreadyExists` if there is anything else at `to`. A move onto itself
/// changes nothing, and one that only changes the case of letters works everywhere.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let _lock = lock_changes(from);
    rename_unlocked(from, to)
}

pub(crate) enum ChangeFailed {
    /// Nothing is lost, and nothing new is there.
    NotSaved(io::Error),
    /// The new file is there, and so is the old one.
    NotRemoved(io::Error),
}

/// Put `changed` at `to` in place of the file at `from`. Hold [`lock_changes`].
///
/// The old file is removed last, after the call of `between`. So whatever fails, and if this
/// process ends, at least one of the two is there. Without `replace` it fails with
/// `AlreadyExists` if there is anything else at `to`.
///
/// Other programs do not know the lock. A text that one of them saves at `from` before the last
/// look at it stays. One that is saved after that look is still lost.
pub(crate) fn change_and_move(
    changed: TempFile,
    from: &Path,
    old_hash: &str,
    to: &Path,
    replace: bool,
    between: impl FnOnce(),
) -> Result<(), ChangeFailed> {
    if is_same_name(from, to) {
        // There is only one file, so there is none to remove.
        rename_unlocked(from, to).map_err(ChangeFailed::NotSaved)?;
        between();
        return changed.replace(to).map_err(ChangeFailed::NotSaved);
    }
    let saved = if replace {
        changed.replace(to)
    } else {
        rename_unless_taken(changed.path(), to)
    };
    saved.map_err(ChangeFailed::NotSaved)?;
    between();
    if same_entry(from, to) {
        // Two spellings of one name, which was not to be seen before because of another link.
        return rename_unlocked(from, to).map_err(ChangeFailed::NotRemoved);
    }
    // Read through a link to the new file, the text is the new one.
    if !leads_to(from, to) {
        match fs::read(from) {
            Ok(text) if blake3::hash(&text).to_hex().as_str() != old_hash => {
                let reason = "it was saved again in the meantime";
                return Err(ChangeFailed::NotRemoved(io::Error::other(reason)));
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(ChangeFailed::NotRemoved(error)),
        }
    }
    match fs::remove_file(from) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(ChangeFailed::NotRemoved(error)),
        _ => Ok(()),
    }
}

fn leads_to(link: &Path, file: &Path) -> bool {
    matches!(
        (fs::canonicalize(link), fs::canonicalize(file)),
        (Ok(link), Ok(file)) if link == file
    )
}

/// Whether both are spellings of one name, such as `a.md` and `A.md` where the case of letters
/// does not matter, or lead to it through a linked folder. Hard links to one file are not.
fn is_same_name(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    let has_one_name = {
        use std::os::unix::fs::MetadataExt;

        fs::symlink_metadata(left).is_ok_and(|file| file.nlink() == 1)
    };
    #[cfg(not(unix))]
    let has_one_name = true;
    left == right || (has_one_name && same_entry(left, right))
}

/// [`rename_new`] for callers that hold [`lock_changes`].
fn rename_unlocked(from: &Path, to: &Path) -> io::Result<()> {
    if from == to {
        return fs::symlink_metadata(from).map(drop);
    }
    match rename_unless_taken(from, to) {
        // Where the case of letters does not matter, `a.md` is in the way of `A.md`.
        Err(error) if error.kind() == ErrorKind::AlreadyExists && same_entry(from, to) => {
            let temp = temp_path(from);
            rename_unless_taken(from, &temp)?;
            // If that was another hard link to the same file, it still is in the way.
            rename_unless_taken(&temp, to).inspect_err(|_| {
                if let Err(error) = rename_unless_taken(&temp, from) {
                    tracing::error!(
                        "{} is now {}, because it could not be moved back: {error}",
                        from.display(),
                        temp.display()
                    );
                }
            })
        }
        result => result,
    }
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
pub(crate) fn rename_unless_taken(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(io::Error::from) {
        // Not every file system and kernel can do this.
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::InvalidInput | ErrorKind::Unsupported
            ) =>
        {
            move_in_two_steps(from, to)
        }
        result => result,
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
pub(crate) fn rename_unless_taken(from: &Path, to: &Path) -> io::Result<()> {
    move_in_two_steps(from, to)
}

/// Take the name, then give up the old one.
fn move_in_two_steps(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        // A rename replaces no file and no folder with something in it.
        return match fs::symlink_metadata(to) {
            Ok(_) => Err(ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == ErrorKind::NotFound => fs::rename(from, to),
            Err(error) => Err(error),
        };
    }
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from).inspect_err(|_| {
            let _ = fs::remove_file(to);
        }),
        Err(error) if matches!(error.kind(), ErrorKind::AlreadyExists | ErrorKind::NotFound) => {
            Err(error)
        }
        // No hard links here: hold the name with an empty file of our own, and replace that.
        Err(_) => {
            write_new(to, b"")?;
            fs::rename(from, to).inspect_err(|_| {
                let _ = fs::remove_file(to);
            })
        }
    }
}

/// Whether both are names of one file or folder, which is so where the case of letters does not
/// matter. A symbolic link is not the same as its target.
#[cfg(unix)]
pub fn same_entry(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let id = |path| fs::symlink_metadata(path).map(|file| (file.dev(), file.ino()));
    matches!((id(left), id(right)), (Ok(left), Ok(right)) if left == right)
}

/// Whether both are names of one file or folder.
#[cfg(not(unix))]
pub fn same_entry(left: &Path, right: &Path) -> bool {
    matches!(
        (fs::canonicalize(left), fs::canonicalize(right)),
        (Ok(left), Ok(right)) if left == right
    )
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, sync::Barrier, thread};

    use super::*;

    type Rename = fn(&Path, &Path) -> io::Result<()>;
    const WAYS: [Rename; 2] = [rename_new, move_in_two_steps];

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn change(dir: &Path, from: &str, to: &str, replace: bool) -> Result<(), io::Error> {
        let (from, to) = (dir.join(from), dir.join(to));
        let changed = TempFile::write(&to, b"new").unwrap();
        let hash = blake3::hash(&fs::read(&from).unwrap()).to_hex();
        change_and_move(changed, &from, &hash, &to, replace, || {}).map_err(|failed| match failed {
            ChangeFailed::NotSaved(error) => error,
            ChangeFailed::NotRemoved(error) => panic!("both are there: {error}"),
        })
    }

    #[test]
    fn a_changed_file_takes_the_place_of_both_or_nothing_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        let text = |name: &str| fs::read_to_string(path(name)).unwrap();
        for name in ["from", "to"] {
            fs::write(path(name), name).unwrap();
        }
        fs::create_dir(path("folder")).unwrap();
        for replace in [false, true] {
            change(dir.path(), "from", "folder", replace).unwrap_err();
        }
        let error = change(dir.path(), "from", "to", false).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(names(dir.path()), ["folder", "from", "to"]);
        assert_eq!((text("from").as_str(), text("to").as_str()), ("from", "to"));

        change(dir.path(), "from", "to", true).unwrap();
        change(dir.path(), "to", "free", false).unwrap();
        assert_eq!(names(dir.path()), ["folder", "free"]);
        assert_eq!(text("free"), "new");
    }

    #[test]
    fn a_change_at_the_same_name_does_not_remove_the_file() {
        for replace in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("n.md"), "old").unwrap();
            change(dir.path(), "n.md", "n.md", replace).unwrap();
            assert_eq!(fs::read_to_string(dir.path().join("n.md")).unwrap(), "new");
            assert_eq!(names(dir.path()), ["n.md"]);
        }
    }

    /// One file has two paths here. That is so for `a.md` and `A.md` on some file systems too.
    #[cfg(unix)]
    #[test]
    fn a_change_through_a_linked_folder_does_not_remove_the_file() {
        for links in [1, 2] {
            for replace in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                fs::create_dir(dir.path().join("real")).unwrap();
                std::os::unix::fs::symlink("real", dir.path().join("linked")).unwrap();
                fs::write(dir.path().join("real/n.md"), "old").unwrap();
                if links == 2 {
                    fs::hard_link(dir.path().join("real/n.md"), dir.path().join("other")).unwrap();
                }
                let result = change(dir.path(), "linked/n.md", "real/n.md", replace);
                // With another link it cannot be told from two names, which may be in the way.
                let is_refused = links == 2 && !replace;
                assert_eq!(result.is_err(), is_refused);
                let text = fs::read_to_string(dir.path().join("real/n.md")).unwrap();
                assert_eq!(text, if is_refused { "old" } else { "new" });
                assert_eq!(names(&dir.path().join("real")), ["n.md"]);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_between_the_two_files_lose_no_text() {
        use std::os::unix::fs::symlink;

        for hard in [false, true] {
            for (from, to) in [("link", "file"), ("file", "link")] {
                let dir = tempfile::tempdir().unwrap();
                let path = |name: &str| dir.path().join(name);
                fs::write(path("file"), "old").unwrap();
                if hard {
                    fs::hard_link(path("file"), path("link")).unwrap();
                } else {
                    symlink("file", path("link")).unwrap();
                }
                change(dir.path(), from, to, false).unwrap_err();
                assert_eq!(names(dir.path()), ["file", "link"]);
                change(dir.path(), from, to, true).unwrap();
                assert_eq!(names(dir.path()), [to]);
                assert!(!fs::symlink_metadata(path(to)).unwrap().is_symlink());
                assert_eq!(fs::read_to_string(path(to)).unwrap(), "new");
            }
        }
    }

    #[test]
    fn a_move_never_replaces_anything() {
        for rename in WAYS {
            let dir = tempfile::tempdir().unwrap();
            let path = |name: &str| dir.path().join(name);
            for name in ["file", "other"] {
                fs::write(path(name), name).unwrap();
            }
            for name in ["full", "empty", "folder"] {
                fs::create_dir(path(name)).unwrap();
            }
            fs::write(path("full/note"), "note").unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink("nowhere", path("link")).unwrap();
            let before = names(dir.path());

            for from in ["file", "folder"] {
                for to in &before {
                    if from != to {
                        let error = rename(&path(from), &path(to)).unwrap_err();
                        assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{from} to {to}");
                    }
                }
            }
            assert_eq!(names(dir.path()), before);
            assert_eq!(fs::read_to_string(path("other")).unwrap(), "other");
        }
    }

    #[test]
    fn a_free_name_is_taken() {
        for rename in WAYS {
            let dir = tempfile::tempdir().unwrap();
            let path = |name: &str| dir.path().join(name);
            fs::write(path("a"), "a").unwrap();
            fs::create_dir(path("folder")).unwrap();
            rename(&path("a"), &path("folder/b")).unwrap();
            rename(&path("folder"), &path("moved")).unwrap();
            assert_eq!(names(dir.path()), ["moved"]);
            assert_eq!(fs::read_to_string(path("moved/b")).unwrap(), "a");

            let error = rename(&path("gone"), &path("c")).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::NotFound);
        }
    }

    #[test]
    fn a_move_onto_itself_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, "a").unwrap();
        rename_new(&path, &path).unwrap();
        rename_new(&path, &dir.path().join(".").join("a")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "a");
        assert!(rename_new(&dir.path().join("b"), &dir.path().join("b")).is_err());
    }

    /// Two names of one file look as `a` and `A` do where the case does not matter.
    #[test]
    fn two_names_of_one_file_both_stay() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        fs::write(path("a"), "a").unwrap();
        fs::hard_link(path("a"), path("b")).unwrap();
        let error = rename_new(&path("a"), &path("b")).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(names(dir.path()), ["a", "b"]);
    }

    /// The same entry under another path, as with another case of the letters.
    #[cfg(unix)]
    #[test]
    fn another_path_to_the_same_entry_is_not_in_the_way() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        fs::create_dir(path("folder")).unwrap();
        fs::write(path("folder/a"), "a").unwrap();
        std::os::unix::fs::symlink("folder", path("link")).unwrap();
        rename_new(&path("folder/a"), &path("link/a")).unwrap();
        assert_eq!(names(&path("folder")), ["a"]);
    }

    #[test]
    fn one_of_many_moves_at_the_same_instant_gets_the_name() {
        const MOVES: usize = 16;
        for rename in WAYS {
            let dir = tempfile::tempdir().unwrap();
            let files: Vec<PathBuf> = (0..MOVES)
                .map(|number| {
                    let path = dir.path().join(format!("from {number}"));
                    fs::write(&path, number.to_string()).unwrap();
                    path
                })
                .collect();
            let (start, to) = (Barrier::new(MOVES), dir.path().join("to"));
            let moved = thread::scope(|scope| {
                let threads: Vec<_> = files
                    .iter()
                    .map(|from| {
                        let (start, to) = (&start, &to);
                        scope.spawn(move || {
                            start.wait();
                            rename(from, to).is_ok()
                        })
                    })
                    .collect();
                threads
                    .into_iter()
                    .map(|thread| thread.join().unwrap())
                    .filter(|moved| *moved)
                    .count()
            });
            assert_eq!(moved, 1);
            assert_eq!(names(dir.path()).len(), MOVES, "nothing lost");
        }
    }
}
