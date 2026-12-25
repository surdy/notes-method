//! Moving files and folders without ever replacing one.
//!
//! `fs::rename` replaces the target without a word, and looking for it first leaves a moment
//! in which another request can create it. Here the file system decides, in one step.

use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

use crate::temp_file::{lock_changes, temp_path, write_new};

/// Move `from` to `to`; `AlreadyExists` if there is anything else at `to`. A move onto itself
/// changes nothing, and one that only changes the case of letters works everywhere.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let _lock = lock_changes(from);
    rename_unlocked(from, to)
}

/// Like [`rename_new`], but a file at `to` is replaced in one step. It stays if the move fails.
/// Hold [`lock_changes`].
pub(crate) fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    match rename_unlocked(from, to) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            if same_entry(from, to) || is_link_to(from, to) {
                // Of hard links to one file, a rename would leave both names. Of a link to the
                // file itself, it would leave a link to nowhere, and no file.
                fs::remove_file(from)
            } else {
                fs::rename(from, to)
            }
        }
        result => result,
    }
}

/// Whether `link` is a symbolic link that leads to `file`, which is none itself.
fn is_link_to(link: &Path, file: &Path) -> bool {
    fs::symlink_metadata(link).is_ok_and(|link| link.is_symlink())
        && fs::symlink_metadata(file).is_ok_and(|file| !file.is_symlink())
        && matches!(
            (fs::canonicalize(link), fs::canonicalize(file)),
            (Ok(link), Ok(file)) if link == file
        )
}

/// [`rename_new`] for callers that hold [`lock_changes`].
pub(crate) fn rename_unlocked(from: &Path, to: &Path) -> io::Result<()> {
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
fn rename_unless_taken(from: &Path, to: &Path) -> io::Result<()> {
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
fn rename_unless_taken(from: &Path, to: &Path) -> io::Result<()> {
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

    #[test]
    fn a_replacing_move_leaves_one_file_or_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        fs::write(path("from"), "from").unwrap();
        fs::write(path("to"), "to").unwrap();
        fs::create_dir(path("folder")).unwrap();
        rename_over(&path("from"), &path("folder")).unwrap_err();
        assert_eq!(names(dir.path()), ["folder", "from", "to"]);
        rename_over(&path("from"), &path("to")).unwrap();
        assert_eq!(names(dir.path()), ["folder", "to"]);
        assert_eq!(fs::read_to_string(path("to")).unwrap(), "from");

        rename_over(&path("gone"), &path("to")).unwrap_err();
        assert_eq!(fs::read_to_string(path("to")).unwrap(), "from");

        fs::hard_link(path("to"), path("link")).unwrap();
        rename_over(&path("link"), &path("to")).unwrap();
        assert_eq!(names(dir.path()), ["folder", "to"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_replaced_file_does_not_become_a_link_to_itself() {
        use std::os::unix::fs::symlink;

        for (link, target) in [("link", "file"), ("folder/link", "../file")] {
            let dir = tempfile::tempdir().unwrap();
            let path = |name: &str| dir.path().join(name);
            fs::create_dir(path("folder")).unwrap();
            fs::write(path("file"), "text").unwrap();
            symlink(target, path(link)).unwrap();
            rename_over(&path(link), &path("file")).unwrap();
            assert_eq!(fs::read_to_string(path("file")).unwrap(), "text");
            fs::symlink_metadata(path(link)).unwrap_err();

            // The other way round, the file takes the place of the link.
            symlink(target, path(link)).unwrap();
            rename_over(&path("file"), &path(link)).unwrap();
            assert_eq!(fs::read_to_string(path(link)).unwrap(), "text");
            fs::symlink_metadata(path("file")).unwrap_err();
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
