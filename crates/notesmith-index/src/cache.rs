use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use notesmith_config::PeriodicConfig;
use notesmith_core::{Note, TaskStatusMap};
use rusqlite::{Connection, ErrorCode, OpenFlags};

use crate::indexer::CacheIndexer;
use crate::memory::prepare_sqlite;
use crate::open_lock::OpenLock;
use crate::resolve::files_like_notes;
use crate::schema::create_schema;
use crate::stop::IsWanted;
use crate::user_views::load_user_views;
use crate::wait::{InUse, MIN_WAIT, WaitBudget, with_advice};

/// How much memory SQLite uses for the pages of the cache, in KiB, which it wants as a negative
/// number: while a vault is loaded, and otherwise.
const INDEXING_CACHE_SIZE: i32 = -128 * 1024;
const DEFAULT_CACHE_SIZE: i32 = -2000;

/// How long an open cache waits: what rusqlite sets on every connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub struct VaultCache {
    conn: Mutex<Connection>,
    /// Whoever has both locks took `conn` first.
    touched: Mutex<Touched>,
    /// Changes only while `conn` is held, so whoever writes tasks has those of the rows.
    statuses: Mutex<Arc<TaskStatusMap>>,
    cache_path: PathBuf,
    address: PathBuf,
}

type Tell = Box<dyn Fn(&str) + Send>;

/// The notes that were updated or removed one by one, and who wants to know.
#[derive(Default)]
struct Touched {
    /// With `true` if nobody has to hear of it: the update changed nothing in the cache, or the
    /// watcher has announced meanwhile what the cache has of the note.
    paths: HashMap<String, bool>,
    tell: Option<Tell>,
}

impl VaultCache {
    pub fn open(cache_path: &Path) -> anyhow::Result<Self> {
        Self::open_shared(cache_path, None)
    }

    pub fn open_for_vault(cache_path: &Path, vault_root: &Path) -> anyhow::Result<Self> {
        Self::open_shared(cache_path, Some(vault_root))
    }

    /// Like [`Self::open_for_vault`], but a corrupt cache is moved aside, to
    /// `<file>.corrupt.<time>`, and replaced by an empty one.
    ///
    /// Every other failure is an error and leaves the files alone. Another process may
    /// be using them, and may be doing the same thing at the same time.
    pub fn open_or_repair(
        cache_path: &Path,
        vault_root: &Path,
        budget: &mut WaitBudget,
    ) -> anyhow::Result<Self> {
        Self::try_open_or_repair(cache_path, vault_root, budget)
            .map_err(|error| with_advice(error, cache_path))
    }

    fn try_open_or_repair(
        cache_path: &Path,
        vault_root: &Path,
        budget: &mut WaitBudget,
    ) -> anyhow::Result<Self> {
        create_parent(cache_path)?;
        {
            let _lock = budget.spend(|timeout| OpenLock::shared(cache_path, timeout))?;
            if let Some(cache) = Self::open_unless_corrupt(cache_path, vault_root, budget)? {
                return Ok(cache);
            }
        }

        let _lock = budget.spend(|timeout| OpenLock::exclusive(cache_path, timeout))?;
        // Another process may have replaced the cache before this one got the lock.
        if let Some(cache) = Self::open_unless_corrupt(cache_path, vault_root, budget)? {
            return Ok(cache);
        }
        ensure_readable(cache_path)?;
        move_aside(cache_path).context("failed to move the corrupt cache aside")?;
        budget
            .spend(|timeout| Self::open_locked(cache_path, Some(vault_root), timeout))
            .map_err(|error| describe(error, cache_path))
    }

    /// Opens the cache of another version as it is, without its schema or views being touched. Only for what all versions have:
    /// the paths and hashes of the notes. With a link anywhere in the path it is not opened.
    pub(crate) fn open_other(cache_path: &Path, budget: &mut WaitBudget) -> anyhow::Result<Self> {
        prepare_sqlite();
        let _lock = budget.spend(|timeout| OpenLock::shared(cache_path, timeout))?;
        // Not only for reading: a log that a crash left has to be read in. But no file is made.
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let conn = Connection::open_with_flags(cache_path, flags)?;
        budget
            .spend(|timeout| {
                conn.busy_timeout(timeout)?;
                conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))
            })
            .map_err(|error| describe(error, cache_path))?;
        Ok(Self {
            touched: Mutex::default(),
            statuses: Mutex::default(),
            conn: Mutex::new(conn),
            cache_path: cache_path.to_path_buf(),
            address: cache_path.to_path_buf(),
        })
    }

    /// Whether all notes of the vault were indexed here once. Before that, the cache of another version can know more.
    pub fn is_filled(&self, vault_name: &str) -> anyhow::Result<bool> {
        let select = "SELECT EXISTS (SELECT 1 FROM _meta WHERE key = 'filled ' || ?1)";
        let conn = self.connection();
        Ok(conn.query_row(select, [vault_name], |row| row.get(0))?)
    }

    pub(crate) fn has_notes(&self, vault_name: &str) -> anyhow::Result<bool> {
        let select = "SELECT EXISTS (SELECT 1 FROM notes WHERE vault_name = ?1)";
        let conn = self.connection();
        Ok(conn.query_row(select, [vault_name], |row| row.get(0))?)
    }

    /// `None` when SQLite says that the cache is corrupt.
    fn open_unless_corrupt(
        cache_path: &Path,
        vault_root: &Path,
        budget: &mut WaitBudget,
    ) -> anyhow::Result<Option<Self>> {
        let checked = budget
            .spend(|timeout| Self::open_locked(cache_path, Some(vault_root), timeout))
            .and_then(|cache| {
                let healthy = integrity_check(&cache.connection())?;
                Ok(healthy.then_some(cache))
            });
        match checked {
            Ok(Some(cache)) => Ok(Some(cache)),
            Ok(None) => {
                tracing::warn!(cache = %cache_path.display(), "the cache failed its integrity check");
                Ok(None)
            }
            Err(error) if is_corruption(&error) => {
                tracing::warn!(cache = %cache_path.display(), reason = %error, "the cache is corrupt");
                Ok(None)
            }
            Err(error) => Err(describe(error, cache_path)),
        }
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);

        prepare_sqlite();
        // With a name, so that queries can open it, too. It is gone with its last connection.
        let name = format!(
            "file:/notesmith-cache-{}?vfs=memdb",
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let conn = Connection::open(&name)?;
        create_schema(&conn)?;

        Ok(Self {
            touched: Mutex::default(),
            statuses: Mutex::default(),
            conn: Mutex::new(conn),
            cache_path: PathBuf::from(":memory:"),
            address: PathBuf::from(name),
        })
    }

    fn open_shared(cache_path: &Path, vault_root: Option<&Path>) -> anyhow::Result<Self> {
        let mut budget = WaitBudget::default();
        create_parent(cache_path)?;
        let _lock = budget.spend(|timeout| OpenLock::shared(cache_path, timeout))?;
        budget
            .spend(|timeout| Self::open_locked(cache_path, vault_root, timeout))
            .map_err(|error| with_advice(describe(error, cache_path), cache_path))
    }

    /// Open the cache. The caller holds the [`OpenLock`].
    fn open_locked(
        cache_path: &Path,
        vault_root: Option<&Path>,
        timeout: Duration,
    ) -> rusqlite::Result<Self> {
        prepare_sqlite();
        let deadline = Instant::now() + timeout;
        let conn = Connection::open(cache_path)?;
        enable_wal(&conn, deadline)?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")?;
        wait_until(&conn, deadline)?;
        create_schema(&conn)?;
        if let Some(vault_root) = vault_root {
            wait_until(&conn, deadline)?;
            load_user_views(&conn, vault_root);
        }
        conn.busy_timeout(BUSY_TIMEOUT)?;

        Ok(Self {
            touched: Mutex::default(),
            statuses: Mutex::default(),
            conn: Mutex::new(conn),
            cache_path: cache_path.to_path_buf(),
            address: cache_path.to_path_buf(),
        })
    }

    /// The cache with the task statuses of the vault. It has to be filled anew after that.
    pub fn with_statuses(self, statuses: TaskStatusMap) -> Self {
        Self {
            statuses: Mutex::new(Arc::new(statuses)),
            ..self
        }
    }

    /// What the characters in the boxes of tasks mean in this vault. All that asks for it asks
    /// here, so it is always what the rows of the tasks say.
    pub fn statuses(&self) -> Arc<TaskStatusMap> {
        let statuses = self.statuses.lock();
        statuses.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Takes over other statuses, for all that is written and asked for from now on, and then
    /// [`Self::fit_groups`]. If that fails, only the tasks that are there have to be done again.
    pub fn set_statuses(&self, vault_name: &str, statuses: &TaskStatusMap) -> anyhow::Result<()> {
        {
            let _conn = self.connection();
            let mut current = self.statuses.lock().unwrap_or_else(PoisonError::into_inner);
            *current = Arc::new(statuses.clone());
        }
        self.fit_groups(vault_name)?;
        Ok(())
    }

    /// Gives each task of the vault the group that its character has here, and says how many had another.
    ///
    /// The group follows from the character, so what is stored can be old: other processes write with the
    /// statuses that they read. No note has to be read for this, and [`Self::apply`] and a full index do it anyway.
    pub fn fit_groups(&self, vault_name: &str) -> anyhow::Result<usize> {
        let conn = self.connection();
        let statuses = self.statuses();
        CacheIndexer::new(&conn)
            .with_statuses(&statuses)
            .fit_groups(vault_name)
    }

    pub fn reindex(&self, vault_name: &str, notes: &[Note]) -> anyhow::Result<()> {
        let conn = self.connection();
        let statuses = self.statuses();
        let indexer = CacheIndexer::new(&conn).with_statuses(&statuses);
        indexer.index_all(vault_name, notes)
    }

    /// The notes at `unreadable` or below that are not among `notes`. They can still be there.
    pub fn unread(
        &self,
        vault_name: &str,
        unreadable: &[String],
        notes: &[Note],
    ) -> anyhow::Result<Vec<String>> {
        let mut unread = BTreeSet::new();
        for path in unreadable {
            unread.extend(self.hashes_in_folder(vault_name, path)?.into_keys());
            if self.hash_of_note(vault_name, path)?.is_some() {
                unread.insert(path.clone());
            }
        }
        for note in notes {
            unread.remove(note.path.as_str());
        }
        Ok(unread.into_iter().collect())
    }

    /// Replaces all notes, except for those at `kept`, by `notes`.
    pub fn reindex_except(
        &self,
        vault_name: &str,
        kept: &[String],
        notes: &[Note],
        periodic: &PeriodicConfig,
    ) -> anyhow::Result<()> {
        if kept.is_empty() {
            return self.reindex_with_periodic(vault_name, notes, periodic);
        }
        let mut removed = self.hashes_in_folder(vault_name, "")?;
        for path in kept {
            removed.remove(path);
        }
        let removed: Vec<_> = removed.into_keys().collect();
        self.apply(vault_name, &removed, notes, periodic)
    }

    pub fn reindex_with_periodic(
        &self,
        vault_name: &str,
        notes: &[Note],
        periodic: &PeriodicConfig,
    ) -> anyhow::Result<()> {
        let conn = self.connection();
        let statuses = self.statuses();
        let indexer = CacheIndexer::with_periodic_config(&conn, periodic).with_statuses(&statuses);
        indexer.index_all(vault_name, notes)
    }

    /// [`Self::reindex_with_periodic`] for a cache that was just opened. Another process may
    /// be indexing the same vault, and waiting for it is part of the start.
    pub fn first_reindex(
        &self,
        vault_name: &str,
        notes: &[Note],
        periodic: &PeriodicConfig,
        budget: &mut WaitBudget,
        is_wanted: IsWanted,
    ) -> anyhow::Result<()> {
        let conn = self.connection();
        let statuses = self.statuses();
        // The ids of tasks are in no order, so with little memory SQLite writes the same pages of
        // a large vault to the disk again and again.
        conn.pragma_update(None, "cache_size", INDEXING_CACHE_SIZE)?;
        let indexed = budget
            .spend(|timeout| {
                conn.busy_timeout(timeout)?;
                let begun = conn.execute_batch("BEGIN IMMEDIATE;");
                conn.busy_timeout(BUSY_TIMEOUT)?;
                begun
            })
            .map_err(|error| describe(error, &self.cache_path))
            .and_then(|()| {
                CacheIndexer::with_periodic_config(&conn, periodic)
                    .with_statuses(&statuses)
                    .while_wanted(is_wanted)
                    .index_all_and_commit(vault_name, notes)
            })
            .map_err(|error| with_advice(error, &self.cache_path));
        // Also gives back the memory.
        conn.pragma_update(None, "cache_size", DEFAULT_CACHE_SIZE)?;
        indexed
    }

    /// Whether SQLite finds the database intact. An error means that it could not tell.
    pub fn check_integrity(&self) -> anyhow::Result<bool> {
        match integrity_check(&self.connection()) {
            Err(error) if is_corruption(&error) => Ok(false),
            result => Ok(result?),
        }
    }

    pub fn update_note(&self, vault_name: &str, note: &Note) -> anyhow::Result<()> {
        let conn = self.connection();
        let statuses = self.statuses();
        let indexer = CacheIndexer::new(&conn).with_statuses(&statuses);
        self.index_note(&conn, &indexer, vault_name, note)
    }

    pub fn update_note_with_periodic(
        &self,
        vault_name: &str,
        note: &Note,
        periodic: &PeriodicConfig,
    ) -> anyhow::Result<()> {
        let conn = self.connection();
        let statuses = self.statuses();
        let indexer = CacheIndexer::with_periodic_config(&conn, periodic).with_statuses(&statuses);
        self.index_note(&conn, &indexer, vault_name, note)
    }

    fn index_note(
        &self,
        conn: &Connection,
        indexer: &CacheIndexer,
        vault_name: &str,
        note: &Note,
    ) -> anyhow::Result<()> {
        let path = note.path.as_str();
        // With the same text there is nothing to announce, or the watcher was first.
        let is_known = hash_of_note(conn, vault_name, path)
            .is_ok_and(|hash| hash.as_ref() == Some(&note.hash));
        let indexed = indexer.index_note(vault_name, note);
        self.touch(path, is_known || indexed.is_err());
        indexed
    }

    /// Also for an update that changed nothing here, and for one that failed: whoever sends it has
    /// written to the full-text index before, and what is there can be older than the disk.
    fn touch(&self, path: &str, is_announced: bool) {
        let mut touched = self.touched();
        let touch = touched.paths.entry(path.to_string());
        *touch.or_insert(true) &= is_announced;
        if let Some(tell) = &touched.tell {
            tell(path);
        }
    }

    fn touched(&self) -> MutexGuard<'_, Touched> {
        self.touched.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `tell` gets the path of each note that is touched, at once, so it must not use the cache.
    /// It takes the place of an earlier one.
    pub fn on_touch(&self, tell: impl Fn(&str) + Send + 'static) {
        let mut touched = self.touched();
        touched.paths.keys().for_each(|path| tell(path));
        touched.tell = Some(Box::new(tell));
    }

    /// The notes that were updated or removed one by one since the last call, among those that
    /// `is_asked` is true for, and whether [`Self::announced`] was told of them. The cache has them
    /// already, so a comparison with the disk may not find them.
    pub fn take_touched(&self, is_asked: impl Fn(&str) -> bool) -> HashMap<String, bool> {
        let mut touched = self.touched();
        let (asked, others) = touched.paths.drain().partition(|(path, _)| is_asked(path));
        touched.paths = others;
        asked
    }

    /// Gives back what [`Self::take_touched`] took. Nobody is told again.
    pub fn put_back_touched(&self, paths: HashMap<String, bool>) {
        let mut touched = self.touched();
        for (path, is_announced) in paths {
            // Somebody has to hear of it if that is so for one of the two.
            *touched.paths.entry(path).or_insert(true) &= is_announced;
        }
    }

    /// The hash with which each of these notes was announced, or `None` if as deleted. A note that
    /// was touched meanwhile, and that the cache has just so, need not be announced again.
    pub fn announced(
        &self,
        vault_name: &str,
        hashes: &HashMap<&str, Option<&str>>,
    ) -> anyhow::Result<()> {
        let conn = self.connection();
        for (path, is_announced) in &mut self.touched().paths {
            if let Some(hash) = hashes.get(path.as_str()) {
                *is_announced = hash_of_note(&conn, vault_name, path)?.as_deref() == *hash;
            }
        }
        Ok(())
    }

    /// Takes out the notes at `removed`, and indexes `changed` anew, all at once.
    pub fn apply(
        &self,
        vault_name: &str,
        removed: &[String],
        changed: &[Note],
        periodic: &PeriodicConfig,
    ) -> anyhow::Result<()> {
        let conn = self.connection();
        let statuses = self.statuses();
        CacheIndexer::with_periodic_config(&conn, periodic)
            .with_statuses(&statuses)
            .apply(vault_name, removed, changed)
    }

    /// The path of each note in a folder and the folders in it, with the hash of its content.
    /// No folder is the whole vault.
    pub fn hashes_in_folder(
        &self,
        vault_name: &str,
        folder: &str,
    ) -> anyhow::Result<HashMap<String, String>> {
        let conn = self.connection();
        let mut select = "SELECT path, content_hash FROM notes WHERE vault_name = ?1".to_string();
        let mut values = vec![vault_name.to_string()];
        if !folder.is_empty() {
            // `0` follows `/`. Unlike `LIKE` this has no wildcards, and uses the index.
            select.push_str(" AND path > ?2 AND path < ?3");
            values.extend([format!("{folder}/"), format!("{folder}0")]);
        }
        let mut statement = conn.prepare_cached(&select)?;
        let rows = statement.query_map(rusqlite::params_from_iter(values), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The files in a folder and the folders in it that are no notes. No folder is the whole vault.
    pub fn other_files_in_folder(
        &self,
        vault_name: &str,
        folder: &str,
    ) -> anyhow::Result<BTreeSet<String>> {
        let conn = self.connection();
        // `0` follows `/`, and for SQLite each text comes before `x''`.
        let mut select = conn.prepare_cached(
            "SELECT path FROM other_files WHERE vault_name = ?1
             AND path > iif(?2 = '', '', ?2 || '/') AND path < iif(?2 = '', x'', ?2 || '0')",
        )?;
        let rows = select.query_map([vault_name, folder], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What [`notesmith_vault::update_links`] needs, before a note or folder moves. `links_on_disk` is what
    /// [`notesmith_vault::links_on_disk`] says then.
    pub fn known_before_move(
        &self,
        vault_name: &str,
        links_on_disk: BTreeMap<String, PathBuf>,
    ) -> anyhow::Result<notesmith_vault::Known> {
        let conn = self.connection();
        Ok(crate::resolve::known_before_move(
            &conn,
            vault_name,
            links_on_disk,
        )?)
    }

    pub fn has_other_file(&self, vault_name: &str, path: &str) -> anyhow::Result<bool> {
        let conn = self.connection();
        let mut select = conn.prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM other_files WHERE vault_name = ?1 AND path = ?2)",
        )?;
        Ok(select.query_row([vault_name, path], |row| row.get(0))?)
    }

    /// Files that are no notes have come and gone.
    pub fn change_other_files(
        &self,
        vault_name: &str,
        removed: &[String],
        added: &[String],
    ) -> anyhow::Result<()> {
        if removed.is_empty() && added.is_empty() {
            return Ok(());
        }
        CacheIndexer::new(&self.connection()).change_other_files(vault_name, removed, added)
    }

    /// [`Self::change_other_files`] for what a look at the whole vault found. What is at `unreadable` or below can still be there.
    pub fn set_other_files(
        &self,
        vault_name: &str,
        files: &[String],
        unreadable: &[String],
    ) -> anyhow::Result<()> {
        let is_unread = |path: &str| {
            let is_at = |it: &String| {
                let rest = path.strip_prefix(it.as_str());
                it.is_empty() || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            };
            unreadable.iter().any(is_at)
        };
        let mut before = self.other_files_in_folder(vault_name, "")?;
        let added: Vec<_> = (files.iter())
            .filter(|path| !before.remove(*path))
            .cloned()
            .collect();
        let removed = before.into_iter().filter(|path| !is_unread(path));
        let removed: Vec<_> = removed.collect();
        self.change_other_files(vault_name, &removed, &added)
    }

    /// The other files with the name of a note, without its `.md`, or with its title, by the path of the note. Links lead to them first.
    /// So whoever resolves links by a list of the notes has to know these as well, and no others.
    pub fn files_like_notes(
        &self,
        vault_name: &str,
    ) -> anyhow::Result<HashMap<String, BTreeSet<String>>> {
        Ok(files_like_notes(&self.connection(), vault_name)?)
    }

    pub fn hash_of_note(&self, vault_name: &str, path: &str) -> anyhow::Result<Option<String>> {
        hash_of_note(&self.connection(), vault_name, path)
    }

    pub fn remove_note(&self, vault_name: &str, path: &str) -> anyhow::Result<()> {
        let conn = self.connection();
        let is_gone = hash_of_note(&conn, vault_name, path).is_ok_and(|hash| hash.is_none());
        let removed = CacheIndexer::new(&conn).remove_note(vault_name, path);
        self.touch(path, is_gone || removed.is_err());
        removed
    }

    /// The connection, for one caller at a time.
    ///
    /// A panic of an earlier caller does not close the vault for good: what it had not
    /// committed is taken back.
    pub fn connection(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|poisoned| {
            let conn = poisoned.into_inner();
            tracing::error!("a task panicked while it used the vault's cache");
            if !conn.is_autocommit() {
                if let Err(error) = conn.execute_batch("ROLLBACK;") {
                    tracing::error!("could not take back its unfinished change: {error}");
                }
            }
            self.conn.clear_poison();
            conn
        })
    }

    pub fn cache_path(&self) -> &Path {
        &self.cache_path
    }

    /// What SQLite opens this cache with, also one in memory. A new connection sees all that
    /// was committed before, without waiting for this one: a cache in a file is in WAL mode.
    pub fn address(&self) -> &Path {
        &self.address
    }
}

fn create_parent(cache_path: &Path) -> io::Result<()> {
    match cache_path.parent() {
        Some(parent) => std::fs::create_dir_all(parent),
        None => Ok(()),
    }
}

/// Switch to WAL, waiting for another process that is doing the same.
///
/// The busy timeout does not cover this: two connections that switch a new database at
/// once each hold a lock the other needs, so SQLite fails one of them right away.
fn enable_wal(conn: &Connection, deadline: Instant) -> rusqlite::Result<()> {
    loop {
        wait_until(conn, deadline)?;
        match conn.execute_batch("PRAGMA journal_mode=WAL;") {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return result,
        }
    }
}

/// Have the next statement wait for a lock until `deadline`, and a moment at least.
fn wait_until(conn: &Connection, deadline: Instant) -> rusqlite::Result<()> {
    conn.busy_timeout(
        deadline
            .saturating_duration_since(Instant::now())
            .max(MIN_WAIT),
    )
}

fn integrity_check(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("PRAGMA integrity_check", [], |row| {
        Ok(row.get::<_, String>(0)? == "ok")
    })
}

/// Whether SQLite itself calls the file corrupt. A lock, a full disk, a missing
/// permission or a failed read says nothing about the content.
fn is_corruption(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn describe(error: rusqlite::Error, cache_path: &Path) -> anyhow::Error {
    let in_use = matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    );
    let error = anyhow::Error::new(error);
    if in_use {
        error.context(InUse {
            path: cache_path.to_path_buf(),
        })
    } else {
        error
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut path = path.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

/// Fail when a file of the cache cannot be read.
///
/// The integrity check reports a page it could not read as a damaged one, so its answer
/// alone does not tell a failing disk from a corrupt database.
fn ensure_readable(cache_path: &Path) -> anyhow::Result<()> {
    for suffix in ["", "-wal"] {
        let path = with_suffix(cache_path, suffix);
        let read =
            std::fs::File::open(&path).and_then(|mut file| io::copy(&mut file, &mut io::sink()));
        match read {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error)
                    .with_context(|| format!("failed to read the cache {}", path.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Rename the cache and the files SQLite keeps next to it. The caller holds the
/// [`OpenLock`] exclusively.
fn move_aside(cache_path: &Path) -> io::Result<()> {
    // The database goes last. If this stops halfway, no log is left that a new database
    // could mistake for its own.
    const SUFFIXES: [&str; 3] = ["-wal", "-shm", ""];

    let mut time = chrono::Utc::now();
    let stamp = loop {
        let stamp = format!(".corrupt.{}", time.format("%Y%m%d%H%M%S"));
        let mut taken = false;
        for suffix in SUFFIXES {
            taken |= exists(&with_suffix(cache_path, &format!("{suffix}{stamp}")))?;
        }
        if !taken {
            break stamp;
        }
        // A rename would replace the earlier copy.
        time += chrono::Duration::seconds(1);
    };

    for suffix in SUFFIXES {
        let from = with_suffix(cache_path, suffix);
        let to = with_suffix(cache_path, &format!("{suffix}{stamp}"));
        match std::fs::rename(&from, &to) {
            Ok(()) => {
                tracing::info!(from = %from.display(), to = %to.display(), "moved a corrupt cache file aside");
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn hash_of_note(conn: &Connection, vault_name: &str, path: &str) -> anyhow::Result<Option<String>> {
    let mut statement =
        conn.prepare_cached("SELECT content_hash FROM notes WHERE vault_name = ?1 AND path = ?2")?;
    let mut rows = statement.query([vault_name, path])?;
    Ok(rows.next()?.map(|row| row.get(0)).transpose()?)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use notesmith_config::PeriodicConfig;
    use notesmith_core::{Note, TaskStatusMap};
    use rusqlite::{Connection, ffi};

    use super::{VaultCache, enable_wal, ensure_readable, is_corruption, move_aside};
    use crate::open_lock::OpenLock;
    use crate::wait::{InUse, WaitBudget};

    fn short() -> WaitBudget {
        WaitBudget::new(Duration::from_millis(100))
    }

    #[test]
    fn the_memory_for_loading_a_vault_is_given_back_also_when_that_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        let cache = VaultCache::open(&path).unwrap();
        let other = Connection::open(&path).unwrap();
        let periodic = PeriodicConfig::default();
        for lock in ["BEGIN IMMEDIATE", "ROLLBACK"] {
            other.execute_batch(lock).unwrap();
            let indexed = cache.first_reindex("work", &[], &periodic, &mut short(), &|| Ok(()));
            assert_eq!(indexed.is_err(), lock == "BEGIN IMMEDIATE");
            let conn = cache.connection();
            let size = conn.query_row("PRAGMA cache_size", [], |row| row.get::<_, i32>(0));
            assert_eq!(size.unwrap(), super::DEFAULT_CACHE_SIZE, "{lock}");
        }
    }

    /// The copies of files that were moved aside.
    fn moved_aside(dir: &Path) -> Vec<PathBuf> {
        let mut moved: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().contains(".corrupt."))
            .collect();
        moved.sort();
        moved
    }

    #[test]
    fn only_corruption_counts_as_corruption() {
        for code in [
            ffi::SQLITE_CORRUPT,
            ffi::SQLITE_CORRUPT_INDEX,
            ffi::SQLITE_NOTADB,
        ] {
            let error = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
            assert!(is_corruption(&error), "{error}");
        }
        for code in [
            ffi::SQLITE_ERROR,
            ffi::SQLITE_BUSY,
            ffi::SQLITE_BUSY_RECOVERY,
            ffi::SQLITE_BUSY_SNAPSHOT,
            ffi::SQLITE_LOCKED,
            ffi::SQLITE_SCHEMA,
            ffi::SQLITE_PROTOCOL,
            ffi::SQLITE_FULL,
            ffi::SQLITE_PERM,
            ffi::SQLITE_READONLY,
            ffi::SQLITE_READONLY_DBMOVED,
            ffi::SQLITE_CANTOPEN,
            ffi::SQLITE_NOMEM,
            ffi::SQLITE_IOERR,
            ffi::SQLITE_IOERR_READ,
        ] {
            let error = rusqlite::Error::SqliteFailure(
                ffi::Error::new(code),
                Some("database disk image is malformed".to_string()),
            );
            assert!(!is_corruption(&error), "{error}");
        }
    }

    #[test]
    fn a_locked_cache_is_an_error_and_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        VaultCache::open(&path).unwrap();
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();

        let error = VaultCache::open_or_repair(&path, dir.path(), &mut short())
            .err()
            .expect("the cache is locked");

        assert!(InUse::caused(&error), "{error:#}");
        assert_eq!(moved_aside(dir.path()), Vec::<PathBuf>::new());
        other.execute_batch("ROLLBACK").unwrap();
        VaultCache::open_or_repair(&path, dir.path(), &mut short()).unwrap();
    }

    #[test]
    fn a_cache_that_cannot_be_opened_or_set_up_is_an_error_and_stays() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder.sqlite");
        std::fs::create_dir(&folder).unwrap();
        assert!(VaultCache::open_or_repair(&folder, dir.path(), &mut short()).is_err());

        // "use DROP TABLE to delete table v_notes"
        let odd = dir.path().join("odd.sqlite");
        Connection::open(&odd)
            .unwrap()
            .execute_batch("CREATE TABLE v_notes (a)")
            .unwrap();
        let error = VaultCache::open_or_repair(&odd, dir.path(), &mut short())
            .err()
            .expect("the name of a view is taken");
        let error = format!("{error:#}");
        assert!(
            error.contains("use DROP TABLE to delete table v_notes"),
            "{error}"
        );
        assert!(error.contains("rebuilt from the notes"), "{error}");

        assert_eq!(moved_aside(dir.path()), Vec::<PathBuf>::new());
        assert!(folder.is_dir() && odd.is_file());
    }

    #[test]
    fn a_corrupt_cache_is_moved_aside_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        std::fs::write(&path, "not a sqlite database").unwrap();

        let cache = VaultCache::open_or_repair(&path, dir.path(), &mut short()).unwrap();

        cache
            .reindex("work", &[sample_note("a.md", "text")])
            .unwrap();
        assert!(cache.check_integrity().unwrap());
        let moved = moved_aside(dir.path());
        assert_eq!(moved.len(), 1, "{moved:?}");
        assert_eq!(
            std::fs::read_to_string(&moved[0]).unwrap(),
            "not a sqlite database"
        );
    }

    #[test]
    fn the_files_next_to_the_cache_are_moved_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        for name in ["cache.sqlite", "cache.sqlite-wal", "cache.sqlite-shm"] {
            std::fs::write(dir.path().join(name), name).unwrap();
        }

        move_aside(&path).unwrap();

        let moved = moved_aside(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
        let mut stamps = std::collections::BTreeSet::new();
        for path in &moved {
            let name = path.file_name().unwrap().to_str().unwrap();
            let (original, stamp) = name.split_once(".corrupt.").unwrap();
            assert_eq!(std::fs::read_to_string(path).unwrap(), original);
            assert!(stamp.len() == 14 && stamp.bytes().all(|byte| byte.is_ascii_digit()));
            stamps.insert(stamp);
        }
        assert_eq!((moved.len(), stamps.len()), (3, 1));
    }

    #[test]
    fn a_copy_moved_aside_earlier_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        for content in ["one", "two", "three"] {
            std::fs::write(&path, content).unwrap();
            move_aside(&path).unwrap();
        }
        let mut contents: Vec<_> = moved_aside(dir.path())
            .iter()
            .map(|path| std::fs::read_to_string(path).unwrap())
            .collect();
        contents.sort();
        assert_eq!(contents, ["one", "three", "two"]);
    }

    /// SQLite finds the log by its name, so a process that still has the old cache open
    /// could delete the log of the new one when it stops.
    #[test]
    fn closing_a_cache_that_was_moved_aside_spares_the_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        let old = VaultCache::open(&path).unwrap();
        old.reindex("work", &[sample_note("old.md", "text")])
            .unwrap();
        std::fs::write(&path, "damaged while it is open").unwrap();

        let new = VaultCache::open_or_repair(&path, dir.path(), &mut short()).unwrap();
        new.reindex("work", &[sample_note("new.md", "text")])
            .unwrap();
        drop(old);

        assert!(dir.path().join("cache.sqlite-wal").exists());
        let reader = VaultCache::open(&path).unwrap();
        let note: String = reader
            .connection()
            .query_row("SELECT path FROM notes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(note, "new.md");
        assert!(new.check_integrity().unwrap());
    }

    /// While the cache is being replaced, nobody may open it.
    #[test]
    fn a_cache_is_not_opened_during_a_repair() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        VaultCache::open(&path).unwrap();
        let repair = OpenLock::exclusive(&path, Duration::ZERO).unwrap();

        let error = VaultCache::open_or_repair(&path, dir.path(), &mut short())
            .err()
            .expect("a repair is going on");
        assert!(InUse::caused(&error), "{error:#}");

        std::thread::scope(|scope| {
            let opening = scope.spawn(|| VaultCache::open_for_vault(&path, dir.path()).map(|_| ()));
            std::thread::sleep(Duration::from_millis(200));
            assert!(!opening.is_finished());
            drop(repair);
            opening.join().unwrap().unwrap();
        });
    }

    /// Two processes creating a cache get here by chance: SQLite does not apply the busy
    /// timeout to a connection that is reading while another one is about to write.
    #[test]
    fn switching_to_wal_waits_where_the_busy_timeout_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        let other = Connection::open(&path).unwrap();
        other
            .execute_batch("CREATE TABLE any (a); BEGIN IMMEDIATE;")
            .unwrap();
        let conn = Connection::open(&path).unwrap();

        let started = Instant::now();
        assert!(conn.execute_batch("PRAGMA journal_mode=WAL;").is_err());
        assert!(started.elapsed() < Duration::from_secs(4), "it did wait");

        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                other.execute_batch("ROLLBACK").unwrap();
            });
            enable_wal(&conn, Instant::now() + Duration::from_secs(30)).unwrap();
        });
    }

    /// SQLite ignores a log that it cannot look at, here a link to itself, and finds the
    /// database corrupt. The missing part may be a disk that is failing.
    #[cfg(unix)]
    #[test]
    fn a_corrupt_cache_that_cannot_be_read_in_full_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        std::fs::write(&path, "not a sqlite database").unwrap();
        let log = dir.path().join("cache.sqlite-wal");
        std::os::unix::fs::symlink(&log, &log).unwrap();

        let error = VaultCache::open_or_repair(&path, dir.path(), &mut short())
            .err()
            .expect("the log cannot be read");
        assert!(format!("{error:#}").contains("failed to read"), "{error:#}");
        assert_eq!(moved_aside(dir.path()), Vec::<PathBuf>::new());
    }

    /// A folder stands in for a file that a broken disk cannot read.
    #[test]
    fn a_file_that_cannot_be_read_is_not_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        ensure_readable(&path).unwrap();
        std::fs::write(&path, "anything").unwrap();
        ensure_readable(&path).unwrap();
        std::fs::create_dir(dir.path().join("cache.sqlite-wal")).unwrap();
        assert!(ensure_readable(&path).is_err());
    }

    #[test]
    fn touched_notes_are_told_at_once_and_kept_until_they_are_taken() {
        let cache = VaultCache::open_in_memory().unwrap();
        let update = |text: &str| {
            let note = Note {
                hash: text.to_string(),
                ..sample_note("a.md", text)
            };
            cache.update_note("work", &note).unwrap();
        };
        let taken = |is_announced: bool| HashMap::from([("a.md".to_string(), is_announced)]);
        update("one");
        let told = std::sync::Arc::new(AtomicU64::new(0));
        let count = told.clone();
        cache.on_touch(move |path| {
            assert_eq!(path, "a.md");
            count.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(told.load(Ordering::Relaxed), 1, "of what was before");

        // The same again, but what was not announced before is still not.
        update("one");
        assert_eq!(told.load(Ordering::Relaxed), 2);
        let announced = |hash| cache.announced("work", &HashMap::from([("a.md", hash)]));
        announced(Some("other")).unwrap();
        assert_eq!(cache.take_touched(|path| path != "a.md"), HashMap::new());
        assert_eq!(cache.take_touched(|_| true), taken(false));

        cache.put_back_touched(taken(false));
        announced(Some("one")).unwrap();
        assert_eq!(cache.take_touched(|_| true), taken(true));
        cache.put_back_touched(taken(true));
        assert_eq!(told.load(Ordering::Relaxed), 2, "nobody touched it");
        cache.put_back_touched(taken(false));
        assert_eq!(cache.take_touched(|_| true), taken(false));
        update("one");
        assert_eq!(told.load(Ordering::Relaxed), 3);
        cache.put_back_touched(taken(false));
        assert_eq!(cache.take_touched(|_| true), taken(false));
        update("one");
        assert_eq!(cache.take_touched(|_| true), taken(true), "nothing new");
        update("two");
        cache.put_back_touched(taken(true));
        assert_eq!(cache.take_touched(|_| true), taken(false));

        cache.remove_note("work", "a.md").unwrap();
        cache.remove_note("work", "a.md").unwrap();
        assert_eq!(told.load(Ordering::Relaxed), 7);
        announced(None).unwrap();
        assert_eq!(cache.take_touched(|_| true), taken(true));
        cache.remove_note("work", "a.md").unwrap();
        assert_eq!(cache.take_touched(|_| true), taken(true), "nothing new");

        // An update that fails has changed nothing here, but maybe the full-text index.
        update("three");
        cache.take_touched(|_| true);
        let fail =
            "CREATE TRIGGER fail BEFORE DELETE ON notes BEGIN SELECT RAISE(ABORT, 'no'); END";
        cache.connection().execute_batch(fail).unwrap();
        let note = sample_note("a.md", "four");
        cache.update_note("work", &note).unwrap_err();
        assert_eq!(cache.take_touched(|_| true), taken(true));
        cache.remove_note("work", "a.md").unwrap_err();
        assert_eq!(cache.take_touched(|_| true), taken(true));
    }

    #[test]
    fn a_panic_during_a_change_leaves_a_usable_cache() {
        let cache = VaultCache::open_in_memory().unwrap();
        cache.reindex("work", &[sample_note("a.md", "a")]).unwrap();

        let panicked = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let conn = cache.connection();
                    conn.execute_batch("BEGIN IMMEDIATE; SAVEPOINT note; DELETE FROM notes;")
                        .unwrap();
                    panic!("on purpose");
                })
                .join()
        });
        assert!(panicked.is_err());

        let count = || -> i64 {
            cache
                .connection()
                .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(count(), 1);
        assert!(!cache.conn.is_poisoned());
        cache
            .update_note("work", &sample_note("b.md", "b"))
            .unwrap();
        assert_eq!(count(), 2);
    }

    #[test]
    fn check_integrity_reports_healthy_database() {
        let temp_dir = tempfile::tempdir().unwrap();
        let cache_path = temp_dir.path().join("cache.sqlite");
        let cache = VaultCache::open(&cache_path).unwrap();

        cache
            .reindex("work", &[sample_note("Inbox/healthy.md", "healthy cache")])
            .unwrap();

        assert!(cache.check_integrity().unwrap());
    }

    #[test]
    fn check_integrity_reports_corrupt_database() {
        let temp_dir = tempfile::tempdir().unwrap();
        let cache_path = temp_dir.path().join("cache.sqlite");
        {
            let cache = VaultCache::open(&cache_path).unwrap();
            let notes = (0..32)
                .map(|index| {
                    sample_note(
                        &format!("Inbox/corrupt-{index}.md"),
                        &"before corruption ".repeat(256),
                    )
                })
                .collect::<Vec<_>>();
            cache.reindex("work", &notes).unwrap();
            cache
                .connection()
                .execute_batch("PRAGMA wal_checkpoint(FULL);")
                .unwrap();
        }

        {
            let cache = VaultCache::open(&cache_path).unwrap();
            cache
                .connection()
                .execute_batch(
                    "PRAGMA writable_schema=ON;
                     UPDATE sqlite_schema SET rootpage = -1 WHERE name = 'notes';
                     PRAGMA writable_schema=OFF;",
                )
                .unwrap();
        }
        let cache = VaultCache {
            touched: std::sync::Mutex::default(),
            statuses: std::sync::Mutex::default(),
            conn: std::sync::Mutex::new(Connection::open(&cache_path).unwrap()),
            address: cache_path.clone(),
            cache_path,
        };

        assert!(!cache.check_integrity().unwrap());
    }

    #[test]
    fn other_statuses_change_the_tasks_that_are_there_and_those_that_come() {
        use notesmith_core::{StatusGroup, TaskStatusConfig, VaultName};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        let cache = VaultCache::open(&path).unwrap();
        let note = |vault: &str, path: &str| {
            let text = "- [!] a\n- [I] b\n- [x] c\n- ['] d\n";
            notesmith_vault::parse_note(&VaultName::new(vault), &path.into(), text)
        };
        let groups = |vault: &str| -> Vec<String> {
            let conn = cache.connection();
            let mut select = conn
                .prepare(
                    "SELECT note_path || status_char || status_group FROM tasks
                     WHERE vault_name = ?1 ORDER BY note_path, line_number",
                )
                .unwrap();
            let rows = select.query_map([vault], |row| row.get(0)).unwrap();
            rows.map(Result::unwrap).collect()
        };
        cache.reindex("work", &[note("work", "a")]).unwrap();
        cache.update_note("other", &note("other", "a")).unwrap();
        let old = ["a!open", "aIopen", "axdone", "a'open"];
        assert_eq!(groups("work"), old);

        let mut statuses = TaskStatusMap::default();
        for mark in ['!', 'i', '\''] {
            let status = TaskStatusConfig {
                label: "Own".to_string(),
                group: StatusGroup::Done,
                icon: None,
            };
            statuses.statuses.insert(mark, status);
        }

        // Another process writes for longer than the cache waits.
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE;").unwrap();
        cache.connection().busy_timeout(Duration::ZERO).unwrap();
        cache.set_statuses("work", &statuses).unwrap_err();
        other.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(*cache.statuses(), statuses);
        assert_eq!(groups("work"), old);

        assert_eq!(cache.fit_groups("work").unwrap(), 3);
        assert_eq!(cache.fit_groups("work").unwrap(), 0);
        let new = ["a!done", "aIdone", "axdone", "a'done"];
        assert_eq!(groups("work"), new);
        assert_eq!(groups("other"), old);

        // Every way to write a note asks for them.
        let periodic = PeriodicConfig::default();
        let two = |way: &str| {
            let expected: Vec<_> = new
                .iter()
                .map(|it| it.to_string())
                .chain(new.iter().map(|it| it.replacen('a', "b", 1)))
                .collect();
            assert_eq!(groups("work"), expected, "{way}");
        };
        let b = note("work", "b");
        cache.update_note("work", &b).unwrap();
        two("update_note");
        cache
            .update_note_with_periodic("work", &b, &periodic)
            .unwrap();
        two("update_note_with_periodic");
        cache
            .apply(
                "work",
                &["b".to_string()],
                std::slice::from_ref(&b),
                &periodic,
            )
            .unwrap();
        two("apply");
        let both = [note("work", "a"), b];
        cache.reindex("work", &both).unwrap();
        two("reindex");
        cache
            .reindex_with_periodic("work", &both, &periodic)
            .unwrap();
        two("reindex_with_periodic");
        cache
            .reindex_except("work", &["a".to_string()], &both[1..], &periodic)
            .unwrap();
        two("reindex_except");
        cache
            .first_reindex("work", &both, &periodic, &mut short(), &|| Ok(()))
            .unwrap();
        two("first_reindex");

        // One that read the file before it changed writes, too.
        let older = VaultCache::open(&path).unwrap();
        older.reindex("work", &both).unwrap();
        assert_eq!(groups("work")[..4], old);
        cache.set_statuses("work", &statuses).unwrap();
        two("the same statuses again");

        // A note that cannot be read now stays as it is, but for the groups.
        older
            .reindex_except("work", &["a".to_string()], &both[1..], &periodic)
            .unwrap();
        assert_eq!(groups("work")[..4], old);
        assert_eq!(groups("work")[4..], old.map(|it| it.replacen('a', "b", 1)));
        assert_eq!(groups("other"), old);
    }

    fn sample_note(path: &str, body: &str) -> Note {
        Note {
            vault: notesmith_core::VaultName::new("work"),
            path: path.into(),
            frontmatter: None,
            raw_frontmatter: None,
            body: body.to_string(),
            tasks: Vec::new(),
            links: Vec::new(),
            inline_fields: Vec::new(),
            blocks: Vec::new(),
            hash: format!("hash-{path}"),
            text_tags: Vec::new(),
            tasks_unknown: None,
            links_unknown: None,
            properties_unknown: None,
            property_links: Vec::new(),
            property_tags: Vec::new(),
        }
    }
}
