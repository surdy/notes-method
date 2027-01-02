//! Only one pass is at work on a vault at a time: the one of the daemon, or one by hand.
//!
//! The lock is one of the system, so it goes away with its process. Its file is empty and stays.
//! It is in the state folder of the user, as in the vault it would be synchronized and seen. So
//! passes of other users or on other computers do not know of it.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::hash_bytes;

/// For one pass to end that began just before.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

/// The folder for the files of the locks.
pub(crate) fn default_folder() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
    let state = state.filter(|folder| folder.is_absolute());
    let state = state.or_else(dirs::state_dir).or_else(dirs::data_local_dir);
    Some(state?.join("notesmith").join("locks"))
}

/// The file for the lock of the vault at `root`, whichever path leads there.
pub(crate) fn file_for(folder: &Path, root: &Path) -> io::Result<PathBuf> {
    let root = std::fs::canonicalize(root)?;
    let hash = hash_bytes(root.as_os_str().as_encoded_bytes());
    let hash = hash.trim_start_matches("sha256:");
    Ok(folder.join(format!("ingest-{}.lock", &hash[..32])))
}

/// What came of waiting for the lock.
#[derive(Debug)]
pub(crate) enum Lock {
    /// It is given back when this is closed.
    Taken(#[allow(dead_code)] File),
    /// Another pass has it.
    Busy,
}

/// Wait for the lock. An error means that there can be none here.
pub(crate) fn take(path: &Path, patience: Duration) -> io::Result<Lock> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Some network drives lock only what is open for writing.
    let mut options = OpenOptions::new();
    let file = options
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    let start = Instant::now();
    while !try_lock(&file)? {
        if start.elapsed() >= patience {
            return Ok(Lock::Busy);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(Lock::Taken(file))
}

/// Returns false if another one has it.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn try_lock(file: &File) -> io::Result<bool> {
    use rustix::fs::{FlockOperation, flock};

    match flock(file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(true),
        Err(error) => match error.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(false),
            _ => Err(error.into()),
        },
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn try_lock(_: &File) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}
