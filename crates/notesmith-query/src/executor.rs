use std::time::{Duration, Instant};

use notesmith_index::VaultCache;
use rusqlite::{Connection, ErrorCode, limits::Limit, types::ValueRef};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::{DEFAULT_MAX_ROWS, functions::replace_slow_functions};

/// After how many of SQLite's steps the time is looked at. A step can be a call of a function
/// on a long text, so not many.
const STEPS_BETWEEN_CHECKS: i32 = 20;

/// The longest text or blob, in bytes, that a query may read or make. A line of a note or a
/// field in a cache is shorter by far, even with a picture inside it.
const MAX_LENGTH: i32 = 2_000_000;

/// SQLite's own limits while a query runs. A step cannot be stopped, so none may take long,
/// and the values of one row must fit into memory.
const SQLITE_LIMITS: [(Limit, i32); 3] = [
    (Limit::SQLITE_LIMIT_LENGTH, MAX_LENGTH),
    // `LIKE` compares each character of the pattern with each of the text.
    (Limit::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 1000),
    (Limit::SQLITE_LIMIT_COLUMN, 200),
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
    /// It holds the vault's only connection, so everything else that reads or writes the
    /// cache waits for it.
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
            bytes: 32 * 1024 * 1024,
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
}

/// Has SQLite refuse every change of the database until this is dropped.
///
/// `Statement::readonly` does not cover all: a statement can change the database through a
/// function that it calls.
struct ReadOnly<'conn> {
    conn: &'conn Connection,
}

impl<'conn> ReadOnly<'conn> {
    fn start(conn: &'conn Connection) -> rusqlite::Result<Self> {
        let read_only = Self { conn };
        conn.execute_batch("PRAGMA query_only=ON;")?;
        Ok(read_only)
    }
}

impl Drop for ReadOnly<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.conn.execute_batch("PRAGMA query_only=OFF;") {
            tracing::error!("the vault's cache stays read-only: {error}");
        }
    }
}

/// Stops what runs on a connection after a time, until this is dropped.
struct TimeLimit<'conn> {
    conn: &'conn Connection,
}

impl<'conn> TimeLimit<'conn> {
    fn start(conn: &'conn Connection, limit: Duration) -> Self {
        let started = Instant::now();
        conn.progress_handler(
            STEPS_BETWEEN_CHECKS,
            Some(move || started.elapsed() > limit),
        );
        Self { conn }
    }
}

impl Drop for TimeLimit<'_> {
    fn drop(&mut self) {
        self.conn.progress_handler(0, None::<fn() -> bool>);
    }
}

/// Sets [`SQLITE_LIMITS`] until this is dropped.
struct SmallSteps<'conn> {
    conn: &'conn Connection,
    before: Vec<(Limit, i32)>,
}

impl<'conn> SmallSteps<'conn> {
    fn start(conn: &'conn Connection) -> rusqlite::Result<Self> {
        replace_slow_functions(conn, MAX_LENGTH as usize)?;
        let mut small_steps = Self {
            conn,
            before: Vec::new(),
        };
        for (limit, value) in SQLITE_LIMITS {
            let before = conn.set_limit(limit, value)?;
            small_steps.before.push((limit, before));
        }
        Ok(small_steps)
    }
}

impl Drop for SmallSteps<'_> {
    fn drop(&mut self) {
        for (limit, value) in self.before.drain(..) {
            if let Err(error) = self.conn.set_limit(limit, value) {
                tracing::error!("a limit for queries stays for the vault's cache: {error}");
            }
        }
    }
}

/// Runs a query with at most [`DEFAULT_MAX_ROWS`] rows.
pub fn execute_sql(cache: &VaultCache, sql: &str) -> Result<QueryResult, QueryError> {
    execute_sql_with_options(cache, sql, None)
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
    execute_within(&cache.connection(), sql, &limits)
}

/// [`execute_sql`] on a connection of the caller's own.
pub fn execute_sql_on(conn: &Connection, sql: &str) -> Result<QueryResult, QueryError> {
    execute_within(conn, sql, &Limits::default())
}

fn execute_within(
    conn: &Connection,
    sql: &str,
    limits: &Limits,
) -> Result<QueryResult, QueryError> {
    let query_error = |err: rusqlite::Error| match err.sqlite_error_code() {
        Some(ErrorCode::OperationInterrupted) => QueryError::TookTooLong(limits.time),
        _ => QueryError::ExecutionError(err.to_string()),
    };

    let trimmed = sql.trim().to_uppercase();
    if !trimmed.starts_with("SELECT") && !trimmed.starts_with("WITH") {
        return Err(QueryError::NotReadOnly);
    }

    let _read_only = ReadOnly::start(conn).map_err(query_error)?;
    let _small_steps = SmallSteps::start(conn).map_err(query_error)?;
    // After `ReadOnly`, so that it ends before: SQLite must not stop the end of that.
    let _time_limit = TimeLimit::start(conn, limits.time);
    let mut stmt = conn.prepare(sql).map_err(query_error)?;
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
    use std::time::Duration;

    use notesmith_index::VaultCache;
    use serde_json::json;

    use super::{Limits, QueryError, execute_sql, execute_sql_with_options, execute_within};
    use crate::DEFAULT_MAX_ROWS;

    const NO_TIME: Limits = Limits {
        time: Duration::ZERO,
        rows: DEFAULT_MAX_ROWS,
        bytes: usize::MAX,
    };

    /// The numbers from 1 as `c(n)`: many steps without reading a table.
    fn numbers(end: u32) -> String {
        format!("WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < {end}) ")
    }

    #[test]
    fn stops_a_query_that_takes_too_long_and_goes_on_with_the_next() {
        let cache = VaultCache::open_in_memory().unwrap();
        let count = |end| numbers(end) + "SELECT COUNT(*) FROM c";

        let error = execute_within(&cache.connection(), &count(5_000_000), &NO_TIME).unwrap_err();
        assert!(matches!(error, QueryError::TookTooLong(_)), "{error}");

        let result = execute_sql(&cache, &count(100_000)).unwrap();
        assert_eq!(result.rows, vec![vec![json!(100_000)]]);
    }

    #[test]
    fn looks_at_the_time_between_a_few_costly_steps() {
        let cache = VaultCache::open_in_memory().unwrap();
        let sql = numbers(200) + "SELECT SUM(length(hex(zeroblob(10)))) FROM c";
        let error = execute_within(&cache.connection(), &sql, &NO_TIME).unwrap_err();
        assert!(matches!(error, QueryError::TookTooLong(_)), "{error}");
    }

    #[test]
    fn the_time_limit_ends_with_the_query() {
        let cache = VaultCache::open_in_memory().unwrap();
        execute_within(&cache.connection(), "SELECT 1", &NO_TIME).unwrap();

        let count: i64 = cache
            .connection()
            .query_row(&(numbers(100_000) + "SELECT COUNT(*) FROM c"), [], |row| {
                row.get(0)
            })
            .unwrap();

        assert_eq!(count, 100_000);
    }

    #[test]
    fn a_query_makes_no_text_of_any_length_and_the_vault_still_can() {
        let cache = VaultCache::open_in_memory().unwrap();
        for sql in [
            "SELECT length(hex(zeroblob(400000000)))",
            "SELECT 'a' LIKE hex(zeroblob(1000))",
            "SELECT replace(hex(zeroblob(5000)), '0', hex(zeroblob(5000)))",
        ] {
            let error = execute_sql(&cache, sql).unwrap_err().to_string();
            assert!(error.contains("too"), "{error}");
        }
        let error = execute_sql(&cache, "SELECT json_patch('{}', '{}')").unwrap_err();
        assert!(error.to_string().contains("not available"), "{error}");
        assert!(execute_sql(&cache, &format!("SELECT 1{}", ", 1".repeat(200))).is_err());

        let long: i64 = cache
            .connection()
            .query_row("SELECT length(zeroblob(3000000))", [], |row| row.get(0))
            .unwrap();
        assert_eq!(long, 3_000_000);
    }

    #[test]
    fn a_line_with_a_picture_inside_can_be_read() {
        let cache = VaultCache::open_in_memory().unwrap();
        let result = execute_sql(&cache, "SELECT hex(zeroblob(900000))").unwrap();
        assert_eq!(result.rows[0][0].as_str().unwrap().len(), 1_800_000);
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
        let result = execute_within(&cache.connection(), &sql, &limits).unwrap();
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
                "CREATE TEMP TABLE sample (value INTEGER);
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

        // After an answer, an error of the query, and one of its text.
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
