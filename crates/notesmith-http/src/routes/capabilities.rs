use axum::{Json, http::request::Parts};
use serde_json::{Value, json};

use crate::access::FromThisComputer;

pub async fn ping() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok" }))
}

pub async fn get_capabilities(request: Parts) -> Json<Value> {
    let elsewhere = FromThisComputer::check(&request).is_none();
    Json(json!({
        "deployment_mode": "desktop",
        "can_edit_global_config": true,
        "can_edit_vault_config": true,
        "can_open_local_paths": true,
        "restart_required_fields": ["daemon.bind"],
        "folder_picker": false,
        "vaults_root": null,
        // Pages of notes in parts, and changes of a task by its place on such a page.
        "note_page": 1,
        "add_vault_refusal": elsewhere.then_some(FromThisComputer::ADD_REFUSAL),
        "delete_vault_files_refusal": elsewhere.then_some(FromThisComputer::DELETE_REFUSAL),
        "embeddings": {
            "compiled_in": notesmith_embed::LOCAL_EMBED_COMPILED,
            "model": notesmith_embed::CANONICAL_MODEL_ID,
            "dim": notesmith_embed::CANONICAL_DIM,
        },
        "transcription": {
            "compiled_in": notesmith_transcribe::LOCAL_WHISPER_COMPILED,
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Parts {
        axum::http::Request::new(()).into_parts().0
    }

    #[tokio::test]
    async fn capabilities_advertise_embeddings_block() {
        let Json(caps) = get_capabilities(request()).await;
        let embeddings = &caps["embeddings"];

        // Process-global facts only — per-vault `enabled` lives in vault config,
        // not here (ADR 0018 §9.3).
        assert!(embeddings.get("enabled").is_none());
        assert_eq!(
            embeddings["compiled_in"],
            Value::Bool(notesmith_embed::LOCAL_EMBED_COMPILED)
        );
        assert_eq!(embeddings["model"], notesmith_embed::CANONICAL_MODEL_ID);
        assert_eq!(embeddings["dim"], notesmith_embed::CANONICAL_DIM);
    }

    #[tokio::test]
    async fn capabilities_advertise_transcription_block() {
        let Json(caps) = get_capabilities(request()).await;
        let transcription = &caps["transcription"];

        // Process-global fact only — per-vault `enabled` lives in vault config.
        assert!(transcription.get("enabled").is_none());
        assert_eq!(
            transcription["compiled_in"],
            Value::Bool(notesmith_transcribe::LOCAL_WHISPER_COMPILED)
        );
    }
}
