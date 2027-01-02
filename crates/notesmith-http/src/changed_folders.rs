//! Brings the cache, the full-text index and the parse warnings in line with the disk below
//! folders that were renamed, moved, deleted or that appeared, and of single notes.
//!
//! The system tells the watcher only about the folder, not about the notes in it, and the two
//! halves of a rename can come apart. So nothing here depends on what kind of change it was:
//! the notes on the disk are compared with those in the cache, and only what differs is
//! changed and announced. To do the same again changes nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard};

use anyhow::Context;
use notesmith_config::VaultConfig;
use notesmith_core::{Note, NotesmithError, VaultEngine, VaultName, VaultPath};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::{
    FileStamp, InFolder, NativeVaultEngine, can_be_other_file, is_gone, note_paths,
    notes_in_folder, parse_note, real_folder,
};
use tokio::sync::OwnedMutexGuard;

use crate::events::{self, EVENT_BUFFER_CAPACITY, EventBuffer, EventSender, EventType, VaultEvent};
use crate::parse_warnings::ParseWarnings;
use crate::server::SharedAppState;
use crate::vault_files::VaultFiles;
use crate::vault_folder::{check_indexed_vault_folder, check_vault_folder};
use crate::watcher::WatcherState;

/// How many notes are announced one by one. Clients that are slower would miss the rest, and
/// for more notes than this all of them are read again anyway.
const MAX_EVENTS: usize = EVENT_BUFFER_CAPACITY;

/// What there is to compare, relative to the vault. The folder `""` is the whole vault.
#[derive(Debug, Default)]
pub(crate) struct Changed {
    pub folders: BTreeSet<String>,
    pub notes: BTreeSet<String>,
    /// Notes that moved and were changed as well, by their new path. Others are known by their content.
    pub moved: BTreeMap<String, String>,
    /// Files that are no notes. Links lead to them as well.
    pub others: BTreeSet<String>,
}

impl Changed {
    /// Notes and folders at `paths`, with all that is in them.
    fn everything_at(paths: Vec<String>) -> Self {
        Self {
            folders: paths.iter().cloned().collect(),
            notes: paths.iter().cloned().collect(),
            others: paths.into_iter().collect(),
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.notes.is_empty() && self.others.is_empty()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.notes.contains(path) || self.has_folder_of(path)
    }

    /// Whether `path` is in one of the folders, at any depth.
    fn has_folder_of(&self, path: &str) -> bool {
        self.folders.contains("")
            || path
                .match_indices('/')
                .any(|(end, _)| self.folders.contains(&path[..end]))
    }
}

/// The parts of a vault that follow the disk. A copy, so that nobody waits for the lock of the
/// state while thousands of notes are read.
///
/// There is only one at a time for each vault, and others wait for it. So who reads the disk
/// first does not write to the cache last, and nobody sees a request that is half done.
pub(crate) struct Follower {
    vault_name: String,
    root: PathBuf,
    cache: Arc<VaultCache>,
    search_index: Arc<SearchIndex>,
    files: Arc<VaultFiles>,
    config: Arc<VaultConfig>,
    parse_warnings: Arc<ParseWarnings>,
    watcher_state: WatcherState,
    event_tx: EventSender,
    event_buffer: Arc<EventBuffer>,
    _turn: OwnedMutexGuard<()>,
    /// Called with each step of a comparison, for what others do meanwhile.
    #[cfg(test)]
    meanwhile: Box<dyn Fn(Step) + Send + Sync>,
}

/// What a comparison has just done.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    TookTouched,
    ReadCache,
    ReadDisk,
    /// The full-text index has it, and the cache not yet.
    Indexed,
    Applied,
}

impl Follower {
    /// Waits for its turn. Whoever calls this must not hold the lock of the state.
    pub async fn new(state: &SharedAppState, vault_name: &str) -> Option<Self> {
        let (turn, state) = loop {
            let watcher_state = {
                let state = state.read().await;
                state.vaults.get(vault_name)?.watcher_state.clone()
            };
            let turn = watcher_state.turn().await;
            let state = state.read().await;
            // It may have been loaded anew meanwhile, and has turns of its own then.
            let vault = state.vaults.get(vault_name)?;
            if vault.watcher_state.is_same(&watcher_state) {
                break (turn, state);
            }
        };
        let vault = state.vaults.get(vault_name)?;
        let mut follower = Self {
            vault_name: vault_name.to_string(),
            root: vault.root.clone(),
            cache: vault.cache.clone(),
            search_index: vault.search_index.clone(),
            files: vault.files.clone(),
            config: vault.vault_config.load_full(),
            parse_warnings: vault.parse_warnings.clone(),
            watcher_state: vault.watcher_state.clone(),
            event_tx: state.event_tx.clone(),
            event_buffer: state.event_buffer.clone(),
            _turn: turn,
            #[cfg(test)]
            meanwhile: Box::new(|_| {}),
        };
        // Everybody waits for the state while somebody has it, and a drive can hang.
        drop(state);
        follower.root = in_place(|| real_path(&follower.root));
        Some(follower)
    }

    /// Whether there is a folder at `path`, or the cache has files from one.
    pub fn is_folder(&self, path: &str) -> anyhow::Result<bool> {
        #[cfg(test)]
        hanging::ask("folder", &self.root);
        let (cache, vault) = (&self.cache, &self.vault_name);
        Ok(real_folder(&self.root, path)?.is_some()
            || !cache.hashes_in_folder(vault, path)?.is_empty()
            || !cache.other_files_in_folder(vault, path)?.is_empty())
    }

    /// An error if the folder of the vault is not there, cannot be read, or seems to be only
    /// the place of a drive: its notes are not deleted then.
    fn check_there(&self) -> anyhow::Result<()> {
        check_indexed_vault_folder(&self.root, &self.vault_name, &self.cache)
            .context("the notes of the vault are not there")
    }

    /// See [`WatcherState::writing`].
    pub fn writing(&self) -> anyhow::Result<MutexGuard<'_, bool>> {
        self.watcher_state.writing()
    }

    /// The files that are only on the disk or only in the cache. After the vault was loaded also
    /// the notes that changed since it was read, which can be long ago.
    pub fn missed(&self) -> anyhow::Result<Changed> {
        #[cfg(test)]
        hanging::ask("files", &self.root);
        let InFolder {
            found,
            unreadable,
            others,
        } = note_paths(&self.root);
        self.check_there()?;
        let unreadable = Changed::everything_at(unreadable);
        let at_load = self.watcher_state.at_load().unwrap_or_default();
        let is_changed = |path: &String| {
            let before = at_load.get(path);
            before.is_some() && before != FileStamp::of(&self.root.join(path)).as_ref()
        };
        let changed: Vec<_> = found
            .iter()
            .filter(|path| is_changed(path))
            .cloned()
            .collect();
        let mut missed: BTreeSet<_> = found.into_iter().collect();
        let cached = self.cache.hashes_in_folder(&self.vault_name, "")?;
        for path in cached.into_keys() {
            if !missed.remove(&path) && !unreadable.contains(&path) {
                missed.insert(path);
            }
        }
        missed.extend(changed);
        let others: BTreeSet<_> = others.into_iter().collect();
        let cached = self.cache.other_files_in_folder(&self.vault_name, "")?;
        let others = others.symmetric_difference(&cached);
        let others = others.filter(|path| !cached.contains(*path) || !unreadable.contains(path));
        Ok(Changed {
            notes: missed,
            others: others.cloned().collect(),
            ..Changed::default()
        })
    }

    pub fn follow(&self, changed: &Changed) -> anyhow::Result<()> {
        in_place(|| {
            // Agents and jobs of the daemon update the cache on their own, and announce nothing.
            // This comes first: what they touch from here on is compared once more, so nothing of
            // what follows has to be newer than what they do.
            let touched = self.cache.take_touched(|path| changed.contains(path));
            let followed = self.follow_now(changed, &touched);
            if followed.is_err() {
                self.cache.put_back_touched(touched);
            }
            followed
        })
    }

    fn follow_now(&self, changed: &Changed, touched: &HashMap<String, bool>) -> anyhow::Result<()> {
        #[cfg(test)]
        (self.meanwhile)(Step::TookTouched);
        let mut before = HashMap::new();
        let mut now = Vec::new();
        let mut unreadable = Vec::new();
        let (mut others_before, mut others_now) = (BTreeSet::new(), BTreeSet::new());
        for folder in &changed.folders {
            if !folder.is_empty() && changed.has_folder_of(folder) {
                continue;
            }
            before.extend(self.cache.hashes_in_folder(&self.vault_name, folder)?);
            let notes = notes_in_folder(&self.root, folder);
            now.extend(notes.found);
            unreadable.extend(notes.unreadable);
            others_before.extend(self.cache.other_files_in_folder(&self.vault_name, folder)?);
            others_now.extend(notes.others);
        }
        for path in &changed.others {
            if changed.has_folder_of(path) || !can_be_other_file(path) {
                continue;
            }
            if self.cache.has_other_file(&self.vault_name, path)? {
                others_before.insert(path.clone());
            }
            match std::fs::metadata(self.root.join(path)) {
                Ok(file) if file.is_file() => _ = others_now.insert(path.clone()),
                Err(error) if !is_gone(&error) => unreadable.push(path.clone()),
                _ => {}
            }
        }
        for path in &changed.notes {
            if changed.has_folder_of(path) {
                continue;
            }
            if let Some(hash) = self.cache.hash_of_note(&self.vault_name, path)? {
                before.insert(path.clone(), hash);
            }
            #[cfg(test)]
            (self.meanwhile)(Step::ReadCache);
            match self.read(path) {
                Ok(note) => now.extend(note),
                Err(error) => {
                    tracing::warn!(note = %path, reason = %error, "skipping note that failed to load");
                    unreadable.push(path.clone());
                }
            }
        }
        // What cannot be read below the vault does not stop the rest: at the root of a drive
        // there can be a `lost+found` that only the system may read.
        // After the reading, because the drive can be gone in the middle of it.
        if changed.folders.is_empty() && changed.notes.len() == 1 {
            // Somebody may delete the last note of a vault. A drive takes all of them with it.
            check_vault_folder(&self.root)?;
        } else {
            self.check_there()?;
        }
        let unreadable = Changed::everything_at(unreadable);

        #[cfg(test)]
        (self.meanwhile)(Step::ReadDisk);

        let there: HashSet<_> = now.iter().map(|note| note.path.to_string()).collect();
        let (mut now, mut touched_notes): (Vec<_>, Vec<_>) = now
            .into_iter()
            .partition(|note| before.get(note.path.as_str()) != Some(&note.hash));
        touched_notes.retain(|note| touched.contains_key(note.path.as_str()));
        let touched_gone: Vec<_> = touched
            .keys()
            .filter(|path| {
                !before.contains_key(*path) && !there.contains(*path) && !unreadable.contains(path)
            })
            .cloned()
            .collect();
        let mut removed: Vec<_> = before
            .iter()
            .filter(|(path, _)| !there.contains(*path) && !unreadable.contains(path))
            .map(|(path, hash)| (path.clone(), hash.clone()))
            .collect();
        removed.sort();
        now.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));

        let writing = self.writing()?;
        // Two who touch a note at once can leave the cache right and the full-text index not.
        if !touched_gone.is_empty() || !touched_notes.is_empty() {
            self.search_index
                .apply(&self.vault_name, &touched_gone, &touched_notes)?;
        }
        let paths: Vec<_> = removed.iter().map(|(path, _)| path.clone()).collect();
        let is_same = paths.is_empty() && now.is_empty();
        if !is_same {
            // The cache comes last: if one of them fails, the next comparison tries again.
            self.search_index.apply(&self.vault_name, &paths, &now)?;
        }
        #[cfg(test)]
        (self.meanwhile)(Step::Indexed);
        if !is_same {
            self.cache
                .apply(&self.vault_name, &paths, &now, &self.config.periodic)?;
        }
        let others_gone = others_before.difference(&others_now);
        let others_gone = others_gone.filter(|path| !unreadable.contains(path));
        let others_gone: Vec<_> = others_gone.cloned().collect();
        let others_new: Vec<_> = others_now.difference(&others_before).cloned().collect();
        (self.cache).change_other_files(&self.vault_name, &others_gone, &others_new)?;
        drop(writing);
        #[cfg(test)]
        (self.meanwhile)(Step::Applied);
        for path in &paths {
            self.parse_warnings.clear_path(path);
        }
        let time = chrono::Utc::now();
        for note in &now {
            self.parse_warnings.update_for_note(note, time);
        }

        let mut events = self.events(&removed, &now, &before, &changed.moved);
        let gone = removed.iter().map(|(path, _)| (path.as_str(), None));
        let there = now
            .iter()
            .map(|note| (note.path.as_str(), Some(note.hash.as_str())));
        let mut announced: HashMap<_, _> = gone.chain(there).collect();
        let mut others: Vec<_> = touched
            .iter()
            .filter(|(path, is_announced)| {
                !**is_announced && !announced.contains_key(path.as_str())
            })
            .map(|(path, _)| path)
            .collect();
        others.sort();
        for path in others {
            // The cache agrees with the disk about these.
            let hash = before.get(path);
            events.push(match hash {
                Some(hash) => self
                    .event(EventType::NoteUpdated, path)
                    .with_hash(hash.clone()),
                None => self.event(EventType::NoteDeleted, path),
            });
            announced.insert(path, hash.map(String::as_str));
        }
        // It may have been replaced since, and nobody hears of this under its name then.
        let _writing = self.writing()?;
        // If this fails, some are announced twice.
        if let Err(error) = self.cache.announced(&self.vault_name, &announced) {
            tracing::warn!(reason = %error, "could not look up the notes that were touched");
        }
        if events.len() > MAX_EVENTS {
            events = vec![self.event(EventType::CacheRebuilt, "")];
        }
        if !others_gone.is_empty() || !others_new.is_empty() {
            // The pages are asked for again at once, and the watcher may have missed the files.
            self.files.mark_old();
            let paths = others_gone.into_iter().chain(others_new).collect();
            events.push(VaultEvent::files_changed(&self.vault_name, paths));
        }
        for event in events {
            events::emit(&self.event_tx, &self.event_buffer, event);
        }
        Ok(())
    }

    /// The note at `path`, if there is one.
    fn read(&self, path: &str) -> anyhow::Result<Option<Note>> {
        let path = VaultPath::new(path);
        match std::fs::metadata(self.root.join(path.as_str())) {
            Ok(metadata) if metadata.is_file() => {}
            Err(error) if !is_gone(&error) => return Err(error.into()),
            _ => return Ok(None),
        }
        match NativeVaultEngine.read(&self.root, &path) {
            Ok(content) => Ok(Some(parse_note(
                &VaultName::new(self.vault_name.clone()),
                &path,
                &content,
            ))),
            Err(NotesmithError::NoteNotFound { .. }) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn event(&self, event_type: EventType, path: &str) -> VaultEvent {
        VaultEvent::new(&self.vault_name, event_type, path)
    }

    fn events(
        &self,
        removed: &[(String, String)],
        now: &[Note],
        before: &HashMap<String, String>,
        known: &BTreeMap<String, String>,
    ) -> Vec<VaultEvent> {
        let appeared = now
            .iter()
            .filter(|note| !before.contains_key(note.path.as_str()));
        let gone: HashSet<_> = removed.iter().map(|(path, _)| path.as_str()).collect();
        let (known, appeared): (Vec<_>, Vec<_>) = appeared
            .map(|note| (note, known.get(note.path.as_str())))
            .partition(|(_, from)| from.is_some_and(|from| gone.contains(from.as_str())));
        let known: HashMap<_, _> = known
            .iter()
            .filter_map(|(note, from)| Some((note.path.as_str(), from.as_ref()?.as_str())))
            .collect();
        let taken: HashSet<_> = known.values().copied().collect();
        let others: Vec<_> = removed
            .iter()
            .filter(|(path, _)| !taken.contains(path.as_str()))
            .cloned()
            .collect();
        let mut moved = moves(&others, appeared.into_iter().map(|(note, _)| note));
        moved.extend(&known);
        let left: HashSet<_> = moved.values().copied().collect();
        let deleted = removed
            .iter()
            .filter(|(path, _)| !left.contains(path.as_str()))
            .map(|(path, _)| self.event(EventType::NoteDeleted, path));
        let changed = now.iter().flat_map(|note| {
            let path = note.path.as_str();
            let from = moved.get(path);
            let has_moved =
                from.map(|from| self.event(EventType::NoteMoved, path).with_from(*from));
            let has_changed = (from.is_none() || known.contains_key(path)).then(|| {
                self.event(EventType::NoteUpdated, path)
                    .with_hash(note.hash.clone())
            });
            has_moved.into_iter().chain(has_changed)
        });
        deleted.chain(changed).collect()
    }
}

/// Drives that hang, for the tests: whoever asks one of them waits until the test lets it go.
#[cfg(test)]
pub(crate) mod hanging {
    use std::{
        collections::BTreeMap,
        path::{Path, PathBuf},
        sync::{Condvar, Mutex},
        time::{Duration, Instant},
    };

    type What = (&'static str, PathBuf);

    /// What hangs, and whether somebody waits for it.
    static ALL: Mutex<BTreeMap<What, bool>> = Mutex::new(BTreeMap::new());
    static LET_GO: Condvar = Condvar::new();
    /// Only so that a test ends at some time. No timer of the runtime can do that while this has
    /// its only thread.
    const LONGEST: Duration = Duration::from_secs(120);

    pub(crate) fn ask(what: &'static str, folder: &Path) {
        let asked = (what, folder.to_path_buf());
        let mut all = ALL.lock().unwrap();
        let began = Instant::now();
        while let Some(is_waiting) = all.get_mut(&asked) {
            *is_waiting = true;
            if began.elapsed() >= LONGEST {
                all.remove(&asked);
                LET_GO.notify_all();
                return;
            }
            all = LET_GO.wait_timeout(all, LONGEST).unwrap().0;
        }
    }

    /// Until this is dropped, it hangs when it is asked for this.
    pub(crate) struct Hanging(What);

    impl Hanging {
        pub fn new(what: &'static str, folder: &Path) -> Self {
            let asked = (what, folder.to_path_buf());
            ALL.lock().unwrap().insert(asked.clone(), false);
            Self(asked)
        }

        pub async fn reached(&self) {
            while self.is_asked() == Some(false) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }

        /// `None` if somebody waited for too long.
        pub fn is_asked(&self) -> Option<bool> {
            ALL.lock().unwrap().get(&self.0).copied()
        }
    }

    impl Drop for Hanging {
        fn drop(&mut self) {
            ALL.lock().unwrap().remove(&self.0);
            LET_GO.notify_all();
        }
    }
}

/// Without links in it, if it is there.
pub(crate) fn real_path(root: &Path) -> PathBuf {
    #[cfg(test)]
    hanging::ask("path", root);
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// Runs what takes seconds with many notes, or for ever on a drive that hangs. Others use this
/// thread's place meanwhile.
pub(crate) fn in_place<T>(work: impl FnOnce() -> T) -> T {
    let runtime = tokio::runtime::Handle::try_current().map(|handle| handle.runtime_flavor());
    match runtime {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// From where the notes that appeared came, by their new path. Those with the same content
/// belong together, and if there are several, those with the same name.
fn moves<'a>(
    removed: &'a [(String, String)],
    appeared: impl Iterator<Item = &'a Note>,
) -> HashMap<&'a str, &'a str> {
    fn name(path: &str) -> &str {
        path.rsplit('/').next().unwrap_or(path)
    }

    let mut by_name: HashMap<(&str, &str), VecDeque<&str>> = HashMap::new();
    for (path, hash) in removed {
        by_name
            .entry((hash, name(path)))
            .or_default()
            .push_back(path);
    }
    let mut moved = HashMap::new();
    let mut open = Vec::new();
    for note in appeared {
        let path = note.path.as_str();
        match by_name
            .get_mut(&(note.hash.as_str(), name(path)))
            .and_then(VecDeque::pop_front)
        {
            Some(from) => {
                moved.insert(path, from);
            }
            None => open.push(note),
        }
    }

    // The note of a folder gets the new name of the folder.
    let taken: HashSet<_> = moved.values().copied().collect();
    let mut by_content: HashMap<&str, VecDeque<&str>> = HashMap::new();
    for (path, hash) in removed
        .iter()
        .filter(|(path, _)| !taken.contains(path.as_str()))
    {
        by_content.entry(hash).or_default().push_back(path);
    }
    for note in open {
        if let Some(from) = by_content
            .get_mut(note.hash.as_str())
            .and_then(VecDeque::pop_front)
        {
            moved.insert(note.path.as_str(), from);
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use axum::{
        Json,
        extract::{Path as UrlPath, State},
    };
    use tempfile::TempDir;
    use tokio::sync::RwLock;

    use super::*;
    use crate::server::{AppState, VaultState};
    use crate::watcher::{VaultWatcher, watch_vault};

    struct Vault {
        dir: TempDir,
        root: PathBuf,
        state: SharedAppState,
        events: crate::events::EventReceiver,
        watcher: Option<VaultWatcher>,
    }

    impl Vault {
        /// A vault whose notes are in the cache, without a watcher.
        fn read(files: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap().join("vault");
            fs::create_dir(&root).unwrap();
            for (path, text) in files {
                write(&root, path, text);
            }
            let notes = notes_in_folder(&root, "");
            let cache = VaultCache::open_in_memory().unwrap();
            cache.set_other_files("v", &notes.others, &[]).unwrap();
            let notes = notes.found;
            cache.reindex("v", &notes).unwrap();
            let search_index = SearchIndex::open_in_memory().unwrap();
            search_index.reindex("v", &notes).unwrap();
            let mut state = AppState::default();
            state.vaults.insert(
                "v".to_string(),
                VaultState {
                    cache: Arc::new(cache),
                    search_index: Arc::new(search_index),
                    engine: NativeVaultEngine,
                    root: root.clone(),
                    vault_config: arc_swap::ArcSwap::from_pointee(VaultConfig::default()),
                    watcher_state: WatcherState::new(),
                    files: Default::default(),
                    rebuilding: Default::default(),
                    template_engine: Arc::new(notesmith_templates::TemplateEngine::new(
                        root.clone(),
                        None,
                    )),
                    preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
                    parse_warnings: Default::default(),
                },
            );
            let events = state.event_tx.subscribe();
            Self {
                dir,
                root,
                state: Arc::new(RwLock::new(state)),
                events,
                watcher: None,
            }
        }

        async fn watched(files: &[(&str, &str)]) -> Self {
            let mut vault = Self::read(files);
            vault.watch().await;
            vault
        }

        async fn watch(&mut self) {
            let watcher = watch_vault(self.state.clone(), "v".to_string()).await;
            self.watcher = Some(watcher.unwrap());
        }

        fn rename(&self, from: &str, to: &str) {
            fs::rename(self.root.join(from), self.root.join(to)).unwrap();
        }

        async fn rename_by_request(&self, from: &str, name: &str) -> bool {
            crate::routes::notes::rename_folder(
                State(self.state.clone()),
                UrlPath(("v".to_string(), from.to_string())),
                Json(serde_json::from_value(serde_json::json!({ "name": name })).unwrap()),
            )
            .await
            .is_ok()
        }

        /// Everything that the cache and the full-text index know.
        async fn indexed(&self) -> Vec<String> {
            let state = self.state.read().await;
            let vault = &state.vaults["v"];
            contents(&vault.cache, &vault.search_index)
        }

        async fn count(&self, folder: &str) -> usize {
            let state = self.state.read().await;
            let cache = &state.vaults["v"].cache;
            cache.hashes_in_folder("v", folder).unwrap().len()
        }

        /// The same, if the vault were opened now.
        fn expected(&self) -> Vec<String> {
            let notes = notes_in_folder(&self.root, "");
            let cache = VaultCache::open_in_memory().unwrap();
            cache.set_other_files("v", &notes.others, &[]).unwrap();
            let notes = notes.found;
            cache.reindex("v", &notes).unwrap();
            let search_index = SearchIndex::open_in_memory().unwrap();
            search_index.reindex("v", &notes).unwrap();
            contents(&cache, &search_index)
        }

        async fn assert_indexed(&self, what: &str) {
            assert_eq!(self.indexed().await, self.expected(), "{what}");
        }

        async fn wait_until_indexed(&self, what: &str) {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(10) {
                if self.indexed().await == self.expected() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            self.assert_indexed(what).await;
        }

        /// The events since the last call, and those of a second round of the watcher.
        async fn events(&mut self) -> Vec<String> {
            tokio::time::sleep(Duration::from_millis(900)).await;
            let mut events = Vec::new();
            while let Ok(event) = self.events.try_recv() {
                let from = event
                    .from
                    .map(|from| format!("{from} -> "))
                    .unwrap_or_default();
                let paths = event.paths.unwrap_or_default().join(", ");
                events.push(format!(
                    "{} {from}{}{paths}",
                    event.event_type.as_str(),
                    event.path
                ));
            }
            events.sort();
            events
        }

        /// The same, but waits for so many of them first, as a busy computer takes its time. The limit is only for a test that would
        /// never end.
        async fn events_after(&mut self, count: usize) -> Vec<String> {
            let started = Instant::now();
            while self.events.len() < count && started.elapsed() < Duration::from_secs(600) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            self.events().await
        }
    }

    fn write(root: &Path, path: &str, text: &str) {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), text).unwrap();
    }

    fn contents(cache: &VaultCache, search_index: &SearchIndex) -> Vec<String> {
        let conn = cache.connection();
        let mut contents = Vec::new();
        for select in [
            "SELECT path || '|' || title || '|' || content_hash FROM notes",
            "SELECT source_path || '|' || raw_target || '|' || coalesce(resolved_path, is_to_other) FROM links",
            "SELECT path FROM other_files",
            "SELECT source_path || '|' || raw_target || '|dangling' FROM v_dangling_links",
            "SELECT note_path || '|' || tag FROM tags",
            "SELECT note_path || '|' || text FROM v_tasks",
            "SELECT note_path || '|' || key || '|' || value FROM fields",
            "SELECT note_path || '|' || key || '|' || value FROM field_values",
        ] {
            let mut statement = conn.prepare(select).unwrap();
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap();
            contents.extend(rows.map(Result::unwrap));
        }
        let found = search_index.search("word", 100_000).unwrap();
        contents.extend(
            found
                .into_iter()
                .map(|found| format!("found {}", found.path)),
        );
        contents.sort();
        contents
    }

    const NOTE: &str = "---\nstatus: open\n---\nword [[b]] [[old/b]] #tag\n- [ ] do\n";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_renamed_by_a_request_is_indexed_when_the_answer_comes() {
        let mut vault = Vault::watched(&[
            ("in/old/old.md", "folder word"),
            ("in/old/a.md", NOTE),
            ("in/old/deep/er/b.md", "word [[in/old/a]]"),
            ("in/older/c.md", "word [[a]] [[in/old/a]]"),
        ])
        .await;

        assert!(vault.rename_by_request("in/old", "new").await);
        vault.assert_indexed("at once").await;
        let moved = [
            "note.moved in/old/a.md -> in/new/a.md",
            "note.moved in/old/deep/er/b.md -> in/new/deep/er/b.md",
            "note.moved in/old/old.md -> in/new/new.md",
            // The links of these two have the new name.
            "note.updated in/new/deep/er/b.md",
            "note.updated in/older/c.md",
        ];
        assert_eq!(vault.events().await, moved, "and none from the watcher");
        vault.assert_indexed("after the watcher").await;

        assert!(vault.rename_by_request("in/new", "third").await);
        assert!(vault.rename_by_request("in/third", "old").await);
        vault.assert_indexed("two in a row").await;
        assert_eq!(vault.events().await.len(), 10);
        vault.assert_indexed("at last").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_watcher_does_not_see_a_request_that_is_half_done() {
        // Its first comparison comes after the request took its turn, or before.
        for pause in [Duration::ZERO, Duration::from_millis(500)] {
            let mut vault = Vault::watched(&[("old/old.md", "word"), ("old/a.md", "word a")]).await;
            tokio::time::sleep(pause).await;
            // Long enough for the watcher to want to compare the folder and its note.
            let turn = Follower::new(&vault.state, "v").await.unwrap();
            vault.rename("old", "new");
            assert_eq!(vault.events().await, [""; 0]);
            vault.rename("new/old.md", "new/new.md");
            drop(turn);
            vault.wait_until_indexed("when it is done").await;
            assert_eq!(
                vault.events().await,
                [
                    "note.moved old/a.md -> new/a.md",
                    "note.moved old/old.md -> new/new.md"
                ],
                "{pause:?}"
            );
        }
    }

    /// As agents do it with the tools of the daemon.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_that_is_in_the_cache_already_is_announced_once() {
        use notesmith_ops::Ops;

        let mut vault = Vault::watched(&[("a/n.md", "word"), ("a/gone.md", "word x")]).await;
        assert_eq!(vault.events().await, [""; 0]);
        let ops = crate::server::local_ops_for("v", &vault.state.read().await.vaults["v"]);
        let update = |path: &str, text: &str| {
            let note = ops.get_note(path).unwrap();
            ops.update_note(path, text, note["hash"].as_str()).unwrap();
        };
        update("a/n.md", "word of an agent");
        assert_eq!(vault.events_after(1).await, ["note.updated a/n.md"]);

        // The watcher looks when all of it is done. Otherwise each text is announced on its own if
        // there is enough time between them, and rightly.
        let turn = Follower::new(&vault.state, "v").await.unwrap();
        fs::create_dir(vault.root.join("b")).unwrap();
        fs::write(vault.root.join("b/new.md"), "word").unwrap();
        fs::remove_file(vault.root.join("a/gone.md")).unwrap();
        update("b/new.md", "word of an agent");
        let cache = vault.state.read().await.vaults["v"].cache.clone();
        cache.remove_note("v", "a/gone.md").unwrap();
        drop(turn);
        assert_eq!(
            vault.events_after(2).await,
            ["note.deleted a/gone.md", "note.updated b/new.md"]
        );

        // Somebody else changes or deletes the note before the watcher looks.
        let turn = Follower::new(&vault.state, "v").await.unwrap();
        update("a/n.md", "word two");
        fs::write(vault.root.join("a/n.md"), "word three").unwrap();
        drop(turn);
        assert_eq!(vault.events_after(1).await, ["note.updated a/n.md"]);
        let turn = Follower::new(&vault.state, "v").await.unwrap();
        update("b/new.md", "word five");
        fs::remove_file(vault.root.join("b/new.md")).unwrap();
        drop(turn);
        assert_eq!(vault.events_after(1).await, ["note.deleted b/new.md"]);
        vault.rename("a/n.md", "b/n.md");
        assert_eq!(vault.events_after(1).await, ["note.moved a/n.md -> b/n.md"]);

        // The same text again is no change.
        let text = fs::read(vault.root.join("b/n.md")).unwrap();
        fs::write(vault.root.join("b/n.md"), text).unwrap();
        assert_eq!(vault.events().await, [""; 0]);
    }

    /// Whatever others do during a comparison, and at whichever step of it, at the end the cache
    /// and the index are as the disk, and the last event tells of that.
    #[tokio::test(flavor = "multi_thread")]
    async fn what_others_do_during_a_comparison_ends_as_on_the_disk() {
        const ONE: Option<&str> = Some("word one");
        const TWO: Option<&str> = Some("word two");
        const THREE: Option<&str> = Some("word three");
        struct Case {
            what: &'static str,
            /// Of the note in the cache.
            known: Option<&'static str>,
            /// On the disk when the comparison begins.
            disk: Option<&'static str>,
            /// What is written to the disk meanwhile.
            write: Option<Option<&'static str>>,
            /// What agents then tell the index, and after that the cache.
            index: &'static [Option<&'static str>],
            cache: &'static [Option<&'static str>],
        }
        let case = |what, known, disk, write, index, cache| Case {
            what,
            known,
            disk,
            write,
            index,
            cache,
        };
        let cases = [
            case("update", ONE, ONE, Some(TWO), &[TWO], &[TWO]),
            case("create", None, None, Some(TWO), &[TWO], &[TWO]),
            case("delete", ONE, ONE, Some(None), &[None], &[None]),
            case("update again", ONE, TWO, Some(THREE), &[THREE], &[THREE]),
            case("create again", ONE, None, Some(THREE), &[THREE], &[THREE]),
            case("delete again", ONE, TWO, Some(None), &[None], &[None]),
            case("late update", ONE, THREE, None, &[TWO], &[TWO]),
            case(
                "late update of a note that is gone",
                ONE,
                None,
                None,
                &[TWO],
                &[TWO],
            ),
            case("late create", None, THREE, None, &[TWO], &[TWO]),
            case(
                "late create of a note that is gone",
                None,
                None,
                None,
                &[TWO],
                &[TWO],
            ),
            case("late delete", ONE, THREE, None, &[None], &[None]),
            case("late with the same", ONE, TWO, None, &[TWO], &[TWO]),
            case("late with what was", ONE, TWO, None, &[ONE], &[ONE]),
            case(
                "late with what was, now gone",
                ONE,
                None,
                None,
                &[ONE],
                &[ONE],
            ),
            case(
                "late delete of a new note",
                None,
                TWO,
                None,
                &[None],
                &[None],
            ),
            case(
                "two at once",
                ONE,
                THREE,
                None,
                &[THREE, TWO],
                &[TWO, THREE],
            ),
            case(
                "two at once, one deletes",
                ONE,
                None,
                None,
                &[None, TWO],
                &[TWO, None],
            ),
        ];
        let steps = [
            Step::TookTouched,
            Step::ReadCache,
            Step::ReadDisk,
            Step::Indexed,
            Step::Applied,
        ];
        let mut vault = Vault::read(&[("a/other.md", "word")]);
        let (cache, search_index) = {
            let vault = &vault.state.read().await.vaults["v"];
            (vault.cache.clone(), vault.search_index.clone())
        };
        for (number, case) in cases.into_iter().enumerate() {
            // The last one is when the comparison is over.
            for step in steps.map(Some).into_iter().chain([None]) {
                let what = format!("{}, {step:?}", case.what);
                let path = format!("a/{number} {step:?}.md");
                let parse = {
                    let path = VaultPath::new(path.as_str());
                    move |text: &str| parse_note(&VaultName::new("v".to_string()), &path, text)
                };
                if let Some(text) = case.known {
                    search_index.update_note("v", &parse(text)).unwrap();
                    cache.update_note("v", &parse(text)).unwrap();
                    cache.take_touched(|_| true);
                }
                let (root, note) = (vault.root.clone(), path.clone());
                let on_disk = move |text: Option<&str>| match text {
                    Some(text) => write(&root, &note, text),
                    None => fs::remove_file(root.join(&note)).unwrap(),
                };
                if case.disk.is_some() {
                    on_disk(case.disk);
                }

                // As the watcher hears of it.
                let (tell, told) = std::sync::mpsc::channel();
                let tell_again = tell.clone();
                cache.on_touch(move |_| {
                    let _ = tell.send(());
                });
                let (note, note_cache, index) = (path.clone(), cache.clone(), search_index.clone());
                let others = move || {
                    if let Some(text) = case.write {
                        on_disk(text);
                        tell_again.send(()).unwrap();
                    }
                    for text in case.index {
                        match text {
                            Some(text) => index.update_note("v", &parse(text)),
                            None => index.remove_note("v", &note),
                        }
                        .unwrap();
                    }
                    for text in case.cache {
                        match text {
                            Some(text) => note_cache.update_note("v", &parse(text)),
                            None => note_cache.remove_note("v", &note),
                        }
                        .unwrap();
                    }
                };

                let changed = Changed {
                    notes: [path.clone()].into(),
                    ..Changed::default()
                };
                let mut follower = Follower::new(&vault.state, "v").await.unwrap();
                let others = std::sync::Mutex::new(Some(others));
                let now = Arc::new(move |at: Option<Step>| {
                    if at == step {
                        if let Some(others) = others.lock().unwrap().take() {
                            others();
                        }
                    }
                });
                let meanwhile = now.clone();
                follower.meanwhile = Box::new(move |step| meanwhile(Some(step)));
                follower.follow(&changed).unwrap();
                now(None);
                let mut rounds = 0;
                while told.try_recv().is_ok() {
                    while told.try_recv().is_ok() {}
                    rounds += 1;
                    follower.follow(&changed).unwrap();
                }
                assert!(rounds <= 1, "{what}: {rounds} rounds");

                assert_eq!(cache.take_touched(|_| true), HashMap::new(), "{what}");
                let mut events = Vec::new();
                while let Ok(event) = vault.events.try_recv() {
                    let is_there = event.event_type == EventType::NoteUpdated;
                    assert_eq!(event.hash.is_some(), is_there, "{what}");
                    events.push(event.hash);
                }
                let is_now = case.write.unwrap_or(case.disk);
                let paths = HashSet::from([path.clone()]);
                for word in ["one", "two", "three"] {
                    let found = search_index.search_in_paths(word, 10, &paths).unwrap();
                    let is_there = is_now.is_some_and(|text| text.contains(word));
                    assert_eq!(!found.is_empty(), is_there, "{what}: {word} in the index");
                }
                let hash = cache.hash_of_note("v", &path).unwrap();
                assert_eq!(hash.is_some(), is_now.is_some(), "{what}");
                if !events.is_empty() || is_now != case.known {
                    assert_eq!(events.last(), Some(&hash), "{what}");
                }
                if case.cache.iter().all(|told| *told == is_now) {
                    let count = events.len();
                    events.dedup();
                    assert_eq!(events.len(), count, "{what}: told twice");
                }
            }
        }
        vault.assert_indexed("all of them").await;
    }

    /// As in the test above, with the watcher.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_watcher_puts_right_what_the_cache_is_told_too_late() {
        let mut vault = Vault::watched(&[("a/n.md", "word one"), ("c.md", "word")]).await;
        let cache = vault.state.read().await.vaults["v"].cache.clone();
        let parse = |path: &str, text: &str| {
            let name = VaultName::new("v".to_string());
            parse_note(&name, &VaultPath::new(path), text)
        };
        fs::write(vault.root.join("a/n.md"), "word three").unwrap();
        fs::remove_file(vault.root.join("c.md")).unwrap();
        let events = ["note.deleted c.md", "note.updated a/n.md"];
        assert_eq!(vault.events_after(2).await, events);

        cache
            .update_note("v", &parse("a/n.md", "word two"))
            .unwrap();
        cache.update_note("v", &parse("c.md", "word two")).unwrap();
        assert_eq!(vault.events_after(2).await, events);
        vault.assert_indexed("after late updates").await;
        cache.remove_note("v", "a/n.md").unwrap();
        assert_eq!(vault.events_after(1).await, ["note.updated a/n.md"]);
        vault.assert_indexed("after a late removal").await;
    }

    /// The database can be busy, or the disk full for a moment. Nobody else says anything then.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_correction_that_fails_is_tried_again() {
        let mut vault = Vault::watched(&[("a/n.md", "word three")]).await;
        assert_eq!(vault.events().await, [""; 0]);
        let cache = vault.state.read().await.vaults["v"].cache.clone();
        let run = |sql: &str| cache.connection().execute_batch(sql).unwrap();
        let path = VaultPath::new("a/n.md");
        let late = parse_note(&VaultName::new("v".to_string()), &path, "word two");

        // The watcher waits until the fault is there.
        let turn = Follower::new(&vault.state, "v").await.unwrap();
        cache.update_note("v", &late).unwrap();
        run("CREATE TRIGGER fail BEFORE DELETE ON notes BEGIN SELECT RAISE(ABORT, 'no'); END");
        drop(turn);
        assert_eq!(vault.events().await, [""; 0]);
        let hash = cache.hash_of_note("v", "a/n.md").unwrap();
        assert_eq!(hash.as_ref(), Some(&late.hash), "it failed");

        run("DROP TRIGGER fail");
        vault.wait_until_indexed("without any other change").await;
        assert_eq!(vault.events_after(1).await, ["note.updated a/n.md"]);
    }

    /// The clock of these tests runs by itself whenever everybody waits.
    #[tokio::test(start_paused = true)]
    async fn a_correction_that_fails_for_long_is_tried_until_it_works() {
        let mut vault = Vault::watched(&[("a/n.md", "word three"), ("b.md", "word")]).await;
        let cache = vault.state.read().await.vaults["v"].cache.clone();
        let run = |sql: &str| cache.connection().execute_batch(sql).unwrap();
        const FAIL: &str =
            "CREATE TRIGGER fail BEFORE DELETE ON notes BEGIN SELECT RAISE(ABORT, 'no'); END";
        let name = VaultName::new("v".to_string());
        let late = parse_note(&name, &VaultPath::new("a/n.md"), "word two");
        let other = parse_note(&name, &VaultPath::new("b.md"), "word");
        let is_late = || cache.hash_of_note("v", "a/n.md").unwrap().as_ref() == Some(&late.hash);
        let sleep = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
        let fails_for = async |seconds| {
            // The watcher waits until the fault is there.
            let turn = Follower::new(&vault.state, "v").await.unwrap();
            cache.update_note("v", &late).unwrap();
            run(FAIL);
            drop(turn);
            sleep(seconds).await;
            assert!(is_late(), "it failed");
        };

        fails_for(3600).await;
        run("DROP TRIGGER fail");
        sleep(62).await;
        assert!(!is_late(), "no other note changed");
        vault.assert_indexed("after an hour").await;

        // Whatever is new does not wait for the pause.
        for seconds in [300, 317, 334] {
            fails_for(seconds).await;
            run("DROP TRIGGER fail");
            cache.update_note("v", &other).unwrap();
            sleep(1).await;
            assert!(!is_late(), "with the other note, after {seconds} s");
        }

        // For a vault that is not loaded nothing is tried, also when it is there again.
        fails_for(600).await;
        let unloaded = vault.state.write().await.vaults.remove("v").unwrap();
        sleep(120).await;
        run("DROP TRIGGER fail");
        vault
            .state
            .write()
            .await
            .vaults
            .insert("v".to_string(), unloaded);
        sleep(3600).await;
        assert!(is_late(), "nobody tried");
        cache.update_note("v", &other).unwrap();
        sleep(1).await;
        assert!(!is_late(), "with the other note again");

        // Nothing is left of a watcher that ends in the middle of it.
        fails_for(600).await;
        vault.watcher = None;
        sleep(1).await;
        assert_eq!(Arc::strong_count(&vault.state), 1);
    }

    const CONFIG: &str = ".notesmith/vault.toml";
    const PLAIN: &str = "name = \"v\"\n";
    const REVIEW: &str =
        "name = \"v\"\n[task_statuses]\n\"!\" = { label = \"Review\", group = \"done\" }\n";
    const FAIL: &str = "
        CREATE TRIGGER fail BEFORE DELETE ON notes BEGIN SELECT RAISE(ABORT, 'no'); END;
        CREATE TRIGGER fail_groups BEFORE UPDATE ON tasks BEGIN SELECT RAISE(ABORT, 'no'); END;";
    const WORK: &str = "DROP TRIGGER fail; DROP TRIGGER fail_groups;";

    impl Vault {
        /// Waits by the real clock, by which the system tells of files. The other clock may stand still.
        async fn wait_for(&self, what: &str, is_so: impl Fn(&VaultState) -> bool) {
            let started = std::time::Instant::now();
            while !is_so(&self.state.read().await.vaults["v"]) {
                assert!(started.elapsed() < Duration::from_secs(30), "{what}");
                std::thread::sleep(Duration::from_millis(20));
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        async fn run(&self, sql: &str) {
            let state = self.state.read().await;
            let conn = state.vaults["v"].cache.connection();
            conn.execute_batch(sql).unwrap();
        }

        /// The text and group of each task.
        async fn tasks(&self) -> Vec<String> {
            tasks(&self.state.read().await.vaults["v"])
        }
    }

    fn tasks(vault: &VaultState) -> Vec<String> {
        let conn = vault.cache.connection();
        let select = "SELECT text || ' ' || status_group FROM tasks ORDER BY note_path";
        let mut select = conn.prepare(select).unwrap();
        let rows = select.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn knows_review(vault: &VaultState) -> bool {
        let config = vault.vault_config.load();
        config.task_statuses.map().statuses.contains_key(&'!')
    }

    /// Another process that writes, for example, holds up both.
    #[tokio::test(start_paused = true)]
    async fn settings_and_notes_that_fail_for_long_are_tried_until_they_work() {
        let mut vault = Vault::watched(&[
            (CONFIG, PLAIN),
            ("a.md", "- [!] review"),
            ("b.md", "- [!] other"),
        ])
        .await;
        let sleep = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
        assert_eq!(vault.events().await, [""; 0]);
        let old = ["review open", "other open"];

        vault.run(FAIL).await;
        write(&vault.root, CONFIG, REVIEW);
        write(&vault.root, "a.md", "- [!] changed");
        vault.wait_for("the settings are read", knows_review).await;
        sleep(3600).await;
        assert_eq!(vault.tasks().await, old);
        assert_eq!(vault.events().await, [""; 0], "nobody hears of it yet");
        vault.run(WORK).await;
        sleep(62).await;
        assert_eq!(vault.tasks().await, ["changed done", "other done"]);
        let both = ["config.changed .notesmith/vault.toml", "note.updated a.md"];
        assert_eq!(vault.events().await, both);
        sleep(3600).await;
        assert_eq!(vault.events().await, [""; 0], "once");

        // What was written last counts, also if what was there before never worked.
        vault.run(FAIL).await;
        for name in ["one", "two", "three"] {
            write(&vault.root, CONFIG, &format!("name = \"{name}\"\n"));
            let is_read = |it: &VaultState| it.vault_config.load().name == name;
            vault.wait_for(name, is_read).await;
            sleep(600).await;
        }
        assert_eq!(vault.tasks().await, ["changed done", "other done"]);
        vault.run(WORK).await;
        sleep(62).await;
        assert_eq!(vault.tasks().await, ["changed open", "other open"]);
        assert_eq!(vault.events().await, both[..1], "once for all of them");

        // The settings that count are still those of before a mistake, and they failed, too.
        vault.run(FAIL).await;
        write(&vault.root, CONFIG, REVIEW);
        vault.wait_for("the settings are read", knows_review).await;
        write(&vault.root, CONFIG, "name = ");
        std::thread::sleep(Duration::from_millis(500));
        sleep(600).await;
        vault.run(WORK).await;
        sleep(62).await;
        assert_eq!(vault.tasks().await, ["changed done", "other done"]);
        let error = ["config.error .notesmith/vault.toml"];
        assert_eq!(vault.events().await, error);

        // Nothing is done for a vault that is not loaded, and nothing is left of its watcher.
        vault.run(FAIL).await;
        write(&vault.root, CONFIG, PLAIN);
        let forgotten = |it: &VaultState| !knows_review(it);
        vault.wait_for("the settings are read", forgotten).await;
        sleep(600).await;
        vault.run(WORK).await;
        let unloaded = vault.state.write().await.vaults.remove("v").unwrap();
        sleep(3600).await;
        assert_eq!(tasks(&unloaded), ["changed done", "other done"]);
        assert_eq!(vault.events().await, [""; 0]);
        vault.watcher = None;
        sleep(1).await;
        assert_eq!(Arc::strong_count(&vault.state), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn settings_that_change_just_before_the_vault_is_away_are_read_when_it_is_back() {
        let mut vault = Vault::watched(&[(CONFIG, PLAIN), ("a.md", "- [!] review")]).await;
        let sleep = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
        assert_eq!(vault.events().await, [""; 0]);
        let away = vault.dir.path().join("away");

        for (config, seconds, tasks) in [
            (REVIEW, 1, "review done"),
            (PLAIN, 3600, "review open"),
            (REVIEW, 3600, "review done"),
        ] {
            write(&vault.root, CONFIG, config);
            fs::rename(&vault.root, &away).unwrap();
            // The system tells of it by the real clock.
            std::thread::sleep(Duration::from_millis(500));
            sleep(seconds).await;
            assert_eq!(vault.events().await, [""; 0], "away for {seconds} s");
            assert_ne!(vault.tasks().await, [tasks], "away for {seconds} s");

            fs::rename(&away, &vault.root).unwrap();
            sleep(62).await;
            assert_eq!(vault.tasks().await, [tasks], "back after {seconds} s");
            let changed = ["config.changed .notesmith/vault.toml"];
            assert_eq!(vault.events().await, changed, "back after {seconds} s");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn settings_that_cannot_be_read_are_told_once_and_hold_up_no_note() {
        let mut vault = Vault::watched(&[(CONFIG, PLAIN), ("a.md", "- [!] review")]).await;
        let sleep = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
        assert_eq!(vault.events().await, [""; 0]);

        // Nobody can read a folder as a file, not even the administrator.
        fs::remove_file(vault.root.join(CONFIG)).unwrap();
        fs::create_dir(vault.root.join(CONFIG)).unwrap();
        write(&vault.root, "a.md", "- [!] changed");
        let changed = |it: &VaultState| tasks(it) == ["changed open"];
        vault.wait_for("the note", changed).await;
        sleep(3600).await;
        assert_eq!(
            vault.events().await,
            ["config.error .notesmith/vault.toml", "note.updated a.md"]
        );

        fs::remove_dir(vault.root.join(CONFIG)).unwrap();
        write(&vault.root, CONFIG, REVIEW);
        let done = |it: &VaultState| tasks(it) == ["changed done"];
        vault.wait_for("the settings", done).await;
        sleep(3600).await;
        assert_eq!(
            vault.events().await,
            ["config.changed .notesmith/vault.toml"]
        );
    }

    /// Such as a link to a drive that is not there yet. The system tells of nothing behind it.
    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn settings_that_cannot_be_read_for_long_are_read_when_they_can() {
        let mut vault = Vault::watched(&[(CONFIG, PLAIN), ("a.md", "- [!] review")]).await;
        let sleep = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
        assert_eq!(vault.events().await, [""; 0]);
        let [target, link, new] = ["target", "link", "new"].map(|it| vault.dir.path().join(it));

        // A link to itself.
        std::os::unix::fs::symlink(&target, &target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        fs::rename(&link, vault.root.join(CONFIG)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        sleep(3600).await;
        let error = ["config.error .notesmith/vault.toml"];
        assert_eq!(vault.events().await, error);

        fs::write(&new, REVIEW).unwrap();
        fs::rename(&new, &target).unwrap();
        sleep(62).await;
        assert_eq!(vault.tasks().await, ["review done"]);
        assert_eq!(
            vault.events().await,
            ["config.changed .notesmith/vault.toml"]
        );
    }

    #[tokio::test]
    async fn what_the_cache_is_told_after_the_watcher_is_not_announced_again() {
        let mut vault = Vault::read(&[("a/n.md", "word"), ("a/gone.md", "word"), ("c.md", "word")]);
        let follow = async |folder: &str| {
            let changed = Changed {
                folders: [folder.to_string()].into(),
                ..Changed::default()
            };
            let follower = Follower::new(&vault.state, "v").await.unwrap();
            follower.follow(&changed).unwrap();
        };
        let cache = vault.state.read().await.vaults["v"].cache.clone();
        let parse = |path: &str, text: &str| {
            let vault_name = VaultName::new("v".to_string());
            parse_note(&vault_name, &VaultPath::new(path), text)
        };

        write(&vault.root, "a/n.md", "word two");
        fs::remove_file(vault.root.join("a/gone.md")).unwrap();
        follow("a").await;
        cache
            .update_note("v", &parse("a/n.md", "word two"))
            .unwrap();
        cache.remove_note("v", "a/gone.md").unwrap();
        follow("a").await;

        // What is in another folder waits until that one is compared.
        write(&vault.root, "c.md", "word two");
        cache.update_note("v", &parse("c.md", "word two")).unwrap();
        follow("a").await;
        follow("").await;

        // Somebody else moves the note before that.
        cache
            .update_note("v", &parse("a/n.md", "word three"))
            .unwrap();
        fs::remove_file(vault.root.join("a/n.md")).unwrap();
        write(&vault.root, "b/n.md", "word three");
        follow("").await;
        assert_eq!(
            vault.events().await,
            [
                "note.deleted a/gone.md",
                "note.moved a/n.md -> b/n.md",
                "note.updated a/n.md",
                "note.updated c.md"
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn somebody_who_writes_all_the_time_holds_up_nobody() {
        let vault = Vault::watched(&[("a/n.md", "word"), ("c.md", "word")]).await;
        // Its first comparison would find the folder without waiting for quiet.
        tokio::time::sleep(Duration::from_millis(500)).await;
        vault.rename("a", "b");
        let started = Instant::now();
        let cache = vault.state.read().await.vaults["v"].cache.clone();
        let name = VaultName::new("v".to_string());
        let mut number = 0;
        while vault.count("b").await == 0 {
            // Without an end to the waiting it would never be found. A busy computer takes longer.
            assert!(started.elapsed() < Duration::from_secs(15));
            number += 1;
            write(&vault.root, "c.md", &format!("word {number}"));
            let late = parse_note(&name, &VaultPath::new("c.md"), &format!("late {number}"));
            cache.update_note("v", &late).unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        vault.wait_until_indexed("the other note as well").await;
    }

    #[tokio::test]
    async fn at_most_a_hundred_notes_are_announced_one_by_one() {
        let mut vault = Vault::read(&[("c.md", "word")]);
        for number in 0..51 {
            write(
                &vault.root,
                &format!("old/{number}.md"),
                &format!("old {number}"),
            );
        }
        let change = |follower: Follower| {
            let changed = Changed {
                folders: ["old".to_string(), "new".to_string()].into(),
                ..Changed::default()
            };
            follower.follow(&changed).unwrap();
        };
        change(Follower::new(&vault.state, "v").await.unwrap());
        assert_eq!(vault.events().await.len(), 51);
        vault.rename("old", "new");
        change(Follower::new(&vault.state, "v").await.unwrap());
        assert_eq!(vault.events().await.len(), 51, "a move is one event");
        fs::remove_dir_all(vault.root.join("new")).unwrap();
        for number in 0..51 {
            write(
                &vault.root,
                &format!("old/{number}.md"),
                &format!("other {number}"),
            );
        }
        change(Follower::new(&vault.state, "v").await.unwrap());
        assert_eq!(vault.events().await, ["cache.rebuilt "]);
    }

    /// Needs a user who is not allowed everything.
    #[cfg(unix)]
    #[tokio::test]
    async fn notes_that_cannot_be_read_now_stay() {
        use std::os::unix::fs::PermissionsExt;

        let vault = Vault::read(&[
            ("a/n.md", "word"),
            ("a/deep/m.md", "word"),
            ("b.md", "word"),
            ("gone.md", "word"),
        ]);
        let allow = |path: &str, mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(vault.root.join(path), mode).unwrap();
        };
        let paths = async || {
            let state = vault.state.read().await;
            let cached = state.vaults["v"].cache.hashes_in_folder("v", "").unwrap();
            cached.into_keys().collect::<BTreeSet<_>>()
        };
        let follow = async |folder: &str| {
            let changed = Changed {
                folders: [folder.to_string()].into(),
                notes: ["a/n.md".to_string(), "b.md".to_string()].into(),
                ..Changed::default()
            };
            let follower = Follower::new(&vault.state, "v").await.unwrap();
            (
                follower.missed().map(|missed| missed.notes.len()),
                follower.follow(&changed),
            )
        };

        allow("", 0);
        if fs::read_dir(&vault.root).is_ok() {
            allow("", 0o755);
            eprintln!("not tested: this user may read everything");
            return;
        }
        let before = paths().await;
        let (missed, followed) = follow("").await;
        assert!(missed.is_err() && followed.is_err());
        allow("", 0o755);
        assert_eq!(paths().await, before);

        // The rest of the vault is still followed.
        fs::remove_file(vault.root.join("gone.md")).unwrap();
        write(&vault.root, "beside/new.md", "word");
        let left = ["a/deep/m.md", "a/n.md", "b.md", "beside/new.md"].map(String::from);
        for mode in [0, 0o400, 0o100] {
            allow("a", mode);
            allow("b.md", 0);
            for folder in ["a", "a/deep", ""] {
                let (missed, followed) = follow(folder).await;
                followed.unwrap();
                assert!(missed.unwrap() <= 2);
            }
            assert_eq!(follow("").await.0.unwrap(), 0);
            allow("a", 0o755);
            assert_eq!(paths().await, BTreeSet::from(left.clone()), "{mode:o}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_is_missed_only_for_a_moment_is_not_missed() {
        let vault = Vault::read(&[("n.md", "word")]);
        write(&vault.root, "moment.md", "word");
        let state = vault.state.clone();
        let search =
            tokio::spawn(async move { crate::watcher::find_missed(&state, "v").await.unwrap() });
        tokio::time::sleep(Duration::from_millis(150)).await;
        fs::remove_file(vault.root.join("moment.md")).unwrap();
        assert!(search.await.unwrap().is_none());

        write(&vault.root, "stays.md", "word");
        let (_, missed) = crate::watcher::find_missed(&vault.state, "v")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(missed.notes, ["stays.md".to_string()].into());
        assert!(missed.others.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rebuild_waits_for_its_turn() {
        let vault = Vault::read(&[("n.md", "word")]);
        let turn = Follower::new(&vault.state, "v").await.unwrap();
        let rebuild = tokio::spawn(crate::routes::vaults::reindex_vault(
            State(vault.state.clone()),
            UrlPath("v".to_string()),
            axum::extract::Query(serde_json::from_str("{}").unwrap()),
        ));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!rebuild.is_finished());
        drop(turn);
        assert!(rebuild.await.unwrap().is_ok());

        fs::rename(&vault.root, vault.dir.path().join("elsewhere")).unwrap();
        let rebuild = crate::routes::vaults::reindex_vault(
            State(vault.state.clone()),
            UrlPath("v".to_string()),
            axum::extract::Query(serde_json::from_str("{}").unwrap()),
        );
        assert!(rebuild.await.is_err());
        assert_eq!(vault.count("").await, 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn links_to_notes_in_a_renamed_folder_follow_if_the_request_renames_it() {
        let vault = Vault::read(&[("old/b.md", "x"), ("a.md", "[[b]] [[old/b]] [[new/b]]")]);
        let dangling = async || -> String {
            let state = vault.state.read().await;
            let conn = state.vaults["v"].cache.connection();
            conn.query_row(
                "SELECT ifnull(group_concat(raw_target), '') FROM v_dangling_links",
                [],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(dangling().await, "new/b");
        assert!(vault.rename_by_request("old", "new").await);
        assert_eq!(dangling().await, "");
        let text = fs::read_to_string(vault.root.join("a.md")).unwrap();
        assert_eq!(text, "[[b]] [[new/b]] [[new/b]]");
    }

    /// A picture comes before a note whose name is that of the picture and `.md`.
    #[tokio::test(flavor = "multi_thread")]
    async fn files_that_are_no_notes_change_where_links_lead() {
        let mut vault = Vault::watched(&[
            ("a/n.md", "![c](../s/c.png) ![[c.png]]"),
            ("s/c.png.md", "word"),
            ("s/d.pdf", ""),
        ])
        .await;
        let in_list = async || {
            let list = crate::routes::notes::list_notes(
                State(vault.state.clone()),
                UrlPath("v".to_string()),
            );
            let notes = list.await.unwrap().0;
            let files = notes.into_iter().flat_map(|note| note.other_files);
            files.collect::<Vec<_>>()
        };
        let links = async || {
            let state = vault.state.read().await;
            let conn = state.vaults["v"].cache.connection();
            conn.query_row("SELECT count(resolved_path) FROM links", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        assert_eq!((links().await, in_list().await.len()), (2, 0));
        // Nothing about the note with its name: that has not changed.
        let told = |paths: &str| [format!("file.changed {paths}")];

        write(&vault.root, "s/c.png", "");
        vault.wait_until_indexed("a new file").await;
        assert_eq!(
            (links().await, in_list().await),
            (0, vec!["s/c.png".to_string()])
        );
        assert_eq!(vault.events_after(1).await, told("s/c.png"));

        // No link leads to the others, and nobody asks what is in this one. Links never lead to the last three.
        write(&vault.root, "s/c.png", "other");
        for path in ["s/e.png", "s/.e.png", ".notesmith/e.png", "s/Makefile"] {
            write(&vault.root, path, "");
        }
        fs::remove_file(vault.root.join("s/d.pdf")).unwrap();
        vault.wait_until_indexed("others").await;
        // Perhaps in two events, and the settings have their own.
        let events = vault.events_after(1).await;
        let files = events
            .iter()
            .filter_map(|it| it.strip_prefix("file.changed "));
        let files: Vec<_> = files.flat_map(|it| it.split(", ")).collect();
        assert_eq!(files, ["s/d.pdf", "s/e.png"]);
        assert!(
            !events.iter().any(|it| it.starts_with("note.")),
            "{events:?}"
        );

        vault.rename("s/c.png", "s/x.png");
        vault.wait_until_indexed("another name").await;
        assert_eq!(vault.events_after(1).await, told("s/c.png, s/x.png"));

        // A folder without notes.
        fs::create_dir(vault.root.join("p")).unwrap();
        vault.rename("s/x.png", "p/c.png");
        vault.wait_until_indexed("in a folder").await;
        assert_eq!(vault.events_after(1).await, told("s/x.png, p/c.png"));
        fs::rename(vault.root.join("p"), vault.dir.path().join("p")).unwrap();
        vault.wait_until_indexed("out of the vault").await;
        assert_eq!(vault.events_after(1).await, told("p/c.png"));

        // The watcher was not there.
        vault.watcher = None;
        write(&vault.root, "s/c.png", "");
        vault.watch().await;
        vault.wait_until_indexed("without the watcher").await;
        assert_eq!(vault.events_after(1).await, told("s/c.png"));

        // Whoever hears of it asks for a page, and has to get one with it.
        vault.watcher = None;
        let files = vault.state.read().await.vaults["v"].files.clone();
        let has = async |path| files.list(&vault.root).await.ok().unwrap().contains(path);
        assert!(!has("s/new.png").await);
        write(&vault.root, "s/new.png", "");
        assert!(!has("s/new.png").await, "the list is kept");
        let follower = Follower::new(&vault.state, "v").await.unwrap();
        let changed = Changed::everything_at(vec!["s/new.png".to_string()]);
        follower.follow(&changed).unwrap();
        drop(follower);
        assert!(has("s/new.png").await);
    }

    /// A hook is a program of the user, and runs for a note only if its file changed, however many links lead elsewhere then.
    #[tokio::test(flavor = "multi_thread")]
    async fn hooks_run_only_for_notes_that_changed() {
        let mut vault = Vault::read(&[
            (
                "links.md",
                "![[c.png]] [[c.png.md]] [[Same]] [[new]] [[f/in]]",
            ),
            ("s/c.png.md", "word"),
            ("like.md", "---\ntitle: c.png\n---\n"),
            ("same.md", "---\ntitle: Same title\n---\n"),
            ("titled.md", "---\ntitle: new\n---\n"),
            ("f/in.md", "word"),
        ]);
        let ran = vault.dir.path().join("ran");
        let script = format!("cat >> '{0}'; echo >> '{0}'\n", ran.display());
        write(&vault.root, ".notesmith/hook.sh", &script);
        {
            let hook = Some(".notesmith/hook.sh".to_string());
            let mut config = VaultConfig::default();
            config.hooks.on_note_create = hook.clone();
            config.hooks.on_note_update = hook;
            let state = vault.state.read().await;
            state.vaults["v"].vault_config.store(Arc::new(config));
        }
        let runner = notesmith_hooks::HookRunner::default();
        let _listener = crate::hooks::start_vault_hooks(vault.state.clone(), runner).await;
        vault.watch().await;
        let event_tx = vault.state.read().await.event_tx.clone();
        let root = vault.root.clone();
        let rename = |from: &str, to: &str| fs::rename(root.join(from), root.join(to)).unwrap();
        let mut ran_for = async |what: &str| {
            vault.wait_until_indexed(what).await;
            vault.events_after(1).await;
            crate::hooks::all_handled(&event_tx).await;
            // The one of this wait is none that the next change makes.
            while vault.events.try_recv().is_ok() {}
            let text = fs::read_to_string(&ran).unwrap_or_default();
            _ = fs::remove_file(&ran);
            let runs = text.lines().filter(|line| !line.is_empty());
            let path = |line: &str| {
                let run: serde_json::Value = serde_json::from_str(line).unwrap();
                run["path"].as_str().unwrap().to_string()
            };
            runs.map(path).collect::<Vec<_>>()
        };
        let none = [""; 0];

        write(&root, "s/c.png", "");
        assert_eq!(ran_for("a picture comes").await, none);
        rename("s/c.png", "s/d.png");
        assert_eq!(ran_for("it is renamed").await, none);
        rename("s/d.png", "c.png");
        assert_eq!(ran_for("and again").await, none);
        fs::remove_file(root.join("c.png")).unwrap();
        assert_eq!(ran_for("it goes").await, none);

        write(&root, "other.md", "---\ntitle: Same title\n---\n");
        assert_eq!(ran_for("a title twice").await, ["other.md"]);
        write(&root, "other.md", "---\ntitle: c.png\n---\n");
        assert_eq!(ran_for("another title").await, ["other.md"]);
        fs::remove_file(root.join("other.md")).unwrap();
        assert_eq!(ran_for("one of them goes").await, none);

        write(&root, "new.md", "word");
        assert_eq!(ran_for("a note that links lead to").await, ["new.md"]);
        fs::remove_file(root.join("new.md")).unwrap();
        assert_eq!(ran_for("it goes as well").await, none);

        rename("f", "g");
        assert_eq!(ran_for("a folder").await, none);
    }

    /// As many at once as the channel of the events holds, and files that are no notes with them.
    #[tokio::test(flavor = "multi_thread")]
    async fn files_push_no_note_out_of_the_queue_for_hooks() {
        let mut vault = Vault::read(&[("block.md", "word")]);
        let at = vault.dir.path().to_path_buf();
        let (began, go, ran) = (at.join("began"), at.join("go"), at.join("ran"));
        let script = format!(
            "touch '{}'; until [ -e '{}' ]; do sleep 0.05; done; echo >> '{}'\n",
            began.display(),
            go.display(),
            ran.display()
        );
        write(&vault.root, ".notesmith/hook.sh", &script);
        {
            let hook = Some(".notesmith/hook.sh".to_string());
            let mut config = VaultConfig::default();
            config.hooks.on_note_update = hook;
            let state = vault.state.read().await;
            state.vaults["v"].vault_config.store(Arc::new(config));
        }
        // It may not end the script that waits.
        let runner = notesmith_hooks::HookRunner {
            timeout: Duration::from_secs(3600),
        };
        let _listener = crate::hooks::start_vault_hooks(vault.state.clone(), runner).await;
        vault.watch().await;
        write(&vault.root, "block.md", "other word");
        crate::hooks::wait_until("the first hook runs", || began.exists()).await;
        assert_eq!(vault.events_after(1).await, ["note.updated block.md"]);
        for (folder, notes) in [("a", 99), ("b", 99), ("c", 57)] {
            for note in 0..notes {
                write(&at.join(folder), &format!("{note}.md"), "word");
            }
            write(&at.join(folder), "a.png", "");
            fs::rename(at.join(folder), vault.root.join(folder)).unwrap();
            vault.wait_until_indexed(folder).await;
            let told = vault.events_after(notes + 1).await;
            let told = told.iter().filter(|it| it.starts_with("note.updated "));
            assert_eq!(told.count(), notes, "{folder}");
        }
        fs::write(&go, "").unwrap();
        let event_tx = vault.state.read().await.event_tx.clone();
        crate::hooks::all_handled(&event_tx).await;
        assert_eq!(fs::read_to_string(&ran).unwrap().len(), 256);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn folders_changed_on_the_disk_are_indexed() {
        let mut vault = Vault::watched(&[
            ("a/n.md", NOTE),
            ("a/b/c/b.md", "word"),
            ("a_/n.md", "word other"),
            ("a%/n.md", "word more"),
            ("A0/n.md", "word third"),
            ("note.md", "word"),
        ])
        .await;
        let other = vault.dir.path().join("other");
        fs::create_dir(&other).unwrap();

        vault.rename("a", "x");
        vault.wait_until_indexed("renamed").await;
        assert_eq!(
            vault.events().await,
            [
                "note.moved a/b/c/b.md -> x/b/c/b.md",
                "note.moved a/n.md -> x/n.md"
            ]
        );

        vault.rename("x/b/c", "a_/c");
        vault.wait_until_indexed("moved into another folder").await;
        assert_eq!(vault.events().await, ["note.moved x/b/c/b.md -> a_/c/b.md"]);

        fs::rename(vault.root.join("a_"), other.join("a_")).unwrap();
        vault.wait_until_indexed("moved out of the vault").await;
        assert_eq!(
            vault.events().await,
            ["note.deleted a_/c/b.md", "note.deleted a_/n.md"]
        );

        fs::write(other.join("a_/n.md"), "word changed outside").unwrap();
        fs::rename(other.join("a_"), vault.root.join("back")).unwrap();
        vault.wait_until_indexed("moved into the vault").await;
        assert_eq!(
            vault.events().await,
            ["note.updated back/c/b.md", "note.updated back/n.md"]
        );

        vault.rename("back", ".trash");
        vault.wait_until_indexed("renamed into a hidden name").await;
        vault.rename(".trash", ".git");
        vault
            .wait_until_indexed("renamed into a reserved name")
            .await;
        assert!(
            !vault
                .indexed()
                .await
                .iter()
                .any(|row| row.contains("c/b.md"))
        );
        vault.rename(".git", "back");
        vault.wait_until_indexed("renamed out of it").await;

        fs::remove_dir_all(vault.root.join("back")).unwrap();
        vault.wait_until_indexed("deleted").await;

        for step in ["1", "2", "3", "4"] {
            let from = if step == "1" { "x" } else { "y" };
            vault.rename(from, "z");
            vault.rename("z", "y");
        }
        write(&vault.root, "y/new/n.md", "word");
        vault.rename("y/new", "y/newer");
        vault.wait_until_indexed("several in a row").await;

        // Two folders change their names.
        vault.rename("y", "tmp");
        vault.rename("a%", "y");
        vault.rename("tmp", "a%");
        vault.wait_until_indexed("swapped").await;
        assert!(vault.indexed().await.len() > 10);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_vault_that_is_read_all_the_time_is_still_followed() {
        let vault = Vault::watched(&[("a/n.md", "word"), ("c.md", "word")]).await;
        vault.rename("a", "b");
        write(&vault.root, "c.md", "word and more");
        let started = Instant::now();
        while vault.count("b").await == 0 {
            assert!(started.elapsed() < Duration::from_secs(10));
            fs::read(vault.root.join("c.md")).unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        vault.wait_until_indexed("the note as well").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_can_have_the_name_of_a_note() {
        let vault = Vault::watched(&[("n.md", "word"), ("f/a.md", "word"), ("z.md", "word")]).await;
        fs::remove_file(vault.root.join("n.md")).unwrap();
        vault.rename("f", "n.md");
        write(&vault.root, "z.md", "word and more");
        vault.wait_until_indexed("a folder instead of a note").await;

        vault.rename("n.md", "m.md");
        vault.wait_until_indexed("renamed").await;
        fs::remove_dir_all(vault.root.join("m.md")).unwrap();
        fs::write(vault.root.join("m.md"), "word").unwrap();
        vault.wait_until_indexed("a note instead of a folder").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_renamed_before_the_watcher_is_there_is_found_by_it() {
        let mut vault = Vault::read(&[("a/n.md", NOTE), ("a/b.md", "word"), ("c.md", "word")]);
        // It cannot be read, and must not keep the others from being found.
        fs::write(vault.root.join("bad.md"), [0xff, 0xfe]).unwrap();
        vault.rename("a", "b");
        vault.watch().await;
        vault.wait_until_indexed("renamed during the start").await;
        assert_eq!(
            vault.events().await,
            ["note.moved a/b.md -> b/b.md", "note.moved a/n.md -> b/n.md"]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn thousands_of_notes_are_announced_as_one_change() {
        let vault = Vault::read(&[("c.md", "word")]);
        for number in 0..2_000 {
            let text = format!("{NOTE}{number} [[{}]]", number + 1);
            write(
                &vault.root,
                &format!("a/{}/{number}.md", number % 100),
                &text,
            );
        }
        let mut vault = vault;
        vault.watch().await;
        // The first comparison finds them one by one, and still takes them in at once.
        for _ in 0..3000 {
            if vault.count("a").await >= 2_000 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(vault.count("a").await, 2_000);
        // Before it tells that, it writes the full-text index too.
        assert_eq!(vault.events_after(1).await, ["cache.rebuilt "]);
        // How fast this computer is now.
        let read_anew = || {
            let started = Instant::now();
            vault.expected();
            started.elapsed()
        };
        let anew = read_anew();

        let started = Instant::now();
        assert!(vault.rename_by_request("a", "b").await);
        let renamed = started.elapsed();
        println!("renamed 2,000 notes in {renamed:?}, read them anew in {anew:?}");
        // It may have become busier meanwhile.
        assert!(renamed < anew * 5 || renamed < read_anew() * 5);
        assert_eq!(vault.events().await, ["cache.rebuilt "]);
        assert_eq!((vault.count("a").await, vault.count("b").await), (0, 2_000));
        let state = vault.state.read().await;
        let found = state.vaults["v"]
            .search_index
            .search("word", 4_000)
            .unwrap();
        let moved = found.iter().filter(|found| found.path.starts_with("b/"));
        assert_eq!((moved.count(), found.len()), (2_000, 2_001));
    }

    #[tokio::test]
    async fn a_vault_whose_disk_is_gone_keeps_its_notes() {
        let vault = Vault::read(&[("a/n.md", "word")]);
        let before = vault.indexed().await;
        fs::rename(&vault.root, vault.dir.path().join("elsewhere")).unwrap();
        let follower = Follower::new(&vault.state, "v").await.unwrap();
        for folder in ["", "a"] {
            let changed = Changed {
                folders: [folder.to_string()].into(),
                ..Changed::default()
            };
            assert!(follower.follow(&changed).is_err());
        }
        assert!(follower.missed().is_err());
        assert_eq!(vault.indexed().await, before);
    }

    /// The place of a drive that is not connected anymore. The system can tell of that, too.
    #[tokio::test(flavor = "multi_thread")]
    async fn notes_of_an_emptied_vault_stay() {
        let vault = Vault::read(&[("a/n.md", "one"), ("m.md", "two")]);
        let before = vault.indexed().await;
        fs::remove_dir_all(vault.root.join("a")).unwrap();
        fs::remove_file(vault.root.join("m.md")).unwrap();
        fs::write(vault.root.join(".DS_Store"), "").unwrap();
        let follower = Follower::new(&vault.state, "v").await.unwrap();
        assert!(follower.missed().is_err());
        let set = |paths: &[&str]| paths.iter().map(|path| path.to_string()).collect();
        for (folders, notes) in [
            (set(&[""]), set(&[])),
            (set(&["a"]), set(&[])),
            (set(&[]), set(&["a/n.md", "m.md"])),
        ] {
            let changed = Changed {
                folders,
                notes,
                ..Changed::default()
            };
            assert!(follower.follow(&changed).is_err(), "{changed:?}");
        }
        assert_eq!(vault.indexed().await, before);
        // The user can empty the vault after all.
        fs::create_dir(vault.root.join(".notesmith")).unwrap();
        let folders = set(&[""]);
        let changed = Changed {
            folders,
            ..Changed::default()
        };
        follower.follow(&changed).unwrap();
        assert_eq!(vault.count("").await, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_last_note_can_be_deleted() {
        let vault = Vault::watched(&[("n.md", "word")]).await;
        // Until the first comparison is over.
        tokio::time::sleep(Duration::from_millis(600)).await;
        fs::remove_file(vault.root.join("n.md")).unwrap();
        vault.wait_until_indexed("deleted").await;
        assert_eq!(vault.count("").await, 0);
    }

    #[tokio::test]
    async fn who_waited_for_a_vault_that_was_loaded_anew_waits_for_the_new_one() {
        let vault = Vault::read(&[("n.md", "word")]);
        let turn = Follower::new(&vault.state, "v").await.unwrap();
        let state = vault.state.clone();
        let mut next = tokio::spawn(async move { Follower::new(&state, "v").await.is_some() });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let anew = WatcherState::new();
        let new_turn = anew.turn().await;
        let mut state = vault.state.write().await;
        state.vaults.get_mut("v").unwrap().watcher_state = anew;
        drop(state);
        drop(turn);
        let waited = tokio::time::timeout(Duration::from_millis(200), &mut next).await;
        assert!(waited.is_err());
        drop(new_turn);
        assert!(next.await.unwrap());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_rebuild_keeps_the_notes_that_cannot_be_read_now() {
        use std::os::unix::fs::PermissionsExt;

        let files = [
            ("a/n.md", "word one"),
            ("b.md", "word two"),
            ("c.md", "word three"),
        ];
        let vault = Vault::read(&files);
        let closed = vault.root.join("a");
        let allow = |mode| fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();
        fs::remove_file(vault.root.join("b.md")).unwrap();
        // Not UTF-8, so this one cannot be read by root either.
        fs::write(vault.root.join("c.md"), [0xff]).unwrap();
        write(&vault.root, "d.md", "word four");
        let expected = Vault::read(&[files[0], files[2], ("d.md", "word four")]);
        allow(0);
        let rebuilt = crate::routes::vaults::reindex_vault(
            State(vault.state.clone()),
            UrlPath("v".to_string()),
            axum::extract::Query(serde_json::from_str("{}").unwrap()),
        )
        .await;
        allow(0o755);
        drop(rebuilt.unwrap());
        assert_eq!(vault.indexed().await, expected.indexed().await);
    }

    #[tokio::test]
    async fn nothing_is_written_for_a_vault_that_was_replaced() {
        let vault = Vault::read(&[("n.md", "word")]);
        let before = vault.indexed().await;
        write(&vault.root, "new.md", "word");
        let mut follower = Follower::new(&vault.state, "v").await.unwrap();
        let changed = Changed {
            folders: ["".to_string()].into(),
            ..Changed::default()
        };
        follower.watcher_state.set_replaced(true).await;
        follower.follow(&changed).unwrap_err();
        assert_eq!(vault.indexed().await, before);
        follower.watcher_state.set_replaced(false).await;

        // It is replaced just after its indexes have the note, and nobody hears of that.
        let mut events = follower.event_tx.subscribe();
        let watcher_state = follower.watcher_state.clone();
        follower.meanwhile = Box::new(move |step| {
            if step == Step::Applied {
                let watcher_state = watcher_state.clone();
                let replace = move || {
                    let runtime = tokio::runtime::Runtime::new().unwrap();
                    runtime.block_on(watcher_state.set_replaced(true));
                };
                std::thread::spawn(replace).join().unwrap();
            }
        });
        follower.follow(&changed).unwrap_err();
        assert!(events.try_recv().is_err());
        follower.watcher_state.set_replaced(false).await;

        // What is written already is waited for.
        let writing = follower.writing().unwrap();
        let mut replaced = std::pin::pin!(follower.watcher_state.set_replaced(true));
        let waited = tokio::time::timeout(Duration::from_millis(100), &mut replaced).await;
        assert!(waited.is_err());
        drop(writing);
        replaced.await;
        assert!(follower.writing().is_err());
    }
}
