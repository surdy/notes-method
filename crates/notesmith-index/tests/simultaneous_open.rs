//! Several processes open one cache at the same moment, as two daemons do that start
//! together: the lock file that keeps one of them out is written much later.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use notesmith_config::PeriodicConfig;
use notesmith_core::{Note, VaultName};
use notesmith_index::{SearchIndex, VaultCache, WaitBudget};
use rusqlite::Connection;

const OPENERS: usize = 8;
const ROUNDS: usize = 3;
const NOTES: i64 = 5;

/// Set for the processes that open the cache: the folder of the round, and a number.
const FOLDER: &str = "NOTESMITH_TEST_OPENER_FOLDER";
const NUMBER: &str = "NOTESMITH_TEST_OPENER_NUMBER";

fn cache_path(folder: &Path) -> PathBuf {
    folder.join("cache/cache.sqlite")
}

/// Far more than needed. A machine that is busy with other things can stall for a minute, and
/// that is not what these tests are about.
const PATIENCE: Duration = Duration::from_secs(300);

/// One test at a time: each of them keeps several processors busy.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Tells the other openers of a round when one of them fails, so that they do not wait for it.
struct TellFailure(PathBuf);

impl Drop for TellFailure {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = fs::write(self.0.join("failed"), "");
        }
    }
}

fn wait_for(folder: &Path, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(!folder.join("failed").exists(), "another opener failed");
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// Not a test of its own: the other tests start this binary again to run it.
#[test]
fn opener() {
    let Some(folder) = std::env::var_os(FOLDER).map(PathBuf::from) else {
        return;
    };
    let _tell_failure = TellFailure(folder.clone());
    let number = std::env::var(NUMBER).unwrap();
    let notes: Vec<_> = (0..NOTES).map(note).collect();
    fs::write(folder.join(format!("ready-{number}")), "").unwrap();
    wait_for(&folder, "the start", || folder.join("go").exists());

    let mut budget = WaitBudget::new(PATIENCE);
    let cache =
        VaultCache::open_or_repair(&cache_path(&folder), &folder.join("vault"), &mut budget)
            .unwrap();
    cache
        .first_reindex(
            "work",
            &notes,
            &PeriodicConfig::default(),
            &mut budget,
            &|| Ok(()),
        )
        .unwrap();

    let search_index = SearchIndex::open(&folder.join("cache/tantivy")).unwrap();
    search_index
        .first_reindex("work", &notes, &mut budget, &|| Ok(()))
        .unwrap();

    // Stay until everyone is done, and only then write: this is lost if another opener
    // replaced the cache in the meantime.
    fs::write(folder.join(format!("indexed-{number}")), "").unwrap();
    wait_for(&folder, "the other openers", || {
        (0..OPENERS).all(|other| folder.join(format!("indexed-{other}")).exists())
    });
    let conn = cache.connection();
    conn.busy_timeout(PATIENCE).unwrap();
    conn.execute(
        "INSERT INTO _meta (key, value) VALUES (?1, '')",
        [format!("opener-{number}")],
    )
    .unwrap();
}

fn note(index: i64) -> Note {
    Note {
        vault: VaultName::new("work"),
        path: format!("note-{index}.md").as_str().into(),
        frontmatter: None,
        raw_frontmatter: None,
        body: "text ".repeat(100),
        tasks: Vec::new(),
        links: Vec::new(),
        inline_fields: Vec::new(),
        blocks: Vec::new(),
        hash: format!("hash-{index}"),
        text_tags: Vec::new(),
        tasks_unknown: None,
        links_unknown: None,
        properties_unknown: None,
        property_links: Vec::new(),
        property_tags: Vec::new(),
    }
}

/// Have several processes open what `prepare` left at the path of the cache. Every one of
/// them must succeed and end up with the same, complete cache.
fn open_at_once(prepare: impl Fn(&Path), expected_corrupt_copies: usize) {
    let _alone = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for round in 0..ROUNDS {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path();
        let path = cache_path(folder);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::create_dir_all(folder.join("vault/.notesmith")).unwrap();
        fs::write(
            folder.join("vault/.notesmith/views.sql"),
            "CREATE OR REPLACE VIEW my_notes AS SELECT path FROM notes;",
        )
        .unwrap();
        prepare(&path);

        let openers: Vec<_> = (0..OPENERS)
            .map(|number| {
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "opener", "--nocapture"])
                    .env(FOLDER, folder)
                    .env(NUMBER, number.to_string())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        wait_for(folder, "the openers to start", || {
            (0..OPENERS).all(|number| folder.join(format!("ready-{number}")).exists())
        });
        fs::write(folder.join("go"), "").unwrap();
        for opener in openers {
            let output = opener.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "round {round}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let corrupt_copies = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("cache.sqlite.corrupt."))
            .count();
        assert_eq!(corrupt_copies, expected_corrupt_copies, "round {round}");

        let search_index = SearchIndex::open(&folder.join("cache/tantivy")).unwrap();
        let found = search_index.search("text", 100).unwrap().len();
        assert_eq!(found as i64, NOTES, "round {round}");

        let cache = VaultCache::open(&path).unwrap();
        assert!(cache.check_integrity().unwrap(), "round {round}");
        let count = |sql: &str| -> i64 {
            cache
                .connection()
                .query_row(sql, [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(count("SELECT count(*) FROM my_notes"), NOTES);
        assert_eq!(
            count("SELECT count(*) FROM _meta WHERE key LIKE 'opener-%'"),
            OPENERS as i64,
            "round {round}: an opener was left with a cache that is no longer in place"
        );
    }
}

#[test]
fn several_processes_create_the_cache() {
    open_at_once(|_| {}, 0);
}

#[test]
fn several_processes_open_a_healthy_cache() {
    open_at_once(
        |path| {
            VaultCache::open(path).unwrap();
        },
        0,
    );
}

#[test]
fn several_processes_migrate_an_old_cache() {
    open_at_once(
        |path| {
            VaultCache::open(path).unwrap();
            Connection::open(path)
                .unwrap()
                .execute_batch(
                    "UPDATE _meta SET value = '4' WHERE key = 'schema_version';
                     DROP TABLE tasks;
                     CREATE TABLE tasks (id INTEGER);",
                )
                .unwrap();
        },
        0,
    );
}

#[test]
fn several_processes_replace_a_corrupt_cache_once() {
    open_at_once(|path| fs::write(path, "not a sqlite database").unwrap(), 1);
}
