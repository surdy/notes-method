use std::{collections::BTreeMap, sync::Mutex, time::Duration};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use notesmith_core::VaultPath;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Semaphore;

use crate::{
    note_page::{CopiedNote, Hit, NotCopied, NotePage},
    off_thread::Workers,
    routes::helpers::{note_error, vault},
    server::{SharedAppState, vault_unavailable},
};

/// The slowest pages that are known take some seconds and all of one processor.
static PAGES: Workers = Workers {
    name: "note-page",
    most: Semaphore::const_new(4),
    most_of_one: 2,
    of_one: Mutex::new(BTreeMap::new()),
    longest_wait: Duration::from_secs(20),
    longest_work: Duration::from_secs(30),
};

#[derive(Default, Deserialize)]
pub struct PageQuery {
    /// What a link to the note says after its first `#`.
    at: Option<String>,
    /// The place of a search result, as it says it: `rest` and `text`.
    hit_rest: Option<usize>,
    hit_text: Option<String>,
}

/// What a page is made of, once the note may be read. Nothing that can take long holds the lock of the state.
async fn page_of(
    state: &SharedAppState,
    vault_name: &str,
    path: String,
    query: PageQuery,
) -> Result<NotePage, Response> {
    let (root, files, statuses, config) = {
        let state = state.read().await;
        let vault = vault(&state, vault_name).map_err(IntoResponse::into_response)?;
        (
            vault.root.clone(),
            vault.files.clone(),
            vault.cache.statuses(),
            vault.vault_config.load_full(),
        )
    };
    let path = VaultPath::new(path);
    let is_allowed = path.resolve_file(&root);
    is_allowed.map_err(|error| note_error(error).into_response())?;
    let list = files.list(&root).await;
    let files = list.map_err(|error| vault_unavailable(error.to_string()).into_response())?;
    Ok(NotePage {
        vault: vault_name.to_string(),
        root,
        path,
        files,
        statuses,
        strict_line_breaks: config.editor.strict_line_breaks,
        at: query.at,
        hit: query
            .hit_rest
            .zip(query.hit_text)
            .map(|(rest, text)| Hit { rest, text }),
    })
}

/// `GET /api/v/{vault}/page/{path}?at={place}`, or `?hit_rest={bytes}&hit_text={text}`
pub async fn get_note_page(
    State(state): State<SharedAppState>,
    Path((vault_name, path)): Path<(String, String)>,
    Query(query): Query<PageQuery>,
) -> Result<Response, Response> {
    let page = page_of(&state, &vault_name, path, query).await?;
    let json = PAGES.run(&vault_name, move |_| page.make()).await?;
    let json = json.map_err(|error| note_error(error).into_response())?;
    let headers = [
        (
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        ),
        // The key is for one answer only.
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
    ];
    Ok((headers, json).into_response())
}

/// `GET /api/v/{vault}/copy/{path}`: the note for other programs, as HTML and as Markdown.
pub async fn get_note_copy(
    State(state): State<SharedAppState>,
    Path((vault_name, path)): Path<(String, String)>,
) -> Result<Response, Response> {
    let copy = copied_note(&state, &vault_name, path).await?;
    let headers = [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))];
    Ok((headers, Json(copy)).into_response())
}

pub(crate) async fn copied_note(
    state: &SharedAppState,
    vault_name: &str,
    path: String,
) -> Result<CopiedNote, Response> {
    let page = page_of(state, vault_name, path, PageQuery::default()).await?;
    let copy = PAGES.run(vault_name, move |_| page.copy()).await?;
    copy.map_err(|error| match error {
        NotCopied::Unreadable(error) => note_error(error).into_response(),
        NotCopied::Refused(_) => {
            let body = json!({ "error": "note_not_copied", "message": error.to_string() });
            (StatusCode::UNPROCESSABLE_ENTITY, Json(body)).into_response()
        }
    })
}
