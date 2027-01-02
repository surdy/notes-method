use std::{
    collections::HashMap,
    future::Future,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize},
    },
    time::Duration,
};

use anyhow::{Context, anyhow};
use arc_swap::ArcSwap;
use axum::extract::{
    Path as AxumPath, RawPathParams, Request, State, rejection::RawPathParamsRejection,
};
use axum::http::{Method, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::{
    Json, Router, ServiceExt,
    routing::{any, delete, get, post},
};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use notesmith_config::{DaemonLockfile, GlobalConfig, VaultConfig, migration};
use notesmith_git::HeldDeletions;
use notesmith_index::{IsWanted, SearchIndex, VaultCache, WaitBudget, versions, with_advice};
use notesmith_permission::PermissionGrantStore;
use notesmith_transcript::TranscriptStore;
use notesmith_vault::{FileStamp, InFolder, NativeVaultEngine, notes_in_folder};
use tokio::{
    net::TcpListener,
    sync::{RwLock, watch},
};
use tower_http::services::{ServeDir, ServeFile};

use crate::routes::*;
use crate::{
    access::{AccessPolicy, GuardedRouter},
    config_watcher::{SharedVaultWatchers, watch_global_config},
    events,
    storage::StorageDirs,
    vault_files::VaultFiles,
    vault_folder::{VaultProblems, check_indexed_vault_folder, check_vault_folder_in_time},
    watcher::WatcherState,
};

pub struct VaultState {
    pub cache: Arc<VaultCache>,
    pub search_index: Arc<SearchIndex>,
    pub engine: NativeVaultEngine,
    pub root: PathBuf,
    pub vault_config: ArcSwap<VaultConfig>,
    pub watcher_state: WatcherState,
    /// Which files are in the vault, of any kind.
    pub files: Arc<VaultFiles>,
    pub rebuilding: AtomicBool,
    pub template_engine: Arc<notesmith_templates::TemplateEngine>,
    pub preview_signing_key: Arc<[u8; blake3::KEY_LEN]>,
    /// Bounded per-vault accumulator of parse warnings (malformed frontmatter,
    /// etc.) surfaced through `GET /api/status` (issue #92, ADR 0009).
    pub parse_warnings: Arc<crate::parse_warnings::ParseWarnings>,
}

/// The parts of a [`VaultState`] that render templates and prompts.
///
/// Their queries and scripts can take many seconds. Whoever renders does it with these, after
/// the lock of the [`AppState`] is released: a change of the vaults would wait for the lock, and
/// every other request for the change.
pub struct Renderer {
    pub root: PathBuf,
    pub config: Arc<VaultConfig>,
    pub templates: Arc<notesmith_templates::TemplateEngine>,
    pub engine: NativeVaultEngine,
    pub cache: Arc<VaultCache>,
}

impl VaultState {
    pub fn renderer(&self) -> Renderer {
        Renderer {
            root: self.root.clone(),
            config: self.vault_config.load_full(),
            templates: self.template_engine.clone(),
            engine: NativeVaultEngine,
            cache: self.cache.clone(),
        }
    }
}

pub struct AppState {
    pub vaults: HashMap<String, VaultState>,
    pub event_tx: events::EventSender,
    pub event_buffer: Arc<events::EventBuffer>,
    pub global_config_path: PathBuf,
    /// Where files that belong to no vault are kept.
    pub dirs: StorageDirs,
    pub started_at: DateTime<Utc>,
    pub sse_connection_count: Arc<AtomicUsize>,
    pub shutdown_tx: watch::Sender<bool>,
    pub shutdown_rx: watch::Receiver<bool>,
    pub mcp_services: McpServiceCache,
    /// Daemon-owned, durable per-vault chat transcript store (ADR 0012
    /// Decision 13). Lives outside vaults and outside the rebuildable index
    /// cache so chat history survives restarts and reindexes.
    pub transcripts: Arc<TranscriptStore>,
    /// Daemon-owned, durable per-vault store of persisted "Always Allow" agent
    /// write grants (issue #189). Like transcripts it lives in the data dir so
    /// grants survive daemon/app restarts; consulted by the desktop frontend to
    /// pre-seed a session's permission state.
    pub permissions: Arc<PermissionGrantStore>,
    /// Live per-vault filesystem watchers, keyed by vault name. This is the same
    /// `Arc` shared with the global config watcher, so vaults registered via the
    /// HTTP API can be loaded into the engine map *and* file-watched immediately
    /// (see `routes::vaults::add_vault`) instead of waiting for the config
    /// watcher's debounce window.
    pub vault_watchers: SharedVaultWatchers,
    /// Why registered vaults are not in `vaults`, and what else is known about their folders.
    pub vault_problems: VaultProblems,
    /// The host names and origins that may use the daemon.
    pub access: Arc<AccessPolicy>,
}

impl Default for AppState {
    fn default() -> Self {
        let (event_tx, _) = tokio::sync::broadcast::channel(events::EVENT_CHANNEL_CAPACITY);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        Self {
            vaults: HashMap::new(),
            event_tx,
            event_buffer: Arc::new(events::EventBuffer::new(events::EVENT_BUFFER_CAPACITY)),
            global_config_path: default_global_config_path(),
            dirs: StorageDirs::standard(),
            started_at: Utc::now(),
            sse_connection_count: Arc::new(AtomicUsize::new(0)),
            shutdown_tx,
            shutdown_rx,
            mcp_services: McpServiceCache::default(),
            transcripts: Arc::new(
                TranscriptStore::open_in_memory()
                    .expect("in-memory transcript store should always open"),
            ),
            permissions: Arc::new(
                PermissionGrantStore::open_in_memory()
                    .expect("in-memory permission store should always open"),
            ),
            vault_watchers: Default::default(),
            vault_problems: Default::default(),
            access: Default::default(),
        }
    }
}

pub type SharedAppState = Arc<RwLock<AppState>>;

/// Cache of per-vault MCP-over-HTTP services, keyed by `(vault_name, read_only)`.
///
/// rmcp's [`notesmith_mcp::NotesmithHttpService`] holds per-session state, so a
/// single instance must be reused across requests for a given vault/mode rather
/// than rebuilt per request. Services are created lazily on first request (so
/// vaults added after the daemon starts are reachable without a restart) and
/// evicted when a vault is removed or its path changes.
pub type McpServiceCache = Arc<Mutex<HashMap<(String, bool), notesmith_mcp::NotesmithHttpService>>>;

pub fn build_router(state: AppState) -> GuardedRouter {
    build_router_with_app_dir(state, app_build_dir())
}

fn build_router_with_app_dir(state: AppState, app_dir: PathBuf) -> GuardedRouter {
    let access = state.access.clone();
    GuardedRouter::new(routes(Arc::new(RwLock::new(state)), app_dir), access)
}

/// Every route of the daemon. Serve it only as a [`GuardedRouter`].
pub(crate) fn routes(state: SharedAppState, app_dir: PathBuf) -> Router {
    let index_path = app_dir.join("index.html");
    let app_service = ServeDir::new(app_dir)
        .append_index_html_on_directories(true)
        .fallback(ServeFile::new(index_path));

    let explain_missing = || middleware::from_fn_with_state(state.clone(), explain_missing_vault);
    // By itself, because without a proof not even the vault is looked up.
    let files = Router::new()
        .route("/api/v/{vault}/file/{*path}", get(get_file))
        .route_layer(explain_missing())
        .route_layer(middleware::from_fn(need_proof));

    Router::new()
        .route("/ping", get(ping))
        .route("/api/status", get(crate::routes::status::get_status))
        .route("/admin/logs", get(crate::routes::admin::get_logs))
        .route("/admin/shutdown", post(crate::routes::admin::shutdown))
        .route("/admin/restart", post(crate::routes::admin::restart))
        .route("/api/capabilities", get(get_capabilities))
        .route("/api/app/kits", get(crate::routes::kits::list_kits))
        .route("/api/app/vaults", get(list_vaults).post(add_vault))
        .route(
            "/api/app/vaults/{name}",
            axum::routing::put(update_vault).delete(remove_vault),
        )
        .route(
            "/api/app/default-vault",
            axum::routing::put(set_default_vault),
        )
        .route("/api/app/vaults/{name}/reindex", post(reindex_vault))
        .route("/api/v/{vault}/notes", get(list_notes).post(create_note))
        .route(
            "/api/v/{vault}/notes/{*path}",
            get(get_note)
                .put(put_note)
                .patch(patch_note)
                .delete(delete_note),
        )
        .route("/api/v/{vault}/html/{*path}", get(render_note_html))
        .route("/api/v/{vault}/page/{*path}", get(get_note_page))
        .route("/api/v/{vault}/copy/{*path}", get(get_note_copy))
        .route("/api/v/{vault}/notes-append/{*path}", post(append_note))
        .route(
            "/api/v/{vault}/notes-section/{*path}",
            post(update_managed_section),
        )
        .route("/api/v/{vault}/notes-move/{*path}", post(move_note))
        .route("/api/v/{vault}/notes-rename/{*path}", post(rename_note))
        .route("/api/v/{vault}/capture", post(capture_note))
        .route("/api/v/{vault}/clip", post(clip_note))
        .route("/api/v/{vault}/search", get(search_notes))
        .route("/api/v/{vault}/related/{*path}", get(related_notes))
        .route(
            "/api/v/{vault}/sidebar-config",
            get(get_sidebar_config).put(put_sidebar_config),
        )
        .route(
            "/api/v/{vault}/config",
            get(get_vault_config).put(put_vault_config),
        )
        .route("/api/v/{vault}/fields", get(get_fields))
        .route(
            "/api/v/{vault}/fields/{key}/suggest",
            get(suggest_field_values),
        )
        .route("/api/v/{vault}/folders", get(get_folders))
        .route("/api/v/{vault}/folder-notes", get(get_folder_notes))
        .route("/api/v/{vault}/folders-rename/{*path}", post(rename_folder))
        .route("/api/v/{vault}/query/sql", post(execute_sql_query))
        .route(
            "/api/v/{vault}/embeddings/stats",
            get(crate::routes::embeddings::get_embedding_stats),
        )
        .route("/api/v/{vault}/tasks", get(list_tasks).post(create_task))
        .route("/api/v/{vault}/tasks/toggle", post(toggle_task_status))
        .route("/api/v/{vault}/templates", get(list_templates))
        .route(
            "/api/v/{vault}/templates/{name}/render",
            post(render_template),
        )
        .route(
            "/api/v/{vault}/templates/{name}/instantiate",
            post(instantiate_template),
        )
        .route(
            "/api/v/{vault}/prompts",
            get(crate::routes::prompts::list_prompts),
        )
        .route(
            "/api/v/{vault}/customizations",
            get(crate::routes::customizations::list_customizations),
        )
        .route("/api/v/{vault}/route/preview", post(route_preview))
        .route("/api/v/{vault}/route/apply", post(route_apply))
        .route("/api/v/{vault}/git/status", get(git_status))
        .route("/api/v/{vault}/git/init", post(git_init))
        .route("/api/v/{vault}/git/log", get(git_log))
        .route("/api/v/{vault}/git/diff/{sha}", get(git_diff))
        .route("/api/v/{vault}/git/commit", post(git_commit))
        .route("/api/v/{vault}/git/sync", post(git_sync))
        .route(
            "/api/v/{vault}/daily/{date}",
            get(get_daily_note).post(create_daily_note),
        )
        .route(
            "/api/v/{vault}/daily/agent-create",
            post(agent_create_daily),
        )
        .route(
            "/api/v/{vault}/agent-prompts/{name}",
            get(crate::routes::agent_prompts::render_agent_prompt),
        )
        .route(
            "/api/v/{vault}/periodic/{kind}/current",
            get(get_current_periodic_note).post(ensure_current_periodic_note),
        )
        .route(
            "/api/v/{vault}/periodic/{kind}/list",
            get(list_periodic_notes),
        )
        .route("/api/v/{vault}/jobs", get(crate::routes::jobs::list_jobs))
        .route(
            "/api/v/{vault}/jobs/{name}/run",
            post(crate::routes::jobs::run_job),
        )
        .route("/api/v/{vault}/events", get(vault_events))
        .route(
            "/api/v/{vault}/agent/threads",
            get(crate::routes::transcripts::list_threads)
                .post(crate::routes::transcripts::create_thread),
        )
        .route(
            "/api/v/{vault}/agent/threads/{thread_id}",
            get(crate::routes::transcripts::get_thread)
                .delete(crate::routes::transcripts::delete_thread),
        )
        .route(
            "/api/v/{vault}/agent/threads/{thread_id}/rename",
            post(crate::routes::transcripts::rename_thread),
        )
        .route(
            "/api/v/{vault}/agent/threads/{thread_id}/session",
            post(crate::routes::transcripts::set_thread_session),
        )
        .route(
            "/api/v/{vault}/agent/threads/{thread_id}/messages",
            get(crate::routes::transcripts::list_messages)
                .post(crate::routes::transcripts::append_message),
        )
        .route(
            "/api/v/{vault}/agent/permissions",
            get(crate::routes::permissions::list_grants)
                .post(crate::routes::permissions::grant_permission),
        )
        .route(
            "/api/v/{vault}/agent/permissions/{tool}",
            delete(crate::routes::permissions::revoke_permission),
        )
        .route("/mcp/{vault}", any(mcp_service_handler))
        .route("/mcp-ro/{vault}", any(mcp_ro_service_handler))
        .nest_service("/app", app_service)
        .layer(explain_missing())
        .merge(files)
        .layer(middleware::map_response(set_version_headers))
        .layer(middleware::map_response(set_cache_headers))
        .layer(middleware::from_fn(crate::page_policy::set_app_policy))
        .with_state(state)
}

/// Answer requests for a registered vault that is not loaded with the reason. The handlers
/// only know that there is no such vault.
///
/// A vault stays loaded for some seconds after its drive is gone. What is written meanwhile
/// would land where the drive belongs, so look at the folder before that. Reading may block a
/// thread for as long as a drive hangs, so it is refused when that is known.
async fn explain_missing_vault(
    State(state): State<SharedAppState>,
    params: Result<RawPathParams, RawPathParamsRejection>,
    request: Request,
    next: middleware::Next,
) -> Response {
    let params = params.ok();
    let vault = params
        .iter()
        .flatten()
        .find_map(|(name, value)| (name == "vault").then_some(value));
    if let Some(vault) = vault {
        if request.uri().path().starts_with("/mcp") {
            // Many MCP clients ask only once and then go without the tools.
            let loaded = async {
                while state.read().await.vault_problems.is_loading(vault) {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            };
            let _ = tokio::time::timeout(LONGEST_HOLD, loaded).await;
        }
        let (live, problems) = {
            let state = state.read().await;
            let live = state.vaults.get(vault);
            let live = live.map(|vault| (vault.root.clone(), vault.cache.clone()));
            (live, state.vault_problems.clone())
        };
        let problem = match &live {
            None => problems.message(vault),
            Some((root, _)) if request.method().is_safe() => {
                let problem = problems.no_answer(vault, root);
                problem.map(|problem| problem.to_string())
            }
            Some((root, cache)) => {
                let checked = problems.check_there(vault, root, cache).await;
                checked.err().map(|problem| problem.to_string())
            }
        };
        if let Some(message) = problem {
            if live.is_none() && problems.is_loading(vault) {
                return vault_loading(message);
            }
            return vault_unavailable(message).into_response();
        }
    }
    next.run(request).await
}

/// How long a request of an MCP client waits for its vault. Clients give up after about 30 s.
const LONGEST_HOLD: Duration = Duration::from_secs(20);

/// The answer for a vault that opens by itself soon. Nothing was done, so any request can be
/// sent again.
pub(crate) fn vault_loading(message: String) -> Response {
    let body = serde_json::json!({ "error": "vault_loading", "message": message });
    let retry = [(axum::http::header::RETRY_AFTER, "2")];
    (StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response()
}

/// The answer for a registered vault that cannot be used now.
pub(crate) fn vault_unavailable(message: String) -> (StatusCode, Json<serde_json::Value>) {
    let body = serde_json::json!({ "error": "vault_unavailable", "message": message });
    (StatusCode::SERVICE_UNAVAILABLE, Json(body))
}

async fn set_cache_headers(
    uri: axum::http::Uri,
    mut response: axum::response::Response,
) -> axum::response::Response {
    let path = uri.path();
    if path.contains("/_app/immutable/") {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    } else if path.starts_with("/app") {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-cache, no-store, must-revalidate"),
        );
    }
    response
}

/// Tells the command line that it talks to a daemon.
pub(crate) const SERVER_VERSION: &str = "x-notesmith-server-version";

async fn set_version_headers(mut response: axum::response::Response) -> axum::response::Response {
    let headers = response.headers_mut();
    headers.insert(
        SERVER_VERSION,
        header::HeaderValue::from_static(env!("CARGO_PKG_VERSION")),
    );
    headers.insert(
        "X-Notesmith-Schema-Version",
        header::HeaderValue::from_static("1"),
    );
    response
}

fn app_build_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("NOTESMITH_APP_DIR") {
        return PathBuf::from(dir);
    }

    // Resolve relative to the binary location so the daemon works regardless of CWD.
    // Binary is at <workspace>/target/{debug,release}/notesmith — walk up to workspace root.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe
            .canonicalize()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        {
            // Try <exe_dir>/../../ui/app/build (for target/release/notesmith)
            let candidate = exe_dir.join("../../ui/app/build");
            if let Ok(resolved) = candidate.canonicalize() {
                return resolved;
            }
        }
    }

    // Fallback to relative path (works when CWD is workspace root)
    PathBuf::from("ui/app/build")
}

async fn wait_for_watch_shutdown(mut shutdown_rx: watch::Receiver<bool>) {
    while !*shutdown_rx.borrow() {
        if shutdown_rx.changed().await.is_err() {
            break;
        }
    }
}

async fn wait_for_shutdown_trigger<CtrlC, Sigterm>(
    shutdown_rx: watch::Receiver<bool>,
    ctrl_c: CtrlC,
    sigterm: Sigterm,
) where
    CtrlC: Future<Output = ()>,
    Sigterm: Future<Output = ()>,
{
    tokio::select! {
        _ = ctrl_c => {},
        _ = sigterm => {},
        _ = wait_for_watch_shutdown(shutdown_rx) => {},
    }
}

/// Listens at once, and waits for the first signal to stop when it is awaited.
fn stop_signal() -> anyhow::Result<impl Future<Output = ()> + Send> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut interrupt = signal(SignalKind::interrupt()).context("cannot hear SIGINT")?;
        let mut terminate = signal(SignalKind::terminate()).context("cannot hear SIGTERM")?;
        Ok(async move {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
            }
        })
    }

    #[cfg(windows)]
    {
        let mut ctrl_c = tokio::signal::windows::ctrl_c().context("cannot hear Ctrl+C")?;
        Ok(async move {
            let _ = ctrl_c.recv().await;
        })
    }
}

async fn wait_for_shutdown_signal(shutdown_rx: watch::Receiver<bool>) -> anyhow::Result<()> {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    {
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .map_err(|error| anyhow!("failed to listen for SIGTERM: {error}"))?;
        wait_for_shutdown_trigger(shutdown_rx, ctrl_c, async move {
            let _ = sigterm.recv().await;
        })
        .await;
    }

    #[cfg(not(unix))]
    {
        wait_for_shutdown_trigger(shutdown_rx, ctrl_c, std::future::pending::<()>()).await;
    }

    Ok(())
}

pub async fn serve_shared_with_listener(
    listener: TcpListener,
    state: SharedAppState,
    remove_lockfile_on_shutdown: bool,
) -> anyhow::Result<()> {
    let (shutdown_tx, shutdown_rx, access) = {
        let state = state.read().await;
        (
            state.shutdown_tx.clone(),
            state.shutdown_rx.clone(),
            state.access.clone(),
        )
    };

    let router = GuardedRouter::new(routes(state.clone(), app_build_dir()), access);

    // With the address of the peer, for `FromThisComputer`.
    let service = ServiceExt::<Request>::into_make_service_with_connect_info::<SocketAddr>(router);
    let (stopping, is_stopping) = tokio::sync::oneshot::channel();
    let served = axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            if let Err(error) = wait_for_shutdown_signal(shutdown_rx).await {
                tracing::warn!("graceful shutdown signal listener failed: {error}");
            }

            // A signal of the system does not tell the event streams. While one is open, this
            // process does not end, and the page at its other end does not look for the next one.
            let _ = shutdown_tx.send(true);

            if remove_lockfile_on_shutdown {
                if let Err(error) = DaemonLockfile::remove() {
                    tracing::warn!("failed to remove daemon lockfile during shutdown: {error}");
                }
                notesmith_index::stop_indexing();
            }
            let _ = stopping.send(());
        })
        .into_future();
    let too_long = async {
        if is_stopping.await.is_err() {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(LONGEST_STOP).await;
    };
    tokio::select! {
        served = served => served.context("failed to serve notesmith-http"),
        () = too_long => {
            tracing::warn!("stopping, although some requests are not answered yet");
            Ok(())
        }
    }
}

/// How long requests that are under way may take when the daemon stops. A drive that hangs
/// would keep them for good.
const LONGEST_STOP: Duration = Duration::from_secs(30);

pub async fn serve_with_listener(listener: TcpListener, state: AppState) -> anyhow::Result<()> {
    serve_shared_with_listener(listener, Arc::new(RwLock::new(state)), false).await
}

/// Resolve (lazily building and caching) the per-vault MCP-over-HTTP service.
///
/// Returns `None` when the vault is unknown. The service is created on first
/// request — so vaults added after the daemon starts are reachable without a
/// restart — and reused on subsequent requests so MCP session state persists.
async fn resolve_mcp_service(
    state: &SharedAppState,
    vault: &str,
    read_only: bool,
) -> Option<notesmith_mcp::NotesmithHttpService> {
    let key = (vault.to_string(), read_only);

    {
        let cache = state.read().await.mcp_services.clone();
        let guard = cache.lock().expect("mcp service cache poisoned");
        if let Some(service) = guard.get(&key) {
            return Some(service.clone());
        }
    }

    // Build outside the cache lock; constructing the service is synchronous and
    // must not hold the std mutex across the state read.
    let (service, cache) = {
        let app_state = state.read().await;
        let vault_state = app_state.vaults.get(vault)?;
        let ops: Arc<dyn notesmith_ops::Ops> = if read_only {
            Arc::new(notesmith_ops::ReadOnlyOps::new(local_ops_for(
                vault,
                vault_state,
            )))
        } else {
            Arc::new(local_ops_for(vault, vault_state))
        };
        (
            notesmith_mcp::streamable_http_service(ops),
            app_state.mcp_services.clone(),
        )
    };

    let mut guard = cache.lock().expect("mcp service cache poisoned");
    Some(guard.entry(key).or_insert(service).clone())
}

async fn dispatch_mcp(
    state: SharedAppState,
    vault: String,
    read_only: bool,
    request: Request,
) -> Response {
    let Some(service) = resolve_mcp_service(&state, &vault, read_only).await else {
        return (StatusCode::NOT_FOUND, format!("unknown vault: {vault}")).into_response();
    };
    // With GET a client listens for as long as it runs. Other requests get their answer.
    let is_listening = request.method() == Method::GET;
    let response = service.handle(request).await.map(axum::body::Body::new);
    if !is_listening {
        return response;
    }
    let mut shutdown_rx = state.read().await.shutdown_rx.clone();
    let shutdown = async move {
        let _ = shutdown_rx.wait_for(|is_stopping| *is_stopping).await;
    };
    response.map(|body| {
        let until_shutdown = body.into_data_stream().take_until(Box::pin(shutdown));
        axum::body::Body::from_stream(until_shutdown)
    })
}

async fn mcp_service_handler(
    State(state): State<SharedAppState>,
    AxumPath(vault): AxumPath<String>,
    request: Request,
) -> Response {
    dispatch_mcp(state, vault, false, request).await
}

async fn mcp_ro_service_handler(
    State(state): State<SharedAppState>,
    AxumPath(vault): AxumPath<String>,
    request: Request,
) -> Response {
    dispatch_mcp(state, vault, true, request).await
}

pub(crate) fn local_ops_for(name: &str, vault: &VaultState) -> notesmith_ops::LocalOps {
    notesmith_ops::LocalOps::from_shared(
        name.to_string(),
        vault.root.clone(),
        vault.cache.clone(),
        vault.search_index.clone(),
        vault.template_engine.clone(),
        vault.vault_config.load().as_ref().clone(),
        Arc::clone(&vault.preview_signing_key),
    )
}

pub async fn serve(bind: &str, state: AppState) -> anyhow::Result<()> {
    let listener = TcpListener::bind(bind)
        .await
        .with_context(|| format!("failed to bind notesmith-http to {bind}"))?;
    serve_with_listener(listener, state).await
}

struct DaemonLockfileGuard;

impl Drop for DaemonLockfileGuard {
    fn drop(&mut self) {
        if let Err(error) = DaemonLockfile::remove() {
            tracing::warn!("failed to remove daemon lockfile: {error}");
        }
    }
}

fn ensure_no_active_daemon() -> anyhow::Result<()> {
    if let Some(lockfile) = DaemonLockfile::read_active()? {
        anyhow::bail!(
            "Another Notesmith daemon is running (PID {} on port {})",
            lockfile.pid,
            lockfile.port
        );
    }

    Ok(())
}

fn write_daemon_lockfile(listener: &TcpListener, started_at: DateTime<Utc>) -> anyhow::Result<()> {
    let lockfile = DaemonLockfile {
        pid: std::process::id(),
        port: listener
            .local_addr()
            .context("failed to read bound daemon address")?
            .port(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        started_at,
        binary_path: std::env::current_exe().context("failed to resolve daemon binary path")?,
    };

    match lockfile.write() {
        Ok(()) => Ok(()),
        Err(notesmith_config::ConfigError::WriteError { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            if let Some(existing) = DaemonLockfile::read_active()? {
                anyhow::bail!(
                    "Another Notesmith daemon is running (PID {} on port {})",
                    existing.pid,
                    existing.port
                );
            }

            lockfile
                .write()
                .context("failed to write daemon lockfile after clearing stale entry")
        }
        Err(error) => Err(error).context("failed to write daemon lockfile"),
    }
}

/// The configuration with the address that is really bound, which the access check needs too.
fn with_bind(config: &GlobalConfig, bind_override: Option<&str>) -> GlobalConfig {
    let mut config = config.clone();
    if let Some(bind) = bind_override {
        config.daemon.bind = bind.to_string();
    }
    config
}

/// How long the start waits for the vaults. Whoever starts the daemon wants to use them at once,
/// but the desktop app and the command line give up on one that does not answer in ten seconds.
const LONGEST_START: Duration = Duration::from_secs(5);

pub async fn serve_configured_vaults(
    config: &GlobalConfig,
    bind_override: Option<&str>,
) -> anyhow::Result<()> {
    ensure_no_active_daemon()?;
    let _log_guard = crate::logging::init_logging();

    let config = with_bind(config, bind_override);
    let bind = config.daemon.bind.as_str();
    // Before the vaults are loaded, which takes long when they have very large notes.
    let listener = TcpListener::bind(bind)
        .await
        .with_context(|| format!("failed to bind notesmith-http to {bind}"))?;
    let state = state_without_vaults(&config, &StorageDirs::standard())?;
    // Before there is a lockfile: a signal that nobody listens to ends the process at once, and
    // the file would stay.
    let stop = stop_signal()?;
    let (shutdown_tx, shutdown_rx) = (state.shutdown_tx.clone(), state.shutdown_rx.clone());
    tokio::spawn(async move {
        stop.await;
        let _ = shutdown_tx.send(true);
    });
    write_daemon_lockfile(&listener, state.started_at)?;
    let _lockfile_guard = DaemonLockfileGuard;
    if state.access.only_reachable_by_address() {
        tracing::warn!(
            "other machines can use this daemon by its IP address only; to use a host name, add it to allowed_hosts in the [daemon] section of config.toml"
        );
    }
    let state = Arc::new(RwLock::new(state));

    // Seed built-in default prompts into the daemon config dir on first run
    // (issue #193). Best-effort: a write failure here must never block startup.
    if let Some(prompts_dir) = notesmith_prompts::default_prompts_dir() {
        match notesmith_prompts::seed_default_prompts(&prompts_dir) {
            Ok(written) if written > 0 => {
                tracing::info!(dir = %prompts_dir.display(), count = written, "seeded default prompts");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(dir = %prompts_dir.display(), reason = %error, "could not seed default prompts");
            }
        }
    }
    let vault_watchers = {
        let state = state.read().await;
        state.vault_watchers.clone()
    };
    let _config_watcher = watch_global_config(state.clone(), vault_watchers.clone()).await?;
    let vaults = config.vaults.iter();
    let vaults = vaults.map(|(name, registration)| (name.clone(), registration.path.clone()));
    let vaults = vaults.collect();
    tokio::select! {
        () = crate::config_watcher::load_at_start(&state, &vault_watchers, vaults, LONGEST_START) => {}
        () = wait_for_watch_shutdown(shutdown_rx) => {
            notesmith_index::stop_indexing();
            return Ok(());
        }
    }
    let _vault_tasks = crate::vault_tasks::start_vault_tasks(state.clone()).await;
    let _job_runners = crate::jobs::start_job_runners(state.clone(), bind).await;
    let _embed_schedulers = crate::embed_scheduler::start_embed_workers(state.clone()).await;
    let _ingest_schedulers = crate::ingest_scheduler::start_ingest_workers(state.clone()).await;
    let _transcribe_schedulers =
        crate::transcribe_scheduler::start_transcribe_workers(state.clone()).await;
    let _hook_listener =
        crate::hooks::start_vault_hooks(state.clone(), notesmith_hooks::HookRunner::default())
            .await;

    let _vault_folders = tokio::spawn(crate::config_watcher::follow_vault_folders(
        state.clone(),
        vault_watchers,
    ));

    serve_shared_with_listener(listener, state, true).await
}

pub fn create_vault_state(
    vault_name: &str,
    vault_path: &Path,
    dirs: &StorageDirs,
) -> anyhow::Result<VaultState> {
    create_vault_state_within(vault_name, vault_path, dirs, &mut WaitBudget::default())
}

/// [`create_vault_state`], waiting for other processes only as long as `budget` allows.
fn create_vault_state_within(
    vault_name: &str,
    vault_path: &Path,
    dirs: &StorageDirs,
    budget: &mut WaitBudget,
) -> anyhow::Result<VaultState> {
    let stamps = look_at_vault(vault_path)?;
    let files = read_vault(vault_name, vault_path, stamps)?;
    index_vault(vault_name, vault_path, files, dirs, budget, &|| Ok(()))
}

/// What a vault is loaded from.
pub(crate) struct ReadVault {
    notes: InFolder<notesmith_core::Note>,
    config: VaultConfig,
    stamps: HashMap<String, FileStamp>,
}

/// Loading a vault begins with this, which only looks at its files.
pub(crate) fn look_at_vault(vault_path: &Path) -> anyhow::Result<HashMap<String, FileStamp>> {
    check_vault_folder_in_time(vault_path)?;
    Ok(notesmith_vault::note_stamps(vault_path))
}

/// Next, the notes are read. This waits for the drive too, and changes nothing but settings in an
/// old form.
pub(crate) fn read_vault(
    vault_name: &str,
    vault_path: &Path,
    stamps: HashMap<String, FileStamp>,
) -> anyhow::Result<ReadVault> {
    let notes = notes_in_folder(vault_path, "");
    let config = migration::load_and_migrate(vault_path).unwrap_or_else(|error| {
        tracing::warn!("Failed to load/migrate vault config for {vault_name}: {error}");
        default_vault_config(vault_name)
    });
    Ok(ReadVault {
        notes,
        config,
        stamps,
    })
}

/// The last part. Nobody else may load a vault with this name meanwhile. If `is_wanted` fails,
/// the indexes stay as they were, or the next load has to bring them in line.
pub(crate) fn index_vault(
    vault_name: &str,
    vault_path: &Path,
    files: ReadVault,
    dirs: &StorageDirs,
    budget: &mut WaitBudget,
    is_wanted: IsWanted,
) -> anyhow::Result<VaultState> {
    let ReadVault {
        notes,
        config: vault_config,
        stamps,
    } = files;
    is_wanted()?;
    let cache_path = dirs.cache_path_for_vault(vault_name)?;
    let cache = open_or_repair_cache(
        vault_name,
        vault_path,
        &cache_path,
        &notes.found,
        &vault_config,
        budget,
        is_wanted,
    )?;
    // Not needed for anything else, and the watcher tries it again.
    if let Err(error) = cache.set_other_files(vault_name, &notes.others, &notes.unreadable) {
        tracing::warn!("the files of {vault_name} that are no notes are not indexed: {error:#}");
    }
    let notes = notes.found;
    #[cfg(test)]
    crate::changed_folders::hanging::ask("index", vault_path);
    let search_index_path = dirs.search_index_path_for_vault(vault_name)?;
    let search_index =
        open_or_repair_search_index(vault_name, &search_index_path, &notes, budget, is_wanted)
            .map_err(|error| with_advice(error, &search_index_path))?;
    let cache_path = dirs.cache_path_for_vault(vault_name)?;
    let template_engine =
        notesmith_templates::TemplateEngine::new(vault_path.to_path_buf(), Some(cache_path));

    let parse_warnings = crate::parse_warnings::ParseWarnings::new();
    let now = chrono::Utc::now();
    parse_warnings.replace_all(
        notes
            .iter()
            .filter_map(|note| crate::parse_warnings::note_parse_warning(note, now)),
    );

    Ok(VaultState {
        cache: Arc::new(cache),
        search_index: Arc::new(search_index),
        engine: NativeVaultEngine,
        root: vault_path.to_path_buf(),
        vault_config: ArcSwap::from_pointee(vault_config),
        watcher_state: WatcherState::loaded_from(stamps),
        files: Default::default(),
        rebuilding: AtomicBool::new(false),
        template_engine: Arc::new(template_engine),
        preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
        parse_warnings: Arc::new(parse_warnings),
    })
}

fn default_vault_config(vault_name: &str) -> VaultConfig {
    VaultConfig {
        name: vault_name.to_string(),
        ..Default::default()
    }
}

fn open_or_repair_cache(
    vault_name: &str,
    vault_root: &Path,
    cache_path: &Path,
    notes: &[notesmith_core::Note],
    vault_config: &VaultConfig,
    budget: &mut WaitBudget,
    is_wanted: IsWanted,
) -> anyhow::Result<VaultCache> {
    vault_config.task_statuses.log_problems(vault_name);
    let cache = VaultCache::open_or_repair(cache_path, vault_root, budget)?
        .with_statuses(vault_config.task_statuses.map().clone());
    // After the notes were read, because the drive can go meanwhile, too.
    check_indexed_vault_folder(vault_root, vault_name, &cache)?;
    // The first start of a new version has an empty index, and only the one of before knows that there were notes.
    if let Some(before) = versions::before(&cache, vault_name, budget)? {
        check_indexed_vault_folder(vault_root, vault_name, &before)?;
    }
    let was_filled = cache.is_filled(vault_name)?;
    cache.first_reindex(vault_name, notes, &vault_config.periodic, budget, is_wanted)?;
    if was_filled {
        versions::remove_older(cache_path);
    }
    Ok(cache)
}

fn open_or_repair_search_index(
    vault_name: &str,
    search_index_path: &Path,
    notes: &[notesmith_core::Note],
    budget: &mut WaitBudget,
    is_wanted: IsWanted,
) -> anyhow::Result<SearchIndex> {
    match SearchIndex::open(search_index_path) {
        Ok(search_index) => {
            if search_index.check_integrity().unwrap_or(false) {
                search_index.first_reindex(vault_name, notes, budget, is_wanted)?;
                return Ok(search_index);
            }

            tracing::warn!(
                "search index integrity check failed for vault {vault_name}; rebuilding index"
            );
        }
        Err(error) => {
            tracing::warn!("failed to open search index for vault {vault_name}: {error}");
        }
    }

    move_corrupt_file(search_index_path)?;

    let search_index = SearchIndex::open(search_index_path)?;
    search_index.first_reindex(vault_name, notes, budget, is_wanted)?;
    Ok(search_index)
}

fn move_corrupt_file(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        return Ok(());
    }

    let timestamp = Utc::now().format("%Y%m%d%H%M%S");
    let file_name = path
        .file_name()
        .context("corrupt artifact path is missing a file name")?
        .to_string_lossy();
    let corrupt_path = path.with_file_name(format!("{file_name}.corrupt.{timestamp}"));
    tracing::info!(
        "moving corrupt artifact from {} to {}",
        path.display(),
        corrupt_path.display()
    );
    std::fs::rename(path, corrupt_path)?;
    Ok(())
}

/// The state of a daemon with its vaults, for one that is part of another program or a test.
/// This takes as long as it takes to index all of them.
pub fn build_app_state(config: &GlobalConfig, dirs: &StorageDirs) -> anyhow::Result<AppState> {
    let mut state = state_without_vaults(config, dirs)?;
    let mut budget = WaitBudget::default();
    for (vault_name, registration) in &config.vaults {
        let path = &registration.path;
        match create_vault_state_within(vault_name, path, dirs, &mut budget) {
            Ok(vault_state) => {
                let held_deletions = HeldDeletions::at_load(path);
                state
                    .vault_problems
                    .hold_deletions(vault_name, held_deletions);
                state.vaults.insert(vault_name.clone(), vault_state);
            }
            Err(error) => {
                tracing::error!(vault = %vault_name, "skipping vault: {error:#}");
                state.vault_problems.record(vault_name, path, &error);
            }
        }
    }
    Ok(state)
}

fn state_without_vaults(config: &GlobalConfig, dirs: &StorageDirs) -> anyhow::Result<AppState> {
    let (event_tx, _) = crate::events::create_event_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    Ok(AppState {
        vaults: HashMap::new(),
        event_tx,
        event_buffer: Arc::new(events::EventBuffer::new(events::EVENT_BUFFER_CAPACITY)),
        global_config_path: default_global_config_path(),
        dirs: dirs.clone(),
        started_at: Utc::now(),
        sse_connection_count: Arc::new(AtomicUsize::new(0)),
        shutdown_tx,
        shutdown_rx,
        mcp_services: McpServiceCache::default(),
        transcripts: Arc::new(open_transcript_store(dirs)?),
        permissions: Arc::new(open_permission_store(dirs)?),
        vault_watchers: Default::default(),
        vault_problems: VaultProblems::default(),
        access: Arc::new(AccessPolicy::new(&config.daemon)),
    })
}

fn open_transcript_store(dirs: &StorageDirs) -> anyhow::Result<TranscriptStore> {
    let path = dirs.transcripts_path()?;
    TranscriptStore::open(&path)
        .with_context(|| format!("opening transcript store at {}", path.display()))
}

fn open_permission_store(dirs: &StorageDirs) -> anyhow::Result<PermissionGrantStore> {
    let path = dirs.permissions_path()?;
    PermissionGrantStore::open(&path)
        .with_context(|| format!("opening permission store at {}", path.display()))
}

fn default_global_config_path() -> PathBuf {
    GlobalConfig::default_path().unwrap_or_else(|| PathBuf::from(".config/notesmith/config.toml"))
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, fs, path::PathBuf, time::Duration};

    use axum::{body::Body, http::Request};
    use notesmith_config::{GlobalConfig, VaultConfig, VaultRegistration};
    use notesmith_core::VaultEngine;
    use notesmith_index::WaitBudget;
    use tower::ServiceExt;

    use crate::events::EventType;
    use crate::storage::StorageDirs;

    use super::{
        AppState, build_app_state, build_router_with_app_dir, create_vault_state,
        move_corrupt_file, open_or_repair_cache, serve_with_listener, wait_for_shutdown_trigger,
        with_bind,
    };

    /// The paths in the source of [`super::routes`], with made-up parameters.
    fn registered_paths() -> Vec<String> {
        let source = include_str!("server.rs");
        let start = source.find("fn routes(").unwrap();
        let routes = &source[start..source[start..].find("\n}\n").unwrap() + start];
        let mut paths = Vec::new();
        for registration in ["route", "nest_service"] {
            for call in routes.split(&format!(".{registration}(")).skip(1) {
                let path = call.trim_start().strip_prefix('"').expect("a literal path");
                let path = path.split('"').next().unwrap();
                paths.push(path.replace(['{', '}', '*'], ""));
            }
        }
        assert!(paths.len() > 60, "{paths:?}");
        assert!(paths.iter().any(|path| path == "/mcp/vault"));
        paths
    }

    #[tokio::test]
    async fn no_route_is_outside_the_access_check() {
        let temp_dir = tempfile::tempdir().unwrap();
        fs::write(temp_dir.path().join("index.html"), "app shell").unwrap();
        let router = build_router_with_app_dir(AppState::default(), temp_dir.path().to_path_buf());
        let send = |method: &str, path: &str, headers: &[(&str, &str)]| {
            let mut request = Request::builder().method(method).uri(path);
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            router.clone().oneshot(request.body(Body::empty()).unwrap())
        };

        let mut paths = registered_paths();
        paths.extend(["/", "/unknown", "/api/unknown", "/app/index.html"].map(String::from));
        for path in &paths {
            for method in ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
                for headers in [
                    vec![("host", "foreign.example:27183")],
                    vec![
                        ("host", "127.0.0.1:27183"),
                        ("origin", "http://foreign.example"),
                    ],
                    vec![("host", "127.0.0.1:27183"), ("origin", "null")],
                    vec![
                        ("host", "127.0.0.1:27183"),
                        ("origin", "http://foreign.example"),
                        ("access-control-request-method", "POST"),
                    ],
                    vec![
                        ("host", "127.0.0.1:27183"),
                        ("sec-fetch-site", "cross-site"),
                    ],
                ] {
                    let response = send(method, path, &headers).await.unwrap();
                    // The files of the app load without Sec-Fetch-Site; see `access`.
                    let app_file = method == "GET" && path.starts_with("/app");
                    if app_file && headers.contains(&("origin", "http://foreign.example")) {
                        assert_ne!(response.status(), 403, "{method} {path}");
                    } else {
                        assert_eq!(response.status(), 403, "{method} {path} {headers:?}");
                    }
                    let allowed = response.headers().get("access-control-allow-origin");
                    assert_eq!(allowed, None, "{method} {path} {headers:?}");
                }
            }
        }

        // The refusals are not simply what these paths answer.
        let own = [
            ("host", "127.0.0.1:27183"),
            ("origin", "http://127.0.0.1:27183"),
        ];
        for path in &paths {
            // This one asks for more than a known page.
            let file = crate::file_address("vault", "path");
            let is_file = file.starts_with(&format!("{path}?"));
            let path = if is_file { &file } else { path };
            let response = send("GET", path, &own).await.unwrap();
            assert_ne!(response.status(), 403, "{path}");
            assert_eq!(response.headers()["x-content-type-options"], "nosniff");
            let policy = response.headers()["content-security-policy"]
                .to_str()
                .unwrap();
            if path == "/app" || path.starts_with("/app/") {
                assert!(policy.starts_with("default-src 'self'; "), "{path}");
            } else {
                assert_eq!(policy, crate::page_policy::INERT, "{path}");
            }
        }
    }

    /// The answer "not modified" has no page and so no hashes, but a browser may take its policy.
    #[tokio::test]
    async fn a_page_of_the_app_always_comes_whole() {
        let temp_dir = tempfile::tempdir().unwrap();
        fs::write(temp_dir.path().join("index.html"), "<script>1</script>").unwrap();
        let router = build_router_with_app_dir(AppState::default(), temp_dir.path().to_path_buf());
        for path in ["/app", "/app/", "/app/index.html", "/app/settings"] {
            let request = Request::builder()
                .uri(path)
                .header("host", "127.0.0.1:27183")
                .header("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT")
                .header("range", "bytes=0-1")
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            if response.status().is_redirection() {
                assert_eq!(path, "/app");
                continue;
            }
            assert_eq!(response.status(), 200, "{path}");
            let policy = response.headers()["content-security-policy"]
                .to_str()
                .unwrap();
            assert!(policy.contains("'sha256-a4ayc/80/"), "{path}: {policy}");
        }
    }

    /// From the configuration to the socket: the lists and the bind address reach the check.
    #[tokio::test]
    async fn the_served_daemon_uses_the_configured_lists() {
        let temp_dir = tempfile::tempdir().unwrap();
        let mut config = GlobalConfig::default();
        config.daemon.allowed_hosts = vec!["listed.example".to_string()];
        config.daemon.allowed_origins = vec!["http://listed.example:8000".to_string()];
        let config = with_bind(&config, Some("bound.example:27183"));
        assert_eq!(config.daemon.bind, "bound.example:27183");
        let state = build_app_state(&config, &StorageDirs::under(temp_dir.path())).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/ping", listener.local_addr().unwrap());
        let server = tokio::spawn(serve_with_listener(listener, state));
        let client = reqwest::Client::new();
        for (host, origin, expected) in [
            ("listed.example", None, 200),
            ("bound.example", None, 200),
            ("other.example", None, 403),
            ("localhost", Some("http://listed.example:8000"), 200),
            ("localhost", Some("http://other.example:8000"), 403),
        ] {
            let mut request = client.get(&url).header("host", host);
            if let Some(origin) = origin {
                request = request.header("origin", origin);
            }
            let status = request.send().await.unwrap().status();
            assert_eq!(status, expected, "{host} {origin:?}");
        }
        server.abort();
    }

    #[test]
    fn the_configured_address_is_bound_unless_another_is_given() {
        let config = GlobalConfig::default();
        assert_eq!(with_bind(&config, None), config);
    }

    #[tokio::test]
    async fn answers_the_embedded_app_across_origins() {
        let router = build_router_with_app_dir(AppState::default(), PathBuf::from("missing"));
        let send = |method: &str, host: &str, preflight: bool| {
            let mut request = Request::builder()
                .method(method)
                .uri("/api/app/vaults")
                .header("host", host)
                .header("origin", "notesmith-app://localhost");
            if preflight {
                request = request
                    .header("access-control-request-method", "PUT")
                    .header("access-control-request-headers", "if-match,content-type");
            }
            router.clone().oneshot(request.body(Body::empty()).unwrap())
        };

        // An unknown name is refused in a way that the app can show.
        for host in ["100.64.0.10:27183", "server:27183"] {
            let preflight = send("OPTIONS", host, true).await.unwrap();
            assert_eq!(preflight.status(), 204);
            let headers = preflight.headers();
            assert_eq!(
                headers["access-control-allow-origin"],
                "notesmith-app://localhost"
            );
            assert_eq!(headers["access-control-allow-methods"], "PUT");
            assert_eq!(
                headers["access-control-allow-headers"],
                "if-match,content-type"
            );
            assert!(!headers.contains_key("access-control-allow-credentials"));

            let answer = send("GET", host, false).await.unwrap();
            assert_eq!(
                answer.status(),
                if host.starts_with("100") { 200 } else { 403 }
            );
            let headers = answer.headers();
            assert_eq!(
                headers["access-control-allow-origin"],
                "notesmith-app://localhost"
            );
            assert_eq!(headers["access-control-expose-headers"], "*");
            assert_eq!(headers["vary"], "origin");
        }
    }

    #[tokio::test]
    async fn serves_app_index_for_nested_app_routes() {
        let temp_dir = tempfile::tempdir().unwrap();
        let app_dir = temp_dir.path().join("app");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(
            app_dir.join("index.html"),
            "<html><body>app shell</body></html>",
        )
        .unwrap();

        let response = build_router_with_app_dir(AppState::default(), app_dir)
            .oneshot(
                Request::builder()
                    .uri("/app/customers/acme")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("app shell"), "body was: {text}");
    }

    #[tokio::test]
    async fn admin_shutdown_returns_ok() {
        let response =
            build_router_with_app_dir(AppState::default(), PathBuf::from("ui/app/build"))
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/admin/shutdown")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
    }

    #[tokio::test]
    async fn api_responses_include_version_headers() {
        let response =
            build_router_with_app_dir(AppState::default(), PathBuf::from("ui/app/build"))
                .oneshot(
                    Request::builder()
                        .uri("/api/status")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get("X-Notesmith-Server-Version")
                .unwrap()
                .to_str()
                .unwrap(),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(
            response
                .headers()
                .get("X-Notesmith-Schema-Version")
                .unwrap()
                .to_str()
                .unwrap(),
            crate::API_SCHEMA_VERSION.to_string()
        );
    }

    #[tokio::test]
    async fn admin_shutdown_triggers_signal() {
        let state = AppState::default();
        let mut shutdown_rx = state.shutdown_rx.clone();

        let response = build_router_with_app_dir(state, PathBuf::from("ui/app/build"))
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/admin/shutdown")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);

        tokio::time::timeout(Duration::from_secs(1), async {
            while !*shutdown_rx.borrow() {
                shutdown_rx.changed().await.unwrap();
            }
        })
        .await
        .unwrap();

        assert!(*shutdown_rx.borrow());
    }

    #[tokio::test]
    async fn admin_shutdown_emits_shutting_down_event() {
        let temp_dir = tempfile::tempdir().unwrap();
        let vault_root = temp_dir.path().join("vault");
        fs::create_dir_all(&vault_root).unwrap();
        let vault_name = format!(
            "work-{}",
            temp_dir.path().file_name().unwrap().to_string_lossy()
        );

        let config = GlobalConfig {
            daemon: Default::default(),
            default_vault: Some(vault_name.clone()),
            vaults: BTreeMap::from([(
                vault_name.clone(),
                VaultRegistration {
                    path: vault_root.clone(),
                },
            )]),
            agents: Default::default(),
            mcp: Default::default(),
        };
        let state = build_app_state(&config, &StorageDirs::under(temp_dir.path())).unwrap();
        let mut event_rx = state.event_tx.subscribe();

        let response = build_router_with_app_dir(state, PathBuf::from("ui/app/build"))
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/admin/shutdown")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let event = tokio::time::timeout(Duration::from_secs(1), event_rx.recv())
            .await
            .unwrap()
            .unwrap();

        assert_eq!(event.vault, vault_name);
        assert_eq!(event.event_type, EventType::ShuttingDown);
    }

    #[tokio::test]
    async fn shutdown_waiter_completes_on_sigterm() {
        let (_shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let (sigterm_tx, sigterm_rx) = tokio::sync::oneshot::channel::<()>();

        let waiter = tokio::spawn(wait_for_shutdown_trigger(
            shutdown_rx,
            std::future::pending::<()>(),
            async move {
                let _ = sigterm_rx.await;
            },
        ));

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished());

        sigterm_tx.send(()).unwrap();

        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn create_vault_state_indexes_existing_notes() {
        let temp_dir = tempfile::tempdir().unwrap();
        let vault_root = temp_dir.path().join("vault");
        fs::create_dir_all(vault_root.join("Inbox")).unwrap();
        fs::write(
            vault_root.join("Inbox/Test Note.md"),
            "# Test Note\n\ncreate_vault_state smoke test\n",
        )
        .unwrap();

        let vault_name = format!(
            "work-{}",
            temp_dir.path().file_name().unwrap().to_string_lossy()
        );
        let vault = create_vault_state(
            &vault_name,
            &vault_root,
            &StorageDirs::under(temp_dir.path()),
        )
        .unwrap();

        assert_eq!(vault.root, vault_root);
        assert_eq!(vault.vault_config.load().name, vault_name);

        let note_count: i64 = vault
            .cache
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM notes WHERE path = 'Inbox/Test Note.md'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        assert_eq!(note_count, 1);

        let search_results = vault.search_index.search("smoke", 10).unwrap();
        assert!(
            search_results
                .iter()
                .any(|result| result.path == "Inbox/Test Note.md")
        );
    }

    #[test]
    fn move_corrupt_file_renames_existing_artifact() {
        let temp_dir = tempfile::tempdir().unwrap();
        let corrupt_path = temp_dir.path().join("cache.sqlite");
        fs::write(&corrupt_path, "not a sqlite database").unwrap();

        move_corrupt_file(&corrupt_path).unwrap();

        assert!(!corrupt_path.exists());
        let renamed = fs::read_dir(temp_dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("cache.sqlite.corrupt."))
            .expect("expected renamed corrupt artifact");
        assert!(!renamed.is_empty());
    }

    #[test]
    fn open_or_repair_cache_rebuilds_from_corrupt_file() {
        let temp_dir = tempfile::tempdir().unwrap();
        let vault_root = temp_dir.path().join("vault");
        fs::create_dir_all(vault_root.join("Inbox")).unwrap();
        fs::write(
            vault_root.join("Inbox/Repaired.md"),
            "# Repaired\n\ncache recovery test\n",
        )
        .unwrap();

        let notes = notesmith_vault::NativeVaultEngine
            .scan(&vault_root)
            .unwrap();
        let cache_path = temp_dir.path().join("cache.sqlite");
        fs::write(&cache_path, "not a sqlite database").unwrap();

        let cache = open_or_repair_cache(
            "work",
            &vault_root,
            &cache_path,
            &notes,
            &VaultConfig::default(),
            &mut WaitBudget::default(),
            &|| Ok(()),
        )
        .unwrap();

        let note_count: i64 = cache
            .connection()
            .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get::<_, i64>(0))
            .unwrap();
        assert_eq!(note_count, 1);
        let renamed = fs::read_dir(temp_dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .find(|name| name.starts_with("cache.sqlite.corrupt."))
            .expect("expected moved corrupt cache");
        assert!(!renamed.is_empty());
    }

    /// Vaults with one note each, and an up-to-date cache under `root`.
    fn config_with_vaults(root: &std::path::Path, names: &[&str]) -> GlobalConfig {
        let mut config = GlobalConfig::default();
        for name in names {
            let path = root.join("vaults").join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("Note.md"), "# Note\n").unwrap();
            create_vault_state(name, &path, &StorageDirs::under(root)).unwrap();
            config
                .vaults
                .insert(name.to_string(), VaultRegistration { path });
        }
        config
    }

    #[derive(Clone, Default)]
    struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_log_says_why_a_vault_is_left_out_and_what_to_do() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let config = config_with_vaults(root, &["work"]);
        let path = StorageDirs::under(root)
            .cache_path_for_vault("work")
            .unwrap();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("DROP VIEW v_notes; CREATE TABLE v_notes (a);")
            .unwrap();

        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let mut state =
            build_app_state(&GlobalConfig::default(), &StorageDirs::under(root)).unwrap();
        state.global_config_path = root.join("config.toml");
        config.save_to(&state.global_config_path).unwrap();
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(state));
        let vaults = vec![("work".to_string(), config.vaults["work"].path.clone())];
        let _second = crate::test_log::second_listener();
        let logging = tracing::subscriber::set_default(subscriber);
        let wait = Duration::from_secs(60);
        crate::config_watcher::load_at_start(&state, &Default::default(), vaults, wait).await;
        drop(logging);

        assert!(state.read().await.vaults.is_empty());
        let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        for part in [
            "use DROP TABLE to delete table v_notes",
            "Check its permissions and the free space",
            "delete",
            "rebuilt from the notes",
        ] {
            assert!(log.contains(part), "{part:?} is missing in: {log}");
        }
        assert!(log.contains(path.to_str().unwrap()), "{log}");
    }
}
