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
        Mutex, MutexGuard, PoisonError, TryLockError,
        atomic::{AtomicU64, Ordering},
    },
};

/// How many names to try for a hidden file. Not even the first one should be taken.
const MAX_NAMES: usize = 100;

/// Hold this to look at a note and then replace, move or delete it, so that no other request
/// changes the note in between, in this process or in another one that uses this crate. Other
/// programs do not know this lock: what they save between the look and the change is still lost.
///
/// Do nothing slow with it, and take no other lock: write a [`TempFile`] before. It consists of
/// a lock for each folder, for which a slow or stopped process can make this one wait, and then
/// one in this process for the file system, as the same note can have several paths. Whoever has
/// the last one waits for nothing more, so a folder does not hold up the others.
pub(crate) fn lock_changes(path: &Path) -> ChangeLock {
    lock_folders_of(&[path])
}

/// [`lock_changes`] for both places of a move on one file system.
pub(crate) fn lock_move(from: &Path, to: &Path) -> ChangeLock {
    lock_folders_of(&[from, to])
}

#[must_use]
pub(crate) struct ChangeLock {
    _file_system: MutexGuard<'static, ()>,
    _folders: Vec<FolderLock>,
}

fn lock_folders_of(files: &[&Path]) -> ChangeLock {
    let folders = FolderLock::of_all(files);
    ChangeLock {
        _file_system: lock_file_system(files[0]),
        _folders: folders,
    }
}

fn lock_file_system(path: &Path) -> MutexGuard<'static, ()> {
    static LOCKS: Mutex<Option<HashMap<u64, &'static Mutex<()>>>> = Mutex::new(None);
    let file_system = path.parent().map_or(0, file_system_of);
    let lock: &'static Mutex<()> = LOCKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entry(file_system)
        .or_insert_with(|| Box::leak(Box::default()));
    match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(error)) => error.into_inner(),
        Err(TryLockError::WouldBlock) => {
            waiting(|| lock.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }
}

/// Runs what waits for another thread or process, and lets the async runtime use this thread's
/// place meanwhile.
fn waiting<T>(wait: impl FnOnce() -> T) -> T {
    let runtime = tokio::runtime::Handle::try_current().map(|handle| handle.runtime_flavor());
    match runtime {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(wait),
        _ => wait(),
    }
}

/// Keeps others from changing a file in a folder: the other threads, and other processes, such
/// as the desktop app while the daemon saves a note. The system gives back the lock for
/// processes if this one ends.
///
/// There is none where folders cannot be opened, such as on Windows. Some network drives have
/// no locks for processes. The processes then do not know of each other.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
struct FolderLock {
    // Closed first, so that the next thread does not have to wait for this process.
    _folder: fs::File,
    _turn: Turn,
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
impl FolderLock {
    /// Longer than any change takes. A process that was stopped must not stop the others.
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

    fn of_all(files: &[&Path]) -> Vec<Self> {
        use std::os::unix::fs::MetadataExt;

        let open = |file: &&Path| {
            let folder = fs::File::open(file.parent()?).ok()?;
            let metadata = folder.metadata().ok()?;
            Some(((metadata.dev(), metadata.ino()), folder))
        };
        let mut folders: Vec<_> = files.iter().filter_map(open).collect();
        // Always in the same order, or two moves could wait for each other. The same folder
        // twice would wait for itself.
        folders.sort_by_key(|(id, _)| *id);
        folders.dedup_by_key(|(id, _)| *id);
        let lock = |(id, folder)| {
            let turn = Turn::wait_for(id);
            Self::lock_for_processes(&folder);
            Self {
                _folder: folder,
                _turn: turn,
            }
        };
        folders.into_iter().map(lock).collect()
    }

    fn lock_for_processes(folder: &fs::File) {
        use rustix::fs::{FlockOperation, flock};

        /// Whether there is nothing to wait for.
        fn is_done(folder: &fs::File) -> bool {
            match flock(folder, FlockOperation::NonBlockingLockExclusive) {
                Err(error) => {
                    !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
                }
                Ok(()) => true,
            }
        }

        if is_done(folder) {
            return;
        }
        waiting(|| {
            let start = std::time::Instant::now();
            while !is_done(folder) {
                if start.elapsed() > Self::PATIENCE {
                    tracing::warn!("another process keeps a folder locked; going on without it");
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
    }
}

/// The device and the number of a folder that a thread of this process changes. The threads
/// wait for each other here, where they get their turn at once, and only one at a time waits
/// for other processes.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
struct Turn((u64, u64));

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
static TAKEN: Mutex<std::collections::BTreeSet<(u64, u64)>> =
    Mutex::new(std::collections::BTreeSet::new());
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
static GIVEN_BACK: std::sync::Condvar = std::sync::Condvar::new();

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
impl Turn {
    fn wait_for(folder: (u64, u64)) -> Self {
        let taken = || TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
        // Not in the condition below, which would keep the lock.
        let is_free = taken().insert(folder);
        if !is_free {
            waiting(|| {
                let mut taken = taken();
                while !taken.insert(folder) {
                    taken = GIVEN_BACK
                        .wait(taken)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            });
        }
        Self(folder)
    }
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
impl Drop for Turn {
    fn drop(&mut self) {
        let mut taken = TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
        taken.remove(&self.0);
        GIVEN_BACK.notify_all();
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
struct FolderLock;

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
impl FolderLock {
    fn of_all(_: &[&Path]) -> Vec<Self> {
        Vec::new()
    }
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
        Self::write_to_one_of(names, content, Rights::of(like))
    }

    fn write_to_one_of(
        names: impl IntoIterator<Item = PathBuf>,
        content: &[u8],
        rights: Option<Rights>,
    ) -> io::Result<Self> {
        for path in names.into_iter().take(MAX_NAMES) {
            // Opened first: after the file is written, another folder may be at this path.
            let folder = OpenFolder::of(&path);
            match write_new_with(&path, content, rights.as_ref()) {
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
fn write_new_with(path: &Path, content: &[u8], rights: Option<&Rights>) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // Nobody else until it has the right ones: whoever opens it now can read it later. This also
    // shuts out those who would get rights from the folder.
    #[cfg(unix)]
    if let Some(rights) = rights {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, rights.mode & 0o700);
    }
    let mut file = options.open(path)?;
    if let Some(rights) = rights {
        rights.give_to(&file, path);
    }
    file.write_all(content).inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

/// Who may read and write a file.
///
/// Access control lists are known on Linux only, and not those of NFS version 4. Elsewhere the
/// new file has the list that its folder gives it.
struct Rights {
    #[cfg(unix)]
    mode: u32,
    /// `None` if it has no such list, and an error if nobody can tell.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    list: io::Result<Option<Vec<u8>>>,
}

#[cfg(unix)]
impl Rights {
    /// `None` if there is no such file.
    fn of(path: &Path) -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;

        let file = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
        Some(Self {
            mode: file.permissions().mode() & 0o777,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            list: access_list::of(path),
        })
    }

    /// Not every file system can do this. The file then has fewer permissions than the old one,
    /// which is no reason to lose its text.
    fn give_to(&self, file: &fs::File, path: &Path) {
        use std::os::unix::fs::PermissionsExt;

        // Too late to notice afterwards: others can open the file from the moment it is made.
        #[cfg(test)]
        assert_eq!(
            file.metadata().unwrap().permissions().mode() & 0o777 & !(self.mode & 0o700),
            0,
            "made with more rights"
        );
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let Err(error) = access_list::give(&self.list, file) {
            // With a wider mode, those in the list of the folder could read it.
            tracing::warn!("only the owner can use {}: {error}", path.display());
            return;
        }
        let mode = self.mode;
        let current = file
            .metadata()
            .map(|file| file.permissions().mode() & 0o777);
        if !current.is_ok_and(|current| current == mode)
            && let Err(error) = file.set_permissions(fs::Permissions::from_mode(mode))
        {
            tracing::warn!("{} does not get the mode {mode:o}: {error}", path.display());
        }
    }
}

#[cfg(not(unix))]
impl Rights {
    fn of(_: &Path) -> Option<Self> {
        None
    }

    fn give_to(&self, _: &fs::File, _: &Path) {}
}

/// The rights of single users and groups, which the mode does not show.
#[cfg(any(target_os = "linux", target_os = "android"))]
mod access_list {
    use std::{fs::File, io, path::Path};

    use rustix::{
        fs::{XattrFlags, fremovexattr, fsetxattr, getxattr},
        io::Errno,
    };

    const NAME: &str = "system.posix_acl_access";
    /// The longest value of an attribute on Linux.
    const LONGEST: usize = 64 * 1024;

    pub(super) fn of(path: &Path) -> io::Result<Option<Vec<u8>>> {
        let mut list = vec![0; LONGEST];
        match getxattr(path, NAME, &mut list[..]) {
            Ok(length) => {
                list.truncate(length);
                Ok(Some(list))
            }
            // There is none, or the file system has no such thing.
            Err(Errno::NODATA | Errno::NOTSUP) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// A new file can have one from its folder, which goes if the old file has none.
    pub(super) fn give(list: &io::Result<Option<Vec<u8>>>, file: &File) -> io::Result<()> {
        let given = match list {
            Ok(Some(list)) => fsetxattr(file, NAME, list, XattrFlags::empty()),
            Ok(None) => match fremovexattr(file, NAME) {
                Err(Errno::NODATA | Errno::NOTSUP) => Ok(()),
                removed => removed,
            },
            Err(error) => return Err(io::Error::new(error.kind(), error.to_string())),
        };
        Ok(given?)
    }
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

    /// `Rights::give_to` looks at the rights that the file has when it is made.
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

    /// The lock of another process: another open file has one of its own.
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    fn lock_elsewhere(folder: &Path) -> fs::File {
        let folder = fs::File::open(folder).unwrap();
        rustix::fs::flock(
            &folder,
            rustix::fs::FlockOperation::NonBlockingLockExclusive,
        )
        .unwrap();
        folder
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    #[test]
    fn a_change_waits_for_other_processes_in_its_folders() {
        use std::{sync::mpsc, time::Duration};

        let root = tempfile::tempdir().unwrap();
        let [a, b] = ["a", "b"].map(|name| root.path().join(name));
        for folder in [&a, &b] {
            fs::create_dir(folder).unwrap();
        }
        let (from, to, beside) = (a.join("n.md"), b.join("n.md"), a.join("m.md"));
        type Lock<'a> = &'a (dyn Fn() -> ChangeLock + Sync);
        let one: Lock = &|| lock_changes(&from);
        let both: Lock = &|| lock_move(&from, &to);
        let back: Lock = &|| lock_move(&to, &from);
        let same: Lock = &|| lock_move(&from, &beside);
        let others = [
            (&a, one),
            (&a, both),
            (&b, both),
            (&a, back),
            (&b, back),
            (&a, same),
        ];
        for (held, lock) in others {
            let other = lock_elsewhere(held);
            let (done, is_done) = mpsc::channel();
            thread::scope(|scope| {
                scope.spawn(move || {
                    drop(lock());
                    done.send(()).unwrap();
                });
                let early = is_done.recv_timeout(Duration::from_millis(100));
                drop(other);
                assert!(early.is_err(), "did not wait for {}", held.display());
                // Much less than the patience: it got the lock and did not go on without it.
                is_done.recv_timeout(Duration::from_millis(1000)).unwrap();
            });
        }
        // Not the folder next to it.
        let _other = lock_elsewhere(&b);
        let start = std::time::Instant::now();
        drop(one());
        assert!(start.elapsed() < FolderLock::PATIENCE);
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    #[test]
    fn a_process_that_hangs_does_not_stop_the_others() {
        let root = tempfile::tempdir().unwrap();
        let note = root.path().join("n.md");
        let _other = lock_elsewhere(root.path());
        let start = std::time::Instant::now();
        drop(lock_changes(&note));
        assert!(start.elapsed() >= FolderLock::PATIENCE);
    }

    /// Neither those of the other folders nor other tasks, also if there are as many of them
    /// as threads of the runtime.
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    #[test]
    fn a_locked_folder_does_not_hold_up_the_others() {
        use std::time::{Duration, Instant};

        let root = tempfile::tempdir().unwrap();
        let [locked, free] = ["locked", "free"].map(|name| root.path().join(name));
        for folder in [&locked, &free] {
            fs::create_dir(folder).unwrap();
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .build()
            .unwrap();
        let other = lock_elsewhere(&locked);
        let start = Instant::now();
        let change = |file: PathBuf| {
            runtime.spawn(async move {
                drop(lock_changes(&file));
                start.elapsed()
            })
        };
        let held: Vec<_> = (0..4)
            .map(|n| change(locked.join(format!("{n}.md"))))
            .collect();
        // All of them wait.
        thread::sleep(Duration::from_millis(200));
        let small = runtime.block_on(change(free.join("n.md"))).unwrap();
        // Time limits of the runtime do not work if all of its threads wait.
        assert!(small < FolderLock::PATIENCE / 2, "it took {small:?}");
        drop(other);
        for held in held {
            let took = runtime.block_on(held).unwrap();
            assert!(took >= Duration::from_millis(200), "it did not wait");
        }
    }

    /// Tokio refuses to block in place in a runtime with one thread, such as that of most tests.
    #[test]
    fn a_change_can_wait_with_and_without_a_runtime() {
        use tokio::runtime::Builder;

        let root = tempfile::tempdir().unwrap();
        let note = root.path().join("n.md");
        // Waits for another thread, and then again for another process where there are locks.
        let wait = || {
            let (held, is_held) = std::sync::mpsc::channel();
            thread::scope(|scope| {
                scope.spawn(|| {
                    let lock = lock_changes(&note);
                    held.send(()).unwrap();
                    thread::sleep(std::time::Duration::from_millis(50));
                    drop(lock);
                });
                is_held.recv().unwrap();
                drop(lock_changes(&note));
            });
            #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
            {
                let other = lock_elsewhere(root.path());
                thread::scope(|scope| {
                    scope.spawn(|| {
                        thread::sleep(std::time::Duration::from_millis(50));
                        drop(other);
                    });
                    drop(lock_changes(&note));
                });
            }
        };
        wait();
        let one = Builder::new_current_thread().build().unwrap();
        one.block_on(async { wait() });
        let several = Builder::new_multi_thread().build().unwrap();
        several.block_on(async { wait() });
    }

    /// Many threads want the folders of moves in both directions.
    #[test]
    fn moves_between_two_folders_do_not_wait_for_each_other() {
        let root = tempfile::tempdir().unwrap();
        let [a, b] = ["a", "b"].map(|name| root.path().join(name).join("n.md"));
        for file in [&a, &b] {
            fs::create_dir(file.parent().unwrap()).unwrap();
        }
        let inside = Mutex::new(());
        thread::scope(|scope| {
            for thread in 0..8 {
                let (a, b, inside) = (&a, &b, &inside);
                scope.spawn(move || {
                    for _ in 0..200 {
                        let _lock = match thread % 4 {
                            0 => lock_changes(a),
                            1 => lock_changes(b),
                            2 => lock_move(a, b),
                            _ => lock_move(b, a),
                        };
                        drop(inside.try_lock().expect("somebody else changes files"));
                    }
                });
            }
        });
    }

    /// A folder can give rights to everything new in it, and a file can have its own list.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_new_file_has_the_access_list_of_the_old_one_and_not_of_the_folder() {
        use std::os::unix::fs::PermissionsExt;

        use rustix::fs::{XattrFlags, getxattr, setxattr};

        /// Read and write for the owner, reading for the group and for one more user.
        fn list(user: u32) -> Vec<u8> {
            const NOBODY: u32 = u32::MAX;
            let mut list = 2u32.to_le_bytes().to_vec();
            for (tag, rights, id) in [
                (0x01u16, 6u16, NOBODY),
                (0x02, 4, user),
                (0x04, 4, NOBODY),
                (0x10, 4, NOBODY),
                (0x20, 0, NOBODY),
            ] {
                list.extend(tag.to_le_bytes());
                list.extend(rights.to_le_bytes());
                list.extend(id.to_le_bytes());
            }
            list
        }
        const LIST: &str = "system.posix_acl_access";

        let dir = tempfile::tempdir().unwrap();
        let of_folder = list(65534);
        let default = "system.posix_acl_default";
        if let Err(error) = setxattr(dir.path(), default, &of_folder, XattrFlags::empty()) {
            assert_eq!(error, rustix::io::Errno::NOTSUP);
            eprintln!("skipped: no access lists on this file system");
            return;
        }
        let list_of = |path: &Path| {
            let mut found = [0; 256];
            let length = getxattr(path, LIST, &mut found[..]).ok()?;
            Some(found[..length].to_vec())
        };
        for own in [Some(list(65533)), None] {
            let file = dir.path().join("config.toml");
            fs::write(&file, "old").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
            assert_eq!(list_of(&file).as_ref(), Some(&of_folder));
            match &own {
                Some(own) => setxattr(&file, LIST, own, XattrFlags::empty()).unwrap(),
                None => rustix::fs::removexattr(&file, LIST).unwrap(),
            }
            let temp = TempFile::write(&file, b"new").unwrap();
            assert_eq!(list_of(temp.path()), own);
            let mode = fs::metadata(temp.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o640);
            drop(temp);

            // Nobody can tell which one it had.
            let unknown = Rights {
                mode: 0o640,
                list: Err(io::Error::other("unknown")),
            };
            let new = dir.path().join("new");
            write_new_with(&new, b"new", Some(&unknown)).unwrap();
            let mode = fs::metadata(&new).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
            fs::remove_file(new).unwrap();
            fs::remove_file(file).unwrap();
        }
    }
}
