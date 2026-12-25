//! Several requests save notes at the same moment, each through an engine of its own.

use std::{fs, path::Path, sync::Barrier, thread};

use notesmith_core::{VaultEngine, VaultPath};
use notesmith_vault::{NativeVaultEngine, rewrite_wikilinks};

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
