//! The first start with an index from before the tasks of the tree (#325), and the way back.

use std::path::Path;

use notesmith_config::PeriodicConfig;
use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::{VaultCache, WaitBudget};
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
    for version in ["6", "8"] {
        as_version(&cache, version);
        assert_eq!(tasks(&cache).len(), 2);
        drop(start(&cache, dir.path()));
        assert_eq!(tasks(&cache), expected);
    }
}

/// The tables are emptied and filled in two steps. Whoever dies in between leaves an empty index, and that is filled at the next start.
#[test]
fn a_first_start_that_is_interrupted_is_done_again() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache.sqlite");
    drop(start(&cache, dir.path()));
    let expected = tasks(&cache);
    as_version(&cache, "6");

    let budget = &mut WaitBudget::default();
    drop(VaultCache::open_or_repair(&cache, dir.path(), budget).unwrap());
    // Half of the notes were written and never committed.
    let conn = Connection::open(&cache).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO tasks (vault_name, id, note_path, line_number, text) VALUES ('work', 1, 'a.md', 1, 'half');").unwrap();
    drop(conn);
    assert!(tasks(&cache).is_empty());

    drop(start(&cache, dir.path()));
    assert_eq!(tasks(&cache), expected);
}
