//! The lock that keeps the cache files in place while someone opens them.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::wait::InUse;

const RETRY_INTERVAL: Duration = Duration::from_millis(10);

/// A lock on `<cache file>.lock`, released on drop or when the process ends.
///
/// SQLite's own locks belong to the files it has open, so they say nothing about a
/// rename. Whoever opens the cache takes this lock shared: SQLite finds the `-wal`
/// and `-shm` files by name some time after it opened the database, and would
/// otherwise join an old database to the log of its replacement. Whoever replaces
/// the cache takes it exclusively. Nobody holds it once the cache is open.
///
/// The lock file stays: deleting it would let two processes lock different files.
pub(crate) struct OpenLock {
    _file: File,
}

impl OpenLock {
    pub(crate) fn shared(cache_path: &Path, timeout: Duration) -> anyhow::Result<Self> {
        Self::acquire(cache_path, timeout, |file| {
            fs4::FileExt::try_lock_shared(file)
        })
    }

    pub(crate) fn exclusive(cache_path: &Path, timeout: Duration) -> anyhow::Result<Self> {
        Self::acquire(cache_path, timeout, |file| {
            fs4::FileExt::try_lock_exclusive(file)
        })
    }

    fn acquire(
        cache_path: &Path,
        timeout: Duration,
        try_lock: impl Fn(&File) -> io::Result<()>,
    ) -> anyhow::Result<Self> {
        let path = lock_path(cache_path);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .with_context(|| format!("failed to open the lock file {}", path.display()))?;
        let deadline = Instant::now() + timeout;
        loop {
            match try_lock(&file) {
                Ok(()) => return Ok(Self { _file: file }),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if !is_contended(&error) => {
                    return Err(error)
                        .with_context(|| format!("failed to lock {}", path.display()));
                }
                Err(_) if Instant::now() >= deadline => {
                    return Err(InUse {
                        path: cache_path.to_path_buf(),
                    }
                    .into());
                }
                Err(_) => std::thread::sleep(RETRY_INTERVAL),
            }
        }
    }
}

fn is_contended(error: &io::Error) -> bool {
    error.raw_os_error() == fs4::lock_contended_error().raw_os_error()
}

fn lock_path(cache_path: &Path) -> PathBuf {
    let mut path = cache_path.as_os_str().to_owned();
    path.push(".lock");
    path.into()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::OpenLock;

    #[test]
    fn openers_share_the_lock_and_a_repair_waits_for_them() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache.sqlite");
        let first = OpenLock::shared(&cache, Duration::ZERO).unwrap();
        let second = OpenLock::shared(&cache, Duration::ZERO).unwrap();

        let error = OpenLock::exclusive(&cache, Duration::from_millis(50))
            .err()
            .expect("two openers hold the lock")
            .to_string();
        assert!(error.contains("another process"), "{error}");
        assert!(error.contains("cache.sqlite"), "{error}");

        drop((first, second));
        let repair = OpenLock::exclusive(&cache, Duration::ZERO).unwrap();
        assert!(OpenLock::shared(&cache, Duration::ZERO).is_err());
        drop(repair);
        OpenLock::shared(&cache, Duration::ZERO).unwrap();
    }
}
