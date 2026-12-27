//! Brings the cache, the full-text index and the parse warnings in line with the disk below
//! folders that were renamed, moved, deleted or that appeared, and of single notes.
//!
//! The system tells the watcher only about the folder, not about the notes in it, and the two
//! halves of a rename can come apart. So nothing here depends on what kind of change it was:
//! the notes on the disk are compared with those in the cache, and only what differs is
//! changed and announced. To do the same again changes nothing.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, MutexGuard};

use anyhow::Context;
use notesmith_config::VaultConfig;
use notesmith_core::{Note, NotesmithError, VaultEngine, VaultName, VaultPath};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::{
    InFolder, NativeVaultEngine, is_gone, note_paths, notes_in_folder, parse_note, real_folder,
};
use tokio::sync::OwnedMutexGuard;

use crate::events::{self, EVENT_BUFFER_CAPACITY, EventBuffer, EventSender, EventType, VaultEvent};
use crate::parse_warnings::ParseWarnings;
use crate::server::SharedAppState;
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
}

impl Changed {
    /// Notes and folders at `paths`, with all that is in them.
    fn everything_at(paths: Vec<String>) -> Self {
        Self {
            folders: paths.iter().cloned().collect(),
            notes: paths.into_iter().collect(),
        }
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
    config: Arc<VaultConfig>,
    parse_warnings: Arc<ParseWarnings>,
    watcher_state: WatcherState,
    event_tx: EventSender,
    event_buffer: Arc<EventBuffer>,
    _turn: OwnedMutexGuard<()>,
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
        Some(Self {
            vault_name: vault_name.to_string(),
            root: std::fs::canonicalize(&vault.root).unwrap_or_else(|_| vault.root.clone()),
            cache: vault.cache.clone(),
            search_index: vault.search_index.clone(),
            config: vault.vault_config.load_full(),
            parse_warnings: vault.parse_warnings.clone(),
            watcher_state: vault.watcher_state.clone(),
            event_tx: state.event_tx.clone(),
            event_buffer: state.event_buffer.clone(),
            _turn: turn,
        })
    }

    /// Whether there is a folder at `path`, or the cache has notes from one.
    pub fn is_folder(&self, path: &str) -> anyhow::Result<bool> {
        Ok(real_folder(&self.root, path)?.is_some()
            || !self
                .cache
                .hashes_in_folder(&self.vault_name, path)?
                .is_empty())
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

    /// The notes that are only on the disk or only in the cache.
    pub fn missed(&self) -> anyhow::Result<BTreeSet<String>> {
        let InFolder { found, unreadable } = note_paths(&self.root);
        self.check_there()?;
        let unreadable = Changed::everything_at(unreadable);
        let mut missed: BTreeSet<_> = found.into_iter().collect();
        let cached = self.cache.hashes_in_folder(&self.vault_name, "")?;
        for path in cached.into_keys() {
            if !missed.remove(&path) && !unreadable.contains(&path) {
                missed.insert(path);
            }
        }
        Ok(missed)
    }

    pub fn follow(&self, changed: &Changed) -> anyhow::Result<()> {
        in_place(|| self.follow_now(changed))
    }

    fn follow_now(&self, changed: &Changed) -> anyhow::Result<()> {
        let mut before = HashMap::new();
        let mut now = Vec::new();
        let mut unreadable = Vec::new();
        for folder in &changed.folders {
            if !folder.is_empty() && changed.has_folder_of(folder) {
                continue;
            }
            before.extend(self.cache.hashes_in_folder(&self.vault_name, folder)?);
            let notes = notes_in_folder(&self.root, folder);
            now.extend(notes.found);
            unreadable.extend(notes.unreadable);
        }
        for path in &changed.notes {
            if changed.has_folder_of(path) {
                continue;
            }
            if let Some(hash) = self.cache.hash_of_note(&self.vault_name, path)? {
                before.insert(path.clone(), hash);
            }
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

        let there: HashSet<_> = now.iter().map(|note| note.path.to_string()).collect();
        now.retain(|note| before.get(note.path.as_str()) != Some(&note.hash));
        let mut removed: Vec<_> = before
            .iter()
            .filter(|(path, _)| !there.contains(*path) && !unreadable.contains(path))
            .map(|(path, hash)| (path.clone(), hash.clone()))
            .collect();
        removed.sort();
        now.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));

        let writing = self.writing()?;
        let paths: Vec<_> = removed.iter().map(|(path, _)| path.clone()).collect();
        if !paths.is_empty() || !now.is_empty() {
            // The cache comes last: if one of them fails, the next comparison tries again.
            self.search_index.apply(&self.vault_name, &paths, &now)?;
            self.cache
                .apply(&self.vault_name, &paths, &now, &self.config.periodic)?;
        }
        drop(writing);
        for path in &paths {
            self.parse_warnings.clear_path(path);
        }
        let time = chrono::Utc::now();
        for note in &now {
            self.parse_warnings.update_for_note(note, time);
        }

        let mut events = self.events(&removed, &now, &before);
        // Agents and jobs of the daemon update the cache on their own, and announce nothing.
        let mut touched = self.cache.take_touched(|path| changed.contains(path));
        touched.sort();
        let gone = removed.iter().map(|(path, _)| (path.as_str(), None));
        let there = now
            .iter()
            .map(|note| (note.path.as_str(), Some(&note.hash)));
        let announced: HashMap<_, _> = gone.chain(there).collect();
        for path in touched {
            // As it is now: they may have written after the disk was read, and the next comparison
            // finds no difference then. What they write from here on is touched again.
            let event = match self.cache.hash_of_note(&self.vault_name, &path) {
                Ok(hash) if announced.get(path.as_str()) == Some(&hash.as_ref()) => continue,
                Ok(Some(hash)) => self.event(EventType::NoteUpdated, &path).with_hash(hash),
                Ok(None) => self.event(EventType::NoteDeleted, &path),
                // Without a hash everybody reads the note again.
                Err(_) => self.event(EventType::NoteUpdated, &path),
            };
            events.push(event);
        }
        if events.len() > MAX_EVENTS {
            events = vec![self.event(EventType::CacheRebuilt, "")];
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
    ) -> Vec<VaultEvent> {
        let appeared = now
            .iter()
            .filter(|note| !before.contains_key(note.path.as_str()));
        let moved = moves(removed, appeared);
        let left: HashSet<_> = moved.values().copied().collect();
        let deleted = removed
            .iter()
            .filter(|(path, _)| !left.contains(path.as_str()))
            .map(|(path, _)| self.event(EventType::NoteDeleted, path));
        let changed = now.iter().map(|note| {
            let path = note.path.as_str();
            match moved.get(path) {
                Some(from) => self.event(EventType::NoteMoved, path).with_from(*from),
                None => self
                    .event(EventType::NoteUpdated, path)
                    .with_hash(note.hash.clone()),
            }
        });
        deleted.chain(changed).collect()
    }
}

/// Runs what takes seconds with many notes. Others use this thread's place meanwhile.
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
    use std::path::Path;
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
            let notes = NativeVaultEngine.scan(&root).unwrap();
            let cache = VaultCache::open_in_memory().unwrap();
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
            let notes = NativeVaultEngine.scan(&self.root).unwrap();
            let cache = VaultCache::open_in_memory().unwrap();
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
                events.push(format!(
                    "{} {from}{}",
                    event.event_type.as_str(),
                    event.path
                ));
            }
            events.sort();
            events
        }

        /// The same, but waits for so many of them first, as a busy computer takes its time.
        async fn events_after(&mut self, count: usize) -> Vec<String> {
            let started = Instant::now();
            while self.events.len() < count && started.elapsed() < Duration::from_secs(30) {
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
            "SELECT source_path || '|' || raw_target FROM links",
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
            ("in/old/deep/er/b.md", "word"),
            ("in/older/c.md", "word [[a]] [[in/old/a]]"),
        ])
        .await;

        assert!(vault.rename_by_request("in/old", "new").await);
        vault.assert_indexed("at once").await;
        let moved = [
            "note.moved in/old/a.md -> in/new/a.md",
            "note.moved in/old/deep/er/b.md -> in/new/deep/er/b.md",
            "note.moved in/old/old.md -> in/new/new.md",
        ];
        assert_eq!(vault.events().await, moved, "and none from the watcher");
        vault.assert_indexed("after the watcher").await;

        assert!(vault.rename_by_request("in/new", "third").await);
        assert!(vault.rename_by_request("in/third", "old").await);
        vault.assert_indexed("two in a row").await;
        assert_eq!(vault.events().await.len(), 6);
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

    /// The next comparison finds nothing then, so nobody would hear of it.
    #[tokio::test(flavor = "multi_thread")]
    async fn what_an_agent_does_during_a_comparison_is_announced_as_it_is() {
        for (path, text) in [
            ("a/n.md", Some("word two")),
            ("a/new.md", Some("word")),
            ("a/n.md", None),
        ] {
            let mut vault = Vault::read(&[("a/n.md", "word"), ("a/other.md", "word")]);
            let follower = Follower::new(&vault.state, "v").await.unwrap();
            let (cache, watcher_state) = {
                let vault = &vault.state.read().await.vaults["v"];
                (vault.cache.clone(), vault.watcher_state.clone())
            };
            let changed = Changed::everything_at(vec!["a".to_string()]);
            std::thread::scope(|threads| {
                // It has read the disk when it waits for this.
                let writing = watcher_state.writing().unwrap();
                let comparison = threads.spawn(|| follower.follow(&changed).unwrap());
                std::thread::sleep(Duration::from_millis(300));
                if let Some(text) = text {
                    write(&vault.root, path, text);
                    let note = NativeVaultEngine.read(&vault.root, &VaultPath::new(path));
                    let name = VaultName::new("v".to_string());
                    let note = parse_note(&name, &VaultPath::new(path), &note.unwrap());
                    cache.update_note("v", &note).unwrap();
                } else {
                    fs::remove_file(vault.root.join(path)).unwrap();
                    cache.remove_note("v", path).unwrap();
                }
                drop(writing);
                comparison.join().unwrap();
            });
            follower.follow(&changed).unwrap();

            let event = vault.events.try_recv().unwrap();
            let expected = match text {
                Some(_) => EventType::NoteUpdated,
                None => EventType::NoteDeleted,
            };
            assert_eq!((event.path.as_str(), event.event_type), (path, expected));
            assert_eq!(event.hash, cache.hash_of_note("v", path).unwrap());
            assert_eq!(event.hash.is_some(), text.is_some());
            assert!(vault.events.try_recv().is_err(), "{path} {text:?}");
        }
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
        let mut number = 0;
        while vault.count("b").await == 0 {
            assert!(started.elapsed() < Duration::from_secs(8));
            number += 1;
            write(&vault.root, "c.md", &format!("word {number}"));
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
            };
            let follower = Follower::new(&vault.state, "v").await.unwrap();
            (
                follower.missed().map(|missed| missed.len()),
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
        assert_eq!(missed, ["stays.md".to_string()].into());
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
    async fn links_to_notes_in_a_renamed_folder_resolve_by_name_and_not_by_the_old_path() {
        let vault = Vault::read(&[("old/b.md", "x"), ("a.md", "[[b]] [[old/b]] [[new/b]]")]);
        let dangling = async || -> String {
            let state = vault.state.read().await;
            let conn = state.vaults["v"].cache.connection();
            conn.query_row(
                "SELECT group_concat(raw_target) FROM v_dangling_links",
                [],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(dangling().await, "new/b");
        assert!(vault.rename_by_request("old", "new").await);
        assert_eq!(dangling().await, "old/b");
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
    async fn ten_thousand_notes_are_announced_as_one_change() {
        let vault = Vault::read(&[("c.md", "word")]);
        for number in 0..10_000 {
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
        let started = Instant::now();
        while vault.count("a").await < 10_000 {
            assert!(started.elapsed() < Duration::from_secs(120));
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        vault.events().await;

        let started = Instant::now();
        assert!(vault.rename_by_request("a", "b").await);
        println!("renamed 10,000 notes in {:?}", started.elapsed());
        assert!(started.elapsed() < Duration::from_secs(60));
        assert_eq!(vault.events().await, ["cache.rebuilt "]);
        assert_eq!(
            (vault.count("a").await, vault.count("b").await),
            (0, 10_000)
        );
        let state = vault.state.read().await;
        let found = state.vaults["v"]
            .search_index
            .search("word", 20_000)
            .unwrap();
        let moved = found.iter().filter(|found| found.path.starts_with("b/"));
        assert_eq!((moved.count(), found.len()), (10_000, 10_001));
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
            let changed = Changed { folders, notes };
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
        let follower = Follower::new(&vault.state, "v").await.unwrap();
        let changed = Changed {
            folders: ["".to_string()].into(),
            ..Changed::default()
        };
        follower.watcher_state.set_replaced(true).await;
        follower.follow(&changed).unwrap_err();
        assert_eq!(vault.indexed().await, before);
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
