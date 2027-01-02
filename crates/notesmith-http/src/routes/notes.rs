use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Component, Path as StdPath, PathBuf},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};
use notesmith_core::{Note, VaultEngine, VaultName, VaultPath};
use notesmith_index::note_properties::note_properties;
use notesmith_index::{SearchResult, VaultCache};
use notesmith_vault::{
    Known, NativeVaultEngine, Properties, append_text, apply_save_pipeline, keep_negative_zeros,
    links_on_disk, parse_note_with, rename_new, same_entry, set_told_properties,
    syntax::count_from_body,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, MutexGuard};

use crate::changed_folders::{Changed, Follower, in_place};
use crate::events::{self, EventBuffer, EventSender, EventType, VaultEvent};
use crate::server::SharedAppState;
use crate::watcher::WatcherState;

use super::helpers::{
    WriteNoteResponse, build_note_document, change_note, internal_error,
    json_frontmatter_to_mapping, not_changeable, note_error, write_note,
};
use super::note_page::copied_note;

#[derive(Debug, Serialize)]
pub struct NoteSummary {
    pub path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub mtime_unix: i64,
    pub frontmatter: Value,
    /// The files that are no notes and have the name of this one, without its `.md`, or its title. A link leads to them first. If more
    /// notes are like them, only the first has them.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub other_files: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum FolderSort {
    Modified,
    Created,
    Name,
}

pub(crate) fn default_sort() -> FolderSort {
    FolderSort::Modified
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SortDir {
    Asc,
    Desc,
}

pub(crate) fn default_sort_dir() -> SortDir {
    SortDir::Desc
}

#[derive(Debug, Deserialize)]
pub struct FolderNotesQuery {
    pub path: String,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default = "default_folder_notes_limit")]
    pub limit: usize,
    #[serde(default = "default_sort")]
    pub sort: FolderSort,
    #[serde(default = "default_sort_dir")]
    pub sort_dir: SortDir,
}

fn default_folder_notes_limit() -> usize {
    50
}

/// The most notes of a folder in one answer, whatever the request's limit.
const MAX_FOLDER_NOTES: usize = 1_000;

#[derive(Debug, Serialize)]
pub struct FolderNoteItem {
    pub path: String,
    pub title: String,
    pub snippet: String,
    pub modified_at: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateNoteRequest {
    pub title: String,
    pub folder: Option<String>,
    pub content: Option<String>,
    pub frontmatter: Option<serde_json::Map<String, Value>>,
}

#[derive(Debug, Deserialize)]
pub struct PutNoteRequest {
    pub content: String,
    pub expected_hash: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PatchNoteRequest {
    pub frontmatter: serde_json::Map<String, Value>,
    pub expected_hash: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AppendNoteRequest {
    pub content: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateManagedSectionRequest {
    pub section_id: String,
    pub content: String,
    #[serde(default = "default_append_if_missing")]
    pub append_if_missing: bool,
    pub expected_hash: Option<String>,
}

fn default_append_if_missing() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct UpdateManagedSectionResponse {
    pub path: String,
    pub hash: String,
    pub section_id: String,
    /// True when the marker pair was absent and a whole block was appended.
    pub appended: bool,
    /// False when the section interior already held exactly this content.
    pub changed: bool,
}

#[derive(Debug, Deserialize)]
pub struct MoveNoteRequest {
    pub destination: String,
}

#[derive(Debug, Serialize)]
pub struct MoveNoteResponse {
    pub from: String,
    pub to: String,
    #[serde(flatten)]
    pub links: LinksAnswer,
}

#[derive(Debug, Deserialize)]
pub struct RenameNoteRequest {
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct RenameNoteResponse {
    pub from: String,
    pub to: String,
    #[serde(flatten)]
    pub links: LinksAnswer,
}

#[derive(Debug, Deserialize)]
pub struct RenameFolderRequest {
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct RenameFolderResponse {
    pub from: String,
    pub to: String,
    pub folder_note_from: Option<String>,
    pub folder_note_to: Option<String>,
    #[serde(flatten)]
    pub links: LinksAnswer,
}

/// What became of the links to notes that have another name or place now.
#[derive(Debug, Default, Serialize)]
pub struct LinksAnswer {
    pub references_rewritten: usize,
    /// Notes that may have links which lead elsewhere now, and folders that cannot be read. Those end in `/`.
    pub notes_not_updated: Vec<String>,
    /// Why no links were updated at all, although the note or folder has moved.
    pub links_error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

#[derive(Debug, Deserialize)]
pub struct HtmlRenderQuery {
    #[serde(default)]
    pub inline_styles: bool,
}

fn default_limit() -> usize {
    20
}

pub async fn list_notes(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
) -> Result<Json<Vec<NoteSummary>>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let mut other_files = vault
        .cache
        .files_like_notes(&vault_name)
        .map_err(internal_error)?;
    let conn = vault.cache.connection();
    let mut statement = conn
        .prepare(
            "SELECT path, title, created_at, updated_at, mtime_unix
             FROM notes
             ORDER BY path",
        )
        .map_err(internal_error)?;
    let base_rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(internal_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal_error)?;
    drop(statement);

    let mut notes = Vec::with_capacity(base_rows.len());
    for (path, title, created_at, updated_at, mtime_unix) in base_rows {
        let properties = note_properties(&conn, &vault_name, &path).map_err(internal_error)?;
        notes.push(NoteSummary {
            other_files: other_files.remove(&path).unwrap_or_default(),
            path,
            title,
            tags: properties.tags,
            created_at,
            updated_at,
            mtime_unix,
            frontmatter: Value::Object(properties.fields),
        });
    }

    Ok(Json(notes))
}

pub async fn get_folders(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
) -> Result<Json<Vec<String>>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "vault_not_found" })),
        )
    })?;

    let mut folders = Vec::new();
    collect_visible_directories(&vault.root, &vault.root, &mut folders).map_err(internal_error)?;
    folders.sort();

    Ok(Json(folders))
}

pub async fn get_folder_notes(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Query(params): Query<FolderNotesQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    // The index has paths with slashes only, and so has the list of folders.
    let folder = params.path.replace('\\', "/");
    let folder = escape_like(folder.trim_end_matches('/'));
    let below_folder = format!("{folder}/%");
    let below_subfolder = format!("{folder}/%/%");
    let limit = params.limit.min(MAX_FOLDER_NOTES);

    let sort_column = match params.sort {
        FolderSort::Modified => "updated_at",
        FolderSort::Created => "created_at",
        FolderSort::Name => "path",
    };
    let sort_direction = match params.sort_dir {
        SortDir::Asc => "ASC",
        SortDir::Desc => "DESC",
    };

    // Only the names above go into the text of the query. What comes from the request is bound.
    let sql = format!(
        "SELECT path, title, body_excerpt, updated_at, created_at \
         FROM notes \
         WHERE vault_name = ?1 AND path LIKE ?2 ESCAPE '\\' \
           AND (?3 OR path NOT LIKE ?4 ESCAPE '\\') \
         ORDER BY {sort_column} {sort_direction} LIMIT ?5"
    );

    let conn = vault.cache.connection();
    let mut statement = conn.prepare(&sql).map_err(internal_error)?;
    let notes = statement
        .query_map(
            params![
                vault_name,
                below_folder,
                params.recursive,
                below_subfolder,
                limit
            ],
            |row| {
                let title: Option<String> = row.get(1)?;
                let body_excerpt: String = row.get(2)?;
                Ok(FolderNoteItem {
                    path: row.get(0)?,
                    title: title.unwrap_or_default(),
                    snippet: extract_snippet(&body_excerpt),
                    modified_at: row.get(3)?,
                    created_at: row.get(4)?,
                })
            },
        )
        .map_err(internal_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal_error)?;

    Ok(Json(json!({ "notes": notes })))
}

pub async fn search_notes(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Query(params): Query<SearchQuery>,
) -> Result<Json<Vec<SearchResult>>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    // `key:value` tokens in the query (tag:x, path:x, customer:x, any
    // field:value) become metadata filters; the rest is the text query.
    let (text, filters) = notesmith_ops::parse_search_query(&params.q);
    if filters.is_empty() {
        return vault
            .search_index
            .search(&params.q, params.limit)
            .map(Json)
            .map_err(internal_error);
    }

    let allowed =
        notesmith_ops::resolve_filter_paths(&vault.cache, &filters).map_err(internal_error)?;
    if allowed.is_empty() {
        return Ok(Json(Vec::new()));
    }
    // A token-only query (no text) lists the filter matches directly.
    if text.trim().is_empty() {
        let mut results: Vec<SearchResult> = Vec::new();
        let conn = vault.cache.connection();
        let mut stmt = conn
            .prepare(
                "SELECT vault_name, path, title FROM notes WHERE path IN (SELECT value FROM json_each(?1)) ORDER BY path",
            )
            .map_err(internal_error)?;
        let paths_json =
            serde_json::to_string(&allowed.iter().collect::<Vec<_>>()).map_err(internal_error)?;
        let rows = stmt
            .query_map([paths_json], |row| {
                Ok(SearchResult {
                    vault_name: row.get(0)?,
                    path: row.get(1)?,
                    title: row.get(2)?,
                    note_type: String::new(),
                    score: 0.0,
                    snippet: String::new(),
                    hit: None,
                })
            })
            .map_err(internal_error)?;
        for row in rows {
            let row = row.map_err(internal_error)?;
            results.push(row);
            if results.len() >= params.limit {
                break;
            }
        }
        return Ok(Json(results));
    }

    vault
        .search_index
        .search_in_paths(&text, params.limit, &allowed)
        .map(Json)
        .map_err(internal_error)
}

pub async fn create_note(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Json(request): Json<CreateNoteRequest>,
) -> Result<(StatusCode, Json<WriteNoteResponse>), (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let config = vault.vault_config.load();
    let default_folder = &config.capture.folder;
    let folder = request.folder.as_deref().unwrap_or(default_folder);
    let note_path = if folder.is_empty() {
        VaultPath::new(format!("{}.md", request.title))
    } else {
        VaultPath::new(format!("{folder}/{}.md", request.title))
    };
    let initial_content =
        build_note_document(request.frontmatter.as_ref(), request.content.as_deref())
            .map_err(internal_error)?;
    let content = apply_save_pipeline(&initial_content);
    let created =
        notesmith_vault::create_note_at(&vault.root, &note_path, &content).map_err(note_error)?;

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::NoteCreated, note_path.as_str())
            .with_hash(created.hash.clone()),
    );

    Ok((
        StatusCode::CREATED,
        Json(WriteNoteResponse {
            path: created.path.to_string(),
            hash: created.hash,
        }),
    ))
}

/// A note as it was read, and its text byte for byte: `before_body` and then `body`.
#[derive(Debug, Serialize)]
pub struct WholeNote {
    #[serde(flatten)]
    note: Note,
    /// The properties with their fences, comments and line endings. Empty without properties.
    before_body: String,
}

pub async fn get_note(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
) -> Result<Json<WholeNote>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let vault_path = VaultPath::new(note_path);
    let content = vault
        .engine
        .read(&vault.root, &vault_path)
        .map_err(note_error)?;
    let vault_id = VaultName::new(vault_name.clone());
    let statuses = vault.cache.statuses();
    let mut note = parse_note_with(&vault_id, &vault_path, &content, &statuses);
    // The editor looks for the lines of the tasks in the body.
    count_from_body(&mut note, &content);
    if let Some(properties) = &mut note.frontmatter {
        keep_negative_zeros(&content, properties);
    }
    let before_body = content[..content.len() - note.body.len()].to_string();
    Ok(Json(WholeNote { note, before_body }))
}

/// The key of the marks on checkboxes. The app takes only those that begin with it.
const TASK_KEY_HEADER: &str = "X-Notesmith-Task-Key";

pub async fn render_note_html(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
    Query(query): Query<HtmlRenderQuery>,
) -> Result<Response, Response> {
    if query.inline_styles {
        let copy = copied_note(&state, &vault_name, note_path).await?;
        return Ok(Html(copy.html).into_response());
    }
    let page = old_page(&state, vault_name, note_path).await;
    page.map_err(IntoResponse::into_response)
}

/// For the previous reading view.
async fn old_page(
    state: &SharedAppState,
    vault_name: String,
    note_path: String,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let vault_path = VaultPath::new(note_path);
    let content = vault
        .engine
        .read(&vault.root, &vault_path)
        .map_err(note_error)?;
    let hardbreaks = !vault.vault_config.load().editor.strict_line_breaks;
    let statuses = vault.cache.statuses();
    let vault_name = VaultName::new(vault_name);
    let note = parse_note_with(&vault_name, &vault_path, &content, &statuses);
    let unique = notesmith_tasks::unique_task_hashes(&content, &note.tasks);
    let groups: HashMap<_, _> = note
        .tasks
        .into_iter()
        .filter_map(|task| Some((task.content_hash?, task.status_group)))
        .collect();
    // What a click on the box asks for: the hash of the line, and its new status. None if the
    // hash does not tell which line it is.
    let mark = |line: &str| {
        let hash = notesmith_tasks::task_content_hash(line);
        if !unique.contains(&hash) {
            return None;
        }
        let status = if groups.get(&hash)?.is_open() {
            "done"
        } else {
            "todo"
        };
        Some(format!("{hash} {status}"))
    };
    let rendered = notesmith_html::render_to_html_with_tasks(
        notesmith_html::strip_frontmatter(&content),
        hardbreaks,
        mark,
    );
    // Not in the HTML, where the note could have the same.
    Ok(([(TASK_KEY_HEADER, rendered.key)], Html(rendered.html)).into_response())
}

pub async fn put_note(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
    Json(request): Json<PutNoteRequest>,
) -> Result<Json<WriteNoteResponse>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let note_path = VaultPath::new(note_path);
    let content = apply_save_pipeline(&request.content);
    let response = write_note(
        &vault.engine,
        &vault.root,
        &note_path,
        request.expected_hash.as_deref(),
        &content,
    )?;

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::NoteUpdated, note_path.as_str())
            .with_hash(response.hash.clone()),
    );

    Ok(Json(response))
}

/// The properties as [`get_note`] tells them. JSON has no place for all that a note can say, such as `.inf`, the notation of a number or a
/// tag. So who sends back what they were told does not ask for a change.
fn told(known: &Properties, content: &str) -> Map<String, Value> {
    let told = known.frontmatter.clone().and_then(|mut told| {
        keep_negative_zeros(content, &mut told);
        serde_json::to_value(told).ok()
    });
    match told {
        Some(Value::Object(told)) => told,
        _ => Map::new(),
    }
}

/// The properties without those that were told just so.
///
/// Whoever asks for tags means the property that has them, however it is written. Only who asks for both `tags` and `Tags` means each.
fn without_told(
    asked: &Map<String, Value>,
    known: &Properties,
    told: &Map<String, Value>,
) -> Map<String, Value> {
    let is_tags = |key: &str| key.eq_ignore_ascii_case("tags");
    let is_one = asked.keys().filter(|key| is_tags(key)).count() == 1;
    let own_name = |key: &str| match is_one && is_tags(key) {
        true => known.tags_name().to_string(),
        false => key.to_string(),
    };
    let is_told = |key: &str, value: &Value| {
        // -0 and 0 are the same number, but not the same text.
        let text = Value::to_string;
        told.get(key).is_some_and(|old| text(old) == text(value))
    };
    let asked = asked.iter().map(|(key, value)| (own_name(key), value));
    let asked = asked.filter(|(key, value)| !is_told(key, value));
    asked.map(|(key, value)| (key, value.clone())).collect()
}

pub async fn patch_note(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
    Json(request): Json<PatchNoteRequest>,
) -> Result<Json<WriteNoteResponse>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let note_path = VaultPath::new(note_path);
    let patched = |current_content: &str| {
        let known = Properties::of_note(current_content);
        let told = told(&known, current_content);
        let updates = without_told(&request.frontmatter, &known, &told);
        let updates = json_frontmatter_to_mapping(&updates).map_err(internal_error)?;
        let told = json_frontmatter_to_mapping(&told).map_err(internal_error)?;
        let merged = set_told_properties(current_content, &updates, &told)
            .map_err(|reason| not_changeable(&note_path, &reason))?;
        Ok(apply_save_pipeline(&merged))
    };
    let response = match request.expected_hash.as_deref() {
        // The caller knows the text, so it is for them to look at another one.
        Some(expected_hash) => {
            let current_content = vault
                .engine
                .read(&vault.root, &note_path)
                .map_err(note_error)?;
            write_note(
                &vault.engine,
                &vault.root,
                &note_path,
                Some(expected_hash),
                &patched(&current_content)?,
            )?
        }
        None => change_note(&vault.engine, &vault.root, &note_path, patched)?,
    };

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::NoteUpdated, note_path.as_str())
            .with_hash(response.hash.clone()),
    );

    Ok(Json(response))
}

pub async fn delete_note(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let note_path = VaultPath::new(note_path);
    vault
        .engine
        .delete(&vault.root, &note_path)
        .map_err(note_error)?;

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::NoteDeleted, note_path.as_str()),
    );

    Ok(StatusCode::NO_CONTENT)
}

pub async fn append_note(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
    Json(request): Json<AppendNoteRequest>,
) -> Result<Json<WriteNoteResponse>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let note_path = VaultPath::new(note_path);
    let response = change_note(&vault.engine, &vault.root, &note_path, |current_content| {
        let appended = append_text(current_content, &request.content);
        Ok(apply_save_pipeline(&appended))
    })?;

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::NoteUpdated, note_path.as_str())
            .with_hash(response.hash.clone()),
    );

    Ok(Json(response))
}

/// Replace the interior of one managed section, byte-preserving everything else.
///
/// Unlike every other note write, this endpoint deliberately does **not** run
/// the save pipeline: "outside the markers is inviolable" includes the YAML
/// frontmatter, so no automatic `updated:` stamp is applied and no trailing
/// whitespace is trimmed anywhere in the note. See `docs/managed-sections.md`.
pub async fn update_managed_section(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
    Json(request): Json<UpdateManagedSectionRequest>,
) -> Result<Json<UpdateManagedSectionResponse>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let note_path = VaultPath::new(note_path);
    let current_content = vault
        .engine
        .read(&vault.root, &note_path)
        .map_err(note_error)?;
    let current_hash = blake3::hash(current_content.as_bytes())
        .to_hex()
        .to_string();

    // Stale-write detection over the same hash mechanism as `PUT /notes`: a
    // concurrent human edit since the caller read the note is a conflict, never
    // a silent overwrite.
    if let Some(expected) = request.expected_hash.as_deref() {
        if expected != current_hash {
            return Err((
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "write conflict",
                    "path": note_path.as_str(),
                    "expected": expected,
                    "actual": current_hash,
                })),
            ));
        }
    }

    let update = notesmith_vault::update_managed_section(
        &current_content,
        &request.section_id,
        &request.content,
        request.append_if_missing,
    )
    .map_err(managed_section_error)?;

    // No `apply_save_pipeline` — see the doc comment above. The hash of the
    // content we just read also guards our own read-modify-write window.
    let response = write_note(
        &vault.engine,
        &vault.root,
        &note_path,
        Some(&current_hash),
        &update.content,
    )?;

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::NoteUpdated, note_path.as_str())
            .with_hash(response.hash.clone()),
    );

    Ok(Json(UpdateManagedSectionResponse {
        path: response.path,
        hash: response.hash,
        section_id: request.section_id,
        appended: update.appended,
        changed: update.changed,
    }))
}

/// Map a managed-section layout failure to a structured `422` body. The `reason`
/// code is stable so callers can branch on the kind of malformed layout.
fn managed_section_error(error: notesmith_vault::ManagedSectionError) -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "error": error.to_string(),
            "reason": error.code(),
            "section_id": error.section_id(),
        })),
    )
}

pub async fn move_note(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
    Json(request): Json<MoveNoteRequest>,
) -> Result<Json<MoveNoteResponse>, (StatusCode, Json<Value>)> {
    let _turn = one_at_a_time().await;
    let vault = Renaming::of(&state, vault_name).await?;
    in_place(|| move_note_in(&vault, note_path, request))
}

fn move_note_in(
    vault: &Renaming,
    note_path: String,
    request: MoveNoteRequest,
) -> Result<Json<MoveNoteResponse>, (StatusCode, Json<Value>)> {
    let from = VaultPath::new(note_path);
    let to = VaultPath::new(request.destination);
    let known = known_before_move(vault)?;
    NativeVaultEngine
        .move_path(&vault.root, &from, &to)
        .map_err(note_error)?;

    let links = match from == to {
        true => LinksAnswer::default(),
        false => update_links(&vault.root, &[(from.as_str(), to.as_str())], &known).0,
    };

    vault.has_moved_to(to.as_str());

    Ok(Json(MoveNoteResponse {
        from: from.to_string(),
        to: to.to_string(),
        links,
    }))
}

/// What a rename or a move needs of a vault. It reads all notes, and the drive can hang. So it does not hold the state meanwhile, for which
/// everybody waits. If the vault is removed or replaced in that time, what has begun ends in the folder where it began: with only a part of
/// the links updated, the others would lead nowhere. A vault that has the name then hears nothing of it.
struct Renaming {
    vault_name: String,
    root: PathBuf,
    cache: Arc<VaultCache>,
    watcher_state: WatcherState,
    event_tx: EventSender,
    event_buffer: Arc<EventBuffer>,
}

impl Renaming {
    async fn of(
        state: &SharedAppState,
        vault_name: String,
    ) -> Result<Self, (StatusCode, Json<Value>)> {
        let state = state.read().await;
        let Some(vault) = state.vaults.get(&vault_name) else {
            return Err(vault_not_found(&vault_name));
        };
        Ok(Self {
            watcher_state: vault.watcher_state.clone(),
            root: vault.root.clone(),
            cache: vault.cache.clone(),
            event_tx: state.event_tx.clone(),
            event_buffer: state.event_buffer.clone(),
            vault_name,
        })
    }

    fn has_moved_to(&self, path: &str) {
        let Ok(_writing) = self.watcher_state.writing() else {
            tracing::info!(vault = %self.vault_name, "the vault was removed or replaced during a rename in it");
            return;
        };
        let event = VaultEvent::new(&self.vault_name, EventType::NoteMoved, path);
        events::emit(&self.event_tx, &self.event_buffer, event);
    }
}

/// Renames and moves come one after the other in all vaults, each with its links. Otherwise one of them would write links to where the other
/// one has just taken the note away. Two vaults can have the same files, through links on the disk or as one is in the other. So a drive
/// that hangs holds up the renames in all vaults, but nothing else.
async fn one_at_a_time() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::const_new(());
    TURN.lock().await
}

/// Obsidian writes links with these all the same, but none of them leads to the note.
const NOT_IN_LINKS: [char; 4] = ['#', '^', '[', ']'];

/// Without the index, links by title and those in files outside of the vault are not looked at, but all others are updated. An error if the
/// index belongs to another vault by now. Nothing has moved then.
fn known_before_move(vault: &Renaming) -> Result<Known, (StatusCode, Json<Value>)> {
    #[cfg(test)]
    crate::changed_folders::hanging::ask("rename", &vault.root);
    let links_on_disk = links_on_disk(&vault.root);
    let writing = vault.watcher_state.writing();
    let _writing = writing.map_err(|_| vault_not_found(&vault.vault_name))?;
    let known = vault
        .cache
        .known_before_move(&vault.vault_name, links_on_disk.clone());
    Ok(known.unwrap_or_else(|error| {
        tracing::warn!("could not ask the index for links before a move: {error}");
        Known {
            links_on_disk,
            ..Known::default()
        }
    }))
}

fn vault_not_found(vault_name: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": format!("vault not found: {vault_name}") })),
    )
}

/// After notes or folders moved from the first path to the second. They stay there whatever becomes of the links. Also
/// the paths of the notes that have other links now: the watcher sees them, but only later.
fn update_links(
    vault_root: &StdPath,
    moved: &[(&str, &str)],
    known: &Known,
) -> (LinksAnswer, Vec<String>) {
    #[cfg(test)]
    crate::changed_folders::hanging::ask("links", vault_root);
    let error = |text: &str| {
        let answer = LinksAnswer {
            links_error: Some(text.to_string()),
            ..LinksAnswer::default()
        };
        (answer, Vec::new())
    };
    let is_note_without_links = |path: &str| {
        let name = path.rsplit('/').next().unwrap_or(path);
        path.ends_with(".md") && name.contains(NOT_IN_LINKS)
    };
    // If it had such a name before, no link led there, but those in the note itself have to follow.
    let loses_links =
        |(from, to): &(&str, &str)| is_note_without_links(to) && !is_note_without_links(from);
    if moved.iter().any(loses_links) {
        return error("no link can lead to a name with `#`, `^`, `[` or `]`");
    }
    match notesmith_vault::update_links(vault_root, moved, known) {
        Ok(updated) => {
            let answer = LinksAnswer {
                references_rewritten: updated.links,
                notes_not_updated: updated.not_updated,
                links_error: None,
            };
            (answer, updated.notes)
        }
        Err(reason) => {
            tracing::warn!("links were not updated after {moved:?}: {reason}");
            // Not the reason itself, which has the path of the vault on this computer.
            error("the vault folder could not be read")
        }
    }
}

pub async fn rename_note(
    State(state): State<SharedAppState>,
    Path((vault_name, note_path)): Path<(String, String)>,
    Json(request): Json<RenameNoteRequest>,
) -> Result<Json<RenameNoteResponse>, (StatusCode, Json<Value>)> {
    let _turn = one_at_a_time().await;
    let vault = Renaming::of(&state, vault_name).await?;
    in_place(|| rename_note_in(&vault, note_path, request))
}

fn rename_note_in(
    vault: &Renaming,
    note_path: String,
    request: RenameNoteRequest,
) -> Result<Json<RenameNoteResponse>, (StatusCode, Json<Value>)> {
    let new_name = validate_note_name(&request.name)?;

    let from = note_path.trim_matches('/').to_string();
    if from.is_empty() {
        return Err(bad_request("note path must not be empty"));
    }
    let from_path = StdPath::new(&from);
    let parent = from_path.parent().and_then(|p| p.to_str()).unwrap_or("");
    let target_filename = format!("{new_name}.md");
    let to = if parent.is_empty() {
        target_filename.clone()
    } else {
        format!("{parent}/{target_filename}")
    };

    let from_abs = VaultPath::new(&from)
        .resolve_for_writing(&vault.root)
        .map_err(note_error)?;
    if !from_abs.is_file() {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "note not found", "path": from })),
        ));
    }
    let to_abs = VaultPath::new(&to)
        .resolve_for_writing(&vault.root)
        .map_err(note_error)?;

    if from == to {
        return Ok(Json(RenameNoteResponse {
            from,
            to,
            links: LinksAnswer::default(),
        }));
    }

    let known = known_before_move(vault)?;
    rename_new(&from_abs, &to_abs)
        .map_err(|error| rename_error(error, "a note with that name already exists", &to))?;

    let (links, _) = update_links(&vault.root, &[(&from, &to)], &known);

    vault.has_moved_to(&to);

    Ok(Json(RenameNoteResponse { from, to, links }))
}

pub async fn rename_folder(
    State(state): State<SharedAppState>,
    Path((vault_name, folder_path)): Path<(String, String)>,
    Json(request): Json<RenameFolderRequest>,
) -> Result<Json<RenameFolderResponse>, (StatusCode, Json<Value>)> {
    // First, as others wait for the follower to save a note.
    let _turn = one_at_a_time().await;
    // The watcher waits until the folder, its note and the indexes have the new name.
    let follower = Follower::new(&state, &vault_name).await;
    let vault = Renaming::of(&state, vault_name).await?;
    in_place(|| rename_folder_in(&vault, follower, folder_path, request))
}

fn rename_folder_in(
    vault: &Renaming,
    follower: Option<Follower>,
    folder_path: String,
    request: RenameFolderRequest,
) -> Result<Json<RenameFolderResponse>, (StatusCode, Json<Value>)> {
    let from = validate_folder_path(&folder_path)?;
    let new_name = validate_folder_name(&request.name)?;
    let from_abs = VaultPath::new(&from)
        .resolve(&vault.root)
        .map_err(note_error)?;
    if !from_abs.is_dir() {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "folder not found", "path": from })),
        ));
    }

    let from_path = StdPath::new(&from);
    let from_name = from_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| bad_request("folder path must include a folder name"))?;
    let parent = from_path
        .parent()
        .and_then(|parent| parent.to_str())
        .unwrap_or("");
    let to = if parent.is_empty() {
        new_name.clone()
    } else {
        format!("{parent}/{new_name}")
    };
    let to_abs = VaultPath::new(&to)
        .resolve(&vault.root)
        .map_err(note_error)?;

    let source_folder_note_name = format!("{from_name}.md");
    let target_folder_note_name = format!("{new_name}.md");
    let source_folder_note_abs = from_abs.join(&source_folder_note_name);
    let source_folder_note_rel = format!("{from}/{source_folder_note_name}");
    let folder_note_exists = source_folder_note_abs.is_file();
    if folder_note_exists {
        // Known before anything moves. The rename below still never replaces a note.
        let target = from_abs.join(&target_folder_note_name);
        if fs::symlink_metadata(&target).is_ok() && !same_entry(&source_folder_note_abs, &target) {
            return Err(conflict(
                FOLDER_NOTE_TAKEN,
                format!("{from}/{target_folder_note_name}"),
            ));
        }
    }

    let known = known_before_move(vault)?;
    rename_new(&from_abs, &to_abs)
        .map_err(|error| rename_error(error, "destination folder already exists", &to))?;

    let mut folder_note_from = None;
    let mut folder_note_to = None;
    if folder_note_exists {
        let moved_folder_note_abs = to_abs.join(&source_folder_note_name);
        let target_folder_note_abs = to_abs.join(&target_folder_note_name);
        let target_folder_note_rel = format!("{to}/{target_folder_note_name}");
        if let Err(error) = rename_new(&moved_folder_note_abs, &target_folder_note_abs) {
            match rename_new(&to_abs, &from_abs) {
                Ok(()) => {}
                Err(rollback_error) => {
                    tracing::error!(
                        "failed to roll back folder rename from {} to {} after folder-note rename error: {}; rollback error: {}",
                        from,
                        to,
                        error,
                        rollback_error
                    );
                }
            }
            return Err(rename_error(
                error,
                FOLDER_NOTE_TAKEN,
                &format!("{from}/{target_folder_note_name}"),
            ));
        }

        folder_note_from = Some(source_folder_note_rel);
        folder_note_to = Some(target_folder_note_rel);
    }

    // The note of the folder first, as it has another name too.
    let mut moved = Vec::new();
    if let (Some(from), Some(to)) = (&folder_note_from, &folder_note_to) {
        moved.push((from.as_str(), to.as_str()));
    }
    moved.push((&from, &to));
    let (links, notes) = update_links(&vault.root, &moved, &known);

    let came_from = |now: &str| {
        moved.iter().find_map(|(from, to)| {
            let below = now.strip_prefix(to)?;
            (below.is_empty() || below.starts_with('/')).then(|| format!("{from}{below}"))
        })
    };

    // The watcher hears only of the folder, and later. The folder is renamed in any case.
    let changed = Changed {
        folders: [from.clone(), to.clone()].into(),
        moved: (notes.iter())
            .filter_map(|now| Some((now.clone(), came_from(now)?)))
            .collect(),
        notes: notes.into_iter().collect(),
        ..Changed::default()
    };
    if let Some(Err(error)) = follower.map(|follower| follower.follow(&changed)) {
        tracing::warn!("index update after renaming {from} to {to} failed: {error}");
    }

    Ok(Json(RenameFolderResponse {
        from,
        to,
        folder_note_from,
        folder_note_to,
        links,
    }))
}

const FOLDER_NOTE_TAKEN: &str = "folder note target already exists";

/// `taken` is the message for a name that is in use: `to`.
fn rename_error(error: std::io::Error, taken: &str, to: &str) -> (StatusCode, Json<Value>) {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => conflict(taken, to),
        // It was there a moment ago: another request moved or deleted it.
        std::io::ErrorKind::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "it was moved or deleted in the meantime" })),
        ),
        std::io::ErrorKind::InvalidFilename => bad_request("the new name is too long"),
        _ => internal_error(error),
    }
}

fn bad_request(message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.into() })),
    )
}

fn conflict(message: impl Into<String>, path: impl Into<String>) -> (StatusCode, Json<Value>) {
    (
        StatusCode::CONFLICT,
        Json(json!({ "error": message.into(), "path": path.into() })),
    )
}

fn validate_folder_path(path: &str) -> Result<String, (StatusCode, Json<Value>)> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return Err(bad_request("folder path must not be empty"));
    }
    let candidate = StdPath::new(trimmed);
    if candidate
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(bad_request("folder path contains unsafe segments"));
    }

    Ok(trimmed.to_string())
}

fn validate_folder_name(name: &str) -> Result<String, (StatusCode, Json<Value>)> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(bad_request("folder name must not be empty"));
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Err(bad_request("folder name must not contain path separators"));
    }
    if trimmed == "." || trimmed == ".." {
        return Err(bad_request("folder name contains unsafe segments"));
    }

    Ok(trimmed.to_string())
}

fn validate_note_name(name: &str) -> Result<String, (StatusCode, Json<Value>)> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(bad_request("note name must not be empty"));
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Err(bad_request("note name must not contain path separators"));
    }
    if trimmed == "." || trimmed == ".." {
        return Err(bad_request("note name contains unsafe segments"));
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
    {
        return Err(bad_request(
            "note name contains characters not allowed in filenames",
        ));
    }
    // Strip trailing .md if user supplied it; we always append it.
    let stripped = trimmed.strip_suffix(".md").unwrap_or(trimmed).trim();
    if stripped.is_empty() {
        return Err(bad_request("note name must not be empty"));
    }
    Ok(stripped.to_string())
}

fn collect_visible_directories(
    vault_root: &StdPath,
    directory: &StdPath,
    folders: &mut Vec<String>,
) -> anyhow::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }

        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }

        let path = entry.path();
        let relative = path
            .strip_prefix(vault_root)?
            .to_string_lossy()
            .replace('\\', "/");
        folders.push(relative);
        collect_visible_directories(vault_root, &path, folders)?;
    }

    Ok(())
}

/// Takes the meaning of a wildcard from `%` and `_`, for a `LIKE … ESCAPE '\'`.
fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn extract_snippet(body_excerpt: &str) -> String {
    let end = (0..=body_excerpt.len().min(200))
        .rev()
        .find(|&end| body_excerpt.is_char_boundary(end))
        .unwrap_or(0);
    let trimmed = &body_excerpt[..end];
    let lines: Vec<&str> = trimmed.lines().take(2).collect();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_extraction() {
        assert_eq!(extract_snippet(""), "");

        assert_eq!(extract_snippet("Short text"), "Short text");

        assert_eq!(
            extract_snippet("Line one\nLine two\nLine three"),
            "Line one\nLine two"
        );

        let long = "a".repeat(300);
        let snippet = extract_snippet(&long);
        assert!(snippet.len() <= 200);

        assert_eq!(
            extract_snippet("First line\nSecond line\nThird line\nFourth line"),
            "First line\nSecond line"
        );

        assert_eq!(extract_snippet("  \n  \n  "), "");
    }
}
