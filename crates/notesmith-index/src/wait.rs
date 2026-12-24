//! How long a start waits for other processes that use the same files.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The least that one wait gets, also when the budget is used up. Two processes that open a
/// cache together hold it for moments only, and that alone should not leave a vault out.
pub(crate) const MIN_WAIT: Duration = Duration::from_millis(100);

/// What is left of the time to wait for other processes.
///
/// One budget serves a whole start, however many vaults there are: the desktop app and the
/// command line give up on a daemon that does not answer within ten seconds. It counts the
/// time spent waiting, not the time spent indexing, so that a large vault does not use up
/// what the next one needs.
#[derive(Debug)]
pub struct WaitBudget {
    left: Duration,
}

impl WaitBudget {
    /// For a start, or for adding one vault to a running daemon.
    pub const START: Duration = Duration::from_secs(5);

    pub fn new(total: Duration) -> Self {
        Self { left: total }
    }

    /// Run something that waits at most as long as it is told to, and subtract how long it
    /// took.
    pub(crate) fn spend<T>(&mut self, wait: impl FnOnce(Duration) -> T) -> T {
        let started = Instant::now();
        let result = wait(self.left.max(MIN_WAIT));
        self.left = self.left.saturating_sub(started.elapsed());
        result
    }
}

impl Default for WaitBudget {
    fn default() -> Self {
        Self::new(Self::START)
    }
}

/// Another process kept a file locked for longer than this one could wait.
#[derive(Debug)]
pub struct InUse {
    pub(crate) path: PathBuf,
}

impl InUse {
    /// Whether this is why something failed. It may well work later.
    pub fn caused(error: &anyhow::Error) -> bool {
        error.downcast_ref::<Self>().is_some()
    }
}

impl fmt::Display for InUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "gave up waiting for another process that keeps {} locked",
            self.path.display()
        )
    }
}

impl std::error::Error for InUse {}

/// Say what to do about a cache or search index that cannot be used. Nothing needs to be done
/// about one that is [`InUse`].
pub fn with_advice(error: anyhow::Error, path: &Path) -> anyhow::Error {
    if InUse::caused(&error) {
        return error;
    }
    let path = path.display();
    error.context(format!(
        "cannot use {path}. Check its permissions and the free space on the disk. If that does \
         not help, stop Notesmith and delete {path}; it is rebuilt from the notes"
    ))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use super::{InUse, MIN_WAIT, WaitBudget, with_advice};

    #[test]
    fn waits_share_one_budget() {
        let mut budget = WaitBudget::new(Duration::from_millis(250));
        budget.spend(|wait| {
            assert_eq!(wait, Duration::from_millis(250));
            std::thread::sleep(Duration::from_millis(60));
        });
        budget.spend(|wait| {
            assert!(wait <= Duration::from_millis(190), "{wait:?}");
            std::thread::sleep(Duration::from_millis(200));
        });
        budget.spend(|wait| assert_eq!(wait, MIN_WAIT));
    }

    #[test]
    fn advice_is_only_for_what_waiting_does_not_solve() {
        let path = Path::new("/cache/cache.sqlite");
        let held = anyhow::anyhow!("database is locked").context(InUse { path: path.into() });
        assert!(InUse::caused(&held));
        assert!(!format!("{:#}", with_advice(held, path)).contains("delete"));

        let error = with_advice(anyhow::anyhow!("disk full").context("no room"), path);
        assert!(!InUse::caused(&error));
        let text = format!("{error:#}");
        for part in [
            "permissions",
            "free space",
            "delete /cache/cache.sqlite",
            "disk full",
        ] {
            assert!(text.contains(part), "{text}");
        }
    }
}
