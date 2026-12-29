//! How files of the vault are opened that the agent is to get, or that it reads itself.
//!
//! Others can change the vault at any time, so a path that was found to be allowed can lead
//! elsewhere a moment later. What counts is the file that was opened.

use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use agent_client_protocol::Error;
use notesmith_core::is_reserved_folder;

/// JSON-RPC error code: invalid method parameter(s).
pub(crate) const INVALID_PARAMS: i32 = -32602;
/// JSON-RPC error code: internal error.
pub(crate) const INTERNAL_ERROR: i32 = -32603;

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::new(INVALID_PARAMS, message)
}

pub(crate) fn internal(message: impl Into<String>) -> Error {
    Error::new(INTERNAL_ERROR, message)
}

/// Which files of a vault an agent may have.
pub(crate) struct VaultFiles {
    /// The folder of the vault.
    pub(crate) root: PathBuf,
}

impl VaultFiles {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Resolve `raw` (absolute or relative to the vault) and guarantee it stays
    /// within the vault directory; symlink-free lexical normalization defends
    /// against `..` traversal even for paths that do not yet exist.
    ///
    /// The answer has no links in it, see [`real_path`]. Links may lead out of the
    /// vault, but neither they nor the path itself into a settings folder, as far as
    /// [`Self::check_real`] can tell.
    pub(crate) fn resolve(&self, raw: &Path) -> Result<PathBuf, Error> {
        let joined = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            self.root.join(raw)
        };
        let normalized = normalize_lexical(&joined);
        let Ok(inside) = normalized.strip_prefix(&self.root) else {
            return Err(invalid("path escapes the vault directory"));
        };
        if has_settings_folder(inside) {
            return Err(in_settings_folder());
        }
        let real = real_path(&normalized).map_err(unresolved)?;
        self.check_real(&real)?;
        Ok(real)
    }

    /// Guard: a path without links does not lead to a settings folder.
    pub(crate) fn check_real(&self, real: &Path) -> Result<(), Error> {
        let root = real_path(&self.root).map_err(unresolved)?;
        // The vault itself may be in such a folder.
        let inside = real.strip_prefix(&root).unwrap_or(real);
        if has_settings_folder(inside) || self.is_in_linked_settings(real) {
            return Err(in_settings_folder());
        }
        match std::fs::metadata(real) {
            Ok(metadata) => self.check_other_names(&metadata),
            // There is no file yet, or reading it tells the error.
            Err(_) => Ok(()),
        }
    }

    /// [`Self::check_real`] for a file that was opened at `path`, whatever is there now.
    /// Returns where the file is, without links.
    pub(crate) fn check_opened(&self, file: &File, path: &Path) -> Result<PathBuf, Error> {
        let opened = file.metadata().map_err(unresolved)?;
        self.check_other_names(&opened)?;
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;

            let link = format!("/proc/self/fd/{}", file.as_raw_fd());
            if let Ok(real) = std::fs::read_link(link) {
                self.check_real(&real)?;
                return Ok(real);
            }
        }
        // The path must still lead to this file. A folder that is a link only for the moment of
        // the opening is not noticed here.
        let real = real_path(path).map_err(unresolved)?;
        self.check_real(&real)?;
        let now = std::fs::metadata(&real).map_err(unresolved)?;
        if is_same_file(&opened, &now) {
            Ok(real)
        } else {
            Err(internal("the file was replaced meanwhile. Read it again"))
        }
    }

    /// Guard: the file is not also one of a settings folder, by a hard link.
    ///
    /// Most files have one name, and nothing is looked up for them. For the others this looks
    /// at the first levels of the settings folders right in the vault, where the settings,
    /// hooks and plugins are, but not at the data right in `.git`.
    #[cfg(unix)]
    fn check_other_names(&self, metadata: &std::fs::Metadata) -> Result<(), Error> {
        use std::fs::Metadata;
        use std::os::unix::fs::MetadataExt;

        const DEPTH: usize = 3;
        const DATA_OF_GIT: [&str; 4] = ["objects", "refs", "logs", "lfs"];

        /// Whether the file is at the path or below it. What was removed meanwhile does not
        /// count, but what cannot be looked at is an error.
        fn has(path: &Path, depth: usize, skip: &[&str], file: &Metadata) -> io::Result<bool> {
            let found = || {
                let metadata = std::fs::symlink_metadata(path)?;
                if !metadata.is_dir() {
                    return Ok(is_same_file(&metadata, file));
                }
                if depth == 0 {
                    return Ok(false);
                }
                for entry in std::fs::read_dir(path)? {
                    let entry = entry?;
                    if !skip.iter().any(|name| entry.file_name() == *name)
                        && has(&entry.path(), depth - 1, &[], file)?
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            found().or_else(|error: io::Error| match error.kind() {
                ErrorKind::NotFound => Ok(false),
                _ => Err(error),
            })
        }

        if metadata.is_dir() || metadata.nlink() < 2 {
            return Ok(());
        }
        let unknown = |error| {
            internal(format!(
                "the file has several names, and whether one of them is in a settings folder \
                 cannot be seen: {error}"
            ))
        };
        for (name, folder) in self.settings_folders().map_err(unknown)? {
            let folder = match folder {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                folder => folder.map_err(unknown)?,
            };
            let is_git = name.eq_ignore_ascii_case(".git");
            let skip: &[&str] = if is_git { &DATA_OF_GIT } else { &[] };
            if has(&folder, DEPTH, skip, metadata).map_err(unknown)? {
                return Err(in_settings_folder());
            }
        }
        Ok(())
    }

    #[cfg(not(unix))]
    fn check_other_names(&self, _: &std::fs::Metadata) -> Result<(), Error> {
        Ok(())
    }

    /// Whether nothing speaks for a second way to the opened file, as from a settings folder.
    ///
    /// This is for text that is passed on without a question. It is stricter than
    /// [`Self::check_opened`], and says no when it cannot tell. The file may have only one
    /// name, and no settings folder in one of the folders from the vault down to the file may
    /// be a link to the file or to a folder above it. A link from another part of the vault is
    /// not noticed: to find it, all folders would have to be searched.
    pub(crate) fn has_one_way(&self, file: &File, real: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            if !file.metadata().is_ok_and(|metadata| metadata.nlink() < 2) {
                return false;
            }
        }
        #[cfg(not(unix))]
        let _ = file;
        let Ok(root) = real_path(&self.root) else {
            return false;
        };
        real.starts_with(&root)
            && real
                .ancestors()
                .skip(1)
                .take_while(|folder| folder.starts_with(&root))
                .all(|folder| {
                    settings_folders_in(folder).is_ok_and(|found| {
                        found.iter().all(|(_, target)| match target {
                            Ok(target) => !real.starts_with(target),
                            Err(error) => error.kind() == ErrorKind::NotFound,
                        })
                    })
                })
    }

    /// Whether `real` is in a settings folder that is a link to a folder with another name.
    /// Only for those right in the vault: to find the others, each access would have to go
    /// through all folders.
    fn is_in_linked_settings(&self, real: &Path) -> bool {
        let mut folders = self.settings_folders().into_iter().flatten();
        folders.any(|(_, folder)| folder.is_ok_and(|folder| real.starts_with(folder)))
    }

    fn settings_folders(&self) -> io::Result<Vec<SettingsFolder>> {
        settings_folders_in(&self.root)
    }
}

/// The name, and the path without links.
type SettingsFolder = (String, io::Result<PathBuf>);

/// The settings folders right in the folder.
fn settings_folders_in(folder: &Path) -> io::Result<Vec<SettingsFolder>> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_reserved_folder(&name) {
            folders.push((name, entry.path().canonicalize()));
        }
    }
    Ok(folders)
}

/// Open an ordinary file. Opening a named pipe would wait for somebody who writes to it, and
/// opening a device can already do something.
pub(crate) fn open_normal_file(path: &Path) -> io::Result<File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(not_ordinary());
    }
    open_without_waiting(path)
}

fn not_ordinary() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "it is not an ordinary file")
}

/// [`open_normal_file`] after the look at the path, which can be a named pipe since.
fn open_without_waiting(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(not_ordinary())
    }
}

/// Run work with files that can take long, as on a network drive that does not answer. `None`
/// if it is not done in time.
///
/// It gets a thread of its own, which goes on then. A program does not wait for that one when it
/// ends, as it would for a blocking task of the runtime.
pub(crate) async fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    #[cfg(test)]
    let work = tests::held(work);
    let (done, result) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new().name("vault-files".to_string());
    let started = thread.spawn(move || {
        let _ = done.send(work());
    });
    started.ok()?;
    tokio::time::timeout(limit, result).await.ok()?.ok()
}

pub(crate) fn unresolved(error: std::io::Error) -> Error {
    internal(format!("cannot resolve the path: {error}"))
}

fn in_settings_folder() -> Error {
    invalid("agents have no access to the settings folders of Notesmith, Obsidian and git")
}

#[cfg(unix)]
fn is_same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn is_same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    (a.len(), a.modified().ok()) == (b.len(), b.modified().ok())
}

/// Whether the path leads into a folder of Notesmith, Obsidian or git, at any depth.
pub(crate) fn has_settings_folder(path: &Path) -> bool {
    path.components()
        .any(|component| is_reserved_folder(&component.as_os_str().to_string_lossy()))
}

/// Lexically normalize a path (resolve `.`/`..` without touching the
/// filesystem) so traversal stays inside the vault even for paths that do not
/// yet exist.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The path without links, also for a file that is not there yet. Two spellings of a name that
/// lead to one file get the same path, where the case of letters does not matter.
pub(crate) fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    match path.canonicalize() {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        result => return result,
    }
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => Ok(real_path(folder)?.join(name)),
        _ => Ok(path.to_path_buf()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, mpsc};

    /// So that a test ends also when somebody waits for the work after all.
    const LONGEST_HOLD: Duration = Duration::from_secs(30);

    #[derive(Clone)]
    struct Hold {
        began: mpsc::Sender<()>,
        end: Arc<Mutex<mpsc::Receiver<()>>>,
    }

    thread_local! {
        static HOLD: std::cell::RefCell<Option<Hold>> = const { std::cell::RefCell::new(None) };
    }

    /// Holds back all work that this test starts [`within`] a limit, however fast it would be.
    /// The first half hears of each work that began, and the work goes on without the second.
    pub(crate) fn hold_work() -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (began, has_begun) = mpsc::channel();
        let (go_on, end) = mpsc::channel();
        let end = Arc::new(Mutex::new(end));
        HOLD.set(Some(Hold { began, end }));
        (has_begun, go_on)
    }

    pub(super) fn held<T>(work: impl FnOnce() -> T) -> impl FnOnce() -> T {
        let hold = HOLD.with_borrow(Clone::clone);
        move || {
            if let Some(Hold { began, end }) = hold {
                let _ = began.send(());
                let _ = end.lock().unwrap().recv_timeout(LONGEST_HOLD);
            }
            work()
        }
    }

    #[tokio::test]
    async fn work_with_files_does_not_hold_up_the_rest() {
        assert_eq!(within(Duration::from_secs(60), || 1).await, Some(1));
        let (go_on, wait) = std::sync::mpsc::channel::<()>();
        // The runtime of this test has one thread, which must stay free for the limit.
        let work = move || wait.recv().is_ok();
        assert_eq!(within(Duration::from_millis(20), work).await, None);
        drop(go_on);
        let fails = || -> u8 { std::panic::resume_unwind(Box::new(())) };
        assert_eq!(within(Duration::from_secs(60), fails).await, None);
    }

    #[cfg(unix)]
    #[test]
    fn only_ordinary_files_are_opened() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        std::fs::write(path("file"), "text").unwrap();
        make_pipe(&path("pipe"));
        std::os::unix::fs::symlink("file", path("link")).unwrap();
        std::os::unix::fs::symlink("pipe", path("to-pipe")).unwrap();
        assert!(open_normal_file(&path("file")).is_ok());
        assert!(open_normal_file(&path("link")).is_ok());
        for other in ["pipe", "to-pipe", "."] {
            let error = open_normal_file(&path(other)).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{other}");
        }
        let error = open_normal_file(&path("none")).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound);
    }

    /// It became one between the look and the opening. This waits for ever if it goes wrong.
    #[cfg(unix)]
    #[test]
    fn a_file_that_became_a_pipe_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        make_pipe(&dir.path().join("pipe"));
        let error = open_without_waiting(&dir.path().join("pipe")).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(open_without_waiting(dir.path()).is_err());
    }
}

#[cfg(all(test, unix))]
pub(crate) fn make_pipe(path: &Path) {
    let status = std::process::Command::new("mkfifo").arg(path).status();
    assert!(status.unwrap().success());
}
