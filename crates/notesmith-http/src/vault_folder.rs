//! Whether the folder of a vault is there.
//!
//! A folder can be on a drive that is not connected. A vault is not served then: scanning a
//! missing folder finds no notes, which would empty its index, and whatever writes a note
//! would create the folder where the drive belongs.

use std::{
    collections::{BTreeMap, HashMap},
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::Duration,
};

use notesmith_git::HeldDeletions;
use notesmith_index::VaultCache;
use notesmith_vault::FileStamp;
use rusqlite::{Connection, OpenFlags};
use tokio::{
    sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore, watch},
    time::{Instant, timeout_at},
};

/// How long a folder has to answer. A disk that sleeps needs some seconds to start.
const ANSWER_TIME: Duration = Duration::from_secs(10);

/// How many large vaults are loaded at the same time.
const LARGE_LOADS: usize = 2;

/// How many bytes of notes make a vault a large one. To load it takes some seconds, and several
/// times as much memory.
const LARGE_VAULT: u64 = 8 * MB;

/// How much the smaller ones that are loaded at the same time have together.
const SMALL_LOADS_MB: u32 = 16;

const MB: u64 = 1024 * 1024;

/// Why a folder cannot be used as a vault now, as text for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderProblem {
    path: PathBuf,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Missing,
    NoFolder,
    Unreadable(String),
    /// This user may not list it.
    NotAllowed(String),
    /// The same, but a look at single files shows that it is the folder of the vault.
    NotListed(String),
    NoAnswer,
    /// The thread of the check panicked.
    CheckFailed,
    /// There were notes, and now there are none, and not even a settings folder. The place
    /// where a drive is connected looks like that without the drive.
    Emptied,
}

impl fmt::Display for FolderProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        match &self.kind {
            Kind::Missing => write!(
                f,
                "The folder {path} does not exist. If it is on another drive, connect that."
            ),
            Kind::NoFolder => write!(f, "{path} is not a folder."),
            Kind::Unreadable(reason) | Kind::NotAllowed(reason) | Kind::NotListed(reason) => {
                write!(f, "The folder {path} cannot be read: {reason}")
            }
            Kind::NoAnswer => write!(
                f,
                "The folder {path} does not answer. If it is on a network drive, check the connection."
            ),
            Kind::CheckFailed => write!(
                f,
                "The folder {path} could not be checked. The log of the daemon says more."
            ),
            Kind::Emptied => write!(
                f,
                "The folder {path} had notes and has none now. If it is on another drive, connect that. If you deleted the notes on purpose, create a folder named .notesmith in it. It then opens as an empty vault."
            ),
        }
    }
}

impl std::error::Error for FolderProblem {}

impl FolderProblem {
    /// Whether it makes sense to load the vault again, which takes a while.
    fn is_over(&self, path: &Path) -> Result<(), FolderProblem> {
        check_vault_folder(path)?;
        let is_emptied = || unreadable_if_emptied(path).is_some_and(|paths| paths.is_empty());
        if self.kind == Kind::Emptied && self.path == path && is_emptied() {
            return Err(self.clone());
        }
        Ok(())
    }
}

/// Whether `path` is a folder that can be read. Waits for a drive as long as that takes.
pub(crate) fn check_vault_folder(path: &Path) -> Result<(), FolderProblem> {
    let is_folder = fs::metadata(path).and_then(|metadata| {
        if metadata.is_dir() {
            // A network drive that is gone can still be mounted.
            fs::read_dir(path)?.next().transpose()?;
        }
        Ok(metadata.is_dir())
    });
    let kind = match is_folder {
        Ok(true) => return Ok(()),
        Ok(false) => Kind::NoFolder,
        // Or a part of the path is a file.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Kind::Missing
        }
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            Kind::NotAllowed(error.to_string())
        }
        Err(error) => Kind::Unreadable(error.to_string()),
    };
    Err(problem(path, kind))
}

/// Whether `path` is a folder that can be read, and answers in time.
pub fn check_vault_folder_in_time(path: &Path) -> Result<(), FolderProblem> {
    let folder = path.to_path_buf();
    in_time(path, ANSWER_TIME, move || check_vault_folder(&folder))
}

/// A thread that waits for a drive cannot be stopped, so it must not be one of the runtime,
/// which waits for all of its threads at the end.
fn in_time(
    path: &Path,
    time: Duration,
    check: impl FnOnce() -> Result<(), FolderProblem> + Send + 'static,
) -> Result<(), FolderProblem> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(check()));
    match receiver.recv_timeout(time) {
        Ok(answer) => answer,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(problem(path, Kind::NoAnswer)),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(problem(path, Kind::CheckFailed)),
    }
}

/// [`check_vault_folder`] for a vault whose notes may have been indexed before.
pub(crate) fn check_indexed_vault_folder(
    path: &Path,
    vault_name: &str,
    cache: &VaultCache,
) -> Result<(), FolderProblem> {
    check_vault_folder(path).map_err(|folder| match folder.kind {
        Kind::NotAllowed(reason) if has_known_file(path, vault_name, cache) => {
            problem(path, Kind::NotListed(reason))
        }
        kind => problem(path, kind),
    })?;
    // This is asked for before each request that writes, and to look for any note can mean to
    // walk through many other files. So look for one that is known first.
    if path.join(".notesmith").exists() {
        return Ok(());
    }
    let Some(note) = find_indexed_note(cache, vault_name, |_| true) else {
        return Ok(());
    };
    if path.join(note).is_file() {
        return Ok(());
    }
    match unreadable_if_emptied(path) {
        Some(unreadable) if !has_note_below(cache, vault_name, &unreadable) => {
            Err(problem(path, Kind::Emptied))
        }
        _ => Ok(()),
    }
}

/// Whether the settings folder or a note of the index is there. This also works in a folder
/// that cannot be listed, and tells it from the place of a drive.
fn has_known_file(path: &Path, vault_name: &str, cache: &VaultCache) -> bool {
    path.join(".notesmith").exists()
        || find_indexed_note(cache, vault_name, |note| path.join(note).is_file()).is_some()
}

fn problem(path: &Path, kind: Kind) -> FolderProblem {
    let path = path.to_path_buf();
    FolderProblem { path, kind }
}

/// `None` if there is a note or a settings folder, else what cannot be read in the folder.
/// Systems leave files of their own in folders, so those do not count.
fn unreadable_if_emptied(folder: &Path) -> Option<Vec<String>> {
    if folder.join(".notesmith").exists() {
        return None;
    }
    let notes = notesmith_vault::note_paths(folder);
    notes.found.is_empty().then_some(notes.unreadable)
}

/// Whether the index has notes at one of `paths` or below. They can still be there.
fn has_note_below(cache: &VaultCache, vault_name: &str, paths: &[String]) -> bool {
    paths.iter().any(|path| {
        let below = cache.hashes_in_folder(vault_name, path);
        let itself = cache.hash_of_note(vault_name, path);
        below.map_or(true, |notes| !notes.is_empty()) || itself.map_or(true, |note| note.is_some())
    })
}

/// A note of the index that `is_it`. On a connection of its own: the one of the vault can be
/// in use for long.
fn find_indexed_note(
    cache: &VaultCache,
    vault_name: &str,
    is_it: impl Fn(&str) -> bool,
) -> Option<String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let find = || -> rusqlite::Result<Option<String>> {
        let connection = Connection::open_with_flags(cache.address(), flags)?;
        let mut paths = connection.prepare("SELECT path FROM notes WHERE vault_name = ?1")?;
        for path in paths.query_map([vault_name], |row| row.get::<_, String>(0))? {
            let path = path?;
            if is_it(&path) {
                return Ok(Some(path));
            }
        }
        Ok(None)
    };
    find().unwrap_or_else(|error| {
        tracing::warn!(vault = %vault_name, "cannot tell whether the index has notes: {error}");
        None
    })
}

/// What is known about the folders of the vaults, by the name of the vault.
#[derive(Debug, Clone, Default)]
pub struct VaultProblems {
    /// Why registered vaults are not served.
    problems: Arc<Mutex<BTreeMap<String, VaultProblem>>>,
    checks: Arc<Mutex<HashMap<String, RunningCheck>>>,
    /// For the vaults that are served.
    held_deletions: Arc<Mutex<HashMap<String, HeldDeletions>>>,
    /// The last load that was begun of each name.
    newest_loads: Arc<Mutex<HashMap<String, BegunLoad>>>,
    config: Arc<tokio::sync::Mutex<Option<String>>>,
    pub(crate) loads: Loads,
    ongoing: Arc<Ongoing>,
    /// The files that the watcher of the configuration was told of.
    #[cfg(test)]
    pub(crate) seen_files: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
    #[cfg(test)]
    pub(crate) answer_time: Option<Duration>,
}

/// To be kept as long as the configuration is followed, or a vault of it is loaded. So a test can
/// wait until nothing of that goes on any more, and not for a time in which that may not be over.
pub(crate) type Ongoing = Arc<()>;

/// To be kept while the list of vaults in the configuration is changed or followed. It has the
/// text that a request wrote last, which is whole.
pub(crate) type ConfigTurn = OwnedMutexGuard<Option<String>>;

#[derive(Debug, Clone)]
struct BegunLoad {
    number: u64,
    path: PathBuf,
    /// The configuration file that had the vault.
    config: Option<FileStamp>,
}

/// Keeps the loads of vaults apart.
#[derive(Debug, Clone)]
pub(crate) struct Loads {
    /// By the name, which the indexes belong to, whatever folder they are for.
    names: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    large: Arc<Semaphore>,
    /// One for each MB of notes.
    small: Arc<Semaphore>,
}

impl Default for Loads {
    fn default() -> Self {
        Self {
            names: Arc::default(),
            large: Arc::new(Semaphore::new(LARGE_LOADS)),
            small: Arc::new(Semaphore::new(SMALL_LOADS_MB as usize)),
        }
    }
}

/// To be kept until the vault is loaded.
pub(crate) struct Load {
    _name: OwnedMutexGuard<()>,
    memory: Option<OwnedSemaphorePermit>,
}

impl Load {
    /// Others may load their vaults now.
    pub(crate) fn needs_no_memory(&mut self) {
        self.memory = None;
    }
}

impl Loads {
    /// Vaults wait for each other before their notes are read, because of the memory that they
    /// need. Small ones never wait for large ones, and only if there are many of them.
    pub(crate) async fn memory(&self, size: u64) -> Option<OwnedSemaphorePermit> {
        if size >= LARGE_VAULT {
            return self.large.clone().acquire_owned().await.ok();
        }
        let megabytes = (size / MB + 1) as u32;
        let small = self.small.clone();
        small.acquire_many_owned(megabytes).await.ok()
    }

    /// Waits until no other load changes the indexes of this name. Whoever has the name does not
    /// wait for memory any more, so this ends.
    pub(crate) async fn begin(
        &self,
        vault_name: &str,
        memory: Option<OwnedSemaphorePermit>,
    ) -> Load {
        let name = lock(&self.names)
            .entry(vault_name.to_string())
            .or_default()
            .clone();
        Load {
            _name: name.lock_owned().await,
            memory,
        }
    }
}

#[derive(Debug, Clone)]
struct VaultProblem {
    /// Where the vault was to be loaded from.
    path: PathBuf,
    message: String,
    /// The vault is loaded when this is over.
    folder: Option<FolderProblem>,
    /// The only problem is that this takes a while.
    is_loading: bool,
}

#[derive(Debug, Clone)]
struct RunningCheck {
    path: PathBuf,
    started: Instant,
    answer: watch::Receiver<Option<Result<(), FolderProblem>>>,
}

impl RunningCheck {
    /// An answer is there shortly before its channel is closed. Without one, a closed channel
    /// means that the check panicked.
    fn is_waiting(&self) -> bool {
        self.answer.borrow().is_none() && self.answer.has_changed().is_ok()
    }
}

impl VaultProblems {
    pub(crate) fn record(&self, vault_name: &str, path: &Path, error: &anyhow::Error) {
        let folder = folder_problem(error).cloned();
        let message = match &folder {
            Some(problem) => problem.to_string(),
            None => format!("{error:#}"),
        };
        let problem = VaultProblem {
            path: path.to_path_buf(),
            message,
            folder,
            is_loading: false,
        };
        lock(&self.problems).insert(vault_name.to_string(), problem);
    }

    pub(crate) fn ongoing(&self) -> Ongoing {
        Ongoing::clone(&self.ongoing)
    }

    #[cfg(test)]
    pub(crate) fn count_ongoing(&self) -> usize {
        Ongoing::strong_count(&self.ongoing) - 1
    }

    pub(crate) async fn config_turn(&self) -> ConfigTurn {
        self.config.clone().lock_owned().await
    }

    /// Returns the number of the load. Only the newest one of a name says how that ended.
    pub(crate) fn record_loading(
        &self,
        vault_name: &str,
        path: &Path,
        config: Option<FileStamp>,
    ) -> u64 {
        let mut newest = lock(&self.newest_loads);
        let number = newest.get(vault_name).map_or(0, |load| load.number + 1);
        let load = BegunLoad {
            number,
            path: path.to_path_buf(),
            config,
        };
        newest.insert(vault_name.to_string(), load);
        let problem = VaultProblem {
            path: path.to_path_buf(),
            message: "The vault is still being loaded. With many or large notes this can take \
                      some minutes. It opens by itself when that is done."
                .to_string(),
            folder: None,
            is_loading: true,
        };
        lock(&self.problems).insert(vault_name.to_string(), problem);
        number
    }

    pub(crate) fn is_newest_load(&self, vault_name: &str, number: u64) -> bool {
        let newest = lock(&self.newest_loads);
        newest
            .get(vault_name)
            .is_some_and(|load| load.number == number)
    }

    pub(crate) fn is_loading(&self, vault_name: &str) -> bool {
        let problems = lock(&self.problems);
        problems.get(vault_name).is_some_and(|p| p.is_loading)
    }

    /// Whether the vault is being loaded from there, or that has failed with this same
    /// configuration file, as everybody has heard.
    pub(crate) fn is_tried(
        &self,
        vault_name: &str,
        path: &Path,
        config: Option<&FileStamp>,
    ) -> bool {
        let Some(load) = lock(&self.newest_loads).get(vault_name).cloned() else {
            return false;
        };
        let problem = lock(&self.problems).get(vault_name).cloned();
        load.path == path
            && problem.is_some_and(|it| {
                it.is_loading || config.is_some() && load.config.as_ref() == config
            })
    }

    /// Whether it is known why the vault cannot be loaded from another folder than this one.
    pub(crate) fn is_about_other_folder(&self, vault_name: &str, path: &Path) -> bool {
        let problems = lock(&self.problems);
        let problem = problems.get(vault_name);
        problem.is_some_and(|problem| !problem.is_loading && problem.path != path)
    }

    /// The vaults that are not served.
    pub(crate) fn names(&self) -> Vec<String> {
        lock(&self.problems).keys().cloned().collect()
    }

    /// Whether there was a problem.
    pub(crate) fn clear(&self, vault_name: &str) -> bool {
        lock(&self.problems).remove(vault_name).is_some()
    }

    pub(crate) fn message(&self, vault_name: &str) -> Option<String> {
        Some(lock(&self.problems).get(vault_name)?.message.clone())
    }

    /// The vaults that wait for their folder.
    pub(crate) fn waiting(&self) -> Vec<String> {
        let problems = lock(&self.problems);
        let waiting = problems.iter().filter(|(_, p)| p.folder.is_some());
        waiting.map(|(name, _)| name.clone()).collect()
    }

    /// Whether the folder of a vault that is not served may be usable now.
    pub(crate) async fn is_over(&self, vault_name: &str, path: &Path) -> bool {
        let problem = lock(&self.problems).get(vault_name).cloned();
        let Some(problem) = problem.and_then(|problem| problem.folder) else {
            return false;
        };
        let folder = path.to_path_buf();
        let check = move || problem.is_over(&folder);
        self.check(vault_name, path, check).await.is_ok()
    }

    /// Whether the folder of a vault that is served is still there. Do not hold a lock
    /// meanwhile: a drive can take long to answer.
    pub(crate) async fn check_served(
        &self,
        vault_name: &str,
        root: &Path,
        cache: &Arc<VaultCache>,
    ) -> Result<(), FolderProblem> {
        let (name, folder, cache) = (vault_name.to_string(), root.to_path_buf(), cache.clone());
        let check = move || check_indexed_vault_folder(&folder, &name, &cache);
        self.check(vault_name, root, check).await
    }

    /// [`Self::check_served`] for what does not need to list the folder, such as to write a
    /// note: the user may be allowed only to use the files in it.
    pub(crate) async fn check_there(
        &self,
        vault_name: &str,
        root: &Path,
        cache: &Arc<VaultCache>,
    ) -> Result<(), FolderProblem> {
        let mut checked = self.check_served(vault_name, root, cache).await;
        if matches!(&checked, Err(problem) if matches!(problem.kind, Kind::NotAllowed(_))) {
            // It can be the answer for `is_usable`, which does not know the notes.
            checked = self.check_served(vault_name, root, cache).await;
        }
        match checked {
            Err(problem) if matches!(problem.kind, Kind::NotListed(_)) => Ok(()),
            checked => checked,
        }
    }

    /// Whether the tasks of a vault that is served may use its folder now. Their file access
    /// is on the threads that serve requests, so a drive that hangs would block those.
    pub(crate) async fn is_usable(&self, vault_name: &str, root: &Path) -> bool {
        let folder = root.to_path_buf();
        let check = move || check_vault_folder(&folder);
        self.check(vault_name, root, check).await.is_ok()
    }

    /// The problem if the last check of a folder has not been answered in time. This does not
    /// wait and starts no check.
    pub(crate) fn no_answer(&self, vault_name: &str, root: &Path) -> Option<FolderProblem> {
        let running = lock(&self.checks).get(vault_name).cloned()?;
        let is_late = running.started.elapsed() >= self.answer_time();
        (is_late && running.is_waiting() && running.path == root)
            .then(|| problem(root, Kind::NoAnswer))
    }

    /// `error`, or the problem of the folder that explains it.
    pub(crate) async fn explain(
        &self,
        vault_name: &str,
        path: &Path,
        error: anyhow::Error,
    ) -> anyhow::Error {
        if folder_problem(&error).is_some() {
            return error;
        }
        let folder = path.to_path_buf();
        let check = move || check_vault_folder(&folder);
        let checked = self.check(vault_name, path, check).await;
        checked.err().map_or(error, anyhow::Error::from)
    }

    /// Run `check` in time. While one for the same folder still waits for the drive, no other
    /// is started: each would keep a thread.
    pub(crate) async fn check(
        &self,
        vault_name: &str,
        path: &Path,
        check: impl FnOnce() -> Result<(), FolderProblem> + Send + 'static,
    ) -> Result<(), FolderProblem> {
        let mut running = {
            let mut checks = lock(&self.checks);
            let running = checks.get(vault_name).cloned();
            running
                .filter(|running| running.path == path && running.is_waiting())
                .unwrap_or_else(|| {
                    let (sender, answer) = watch::channel(None);
                    thread::spawn(move || sender.send(Some(check())));
                    let started = Instant::now();
                    let path = path.to_path_buf();
                    let running = RunningCheck {
                        path,
                        started,
                        answer,
                    };
                    checks.insert(vault_name.to_string(), running.clone());
                    running
                })
        };
        let end = running.started + self.answer_time();
        match timeout_at(end, running.answer.wait_for(Option::is_some)).await {
            Ok(Ok(answer)) => answer
                .clone()
                .unwrap_or_else(|| Err(problem(path, Kind::CheckFailed))),
            Ok(Err(_)) => Err(problem(path, Kind::CheckFailed)),
            Err(_) => Err(problem(path, Kind::NoAnswer)),
        }
    }

    /// As if a check of the folder had started `ago`, with this answer until now.
    #[cfg(test)]
    pub(crate) fn has_check(
        &self,
        vault_name: &str,
        path: &Path,
        ago: Duration,
        answer: Option<Result<(), FolderProblem>>,
    ) -> watch::Sender<Option<Result<(), FolderProblem>>> {
        let (sender, answer) = watch::channel(answer);
        let running = RunningCheck {
            path: path.to_path_buf(),
            started: Instant::now() - ago,
            answer,
        };
        lock(&self.checks).insert(vault_name.to_string(), running);
        sender
    }

    #[cfg(not(test))]
    fn answer_time(&self) -> Duration {
        ANSWER_TIME
    }

    #[cfg(test)]
    fn answer_time(&self) -> Duration {
        self.answer_time.unwrap_or(ANSWER_TIME)
    }

    /// To be called when a vault is loaded, before it is served.
    pub(crate) fn hold_deletions(&self, vault_name: &str, held: HeldDeletions) {
        lock(&self.held_deletions).insert(vault_name.to_string(), held);
    }

    /// Which missing files the commits of a vault leave out for now.
    pub(crate) fn held_deletions(&self, vault_name: &str) -> HeldDeletions {
        let held = lock(&self.held_deletions).get(vault_name).cloned();
        held.unwrap_or_default()
    }

    /// To be called when a vault is not served anymore. Its folder can be another one, or
    /// incomplete, when it is loaded again.
    pub(crate) fn forget_held_deletions(&self, vault_name: &str) {
        lock(&self.held_deletions).remove(vault_name);
    }
}

fn folder_problem(error: &anyhow::Error) -> Option<&FolderProblem> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<FolderProblem>())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_needs_a_folder_that_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        assert_eq!(check_vault_folder(dir.path()), Ok(()));
        for (path, text) in [
            (dir.path().join("missing"), "does not exist"),
            (file.join("below"), "does not exist"),
            (file, "is not a folder"),
        ] {
            let problem = check_vault_folder(&path).unwrap_err().to_string();
            assert!(problem.contains(text), "{problem}");
            assert!(problem.contains(path.to_str().unwrap()), "{problem}");
        }
    }

    /// Loading takes a while, so it is not tried again without a reason.
    #[tokio::test]
    async fn an_emptied_folder_is_waited_for_until_a_note_is_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let problems = VaultProblems::default();
        problems.record(
            "work",
            dir.path(),
            &problem(dir.path(), Kind::Emptied).into(),
        );
        assert_eq!(problems.waiting(), ["work"]);
        fs::write(dir.path().join(".DS_Store"), "").unwrap();
        assert!(!problems.is_over("work", dir.path()).await);
        // The registration may have another path meanwhile, of a vault without notes.
        let other = tempfile::tempdir().unwrap();
        assert!(problems.is_over("work", other.path()).await);
        assert!(!problems.is_over("work", &dir.path().join("missing")).await);

        // What the message of the problem advises for an empty vault.
        let message = problems.message("work").unwrap();
        assert!(message.contains("on purpose, create a folder named .notesmith"));
        let settings = dir.path().join(".notesmith");
        fs::create_dir(&settings).unwrap();
        assert!(problems.is_over("work", dir.path()).await);
        fs::remove_dir(&settings).unwrap();
        assert!(!problems.is_over("work", dir.path()).await);

        fs::write(dir.path().join("Note.md"), "").unwrap();
        assert!(problems.is_over("work", dir.path()).await);
        assert!(!problems.is_over("unknown", dir.path()).await);
    }

    #[tokio::test]
    async fn a_check_that_panics_does_not_say_that_the_folder_is_there() {
        let path = Path::new("/vault");
        let answer = in_time(path, ANSWER_TIME, || panic!("for the test"));
        assert_eq!(answer.unwrap_err().kind, Kind::CheckFailed);
        let problems = VaultProblems::default();
        let check = || panic!("for the test");
        let answer = problems.check("work", path, check).await;
        assert_eq!(answer.unwrap_err().kind, Kind::CheckFailed);
    }

    /// To find any note can mean to walk through many other files.
    #[test]
    fn a_note_of_the_index_is_looked_for_first() {
        let cache = VaultCache::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        // The search for any note does not look at such a name.
        let (id, path) = (
            notesmith_core::VaultName::new("work"),
            notesmith_core::VaultPath::new("known.txt"),
        );
        let note = notesmith_vault::parse_note(&id, &path, "# A");
        cache.reindex("work", &[note]).unwrap();
        fs::write(dir.path().join("known.txt"), "").unwrap();
        assert!(unreadable_if_emptied(dir.path()).is_some());
        let check = check_indexed_vault_folder(dir.path(), "work", &cache);
        assert_eq!(check, Ok(()));
    }

    #[test]
    fn notes_below_a_folder_that_cannot_be_read_can_still_be_there() {
        let cache = VaultCache::open_in_memory().unwrap();
        let id = notesmith_core::VaultName::new("work");
        let path = notesmith_core::VaultPath::new("a/n.md");
        cache
            .reindex("work", &[notesmith_vault::parse_note(&id, &path, "# A")])
            .unwrap();
        let has = |path: &str| has_note_below(&cache, "work", &[path.to_string()]);
        assert!(has("") && has("a") && has("a/n.md"));
        // Such a folder is at the root of a drive.
        assert!(!has("lost+found") && !has("a/n"));
        assert!(!has_note_below(&cache, "work", &[]));
    }

    #[cfg(unix)]
    #[test]
    fn a_vault_is_not_emptied_if_its_notes_cannot_be_read_now() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let set_mode = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        set_mode(dir.path(), 0o755);
        let cache = VaultCache::open_in_memory().unwrap();
        let id = notesmith_core::VaultName::new("work");
        let path = notesmith_core::VaultPath::new("a/n.md");
        cache
            .reindex("work", &[notesmith_vault::parse_note(&id, &path, "# A")])
            .unwrap();
        for (name, is_there) in [("other", false), ("a", true)] {
            let folder = dir.path().join(name);
            fs::create_dir(&folder).unwrap();
            set_mode(&folder, 0);
            let (listed, checked) = as_somebody_else(|| {
                let listed = fs::read_dir(&folder).map(drop);
                let checked = check_indexed_vault_folder(dir.path(), "work", &cache);
                (listed, checked)
            });
            set_mode(&folder, 0o755);
            fs::remove_dir(&folder).unwrap();
            if listed.is_ok() {
                eprintln!("NOT TESTED: no folder that this user cannot read");
                return;
            }
            assert_eq!(checked.is_ok(), is_there, "{name}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_that_cannot_be_listed_is_there_if_a_known_file_is() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let set_mode = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        set_mode(dir.path(), 0o755);
        let root = dir.path().join("vault");
        fs::create_dir(&root).unwrap();
        let cache = Arc::new(VaultCache::open_in_memory().unwrap());
        let id = notesmith_core::VaultName::new("work");
        let notes = ["gone.md", "n.md", "other.md"].map(|path| {
            notesmith_vault::parse_note(&id, &notesmith_core::VaultPath::new(path), "# A")
        });
        cache.reindex("work", &notes).unwrap();
        for (file, mode, is_there) in [
            ("n.md", 0o311, true),
            ("other.md", 0o311, true),
            (".notesmith", 0o311, true),
            // Nothing in it can be looked at.
            ("n.md", 0, false),
            // The place of a drive can look like that, too.
            (".DS_Store", 0o311, false),
        ] {
            fs::write(root.join(file), "").unwrap();
            set_mode(&root, mode);
            let checked = as_somebody_else(|| {
                (
                    fs::read_dir(&root).map(drop),
                    check_indexed_vault_folder(&root, "work", &cache),
                )
            });
            set_mode(&root, 0o755);
            fs::remove_file(root.join(file)).unwrap();
            let (listed, checked) = checked;
            assert!(listed.is_err());
            // Who needs the list does not take it for good in any case.
            let problem = checked.unwrap_err();
            assert_eq!(
                matches!(problem.kind, Kind::NotListed(_)),
                is_there,
                "{file} {mode:o}"
            );
            assert!(problem.to_string().contains("cannot be read"), "{problem}");

            let problems = VaultProblems::default();
            let sender = problems.has_check("work", &root, Duration::ZERO, None);
            let there = problems.check_there("work", &root, &cache);
            let answer = async { sender.send(Some(Err(problem))).unwrap() };
            // The folder can be listed by now, and is emptied. So only the answer counts.
            let (there, ()) = tokio::join!(biased; there, answer);
            assert_eq!(there.is_ok(), is_there, "{file} {mode:o}");
        }
        // The answer can be one that was asked for without the notes of the index.
        fs::write(root.join("n.md"), "").unwrap();
        let problems = VaultProblems::default();
        let sender = problems.has_check("work", &root, Duration::ZERO, None);
        let there = problems.check_there("work", &root, &cache);
        let answer = async {
            let refused = problem(&root, Kind::NotAllowed("refused".to_string()));
            sender.send(Some(Err(refused))).unwrap();
        };
        let (there, ()) = tokio::join!(biased; there, answer);
        assert_eq!(there, Ok(()));

        // Only a refusal is one.
        let circle = dir.path().join("circle");
        std::os::unix::fs::symlink(&circle, &circle).unwrap();
        let failed = check_vault_folder(&circle).unwrap_err();
        assert!(matches!(failed.kind, Kind::Unreadable(_)), "{failed}");
        // Another error is one of the drive.
        let problems = VaultProblems::default();
        let sender = problems.has_check("work", &root, Duration::ZERO, None);
        let there = problems.check_there("work", &root, &cache);
        let failed = problem(&root, Kind::Unreadable("I/O error".to_string()));
        let answer = async { sender.send(Some(Err(failed.clone()))).unwrap() };
        let (there, ()) = tokio::join!(biased; there, answer);
        assert_eq!(there, Err(failed));
    }

    /// Root may read every folder. This runs `look` in a thread that goes on as another user.
    #[cfg(unix)]
    fn as_somebody_else<T: Send>(look: impl FnOnce() -> T + Send) -> T {
        let look = || {
            #[cfg(target_os = "linux")]
            // SAFETY: it changes nothing but what this thread may do with files.
            unsafe {
                if libc::geteuid() == 0 {
                    libc::setfsuid(65534);
                }
            }
            look()
        };
        thread::scope(|scope| scope.spawn(look).join().unwrap())
    }

    #[tokio::test]
    async fn a_check_does_not_take_the_answer_of_an_earlier_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let problems = VaultProblems::default();
        let earlier = |path: &Path, answer| problems.has_check("work", path, ANSWER_TIME, answer);

        // It is over, but its thread is not yet.
        let _sender = earlier(path, Some(Err(problem(path, Kind::Missing))));
        assert!(problems.no_answer("work", path).is_none());
        assert!(problems.is_usable("work", path).await);

        // It still waits, for the folder that the vault had before.
        let _sender = earlier(&path.join("before"), None);
        assert!(problems.no_answer("work", path).is_none());
        assert!(problems.is_usable("work", path).await);

        let _sender = problems.has_check("work", path, Duration::ZERO, None);
        assert!(
            problems.no_answer("work", path).is_none(),
            "it has just begun"
        );
        let _sender = earlier(path, None);
        assert!(problems.no_answer("work", path).is_some());
        assert!(!problems.is_usable("work", path).await);
    }

    #[test]
    fn a_folder_is_emptied_only_if_the_index_has_notes() {
        let cache = VaultCache::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let check = || check_indexed_vault_folder(root, "work", &cache);
        assert_eq!(check(), Ok(()));

        let id = notesmith_core::VaultName::new("work");
        let path = notesmith_core::VaultPath::new("a.md");
        let note = notesmith_vault::parse_note(&id, &path, "# A");
        cache.reindex("work", &[note]).unwrap();
        // It is not asked for with the connection of the vault, which can be in use for long.
        let in_use = cache.connection();
        assert_eq!(check().unwrap_err().kind, Kind::Emptied);
        assert_eq!(check_indexed_vault_folder(root, "other", &cache), Ok(()));
        drop(in_use);

        // What systems and programs leave behind.
        fs::write(root.join(".DS_Store"), "").unwrap();
        fs::create_dir_all(root.join("folder/.obsidian")).unwrap();
        fs::write(root.join("folder/.obsidian/a.md"), "").unwrap();
        assert_eq!(check().unwrap_err().kind, Kind::Emptied);

        fs::write(root.join("folder/b.MD"), "").unwrap();
        assert_eq!(check(), Ok(()));
        fs::remove_file(root.join("folder/b.MD")).unwrap();
        fs::create_dir(root.join(".notesmith")).unwrap();
        assert_eq!(check(), Ok(()));
    }

    #[tokio::test]
    async fn a_drive_that_hangs_holds_up_only_its_own_vault() {
        let dir = tempfile::tempdir().unwrap();
        let mut problems = VaultProblems::default();
        problems.answer_time = Some(Duration::from_millis(300));
        let (release, hang) = mpsc::channel::<()>();
        let check = move || {
            hang.recv().unwrap();
            Ok(())
        };
        let path = dir.path();
        let began = std::time::Instant::now();
        let stuck = problems.check("stuck", path, check).await;
        assert!(began.elapsed() < Duration::from_secs(10));
        assert_eq!(stuck.unwrap_err().kind, Kind::NoAnswer);

        assert!(problems.no_answer("stuck", path).is_some());
        assert!(problems.no_answer("other", path).is_none());

        // The next ones do not wait again, and start no other thread.
        for _ in 0..50 {
            let check = || panic!("a second check was started");
            let again = problems.check("stuck", path, check);
            // It has the answer at once, or never.
            let again = tokio::time::timeout(Duration::ZERO, again).await;
            assert_eq!(again.unwrap().unwrap_err().kind, Kind::NoAnswer);
        }
        // The same, for checks that are answered, however busy this computer is.
        let patient = VaultProblems {
            answer_time: None,
            ..problems.clone()
        };
        assert_eq!(patient.check("other", path, || Ok(())).await, Ok(()));

        release.send(()).unwrap();
        let ended = async {
            while lock(&problems.checks)["stuck"].answer.has_changed().is_ok() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let ended = tokio::time::timeout(Duration::from_secs(60), ended).await;
        ended.expect("the check does not end");
        assert!(problems.no_answer("stuck", path).is_none());
        let missing = path.join("missing");
        let check = move || check_vault_folder(&missing);
        let next = patient.check("stuck", path, check).await;
        assert_eq!(next.unwrap_err().kind, Kind::Missing);
    }

    #[test]
    fn a_folder_has_limited_time_to_answer() {
        let path = Path::new("/drive");
        let (_keep, hang) = mpsc::channel::<()>();
        let wait = move || {
            let _ = hang.recv();
            Ok(())
        };
        let answer = in_time(path, Duration::from_millis(50), wait);
        assert_eq!(answer.unwrap_err().kind, Kind::NoAnswer);
        assert_eq!(in_time(path, ANSWER_TIME, || Ok(())), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_without_permission_is_a_problem() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let set_mode = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        set_mode(dir.path(), 0o755);
        let folder = dir.path().join("closed");
        fs::create_dir(&folder).unwrap();
        // It can be looked at, but not into.
        set_mode(&folder, 0o000);
        let (metadata, listed, checked) = as_somebody_else(|| {
            let listed = fs::read_dir(&folder).map(drop);
            (fs::metadata(&folder), listed, check_vault_folder(&folder))
        });
        set_mode(&folder, 0o700);
        if metadata.is_err() || listed.is_ok() {
            eprintln!("NOT TESTED: no folder that this user can see and not read");
            return;
        }
        let problem = checked.unwrap_err().to_string();
        assert!(problem.contains("cannot be read"), "{problem}");
    }

    #[tokio::test]
    async fn large_vaults_wait_for_each_other_and_small_ones_do_not() {
        let loads = Loads::default();
        let first = loads.memory(LARGE_VAULT).await;
        let _second = loads.memory(LARGE_VAULT).await;
        let mut third = std::pin::pin!(loads.memory(LARGE_VAULT));
        let waits = Duration::from_millis(200);
        assert!(tokio::time::timeout(waits, &mut third).await.is_err());
        let small = tokio::time::timeout(waits, loads.memory(LARGE_VAULT - 1)).await;
        assert!(small.is_ok());
        drop(first);
        assert!(tokio::time::timeout(waits, third).await.is_ok());
    }

    #[tokio::test]
    async fn many_small_vaults_wait_for_each_other_by_what_they_have_together() {
        let loads = Loads::default();
        let waits = Duration::from_millis(200);
        let first = loads.memory(LARGE_VAULT - 1).await;
        let _second = loads.memory(LARGE_VAULT - 1).await;
        assert!(tokio::time::timeout(waits, loads.memory(1)).await.is_err());
        drop(first);
        for _ in 0..8 {
            let tiny = tokio::time::timeout(waits, loads.memory(1)).await;
            std::mem::forget(tiny.unwrap());
        }
        assert!(tokio::time::timeout(waits, loads.memory(1)).await.is_err());
    }
}
