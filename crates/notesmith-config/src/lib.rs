//! notesmith-config: Global and per-vault configuration loading and validation

pub mod detection;
pub mod error;
pub mod global;
pub mod jobs;
pub mod lockfile;
pub mod migration;
pub mod task_statuses;
pub mod vault;

/// The daemon wants this header on requests from other computers. Any value will do; Notesmith's
/// own programs send their version. In lower case, as the types for headers need it.
pub const CLIENT_HEADER: &str = "x-notesmith-client-version";

pub use detection::{
    DetectedVault, DetectionSource, VAULT_CONFIG_DIR, VAULT_CONFIG_FILE, detect_vault,
    walk_up_for_vault,
};
pub use error::ConfigError;
pub use global::{
    AgentEntry, AgentsConfig, CompanionMemoryConfig, DaemonConfig, GlobalConfig, McpConfig,
    McpServerEntry, VaultRegistration, expand_path_vars,
};
pub use jobs::{JobAgentConfig, JobAgentField, JobConfig};
pub use lockfile::DaemonLockfile;
pub use task_statuses::{TaskStatusProblem, TaskStatuses};
pub use vault::{
    AppearanceConfig, CURRENT_SCHEMA_VERSION, CaptureConfig, ClipConfig, ClipTemplate, DailyConfig,
    EditorConfig, EmbedConfig, GitConfig, HooksConfig, IngestConfig, PeriodKindConfig,
    PeriodicConfig, PeriodicNoteMatch, TranscribeConfig, VaultConfig,
};
