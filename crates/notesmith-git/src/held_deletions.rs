//! Deleted files that automatic commits leave out for a while.
//!
//! When a vault is loaded, its folder may be incomplete: it is still being copied, or a cloud
//! drive is still fetching it. The files that are not there yet look like deleted ones.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// How long no file may come or go before the missing ones count as deleted.
const QUIET_TIME: Duration = Duration::from_secs(10 * 60);

/// Belongs to a vault from when it is loaded until it is unloaded. Clones share their state.
#[derive(Debug, Clone, Default)]
pub struct HeldDeletions(Arc<Mutex<Held>>);

#[derive(Debug, Default)]
struct Held {
    /// Since when these files are missing.
    missing: Option<(Instant, BTreeSet<String>)>,
    is_over: bool,
}

impl HeldDeletions {
    /// Whether a commit may delete the files that are `missing` now.
    pub(crate) fn may_commit(&self, missing: BTreeSet<String>) -> bool {
        self.may_commit_at(Instant::now(), missing)
    }

    fn may_commit_at(&self, now: Instant, missing: BTreeSet<String>) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.is_over {
            return true;
        }
        held.is_over = match &held.missing {
            // Nothing is missing, so the folder is complete.
            _ if missing.is_empty() => true,
            Some((since, before)) if *before == missing => now.duration_since(*since) >= QUIET_TIME,
            _ => {
                tracing::info!(files = missing.len(), "deleted files are not committed yet");
                held.missing = Some((now, missing));
                false
            }
        };
        held.is_over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletions_wait_until_the_folder_is_quiet() {
        let files = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(minutes * 60);

        let held = HeldDeletions::default();
        assert!(!held.may_commit_at(at(0), files(&["a.md", "b.md", "c.md"])));
        assert!(!held.may_commit_at(at(9), files(&["a.md", "b.md", "c.md"])));
        // Another one arrived.
        assert!(!held.may_commit_at(at(11), files(&["b.md", "c.md"])));
        assert!(!held.may_commit_at(at(20), files(&["b.md", "c.md"])));
        assert!(held.may_commit_at(at(21), files(&["b.md", "c.md"])));
        // From then on, deleted means deleted.
        assert!(held.clone().may_commit_at(at(22), files(&["d.md"])));

        let complete = HeldDeletions::default();
        assert!(complete.may_commit_at(at(0), files(&[])));
        assert!(complete.may_commit_at(at(0), files(&["d.md"])));
    }
}
