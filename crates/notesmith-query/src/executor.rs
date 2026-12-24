use notesmith_index::VaultCache;
use rusqlite::{Connection, types::ValueRef};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<JsonValue>>,
    pub row_count: usize,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("Query execution failed: {0}")]
    ExecutionError(String),
    #[error("Only SELECT statements are allowed")]
    NotReadOnly,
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

pub fn execute_sql(cache: &VaultCache, sql: &str) -> Result<QueryResult, QueryError> {
    execute_sql_with_options(cache, sql, None)
}

pub fn execute_sql_with_options(
    cache: &VaultCache,
    sql: &str,
    max_rows: Option<usize>,
) -> Result<QueryResult, QueryError> {
    let trimmed = sql.trim().to_uppercase();
    if !trimmed.starts_with("SELECT") && !trimmed.starts_with("WITH") {
        return Err(QueryError::NotReadOnly);
    }

    let conn = cache.connection();
    let _read_only =
        ReadOnly::start(&conn).map_err(|err| QueryError::ExecutionError(err.to_string()))?;
    let mut stmt = conn
        .prepare(sql)
        .map_err(|err| QueryError::ExecutionError(err.to_string()))?;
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
    let mapped_rows = stmt
        .query_map([], |row| {
            let mut values = Vec::with_capacity(column_count);
            for index in 0..column_count {
                values.push(json_value(row.get_ref(index)?));
            }
            Ok(values)
        })
        .map_err(|err| QueryError::ExecutionError(err.to_string()))?;

    for row in mapped_rows {
        let row = row.map_err(|err| QueryError::ExecutionError(err.to_string()))?;
        if max_rows.is_some_and(|limit| rows.len() >= limit) {
            truncated = true;
            break;
        }
        rows.push(row);
    }

    let row_count = rows.len();
    Ok(QueryResult {
        columns,
        rows,
        row_count,
        truncated,
    })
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
    use notesmith_index::VaultCache;
    use serde_json::json;

    use super::{QueryError, execute_sql, execute_sql_with_options};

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
