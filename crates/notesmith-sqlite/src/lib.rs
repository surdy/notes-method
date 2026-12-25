//! Setting up a database that several programs may open at the same moment.
//!
//! Two daemons that start together do that, because the lock file that keeps one of them out is
//! written only once it serves. So do the workers and the command line.

use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode, MAIN_DB};

/// How long opening a database waits for other programs. On a busy disk a single commit can
/// take seconds, and everyone else waits for it.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// How long an open database waits: what rusqlite sets on every connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Switch `conn` to WAL, run `pragmas`, and create or update the schema with `schema`.
///
/// `schema` runs in one transaction that has the write lock from the start. Without it, a program
/// that found no schema yet could remove what another one has saved in the meantime. Settings
/// that a transaction does not allow, such as `foreign_keys`, belong in `pragmas`.
pub fn set_up<E: From<rusqlite::Error>>(
    conn: &Connection,
    pragmas: &str,
    schema: impl FnOnce(&Connection) -> Result<(), E>,
) -> Result<(), E> {
    let deadline = Instant::now() + OPEN_TIMEOUT;
    enable_wal(conn, deadline)?;
    wait_until(conn, deadline)?;
    conn.execute_batch(pragmas)?;
    if conn.is_readonly(MAIN_DB)? {
        // Nobody can change it here, and a complete schema needs no change.
        schema(conn)?;
        return Ok(conn.busy_timeout(BUSY_TIMEOUT)?);
    }
    wait_until(conn, deadline)?;
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let done = schema(conn).and_then(|()| Ok(conn.execute_batch("COMMIT;")?));
    if done.is_err() && !conn.is_autocommit() {
        // The first error is the one to report.
        let _ = conn.execute_batch("ROLLBACK;");
    }
    done?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(())
}

/// Switch to WAL, waiting for another program that is doing the same.
///
/// The busy timeout does not cover this: two connections that switch a new database at once each
/// hold a lock the other needs, so SQLite fails one of them right away.
fn enable_wal(conn: &Connection, deadline: Instant) -> rusqlite::Result<()> {
    loop {
        wait_until(conn, deadline)?;
        match conn.execute_batch("PRAGMA journal_mode=WAL;") {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return result,
        }
    }
}

/// Have the next statement wait for a lock until `deadline`.
fn wait_until(conn: &Connection, deadline: Instant) -> rusqlite::Result<()> {
    conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn create_table(conn: &Connection) -> rusqlite::Result<()> {
        conn.execute_batch("CREATE TABLE IF NOT EXISTS any (a);")
    }

    /// Take the write lock of the database at `path`, and give it back after `time`.
    fn hold(path: &Path, before: &str, time: Duration) -> std::thread::JoinHandle<()> {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(before).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE;").unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(time);
            conn.execute_batch("COMMIT;").unwrap();
        })
    }

    /// Longer than the busy timeout: a slow commit of another program is no reason to give up.
    #[test]
    fn a_slow_program_is_waited_for() {
        let time = BUSY_TIMEOUT + Duration::from_secs(2);
        std::thread::scope(|scope| {
            // While it switches to WAL, and while it creates the schema.
            for before in ["CREATE TABLE other (a);", "PRAGMA journal_mode=WAL;"] {
                scope.spawn(move || {
                    let dir = tempfile::tempdir().unwrap();
                    let path = dir.path().join("any.sqlite");
                    let other = hold(&path, before, time);
                    let conn = Connection::open(&path).unwrap();
                    let started = Instant::now();
                    set_up(&conn, "", create_table).unwrap();
                    assert!(started.elapsed() > BUSY_TIMEOUT, "it did not have to wait");
                    other.join().unwrap();

                    let timeout: u64 = conn
                        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
                        .unwrap();
                    assert_eq!(u128::from(timeout), BUSY_TIMEOUT.as_millis());
                });
            }
        });
    }

    #[test]
    fn a_read_only_database_with_its_schema_can_be_opened() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("any.sqlite");
        let read_only = || {
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
        };
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE other (a);")
            .unwrap();
        assert!(set_up(&read_only(), "", create_table).is_err());
        set_up(&writer, "", create_table).unwrap();
        set_up(&read_only(), "", create_table).unwrap();
    }

    #[test]
    fn a_schema_that_fails_leaves_nothing_behind() {
        let conn = Connection::open_in_memory().unwrap();
        let failed = set_up(&conn, "PRAGMA foreign_keys=ON;", |conn| {
            create_table(conn)?;
            conn.execute_batch("nonsense")
        });
        assert!(failed.unwrap_err().to_string().contains("nonsense"));
        assert!(conn.is_autocommit());
        assert!(conn.prepare("SELECT * FROM any").is_err());

        set_up(&conn, "PRAGMA foreign_keys=ON;", create_table).unwrap();
        let foreign_keys: bool = conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert!(foreign_keys);
    }
}
