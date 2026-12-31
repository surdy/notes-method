//! notesmith-index: SQLite cache builder and Tantivy full-text search indexing

pub mod cache;
pub mod field_registry;
pub mod indexer;
pub mod link_changes;
mod memory;
pub mod note_properties;
mod open_lock;
mod resolve;
pub mod schema;
pub mod search;
mod stop;
pub mod user_views;
pub mod versions;
mod wait;

pub use cache::VaultCache;
pub use field_registry::{FieldDefinition, FieldRegistry, FieldType};
pub use indexer::CacheIndexer;
pub use memory::{prepare_sqlite, with_budget};
pub use search::{Hit, SearchIndex, SearchResult};
pub use stop::{IsWanted, stop_indexing};
pub use wait::{InUse, WaitBudget, with_advice};
