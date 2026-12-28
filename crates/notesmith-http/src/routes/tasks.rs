use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use notesmith_core::VaultPath;
use notesmith_tasks::{AddTaskOptions, ToggleError, add_task, toggle_task};
use notesmith_vault::{NativeVaultEngine, NotToggled, TaskPlace, apply_save_pipeline, toggle_at};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};
use tokio::sync::Semaphore;

use crate::events::{self, EventType, VaultEvent};
use crate::note_page::{NotChangeable, may_be_changed};
use crate::off_thread::Workers;
use crate::server::{SharedAppState, VaultState};

use super::helpers::{WriteNoteResponse, change_note, internal_error, note_error, vault};

#[derive(Debug, Deserialize)]
pub struct TaskFilters {
    pub status: Option<String>,
    pub field: Option<String>,
    pub due_before: Option<String>,
    #[serde(default = "default_task_limit")]
    pub limit: usize,
}

fn default_task_limit() -> usize {
    200
}

#[derive(Debug, Serialize)]
pub struct TaskSummary {
    pub task_hash: Option<String>,
    pub note_path: String,
    pub line_number: i64,
    pub status: String,
    pub status_char: String,
    pub status_group: String,
    pub text: String,
    pub note_title: Option<String>,
    pub fields: HashMap<String, String>,
}

pub async fn list_tasks(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Query(filters): Query<TaskFilters>,
) -> Result<Json<Vec<TaskSummary>>, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let mut conditions = vec!["1=1".to_string()];
    if let Some(ref status) = filters.status {
        let status_char = vault.cache.statuses().by_name(status).map_err(|err| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": err })),
            )
        })?;
        conditions.push(format!(
            "t.status_char = '{}'",
            escape_sql_char(status_char)
        ));
    }
    if let Some(ref field_filter) = filters.field {
        if let Some((key, value)) = field_filter.split_once('=') {
            conditions.push(format!(
                "EXISTS (SELECT 1 FROM task_fields tf WHERE tf.vault_name = t.vault_name AND tf.task_id = t.id AND tf.key = '{}' AND tf.value = '{}')",
                key.replace('\'', "''"),
                value.replace('\'', "''")
            ));
        }
    }
    if let Some(ref due_before) = filters.due_before {
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM task_fields tf WHERE tf.vault_name = t.vault_name AND tf.task_id = t.id AND tf.key = 'due' AND tf.value < '{}')",
            due_before.replace('\'', "''")
        ));
    }

    let sql = format!(
        "SELECT t.id, t.content_hash, t.note_path, t.line_number, t.status_char, t.status_group, t.text, n.title \
         FROM tasks t \
         JOIN notes n ON n.vault_name = t.vault_name AND n.path = t.note_path \
         WHERE {} ORDER BY t.line_number ASC LIMIT {}",
        conditions.join(" AND "),
        filters.limit
    );

    let statuses = vault.cache.statuses();
    let conn = vault.cache.connection();
    let mut stmt = conn.prepare(&sql).map_err(internal_error)?;

    struct RawTask {
        id: i64,
        task_hash: Option<String>,
        note_path: String,
        line_number: i64,
        status_char: String,
        status_group: String,
        text: String,
        note_title: Option<String>,
    }

    let raw_tasks = stmt
        .query_map([], |row| {
            Ok(RawTask {
                id: row.get(0)?,
                task_hash: row.get(1)?,
                note_path: row.get(2)?,
                line_number: row.get(3)?,
                status_char: row.get(4)?,
                status_group: row.get(5)?,
                text: row.get(6)?,
                note_title: row.get(7)?,
            })
        })
        .map_err(internal_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal_error)?;

    let task_ids: Vec<i64> = raw_tasks.iter().map(|task| task.id).collect();
    let mut fields_map: HashMap<i64, HashMap<String, String>> = HashMap::new();

    if !task_ids.is_empty() {
        let placeholders = task_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let fields_sql = format!(
            "SELECT task_id, key, value FROM task_fields WHERE vault_name = ?1 AND task_id IN ({placeholders})"
        );
        let mut fields_stmt = conn.prepare(&fields_sql).map_err(internal_error)?;
        let rows = fields_stmt
            .query_map([vault_name.as_str()], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(internal_error)?;
        for row in rows {
            let (task_id, key, value) = row.map_err(internal_error)?;
            fields_map.entry(task_id).or_default().insert(key, value);
        }
    }

    let mut name = statuses.names();
    let tasks = raw_tasks
        .into_iter()
        .map(|task| TaskSummary {
            task_hash: task.task_hash,
            note_path: task.note_path,
            line_number: task.line_number,
            status: name(&task.status_char),
            status_char: task.status_char,
            status_group: task.status_group,
            text: task.text,
            note_title: task.note_title,
            fields: fields_map.remove(&task.id).unwrap_or_default(),
        })
        .collect();

    Ok(Json(tasks))
}

#[derive(Debug, Deserialize)]
pub struct AddTaskRequest {
    pub note_path: String,
    pub description: String,
    pub status_char: Option<String>,
    pub fields: Option<HashMap<String, String>>,
}

pub async fn create_task(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Json(request): Json<AddTaskRequest>,
) -> Result<(StatusCode, Json<WriteNoteResponse>), (StatusCode, Json<Value>)> {
    let state = state.read().await;
    let vault = state.vaults.get(&vault_name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {vault_name}") })),
        )
    })?;

    let note_path = VaultPath::new(request.note_path);
    if let Some(fields) = &request.fields {
        if let Some(due) = fields.get("due") {
            validate_due_string(due).map_err(|err| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "error": err })),
                )
            })?;
        }
        if let Some(priority) = fields.get("priority") {
            parse_priority_str(priority).map_err(|err| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "error": err })),
                )
            })?;
        }
    }

    let status_char = request
        .status_char
        .as_deref()
        .map(|status| status.chars().next().unwrap_or(' '))
        .unwrap_or(' ');

    let opts = AddTaskOptions {
        status_char: Some(status_char),
        fields: request.fields.unwrap_or_default(),
    };

    let response = change_note(&vault.engine, &vault.root, &note_path, |current_content| {
        let updated = add_task(current_content, &request.description, &opts);
        Ok(apply_save_pipeline(&updated))
    })?;

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::TaskUpdated, note_path.as_str()),
    );

    Ok((StatusCode::CREATED, Json(response)))
}

#[derive(Debug, Deserialize)]
pub struct ToggleTaskRequest {
    pub note_path: String,
    /// Which task: either the hash of its line, or its place.
    pub task_hash: Option<String>,
    pub task: Option<TaskPlace>,
    #[serde(alias = "status")]
    pub new_status: String,
}

/// Each reads the tree of a note, which takes a third of a second for a hostile one of 1 MiB. Apart from
/// the pages, so that a click does not wait for those.
static CHANGES: Workers = Workers {
    name: "task-change",
    most: Semaphore::const_new(4),
    longest_wait: Duration::from_secs(20),
    longest_work: Duration::from_secs(30),
};

pub async fn toggle_task_status(
    State(state): State<SharedAppState>,
    Path(vault_name): Path<String>,
    Json(request): Json<ToggleTaskRequest>,
) -> Result<Json<WriteNoteResponse>, Response> {
    let state = state.read().await;
    let vault = vault(&state, &vault_name).map_err(IntoResponse::into_response)?;
    let statuses = vault.cache.statuses();
    let new_status = statuses
        .by_name(&request.new_status)
        .map_err(|err| unprocessable(&err).into_response())?;

    let note_path = VaultPath::new(request.note_path);
    let response = match (request.task_hash, request.task) {
        (Some(hash), None) => toggle_by_hash(vault, &note_path, &hash, new_status)
            .map_err(IntoResponse::into_response)?,
        (None, Some(task)) => {
            let root = vault.root.clone();
            let (sender, buffer) = (state.event_tx.clone(), state.event_buffer.clone());
            // A change of the vaults would wait for it, and every other request for that.
            drop(state);
            // Whoever asked may be gone when it is done, and others have to hear of it all the same.
            let change = move || {
                let changed = toggle_by_place(&root, &note_path, &task, new_status)?;
                let event =
                    VaultEvent::new(&vault_name, EventType::TaskUpdated, note_path.as_str());
                events::emit(&sender, &buffer, event);
                Ok(changed)
            };
            let changed: Result<_, (StatusCode, Json<Value>)> = CHANGES.run(change).await?;
            return Ok(Json(changed.map_err(IntoResponse::into_response)?));
        }
        _ => {
            let error = "either `task_hash` or `task` has to say which task";
            return Err(unprocessable(error).into_response());
        }
    };

    events::emit(
        &state.event_tx,
        &state.event_buffer,
        VaultEvent::new(&vault_name, EventType::TaskUpdated, note_path.as_str()),
    );

    Ok(Json(response))
}

fn toggle_by_hash(
    vault: &VaultState,
    note_path: &VaultPath,
    task_hash: &str,
    new_status: char,
) -> Result<WriteNoteResponse, (StatusCode, Json<Value>)> {
    change_note(&vault.engine, &vault.root, note_path, |current_content| {
        let updated = toggle_task(current_content, task_hash, new_status).map_err(|err| {
            let (status, msg) = match &err {
                ToggleError::TaskNotFound { .. } => (StatusCode::NOT_FOUND, err.to_string()),
                ToggleError::HashCollision { .. } => (StatusCode::CONFLICT, err.to_string()),
            };
            (status, Json(json!({ "error": msg })))
        })?;
        Ok(apply_save_pipeline(&updated))
    })
}

/// The task has to be where the page had it, in the text that is replaced. So this is asked again if somebody
/// saves the note meanwhile.
fn toggle_by_place(
    root: &std::path::Path,
    note_path: &VaultPath,
    task: &TaskPlace,
    new_status: char,
) -> Result<WriteNoteResponse, (StatusCode, Json<Value>)> {
    let error = |status, code: &str, error: &dyn std::fmt::Display| {
        let body =
            json!({ "error": code, "message": error.to_string(), "path": note_path.as_str() });
        (status, Json(body))
    };
    let is_allowed = || {
        may_be_changed(root, note_path).map_err(|reason| match reason {
            NotChangeable::Unreadable(reason) => note_error(reason),
            NotChangeable::IsLink => error(StatusCode::FORBIDDEN, "note_is_link", &reason),
            NotChangeable::Outside => error(StatusCode::FORBIDDEN, "note_outside_vault", &reason),
        })
    };
    // Before the note is read, because a pipe with its name would never end.
    is_allowed()?;
    change_note(&NativeVaultEngine, root, note_path, |note| {
        is_allowed()?;
        let changed = toggle_at(note, task, new_status).map_err(|reason| match reason {
            NotToggled::Changed => error(StatusCode::CONFLICT, "note_changed", &reason),
            NotToggled::NotInBox(_) => unprocessable(&reason.to_string()),
        })?;
        Ok(apply_save_pipeline(&changed))
    })
}

fn unprocessable(error: &str) -> (StatusCode, Json<Value>) {
    let body = Json(json!({ "error": error }));
    (StatusCode::UNPROCESSABLE_ENTITY, body)
}

fn parse_priority_str(s: &str) -> Result<String, String> {
    match s {
        "highest" | "high" | "medium" | "low" | "lowest" => Ok(s.to_string()),
        other if !other.trim().is_empty() => Ok(other.trim().to_string()),
        _ => Err("priority must not be empty".to_string()),
    }
}

fn validate_due_string(s: &str) -> Result<String, String> {
    s.parse::<chrono::NaiveDate>()
        .map(|date| date.to_string())
        .map_err(|err| format!("invalid due date: {err}"))
}

fn escape_sql_char(ch: char) -> String {
    ch.to_string().replace('\'', "''")
}
