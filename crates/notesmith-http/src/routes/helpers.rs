use axum::{Json, http::StatusCode};
use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};
use notesmith_query::QueryError;
use serde::Serialize;
use serde_json::{Value, json};
use serde_yaml::{Mapping, Value as YamlValue};

use crate::server::{AppState, Renderer, SharedAppState, VaultState};

#[derive(Debug, Serialize)]
pub struct WriteNoteResponse {
    pub path: String,
    pub hash: String,
}

pub(crate) fn sanitize_slug(input: &str) -> String {
    let sanitized: String = input
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch == ' ' || ch == '-' {
                ch
            } else {
                ' '
            }
        })
        .collect();
    // Collapse multiple spaces and trim
    sanitized.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn internal_error(error: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": error.to_string() })),
    )
}

/// What renders templates of a vault, without holding the lock of the state.
pub(crate) async fn renderer(
    state: &SharedAppState,
    vault_name: &str,
) -> Result<Renderer, (StatusCode, Json<Value>)> {
    let state = state.read().await;
    Ok(vault(&state, vault_name)?.renderer())
}

pub(crate) fn vault<'a>(
    state: &'a AppState,
    name: &str,
) -> Result<&'a VaultState, (StatusCode, Json<Value>)> {
    state.vaults.get(name).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("vault not found: {name}") })),
        )
    })
}

pub(crate) fn query_error(error: QueryError) -> (StatusCode, Json<Value>) {
    let status = match error {
        QueryError::NotReadOnly => StatusCode::BAD_REQUEST,
        QueryError::ExecutionError(_) | QueryError::TookTooLong(_) | QueryError::TooMuchMemory => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        QueryError::Busy => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, Json(json!({ "error": error.to_string() })))
}

/// Map a prompt-template render failure to an HTTP response: missing
/// template 404, bad context SQL as per [`query_error`], anything else 500.
pub(crate) fn render_prompt_error(
    error: crate::prompt_render::RenderError,
) -> (StatusCode, Json<Value>) {
    use crate::prompt_render::RenderError;
    match error {
        RenderError::NotFound { .. } => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": error.to_string() })),
        ),
        RenderError::Query(query) => query_error(query),
        RenderError::Io { .. } | RenderError::Parse(_) => internal_error(error),
    }
}

pub(crate) fn note_error(error: NotesmithError) -> (StatusCode, Json<Value>) {
    let status = match error {
        NotesmithError::AlreadyExists { ref path } | NotesmithError::FolderGone { ref path } => {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": error.to_string(), "path": path.as_str() })),
            );
        }
        // Not a conflict: reading the note again does not help.
        NotesmithError::ReadOnly { ref path } => {
            return with_code(StatusCode::FORBIDDEN, "note_read_only", &error, path);
        }
        NotesmithError::NotReadable { ref path } => {
            return with_code(StatusCode::FORBIDDEN, "note_not_readable", &error, path);
        }
        NotesmithError::FolderReadOnly { ref path } => {
            return with_code(StatusCode::FORBIDDEN, "folder_read_only", &error, path);
        }
        NotesmithError::OldNoteLeft { ref to, .. } => {
            return with_code(
                StatusCode::INTERNAL_SERVER_ERROR,
                "old_note_left",
                &error,
                to,
            );
        }
        NotesmithError::NoteNotFound { .. } => StatusCode::NOT_FOUND,
        NotesmithError::InvalidPath { .. } => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": error.to_string() })))
}

fn with_code(
    status: StatusCode,
    code: &str,
    error: &NotesmithError,
    path: &VaultPath,
) -> (StatusCode, Json<Value>) {
    let body = json!({ "error": code, "message": error.to_string(), "path": path.as_str() });
    (status, Json(body))
}

/// Like [`note_error`], for functions that also fail in other ways.
pub(crate) fn note_or_internal_error(error: anyhow::Error) -> (StatusCode, Json<Value>) {
    let error = match error.downcast::<notesmith_templates::TemplateError>() {
        Ok(notesmith_templates::TemplateError::InvalidPath(error)) => return note_error(error),
        Ok(error) => return internal_error(error),
        Err(error) => error,
    };
    match error.downcast::<NotesmithError>() {
        Ok(error) => note_error(error),
        Err(error) => internal_error(error),
    }
}

pub(crate) fn build_note_document(
    frontmatter: Option<&serde_json::Map<String, Value>>,
    body: Option<&str>,
) -> anyhow::Result<String> {
    let frontmatter = match frontmatter {
        Some(frontmatter) => json_frontmatter_to_mapping(frontmatter)?,
        None => Mapping::new(),
    };
    build_note_document_from_yaml(&frontmatter, body.unwrap_or_default())
}

pub(crate) fn build_note_document_from_yaml(
    frontmatter: &Mapping,
    body: &str,
) -> anyhow::Result<String> {
    let yaml = serialize_yaml_mapping(frontmatter)?;
    Ok(if yaml.is_empty() {
        format!("---\n---\n{body}")
    } else {
        format!("---\n{yaml}\n---\n{body}")
    })
}

fn serialize_yaml_mapping(frontmatter: &Mapping) -> anyhow::Result<String> {
    let serialized = serde_yaml::to_string(&YamlValue::Mapping(frontmatter.clone()))?;
    Ok(serialized
        .strip_prefix("---\n")
        .unwrap_or(&serialized)
        .trim_end_matches('\n')
        .to_string())
}

fn json_frontmatter_to_mapping(
    frontmatter: &serde_json::Map<String, Value>,
) -> anyhow::Result<Mapping> {
    if frontmatter.is_empty() {
        return Ok(Mapping::new());
    }

    let yaml_value = serde_yaml::to_value(Value::Object(frontmatter.clone()))?;
    match yaml_value {
        YamlValue::Mapping(mapping) => Ok(mapping),
        other => Err(anyhow::anyhow!(
            "expected frontmatter object, got {other:?}"
        )),
    }
}

pub(crate) fn raw_frontmatter_to_mapping(raw_frontmatter: Option<&str>) -> anyhow::Result<Mapping> {
    let Some(raw_frontmatter) = raw_frontmatter else {
        return Ok(Mapping::new());
    };

    if raw_frontmatter.trim().is_empty() {
        return Ok(Mapping::new());
    }

    match serde_yaml::from_str::<YamlValue>(raw_frontmatter)? {
        YamlValue::Mapping(mapping) => Ok(mapping),
        YamlValue::Null => Ok(Mapping::new()),
        other => Err(anyhow::anyhow!(
            "frontmatter must be a YAML mapping, got {other:?}"
        )),
    }
}

pub(crate) fn merge_frontmatter(
    target: &mut Mapping,
    updates: &serde_json::Map<String, Value>,
) -> anyhow::Result<()> {
    for (key, value) in updates {
        target.insert(
            YamlValue::String(key.clone()),
            serde_yaml::to_value(value.clone())?,
        );
    }
    Ok(())
}

/// Save a new note, under another name if `path` is taken. The response has the name used.
pub(crate) fn create_note_file(
    root: &std::path::Path,
    path: &VaultPath,
    content: &str,
) -> Result<WriteNoteResponse, (StatusCode, Json<Value>)> {
    let created = notesmith_vault::create_note(root, path, content).map_err(note_error)?;
    Ok(WriteNoteResponse {
        path: created.path.to_string(),
        hash: created.hash,
    })
}

pub(crate) fn write_note(
    engine: &impl VaultEngine,
    root: &std::path::Path,
    path: &VaultPath,
    expected_hash: Option<&str>,
    content: &str,
) -> Result<WriteNoteResponse, (StatusCode, Json<Value>)> {
    match engine
        .write(root, path, expected_hash, content)
        .map_err(note_error)?
    {
        WriteResult::Written { hash } => Ok(WriteNoteResponse {
            path: path.to_string(),
            hash,
        }),
        WriteResult::Conflict { expected, actual } => Err((
            StatusCode::CONFLICT,
            Json(json!({
                "error": "write conflict",
                "path": path.as_str(),
                "expected": expected,
                "actual": actual,
            })),
        )),
    }
}

/// Save what `change` makes of the text of a note, for requests that do not say which text they
/// have read. A text saved meanwhile is changed as well, and never replaced.
pub(crate) fn change_note(
    engine: &impl VaultEngine,
    root: &std::path::Path,
    path: &VaultPath,
    change: impl FnMut(&str) -> Result<String, (StatusCode, Json<Value>)>,
) -> Result<WriteNoteResponse, (StatusCode, Json<Value>)> {
    changed(
        path,
        notesmith_vault::change_note(engine, root, path, note_error, change)?,
    )
}

/// [`change_note`], which asks `may_save` right before it saves. Nothing is saved if that fails.
pub(crate) fn change_note_if(
    root: &std::path::Path,
    path: &VaultPath,
    change: impl FnMut(&str) -> Result<String, (StatusCode, Json<Value>)>,
    may_save: impl Fn() -> Result<(), (StatusCode, Json<Value>)>,
) -> Result<WriteNoteResponse, (StatusCode, Json<Value>)> {
    changed(
        path,
        notesmith_vault::change_note_if(root, path, note_error, change, may_save)?,
    )
}

fn changed(
    path: &VaultPath,
    result: WriteResult,
) -> Result<WriteNoteResponse, (StatusCode, Json<Value>)> {
    match result {
        WriteResult::Written { hash } => Ok(WriteNoteResponse {
            path: path.to_string(),
            hash,
        }),
        WriteResult::Conflict { .. } => Err((
            StatusCode::CONFLICT,
            Json(json!({
                "error": "the note was saved again each time this change was tried, so the change was not made",
                "path": path.as_str(),
            })),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_that_is_there_twice_is_told() {
        let (status, Json(body)) = note_error(NotesmithError::OldNoteLeft {
            from: VaultPath::new("In/n.md"),
            to: VaultPath::new("Out/n.md"),
            reason: std::io::Error::other("busy"),
        });
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body["error"], "old_note_left");
        assert_eq!(body["path"], "Out/n.md");
        assert!(body["message"].as_str().unwrap().contains("both are there"));
    }

    #[test]
    fn a_change_that_never_fits_says_why() {
        let root = tempfile::tempdir().unwrap();
        let note = root.path().join("n.md");
        std::fs::write(&note, "a").unwrap();
        let path = VaultPath::new("n.md");
        let (status, Json(body)) = change_note(
            &notesmith_vault::NativeVaultEngine,
            root.path(),
            &path,
            |content| {
                std::fs::write(&note, format!("{content}a")).unwrap();
                Ok("changed".to_string())
            },
        )
        .err()
        .unwrap();
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["path"], "n.md");
        let reason = body["error"].as_str().unwrap();
        assert!(reason.contains("saved again each time"), "{reason}");
    }
}
