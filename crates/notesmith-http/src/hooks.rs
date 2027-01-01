use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use notesmith_config::{HooksConfig, PeriodicNoteMatch};
use notesmith_core::PeriodKind;
use notesmith_hooks::{HookEvent, HookPayload, HookRunner, diff_fields, fire_hook};
use notesmith_index::VaultCache;
use tokio::sync::broadcast;

use crate::{
    events::{EventReceiver, EventType, VaultEvent},
    server::SharedAppState,
};

#[derive(Clone)]
pub struct HookVaultContext {
    pub vault_name: String,
    pub vault_root: PathBuf,
    pub hooks_config: HooksConfig,
    /// Cache handle used to snapshot note fields for on_field_change diffs.
    pub cache: Arc<VaultCache>,
}

/// Last-seen field values per note, per vault, for on_field_change diffing.
/// Seeded from the cache at listener start so the first change after a
/// daemon restart still fires.
type FieldBaselines = HashMap<String, HashMap<String, HashMap<String, String>>>;

pub fn start_hook_listener(
    event_rx: EventReceiver,
    vaults: Vec<HookVaultContext>,
    runner: HookRunner,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(run_hooks(event_rx, vaults, runner, None))
}

/// Run the hooks of every loaded vault, also of those that are loaded later.
pub(crate) async fn start_vault_hooks(
    state: SharedAppState,
    runner: HookRunner,
) -> tokio::task::JoinHandle<()> {
    // Before the first look, so that no change is missed.
    let event_rx = state.read().await.event_tx.subscribe();
    let mut vaults = Vec::new();
    follow_vaults(&state, &mut vaults).await;
    tokio::spawn(run_hooks(event_rx, vaults, runner, Some(state)))
}

/// Bring `vaults` up to date with the loaded ones, and return the names of the others.
async fn follow_vaults(state: &SharedAppState, vaults: &mut Vec<HookVaultContext>) -> Vec<String> {
    let state = state.read().await;
    let mut gone = Vec::new();
    vaults.retain(|known| {
        let live = state.vaults.get(&known.vault_name);
        let is_live = live.is_some_and(|vault| Arc::ptr_eq(&vault.cache, &known.cache));
        if !is_live {
            gone.push(known.vault_name.clone());
        }
        is_live
    });
    for (name, vault) in &state.vaults {
        if !vaults.iter().any(|known| known.vault_name == *name) {
            vaults.push(HookVaultContext {
                vault_name: name.clone(),
                vault_root: vault.root.clone(),
                hooks_config: vault.vault_config.load().hooks.clone(),
                cache: vault.cache.clone(),
            });
        }
    }
    gone
}

/// Remember the fields of the notes of vaults that are new here.
fn add_baselines(vaults: &[HookVaultContext], baselines: &mut FieldBaselines) {
    for ctx in vaults {
        if ctx.hooks_config.on_field_change.is_some() && !baselines.contains_key(&ctx.vault_name) {
            baselines.insert(ctx.vault_name.clone(), load_vault_fields(ctx));
        }
    }
}

/// With `state`, `vaults` follow the ones that are loaded.
async fn run_hooks(
    mut event_rx: EventReceiver,
    mut vaults: Vec<HookVaultContext>,
    runner: HookRunner,
    state: Option<SharedAppState>,
) {
    let mut baselines = FieldBaselines::new();
    add_baselines(&vaults, &mut baselines);

    loop {
        let received = event_rx.recv().await;
        let vaults_changed = match &received {
            Ok(event) => event.event_type == EventType::VaultsChanged,
            Err(broadcast::error::RecvError::Lagged(_)) => true,
            Err(broadcast::error::RecvError::Closed) => false,
        };
        if vaults_changed && let Some(state) = &state {
            for name in follow_vaults(state, &mut vaults).await {
                baselines.remove(&name);
            }
            add_baselines(&vaults, &mut baselines);
        }
        match received {
            Ok(event) => handle_event(&event, &vaults, &runner, &mut baselines).await,
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                tracing::warn!(skipped, "hook listener lagged behind event stream");
            }
            Err(broadcast::error::RecvError::Closed) => {
                tracing::info!("event channel closed, stopping hook listener");
                break;
            }
        }
    }
}

async fn handle_event(
    event: &VaultEvent,
    vaults: &[HookVaultContext],
    runner: &HookRunner,
    baselines: &mut FieldBaselines,
) {
    let Some(ctx) = vaults.iter().find(|vault| vault.vault_name == event.vault) else {
        return;
    };

    dispatch_field_change(ctx, event, runner, baselines).await;

    let (hook_event, script) = match event.event_type {
        EventType::NoteCreated => (
            HookEvent::OnNoteCreate,
            ctx.hooks_config.on_note_create.as_deref(),
        ),
        EventType::NoteUpdated => (
            HookEvent::OnNoteUpdate,
            ctx.hooks_config.on_note_update.as_deref(),
        ),
        EventType::DailyCreated | EventType::PeriodicCreated => (
            HookEvent::OnPeriodicCreate,
            ctx.hooks_config
                .on_periodic_create
                .as_deref()
                .or(ctx.hooks_config.on_daily_create.as_deref()),
        ),
        _ => return,
    };

    let Some(script_path) = script else {
        return;
    };

    let periodic = if hook_event == HookEvent::OnPeriodicCreate {
        detect_periodic_note(ctx, &event.path)
    } else {
        None
    };

    let payload = HookPayload {
        event: hook_event.as_str().to_string(),
        vault: event.vault.clone(),
        path: event.path.clone(),
        frontmatter: None,
        source: None,
        rule_id: None,
        from_path: None,
        to_path: None,
        mutations: None,
        period_kind: periodic.as_ref().map(|periodic| periodic.kind.to_string()),
        period_key: periodic.as_ref().map(|periodic| periodic.key.clone()),
        old_status: None,
        new_status: None,
        task_text: None,
        changes: None,
    };

    fire_hook(runner, &ctx.vault_root, script_path, payload).await;
}

/// Diff the note's watched fields against the last-seen baseline and fire
/// on_field_change when they differ. Creation seeds the baseline without
/// firing; deletion drops it.
async fn dispatch_field_change(
    ctx: &HookVaultContext,
    event: &VaultEvent,
    runner: &HookRunner,
    baselines: &mut FieldBaselines,
) {
    let Some(script_path) = ctx.hooks_config.on_field_change.as_deref() else {
        return;
    };

    let vault_baseline = baselines.entry(ctx.vault_name.clone()).or_default();
    match event.event_type {
        EventType::NoteDeleted => {
            vault_baseline.remove(&event.path);
            return;
        }
        EventType::NoteCreated | EventType::NoteCaptured | EventType::NoteClipped => {
            let fields = load_note_fields(ctx, &event.path);
            vault_baseline.insert(event.path.clone(), fields);
            return;
        }
        // It moved with its folder, and its fields are the same as before.
        EventType::NoteMoved if event.from.is_some() => {
            let fields = event
                .from
                .as_ref()
                .and_then(|from| vault_baseline.remove(from))
                .unwrap_or_else(|| load_note_fields(ctx, &event.path));
            vault_baseline.insert(event.path.clone(), fields);
            return;
        }
        EventType::NoteUpdated | EventType::NoteMoved => {}
        // Too many notes changed at once to name them.
        EventType::CacheRebuilt => {
            *vault_baseline = load_vault_fields(ctx);
            return;
        }
        _ => return,
    }

    let new_fields = load_note_fields(ctx, &event.path);
    let old_fields = vault_baseline
        .insert(event.path.clone(), new_fields.clone())
        .unwrap_or_default();

    let watch = ctx.hooks_config.watch_fields.clone();
    let changes = diff_fields(&old_fields, &new_fields, watch.as_deref());
    if changes.is_empty() {
        return;
    }

    let payload = HookPayload {
        event: HookEvent::OnFieldChange.as_str().to_string(),
        vault: ctx.vault_name.clone(),
        path: event.path.clone(),
        frontmatter: None,
        source: None,
        rule_id: None,
        from_path: None,
        to_path: None,
        mutations: None,
        period_kind: None,
        period_key: None,
        old_status: None,
        new_status: None,
        task_text: None,
        changes: Some(changes),
    };

    fire_hook(runner, &ctx.vault_root, script_path, payload).await;
}

/// Load the (watched) fields of a single note from the cache, last value wins
/// per key.
fn load_note_fields(ctx: &HookVaultContext, path: &str) -> HashMap<String, String> {
    load_fields(ctx, Some(path))
        .remove(path)
        .unwrap_or_default()
}

/// Load the (watched) fields of every note in the vault, keyed by note path.
fn load_vault_fields(ctx: &HookVaultContext) -> HashMap<String, HashMap<String, String>> {
    load_fields(ctx, None)
}

fn load_fields(
    ctx: &HookVaultContext,
    path: Option<&str>,
) -> HashMap<String, HashMap<String, String>> {
    let watch = ctx.hooks_config.watch_fields.as_deref();
    let conn = ctx.cache.connection();
    let mut sql = String::from(
        "SELECT note_path, key, value FROM fields WHERE vault_name = ?1 AND source = 'frontmatter'",
    );
    if path.is_some() {
        sql.push_str(" AND note_path = ?2");
    }
    sql.push_str(" ORDER BY rowid");

    let mut result: HashMap<String, HashMap<String, String>> = HashMap::new();
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return result;
    };
    let rows = match path {
        Some(path) => stmt.query_map(rusqlite::params![ctx.vault_name, path], row_to_field),
        None => stmt.query_map(rusqlite::params![ctx.vault_name], row_to_field),
    };
    let Ok(rows) = rows else {
        return result;
    };
    for row in rows.flatten() {
        let (note_path, key, value) = row;
        if let Some(watch) = watch {
            if !watch.contains(&key) {
                continue;
            }
        }
        result.entry(note_path).or_default().insert(key, value);
    }
    result
}

fn row_to_field(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, String, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

fn detect_periodic_note(ctx: &HookVaultContext, path: &str) -> Option<PeriodicNoteMatch> {
    let config = notesmith_config::migration::load_and_migrate(&ctx.vault_root).ok()?;
    config.periodic.match_note_path(path).or_else(|| {
        if path.ends_with(".md") {
            let stem = path.rsplit('/').next()?.strip_suffix(".md")?;
            let (period_start, period_end) = PeriodKind::Daily.bounds_for_key(stem)?;
            Some(PeriodicNoteMatch {
                kind: PeriodKind::Daily,
                key: stem.to_string(),
                period_start,
                period_end,
            })
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{EventType, VaultEvent};
    use notesmith_core::VaultEngine;
    use notesmith_vault::NativeVaultEngine;
    use std::time::Duration;

    fn reindex(cache: &VaultCache, root: &std::path::Path) {
        let notes = NativeVaultEngine.scan(root).unwrap();
        cache.reindex("test-vault", &notes).unwrap();
    }

    fn note_updated(path: &str) -> VaultEvent {
        VaultEvent {
            id: None,
            vault: "test-vault".to_string(),
            event_type: EventType::NoteUpdated,
            path: path.to_string(),
            timestamp: "2026-07-19T00:00:00Z".to_string(),
            config: None,
            hash: None,
            from: None,
            paths: None,
        }
    }

    async fn wait_for(path: &std::path::Path, appear: bool) -> bool {
        for _ in 0..40 {
            if path.exists() == appear {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    #[tokio::test]
    async fn field_change_hook_fires_on_watched_field_transition() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("Streams")).unwrap();
        std::fs::write(
            root.join("Streams/renewal.md"),
            "---\nkind: stream\nstatus: active\n---\n# Renewal\n",
        )
        .unwrap();
        // The file is there only when all of it is, as the test reads it at once.
        std::fs::write(
            root.join("hook.sh"),
            "cat > hook-out.part && mv hook-out.part hook-out.json\n",
        )
        .unwrap();

        let cache = Arc::new(VaultCache::open_in_memory().unwrap());
        reindex(&cache, root);

        let ctx = HookVaultContext {
            vault_name: "test-vault".to_string(),
            vault_root: root.to_path_buf(),
            hooks_config: HooksConfig {
                on_field_change: Some("hook.sh".to_string()),
                watch_fields: Some(vec!["status".to_string()]),
                ..Default::default()
            },
            cache: cache.clone(),
        };
        let (tx, rx) = broadcast::channel(16);
        let _listener = start_hook_listener(rx, vec![ctx], HookRunner::default());
        tokio::time::sleep(Duration::from_millis(100)).await;

        // Body-only change: watched fields untouched, hook must not fire.
        std::fs::write(
            root.join("Streams/renewal.md"),
            "---\nkind: stream\nstatus: active\n---\n# Renewal\n\nMore notes.\n",
        )
        .unwrap();
        reindex(&cache, root);
        tx.send(note_updated("Streams/renewal.md")).unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            !root.join("hook-out.json").exists(),
            "hook must not fire for unwatched changes"
        );

        // Watched transition: active -> blocked fires with the diff. The
        // baseline was seeded from the cache at listener start, so this first
        // real transition is caught.
        std::fs::write(
            root.join("Streams/renewal.md"),
            "---\nkind: stream\nstatus: blocked\n---\n# Renewal\n\nMore notes.\n",
        )
        .unwrap();
        reindex(&cache, root);
        tx.send(note_updated("Streams/renewal.md")).unwrap();
        assert!(
            wait_for(&root.join("hook-out.json"), true).await,
            "hook should have fired for status change"
        );

        let payload: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("hook-out.json")).unwrap())
                .unwrap();
        assert_eq!(payload["event"], "on_field_change");
        assert_eq!(payload["path"], "Streams/renewal.md");
        let changes = payload["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["key"], "status");
        assert_eq!(changes[0]["old"], "active");
        assert_eq!(changes[0]["new"], "blocked");
        assert_eq!(changes[0]["action"], "change");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_hooks_of_a_vault_that_is_loaded_late_run() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        let script = root.join(".notesmith/scripts/hook.sh");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        let config = "name = \"late\"\n[hooks]\non_note_create = \".notesmith/scripts/hook.sh\"\n\
                      on_field_change = \".notesmith/scripts/hook.sh\"\n";
        std::fs::write(root.join(".notesmith/vault.toml"), config).unwrap();
        std::fs::write(&script, "#!/bin/sh\ntouch ran\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(root.join("a.md"), "---\nkey: one\n---\n").unwrap();

        let dirs = crate::StorageDirs::under(&dir.path().join("storage"));
        let state = crate::build_app_state(&Default::default(), &dirs).unwrap();
        let state = Arc::new(tokio::sync::RwLock::new(state));
        let mut vaults = Vec::new();
        assert!(follow_vaults(&state, &mut vaults).await.is_empty());
        assert!(vaults.is_empty());

        let vault = crate::create_vault_state("late", &root, &dirs).unwrap();
        let mut app = state.write().await;
        app.vaults.insert("late".to_string(), vault);
        drop(app);
        let mut baselines = FieldBaselines::new();
        follow_vaults(&state, &mut vaults).await;
        add_baselines(&vaults, &mut baselines);
        assert_eq!(baselines["late"]["a.md"]["key"], "one");
        // Loaded anew, for example with another path.
        let cache = Arc::new(notesmith_index::VaultCache::open_in_memory().unwrap());
        state.write().await.vaults.get_mut("late").unwrap().cache = cache.clone();
        assert_eq!(follow_vaults(&state, &mut vaults).await, ["late"]);
        assert!(Arc::ptr_eq(&vaults[0].cache, &cache));
        state.write().await.vaults.clear();
        assert_eq!(follow_vaults(&state, &mut vaults).await, ["late"]);

        // The whole way: the listener starts first, then the vault is loaded.
        let listener = start_vault_hooks(state.clone(), HookRunner::default()).await;
        let vault = crate::create_vault_state("late", &root, &dirs).unwrap();
        let mut app = state.write().await;
        app.vaults.insert("late".to_string(), vault);
        let events = app.event_tx.clone();
        drop(app);
        let send = |kind, path| events.send(VaultEvent::new("late", kind, path)).unwrap();
        send(EventType::VaultsChanged, "");
        for _ in 0..40 {
            // More than once: the system refuses to run a script that another test, which
            // starts a program at the same moment, still has open.
            send(EventType::NoteCreated, "a.md");
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            if root.join("ran").exists() {
                break;
            }
        }
        assert!(root.join("ran").exists());
        listener.abort();
    }

    #[tokio::test]
    async fn notes_that_moved_with_their_folder_run_no_hook_and_keep_their_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let write = |path: &str, status: &str| {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), format!("---\nstatus: {status}\n---\n")).unwrap();
        };
        write("a/n.md", "active");
        std::fs::write(root.join("hook.sh"), "cat >> out.json; echo >> out.json\n").unwrap();
        let cache = Arc::new(VaultCache::open_in_memory().unwrap());
        reindex(&cache, root);
        let ctx = HookVaultContext {
            vault_name: "test-vault".to_string(),
            vault_root: root.to_path_buf(),
            hooks_config: HooksConfig {
                on_note_create: Some("hook.sh".to_string()),
                on_note_update: Some("hook.sh".to_string()),
                on_periodic_create: Some("hook.sh".to_string()),
                on_field_change: Some("hook.sh".to_string()),
                ..Default::default()
            },
            cache: cache.clone(),
        };
        let (tx, rx) = broadcast::channel(16);
        let _listener = start_hook_listener(rx, vec![ctx], HookRunner::default());
        // It reads the fields when it starts, not before.
        tokio::time::sleep(Duration::from_millis(150)).await;

        std::fs::rename(root.join("a"), root.join("b")).unwrap();
        reindex(&cache, root);
        let event = |event_type, path| VaultEvent::new("test-vault", event_type, path);
        tx.send(event(EventType::NoteMoved, "b/n.md").with_from("a/n.md"))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        // So many notes at once that they are not named.
        std::fs::rename(root.join("b"), root.join("c")).unwrap();
        reindex(&cache, root);
        tx.send(event(EventType::CacheRebuilt, "")).unwrap();
        // Files that are no notes, and one that looks like a note.
        let paths = vec!["a.png".to_string(), "c/n.md".to_string()];
        tx.send(VaultEvent::files_changed("test-vault", paths))
            .unwrap();
        tx.send(event(EventType::FileChanged, "c/n.md")).unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!root.join("out.json").exists());

        write("c/n.md", "blocked");
        reindex(&cache, root);
        tx.send(event(EventType::NoteUpdated, "c/n.md")).unwrap();
        assert!(wait_for(&root.join("out.json"), true).await);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let out = std::fs::read_to_string(root.join("out.json")).unwrap();
        assert!(out.contains("\"old\":\"active\""), "{out}");
        assert_eq!(
            out.lines().filter(|line| !line.is_empty()).count(),
            2,
            "{out}"
        );
    }
}
