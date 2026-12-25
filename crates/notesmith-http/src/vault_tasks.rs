//! What runs for a vault besides answering requests, and reads its settings once: the daily
//! note and the git sync. Hooks do the same in [`crate::hooks`].
//!
//! A vault can be loaded long after the start, because it was added, or its drive was
//! connected. Whoever loads or unloads one sends [`EventType::VaultsChanged`] afterwards.

use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

use notesmith_git::timers::{GitTimerConfig, start_git_timers};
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
    {
        let app = state.read().await;
        running.retain(|name, tasks| {
            let live = app.vaults.get(name);
            live.is_some_and(|vault| tasks.cache.as_ptr() == Arc::as_ptr(&vault.cache))
        });
        for (name, vault) in &app.vaults {
            if !running.contains_key(name) {
                let config = vault.vault_config.load_full();
                let cache = Arc::downgrade(&vault.cache);
                new.push((name.clone(), vault.root.clone(), config, cache));
            }
        }
    }
    for (name, root, config, cache) in new {
        let git = GitTimerConfig {
            vault_name: name.clone(),
            vault_root: root,
            config: config.git.clone(),
        };
        let mut tasks = start_git_timers(vec![git]).await;
        tasks.extend(start_daily_scheduler(state.clone(), &name, &config.daily));
        running.insert(name, VaultTasks { cache, tasks });
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use notesmith_config::GlobalConfig;
    use tokio::sync::RwLock;

    use super::*;
    use crate::{StorageDirs, build_app_state, create_vault_state};

    async fn load(state: &SharedAppState, root: &Path) {
        let dirs = state.read().await.dirs.clone();
        let vault = create_vault_state("late", root, &dirs).unwrap();
        state.write().await.vaults.insert("late".to_string(), vault);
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
}
