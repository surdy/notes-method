use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::Context;
use notesmith_config::PeriodicConfig;
use notesmith_core::Note;
use rusqlite::{Connection, ErrorCode};

use crate::indexer::CacheIndexer;
use crate::open_lock::OpenLock;
use crate::schema::create_schema;
use crate::user_views::load_user_views;

/// How long opening the cache, and filling it or the search index for the first time,
/// waits for another process. A large vault can take a while to index, in one transaction, and a vault
/// that fails to open is left out until the daemon is restarted.
pub(crate) const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// How long an open cache waits: what rusqlite sets on every connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub struct VaultCache {
    conn: Mutex<Connection>,
    cache_path: PathBuf,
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
    pub fn open_or_repair(cache_path: &Path, vault_root: &Path) -> anyhow::Result<Self> {
        Self::open_or_repair_within(cache_path, vault_root, OPEN_TIMEOUT)
    }

    fn open_or_repair_within(
        cache_path: &Path,
        vault_root: &Path,
        timeout: Duration,
    ) -> anyhow::Result<Self> {
        create_parent(cache_path)?;
        {
            let _lock = OpenLock::shared(cache_path, timeout)?;
            if let Some(cache) = Self::open_unless_corrupt(cache_path, vault_root, timeout)? {
                return Ok(cache);
            }
        }

        let _lock = OpenLock::exclusive(cache_path, timeout)?;
        // Another process may have replaced the cache before this one got the lock.
        if let Some(cache) = Self::open_unless_corrupt(cache_path, vault_root, timeout)? {
            return Ok(cache);
        }
        ensure_readable(cache_path)?;
        move_aside(cache_path).with_context(|| {
            format!(
                "failed to move the corrupt cache {} aside",
                cache_path.display()
            )
        })?;
        Self::open_locked(cache_path, Some(vault_root), timeout)
            .map_err(|error| describe(error, cache_path, timeout))
    }

    /// `None` when SQLite says that the cache is corrupt.
    fn open_unless_corrupt(
        cache_path: &Path,
        vault_root: &Path,
        timeout: Duration,
    ) -> anyhow::Result<Option<Self>> {
        let checked = Self::open_locked(cache_path, Some(vault_root), timeout).and_then(|cache| {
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
            Err(error) => Err(describe(error, cache_path, timeout)),
        }
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        create_schema(&conn)?;

        Ok(Self {
            conn: Mutex::new(conn),
            cache_path: PathBuf::from(":memory:"),
        })
    }

    fn open_shared(cache_path: &Path, vault_root: Option<&Path>) -> anyhow::Result<Self> {
        create_parent(cache_path)?;
        let _lock = OpenLock::shared(cache_path, OPEN_TIMEOUT)?;
        Self::open_locked(cache_path, vault_root, OPEN_TIMEOUT)
            .map_err(|error| describe(error, cache_path, OPEN_TIMEOUT))
    }

    /// Open the cache. The caller holds the [`OpenLock`].
    fn open_locked(
        cache_path: &Path,
        vault_root: Option<&Path>,
        timeout: Duration,
    ) -> rusqlite::Result<Self> {
        let conn = Connection::open(cache_path)?;
        conn.busy_timeout(timeout)?;
        enable_wal(&conn, timeout)?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")?;
        create_schema(&conn)?;
        if let Some(vault_root) = vault_root {
            load_user_views(&conn, vault_root);
        }
        conn.busy_timeout(BUSY_TIMEOUT)?;

        Ok(Self {
            conn: Mutex::new(conn),
            cache_path: cache_path.to_path_buf(),
        })
    }

    pub fn reindex(&self, vault_name: &str, notes: &[Note]) -> anyhow::Result<()> {
        let conn = self.connection();
        let indexer = CacheIndexer::new(&conn);
        indexer.index_all(vault_name, notes)
    }

    pub fn reindex_with_periodic(
        &self,
        vault_name: &str,
        notes: &[Note],
        periodic: &PeriodicConfig,
    ) -> anyhow::Result<()> {
        let conn = self.connection();
        let indexer = CacheIndexer::with_periodic_config(&conn, periodic);
        indexer.index_all(vault_name, notes)
    }

    /// [`Self::reindex_with_periodic`] for a cache that was just opened: it waits
    /// longer for another process that is indexing the same vault.
    pub fn first_reindex(
        &self,
        vault_name: &str,
        notes: &[Note],
        periodic: &PeriodicConfig,
    ) -> anyhow::Result<()> {
        self.connection().busy_timeout(OPEN_TIMEOUT)?;
        let indexed = self.reindex_with_periodic(vault_name, notes, periodic);
        self.connection().busy_timeout(BUSY_TIMEOUT)?;
        indexed.with_context(|| format!("failed to index into {}", self.cache_path.display()))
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
        let indexer = CacheIndexer::new(&conn);
        indexer.index_note(vault_name, note)
    }

    pub fn update_note_with_periodic(
        &self,
        vault_name: &str,
        note: &Note,
        periodic: &PeriodicConfig,
    ) -> anyhow::Result<()> {
        let conn = self.connection();
        let indexer = CacheIndexer::with_periodic_config(&conn, periodic);
        indexer.index_note(vault_name, note)
    }

    pub fn remove_note(&self, vault_name: &str, path: &str) -> anyhow::Result<()> {
        let conn = self.connection();
        let indexer = CacheIndexer::new(&conn);
        indexer.remove_note(vault_name, path)
    }

    pub fn connection(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().expect("vault cache mutex poisoned")
    }

    pub fn cache_path(&self) -> &Path {
        &self.cache_path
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
fn enable_wal(conn: &Connection, timeout: Duration) -> rusqlite::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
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

fn describe(error: rusqlite::Error, cache_path: &Path, timeout: Duration) -> anyhow::Error {
    let cache = cache_path.display();
    let what = match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            format!("gave up after {timeout:?}: another process keeps the cache {cache} locked")
        }
        _ => format!("failed to open the cache {cache}"),
    };
    anyhow::Error::new(error).context(what)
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use notesmith_core::Note;
    use rusqlite::{Connection, ffi};

    use super::{VaultCache, ensure_readable, is_corruption, move_aside};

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

        let error =
            VaultCache::open_or_repair_within(&path, dir.path(), Duration::from_millis(100))
                .err()
                .expect("the cache is locked");

        assert!(
            format!("{error:#}").contains("another process keeps the cache"),
            "{error:#}"
        );
        assert_eq!(moved_aside(dir.path()), Vec::<PathBuf>::new());
        other.execute_batch("ROLLBACK").unwrap();
        VaultCache::open_or_repair(&path, dir.path()).unwrap();
    }

    #[test]
    fn a_cache_that_cannot_be_opened_or_set_up_is_an_error_and_stays() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder.sqlite");
        std::fs::create_dir(&folder).unwrap();
        assert!(VaultCache::open_or_repair(&folder, dir.path()).is_err());

        // "use DROP TABLE to delete table v_notes"
        let odd = dir.path().join("odd.sqlite");
        Connection::open(&odd)
            .unwrap()
            .execute_batch("CREATE TABLE v_notes (a)")
            .unwrap();
        assert!(VaultCache::open_or_repair(&odd, dir.path()).is_err());

        assert_eq!(moved_aside(dir.path()), Vec::<PathBuf>::new());
        assert!(folder.is_dir() && odd.is_file());
    }

    #[test]
    fn a_corrupt_cache_is_moved_aside_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        std::fs::write(&path, "not a sqlite database").unwrap();

        let cache = VaultCache::open_or_repair(&path, dir.path()).unwrap();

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

        let new = VaultCache::open_or_repair(&path, dir.path()).unwrap();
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
            conn: std::sync::Mutex::new(Connection::open(&cache_path).unwrap()),
            cache_path,
        };

        assert!(!cache.check_integrity().unwrap());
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
        }
    }
}
