//! What runs for a vault besides answering requests, and reads its settings once: the daily
//! note and the git sync. Hooks do the same in [`crate::hooks`].
//!
//! A vault can be loaded long after the start, because it was added, or its drive was
//! connected. Whoever loads or unloads one sends [`EventType::VaultsChanged`] afterwards.

use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

use notesmith_git::timers::{GitTimerConfig, IsReady, start_git_timers};
use notesmith_index::VaultCache;
use tokio::{sync::broadcast::error::RecvError, task::JoinHandle};

use crate::{events::EventType, scheduler::start_daily_scheduler, server::SharedAppState};

struct VaultTasks {
    /// Tells the loaded vault from another one that has its name now.
    cache: Weak<VaultCache>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for VaultTasks {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Run the tasks of every loaded vault, and keep up with the vaults that come and go.
pub(crate) async fn start_vault_tasks(state: SharedAppState) -> JoinHandle<()> {
    // Before the first look, so that no change is missed.
    let mut events = state.read().await.event_tx.subscribe();
    let mut running = HashMap::new();
    follow_vaults(&state, &mut running).await;
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) if event.event_type != EventType::VaultsChanged => {}
                Ok(_) | Err(RecvError::Lagged(_)) => follow_vaults(&state, &mut running).await,
                Err(RecvError::Closed) => break,
            }
        }
    })
}

async fn follow_vaults(state: &SharedAppState, running: &mut HashMap<String, VaultTasks>) {
    let mut new = Vec::new();
    let problems = {
        let app = state.read().await;
        running.retain(|name, tasks| {
            let live = app.vaults.get(name);
            live.is_some_and(|vault| tasks.cache.as_ptr() == Arc::as_ptr(&vault.cache))
        });
        for (name, vault) in &app.vaults {
            if !running.contains_key(name) {
                let config = vault.vault_config.load_full();
                new.push((
                    name.clone(),
                    vault.root.clone(),
                    config,
                    vault.cache.clone(),
                ));
            }
        }
        app.vault_problems.clone()
    };
    for (name, root, config, cache) in new {
        let is_ready: IsReady = {
            let cache = Arc::downgrade(&cache);
            let (problems, name, root) = (problems.clone(), name.clone(), root.clone());
            Arc::new(move || {
                let cache = cache.clone();
                let (problems, name, root) = (problems.clone(), name.clone(), root.clone());
                Box::pin(async move {
                    let Some(cache) = cache.upgrade() else {
                        return false;
                    };
                    problems.check_served(&name, &root, &cache).await.is_ok()
                })
            })
        };
        let cache = Arc::downgrade(&cache);
        let git = GitTimerConfig {
            vault_name: name.clone(),
            vault_root: root,
            config: config.git.clone(),
            is_ready,
            held_deletions: problems.held_deletions(&name),
        };
        let mut tasks = start_git_timers(vec![git]).await;
        tasks.extend(start_daily_scheduler(state.clone(), &name, &config.daily));
        running.insert(name, VaultTasks { cache, tasks });
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, time::Duration};

    use notesmith_config::GlobalConfig;
    use tokio::sync::RwLock;

    use super::*;
    use crate::{StorageDirs, build_app_state, create_vault_state};

    async fn load(state: &SharedAppState, root: &Path) {
        let dirs = state.read().await.dirs.clone();
        let vault = create_vault_state("late", root, &dirs).unwrap();
        let mut state = state.write().await;
        let held = notesmith_git::HeldDeletions::at_load(root);
        state.vault_problems.hold_deletions("late", held);
        state.vaults.insert("late".to_string(), vault);
    }

    #[tokio::test]
    async fn a_vault_that_is_loaded_late_gets_its_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        let config = "name = \"late\"\n[daily]\ngenerate_at = \"06:00\"\n\
                      [git]\nenabled = true\nauto_commit_every = \"1h\"\n";
        fs::write(root.join(".notesmith/vault.toml"), config).unwrap();
        notesmith_git::ops::init_repo(&root).unwrap();
        let dirs = StorageDirs::under(&dir.path().join("storage"));
        let state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
        let state = Arc::new(RwLock::new(state));

        let mut running = HashMap::new();
        follow_vaults(&state, &mut running).await;
        assert!(running.is_empty());

        load(&state, &root).await;
        follow_vaults(&state, &mut running).await;
        assert_eq!(running["late"].tasks.len(), 2);
        let first = running["late"].tasks[0].id();
        follow_vaults(&state, &mut running).await;
        assert_eq!(running["late"].tasks[0].id(), first);

        // Another vault under the same name does not keep the tasks of the first one.
        load(&state, &root).await;
        follow_vaults(&state, &mut running).await;
        assert_ne!(running["late"].tasks[0].id(), first);

        state.write().await.vaults.clear();
        follow_vaults(&state, &mut running).await;
        assert!(running.is_empty());
    }

    /// What is left of a vault with its repository elsewhere, for example.
    #[tokio::test]
    async fn git_commits_nothing_while_the_vault_has_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        let config = "name = \"late\"\n[git]\nenabled = true\nauto_commit_every = \"1s\"\n";
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        fs::write(root.join(".notesmith/vault.toml"), config).unwrap();
        fs::write(root.join("a.md"), "a").unwrap();
        notesmith_git::ops::init_repo(&root).unwrap();
        let commits = || notesmith_git::ops::log(&root, 9).unwrap().len();
        let dirs = StorageDirs::under(&dir.path().join("storage"));
        let state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
        let state = Arc::new(RwLock::new(state));
        load(&state, &root).await;
        let mut running = HashMap::new();

        fs::rename(root.join("a.md"), dir.path().join("a.md")).unwrap();
        fs::rename(root.join(".notesmith"), dir.path().join("settings")).unwrap();
        fs::write(root.join("left.json"), "{}").unwrap();
        follow_vaults(&state, &mut running).await;
        tokio::time::sleep(Duration::from_millis(3500)).await;
        assert_eq!(commits(), 1);

        // Half of it is there again: what is new counts, and nothing as deleted.
        fs::rename(dir.path().join("settings"), root.join(".notesmith")).unwrap();
        load(&state, &root).await;
        follow_vaults(&state, &mut running).await;
        for _ in 0..200 {
            if commits() > 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let status = notesmith_git::ops::status(&root).unwrap();
        assert_eq!(status.changed, ["a.md"]);
        assert!(status.untracked.is_empty());

        // The same for the commits that the app asks for.
        let commit = crate::routes::git::git_commit;
        let path = axum::extract::Path("late".to_string());
        let answer = commit(axum::extract::State(state.clone()), path, None).await;
        let answer = answer.unwrap().0;
        assert_eq!(answer["committed"], false);
        assert_eq!(answer["held"], serde_json::json!(["a.md"]));
        assert_eq!(commits(), 2);
    }
}
