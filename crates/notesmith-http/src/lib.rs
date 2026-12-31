//! notesmith-http: Axum daemon, REST endpoints, SSE, and static app serving

pub mod access;
mod changed_folders;
pub mod config_io;
pub mod config_watcher;
pub mod embed_scheduler;
pub mod events;
pub mod hooks;
pub mod ingest_scheduler;
pub mod jobs;
pub mod logging;
mod note_page;
mod off_thread;
mod opened_file;
mod page_policy;
pub mod parse_warnings;
pub mod prompt_render;
pub mod routes;
pub mod scheduler;
pub mod server;
pub mod storage;
#[cfg(test)]
mod test_log;
pub mod transcribe_scheduler;
pub mod vault_files;
pub mod vault_folder;
mod vault_tasks;
pub mod watcher;

pub const API_SCHEMA_VERSION: u32 = 1;

pub use access::{AccessPolicy, GuardedRouter};
pub use events::{EventBuffer, EventSender, EventType, VaultEvent, create_event_channel};
pub use hooks::{HookVaultContext, start_hook_listener};
pub use note_page::{CopiedNote, NotCopied, copy_note};
pub use routes::files::file_address;
pub use scheduler::{catch_up_daily_notes, ensure_daily_note};
pub use server::{
    AppState, SharedAppState, VaultState, build_app_state, build_router, create_vault_state, serve,
    serve_configured_vaults, serve_shared_with_listener, serve_with_listener,
};
pub use storage::StorageDirs;
pub use watcher::{VaultWatcher, watch_all_vaults, watch_vault};
