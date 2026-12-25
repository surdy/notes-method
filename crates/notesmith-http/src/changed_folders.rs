//! Brings the cache, the full-text index and the parse warnings in line with the disk below
//! folders that were renamed, moved, deleted or that appeared.
//!
//! The system tells the watcher only about the folder, not about the notes in it, and the two
//! halves of a rename can come apart. So nothing here depends on what kind of change it was:
//! the notes on the disk are compared with those in the cache, and only what differs is
//! changed and announced. To do the same again changes nothing.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use notesmith_config::VaultConfig;
use notesmith_core::{Note, VaultEngine, VaultName, VaultPath};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::{NativeVaultEngine, notes_in_folder, parse_note, real_folder};
use tokio::sync::OwnedMutexGuard;

use crate::events::{self, EVENT_BUFFER_CAPACITY, EventBuffer, EventSender, EventType, VaultEvent};
use crate::parse_warnings::ParseWarnings;
use crate::server::SharedAppState;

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
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.notes.is_empty()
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
    event_tx: EventSender,
    event_buffer: Arc<EventBuffer>,
    _turn: OwnedMutexGuard<()>,
}

impl Follower {
    /// Waits for its turn. Whoever calls this must not hold the lock of the state.
    pub async fn new(state: &SharedAppState, vault_name: &str) -> Option<Self> {
        let watcher_state = {
            let state = state.read().await;
            state.vaults.get(vault_name)?.watcher_state.clone()
        };
        let turn = watcher_state.turn().await;
        let state = state.read().await;
        let vault = state.vaults.get(vault_name)?;
        Some(Self {
            vault_name: vault_name.to_string(),
            root: std::fs::canonicalize(&vault.root).unwrap_or_else(|_| vault.root.clone()),
            cache: vault.cache.clone(),
            search_index: vault.search_index.clone(),
            config: vault.vault_config.load_full(),
            parse_warnings: vault.parse_warnings.clone(),
            event_tx: state.event_tx.clone(),
            event_buffer: state.event_buffer.clone(),
            _turn: turn,
        })
    }

    /// Whether there is a folder at `path`, or the cache has notes from one.
    pub fn is_folder(&self, path: &str) -> anyhow::Result<bool> {
        Ok(real_folder(&self.root, path).is_some()
            || !self
                .cache
                .hashes_in_folder(&self.vault_name, path)?
                .is_empty())
    }

    /// The notes that are only on the disk or only in the cache.
    pub fn missed(&self) -> anyhow::Result<BTreeSet<String>> {
        anyhow::ensure!(self.root.is_dir(), "the folder of the vault is not there");
        let mut missed: BTreeSet<_> = notesmith_vault::note_paths(&self.root)
            .into_iter()
            .collect();
        for path in self
            .cache
            .hashes_in_folder(&self.vault_name, "")?
            .into_keys()
        {
            if !missed.remove(&path) {
                missed.insert(path);
            }
        }
        Ok(missed)
    }

    pub fn follow(&self, changed: &Changed) -> anyhow::Result<()> {
        let runtime = tokio::runtime::Handle::try_current().map(|handle| handle.runtime_flavor());
        match runtime {
            // With many notes this takes seconds, in which others use this thread's place.
            Ok(tokio::runtime::RuntimeFlavor::MultiThread) => {
                tokio::task::block_in_place(|| self.follow_now(changed))
            }
            _ => self.follow_now(changed),
        }
    }

    fn follow_now(&self, changed: &Changed) -> anyhow::Result<()> {
        // If the disk of the vault is gone for a moment, its notes are not deleted.
        anyhow::ensure!(self.root.is_dir(), "the folder of the vault is not there");
        let mut before = HashMap::new();
        let mut now = Vec::new();
        for folder in &changed.folders {
            if !folder.is_empty() && changed.has_folder_of(folder) {
                continue;
            }
            before.extend(self.cache.hashes_in_folder(&self.vault_name, folder)?);
            now.extend(notes_in_folder(&self.root, folder));
        }
        for path in &changed.notes {
            if changed.has_folder_of(path) {
                continue;
            }
            if let Some(hash) = self.cache.hash_of_note(&self.vault_name, path)? {
                before.insert(path.clone(), hash);
            }
            now.extend(self.read(path));
        }

        let there: HashSet<_> = now.iter().map(|note| note.path.to_string()).collect();
        now.retain(|note| before.get(note.path.as_str()) != Some(&note.hash));
        let mut removed: Vec<_> = before
            .iter()
            .filter(|(path, _)| !there.contains(*path))
            .map(|(path, hash)| (path.clone(), hash.clone()))
            .collect();
        if removed.is_empty() && now.is_empty() {
            return Ok(());
        }
        removed.sort();
        now.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));

        // The cache comes last: if one of them fails, the next comparison tries again.
        let paths: Vec<_> = removed.iter().map(|(path, _)| path.clone()).collect();
        self.search_index.apply(&self.vault_name, &paths, &now)?;
        self.cache
            .apply(&self.vault_name, &paths, &now, &self.config.periodic)?;
        for path in &paths {
            self.parse_warnings.clear_path(path);
        }
        let time = chrono::Utc::now();
        for note in &now {
            self.parse_warnings.update_for_note(note, time);
        }

        self.announce(&removed, &now, &before);
        Ok(())
    }

    fn read(&self, path: &str) -> Option<Note> {
        let path = VaultPath::new(path);
        if !self.root.join(path.as_str()).is_file() {
            return None;
        }
        match NativeVaultEngine.read(&self.root, &path) {
            Ok(content) => Some(parse_note(
                &VaultName::new(self.vault_name.clone()),
                &path,
                &content,
            )),
            Err(error) => {
                tracing::warn!(note = %path, reason = %error, "skipping note that failed to load");
                None
            }
        }
    }

    fn announce(
        &self,
        removed: &[(String, String)],
        now: &[Note],
        before: &HashMap<String, String>,
    ) {
        let emit = |event| events::emit(&self.event_tx, &self.event_buffer, event);
        let event = |event_type, path: &str| VaultEvent::new(&self.vault_name, event_type, path);
        if removed.len().max(now.len()) > MAX_EVENTS {
            emit(event(EventType::CacheRebuilt, ""));
            return;
        }

        let appeared = now
            .iter()
            .filter(|note| !before.contains_key(note.path.as_str()));
        let moved = moves(removed, appeared);
        let left: HashSet<_> = moved.values().copied().collect();
        for (path, _) in removed
            .iter()
            .filter(|(path, _)| !left.contains(path.as_str()))
        {
            emit(event(EventType::NoteDeleted, path));
        }
        for note in now {
            let path = note.path.as_str();
            emit(match moved.get(path) {
                Some(from) => event(EventType::NoteMoved, path).with_from(*from),
                None => event(EventType::NoteUpdated, path).with_hash(note.hash.clone()),
            });
        }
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
    use crate::watcher::{VaultWatcher, WatcherState, watch_vault};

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
        let mut vault = Vault::watched(&[("old/old.md", "word"), ("old/a.md", "word a")]).await;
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
            ]
        );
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
}
