//! Several requests save notes at the same moment, each through an engine of its own.

use std::{
    collections::HashSet,
    fs,
    path::Path,
    sync::{
        Barrier,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};
use notesmith_vault::{NativeVaultEngine, create_note, rename_new, rewrite_wikilinks};

const THREADS: usize = 8;
const ROUNDS: usize = 300;

/// A text that shows whether it is whole, and of whom it is.
fn text(thread: usize) -> String {
    let letter = char::from(b'a' + thread as u8);
    format!("{}\n", letter.to_string().repeat(100 * (thread + 1)))
}

/// Everybody saves a note and reads it again, at once and many times. Returns what went wrong.
fn write_at_once(
    root: &Path,
    path_of: impl Fn(usize) -> VaultPath + Sync,
    is_fine: impl Fn(usize, &str) -> bool + Sync,
) -> Vec<String> {
    let start = Barrier::new(THREADS);
    thread::scope(|scope| {
        let writers: Vec<_> = (0..THREADS)
            .map(|thread| {
                let (start, path_of, is_fine) = (&start, &path_of, &is_fine);
                scope.spawn(move || {
                    let (path, text) = (path_of(thread), text(thread));
                    start.wait();
                    (0..ROUNDS)
                        .filter_map(|_| {
                            if let Err(error) = NativeVaultEngine.write(root, &path, None, &text) {
                                return Some(error.to_string());
                            }
                            let saved = NativeVaultEngine.read(root, &path).unwrap();
                            (!is_fine(thread, &saved)).then(|| format!("{thread} has {saved:.9}"))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        writers
            .into_iter()
            .flat_map(|writer| writer.join().unwrap())
            .collect()
    })
}

fn files(root: &Path) -> usize {
    fs::read_dir(root).unwrap().count()
}

#[test]
fn one_note_saved_by_several_at_once_has_the_text_of_one_of_them() {
    let root = tempfile::tempdir().unwrap();
    let is_whole = |_, saved: &str| (0..THREADS).any(|thread| saved == text(thread));
    let failed = write_at_once(root.path(), |_| "n.md".into(), is_whole);
    assert!(failed.is_empty(), "{} failed: {failed:?}", failed.len());
    assert_eq!(files(root.path()), 1);
}

/// Such names are too long to be part of the name of a temporary file.
#[test]
fn notes_with_long_names_saved_at_once_keep_their_own_texts() {
    let root = tempfile::tempdir().unwrap();
    let path = |thread| VaultPath::new(format!("{}{thread}.md", "long".repeat(30)));
    let failed = write_at_once(root.path(), path, |thread, saved| saved == text(thread));
    assert!(failed.is_empty(), "{} failed: {failed:?}", failed.len());
    assert_eq!(files(root.path()), THREADS);
}

#[test]
fn a_note_whose_links_are_rewritten_by_several_at_once_is_never_cut_off() {
    let root = tempfile::tempdir().unwrap();
    let note = root.path().join("n.md");
    let filler = "x".repeat(1_000_000);
    for _ in 0..5 {
        fs::write(&note, format!("[[old]] {filler} end")).unwrap();
        let start = Barrier::new(THREADS);
        thread::scope(|scope| {
            for _ in 0..THREADS {
                scope.spawn(|| {
                    start.wait();
                    rewrite_wikilinks(root.path(), "old", "new").unwrap();
                    let seen = fs::read_to_string(&note).unwrap();
                    assert!(
                        seen == format!("[[new]] {filler} end"),
                        "{} bytes",
                        seen.len()
                    );
                });
            }
        });
        assert_eq!(files(root.path()), 1);
    }
}

/// Whoever has the note open reads the old text to its end. The file itself never changes.
#[cfg(unix)]
#[test]
fn a_save_never_writes_into_the_note_itself() {
    let root = tempfile::tempdir().unwrap();
    let path = VaultPath::new("n.md");
    let note = root.path().join("n.md");
    let kept = tempfile::tempdir().unwrap();
    let before = kept.path().join("before");
    let old = "[[old]] before";
    for change in ["save", "rewrite"] {
        fs::write(&note, old).unwrap();
        // Another name of the same file.
        let _ = fs::remove_file(&before);
        fs::hard_link(&note, &before).unwrap();
        if change == "save" {
            NativeVaultEngine
                .write(root.path(), &path, None, "after")
                .unwrap();
        } else {
            rewrite_wikilinks(root.path(), "old", "new").unwrap();
        }
        assert_ne!(fs::read_to_string(&note).unwrap(), old, "{change}");
        assert_eq!(fs::read_to_string(&before).unwrap(), old, "{change}");
        assert_eq!(files(root.path()), 1);
    }
}

/// Add a line as an editor does: again from the start if somebody else was faster.
fn add_line(root: &Path, path: &VaultPath, line: &str) {
    loop {
        let read = NativeVaultEngine.read(root, path).unwrap();
        let hash = blake3::hash(read.as_bytes()).to_hex().to_string();
        let text = format!("{read}{line}\n");
        match NativeVaultEngine
            .write(root, path, Some(&hash), &text)
            .unwrap()
        {
            WriteResult::Written { .. } => return,
            WriteResult::Conflict { .. } => {}
        }
    }
}

#[test]
fn no_line_is_lost_while_several_save_and_others_rewrite_the_links() {
    const LINES: usize = 100;
    let root = tempfile::tempdir().unwrap();
    let path = VaultPath::new("n.md");
    fs::write(root.path().join("n.md"), "[[a]]\n").unwrap();
    let start = Barrier::new(THREADS + 1);
    thread::scope(|scope| {
        let savers: Vec<_> = (0..THREADS)
            .map(|thread| {
                let (start, path, root) = (&start, &path, root.path());
                scope.spawn(move || {
                    start.wait();
                    for line in 0..LINES {
                        add_line(root, path, &format!("{thread} {line}"));
                    }
                })
            })
            .collect();
        start.wait();
        while savers.iter().any(|saver| !saver.is_finished()) {
            for (old, new) in [("a", "b"), ("b", "a")] {
                rewrite_wikilinks(root.path(), old, new).unwrap();
            }
        }
    });
    let saved = NativeVaultEngine.read(root.path(), &path).unwrap();
    let lines: HashSet<_> = saved.lines().collect();
    let lost: Vec<_> = (0..THREADS)
        .flat_map(|thread| (0..LINES).map(move |line| format!("{thread} {line}")))
        .filter(|line| !lines.contains(line.as_str()))
        .collect();
    assert!(lost.is_empty(), "{} lost: {lost:?}", lost.len());
    assert_eq!(files(root.path()), 1);
}

#[test]
fn of_several_saves_with_the_same_hash_one_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let path = VaultPath::new("n.md");
    let mut hash = blake3::hash(b"").to_hex().to_string();
    fs::write(root.path().join("n.md"), "").unwrap();
    for round in 0..ROUNDS {
        let start = Barrier::new(THREADS);
        let written: Vec<String> = thread::scope(|scope| {
            let savers: Vec<_> = (0..THREADS)
                .map(|thread| {
                    let (start, path, hash, root) = (&start, &path, &hash, root.path());
                    scope.spawn(move || {
                        let text = format!("{round} {thread}");
                        start.wait();
                        match NativeVaultEngine
                            .write(root, path, Some(hash), &text)
                            .unwrap()
                        {
                            WriteResult::Written { hash } => Some(hash),
                            WriteResult::Conflict { .. } => None,
                        }
                    })
                })
                .collect();
            savers
                .into_iter()
                .filter_map(|saver| saver.join().unwrap())
                .collect()
        });
        assert_eq!(written.len(), 1, "round {round}");
        hash = written[0].clone();
    }
}

/// A save that follows a move or a deletion must not bring the note back at the old place.
#[test]
fn a_note_moved_or_deleted_during_a_save_does_not_come_back() {
    let root = tempfile::tempdir().unwrap();
    let path = VaultPath::new("n.md");
    fs::create_dir(root.path().join("folder")).unwrap();
    // Looking at a long text takes a while.
    let old = "x".repeat(200_000);
    let hash = blake3::hash(old.as_bytes()).to_hex().to_string();
    for round in 0..ROUNDS {
        let to = [None, Some("moved.md"), Some("folder/moved.md")][round % 3];
        fs::write(root.path().join("n.md"), &old).unwrap();
        let start = Barrier::new(2);
        thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                NativeVaultEngine
                    .write(root.path(), &path, Some(&hash), "new")
                    .unwrap();
            });
            start.wait();
            // Another moment in each round.
            thread::sleep(Duration::from_micros(10 * (round as u64 / 3)));
            match to {
                None => NativeVaultEngine.delete(root.path(), &path),
                Some(to) => NativeVaultEngine.move_path(root.path(), &path, &to.into()),
            }
            .unwrap();
        });
        assert!(!root.path().join("n.md").exists(), "round {round}");
        if let Some(to) = to {
            fs::remove_file(root.path().join(to)).unwrap();
        }
        assert_eq!(files(root.path()), 1);
        assert_eq!(files(&root.path().join("folder")), 0);
    }
}

#[test]
fn notes_deleted_while_links_are_rewritten_are_not_listed() {
    for _ in 0..10 {
        let root = tempfile::tempdir().unwrap();
        for number in 0..300 {
            fs::write(root.path().join(format!("{number}.md")), "[[old]]").unwrap();
        }
        let start = Barrier::new(2);
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                let notes: Vec<_> = fs::read_dir(root.path()).unwrap().collect();
                start.wait();
                for note in notes {
                    let name = note.unwrap().file_name().into_string().unwrap();
                    NativeVaultEngine
                        .delete(root.path(), &name.as_str().into())
                        .unwrap();
                }
            });
            start.wait();
            rewrite_wikilinks(root.path(), "old", "new").unwrap()
        });
        assert!(result.not_updated.is_empty(), "{:?}", result.not_updated);
        assert_eq!(files(root.path()), 0);
    }
}

/// A folder is renamed again and again while notes are saved and created in it.
#[test]
fn a_folder_renamed_during_a_save_keeps_no_hidden_file() {
    let root = tempfile::tempdir().unwrap();
    let text = "x".repeat(100_000);
    let stop = AtomicBool::new(false);
    let end = Instant::now() + Duration::from_secs(20);
    let mut failed = 0;
    thread::scope(|scope| {
        scope.spawn(|| {
            for number in 0.. {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let to = root.path().join(format!("renamed {}", number % 50));
                let _ = fs::remove_dir_all(&to);
                // There is nothing to rename until the next save.
                let _ = rename_new(&root.path().join("folder"), &to);
            }
        });
        for round in 0.. {
            let saved = if round % 2 == 0 {
                NativeVaultEngine
                    .write(root.path(), &"folder/n.md".into(), None, &text)
                    .map(drop)
            } else {
                create_note(root.path(), &"folder/new.md".into(), &text).map(drop)
            };
            match saved {
                Ok(()) => {}
                Err(NotesmithError::FolderGone { .. }) => failed += 1,
                Err(error) => {
                    stop.store(true, Ordering::Relaxed);
                    panic!("{error}");
                }
            }
            if failed == 30 || Instant::now() > end {
                break;
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    assert!(failed > 0, "no folder was renamed at the right moment");
    for folder in fs::read_dir(root.path()).unwrap() {
        for file in fs::read_dir(folder.unwrap().path()).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            assert!(!name.starts_with('.'), "{name}");
        }
    }
}

/// Somebody saves the note again and again while it is moved: only the expected text moves.
#[test]
fn a_text_saved_during_a_move_is_not_moved_unseen() {
    let root = tempfile::tempdir().unwrap();
    let (from, to) = (VaultPath::new("n.md"), VaultPath::new("to.md"));
    let (old, new) = ("o".repeat(200_000), "n".repeat(200_000));
    let hash = blake3::hash(old.as_bytes()).to_hex().to_string();
    for round in 0..ROUNDS {
        fs::write(root.path().join("n.md"), &old).unwrap();
        fs::write(root.path().join("to.md"), "in the way").unwrap();
        let start = Barrier::new(2);
        let moved = thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                NativeVaultEngine
                    .write(root.path(), &from, None, &new)
                    .unwrap();
            });
            start.wait();
            thread::sleep(Duration::from_micros(10 * round as u64));
            NativeVaultEngine
                .move_unchanged(root.path(), &from, &to, &hash, true)
                .unwrap()
        });
        let there = fs::read_to_string(root.path().join("to.md")).unwrap();
        match moved {
            WriteResult::Written { .. } => assert!(there == old, "round {round}: {there:.9}"),
            WriteResult::Conflict { .. } => assert_eq!(there, "in the way", "round {round}"),
        }
        assert!(fs::read_to_string(root.path().join("n.md")).is_ok_and(|text| text == new));
    }
}

#[cfg(unix)]
#[test]
fn a_save_keeps_who_may_read_and_write_a_note() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let note = root.path().join("n.md");
    fs::write(&note, "old").unwrap();
    for mode in [0o600, 0o666, 0o644, 0o444] {
        fs::set_permissions(&note, fs::Permissions::from_mode(mode)).unwrap();
        NativeVaultEngine
            .write(root.path(), &"n.md".into(), None, "new")
            .unwrap();
        let saved = fs::metadata(&note).unwrap().permissions().mode() & 0o777;
        assert_eq!(format!("{saved:o}"), format!("{mode:o}"));
    }
}
