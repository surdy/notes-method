//! A daemon that is stopped while a page listens to its events.
#![cfg(unix)]

use std::{fs, process::Stdio, time::Duration};

use notesmith_config::{GlobalConfig, VaultRegistration};

mod common;

async fn stops_with_an_open_event_stream(signal: libc::c_int) {
    let temp_dir = tempfile::tempdir().unwrap();
    let root = temp_dir.path();
    let path = root.join("work");
    fs::create_dir_all(&path).unwrap();
    let mut config = GlobalConfig::default();
    config
        .vaults
        .insert("work".to_string(), VaultRegistration { path });
    config
        .save_to(&root.join("config-home/notesmith/config.toml"))
        .unwrap();
    let (mut daemon, bind) = common::spawn_daemon_retrying(|bind| {
        common::notesmith(root)
            .args(["daemon", "start", "--bind", bind])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    })
    .await;
    let events = reqwest::get(format!("http://{bind}/api/v/work/events"))
        .await
        .unwrap();
    assert!(events.status().is_success());

    // SAFETY: this is the process that was started above, and nobody waited for it yet.
    let sent = unsafe { libc::kill(daemon.id() as libc::pid_t, signal) };
    let stream = tokio::time::timeout(Duration::from_secs(10), events.bytes()).await;
    let mut status = None;
    for _ in 0..100 {
        status = daemon.try_wait().unwrap();
        if status.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = daemon.kill();
    let _ = daemon.wait();

    assert_eq!(sent, 0);
    assert!(stream.is_ok(), "the event stream is still open");
    assert!(status.is_some(), "the daemon still runs");
}

#[tokio::test]
async fn sigterm_ends_the_event_streams_and_the_daemon() {
    stops_with_an_open_event_stream(libc::SIGTERM).await;
}

#[tokio::test]
async fn ctrl_c_ends_the_event_streams_and_the_daemon() {
    stops_with_an_open_event_stream(libc::SIGINT).await;
}

/// The daemon does not answer requests yet, while it waits for its vaults.
#[test]
fn a_daemon_that_is_stopped_while_it_starts_leaves_no_lockfile() {
    use std::os::unix::ffi::OsStrExt;

    for signal in [libc::SIGTERM, libc::SIGINT] {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let path = root.join("work");
        fs::create_dir_all(path.join(".notesmith")).unwrap();
        // Settings that nobody writes hold up the load.
        let settings = path.join(".notesmith/vault.toml");
        let settings = std::ffi::CString::new(settings.as_os_str().as_bytes()).unwrap();
        // SAFETY: the path ends with a zero, and lives longer than the call.
        assert_eq!(unsafe { libc::mkfifo(settings.as_ptr(), 0o600) }, 0);
        let mut config = GlobalConfig::default();
        config
            .vaults
            .insert("work".to_string(), VaultRegistration { path });
        config
            .save_to(&root.join("config-home/notesmith/config.toml"))
            .unwrap();
        let mut daemon = common::notesmith(root)
            .args(["daemon", "start", "--bind", "127.0.0.1:0"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let lockfile = if cfg!(target_os = "macos") {
            root.join("Library/Application Support/Notesmith/daemon.lock")
        } else {
            root.join("runtime/notesmith/daemon.lock")
        };
        let wait = |is_done: &mut dyn FnMut() -> bool| {
            (0..300).any(|_| is_done() || (std::thread::sleep(Duration::from_millis(100)), false).1)
        };
        let is_locked = wait(&mut || lockfile.exists());
        // SAFETY: this is the process that was started above, and nobody waited for it yet.
        let sent = unsafe { libc::kill(daemon.id() as libc::pid_t, signal) };
        let mut status = None;
        wait(&mut || {
            status = daemon.try_wait().unwrap();
            status.is_some()
        });
        let _ = daemon.kill();
        let _ = daemon.wait();

        assert!(is_locked && sent == 0);
        assert!(status.is_some_and(|status| status.success()), "{status:?}");
        assert!(!lockfile.exists(), "signal {signal}");
    }
}
