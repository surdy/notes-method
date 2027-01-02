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
use notesmith_vault::{
    Known, NativeVaultEngine, change_file, create_note, delete_unchanged, rename_new, update_links,
};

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

/// The daemon and the desktop app are two processes, which change the same files.
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[test]
fn two_processes_do_not_undo_each_others_saves() {
    const OTHER: &str = "NOTESMITH_TEST_OTHER_PROCESS";
    const LINES: usize = 1500;

    /// Read the note, add a line and save it, again if somebody else saved it meanwhile.
    fn add_lines(line: &str, save: impl Fn(&str, &str) -> bool, note: &Path) {
        for _ in 0..LINES {
            loop {
                let old = fs::read_to_string(note).unwrap();
                if save(&old, &format!("{old}{line}\n")) {
                    break;
                }
            }
        }
    }

    if let Some(root) = std::env::var_os(OTHER) {
        let root = Path::new(&root);
        fs::write(root.join("ready"), "").unwrap();
        let save = |old: &str, new: &str| {
            let hash = blake3::hash(old.as_bytes()).to_hex();
            let result = NativeVaultEngine.write(root, &"n.md".into(), Some(&hash), new);
            matches!(result.unwrap(), WriteResult::Written { .. })
        };
        return add_lines("daemon", save, &root.join("n.md"));
    }

    let root = tempfile::tempdir().unwrap();
    let note = root.path().join("n.md");
    fs::write(&note, "").unwrap();
    let mut other = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "two_processes_do_not_undo_each_others_saves"])
        .env(OTHER, root.path())
        .spawn()
        .unwrap();
    while !root.path().join("ready").exists() {
        assert!(other.try_wait().unwrap().is_none(), "the other one failed");
        thread::sleep(Duration::from_millis(1));
    }
    let save = |old: &str, new: &str| {
        let is_same = |now: Option<&[u8]>| now == Some(old.as_bytes());
        change_file(&note, new.as_bytes(), is_same).unwrap()
    };
    add_lines("app", save, &note);
    assert!(other.wait().unwrap().success());
    let saved = fs::read_to_string(&note).unwrap();
    for line in ["app", "daemon"] {
        let count = saved.lines().filter(|saved| *saved == line).count();
        assert_eq!(count, LINES, "lines of the {line}");
    }
}

/// As if the computer was turned off while many notes get a new link.
#[test]
fn no_note_is_cut_off_if_the_program_ends_while_links_are_rewritten() {
    const VAULT: &str = "NOTESMITH_TEST_VAULT_TO_REWRITE";
    const NOTES: usize = 1000;
    if let Some(root) = std::env::var_os(VAULT) {
        update_links(Path::new(&root), &[("old.md", "new.md")], &Known::default()).unwrap();
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let filler = "x".repeat(20_000);
    let path = |number: usize| root.path().join(format!("{number:04}.md"));
    for number in 0..NOTES {
        fs::write(path(number), format!("[[old]] {filler} end")).unwrap();
    }
    let is_new = |number: usize| {
        let text = fs::read_to_string(path(number)).unwrap();
        let is_new = text == format!("[[new]] {filler} end");
        assert!(is_new || text == format!("[[old]] {filler} end"));
        is_new
    };
    let mut other = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "no_note_is_cut_off_if_the_program_ends_while_links_are_rewritten",
        ])
        .env(VAULT, root.path())
        .spawn()
        .unwrap();
    while !is_new(5) {
        assert!(other.try_wait().unwrap().is_none(), "the other one failed");
    }
    other.kill().unwrap();
    other.wait().unwrap();
    let count = (0..NOTES).filter(|number| is_new(*number)).count();
    assert!((6..NOTES).contains(&count), "{count} are new");
    // The next rename finds the notes as they are.
    update_links(root.path(), &[("old.md", "new.md")], &Known::default()).unwrap();
    assert!((0..NOTES).all(is_new));
}

/// The new one is not the note to which the links led.
#[test]
fn a_note_that_is_saved_at_the_old_path_of_a_moved_one_does_not_get_its_links() {
    let cases = [
        (&[("a/Note.md", "a/Z.md")][..], "a/Note", "a/Z"),
        (&[("a/Note.md", "b/Note.md")], "a/Note", "b/Note"),
        (&[("a", "b")], "a/Note", "b/Note"),
        // The note of a folder has another name too, and its old one is free at both places.
        (&[("a/a.md", "b/b.md"), ("a", "b")], "a/a", "b/b"),
        (&[("a/a.md", "b/b.md"), ("a", "b")], "a/Note", "b/Note"),
    ];
    for (moved, from, to) in cases {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let links = |to: &str| format!("---\nup: '[[{to}]]'\n---\n[[{to}]] [x]({to}.md)\n");
        fs::write(root.join("n.md"), links(from)).unwrap();
        // As after the move, and then somebody saves new ones.
        for (from, to) in moved.iter().filter(|(_, to)| to.ends_with(".md")) {
            for path in [to, from] {
                fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
                fs::write(root.join(path), "").unwrap();
            }
        }
        for path in [from, to, "b/a"] {
            let path = root.join(format!("{path}.md"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let result = update_links(root, moved, &Known::default()).unwrap();
        assert_eq!(result.not_updated, [""; 0], "{moved:?}");
        let text = fs::read_to_string(root.join("n.md")).unwrap();
        assert_eq!(text, links(to), "{moved:?}");
    }
}

#[test]
fn a_note_is_saved_or_deleted_but_not_both() {
    let root = tempfile::tempdir().unwrap();
    let path = VaultPath::new("n.md");
    let hash = blake3::hash(b"old").to_hex();
    let mut deletions = 0;
    for _ in 0..ROUNDS {
        fs::write(root.path().join("n.md"), "old").unwrap();
        let start = Barrier::new(2);
        let (saved, deleted) = thread::scope(|scope| {
            let save = scope.spawn(|| {
                start.wait();
                let result = NativeVaultEngine.write(root.path(), &path, Some(&hash), "new");
                matches!(result.unwrap(), WriteResult::Written { .. })
            });
            start.wait();
            let deleted = delete_unchanged(root.path(), &path, &hash).unwrap();
            (save.join().unwrap(), deleted)
        });
        assert_ne!(saved, deleted);
        assert_eq!(root.path().join("n.md").exists(), saved);
        deletions += usize::from(deleted);
    }
    println!("{deletions} of {ROUNDS} were deleted");

    let _ = fs::remove_file(root.path().join("n.md"));
    assert!(!delete_unchanged(root.path(), &path, &hash).unwrap());
    let gone = delete_unchanged(root.path(), &path, "").unwrap_err();
    assert!(matches!(gone, NotesmithError::NoteNotFound { .. }));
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
                    update_links(root.path(), &[("old.md", "new.md")], &Known::default()).unwrap();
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
            update_links(root.path(), &[("old.md", "new.md")], &Known::default()).unwrap();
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
            for (old, new) in [("a.md", "b.md"), ("b.md", "a.md")] {
                update_links(root.path(), &[(old, new)], &Known::default()).unwrap();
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
            update_links(root.path(), &[("old.md", "new.md")], &Known::default()).unwrap()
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

/// Somebody saves the note while it is moved and changed: only the expected text is.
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
        let (moved, saved) = thread::scope(|scope| {
            let saver = scope.spawn(|| {
                start.wait();
                NativeVaultEngine
                    .write(root.path(), &from, Some(&hash), &new)
                    .unwrap()
            });
            start.wait();
            thread::sleep(Duration::from_micros(5 * round as u64));
            let moved = NativeVaultEngine
                .move_changed(root.path(), &from, &to, &hash, "changed", true)
                .unwrap();
            (moved, saver.join().unwrap())
        });
        // One of the two is told that it came too late.
        let is_moved = matches!(moved, WriteResult::Written { .. });
        assert_ne!(is_moved, matches!(saved, WriteResult::Written { .. }));
        let text = |name| fs::read_to_string(root.path().join(name)).ok();
        if is_moved {
            assert_eq!(
                (text("n.md"), text("to.md").unwrap().as_str()),
                (None, "changed")
            );
            assert_eq!(files(root.path()), 1);
        } else {
            assert!(text("n.md").unwrap() == new);
            assert_eq!(text("to.md").unwrap(), "in the way");
            assert_eq!(files(root.path()), 2);
        }
    }
}

/// Whoever reads without the lock, and a crash, may find the old text at the new place, but never
/// the new text at the old one: a rule may not match that any more.
#[test]
fn a_moved_note_is_never_changed_at_its_old_place() {
    let root = tempfile::tempdir().unwrap();
    let hash = blake3::hash(b"old").to_hex().to_string();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let reader = scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                if let Ok(text) = fs::read_to_string(root.path().join("n.md"))
                    && text == "changed"
                {
                    return false;
                }
            }
            true
        });
        for _ in 0..ROUNDS {
            fs::rename(write_beside(root.path()), root.path().join("n.md")).unwrap();
            NativeVaultEngine
                .move_changed(
                    root.path(),
                    &"n.md".into(),
                    &"to.md".into(),
                    &hash,
                    "changed",
                    true,
                )
                .unwrap();
        }
        stop.store(true, Ordering::Relaxed);
        assert!(reader.join().unwrap(), "changed before it was moved");
    });
}

fn write_beside(root: &Path) -> std::path::PathBuf {
    let path = root.join("start");
    fs::write(&path, "old").unwrap();
    path
}

#[cfg(unix)]
mod modes {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn set(note: &Path, mode: u32) {
        fs::set_permissions(note, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(note: &Path) -> String {
        let mode = fs::metadata(note).unwrap().permissions().mode() & 0o777;
        format!("{mode:o}")
    }

    #[test]
    fn a_save_and_a_move_keep_who_may_read_and_write_a_note() {
        let root = tempfile::tempdir().unwrap();
        let (note, moved) = (root.path().join("n.md"), root.path().join("moved.md"));
        let hash = blake3::hash(b"new").to_hex().to_string();
        for wanted in [0o600, 0o666, 0o644] {
            fs::write(&note, "old").unwrap();
            fs::write(&moved, "in the way").unwrap();
            set(&note, wanted);
            NativeVaultEngine
                .write(root.path(), &"n.md".into(), None, "new")
                .unwrap();
            assert_eq!(mode(&note), format!("{wanted:o}"));
            NativeVaultEngine
                .move_changed(
                    root.path(),
                    &"n.md".into(),
                    &"moved.md".into(),
                    &hash,
                    "x",
                    true,
                )
                .unwrap();
            assert_eq!(mode(&moved), format!("{wanted:o}"));
        }
    }

    #[test]
    fn the_text_of_a_read_only_note_is_not_changed() {
        let root = tempfile::tempdir().unwrap();
        let (note, other) = (root.path().join("n.md"), root.path().join("other.md"));
        let hash = blake3::hash(b"text").to_hex().to_string();
        let (path, to) = (VaultPath::new("n.md"), VaultPath::new("other.md"));
        for read_only in [&note, &other] {
            for file in [&note, &other] {
                let _ = fs::remove_file(file);
                fs::write(file, "text").unwrap();
            }
            set(read_only, 0o444);
            let name = read_only.file_name().unwrap().to_str().unwrap();
            let engine = NativeVaultEngine;
            for result in [
                engine.write(root.path(), &name.into(), None, "new"),
                engine.write(root.path(), &name.into(), Some(&hash), "new"),
                engine.move_changed(root.path(), &path, &to, &hash, "new", true),
            ] {
                let error = result.unwrap_err();
                assert!(
                    matches!(&error, NotesmithError::ReadOnly { path } if path.as_str() == name),
                    "{error}"
                );
            }
            for file in [&note, &other] {
                assert_eq!(fs::read_to_string(file).unwrap(), "text");
            }
            assert_eq!(mode(read_only), "444");
            assert_eq!(files(root.path()), 2);
        }
    }
}

/// `/dev/shm` is in memory, and the folder for temporary files mostly is not.
#[cfg(target_os = "linux")]
#[test]
fn a_move_to_another_file_system_says_why_it_fails() {
    use std::os::unix::fs::MetadataExt;

    let Ok(elsewhere) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let device = |path: &Path| fs::metadata(path).unwrap().dev();
    if device(elsewhere.path()) == device(root.path()) {
        return;
    }
    std::os::unix::fs::symlink(elsewhere.path(), root.path().join("linked")).unwrap();
    fs::write(root.path().join("n.md"), "text").unwrap();
    fs::write(elsewhere.path().join("taken.md"), "in the way").unwrap();
    let hash = blake3::hash(b"text").to_hex().to_string();
    let (from, engine) = (VaultPath::new("n.md"), NativeVaultEngine);
    for to in ["linked/n.md", "linked/taken.md"] {
        let to = VaultPath::new(to);
        let mut errors = vec![
            engine
                .move_changed(root.path(), &from, &to, &hash, "new", true)
                .unwrap_err(),
        ];
        if to.as_str() == "linked/n.md" {
            errors.push(engine.move_path(root.path(), &from, &to).unwrap_err());
        }
        for error in errors {
            let error = error.to_string();
            assert!(error.contains("another disk or file system"), "{error}");
            assert!(!error.contains("os error"), "{error}");
        }
    }
    assert_eq!(
        fs::read_to_string(root.path().join("n.md")).unwrap(),
        "text"
    );
    assert_eq!(files(elsewhere.path()), 1);
    let there = fs::read_to_string(elsewhere.path().join("taken.md")).unwrap();
    assert_eq!(there, "in the way");
}
