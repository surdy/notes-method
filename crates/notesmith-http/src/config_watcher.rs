use std::{
    cell::Cell,
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
    time::{Duration, Instant},
};

use anyhow::Context;
use notesmith_config::GlobalConfig;
use notesmith_git::HeldDeletions;
use notesmith_index::{InUse, VaultCache, WaitBudget};
use notesmith_vault::FileStamp;
use notify::{
    EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{AccessKind, AccessMode},
};
use tokio::{
    sync::{Mutex, OwnedMutexGuard, mpsc},
    task::JoinHandle,
};

use crate::{
    events::{self, EventType},
    server::{
        AppState, ReadVault, SharedAppState, VaultState, index_vault, look_at_vault, read_vault,
    },
    vault_folder::{ConfigTurn, FolderProblem, Load, VaultProblems},
    watcher::{OpenedFolder, VaultWatcher, WatcherState},
};

pub type SharedVaultWatchers = Arc<Mutex<HashMap<String, VaultWatcher>>>;

/// How long after the start a vault that another process kept locked is tried again. The
/// time doubles with every try, up to [`LONGEST_RETRY_INTERVAL`]: each one scans the vault.
const FIRST_RETRY_INTERVAL: Duration = Duration::from_secs(2);
const LONGEST_RETRY_INTERVAL: Duration = Duration::from_secs(60);

/// How long such a try waits. Nobody is waiting for it, and there will be another one.
const RETRY_WAIT: Duration = Duration::from_millis(500);

/// A program that saves a file does not pause for so long.
const CONFIG_DEBOUNCE_WINDOW: Duration = Duration::from_millis(500);

/// How long to wait for that while the file changes all the time.
const LONGEST_CONFIG_SAVE: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });

/// How often the folders of the vaults are looked at. Nothing tells when a drive is connected
/// or goes that works for every drive and system.
const FOLDER_INTERVAL: Duration = Duration::from_secs(5);

/// How long the unloading of a vault waits for requests that are under way. New ones wait
/// behind it, also those for other vaults, and a request may wait for the drive.
const UNLOAD_WAIT: Duration = Duration::from_secs(1);

/// How long a large vault that is read keeps others from being read.
const LONGEST_READ: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 60 });

/// How long a vault that is replaced may take to end what it does with its indexes.
const REPLACE_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

pub struct GlobalConfigWatcher {
    _watcher: Arc<std::sync::Mutex<RecommendedWatcher>>,
    _task: JoinHandle<()>,
}

#[derive(Debug, PartialEq, Eq)]
struct VaultChangePlan {
    to_add: Vec<(String, PathBuf)>,
    to_remove: Vec<String>,
}

pub async fn watch_global_config(
    state: SharedAppState,
    vault_watchers: SharedVaultWatchers,
) -> anyhow::Result<Option<GlobalConfigWatcher>> {
    let (config_path, problems) = {
        let state = state.read().await;
        let path = state.global_config_path.clone();
        (path, state.vault_problems.clone())
    };
    let Some(config_dir) = config_path.parent().map(Path::to_path_buf) else {
        return Ok(None);
    };

    // Ensure the config directory exists so the filesystem watcher can attach
    // to it. On a fresh install this directory won't exist yet, and `notify`
    // returns an error when asked to watch a non-existent path.
    std::fs::create_dir_all(&config_dir)?;

    // Without a limit, as the watcher cannot take another folder while it waits to send.
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<notify::Event>| {
            #[cfg(test)]
            let paths = event.as_ref().ok().map(|event| event.paths.clone());
            let _ = sender.send((event, problems.ongoing()));
            #[cfg(test)]
            let mut seen = problems.seen_files.lock().unwrap();
            #[cfg(test)]
            seen.extend(paths.into_iter().flatten());
        },
        notify::Config::default(),
    )?;
    watcher.watch(&config_dir, RecursiveMode::NonRecursive)?;
    let mut folders = BTreeSet::from([config_dir]);
    let mut files = watch_targets(&mut watcher, &mut folders, &config_path);
    let watcher = Arc::new(std::sync::Mutex::new(watcher));

    let watching = Arc::downgrade(&watcher);
    let task = tokio::spawn(async move {
        while let Some((event, _ongoing)) = receiver.recv().await {
            if !event.is_ok_and(|event| affects_config(&event, &files)) {
                continue;
            }
            let before_look = || {
                while receiver.try_recv().is_ok() {}
                if let Some(watcher) = watching.upgrade() {
                    let mut watcher = watcher.lock().unwrap_or_else(PoisonError::into_inner);
                    files = watch_targets(&mut watcher, &mut folders, &config_path);
                }
            };
            if let Err(error) = follow_config(&state, &vault_watchers, before_look).await {
                tracing::error!("failed to reconcile vault config: {error:#}");
            }
        }
    });

    Ok(Some(GlobalConfigWatcher {
        _watcher: watcher,
        _task: task,
    }))
}

/// Watch the folders of the files that `config_path` leads to, if it is a link: nothing happens
/// in its own folder when they change. Returns all these files, with the link.
fn watch_targets(
    watcher: &mut RecommendedWatcher,
    folders: &mut BTreeSet<PathBuf>,
    config_path: &Path,
) -> Vec<PathBuf> {
    /// As many as Linux follows.
    const MAX_LINKS: usize = 40;

    let mut files = vec![config_path.to_path_buf()];
    while let Some(link) = files.last()
        && files.len() <= MAX_LINKS
        && let Ok(target) = std::fs::read_link(link)
    {
        let folder = link.parent().unwrap_or(Path::new(""));
        files.push(folder.join(target));
    }
    for folder in files.iter().filter_map(|file| file.parent()) {
        if folders.contains(folder) {
            continue;
        }
        match watcher.watch(folder, RecursiveMode::NonRecursive) {
            Ok(()) => {
                folders.insert(folder.to_path_buf());
            }
            Err(error) => tracing::debug!("cannot watch the folder of config.toml: {error}"),
        }
    }
    files
}

/// For how long a file has been as it is, as far as somebody looked.
struct Stillness {
    stamp: Option<FileStamp>,
    since: Instant,
}

impl Stillness {
    fn new() -> Self {
        Self {
            stamp: None,
            since: Instant::now(),
        }
    }

    /// Call this after the file was read, so that a change meanwhile counts too.
    fn look(&mut self, path: &Path) -> Duration {
        let stamp = FileStamp::of(path);
        if stamp != self.stamp {
            (self.stamp, self.since) = (stamp, Instant::now());
        }
        self.since.elapsed()
    }
}

/// Bring the vaults in line with the configuration file when nobody writes it any more. Until
/// then a vault can be missing in it that is to stay.
///
/// Some program may write it all the time. After a while the file is then followed too, if it
/// has every vault that it had since this began.
async fn follow_config(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    mut before_look: impl FnMut(),
) -> anyhow::Result<StartedLoads> {
    let (config_path, problems) = {
        let state = state.read().await;
        let path = state.global_config_path.clone();
        (path, state.vault_problems.clone())
    };
    let started = Instant::now();
    let mut stillness = Stillness::new();
    let mut seen = BTreeSet::new();
    loop {
        before_look();
        let turn = problems.config_turn().await;
        let config = GlobalConfig::load_if_written(&config_path);
        let is_still = stillness.look(&config_path) > CONFIG_DEBOUNCE_WINDOW;
        let has_all_seen = |config: &GlobalConfig| {
            let mut seen = seen.iter();
            seen.all(|name| config.vaults.contains_key(name))
        };
        let is_late = started.elapsed() > LONGEST_CONFIG_SAVE;
        if is_still || is_late && matches!(&config, Ok(Some(config)) if has_all_seen(config)) {
            let Some(config) = config? else {
                tracing::warn!("config.toml is missing or empty; the vaults stay as they are");
                return Ok(HashMap::new());
            };
            return apply_config(state, vault_watchers, turn, config, None).await;
        }
        if let Ok(Some(config)) = config {
            seen.extend(config.vaults.into_keys());
        }
        drop(turn);
        tokio::time::sleep(CONFIG_LOOK_INTERVAL).await;
    }
}

fn plan_vault_changes(
    current_vaults: &HashMap<String, PathBuf>,
    new_config: &GlobalConfig,
) -> VaultChangePlan {
    let mut to_add = new_config
        .vaults
        .iter()
        .filter(|(name, registration)| {
            current_vaults
                .get(*name)
                .is_none_or(|current_root| current_root != &registration.path)
        })
        .map(|(name, registration)| (name.clone(), registration.path.clone()))
        .collect::<Vec<_>>();
    to_add.sort_by(|left, right| left.0.cmp(&right.0));

    let mut to_remove = current_vaults
        .iter()
        .filter(|(name, root)| {
            new_config
                .vaults
                .get(*name)
                .map(|registration| &registration.path)
                != Some(root)
        })
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    to_remove.sort();

    VaultChangePlan { to_add, to_remove }
}

/// What became of a vault that was loaded to be served.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Loaded {
    Added,
    /// Someone else was faster.
    AlreadyLive,
    /// The vault was removed, renamed or moved while it was loaded, so it is not served.
    Outdated,
}

/// Load a single registered vault into the live engine map and start its
/// filesystem watcher. Shared by the config-watcher reconcile loop and the
/// add-vault HTTP handler so vaults registered via the API are usable on
/// `/api/v/{name}` immediately, without waiting for the config-watcher debounce.
///
/// On success the vault is present in `state.vaults` and a watcher is recorded
/// in `vault_watchers`, unless the configuration no longer has it under this name
/// and path. On failure (engine could not be built, or the watcher
/// could not start) the vault is not left in the live map.
async fn add_vault_live_within(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
    vault_path: &Path,
    budget: WaitBudget,
) -> anyhow::Result<Loaded> {
    let loaded = load_or_explain(state, vault_watchers, vault_name, vault_path, budget).await;
    let (problems, config_path) = {
        let state = state.read().await;
        let problems = state.vault_problems.clone();
        (problems, state.global_config_path.clone())
    };
    let seen = match &loaded {
        Err(_) => path_in_config(&config_path, vault_name).await,
        Ok(_) => Ok(None),
    };
    let _turn = problems.config_turn().await;
    let live = live(state, vault_name).await;
    let is_served = live.is_some_and(|(root, _)| root == vault_path);
    let loaded = loaded.or_else(|error| {
        let is_other = |path: anyhow::Result<Option<PathBuf>>| {
            path.is_ok_and(|path| path.as_deref() != Some(vault_path))
        };
        if is_other(seen) && is_other(path_in_config_now(&config_path, vault_name)) {
            // Why it failed is no news about the folder that the configuration has now.
            return Ok(Loaded::Outdated);
        }
        Err(error)
    });
    match &loaded {
        // It may have been replaced again, and then there can be something newer about it.
        Ok(Loaded::Added | Loaded::AlreadyLive) if is_served => {
            problems.clear(vault_name);
        }
        Ok(_) => {}
        Err(error) => problems.record(vault_name, vault_path, error),
    }
    loaded
}

async fn load_or_explain(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
    vault_path: &Path,
    budget: WaitBudget,
) -> anyhow::Result<Loaded> {
    match load_live(state, vault_watchers, vault_name, vault_path, budget).await {
        Err(error) => {
            let problems = state.read().await.vault_problems.clone();
            // It may have gone since it was read.
            Err(problems.explain(vault_name, vault_path, error).await)
        }
        loaded => loaded,
    }
}

async fn load_live(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
    vault_path: &Path,
    budget: WaitBudget,
) -> anyhow::Result<Loaded> {
    let loads = state.read().await.vault_problems.loads.clone();
    let stamps = {
        let path = vault_path.to_path_buf();
        tokio::task::spawn_blocking(move || look_at_vault(&path)).await??
    };
    let size = stamps.values().map(|stamp| stamp.size()).sum();
    let mut memory = loads.memory(size).await;
    let files = async {
        let (name, path) = (vault_name.to_string(), vault_path.to_path_buf());
        let read = tokio::task::spawn_blocking(move || read_vault(&name, &path, stamps));
        let read = read.await??;
        // What changes from now on waits in there until the vault is served. If this fails, no
        // index was changed.
        let folder = OpenedFolder::open(vault_path, Arc::default()).await?;
        anyhow::Ok((read, folder))
    };
    let mut files = std::pin::pin!(files);
    let files = match tokio::time::timeout(LONGEST_READ, &mut files).await {
        Ok(files) => files?,
        Err(_) => {
            // Its drive hangs or is slow, and others do not wait for that.
            drop(memory);
            let files = files.await?;
            memory = loads.memory(size).await;
            files
        }
    };
    // Not before the notes are read, for the same reason.
    let load = loads.begin(vault_name, memory).await;

    // A vault with another path has the same indexes. It ends its turn first, unless its
    // drive hangs, and does not change them after this one was indexed.
    let old = live(state, vault_name).await;
    if old.as_ref().is_some_and(|(root, _)| root == vault_path) {
        let config_path = state.read().await.global_config_path.clone();
        return Ok(match is_registered(&config_path, vault_name, vault_path) {
            true => Loaded::AlreadyLive,
            false => Loaded::Outdated,
        });
    }
    let old = old.and_then(|(root, old)| (root != vault_path).then_some(old));
    let mut _turn = None;
    if let Some(old) = &old {
        _turn = tokio::time::timeout(REPLACE_WAIT, old.turn()).await.ok();
        old.set_replaced(true).await;
        if !stop_serving_old(state, vault_watchers, vault_name, vault_path).await {
            old.set_replaced(false).await;
            return Ok(Loaded::Outdated);
        }
    }
    load_and_insert(
        state,
        vault_watchers,
        vault_name,
        vault_path,
        files,
        load,
        budget,
    )
    .await
}

/// The vault that is served under this name has another folder than the configuration, and its
/// indexes are about to be those of the new one. It must not answer with them, also if the load
/// fails. `false` if the configuration does not have the new folder any more.
async fn stop_serving_old(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
    new_path: &Path,
) -> bool {
    let mut watchers = vault_watchers.lock().await;
    let mut app = state.write().await;
    if !is_registered(&app.global_config_path, vault_name, new_path) {
        return false;
    }
    if remove_live(&mut app, vault_name).is_some() {
        watchers.remove(vault_name);
        let problems = &app.vault_problems;
        if !problems.is_loading(vault_name) {
            let config = FileStamp::of(&app.global_config_path);
            problems.record_loading(vault_name, new_path, config);
        }
    }
    true
}

/// Where the vault is that is served now, and the state of its watcher.
async fn live(state: &SharedAppState, vault_name: &str) -> Option<(PathBuf, WatcherState)> {
    let state = state.read().await;
    let live = state.vaults.get(vault_name)?;
    Some((live.root.clone(), live.watcher_state.clone()))
}

async fn load_and_insert(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
    vault_path: &Path,
    (files, folder): (ReadVault, OpenedFolder),
    mut load: Load,
    mut budget: WaitBudget,
) -> anyhow::Result<Loaded> {
    let (dirs, config_path) = {
        let state = state.read().await;
        (state.dirs.clone(), state.global_config_path.clone())
    };
    let (indexed, _load) = {
        let (name, path) = (vault_name.to_string(), vault_path.to_path_buf());
        // It may wait for another process, so keep it off the threads that serve requests.
        tokio::task::spawn_blocking(move || {
            let looked = Cell::new(None);
            let is_wanted = || check_registered(&config_path, &name, &path, &looked);
            let indexed = index_vault(&name, &path, files, &dirs, &mut budget, &is_wanted);
            give_back_memory();
            // What follows waits for the drive.
            load.needs_no_memory();
            #[cfg(test)]
            crate::changed_folders::hanging::ask("git", &path);
            let indexed = indexed.map(|vault| (vault, HeldDeletions::at_load(&path)));
            // It goes through here, because this goes on also when nobody waits for it any more.
            (indexed, load)
        })
        .await?
    };
    let (mut vault_state, held_deletions) = match indexed {
        Err(error) if error.is::<NotRegistered>() => return Ok(Loaded::Outdated),
        indexed => indexed?,
    };
    vault_state.files = folder.files.clone();

    // Loading takes a while, and the vault may have been removed or renamed since. Whoever
    // does that saves the configuration first and removes the live vault later, so a look at
    // the file under the lock that the removal needs misses nothing. The lock on the watchers
    // is kept until this one is recorded. Everyone takes it before the one on the state.
    let mut watchers = vault_watchers.lock().await;
    let mut app = state.write().await;
    if !is_registered(&app.global_config_path, vault_name, vault_path) {
        return Ok(Loaded::Outdated);
    }
    let live = app.vaults.get(vault_name);
    if live.is_some_and(|live| live.root == vault_path) {
        return Ok(Loaded::AlreadyLive);
    }
    remove_live(&mut app, vault_name);
    app.vault_problems
        .hold_deletions(vault_name, held_deletions);
    // Its first look waits until the vault is served.
    let watcher = folder.follow(state, &app, vault_name, &vault_state);
    watchers.insert(vault_name.to_string(), watcher);
    app.vaults.insert(vault_name.to_string(), vault_state);
    Ok(Loaded::Added)
}

/// Load the vaults of the configuration when the daemon starts, each in a task of its own, so
/// that one with very large notes does not hold up the others. This returns when all are done,
/// and at the latest after `wait`. The others go on, and requests for them say so meanwhile.
pub(crate) async fn load_at_start(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vaults: Vec<(String, PathBuf)>,
    wait: Duration,
) {
    let problems = state.read().await.vault_problems.clone();
    let config = FileStamp::of(&state.read().await.global_config_path);
    let loads = record_loads(&problems, vaults, config.as_ref());
    let loading = start_loads(state, vault_watchers, &problems, loads);
    let all = async {
        for task in loading.into_values() {
            let _ = task.await;
        }
    };
    if tokio::time::timeout(wait, all).await.is_err() {
        tracing::warn!("some vaults are still being loaded; the others can be used already");
    }
}

/// The loads that were started, by the names of the vaults. They go on when this is dropped.
pub(crate) type StartedLoads = HashMap<String, JoinHandle<anyhow::Result<()>>>;

/// Requests for these vaults say from now on that they are being loaded. Whoever calls this
/// starts the loads.
fn record_loads(
    problems: &VaultProblems,
    vaults: Vec<(String, PathBuf)>,
    config: Option<&FileStamp>,
) -> Vec<(String, PathBuf, u64)> {
    let vaults = vaults.into_iter().map(|(name, path)| {
        let number = problems.record_loading(&name, &path, config.cloned());
        (name, path, number)
    });
    vaults.collect()
}

/// Load vaults of the configuration, each in a task of its own.
fn start_loads(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    problems: &VaultProblems,
    loads: Vec<(String, PathBuf, u64)>,
) -> StartedLoads {
    let start = |(name, path, number): (String, PathBuf, u64)| {
        let (state, watchers, of) = (state.clone(), vault_watchers.clone(), name.clone());
        let ongoing = problems.ongoing();
        let load = async move {
            let _ongoing = ongoing;
            load_first(&state, &watchers, &of, path, number).await
        };
        (name, tokio::spawn(load))
    };
    loads.into_iter().map(start).collect()
}

/// Goes on until the vault is loaded from where the configuration has it, or cannot be, or is
/// not in the configuration, or a newer load has this name. The caller recorded that it is
/// being loaded. Everybody hears of it here, and the error is in the log, so the caller only has
/// to tell its client.
async fn load_first(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
    mut vault_path: PathBuf,
    mut number: u64,
) -> anyhow::Result<()> {
    let (problems, config_path) = {
        let state = state.read().await;
        (
            state.vault_problems.clone(),
            state.global_config_path.clone(),
        )
    };
    loop {
        let budget = WaitBudget::default();
        let loaded = load_or_explain(state, vault_watchers, vault_name, &vault_path, budget).await;
        let is_added = matches!(loaded, Ok(Loaded::Added));
        let error = match loaded {
            Ok(Loaded::Added | Loaded::AlreadyLive) => {
                // Not while the configuration is followed, which leaves the vault to this task
                // as long as it is being loaded.
                let turn = problems.config_turn().await;
                let live = live(state, vault_name).await;
                let is_served = live.is_some_and(|(root, _)| root == vault_path);
                let is_newest = problems.is_newest_load(vault_name, number);
                if is_served && is_newest {
                    problems.clear(vault_name);
                }
                drop(turn);
                if is_added {
                    emit_vaults_changed(state, vault_name).await;
                }
                if is_served || !is_newest {
                    return Ok(());
                }
                None
            }
            Ok(Loaded::Outdated) => None,
            Err(error) => Some(error),
        };
        let (turn, now) = loop {
            let seen = path_in_config(&config_path, vault_name).await;
            let turn = problems.config_turn().await;
            if !problems.is_newest_load(vault_name, number) {
                // The newer one says how it ended.
                return error.map_or(Ok(()), Err);
            }
            match (seen, path_in_config_now(&config_path, vault_name)) {
                (Ok(seen), Ok(now)) if seen == now => break (turn, now),
                (Ok(_), Ok(_)) => {}
                // Not to be loaded from where it is not any more, only because nobody can tell
                // where it is.
                _ if error.is_some() => break (turn, Some(vault_path.clone())),
                _ => {
                    drop(turn);
                    tokio::time::sleep(CONFIG_DEBOUNCE_WINDOW).await;
                }
            }
        };
        let Some(path) = now else {
            let is_news = problems.clear(vault_name);
            drop(turn);
            if is_news {
                emit_vaults_changed(state, vault_name).await;
            }
            return Ok(());
        };
        let error = match error {
            Some(error) if path == vault_path => error,
            _ => {
                let config = FileStamp::of(&config_path);
                number = problems.record_loading(vault_name, &path, config);
                drop(turn);
                if path == vault_path {
                    // It was changed and changed back.
                    tokio::time::sleep(CONFIG_DEBOUNCE_WINDOW).await;
                }
                vault_path = path;
                continue;
            }
        };
        problems.record(vault_name, &vault_path, &error);
        drop(turn);
        // Per ADR 0009, a vault that cannot be loaded does not end the daemon, which would
        // take down every other vault too.
        tracing::error!(
            vault = %vault_name,
            path = %vault_path.display(),
            reason = format!("{error:#}"),
            "skipping a vault that cannot be loaded"
        );
        if InUse::caused(&error) {
            let held = vec![vault_name.to_string()];
            tokio::spawn(retry_held_vaults(
                state.clone(),
                vault_watchers.clone(),
                held,
            ));
        }
        // Why it is not there is known now.
        emit_vaults_changed(state, vault_name).await;
        return Err(error);
    }
}

/// To load a vault needs much memory for a moment, in many small pieces. The GNU library keeps
/// those for later, and there is no later: this is several times what the daemon needs then.
fn give_back_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: this may be called at any time and from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// A file that cannot be read says nothing about the vault.
fn is_registered(config_path: &Path, vault_name: &str, vault_path: &Path) -> bool {
    path_in_config_now(config_path, vault_name)
        .map_or(true, |path| path.as_deref() == Some(vault_path))
}

/// The vault that is being loaded was removed, or has another folder now.
#[derive(Debug, thiserror::Error)]
#[error("the vault is not registered with this folder any more")]
struct NotRegistered;

/// How often a load looks at the configuration.
const LOOK_INTERVAL: Duration = Duration::from_secs(1);

/// To be asked again and again while a vault is loaded. `looked` says when it really looked.
fn check_registered(
    config_path: &Path,
    vault_name: &str,
    vault_path: &Path,
    looked: &Cell<Option<Instant>>,
) -> anyhow::Result<()> {
    if looked.get().is_some_and(|at| at.elapsed() < LOOK_INTERVAL) {
        return Ok(());
    }
    looked.set(Some(Instant::now()));
    if is_registered(config_path, vault_name, vault_path) {
        return Ok(());
    }
    // Saving empties the file first, and what was done so far may have taken minutes.
    std::thread::sleep(CONFIG_DEBOUNCE_WINDOW);
    let is_registered = is_registered(config_path, vault_name, vault_path);
    is_registered.then_some(()).ok_or(NotRegistered.into())
}

fn registered_path(config: &GlobalConfig, vault_name: &str) -> Option<PathBuf> {
    let registration = config.vaults.get(vault_name)?;
    Some(registration.path.clone())
}

/// Stop serving a vault. Its watcher is up to the caller.
fn remove_live(state: &mut AppState, vault_name: &str) -> Option<VaultState> {
    let removed = state.vaults.remove(vault_name)?;
    state.vault_problems.forget_held_deletions(vault_name);
    if let Ok(mut services) = state.mcp_services.lock() {
        services.remove(&(vault_name.to_string(), true));
        services.remove(&(vault_name.to_string(), false));
    }
    Some(removed)
}

/// Load the vaults that were left out at the start because another process kept their files
/// locked, as soon as it lets go of them.
pub(crate) async fn retry_held_vaults(
    state: SharedAppState,
    vault_watchers: SharedVaultWatchers,
    held: Vec<String>,
) {
    for vault_name in &held {
        tracing::info!(vault = %vault_name, "will keep trying to load this locked vault");
    }
    retry_held_vaults_every(FIRST_RETRY_INTERVAL, state, vault_watchers, held).await;
}

async fn retry_held_vaults_every(
    mut interval: Duration,
    state: SharedAppState,
    vault_watchers: SharedVaultWatchers,
    mut held: Vec<String>,
) {
    while !held.is_empty() {
        tokio::time::sleep(interval).await;
        interval = (interval * 2).min(LONGEST_RETRY_INTERVAL);

        for vault_name in std::mem::take(&mut held) {
            let config_path = state.read().await.global_config_path.clone();
            // The path may have changed, and the vault may be gone.
            let vault_path = match path_in_config(&config_path, &vault_name).await {
                Ok(Some(path)) => path,
                Ok(None) => continue,
                Err(_) => {
                    held.push(vault_name);
                    continue;
                }
            };
            if let Some(live) = state.read().await.vaults.get(&vault_name)
                && live.root == vault_path
            {
                continue;
            }

            let budget = WaitBudget::new(RETRY_WAIT);
            match add_vault_live_within(&state, &vault_watchers, &vault_name, &vault_path, budget)
                .await
            {
                Ok(Loaded::Added) => {
                    tracing::info!(
                        vault = %vault_name,
                        "loaded a vault that another process had kept locked"
                    );
                    emit_vaults_changed(&state, &vault_name).await;
                }
                Ok(Loaded::AlreadyLive) => {}
                // Look again whether it is gone or has moved.
                Ok(Loaded::Outdated) => held.push(vault_name),
                Err(error) if InUse::caused(&error) => held.push(vault_name),
                Err(error) => {
                    tracing::error!(vault = %vault_name, "failed to load vault: {error:#}");
                }
            }
        }
    }
}

async fn emit_vaults_changed(state: &SharedAppState, vault_name: &str) {
    let state = state.read().await;
    events::emit(
        &state.event_tx,
        &state.event_buffer,
        crate::events::VaultEvent::new(vault_name, EventType::VaultsChanged, ""),
    );
}

/// Stop serving vaults whose folder is gone, such as one on a drive that was disconnected,
/// and load them when it is there.
pub(crate) async fn follow_vault_folders(
    state: SharedAppState,
    vault_watchers: SharedVaultWatchers,
) {
    let mut running = HashMap::new();
    loop {
        tokio::time::sleep(FOLDER_INTERVAL).await;
        look_at_folders(&state, &vault_watchers, &mut running).await;
    }
}

/// Each vault in a task of its own, so that a drive that does not answer, or a large vault
/// that is loaded, does not hold up the others.
async fn look_at_folders(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    running: &mut HashMap<String, JoinHandle<()>>,
) {
    running.retain(|_, task| !task.is_finished());
    let vault_names: BTreeSet<_> = {
        let state = state.read().await;
        let waiting = state.vault_problems.waiting();
        state.vaults.keys().cloned().chain(waiting).collect()
    };
    for vault_name in vault_names {
        let (state, watchers, name) = (state.clone(), vault_watchers.clone(), vault_name.clone());
        running.entry(vault_name).or_insert_with(|| {
            tokio::spawn(async move { look_at_folder(&state, &watchers, &name).await })
        });
    }
}

async fn look_at_folder(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
) {
    let (live, problems) = {
        let state = state.read().await;
        let live = state.vaults.get(vault_name);
        let live = live.map(|vault| (vault.root.clone(), vault.cache.clone()));
        (live, state.vault_problems.clone())
    };
    let Some((root, cache)) = live else {
        load_with_folder(state, vault_watchers, vault_name).await;
        return;
    };
    if let Err(problem) = problems.check_there(vault_name, &root, &cache).await {
        unload(state, vault_watchers, vault_name, &cache, problem).await;
        return;
    }
    let held = problems.held_deletions(vault_name);
    if held.is_look_due() {
        // Not on a thread of the runtime, for the same reason as the check of the folder.
        std::thread::spawn(move || held.look(&root));
    }
}

/// Stop serving a vault because of its folder. If that is not possible soon, the next look at
/// the folder tries again.
async fn unload(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
    cache: &Arc<VaultCache>,
    problem: FolderProblem,
) {
    {
        // Not in the middle of a comparison with the disk, or of a request that renames a
        // folder. Everyone takes the turn before the locks.
        let turn = wait_for_turn(state, vault_name, UNLOAD_WAIT).await;
        if turn.is_err() {
            return;
        }
        let mut watchers = vault_watchers.lock().await;
        let Ok(mut state) = tokio::time::timeout(UNLOAD_WAIT, state.write()).await else {
            return;
        };
        let live = state.vaults.get(vault_name);
        // It may have been replaced since.
        if !live.is_some_and(|vault| Arc::ptr_eq(&vault.cache, cache)) {
            return;
        }
        if let Some(removed) = remove_live(&mut state, vault_name) {
            let error = anyhow::Error::from(problem.clone());
            let problems = &state.vault_problems;
            problems.record(vault_name, &removed.root, &error);
        }
        watchers.remove(vault_name);
    }
    tracing::warn!(vault = %vault_name, "stopped serving a vault: {problem}");
    emit_vaults_changed(state, vault_name).await;
}

/// Until this is dropped, nobody else changes the indexes of the vault, if it is served.
async fn wait_for_turn(
    state: &SharedAppState,
    vault_name: &str,
    time: Duration,
) -> Result<Option<OwnedMutexGuard<()>>, tokio::time::error::Elapsed> {
    match live(state, vault_name).await {
        Some((_, watcher_state)) => tokio::time::timeout(time, watcher_state.turn())
            .await
            .map(Some),
        None => Ok(None),
    }
}

async fn load_with_folder(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    vault_name: &str,
) {
    let (problems, config_path) = {
        let state = state.read().await;
        (
            state.vault_problems.clone(),
            state.global_config_path.clone(),
        )
    };
    let vault_path = match path_in_config(&config_path, vault_name).await {
        Ok(Some(path)) => path,
        Ok(None) => {
            problems.clear(vault_name);
            return;
        }
        Err(_) => return,
    };
    if !problems.is_over(vault_name, &vault_path).await {
        return;
    }
    let budget = WaitBudget::new(RETRY_WAIT);
    match add_vault_live_within(state, vault_watchers, vault_name, &vault_path, budget).await {
        Ok(Loaded::Added) => {
            tracing::info!(vault = %vault_name, "loaded a vault whose folder is there now");
            emit_vaults_changed(state, vault_name).await;
        }
        Ok(Loaded::AlreadyLive | Loaded::Outdated) => {}
        Err(error) => {
            tracing::error!(vault = %vault_name, "failed to load vault: {error:#}");
            if InUse::caused(&error) {
                let (state, watchers) = (state.clone(), vault_watchers.clone());
                let held = vec![vault_name.to_string()];
                tokio::spawn(retry_held_vaults(state, watchers, held));
            }
        }
    }
}

/// Where the configuration file says that a vault is.
async fn path_in_config(config_path: &Path, vault_name: &str) -> anyhow::Result<Option<PathBuf>> {
    if let Ok(Some(path)) = path_in_config_now(config_path, vault_name) {
        return Ok(Some(path));
    }
    // It may be read in the middle of a save.
    tokio::time::sleep(CONFIG_DEBOUNCE_WINDOW).await;
    path_in_config_now(config_path, vault_name)
}

fn path_in_config_now(config_path: &Path, vault_name: &str) -> anyhow::Result<Option<PathBuf>> {
    let config = GlobalConfig::load_if_written(config_path)?;
    let config = config.context("the configuration file is missing or empty")?;
    Ok(registered_path(&config, vault_name))
}

/// How long a request waits until the configuration file is whole.
const LONGEST_CONFIG_WAIT: Duration = Duration::from_secs(3);
const CONFIG_LOOK_INTERVAL: Duration = Duration::from_millis(50);

/// The configuration, for a request that changes it and writes all of it back.
///
/// While another program saves the file, it is empty or ends too early, and what is written back
/// then would lose the other vaults for good. So a file without a vault that the daemon knows
/// counts only when the watcher has followed it, or when it stays as it is. An error if there is
/// nothing in it, as nobody knows then what was.
///
/// With all vaults, it can still end too early: the rest that the other program writes would end
/// up in the middle of what is written here. So nobody else may have changed the file for a
/// moment. A program that pauses for longer in the middle of a save is not noticed, and neither is
/// one that has written the same as the last request so far, and goes on.
///
/// Some drives tell the watcher nothing. So a file that nobody writes any more is followed here,
/// too.
pub(crate) async fn config_to_change(
    state: &SharedAppState,
) -> anyhow::Result<(GlobalConfig, ConfigTurn)> {
    let (config_path, problems, watchers) = {
        let state = state.read().await;
        let path = state.global_config_path.clone();
        let watchers = state.vault_watchers.clone();
        (path, state.vault_problems.clone(), watchers)
    };
    let started = Instant::now();
    let mut stillness = Stillness::new();
    let mut followed = None;
    loop {
        // Not kept while this waits, as the watcher needs it.
        let turn = problems.config_turn().await;
        let read = GlobalConfig::load_with_text(&config_path);
        // That is whole, whoever wrote it. Whoever adds several vaults does not wait for each.
        let is_own = matches!(&read, Ok(Some((_, text))) if turn.as_ref() == Some(text));
        let config = read.map(|read| read.map(|(config, _)| config));
        let mut known = problems.names();
        known.extend(state.read().await.vaults.keys().cloned());
        let was_still = stillness.look(&config_path) > CONFIG_DEBOUNCE_WINDOW;
        let has_all = match &config {
            Ok(Some(config)) => known.iter().all(|name| config.vaults.contains_key(name)),
            Ok(None) => known.is_empty(),
            Err(_) => false,
        };
        let is_late = started.elapsed() >= LONGEST_CONFIG_WAIT;
        let stamp = stillness.stamp;
        // Without an age, the clock was set back, or the file came with such a time. Only looking
        // at it for a while tells then whether somebody still writes it.
        let age = stamp.and_then(|stamp| stamp.age());
        let is_settled = was_still || age.is_some_and(|age| age > CONFIG_DEBOUNCE_WINDOW);
        let may_grow = stamp.is_some() && !is_settled && !is_own && followed != Some(stamp);
        if has_all && !may_grow || is_late {
            let config = match config? {
                Some(config) if has_all && !may_grow || was_still => config,
                None if has_all && !may_grow => return Ok((GlobalConfig::default(), turn)),
                config if config.is_some() || has_all => anyhow::bail!(
                    "config.toml is being changed by another program. The list of vaults was not \
                     changed; try again."
                ),
                _ => anyhow::bail!(
                    "config.toml is missing or empty, but there are vaults. The list of vaults was \
                     not changed. Put the file back, or restart the daemon if it is to begin \
                     without vaults."
                ),
            };
            if is_settled && followed != Some(stamp) {
                followed = Some(stamp);
                // It takes the turn, so look again afterwards.
                apply_config(state, &watchers, turn, config, None).await?;
                continue;
            }
            return Ok((config, turn));
        }
        drop(turn);
        tokio::time::sleep(CONFIG_LOOK_INTERVAL).await;
    }
}

/// Bring the vaults that are served in line with `config`, which is what the file has. When this
/// returns, those that it does not have any more are not served, and those that are new are being
/// loaded, which nothing here waits for.
///
/// A request comes here with the names of its `own` change, and only that is done. Whatever else
/// is different in a file that somebody else has just written gets the time to be whole.
pub(crate) async fn apply_config(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    turn: ConfigTurn,
    config: GlobalConfig,
    own: Option<Vec<String>>,
) -> anyhow::Result<StartedLoads> {
    let (state, watchers) = (state.clone(), vault_watchers.clone());
    // To its end, also when the client that asks for this goes away.
    let apply = async move {
        let _turn = turn;
        apply_config_now(&state, &watchers, config, own).await
    };
    tokio::spawn(apply).await?
}

async fn apply_config_now(
    state: &SharedAppState,
    vault_watchers: &SharedVaultWatchers,
    new_config: GlobalConfig,
    own: Option<Vec<String>>,
) -> anyhow::Result<StartedLoads> {
    let (current_vaults, problems, stamp) = {
        // Nobody can add a vault meanwhile, so none is live that this configuration is too
        // old to have.
        let state = state.read().await;
        let stamp = FileStamp::of(&state.global_config_path);
        if own.is_none() {
            state.access.reload(&new_config.daemon);
        }
        let current_vaults = state
            .vaults
            .iter()
            .map(|(name, vault)| (name.clone(), vault.root.clone()))
            .collect::<HashMap<_, _>>();
        let problems = state.vault_problems.clone();
        (current_vaults, problems, stamp)
    };
    let is_own = |name: &String| own.as_ref().is_some_and(|names| names.contains(name));
    let is_meant = |name: &String| own.is_none() || is_own(name);

    let mut plan = plan_vault_changes(&current_vaults, &new_config);
    let mut not_served = problems.names();
    plan.to_add.retain(|(name, path)| {
        // After a request, the watcher of the file comes here too.
        is_own(name) || own.is_none() && !problems.is_tried(name, path, stamp.as_ref())
    });
    plan.to_remove.retain(is_meant);
    not_served.retain(|name| is_meant(name) && !new_config.vaults.contains_key(name));
    // The folder that should have replaced the one of a served vault could not be loaded, and is
    // not in the configuration any more. Whoever loads a vault clears what there is about it.
    let mut served_again = problems.names();
    served_again.retain(|name| {
        let served = current_vaults.get(name);
        served.is_some_and(|path| {
            registered_path(&new_config, name).as_ref() == Some(path)
                && problems.is_about_other_folder(name, path)
        })
    });
    for vault_name in &served_again {
        problems.clear(vault_name);
    }
    if plan.to_add.is_empty()
        && plan.to_remove.is_empty()
        && not_served.is_empty()
        && served_again.is_empty()
    {
        return Ok(HashMap::new());
    }
    for vault_name in &not_served {
        // If it is being loaded, that ends too, but maybe only after a very large note.
        problems.clear(vault_name);
    }

    // Clients of the vaults that stay hear of the new list, too.
    let served = current_vaults.keys().cloned();
    let mut told: BTreeSet<_> = served.chain(not_served).collect();
    for (vault_name, _) in &plan.to_add {
        tracing::info!("adding vault: {vault_name}");
        // This is told when it is loaded, which may take a while.
        told.remove(vault_name);
    }
    let loads = record_loads(&problems, plan.to_add, stamp.as_ref());

    for vault_name in &plan.to_remove {
        tracing::info!("removing vault: {vault_name}");
        if let Some((root, old)) = live(state, vault_name).await
            && Some(&root) == current_vaults.get(vault_name)
        {
            // Another vault may get its name and its indexes below.
            old.set_replaced(true).await;
        }
        let mut watchers = vault_watchers.lock().await;
        let mut state = state.write().await;
        // It may have been replaced since by the vault that the configuration has now.
        let live = state.vaults.get(vault_name).map(|vault| &vault.root);
        if live == current_vaults.get(vault_name) {
            remove_live(&mut state, vault_name);
            watchers.remove(vault_name);
        }
    }

    for vault_name in &told {
        emit_vaults_changed(state, vault_name).await;
    }
    Ok(start_loads(state, vault_watchers, &problems, loads))
}

/// `files` are the configuration file and those that it leads to as a link.
fn affects_config(event: &notify::Event, files: &[PathBuf]) -> bool {
    // Reading the file is an event too, and a reconcile reads it: it must not start another
    // one. Closing it after writing counts as a change, because a program that writes through
    // a memory map causes no other event.
    if let EventKind::Access(kind) = event.kind
        && kind != AccessKind::Close(AccessMode::Write)
    {
        return false;
    }

    // By the name, as some systems tell another path of the same folder.
    let is_config = |path: &PathBuf| {
        files
            .iter()
            .any(|file| file.file_name() == path.file_name())
    };
    event.paths.iter().any(is_config)
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, fs};

    use axum::{body::Body, http::Request};
    use notesmith_config::{GlobalConfig, VaultRegistration};
    use tokio::{sync::RwLock, time::Duration};
    use tower::ServiceExt;

    use super::*;
    use crate::vault_folder::check_vault_folder_in_time;
    use crate::{EventType, StorageDirs, access::GuardedRouter, build_app_state, watch_vault};
    use axum::extract::{Path as UrlPath, State};

    #[test]
    fn plan_vault_changes_detects_additions_and_removals() {
        let current_vaults = HashMap::from([
            ("old".to_string(), PathBuf::from("/vaults/old")),
            ("work".to_string(), PathBuf::from("/vaults/work")),
        ]);
        let new_config = GlobalConfig {
            daemon: Default::default(),
            default_vault: Some("work".to_string()),
            vaults: BTreeMap::from([
                (
                    "home".to_string(),
                    VaultRegistration {
                        path: PathBuf::from("/vaults/home"),
                    },
                ),
                (
                    "work".to_string(),
                    VaultRegistration {
                        path: PathBuf::from("/vaults/work"),
                    },
                ),
            ]),
            agents: Default::default(),
            mcp: Default::default(),
        };

        let plan = plan_vault_changes(&current_vaults, &new_config);

        assert_eq!(
            plan.to_add,
            vec![("home".to_string(), PathBuf::from("/vaults/home"))]
        );
        assert_eq!(plan.to_remove, vec!["old".to_string()]);
    }

    #[tokio::test]
    async fn reconcile_vaults_updates_state_watchers_and_events() {
        let temp_dir = tempfile::tempdir().unwrap();
        let suffix = temp_dir.path().file_name().unwrap().to_string_lossy();
        let work_name = format!("work-{suffix}");
        let home_name = format!("home-{suffix}");
        let work_root = temp_dir.path().join("work");
        let home_root = temp_dir.path().join("home");
        fs::create_dir_all(work_root.join("Inbox")).unwrap();
        fs::create_dir_all(home_root.join("Inbox")).unwrap();
        fs::write(work_root.join("Inbox/Old.md"), "# Old\n\nlegacy vault\n").unwrap();
        fs::write(home_root.join("Inbox/New.md"), "# New\n\nfresh vault\n").unwrap();

        let config_path = temp_dir.path().join("config").join("config.toml");
        let initial_config = GlobalConfig {
            daemon: Default::default(),
            default_vault: Some(work_name.clone()),
            vaults: BTreeMap::from([(
                work_name.clone(),
                VaultRegistration {
                    path: work_root.clone(),
                },
            )]),
            agents: Default::default(),
            mcp: Default::default(),
        };
        initial_config.save_to(&config_path).unwrap();

        let mut app_state =
            build_app_state(&initial_config, &StorageDirs::under(temp_dir.path())).unwrap();
        app_state.global_config_path = config_path.clone();
        let state = Arc::new(RwLock::new(app_state));
        let vault_watchers: SharedVaultWatchers = Arc::new(Mutex::new(HashMap::new()));

        let watcher = watch_vault(state.clone(), work_name.clone()).await.unwrap();
        vault_watchers
            .lock()
            .await
            .insert(work_name.clone(), watcher);

        let mut event_rx = {
            let state = state.read().await;
            state.event_tx.subscribe()
        };

        let updated_config = GlobalConfig {
            daemon: Default::default(),
            default_vault: Some(home_name.clone()),
            vaults: BTreeMap::from([(
                home_name.clone(),
                VaultRegistration {
                    path: home_root.clone(),
                },
            )]),
            agents: Default::default(),
            mcp: Default::default(),
        };
        updated_config.save_to(&config_path).unwrap();

        reconcile_vaults(&state, &vault_watchers).await;

        let state = state.read().await;
        assert!(!state.vaults.contains_key(&work_name));
        assert!(state.vaults.contains_key(&home_name));
        drop(state);

        let watchers = vault_watchers.lock().await;
        assert!(!watchers.contains_key(&work_name));
        assert!(watchers.contains_key(&home_name));
        drop(watchers);

        let first = tokio::time::timeout(Duration::from_secs(1), event_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let second = tokio::time::timeout(Duration::from_secs(1), event_rx.recv())
            .await
            .unwrap()
            .unwrap();

        let mut received = vec![first, second];
        received.sort_by(|left, right| left.vault.cmp(&right.vault));

        assert_eq!(received[0].event_type, EventType::VaultsChanged);
        assert_eq!(received[0].vault, home_name);
        assert_eq!(received[1].event_type, EventType::VaultsChanged);
        assert_eq!(received[1].vault, work_name);
    }

    #[tokio::test]
    async fn a_vault_that_was_locked_is_loaded_later() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let dirs = StorageDirs::under(root);
        let mut config = GlobalConfig::default();
        for name in ["held", "removed"] {
            let path = root.join("vaults").join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("Note.md"), "# Note\n").unwrap();
            config
                .vaults
                .insert(name.to_string(), VaultRegistration { path });
        }
        let held = config.vaults.keys().cloned().collect();
        config.vaults.remove("removed");

        let mut app_state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
        app_state.global_config_path = root.join("config.toml");
        config.save_to(&app_state.global_config_path).unwrap();
        let state = Arc::new(RwLock::new(app_state));
        let vault_watchers: SharedVaultWatchers = Default::default();
        let mut event_rx = state.read().await.event_tx.subscribe();

        let cache_path = dirs.cache_path_for_vault("held").unwrap();
        drop(notesmith_index::VaultCache::open(&cache_path).unwrap());
        let other = rusqlite::Connection::open(&cache_path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();

        let retrying = tokio::spawn(retry_held_vaults_every(
            Duration::from_millis(10),
            state.clone(),
            vault_watchers.clone(),
            held,
        ));
        // Long enough for the first tries to give up.
        tokio::time::sleep(RETRY_WAIT * 5).await;
        assert!(state.read().await.vaults.is_empty());
        other.execute_batch("ROLLBACK").unwrap();

        let event = tokio::time::timeout(Duration::from_secs(60), event_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.vault, "held");
        retrying.await.unwrap();
        let state = state.read().await;
        assert_eq!(state.vaults.keys().collect::<Vec<_>>(), ["held"]);
        assert!(vault_watchers.lock().await.contains_key("held"));
    }

    /// A configuration with one vault of one note, saved, and the state of a daemon that does
    /// not serve it.
    fn unserved_vault(root: &Path) -> (GlobalConfig, SharedAppState, SharedVaultWatchers) {
        let path = root.join("vaults/work");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("Note.md"), "# Note\n").unwrap();
        let mut config = GlobalConfig::default();
        config
            .vaults
            .insert("work".to_string(), VaultRegistration { path });

        let mut app_state =
            build_app_state(&GlobalConfig::default(), &StorageDirs::under(root)).unwrap();
        app_state.global_config_path = root.join("config/config.toml");
        config.save_to(&app_state.global_config_path).unwrap();
        (config, Arc::new(RwLock::new(app_state)), Default::default())
    }

    async fn add_vault_live(
        state: &SharedAppState,
        vault_watchers: &SharedVaultWatchers,
        vault_name: &str,
        vault_path: &Path,
    ) -> anyhow::Result<Loaded> {
        let budget = WaitBudget::default();
        add_vault_live_within(state, vault_watchers, vault_name, vault_path, budget).await
    }

    /// What the watcher of the configuration does, and the loads that this starts.
    async fn reconcile_vaults(state: &SharedAppState, vault_watchers: &SharedVaultWatchers) {
        for load in follow_at_once(state, vault_watchers).await.into_values() {
            let _ = load.await.unwrap();
        }
    }

    async fn follow_at_once(
        state: &SharedAppState,
        vault_watchers: &SharedVaultWatchers,
    ) -> StartedLoads {
        let (problems, config_path) = {
            let state = state.read().await;
            (
                state.vault_problems.clone(),
                state.global_config_path.clone(),
            )
        };
        let turn = problems.config_turn().await;
        let config = GlobalConfig::load_from(&config_path).unwrap();
        let loads = apply_config(state, vault_watchers, turn, config, None).await;
        loads.unwrap()
    }

    /// One round of [`follow_vault_folders`], to its end.
    async fn look(state: &SharedAppState, vault_watchers: &SharedVaultWatchers) {
        let mut running = HashMap::new();
        look_at_folders(state, vault_watchers, &mut running).await;
        for (_, task) in running {
            task.await.unwrap();
        }
    }

    async fn indexed(state: &SharedAppState) -> i64 {
        let dirs = state.read().await.dirs.clone();
        let path = dirs.cache_path_for_vault("work").unwrap();
        let cache = rusqlite::Connection::open(path).unwrap();
        let sql = "SELECT COUNT(*) FROM notes";
        cache.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// Makes the index that of version 6, with the notes and hashes as they are, and a task that this version would not find.
    /// Returns its path.
    fn as_older_version(root: &Path) -> PathBuf {
        let path = StorageDirs::under(root)
            .cache_path_for_vault("work")
            .unwrap();
        let older = path.with_file_name("cache.sqlite");
        fs::rename(&path, &older).unwrap();
        let connection = rusqlite::Connection::open(&older).unwrap();
        connection
            .execute_batch(
                "UPDATE _meta SET value = '6' WHERE key = 'schema_version';
                 DELETE FROM _meta WHERE key LIKE 'filled %';
                 INSERT INTO tasks (vault_name, id, note_path, line_number, text, raw_markdown)
                 VALUES ('work', 7, 'Note.md', 1, 'old', '- [ ] old');",
            )
            .unwrap();
        older
    }

    async fn get(state: &SharedAppState, path: &str) -> (u16, String) {
        let request = Request::get(path).header("host", "127.0.0.1:27183");
        let access = state.read().await.access.clone();
        let routes = crate::server::routes(state.clone(), PathBuf::new());
        let router = GuardedRouter::new(routes, access);
        let response = router.oneshot(request.body(Body::empty()).unwrap());
        let response = response.await.unwrap();
        let status = response.status().as_u16();
        let body = axum::body::to_bytes(response.into_body(), 1 << 20).await;
        let body = String::from_utf8(body.unwrap().to_vec()).unwrap();
        (status, body)
    }

    #[tokio::test]
    async fn the_first_start_of_a_new_version_can_tell_that_the_drive_is_missing() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (config, state, vault_watchers) = unserved_vault(root);
        let folder = config.vaults["work"].path.clone();
        let dirs = StorageDirs::under(root);
        drop(build_app_state(&config, &dirs).unwrap());
        let older = as_older_version(root);
        let on_drive = root.join("on-drive");
        fs::rename(&folder, &on_drive).unwrap();
        // The place where the drive is connected.
        fs::create_dir(&folder).unwrap();

        // Also at the second start, when the file of this version is there, but empty.
        for _ in 0..2 {
            let config_path = root.join("config/config.toml");
            let mut started = build_app_state(&config, &dirs).unwrap();
            started.global_config_path = config_path;
            *state.write().await = started;
            let (status, body) = get(&state, "/api/v/work/tasks").await;
            assert_eq!(status, 503, "{body}");
            assert!(body.contains("had notes and has none now"), "{body}");
            assert!(older.exists());
        }
        assert_eq!(indexed(&state).await, 0);

        // The drive is connected.
        fs::remove_dir(&folder).unwrap();
        fs::rename(&on_drive, &folder).unwrap();
        look(&state, &vault_watchers).await;
        assert_eq!(indexed(&state).await, 1);
        let (status, body) = get(&state, "/api/v/work/tasks").await;
        assert_eq!((status, body.contains("old")), (200, false), "{body}");
        // The older version still finds what it had.
        assert!(older.exists());
        vault_watchers.lock().await.clear();
        drop(state);

        // From now on this version knows the notes itself.
        drop(build_app_state(&config, &dirs).unwrap());
        assert!(!older.exists());
        fs::rename(&folder, &on_drive).unwrap();
        fs::create_dir(&folder).unwrap();
        assert!(build_app_state(&config, &dirs).unwrap().vaults.is_empty());
    }

    #[tokio::test]
    async fn what_an_older_program_indexes_is_not_seen() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (config, _, _) = unserved_vault(root);
        let dirs = StorageDirs::under(root);
        drop(build_app_state(&config, &dirs).unwrap());
        let older = as_older_version(root);
        let state = Arc::new(RwLock::new(build_app_state(&config, &dirs).unwrap()));
        let ours = dirs.cache_path_for_vault("work").unwrap();
        // As `vault reindex` of the older version does, while the daemon runs.
        let connection = rusqlite::Connection::open(&older).unwrap();
        connection
            .execute_batch("UPDATE tasks SET text = 'old again'")
            .unwrap();
        let (status, body) = get(&state, "/api/v/work/tasks").await;
        assert_eq!((status, body.contains("old")), (200, false), "{body}");

        // It stays as long as that program has it open.
        drop(state);
        drop(build_app_state(&config, &dirs).unwrap());
        let old_task: String = connection
            .query_row("SELECT text FROM tasks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(old_task, "old again");
        assert!(older.exists() && ours.exists());
        drop(connection);
        drop(build_app_state(&config, &dirs).unwrap());
        assert!(!older.exists() && ours.exists());
    }

    /// Keep the cache of a vault locked, as a process does that is indexing it.
    fn lock_cache(root: &Path, vault_name: &str) -> rusqlite::Connection {
        let path = StorageDirs::under(root)
            .cache_path_for_vault(vault_name)
            .unwrap();
        drop(notesmith_index::VaultCache::open(&path).unwrap());
        let connection = rusqlite::Connection::open(path).unwrap();
        connection.execute_batch("BEGIN IMMEDIATE").unwrap();
        connection
    }

    async fn next_changed_vault(events: &mut events::EventReceiver) -> String {
        let event = tokio::time::timeout(Duration::from_secs(60), events.recv()).await;
        event.expect("a vault was loaded").unwrap().vault
    }

    #[tokio::test]
    async fn a_vault_that_takes_long_to_load_does_not_hold_up_the_others() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (mut config, state, vault_watchers) = unserved_vault(root);
        let path = root.join("vaults/free");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("Note.md"), "# Note\n").unwrap();
        let registration = VaultRegistration { path };
        config.vaults.insert("free".to_string(), registration);
        let config_path = state.read().await.global_config_path.clone();
        config.save_to(&config_path).unwrap();
        let mut event_rx = state.read().await.event_tx.subscribe();
        let lock = lock_cache(root, "work");

        let vaults = config.vaults.iter();
        let vaults = vaults.map(|(name, vault)| (name.clone(), vault.path.clone()));
        let vaults = vaults.collect();
        load_at_start(&state, &vault_watchers, vaults, Duration::ZERO).await;
        let problems = state.read().await.vault_problems.clone();
        let problem = problems.message("work").unwrap();
        assert!(problem.contains("still being loaded"), "{problem}");
        assert_eq!(next_changed_vault(&mut event_rx).await, "free");

        let access = state.read().await.access.clone();
        let routes = crate::server::routes(state.clone(), root.to_path_buf());
        let router = GuardedRouter::new(routes, access);
        let status = async |uri: &str| {
            let request = Request::builder().uri(uri).header("host", "localhost");
            let request = request.body(Body::empty()).unwrap();
            router.clone().oneshot(request).await.unwrap().status()
        };
        assert_eq!(status("/api/v/free/notes/Note.md").await, 200);
        assert_eq!(status("/api/v/work/notes/Note.md").await, 503);

        for (method, uri) in [
            ("GET", "/api/v/work/config"),
            ("GET", "/api/v/work/events"),
            ("POST", "/api/v/work/capture"),
            ("PUT", "/api/v/work/notes/New.md"),
            ("POST", "/api/app/vaults/work/reindex"),
        ] {
            let request = Request::builder().method(method).uri(uri);
            let request = request.header("host", "localhost").body(Body::empty());
            let answer = router.clone().oneshot(request.unwrap()).await.unwrap();
            assert_eq!(answer.status(), 503, "{method} {uri}");
            assert_eq!(answer.headers()["retry-after"], "2", "{method} {uri}");
            let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
            let body: serde_json::Value = serde_json::from_slice(&body.unwrap()).unwrap();
            assert_eq!(body["error"], "vault_loading", "{method} {uri}");
        }
        let mcp = tokio::spawn({
            let router = router.clone();
            async move {
                let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"a","version":"1"}}}"#;
                let request = Request::builder().method("POST").uri("/mcp/work");
                let request = request
                    .header("host", "localhost")
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream");
                let request = request.body(Body::from(hello)).unwrap();
                router.oneshot(request).await.unwrap().status()
            }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!mcp.is_finished(), "an MCP client waits for the vault");

        lock.execute_batch("ROLLBACK").unwrap();
        assert_eq!(next_changed_vault(&mut event_rx).await, "work");
        assert_eq!(status("/api/v/work/notes/Note.md").await, 200);
        assert_eq!(mcp.await.unwrap(), 200);
        assert_eq!(problems.message("work"), None);
        assert_eq!(vault_watchers.lock().await.len(), 2);
    }

    #[tokio::test]
    async fn a_vault_that_changes_while_the_daemon_starts_is_loaded_from_its_new_folder() {
        for change in ["moved", "removed"] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = temp_dir.path();
            let (mut config, state, vault_watchers) = unserved_vault(root);
            let config_path = state.read().await.global_config_path.clone();
            let mut event_rx = state.read().await.event_tx.subscribe();
            let lock = lock_cache(root, "work");
            let vaults = vec![("work".to_string(), config.vaults["work"].path.clone())];
            load_at_start(&state, &vault_watchers, vaults, Duration::ZERO).await;

            let path = root.join("vaults/new");
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("New.md"), "# New\n").unwrap();
            if change == "moved" {
                config.vaults.get_mut("work").unwrap().path = path.clone();
            } else {
                config.vaults.clear();
            }
            config.save_to(&config_path).unwrap();
            // It does not wait for a load.
            follow_at_once(&state, &vault_watchers).await;
            let problems = state.read().await.vault_problems.clone();
            // Nobody waits for a vault that will not come.
            assert_eq!(problems.is_loading("work"), change == "moved");
            if change == "removed" {
                assert_eq!(event_rx.try_recv().unwrap().vault, "work");
            }
            assert!(event_rx.try_recv().is_err(), "{change}");
            lock.execute_batch("ROLLBACK").unwrap();

            if change == "moved" {
                assert_eq!(next_changed_vault(&mut event_rx).await, "work");
                assert_eq!(state.read().await.vaults["work"].root, path);
            } else {
                // Its task has ended when the name is free.
                let loads = problems.loads.clone();
                let ended = loads.begin("work", None);
                let ended = tokio::time::timeout(Duration::from_secs(60), ended).await;
                assert!(ended.is_ok());
                assert!(state.read().await.vaults.is_empty());
            }
            assert_eq!(problems.message("work"), None, "{change}");
        }
    }

    #[tokio::test]
    async fn a_vault_that_changes_while_it_is_loaded_is_not_served() {
        for change in ["removed", "renamed", "moved"] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = temp_dir.path();
            let (mut config, state, vault_watchers) = unserved_vault(root);
            let path = config.vaults["work"].path.clone();
            let config_path = state.read().await.global_config_path.clone();

            let other = lock_cache(root, "work");
            let loading = tokio::spawn({
                let (state, vault_watchers) = (state.clone(), vault_watchers.clone());
                let budget = WaitBudget::new(Duration::from_secs(60));
                async move {
                    add_vault_live_within(&state, &vault_watchers, "work", &path, budget).await
                }
            });
            tokio::time::sleep(Duration::from_millis(300)).await;
            let mut registration = config.vaults.remove("work").unwrap();
            match change {
                "removed" => {}
                "renamed" => {
                    config.vaults.insert("new".to_string(), registration);
                }
                _ => {
                    registration.path = root.join("vaults/moved");
                    config.vaults.insert("work".to_string(), registration);
                }
            }
            config.save_to(&config_path).unwrap();
            other.execute_batch("ROLLBACK").unwrap();

            assert_eq!(
                loading.await.unwrap().unwrap(),
                Loaded::Outdated,
                "{change}"
            );
            assert!(state.read().await.vaults.is_empty(), "{change}");
            assert!(vault_watchers.lock().await.is_empty(), "{change}");
        }
    }

    /// Settings that hold up the load of a vault when its notes were read and are not indexed yet.
    #[cfg(unix)]
    struct HeldLoad(PathBuf);

    #[cfg(unix)]
    impl HeldLoad {
        fn of(vault: &Path) -> Self {
            use std::os::unix::ffi::OsStrExt;

            let settings = vault.join(".notesmith/vault.toml");
            fs::create_dir_all(settings.parent().unwrap()).unwrap();
            let path = std::ffi::CString::new(settings.as_os_str().as_bytes()).unwrap();
            // SAFETY: the path ends with a zero, and lives longer than the call.
            assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            Self(settings)
        }

        /// If the vault is live, its watcher reads the settings as well, a moment after they are
        /// there, and would hold up the one thread of the test for ever. So they are gone after a
        /// while, unless the answer was asked before: whether the test was faster than that.
        fn let_go_unless_in_time(&self) -> impl FnOnce() -> bool + use<> {
            let settings = Self(self.0.clone());
            let (send, asked) = std::sync::mpsc::channel();
            let waiting = std::thread::spawn(move || {
                let is_late = asked.recv_timeout(Duration::from_secs(2)).is_err();
                if !is_late {
                    std::mem::forget(settings);
                }
                !is_late
            });
            move || {
                let _ = send.send(());
                waiting.join().unwrap()
            }
        }

        /// Waits until the load is there. It goes on when the file is dropped.
        async fn reached(self) -> fs::File {
            use std::os::unix::fs::OpenOptionsExt;

            let mut options = fs::OpenOptions::new();
            // An error as long as nobody reads, where it would wait for ever.
            options.write(true).custom_flags(libc::O_NONBLOCK);
            for _ in 0..600 {
                if let Ok(end) = options.open(&self.0) {
                    fs::remove_file(&self.0).unwrap();
                    return end;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("no load has begun");
        }
    }

    /// A load that waits here would keep a test that has failed from ending.
    #[cfg(unix)]
    impl Drop for HeldLoad {
        fn drop(&mut self) {
            // With both ends open, nobody waits for the other one.
            let mut options = fs::OpenOptions::new();
            if let Ok(_ends) = options.read(true).write(true).open(&self.0) {
                let _ = fs::remove_file(&self.0);
            }
        }
    }

    #[cfg(unix)]
    fn begin_loading(
        state: &SharedAppState,
        vault_watchers: &SharedVaultWatchers,
        path: &Path,
    ) -> JoinHandle<()> {
        let (state, watchers, path) = (state.clone(), vault_watchers.clone(), path.to_path_buf());
        tokio::spawn(async move {
            let problems = state.read().await.vault_problems.clone();
            let number = problems.record_loading("work", &path, None);
            let _ = load_first(&state, &watchers, "work", path, number).await;
        })
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_that_is_removed_while_it_is_loaded_leaves_the_indexes_of_its_name_alone() {
        use crate::{access::FromThisComputer, routes::vaults};

        for is_added_again in [true, false] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = temp_dir.path();
            let (config, state, vault_watchers) = unserved_vault(root);
            let old = config.vaults["work"].path.clone();
            let held = HeldLoad::of(&old);
            let loading = begin_loading(&state, &vault_watchers, &old);
            let end = held.reached().await;

            vaults::remove_vault(
                Ok(FromThisComputer::assumed()),
                State(state.clone()),
                UrlPath("work".to_string()),
                axum::extract::Query(serde_json::from_str("{}").unwrap()),
            )
            .await
            .unwrap();
            assert!(!state.read().await.vault_problems.is_loading("work"));
            let new = root.join("vaults/new");
            if is_added_again {
                fs::create_dir_all(&new).unwrap();
                fs::write(new.join("New.md"), "# New\n").unwrap();
                let body = serde_json::json!({ "name": "work", "path": new });
                // It does not wait for the drive of the other one.
                let added = vaults::add_vault(
                    FromThisComputer::assumed(),
                    State(state.clone()),
                    axum::Json(serde_json::from_value(body).unwrap()),
                )
                .await
                .unwrap();
                assert_eq!(added.0, 201);
            }
            drop(end);
            loading.await.unwrap();

            let state = state.read().await;
            assert_eq!(state.vault_problems.message("work"), None);
            if is_added_again {
                let live = &state.vaults["work"];
                assert_eq!(live.root, new);
                let notes = live.cache.hashes_in_folder("work", "").unwrap();
                assert_eq!(notes.into_keys().collect::<Vec<_>>(), ["New.md"]);
                assert_eq!(live.search_index.search("new", 9).unwrap().len(), 1);
                assert_eq!(live.search_index.search("note", 9).unwrap().len(), 0);
            } else {
                assert!(state.vaults.is_empty());
                assert!(!state.dirs.cache_path_for_vault("work").unwrap().exists());
            }
        }
    }

    #[tokio::test]
    async fn what_changed_during_a_load_is_looked_for_until_that_works() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, _) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        let note = path.join("Note.md");
        fs::write(&note, "alder\n").unwrap();
        let dirs = state.read().await.dirs.clone();
        let vault = crate::create_vault_state("work", &path, &dirs).unwrap();
        fs::write(&note, "birch and more\n").unwrap();
        let (watcher_state, index) = (vault.watcher_state.clone(), vault.search_index.clone());
        // The indexes cannot be changed for a while.
        watcher_state.set_replaced(true).await;
        state.write().await.vaults.insert("work".to_string(), vault);
        let _watcher = watch_vault(state.clone(), "work".to_string())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(index.search("birch", 9).unwrap().is_empty());
        watcher_state.set_replaced(false).await;
        for _ in 0..600 {
            if watcher_state.at_load().is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(watcher_state.at_load().is_none());
        assert_eq!(index.search("birch", 9).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_live_vault_that_has_another_folder_now_is_no_reason_to_be_content() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (mut config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        let add = async || add_vault_live(&state, &vault_watchers, "work", &path).await;
        assert_eq!(add().await.unwrap(), Loaded::Added);
        assert_eq!(add().await.unwrap(), Loaded::AlreadyLive);
        config.vaults.get_mut("work").unwrap().path = temp_dir.path().join("new");
        let config_path = state.read().await.global_config_path.clone();
        config.save_to(&config_path).unwrap();
        assert_eq!(add().await.unwrap(), Loaded::Outdated);
    }

    /// The tasks of a vault, such as its hooks, begin when they hear of it.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_added_vault_is_heard_of_once_also_when_the_client_goes_away() {
        use crate::{access::FromThisComputer, routes::vaults};

        for (stays, fails) in [(true, false), (false, false), (true, true), (false, true)] {
            let what = format!("stays {stays}, fails {fails}");
            let temp_dir = tempfile::tempdir().unwrap();
            let (config, state, _) = unserved_vault(temp_dir.path());
            let path = config.vaults["work"].path.clone();
            let config_path = state.read().await.global_config_path.clone();
            GlobalConfig::default().save_to(&config_path).unwrap();
            let _watcher = follow_for_real(&state).await;
            let held = HeldLoad::of(&path);
            let mut events = state.read().await.event_tx.subscribe();
            let body = serde_json::json!({ "name": "work", "path": path });
            let body = axum::Json(serde_json::from_value(body).unwrap());
            let request =
                vaults::add_vault(FromThisComputer::assumed(), State(state.clone()), body);
            let request = tokio::spawn(async move { request.await.is_ok() });
            let end = held.reached().await;
            if fails {
                fs::remove_dir_all(&path).unwrap();
            }
            if stays {
                drop(end);
                assert_eq!(request.await.unwrap(), !fails, "{what}");
            } else {
                request.abort();
                let _ = request.await;
                assert!(events.try_recv().is_err(), "{what}");
                drop(end);
            }
            assert_eq!(next_changed_vault(&mut events).await, "work", "{what}");
            assert_eq!(state.read().await.vaults.contains_key("work"), !fails);
            let problems = state.read().await.vault_problems.clone();
            assert_eq!(problems.message("work").is_some(), fails, "{what}");
            let told = all_changed_vaults(&state, &mut events, 0).await;
            assert_eq!(told, [""; 0], "{what}");
            if fails {
                // Whoever saves the file again wants another try.
                let config = GlobalConfig::load_from(&config_path).unwrap();
                config.save_to(&config_path).unwrap();
                assert_eq!(next_changed_vault(&mut events).await, "work", "{what}");
            }
        }
    }

    /// The watcher of the configuration file, as the daemon runs it.
    async fn follow_for_real(state: &SharedAppState) -> GlobalConfigWatcher {
        let watchers = state.read().await.vault_watchers.clone();
        let watcher = watch_global_config(state.clone(), watchers).await;
        watcher.unwrap().unwrap()
    }

    /// The status of the list of notes of a vault, as a client gets it.
    async fn notes_status(state: &SharedAppState, vault_name: &str) -> u16 {
        let access = state.read().await.access.clone();
        let routes = crate::server::routes(state.clone(), PathBuf::from("no-app"));
        let request = Request::builder().uri(format!("/api/v/{vault_name}/notes"));
        let request = request.header("host", "localhost").body(Body::empty());
        let answer = GuardedRouter::new(routes, access).oneshot(request.unwrap());
        answer.await.unwrap().status().as_u16()
    }

    /// Each on a drive of its own, and more of them than the daemon has threads for its tasks.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn vaults_on_drives_that_hang_hold_up_no_other_one() {
        use crate::{access::FromThisComputer, changed_folders::hanging::Hanging, routes::vaults};

        for (when, what) in [
            ("changed", "path"),
            ("changed", "folder"),
            ("loaded", "files"),
            ("loaded", "path"),
            ("loaded", "watch"),
            ("loaded", "git"),
            ("added", "add"),
        ] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp_dir.path()).unwrap();
            let (mut config, state, watchers) = unserved_vault(&root);
            reconcile_vaults(&state, &watchers).await;
            let bad: Vec<_> = (0..3)
                .map(|at| (format!("bad{at}"), root.join(format!("bad{at}"))))
                .collect();
            // Only two large ones are loaded at the same time.
            let large = ("large".to_string(), root.join("large"));
            for (name, path) in bad.iter().chain([&large]) {
                fs::create_dir_all(path.join("a")).unwrap();
                fs::write(path.join("a/Note.md"), "# Note\n").unwrap();
                if when == "loaded" {
                    // Its size counts, and nobody has to read all of it, as it is no text.
                    fs::write(path.join("a/Large.md"), [0xff]).unwrap();
                    let note = fs::OpenOptions::new()
                        .write(true)
                        .open(path.join("a/Large.md"));
                    note.unwrap().set_len(9 * 1024 * 1024).unwrap();
                }
                let registration = VaultRegistration { path: path.clone() };
                config.vaults.insert(name.clone(), registration);
            }
            if when != "added" {
                let config_path = state.read().await.global_config_path.clone();
                config.save_to(&config_path).unwrap();
            }
            if when == "changed" {
                reconcile_vaults(&state, &watchers).await;
                for (name, _) in &bad {
                    // Else it can be the first look of the watcher that hangs.
                    let watcher_state = state.read().await.vaults[name].watcher_state.clone();
                    while watcher_state.at_load().is_some() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
            }
            let hanging: Vec<_> = bad
                .iter()
                .map(|(_, path)| Hanging::new(what, path))
                .collect();
            for (name, path) in bad {
                let (state, watchers) = (state.clone(), watchers.clone());
                match when {
                    "changed" => fs::rename(path.join("a"), path.join("b")).unwrap(),
                    "loaded" => {
                        _ = tokio::spawn(async move {
                            add_vault_live(&state, &watchers, &name, &path).await
                        })
                    }
                    _ => {
                        _ = tokio::spawn(async move {
                            let body = serde_json::json!({ "name": name, "path": path });
                            let body = axum::Json(serde_json::from_value(body).unwrap());
                            vaults::add_vault(FromThisComputer::assumed(), State(state), body).await
                        })
                    }
                }
            }

            let others = async {
                for hanging in &hanging {
                    hanging.reached().await;
                }
                let (state, watchers) = (state.clone(), watchers.clone());
                // On the only thread for tasks, as the requests.
                let other = tokio::spawn(async move {
                    drop(watchers.lock().await);
                    drop(state.write().await);
                    if when == "loaded" {
                        let (name, path) = large;
                        let loaded = add_vault_live(&state, &watchers, &name, &path).await;
                        assert_eq!(loaded.unwrap(), Loaded::Added);
                    }
                    notes_status(&state, "work").await
                });
                assert_eq!(other.await.unwrap(), 200);
            };
            // Only so that the test ends also if they wait for ever.
            let others = tokio::time::timeout(Duration::from_secs(120), others).await;
            let all_hang = hanging.iter().all(|it| it.is_asked() == Some(true));
            drop(hanging);
            assert!(others.is_ok() && all_hang, "{when}: {what}");
        }
    }

    /// The list of the files is the one that the watcher of the folder marks as old.
    #[tokio::test]
    async fn a_loaded_vault_hears_of_a_new_file() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, watchers) = unserved_vault(temp_dir.path());
        reconcile_vaults(&state, &watchers).await;
        let root = &config.vaults["work"].path;
        let files = state.read().await.vaults["work"].files.clone();
        // No link leads to such a file, so a comparison of the files that links lead to does not
        // mark the list.
        let has_it = async || files.list(root).await.unwrap().contains("Makefile");
        assert!(!has_it().await);
        fs::write(root.join("Makefile"), "").unwrap();
        let heard = async {
            while !has_it().await {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let heard = tokio::time::timeout(Duration::from_secs(60), heard).await;
        heard.expect("the list stays as it was");
    }

    /// The indexes belong to the name, so they are those of the new folder before it is served.
    #[tokio::test]
    async fn a_vault_never_answers_with_the_notes_of_the_folder_that_replaces_it() {
        use crate::changed_folders::hanging::Hanging;

        for what in ["watch", "index", "git", "git, and back"] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp_dir.path()).unwrap();
            let (mut config, state, watchers) = unserved_vault(&root);
            reconcile_vaults(&state, &watchers).await;
            let (old, new) = (config.vaults["work"].path.clone(), root.join("vaults/new"));
            fs::create_dir(&new).unwrap();
            fs::write(new.join("New.md"), "# New\n").unwrap();
            let config_path = state.read().await.global_config_path.clone();
            config.vaults.get_mut("work").unwrap().path = new.clone();
            config.save_to(&config_path).unwrap();
            let notes = async || {
                let state = state.read().await;
                let vault = state.vaults.get("work")?;
                let notes = vault.cache.hashes_in_folder("work", "").unwrap();
                let notes: Vec<_> = notes.into_keys().collect();
                Some((vault.root.clone(), notes))
            };
            let is_right = |served: &Option<(PathBuf, Vec<String>)>| match served {
                Some((root, notes)) if *root == old => *notes == ["Note.md"],
                Some((root, notes)) => *root == new && *notes == ["New.md"],
                None => true,
            };

            let hanging = Hanging::new(what.split(',').next().unwrap(), &new);
            let load = tokio::spawn({
                let (state, watchers, new) = (state.clone(), watchers.clone(), new.clone());
                async move { add_vault_live(&state, &watchers, "work", &new).await }
            });
            hanging.reached().await;
            let served = notes().await;
            assert!(is_right(&served), "{what}, meanwhile: {served:?}");
            let problem = state.read().await.vault_problems.message("work");
            assert!(served.is_some() || problem.is_some(), "{what}");
            match what {
                "watch" => fs::remove_dir_all(&new).unwrap(),
                "index" => {
                    // No full-text index can be made.
                    let dirs = state.read().await.dirs.clone();
                    let folder = dirs.search_index_path_for_vault("work").unwrap();
                    let folder = folder.parent().unwrap();
                    fs::rename(folder, root.join("away")).unwrap();
                    fs::write(folder, "").unwrap();
                }
                "git" => {}
                _ => {
                    config.vaults.get_mut("work").unwrap().path = old.clone();
                    config.save_to(&config_path).unwrap();
                }
            }
            drop(hanging);
            let loaded = load.await.unwrap();
            let served = notes().await;
            assert!(is_right(&served), "{what}, then: {served:?}");
            match what {
                "watch" | "index" => assert!(loaded.is_err(), "{what}"),
                "git" => assert_eq!(loaded.unwrap(), Loaded::Added),
                _ => {
                    assert_eq!(loaded.unwrap(), Loaded::Outdated);
                    reconcile_vaults(&state, &watchers).await;
                    let served = notes().await;
                    assert_eq!(served, Some((old.clone(), vec!["Note.md".to_string()])));
                }
            }
        }
    }

    /// A folder that should replace the one of a vault goes while it is opened, and the
    /// configuration has the old one again.
    #[tokio::test]
    async fn a_vault_that_is_served_has_no_problem_of_another_folder() {
        use crate::changed_folders::hanging::Hanging;

        for change in [
            "back after it failed",
            "back before it fails",
            "removed",
            "a third one",
        ] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp_dir.path()).unwrap();
            let (mut config, state, watchers) = unserved_vault(&root);
            reconcile_vaults(&state, &watchers).await;
            let (old, new) = (config.vaults["work"].path.clone(), root.join("vaults/new"));
            fs::create_dir(&new).unwrap();
            let config_path = state.read().await.global_config_path.clone();
            config.vaults.get_mut("work").unwrap().path = new.clone();
            config.save_to(&config_path).unwrap();
            let problem = async || {
                let list = crate::routes::vaults::list_vaults(State(state.clone())).await;
                let list = list.unwrap().0;
                (list[0]["name"].clone(), list[0]["problem"].clone())
            };
            let fine = (serde_json::json!("work"), serde_json::Value::Null);

            // As who tries again to load a vault, and has not heard of a newer configuration.
            let hanging = Hanging::new("watch", &new);
            let load = tokio::spawn({
                let (state, watchers, new) = (state.clone(), watchers.clone(), new.clone());
                async move { add_vault_live(&state, &watchers, "work", &new).await }
            });
            hanging.reached().await;
            fs::remove_dir(&new).unwrap();
            let fail = async || {
                drop(hanging);
                let loaded = load.await.unwrap();
                match change {
                    "back after it failed" => assert!(loaded.is_err()),
                    _ => assert_eq!(loaded.unwrap(), Loaded::Outdated, "{change}"),
                }
            };
            let mut events = state.read().await.event_tx.subscribe();
            match change {
                "back after it failed" => {
                    fail().await;
                    assert_ne!(problem().await, fine, "{change}");
                    config.vaults.get_mut("work").unwrap().path = old.clone();
                    config.save_to(&config_path).unwrap();
                    reconcile_vaults(&state, &watchers).await;
                    assert_eq!(problem().await, fine, "{change}");
                    // Whoever shows the list asks for it again.
                    assert_eq!(events.try_recv().unwrap().vault, "work");
                }
                "removed" => {
                    GlobalConfig::default().save_to(&config_path).unwrap();
                    reconcile_vaults(&state, &watchers).await;
                    fail().await;
                    let problems = state.read().await.vault_problems.names();
                    assert_eq!(problems, [""; 0], "{change}");
                    config.vaults.get_mut("work").unwrap().path = old.clone();
                    config.save_to(&config_path).unwrap();
                    reconcile_vaults(&state, &watchers).await;
                }
                _ => {
                    let path = if change == "a third one" {
                        root.join("vaults/third")
                    } else {
                        old.clone()
                    };
                    fs::create_dir_all(&path).unwrap();
                    fs::write(path.join("Note.md"), "# Note\n").unwrap();
                    config.vaults.get_mut("work").unwrap().path = path;
                    config.save_to(&config_path).unwrap();
                    reconcile_vaults(&state, &watchers).await;
                    fail().await;
                }
            }
            assert_eq!(problem().await, fine, "{change}");
            let served = state.read().await.vaults["work"].root.clone();
            assert_eq!(served, config.vaults["work"].path, "{change}");
            assert_eq!(notes_status(&state, "work").await, 200, "{change}");
        }
    }

    /// The configuration has another folder for a moment, just when it is looked at.
    #[tokio::test]
    async fn a_failed_load_is_told_if_the_configuration_has_its_folder_again() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (mut config, state, watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        fs::remove_dir_all(&path).unwrap();
        let (problems, config_path) = {
            let state = state.read().await;
            (
                state.vault_problems.clone(),
                state.global_config_path.clone(),
            )
        };
        config.vaults.get_mut("work").unwrap().path = temp_dir.path().join("other");
        config.save_to(&config_path).unwrap();

        let turn = problems.config_turn().await;
        let load = tokio::spawn({
            let (state, watchers, path) = (state.clone(), watchers.clone(), path.clone());
            async move { add_vault_live(&state, &watchers, "work", &path).await }
        });
        // If it has not come to the turn by then, it finds the same.
        tokio::time::sleep(Duration::from_millis(500)).await;
        config.vaults.get_mut("work").unwrap().path = path;
        config.save_to(&config_path).unwrap();
        drop(turn);
        load.await.unwrap().unwrap_err();
        assert!(problems.message("work").is_some());
    }

    #[tokio::test]
    async fn only_a_problem_of_another_folder_ends_with_the_configuration() {
        use crate::{changed_folders::Follower, routes::vaults};

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (mut config, state, watchers) = unserved_vault(root);
        reconcile_vaults(&state, &watchers).await;
        let path = config.vaults["work"].path.clone();
        let (away, other) = (root.join("away"), root.join("other"));
        let (problems, config_path) = {
            let state = state.read().await;
            (
                state.vault_problems.clone(),
                state.global_config_path.clone(),
            )
        };

        // The folder goes while a request keeps the vault from being unloaded.
        let turn = Follower::new(&state, "work").await;
        assert!(turn.is_some());
        fs::rename(&path, &away).unwrap();
        let failed = add_vault_live(&state, &watchers, "work", &path).await;
        failed.unwrap_err();
        let problem = problems.message("work");
        assert!(problem.is_some());
        let again = serde_json::json!({ "name": "work", "path": path });
        let again = serde_json::from_value(again).unwrap();
        let refused = vaults::add_vault_with(&state, again, || {}).await;
        assert_eq!(refused.unwrap_err().0, 409);
        reconcile_vaults(&state, &watchers).await;
        assert!(state.read().await.vaults.contains_key("work"));
        assert_eq!(problems.message("work"), problem);
        drop(turn);
        look(&state, &watchers).await;
        reconcile_vaults(&state, &watchers).await;
        assert!(state.read().await.vaults.is_empty());
        assert_eq!(problems.message("work"), problem);
        fs::rename(&away, &path).unwrap();
        look(&state, &watchers).await;
        assert_eq!(problems.message("work"), None);

        // The load that is running says itself how it ends.
        problems.record_loading("work", &other, None);
        reconcile_vaults(&state, &watchers).await;
        assert!(problems.is_loading("work"));

        // The configuration has the other folder, and a request of another vault leaves it so.
        config.vaults.get_mut("work").unwrap().path = other.clone();
        config.save_to(&config_path).unwrap();
        let failed = add_vault_live(&state, &watchers, "work", &other).await;
        failed.unwrap_err();
        let problem = problems.message("work");
        let turn = problems.config_turn().await;
        let own = Some(vec!["another".to_string()]);
        let applied = apply_config(&state, &watchers, turn, config, own).await;
        applied.unwrap();
        assert!(state.read().await.vaults.contains_key("work"));
        assert!(problem.is_some() && !problems.is_loading("work"));
        assert_eq!(problems.message("work"), problem);
    }

    async fn wait_for_notes(state: &SharedAppState, vault_name: &str, status: u16) {
        for _ in 0..600 {
            if notes_status(state, vault_name).await == status {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{vault_name} never got the status {status}");
    }

    /// Waits until the watcher has followed every change of the configuration so far, and all
    /// loads have ended but those that are `held` by the test, however long that takes.
    async fn everything_followed(state: &SharedAppState, held: usize) {
        let (problems, config_path) = {
            let state = state.read().await;
            let path = state.global_config_path.clone();
            (state.vault_problems.clone(), path)
        };
        // What was changed before this file is told before it, and it is no change itself.
        let mark = tempfile::NamedTempFile::new_in(config_path.parent().unwrap()).unwrap();
        // By the name, as some systems tell another path of the same folder.
        let is_mark = |path: &PathBuf| path.file_name() == mark.path().file_name();
        let is_seen = || problems.seen_files.lock().unwrap().iter().any(is_mark);
        for _ in 0..6000 {
            if is_seen() && problems.count_ongoing() <= held {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let ongoing = problems.count_ongoing();
        panic!("seen: {}, ongoing: {ongoing}, held: {held}", is_seen());
    }

    /// Only so that a test ends at some time, also if what it waits for goes on for ever.
    const LONGEST_TEST: Duration = Duration::from_secs(600);

    /// The vaults that were told of, until nothing goes on that tells of another one, except for
    /// the loads that the test has `held`. There may not be a late one either.
    async fn all_changed_vaults(
        state: &SharedAppState,
        events: &mut events::EventReceiver,
        held: usize,
    ) -> Vec<String> {
        everything_followed(state, held).await;
        let mut told = Vec::new();
        let quiet = CONFIG_DEBOUNCE_WINDOW * 4;
        let end = Instant::now() + LONGEST_TEST;
        while let Ok(event) = tokio::time::timeout(quiet, events.recv()).await {
            told.push(event.unwrap().vault);
            assert!(Instant::now() < end, "there is always one more");
        }
        told
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_that_was_renamed_or_deleted_serves_nothing_from_the_answer_on() {
        for change in ["renamed", "deleted"] {
            until_in_time(async || serve_nothing_from_the_answer_on(change).await).await;
        }
    }

    #[cfg(unix)]
    async fn serve_nothing_from_the_answer_on(change: &str) -> Option<()> {
        use crate::{access::FromThisComputer, routes::vaults};

        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, _) = unserved_vault(temp_dir.path());
        let watchers = state.read().await.vault_watchers.clone();
        reconcile_vaults(&state, &watchers).await;
        let _watcher = follow_for_real(&state).await;
        assert_eq!(notes_status(&state, "work").await, 200);
        // The request is not to wait for the configuration.
        tokio::time::sleep(CONFIG_DEBOUNCE_WINDOW * 2).await;
        let held = HeldLoad::of(&config.vaults["work"].path);
        let in_time = held.let_go_unless_in_time();
        let mut events = state.read().await.event_tx.subscribe();
        let name = UrlPath("work".to_string());
        if change == "renamed" {
            let body = serde_json::json!({ "name": "new" });
            let body = axum::Json(serde_json::from_value(body).unwrap());
            let renamed = vaults::update_vault(State(state.clone()), name, body).await;
            assert_eq!(renamed.unwrap().0["status"], "updated");
        } else {
            let query = axum::extract::Query(serde_json::from_str("{}").unwrap());
            let local = Ok(FromThisComputer::assumed());
            let deleted = vaults::remove_vault(local, State(state.clone()), name, query);
            assert_eq!(deleted.await.unwrap(), 204);
        }
        if !in_time() {
            return None;
        }
        assert_eq!(notes_status(&state, "work").await, 404, "{change}");
        assert!(!watchers.lock().await.contains_key("work"), "{change}");
        assert_eq!(events.try_recv().unwrap().vault, "work", "{change}");
        if change == "renamed" {
            let end = held.reached().await;
            assert_eq!(notes_status(&state, "new").await, 503);
            assert_eq!(all_changed_vaults(&state, &mut events, 1).await, [""; 0]);
            drop(end);
            assert_eq!(all_changed_vaults(&state, &mut events, 0).await, ["new"]);
            assert_eq!(notes_status(&state, "new").await, 200);
        } else {
            assert_eq!(all_changed_vaults(&state, &mut events, 0).await, [""; 0]);
        }
        assert_eq!(notes_status(&state, "work").await, 404, "{change}");
        Some(())
    }

    /// A daemon that serves these vaults and follows its configuration, with a folder `other` that
    /// is no vault yet.
    async fn followed_vaults(root: &Path, names: &[&str]) -> (SharedAppState, GlobalConfigWatcher) {
        let (mut config, state, _) = unserved_vault(root);
        config.vaults.clear();
        for name in names.iter().chain(&["other"]) {
            let path = root.join("vaults").join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("Note.md"), "# Note\n").unwrap();
            if *name != "other" {
                let registration = VaultRegistration { path };
                config.vaults.insert(name.to_string(), registration);
            }
        }
        let config_path = state.read().await.global_config_path.clone();
        config.save_to(&config_path).unwrap();
        let watchers = state.read().await.vault_watchers.clone();
        reconcile_vaults(&state, &watchers).await;
        let watcher = follow_for_real(&state).await;
        (state, watcher)
    }

    /// The status of the answer, and its error.
    async fn add_other(state: SharedAppState, root: PathBuf) -> (u16, String) {
        use crate::{access::FromThisComputer, routes::vaults};

        let body = serde_json::json!({ "name": "other", "path": root.join("vaults/other") });
        let body = axum::Json(serde_json::from_value(body).unwrap());
        match vaults::add_vault(FromThisComputer::assumed(), State(state), body).await {
            Ok((status, _)) => (status.as_u16(), String::new()),
            Err((status, body)) => (status.as_u16(), body.0["error"].to_string()),
        }
    }

    fn names_in(config_path: &Path) -> Vec<String> {
        let config = GlobalConfig::load_from(config_path).unwrap();
        config.vaults.into_keys().collect()
    }

    /// An editor may empty the file, write it in pieces, or put a new one in its place.
    #[tokio::test]
    async fn a_request_while_the_configuration_is_being_saved_loses_no_vault() {
        for left in [
            "",
            "[vaults.a]\npath = \"A\"\n",
            "[vaults.a]\npath = ",
            "missing",
        ] {
            until_in_time(async || loses_no_vault(left).await).await;
        }
    }

    async fn loses_no_vault(left: &str) -> Option<()> {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let whole = fs::read_to_string(&config_path).unwrap();
        let mut events = state.read().await.event_tx.subscribe();
        let began = Instant::now();
        if left == "missing" {
            fs::remove_file(&config_path).unwrap();
        } else {
            let a = root.join("vaults/a");
            fs::write(&config_path, left.replace('A', a.to_str().unwrap())).unwrap();
        }
        let adding = tokio::spawn(add_other(state.clone(), root.to_path_buf()));
        tokio::time::sleep(Duration::from_millis(60)).await;
        let is_added = adding.is_finished();
        fs::write(&config_path, whole).unwrap();
        if !is_short(began) {
            let _ = adding.await;
            return None;
        }
        assert!(!is_added, "{left:?}");
        assert_eq!(adding.await.unwrap(), (201, String::new()), "{left:?}");
        for name in ["a", "b", "other"] {
            assert_eq!(notes_status(&state, name).await, 200, "{left:?} {name}");
        }
        assert_eq!(names_in(&config_path), ["a", "b", "other"], "{left:?}");
        // The watcher finds nothing to do.
        let told = all_changed_vaults(&state, &mut events, 0).await;
        assert_eq!(told, ["a", "b", "other"], "{left:?}");
        assert_eq!(state.read().await.vaults.len(), 3, "{left:?}");
        Some(())
    }

    /// As when the disk is full, or a link leads nowhere.
    #[tokio::test]
    async fn a_configuration_that_is_missing_or_empty_takes_no_vault_away() {
        for left in ["missing", "empty"] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = temp_dir.path();
            let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
            let config_path = state.read().await.global_config_path.clone();
            let mut events = state.read().await.event_tx.subscribe();
            match left {
                "missing" => fs::remove_file(&config_path).unwrap(),
                _ => fs::write(&config_path, "\n").unwrap(),
            }
            assert_eq!(
                all_changed_vaults(&state, &mut events, 0).await,
                [""; 0],
                "{left}"
            );
            let (status, error) = add_other(state.clone(), root.to_path_buf()).await;
            assert_eq!((status, &*error), (503, "\"config_not_whole\""), "{left}");
            assert_eq!(config_path.exists(), left == "empty", "nothing was written");
            let made = root.join("vaults/other/.notesmith").exists();
            assert!(!made, "{left}: something was made in the folder");
            assert_eq!(names_in(&config_path), [""; 0], "{left}");
            for name in ["a", "b"] {
                assert_eq!(notes_status(&state, name).await, 200, "{left} {name}");
            }
            // One that says that there is none is another matter.
            GlobalConfig::default().save_to(&config_path).unwrap();
            for name in ["a", "b"] {
                wait_for_notes(&state, name, 404).await;
            }
            let (status, _) = add_other(state.clone(), root.to_path_buf()).await;
            assert_eq!(status, 201, "{left}");
        }
    }

    #[tokio::test]
    async fn a_vault_that_was_taken_out_by_hand_does_not_come_back_with_a_request() {
        for is_followed in [true, false] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = temp_dir.path();
            let (state, watcher) = followed_vaults(root, &["a", "b"]).await;
            let config_path = state.read().await.global_config_path.clone();
            // Some drives tell nobody of changes.
            let _watcher = is_followed.then_some(watcher);
            let mut config = GlobalConfig::load_from(&config_path).unwrap();
            config.vaults.remove("b");
            config.save_to(&config_path).unwrap();
            let (status, _) = add_other(state.clone(), root.to_path_buf()).await;
            assert_eq!(status, 201, "{is_followed}");
            assert_eq!(names_in(&config_path), ["a", "other"], "{is_followed}");
            assert_eq!(notes_status(&state, "a").await, 200, "{is_followed}");
            assert_eq!(notes_status(&state, "b").await, 404, "{is_followed}");
        }
    }

    /// Some drives tell nobody of changes.
    #[tokio::test]
    async fn a_request_follows_a_configuration_that_nobody_writes_any_more() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, watcher) = followed_vaults(root, &["a", "b"]).await;
        drop(watcher);
        let config_path = state.read().await.global_config_path.clone();
        let mut config = GlobalConfig::load_from(&config_path).unwrap();
        let path = root.join("vaults/b");
        let new = VaultRegistration { path };
        config.vaults.insert("new".to_string(), new);
        config.save_to(&config_path).unwrap();
        tokio::time::sleep(CONFIG_DEBOUNCE_WINDOW * 2).await;
        let (status, _) = add_other(state.clone(), root.to_path_buf()).await;
        assert_eq!(status, 201);
        wait_for_notes(&state, "new", 200).await;
        assert_eq!(names_in(&config_path), ["a", "b", "new", "other"]);
    }

    /// Tries this again until the test was fast enough for what it does, which the attempt says
    /// with `Some`: if a pause of the test in the middle of a save takes [`CONFIG_DEBOUNCE_WINDOW`]
    /// on a busy computer, the daemon is right to take the file for whole.
    async fn until_in_time<T>(attempt: impl AsyncFn() -> Option<T>) -> T {
        let attempts = async {
            for _ in 0..200 {
                if let Some(result) = attempt().await {
                    return result;
                }
            }
            panic!("this computer is too busy for the test");
        };
        let ended = tokio::time::timeout(LONGEST_TEST, attempts).await;
        ended.expect("the test does not end")
    }

    /// For the pause of a program that began at `since` to change the file, or to look at it.
    fn is_short(since: Instant) -> bool {
        since.elapsed() < CONFIG_DEBOUNCE_WINDOW
    }

    /// What another program has written so far, with the vaults `a` and `b`.
    fn begin_to_save(root: &Path, config_path: &Path) -> fs::File {
        use std::io::Write;

        let mut file = fs::File::create(config_path).unwrap();
        for name in ["a", "b"] {
            let path = root.join("vaults").join(name);
            writeln!(file, "[vaults.{name}]\npath = {path:?}").unwrap();
        }
        file
    }

    /// It begins when the file of the request is written, and nobody has looked at it since.
    #[tokio::test]
    async fn what_another_program_writes_right_after_a_request_is_not_taken_for_its_own() {
        until_in_time(write_right_after_a_request).await;
    }

    async fn write_right_after_a_request() -> Option<()> {
        use crate::routes::vaults::ConfigChange;
        use std::io::Write;

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let mut change = ConfigChange::begin(&state).await.unwrap();
        let mut file = None;
        let began = Instant::now();
        let begin = || file = Some(begin_to_save(root, &config_path));
        change.save_with(begin).unwrap();
        drop(change);
        let mut file = file.unwrap();
        let adding = tokio::spawn(add_other(state.clone(), root.to_path_buf()));
        tokio::time::sleep(Duration::from_millis(200)).await;
        file.write_all(b"\n[mcp.companion_memory]\nenabled = true\n")
            .unwrap();
        drop(file);
        let is_in_time = is_short(began);
        let added = adding.await.unwrap();
        if !is_in_time {
            return None;
        }
        assert_eq!(added, (201, String::new()));
        assert_eq!(names_in(&config_path), ["a", "b", "other"]);
        let saved = fs::read_to_string(&config_path).unwrap();
        assert_eq!(saved.matches("[mcp.companion_memory]").count(), 1);
        assert!(saved.contains("enabled = true"), "{saved}");
        Some(())
    }

    /// A program that saves the file in two pieces, the first of which has all vaults.
    #[tokio::test]
    async fn a_request_waits_for_the_rest_of_the_configuration() {
        until_in_time(write_the_rest_later).await;
    }

    async fn write_the_rest_later() -> Option<()> {
        use std::io::Write;

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let began = Instant::now();
        let mut file = begin_to_save(root, &config_path);
        let adding = tokio::spawn(add_other(state.clone(), root.to_path_buf()));
        tokio::time::sleep(Duration::from_millis(200)).await;
        file.write_all(b"\n[mcp.companion_memory]\nenabled = true\n")
            .unwrap();
        drop(file);
        let is_in_time = is_short(began);
        let added = adding.await.unwrap();
        if !is_in_time {
            return None;
        }
        assert_eq!(added, (201, String::new()));
        assert_eq!(names_in(&config_path), ["a", "b", "other"]);
        let saved = fs::read_to_string(&config_path).unwrap();
        assert_eq!(saved.matches("[mcp.companion_memory]").count(), 1);
        assert!(saved.contains("enabled = true"), "{saved}");
        Some(())
    }

    #[tokio::test]
    async fn a_configuration_that_is_written_all_the_time_is_left_alone_by_requests() {
        until_in_time(write_all_the_time).await;
    }

    async fn write_all_the_time() -> Option<()> {
        use std::io::Write;

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let mut text = fs::read_to_string(&config_path).unwrap();
        let mut paused = Instant::now();
        let mut is_in_time = true;
        let mut file = fs::File::create(&config_path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
        let adding = tokio::spawn(add_other(state.clone(), root.to_path_buf()));
        while !adding.is_finished() {
            let next = Instant::now();
            file.write_all(b"# more\n").unwrap();
            text.push_str("# more\n");
            is_in_time &= is_short(paused);
            paused = next;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if !is_in_time || !is_short(paused) {
            return None;
        }
        let (status, error) = adding.await.unwrap();
        assert_eq!((status, &*error), (503, "\"config_not_whole\""));
        assert_eq!(fs::read_to_string(&config_path).unwrap(), text);
        let made = root.join("vaults/other/.notesmith").exists();
        assert!(!made, "something was made in the folder");
        drop(file);
        let (status, _) = add_other(state.clone(), root.to_path_buf()).await;
        assert_eq!(status, 201);
        Some(())
    }

    #[tokio::test]
    async fn requests_do_not_wait_after_one_another() {
        use crate::routes::vaults;

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let (status, _) = add_other(state.clone(), root.to_path_buf()).await;
        assert_eq!(status, 201);
        for name in ["a", "other"] {
            // Whoever waits until the file has not changed for a while is never fast enough.
            until_in_time(async || {
                let body = serde_json::from_value(serde_json::json!({ "name": name })).unwrap();
                let started = Instant::now();
                let set = vaults::set_default_vault(State(state.clone()), axum::Json(body)).await;
                assert!(set.is_ok());
                drop(config_to_change(&state).await.unwrap());
                is_short(started).then_some(())
            })
            .await;
        }
        // Somebody else changes it.
        let text = fs::read_to_string(&config_path).unwrap();
        let started = Instant::now();
        fs::write(&config_path, format!("{text}# mine\n")).unwrap();
        drop(config_to_change(&state).await.unwrap());
        assert!(started.elapsed() > CONFIG_DEBOUNCE_WINDOW / 2);
    }

    /// The clock may have been set back since it was written.
    #[tokio::test]
    async fn a_request_follows_a_configuration_with_a_time_that_is_still_to_come() {
        until_in_time(follow_a_time_that_is_still_to_come).await;
    }

    async fn follow_a_time_that_is_still_to_come() -> Option<()> {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, watcher) = followed_vaults(root, &["a", "b"]).await;
        // Some drives tell nobody of changes.
        drop(watcher);
        let config_path = state.read().await.global_config_path.clone();
        let mut config = GlobalConfig::load_from(&config_path).unwrap();
        let path = root.join("vaults/b");
        let new = VaultRegistration { path };
        config.vaults.insert("new".to_string(), new);
        config.save_to(&config_path).unwrap();
        let tomorrow = std::time::SystemTime::now() + Duration::from_secs(24 * 60 * 60);
        let file = fs::File::options().write(true).open(&config_path).unwrap();
        file.set_modified(tomorrow).unwrap();
        drop(file);
        let began = Instant::now();
        let adding = tokio::spawn(add_other(state.clone(), root.to_path_buf()));
        // Somebody may still be writing it.
        tokio::time::sleep(Duration::from_millis(60)).await;
        let early = (adding.is_finished(), notes_status(&state, "new").await);
        if !is_short(began) {
            let _ = adding.await;
            return None;
        }
        assert_eq!(early, (false, 404));
        assert_eq!(adding.await.unwrap(), (201, String::new()));
        wait_for_notes(&state, "new", 200).await;
        assert_eq!(names_in(&config_path), ["a", "b", "new", "other"]);
        Some(())
    }

    /// An editor saves a comment, and then a change in two pieces.
    #[tokio::test]
    async fn a_second_save_gets_as_much_time_as_the_first() {
        until_in_time(save_twice).await;
    }

    async fn save_twice() -> Option<()> {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let whole = fs::read_to_string(&config_path).unwrap();
        let mut events = state.read().await.event_tx.subscribe();
        let first = Instant::now();
        fs::write(&config_path, format!("# comment\n{whole}")).unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        let cut = whole.find("[vaults.b]").unwrap();
        let second = Instant::now();
        fs::write(&config_path, &whole[..cut]).unwrap();
        if !is_short(first) {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let status = notes_status(&state, "b").await;
        let adding = tokio::spawn(add_other(state.clone(), root.to_path_buf()));
        tokio::time::sleep(Duration::from_millis(60)).await;
        fs::write(&config_path, whole).unwrap();
        let is_in_time = is_short(second);
        let added = adding.await.unwrap();
        if !is_in_time {
            return None;
        }
        assert_eq!(status, 200);
        assert_eq!(added, (201, String::new()));
        assert_eq!(names_in(&config_path), ["a", "b", "other"]);
        assert_eq!(
            all_changed_vaults(&state, &mut events, 0).await,
            ["a", "b", "other"],
            "nothing was taken away and loaded again"
        );
        Some(())
    }

    #[tokio::test]
    async fn a_configuration_that_is_saved_all_the_time_is_followed_too() {
        until_in_time(save_all_the_time).await;
    }

    async fn save_all_the_time() -> Option<()> {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b", "c"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let mut config = GlobalConfig::load_from(&config_path).unwrap();
        config.vaults.remove("c");
        config.save_to(&config_path).unwrap();
        let whole = fs::read_to_string(&config_path).unwrap();
        let cut = whole.find("[vaults.b]").unwrap();
        let started = Instant::now();
        let mut paused = started;
        let mut is_followed = false;
        for number in 0.. {
            // The size is another one every time, as if somebody typed.
            let text = format!("{}# {}", &whole, "x".repeat(number));
            let next = Instant::now();
            fs::write(&config_path, &text).unwrap();
            let is_in_time = is_short(paused);
            tokio::time::sleep(Duration::from_millis(80)).await;
            paused = Instant::now();
            fs::write(&config_path, &whole[..cut]).unwrap();
            tokio::time::sleep(Duration::from_millis(80)).await;
            let status = notes_status(&state, "b").await;
            is_followed |= notes_status(&state, "c").await == 404;
            if !is_in_time || !is_short(next) {
                return None;
            }
            assert_eq!(status, 200);
            if is_followed && started.elapsed() > LONGEST_CONFIG_SAVE * 2 {
                break;
            }
            assert!(number < 400, "never followed");
        }
        assert!(started.elapsed() > LONGEST_CONFIG_SAVE);
        fs::write(&config_path, whole).unwrap();
        Some(())
    }

    /// Such as one in a folder of dotfiles.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_configuration_behind_a_link_is_followed_too() {
        use std::os::unix::fs::symlink;

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, watcher) = followed_vaults(root, &["a", "b"]).await;
        drop(watcher);
        let link = state.read().await.global_config_path.clone();
        let mut config = GlobalConfig::load_from(&link).unwrap();
        for folder in ["first", "second"] {
            fs::create_dir(root.join(folder)).unwrap();
        }
        fs::rename(&link, root.join("first/real.toml")).unwrap();
        symlink("../first/real.toml", &link).unwrap();
        let _watcher = follow_for_real(&state).await;

        let b = config.vaults.remove("b").unwrap();
        config.save_to(&root.join("first/real.toml")).unwrap();
        wait_for_notes(&state, "b", 404).await;

        // It leads to another file from now on.
        config.vaults.insert("b".to_string(), b);
        config.save_to(&root.join("second/new.toml")).unwrap();
        fs::remove_file(&link).unwrap();
        symlink("../second/new.toml", &link).unwrap();
        wait_for_notes(&state, "b", 200).await;
        config.vaults.remove("b");
        config.save_to(&root.join("second/new.toml")).unwrap();
        wait_for_notes(&state, "b", 404).await;
        assert_eq!(notes_status(&state, "a").await, 200);
    }

    #[tokio::test]
    async fn a_folder_that_was_made_for_a_refused_vault_can_be_added_again() {
        use crate::routes::vaults;

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let whole = fs::read_to_string(&config_path).unwrap();
        let folder = root.join("vaults/new");
        let body = || {
            let body = serde_json::json!({
                "name": "new", "path": folder, "create": true, "kit": "work-notes",
            });
            serde_json::from_value(body).unwrap()
        };
        let breaks = || {
            fs::write(folder.join("Mine.md"), "# Mine\n").unwrap();
            fs::write(&config_path, "").unwrap();
        };
        let refused = vaults::add_vault_with(&state, body(), breaks).await;
        let (status, error) = refused.unwrap_err();
        assert_eq!(status, 503);
        assert_eq!(error.0["error"], "config_not_whole");
        let message = error.0["message"].as_str().unwrap();
        assert!(!message.contains("Nothing was saved"), "{message}");
        assert!(message.contains(folder.to_str().unwrap()), "{message}");
        assert!(folder.join(".notesmith/vault.toml").exists());

        fs::write(&config_path, whole).unwrap();
        let (status, _) = vaults::add_vault_with(&state, body(), || {}).await.unwrap();
        assert_eq!(status, 201);
        assert_eq!(notes_status(&state, "new").await, 200);
        assert_eq!(names_in(&config_path), ["a", "b", "new"]);
        assert_eq!(
            fs::read_to_string(folder.join("Mine.md")).unwrap(),
            "# Mine\n"
        );
    }

    #[tokio::test]
    async fn nothing_is_made_for_a_vault_that_is_refused_from_the_start() {
        use crate::routes::vaults;

        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let folder = root.join("vaults/new");
        let add = async |kit: &str| {
            let body = serde_json::json!({
                "name": "new", "path": folder, "create": true, "kit": kit,
            });
            let body = serde_json::from_value(body).unwrap();
            let refused = vaults::add_vault_with(&state, body, || {}).await;
            refused.unwrap_err().1.0
        };
        assert_eq!(add("unknown").await["error"], "unknown_kit");
        assert!(!folder.exists());
        fs::write(&config_path, "").unwrap();
        let error = add("work-notes").await;
        assert_eq!(error["error"], "config_not_whole");
        assert!(!error["message"].as_str().unwrap().contains("folder"));
        assert!(!folder.exists());
    }

    #[tokio::test]
    async fn a_request_does_only_what_it_asks_for_and_leaves_the_rest_to_the_watcher() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, watcher) = followed_vaults(root, &["a", "b", "c"]).await;
        drop(watcher);
        let watchers = state.read().await.vault_watchers.clone();
        let config_path = state.read().await.global_config_path.clone();
        let mut config = GlobalConfig::load_from(&config_path).unwrap();
        let mut c = config.vaults.remove("c").unwrap();
        c.path = root.join("vaults/other");
        config.vaults.insert("c".to_string(), c.clone());
        config.vaults.insert("new".to_string(), c);
        config.vaults.remove("a");
        config.vaults.remove("b");
        config.save_to(&config_path).unwrap();
        let problems = state.read().await.vault_problems.clone();
        let own = Some(vec!["a".to_string()]);
        let turn = problems.config_turn().await;
        let loads = apply_config(&state, &watchers, turn, config, own).await;
        assert!(loads.unwrap().is_empty());
        let roots = async || {
            let state = state.read().await;
            let vaults = state.vaults.iter();
            let vaults = vaults.map(|(name, vault)| (name.clone(), vault.root.clone()));
            vaults.collect::<BTreeMap<_, _>>()
        };
        let path = |name: &str| root.join("vaults").join(name);
        let expected = [("b", path("b")), ("c", path("c"))];
        let expected = expected.map(|(name, path)| (name.to_string(), path));
        assert_eq!(roots().await, BTreeMap::from(expected));

        reconcile_vaults(&state, &watchers).await;
        let expected = [("c", path("other")), ("new", path("other"))];
        let expected = expected.map(|(name, path)| (name.to_string(), path));
        assert_eq!(roots().await, BTreeMap::from(expected));
    }

    /// A request writes the file as well, and the watcher follows that.
    #[tokio::test]
    async fn every_change_of_the_configuration_is_another_try_for_a_vault_that_failed() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (state, _watcher) = followed_vaults(root, &["a", "b"]).await;
        let config_path = state.read().await.global_config_path.clone();
        let mut config = GlobalConfig::load_from(&config_path).unwrap();
        let mut events = state.read().await.event_tx.subscribe();
        config.vaults.get_mut("b").unwrap().path = root.join("nowhere");
        config.save_to(&config_path).unwrap();
        assert_eq!(all_changed_vaults(&state, &mut events, 0).await, ["a", "b"]);
        let (status, _) = add_other(state.clone(), root.to_path_buf()).await;
        assert_eq!(status, 201);
        let told = all_changed_vaults(&state, &mut events, 0).await;
        // `a` hears of the new list when the request is done, and when the watcher has followed that. `other` is told of when it is
        // loaded. If that was before the watcher came, it is one of those that hear of the new list, too.
        let places = |wanted: &str| {
            let all = told.iter().enumerate().filter(|(_, name)| *name == wanted);
            all.map(|(at, _)| at).collect::<Vec<_>>()
        };
        let (a, other) = (places("a"), places("other"));
        assert_eq!((a.len(), places("b").len()), (2, 1), "{told:?}");
        assert!(!other.is_empty() && other.len() <= 2, "{told:?}");
        assert!(other[0] > a[1] || other.len() == 2, "{told:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_that_takes_long_to_load_does_not_hold_up_later_changes() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (mut config, state, _) = unserved_vault(root);
        let watchers = state.read().await.vault_watchers.clone();
        reconcile_vaults(&state, &watchers).await;
        let _watcher = follow_for_real(&state).await;
        let config_path = state.read().await.global_config_path.clone();
        let add = |config: &mut GlobalConfig, name: &str| {
            let path = root.join("vaults").join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("Note.md"), "# Note\n").unwrap();
            let registration = VaultRegistration { path: path.clone() };
            config.vaults.insert(name.to_string(), registration);
            path
        };
        let held = HeldLoad::of(&add(&mut config, "slow"));
        config.save_to(&config_path).unwrap();
        let end = held.reached().await;

        let mut events = state.read().await.event_tx.subscribe();
        config.vaults.remove("work");
        let held = HeldLoad::of(&add(&mut config, "other"));
        config.save_to(&config_path).unwrap();
        let other_end = held.reached().await;
        assert_eq!(notes_status(&state, "work").await, 404);
        assert_eq!(notes_status(&state, "other").await, 503);
        assert_eq!(notes_status(&state, "slow").await, 503);
        drop(other_end);
        assert_eq!(
            all_changed_vaults(&state, &mut events, 1).await,
            ["work", "other"]
        );
        assert_eq!(notes_status(&state, "other").await, 200);
        assert_eq!(notes_status(&state, "slow").await, 503);
        // One that is not wanted any more is gone at once, too.
        config.vaults.remove("slow");
        config.save_to(&config_path).unwrap();
        wait_for_notes(&state, "slow", 404).await;
        drop(end);
        let mut told = all_changed_vaults(&state, &mut events, 0).await;
        told.sort();
        assert_eq!(told, ["other", "slow"]);
        assert_eq!(notes_status(&state, "slow").await, 404);
    }

    /// The load is of a vault that is not in the configuration any more, which nobody followed yet.
    #[tokio::test]
    async fn whoever_adds_a_vault_gets_it_also_when_an_older_load_of_its_name_goes_on() {
        use crate::{access::FromThisComputer, routes::vaults};

        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, _) = unserved_vault(temp_dir.path());
        let path = &config.vaults["work"].path;
        let config_path = state.read().await.global_config_path.clone();
        GlobalConfig::default().save_to(&config_path).unwrap();
        let problems = state.read().await.vault_problems.clone();
        problems.record_loading("work", path, None);
        let body = serde_json::json!({ "name": "work", "path": path });
        let body = axum::Json(serde_json::from_value(body).unwrap());
        let added = vaults::add_vault(FromThisComputer::assumed(), State(state.clone()), body);
        assert_eq!(added.await.unwrap().0, 201);
        assert_eq!(notes_status(&state, "work").await, 200);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_the_newest_load_of_a_name_says_how_that_ended() {
        for change in ["another folder", "removed and added again"] {
            let temp_dir = tempfile::tempdir().unwrap();
            let root = temp_dir.path();
            let (mut config, state, _) = unserved_vault(root);
            let config_path = state.read().await.global_config_path.clone();
            let old = config.vaults["work"].path.clone();
            let held = HeldLoad::of(&old);
            let _watcher = follow_for_real(&state).await;
            config.save_to(&config_path).unwrap();
            let end = held.reached().await;
            let mut events = state.read().await.event_tx.subscribe();
            if change == "another folder" {
                let new = root.join("vaults/new");
                fs::create_dir_all(&new).unwrap();
                config.vaults.get_mut("work").unwrap().path = new.clone();
                config.save_to(&config_path).unwrap();
                // The drive of the old folder still hangs.
                assert_eq!(
                    all_changed_vaults(&state, &mut events, 1).await,
                    ["work"],
                    "{change}"
                );
                assert_eq!(state.read().await.vaults["work"].root, new);
                drop(end);
            } else {
                GlobalConfig::default().save_to(&config_path).unwrap();
                assert_eq!(
                    all_changed_vaults(&state, &mut events, 1).await,
                    ["work"],
                    "{change}"
                );
                let held = HeldLoad::of(&old);
                config.save_to(&config_path).unwrap();
                let new_end = held.reached().await;
                fs::remove_dir_all(&old).unwrap();
                drop((end, new_end));
                assert_eq!(
                    all_changed_vaults(&state, &mut events, 0).await,
                    ["work"],
                    "{change}"
                );
                let problems = state.read().await.vault_problems.clone();
                assert!(!problems.is_loading("work"));
                assert!(problems.message("work").is_some());
            }
            assert_eq!(
                all_changed_vaults(&state, &mut events, 0).await,
                [""; 0],
                "{change}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_that_gets_another_folder_while_it_is_added_is_served_from_there() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (mut config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let old = config.vaults["work"].path.clone();
        let held = HeldLoad::of(&old);
        let adding = {
            let (state, watchers) = (state.clone(), vault_watchers.clone());
            tokio::spawn(async move { reconcile_vaults(&state, &watchers).await })
        };
        let end = held.reached().await;
        let new = temp_dir.path().join("vaults/new");
        fs::create_dir_all(&new).unwrap();
        config.vaults.get_mut("work").unwrap().path = new.clone();
        let config_path = state.read().await.global_config_path.clone();
        config.save_to(&config_path).unwrap();
        drop(end);
        adding.await.unwrap();
        assert_eq!(state.read().await.vaults["work"].root, new);
    }

    #[tokio::test]
    async fn clients_hear_once_of_each_vault_also_of_one_that_cannot_be_loaded() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (mut config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let config_path = state.read().await.global_config_path.clone();
        reconcile_vaults(&state, &vault_watchers).await;
        let mut added = config.vaults["work"].clone();
        config.vaults.clear();
        config.vaults.insert("free".to_string(), added.clone());
        added.path = temp_dir.path().join("nowhere");
        config.vaults.insert("gone".to_string(), added);
        config.save_to(&config_path).unwrap();
        let mut event_rx = state.read().await.event_tx.subscribe();
        reconcile_vaults(&state, &vault_watchers).await;
        let mut told = Vec::new();
        while let Ok(event) = event_rx.try_recv() {
            told.push(event.vault);
        }
        // The one that is not there any more comes first, as the others may take a while.
        assert_eq!(told[0], "work");
        told.sort();
        assert_eq!(told, ["free", "gone", "work"]);
        let problems = state.read().await.vault_problems.clone();
        assert!(!problems.is_loading("gone"));
        assert!(problems.message("gone").is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_that_is_added_to_the_configuration_by_hand_is_being_loaded_from_then_on() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let held = HeldLoad::of(&config.vaults["work"].path);
        let following = {
            let state = state.clone();
            tokio::spawn(async move { reconcile_vaults(&state, &vault_watchers).await })
        };
        let end = held.reached().await;
        let problems = state.read().await.vault_problems.clone();
        assert!(problems.is_loading("work"));
        drop(end);
        following.await.unwrap();
        assert!(!problems.is_loading("work"));
        assert!(state.read().await.vaults.contains_key("work"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_that_is_added_or_renamed_is_being_loaded_from_then_on() {
        use crate::{access::FromThisComputer, routes::vaults};

        for change in ["added", "added by a client that goes away", "renamed"] {
            let temp_dir = tempfile::tempdir().unwrap();
            let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
            let old = config.vaults["work"].path.clone();
            let held = HeldLoad::of(&old);
            let problems = state.read().await.vault_problems.clone();
            let adding = if change != "renamed" {
                let config_path = state.read().await.global_config_path.clone();
                GlobalConfig::default().save_to(&config_path).unwrap();
                let body = serde_json::json!({ "name": "new", "path": old });
                let state = state.clone();
                Some(tokio::spawn(async move {
                    let body = axum::Json(serde_json::from_value(body).unwrap());
                    let added =
                        vaults::add_vault(FromThisComputer::assumed(), State(state), body).await;
                    added.unwrap().0
                }))
            } else {
                problems.record_loading("work", &old, None);
                let body = serde_json::json!({ "name": "new" });
                let renamed = vaults::update_vault(
                    State(state.clone()),
                    UrlPath("work".to_string()),
                    axum::Json(serde_json::from_value(body).unwrap()),
                )
                .await
                .unwrap();
                assert_eq!(renamed.0["status"], "updated");
                None
            };
            let end = held.reached().await;
            assert!(problems.is_loading("new"), "{change}");
            assert!(!problems.is_loading("work"), "{change}");
            // Whoever follows the configuration leaves it to that task.
            let others = follow_at_once(&state, &vault_watchers).await;
            assert!(others.is_empty(), "{change}");
            assert!(problems.is_loading("new"), "{change}");
            match adding {
                Some(adding) if change == "added" => {
                    drop(end);
                    assert_eq!(adding.await.unwrap(), 201);
                }
                Some(adding) => {
                    adding.abort();
                    let _ = adding.await;
                    drop(end);
                }
                None => drop(end),
            }
            for _ in 0..600 {
                if !problems.is_loading("new") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(state.read().await.vaults["new"].root, old, "{change}");
            assert_eq!(problems.message("new"), None, "{change}");
        }
    }

    #[tokio::test]
    async fn two_loads_of_one_name_do_not_change_its_indexes_together() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        let loads = state.read().await.vault_problems.loads.clone();
        let first = loads.begin("work", None).await;
        let second = tokio::spawn({
            let (state, vault_watchers) = (state.clone(), vault_watchers.clone());
            async move { add_vault_live(&state, &vault_watchers, "work", &path).await }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!second.is_finished());
        let cache = state.read().await.dirs.cache_path_for_vault("work");
        assert!(!cache.unwrap().exists());
        drop(first);
        assert_eq!(second.await.unwrap().unwrap(), Loaded::Added);
    }

    /// As when the client of the request that adds a vault goes away.
    #[tokio::test]
    async fn a_load_that_nobody_waits_for_still_keeps_others_out_until_it_ends() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (config, state, vault_watchers) = unserved_vault(root);
        let path = config.vaults["work"].path.clone();
        let loads = state.read().await.vault_problems.loads.clone();
        let cache = lock_cache(root, "work");
        let load = tokio::spawn({
            let (state, vault_watchers) = (state.clone(), vault_watchers.clone());
            async move { add_vault_live(&state, &vault_watchers, "work", &path).await }
        });
        let is_free = async || {
            let next = loads.begin("work", None);
            tokio::time::timeout(Duration::from_millis(200), next)
                .await
                .is_ok()
        };
        for _ in 0..200 {
            if !is_free().await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        load.abort();
        assert!(load.await.unwrap_err().is_cancelled());
        assert!(!is_free().await);
        cache.execute_batch("ROLLBACK").unwrap();
        let ended = async { while !is_free().await {} };
        let ended = tokio::time::timeout(Duration::from_secs(60), ended).await;
        ended.unwrap();
    }

    #[tokio::test]
    async fn a_vault_is_replaced_after_a_reindex_of_it_has_written() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (mut config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let old = config.vaults["work"].path.clone();
        add_vault_live(&state, &vault_watchers, "work", &old)
            .await
            .unwrap();
        let cache = state.read().await.vaults["work"].cache.clone();
        let new = temp_dir.path().join("vaults/new");
        fs::create_dir(&new).unwrap();
        fs::write(new.join("New.md"), "# New\n").unwrap();
        config.vaults.get_mut("work").unwrap().path = new.clone();
        let config_path = state.read().await.global_config_path.clone();
        config.save_to(&config_path).unwrap();

        // As the route does it.
        let follower = crate::changed_folders::Follower::new(&state, "work").await;
        let follower = follower.unwrap();
        let (is_writing, wait) = tokio::sync::oneshot::channel();
        let (go_on, may_go_on) = std::sync::mpsc::channel::<()>();
        let reindex = std::thread::spawn(move || {
            let writing = follower.writing().unwrap();
            is_writing.send(()).unwrap();
            may_go_on.recv().unwrap();
            cache.reindex("work", &[]).unwrap();
            drop(writing);
        });
        wait.await.unwrap();
        let replacing = tokio::spawn({
            let (state, vault_watchers) = (state.clone(), vault_watchers.clone());
            async move { add_vault_live(&state, &vault_watchers, "work", &new).await }
        });
        tokio::time::sleep(REPLACE_WAIT + Duration::from_millis(500)).await;
        assert!(!replacing.is_finished());
        go_on.send(()).unwrap();
        assert_eq!(replacing.await.unwrap().unwrap(), Loaded::Added);
        reindex.join().unwrap();
        let state = state.read().await;
        let notes = state.vaults["work"].cache.hashes_in_folder("work", "");
        assert_eq!(notes.unwrap().into_keys().collect::<Vec<_>>(), ["New.md"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_note_that_changes_while_its_vault_is_loaded_is_found_by_its_new_words() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        let note = path.join("Note.md");
        fs::write(&note, "alder\n").unwrap();
        let held = HeldLoad::of(&path);
        let loading = begin_loading(&state, &vault_watchers, &path);
        let end = held.reached().await;
        // Neither the size nor the time of the note tells it, as after a move or a sync.
        let time = fs::metadata(&note).unwrap().modified().unwrap();
        fs::write(&note, "birch\n").unwrap();
        let file = fs::OpenOptions::new().write(true).open(&note).unwrap();
        file.set_modified(time).unwrap();
        drop(end);
        loading.await.unwrap();

        let index = state.read().await.vaults["work"].search_index.clone();
        for _ in 0..600 {
            if !index.search("birch", 9).unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(index.search("birch", 9).unwrap().len(), 1);
        assert_eq!(index.search("alder", 9).unwrap().len(), 0);
    }

    #[tokio::test]
    async fn a_live_vault_is_replaced_only_when_its_path_changes() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (mut config, state, vault_watchers) = unserved_vault(root);
        let path = config.vaults["work"].path.clone();
        let add = async |path: &Path| {
            add_vault_live(&state, &vault_watchers, "work", path)
                .await
                .unwrap()
        };
        assert_eq!(add(&path).await, Loaded::Added);
        let first = state.read().await.vaults["work"].cache.clone();
        assert_eq!(add(&path).await, Loaded::AlreadyLive);
        assert!(Arc::ptr_eq(
            &first,
            &state.read().await.vaults["work"].cache
        ));

        let moved = root.join("vaults/moved");
        fs::rename(&path, &moved).unwrap();
        config.vaults.get_mut("work").unwrap().path = moved.clone();
        let config_path = state.read().await.global_config_path.clone();
        config.save_to(&config_path).unwrap();
        assert_eq!(add(&moved).await, Loaded::Added);
        assert_eq!(state.read().await.vaults["work"].root, moved);
    }

    #[tokio::test]
    async fn a_locked_vault_that_moves_is_loaded_from_its_new_path() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (mut config, state, vault_watchers) = unserved_vault(root);
        let other = lock_cache(root, "work");
        let retrying = tokio::spawn(retry_held_vaults_every(
            Duration::from_millis(10),
            state.clone(),
            vault_watchers.clone(),
            vec!["work".to_string()],
        ));
        tokio::time::sleep(Duration::from_millis(300)).await;

        let moved = root.join("vaults/moved");
        let registration = config.vaults.get_mut("work").unwrap();
        fs::rename(&registration.path, &moved).unwrap();
        registration.path = moved.clone();
        let config_path = state.read().await.global_config_path.clone();
        config.save_to(&config_path).unwrap();
        other.execute_batch("ROLLBACK").unwrap();

        tokio::time::timeout(Duration::from_secs(60), retrying)
            .await
            .unwrap()
            .unwrap();
        // If the folder was seen to be gone in between, whoever follows the folders goes on.
        look(&state, &vault_watchers).await;
        assert_eq!(state.read().await.vaults["work"].root, moved);
    }

    /// The daemon starts, or the configuration changes, while a drive is not connected.
    #[tokio::test]
    async fn a_vault_is_loaded_when_its_folder_is_there() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let dirs = StorageDirs::under(root);
        let (config, state, vault_watchers) = unserved_vault(root);
        let path = config.vaults["work"].path.clone();
        let away = root.join("away");
        let mut event_rx = state.read().await.event_tx.subscribe();
        let problem = async || state.read().await.vault_problems.message("work");
        // What is there without the drive: nothing, an empty folder, or a file.
        for left in ["nothing", "nothing", "folder", "file"] {
            fs::rename(&path, &away).unwrap();
            match left {
                "folder" => fs::create_dir(&path).unwrap(),
                "file" => fs::write(&path, "").unwrap(),
                _ => {}
            }
            // An empty folder is nothing special until its notes are known.
            let started = build_app_state(&config, &dirs).unwrap();
            assert!(started.vaults.is_empty(), "{left}");
            assert_eq!(started.vault_problems.waiting(), ["work"], "{left}");
            let error = add_vault_live(&state, &vault_watchers, "work", &path).await;
            assert!(error.unwrap_err().is::<FolderProblem>(), "{left}");
            assert!(problem().await.is_some(), "{left}");
            look(&state, &vault_watchers).await;
            assert!(state.read().await.vaults.is_empty(), "{left}");
            assert_eq!(path.exists(), left != "nothing", "a folder was created");

            match left {
                "folder" => fs::remove_dir(&path).unwrap(),
                "file" => fs::remove_file(&path).unwrap(),
                _ => {}
            }
            if left != "nothing" {
                assert_eq!(indexed(&state).await, 1, "{left}");
            }
            fs::rename(&away, &path).unwrap();
            look(&state, &vault_watchers).await;
            assert!(state.read().await.vaults.contains_key("work"), "{left}");
            assert!(vault_watchers.lock().await.contains_key("work"), "{left}");
            assert_eq!(problem().await, None, "{left}");
            assert_eq!(event_rx.try_recv().unwrap().vault, "work");
            assert_eq!(indexed(&state).await, 1, "{left}");
            // As after another start.
            vault_watchers.lock().await.clear();
            state.write().await.vaults.clear();
        }

        // A settings folder says that the vault is really empty.
        fs::remove_file(path.join("Note.md")).unwrap();
        fs::create_dir_all(path.join(".notesmith")).unwrap();
        let loaded = add_vault_live(&state, &vault_watchers, "work", &path).await;
        assert_eq!(loaded.unwrap(), Loaded::Added);

        // A vault that is removed is not waited for.
        state.write().await.vaults.clear();
        let missing = check_vault_folder_in_time(&root.join("missing")).unwrap_err();
        let problems = state.read().await.vault_problems.clone();
        problems.record("work", &root.join("missing"), &missing.into());
        let config_path = state.read().await.global_config_path.clone();
        GlobalConfig::default().save_to(&config_path).unwrap();
        look(&state, &vault_watchers).await;
        assert_eq!(problem().await, None);
    }

    #[tokio::test]
    async fn requests_for_a_vault_without_its_folder_say_why() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = &config.vaults["work"].path;
        fs::remove_dir_all(path).unwrap();
        let _ = add_vault_live(&state, &vault_watchers, "work", path).await;

        let access = state.read().await.access.clone();
        let routes = crate::server::routes(state.clone(), temp_dir.path().to_path_buf());
        let router = GuardedRouter::new(routes, access);
        for (method, uri, status) in [
            ("GET", "/api/v/work/notes", 503),
            ("GET", "/api/v/w%6Frk/events", 503),
            ("POST", "/api/v/work/daily/2026-01-02", 503),
            ("POST", "/mcp/work", 503),
            ("POST", "/api/app/vaults/work/reindex", 503),
            ("GET", "/api/v/other/notes", 404),
            ("GET", "/api/app/vaults", 200),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{method} {uri}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            assert_eq!(body.contains("does not exist"), status != 404, "{body}");
        }
        assert!(!path.exists(), "a request created the folder");

        // Reading would wait for a drive that is known to hang, but not for any other check.
        fs::create_dir(path).unwrap();
        fs::write(path.join("Note.md"), "# Note\n").unwrap();
        look(&state, &vault_watchers).await;
        let problems = state.read().await.vault_problems.clone();
        for (seconds, status) in [(60, 503), (0, 200)] {
            let ago = Duration::from_secs(seconds);
            let sender = problems.has_check("work", path, ago, None);
            let request = Request::builder()
                .uri("/api/v/work/notes/Note.md")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{seconds}");
            drop(sender);
        }

        // The folder goes after the vault was loaded, and nobody has noticed yet.
        vault_watchers.lock().await.clear();
        fs::remove_dir_all(path).unwrap();
        for left in ["nothing", "folder"] {
            if left == "folder" {
                fs::create_dir(path).unwrap();
            }
            for (method, uri, body) in [
                // Answered by the index.
                ("GET", "/api/v/work/notes", ""),
                ("POST", "/api/app/vaults/work/reindex", ""),
                (
                    "POST",
                    "/api/v/work/notes",
                    r##"{"path":"New.md","content":"# New"}"##,
                ),
                (
                    "PUT",
                    "/api/v/work/notes/Note.md",
                    r##"{"content":"# Changed"}"##,
                ),
                ("POST", "/api/v/work/daily/2026-01-02", ""),
                ("POST", "/mcp/work", "{}"),
            ] {
                let request = Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("host", "localhost")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap();
                let response = router.clone().oneshot(request).await.unwrap();
                let status = if method == "GET" { 200 } else { 503 };
                assert_eq!(response.status(), status, "{left}: {method} {uri}");
            }
            assert_eq!(path.exists(), left == "folder");
        }
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
        assert!(state.read().await.vaults.contains_key("work"));
        assert_eq!(indexed(&state).await, 1);
    }

    #[tokio::test]
    async fn a_vault_is_unloaded_when_its_folder_goes() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (config, state, vault_watchers) = unserved_vault(root);
        let path = config.vaults["work"].path.clone();
        let away = root.join("away");
        let is_live = async || state.read().await.vaults.contains_key("work");
        let loaded = add_vault_live(&state, &vault_watchers, "work", &path).await;
        assert_eq!(loaded.unwrap(), Loaded::Added);
        let mut event_rx = state.read().await.event_tx.subscribe();

        look(&state, &vault_watchers).await;
        assert!(is_live().await);
        assert!(crate::scheduler::renderer(&state, "work").await.is_some());
        assert!(event_rx.try_recv().is_err());

        for left in ["nothing", "folder", "file"] {
            fs::rename(&path, &away).unwrap();
            match left {
                "folder" => {
                    fs::create_dir(&path).unwrap();
                    fs::write(path.join(".DS_Store"), "").unwrap();
                }
                "file" => fs::write(&path, "").unwrap(),
                _ => {}
            }
            let renderer = crate::scheduler::renderer(&state, "work").await;
            assert!(renderer.is_none(), "a daily note would be written: {left}");
            look(&state, &vault_watchers).await;
            assert!(!is_live().await, "{left}");
            assert!(vault_watchers.lock().await.is_empty(), "{left}");
            assert_eq!(event_rx.try_recv().unwrap().vault, "work");
            let problems = state.read().await.vault_problems.clone();
            assert_eq!(problems.waiting(), ["work"], "{left}");

            // Neither the next look nor another start takes what is there for the vault.
            look(&state, &vault_watchers).await;
            assert!(!is_live().await, "{left}");
            let started = build_app_state(&config, &StorageDirs::under(root)).unwrap();
            assert_eq!(started.vault_problems.waiting(), ["work"], "{left}");
            assert_eq!(indexed(&state).await, 1, "{left}");

            match left {
                "folder" => fs::remove_dir_all(&path).unwrap(),
                "file" => fs::remove_file(&path).unwrap(),
                _ => {}
            }
            fs::rename(&away, &path).unwrap();
            look(&state, &vault_watchers).await;
            assert!(is_live().await, "{left}");
            assert!(vault_watchers.lock().await.contains_key("work"), "{left}");
            assert_eq!(event_rx.try_recv().unwrap().vault, "work");
        }
    }

    /// It may come back with only some of its notes, when somebody still copies them.
    #[tokio::test]
    async fn a_vault_that_comes_back_does_not_commit_missing_notes_as_deleted() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        let away = temp_dir.path().join("away");
        fs::create_dir(path.join(".notesmith")).unwrap();
        let settings = "name = \"work\"\n[git]\nenabled = true\n";
        fs::write(path.join(".notesmith/vault.toml"), settings).unwrap();
        notesmith_git::ops::init_repo(&path).unwrap();
        let commit = async || {
            let (state, path) = (State(state.clone()), UrlPath("work".to_string()));
            let answer = crate::routes::git::git_commit(state, path, None).await;
            answer.unwrap().0
        };
        look(&state, &vault_watchers).await;
        add_vault_live(&state, &vault_watchers, "work", &path)
            .await
            .unwrap();
        assert_eq!(commit().await["committed"], false);

        fs::rename(&path, &away).unwrap();
        look(&state, &vault_watchers).await;
        fs::remove_file(away.join("Note.md")).unwrap();
        fs::rename(&away, &path).unwrap();
        fs::write(path.join("Other.md"), "# Other\n").unwrap();
        look(&state, &vault_watchers).await;
        let done = commit().await;
        assert_eq!(done["files"], serde_json::json!(["Other.md"]));
        assert_eq!(done["held"], serde_json::json!(["Note.md"]));

        // It is there now, so when it goes again, it was deleted.
        fs::write(path.join("Note.md"), "# Note\n").unwrap();
        assert_eq!(commit().await["held"], serde_json::json!([]));
        fs::remove_file(path.join("Note.md")).unwrap();
        assert_eq!(commit().await["files"], serde_json::json!(["Note.md"]));

        // The same at a start.
        fs::remove_file(path.join("Other.md")).unwrap();
        let dirs = StorageDirs::under(&temp_dir.path().join("another"));
        let started = build_app_state(&config, &dirs).unwrap();
        let held = started.vault_problems.held_deletions("work");
        assert_eq!(held.look(&path), ["Other.md".to_string()].into());

        // The user can say that it was deleted.
        let state = Arc::new(RwLock::new(started));
        let commit = async |body: &str| {
            let (state, path) = (State(state.clone()), UrlPath("work".to_string()));
            let body = Some(axum::Json(serde_json::from_str(body).unwrap()));
            crate::routes::git::git_commit(state, path, body)
                .await
                .unwrap()
                .0
        };
        let done = commit("{}").await;
        assert_eq!(done["held"], serde_json::json!(["Other.md"]));
        let done = commit(r#"{"include_held":true}"#).await;
        assert_eq!(done["files"], serde_json::json!(["Other.md"]));
        assert_eq!(done["held"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn a_vault_that_was_loaded_anew_is_not_unloaded() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = &config.vaults["work"].path;
        add_vault_live(&state, &vault_watchers, "work", path)
            .await
            .unwrap();
        let checked = Arc::new(VaultCache::open_in_memory().unwrap());
        let problem = check_vault_folder_in_time(&path.join("missing")).unwrap_err();
        unload(&state, &vault_watchers, "work", &checked, problem.clone()).await;
        assert!(vault_watchers.lock().await.contains_key("work"));
        assert!(state.read().await.vault_problems.waiting().is_empty());

        let checked = state.read().await.vaults["work"].cache.clone();
        unload(&state, &vault_watchers, "work", &checked, problem).await;
        assert!(state.read().await.vaults.is_empty());
    }

    #[tokio::test]
    async fn a_folder_that_goes_during_a_reindex_does_not_empty_the_index() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = &config.vaults["work"].path;
        add_vault_live(&state, &vault_watchers, "work", path)
            .await
            .unwrap();
        fs::remove_file(path.join("Note.md")).unwrap();

        // The first check has begun before that, and is answered when it is waited for.
        let problems = state.read().await.vault_problems.clone();
        let sender = problems.has_check("work", path, Duration::ZERO, None);
        let query = serde_json::from_str("{}").unwrap();
        let reindex = crate::routes::vaults::reindex_vault(
            State(state.clone()),
            UrlPath("work".to_string()),
            axum::extract::Query(query),
        );
        let answer = async { sender.send(Some(Ok(()))).unwrap() };
        let (reindexed, ()) = tokio::join!(biased; reindex, answer);
        assert_eq!(reindexed.unwrap_err().status(), 503);
        assert_eq!(indexed(&state).await, 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_whose_folder_cannot_be_listed_stays_and_commits_no_deletions() {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        fs::create_dir(path.join(".notesmith")).unwrap();
        let settings = "name = \"work\"\n[git]\nenabled = true\n";
        fs::write(path.join(".notesmith/vault.toml"), settings).unwrap();
        notesmith_git::ops::init_repo(&path).unwrap();
        notesmith_git::ops::commit_all(&path, None).unwrap();
        add_vault_live(&state, &vault_watchers, "work", &path)
            .await
            .unwrap();
        let allow = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o300);
        let is_listed = fs::read_dir(&path).is_ok();
        look(&state, &vault_watchers).await;
        let is_served = state.read().await.vaults.contains_key("work");
        let (shared, name) = (State(state.clone()), UrlPath("work".to_string()));
        let done = crate::routes::git::git_commit(shared, name, None).await;
        allow(0o755);
        assert!(is_served);
        if !is_listed {
            let committed = done.map(|answer| answer.0["committed"].clone());
            assert_ne!(committed.ok(), Some(serde_json::json!(true)));
        }
        let changed = notesmith_git::ops::status(&path).unwrap().changed;
        assert!(changed.is_empty(), "{changed:?}");
    }

    /// Unloading gives up while a request keeps the lock, because all others would wait too.
    #[tokio::test]
    async fn a_request_that_hangs_does_not_block_the_others() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        add_vault_live(&state, &vault_watchers, "work", &path)
            .await
            .unwrap();
        fs::remove_dir_all(&path).unwrap();

        let hangs = state.read().await;
        let within = Duration::from_secs(20);
        tokio::time::timeout(within, look(&state, &vault_watchers))
            .await
            .unwrap();
        drop(tokio::time::timeout(within, state.read()).await.unwrap());
        assert!(hangs.vaults.contains_key("work"));
        drop(hangs);
        look(&state, &vault_watchers).await;
        assert!(state.read().await.vaults.is_empty());
    }

    #[tokio::test]
    async fn a_vault_is_not_unloaded_in_the_middle_of_a_turn() {
        let temp_dir = tempfile::tempdir().unwrap();
        let (config, state, vault_watchers) = unserved_vault(temp_dir.path());
        let path = config.vaults["work"].path.clone();
        add_vault_live(&state, &vault_watchers, "work", &path)
            .await
            .unwrap();
        let turn = crate::changed_folders::Follower::new(&state, "work").await;
        assert!(turn.is_some());
        fs::remove_dir_all(&path).unwrap();
        look(&state, &vault_watchers).await;
        assert!(state.read().await.vaults.contains_key("work"));
        drop(turn);
        look(&state, &vault_watchers).await;
        assert!(state.read().await.vaults.is_empty());
        assert_eq!(indexed(&state).await, 1);
    }

    /// Its drive can hang for longer than anybody waits.
    #[tokio::test]
    async fn an_old_turn_writes_nothing_to_the_indexes_of_the_vault_that_replaced_it() {
        for is_removed_first in [true, false] {
            let temp_dir = tempfile::tempdir().unwrap();
            let (mut config, state, vault_watchers) = unserved_vault(temp_dir.path());
            let old = config.vaults["work"].path.clone();
            add_vault_live(&state, &vault_watchers, "work", &old)
                .await
                .unwrap();
            let follower = crate::changed_folders::Follower::new(&state, "work").await;
            let follower = follower.unwrap();
            fs::write(old.join("Old.md"), "# Old\n").unwrap();

            let new = temp_dir.path().join("vaults/new");
            fs::create_dir(&new).unwrap();
            fs::write(new.join("New.md"), "# New\n").unwrap();
            // One that cannot be loaded does not replace it.
            let missing = temp_dir.path().join("missing");
            config.vaults.get_mut("work").unwrap().path = missing.clone();
            let config_path = state.read().await.global_config_path.clone();
            config.save_to(&config_path).unwrap();
            let failed = add_vault_live(&state, &vault_watchers, "work", &missing).await;
            failed.unwrap_err();
            drop(follower.writing().unwrap());

            config.vaults.get_mut("work").unwrap().path = new.clone();
            config.save_to(&config_path).unwrap();
            if is_removed_first {
                reconcile_vaults(&state, &vault_watchers).await;
            } else {
                add_vault_live(&state, &vault_watchers, "work", &new)
                    .await
                    .unwrap();
            }
            assert_eq!(state.read().await.vaults["work"].root, new);
            let changed = crate::changed_folders::Changed {
                notes: ["Old.md".to_string()].into(),
                ..Default::default()
            };
            follower.follow(&changed).unwrap_err();
            let state = state.read().await;
            let notes = state.vaults["work"].cache.hashes_in_folder("work", "");
            assert_eq!(notes.unwrap().into_keys().collect::<Vec<_>>(), ["New.md"]);
        }
    }

    #[test]
    fn only_reading_the_config_does_not_affect_it() {
        use notify::event::{CreateKind, DataChange, ModifyKind, RemoveKind, RenameMode};

        let config_path = Path::new("/config/config.toml");
        let affects = |kind| {
            let event = notify::Event::new(kind).add_path(config_path.to_path_buf());
            affects_config(&event, &[config_path.to_path_buf()])
        };
        for kind in [
            AccessKind::Any,
            AccessKind::Read,
            AccessKind::Open(AccessMode::Any),
            AccessKind::Close(AccessMode::Read),
        ] {
            assert!(!affects(EventKind::Access(kind)), "{kind:?}");
        }
        for kind in [
            EventKind::Any,
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            EventKind::Create(CreateKind::File),
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            EventKind::Remove(RemoveKind::File),
        ] {
            assert!(affects(kind), "{kind:?}");
        }
    }

    /// The vault cannot be loaded, so every reconcile tries again and emits an event.
    #[tokio::test]
    async fn changing_the_config_reconciles_and_reading_it_does_not() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let (config, state, vault_watchers) = unserved_vault(root);
        let config_path = state.read().await.global_config_path.clone();
        let cache_path = StorageDirs::under(root)
            .cache_path_for_vault("work")
            .unwrap();
        fs::create_dir_all(cache_path).unwrap();
        let mut event_rx = state.read().await.event_tx.subscribe();
        let _watcher = watch_global_config(state, vault_watchers).await.unwrap();

        let quiet = CONFIG_DEBOUNCE_WINDOW * 4;
        for _ in 0..3 {
            GlobalConfig::load_from(&config_path).unwrap();
            let event = tokio::time::timeout(quiet, event_rx.recv()).await;
            assert!(event.is_err(), "reading the file caused a reconcile");
        }

        for change in ["written", "replaced"] {
            if change == "written" {
                config.save_to(&config_path).unwrap();
            } else {
                let new = config_path.with_extension("new");
                config.save_to(&new).unwrap();
                fs::rename(new, &config_path).unwrap();
            }
            tokio::time::timeout(Duration::from_secs(20), event_rx.recv())
                .await
                .expect(change)
                .unwrap();
            // A slow machine may see the change in two parts, but it has to end.
            let mut more = 0;
            while tokio::time::timeout(quiet, event_rx.recv()).await.is_ok() {
                more += 1;
                assert!(more < 5, "a reconcile causes the next one");
            }
        }
    }

    /// No vault changes here, so nothing but the lists shows that the file was read again.
    #[tokio::test]
    async fn changed_access_lists_apply_without_a_restart() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config").join("config.toml");
        let mut config = GlobalConfig::default();
        config.save_to(&config_path).unwrap();
        let mut app_state = build_app_state(&config, &StorageDirs::under(temp_dir.path())).unwrap();
        app_state.global_config_path = config_path.clone();
        let access = app_state.access.clone();
        let state = Arc::new(RwLock::new(app_state));
        let routes = crate::server::routes(state.clone(), temp_dir.path().join("app"));
        let router = GuardedRouter::new(routes, access);
        let ping = || async {
            let request = Request::builder().uri("/ping").header("host", "server");
            let request = request.body(Body::empty()).unwrap();
            router.clone().oneshot(request).await.unwrap().status()
        };
        let _watcher = watch_global_config(state, Default::default())
            .await
            .unwrap();
        assert_eq!(ping().await, 403);

        config.daemon.allowed_hosts = vec!["server".to_string()];
        config.save_to(&config_path).unwrap();
        tokio::time::timeout(Duration::from_secs(20), async {
            while ping().await != 200 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the changed list was not applied");
    }
}
