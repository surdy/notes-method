use std::fs;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use notesmith_config::GlobalConfig;
use notesmith_vault::{InFolder, notes_in_folder};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::access::FromThisComputer;
use crate::changed_folders::{Follower, in_place};
use crate::config_watcher::{SharedVaultWatchers, apply_config};
use crate::events::{self, EventType, VaultEvent};
use crate::server::{AppState, SharedAppState, vault_loading, vault_unavailable};
use crate::vault_folder::ConfigTurn;

use super::helpers::internal_error;

#[derive(Debug, Deserialize)]
pub struct AddVaultRequest {
    pub name: String,
    pub path: String,
    /// When true and `path` does not exist, the daemon will create the directory
    /// (recursively) before registering the vault. When false (default), a
    /// missing path returns 422.
    #[serde(default)]
    pub create: bool,
    /// Optional kit id (e.g. `work-notes`) to scaffold into the vault: config,
    /// templates, dashboards and the folder skeleton. Existing files are never
    /// overwritten. Omit for today's bare vault.
    #[serde(default)]
    pub kit: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateVaultRequest {
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct RemoveVaultQuery {
    #[serde(default)]
    pub delete_files: bool,
}

#[derive(Debug, Deserialize)]
pub struct SetDefaultRequest {
    pub name: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct ReindexVaultQuery {
    #[serde(default)]
    pub cache_only: bool,
    #[serde(default)]
    pub search_only: bool,
}

/// What is needed to change the list of vaults. Until the turn is dropped, nobody else changes
/// it or starts to follow it.
async fn config_turn(
    state: &SharedAppState,
) -> (std::path::PathBuf, SharedVaultWatchers, ConfigTurn) {
    let (config_path, watchers, problems) = {
        let state = state.read().await;
        (
            state.global_config_path.clone(),
            state.vault_watchers.clone(),
            state.vault_problems.clone(),
        )
    };
    (config_path, watchers, problems.config_turn().await)
}

fn check_name_is_free(config: &GlobalConfig, name: &str) -> Result<(), (StatusCode, Json<Value>)> {
    if !config.vaults.contains_key(name) {
        return Ok(());
    }
    let message = format!("Vault '{name}' already registered");
    let error = json!({ "error": "vault_exists", "message": message });
    Err((StatusCode::CONFLICT, Json(error)))
}

pub async fn list_vaults(
    State(state): State<SharedAppState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (config_path, problems) = {
        let state = state.read().await;
        (
            state.global_config_path.clone(),
            state.vault_problems.clone(),
        )
    };
    let config = GlobalConfig::load_from(&config_path).map_err(internal_error)?;
    let default_vault = config.effective_default().map(str::to_string);
    let vaults = config
        .vaults
        .iter()
        .map(|(name, registration)| {
            json!({
                "name": name,
                "path": registration.path,
                "is_default": default_vault.as_deref() == Some(name.as_str()),
                "problem": problems.message(name),
            })
        })
        .collect();
    Ok(Json(Value::Array(vaults)))
}

/// The folder of a vault can be read through the daemon, so only this route sets one, and only
/// for requests from this computer.
pub async fn add_vault(
    _: FromThisComputer,
    State(state): State<SharedAppState>,
    Json(body): Json<AddVaultRequest>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    let config_path = {
        let state = state.read().await;
        state.global_config_path.clone()
    };
    let config = GlobalConfig::load_from(&config_path).map_err(internal_error)?;
    check_name_is_free(&config, &body.name)?;

    let vault_path = std::path::PathBuf::from(&body.path);
    if !vault_path.exists() {
        if body.create {
            fs::create_dir_all(&vault_path).map_err(|error| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({
                        "error": "path_create_failed",
                        "message": format!("Failed to create '{}': {}", body.path, error)
                    })),
                )
            })?;
        } else {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(
                    json!({ "error": "path_not_found", "message": format!("Path '{}' does not exist", body.path) }),
                ),
            ));
        }
    } else if !vault_path.is_dir() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(
                json!({ "error": "path_not_directory", "message": format!("Path '{}' is not a directory", body.path) }),
            ),
        ));
    }

    // Create .notesmith/ dir if needed
    let notesmith_dir = vault_path.join(".notesmith");
    fs::create_dir_all(&notesmith_dir).map_err(internal_error)?;

    // Optionally scaffold a kit before the vault goes live, so the first index
    // pass already sees its templates and dashboards. Non-destructive: an
    // existing file is reported, never overwritten.
    let kit_report = match body.kit.as_deref() {
        Some(kit_id) => {
            let kit = notesmith_kit::Kit::builtin(kit_id).ok_or_else(|| {
                let available: Vec<&str> =
                    notesmith_kit::Kit::all().iter().map(|k| k.id()).collect();
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({
                        "error": "unknown_kit",
                        "message": format!("Unknown kit '{kit_id}'"),
                        "available": available,
                    })),
                )
            })?;
            let report = kit
                .apply(
                    &vault_path,
                    &notesmith_kit::ApplyOptions::for_vault(&body.name),
                )
                .map_err(internal_error)?;
            Some(json!({
                "id": kit.id(),
                "written": report.written,
                "skipped": report.skipped,
                "created_dirs": report.created_dirs,
            }))
        }
        None => None,
    };

    // Only now, because the folder can be on a slow drive. Another request may have been faster.
    let (config_path, vault_watchers, turn) = config_turn(&state).await;
    let mut config = GlobalConfig::load_from(&config_path).map_err(internal_error)?;
    check_name_is_free(&config, &body.name)?;
    config.vaults.insert(
        body.name.clone(),
        notesmith_config::VaultRegistration { path: vault_path },
    );
    config.save_to(&config_path).map_err(internal_error)?;

    // Load the new vault into the live engine map (and start its file watcher)
    // immediately, so `/api/v/{name}` routes work right away instead of 404ing
    // until the config watcher's debounce fires. The config watcher will still
    // fire from the on-disk change, but find the vault already live (a no-op).
    let loads = apply_config(&state, &vault_watchers, turn, Some(&body.name)).await;
    let load = loads.map_err(internal_error)?.remove(&body.name);
    if let Some(load) = load {
        let loaded = load.await.map_err(internal_error)?;
        loaded.map_err(|error| internal_error(format!("{error:#}")))?;
    }

    let mut response = json!({ "name": body.name, "status": "registered" });
    if let Some(kit) = kit_report {
        response["kit"] = kit;
    }
    Ok((StatusCode::CREATED, Json(response)))
}

pub async fn update_vault(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Json(body): Json<UpdateVaultRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (config_path, watchers, turn) = config_turn(&state).await;
    let mut config = GlobalConfig::load_from(&config_path).map_err(internal_error)?;

    let registration = config.vaults.remove(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "vault_not_found" })),
        )
    })?;

    let new_name = body.name.unwrap_or_else(|| vault_name.clone());

    if new_name != vault_name && config.vaults.contains_key(&new_name) {
        // Put the original back before returning error
        config.vaults.insert(vault_name, registration);
        return Err((
            StatusCode::CONFLICT,
            Json(
                json!({ "error": "vault_exists", "message": format!("Vault '{}' already exists", new_name) }),
            ),
        ));
    }

    // Update default_vault if it was the renamed vault
    if config.default_vault.as_deref() == Some(&vault_name) {
        config.default_vault = Some(new_name.clone());
    }

    config.vaults.insert(new_name.clone(), registration);
    config.save_to(&config_path).map_err(internal_error)?;
    if new_name == vault_name {
        emit_vaults_changed(&state, &new_name).await;
    } else {
        // The old name is not served any more when the answer goes out, and the new one is being
        // loaded. Everybody hears of both there.
        let applied = apply_config(&state, &watchers, turn, Some(&new_name)).await;
        applied.map_err(internal_error)?;
    }

    Ok(Json(json!({ "name": new_name, "status": "updated" })))
}

/// Everyone may take a vault off the list. Its files are deleted only for requests from this
/// computer.
pub async fn remove_vault(
    local: Result<FromThisComputer, (StatusCode, Json<Value>)>,
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Query(query): Query<RemoveVaultQuery>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    if query.delete_files && local.is_err() {
        return Err(FromThisComputer::refusal(FromThisComputer::DELETE_REFUSAL));
    }
    let (config_path, watchers, turn) = config_turn(&state).await;
    let mut config = GlobalConfig::load_from(&config_path).map_err(internal_error)?;

    let registration = config.vaults.remove(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "vault_not_found" })),
        )
    })?;
    let vault_path = registration.path;
    if query.delete_files && vault_path.exists() && !vault_path.is_dir() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "error": "path_not_directory",
                "message": format!("Path '{}' is not a directory", vault_path.display())
            })),
        ));
    }

    // If the removed vault was the default, pick a new one (first remaining
    // by sorted name for determinism), or clear it entirely if no vaults
    // remain. This lets the user delete the last vault without first having
    // to promote another to default.
    if config.default_vault.as_deref() == Some(vault_name.as_str()) {
        let next_default = {
            let mut names: Vec<&String> = config.vaults.keys().collect();
            names.sort();
            names.first().map(|name| (*name).clone())
        };
        config.default_vault = next_default;
    }

    config.save_to(&config_path).map_err(internal_error)?;
    // It is not served any more when the answer goes out, and everybody hears of that there.
    let applied = apply_config(&state, &watchers, turn, None).await;
    applied.map_err(internal_error)?;

    if query.delete_files && vault_path.exists() {
        fs::remove_dir_all(&vault_path).map_err(|error| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "error": "path_delete_failed",
                    "message": format!("Failed to delete '{}': {}", vault_path.display(), error)
                })),
            )
        })?;
    }

    Ok(StatusCode::NO_CONTENT)
}

pub async fn set_default_vault(
    State(state): State<SharedAppState>,
    Json(body): Json<SetDefaultRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (config_path, _, _turn) = config_turn(&state).await;
    let mut config = GlobalConfig::load_from(&config_path).map_err(internal_error)?;

    if !config.vaults.contains_key(&body.name) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(
                json!({ "error": "vault_not_found", "message": format!("Vault '{}' not registered", body.name) }),
            ),
        ));
    }

    config.default_vault = Some(body.name.clone());
    config.save_to(&config_path).map_err(internal_error)?;

    emit_vaults_changed(&state, &body.name).await;

    Ok(Json(json!({ "default_vault": body.name })))
}

/// Emit a `vaults.changed` SSE event so other windows (Settings UI, vault
/// switcher, etc.) refresh without requiring a restart.
async fn emit_vaults_changed(state: &SharedAppState, vault_name: &str) {
    let state = state.read().await;
    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(vault_name, EventType::VaultsChanged, ""),
    );
}

pub async fn reindex_vault(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Query(query): Query<ReindexVaultQuery>,
) -> Result<Json<Value>, Response> {
    if query.cache_only && query.search_only {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "error": "invalid_reindex_mode",
                "message": "cache_only and search_only cannot both be true"
            })),
        )
            .into_response());
    }

    let (root, cache, problems) = {
        let state = state.read().await;
        let vault = state.vaults.get(&vault_name);
        let vault = vault.ok_or_else(|| not_served(&state, &vault_name))?;
        (
            vault.root.clone(),
            vault.cache.clone(),
            state.vault_problems.clone(),
        )
    };
    let check = async || {
        let checked = problems.check_served(&vault_name, &root, &cache).await;
        checked.map_err(|problem| vault_unavailable(problem.to_string()).into_response())
    };
    // Without the lock, because a drive can take long to answer.
    check().await?;
    // The watcher waits, so that it does not write in between what it read before, and the
    // vault is not unloaded.
    let follower = Follower::new(&state, &vault_name).await;
    let InFolder {
        found: notes,
        unreadable,
    } = in_place(|| notes_in_folder(&root, ""));
    // Again, because it can go while the notes are read.
    check().await?;

    let state = state.read().await;
    let vault = state.vaults.get(&vault_name);
    let vault = vault.ok_or_else(|| not_served(&state, &vault_name))?;
    if !std::sync::Arc::ptr_eq(&vault.cache, &cache) {
        // Loaded anew meanwhile, and indexed with that.
        return Ok(reindexed(&vault_name, notes.len()));
    }
    vault
        .rebuilding
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let _rebuild_guard = RebuildGuard(&vault.rebuilding);

    let writing = follower.as_ref().map(Follower::writing).transpose();
    let _writing = writing.map_err(|error| internal_error(error).into_response())?;
    let unread = in_place(|| {
        let unread = vault.cache.unread(&vault_name, &unreadable, &notes)?;
        if !query.search_only {
            let periodic = &vault.vault_config.load().periodic;
            vault
                .cache
                .reindex_except(&vault_name, &unread, &notes, periodic)?;
        }
        if !query.cache_only {
            vault
                .search_index
                .reindex_except(&vault_name, &unread, &notes)?;
        }
        anyhow::Ok(unread)
    })
    .map_err(|error| internal_error(error).into_response())?;

    let now = chrono::Utc::now();
    let mut warnings = vault.parse_warnings.snapshot().warnings;
    warnings.retain(|warning| unread.contains(&warning.path));
    let new = notes
        .iter()
        .filter_map(|note| crate::parse_warnings::note_parse_warning(note, now));
    warnings.extend(new);
    vault.parse_warnings.replace_all(warnings);

    Ok(reindexed(&vault_name, notes.len()))
}

fn reindexed(vault_name: &str, notes: usize) -> Json<Value> {
    Json(json!({ "vault": vault_name, "status": "reindexed", "notes": notes }))
}

/// Why a vault is not among those that are served.
fn not_served(state: &AppState, vault_name: &str) -> Response {
    let problems = &state.vault_problems;
    match problems.message(vault_name) {
        Some(problem) if problems.is_loading(vault_name) => vault_loading(problem),
        Some(problem) => vault_unavailable(problem).into_response(),
        None => {
            let body = json!({ "error": "vault_not_found" });
            (StatusCode::NOT_FOUND, Json(body)).into_response()
        }
    }
}

struct RebuildGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for RebuildGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, fs, sync::Arc};

    use axum::{
        Json,
        extract::{Path, Query, State},
        http::StatusCode,
    };
    use chrono::Utc;
    use notesmith_config::{GlobalConfig, VaultConfig, VaultRegistration, migration};
    use notesmith_core::VaultEngine;
    use notesmith_index::{SearchIndex, VaultCache};
    use notesmith_vault::NativeVaultEngine;
    use tokio::sync::RwLock;

    use crate::{
        access::FromThisComputer,
        events::{EventBuffer, create_event_channel},
        server::{AppState, SharedAppState, VaultState},
        watcher::WatcherState,
    };

    use super::{
        AddVaultRequest, ReindexVaultQuery, RemoveVaultQuery, add_vault, reindex_vault,
        remove_vault,
    };

    fn minimal_state(config_path: std::path::PathBuf) -> SharedAppState {
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        Arc::new(RwLock::new(AppState {
            vaults: HashMap::new(),
            event_tx: create_event_channel().0,
            event_buffer: Arc::new(EventBuffer::new(crate::events::EVENT_BUFFER_CAPACITY)),
            dirs: crate::StorageDirs::under(config_path.parent().unwrap()),
            global_config_path: config_path,
            started_at: Utc::now(),
            sse_connection_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            shutdown_tx,
            shutdown_rx,
            mcp_services: Default::default(),
            transcripts: Default::default(),
            permissions: Default::default(),
            vault_watchers: Default::default(),
            vault_problems: Default::default(),
            access: Default::default(),
        }))
    }

    fn write_global_config(
        config_path: &std::path::Path,
        vault_name: &str,
        vault_root: std::path::PathBuf,
    ) {
        let mut config = GlobalConfig::default();
        config.default_vault = Some(vault_name.to_string());
        config.vaults.insert(
            vault_name.to_string(),
            VaultRegistration { path: vault_root },
        );
        config.save_to(config_path).unwrap();
    }

    #[tokio::test]
    async fn add_vault_loads_new_vault_into_live_map() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        GlobalConfig::default().save_to(&config_path).unwrap();
        let state = minimal_state(config_path.clone());

        let new_root = temp_dir.path().join("vaults").join("fresh");

        let (status, body) = add_vault(
            FromThisComputer::assumed(),
            State(state.clone()),
            Json(AddVaultRequest {
                name: "fresh".to_string(),
                path: new_root.to_string_lossy().into_owned(),
                create: true,
                kit: None,
            }),
        )
        .await
        .unwrap();

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body.0["status"], "registered");
        assert!(new_root.is_dir(), "create:true should create the directory");

        // The vault must be queryable via /api/v immediately — i.e. present in
        // the live engine map without waiting for the config-watcher debounce.
        let state = state.read().await;
        assert!(
            state.vaults.contains_key("fresh"),
            "new vault should be loaded into the live engine map by add_vault"
        );
    }

    #[tokio::test]
    async fn add_vault_answers_why_a_vault_cannot_be_loaded() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        GlobalConfig::default().save_to(&config_path).unwrap();
        let state = minimal_state(config_path);
        let cache_path = state
            .read()
            .await
            .dirs
            .cache_path_for_vault("fresh")
            .unwrap();
        fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
        rusqlite::Connection::open(&cache_path)
            .unwrap()
            .execute_batch("CREATE TABLE v_notes (a)")
            .unwrap();

        let (status, body) = add_vault(
            FromThisComputer::assumed(),
            State(state),
            Json(AddVaultRequest {
                name: "fresh".to_string(),
                path: temp_dir.path().join("fresh").to_string_lossy().into_owned(),
                create: true,
                kit: None,
            }),
        )
        .await
        .unwrap_err();

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        let error = body.0["error"].as_str().unwrap();
        assert!(error.contains("rebuilt from the notes"), "{error}");
        assert!(error.contains("use DROP TABLE"), "{error}");
    }

    #[tokio::test]
    async fn add_vault_scaffolds_the_requested_kit() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        GlobalConfig::default().save_to(&config_path).unwrap();
        let state = minimal_state(config_path.clone());

        let new_root = temp_dir.path().join("vaults").join("kitted");

        let (status, body) = add_vault(
            FromThisComputer::assumed(),
            State(state.clone()),
            Json(AddVaultRequest {
                name: "kitted".to_string(),
                path: new_root.to_string_lossy().into_owned(),
                create: true,
                kit: Some("work-notes".to_string()),
            }),
        )
        .await
        .unwrap();

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body.0["kit"]["id"], "work-notes");
        assert!(
            body.0["kit"]["written"]
                .as_array()
                .unwrap()
                .iter()
                .any(|path| path == ".notesmith/routing.yaml")
        );

        assert!(new_root.join(".notesmith/routing.yaml").is_file());
        assert!(
            new_root
                .join(".notesmith/templates/external-meeting.md")
                .is_file()
        );
        assert!(new_root.join("Meetings").is_dir());

        // The vault name reaches the scaffolded config, not the placeholder.
        let config = notesmith_config::VaultConfig::load_from_vault(&new_root).unwrap();
        assert_eq!(config.name, "kitted");
    }

    #[tokio::test]
    async fn add_vault_without_a_kit_stays_bare() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        GlobalConfig::default().save_to(&config_path).unwrap();
        let state = minimal_state(config_path.clone());

        let new_root = temp_dir.path().join("vaults").join("bare");

        let (_status, body) = add_vault(
            FromThisComputer::assumed(),
            State(state.clone()),
            Json(AddVaultRequest {
                name: "bare".to_string(),
                path: new_root.to_string_lossy().into_owned(),
                create: true,
                kit: None,
            }),
        )
        .await
        .unwrap();

        assert!(body.0.get("kit").is_none());
        assert!(new_root.join(".notesmith").is_dir());
        assert!(!new_root.join(".notesmith/routing.yaml").exists());
    }

    #[tokio::test]
    async fn add_vault_rejects_an_unknown_kit_without_registering() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        GlobalConfig::default().save_to(&config_path).unwrap();
        let state = minimal_state(config_path.clone());

        let new_root = temp_dir.path().join("vaults").join("nope");

        let (status, body) = add_vault(
            FromThisComputer::assumed(),
            State(state.clone()),
            Json(AddVaultRequest {
                name: "nope".to_string(),
                path: new_root.to_string_lossy().into_owned(),
                create: true,
                kit: Some("does-not-exist".to_string()),
            }),
        )
        .await
        .unwrap_err();

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body.0["error"], "unknown_kit");
        assert!(
            body.0["available"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("work-notes"))
        );

        let config = GlobalConfig::load_from(&config_path).unwrap();
        assert!(
            !config.vaults.contains_key("nope"),
            "a bad kit id must not leave a half-registered vault behind"
        );
    }

    #[tokio::test]
    async fn remove_vault_keeps_files_by_default() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        let vault_root = temp_dir.path().join("vault");
        fs::create_dir_all(vault_root.join("Notes")).unwrap();
        fs::write(vault_root.join("Notes/Keep.md"), "# Keep\n").unwrap();
        write_global_config(&config_path, "work", vault_root.clone());
        let state = minimal_state(config_path.clone());

        let status = remove_vault(
            Ok(FromThisComputer::assumed()),
            State(state),
            Path("work".to_string()),
            Query(RemoveVaultQuery::default()),
        )
        .await
        .unwrap();

        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(vault_root.join("Notes/Keep.md").exists());
        let config = GlobalConfig::load_from(&config_path).unwrap();
        assert!(!config.vaults.contains_key("work"));
    }

    #[tokio::test]
    async fn remove_vault_deletes_files_when_requested() {
        let temp_dir = tempfile::tempdir().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        let vault_root = temp_dir.path().join("vault");
        fs::create_dir_all(vault_root.join("Notes")).unwrap();
        fs::write(vault_root.join("Notes/Delete.md"), "# Delete\n").unwrap();
        write_global_config(&config_path, "work", vault_root.clone());
        let state = minimal_state(config_path.clone());

        let status = remove_vault(
            Ok(FromThisComputer::assumed()),
            State(state),
            Path("work".to_string()),
            Query(RemoveVaultQuery { delete_files: true }),
        )
        .await
        .unwrap();

        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(!vault_root.exists());
        let config = GlobalConfig::load_from(&config_path).unwrap();
        assert!(!config.vaults.contains_key("work"));
    }

    #[tokio::test]
    async fn reindex_vault_honors_cache_only_and_search_only_flags() {
        let temp_dir = tempfile::tempdir().unwrap();
        let vault_root = temp_dir.path().join("vault");
        fs::create_dir_all(vault_root.join("Inbox")).unwrap();
        fs::write(
            vault_root.join("Inbox/Existing.md"),
            "# Existing\n\nready\n",
        )
        .unwrap();

        let engine = NativeVaultEngine;
        let notes = engine.scan(&vault_root).unwrap();
        let vault_config =
            migration::load_and_migrate(&vault_root).unwrap_or_else(|_| VaultConfig {
                name: "work".to_string(),
                ..Default::default()
            });
        let cache = VaultCache::open_in_memory().unwrap();
        cache
            .reindex_with_periodic("work", &notes, &vault_config.periodic)
            .unwrap();
        let search_index = SearchIndex::open_in_memory().unwrap();
        search_index.reindex("work", &notes).unwrap();

        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let state: SharedAppState = Arc::new(RwLock::new(AppState {
            vaults: HashMap::from([(
                "work".to_string(),
                VaultState {
                    cache: Arc::new(cache),
                    search_index: Arc::new(search_index),
                    engine,
                    root: vault_root.clone(),
                    vault_config: arc_swap::ArcSwap::from_pointee(VaultConfig {
                        name: "work".to_string(),
                        ..Default::default()
                    }),
                    watcher_state: WatcherState::new(),
                    files: Default::default(),
                    template_engine: Arc::new(notesmith_templates::TemplateEngine::new(
                        vault_root.clone(),
                        None,
                    )),
                    rebuilding: std::sync::atomic::AtomicBool::new(false),
                    preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
                    parse_warnings: Default::default(),
                },
            )]),
            event_tx: create_event_channel().0,
            event_buffer: Arc::new(EventBuffer::new(crate::events::EVENT_BUFFER_CAPACITY)),
            dirs: crate::StorageDirs::under(temp_dir.path()),
            global_config_path: temp_dir.path().join("config.toml"),
            started_at: Utc::now(),
            sse_connection_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            shutdown_tx,
            shutdown_rx,
            mcp_services: Default::default(),
            transcripts: Default::default(),
            permissions: Default::default(),
            vault_watchers: Default::default(),
            vault_problems: Default::default(),
            access: Default::default(),
        }));

        fs::write(
            vault_root.join("Inbox/Cache Only.md"),
            "# Cache Only\n\ncache-only reindex\n",
        )
        .unwrap();

        let _ = reindex_vault(
            State(state.clone()),
            Path("work".to_string()),
            Query(ReindexVaultQuery {
                cache_only: true,
                search_only: false,
            }),
        )
        .await
        .unwrap();

        {
            let state = state.read().await;
            let vault = state.vaults.get("work").unwrap();
            let cache_count: i64 = vault
                .cache
                .connection()
                .query_row(
                    "SELECT COUNT(*) FROM notes WHERE path = 'Inbox/Cache Only.md'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap();
            assert_eq!(cache_count, 1);
            assert!(
                vault
                    .search_index
                    .search("cache-only reindex", 10)
                    .unwrap()
                    .is_empty()
            );
        }

        fs::write(
            vault_root.join("Inbox/Search Only.md"),
            "# Search Only\n\nsearch-only reindex\n",
        )
        .unwrap();

        let _ = reindex_vault(
            State(state.clone()),
            Path("work".to_string()),
            Query(ReindexVaultQuery {
                cache_only: false,
                search_only: true,
            }),
        )
        .await
        .unwrap();

        let state = state.read().await;
        let vault = state.vaults.get("work").unwrap();
        let cache_count: i64 = vault
            .cache
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM notes WHERE path = 'Inbox/Search Only.md'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        assert_eq!(cache_count, 0);
        let search_results = vault
            .search_index
            .search("search-only reindex", 10)
            .unwrap();
        assert!(
            search_results
                .iter()
                .any(|result| result.path == "Inbox/Search Only.md")
        );
    }
}
