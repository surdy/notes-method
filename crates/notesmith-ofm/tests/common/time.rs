//! How long the parser works.

/// In seconds, those that a processor worked for this thread. By the clock a busy machine makes a long run take longer, and not a
/// short one, so that the two cannot be compared.
#[cfg(unix)]
pub fn time_of(run: impl FnOnce()) -> f64 {
    let now = || {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: It only writes to `time`, which is there until it is done.
        let result = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
        assert_eq!(result, 0);
        time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
    };
    let start = now();
    run();
    now() - start
}

/// By the clock, as the standard library has nothing else.
#[cfg(not(unix))]
pub fn time_of(run: impl FnOnce()) -> f64 {
    let start = std::time::Instant::now();
    run();
    start.elapsed().as_secs_f64()
}
