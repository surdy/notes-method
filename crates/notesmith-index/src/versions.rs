//! The cache files of the versions of the schema.
//!
//! Each version has a file of its own. So programs of two versions can run beside each other, such as a new daemon and an old command
//! line, and neither empties or fills the tables of the other. Whoever goes back to an older version finds its file, or none, and never
//! tables that it does not know.
//!
//! The first start of a new version fills a new file. Until that is done, the file of the version before is the only one that knows which
//! notes the vault had. That is needed to tell an empty vault from a drive that is not connected, see [`before`]. After that
//! it is of no use, and goes at the next start, see [`remove_older`].

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::ensure;
use rusqlite::{Connection, OpenFlags};

use crate::{InUse, VaultCache, WaitBudget, open_lock::OpenLock, schema::SCHEMA_VERSION};

/// The name that the file had up to version 6.
const UNNUMBERED: &str = "cache.sqlite";

/// The name of the file for this version.
pub fn cache_file_name() -> String {
    format!("cache-v{SCHEMA_VERSION}.sqlite")
}

/// The version of a cache file by its name.
fn version_of(name: &str) -> Option<i64> {
    if name == UNNUMBERED {
        return Some(0);
    }
    let number = name.strip_prefix("cache-v")?.strip_suffix(".sqlite")?;
    number.parse().ok()
}

/// The files of the other versions in the folder of `cache_path`, the newest version first. Their paths have no links in them, but for
/// the files themselves: [`OpenFlags::SQLITE_OPEN_NOFOLLOW`] refuses any, and the home folder can be behind one.
fn others(cache_path: &Path) -> Vec<(i64, PathBuf)> {
    let folder = cache_path.parent().and_then(|it| it.canonicalize().ok());
    let entries = folder
        .map(fs::read_dir)
        .into_iter()
        .flatten()
        .flatten()
        .flatten();
    let mut others: Vec<_> = entries
        .filter_map(|entry| Some((version_of(entry.file_name().to_str()?)?, entry.path())))
        .filter(|(version, _)| *version != SCHEMA_VERSION)
        .collect();
    others.sort_unstable_by(|a, b| b.cmp(a));
    others
}

/// The cache of another version that knows notes of the vault, if this one was never filled. It can only be asked for notes.
pub fn before(
    cache: &VaultCache,
    vault_name: &str,
    budget: &mut WaitBudget,
) -> anyhow::Result<Option<VaultCache>> {
    if cache.is_filled(vault_name)? {
        return Ok(None);
    }
    for (_, path) in others(cache.cache_path()) {
        let other = ensure_ours(&path).and_then(|()| VaultCache::open_other(&path, budget));
        match other.and_then(|other| Ok(other.has_notes(vault_name)?.then_some(other))) {
            Ok(Some(other)) => return Ok(Some(other)),
            Ok(None) => {}
            // It is tried again later. Without an answer, an empty folder would be taken for an empty vault.
            Err(error) if InUse::caused(&error) => return Err(error),
            // A damaged one must not keep the vault from being opened. This is told until the new file is filled, and not after that.
            Err(error) => {
                tracing::warn!(cache = %path.display(), "cannot read the cache of another version: {error:#}");
            }
        }
    }
    Ok(None)
}

/// Deletes the files of older versions, except for one that somebody has open or that is damaged. For a cache that was filled at an earlier start.
///
/// The empty lock file stays, for the reason that is in [`OpenLock`].
pub fn remove_older(cache_path: &Path) {
    for (version, path) in others(cache_path) {
        if version > SCHEMA_VERSION {
            continue;
        }
        match remove(&path) {
            Ok(()) => {
                tracing::info!(cache = %path.display(), "deleted the cache of an older version")
            }
            Err(error) => {
                tracing::debug!(cache = %path.display(), "the cache of an older version stays: {error:#}");
            }
        }
    }
}

/// A damaged one stays, too: SQLite cannot say then whether somebody has it open.
fn remove(path: &Path) -> anyhow::Result<()> {
    ensure_ours(path)?;
    // Nobody opens it meanwhile.
    let _lock = OpenLock::exclusive(path, Duration::ZERO)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(Duration::ZERO)?;
    // SQLite goes from the one to the other only if no other connection is open, in no process. The log is gone then. If it does not
    // start at `wal`, as with some damages, that says nothing.
    for (pragma, expected) in [
        ("PRAGMA journal_mode", "wal"),
        ("PRAGMA journal_mode = DELETE", "delete"),
    ] {
        let mode: String = conn.query_row(pragma, [], |row| row.get(0))?;
        ensure!(mode == expected, "its journal is {mode}");
    }
    drop(conn);
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Fails if the cache or a file that belongs to it is a link: what it leads to is not ours, and must not be written to.
///
/// Also if the cache is empty: SQLite deletes the log of such a file as soon as it is opened, even if somebody uses it.
fn ensure_ours(path: &Path) -> anyhow::Result<()> {
    for suffix in ["", "-wal", "-shm", "-journal", ".lock"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match fs::symlink_metadata(&name) {
            Ok(it) => {
                ensure!(
                    it.is_file(),
                    "{} is no plain file",
                    Path::new(&name).display()
                );
                ensure!(it.len() > 0 || !suffix.is_empty(), "it is empty");
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound && !suffix.is_empty() => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_other_version_is_first() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "cache.sqlite",
            "cache.sqlite-wal",
            "cache.sqlite.lock",
            "cache-v5.sqlite",
            "cache-v12.sqlite",
            "cache-v12.sqlite.corrupt.20260101000000",
            "cache-vx.sqlite",
            "tantivy",
            &cache_file_name(),
        ] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        let found = others(&dir.path().join(cache_file_name()));
        let names = found.iter().map(|(_, path)| path.file_name().unwrap());
        let names: Vec<_> = names.collect();
        assert_eq!(
            names,
            ["cache-v12.sqlite", "cache-v5.sqlite", "cache.sqlite"]
        );
        assert!(others(Path::new("/no/such/folder/cache.sqlite")).is_empty());
    }
}
