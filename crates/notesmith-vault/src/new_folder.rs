//! Creating the folders of a note while others rename them.

use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

/// How often to look again when the folders change at the same moment.
const MAX_TRIES: usize = 5;

/// Create `folder` and those around it, unless they are there.
///
/// `AlreadyExists` means that one of them is a file, and `NotFound` that somebody else moves or
/// deletes them all the time.
pub(crate) fn create_folders(folder: &Path) -> io::Result<()> {
    create_folders_by(folder, |folder| fs::create_dir_all(folder))
}

fn create_folders_by(
    folder: &Path,
    mut create: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    for _ in 0..MAX_TRIES {
        match create(folder) {
            // `create_dir_all` finds a folder, and then looks whether it is one. If somebody
            // renamed it in between, that looks like a file.
            Err(error)
                if error.kind() == ErrorKind::AlreadyExists
                    && !folder.ancestors().any(is_no_folder) => {}
            result => return result,
        }
    }
    Err(ErrorKind::NotFound.into())
}

/// Whether there is something at this path that is no folder, such as a file or a link to one.
fn is_no_folder(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|found| !found.is_dir() && !(found.is_symlink() && path.is_dir()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread};

    /// What `create_dir_all` answers when the folder is renamed while it looks.
    fn renamed_meanwhile() -> io::Result<()> {
        Err(ErrorKind::AlreadyExists.into())
    }

    #[test]
    fn a_folder_that_was_renamed_meanwhile_is_created_again() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("a/b");
        let mut tries = 0;
        create_folders_by(&folder, |folder| {
            tries += 1;
            if tries < 3 {
                return renamed_meanwhile();
            }
            fs::create_dir_all(folder)
        })
        .unwrap();
        assert!(folder.is_dir());
    }

    #[test]
    fn a_folder_that_is_always_renamed_is_gone_and_no_file() {
        let root = tempfile::tempdir().unwrap();
        for folder in ["none", ""] {
            let folder = root.path().join(folder);
            let error = create_folders_by(&folder, |_| renamed_meanwhile()).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::NotFound);
        }
    }

    #[test]
    fn a_file_in_the_way_is_named_as_one() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("file"), "x").unwrap();
        let error = create_folders(&root.path().join("file")).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        let error = create_folders(&root.path().join("file/a/b")).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotADirectory);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_counts_as_what_it_leads_to() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("folder")).unwrap();
        symlink("folder", root.path().join("link")).unwrap();
        symlink("nowhere", root.path().join("broken")).unwrap();
        create_folders(&root.path().join("link/new")).unwrap();
        assert!(root.path().join("folder/new").is_dir());
        let error = create_folders(&root.path().join("broken")).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    }

    /// The same as above, but by the real thing.
    #[test]
    fn renaming_a_folder_all_the_time_never_makes_it_a_file() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder");
        thread::scope(|scope| {
            let creating = scope.spawn(|| {
                for _ in 0..50_000 {
                    if let Err(error) = create_folders(&folder) {
                        assert_eq!(error.kind(), ErrorKind::NotFound);
                    }
                }
            });
            let to = root.path().join("renamed");
            while !creating.is_finished() {
                let _ = fs::remove_dir(&to);
                let _ = fs::rename(&folder, &to);
            }
        });
    }
}
