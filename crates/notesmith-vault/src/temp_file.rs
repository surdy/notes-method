//! Files that are written under a hidden name first, so that nobody reads half a note.
//!
//! Each call needs a name of its own. The time does not make one: many clocks advance in steps,
//! and two requests that read the same time would write into one file.

use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// Give `destination` the content `content`, whether or not it exists, in one step.
pub(crate) fn replace_file(destination: &Path, content: &[u8]) -> io::Result<()> {
    let temp = write_temp(destination, content)?;
    fs::rename(&temp, destination).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// Write `content` to a new hidden file next to `destination`, and return where it is.
pub(crate) fn write_temp(destination: &Path, content: &[u8]) -> io::Result<PathBuf> {
    loop {
        let temp = temp_path(destination);
        match write_new(&temp, content) {
            // Left behind, or of a process on another computer that shares this folder.
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            result => return result.map(|()| temp),
        }
    }
}

/// Write a file that must not exist yet, and leave no part of it behind on failure.
pub(crate) fn write_new(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(content).inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

/// A hidden name next to `destination` that no other call uses.
pub(crate) fn temp_path(destination: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    destination.with_file_name(format!(
        ".new-note.notesmith-{}-{}-{}.tmp",
        std::process::id(),
        chrono::Utc::now().timestamp_micros(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Barrier, thread};

    use super::*;

    #[test]
    fn no_two_calls_get_the_same_name() {
        const THREADS: usize = 8;
        const CALLS: usize = 50_000;
        let start = Barrier::new(THREADS);
        let names: HashSet<_> = thread::scope(|scope| {
            let callers: Vec<_> = (0..THREADS)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        let call = |_| temp_path(Path::new("folder/n.md"));
                        (0..CALLS).map(call).collect::<Vec<_>>()
                    })
                })
                .collect();
            callers
                .into_iter()
                .flat_map(|caller| caller.join().unwrap())
                .collect()
        });
        assert_eq!(names.len(), THREADS * CALLS);
    }
}
