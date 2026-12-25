//! Missing files that commits leave out for a while.
//!
//! When a vault is loaded, its folder may be incomplete: it is still being copied, or a cloud
//! drive is still fetching it. The files that are not there yet look like deleted ones. What
//! goes later was deleted, and is committed as usual.

use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use anyhow::Context;

/// How long none of the missing files may arrive before they count as deleted.
const QUIET_TIME: Duration = Duration::from_secs(10 * 60);
/// How often to look whether files have arrived.
const LOOK_INTERVAL: Duration = Duration::from_secs(60);

/// Belongs to a vault from when it is loaded until it is unloaded. Clones share their state.
/// The default holds nothing.
#[derive(Debug, Clone, Default)]
pub struct HeldDeletions(Arc<Mutex<Option<Held>>>);

#[derive(Debug)]
struct Held {
    /// The tracked files that have been missing since the vault was loaded.
    files: BTreeSet<String>,
    /// When it was loaded, or the last of them arrived.
    since: Instant,
    looked: Instant,
}

impl HeldDeletions {
    /// To be called when a vault is loaded, after its notes were read.
    pub fn at_load(root: &Path) -> Self {
        let files = missing_files(root).unwrap_or_else(|error| {
            let root = root.display();
            tracing::warn!("cannot tell whether files of {root} are missing: {error:#}");
            BTreeSet::new()
        });
        if !files.is_empty() {
            let root = root.display();
            tracing::info!(
                files = files.len(),
                "files of {root} are missing; they are not committed as deleted yet"
            );
        }
        Self::new(Instant::now(), files)
    }

    fn new(now: Instant, files: BTreeSet<String>) -> Self {
        let held = Held {
            files,
            since: now,
            looked: now,
        };
        Self(Arc::new(Mutex::new(
            (!held.files.is_empty()).then_some(held),
        )))
    }

    /// Whether [`Self::look`] should be called again, so that it is known when files arrive.
    pub fn is_look_due(&self) -> bool {
        self.is_look_due_at(Instant::now())
    }

    fn is_look_due_at(&self, now: Instant) -> bool {
        let mut held = self.lock();
        let Some(held) = held.as_mut() else {
            return false;
        };
        let is_due = now.duration_since(held.looked) >= LOOK_INTERVAL;
        if is_due {
            held.looked = now;
        }
        is_due
    }

    /// The files that are still held.
    pub fn look(&self, root: &Path) -> BTreeSet<String> {
        self.look_at(Instant::now(), |file| is_there(root, file))
    }

    fn look_at(&self, now: Instant, is_there: impl Fn(&str) -> bool) -> BTreeSet<String> {
        let Some(files) = self.lock().as_ref().map(|held| held.files.clone()) else {
            return BTreeSet::new();
        };
        // Without the lock, because a drive can take long to answer.
        let (arrived, missing): (BTreeSet<_>, _) =
            files.into_iter().partition(|file| is_there(file));

        let mut lock = self.lock();
        let Some(held) = lock.as_mut() else {
            return BTreeSet::new();
        };
        if !arrived.is_empty() {
            held.files.retain(|file| !arrived.contains(file));
            held.since = now;
        }
        if missing.is_empty() || now.duration_since(held.since) >= QUIET_TIME {
            *lock = None;
            return BTreeSet::new();
        }
        missing
    }

    fn lock(&self) -> MutexGuard<'_, Option<Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn is_there(root: &Path, file: &str) -> bool {
    root.join(file).symlink_metadata().is_ok()
}

/// The tracked files that a commit would delete now.
fn missing_files(root: &Path) -> anyhow::Result<BTreeSet<String>> {
    if !crate::ops::is_git_repo(root) {
        return Ok(BTreeSet::new());
    }
    let repo = git2::Repository::open(root).context("failed to open git repo")?;
    let index = repo.index().context("failed to get repo index")?;
    // Left out by a sparse checkout.
    let skipped = git2::IndexEntryExtendedFlag::SKIP_WORKTREE.bits();
    let files = index
        .iter()
        .filter(|entry| entry.flags_extended & skipped == 0)
        .filter_map(|entry| String::from_utf8(entry.path).ok());
    Ok(files
        .filter(|file| crate::ops::is_stageable(file) && !is_there(root, file))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_files_are_held_until_none_has_arrived_for_a_while() {
        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(minutes * 60);
        let files = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        let nothing = BTreeSet::<String>::new();

        let held = HeldDeletions::new(start, files(&["a.md", "b.md", "c.md"]));
        assert_eq!(held.look_at(at(9), |_| false).len(), 3);
        assert_eq!(
            held.look_at(at(9), |file| file == "a.md"),
            files(&["b.md", "c.md"])
        );
        // What was there is not held again when it goes.
        assert_eq!(held.look_at(at(18), |_| false), files(&["b.md", "c.md"]));
        assert_eq!(held.clone().look_at(at(19), |_| false), nothing);
        assert_eq!(held.look_at(at(19), |_| false), nothing);

        // Without a commit since the start, they are not held either.
        let held = HeldDeletions::new(start, files(&["a.md"]));
        assert_eq!(held.look_at(at(60), |_| false), nothing);

        let held = HeldDeletions::new(start, files(&["a.md"]));
        assert_eq!(held.look_at(at(1), |_| true), nothing);
        assert_eq!(held.look_at(at(2), |_| false), nothing);
    }

    #[test]
    fn a_look_is_due_once_a_minute_while_files_are_held() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let held = HeldDeletions::new(start, ["a.md".to_string()].into());
        let due = [59, 60, 61, 119, 120].map(|seconds| held.is_look_due_at(at(seconds)));
        assert_eq!(due, [false, true, false, false, true]);
        assert!(!HeldDeletions::default().is_look_due_at(at(60)));
    }
}
