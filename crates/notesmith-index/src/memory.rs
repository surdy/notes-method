//! A bound on the memory and the time that SQLite takes on one thread.
//!
//! SQLite asks a progress handler only where a statement jumps. One row with many costly
//! expressions has no jump, so the handler neither stops it nor sees how much it holds, and
//! SQLite's heap limit counts for the whole process. But everything large that a statement
//! makes needs memory first, so a query's thread is refused memory when it has too much of it
//! or is out of time. SQLite handles that as it handles a full memory: the statement fails,
//! and the connection stays usable. Other threads are not affected.

use std::{
    cell::Cell,
    ffi::{c_int, c_void},
    sync::OnceLock,
    time::Instant,
};

use rusqlite::ffi::{
    SQLITE_CONFIG_GETMALLOC, SQLITE_CONFIG_MALLOC, SQLITE_OK, sqlite3_config, sqlite3_mem_methods,
};

#[derive(Clone, Copy)]
struct Budget {
    bytes_left: i64,
    until: Instant,
}

thread_local! {
    static BUDGET: Cell<Option<Budget>> = const { Cell::new(None) };
}

/// SQLite's own functions.
struct Functions {
    malloc: unsafe extern "C" fn(c_int) -> *mut c_void,
    realloc: unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void,
    free: unsafe extern "C" fn(*mut c_void),
    size: unsafe extern "C" fn(*mut c_void) -> c_int,
}

static SQLITE: OnceLock<Functions> = OnceLock::new();

/// Lets [`with_budget`] work. It must come before anything else that uses SQLite in this
/// process; later calls do nothing.
pub fn prepare_sqlite() {
    static PREPARED: OnceLock<bool> = OnceLock::new();

    let prepared = PREPARED.get_or_init(|| {
        let mut own = sqlite3_mem_methods {
            xMalloc: None,
            xFree: None,
            xRealloc: None,
            xSize: None,
            xRoundup: None,
            xInit: None,
            xShutdown: None,
            pAppData: std::ptr::null_mut(),
        };
        // SAFETY: Both options take a pointer to this struct, and SQLite copies it. If SQLite
        // is in use, it refuses the call and changes nothing. The functions below do the same
        // as its own, which they call, so memory from before can also be given to them.
        unsafe {
            if sqlite3_config(SQLITE_CONFIG_GETMALLOC, &mut own) != SQLITE_OK {
                return false;
            }
            let (Some(malloc_), Some(realloc_), Some(free_), Some(size_)) =
                (own.xMalloc, own.xRealloc, own.xFree, own.xSize)
            else {
                return false;
            };
            // First, because another thread can start to use SQLite at any time.
            SQLITE.get_or_init(|| Functions {
                malloc: malloc_,
                realloc: realloc_,
                free: free_,
                size: size_,
            });
            let ours = sqlite3_mem_methods {
                xMalloc: Some(malloc),
                xRealloc: Some(realloc),
                xFree: Some(free),
                ..own
            };
            sqlite3_config(SQLITE_CONFIG_MALLOC, &ours) == SQLITE_OK
        }
    });
    if !prepared {
        tracing::warn!("SQLite was in use too early: the memory of queries has no limit");
    }
}

/// Runs `work`, in which SQLite may hold `bytes` on this thread at a time, and gets no new
/// memory after `until`.
///
/// `work` must close every connection that it opens, and use no other.
pub fn with_budget<T>(bytes: usize, until: Instant, work: impl FnOnce() -> T) -> T {
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            BUDGET.set(None);
        }
    }

    BUDGET.set(Some(Budget {
        bytes_left: i64::try_from(bytes).unwrap_or(i64::MAX),
        until,
    }));
    let _end = End;
    work()
}

/// Whether this thread may have `bytes` more.
fn granted(bytes: i64) -> bool {
    BUDGET.get().is_none_or(|budget| {
        bytes <= 0 || (bytes <= budget.bytes_left && Instant::now() < budget.until)
    })
}

/// Notes that this thread has `bytes` more, or less.
fn count(bytes: i64) {
    if let Some(mut budget) = BUDGET.get() {
        budget.bytes_left -= bytes;
        BUDGET.set(Some(budget));
    }
}

/// The size of a block of memory from [`malloc`].
unsafe fn size(block: *mut c_void) -> i64 {
    match SQLITE.get() {
        // SAFETY: SQLite's own function for a block that its own `malloc` made.
        Some(sqlite) if !block.is_null() => i64::from(unsafe { (sqlite.size)(block) }),
        _ => 0,
    }
}

unsafe extern "C" fn malloc(bytes: c_int) -> *mut c_void {
    let Some(sqlite) = SQLITE.get() else {
        return std::ptr::null_mut();
    };
    if !granted(i64::from(bytes)) {
        return std::ptr::null_mut();
    }
    // SAFETY: SQLite calls this as it would call its own function.
    unsafe {
        let block = (sqlite.malloc)(bytes);
        count(size(block));
        block
    }
}

unsafe extern "C" fn realloc(block: *mut c_void, bytes: c_int) -> *mut c_void {
    let Some(sqlite) = SQLITE.get() else {
        return std::ptr::null_mut();
    };
    // SAFETY: As in `malloc`. A refusal leaves the old block as it is, as a failure does.
    unsafe {
        let before = size(block);
        if !granted(i64::from(bytes) - before) {
            return std::ptr::null_mut();
        }
        let block = (sqlite.realloc)(block, bytes);
        if !block.is_null() {
            count(size(block) - before);
        }
        block
    }
}

unsafe extern "C" fn free(block: *mut c_void) {
    // SAFETY: As in `malloc`.
    unsafe {
        count(-size(block));
        if let Some(sqlite) = SQLITE.get() {
            (sqlite.free)(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use rusqlite::{Connection, ErrorCode};

    use super::{prepare_sqlite, with_budget};

    const MIB: usize = 1024 * 1024;

    /// The length of a text of `mib` MiB.
    fn length(mib: usize) -> rusqlite::Result<i64> {
        let sql = format!(
            "SELECT length(CAST(zeroblob({}) AS TEXT) || 'x')",
            mib * MIB
        );
        Connection::open_in_memory()?.query_row(&sql, [], |row| row.get(0))
    }

    #[test]
    fn a_thread_gets_no_more_memory_than_its_budget_and_others_do() {
        prepare_sqlite();
        let soon = Instant::now() + Duration::from_secs(60);
        with_budget(50 * MIB, soon, || {
            let error = length(60).unwrap_err();
            assert_eq!(error.sqlite_error_code(), Some(ErrorCode::OutOfMemory));
            std::thread::scope(|scope| {
                scope.spawn(|| length(60).unwrap());
            });
            // What was given back can be used again.
            for _ in 0..20 {
                length(10).unwrap();
            }
        });
        length(60).unwrap();
    }

    #[test]
    fn there_is_no_new_memory_after_the_time() {
        prepare_sqlite();
        let error = with_budget(50 * MIB, Instant::now(), || length(1)).unwrap_err();
        assert_eq!(error.sqlite_error_code(), Some(ErrorCode::OutOfMemory));
        length(1).unwrap();
    }
}
