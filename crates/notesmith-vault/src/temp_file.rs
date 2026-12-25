//! Files that are written under a hidden name first, so that nobody reads half a note.
//!
//! Each call needs a name of its own. The time does not make one: many clocks advance in steps,
//! and two requests that read the same time would write into one file.

use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    iter,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

/// How many names to try for a hidden file. Not even the first one should be taken.
const MAX_NAMES: usize = 100;

/// Hold this to look at a note and then replace, move or delete it, so that no other request of
/// this process changes the note in between. Other programs do not know this lock: what they
/// save between the look and the change is still lost.
///
/// Do nothing slow with it, and take no other lock: write a [`TempFile`] before. There is one
/// lock for each file system, as the same note can have several paths, and as one that does not
/// answer must not stop the others.
pub(crate) fn lock_changes(path: &Path) -> MutexGuard<'static, ()> {
    static LOCKS: Mutex<Option<HashMap<u64, &'static Mutex<()>>>> = Mutex::new(None);
    let file_system = path.parent().map_or(0, file_system_of);
    let lock = *LOCKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entry(file_system)
        .or_insert_with(|| Box::leak(Box::default()));
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(unix)]
pub(crate) fn file_system_of(folder: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;

    fs::metadata(folder).map_or(0, |folder| folder.dev())
}

#[cfg(not(unix))]
pub(crate) fn file_system_of(_: &Path) -> u64 {
    0
}

/// A hidden file next to a note, with the text that the note is to get. It is removed if the
/// note does not get it, also if somebody renamed the folder meanwhile.
pub(crate) struct TempFile {
    path: PathBuf,
    folder: OpenFolder,
}

impl TempFile {
    /// Write `content` to a new file next to `destination`. If there is a note already, the
    /// file may be read and written by the same users.
    pub(crate) fn write(destination: &Path, content: &[u8]) -> io::Result<Self> {
        Self::write_like(destination, destination, content)
    }

    /// Like [`TempFile::write`], for a file that takes the place of the note `like`.
    pub(crate) fn write_like(like: &Path, destination: &Path, content: &[u8]) -> io::Result<Self> {
        let names = iter::repeat_with(|| temp_path(destination));
        Self::write_to_one_of(names, content, mode_of(like))
    }

    fn write_to_one_of(
        names: impl IntoIterator<Item = PathBuf>,
        content: &[u8],
        mode: Option<u32>,
    ) -> io::Result<Self> {
        for path in names.into_iter().take(MAX_NAMES) {
            // Opened first: after the file is written, another folder may be at this path.
            let folder = OpenFolder::of(&path);
            match write_new_with(&path, content, mode) {
                // Left behind, or of a process on another computer that shares this folder.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                result => return result.map(|()| Self { path, folder }),
            }
        }
        // Not `AlreadyExists`: that would mean that the note is there.
        Err(io::Error::other("no free name for a temporary file"))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Put the file at `destination`, whether or not there is one, in one step.
    pub(crate) fn replace(self, destination: &Path) -> io::Result<()> {
        fs::rename(&self.path, destination)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        // After a replacement there is nothing at this name, and nobody else uses it.
        self.folder.remove(&self.path);
        let _ = fs::remove_file(&self.path);
    }
}

/// The folder of a file, which stays the same one when it gets another path.
///
/// Empty if the folder cannot be opened, such as one that may not be listed, and on systems
/// that have no such thing. The file is then only found at its first path.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
struct OpenFolder(Option<fs::File>);

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
impl OpenFolder {
    fn of(file: &Path) -> Self {
        Self(file.parent().and_then(|folder| fs::File::open(folder).ok()))
    }

    fn remove(&self, file: &Path) {
        use rustix::fs::{AtFlags, unlinkat};

        if let (Some(folder), Some(name)) = (&self.0, file.file_name()) {
            let _ = unlinkat(folder, name, AtFlags::empty());
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
struct OpenFolder;

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
impl OpenFolder {
    fn of(_: &Path) -> Self {
        Self
    }

    fn remove(&self, _: &Path) {}
}

/// Write a file that must not exist yet, and leave no part of it behind on failure.
pub(crate) fn write_new(path: &Path, content: &[u8]) -> io::Result<()> {
    write_new_with(path, content, None)
}

/// Like [`write_new`], with the permissions of another file.
fn write_new_with(path: &Path, content: &[u8], mode: Option<u32>) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // From the start, as nobody else may read the text of a private note for a moment.
    #[cfg(unix)]
    if let Some(mode) = mode {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    }
    let mut file = options.open(path)?;
    set_mode(&file, path, mode);
    file.write_all(content).inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

/// Who may read and write a file, if there is one.
#[cfg(unix)]
fn mode_of(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;

    let file = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    Some(file.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_of(_: &Path) -> Option<u32> {
    None
}

/// Give a new file what the umask took away. Not every file system can do this. The file then
/// has fewer permissions than the old one, which is no reason to lose its text.
#[cfg(unix)]
fn set_mode(file: &fs::File, path: &Path, mode: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;

    let Some(mode) = mode else { return };
    let current = file
        .metadata()
        .map(|file| file.permissions().mode() & 0o777);
    // Too late to notice afterwards: others can open the file from the moment it is made.
    #[cfg(test)]
    assert_eq!(
        *current.as_ref().unwrap() & !mode,
        0,
        "made with more rights"
    );
    if !current.is_ok_and(|current| current == mode)
        && let Err(error) = file.set_permissions(fs::Permissions::from_mode(mode))
    {
        tracing::warn!("{} does not get the mode {mode:o}: {error}", path.display());
    }
}

#[cfg(not(unix))]
fn set_mode(_: &fs::File, _: &Path, _: Option<u32>) {}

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

    #[test]
    fn no_two_calls_get_the_same_name() {
        const THREADS: usize = 8;
        const CALLS: usize = 50_000;
        let start = Barrier::new(THREADS);
        let names: HashSet<_> = thread::scope(|scope| {
            let callers: Vec<_> = (0..THREADS)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        let call = |_| temp_path(Path::new("folder/n.md"));
                        (0..CALLS).map(call).collect::<Vec<_>>()
                    })
                })
                .collect();
            callers
                .into_iter()
                .flat_map(|caller| caller.join().unwrap())
                .collect()
        });
        assert_eq!(names.len(), THREADS * CALLS);
    }

    fn files(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        files
    }

    /// Otherwise the scan, the watcher and Obsidian would take it for a note.
    #[test]
    fn a_temporary_file_is_hidden_and_no_note() {
        let dir = tempfile::tempdir().unwrap();
        for note in ["n.md", ".n.md", "N.MD"] {
            let temp = TempFile::write(&dir.path().join(note), b"text").unwrap();
            assert_eq!(files(dir.path()), [temp.path()]);
            let name = temp.path().file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with('.'), "{name}");
            assert!(!name.to_lowercase().ends_with(".md"), "{name}");
        }
    }

    /// `set_mode` looks at the rights that the file has when it is made.
    #[cfg(unix)]
    #[test]
    fn a_temporary_file_never_has_more_rights_than_the_note() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("n.md");
        fs::write(&note, "old").unwrap();
        for mode in [0o600, 0o400, 0o640, 0o666] {
            fs::set_permissions(&note, fs::Permissions::from_mode(mode)).unwrap();
            for destination in [&note, &dir.path().join("new.md")] {
                let temp = TempFile::write_like(&note, destination, b"text").unwrap();
                let made = fs::metadata(temp.path()).unwrap().permissions().mode() & 0o777;
                assert_eq!(format!("{made:o}"), format!("{mode:o}"));
            }
        }
    }

    #[test]
    fn a_failed_replacement_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder.md");
        fs::create_dir_all(folder.join("full")).unwrap();
        let temp = TempFile::write(&folder, b"text").unwrap();
        temp.replace(&folder).unwrap_err();
        assert_eq!(files(dir.path()), [folder]);
    }

    /// The new folder has the old path, and must not be mistaken for the old one.
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    #[test]
    fn a_file_in_a_folder_that_was_renamed_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let [old, new] = ["old", "new"].map(|name| dir.path().join(name));
        for replaced in [false, true] {
            fs::create_dir(&old).unwrap();
            let temp = TempFile::write(&old.join("n.md"), b"text").unwrap();
            fs::rename(&old, &new).unwrap();
            fs::create_dir(&old).unwrap();
            if replaced {
                let error = temp.replace(&old.join("n.md")).unwrap_err();
                assert_eq!(error.kind(), ErrorKind::NotFound);
            } else {
                drop(temp);
            }
            for folder in [&old, &new] {
                assert!(files(folder).is_empty(), "{:?}", files(folder));
                fs::remove_dir(folder).unwrap();
            }
        }
    }

    #[test]
    fn taken_names_are_left_alone_and_not_tried_forever() {
        let dir = tempfile::tempdir().unwrap();
        let (taken, free) = (dir.path().join("taken"), dir.path().join("free"));
        fs::write(&taken, "other").unwrap();
        let names = [taken.clone(), free.clone()];
        let temp = TempFile::write_to_one_of(names, b"text", None).unwrap();
        assert_eq!(temp.path(), free);

        let mut tries = 0;
        let endless = iter::repeat_with(|| {
            tries += 1;
            assert!(tries <= MAX_NAMES);
            taken.clone()
        });
        let error = TempFile::write_to_one_of(endless, b"text", None)
            .err()
            .unwrap();
        assert_ne!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&taken).unwrap(), "other");
    }
}
