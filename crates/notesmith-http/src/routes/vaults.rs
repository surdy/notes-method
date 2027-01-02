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
use crate::config_watcher::{SharedVaultWatchers, StartedLoads, apply_config, config_to_change};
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

/// A change of the list of vaults. Until this is dropped, nobody else changes it or starts to
/// follow it.
pub(crate) struct ConfigChange {
    config: GlobalConfig,
    config_path: std::path::PathBuf,
    watchers: SharedVaultWatchers,
    turn: ConfigTurn,
}

impl ConfigChange {
    pub(crate) async fn begin(state: &SharedAppState) -> Result<Self, (StatusCode, Json<Value>)> {
        let (config, turn) = config_to_change(state).await.map_err(|error| {
            let body = json!({ "error": "config_not_whole", "message": format!("{error:#}") });
            (StatusCode::SERVICE_UNAVAILABLE, Json(body))
        })?;
        let state = state.read().await;
        Ok(Self {
            config,
            config_path: state.global_config_path.clone(),
            watchers: state.vault_watchers.clone(),
            turn,
        })
    }

    fn save(&mut self) -> Result<(), (StatusCode, Json<Value>)> {
        self.save_with(|| {})
    }

    /// [`Self::save`], which calls `after` when the file is written.
    pub(crate) fn save_with(
        &mut self,
        after: impl FnOnce(),
    ) -> Result<(), (StatusCode, Json<Value>)> {
        let saved = self.config.save_to(&self.config_path);
        saved.map_err(internal_error)?;
        after();
        // Nothing about the file itself, as it can be the one of another program by now.
        *self.turn = Some(self.config.to_text().map_err(internal_error)?);
        Ok(())
    }

    /// Everybody hears of it, too.
    async fn save_and_apply(
        mut self,
        state: &SharedAppState,
        names: &[&String],
    ) -> Result<StartedLoads, (StatusCode, Json<Value>)> {
        self.save()?;
        let own = names.iter().map(|name| name.to_string()).collect();
        let (config, turn) = (self.config, self.turn);
        let applied = apply_config(state, &self.watchers, turn, config, Some(own)).await;
        applied.map_err(internal_error)
    }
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
    add_vault_with(&state, body, || {}).await
}

/// [`add_vault`], which calls `between` when the folder is ready.
pub(crate) async fn add_vault_with(
    state: &SharedAppState,
    body: AddVaultRequest,
    between: impl FnOnce(),
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    // Before a folder is made for a vault that cannot be added.
    let config = ConfigChange::begin(state).await?.config;
    check_name_is_free(&config, &body.name)?;

    let kit = body.kit.as_deref().map(|kit_id| {
        notesmith_kit::Kit::builtin(kit_id).ok_or_else(|| {
            let available: Vec<&str> = notesmith_kit::Kit::all().iter().map(|k| k.id()).collect();
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "error": "unknown_kit",
                    "message": format!("Unknown kit '{kit_id}'"),
                    "available": available,
                })),
            )
        })
    });
    let kit = kit.transpose()?;

    let vault_path = std::path::PathBuf::from(&body.path);
    // The drive can hang.
    let prepared = in_place(|| -> Result<_, (StatusCode, Json<Value>)> {
        #[cfg(test)]
        crate::changed_folders::hanging::ask("add", &vault_path);
        let is_new = !vault_path.exists();
        if is_new {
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
        let kit_report = match &kit {
            Some(kit) => {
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
        Ok((is_new, kit_report))
    });
    let (is_new, kit_report) = prepared?;

    between();
    // It stays, as something of the user may be in it already.
    let folder_stays = |(status, mut error): (StatusCode, Json<Value>)| {
        if is_new || kit.is_some() {
            let reason = error["message"].as_str().or(error["error"].as_str());
            let reason = reason.unwrap_or_default();
            error["message"] = json!(format!(
                "{reason} The folder '{}' is prepared and stays. Add it as a vault again when \
                 that is solved; this keeps all that is in it.",
                body.path
            ));
        }
        (status, error)
    };
    // Only now, because the folder can be on a slow drive. Another request may have been faster.
    let mut change = ConfigChange::begin(state).await.map_err(folder_stays)?;
    check_name_is_free(&change.config, &body.name).map_err(folder_stays)?;
    change.config.vaults.insert(
        body.name.clone(),
        notesmith_config::VaultRegistration { path: vault_path },
    );

    // Load the new vault into the live engine map (and start its file watcher)
    // immediately, so `/api/v/{name}` routes work right away instead of 404ing
    // until the config watcher's debounce fires. The config watcher will still
    // fire from the on-disk change, but find the vault already live (a no-op).
    let mut loads = change.save_and_apply(state, &[&body.name]).await?;
    if let Some(load) = loads.remove(&body.name) {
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
    let mut change = ConfigChange::begin(&state).await?;
    let config = &mut change.config;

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
    if new_name == vault_name {
        change.save()?;
        emit_vaults_changed(&state, &new_name).await;
    } else {
        // The old name is not served any more when the answer goes out, and the new one is being
        // loaded.
        let names = [&vault_name, &new_name];
        change.save_and_apply(&state, &names).await?;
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
    let mut change = ConfigChange::begin(&state).await?;
    let config = &mut change.config;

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

    // It is not served any more when the answer goes out.
    change.save_and_apply(&state, &[&vault_name]).await?;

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
    let mut change = ConfigChange::begin(&state).await?;
    let config = &mut change.config;

    if !config.vaults.contains_key(&body.name) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(
                json!({ "error": "vault_not_found", "message": format!("Vault '{}' not registered", body.name) }),
            ),
        ));
    }

    config.default_vault = Some(body.name.clone());
    change.save()?;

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
        others,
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
    let mut changed = Vec::new();
    let unread = in_place(|| {
        let unread = vault.cache.unread(&vault_name, &unreadable, &notes)?;
        if !query.search_only {
            let periodic = &vault.vault_config.load().periodic;
            let before = vault.cache.other_files_in_folder(&vault_name, "")?;
            vault
                .cache
                .set_other_files(&vault_name, &others, &unreadable)?;
            let after = vault.cache.other_files_in_folder(&vault_name, "")?;
            changed = before.symmetric_difference(&after).cloned().collect();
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

    // The watcher finds nothing new any more.
    if !changed.is_empty() {
        vault.files.mark_old();
        let event = VaultEvent::files_changed(&vault_name, changed);
        events::emit(&state.event_tx, &state.event_buffer, event);
    }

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
        let files = state.read().await.vaults["work"].files.clone();
        let has_picture = async || {
            let list = files.list(&vault_root).await.ok().unwrap();
            list.contains("Inbox/chart.png")
        };
        assert!(!has_picture().await);
        fs::write(vault_root.join("Inbox/chart.png"), "").unwrap();
        let mut events = state.read().await.event_tx.subscribe();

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
            // The watcher does not find the picture any more, so the pages that show it hear of it here.
            let paths = events.try_recv().unwrap().paths.unwrap();
            assert_eq!(paths, ["Inbox/chart.png"]);
            assert!(has_picture().await);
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
