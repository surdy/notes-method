use std::{
    collections::{BTreeSet, HashMap},
    ffi::CString,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};

use anyhow::Context;
use notesmith_config::{VaultConfig, migration};
use notesmith_core::VaultPath;
use notesmith_vault::{FileStamp, can_be_other_file};
use notify::{
    Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{CreateKind, ModifyKind, RemoveKind},
};
use tokio::{
    sync::{OwnedMutexGuard, mpsc, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};

use crate::changed_folders::{Changed, Follower, in_place, real_path};
use crate::events::{ConfigDetail, EventType, VaultEvent};
use crate::server::{AppState, SharedAppState, VaultState};
use crate::vault_files::VaultFiles;
use crate::vault_folder::check_indexed_vault_folder;

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(300);
/// Somebody who writes all the time must not hold up everything else.
const LONGEST_WAIT: Duration = Duration::from_secs(2);
/// How long the watcher waits before it tries again what failed. Each time takes twice as long.
const FIRST_PAUSE: Duration = Duration::from_millis(500);
/// Then it goes on at this pace, for as long as something is left to do.
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// What fails for a shorter time is not worth a warning.
const LONGEST_SILENCE: Duration = Duration::from_secs(60);
const CANARY_INTERVAL: Duration = Duration::from_secs(300);
const NETWORK_DRIVE_MESSAGE: &str = "Network drive detected — updates may take up to 30s";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatcherHealth {
    Healthy = 0,
    Degraded = 1,
    Polling = 2,
}

impl WatcherHealth {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Degraded => "degraded",
            Self::Polling => "polling",
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Degraded,
            2 => Self::Polling,
            _ => Self::Healthy,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WatcherState {
    health: Arc<AtomicU8>,
    message: Arc<Mutex<Option<String>>>,
    turn: Arc<tokio::sync::Mutex<()>>,
    /// Whether another vault has the name and the indexes of this one now.
    is_replaced: Arc<Mutex<bool>>,
    /// The files of the notes as they were just before they were read for the first time, until
    /// they were compared with the disk once.
    at_load: Arc<Mutex<Option<Stamps>>>,
}

type Stamps = Arc<HashMap<String, FileStamp>>;

impl WatcherState {
    pub fn new() -> Self {
        Self {
            health: Arc::new(AtomicU8::new(WatcherHealth::Healthy as u8)),
            message: Arc::new(Mutex::new(None)),
            turn: Arc::default(),
            is_replaced: Arc::default(),
            at_load: Arc::default(),
        }
    }

    pub(crate) fn loaded_from(stamps: HashMap<String, FileStamp>) -> Self {
        let state = Self::new();
        state.set_at_load(Some(Arc::new(stamps)));
        state
    }

    pub(crate) fn at_load(&self) -> Option<Stamps> {
        self.at_load
            .lock()
            .expect("watcher state mutex poisoned")
            .clone()
    }

    fn set_at_load(&self, stamps: Option<Stamps>) {
        *self.at_load.lock().expect("watcher state mutex poisoned") = stamps;
    }

    /// Whether both are of the same vault, and not of one that was loaded anew.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.turn, &other.turn)
    }

    /// To be kept while the indexes are changed. An error if they belong to another vault now.
    pub(crate) fn writing(&self) -> anyhow::Result<MutexGuard<'_, bool>> {
        let is_replaced = self.is_replaced.lock();
        let is_replaced = is_replaced.unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(!*is_replaced, "the vault was replaced by another one");
        Ok(is_replaced)
    }

    /// Waits until the change of the indexes that is under way is over. After that there is
    /// none, also not by who has its turn for long because of a drive that hangs.
    pub(crate) async fn set_replaced(&self, value: bool) {
        let is_replaced = self.is_replaced.clone();
        let set = move || {
            let guard = is_replaced.lock();
            *guard.unwrap_or_else(std::sync::PoisonError::into_inner) = value;
        };
        let _ = tokio::task::spawn_blocking(set).await;
    }

    /// Lets one at a time bring the vault's indexes in line with whole folders.
    pub(crate) async fn turn(&self) -> OwnedMutexGuard<()> {
        self.turn.clone().lock_owned().await
    }

    pub fn health(&self) -> WatcherHealth {
        WatcherHealth::from_u8(self.health.load(Ordering::Relaxed))
    }

    pub fn message(&self) -> Option<String> {
        self.message
            .lock()
            .expect("watcher state mutex poisoned")
            .clone()
    }

    pub fn set_health(&self, health: WatcherHealth, message: Option<String>) {
        self.health.store(health as u8, Ordering::Relaxed);
        *self.message.lock().expect("watcher state mutex poisoned") = message;
    }
}

impl Default for WatcherState {
    fn default() -> Self {
        Self::new()
    }
}

pub struct VaultWatcher {
    _watcher: RecommendedWatcher,
    _task: JoinHandle<()>,
    _canary_task: Option<JoinHandle<()>>,
    pub state: WatcherState,
}

impl Drop for VaultWatcher {
    fn drop(&mut self) {
        self._task.abort();
        if let Some(canary_task) = self._canary_task.take() {
            canary_task.abort();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangeAction {
    Upsert,
    Delete,
}

/// A change of the settings that is still to be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConfigChange {
    action: ChangeAction,
    /// The clients know that the file cannot be read, and hear of it only once.
    is_error_told: bool,
}

impl From<ChangeAction> for ConfigChange {
    fn from(action: ChangeAction) -> Self {
        Self {
            action,
            is_error_told: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WatchTarget {
    Note,
    Config(ConfigKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ConfigKey {
    Sidebar,
    Vault,
}

impl ConfigKey {
    fn as_str(self) -> &'static str {
        match self {
            ConfigKey::Sidebar => "sidebar",
            ConfigKey::Vault => "vault",
        }
    }

    fn relative_path(self) -> &'static str {
        match self {
            ConfigKey::Sidebar => ".notesmith/sidebar.yaml",
            ConfigKey::Vault => ".notesmith/vault.toml",
        }
    }
}

pub(crate) fn classify_path(root: &Path, path: &Path) -> Option<WatchTarget> {
    let relative = path.strip_prefix(root).ok()?;
    let notesmith_dir = Path::new(".notesmith");

    if relative.starts_with(notesmith_dir) {
        let after = relative.strip_prefix(notesmith_dir).ok()?;
        if after == Path::new("sidebar.yaml") {
            return Some(WatchTarget::Config(ConfigKey::Sidebar));
        }
        if after == Path::new("vault.toml") {
            return Some(WatchTarget::Config(ConfigKey::Vault));
        }
        return None;
    }

    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        // Files in `.git`, for example, are no notes for the engine either.
        && VaultPath::new(relative.to_string_lossy()).resolve(root).is_ok()
    {
        return Some(WatchTarget::Note);
    }

    None
}

pub async fn watch_all_vaults(state: SharedAppState) -> anyhow::Result<Vec<VaultWatcher>> {
    log_watch_limits();
    let vault_names = {
        let state = state.read().await;
        state.vaults.keys().cloned().collect::<Vec<_>>()
    };

    let mut watchers = Vec::with_capacity(vault_names.len());
    for vault_name in vault_names {
        watchers.push(watch_vault(state.clone(), vault_name).await?);
    }
    Ok(watchers)
}

pub async fn watch_vault(
    state: SharedAppState,
    vault_name: String,
) -> anyhow::Result<VaultWatcher> {
    let (root, files) = {
        let state = state.read().await;
        let vault = state.vaults.get(&vault_name);
        let vault = vault.with_context(|| format!("vault not found: {vault_name}"))?;
        (vault.root.clone(), vault.files.clone())
    };
    let opened = OpenedFolder::open(&root, files).await?;
    let app = state.read().await;
    let vault = app.vaults.get(&vault_name);
    let vault = vault.with_context(|| format!("vault not found: {vault_name}"))?;
    Ok(opened.follow(&state, &app, &vault_name, vault))
}

/// The folder of a vault, of whose changes the system tells from now on.
pub(crate) struct OpenedFolder {
    root: PathBuf,
    /// Hears of the changes too, so the vault is to have these.
    pub files: Arc<VaultFiles>,
    is_on_network: bool,
    watcher: RecommendedWatcher,
    sender: mpsc::UnboundedSender<Heard>,
    receiver: mpsc::UnboundedReceiver<Heard>,
}

impl OpenedFolder {
    /// Looks at each folder in it. Whoever calls this must not hold a lock that others need, as
    /// that takes as long as the drive does.
    pub async fn open(root: &Path, files: Arc<VaultFiles>) -> anyhow::Result<Self> {
        let root = root.to_path_buf();
        tokio::task::spawn_blocking(move || Self::open_now(&root, files)).await?
    }

    fn open_now(root: &Path, files: Arc<VaultFiles>) -> anyhow::Result<Self> {
        log_watch_limits();
        let root = real_path(root);
        let (sender, receiver) = mpsc::unbounded_channel();
        let changed = sender.clone();
        let (changed_files, watched_root) = (files.clone(), root.clone());
        let mut watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                if can_change_list(&watched_root, &event) {
                    changed_files.mark_old();
                }
                // Linux also tells of every file that is only opened. If those counted, nothing
                // would be updated for as long as somebody reads the vault.
                if event.as_ref().is_ok_and(is_change) {
                    let _ = changed.send(Heard::Disk(event));
                }
            },
            notify::Config::default(),
        )?;
        #[cfg(test)]
        crate::changed_folders::hanging::ask("watch", &root);
        watcher.watch(&root, RecursiveMode::Recursive)?;
        // It can be from before the watcher was there.
        files.mark_old();
        Ok(Self {
            is_on_network: is_network_mount(&root),
            root,
            files,
            watcher,
            sender,
            receiver,
        })
    }

    /// Keeps the indexes of this vault, which is in `app`, in line with the folder.
    pub fn follow(
        self,
        state: &SharedAppState,
        app: &AppState,
        vault_name: &str,
        vault: &VaultState,
    ) -> VaultWatcher {
        let Self {
            root,
            files,
            is_on_network,
            watcher,
            sender,
            receiver,
        } = self;
        let watcher_state = vault.watcher_state.clone();
        if is_on_network {
            tracing::warn!(
                "vault {vault_name} is on a network filesystem; watcher status set to polling"
            );
            watcher_state.set_health(
                WatcherHealth::Polling,
                Some(NETWORK_DRIVE_MESSAGE.to_string()),
            );
        } else {
            watcher_state.set_health(WatcherHealth::Healthy, None);
        }
        // Agents and jobs of the daemon can be slow to tell the cache what they wrote, and the
        // disk may have something newer by then. So such a note is compared like one that changed
        // on the disk.
        vault.cache.on_touch(move |path| {
            let _ = sender.send(Heard::Cache(path.to_string()));
        });
        let name = vault_name.to_string();
        let following = follow_folder(
            state.clone(),
            name.clone(),
            root,
            files,
            watcher_state.clone(),
            receiver,
        );
        let canary_task = spawn_canary_check(
            state.clone(),
            name,
            watcher_state.clone(),
            app.shutdown_rx.clone(),
        );
        VaultWatcher {
            _watcher: watcher,
            _task: tokio::spawn(following),
            _canary_task: Some(canary_task),
            state: watcher_state,
        }
    }
}

async fn follow_folder(
    state: SharedAppState,
    vault_name: String,
    root: PathBuf,
    files: Arc<VaultFiles>,
    watcher_state: WatcherState,
    mut receiver: mpsc::UnboundedReceiver<Heard>,
) {
    // What changed after the vault was read and before the watcher was there.
    let mut failing = Failing::default();
    let missed = follow_missed(&state, &vault_name, &watcher_state).await;
    if let Err(error) = missed {
        failing.failed(&vault_name, &error);
    }

    let mut pending = Pending::default();
    loop {
        let heard = match failing.pause() {
            Some(pause) => timeout(pause, receiver.recv()).await,
            None => Ok(receiver.recv().await),
        };
        match heard {
            Ok(Some(heard)) => {
                pending.hear(&root, heard);
                failing.retries = 0;
            }
            Ok(None) => break,
            // Nobody said anything, so what failed is tried again.
            Err(_) => {}
        }

        let until = Instant::now() + LONGEST_WAIT;
        while Instant::now() < until {
            match timeout(DEBOUNCE_WINDOW, receiver.recv()).await {
                Ok(Some(heard)) => pending.hear(&root, heard),
                _ => break,
            }
        }

        if !pending.folders.is_empty() {
            // The system tells nothing of what was put into a new folder at once, before it was
            // watched. So the list may have been read too early.
            files.mark_old();
        }
        let mut followed = Ok(());
        if watcher_state.at_load().is_some() {
            followed = follow_missed(&state, &vault_name, &watcher_state).await;
        }
        if followed.is_ok() {
            followed = process_pending(&state, &vault_name, &root, &mut pending).await;
        }
        match followed {
            // Also if the vault is not loaded any more. Then nothing is tried again.
            Ok(()) => failing.is_over(&vault_name),
            Err(error) => failing.failed(&vault_name, &error),
        }
    }
}

/// Since when the watcher cannot bring the indexes in line with the disk, if that is so.
#[derive(Default)]
struct Failing {
    since: Option<Instant>,
    /// Since somebody last said something.
    retries: u32,
    is_told: bool,
}

impl Failing {
    /// How long to wait for news before the next try, or `None` if nothing is left to do.
    fn pause(&self) -> Option<Duration> {
        self.since?;
        // More doublings than that are beyond the longest pause anyway.
        Some((FIRST_PAUSE * 2u32.pow(self.retries.min(10))).min(LONGEST_PAUSE))
    }

    fn failed(&mut self, vault_name: &str, error: &anyhow::Error) {
        // The first failure is followed by the first pause.
        self.retries = match self.since {
            Some(_) => self.retries.saturating_add(1),
            None => 0,
        };
        let since = *self.since.get_or_insert_with(Instant::now);
        if !self.is_told && since.elapsed() >= LONGEST_SILENCE {
            // Once, and not with each try.
            self.is_told = true;
            tracing::warn!(
                "the indexes of {vault_name} cannot be updated; trying again until it works: {error:#}"
            );
        } else {
            tracing::debug!("watcher update failed for {vault_name}: {error:#}");
        }
    }

    fn is_over(&mut self, vault_name: &str) {
        if self.is_told {
            tracing::info!("the updates of the indexes of {vault_name} are not failing any more");
        }
        *self = Self::default();
    }
}

fn spawn_canary_check(
    state: SharedAppState,
    vault_name: String,
    watcher_state: WatcherState,
    mut shutdown_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(CANARY_INTERVAL);
        interval.tick().await;

        loop {
            tokio::select! {
                _ = interval.tick() => {
                    if !vault_exists(&state, &vault_name).await {
                        break;
                    }

                    if let Err(error) = run_canary_check_once(&state, &vault_name, &watcher_state).await {
                        tracing::warn!("canary check failed for {vault_name}: {error}");
                    }
                }
                changed = shutdown_rx.changed() => match changed {
                    Ok(()) if *shutdown_rx.borrow() => break,
                    Ok(()) => {}
                    Err(_) => break,
                }
            }
        }
    })
}

async fn run_canary_check_once(
    state: &SharedAppState,
    vault_name: &str,
    watcher_state: &WatcherState,
) -> anyhow::Result<()> {
    // First, because it does not need the drive.
    if let Err(error) = fit_groups(state, vault_name).await {
        tracing::warn!("cannot check the groups of the tasks of {vault_name}: {error:#}");
    }
    // In time, as a drive that hangs would keep the comparison and its turn.
    check_folder(state, vault_name).await?;
    // By name: after a rename there are as many notes as before.
    let Some((follower, missed)) = find_missed(state, vault_name).await? else {
        return Ok(());
    };
    let diff = missed.notes.len() + missed.others.len();

    tracing::warn!(
        "canary check for {vault_name}: {diff} files are only on the disk or only in the cache; triggering rescan"
    );

    let previous_health = watcher_state.health();
    let previous_message = watcher_state.message();
    watcher_state.set_health(
        WatcherHealth::Degraded,
        Some(format!("Detected {diff} missed changes, resyncing…")),
    );

    let whole_vault = Changed {
        folders: [String::new()].into(),
        ..Changed::default()
    };
    match follower.follow(&whole_vault) {
        Ok(()) => {
            watcher_state.set_health(previous_health, previous_message);
            Ok(())
        }
        Err(error) => {
            watcher_state.set_health(
                WatcherHealth::Degraded,
                Some(format!(
                    "Detected {diff} missed changes; automatic refresh failed"
                )),
            );
            Err(error)
        }
    }
}

/// Another process can have written tasks with the statuses of before the last change of
/// `vault.toml`: `notesmith vault reindex` reads it once, and an older Notesmith does not know them.
async fn fit_groups(state: &SharedAppState, vault_name: &str) -> anyhow::Result<()> {
    let (cache, watcher_state) = {
        let state = state.read().await;
        let Some(vault) = state.vaults.get(vault_name) else {
            return Ok(());
        };
        (vault.cache.clone(), vault.watcher_state.clone())
    };
    in_place(|| {
        let _writing = watcher_state.writing()?;
        cache.fit_groups(vault_name)?;
        Ok(())
    })
}

async fn vault_exists(state: &SharedAppState, vault_name: &str) -> bool {
    state.read().await.vaults.contains_key(vault_name)
}

/// Without its folder, a vault seems to have no notes, and the index would lose them. Such a
/// vault is unloaded by [`crate::config_watcher::follow_vault_folders`].
async fn check_folder(state: &SharedAppState, vault_name: &str) -> anyhow::Result<()> {
    let (root, cache, problems) = {
        let state = state.read().await;
        let vault = state.vaults.get(vault_name);
        let vault = vault.with_context(|| format!("vault not found: {vault_name}"))?;
        (
            vault.root.clone(),
            vault.cache.clone(),
            state.vault_problems.clone(),
        )
    };
    Ok(problems.check_served(vault_name, &root, &cache).await?)
}

#[cfg(target_os = "macos")]
fn is_network_mount(path: &Path) -> bool {
    use std::{ffi::CStr, mem::MaybeUninit};

    let c_path = match CString::new(path.to_string_lossy().as_bytes()) {
        Ok(path) => path,
        Err(_) => return false,
    };

    let mut stat = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs writes the provided buffer on success and does not retain the pointer.
    let result = unsafe { libc::statfs(c_path.as_ptr(), stat.as_mut_ptr()) };
    if result != 0 {
        return false;
    }
    // SAFETY: statfs succeeded, so the structure is initialized.
    let stat = unsafe { stat.assume_init() };
    // SAFETY: f_fstypename is a null-terminated C string provided by the kernel.
    let fs_type = unsafe { CStr::from_ptr(stat.f_fstypename.as_ptr()) };
    matches!(
        fs_type.to_string_lossy().as_ref(),
        "nfs" | "smbfs" | "afpfs" | "webdav" | "cifs"
    )
}

#[cfg(target_os = "linux")]
fn is_network_mount(path: &Path) -> bool {
    use std::mem::MaybeUninit;

    const NFS_SUPER_MAGIC: libc::c_long = 0x6969;
    const SMB_SUPER_MAGIC: libc::c_long = 0x517B;
    const CIFS_MAGIC: libc::c_long = 0xFF53_4D42;
    const SMB2_MAGIC: libc::c_long = 0xFE53_4D42;

    let c_path = match CString::new(path.to_string_lossy().as_bytes()) {
        Ok(path) => path,
        Err(_) => return false,
    };

    let mut stat = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs writes the provided buffer on success and does not retain the pointer.
    let result = unsafe { libc::statfs(c_path.as_ptr(), stat.as_mut_ptr()) };
    if result != 0 {
        return false;
    }
    // SAFETY: statfs succeeded, so the structure is initialized.
    let stat = unsafe { stat.assume_init() };

    matches!(
        stat.f_type,
        NFS_SUPER_MAGIC | SMB_SUPER_MAGIC | CIFS_MAGIC | SMB2_MAGIC
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn is_network_mount(_path: &Path) -> bool {
    false
}

fn log_watch_limits() {
    #[cfg(target_os = "linux")]
    {
        static LOG_ONCE: std::sync::Once = std::sync::Once::new();

        LOG_ONCE.call_once(|| {
            if let Ok(limit) = std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches") {
                let limit = limit.trim();
                tracing::info!("inotify max_user_watches: {limit}");
                if let Ok(num) = limit.parse::<u64>() {
                    if num < 50_000 {
                        tracing::warn!(
                            "inotify watch limit ({num}) is low. Large vaults may miss events. Increase with: echo 524288 | sudo tee /proc/sys/fs/inotify/max_user_watches"
                        );
                    }
                }
            }
        });
    }
}

/// What the system told since the last time.
#[derive(Default)]
struct Pending {
    configs: HashMap<ConfigKey, ConfigChange>,
    /// Relative to the vault. Whether they are there now shows the disk.
    notes: BTreeSet<String>,
    /// Other files that may have come or gone.
    others: BTreeSet<String>,
    /// What can be a folder that was renamed, moved, deleted or that appeared, relative to the
    /// vault. The system does not tell of the notes in it, and not always that it is a folder.
    folders: BTreeSet<String>,
}

/// Why the watcher looks.
enum Heard {
    Disk(notify::Result<Event>),
    /// Somebody else updated or removed this note in the cache.
    Cache(String),
}

impl Pending {
    fn hear(&mut self, root: &Path, heard: Heard) {
        match heard {
            Heard::Disk(event) => self.record(root, event),
            Heard::Cache(path) => {
                self.notes.insert(path);
            }
        }
    }

    fn record(&mut self, root: &Path, event: notify::Result<Event>) {
        let Ok(event) = event else {
            return;
        };
        if event.need_rescan() {
            // Events were lost.
            self.folders.insert(String::new());
            self.configs
                .insert(ConfigKey::Vault, ChangeAction::Upsert.into());
        }
        let Some(action) = classify_event(&event.kind) else {
            return;
        };
        let can_be_folder = matches!(
            event.kind,
            EventKind::Create(CreateKind::Any | CreateKind::Folder | CreateKind::Other)
                | EventKind::Modify(ModifyKind::Name(_))
                | EventKind::Remove(RemoveKind::Any | RemoveKind::Folder | RemoveKind::Other)
        );

        for path in event.paths {
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let relative_path = relative.to_string_lossy().replace('\\', "/");
            match classify_path(root, &path) {
                Some(WatchTarget::Note) => {
                    self.notes.insert(relative_path.clone());
                }
                Some(WatchTarget::Config(key)) => {
                    self.configs.insert(key, action.into());
                }
                None => {}
            }
            let is_reserved = || {
                relative_path
                    .split('/')
                    .any(notesmith_core::is_reserved_folder)
            };
            if can_be_folder && relative_path == ".notesmith" {
                // The system does not tell of what is in it.
                self.configs.insert(ConfigKey::Vault, action.into());
            }
            if is_move(&event.kind) && can_be_other_file(&relative_path) {
                self.others.insert(relative_path.clone());
            }
            if can_be_folder && !is_reserved() {
                self.folders.insert(relative_path);
            }
        }
    }
}

/// Whether a file of the vault may have come, gone or got another name. What is in the folders of
/// Notesmith, Obsidian and git is not in the list, and git changes many files at once.
fn can_change_list(root: &Path, event: &notify::Result<Event>) -> bool {
    let Ok(event) = event else {
        // Nobody knows what was missed.
        return true;
    };
    let is_reserved = |path: &PathBuf| {
        path.strip_prefix(root).is_ok_and(|path| {
            path.iter()
                .any(|name| notesmith_core::is_reserved_folder(&name.to_string_lossy()))
        })
    };
    event.need_rescan()
        || is_move(&event.kind) && (event.paths.is_empty() || !event.paths.iter().all(is_reserved))
}

/// Whether something may have come, gone or got another name.
fn is_move(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    )
}

fn is_change(event: &Event) -> bool {
    event.need_rescan() || classify_event(&event.kind).is_some()
}

fn classify_event(kind: &EventKind) -> Option<ChangeAction> {
    match kind {
        EventKind::Create(_) | EventKind::Modify(_) => Some(ChangeAction::Upsert),
        EventKind::Remove(_) => Some(ChangeAction::Delete),
        _ => None,
    }
}

/// Takes from `pending` what is done. The rest is tried again.
async fn process_pending(
    state: &SharedAppState,
    vault_name: &str,
    root: &Path,
    pending: &mut Pending,
) -> anyhow::Result<()> {
    // Nothing of it holds up the rest. The settings come first, as they say what the notes mean.
    let mut done = Ok(());
    for key in [ConfigKey::Vault, ConfigKey::Sidebar] {
        if let Some(change) = pending.configs.get_mut(&key) {
            match follow_config(state, vault_name, root, key, change).await {
                Ok(()) => _ = pending.configs.remove(&key),
                Err(error) => done = done.and(Err(error)),
            }
        }
    }
    done.and(follow_notes(state, vault_name, pending).await)
}

async fn follow_notes(
    state: &SharedAppState,
    vault_name: &str,
    pending: &mut Pending,
) -> anyhow::Result<()> {
    if pending.notes.is_empty() && pending.others.is_empty() && pending.folders.is_empty() {
        return Ok(());
    }
    let Some(follower) = Follower::new(state, vault_name).await else {
        return Ok(());
    };
    let mut changed = Changed {
        notes: pending.notes.clone(),
        others: pending.others.clone(),
        ..Changed::default()
    };
    let folders = pending.folders.iter();
    // To compare too much does no harm.
    let folders = folders.filter(|path| follower.is_folder(path).unwrap_or(true));
    changed.folders = in_place(|| folders.cloned().collect());
    follower.follow(&changed)?;
    pending.notes.clear();
    pending.others.clear();
    pending.folders.clear();
    Ok(())
}

/// The files that came or went without the watcher, and what can update them.
pub(crate) async fn find_missed(
    state: &SharedAppState,
    vault_name: &str,
) -> anyhow::Result<Option<(Follower, Changed)>> {
    let mut waited = false;
    loop {
        let Some(follower) = Follower::new(state, vault_name).await else {
            return Ok(None);
        };
        let missed = in_place(|| follower.missed())?;
        if missed.is_empty() {
            return Ok(None);
        }
        if waited {
            return Ok(Some((follower, missed)));
        }
        // A folder that is renamed while the disk is read can be found under neither name.
        drop(follower);
        tokio::time::sleep(DEBOUNCE_WINDOW).await;
        waited = true;
    }
}

/// Until this worked once, only the stamps of the load tell what changed before the watcher was
/// there. If it fails, it is to be tried again.
async fn follow_missed(
    state: &SharedAppState,
    vault_name: &str,
    loaded_state: &WatcherState,
) -> anyhow::Result<()> {
    if let Some((follower, missed)) = find_missed(state, vault_name).await? {
        follower.follow(&missed)?;
    }
    loaded_state.set_at_load(None);
    Ok(())
}

/// Reads the settings anew and tells the clients. An error means that this is still to be done.
///
/// The file is read each time, so what is taken over is never older than what was there before.
async fn follow_config(
    state: &SharedAppState,
    vault_name: &str,
    root: &Path,
    key: ConfigKey,
    change: &mut ConfigChange,
) -> anyhow::Result<()> {
    let (cache, watcher_state, sender, buffer) = {
        let state = state.read().await;
        let Some(vault) = state.vaults.get(vault_name) else {
            return Ok(());
        };
        (
            vault.cache.clone(),
            vault.watcher_state.clone(),
            state.event_tx.clone(),
            state.event_buffer.clone(),
        )
    };
    let tell = |event_type, status: &str, error| {
        let detail = ConfigDetail {
            key: key.as_str().to_string(),
            status: status.to_string(),
            error,
        };
        let path = key.relative_path();
        let event = VaultEvent::config_event(vault_name, event_type, path, detail);
        crate::events::emit(&sender, &buffer, event);
    };

    let found = in_place(|| {
        // Without the whole vault, nothing says that its settings are other ones. The folder can
        // also go in the middle of the reading.
        check_indexed_vault_folder(root, vault_name, &cache)?;
        let found = read_config(root, key, change.action);
        check_indexed_vault_folder(root, vault_name, &cache)?;
        anyhow::Ok(found)
    })?;
    let found = match found {
        Err(error) if is_about_the_disk(&error) => {
            if !change.is_error_told {
                tell(EventType::ConfigError, "error", Some(error.to_string()));
                change.is_error_told = true;
            }
            return Err(error);
        }
        found => found,
    };

    if key == ConfigKey::Vault {
        {
            let state = state.read().await;
            let vault = state.vaults.get(vault_name);
            let Some(vault) = vault.filter(|it| it.watcher_state.is_same(&watcher_state)) else {
                return Ok(());
            };
            match &found {
                Ok(Found::Vault(config)) => vault.vault_config.store(config.clone()),
                Ok(_) => {
                    let mut config = vault.vault_config.load().as_ref().clone();
                    config.task_statuses = Default::default();
                    vault.vault_config.store(Arc::new(config));
                }
                Err(_) => {}
            }
        }
        // Before anybody hears of the change and asks for the tasks. Without the lock of the state,
        // because another process that writes holds this up for seconds.
        in_place(|| {
            let _writing = watcher_state.writing()?;
            match &found {
                Ok(Found::Vault(config)) => {
                    cache.set_statuses(vault_name, config.task_statuses.map())
                }
                Ok(_) => cache.set_statuses(vault_name, &Default::default()),
                // What was there before is still what counts, and may have failed here.
                Err(_) => cache.fit_groups(vault_name).map(|_| ()),
            }
        })?;
    }

    match found {
        Ok(Found::Nothing) => tell(EventType::ConfigRemoved, "removed", None),
        Ok(found) => {
            if let Found::Vault(config) = found {
                config.task_statuses.log_problems(vault_name);
            }
            tell(EventType::ConfigChanged, "changed", None);
        }
        // Somebody has to repair the file, and that is another change.
        Err(error) => tell(EventType::ConfigError, "error", Some(error.to_string())),
    }
    Ok(())
}

enum Found {
    Vault(Arc<VaultConfig>),
    Sidebar,
    Nothing,
}

fn read_config(root: &Path, key: ConfigKey, action: ChangeAction) -> anyhow::Result<Found> {
    // Of several changes only the last is known, and a file that was renamed is gone, too.
    let is_gone = matches!(root.join(key.relative_path()).try_exists(), Ok(false));
    Ok(match key {
        ConfigKey::Vault if is_gone => Found::Nothing,
        ConfigKey::Vault => Found::Vault(Arc::new(migration::load_and_migrate(root)?)),
        ConfigKey::Sidebar if is_gone && action == ChangeAction::Delete => Found::Nothing,
        ConfigKey::Sidebar => {
            crate::config_io::load_sidebar_config_from_root(root)?;
            Found::Sidebar
        }
    })
}

/// Whether the file could not be read or written. That can end without any change of the file.
fn is_about_the_disk(error: &anyhow::Error) -> bool {
    let mut causes = error
        .chain()
        .filter_map(|it| it.downcast_ref::<io::Error>());
    // Other bytes than UTF-8 are what is in the file.
    causes.any(|it| it.kind() != io::ErrorKind::InvalidData)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, sync::atomic::AtomicUsize};

    use arc_swap::ArcSwap;
    use chrono::Utc;
    use notesmith_index::{SearchIndex, VaultCache};
    use notesmith_vault::NativeVaultEngine;
    use tokio::sync::RwLock;

    use crate::server::{AppState, VaultState};

    #[test]
    fn classify_path_sidebar_yaml() {
        let root = PathBuf::from("/vault");
        let path = root.join(".notesmith/sidebar.yaml");
        assert_eq!(
            classify_path(&root, &path),
            Some(WatchTarget::Config(ConfigKey::Sidebar))
        );
    }

    #[test]
    fn classify_path_vault_toml() {
        let root = PathBuf::from("/vault");
        let path = root.join(".notesmith/vault.toml");
        assert_eq!(
            classify_path(&root, &path),
            Some(WatchTarget::Config(ConfigKey::Vault))
        );
    }

    #[test]
    fn classify_path_swap_file_ignored() {
        let root = PathBuf::from("/vault");
        let path = root.join(".notesmith/sidebar.yaml.swp");
        assert_eq!(classify_path(&root, &path), None);
    }

    #[test]
    fn classify_path_markdown_note() {
        let root = PathBuf::from("/vault");
        let path = root.join("Notes/foo.md");
        assert_eq!(classify_path(&root, &path), Some(WatchTarget::Note));
    }

    #[test]
    fn classify_path_reserved_folder_ignored() {
        let root = PathBuf::from("/vault");
        for path in [".git/refs/heads/branch.md", "sub/.obsidian/n.md"] {
            assert_eq!(classify_path(&root, &root.join(path)), None);
        }
    }

    #[test]
    fn classify_path_txt_ignored() {
        let root = PathBuf::from("/vault");
        let path = root.join("Notes/foo.txt");
        assert_eq!(classify_path(&root, &path), None);
    }

    #[test]
    fn classify_path_other_notesmith_file_ignored() {
        let root = PathBuf::from("/vault");
        let path = root.join(".notesmith/other.yaml");
        assert_eq!(classify_path(&root, &path), None);
    }

    #[test]
    fn classify_path_outside_root_returns_none() {
        let root = PathBuf::from("/vault");
        let path = PathBuf::from("/other/foo.md");
        assert_eq!(classify_path(&root, &path), None);
    }

    #[test]
    fn config_key_as_str() {
        assert_eq!(ConfigKey::Sidebar.as_str(), "sidebar");
        assert_eq!(ConfigKey::Vault.as_str(), "vault");
    }

    #[test]
    fn config_key_relative_path() {
        assert_eq!(
            ConfigKey::Sidebar.relative_path(),
            ".notesmith/sidebar.yaml"
        );
        assert_eq!(ConfigKey::Vault.relative_path(), ".notesmith/vault.toml");
    }

    #[test]
    fn watcher_health_as_str_and_from_u8() {
        assert_eq!(WatcherHealth::Healthy.as_str(), "healthy");
        assert_eq!(WatcherHealth::Degraded.as_str(), "degraded");
        assert_eq!(WatcherHealth::Polling.as_str(), "polling");
        assert_eq!(WatcherHealth::from_u8(0), WatcherHealth::Healthy);
        assert_eq!(WatcherHealth::from_u8(1), WatcherHealth::Degraded);
        assert_eq!(WatcherHealth::from_u8(2), WatcherHealth::Polling);
        assert_eq!(WatcherHealth::from_u8(99), WatcherHealth::Healthy);
    }

    #[test]
    fn watcher_state_tracks_health_and_message() {
        let state = WatcherState::new();
        assert_eq!(state.health(), WatcherHealth::Healthy);
        assert_eq!(state.message(), None);

        state.set_health(
            WatcherHealth::Degraded,
            Some("Detected missed changes".to_string()),
        );

        assert_eq!(state.health(), WatcherHealth::Degraded);
        assert_eq!(state.message().as_deref(), Some("Detected missed changes"));
    }

    #[test]
    fn is_network_mount_returns_false_for_local_temp_dir() {
        let temp_dir = tempfile::tempdir().unwrap();
        assert!(!is_network_mount(temp_dir.path()));
    }

    #[tokio::test]
    async fn run_canary_check_once_reindexes_when_notes_are_missing() {
        let temp_dir = tempfile::tempdir().unwrap();
        let vault_root = temp_dir.path().join("vault");
        fs::create_dir_all(vault_root.join("Inbox")).unwrap();
        fs::write(
            vault_root.join("Inbox/Canary.md"),
            "# Canary\n\nWatcher drift recovery.\n\n- [ ] a\n",
        )
        .unwrap();

        let cache = VaultCache::open_in_memory().unwrap();
        let search_index = SearchIndex::open_in_memory().unwrap();
        let watcher_state = WatcherState::new();
        let (event_tx, _) = crate::events::create_event_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        let mut problems = crate::vault_folder::VaultProblems::default();
        problems.answer_time = Some(std::time::Duration::from_secs(2));
        let state = Arc::new(RwLock::new(AppState {
            vaults: HashMap::from([(
                "work".to_string(),
                VaultState {
                    cache: Arc::new(cache),
                    search_index: Arc::new(search_index),
                    engine: NativeVaultEngine,
                    root: vault_root.clone(),
                    vault_config: ArcSwap::from_pointee(VaultConfig {
                        name: "work".to_string(),
                        ..Default::default()
                    }),
                    watcher_state: watcher_state.clone(),
                    files: Default::default(),
                    rebuilding: std::sync::atomic::AtomicBool::new(false),
                    template_engine: Arc::new(notesmith_templates::TemplateEngine::new(
                        vault_root.clone(),
                        None,
                    )),
                    preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
                    parse_warnings: Default::default(),
                },
            )]),
            event_tx,
            event_buffer: Arc::new(crate::events::EventBuffer::new(
                crate::events::EVENT_BUFFER_CAPACITY,
            )),
            dirs: crate::StorageDirs::under(&vault_root.join(".notesmith-http-test-storage")),
            global_config_path: vault_root.join(".notesmith-http-test-config.toml"),
            started_at: Utc::now(),
            sse_connection_count: Arc::new(AtomicUsize::new(0)),
            shutdown_tx,
            shutdown_rx,
            mcp_services: Default::default(),
            transcripts: Default::default(),
            permissions: Default::default(),
            vault_watchers: Default::default(),
            vault_problems: problems.clone(),
            access: Default::default(),
        }));

        run_canary_check_once(&state, "work", &watcher_state)
            .await
            .unwrap();

        // Another process, which had other statuses. The drive is not needed for that.
        let written = {
            let state = state.read().await;
            let conn = state.vaults["work"].cache.connection();
            conn.execute("UPDATE tasks SET status_group = 'done'", [])
        };
        assert_eq!(written.unwrap(), 1);

        // A drive that hangs does not get the turn, which others would wait for.
        let (release, hang) = std::sync::mpsc::channel::<()>();
        let check = move || {
            let _ = hang.recv();
            Ok(())
        };
        let stuck = problems.check("work", &vault_root, check).await;
        stuck.unwrap_err();
        run_canary_check_once(&state, "work", &watcher_state)
            .await
            .unwrap_err();
        drop(release);
        while problems.no_answer("work", &vault_root).is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        let shared = state;
        let state = shared.read().await;
        let vault = state.vaults.get("work").unwrap();
        let count: i64 = vault
            .cache
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM notes WHERE vault_name = ?1",
                ["work"],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
        let conn = vault.cache.connection();
        let group: String = conn
            .query_row("SELECT status_group FROM tasks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(group, "open");
        drop(conn);
        assert!(
            vault
                .search_index
                .search("recovery", 10)
                .unwrap()
                .iter()
                .any(|result| result.path == "Inbox/Canary.md")
        );
        assert_eq!(watcher_state.health(), WatcherHealth::Healthy);
        assert_eq!(watcher_state.message(), None);
        drop(state);

        // The place of a drive that is not connected anymore.
        fs::remove_dir_all(&vault_root).unwrap();
        fs::create_dir(&vault_root).unwrap();
        fs::write(vault_root.join(".DS_Store"), "").unwrap();
        run_canary_check_once(&shared, "work", &watcher_state)
            .await
            .unwrap_err();
        let state = shared.read().await;
        let cache = &state.vaults["work"].cache;
        assert_eq!(cache.hashes_in_folder("work", "").unwrap().len(), 1);
        assert_eq!(watcher_state.health(), WatcherHealth::Healthy);
    }

    #[test]
    fn what_can_be_a_folder_is_noted_however_the_system_calls_it() {
        use notify::event::{CreateKind, DataChange, Flag, ModifyKind, RemoveKind, RenameMode};

        let root = Path::new("/vault");
        let folders = |kind: EventKind, path: &str| {
            let mut pending = Pending::default();
            pending.record(root, Ok(Event::new(kind).add_path(root.join(path))));
            pending.folders.into_iter().collect::<Vec<_>>()
        };
        for kind in [
            // One half of a rename on Linux, if the other is late or outside of the vault.
            EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            // How FSEvents of macOS names both halves, each in an event of its own.
            EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
            EventKind::Create(CreateKind::Folder),
            EventKind::Remove(RemoveKind::Folder),
            // Windows does not say what it was.
            EventKind::Create(CreateKind::Any),
            EventKind::Remove(RemoveKind::Any),
        ] {
            assert_eq!(folders(kind, "a/b"), ["a/b"], "{kind:?}");
            assert_eq!(folders(kind, "a/b.md"), ["a/b.md"], "{kind:?}");
            assert_eq!(folders(kind, "a/.git/refs"), [""; 0], "{kind:?}");
        }
        for kind in [
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            EventKind::Create(CreateKind::File),
            EventKind::Remove(RemoveKind::File),
        ] {
            assert_eq!(folders(kind, "a/b.png"), [""; 0], "{kind:?}");
        }

        let mut pending = Pending::default();
        pending.record(
            root,
            Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)),
        );
        assert!(pending.folders.contains(""), "lost events");
    }

    #[test]
    fn the_list_of_files_is_old_when_a_file_comes_goes_or_is_renamed() {
        use notify::event::{DataChange, Flag, MetadataKind, RenameMode};

        let root = Path::new("/vault");
        let is_old = |kind: EventKind, paths: &[&str]| {
            let event = paths.iter().fold(Event::new(kind), |event, path| {
                event.add_path(root.join(path))
            });
            can_change_list(root, &Ok(event))
        };
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Both));
        for kind in [
            EventKind::Create(CreateKind::File),
            EventKind::Create(CreateKind::Any),
            EventKind::Remove(RemoveKind::File),
            EventKind::Remove(RemoveKind::Folder),
            EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            renamed,
        ] {
            assert!(is_old(kind, &["a/b.png"]), "{kind:?}");
            assert!(!is_old(kind, &["a/.git/x"]), "{kind:?}");
            assert!(is_old(kind, &[]), "{kind:?}");
        }
        assert!(is_old(renamed, &[".obsidian/b.png", "b.png"]));
        for kind in [
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
        ] {
            assert!(!is_old(kind, &["a/b.png"]), "{kind:?}");
        }
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert!(can_change_list(root, &Ok(lost)));
        assert!(can_change_list(root, &Err(notify::Error::generic("x"))));
    }

    #[tokio::test(start_paused = true)]
    async fn what_fails_is_tried_again_with_longer_pauses_and_told_once() {
        let error = anyhow::anyhow!("busy");
        let mut failing = Failing::default();
        assert_eq!(failing.pause(), None, "nothing failed");
        let mut pauses = Vec::new();
        let mut told = Vec::new();
        for _ in 0..100 {
            failing.failed("work", &error);
            let pause = failing.pause().unwrap();
            pauses.push(pause.as_millis());
            told.push(failing.is_told);
            tokio::time::advance(pause).await;
        }
        assert_eq!(
            pauses[..8],
            [500, 1000, 2000, 4000, 8000, 16_000, 32_000, 60_000]
        );
        assert!(pauses[8..].iter().all(|pause| *pause == 60_000));
        assert_eq!(told.iter().position(|is_told| *is_told), Some(7));

        // Something new is tried at once, and again soon.
        failing.retries = 0;
        failing.failed("work", &error);
        assert_eq!(failing.pause(), Some(Duration::from_secs(1)));
        assert!(failing.is_told, "still the same fault");
        failing.is_over("work");
        assert_eq!(failing.pause(), None);
        assert!(!failing.is_told);
    }

    #[test]
    fn vault_config_store_updates_arcswap() {
        use arc_swap::ArcSwap;
        use std::sync::Arc;

        let config = VaultConfig {
            name: "test".to_string(),
            ..Default::default()
        };
        let swappable = ArcSwap::from_pointee(config);
        assert_eq!(swappable.load().name, "test");

        let new_config = VaultConfig {
            name: "updated".to_string(),
            ..Default::default()
        };
        swappable.store(Arc::new(new_config));
        assert_eq!(swappable.load().name, "updated");
    }

    #[test]
    fn arcswap_preserves_value_when_not_stored() {
        use arc_swap::ArcSwap;

        let config = VaultConfig {
            name: "original".to_string(),
            ..Default::default()
        };
        let swappable = ArcSwap::from_pointee(config);

        // Simulate error path: don't call store
        assert_eq!(swappable.load().name, "original");
    }
}
