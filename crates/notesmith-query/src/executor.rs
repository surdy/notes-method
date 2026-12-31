//! Runs the SQL that a user, an agent or a template wrote.
//!
//! SQLite cannot be stopped at every moment, so nothing in the daemon depends on its end, and
//! what one query can still take is bounded: see [`Limits`], [`MEMORY`] and [`SQLITE_LIMITS`].

use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use notesmith_index::{VaultCache, with_budget};
use rusqlite::{Connection, ErrorCode, OpenFlags, limits::Limit, types::ValueRef};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::{DEFAULT_MAX_ROWS, functions::replace_functions};

/// How many queries may run at once in this process, those that ran out of time and have not
/// ended yet included. Each can use one core and [`MEMORY`].
const MAX_RUNNING: usize = 4;

/// How many may wait until another ends, and for how long. A page with many queries sends them
/// all at once.
const MAX_WAITING: usize = 60;
const MAX_WAIT: Duration = Duration::from_secs(5);
static SLOTS: Slots = Slots::new();

/// How long after its time a query may still say itself why it ended.
const GRACE: Duration = Duration::from_millis(500);

/// What SQLite may hold for one query at a time, in bytes.
const MEMORY: usize = 256 * 1024 * 1024;

/// After how many of its steps SQLite looks at the time, but only where the statement jumps, as
/// at the end of a loop. Between two jumps, a query out of time ends at the next step that needs
/// memory (see `with_budget`), or in a function of `functions.rs`. Other steps, such as
/// comparing two texts, go on: there are at most as many as [`SQLITE_LIMITS`] allows for the
/// whole statement, and each goes once through a text of at most [`MAX_LENGTH`].
const STEPS_BETWEEN_CHECKS: i32 = 100;

/// The longest text or blob, in bytes, that a query may read or make. A line of a note can have
/// a picture inside it. As much as an answer may have.
const MAX_LENGTH: i32 = MAX_ANSWER as i32;
const MAX_ANSWER: usize = 32 * 1024 * 1024;

const SQLITE_LIMITS: [(Limit, i32); 8] = [
    (Limit::SQLITE_LIMIT_LENGTH, MAX_LENGTH),
    (Limit::SQLITE_LIMIT_SQL_LENGTH, 100_000),
    // Steps of the statement, the views in it included. SQLite doubles its space for them, so it
    // is full at 21,504.
    (Limit::SQLITE_LIMIT_VDBE_OP, 25_000),
    (Limit::SQLITE_LIMIT_EXPR_DEPTH, 500),
    (Limit::SQLITE_LIMIT_FUNCTION_ARG, 100),
    (Limit::SQLITE_LIMIT_COLUMN, 200),
    (Limit::SQLITE_LIMIT_ATTACHED, 0),
    // A thread of SQLite's own would have no budget.
    (Limit::SQLITE_LIMIT_WORKER_THREADS, 0),
];

/// What a value of an answer takes in memory besides its text.
const VALUE_BYTES: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<JsonValue>>,
    pub row_count: usize,
    /// Whether there are more rows than `rows` holds.
    #[serde(default)]
    pub truncated: bool,
}

/// How much one query may take.
struct Limits {
    time: Duration,
    rows: usize,
    /// Of the values of all rows together.
    bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(10),
            rows: DEFAULT_MAX_ROWS,
            bytes: MAX_ANSWER,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("Query execution failed: {0}")]
    ExecutionError(String),
    #[error("Only SELECT statements are allowed")]
    NotReadOnly,
    #[error("The query took longer than {} seconds and was stopped", .0.as_secs_f64())]
    TookTooLong(Duration),
    #[error("The query needed more than {} MiB of memory and was stopped", MEMORY / 1024 / 1024)]
    TooMuchMemory,
    #[error("Too many queries are running; try again when they have ended")]
    Busy,
}

/// Runs a query on a cache, with at most [`DEFAULT_MAX_ROWS`] rows.
pub fn execute_sql(cache: &VaultCache, sql: &str) -> Result<QueryResult, QueryError> {
    execute_sql_at(cache.address(), sql)
}

pub fn execute_sql_with_options(
    cache: &VaultCache,
    sql: &str,
    max_rows: Option<usize>,
) -> Result<QueryResult, QueryError> {
    let limits = Limits {
        rows: max_rows.unwrap_or(DEFAULT_MAX_ROWS),
        ..Limits::default()
    };
    execute_within(cache.address(), sql, limits, &SLOTS)
}

/// [`execute_sql`] on a database that the caller has not opened.
pub fn execute_sql_at(database: &Path, sql: &str) -> Result<QueryResult, QueryError> {
    execute_within(database, sql, Limits::default(), &SLOTS)
}

/// Runs a query on a thread and a connection of its own, so that nothing else waits for it:
/// neither the vault's connection nor, in the daemon, a thread that answers requests.
///
/// The answer comes in time even if SQLite does not end in time. The thread then counts as a
/// running query until it does.
fn execute_within(
    database: &Path,
    sql: &str,
    limits: Limits,
    slots: &'static Slots,
) -> Result<QueryResult, QueryError> {
    let (database, sql, time) = (database.to_path_buf(), sql.to_string(), limits.time);
    waiting(move || {
        let slot = slots.take(MAX_WAIT)?;
        let (send, answer) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("query".to_string())
            .spawn(move || {
                let _slot = slot;
                let until = Instant::now() + limits.time;
                let result = with_budget(MEMORY, until, || run(&database, &sql, &limits, until));
                // Nobody is there any more if this took too long.
                let _ = send.send(result);
            })
            .map_err(|error| QueryError::ExecutionError(error.to_string()))?;
        match answer.recv_timeout(time + GRACE) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(QueryError::TookTooLong(time)),
            Err(RecvTimeoutError::Disconnected) => Err(QueryError::ExecutionError(
                "the query ended without an answer".to_string(),
            )),
        }
    })
}

/// Runs what waits for another thread, and lets the async runtime use this one's place.
fn waiting<T>(wait: impl FnOnce() -> T) -> T {
    let runtime = tokio::runtime::Handle::try_current().map(|handle| handle.runtime_flavor());
    match runtime {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(wait),
        _ => wait(),
    }
}

/// The queries that run in this process.
struct Slots {
    /// How many run, and how many wait.
    count: Mutex<(usize, usize)>,
    changed: Condvar,
}

struct Slot(&'static Slots);

impl Slots {
    const fn new() -> Self {
        Self {
            count: Mutex::new((0, 0)),
            changed: Condvar::new(),
        }
    }

    fn take(&'static self, wait: Duration) -> Result<Slot, QueryError> {
        let mut count = self.count();
        if count.0 >= MAX_RUNNING && count.1 >= MAX_WAITING {
            return Err(QueryError::Busy);
        }
        count.1 += 1;
        let (mut count, _) = self
            .changed
            .wait_timeout_while(count, wait, |(running, _)| *running >= MAX_RUNNING)
            .unwrap_or_else(PoisonError::into_inner);
        count.1 -= 1;
        if count.0 >= MAX_RUNNING {
            return Err(QueryError::Busy);
        }
        count.0 += 1;
        Ok(Slot(self))
    }

    fn count(&self) -> MutexGuard<'_, (usize, usize)> {
        self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.count().0 -= 1;
        self.0.changed.notify_one();
    }
}

fn run(
    database: &Path,
    sql: &str,
    limits: &Limits,
    until: Instant,
) -> Result<QueryResult, QueryError> {
    let query_error = |error: rusqlite::Error| {
        if Instant::now() >= until {
            return QueryError::TookTooLong(limits.time);
        }
        match error.sqlite_error_code() {
            Some(ErrorCode::OutOfMemory) => QueryError::TooMuchMemory,
            _ => QueryError::ExecutionError(error.to_string()),
        }
    };

    let trimmed = sql.trim().to_uppercase();
    if !trimmed.starts_with("SELECT") && !trimmed.starts_with("WITH") {
        return Err(QueryError::NotReadOnly);
    }

    let conn = open(database, until).map_err(query_error)?;
    let mut stmt = conn
        .prepare(sql)
        .map_err(|error| match query_error(error) {
            // SQLite says this if a limit for the number of steps is too low, too. The text of a
            // query is too short to need that much memory.
            QueryError::TooMuchMemory => {
                QueryError::ExecutionError("the query is too complex".to_string())
            }
            error => error,
        })?;
    // `WITH` can also start a statement that writes.
    if !stmt.readonly() {
        return Err(QueryError::NotReadOnly);
    }

    let columns = stmt
        .column_names()
        .iter()
        .map(|name| (*name).to_string())
        .collect::<Vec<_>>();
    let column_count = columns.len();

    let mut rows = Vec::new();
    let mut truncated = false;
    let mut bytes = 0;
    let mut found = stmt.query([]).map_err(query_error)?;
    while let Some(row) = found.next().map_err(query_error)? {
        let values = (0..column_count)
            .map(|index| row.get_ref(index))
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(query_error)?;
        bytes += values.iter().map(size).sum::<usize>();
        if rows.len() >= limits.rows || bytes > limits.bytes {
            truncated = true;
            break;
        }
        rows.push(values.into_iter().map(json_value).collect());
    }

    let row_count = rows.len();
    Ok(QueryResult {
        columns,
        rows,
        row_count,
        truncated,
    })
}

/// A connection for one query. It cannot change the database, whatever the query calls.
fn open(database: &Path, until: Instant) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    // SQLite drops the fraction of a millisecond. If it gave up before the time is over, the
    // answer would be that the database is locked, and not that the query took too long.
    let left = until.saturating_duration_since(Instant::now());
    conn.busy_timeout(left + Duration::from_millis(1))?;
    // What a query sorts counts as its memory, and does not fill the disk.
    conn.execute_batch("PRAGMA temp_store=MEMORY;")?;
    for (limit, value) in SQLITE_LIMITS {
        conn.set_limit(limit, value)?;
    }
    replace_functions(&conn, MAX_LENGTH as usize, until)?;
    conn.progress_handler(STEPS_BETWEEN_CHECKS, Some(move || Instant::now() >= until));
    Ok(conn)
}

fn size(value: &ValueRef<'_>) -> usize {
    VALUE_BYTES
        + match value {
            ValueRef::Text(text) => text.len(),
            _ => 0,
        }
}

/// The value of a column as JSON. It cannot fail: SQLite does not check that text is UTF-8,
/// and JSON has no infinity.
fn json_value(value: ValueRef<'_>) -> JsonValue {
    match value {
        ValueRef::Null => JsonValue::Null,
        ValueRef::Integer(number) => JsonValue::Number(number.into()),
        ValueRef::Real(number) => serde_json::Number::from_f64(number)
            .map(JsonValue::Number)
            .unwrap_or(JsonValue::Null),
        ValueRef::Text(text) => JsonValue::String(String::from_utf8_lossy(text).into_owned()),
        ValueRef::Blob(bytes) => JsonValue::String(format!("<blob {} bytes>", bytes.len())),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use notesmith_index::VaultCache;
    use serde_json::json;

    use super::{
        Limits, MAX_RUNNING, MAX_WAITING, QueryError, Slots, execute_sql, execute_sql_with_options,
        execute_within,
    };
    use crate::DEFAULT_MAX_ROWS;

    fn within(
        cache: &VaultCache,
        sql: &str,
        limits: Limits,
    ) -> Result<super::QueryResult, QueryError> {
        // Of its own, so that tests do not wait for each other.
        let slots = Box::leak(Box::new(Slots::new()));
        execute_within(cache.address(), sql, limits, slots)
    }

    fn in_time(milliseconds: u64) -> Limits {
        Limits {
            time: Duration::from_millis(milliseconds),
            ..Limits::default()
        }
    }

    /// The numbers from 1 as `c(n)`: many steps without reading a table.
    fn numbers(end: u32) -> String {
        format!("WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < {end}) ")
    }

    #[test]
    fn stops_a_query_that_takes_too_long_and_goes_on_with_the_next() {
        let cache = VaultCache::open_in_memory().unwrap();
        let count = |end| numbers(end) + "SELECT COUNT(*) FROM c";

        let started = Instant::now();
        let error = within(&cache, &count(4_000_000_000), in_time(300)).unwrap_err();
        assert!(matches!(error, QueryError::TookTooLong(_)), "{error}");
        assert!(started.elapsed() < Duration::from_secs(5));

        let result = execute_sql(&cache, &count(100_000)).unwrap();
        assert_eq!(result.rows, vec![vec![json!(100_000)]]);
    }

    /// Here SQLite never asks whether it should stop: there is one row and no jump.
    #[test]
    fn costly_expressions_in_one_row_end_in_time_and_take_bounded_memory() {
        let cache = VaultCache::open_in_memory().unwrap();
        let text = "(SELECT hex(zeroblob(1000000)) AS t)";
        let sum = |count: usize, call: &str| vec![call; count].join("+");
        let pattern = "_".repeat(980);

        for (sql, too_long) in [
            (
                format!("SELECT {} FROM {text}", sum(400, "length(upper(t))")),
                None,
            ),
            (
                format!(
                    "SELECT {} FROM {text}",
                    sum(40, &format!("(t LIKE '%{pattern}1%')"))
                ),
                Some(true),
            ),
            (
                format!(
                    "SELECT {} FROM {text}",
                    sum(400, "length(replace(t, '0', '1'))")
                ),
                None,
            ),
            (
                format!(
                    "SELECT {} FROM {text}",
                    vec![sum(120, "length(t || 1)"); 20].join(",")
                ),
                None,
            ),
            (
                // Each value is needed until the end.
                format!(
                    "SELECT length({}) FROM {text}",
                    vec!["upper(t)"; 90].join("||")
                ),
                Some(false),
            ),
        ] {
            let started = Instant::now();
            let error = within(&cache, &sql, in_time(700)).unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(3), "{started:?}");
            let expected = match too_long {
                Some(true) => matches!(error, QueryError::TookTooLong(_)),
                Some(false) => !matches!(error, QueryError::NotReadOnly | QueryError::Busy),
                None => matches!(
                    error,
                    QueryError::TookTooLong(_) | QueryError::TooMuchMemory
                ),
            };
            assert!(expected, "{}: {error}", &sql[..60]);
        }
    }

    #[test]
    fn a_statement_has_a_bounded_number_of_steps() {
        let cache = VaultCache::open_in_memory().unwrap();
        let sum = vec!["abs(n)"; 450].join("+");
        for sql in [
            numbers(1) + &format!("SELECT {} FROM c", vec![sum.as_str(); 25].join(",")),
            format!("SELECT '{}'", "a".repeat(100_000)),
            format!("SELECT {}1", "1+".repeat(500)),
            format!("SELECT 1{}", ", 1".repeat(200)),
            format!("SELECT max(1{})", ", 1".repeat(100)),
        ] {
            let error = execute_sql(&cache, &sql).unwrap_err();
            assert!(matches!(error, QueryError::ExecutionError(_)), "{error}");
        }
    }

    #[test]
    fn a_query_with_too_much_memory_says_so_and_the_vault_has_no_limit() {
        let cache = VaultCache::open_in_memory().unwrap();
        // Sorting needs all rows.
        let sql = numbers(1000) + "SELECT hex(zeroblob(500000)) AS t FROM c ORDER BY t, n";
        let error = execute_sql(&cache, &sql).unwrap_err();
        assert!(matches!(error, QueryError::TooMuchMemory), "{error}");
        assert!(error.to_string().contains("256 MiB"), "{error}");

        let long: i64 = cache
            .connection()
            .query_row("SELECT length(hex(zeroblob(200000000)))", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(long, 400_000_000);
    }

    #[test]
    fn the_answer_comes_in_time_while_the_thread_is_still_at_work() {
        // A lock that SQLite waits for, on a file.
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.db");
        let other = rusqlite::Connection::open(&path).unwrap();
        other
            .execute_batch("CREATE TABLE t (a); PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE;")
            .unwrap();
        let slots: &'static Slots = Box::leak(Box::new(Slots::new()));
        let started = Instant::now();
        let error = execute_within(&path, "SELECT * FROM t", in_time(200), slots).unwrap_err();
        assert!(matches!(error, QueryError::TookTooLong(_)), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));

        // SQLite counts its wait in whole milliseconds, and must not give up too early.
        for _ in 0..100 {
            let error = execute_within(&path, "SELECT * FROM t", in_time(8), slots).unwrap_err();
            assert!(matches!(error, QueryError::TookTooLong(_)), "{error}");
        }
    }

    #[test]
    fn only_a_few_queries_run_at_once_and_the_others_wait() {
        let slots: &'static Slots = Box::leak(Box::new(Slots::new()));
        let mut running: Vec<_> = (0..MAX_RUNNING)
            .map(|_| slots.take(Duration::ZERO).unwrap())
            .collect();
        assert!(matches!(
            slots.take(Duration::from_millis(20)),
            Err(QueryError::Busy)
        ));

        std::thread::scope(|scope| {
            let next = scope.spawn(|| slots.take(Duration::from_secs(60)).map(drop));
            while slots.count().1 == 0 {
                std::thread::yield_now();
            }
            running.pop();
            next.join().unwrap().unwrap();
        });

        running.push(slots.take(Duration::ZERO).unwrap());
        slots.count().1 = MAX_WAITING;
        let started = Instant::now();
        assert!(matches!(
            slots.take(Duration::from_secs(60)),
            Err(QueryError::Busy)
        ));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "refused at once"
        );

        slots.count().1 = 0;
        drop(running);
        assert_eq!(*slots.count(), (0, 0));
    }

    #[test]
    fn a_query_sees_what_was_just_saved_and_holds_nobody_up() {
        let folder = tempfile::tempdir().unwrap();
        let cache = VaultCache::open(&folder.path().join("cache.db")).unwrap();
        cache
            .connection()
            .execute_batch("CREATE TABLE sample (value INTEGER)")
            .unwrap();
        for value in 1..=20 {
            cache
                .connection()
                .execute("INSERT INTO sample VALUES (?1)", [value])
                .unwrap();
            let result = execute_sql(&cache, "SELECT MAX(value) FROM sample").unwrap();
            assert_eq!(result.rows, vec![vec![json!(value)]]);
        }

        // While someone has the vault's connection, and in the middle of a change.
        let conn = cache.connection();
        conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM sample;")
            .unwrap();
        let result = execute_sql(&cache, "SELECT COUNT(*) FROM sample").unwrap();
        assert_eq!(result.rows, vec![vec![json!(20)]]);
        conn.execute_batch("ROLLBACK;").unwrap();
        drop(conn);

        let endless = numbers(4_000_000_000) + "SELECT COUNT(*) FROM c, sample";
        // Whoever waits for the query waits for nearly all of its time, however long that is. A busy computer is only slow.
        let is_held_up = [1_000, 5_000, 20_000].into_iter().all(|limit| {
            std::thread::scope(|scope| {
                let query = scope.spawn(|| within(&cache, &endless, in_time(limit)));
                std::thread::sleep(Duration::from_millis(100));
                let started = Instant::now();
                cache
                    .connection()
                    .execute("INSERT INTO sample VALUES (21)", [])
                    .unwrap();
                let is_late = started.elapsed() >= Duration::from_millis(limit) / 2;
                query.join().unwrap().unwrap_err();
                is_late
            })
        });
        assert!(!is_held_up);
    }

    #[test]
    fn a_line_with_a_large_picture_inside_can_be_read() {
        let cache = VaultCache::open_in_memory().unwrap();
        let result = execute_sql(&cache, "SELECT hex(zeroblob(5000000))").unwrap();
        assert_eq!(result.rows[0][0].as_str().unwrap().len(), 10_000_000);

        for sql in [
            "SELECT length(hex(zeroblob(400000000)))",
            "SELECT replace(hex(zeroblob(50000)), '0', hex(zeroblob(50000)))",
        ] {
            let error = execute_sql(&cache, sql).unwrap_err().to_string();
            assert!(error.contains("too big"), "{error}");
        }
        let error = execute_sql(&cache, "SELECT json_patch('{}', '{}')").unwrap_err();
        assert!(error.to_string().contains("not available"), "{error}");
    }

    #[test]
    fn an_endless_answer_ends_after_the_default_number_of_rows() {
        let cache = VaultCache::open_in_memory().unwrap();
        let endless = "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c) \
                       SELECT n FROM c";
        let result = execute_sql(&cache, endless).unwrap();
        assert_eq!(result.row_count, DEFAULT_MAX_ROWS);
        assert!(result.truncated);
    }

    #[test]
    fn an_answer_of_large_values_ends_after_fewer_rows() {
        let cache = VaultCache::open_in_memory().unwrap();
        let limits = Limits {
            bytes: 10_000,
            ..Limits::default()
        };
        let sql = numbers(100) + "SELECT hex(zeroblob(500)) FROM c";
        let result = within(&cache, &sql, limits).unwrap();
        assert_eq!(result.row_count, 9);
        assert!(result.truncated);
    }

    #[test]
    fn rejects_delete_statements() {
        assert_read_only_rejected("DELETE FROM notes");
    }

    #[test]
    fn rejects_insert_statements() {
        assert_read_only_rejected("INSERT INTO notes VALUES (1)");
    }

    #[test]
    fn rejects_update_statements() {
        assert_read_only_rejected("UPDATE notes SET title = 'x'");
    }

    #[test]
    fn rejects_drop_table_statements() {
        assert_read_only_rejected("DROP TABLE notes");
    }

    #[test]
    fn rejects_create_table_statements() {
        assert_read_only_rejected("CREATE TABLE notes (id INTEGER)");
    }

    #[test]
    fn rejects_alter_table_statements() {
        assert_read_only_rejected("ALTER TABLE notes ADD COLUMN title TEXT");
    }

    #[test]
    fn accepts_select_statements() {
        let cache = VaultCache::open_in_memory().unwrap();
        let result = execute_sql(&cache, "SELECT 1 AS value").unwrap();

        assert_eq!(result.columns, vec!["value"]);
        assert_eq!(result.rows, vec![vec![json!(1)]]);
        assert_eq!(result.row_count, 1);
        assert!(!result.truncated);
    }

    #[test]
    fn accepts_with_cte_statements() {
        let cache = VaultCache::open_in_memory().unwrap();
        let result = execute_sql(
            &cache,
            "WITH cte AS (SELECT 1 AS value) SELECT value FROM cte",
        )
        .unwrap();

        assert_eq!(result.columns, vec!["value"]);
        assert_eq!(result.rows, vec![vec![json!(1)]]);
    }

    #[test]
    fn accepts_select_with_leading_whitespace() {
        let cache = VaultCache::open_in_memory().unwrap();
        let result = execute_sql(&cache, "  SELECT 1 AS value").unwrap();

        assert_eq!(result.rows, vec![vec![json!(1)]]);
    }

    #[test]
    fn accepts_lowercase_select_statements() {
        let cache = VaultCache::open_in_memory().unwrap();
        let result = execute_sql(&cache, "select 1 as value").unwrap();

        assert_eq!(result.rows, vec![vec![json!(1)]]);
    }

    #[test]
    fn max_rows_marks_results_as_truncated() {
        let cache = VaultCache::open_in_memory().unwrap();
        {
            let conn = cache.connection();
            conn.execute_batch(
                "CREATE TABLE sample (value INTEGER);
                 INSERT INTO sample (value) VALUES (1), (2), (3);",
            )
            .unwrap();
        }

        let result =
            execute_sql_with_options(&cache, "SELECT value FROM sample ORDER BY value", Some(2))
                .unwrap();

        assert_eq!(result.columns, vec!["value"]);
        assert_eq!(result.rows, vec![vec![json!(1)], vec![json!(2)]]);
        assert_eq!(result.row_count, 2);
        assert!(result.truncated);
    }

    #[test]
    fn rejects_writes_that_start_with_a_common_table_expression() {
        let cache = VaultCache::open_in_memory().unwrap();
        cache
            .connection()
            .execute_batch("CREATE TABLE sample (value INTEGER); INSERT INTO sample VALUES (1);")
            .unwrap();

        for sql in [
            "WITH x AS (SELECT 1) DELETE FROM sample",
            "WITH x AS (SELECT 1) UPDATE sample SET value = 2",
            "WITH x AS (SELECT 1) INSERT INTO sample SELECT * FROM x",
        ] {
            let error = execute_sql(&cache, sql).unwrap_err();
            assert!(matches!(error, QueryError::NotReadOnly), "{sql}");
        }

        let result = execute_sql(&cache, "SELECT value FROM sample").unwrap();
        assert_eq!(result.rows, vec![vec![json!(1)]]);
    }

    #[test]
    fn a_query_changes_nothing_and_the_vault_can_be_changed_after_it() {
        let cache = VaultCache::open_in_memory().unwrap();
        let tables = || -> i64 {
            cache
                .connection()
                .query_row("SELECT COUNT(*) FROM sqlite_schema", [], |row| row.get(0))
                .unwrap()
        };
        cache
            .connection()
            .execute_batch("CREATE INDEX idx ON notes(title)")
            .unwrap();
        let before = tables();

        assert!(execute_sql(&cache, "SELECT * FROM pragma_optimize(65538)").is_err());
        assert_eq!(tables(), before);

        for sql in ["SELECT 1", "SELECT abs(-9223372036854775808)", "SELECT ("] {
            let _ = execute_sql(&cache, sql);
            cache
                .connection()
                .execute_batch("CREATE TABLE sample (value INTEGER); DROP TABLE sample;")
                .unwrap_or_else(|error| panic!("after {sql}: {error}"));
        }
    }

    #[test]
    fn every_value_of_sqlite_has_an_answer() {
        let cache = VaultCache::open_in_memory().unwrap();
        let result = execute_sql(
            &cache,
            "SELECT CAST(x'61ff62' AS TEXT), CAST(x'' AS TEXT), x'ff00', 9223372036854775807, \
             -9223372036854775808, 9e999, -9e999, 9e999 - 9e999, char(0), NULL",
        )
        .unwrap();

        assert_eq!(
            result.rows,
            vec![vec![
                json!("a\u{fffd}b"),
                json!(""),
                json!("<blob 2 bytes>"),
                json!(i64::MAX),
                json!(i64::MIN),
                json!(null),
                json!(null),
                json!(null),
                json!("\0"),
                json!(null),
            ]]
        );
    }

    fn assert_read_only_rejected(sql: &str) {
        let cache = VaultCache::open_in_memory().unwrap();
        let error = execute_sql(&cache, sql).unwrap_err();
        assert!(matches!(error, QueryError::NotReadOnly));
    }
}
