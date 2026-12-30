//! The first start with an index of another version, such as from before the tasks of the tree (#325), and the way back.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use notesmith_config::PeriodicConfig;
use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::{InUse, VaultCache, WaitBudget, versions};
use notesmith_vault::parse_note;
use rusqlite::Connection;

const NOTE: &str = "---\na: b\n---\n- [ ] one\n1. [ ] two\n- [ ] - [ ] three\n";

fn note(path: &str) -> Note {
    parse_note(&VaultName::new("work"), &VaultPath::new(path), NOTE)
}

/// Opens it as the daemon does, and fills it.
fn start(cache: &Path, vault: &Path) -> VaultCache {
    let opened = VaultCache::open_or_repair(cache, vault, &mut WaitBudget::default()).unwrap();
    let budget = &mut WaitBudget::default();
    opened
        .first_reindex(
            "work",
            &[note("a.md"), note("b.md")],
            &PeriodicConfig::default(),
            budget,
            &|| Ok(()),
        )
        .unwrap();
    opened
}

/// The line, id and text of each task.
fn tasks(cache: &Path) -> Vec<(i64, i64, String)> {
    let conn = Connection::open(cache).unwrap();
    let mut select = conn
        .prepare("SELECT line_number, id, text FROM tasks ORDER BY note_path, rowid")
        .unwrap();
    let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

/// What another version leaves behind. The tables of 6 have the same columns.
fn as_version(cache: &Path, version: &str) {
    let conn = Connection::open(cache).unwrap();
    conn.execute_batch(&format!(
        "UPDATE _meta SET value = '{version}' WHERE key = 'schema_version';
         DELETE FROM tasks; DELETE FROM task_fields;
         INSERT INTO tasks (vault_name, id, note_path, line_number, text, raw_markdown)
         VALUES ('work', 7, 'a.md', 1, 'old', '- [ ] old'), ('gone', 8, 'c.md', 1, 'old', '- [ ] old');"
    ))
    .unwrap();
}

#[test]
fn old_tasks_are_replaced_by_those_of_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache.sqlite");
    drop(start(&cache, dir.path()));
    let expected = tasks(&cache);
    let of_a: Vec<_> = expected[..4]
        .iter()
        .map(|it| (it.0, it.2.as_str()))
        .collect();
    assert_eq!(of_a, [(4, "one"), (5, "two"), (6, ""), (6, "three")]);
    let mut ids: Vec<_> = expected.iter().map(|it| it.1).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 8);

    // From an older version, and from a newer one, on the way back to this.
    for version in ["6", "7", "99"] {
        as_version(&cache, version);
        assert_eq!(tasks(&cache).len(), 2);
        drop(start(&cache, dir.path()));
        assert_eq!(tasks(&cache), expected);
    }
}

/// A folder of a cache with the file of version 6, and the path for this version.
fn beside_older() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    // The folder for temporary files can be behind a link.
    let folder = dir.path().canonicalize().unwrap();
    let cache = folder.join(versions::cache_file_name());
    let older = folder.join("cache.sqlite");
    drop(start(&older, dir.path()));
    as_version(&older, "6");
    (dir, cache, older)
}

fn known_before(cache: &VaultCache, vault: &str) -> Option<PathBuf> {
    let before = versions::before(cache, vault, &mut WaitBudget::default()).unwrap();
    before.map(|it| it.cache_path().to_path_buf())
}

#[test]
fn an_older_version_is_asked_until_all_notes_are_in_the_new_file() {
    let (dir, cache, older) = beside_older();
    let open =
        || VaultCache::open_or_repair(&cache, dir.path(), &mut WaitBudget::default()).unwrap();
    assert_eq!(known_before(&open(), "work"), Some(older.clone()));
    assert_eq!(known_before(&open(), "other"), None);

    // Half of the notes were written and never committed.
    let conn = Connection::open(&cache).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO notes (vault_name, path, mtime_unix, content_hash) VALUES ('work', 'a.md', 1, 'a');").unwrap();
    drop(conn);
    assert_eq!(known_before(&open(), "work"), Some(older.clone()));
    // And a single note, as when one is saved, is not all of them.
    open().update_note("work", &note("a.md")).unwrap();
    assert_eq!(known_before(&open(), "work"), Some(older.clone()));

    let filled = start(&cache, dir.path());
    assert!(filled.is_filled("work").unwrap());
    assert!(!filled.is_filled("other").unwrap());
    assert_eq!(known_before(&filled, "work"), None);
    // The old one is as it was, for the way back.
    assert_eq!(tasks(&older).len(), 2);
    assert_eq!(tasks(&cache).len(), 8);
}

#[test]
fn a_log_that_a_crash_left_belongs_to_the_older_version() {
    let (dir, cache, older) = beside_older();
    // The notes are only in the log.
    let conn = Connection::open(&older).unwrap();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); DELETE FROM notes; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA wal_autocheckpoint = 0; INSERT INTO notes (vault_name, path, mtime_unix, content_hash) VALUES ('work', 'a.md', 1, 'a');").unwrap();
    let copy = older.with_file_name("copy");
    std::fs::create_dir(&copy).unwrap();
    for suffix in ["", "-wal"] {
        let name = format!("cache.sqlite{suffix}");
        std::fs::copy(dir.path().join(&name), copy.join(&name)).unwrap();
    }
    let ours = copy.join(cache.file_name().unwrap());
    let opened = VaultCache::open(&ours).unwrap();
    assert_eq!(
        known_before(&opened, "work"),
        Some(copy.join("cache.sqlite"))
    );
    versions::remove_older(&ours);
    let names = std::fs::read_dir(&copy).unwrap().map(|it| it.unwrap());
    let mut names: Vec<_> = names
        .map(|it| it.file_name().into_string().unwrap())
        .filter(|name| name.starts_with("cache.sqlite"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["cache.sqlite.lock"]);
}

#[test]
fn a_locked_older_version_is_waited_for_and_a_damaged_one_is_not() {
    let (dir, cache, older) = beside_older();
    let opened = VaultCache::open(&cache).unwrap();
    let conn = Connection::open(&older).unwrap();
    conn.execute_batch("PRAGMA journal_mode = DELETE; BEGIN EXCLUSIVE;")
        .unwrap();
    let short = &mut WaitBudget::new(Duration::from_millis(100));
    let Err(error) = versions::before(&opened, "work", short) else {
        panic!("it is locked");
    };
    assert!(InUse::caused(&error), "{error:#}");
    drop(conn);

    std::fs::write(
        &older,
        "no database, but long enough to be looked at".repeat(200),
    )
    .unwrap();
    assert_eq!(known_before(&opened, "work"), None);
    drop(start(&cache, dir.path()));
    versions::remove_older(&cache);
    assert!(older.exists());
}

/// Each file below the folder, with what is in it.
fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let entries = std::fs::read_dir(folder).unwrap().map(|it| it.unwrap());
    let read = |path: PathBuf| (path.clone(), std::fs::read(&path).unwrap_or_default());
    entries.map(|it| read(it.path())).collect()
}

#[test]
fn a_damaged_older_version_stays_as_somebody_can_have_it_open() {
    type Damage = fn(&mut Vec<u8>);
    let damages: [(&str, Damage); 5] = [
        ("the start", |it| it[..100].fill(b'x')),
        ("the version of the log", |it| it[18..20].fill(1)),
        ("the first page", |it| it[100..4096].fill(b'x')),
        ("cut off", |it| it.truncate(5000)),
        ("empty", |it| it.clear()),
    ];
    for (name, damage) in damages {
        for is_logged in [false, true] {
            let (_dir, cache, older) = beside_older();
            let in_use = Connection::open(&older).unwrap();
            in_use
                .execute_batch("CREATE TABLE it (it); PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
            if is_logged {
                in_use.execute_batch("INSERT INTO it VALUES (1);").unwrap();
            }
            let mut bytes = std::fs::read(&older).unwrap();
            damage(&mut bytes);
            // Into the same file, so the connection sees it.
            std::fs::write(&older, &bytes).unwrap();
            let folder = older.parent().unwrap();
            let log = folder.join("cache.sqlite-wal");
            let was = files(folder);
            let was = (was[&older].clone(), was[&log].clone());

            // Some can still be read.
            known_before(&VaultCache::open(&cache).unwrap(), "work");
            drop(start(&cache, folder));
            versions::remove_older(&cache);
            let is = files(folder);
            assert!(is.contains_key(&older) && is.contains_key(&log), "{name}");
            assert!(
                (is[&older].clone(), is[&log].clone()) == was,
                "{name}, {is_logged}"
            );
            drop(in_use);
        }
    }
}

#[cfg(unix)]
#[test]
fn nothing_outside_of_the_folder_is_touched() {
    use std::os::unix::fs::symlink;

    let (from, _, theirs) = beside_older();
    let conn = Connection::open(&theirs).unwrap();
    conn.execute_batch("PRAGMA wal_autocheckpoint = 0; CREATE TABLE theirs (it);")
        .unwrap();
    for suffix in ["", "-wal", "-shm", "-journal", ".lock"] {
        for is_there in [true, false] {
            let (dir, cache, older) = beside_older();
            drop(start(&cache, dir.path()));
            // With a log, as after a crash.
            let outside = tempfile::tempdir().unwrap();
            for suffix in ["", "-wal", "-shm"] {
                let name = format!("cache.sqlite{suffix}");
                std::fs::copy(from.path().join(&name), outside.path().join(&name)).unwrap();
            }
            let name = format!("cache.sqlite{suffix}");
            let target = outside.path().join(&name);
            match is_there {
                true => drop(
                    std::fs::OpenOptions::new()
                        .append(true)
                        .create(true)
                        .open(&target),
                ),
                false => drop(std::fs::remove_file(&target)),
            }
            let link = older.with_file_name(&name);
            let _ = std::fs::remove_file(&link);
            symlink(&target, &link).unwrap();
            let was = files(outside.path());
            assert_eq!(was.contains_key(&target), is_there);

            // As at the first start, and as at the next.
            let empty = dir.path().join("new");
            std::fs::create_dir(&empty).unwrap();
            let opened = VaultCache::open(&empty.join(cache.file_name().unwrap())).unwrap();
            symlink(&link, empty.join(&name)).unwrap();
            if !suffix.is_empty() {
                std::fs::copy(&older, empty.join("cache.sqlite")).unwrap();
            }
            assert_eq!(known_before(&opened, "work"), None);
            versions::remove_older(&cache);
            assert!(files(outside.path()) == was, "{name}, {is_there}");
            assert!(link.is_symlink() && older.symlink_metadata().is_ok());
        }
    }
}

#[cfg(unix)]
#[test]
fn the_folder_can_be_behind_a_link() {
    let (dir, cache, older) = beside_older();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path(), &link).unwrap();
    let cache = link.join(cache.file_name().unwrap());
    let opened = VaultCache::open(&cache).unwrap();
    assert_eq!(known_before(&opened, "work"), Some(older.clone()));
    versions::remove_older(&cache);
    assert!(!older.exists());
}

#[test]
fn only_older_files_that_nobody_uses_are_deleted() {
    let (dir, cache, older) = beside_older();
    let newer = dir.path().join("cache-v1000.sqlite");
    drop(start(&newer, dir.path()));
    // Another program has it open, and does nothing.
    let in_use = Connection::open(&older).unwrap();
    in_use
        .query_row("SELECT COUNT(*) FROM notes", [], |_| Ok(()))
        .unwrap();
    versions::remove_older(&cache);
    assert!(older.exists());
    drop(in_use);
    versions::remove_older(&cache);
    assert!(!older.exists());
    // The way back from a newer version.
    assert!(newer.exists());
    let opened = VaultCache::open(&cache).unwrap();
    assert_eq!(known_before(&opened, "work"), Some(newer));
}
