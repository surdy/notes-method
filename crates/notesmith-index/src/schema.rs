use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

/// Whoever raises it gets a file of its own for the cache, see [`crate::versions`].
pub(crate) const SCHEMA_VERSION: i64 = 8;

/// Create the tables and views, or replace those of another schema version.
///
/// All of it happens in one transaction that holds the write lock from the start, so two
/// processes do it one after the other and neither sees half of it.
pub fn create_schema(conn: &Connection) -> rusqlite::Result<()> {
    let transaction = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    create_schema_in(&transaction)?;
    transaction.commit()
}

fn create_schema_in(conn: &Connection) -> rusqlite::Result<()> {
    // Check schema version — if mismatch, drop all tables and recreate
    conn.execute_batch("CREATE TABLE IF NOT EXISTS _meta (key TEXT PRIMARY KEY, value TEXT)")?;
    let current_version: Option<i64> = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM _meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten();

    if current_version != Some(SCHEMA_VERSION) {
        // Fresh start: drop old tables/views and recreate
        conn.execute_batch(
            "
            DROP VIEW IF EXISTS v_notes;
            DROP VIEW IF EXISTS v_fields;
            DROP VIEW IF EXISTS v_field_values;
            DROP VIEW IF EXISTS v_tasks;
            DROP VIEW IF EXISTS v_task_fields;
            DROP VIEW IF EXISTS v_task_effective_fields;
            DROP VIEW IF EXISTS v_backlinks;
            DROP VIEW IF EXISTS v_dangling_links;
            DROP VIEW IF EXISTS v_periodic;
            DROP VIEW IF EXISTS v_customers;
            DROP VIEW IF EXISTS v_streams;
            DROP TABLE IF EXISTS notes;
            DROP TABLE IF EXISTS note_suffixes;
            DROP TABLE IF EXISTS fields;
            DROP TABLE IF EXISTS field_values;
            DROP TABLE IF EXISTS tags;
            DROP TABLE IF EXISTS tasks;
            DROP TABLE IF EXISTS task_fields;
            DROP TABLE IF EXISTS links;
            DROP TABLE IF EXISTS periodic_notes;
            DROP TABLE IF EXISTS route_log;
            DELETE FROM _meta WHERE key LIKE 'filled %';
            ",
        )?;
    }

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS notes (
            vault_name TEXT NOT NULL,
            path TEXT NOT NULL,
            title TEXT,
            created_at TEXT,
            updated_at TEXT,
            word_count INTEGER,
            mtime_unix INTEGER NOT NULL,
            content_hash TEXT NOT NULL,
            body_excerpt TEXT NOT NULL DEFAULT '',
            -- Why nobody knows the links, tags and inline fields of the note. Else NULL.
            links_unknown TEXT,
            PRIMARY KEY (vault_name, path)
        );

        CREATE INDEX IF NOT EXISTS idx_notes_title ON notes(vault_name, title, path);

        -- Every end of a note's path that begins after a slash: for a/b/c.md, b/c.md and
        -- c.md. A link such as [[b/c]] finds its notes here without looking at the others.
        CREATE TABLE IF NOT EXISTS note_suffixes (
            vault_name TEXT NOT NULL,
            suffix TEXT NOT NULL COLLATE NOCASE,
            note_path TEXT NOT NULL,
            PRIMARY KEY (vault_name, suffix, note_path)
        ) WITHOUT ROWID;

        CREATE INDEX IF NOT EXISTS idx_note_suffixes_note
            ON note_suffixes(vault_name, note_path);

        CREATE TABLE IF NOT EXISTS fields (
            vault_name TEXT NOT NULL,
            note_path TEXT NOT NULL,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            value_type TEXT NOT NULL DEFAULT 'string',
            source TEXT NOT NULL DEFAULT 'frontmatter'
        );

        CREATE INDEX IF NOT EXISTS idx_fields_note_key ON fields(vault_name, note_path, key);
        CREATE INDEX IF NOT EXISTS idx_fields_key ON fields(vault_name, key);
        CREATE INDEX IF NOT EXISTS idx_fields_key_value ON fields(vault_name, key, value);

        CREATE TABLE IF NOT EXISTS field_values (
            vault_name TEXT NOT NULL,
            note_path TEXT NOT NULL,
            key TEXT NOT NULL,
            ordinal INTEGER NOT NULL DEFAULT 0,
            value TEXT NOT NULL,
            value_type TEXT NOT NULL DEFAULT 'string',
            source TEXT NOT NULL DEFAULT 'frontmatter'
        );

        CREATE INDEX IF NOT EXISTS idx_field_values_note_key
            ON field_values(vault_name, note_path, key, value);
        CREATE INDEX IF NOT EXISTS idx_field_values_key_value ON field_values(vault_name, key, value);

        CREATE TABLE IF NOT EXISTS tags (
            vault_name TEXT NOT NULL,
            note_path TEXT NOT NULL,
            tag TEXT NOT NULL,
            PRIMARY KEY (vault_name, note_path, tag)
        );

        CREATE INDEX IF NOT EXISTS idx_tags_tag ON tags(vault_name, tag);

        CREATE TABLE IF NOT EXISTS tasks (
            vault_name TEXT NOT NULL,
            id INTEGER NOT NULL,
            note_path TEXT NOT NULL,
            line_number INTEGER NOT NULL,
            text TEXT NOT NULL,
            status_char TEXT NOT NULL DEFAULT ' ',
            status_group TEXT NOT NULL DEFAULT 'open',
            content_hash TEXT,
            raw_markdown TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (vault_name, id)
        );

        CREATE INDEX IF NOT EXISTS idx_tasks_note ON tasks(vault_name, note_path);
        CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(vault_name, status_group);

        CREATE TABLE IF NOT EXISTS task_fields (
            vault_name TEXT NOT NULL,
            task_id INTEGER NOT NULL,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY (vault_name, task_id, key)
        );

        CREATE TABLE IF NOT EXISTS links (
            vault_name TEXT NOT NULL,
            source_path TEXT NOT NULL,
            target_path TEXT,
            raw_target TEXT NOT NULL,
            link_text TEXT,
            kind TEXT NOT NULL,
            line_number INTEGER,
            source TEXT NOT NULL DEFAULT 'body'
        );

        CREATE INDEX IF NOT EXISTS idx_links_source ON links(vault_name, source_path);
        CREATE INDEX IF NOT EXISTS idx_links_target ON links(vault_name, target_path);

        CREATE TABLE IF NOT EXISTS periodic_notes (
            vault_name TEXT NOT NULL,
            note_path TEXT NOT NULL,
            period_kind TEXT NOT NULL,
            period_key TEXT NOT NULL,
            period_start TEXT NOT NULL,
            period_end TEXT NOT NULL,
            PRIMARY KEY (vault_name, note_path)
        );

        CREATE INDEX IF NOT EXISTS idx_periodic_kind ON periodic_notes(vault_name, period_kind);

        CREATE TABLE IF NOT EXISTS route_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            vault_name TEXT NOT NULL,
            note_path TEXT NOT NULL,
            rule_id TEXT,
            from_path TEXT NOT NULL,
            to_path TEXT NOT NULL,
            mutations_json TEXT,
            routed_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        DROP VIEW IF EXISTS v_notes;
        CREATE VIEW v_notes AS
        SELECT vault_name, path, title, created_at, updated_at, word_count, links_unknown
        FROM notes;

        DROP VIEW IF EXISTS v_fields;
        CREATE VIEW v_fields AS
        SELECT vault_name, note_path, key, value, value_type
        FROM fields;

        DROP VIEW IF EXISTS v_field_values;
        CREATE VIEW v_field_values AS
        SELECT vault_name, note_path, key, ordinal, value, value_type, source
        FROM field_values;

        DROP VIEW IF EXISTS v_tasks;
        CREATE VIEW v_tasks AS
        SELECT t.vault_name, t.id, t.note_path, t.line_number, t.text,
               t.status_char, t.status_group, n.title as note_title
        FROM tasks t
        JOIN notes n ON t.vault_name = n.vault_name AND t.note_path = n.path;

        DROP VIEW IF EXISTS v_task_fields;
        CREATE VIEW v_task_fields AS
        SELECT tf.vault_name, tf.task_id, tf.key, tf.value, t.note_path
        FROM task_fields tf
        JOIN tasks t ON tf.vault_name = t.vault_name AND tf.task_id = t.id;

        DROP VIEW IF EXISTS v_task_effective_fields;
        CREATE VIEW v_task_effective_fields AS
        SELECT tf.vault_name, tf.task_id, t.note_path, tf.key, tf.value, 'task' AS source
        FROM task_fields tf
        JOIN tasks t ON tf.vault_name = t.vault_name AND tf.task_id = t.id
        UNION ALL
        SELECT t.vault_name, t.id AS task_id, t.note_path, fv.key, fv.value, 'note' AS source
        FROM tasks t
        JOIN field_values fv
          ON fv.vault_name = t.vault_name AND fv.note_path = t.note_path
        WHERE fv.source = 'frontmatter'
          AND NOT EXISTS (
              SELECT 1 FROM task_fields tf2
              WHERE tf2.vault_name = t.vault_name
                AND tf2.task_id = t.id
                AND tf2.key = fv.key
          );

        DROP VIEW IF EXISTS v_backlinks;
        CREATE VIEW v_backlinks AS
        SELECT l.vault_name, l.source_path, l.target_path, l.link_text,
               n.title as source_title, l.source
        FROM links l
        JOIN notes n ON l.vault_name = n.vault_name AND l.source_path = n.path
        WHERE l.target_path IS NOT NULL;

        -- `vault_stats` in notesmith-ops resolves links in the same four ways.
        DROP VIEW IF EXISTS v_dangling_links;
        CREATE VIEW v_dangling_links AS
        SELECT l.vault_name, l.source_path, n.title AS source_title,
               l.raw_target, l.link_text, l.kind, l.line_number, l.source
        FROM links l
        JOIN notes n ON l.vault_name = n.vault_name AND l.source_path = n.path
        WHERE l.target_path IS NOT NULL
          AND NOT EXISTS (
              SELECT 1 FROM notes t
              WHERE t.vault_name = l.vault_name
                AND t.title = l.target_path
                AND t.path <> l.source_path
          )
          AND NOT EXISTS (
              SELECT 1 FROM notes t
              WHERE t.vault_name = l.vault_name
                AND t.path IN (l.target_path, l.target_path || '.md')
                AND t.path <> l.source_path
          )
          AND NOT EXISTS (
              SELECT 1 FROM note_suffixes t
              WHERE t.vault_name = l.vault_name
                AND t.suffix = l.target_path || '.md'
                AND t.note_path <> l.source_path
          );

        DROP VIEW IF EXISTS v_periodic;
        CREATE VIEW v_periodic AS
        SELECT pn.vault_name, pn.note_path, pn.period_kind, pn.period_key,
               pn.period_start, pn.period_end, n.title
        FROM periodic_notes pn
        JOIN notes n ON pn.vault_name = n.vault_name AND pn.note_path = n.path;
    ",
    )?;

    // Stamp the schema version
    conn.execute(
        "INSERT OR REPLACE INTO _meta (key, value) VALUES ('schema_version', ?1)",
        [SCHEMA_VERSION.to_string()],
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{SCHEMA_VERSION, create_schema};

    fn version(conn: &Connection) -> String {
        conn.query_row(
            "SELECT value FROM _meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    }

    #[test]
    fn a_cache_from_before_the_suffixes_of_paths_is_emptied() {
        let conn = Connection::open_in_memory().unwrap();
        create_schema(&conn).unwrap();
        // Notes without their suffixes would leave links to them dangling.
        conn.execute_batch(
            "DROP VIEW v_dangling_links;
             DROP TABLE note_suffixes;
             CREATE VIEW v_dangling_links AS SELECT 'old' AS raw_target;
             INSERT INTO notes (vault_name, path, mtime_unix, content_hash)
             VALUES ('v', 'a/b.md', 0, '');
             UPDATE _meta SET value = '5' WHERE key = 'schema_version';",
        )
        .unwrap();

        create_schema(&conn).unwrap();

        for table in ["notes", "note_suffixes", "v_dangling_links"] {
            let rows: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(rows, 0, "{table}");
        }
    }

    #[test]
    fn a_migration_that_fails_changes_nothing() {
        let conn = Connection::open_in_memory().unwrap();
        // The name of the last view is taken, so everything before it succeeds.
        conn.execute_batch(
            "CREATE TABLE _meta (key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO _meta VALUES ('schema_version', '4');
             CREATE TABLE notes (old TEXT);
             INSERT INTO notes VALUES ('kept');
             CREATE TABLE v_periodic (a);",
        )
        .unwrap();

        assert!(create_schema(&conn).is_err());
        assert_eq!(version(&conn), "4");
        let old: String = conn
            .query_row("SELECT old FROM notes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(old, "kept");

        conn.execute_batch("DROP TABLE v_periodic").unwrap();
        create_schema(&conn).unwrap();
        assert_eq!(version(&conn), SCHEMA_VERSION.to_string());
        conn.prepare("SELECT path FROM v_notes").unwrap();
    }
}
