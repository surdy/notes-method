//! Which files are in a vault. The index knows only the notes.

use std::{
    io,
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use notesmith_vault::InFolder;
use tokio::{
    sync::oneshot,
    time::{Instant, timeout},
};

/// The watcher does not hear of everything: not on a network drive, and not if there is none. So
/// even a list that nobody marked as old is read again after this time.
const LONGEST_KEPT: Duration = Duration::from_secs(300);
/// How long a request waits for the list. Reading goes on after that, for the next one.
const LONGEST_WAIT: Duration = Duration::from_secs(20);

/// The list of the files of one vault, kept until something changes.
#[derive(Debug, Default)]
pub struct VaultFiles {
    /// How often the list was marked as old.
    changes: AtomicU64,
    kept: Mutex<Option<Arc<FileList>>>,
    /// Held while the disk is read, so that many requests at once read it once.
    reading: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Debug)]
pub struct FileList {
    /// In order.
    paths: Vec<String>,
    changes: u64,
    started: Instant,
}

#[derive(Debug, thiserror::Error)]
pub enum NoList {
    #[error("the files of the vault cannot be listed: {0}")]
    Unreadable(#[from] io::Error),
    #[error("the files of the vault are still being listed; try again later")]
    NoAnswer,
}

impl FileList {
    /// The files that are there now. It waits for the disk.
    pub(crate) fn read(root: &Path) -> io::Result<Self> {
        let started = Instant::now();
        Ok(Self {
            paths: notesmith_vault::file_paths(root)?.found,
            changes: 0,
            started,
        })
    }

    /// Whether there is a file with exactly this path, letter by letter.
    pub fn contains(&self, path: &str) -> bool {
        let is_there = self
            .paths
            .binary_search_by(|there| there.as_str().cmp(path));
        is_there.is_ok()
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }
}

impl VaultFiles {
    /// A file came, went or got another name, or may have.
    pub fn mark_old(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
    }

    /// The files that are in the vault at `root` now.
    pub async fn list(self: &Arc<Self>, root: &Path) -> Result<Arc<FileList>, NoList> {
        if let Some(list) = self.current(None) {
            return Ok(list);
        }
        let listed = timeout(LONGEST_WAIT, self.read_once(root)).await;
        listed.unwrap_or(Err(NoList::NoAnswer))
    }

    async fn read_once(self: &Arc<Self>, root: &Path) -> Result<Arc<FileList>, NoList> {
        let asked = Instant::now();
        let turn = self.reading.clone().lock_owned().await;
        if let Some(list) = self.current(Some(asked)) {
            return Ok(list);
        }
        let (files, root) = (self.clone(), root.to_path_buf());
        let (sender, listed) = oneshot::channel();
        // Not a thread of the runtime, which waits for all of those at its end: a drive can hang. It
        // keeps the turn, so there is only one such thread, also if nobody waits for it any more.
        thread::Builder::new()
            .name("vault-files".to_string())
            .spawn(move || {
                let list = files.read(|| notesmith_vault::file_paths(&root));
                drop(turn);
                let _ = sender.send(list);
            })?;
        let listed = listed.await;
        let listed = listed.map_err(|_| io::Error::other("the reading thread stopped"))?;
        Ok(listed?)
    }

    fn read(
        &self,
        list: impl FnOnce() -> io::Result<InFolder<String>>,
    ) -> io::Result<Arc<FileList>> {
        // Before reading, so that a change in the middle makes the list old.
        let (changes, started) = (self.changes.load(Ordering::SeqCst), Instant::now());
        let files = list()?;
        let list = Arc::new(FileList {
            paths: files.found,
            changes,
            started,
        });
        *self.kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(list.clone());
        Ok(list)
    }

    /// The list that is kept, if nothing has changed since, or if it was read after `asked`: whoever
    /// asked before that gets what was true then or later. So a vault that changes all the time is not
    /// read once for each of the requests that wait.
    fn current(&self, asked: Option<Instant>) -> Option<Arc<FileList>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let list = kept.as_ref()?;
        let is_unchanged = list.changes == self.changes.load(Ordering::SeqCst)
            && list.started.elapsed() < LONGEST_KEPT;
        (is_unchanged || asked.is_some_and(|asked| list.started >= asked)).then(|| list.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[tokio::test]
    async fn the_list_is_kept_until_it_is_marked_as_old() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.png"), "").unwrap();
        let files = Arc::new(VaultFiles::default());
        let first = files.list(dir.path()).await.unwrap();
        assert_eq!(first.paths(), ["a.png"]);
        assert!(!first.contains("A.png"));

        fs::rename(dir.path().join("a.png"), dir.path().join("b.png")).unwrap();
        let kept = files.list(dir.path()).await.unwrap();
        assert!(Arc::ptr_eq(&first, &kept));
        files.mark_old();
        let new = files.list(dir.path()).await.unwrap();
        assert_eq!(new.paths(), ["b.png"]);
    }

    #[tokio::test]
    async fn a_list_that_changed_while_it_was_read_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let files = Arc::new(VaultFiles::default());
        let list = files.read(|| {
            let list = notesmith_vault::file_paths(dir.path());
            files.mark_old();
            list
        });
        let list = list.unwrap();
        assert!(files.current(None).is_none());
        // Who asked before it was read may have it, who asks later may not.
        assert!(files.current(Some(list.started)).is_some());
        assert!(files.current(Some(Instant::now())).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_that_nobody_marks_is_read_again_after_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let files = Arc::new(VaultFiles::default());
        files
            .read(|| notesmith_vault::file_paths(dir.path()))
            .unwrap();
        tokio::time::advance(LONGEST_KEPT - Duration::from_secs(1)).await;
        assert!(files.current(None).is_some());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(files.current(None).is_none());
    }

    #[tokio::test]
    async fn a_folder_that_is_gone_is_no_empty_vault() {
        let dir = tempfile::tempdir().unwrap();
        let files = Arc::new(VaultFiles::default());
        let gone = files.list(&dir.path().join("gone")).await;
        assert!(matches!(gone, Err(NoList::Unreadable(_))));
        assert!(files.current(None).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_drive_that_hangs_holds_up_nobody_for_long() {
        let files = Arc::new(VaultFiles::default());
        let _hangs = files.reading.clone().lock_owned().await;
        let many = (0..50).map(|_| files.list(Path::new("/")));
        for answer in futures::future::join_all(many).await {
            assert!(matches!(answer, Err(NoList::NoAnswer)));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn many_requests_at_once_read_the_disk_once() {
        let dir = tempfile::tempdir().unwrap();
        for number in 0..200 {
            fs::write(dir.path().join(format!("{number}.png")), "").unwrap();
        }
        let files = Arc::new(VaultFiles::default());
        // All of them wait before the first one reads.
        let turn = files.reading.clone().lock_owned().await;
        let asking: Vec<_> = (0..50)
            .map(|_| {
                let (files, root) = (files.clone(), dir.path().to_path_buf());
                tokio::spawn(async move {
                    // Something is written all the time.
                    files.mark_old();
                    files.list(&root).await.unwrap()
                })
            })
            .collect();
        while files.changes.load(Ordering::SeqCst) < 50 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(turn);
        let mut lists = Vec::new();
        for asked in asking {
            lists.push(asked.await.unwrap());
        }
        files.mark_old();
        assert!(lists.iter().all(|list| Arc::ptr_eq(list, &lists[0])));
        assert_eq!(lists[0].paths().len(), 200);
    }
}
