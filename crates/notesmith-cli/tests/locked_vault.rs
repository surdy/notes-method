//! A daemon whose vault is locked by another process when it starts.

use std::{fs, process::Stdio, time::Duration};

use notesmith_config::{GlobalConfig, VaultRegistration};
use notesmith_index::VaultCache;

mod common;

async fn served_vaults(bind: &str) -> Vec<String> {
    let status = reqwest::get(format!("http://{bind}/api/status"))
        .await
        .unwrap();
    let status: serde_json::Value = status.json().await.unwrap();
    let vaults = status["vaults"].as_array().unwrap();
    vaults
        .iter()
        .map(|vault| vault["name"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn the_daemon_serves_a_locked_vault_once_it_is_free() {
    let temp_dir = tempfile::tempdir().unwrap();
    let root = temp_dir.path();
    let path = root.join("work");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("Note.md"), "# Note\n").unwrap();
    let mut config = GlobalConfig::default();
    config
        .vaults
        .insert("work".to_string(), VaultRegistration { path });
    config
        .save_to(&root.join("config-home/notesmith/config.toml"))
        .unwrap();

    let cache = VaultCache::open(
        &root
            .join("cache-home/notesmith/work")
            .join(notesmith_index::versions::cache_file_name()),
    )
    .unwrap();
    cache.connection().execute_batch("BEGIN IMMEDIATE").unwrap();

    let (mut daemon, bind) = common::spawn_daemon_retrying(|bind| {
        common::notesmith(root)
            .args(["daemon", "start", "--bind", bind])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    })
    .await;
    let while_locked = served_vaults(&bind).await;
    cache.connection().execute_batch("ROLLBACK").unwrap();

    let mut once_free = Vec::new();
    for _ in 0..600 {
        once_free = served_vaults(&bind).await;
        if !once_free.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    daemon.kill().unwrap();
    daemon.wait().unwrap();

    assert!(while_locked.is_empty(), "{while_locked:?}");
    assert_eq!(once_free, ["work"]);
}
