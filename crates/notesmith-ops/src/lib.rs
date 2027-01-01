//! notesmith-ops: the canonical vault operations layer.
//!
//! [`Ops`] defines every vault operation an agent surface needs (reads and
//! writes). [`LocalOps`] is the in-process implementation backed by the
//! engine, cache, search index and template engine. [`ReadOnlyOps`] wraps any
//! [`Ops`] and rejects every mutating operation, so a read-only agent surface
//! can be exposed without authentication.
//!
//! See `docs/adr/0010-agent-access-architecture.md`.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use chrono::{Local, NaiveDate, NaiveDateTime};
use notesmith_config::{PeriodicConfig, VaultConfig};
use notesmith_core::{
    Note, NotesmithError, PeriodKind, VaultEngine, VaultName, VaultPath, WriteResult,
};
use notesmith_index::note_properties::note_properties;
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_query::execute_sql;
use notesmith_routing::{RoutingEngine, RoutingError};
use notesmith_tasks::toggle_task;
use notesmith_templates::TemplateEngine;
use notesmith_vault::managed_section::update_managed_section as splice_managed_section;
use notesmith_vault::{
    NativeVaultEngine, Properties, append_text, apply_save_pipeline,
    apply_save_pipeline_with_timestamp, change_note, create_note_at, delete_unchanged,
    ends_with_line, line_ending, note_with, parse_note, set_properties,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use serde_yaml::{Mapping, Value as YamlValue};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub mod document;
pub mod hybrid;
pub mod memory;
pub mod periodic;
pub mod related;
pub mod time_query;
pub mod youtube;
pub use document::{parsed_document_to_value, read_document};
pub use hybrid::{DEFAULT_RRF_K, HybridHit, HybridSearch, rrf_fuse};
pub use memory::{
    DEFAULT_MEMORY_LIST_LIMIT, DEFAULT_MEMORY_RECALL_LIMIT, DEFAULT_MEMORY_REVIEW_LIMIT,
    FactNoteMeta, MAX_MEMORY_LIST_LIMIT, MAX_MEMORY_RECALL_LIMIT, MAX_MEMORY_REVIEW_LIMIT,
    MemoryListFact, MemoryListResponse, MemoryMutationPlan, MemoryMutationPreview, MemoryRecallHit,
    MemoryRecallResponse, MemoryReviewCandidate,
};
pub use youtube::{youtube_outcome_to_value, youtube_transcript};

/// Result alias for vault operations.
pub type Result<T> = anyhow::Result<T>;

/// Metadata filters for [`Ops::vault_search`]. All predicates AND together;
/// an array-valued field predicate is OR within its key. List-valued
/// frontmatter matches by exact membership (via the normalized
/// `field_values` index), never by substring.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchFilters {
    /// Field key → exact value (string) or any-of values (array).
    #[serde(default)]
    pub fields: HashMap<String, FieldFilter>,
    /// Tags the note must all carry.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Vault-relative path prefix, e.g. `Meetings/`.
    #[serde(default)]
    pub path_prefix: Option<String>,
}

/// One field predicate: a single exact value, or any of several.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum FieldFilter {
    One(String),
    Any(Vec<String>),
}

impl SearchFilters {
    /// True when no predicate is present — equivalent to passing no filters.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.tags.is_empty() && self.path_prefix.is_none()
    }
}

/// Split a search-box query into free text plus [`SearchFilters`] parsed from
/// `key:value` tokens, so `renewal customer:Acme audience:internal` works in
/// any plain text box.
///
/// Token rules (values may be double-quoted to include spaces):
/// - `tag:foo` -> tags
/// - `path:Meetings/` -> path prefix (last one wins)
/// - `customer:` / `stream:` / `attendee:` (and their plural forms) -> the
///   corresponding wikilink list field, with the value wrapped as `[[...]]`
///   unless already wrapped
/// - any other `key:value` -> exact match on that field
///
/// Repeating the same field key ORs the values (matching filter semantics).
/// Everything else is returned as the free-text query.
pub fn parse_search_query(query: &str) -> (String, SearchFilters) {
    let mut text_terms: Vec<String> = Vec::new();
    let mut filters = SearchFilters::default();

    for token in tokenize_query(query) {
        let Some((key, raw_value)) = token.split_once(':') else {
            text_terms.push(token);
            continue;
        };
        let value = raw_value.trim_matches('"').to_string();
        let key_is_fieldlike = !key.is_empty()
            && key.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        // Times (12:30) and URLs (https://…) are text, not filters.
        if !key_is_fieldlike || value.is_empty() || token.contains("://") {
            text_terms.push(token);
            continue;
        }

        let (field_key, value) = match key {
            "tag" | "tags" => {
                filters.tags.push(value);
                continue;
            }
            "path" => {
                filters.path_prefix = Some(value);
                continue;
            }
            "customer" | "customers" => ("customers", ensure_wikilink(value)),
            "stream" | "streams" => ("streams", ensure_wikilink(value)),
            "attendee" | "attendees" => ("attendees", ensure_wikilink(value)),
            other => (other, value),
        };

        match filters.fields.entry(field_key.to_string()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(FieldFilter::One(value));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let merged = match entry.get() {
                    FieldFilter::One(existing) => vec![existing.clone(), value],
                    FieldFilter::Any(existing) => {
                        let mut merged = existing.clone();
                        merged.push(value);
                        merged
                    }
                };
                entry.insert(FieldFilter::Any(merged));
            }
        }
    }

    (text_terms.join(" "), filters)
}

fn ensure_wikilink(value: String) -> String {
    if value.starts_with("[[") && value.ends_with("]]") {
        value
    } else {
        format!("[[{value}]]")
    }
}

/// Whitespace tokenizer that keeps double-quoted spans (including in
/// `key:"quoted value"` form) inside one token.
fn tokenize_query(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in query.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                current.push(ch);
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Resolve metadata filters to the set of note paths satisfying every
/// predicate. An unsatisfiable filter yields an empty set (search then
/// returns no hits rather than erroring).
pub fn resolve_filter_paths(
    cache: &VaultCache,
    filters: &SearchFilters,
) -> Result<HashSet<String>> {
    let mut conditions = vec!["1=1".to_string()];
    for (key, filter) in &filters.fields {
        let values: Vec<&String> = match filter {
            FieldFilter::One(value) => vec![value],
            FieldFilter::Any(values) => values.iter().collect(),
        };
        if values.is_empty() {
            continue;
        }
        let value_list = values
            .iter()
            .map(|value| format!("'{}'", escape_sql_string(value)))
            .collect::<Vec<_>>()
            .join(", ");
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM field_values fv WHERE fv.vault_name = n.vault_name \
             AND fv.note_path = n.path AND fv.key = '{}' AND fv.value IN ({value_list}))",
            escape_sql_string(key)
        ));
    }
    for tag in &filters.tags {
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM tags tg WHERE tg.vault_name = n.vault_name \
             AND tg.note_path = n.path AND tg.tag = '{}')",
            escape_sql_string(tag)
        ));
    }
    if let Some(prefix) = &filters.path_prefix {
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        conditions.push(format!(
            "n.path LIKE '{}%' ESCAPE '\\'",
            escape_sql_string(&escaped)
        ));
    }

    let sql = format!(
        "SELECT n.path FROM notes n WHERE {}",
        conditions.join(" AND ")
    );
    let conn = cache.connection();
    let mut stmt = conn.prepare(&sql)?;
    let paths = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<HashSet<_>, _>>()?;
    Ok(paths)
}

/// The canonical vault operation surface.
///
/// Read operations never mutate the vault; write operations create, update,
/// move or delete note content. [`ReadOnlyOps`] exploits this split to expose
/// a surface where the write operations are unavailable.
pub trait Ops: Send + Sync {
    // --- identity ---

    /// The name of the vault this operation surface is bound to. Used to ground
    /// agents/tools in the active vault (e.g. naming the vault in MCP tool
    /// descriptions) so they don't confuse it with another vault's tools.
    fn vault_name(&self) -> &str;

    // --- reads ---

    /// Read a single note's raw content and parsed frontmatter.
    fn get_note(&self, path: &str) -> Result<Value>;
    /// Full-text search across the vault.
    fn search_notes(&self, query: &str, limit: Option<usize>) -> Result<Value>;
    /// Hybrid lexical + semantic search: fuses Tantivy lexical ranking with
    /// vector similarity via RRF, returning path + snippet hits for grounding.
    /// Degrades to lexical-only until embeddings are available. Optional
    /// metadata filters resolve to an allowed-path set that scopes both
    /// rankers: exact field values (list fields match by membership, an array
    /// value is OR within its key), tags, and a path prefix — AND across
    /// predicates.
    fn vault_search(
        &self,
        query: &str,
        limit: Option<usize>,
        filters: Option<&SearchFilters>,
    ) -> Result<Value>;
    /// Recall active fact-memory notes matching a query, optionally scoped to
    /// `user` plus an exact companion scope such as `vault:<name>`.
    fn memory_recall(
        &self,
        query: &str,
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value>;
    /// List fact-memory notes, defaulting to active non-example facts.
    fn memory_list(
        &self,
        scope: Option<&str>,
        status: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value>;
    /// Resolve a natural-language time expression (e.g. "last week", "in May")
    /// into a date range and return note references whose chosen date field
    /// (or, for periodic notes, whose period) falls within it. An optional
    /// `query` further restricts results to notes matching a keyword.
    fn time_query(
        &self,
        when: &str,
        date_field: Option<&str>,
        query: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value>;
    /// Run a read-only SQL query against the vault cache.
    fn query_sql(&self, sql: &str) -> Result<Value>;
    /// List notes, optionally filtered by type/kind, exact field values
    /// (list fields match by membership), and archived state.
    fn list_notes(
        &self,
        note_type: Option<&str>,
        fields: Option<&HashMap<String, String>>,
        archived: Option<bool>,
    ) -> Result<Value>;
    /// List tasks, optionally filtered by status and exact effective field
    /// values (task-level inline fields override the containing note's
    /// frontmatter per key; list fields match by membership).
    fn list_tasks(
        &self,
        status: Option<&str>,
        fields: Option<&HashMap<String, String>>,
    ) -> Result<Value>;
    /// Summarise the vault's structure from the index: totals, the most-used
    /// tags, the most-linked-to notes, and orphan notes (no resolved incoming
    /// or outgoing links). `top` caps how many rows each ranked list returns.
    /// Embedding-independent — reads only the note index.
    fn vault_stats(&self, top: Option<usize>) -> Result<Value>;
    /// Resolve an MCP-style resource URI to its text content.
    fn read_resource(&self, uri: &str) -> Result<String>;

    /// Parse a PDF/EPUB at a vault-relative `path` into extracted text, chunks,
    /// provenance metadata, and a normalized note body. Read-only: it never
    /// writes the vault (callers persist the note separately).
    fn read_document(&self, path: &str) -> Result<Value>;

    // --- writes ---

    /// Create a new note; errors if the target already exists.
    fn create_note(
        &self,
        title: &str,
        content: Option<&str>,
        folder: Option<&str>,
        frontmatter: Option<&Map<String, Value>>,
    ) -> Result<Value>;
    /// Replace the whole text of a note that is there, but only the text with `expected_hash`.
    ///
    /// [`Ops::get_note`] gives the hash together with the whole text. Without a hash this is
    /// refused, as nothing tells then which text the caller has read.
    fn update_note(&self, path: &str, content: &str, expected_hash: Option<&str>) -> Result<Value>;
    /// Replace the interior of one **managed section** in place.
    ///
    /// Deterministic and byte-preserving: only the bytes between the
    /// `<!-- notesmith:section:begin <id> -->` / `<!-- notesmith:section:end <id> -->`
    /// marker pair change. Everything else — human prose, trailing whitespace,
    /// mixed line endings, other managed sections, and the YAML frontmatter —
    /// is copied through untouched. In particular the save pipeline is
    /// deliberately **not** run, so no automatic `updated:` stamp is applied
    /// (see `docs/managed-sections.md`).
    ///
    /// When the pair is absent, `append_if_missing` appends one complete block
    /// at EOF; otherwise a structured not-found error is returned. Malformed
    /// layouts (duplicate, inverted or unpaired markers) always error and never
    /// write. With `expected_hash` only the note with that text is changed.
    /// Without it, the section is replaced in the text that is there now, also
    /// if somebody saves the note meanwhile. The result has a `hash` only in the
    /// first case, as the caller has not seen the rest of the note in the second.
    fn update_managed_section(
        &self,
        path: &str,
        section_id: &str,
        content: &str,
        append_if_missing: bool,
        expected_hash: Option<&str>,
    ) -> Result<Value>;
    /// Append content to an existing note, whatever its text is now. The result has no hash, as
    /// the caller may not have seen that text.
    fn append_to_note(&self, path: &str, content: &str) -> Result<Value>;
    /// Route/archive a note according to the vault routing rules.
    fn archive_note(&self, path: &str) -> Result<Value>;
    /// Toggle a task's status within a note. The result has no hash, as for `append_to_note`.
    fn update_task_status(&self, note_path: &str, task_hash: &str, status: &str) -> Result<Value>;
    /// Capture a quick note into the capture folder.
    fn inbox_add(&self, content: &str, title: Option<&str>) -> Result<Value>;
    /// Create today's (or a given date's) daily note if missing.
    fn create_daily_note(&self, date: Option<&str>) -> Result<Value>;
    /// Instantiate a template into a new note.
    fn create_from_template(
        &self,
        template_name: &str,
        prompts: Option<HashMap<String, String>>,
    ) -> Result<Value>;
    /// Preview/apply creation of a new fact-memory note under `facts/`.
    #[allow(clippy::too_many_arguments)]
    fn memory_save(
        &self,
        title: &str,
        claim: &str,
        description: Option<&str>,
        scope: &str,
        subject: Option<&str>,
        certainty: &str,
        source: Option<&str>,
        confirmed: Option<&str>,
        supersedes: Option<&str>,
        tags: Option<Vec<String>>,
        acknowledge_inference: bool,
        confirm_apply: bool,
        preview_token: Option<&str>,
    ) -> Result<Value>;
    /// Preview/apply an update to an existing fact-memory note.
    #[allow(clippy::too_many_arguments)]
    fn memory_update(
        &self,
        path: &str,
        expected_hash: &str,
        title: Option<&str>,
        claim: Option<&str>,
        description: Option<&str>,
        body: Option<&str>,
        scope: Option<&str>,
        subject: Option<&str>,
        certainty: Option<&str>,
        source: Option<&str>,
        status: Option<&str>,
        confirmed: Option<&str>,
        tags: Option<Vec<String>>,
        confirm_apply: bool,
        preview_token: Option<&str>,
        acknowledge_inference: bool,
    ) -> Result<Value>;
    /// Preview/apply a supersession from one fact to a replacement fact.
    #[allow(clippy::too_many_arguments)]
    fn memory_supersede(
        &self,
        path: &str,
        expected_hash: &str,
        new_title: &str,
        new_claim: &str,
        description: Option<&str>,
        scope: &str,
        subject: Option<&str>,
        certainty: &str,
        source: Option<&str>,
        confirmed: Option<&str>,
        tags: Option<Vec<String>>,
        acknowledge_inference: bool,
        confirm_apply: bool,
        preview_token: Option<&str>,
    ) -> Result<Value>;
    /// Hard-delete a fact note. Intended only for mistakes or sensitive material.
    fn memory_delete(&self, path: &str, expected_hash: &str, confirm_delete: bool)
    -> Result<Value>;
}

/// The error for a text that is not there any more. It does not give the hash of the present
/// one: a caller could send that without having read the text.
fn changed_since_read(path: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "write conflict for {path}: the note does not have the text of this expected_hash any \
         more, so nothing was changed. Read the note again with get_note, make your change in the \
         text that is there now, and send the hash that get_note gives with it"
    )
}

/// What `list_tasks` gives as `task_hash`. The hash of the line itself is that of the whole note
/// if there is nothing else in it, and the list does not show all of the line.
/// `update_task_status` takes both, as HTTP and the command line give the hash of the line.
fn listed_task_hash(line_hash: &str) -> String {
    blake3::hash(format!("task {line_hash}").as_bytes())
        .to_hex()
        .to_string()
}

/// Error returned when a write operation is attempted on a read-only surface.
fn read_only_error(op: &str) -> anyhow::Error {
    anyhow::anyhow!("operation '{op}' is not permitted on a read-only surface")
}

/// In-process implementation of [`Ops`], backed by the vault engine, cache,
/// search index and template engine.
pub struct LocalOps {
    vault_name: String,
    vault_root: PathBuf,
    engine: Arc<dyn VaultEngine>,
    cache: Arc<VaultCache>,
    search_index: Arc<SearchIndex>,
    template_engine: Arc<TemplateEngine>,
    vault_config: VaultConfig,
    timestamp_provider: Arc<dyn Fn() -> String + Send + Sync>,
    preview_signing_key: Arc<[u8; blake3::KEY_LEN]>,
    /// Lazily-built hybrid (lexical+semantic) searcher. Memoised once the
    /// vault's `embeddings.db` exists and opens cleanly; until then each
    /// `vault_search` degrades to lexical-only.
    hybrid: std::sync::OnceLock<Arc<HybridSearch>>,
}

impl Clone for LocalOps {
    fn clone(&self) -> Self {
        let hybrid = std::sync::OnceLock::new();
        if let Some(searcher) = self.hybrid.get() {
            let _ = hybrid.set(Arc::clone(searcher));
        }
        Self {
            vault_name: self.vault_name.clone(),
            vault_root: self.vault_root.clone(),
            engine: Arc::clone(&self.engine),
            cache: Arc::clone(&self.cache),
            search_index: Arc::clone(&self.search_index),
            template_engine: Arc::clone(&self.template_engine),
            vault_config: self.vault_config.clone(),
            timestamp_provider: Arc::clone(&self.timestamp_provider),
            preview_signing_key: Arc::clone(&self.preview_signing_key),
            hybrid,
        }
    }
}

#[derive(Debug, Clone)]
struct FactDraft {
    title: String,
    claim: String,
    description: String,
    scope: String,
    subject: Option<String>,
    certainty: String,
    source: Option<String>,
    status: String,
    confirmed: String,
    supersedes: Option<String>,
    tags: Vec<String>,
}

#[derive(Debug, Clone)]
struct LoadedFactNote {
    path: String,
    content: String,
    note: Note,
    title: String,
    claim: String,
    description: String,
    scope: Option<String>,
    subject: Option<String>,
    certainty: Option<String>,
    source: Option<String>,
    status: String,
    confirmed: Option<String>,
    supersedes: Option<String>,
    tags: Vec<String>,
    created: Option<String>,
    updated: Option<String>,
}

#[derive(Debug, Clone)]
struct PlannedFactDocument {
    path: String,
    content: String,
    hash: String,
}

#[derive(Serialize)]
struct MemoryPreviewTokenCandidate {
    path: String,
    hash: String,
    score: f32,
    rank: usize,
    lexical_rank: Option<usize>,
    semantic_rank: Option<usize>,
    exact_duplicate: bool,
}

/// What a preview token is bound to. The token does not have it in it, only a keyed hash of it:
/// the caller may not have read the notes that the hashes in here belong to.
#[derive(Serialize)]
struct MemoryPreviewTokenPayload {
    version: u8,
    operation: String,
    current_path: Option<String>,
    expected_hash: Option<String>,
    mutation_timestamp: String,
    proposed_path: String,
    proposed_hash: String,
    candidates: Vec<MemoryPreviewTokenCandidate>,
}

impl LocalOps {
    pub fn new_preview_signing_key() -> Arc<[u8; blake3::KEY_LEN]> {
        let mut key = [0_u8; blake3::KEY_LEN];
        key[..16].copy_from_slice(&Uuid::new_v4().into_bytes());
        key[16..].copy_from_slice(&Uuid::new_v4().into_bytes());
        Arc::new(key)
    }

    /// Construct from owned cache/search index (builds a default template
    /// engine rooted at the vault).
    pub fn new(
        vault_name: String,
        vault_root: PathBuf,
        cache: VaultCache,
        search_index: SearchIndex,
        vault_config: VaultConfig,
    ) -> Self {
        Self::new_with_timestamp_provider(
            vault_name,
            vault_root,
            cache,
            search_index,
            vault_config,
            Arc::new(now_timestamp_string),
            Self::new_preview_signing_key(),
        )
    }

    fn new_with_timestamp_provider(
        vault_name: String,
        vault_root: PathBuf,
        cache: VaultCache,
        search_index: SearchIndex,
        vault_config: VaultConfig,
        timestamp_provider: Arc<dyn Fn() -> String + Send + Sync>,
        preview_signing_key: Arc<[u8; blake3::KEY_LEN]>,
    ) -> Self {
        Self::new_with_engine_and_timestamp_provider(
            vault_name,
            vault_root,
            Arc::new(NativeVaultEngine),
            cache,
            search_index,
            vault_config,
            timestamp_provider,
            preview_signing_key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_engine_and_timestamp_provider(
        vault_name: String,
        vault_root: PathBuf,
        engine: Arc<dyn VaultEngine>,
        cache: VaultCache,
        search_index: SearchIndex,
        vault_config: VaultConfig,
        timestamp_provider: Arc<dyn Fn() -> String + Send + Sync>,
        preview_signing_key: Arc<[u8; blake3::KEY_LEN]>,
    ) -> Self {
        let template_engine = Arc::new(TemplateEngine::new(vault_root.clone(), None));
        Self {
            vault_name,
            vault_root,
            engine,
            cache: Arc::new(cache),
            search_index: Arc::new(search_index),
            template_engine,
            vault_config,
            timestamp_provider,
            preview_signing_key,
            hybrid: std::sync::OnceLock::new(),
        }
    }

    /// Construct from shared (`Arc`) cache/search index/template engine, so the
    /// daemon can back this with its live per-vault state.
    pub fn from_shared(
        vault_name: String,
        vault_root: PathBuf,
        cache: Arc<VaultCache>,
        search_index: Arc<SearchIndex>,
        template_engine: Arc<TemplateEngine>,
        vault_config: VaultConfig,
        preview_signing_key: Arc<[u8; blake3::KEY_LEN]>,
    ) -> Self {
        Self {
            vault_name,
            vault_root,
            engine: Arc::new(NativeVaultEngine),
            cache,
            search_index,
            template_engine,
            vault_config,
            timestamp_provider: Arc::new(now_timestamp_string),
            preview_signing_key,
            hybrid: std::sync::OnceLock::new(),
        }
    }

    /// The periodic config governing daily notes (issue #279): delegates to
    /// the shared fallback rule on `VaultConfig`.
    fn daily_periodic_config(&self) -> PeriodicConfig {
        self.vault_config.effective_daily_periodic()
    }

    /// Rank notes related to `path` by blending embedding similarity with
    /// link-graph proximity (issue #201). Degrades to graph-only ranking when
    /// the vault has no usable embeddings. See [`crate::related`].
    pub fn related_notes(&self, path: &str, limit: usize) -> Result<Value> {
        use std::collections::{HashMap, HashSet};

        let active_full = path.to_string();
        let active_stem = stem_of(&active_full);
        let conn = self.cache.connection();

        // Candidate universe: every note, plus title and stem lookups.
        let mut stmt = conn.prepare("SELECT path, title FROM notes")?;
        let note_rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        if !note_rows.iter().any(|(p, _)| p == &active_full) {
            anyhow::bail!("note not found: {active_full}");
        }
        let mut title_by_path: HashMap<String, String> = HashMap::new();
        for (p, t) in &note_rows {
            title_by_path.insert(p.clone(), t.clone().unwrap_or_else(|| stem_of(p)));
        }

        // Without these, a note seems to have fewer links than it has.
        let links_unknown: Option<String> = conn.query_row(
            "SELECT links_unknown FROM notes WHERE vault_name = ?1 AND path = ?2",
            params![&self.vault_name, &active_full],
            |row| row.get(0),
        )?;
        let unknown_notes: i64 = conn.query_row(
            "SELECT COUNT(*) FROM notes WHERE links_unknown IS NOT NULL AND path <> ?1",
            [&active_full],
            |row| row.get(0),
        )?;

        // Link graph. `target_path` holds the wikilink target (a stem), while
        // `source_path` is a full note path, so targets are compared by stem.
        let mut out_stems: HashMap<String, HashSet<String>> = HashMap::new();
        let mut citers: HashMap<String, Vec<String>> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT source_path, target_path FROM links \
             WHERE vault_name = ?1 AND target_path IS NOT NULL",
        )?;
        let link_rows = stmt
            .query_map([&self.vault_name], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        for (source, target) in link_rows {
            let target_stem = stem_of(&target);
            out_stems
                .entry(source.clone())
                .or_default()
                .insert(target_stem.clone());
            citers.entry(target_stem).or_default().push(source);
        }

        let empty_out: HashSet<String> = HashSet::new();
        let active_out = out_stems.get(&active_full).unwrap_or(&empty_out);

        // Bibliographic coupling: candidates that link to a target the active
        // note also links to.
        let mut coupling: HashMap<String, u32> = HashMap::new();
        for target in active_out {
            if let Some(sources) = citers.get(target) {
                for source in sources {
                    if source != &active_full {
                        *coupling.entry(source.clone()).or_default() += 1;
                    }
                }
            }
        }

        // Co-citation: candidates linked to by a note that also links to the
        // active note. Keyed by candidate stem (the linked-to targets).
        let mut cocitation: HashMap<String, u32> = HashMap::new();
        if let Some(active_citers) = citers.get(&active_stem) {
            for source in active_citers {
                if source == &active_full {
                    continue;
                }
                if let Some(source_out) = out_stems.get(source) {
                    for target in source_out {
                        if target != &active_stem {
                            *cocitation.entry(target.clone()).or_default() += 1;
                        }
                    }
                }
            }
        }

        // Candidates directly linking *to* the active note.
        let direct_in: HashSet<&String> = citers
            .get(&active_stem)
            .map(|sources| sources.iter().collect())
            .unwrap_or_default();

        // Embedding centroids (mean chunk vector per note); only meaningful when
        // the active note itself has a stored vector.
        let centroids = self.note_centroids();
        let active_vec = centroids
            .as_ref()
            .and_then(|map| map.get(&active_full).cloned());
        let embeddings_used = active_vec.is_some();

        let mut candidates: Vec<related::CandidateSignals> = Vec::new();
        for (p, _) in &note_rows {
            if p == &active_full {
                continue;
            }
            let candidate_stem = stem_of(p);
            let directly_linked = active_out.contains(&candidate_stem) || direct_in.contains(p);
            let shared_neighbors = coupling.get(p).copied().unwrap_or(0)
                + cocitation.get(&candidate_stem).copied().unwrap_or(0);
            let embedding_similarity = match (&active_vec, &centroids) {
                (Some(av), Some(map)) => map.get(p).map(|cv| related::cosine_similarity(av, cv)),
                _ => None,
            };
            if !directly_linked
                && shared_neighbors == 0
                && embedding_similarity.unwrap_or(0.0) <= 0.0
            {
                continue;
            }
            candidates.push(related::CandidateSignals {
                path: p.clone(),
                title: title_by_path
                    .get(p)
                    .cloned()
                    .unwrap_or_else(|| candidate_stem.clone()),
                embedding_similarity,
                directly_linked,
                shared_neighbors,
            });
        }

        let ranked = related::rank_related(candidates, embeddings_used, limit);
        let related_json: Vec<Value> = ranked
            .iter()
            .map(|r| {
                json!({
                    "path": r.path,
                    "title": r.title,
                    "score": r.score,
                    "embedding_similarity": r.embedding_similarity,
                    "directly_linked": r.directly_linked,
                    "shared_neighbors": r.shared_neighbors,
                })
            })
            .collect();

        Ok(json!({
            "path": active_full,
            "embeddings_used": embeddings_used,
            "links_unknown": links_unknown,
            "unknown_notes": unknown_notes,
            "related": related_json,
        }))
    }

    /// Load every note's centroid (mean chunk vector) from the vault's
    /// `embeddings.db`, or `None` when embeddings are disabled/absent. Mirrors
    /// the [`Self::hybrid_search`] gate so relatedness and search agree on
    /// whether a vault has usable vectors.
    fn note_centroids(&self) -> Option<std::collections::HashMap<String, Vec<f32>>> {
        if !self.vault_config.embed.enabled {
            return None;
        }
        let db_path = notesmith_embed::embeddings_db_path(&self.vault_name).ok()?;
        if !db_path.exists() {
            return None;
        }
        let store = notesmith_embed::EmbeddingStore::open_read_only(&db_path).ok()?;
        let chunks = store.load_chunks(&self.vault_name).ok()?;
        if chunks.is_empty() {
            return None;
        }
        let mut sums: std::collections::HashMap<String, (Vec<f32>, usize)> =
            std::collections::HashMap::new();
        for chunk in chunks {
            let entry = sums
                .entry(chunk.path)
                .or_insert_with(|| (vec![0.0; chunk.vector.len()], 0));
            if entry.0.len() == chunk.vector.len() {
                for (acc, v) in entry.0.iter_mut().zip(chunk.vector.iter()) {
                    *acc += v;
                }
                entry.1 += 1;
            }
        }
        let centroids = sums
            .into_iter()
            .filter_map(|(path, (mut sum, count))| {
                if count == 0 {
                    return None;
                }
                for value in sum.iter_mut() {
                    *value /= count as f32;
                }
                Some((path, sum))
            })
            .collect();
        Some(centroids)
    }

    /// Return the memoised hybrid searcher, building it on first use once the
    /// vault's `embeddings.db` exists. Returns `None` (⇒ lexical-only) when
    /// embeddings are disabled for this vault, not yet available, or the
    /// embedder/model disagrees with the stored one — never an error, so search
    /// always works.
    fn resolve_filter_paths(&self, filters: &SearchFilters) -> Result<HashSet<String>> {
        resolve_filter_paths(&self.cache, filters)
    }

    fn hybrid_search(&self) -> Option<&Arc<HybridSearch>> {
        // Per-vault gate (ADR 0018 §9.1): a disabled vault is lexical-only even
        // if a stale `embeddings.db` exists on disk or a hybrid searcher was
        // previously memoised. Checked before the memo so `enabled = false`
        // always short-circuits.
        if !self.vault_config.embed.enabled {
            return None;
        }
        if let Some(h) = self.hybrid.get() {
            return Some(h);
        }
        let db_path = notesmith_embed::embeddings_db_path(&self.vault_name).ok()?;
        if !db_path.exists() {
            return None; // worker hasn't produced embeddings yet
        }
        let cache_path = self.cache.cache_path();
        if cache_path.as_os_str() == ":memory:" {
            return None; // no on-disk index to ATTACH for metadata filters
        }
        let embedder = match notesmith_embed::default_embedder() {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(vault = %self.vault_name, error = %e, "embedder init failed; lexical-only search");
                return None;
            }
        };
        let embedding = match notesmith_embed::EmbeddingSearch::open(
            self.vault_name.clone(),
            &db_path,
            cache_path,
            embedder,
        ) {
            Ok(s) => Arc::new(s),
            Err(e) => {
                tracing::warn!(vault = %self.vault_name, error = %e, "opening embedding search failed; lexical-only search");
                return None;
            }
        };
        let hybrid = Arc::new(HybridSearch::new(
            self.search_index.clone(),
            embedding,
            self.vault_root.clone(),
        ));
        // Memoise; if another thread won the race, keep theirs.
        let _ = self.hybrid.set(hybrid);
        self.hybrid.get()
    }

    fn list_fact_paths(
        &self,
        scope: Option<&str>,
        status: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        let conn = self.cache.connection();
        let mut stmt = conn.prepare(
            "SELECT n.path
             FROM notes n
             JOIN fields ty
               ON ty.vault_name = n.vault_name
              AND ty.note_path = n.path
              AND ty.key = 'type'
              AND ty.value = 'fact'
             LEFT JOIN fields st
               ON st.vault_name = n.vault_name
              AND st.note_path = n.path
              AND st.key = 'status'
             LEFT JOIN fields sc
               ON sc.vault_name = n.vault_name
              AND sc.note_path = n.path
              AND sc.key = 'scope'
             WHERE n.vault_name = ?1
               AND COALESCE(st.value, 'active') = ?2
             ORDER BY n.path",
        )?;
        let rows = stmt
            .query_map([&self.vault_name, status], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut paths = Vec::new();
        for path in rows {
            if is_example_fact_path(&path) {
                continue;
            }
            let loaded = match self.load_fact_note(&path, false) {
                Ok(loaded) => loaded,
                Err(error) => {
                    tracing::warn!(path = %path, error = %error, "skipping malformed fact during memory_list");
                    continue;
                }
            };
            if has_example_tag(&loaded.note) {
                continue;
            }
            if let Some(scope_filter) = scope {
                let Some(note_scope) = loaded.scope.as_deref() else {
                    continue;
                };
                if note_scope != "user" && note_scope != scope_filter {
                    continue;
                }
            }
            paths.push(path);
            if paths.len() >= limit {
                break;
            }
        }
        Ok(paths)
    }

    /// With `for_change`, facts that the memory tools must not change are refused.
    fn load_fact_note(&self, path: &str, for_change: bool) -> Result<LoadedFactNote> {
        if !is_fact_note_path(path) {
            anyhow::bail!("memory tools only operate on facts/ note paths with type: fact");
        }
        if for_change && is_example_fact_path(path) {
            anyhow::bail!("memory tools do not delete or mutate example facts");
        }

        let note_path = VaultPath::new(path.to_string());
        // The text of a link is in another folder. A save there would not wait for a change here,
        // which would replace or remove the link and not the text.
        if for_change && note_path.resolve(&self.vault_root)?.is_symlink() {
            anyhow::bail!(
                "nothing was changed: {path} is a link to another file, and the memory tools \
                 change only facts that are files of their own"
            );
        }
        let content = self.engine.read(&self.vault_root, &note_path)?;
        let note = parse_note(
            &VaultName::new(self.vault_name.clone()),
            &note_path,
            &content,
        );
        let parsed_frontmatter = note.frontmatter.as_ref().ok_or_else(|| {
            anyhow::anyhow!("memory tools only operate on notes with type: fact frontmatter")
        })?;
        if parsed_frontmatter.get_str("type") != Some("fact") {
            anyhow::bail!("memory tools only operate on notes whose current type is type: fact");
        }
        let title = parsed_frontmatter
            .title()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| stem_of(path));
        let description = parsed_frontmatter
            .get_string("description")
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| first_fact_paragraph(&note.body).unwrap_or_else(|| title.clone()));
        let claim = first_fact_paragraph(&note.body).unwrap_or_else(|| description.clone());
        let tags = note.property_tags.clone();
        if for_change && has_example_tag(&note) {
            anyhow::bail!("memory tools do not delete or mutate example facts");
        }
        let scope = parsed_frontmatter.get_string("scope");
        let subject = parsed_frontmatter.get_string("subject");
        let certainty = parsed_frontmatter.get_string("certainty");
        let source = parsed_frontmatter.get_string("source");
        let status = parsed_frontmatter
            .get_string("status")
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "active".to_string());
        let confirmed = parsed_frontmatter.get_string("confirmed");
        let supersedes = parsed_frontmatter.get_string("supersedes");
        let created = parsed_frontmatter.get_string("created");
        let updated = parsed_frontmatter.get_string("updated");

        Ok(LoadedFactNote {
            path: path.to_string(),
            content,
            note,
            title,
            claim,
            description,
            scope,
            subject,
            certainty,
            source,
            status,
            confirmed,
            supersedes,
            tags,
            created,
            updated,
        })
    }

    fn current_fact_hash(&self, path: &str) -> Result<String> {
        Ok(self.load_fact_note(path, false)?.note.hash)
    }

    fn ensure_fact_hash_matches(&self, path: &str, expected_hash: &str) -> Result<()> {
        let actual = self.current_fact_hash(path)?;
        if actual != expected_hash {
            return Err(changed_since_read(path));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_fact_draft(
        &self,
        title: &str,
        claim: &str,
        description: Option<&str>,
        scope: &str,
        subject: Option<&str>,
        certainty: &str,
        source: Option<&str>,
        status: &str,
        confirmed: Option<&str>,
        supersedes: Option<&str>,
        tags: Option<Vec<String>>,
        acknowledge_inference: bool,
    ) -> Result<FactDraft> {
        let title = title.trim();
        let claim = claim.trim();
        let scope = scope.trim();
        if title.is_empty() {
            anyhow::bail!("fact title must not be blank");
        }
        if claim.is_empty() {
            anyhow::bail!("fact claim must not be blank");
        }
        if scope.is_empty() {
            anyhow::bail!("fact scope must not be blank");
        }
        match certainty.trim() {
            "explicit" | "observed" | "inferred" => {}
            other => anyhow::bail!(
                "invalid certainty '{other}'; expected one of explicit, observed, inferred"
            ),
        }
        match status.trim() {
            "active" | "superseded" | "retracted" => {}
            other => anyhow::bail!(
                "invalid status '{other}'; expected one of active, superseded, retracted"
            ),
        }
        let source = source.map(str::trim).filter(|value| !value.is_empty());
        if certainty.trim() == "observed" && source.is_none() {
            anyhow::bail!("observed facts require a nonblank source");
        }
        if certainty.trim() == "inferred" && !acknowledge_inference {
            anyhow::bail!("inferred facts require explicit acknowledgement");
        }
        Ok(FactDraft {
            title: title.to_string(),
            claim: claim.to_string(),
            description: description
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(claim)
                .to_string(),
            scope: scope.to_string(),
            subject: subject
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            certainty: certainty.trim().to_string(),
            source: source.map(ToOwned::to_owned),
            status: status.trim().to_string(),
            confirmed: confirmed
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(today_string),
            supersedes: supersedes
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            tags: canonical_fact_tags(tags),
        })
    }

    fn plan_fact_document(
        &self,
        path: String,
        draft: &FactDraft,
        replacement_body: Option<&str>,
        timestamp: &str,
    ) -> Result<PlannedFactDocument> {
        let content = build_fact_document(draft, replacement_body);
        let content = apply_save_pipeline_with_timestamp(&content, timestamp);
        Ok(PlannedFactDocument {
            hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
            path,
            content,
        })
    }

    fn build_review_candidates(
        &self,
        claim: &str,
        scope: &str,
        exclude_path: Option<&str>,
    ) -> Result<Vec<MemoryReviewCandidate>> {
        let facts = self.active_fact_candidates(Some(scope))?;
        let allowed_paths = facts
            .keys()
            .filter(|path| exclude_path != Some(path.as_str()))
            .cloned()
            .collect::<HashSet<_>>();
        let (_, hits) = self.search_memory_facts(
            claim,
            DEFAULT_MEMORY_REVIEW_LIMIT.min(MAX_MEMORY_REVIEW_LIMIT),
            &allowed_paths,
        )?;
        let normalized_claim = normalize_claim(claim);
        let normalized_scope = scope.trim().to_ascii_lowercase();
        let mut candidates = Vec::new();
        for (idx, hit) in hits.into_iter().enumerate() {
            let Some(meta) = facts.get(&hit.path) else {
                continue;
            };
            let hash = match self.current_fact_hash(&hit.path) {
                Ok(hash) => hash,
                Err(error) => {
                    tracing::warn!(path = %hit.path, error = %error, "skipping unreadable review candidate");
                    continue;
                }
            };
            candidates.push(MemoryReviewCandidate {
                path: hit.path,
                hash,
                title: if meta.title.is_empty() {
                    stem_of(&meta.path)
                } else {
                    meta.title.clone()
                },
                claim: meta.claim.clone(),
                scope: meta.scope.clone(),
                certainty: meta.certainty.clone(),
                source: meta.source.clone(),
                status: "active".to_string(),
                score: hit.score,
                rank: idx + 1,
                lexical_rank: hit.lexical_rank,
                semantic_rank: hit.semantic_rank,
                exact_duplicate: normalize_claim(&meta.claim) == normalized_claim
                    && meta
                        .scope
                        .as_deref()
                        .map(|value| value.to_ascii_lowercase())
                        .unwrap_or_default()
                        == normalized_scope,
            });
        }
        Ok(candidates)
    }

    fn build_preview_token(
        &self,
        operation: &str,
        current_path: Option<&str>,
        expected_hash: Option<&str>,
        mutation_timestamp: &str,
        proposed: &PlannedFactDocument,
        candidates: &[MemoryReviewCandidate],
    ) -> Result<String> {
        let payload = MemoryPreviewTokenPayload {
            version: 1,
            operation: operation.to_string(),
            current_path: current_path.map(ToOwned::to_owned),
            expected_hash: expected_hash.map(ToOwned::to_owned),
            mutation_timestamp: mutation_timestamp.to_string(),
            proposed_path: proposed.path.clone(),
            proposed_hash: proposed.hash.clone(),
            candidates: candidates
                .iter()
                .map(|candidate| MemoryPreviewTokenCandidate {
                    path: candidate.path.clone(),
                    hash: candidate.hash.clone(),
                    score: candidate.score,
                    rank: candidate.rank,
                    lexical_rank: candidate.lexical_rank,
                    semantic_rank: candidate.semantic_rank,
                    exact_duplicate: candidate.exact_duplicate,
                })
                .collect(),
        };
        let payload = serde_json::to_vec(&payload)?;
        let signature = blake3::keyed_hash(self.preview_signing_key.as_ref(), &payload).to_hex();
        Ok(format!("{signature}:{mutation_timestamp}"))
    }

    fn preview_token_invalid_or_expired() -> anyhow::Error {
        anyhow::anyhow!(
            "preview_token invalid or expired; rerun preview after daemon restart or after any input change"
        )
    }

    fn preview_token_timestamp(
        &self,
        confirm_apply: bool,
        preview_token: Option<&str>,
    ) -> Result<String> {
        if !confirm_apply {
            return Ok((self.timestamp_provider)());
        }

        let supplied_token = preview_token.ok_or_else(|| {
            anyhow::anyhow!(
                "apply requires preview_token from a fresh preview of the same mutation"
            )
        })?;
        // Whether both parts belong together shows in the comparison with the token of the same
        // mutation, before anything is written.
        let (_, timestamp) = supplied_token
            .split_once(':')
            .ok_or_else(Self::preview_token_invalid_or_expired)?;
        Ok(timestamp.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_fact_preview(
        &self,
        operation: &str,
        current_path: Option<&str>,
        expected_hash: Option<&str>,
        mutation_timestamp: &str,
        proposed: PlannedFactDocument,
        candidates: Vec<MemoryReviewCandidate>,
        confirm_apply: bool,
        preview_token: Option<&str>,
    ) -> Result<Value> {
        let computed_token = self.build_preview_token(
            operation,
            current_path,
            expected_hash,
            mutation_timestamp,
            &proposed,
            &candidates,
        )?;
        if !confirm_apply {
            return Ok(serde_json::to_value(MemoryMutationPlan {
                applied: false,
                confirmation_required: true,
                preview_token: computed_token,
                proposed: MemoryMutationPreview {
                    operation: operation.to_string(),
                    path: proposed.path,
                    hash: proposed.hash.clone(),
                    content_hash: proposed.hash,
                    content: proposed.content,
                },
                candidates,
            })?);
        }

        let supplied_token = preview_token.ok_or_else(|| {
            anyhow::anyhow!(
                "apply requires preview_token from a fresh preview of the same mutation"
            )
        })?;
        if !bool::from(supplied_token.as_bytes().ct_eq(computed_token.as_bytes())) {
            anyhow::bail!(Self::preview_token_invalid_or_expired());
        }
        if candidates.iter().any(|candidate| candidate.exact_duplicate) {
            anyhow::bail!(
                "exact duplicate candidate exists; update or supersede the existing fact instead"
            );
        }

        Ok(json!({
            "applied": true,
            "path": proposed.path,
            "hash": proposed.hash,
            "content": proposed.content,
        }))
    }

    fn fact_exists(&self, path: &str) -> Result<bool> {
        Ok(VaultPath::new(path).resolve(&self.vault_root)?.exists())
    }

    fn target_fact_path(&self, title: &str, current_path: Option<&str>) -> Result<String> {
        let slug = sanitize_fact_slug(title);
        if slug.is_empty() {
            anyhow::bail!("fact title does not produce a safe path under facts/");
        }
        let parent = current_path
            .and_then(|path| Path::new(path).parent())
            .and_then(|path| path.to_str())
            .filter(|path| !path.is_empty())
            .unwrap_or("facts");
        let base = format!("{parent}/{slug}.md");
        if current_path == Some(base.as_str()) || !self.fact_exists(&base)? {
            return Ok(base);
        }

        let base_path = std::path::Path::new(&base);
        let stem = base_path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or(&slug);
        for index in 1usize.. {
            let candidate = format!("{parent}/{stem} ({index}).md");
            if current_path == Some(candidate.as_str()) || !self.fact_exists(&candidate)? {
                return Ok(candidate);
            }
        }
        unreachable!()
    }

    fn write_or_rename_fact(
        &self,
        from_path: &str,
        to_path: &str,
        expected_hash: &str,
        content: &str,
    ) -> Result<String> {
        if from_path == to_path {
            let hash = self.write_content(
                &VaultPath::new(from_path.to_string()),
                Some(expected_hash),
                content,
            )?;
            self.refresh_indexes(&VaultPath::new(from_path.to_string()))?;
            return Ok(hash);
        }

        let from = VaultPath::new(from_path.to_string());
        let to = VaultPath::new(to_path.to_string());
        self.engine.move_path(&self.vault_root, &from, &to)?;
        let write_result = self.write_content(&to, Some(expected_hash), content);
        if let Err(error) = write_result {
            if let Err(rollback_error) = self.engine.move_path(&self.vault_root, &to, &from) {
                anyhow::bail!(
                    "fact update partially applied: renamed {} to {} but write failed ({error}); rollback rename also failed ({rollback_error}); file is stranded at {}",
                    from_path,
                    to_path,
                    to_path,
                );
            }
            anyhow::bail!(
                "fact write failed after renaming {} to {} ({error})",
                from_path,
                to_path,
            );
        }
        self.remove_from_indexes(from_path)?;
        self.refresh_indexes(&to)?;
        Ok(blake3::hash(content.as_bytes()).to_hex().to_string())
    }

    fn active_fact_candidates(&self, scope: Option<&str>) -> Result<HashMap<String, FactNoteMeta>> {
        let conn = self.cache.connection();
        let mut stmt = conn.prepare(
            "SELECT n.path,
                    COALESCE(n.title, ''),
                    COALESCE(NULLIF(TRIM(d.value), ''), NULLIF(TRIM(n.body_excerpt), ''), ''),
                    NULLIF(TRIM(sc.value), ''),
                    NULLIF(TRIM(cert.value), ''),
                    NULLIF(TRIM(src.value), '')
             FROM notes n
             JOIN fields ty
               ON ty.vault_name = n.vault_name
              AND ty.note_path = n.path
              AND ty.key = 'type'
              AND ty.value = 'fact'
             LEFT JOIN fields st
               ON st.vault_name = n.vault_name
              AND st.note_path = n.path
              AND st.key = 'status'
             LEFT JOIN fields d
               ON d.vault_name = n.vault_name
              AND d.note_path = n.path
              AND d.key = 'description'
             LEFT JOIN fields sc
               ON sc.vault_name = n.vault_name
              AND sc.note_path = n.path
              AND sc.key = 'scope'
             LEFT JOIN fields cert
               ON cert.vault_name = n.vault_name
              AND cert.note_path = n.path
              AND cert.key = 'certainty'
             LEFT JOIN fields src
               ON src.vault_name = n.vault_name
              AND src.note_path = n.path
              AND src.key = 'source'
             WHERE n.vault_name = ?1
               AND COALESCE(st.value, 'active') = 'active'
               AND NOT EXISTS (
                   SELECT 1
                   FROM tags t
                   WHERE t.vault_name = n.vault_name
                     AND t.note_path = n.path
                     AND lower(t.tag) = 'example'
               )
             ORDER BY n.path",
        )?;
        let rows = stmt
            .query_map([&self.vault_name], |row| {
                Ok(FactNoteMeta {
                    path: row.get::<_, String>(0)?,
                    title: row.get::<_, String>(1)?,
                    claim: row.get::<_, String>(2)?,
                    scope: row.get::<_, Option<String>>(3)?,
                    certainty: row.get::<_, Option<String>>(4)?,
                    source: row.get::<_, Option<String>>(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut facts = HashMap::new();
        for mut fact in rows {
            if is_example_fact_path(&fact.path) {
                continue;
            }
            if let Some(scope_filter) = scope {
                let Some(fact_scope) = fact.scope.as_deref() else {
                    continue;
                };
                if fact_scope != "user" && fact_scope != scope_filter {
                    continue;
                }
            }
            if fact.title.trim().is_empty() {
                fact.title = stem_of(&fact.path);
            }
            if fact.claim.trim().is_empty() {
                fact.claim = fact.title.clone();
            }
            facts.insert(fact.path.clone(), fact);
        }

        Ok(facts)
    }

    fn search_memory_facts(
        &self,
        query: &str,
        limit: usize,
        allowed_paths: &HashSet<String>,
    ) -> Result<(bool, Vec<HybridHit>)> {
        if allowed_paths.is_empty() {
            return Ok((self.hybrid_search().is_some(), Vec::new()));
        }

        if let Some(hybrid) = self.hybrid_search() {
            let hits = hybrid.search_filtered(query, limit, Some(allowed_paths))?;
            return Ok((true, hits));
        }

        let lexical = self
            .search_index
            .search_in_paths(query, limit, allowed_paths)?;
        let hits = lexical
            .into_iter()
            .enumerate()
            .map(|(idx, r)| HybridHit {
                path: r.path,
                title: r.title,
                snippet: r.snippet,
                score: 1.0 / (DEFAULT_RRF_K as f32 + (idx + 1) as f32),
                lexical_rank: Some(idx + 1),
                semantic_rank: None,
                char_start: None,
                char_end: None,
            })
            .collect();
        Ok((false, hits))
    }

    fn refresh_indexes(&self, path: &VaultPath) -> Result<()> {
        let note = self.load_note(path)?;
        // The cache comes last, because it has the watcher compare the note with the disk.
        self.search_index.update_note(&self.vault_name, &note)?;
        self.cache.update_note_with_periodic(
            &self.vault_name,
            &note,
            &self.vault_config.periodic,
        )?;
        Ok(())
    }

    fn remove_from_indexes(&self, path: &str) -> Result<()> {
        self.search_index.remove_note(&self.vault_name, path)?;
        self.cache.remove_note(&self.vault_name, path)?;
        Ok(())
    }

    fn load_note(&self, path: &VaultPath) -> Result<Note> {
        let content = self.engine.read(&self.vault_root, path)?;
        Ok(parse_note(
            &VaultName::new(self.vault_name.clone()),
            path,
            &content,
        ))
    }

    /// Save what `change` makes of the text of a note, also of one that is saved meanwhile.
    fn change_content(
        &self,
        path: &VaultPath,
        change: impl FnMut(&str) -> Result<String>,
    ) -> Result<String> {
        let engine = self.engine.as_ref();
        match change_note(engine, &self.vault_root, path, anyhow::Error::from, change)? {
            WriteResult::Written { hash } => Ok(hash),
            WriteResult::Conflict { .. } => anyhow::bail!(
                "write conflict for {}: the note was saved again each time this change was tried, \
                 so the change was not made",
                path.as_str()
            ),
        }
    }

    fn write_content(
        &self,
        path: &VaultPath,
        expected_hash: Option<&str>,
        content: &str,
    ) -> Result<String> {
        match self
            .engine
            .write(&self.vault_root, path, expected_hash, content)?
        {
            WriteResult::Written { hash } => Ok(hash),
            WriteResult::Conflict { .. } => Err(changed_since_read(path.as_str())),
        }
    }
}

impl Ops for LocalOps {
    fn vault_name(&self) -> &str {
        &self.vault_name
    }

    fn get_note(&self, path: &str) -> Result<Value> {
        let note_path = VaultPath::new(path.to_string());
        let content = self.engine.read(&self.vault_root, &note_path)?;
        let parsed = parse_note(
            &VaultName::new(self.vault_name.clone()),
            &note_path,
            &content,
        );

        Ok(json!({
            "path": note_path.as_str(),
            "content": content,
            "hash": parsed.hash,
            "frontmatter": parsed.frontmatter,
        }))
    }

    fn search_notes(&self, query: &str, limit: Option<usize>) -> Result<Value> {
        let results = self.search_index.search(query, limit.unwrap_or(20))?;
        Ok(serde_json::to_value(results)?)
    }

    fn vault_search(
        &self,
        query: &str,
        limit: Option<usize>,
        filters: Option<&SearchFilters>,
    ) -> Result<Value> {
        let limit = limit.unwrap_or(20);
        let allowed_paths = match filters {
            Some(filters) if !filters.is_empty() => Some(self.resolve_filter_paths(filters)?),
            _ => None,
        };
        if let Some(hybrid) = self.hybrid_search() {
            let hits = hybrid.search_filtered(query, limit, allowed_paths.as_ref())?;
            return Ok(serde_json::to_value(hits)?);
        }
        // Lexical-only fallback: shape lexical results like hybrid hits so the
        // tool's response schema is stable whether or not embeddings exist.
        let lexical = match &allowed_paths {
            Some(paths) => self.search_index.search_in_paths(query, limit, paths)?,
            None => self.search_index.search(query, limit)?,
        };
        let hits: Vec<HybridHit> = lexical
            .into_iter()
            .enumerate()
            .map(|(idx, r)| HybridHit {
                path: r.path,
                title: r.title,
                snippet: r.snippet,
                score: 1.0 / (DEFAULT_RRF_K as f32 + (idx + 1) as f32),
                lexical_rank: Some(idx + 1),
                semantic_rank: None,
                char_start: None,
                char_end: None,
            })
            .collect();
        Ok(serde_json::to_value(hits)?)
    }

    fn memory_recall(
        &self,
        query: &str,
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value> {
        let query = query.trim();
        if query.is_empty() {
            anyhow::bail!("empty memory recall query");
        }
        let limit = validate_limit(
            limit,
            DEFAULT_MEMORY_RECALL_LIMIT,
            MAX_MEMORY_RECALL_LIMIT,
            "memory_recall",
        )?;
        let facts = self.active_fact_candidates(scope)?;
        let allowed_paths = facts.keys().cloned().collect::<HashSet<_>>();
        let (embeddings_used, hits) = self.search_memory_facts(query, limit, &allowed_paths)?;
        let facts = hits
            .into_iter()
            .enumerate()
            .filter_map(|(idx, hit)| {
                let meta = facts.get(&hit.path)?;
                Some(MemoryRecallHit {
                    path: hit.path,
                    title: if meta.title.is_empty() {
                        hit.title
                    } else {
                        meta.title.clone()
                    },
                    claim: meta.claim.clone(),
                    scope: meta.scope.clone(),
                    certainty: meta.certainty.clone(),
                    source: meta.source.clone(),
                    snippet: hit.snippet,
                    score: hit.score,
                    rank: idx + 1,
                    lexical_rank: hit.lexical_rank,
                    semantic_rank: hit.semantic_rank,
                    char_start: hit.char_start,
                    char_end: hit.char_end,
                })
            })
            .collect::<Vec<_>>();

        Ok(serde_json::to_value(MemoryRecallResponse {
            query: query.to_string(),
            scope: scope.map(ToOwned::to_owned),
            limit,
            match_count: facts.len(),
            embeddings_used,
            facts,
        })?)
    }

    fn memory_list(
        &self,
        scope: Option<&str>,
        status: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value> {
        let status = status.unwrap_or("active").trim();
        validate_fact_status(status)?;
        let limit = validate_limit(
            limit,
            DEFAULT_MEMORY_LIST_LIMIT,
            MAX_MEMORY_LIST_LIMIT,
            "memory_list",
        )?;
        let paths = self.list_fact_paths(scope, status, limit)?;
        let mut facts = Vec::new();
        for path in paths {
            let loaded = self.load_fact_note(&path, false)?;
            facts.push(MemoryListFact {
                path: loaded.path,
                title: loaded.title,
                claim: loaded.claim,
                description: Some(loaded.description),
                scope: loaded.scope,
                subject: loaded.subject,
                certainty: loaded.certainty,
                source: loaded.source,
                status: loaded.status,
                confirmed: loaded.confirmed,
                supersedes: loaded.supersedes,
                tags: loaded.tags,
                created: loaded.created,
                updated: loaded.updated,
            });
        }

        Ok(serde_json::to_value(MemoryListResponse {
            scope: scope.map(ToOwned::to_owned),
            status: status.to_string(),
            limit,
            match_count: facts.len(),
            facts,
        })?)
    }

    fn query_sql(&self, sql: &str) -> Result<Value> {
        Ok(serde_json::to_value(execute_sql(&self.cache, sql)?)?)
    }

    fn time_query(
        &self,
        when: &str,
        date_field: Option<&str>,
        query: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value> {
        let now = Local::now().naive_local();
        let (start, end) = time_query::parse_time_range(when, now)?;
        let field = match date_field.unwrap_or("mtime") {
            "mtime" => DateField::Mtime,
            "updated" => DateField::Updated,
            "created" => DateField::Created,
            other => anyhow::bail!(
                "invalid date_field '{other}': expected one of mtime, updated, created"
            ),
        };
        let limit = limit.unwrap_or(50);

        // Optional keyword restriction: map path -> lexical snippet.
        let text_filter: Option<HashMap<String, String>> = match query {
            Some(q) if !q.trim().is_empty() => {
                let hits = self.search_index.search(q, 500)?;
                Some(hits.into_iter().map(|h| (h.path, h.snippet)).collect())
            }
            _ => None,
        };

        let conn = self.cache.connection();
        let mut matches: Vec<Value> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

        // 1) Regular notes filtered on the chosen date field.
        let mut stmt = conn.prepare(
            "SELECT path, title, created_at, updated_at, mtime_unix, body_excerpt \
             FROM notes ORDER BY mtime_unix DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        for (path, title, created_at, updated_at, mtime_unix, excerpt) in rows {
            let matched = match field {
                DateField::Mtime => unix_to_naive(mtime_unix),
                DateField::Updated => updated_at
                    .as_deref()
                    .and_then(parse_flexible_datetime)
                    .or_else(|| unix_to_naive(mtime_unix)),
                DateField::Created => created_at.as_deref().and_then(parse_flexible_datetime),
            };
            let Some(matched_dt) = matched else {
                continue;
            };
            if matched_dt < start || matched_dt >= end {
                continue;
            }
            if let Some(ref tf) = text_filter {
                if !tf.contains_key(&path) {
                    continue;
                }
            }
            let snippet = text_filter
                .as_ref()
                .and_then(|tf| tf.get(&path).cloned())
                .unwrap_or(excerpt);
            seen.insert(path.clone());
            matches.push(json!({
                "path": path,
                "title": title,
                "source": "note",
                "date_field": field.as_str(),
                "matched_date": matched_dt.format("%Y-%m-%dT%H:%M:%S").to_string(),
                "created_at": created_at,
                "updated_at": updated_at,
                "mtime_unix": mtime_unix,
                "snippet": snippet,
            }));
        }

        // 2) Periodic notes whose period overlaps the range, regardless of the
        // chosen date field (so "in May" surfaces May's daily/weekly notes even
        // if their file mtime is later).
        let query_end_inclusive = (end - chrono::Duration::seconds(1)).date();
        let query_start_date = start.date();
        let mut stmt = conn.prepare(
            "SELECT p.note_path, n.title, p.period_kind, p.period_key, p.period_start, \
                    p.period_end, n.body_excerpt \
             FROM periodic_notes p \
             JOIN notes n ON n.vault_name = p.vault_name AND n.path = p.note_path \
             WHERE p.vault_name = ?1 ORDER BY p.period_start DESC",
        )?;
        let periodic_rows = stmt
            .query_map([&self.vault_name], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        for (path, title, kind, key, period_start, period_end, excerpt) in periodic_rows {
            if seen.contains(&path) {
                continue;
            }
            let (Some(ps), Some(pe)) = (
                parse_flexible_date(&period_start),
                parse_flexible_date(&period_end),
            ) else {
                continue;
            };
            // Inclusive period [ps, pe] overlaps half-open query [start, end).
            if ps > query_end_inclusive || pe < query_start_date {
                continue;
            }
            if let Some(ref tf) = text_filter {
                if !tf.contains_key(&path) {
                    continue;
                }
            }
            let snippet = text_filter
                .as_ref()
                .and_then(|tf| tf.get(&path).cloned())
                .unwrap_or(excerpt);
            seen.insert(path.clone());
            matches.push(json!({
                "path": path,
                "title": title,
                "source": "periodic",
                "period_kind": kind,
                "period_key": key,
                "period_start": period_start,
                "period_end": period_end,
                "snippet": snippet,
            }));
        }

        let total = matches.len();
        matches.truncate(limit);
        Ok(json!({
            "expression": when,
            "date_field": field.as_str(),
            "range_start": start.format("%Y-%m-%dT%H:%M:%S").to_string(),
            "range_end": end.format("%Y-%m-%dT%H:%M:%S").to_string(),
            "match_count": total,
            "notes": matches,
        }))
    }

    fn list_notes(
        &self,
        note_type: Option<&str>,
        fields: Option<&HashMap<String, String>>,
        archived: Option<bool>,
    ) -> Result<Value> {
        let mut conditions = vec!["1=1".to_string()];
        if let Some(expected) = note_type {
            let type_match = format!(
                "EXISTS (SELECT 1 FROM field_values fv WHERE fv.vault_name = n.vault_name \
                 AND fv.note_path = n.path AND fv.key IN ('type', 'kind') AND fv.value = '{}')",
                escape_sql_string(expected)
            );
            if expected == "note" {
                // Untyped notes resolve to the default type "note".
                conditions.push(format!(
                    "({type_match} OR NOT EXISTS (SELECT 1 FROM field_values fv \
                     WHERE fv.vault_name = n.vault_name AND fv.note_path = n.path \
                     AND fv.key IN ('type', 'kind')))"
                ));
            } else {
                conditions.push(type_match);
            }
        }
        if let Some(fields) = fields {
            for (key, value) in fields {
                conditions.push(format!(
                    "EXISTS (SELECT 1 FROM field_values fv WHERE fv.vault_name = n.vault_name \
                     AND fv.note_path = n.path AND fv.key = '{}' AND fv.value = '{}')",
                    escape_sql_string(key),
                    escape_sql_string(value)
                ));
            }
        }
        if let Some(expected) = archived {
            let archived_match = "EXISTS (SELECT 1 FROM field_values fv \
                 WHERE fv.vault_name = n.vault_name AND fv.note_path = n.path \
                 AND fv.key = 'archived' AND fv.value = 'true')";
            conditions.push(if expected {
                archived_match.to_string()
            } else {
                format!("NOT {archived_match}")
            });
        }

        let sql = format!(
            "SELECT n.path, n.title, n.created_at, n.updated_at, n.mtime_unix \
             FROM notes n WHERE {} ORDER BY n.path",
            conditions.join(" AND ")
        );

        let conn = self.cache.connection();
        let mut stmt = conn.prepare(&sql)?;
        let base_rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut rows = Vec::new();
        for (path, title, created_at, updated_at, mtime_unix) in base_rows {
            let properties = note_properties(&conn, &self.vault_name, &path)?;
            let frontmatter = Value::Object(properties.fields);
            let resolved_type = frontmatter_string(&frontmatter, "type")
                .or_else(|| frontmatter_string(&frontmatter, "kind"))
                .unwrap_or_else(|| "note".to_string());
            rows.push(json!({
                "path": path,
                "title": title,
                "type": resolved_type,
                "status": frontmatter_string(&frontmatter, "status"),
                "date": frontmatter_string(&frontmatter, "date"),
                "created_at": created_at,
                "updated_at": updated_at,
                "archived": frontmatter_bool(&frontmatter, "archived"),
                "mtime_unix": mtime_unix,
                "frontmatter": frontmatter,
            }));
        }

        Ok(Value::Array(rows))
    }

    fn list_tasks(
        &self,
        status: Option<&str>,
        fields: Option<&HashMap<String, String>>,
    ) -> Result<Value> {
        let statuses = self.cache.statuses();
        let mut conditions = vec!["1=1".to_string()];
        if let Some(status) = status {
            let status_char = statuses.by_name(status).map_err(anyhow::Error::msg)?;
            conditions.push(format!(
                "t.status_char = '{}'",
                escape_sql_string(&status_char.to_string())
            ));
        }
        if let Some(fields) = fields {
            for (key, value) in fields {
                conditions.push(format!(
                    "EXISTS (SELECT 1 FROM v_task_effective_fields ef \
                     WHERE ef.vault_name = t.vault_name AND ef.task_id = t.id \
                     AND ef.key = '{}' AND ef.value = '{}')",
                    escape_sql_string(key),
                    escape_sql_string(value)
                ));
            }
        }

        let sql = format!(
            "SELECT t.id, t.content_hash, t.note_path, t.line_number, t.status_char, t.status_group, t.text, n.title, \
                    (SELECT MIN(ef.value) FROM v_task_effective_fields ef \
                     WHERE ef.vault_name = t.vault_name AND ef.task_id = t.id AND ef.key = 'due') AS due \
             FROM tasks t \
             JOIN notes n ON n.vault_name = t.vault_name AND n.path = t.note_path \
             WHERE {} ORDER BY due IS NULL, due ASC, t.line_number ASC, t.rowid ASC",
            conditions.join(" AND ")
        );

        let conn = self.cache.connection();
        let mut stmt = conn.prepare(&sql)?;
        let base_rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut effective_stmt = conn.prepare(
            "SELECT key, value FROM v_task_effective_fields \
             WHERE vault_name = ?1 AND task_id = ?2 ORDER BY key, value",
        )?;
        let mut name = statuses.names();
        let mut rows = Vec::new();
        for (
            task_id,
            task_hash,
            note_path,
            line_number,
            status_char,
            status_group,
            text,
            note_title,
            due,
        ) in base_rows
        {
            let mut effective: serde_json::Map<String, Value> = serde_json::Map::new();
            let pairs = effective_stmt
                .query_map(params![self.vault_name.as_str(), task_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (key, value) in pairs {
                match effective
                    .entry(key)
                    .or_insert_with(|| Value::Array(Vec::new()))
                {
                    Value::Array(values) => values.push(Value::String(value)),
                    _ => unreachable!("effective field entries are always arrays"),
                }
            }

            rows.push(json!({
                "task_hash": task_hash.as_deref().map(listed_task_hash),
                "note_path": note_path,
                "line_number": line_number,
                "status": name(&status_char),
                "status_char": status_char,
                "status_group": status_group,
                "text": text,
                "note_title": note_title,
                "due": due,
                "fields": Value::Object(effective),
            }));
        }

        Ok(Value::Array(rows))
    }

    fn vault_stats(&self, top: Option<usize>) -> Result<Value> {
        const DEFAULT_TOP: usize = 20;
        const MAX_TOP: usize = 200;
        let top = top.unwrap_or(DEFAULT_TOP).clamp(1, MAX_TOP) as i64;

        let conn = self.cache.connection();

        // Wikilink targets are stored as raw link text (e.g. "Acme Corp"), not
        // note paths, so resolve each target to a note by title (which the
        // indexer defaults to the filename stem) or by an explicit path form.
        // `resolved_links` holds distinct source→target *note* edges, from which
        // backlink counts and orphan detection follow. It is a table and not a part of
        // each query, because finding the edges takes longer than all the rest.
        // `v_dangling_links` in notesmith-index resolves links in the same four ways.
        const RESOLVE_LINKS: &str = "DROP TABLE IF EXISTS temp.resolved_links; \
             CREATE TEMP TABLE resolved_links AS \
             SELECT l.source_path AS src, n.path AS dst FROM links l \
             JOIN notes n ON n.vault_name = l.vault_name AND n.title = l.target_path \
             WHERE n.path <> l.source_path \
             UNION \
             SELECT l.source_path, n.path FROM links l \
             JOIN notes n ON n.vault_name = l.vault_name \
                 AND n.path IN (l.target_path, l.target_path || '.md') \
             WHERE n.path <> l.source_path \
             UNION \
             SELECT l.source_path, s.note_path FROM links l \
             JOIN note_suffixes s ON s.vault_name = l.vault_name \
                 AND s.suffix = l.target_path || '.md' \
             WHERE s.note_path <> l.source_path;";
        conn.execute_batch(RESOLVE_LINKS)?;

        let scalar =
            |sql: &str| -> Result<i64> { Ok(conn.query_row(sql, [], |row| row.get::<_, i64>(0))?) };

        let total_notes = scalar("SELECT COUNT(*) FROM notes")?;
        let total_tasks = scalar("SELECT COUNT(*) FROM tasks")?;
        let total_words = scalar("SELECT COALESCE(SUM(word_count), 0) FROM notes")?;
        let distinct_tags = scalar("SELECT COUNT(DISTINCT tag) FROM tags")?;
        let resolved_links = scalar("SELECT COUNT(*) FROM resolved_links")?;
        let orphan_count = scalar(
            "SELECT COUNT(*) FROM notes \
             WHERE path NOT IN (SELECT src FROM resolved_links) \
               AND path NOT IN (SELECT dst FROM resolved_links) \
               AND links_unknown IS NULL",
        )?;
        let unknown_count = scalar("SELECT COUNT(*) FROM notes WHERE links_unknown IS NOT NULL")?;

        let mut tag_stmt = conn.prepare(
            "SELECT tag, COUNT(*) AS c FROM tags \
             GROUP BY tag ORDER BY c DESC, tag ASC LIMIT ?1",
        )?;
        let tags = tag_stmt
            .query_map([top], |row| {
                Ok(json!({
                    "tag": row.get::<_, String>(0)?,
                    "note_count": row.get::<_, i64>(1)?,
                }))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut backlink_stmt = conn.prepare(
            "SELECT r.dst, n.title, COUNT(*) AS c \
             FROM resolved_links r JOIN notes n ON n.path = r.dst \
             GROUP BY r.dst ORDER BY c DESC, r.dst ASC LIMIT ?1",
        )?;
        let backlinks = backlink_stmt
            .query_map([top], |row| {
                Ok(json!({
                    "path": row.get::<_, String>(0)?,
                    "title": row.get::<_, Option<String>>(1)?,
                    "backlink_count": row.get::<_, i64>(2)?,
                }))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut orphan_stmt = conn.prepare(
            "SELECT path, title FROM notes \
             WHERE path NOT IN (SELECT src FROM resolved_links) \
               AND path NOT IN (SELECT dst FROM resolved_links) \
               AND links_unknown IS NULL \
             ORDER BY path ASC LIMIT ?1",
        )?;
        let orphans = orphan_stmt
            .query_map([top], |row| {
                Ok(json!({
                    "path": row.get::<_, String>(0)?,
                    "title": row.get::<_, Option<String>>(1)?,
                }))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        // They count above only with what stands in their properties.
        let mut unknown_stmt = conn.prepare(
            "SELECT path, title, links_unknown FROM notes WHERE links_unknown IS NOT NULL \
             ORDER BY path ASC LIMIT ?1",
        )?;
        let unknown = unknown_stmt
            .query_map([top], |row| {
                Ok(json!({
                    "path": row.get::<_, String>(0)?,
                    "title": row.get::<_, Option<String>>(1)?,
                    "reason": row.get::<_, String>(2)?,
                }))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop((tag_stmt, backlink_stmt, orphan_stmt, unknown_stmt));
        conn.execute_batch("DROP TABLE temp.resolved_links;")?;

        Ok(json!({
            "vault": self.vault_name(),
            "totals": {
                "notes": total_notes,
                "tags": distinct_tags,
                "links": resolved_links,
                "tasks": total_tasks,
                "words": total_words,
                "orphans": orphan_count,
                "unknown": unknown_count,
            },
            "tags": tags,
            "backlinks": backlinks,
            "orphans": orphans,
            "unknown": unknown,
        }))
    }

    fn read_resource(&self, uri: &str) -> Result<String> {
        if uri == "note:///vault/structure" {
            let notes = self.engine.scan(&self.vault_root)?;
            let paths = notes
                .into_iter()
                .map(|note| note.path.to_string())
                .collect::<Vec<_>>();
            return Ok(serde_json::to_string_pretty(&paths)?);
        }

        if let Some(date) = uri.strip_prefix("note:///daily/") {
            // Resolve through the shared periodic path (issue #279) so the
            // resource reads the same file `create_daily_note` writes. Keep
            // the legacy folder/date fallback for unparseable dates.
            let path = match NaiveDate::parse_from_str(date, "%Y-%m-%d") {
                Ok(parsed) => {
                    periodic::resolve_periodic_note(
                        &self.daily_periodic_config(),
                        PeriodKind::Daily,
                        parsed,
                        &self.template_engine,
                    )?
                    .path
                }
                Err(_) => format!("{}/{}.md", self.vault_config.daily.folder, date),
            };
            return Ok(self.engine.read(&self.vault_root, &VaultPath::new(path))?);
        }

        if let Some(path) = uri.strip_prefix("note:///") {
            return Ok(self
                .engine
                .read(&self.vault_root, &VaultPath::new(path.to_string()))?);
        }

        anyhow::bail!("unknown resource: {uri}")
    }

    fn read_document(&self, path: &str) -> Result<Value> {
        document::read_document(&self.vault_root, path)
    }

    fn create_note(
        &self,
        title: &str,
        content: Option<&str>,
        folder: Option<&str>,
        frontmatter: Option<&Map<String, Value>>,
    ) -> Result<Value> {
        let folder = folder.unwrap_or("Inbox");
        let note_path = if folder.is_empty() {
            VaultPath::new(format!("{title}.md"))
        } else {
            VaultPath::new(format!("{folder}/{title}.md"))
        };
        let initial_content = build_note_document(frontmatter, content)?;
        let content = apply_save_pipeline(&initial_content);
        let hash = create_note_at(&self.vault_root, &note_path, &content)?.hash;
        self.refresh_indexes(&note_path)?;

        Ok(json!({
            "path": note_path.as_str(),
            "hash": hash,
        }))
    }

    fn update_note(&self, path: &str, content: &str, expected_hash: Option<&str>) -> Result<Value> {
        // The hash of a note that is not there counts as empty, and this must not create one.
        let Some(expected_hash) = expected_hash.filter(|hash| !hash.is_empty()) else {
            anyhow::bail!(
                "update_note replaces the whole text of a note, so it needs expected_hash; \
                 nothing was changed. Read {path} with get_note, make your change in the text \
                 that it gives, and call update_note again with the `hash` from get_note as \
                 expected_hash. To only add text, use append_to_note. For a new note, use \
                 create_note"
            );
        };
        let note_path = VaultPath::new(path.to_string());
        let content = apply_save_pipeline(content);
        let hash = self.write_content(&note_path, Some(expected_hash), &content)?;
        self.refresh_indexes(&note_path)?;

        Ok(json!({
            "path": note_path.as_str(),
            "hash": hash,
        }))
    }

    fn update_managed_section(
        &self,
        path: &str,
        section_id: &str,
        content: &str,
        append_if_missing: bool,
        expected_hash: Option<&str>,
    ) -> Result<Value> {
        let note_path = VaultPath::new(path.to_string());
        let (mut appended, mut changed) = (false, false);
        // Deliberately no `apply_save_pipeline` here: "outside the markers is
        // inviolable" includes the frontmatter, so this write must not restamp
        // `updated:` or trim trailing whitespace anywhere in the note.
        let mut splice = |current_content: &str| {
            let update =
                splice_managed_section(current_content, section_id, content, append_if_missing)
                    .map_err(|error| {
                        anyhow::anyhow!("managed section [{}]: {error}", error.code())
                    })?;
            (appended, changed) = (update.appended, update.changed);
            Ok(update.content)
        };
        let hash = match expected_hash {
            Some(expected_hash) => {
                let current_content = self.engine.read(&self.vault_root, &note_path)?;
                if blake3::hash(current_content.as_bytes()).to_hex().as_str() != expected_hash {
                    return Err(changed_since_read(path));
                }
                let content = splice(&current_content)?;
                Some(self.write_content(&note_path, Some(expected_hash), &content)?)
            }
            None => {
                self.change_content(&note_path, splice)?;
                None
            }
        };
        self.refresh_indexes(&note_path)?;

        let mut result = json!({
            "path": note_path.as_str(),
            "section_id": section_id,
            "appended": appended,
            "changed": changed,
        });
        if let Some(hash) = hash {
            result["hash"] = hash.into();
        }
        Ok(result)
    }

    fn append_to_note(&self, path: &str, content: &str) -> Result<Value> {
        let note_path = VaultPath::new(path.to_string());
        self.change_content(&note_path, |current_content| {
            Ok(apply_save_pipeline(&append_text(current_content, content)))
        })?;
        self.refresh_indexes(&note_path)?;

        Ok(json!({
            "path": note_path.as_str(),
        }))
    }

    fn archive_note(&self, path: &str) -> Result<Value> {
        let routing = RoutingEngine::load(&self.vault_root)?;
        let result = match routing.apply_archive(&self.vault_root, path, self.engine.as_ref()) {
            Ok(result) => result,
            Err(RoutingError::Note(NotesmithError::OldNoteLeft { from, to, reason })) => {
                // Both are there, and the old one can have another text than before.
                for path in [&to, &from] {
                    if let Err(error) = self.refresh_indexes(path) {
                        tracing::warn!("{path} is not indexed yet: {error}");
                    }
                }
                return Err(NotesmithError::OldNoteLeft { from, to, reason }.into());
            }
            Err(error) => return Err(error.into()),
        };
        self.remove_from_indexes(path)?;
        self.refresh_indexes(&VaultPath::new(result.to.clone()))?;
        Ok(serde_json::to_value(result)?)
    }

    fn update_task_status(&self, note_path: &str, task_hash: &str, status: &str) -> Result<Value> {
        let statuses = self.cache.statuses();
        let new_status = statuses.by_name(status).map_err(anyhow::Error::msg)?;
        let note_path = VaultPath::new(note_path.to_string());
        self.change_content(&note_path, |current_content| {
            let line_hash = current_content
                .split(['\n', '\r'])
                .map(notesmith_tasks::task_content_hash)
                .find(|line_hash| listed_task_hash(line_hash) == task_hash);
            let line_hash = line_hash.as_deref().unwrap_or(task_hash);
            let updated = toggle_task(current_content, line_hash, new_status)?;
            Ok(apply_save_pipeline(&updated))
        })?;
        self.refresh_indexes(&note_path)?;

        Ok(json!({
            "path": note_path.as_str(),
            "status": status,
        }))
    }

    fn inbox_add(&self, content: &str, title: Option<&str>) -> Result<Value> {
        let capture_folder = &self.vault_config.capture.folder;
        let timestamp = Local::now().format("%Y-%m-%d %H-%M-%S").to_string();
        let slug = match title {
            Some(title) => sanitize_slug(title),
            None => sanitize_slug(&content.chars().take(40).collect::<String>()),
        };
        let filename = if slug.is_empty() {
            format!("{timestamp}.md")
        } else {
            format!("{timestamp} - {slug}.md")
        };
        let note_path = if capture_folder.is_empty() {
            VaultPath::new(filename)
        } else {
            VaultPath::new(format!("{capture_folder}/{filename}"))
        };
        let created = notesmith_vault::create_note(&self.vault_root, &note_path, content)?;
        self.refresh_indexes(&created.path)?;

        Ok(json!({
            "path": created.path.as_str(),
            "hash": created.hash,
        }))
    }

    fn create_daily_note(&self, date: Option<&str>) -> Result<Value> {
        let parsed_date = match date {
            Some(date) => NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .with_context(|| format!("invalid date: {date}"))?,
            None => Local::now().date_naive(),
        };
        // Resolve and create through the shared periodic path (issue #279) so
        // this entry point lands on the identical path the scheduler and the
        // HTTP daily routes resolve, including custom filename patterns.
        let result = periodic::ensure_periodic_note(
            &self.vault_root,
            &self.daily_periodic_config(),
            PeriodKind::Daily,
            parsed_date,
            &self.template_engine,
            self.engine.as_ref(),
        )?;

        match result.created_path {
            Some(path) => {
                self.refresh_indexes(&VaultPath::new(path.clone()))?;
                Ok(json!({
                    "path": path,
                    "created": true,
                }))
            }
            None => Ok(json!({
                "path": result.note.path,
                "created": false,
            })),
        }
    }

    fn create_from_template(
        &self,
        template_name: &str,
        prompts: Option<HashMap<String, String>>,
    ) -> Result<Value> {
        let rendered = self
            .template_engine
            .instantiate(template_name, &prompts.unwrap_or_default())?;
        let note_path = VaultPath::new(rendered.path.clone());
        self.refresh_indexes(&note_path)?;

        Ok(json!({
            "path": rendered.path,
            "content": rendered.content,
        }))
    }

    fn memory_save(
        &self,
        title: &str,
        claim: &str,
        description: Option<&str>,
        scope: &str,
        subject: Option<&str>,
        certainty: &str,
        source: Option<&str>,
        confirmed: Option<&str>,
        supersedes: Option<&str>,
        tags: Option<Vec<String>>,
        acknowledge_inference: bool,
        confirm_apply: bool,
        preview_token: Option<&str>,
    ) -> Result<Value> {
        let draft = self.validate_fact_draft(
            title,
            claim,
            description,
            scope,
            subject,
            certainty,
            source,
            "active",
            confirmed,
            supersedes,
            tags,
            acknowledge_inference,
        )?;
        let mutation_timestamp = self.preview_token_timestamp(confirm_apply, preview_token)?;
        let path = self.target_fact_path(&draft.title, None)?;
        let proposed = self.plan_fact_document(path.clone(), &draft, None, &mutation_timestamp)?;
        let candidates = self.build_review_candidates(&draft.claim, &draft.scope, None)?;
        let preview = self.apply_fact_preview(
            "memory_save",
            None,
            None,
            &mutation_timestamp,
            proposed.clone(),
            candidates.clone(),
            confirm_apply,
            preview_token,
        )?;
        if !confirm_apply {
            return Ok(preview);
        }

        let hash = create_note_at(
            &self.vault_root,
            &VaultPath::new(path.clone()),
            &proposed.content,
        )?
        .hash;
        self.refresh_indexes(&VaultPath::new(path.clone()))?;
        Ok(json!({
            "applied": true,
            "path": path,
            "hash": hash,
            "content": proposed.content,
        }))
    }

    fn memory_update(
        &self,
        path: &str,
        expected_hash: &str,
        title: Option<&str>,
        claim: Option<&str>,
        description: Option<&str>,
        body: Option<&str>,
        scope: Option<&str>,
        subject: Option<&str>,
        certainty: Option<&str>,
        source: Option<&str>,
        status: Option<&str>,
        confirmed: Option<&str>,
        tags: Option<Vec<String>>,
        confirm_apply: bool,
        preview_token: Option<&str>,
        acknowledge_inference: bool,
    ) -> Result<Value> {
        self.ensure_fact_hash_matches(path, expected_hash)?;
        let current = self.load_fact_note(path, true)?;
        let asked_for = [
            ("title", title.is_some()),
            ("description", description.is_some()),
            ("scope", scope.is_some()),
            ("subject", subject.is_some()),
            ("certainty", certainty.is_some()),
            ("source", source.is_some()),
            ("status", status.is_some()),
            ("confirmed", confirmed.is_some()),
            ("tags", tags.is_some()),
        ];
        let asked_for = asked_for.into_iter().filter(|(_, is_asked)| *is_asked);
        let asked_for: Vec<_> = asked_for.map(|(name, _)| name).collect();
        let title = title.unwrap_or(&current.title);
        let claim = claim.unwrap_or(&current.claim);
        let description = description.unwrap_or(&current.description);
        let scope = scope
            .or(current.scope.as_deref())
            .ok_or_else(|| anyhow::anyhow!("existing fact is missing scope"))?;
        let certainty = certainty
            .or(current.certainty.as_deref())
            .unwrap_or("explicit");
        let source = source.or(current.source.as_deref());
        let status = status.unwrap_or(&current.status);
        let confirmed = confirmed.or(current.confirmed.as_deref());
        let draft = self.validate_fact_draft(
            title,
            claim,
            Some(description),
            scope,
            subject.or(current.subject.as_deref()),
            certainty,
            source,
            status,
            confirmed,
            current.supersedes.as_deref(),
            tags.or_else(|| Some(current.tags.clone())),
            acknowledge_inference,
        )?;
        let mutation_timestamp = self.preview_token_timestamp(confirm_apply, preview_token)?;
        let next_path = self.target_fact_path(&draft.title, Some(path))?;
        let next_body = body.map(ToOwned::to_owned).unwrap_or_else(|| {
            rebuild_fact_body(
                &current.note.body,
                (draft.title != current.title).then_some(&draft.title),
                (draft.claim != current.claim).then_some(&draft.claim),
            )
        });
        let mut asked = Mapping::new();
        for (key, value) in [
            ("title", Some(&draft.title)),
            ("description", Some(&draft.description)),
            ("scope", Some(&draft.scope)),
            ("subject", draft.subject.as_ref()),
            ("certainty", Some(&draft.certainty)),
            ("source", draft.source.as_ref()),
            ("status", Some(&draft.status)),
            ("confirmed", Some(&draft.confirmed)),
        ] {
            if asked_for.contains(&key) {
                set_yaml_string(&mut asked, key, value.map(String::as_str));
            }
        }
        if asked_for.contains(&"tags") {
            let known = Properties::of_note(&current.content);
            asked.insert(known.tags_name().into(), yaml_list(&draft.tags));
        }
        let next_content = update_fact(&current, &asked, &next_body)?;
        let proposed_content =
            apply_save_pipeline_with_timestamp(&next_content, &mutation_timestamp);
        let proposed = PlannedFactDocument {
            hash: blake3::hash(proposed_content.as_bytes())
                .to_hex()
                .to_string(),
            path: next_path.clone(),
            content: proposed_content,
        };
        let review_claim_changed = normalize_claim(&draft.claim) != normalize_claim(&current.claim);
        let candidates = if review_claim_changed {
            self.build_review_candidates(&draft.claim, &draft.scope, Some(path))?
        } else {
            Vec::new()
        };
        let preview = self.apply_fact_preview(
            "memory_update",
            Some(path),
            Some(expected_hash),
            &mutation_timestamp,
            proposed.clone(),
            candidates.clone(),
            confirm_apply,
            preview_token,
        )?;
        if !confirm_apply {
            return Ok(preview);
        }

        let hash = self.write_or_rename_fact(path, &next_path, expected_hash, &proposed.content)?;
        Ok(json!({
            "applied": true,
            "path": next_path,
            "hash": hash,
            "content": proposed.content,
        }))
    }

    fn memory_supersede(
        &self,
        path: &str,
        expected_hash: &str,
        new_title: &str,
        new_claim: &str,
        description: Option<&str>,
        scope: &str,
        subject: Option<&str>,
        certainty: &str,
        source: Option<&str>,
        confirmed: Option<&str>,
        tags: Option<Vec<String>>,
        acknowledge_inference: bool,
        confirm_apply: bool,
        preview_token: Option<&str>,
    ) -> Result<Value> {
        self.ensure_fact_hash_matches(path, expected_hash)?;
        let current = self.load_fact_note(path, true)?;
        if current.status != "active" {
            anyhow::bail!(
                "memory_supersede requires an active fact; found status {}",
                current.status
            );
        }
        let supersedes_link = format!("[[{}]]", current.title);
        let draft = self.validate_fact_draft(
            new_title,
            new_claim,
            description,
            scope,
            subject,
            certainty,
            source,
            "active",
            confirmed,
            Some(&supersedes_link),
            tags,
            acknowledge_inference,
        )?;
        let mutation_timestamp = self.preview_token_timestamp(confirm_apply, preview_token)?;
        let new_path = self.target_fact_path(&draft.title, Some(path))?;
        let replacement_body = format!(
            "{}\n\nSupersedes [[{}]].",
            canonical_fact_body(&draft.title, &draft.claim),
            current.title
        );
        let proposed = self.plan_fact_document(
            new_path.clone(),
            &draft,
            Some(&replacement_body),
            &mutation_timestamp,
        )?;
        // The old fact can refuse to be changed. The preview says so already, and then there is no new one.
        let old_body = append_lifecycle_note(
            &current.note.body,
            &format!("Superseded by [[{}]].", draft.title),
        );
        let superseded = Mapping::from_iter([("status".into(), "superseded".into())]);
        let old_content = update_fact(&current, &superseded, &old_body)?;
        let old_content = apply_save_pipeline_with_timestamp(&old_content, &mutation_timestamp);
        let candidates = self.build_review_candidates(&draft.claim, &draft.scope, None)?;
        let preview = self.apply_fact_preview(
            "memory_supersede",
            Some(path),
            Some(expected_hash),
            &mutation_timestamp,
            proposed.clone(),
            candidates.clone(),
            confirm_apply,
            preview_token,
        )?;
        if !confirm_apply {
            return Ok(preview);
        }

        let new_hash = create_note_at(
            &self.vault_root,
            &VaultPath::new(new_path.clone()),
            &proposed.content,
        )?
        .hash;
        if let Err(error) = self.write_content(
            &VaultPath::new(path.to_string()),
            Some(expected_hash),
            &old_content,
        ) {
            let new_note = VaultPath::new(new_path.clone());
            match delete_unchanged(&self.vault_root, &new_note, &new_hash) {
                Ok(true) => return Err(error),
                Ok(false) => anyhow::bail!(
                    "supersede partially applied: new fact written to {new_path} but old fact update failed ({error}); the new fact stays, because somebody changed it since"
                ),
                Err(rollback_error) => anyhow::bail!(
                    "supersede partially applied: new fact written to {new_path} but old fact update failed ({error}); rollback delete also failed ({rollback_error})"
                ),
            }
        }
        self.refresh_indexes(&VaultPath::new(new_path.clone()))?;
        self.refresh_indexes(&VaultPath::new(path.to_string()))?;
        Ok(json!({
            "applied": true,
            "old_path": path,
            "new_path": new_path,
            "new_hash": new_hash,
        }))
    }

    fn memory_delete(
        &self,
        path: &str,
        expected_hash: &str,
        confirm_delete: bool,
    ) -> Result<Value> {
        if !confirm_delete {
            anyhow::bail!(
                "memory_delete requires explicit confirmation because it hard-deletes fact notes"
            );
        }
        self.ensure_fact_hash_matches(path, expected_hash)?;
        self.load_fact_note(path, true)?;
        let note_path = VaultPath::new(path.to_string());
        if !delete_unchanged(&self.vault_root, &note_path, expected_hash)? {
            return Err(changed_since_read(path));
        }
        self.remove_from_indexes(path)?;
        Ok(json!({
            "deleted": true,
            "path": path,
        }))
    }
}

/// Decorator over any [`Ops`] that permits reads and rejects every write.
///
/// Backs read-only agent surfaces (e.g. the daemon's `/mcp-ro/<vault>`
/// endpoint). Because the write operations are unavailable rather than guarded
/// by identity, this works without authentication — it guards against agent
/// mistakes, not against a malicious caller who can reach the full surface.
pub struct ReadOnlyOps<O: Ops> {
    inner: O,
}

impl<O: Ops> ReadOnlyOps<O> {
    /// Wrap an inner [`Ops`] in a read-only surface.
    pub fn new(inner: O) -> Self {
        Self { inner }
    }

    /// Borrow the wrapped [`Ops`].
    pub fn inner(&self) -> &O {
        &self.inner
    }

    /// Unwrap back to the inner [`Ops`].
    pub fn into_inner(self) -> O {
        self.inner
    }
}

impl<O: Ops> Ops for ReadOnlyOps<O> {
    fn vault_name(&self) -> &str {
        self.inner.vault_name()
    }

    fn get_note(&self, path: &str) -> Result<Value> {
        self.inner.get_note(path)
    }

    fn search_notes(&self, query: &str, limit: Option<usize>) -> Result<Value> {
        self.inner.search_notes(query, limit)
    }

    fn vault_search(
        &self,
        query: &str,
        limit: Option<usize>,
        filters: Option<&SearchFilters>,
    ) -> Result<Value> {
        self.inner.vault_search(query, limit, filters)
    }

    fn memory_recall(
        &self,
        query: &str,
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value> {
        self.inner.memory_recall(query, scope, limit)
    }

    fn memory_list(
        &self,
        scope: Option<&str>,
        status: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value> {
        self.inner.memory_list(scope, status, limit)
    }

    fn time_query(
        &self,
        when: &str,
        date_field: Option<&str>,
        query: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Value> {
        self.inner.time_query(when, date_field, query, limit)
    }

    fn query_sql(&self, sql: &str) -> Result<Value> {
        self.inner.query_sql(sql)
    }

    fn list_notes(
        &self,
        note_type: Option<&str>,
        fields: Option<&HashMap<String, String>>,
        archived: Option<bool>,
    ) -> Result<Value> {
        self.inner.list_notes(note_type, fields, archived)
    }

    fn list_tasks(
        &self,
        status: Option<&str>,
        fields: Option<&HashMap<String, String>>,
    ) -> Result<Value> {
        self.inner.list_tasks(status, fields)
    }

    fn vault_stats(&self, top: Option<usize>) -> Result<Value> {
        self.inner.vault_stats(top)
    }

    fn read_resource(&self, uri: &str) -> Result<String> {
        self.inner.read_resource(uri)
    }

    fn read_document(&self, path: &str) -> Result<Value> {
        self.inner.read_document(path)
    }

    fn create_note(
        &self,
        _title: &str,
        _content: Option<&str>,
        _folder: Option<&str>,
        _frontmatter: Option<&Map<String, Value>>,
    ) -> Result<Value> {
        Err(read_only_error("create_note"))
    }

    fn update_note(
        &self,
        _path: &str,
        _content: &str,
        _expected_hash: Option<&str>,
    ) -> Result<Value> {
        Err(read_only_error("update_note"))
    }

    fn update_managed_section(
        &self,
        _path: &str,
        _section_id: &str,
        _content: &str,
        _append_if_missing: bool,
        _expected_hash: Option<&str>,
    ) -> Result<Value> {
        Err(read_only_error("update_managed_section"))
    }

    fn append_to_note(&self, _path: &str, _content: &str) -> Result<Value> {
        Err(read_only_error("append_to_note"))
    }

    fn archive_note(&self, _path: &str) -> Result<Value> {
        Err(read_only_error("archive_note"))
    }

    fn update_task_status(
        &self,
        _note_path: &str,
        _task_hash: &str,
        _status: &str,
    ) -> Result<Value> {
        Err(read_only_error("update_task_status"))
    }

    fn inbox_add(&self, _content: &str, _title: Option<&str>) -> Result<Value> {
        Err(read_only_error("inbox_add"))
    }

    fn create_daily_note(&self, _date: Option<&str>) -> Result<Value> {
        Err(read_only_error("create_daily_note"))
    }

    fn create_from_template(
        &self,
        _template_name: &str,
        _prompts: Option<HashMap<String, String>>,
    ) -> Result<Value> {
        Err(read_only_error("create_from_template"))
    }

    fn memory_save(
        &self,
        _title: &str,
        _claim: &str,
        _description: Option<&str>,
        _scope: &str,
        _subject: Option<&str>,
        _certainty: &str,
        _source: Option<&str>,
        _confirmed: Option<&str>,
        _supersedes: Option<&str>,
        _tags: Option<Vec<String>>,
        _acknowledge_inference: bool,
        _confirm_apply: bool,
        _preview_token: Option<&str>,
    ) -> Result<Value> {
        Err(read_only_error("memory_save"))
    }

    fn memory_update(
        &self,
        _path: &str,
        _expected_hash: &str,
        _title: Option<&str>,
        _claim: Option<&str>,
        _description: Option<&str>,
        _body: Option<&str>,
        _scope: Option<&str>,
        _subject: Option<&str>,
        _certainty: Option<&str>,
        _source: Option<&str>,
        _status: Option<&str>,
        _confirmed: Option<&str>,
        _tags: Option<Vec<String>>,
        _confirm_apply: bool,
        _preview_token: Option<&str>,
        _acknowledge_inference: bool,
    ) -> Result<Value> {
        Err(read_only_error("memory_update"))
    }

    fn memory_supersede(
        &self,
        _path: &str,
        _expected_hash: &str,
        _new_title: &str,
        _new_claim: &str,
        _description: Option<&str>,
        _scope: &str,
        _subject: Option<&str>,
        _certainty: &str,
        _source: Option<&str>,
        _confirmed: Option<&str>,
        _tags: Option<Vec<String>>,
        _acknowledge_inference: bool,
        _confirm_apply: bool,
        _preview_token: Option<&str>,
    ) -> Result<Value> {
        Err(read_only_error("memory_supersede"))
    }

    fn memory_delete(
        &self,
        _path: &str,
        _expected_hash: &str,
        _confirm_delete: bool,
    ) -> Result<Value> {
        Err(read_only_error("memory_delete"))
    }
}

fn build_note_document(
    frontmatter: Option<&Map<String, Value>>,
    body: Option<&str>,
) -> Result<String> {
    let frontmatter = match frontmatter {
        Some(frontmatter) => json_frontmatter_to_mapping(frontmatter)?,
        None => Mapping::new(),
    };
    Ok(note_with(&frontmatter, body.unwrap_or_default())?)
}

fn canonical_fact_tags(tags: Option<Vec<String>>) -> Vec<String> {
    let mut ordered = Vec::<String>::new();
    ordered.push("fact".to_string());
    for tag in tags.unwrap_or_default() {
        let tag = tag.trim();
        if tag.is_empty() {
            continue;
        }
        if ordered
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(tag))
        {
            continue;
        }
        ordered.push(tag.to_string());
    }
    ordered
}

fn sanitize_fact_slug(input: &str) -> String {
    sanitize_slug(input)
        .trim()
        .trim_matches('.')
        .replace(['/', '\\'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_claim(input: &str) -> String {
    input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn today_string() -> String {
    Local::now().date_naive().to_string()
}

fn now_timestamp_string() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

fn canonical_fact_body(title: &str, claim: &str) -> String {
    format!("# {title}\n\n{claim}")
}

fn first_fact_paragraph(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut lines = trimmed.lines().peekable();
    if lines
        .peek()
        .is_some_and(|line| line.trim_start().starts_with("# "))
    {
        lines.next();
        while lines.peek().is_some_and(|line| line.trim().is_empty()) {
            lines.next();
        }
    }

    let mut paragraph = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            break;
        }
        paragraph.push(line.trim());
    }
    let text = paragraph.join(" ").trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

/// The text of a fact with another title or claim, or both. All that is not one of these stays as it is.
fn rebuild_fact_body(body: &str, title: Option<&str>, claim: Option<&str>) -> String {
    let end = line_ending(body).unwrap_or("\n");
    // Without the line endings, by their places.
    let mut lines = Vec::new();
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        let text = line.trim_end_matches(['\r', '\n']);
        lines.push(at..at + text.len());
        at += line.len();
    }
    let is_blank = |line: &Range<usize>| body[line.clone()].trim().is_empty();
    let first = lines.iter().position(|line| !is_blank(line));
    let first = first.unwrap_or(lines.len());
    let heading = lines
        .get(first)
        .filter(|line| body[(*line).clone()].trim_start().starts_with("# "));
    let below = first + usize::from(heading.is_some());
    let paragraph = lines[below..].iter().skip_while(|line| is_blank(line));
    let paragraph = paragraph.take_while(|line| !is_blank(line));
    let paragraph = paragraph.fold(None, |all: Option<Range<usize>>, line| {
        Some(all.map_or(line.start, |all| all.start)..line.end)
    });

    let mut changed = body.to_string();
    // From the end, so that the places before stay right.
    if let Some(claim) = claim {
        match (paragraph, heading) {
            (Some(paragraph), _) => changed.replace_range(paragraph, claim),
            (None, Some(heading)) => {
                changed.insert_str(heading.end, &format!("{end}{end}{claim}"));
            }
            (None, None) => changed.push_str(claim),
        }
    }
    if let Some(title) = title {
        match heading {
            Some(heading) => changed.replace_range(heading.clone(), &format!("# {title}")),
            None => {
                let start = lines.get(first).map_or(0, |line| line.start);
                changed.insert_str(start, &format!("# {title}{end}{end}"));
            }
        }
    }
    changed
}

/// The text with this line at its end, below an empty one, unless the line is there already.
fn append_lifecycle_note(body: &str, line: &str) -> String {
    if body.contains(line) {
        return body.to_string();
    }
    let end = line_ending(body).unwrap_or("\n");
    let last = body.trim_end_matches([' ', '\t']);
    let last_line = last.strip_suffix('\n').unwrap_or(last);
    let is_below_empty = body.trim().is_empty()
        || last_line
            .trim_end_matches([' ', '\t', '\r'])
            .ends_with('\n');
    let own_line = if ends_with_line(body) { "" } else { end };
    let empty_line = if is_below_empty { "" } else { end };
    format!("{body}{own_line}{empty_line}{line}{end}")
}

fn build_fact_document(draft: &FactDraft, replacement_body: Option<&str>) -> String {
    let mut frontmatter = Mapping::new();
    set_yaml_string(&mut frontmatter, "type", Some("fact"));
    set_yaml_string(&mut frontmatter, "title", Some(&draft.title));
    set_yaml_string(&mut frontmatter, "description", Some(&draft.description));
    set_yaml_string(&mut frontmatter, "scope", Some(&draft.scope));
    set_yaml_string(&mut frontmatter, "subject", draft.subject.as_deref());
    set_yaml_string(&mut frontmatter, "certainty", Some(&draft.certainty));
    set_yaml_string(&mut frontmatter, "source", draft.source.as_deref());
    set_yaml_string(&mut frontmatter, "status", Some(&draft.status));
    set_yaml_string(&mut frontmatter, "confirmed", Some(&draft.confirmed));
    set_yaml_string(&mut frontmatter, "supersedes", draft.supersedes.as_deref());
    frontmatter.insert(
        YamlValue::String("tags".to_string()),
        yaml_list(&draft.tags),
    );
    note_with(
        &frontmatter,
        replacement_body.unwrap_or(&canonical_fact_body(&draft.title, &draft.claim)),
    )
    .unwrap_or_else(|_| canonical_fact_body(&draft.title, &draft.claim))
}

/// The text of a fact with these properties and this body. Of the properties only those are given that somebody asked for: what is known
/// of the others is not all that the author has written.
fn update_fact(fact: &LoadedFactNote, asked: &Mapping, body: &str) -> Result<String> {
    let changed = set_properties(&fact.content, asked);
    let changed = changed.map_err(|reason| {
        anyhow::anyhow!(
            "{reason}, so nothing was changed. Change them in the text of {}",
            fact.path
        )
    })?;
    // Only the properties are different so far.
    let top = &changed[..changed.len() - fact.note.body.len()];
    Ok(format!("{top}{body}"))
}

fn yaml_list(items: &[String]) -> YamlValue {
    YamlValue::Sequence(items.iter().cloned().map(YamlValue::String).collect())
}

fn set_yaml_string(mapping: &mut Mapping, key: &str, value: Option<&str>) {
    mapping.insert(
        YamlValue::String(key.to_string()),
        YamlValue::String(value.unwrap_or_default().to_string()),
    );
}

fn json_frontmatter_to_mapping(frontmatter: &Map<String, Value>) -> Result<Mapping> {
    if frontmatter.is_empty() {
        return Ok(Mapping::new());
    }

    let yaml_value = serde_yaml::to_value(Value::Object(frontmatter.clone()))?;
    match yaml_value {
        YamlValue::Mapping(mapping) => Ok(mapping),
        other => anyhow::bail!("expected frontmatter object, got {other:?}"),
    }
}

fn frontmatter_string(frontmatter: &Value, key: &str) -> Option<String> {
    frontmatter.get(key).and_then(|value| match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    })
}

fn frontmatter_bool(frontmatter: &Value, key: &str) -> bool {
    match frontmatter.get(key) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => text == "true",
        _ => false,
    }
}

fn validate_fact_status(status: &str) -> Result<()> {
    match status {
        "active" | "superseded" | "retracted" => Ok(()),
        other => {
            anyhow::bail!("invalid status '{other}'; expected one of active, superseded, retracted")
        }
    }
}

fn sanitize_slug(input: &str) -> String {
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
    sanitized.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn escape_sql_string(input: &str) -> String {
    input.replace('\'', "''")
}

fn validate_limit(
    limit: Option<usize>,
    default: usize,
    max: usize,
    operation: &str,
) -> Result<usize> {
    match limit.unwrap_or(default) {
        0 => anyhow::bail!("{operation} limit must be at least 1"),
        value if value > max => anyhow::bail!("{operation} limit must be at most {max}"),
        value => Ok(value),
    }
}

/// The filename stem of a note path: drop the directory and a trailing `.md`
/// (case-insensitive). Wikilink targets are stored as stems, so link-graph
/// comparisons operate on stems rather than full paths.
fn stem_of(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    if file.len() >= 3 && file[file.len() - 3..].eq_ignore_ascii_case(".md") {
        file[..file.len() - 3].to_string()
    } else {
        file.to_string()
    }
}

/// Whether it has the tag of an example, in its properties or its text. That is what `memory_recall` asks the index.
fn has_example_tag(note: &Note) -> bool {
    let mut tags = note.property_tags.iter().chain(&note.text_tags);
    tags.any(|tag| tag.eq_ignore_ascii_case("example"))
}

fn is_example_fact_path(path: &str) -> bool {
    fact_note_path_components(path)
        .map(|components| {
            components
                .iter()
                .any(|component| component.eq_ignore_ascii_case("examples"))
        })
        .unwrap_or(false)
}

fn is_fact_note_path(path: &str) -> bool {
    fact_note_path_components(path).is_some()
}

fn fact_note_path_components(path: &str) -> Option<Vec<String>> {
    if path.is_empty()
        || path.contains('\\')
        || path.starts_with('/')
        || path.ends_with('/')
        || path
            .split('/')
            .any(|segment| segment.is_empty() || matches!(segment, "." | ".."))
        || has_windows_path_prefix(path)
    {
        return None;
    }

    let mut components = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(value) => {
                let value = value.to_str()?;
                if value.is_empty() {
                    return None;
                }
                components.push(value.to_string());
            }
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return None;
            }
        }
    }

    if components.len() < 2 || components.first()? != "facts" {
        return None;
    }

    let last = components.last()?;
    let file = Path::new(last);
    if file.extension().and_then(|value| value.to_str()) != Some("md") {
        return None;
    }
    let stem = file.file_stem().and_then(|value| value.to_str())?;
    if stem.is_empty() {
        return None;
    }

    Some(components)
}

fn has_windows_path_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

/// Which indexed date a [`Ops::time_query`] filters notes on.
#[derive(Clone, Copy)]
enum DateField {
    /// `notes.mtime_unix` — the file modification time (always present).
    Mtime,
    /// Frontmatter `updated`, falling back to mtime when absent.
    Updated,
    /// Frontmatter `created`.
    Created,
}

impl DateField {
    fn as_str(self) -> &'static str {
        match self {
            DateField::Mtime => "mtime",
            DateField::Updated => "updated",
            DateField::Created => "created",
        }
    }
}

/// Convert a Unix timestamp (seconds) to a local naive datetime for range
/// comparison. Returns `None` for out-of-range timestamps rather than panicking
/// on untrusted index data.
fn unix_to_naive(secs: i64) -> Option<NaiveDateTime> {
    chrono::DateTime::from_timestamp(secs, 0).map(|dt| dt.with_timezone(&Local).naive_local())
}

/// Parse a frontmatter date/datetime string flexibly.
///
/// Frontmatter dates are untrusted free text and appear in several shapes:
/// RFC 3339 (`2026-07-08T09:30:00Z`), space-separated (`2026-07-08 09:30:00`),
/// or a bare date (`2026-07-08`). Unparseable values yield `None` so the note
/// is simply skipped rather than aborting the query.
fn parse_flexible_datetime(raw: &str) -> Option<NaiveDateTime> {
    let raw = raw.trim();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&Local).naive_local());
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(raw, fmt) {
            return Some(dt);
        }
    }
    parse_flexible_date(raw).map(|d| d.and_hms_opt(0, 0, 0).unwrap())
}

/// Parse a bare date string (`YYYY-MM-DD` or `YYYY/MM/DD`), tolerating a
/// trailing time component.
fn parse_flexible_date(raw: &str) -> Option<NaiveDate> {
    let raw = raw.trim();
    let date_part = raw.split(['T', ' ']).next().unwrap_or(raw);
    for fmt in ["%Y-%m-%d", "%Y/%m/%d"] {
        if let Ok(d) = NaiveDate::parse_from_str(date_part, fmt) {
            return Some(d);
        }
    }
    None
}

#[cfg(test)]
#[path = "../../notesmith-vault/tests/any_note/mod.rs"]
mod any_note;
#[cfg(test)]
#[path = "../../notesmith-vault/tests/any_value/mod.rs"]
mod any_value;

#[cfg(test)]
mod tests {
    use super::any_note::{AnyNote, Dice};
    use super::*;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;

    fn vault_config() -> VaultConfig {
        VaultConfig {
            name: "test-vault".to_string(),
            capture: notesmith_config::CaptureConfig {
                folder: "Inbox".to_string(),
                template: "generic-note".to_string(),
            },
            ..Default::default()
        }
    }

    /// Serializes the tests that mutate the process-global `XDG_DATA_HOME`
    /// env var; running them concurrently makes `embeddings_db_path` resolve
    /// against whichever test set the var last.
    fn data_home_env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn build_test_ops(root: &Path) -> LocalOps {
        build_test_ops_with_timestamp_provider(root, Arc::new(now_timestamp_string))
    }

    fn build_test_ops_with_timestamp_provider(
        root: &Path,
        timestamp_provider: Arc<dyn Fn() -> String + Send + Sync>,
    ) -> LocalOps {
        build_test_ops_with_engine_and_timestamp_provider(
            root,
            Arc::new(NativeVaultEngine),
            timestamp_provider,
        )
    }

    fn build_test_ops_with_engine(root: &Path, engine: Arc<dyn VaultEngine>) -> LocalOps {
        build_test_ops_with_engine_and_timestamp_provider(
            root,
            engine,
            Arc::new(now_timestamp_string),
        )
    }

    fn build_test_ops_with_engine_and_timestamp_provider(
        root: &Path,
        engine: Arc<dyn VaultEngine>,
        timestamp_provider: Arc<dyn Fn() -> String + Send + Sync>,
    ) -> LocalOps {
        let notes = engine.scan(root).unwrap();
        let cache = VaultCache::open_in_memory().unwrap();
        cache
            .reindex_with_periodic("test-vault", &notes, &vault_config().periodic)
            .unwrap();
        let search_index = SearchIndex::open_in_memory().unwrap();
        search_index.reindex("test-vault", &notes).unwrap();
        LocalOps::new_with_engine_and_timestamp_provider(
            "test-vault".to_string(),
            root.to_path_buf(),
            engine,
            cache,
            search_index,
            vault_config(),
            timestamp_provider,
            LocalOps::new_preview_signing_key(),
        )
    }

    #[derive(Clone)]
    struct TestClock {
        current: Arc<Mutex<String>>,
    }

    impl TestClock {
        fn new(initial: &str) -> Self {
            Self {
                current: Arc::new(Mutex::new(initial.to_string())),
            }
        }

        fn provider(&self) -> Arc<dyn Fn() -> String + Send + Sync> {
            let current = Arc::clone(&self.current);
            Arc::new(move || current.lock().unwrap().clone())
        }

        fn set(&self, timestamp: &str) {
            *self.current.lock().unwrap() = timestamp.to_string();
        }
    }

    fn build_test_ops_with_clock(root: &Path, clock: &TestClock) -> LocalOps {
        build_test_ops_with_timestamp_provider(root, clock.provider())
    }

    fn build_test_ops_with_vault_config(root: &Path, config: VaultConfig) -> LocalOps {
        let engine: Arc<dyn VaultEngine> = Arc::new(NativeVaultEngine);
        let notes = engine.scan(root).unwrap();
        let cache = VaultCache::open_in_memory().unwrap();
        cache
            .reindex_with_periodic("test-vault", &notes, &config.periodic)
            .unwrap();
        let search_index = SearchIndex::open_in_memory().unwrap();
        search_index.reindex("test-vault", &notes).unwrap();
        LocalOps::new_with_engine_and_timestamp_provider(
            "test-vault".to_string(),
            root.to_path_buf(),
            engine,
            cache,
            search_index,
            config,
            Arc::new(now_timestamp_string),
            LocalOps::new_preview_signing_key(),
        )
    }

    /// A daily template whose own `output_path` points somewhere other than
    /// the configured daily folder, to prove the periodic config (not the
    /// template) decides where the note lands.
    fn write_daily_template(root: &Path) {
        let dir = root.join(".notesmith").join("templates");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("daily-note.md"),
            "---\nnotesmith:\n  name: daily-note\n  description: Daily note\n  output_path: \"Elsewhere/{{ today }}.md\"\n---\n# {{ today }} ({{ day_name }})\n",
        )
        .unwrap();
    }

    fn vault_config_with_periodic_daily(filename: &str) -> VaultConfig {
        let mut config = vault_config();
        config.periodic.daily = Some(notesmith_config::PeriodKindConfig {
            folder: "Daily".to_string(),
            template: Some("daily-note".to_string()),
            filename: filename.to_string(),
            generate_at: None,
            timezone: None,
            catch_up: false,
        });
        config
    }

    #[test]
    fn tasks_go_by_the_statuses_of_the_vault() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("n.md"), "- [ ] a\n- [!] b\n").unwrap();
        let config: VaultConfig = serde_json::from_value(json!({
            "name": "v",
            "task_statuses": { "!": { "label": "Needs Review", "group": "done" } }
        }))
        .unwrap();
        let ops = build_test_ops_with_vault_config(tmp.path(), vault_config());
        let listed = |status| {
            let tasks = ops.list_tasks(status, None).unwrap();
            let tasks = tasks.as_array().unwrap().iter();
            tasks
                .map(|it| format!("{} {} {}", it["text"], it["status"], it["status_group"]))
                .collect::<Vec<_>>()
        };
        let todo = r#""a" "todo" "open""#;
        assert_eq!(listed(None), [todo, r#""b" "!" "open""#]);
        ops.list_tasks(Some("needs_review"), None).unwrap_err();

        ops.cache
            .set_statuses("test-vault", config.task_statuses.map())
            .unwrap();
        let review = r#""b" "needs_review" "done""#;
        assert_eq!(listed(None), [todo, review]);
        assert_eq!(listed(Some("needs_review")), [review]);
        assert_eq!(listed(Some("!")), [review]);

        let tasks = ops.list_tasks(Some("todo"), None).unwrap();
        let hash = tasks[0]["task_hash"].as_str().unwrap();
        ops.update_task_status("n.md", hash, "needs_review")
            .unwrap();
        let text = std::fs::read_to_string(tmp.path().join("n.md")).unwrap();
        assert_eq!(text, "- [!] a\n- [!] b\n");
        assert_eq!(listed(Some("needs_review")).len(), 2);
    }

    /// Regression test for issue #279: the MCP-facing `create_daily_note`
    /// must resolve the same path the scheduler/HTTP daily routes resolve,
    /// including a custom `[periodic.daily] filename` pattern, and the
    /// template's own `output_path` must not reroute the note.
    #[test]
    fn create_daily_note_respects_custom_periodic_filename() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write_daily_template(root);
        let ops = build_test_ops_with_vault_config(
            root,
            vault_config_with_periodic_daily("Journal {{ date }}"),
        );

        let result = ops.create_daily_note(Some("2026-03-05")).unwrap();

        assert_eq!(result["path"], "Daily/Journal 2026-03-05.md");
        assert_eq!(result["created"], true);
        assert!(root.join("Daily/Journal 2026-03-05.md").exists());
        // The template's own output_path must not decide where the note lands.
        assert!(!root.join("Elsewhere/2026-03-05.md").exists());

        let content = std::fs::read_to_string(root.join("Daily/Journal 2026-03-05.md")).unwrap();
        assert!(
            content.contains("# 2026-03-05 (Thursday)"),
            "expected full periodic context in template render, got:\n{content}"
        );
    }

    /// Issue #279: the exists/created flag must be consistent with the
    /// resolved path — a second call for the same date reports the note as
    /// already existing at that exact path.
    #[test]
    fn create_daily_note_created_flag_tracks_resolved_path() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write_daily_template(root);
        let ops = build_test_ops_with_vault_config(
            root,
            vault_config_with_periodic_daily("Journal {{ date }}"),
        );

        let first = ops.create_daily_note(Some("2026-03-05")).unwrap();
        assert_eq!(first["created"], true);

        let second = ops.create_daily_note(Some("2026-03-05")).unwrap();
        assert_eq!(second["created"], false);
        assert_eq!(second["path"], first["path"]);
    }

    /// Vault configs without a `[periodic.daily]` section fall back to the
    /// legacy `[daily]` table (same compat rule the config loader applies).
    #[test]
    fn create_daily_note_falls_back_to_daily_config_when_periodic_missing() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write_daily_template(root);
        let mut config = vault_config();
        config.daily.folder = "Daily".to_string();
        assert!(config.periodic.daily.is_none());
        let ops = build_test_ops_with_vault_config(root, config);

        let result = ops.create_daily_note(Some("2026-03-05")).unwrap();

        assert_eq!(result["path"], "Daily/2026-03-05.md");
        assert_eq!(result["created"], true);
        assert!(root.join("Daily/2026-03-05.md").exists());
    }

    /// The `note:///daily/{date}` resource must read the same path
    /// `create_daily_note` writes, including a custom filename pattern.
    #[test]
    fn read_resource_daily_uses_periodic_filename() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write_daily_template(root);
        let ops = build_test_ops_with_vault_config(
            root,
            vault_config_with_periodic_daily("Journal {{ date }}"),
        );

        ops.create_daily_note(Some("2026-03-05")).unwrap();

        let content = ops.read_resource("note:///daily/2026-03-05").unwrap();
        assert!(content.contains("# 2026-03-05"));
    }

    #[derive(Clone, Default)]
    struct FailingVaultEngine {
        failures: Arc<Mutex<FailurePlan>>,
    }

    #[derive(Default)]
    struct FailurePlan {
        write_failures: Vec<(String, String)>,
        move_failures: Vec<(String, String, String)>,
        /// How often somebody else saves a note right after it was read.
        saves_after_read: usize,
        /// Whether somebody else saves the old note while it is moved.
        saves_during_move: bool,
    }

    impl FailingVaultEngine {
        fn fail_write_once(&self, path: &str, message: &str) {
            self.failures
                .lock()
                .unwrap()
                .write_failures
                .push((path.to_string(), message.to_string()));
        }

        fn fail_move_once(&self, from: &str, to: &str, message: &str) {
            self.failures.lock().unwrap().move_failures.push((
                from.to_string(),
                to.to_string(),
                message.to_string(),
            ));
        }

        fn take_write_failure(&self, path: &str) -> Option<String> {
            let mut failures = self.failures.lock().unwrap();
            let index = failures
                .write_failures
                .iter()
                .position(|(candidate, _)| candidate == path)?;
            Some(failures.write_failures.remove(index).1)
        }

        fn take_move_failure(&self, from: &str, to: &str) -> Option<String> {
            let mut failures = self.failures.lock().unwrap();
            let index =
                failures
                    .move_failures
                    .iter()
                    .position(|(candidate_from, candidate_to, _)| {
                        candidate_from == from && candidate_to == to
                    })?;
            Some(failures.move_failures.remove(index).2)
        }
    }

    impl VaultEngine for FailingVaultEngine {
        fn scan(&self, root: &Path) -> notesmith_core::traits::Result<Vec<Note>> {
            NativeVaultEngine.scan(root)
        }

        fn read(&self, root: &Path, path: &VaultPath) -> notesmith_core::traits::Result<String> {
            let content = NativeVaultEngine.read(root, path)?;
            let saves = &mut self.failures.lock().unwrap().saves_after_read;
            if *saves > 0 {
                *saves -= 1;
                std::fs::write(root.join(path.as_str()), format!("{content}theirs\n"))?;
            }
            Ok(content)
        }

        fn write(
            &self,
            root: &Path,
            path: &VaultPath,
            expected_hash: Option<&str>,
            content: &str,
        ) -> notesmith_core::traits::Result<WriteResult> {
            if let Some(message) = self.take_write_failure(path.as_str()) {
                return Err(NotesmithError::Other(message));
            }
            NativeVaultEngine.write(root, path, expected_hash, content)
        }

        fn delete(&self, root: &Path, path: &VaultPath) -> notesmith_core::traits::Result<()> {
            NativeVaultEngine.delete(root, path)
        }

        fn move_path(
            &self,
            root: &Path,
            from: &VaultPath,
            to: &VaultPath,
        ) -> notesmith_core::traits::Result<()> {
            if let Some(message) = self.take_move_failure(from.as_str(), to.as_str()) {
                return Err(NotesmithError::Other(message));
            }
            NativeVaultEngine.move_path(root, from, to)
        }

        fn move_changed(
            &self,
            root: &Path,
            from: &VaultPath,
            to: &VaultPath,
            expected_hash: &str,
            content: &str,
            replace: bool,
        ) -> std::result::Result<WriteResult, NotesmithError> {
            if self.failures.lock().unwrap().saves_during_move {
                NativeVaultEngine.write(root, to, None, content)?;
                std::fs::write(root.join(from.as_str()), "saved again")?;
                return Err(NotesmithError::OldNoteLeft {
                    from: from.clone(),
                    to: to.clone(),
                    reason: std::io::Error::other("it was saved again"),
                });
            }
            NativeVaultEngine.move_changed(root, from, to, expected_hash, content, replace)
        }
    }

    fn preview_token_parts(token: &str) -> (&str, &str) {
        token
            .split_once(':')
            .expect("preview token should contain mac separator")
    }

    fn forge_unkeyed_preview_token(token: &str) -> String {
        let (_, timestamp) = preview_token_parts(token);
        format!(
            "{}:{timestamp}",
            blake3::hash(timestamp.as_bytes()).to_hex()
        )
    }

    fn write_note(root: &Path, path: &str, content: &str) {
        let engine = NativeVaultEngine;
        let note_path = VaultPath::new(path.to_string());
        let content = apply_save_pipeline(content);
        engine.write(root, &note_path, None, &content).unwrap();
    }

    #[test]
    fn operations_refuse_paths_that_leave_the_vault() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/hook.sh"), "true\n").unwrap();
        std::fs::write(dir.path().join("outside.md"), "SECRET\n").unwrap();
        let ops = build_test_ops(&root);
        let refused = |what: &str, result: Result<String>| {
            let error = result.expect_err(what).to_string();
            assert!(error.contains("Invalid path"), "{what}: {error}");
        };
        let text = |result: Result<Value>| result.map(|value| value.to_string());

        for path in ["../outside.md", "a/../../outside.md", ".git/n.md"] {
            refused("get", text(ops.get_note(path)));
            refused("update", text(ops.update_note(path, "x", Some("0"))));
            refused("append", text(ops.append_to_note(path, "x")));
            let section = ops.update_managed_section(path, "a/b", "x", true, None);
            refused("section", text(section));
            refused("task", text(ops.update_task_status(path, "0", "done")));
            refused("resource", ops.read_resource(&format!("note:///{path}")));
            let title = path.strip_suffix(".md").unwrap();
            refused("title", text(ops.create_note(title, None, Some(""), None)));
        }
        let folder = ops.create_note("new", None, Some("../"), None);
        refused("folder", text(folder));
        refused("daily", ops.read_resource("note:///daily/../../outside"));
        for script in ["scripts/hook.sh", ".notesmith/scripts/hook.md"] {
            refused("script", text(ops.update_note(script, "x", Some("0"))));
        }
        let folder = Some(".notesmith/scripts");
        refused("folder", text(ops.create_note("new", None, folder, None)));

        let outside = std::fs::read_to_string(dir.path().join("outside.md")).unwrap();
        assert_eq!(outside, "SECRET\n");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn an_empty_folder_is_the_vault_itself() {
        let dir = TempDir::new().unwrap();
        let ops = build_test_ops(dir.path());
        let created = ops.create_note("Top", None, Some(""), None).unwrap();
        assert_eq!(created["path"], "Top.md");
    }

    fn invalid_fact_paths() -> Vec<&'static str> {
        vec![
            "facts/../outside.md",
            "facts/../../sibling.md",
            "/facts/absolute.md",
            "facts/./dot.md",
            "facts//double-slash.md",
            "facts\\nested\\backslash.md",
            "facts\\..\\outside.md",
            "C:/facts/prefix.md",
            "C:\\facts\\prefix.md",
        ]
    }

    #[test]
    fn create_and_get_note() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());

        let created = ops
            .create_note("Hello", Some("# Hello"), Some("Inbox"), None)
            .unwrap();
        assert_eq!(created["path"], "Inbox/Hello.md");

        let fetched = ops.get_note("Inbox/Hello.md").unwrap();
        assert_eq!(fetched["path"], "Inbox/Hello.md");
        assert!(fetched["content"].as_str().unwrap().contains("# Hello"));
        assert!(fetched["content"].as_str().unwrap().contains("created:"));
    }

    #[test]
    fn search_returns_matching_note() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Inbox/Launch Plan.md",
            "---\ntype: note\n---\nDiscuss launch timeline",
        );
        write_note(
            temp_dir.path(),
            "Inbox/Other.md",
            "---\ntype: note\n---\nUnrelated",
        );
        let ops = build_test_ops(temp_dir.path());

        let results = ops.search_notes("launch", Some(10)).unwrap();
        let results = results.as_array().unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["path"], "Inbox/Launch Plan.md");
    }

    #[test]
    fn memory_recall_filters_to_active_non_example_facts() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Keep.md",
            "---\n\
             type: fact\n\
             description: Coffee helps focused debugging.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Coffee helps focused debugging.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/Missing Status.md",
            "---\n\
             type: fact\n\
             description: Coffee is still allowed without status.\n\
             scope: vault:test-vault\n\
             certainty: observed\n\
             source: Brew log\n\
             tags: [fact]\n\
             ---\n\
             Coffee is still allowed without status.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/Superseded.md",
            "---\n\
             type: fact\n\
             description: Old coffee preference.\n\
             scope: user\n\
             status: superseded\n\
             tags: [fact]\n\
             ---\n\
             Old coffee preference.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/Retracted.md",
            "---\n\
             type: fact\n\
             description: Wrong coffee claim.\n\
             scope: user\n\
             status: retracted\n\
             tags: [fact]\n\
             ---\n\
             Wrong coffee claim.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/Example Tagged.md",
            "---\n\
             type: fact\n\
             description: Example coffee fact.\n\
             scope: user\n\
             status: active\n\
             tags: [fact, example]\n\
             ---\n\
             Example coffee fact.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/examples/Seed.md",
            "---\n\
             type: fact\n\
             description: Seed coffee fact.\n\
             scope: user\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Seed coffee fact.\n",
        );
        write_note(
            temp_dir.path(),
            "Inbox/Not A Fact.md",
            "---\n\
             type: note\n\
             ---\n\
             Coffee in an ordinary note.\n",
        );
        let ops = build_test_ops(temp_dir.path());

        let result = ops.memory_recall("coffee", None, Some(10)).unwrap();
        let facts = result["facts"].as_array().unwrap();
        let paths: Vec<&str> = facts
            .iter()
            .map(|fact| fact["path"].as_str().unwrap())
            .collect();
        assert!(paths.contains(&"facts/Keep.md"));
        assert!(paths.contains(&"facts/Missing Status.md"));
        assert!(!paths.contains(&"facts/Superseded.md"));
        assert!(!paths.contains(&"facts/Retracted.md"));
        assert!(!paths.contains(&"facts/Example Tagged.md"));
        assert!(!paths.contains(&"facts/examples/Seed.md"));
        assert!(!paths.contains(&"Inbox/Not A Fact.md"));
    }

    #[test]
    fn memory_recall_scope_filter_includes_user_and_exact_scope_only() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/User.md",
            "---\n\
             type: fact\n\
             description: Coffee is a user preference.\n\
             scope: user\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Coffee is a user preference.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/This Vault.md",
            "---\n\
             type: fact\n\
             description: Coffee belongs to this vault.\n\
             scope: vault:test-vault\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Coffee belongs to this vault.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/Other Vault.md",
            "---\n\
             type: fact\n\
             description: Coffee belongs elsewhere.\n\
             scope: vault:other\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Coffee belongs elsewhere.\n",
        );
        let ops = build_test_ops(temp_dir.path());

        let scoped = ops
            .memory_recall("coffee", Some("vault:test-vault"), Some(10))
            .unwrap();
        let scoped_paths: Vec<&str> = scoped["facts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|fact| fact["path"].as_str().unwrap())
            .collect();
        assert!(scoped_paths.contains(&"facts/User.md"));
        assert!(scoped_paths.contains(&"facts/This Vault.md"));
        assert!(!scoped_paths.contains(&"facts/Other Vault.md"));

        let unscoped = ops.memory_recall("coffee", None, Some(10)).unwrap();
        let unscoped_paths: Vec<&str> = unscoped["facts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|fact| fact["path"].as_str().unwrap())
            .collect();
        assert!(unscoped_paths.contains(&"facts/User.md"));
        assert!(unscoped_paths.contains(&"facts/This Vault.md"));
        assert!(unscoped_paths.contains(&"facts/Other Vault.md"));
    }

    #[test]
    fn memory_recall_lexical_fallback_returns_stable_fields() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Launch Preference.md",
            "---\n\
             type: fact\n\
             title: Launch Preference\n\
             description: Prefer coffee before launch reviews.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Prefer coffee before launch reviews.\n",
        );
        let ops = build_test_ops(temp_dir.path());

        let result = ops.memory_recall("launch", None, Some(5)).unwrap();
        assert_eq!(result["embeddings_used"], false);
        assert_eq!(result["match_count"], 1);
        let fact = &result["facts"].as_array().unwrap()[0];
        assert_eq!(fact["path"], "facts/Launch Preference.md");
        assert_eq!(fact["title"], "Launch Preference");
        assert_eq!(fact["claim"], "Prefer coffee before launch reviews.");
        assert_eq!(fact["scope"], "user");
        assert_eq!(fact["certainty"], "explicit");
        assert_eq!(fact["source"], "User statement");
        assert!(fact["snippet"].is_string());
        assert!(fact["score"].is_number());
        assert_eq!(fact["rank"], 1);
        assert_eq!(fact["lexical_rank"], 1);
        assert!(fact["semantic_rank"].is_null());
        assert!(fact["char_start"].is_null());
        assert!(fact["char_end"].is_null());
    }

    #[test]
    fn memory_recall_rejects_blank_queries_and_invalid_limits() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());

        let blank = ops.memory_recall("   ", None, None).unwrap_err();
        assert!(blank.to_string().contains("empty memory recall query"));

        let zero = ops.memory_recall("coffee", None, Some(0)).unwrap_err();
        assert!(zero.to_string().contains("limit"));

        let too_large = ops.memory_recall("coffee", None, Some(101)).unwrap_err();
        assert!(too_large.to_string().contains("limit"));
    }

    #[test]
    fn memory_list_filters_by_scope_and_status_and_excludes_examples() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/User Active.md",
            "---\n\
             type: fact\n\
             title: User Active\n\
             description: Keep the active user fact.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             confirmed: 2026-07-10\n\
             tags: [fact]\n\
             ---\n\
             # User Active\n\
\n\
             Keep the active user fact.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/Vault Superseded.md",
            "---\n\
             type: fact\n\
             title: Vault Superseded\n\
             description: This vault fact was replaced.\n\
             scope: vault:test-vault\n\
             certainty: observed\n\
             source: Migration note\n\
             status: superseded\n\
             tags: [fact]\n\
             ---\n\
             # Vault Superseded\n\
\n\
             This vault fact was replaced.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/examples/Seed.md",
            "---\n\
             type: fact\n\
             title: Example Seed\n\
             description: Excluded example fact.\n\
             scope: user\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Example Seed\n\
\n\
             Excluded example fact.\n",
        );
        let ops = build_test_ops(temp_dir.path());

        let active = ops.memory_list(None, None, Some(10)).unwrap();
        assert_eq!(active["status"], "active");
        let active_facts = active["facts"].as_array().unwrap();
        assert_eq!(active_facts.len(), 1);
        assert_eq!(active_facts[0]["path"], "facts/User Active.md");

        let scoped = ops
            .memory_list(Some("vault:test-vault"), Some("superseded"), Some(10))
            .unwrap();
        let scoped_facts = scoped["facts"].as_array().unwrap();
        assert_eq!(scoped_facts.len(), 1);
        let scoped_paths: Vec<&str> = scoped_facts
            .iter()
            .map(|fact| fact["path"].as_str().unwrap())
            .collect();
        assert!(scoped_paths.contains(&"facts/Vault Superseded.md"));
        assert!(!scoped_paths.contains(&"facts/examples/Seed.md"));
    }

    #[test]
    fn memory_save_preview_returns_candidates_without_writing() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Existing.md",
            "---\n\
             type: fact\n\
             title: Existing\n\
             description: Prefer coffee before launch reviews.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Existing\n\
\n\
             Prefer coffee before launch reviews.\n",
        );
        let ops = build_test_ops(temp_dir.path());

        let preview = ops
            .memory_save(
                "Launch Coffee",
                "Prefer coffee before launch reviews.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                None,
                false,
                false,
                None,
            )
            .unwrap();

        assert_eq!(preview["applied"], false);
        assert!(preview["preview_token"].is_string());
        assert_eq!(preview["proposed"]["path"], "facts/Launch Coffee.md");
        assert_eq!(
            preview["proposed"]["hash"],
            preview["proposed"]["content_hash"]
        );
        let candidates = preview["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["path"], "facts/Existing.md");
        assert_eq!(candidates[0]["exact_duplicate"], true);
        assert!(!temp_dir.path().join("facts/Launch Coffee.md").exists());
    }

    #[test]
    fn memory_save_apply_writes_fact_note() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());

        let preview = ops
            .memory_save(
                "Stable Channel",
                "Copilot CLI should use the stable update channel.",
                Some("Use the stable update channel for Copilot CLI."),
                "user",
                Some("[[Copilot CLI]]"),
                "explicit",
                Some("User statement"),
                Some("2026-07-10"),
                None,
                Some(vec!["cli".to_string()]),
                false,
                false,
                None,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();

        let applied = ops
            .memory_save(
                "Stable Channel",
                "Copilot CLI should use the stable update channel.",
                Some("Use the stable update channel for Copilot CLI."),
                "user",
                Some("[[Copilot CLI]]"),
                "explicit",
                Some("User statement"),
                Some("2026-07-10"),
                None,
                Some(vec!["cli".to_string()]),
                false,
                true,
                Some(&token),
            )
            .unwrap();

        assert_eq!(applied["applied"], true);
        assert_eq!(applied["path"], "facts/Stable Channel.md");
        let stored =
            std::fs::read_to_string(temp_dir.path().join("facts/Stable Channel.md")).unwrap();
        assert!(stored.contains("type: fact"));
        assert!(stored.contains("title: Stable Channel"));
        assert!(stored.contains("tags:\n- fact\n- cli") || stored.contains("tags: [fact, cli]"));
        assert!(stored.contains("# Stable Channel"));
        assert!(stored.contains("Copilot CLI should use the stable update channel."));
    }

    #[test]
    fn memory_save_preview_token_survives_minute_boundary_and_rejects_tampering() {
        let temp_dir = TempDir::new().unwrap();
        let clock = TestClock::new("2026-07-10 10:59");
        let ops = build_test_ops_with_clock(temp_dir.path(), &clock);

        let preview = ops
            .memory_save(
                "Boundary Save",
                "Preview should survive a minute rollover.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                None,
                false,
                false,
                None,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();
        let proposed_content = preview["proposed"]["content"].as_str().unwrap().to_string();
        assert!(proposed_content.contains("updated: 2026-07-10 10:59"));

        clock.set("2026-07-10 11:00");
        let applied = ops
            .memory_save(
                "Boundary Save",
                "Preview should survive a minute rollover.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                None,
                false,
                true,
                Some(&token),
            )
            .unwrap();
        assert_eq!(applied["content"], proposed_content);

        let changed = ops
            .memory_save(
                "Boundary Save",
                "Changed claim should not reuse preview token.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                None,
                false,
                true,
                Some(&token),
            )
            .unwrap_err();
        assert!(
            changed
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let tampered = format!("{token}x");
        let tamper_error = ops
            .memory_save(
                "Another Save",
                "Token tampering must be detected.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                None,
                false,
                true,
                Some(&tampered),
            )
            .unwrap_err();
        assert!(
            tamper_error
                .to_string()
                .contains("preview_token invalid or expired")
        );
    }

    #[test]
    fn memory_save_rejects_invalid_provenance() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());

        let observed = ops
            .memory_save(
                "Observed",
                "Observed facts need a source.",
                None,
                "user",
                None,
                "observed",
                None,
                None,
                None,
                None,
                false,
                false,
                None,
            )
            .unwrap_err();
        assert!(
            observed
                .to_string()
                .contains("observed facts require a nonblank source")
        );

        let inferred = ops
            .memory_save(
                "Inferred",
                "Inferred facts need acknowledgement.",
                None,
                "user",
                None,
                "inferred",
                Some("Conversation summary"),
                None,
                None,
                None,
                false,
                false,
                None,
            )
            .unwrap_err();
        assert!(
            inferred
                .to_string()
                .contains("inferred facts require explicit acknowledgement")
        );
    }

    /// The watcher may be slow, or there is none.
    #[test]
    fn both_notes_are_indexed_if_the_old_one_is_left() {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join(".notesmith")).unwrap();
        std::fs::write(
            root.path().join(".notesmith/routing.yaml"),
            "version: 1\nrules:\n  - id: all\n    when:\n      field.type: note\n    then:\n      move_to: \"Archive/{{ filename }}\"\n",
        )
        .unwrap();
        std::fs::write(root.path().join("n.md"), "---\ntype: note\n---\ntext\n").unwrap();
        let engine = FailingVaultEngine::default();
        engine.failures.lock().unwrap().saves_during_move = true;
        let ops = build_test_ops_with_engine(root.path(), Arc::new(engine));

        let error = ops.archive_note("n.md").unwrap_err().to_string();
        assert!(error.contains("both are there"), "{error}");
        for path in ["Archive/n.md", "n.md"] {
            let text = std::fs::read(root.path().join(path)).unwrap();
            let hash = blake3::hash(&text).to_hex().to_string();
            let cached = ops.cache.hash_of_note(&ops.vault_name, path).unwrap();
            assert_eq!(cached, Some(hash), "{path}");
        }
        let found = ops.search_index.search("again", 10).unwrap();
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn only_a_text_that_was_read_is_replaced() {
        let root = TempDir::new().unwrap();
        let note = root.path().join("n.md");
        let saved = || std::fs::read_to_string(&note).unwrap();
        std::fs::write(&note, "first\n").unwrap();
        let engine = FailingVaultEngine::default();
        let ops = build_test_ops_with_engine(root.path(), Arc::new(engine.clone()));
        let refused = |path: &str, hash: Option<&str>| {
            let error = ops.update_note(path, "mine", hash).unwrap_err();
            let error = error.to_string();
            for told in [path, "nothing was changed", "get_note", "expected_hash"] {
                assert!(error.contains(told), "{told}: {error}");
            }
            // With it, a caller could go on without reading the note.
            let present = std::fs::read(root.path().join(path)).unwrap_or_default();
            let present = blake3::hash(&present).to_hex();
            assert!(!error.contains(present.as_str()), "{error}");
        };

        let first = ops.get_note("n.md").unwrap()["hash"].clone();
        refused("n.md", None);
        refused("n.md", Some(""));
        refused("n.md", Some("0"));
        assert_eq!(saved(), "first\n");

        // Read, update, and update again.
        let second = ops.update_note("n.md", "second", first.as_str()).unwrap();
        let third = ops
            .update_note("n.md", "third\n", second["hash"].as_str())
            .unwrap();
        assert_eq!(saved(), "third\n");
        refused("n.md", first.as_str());

        // Somebody saves the note right after it was read.
        engine.failures.lock().unwrap().saves_after_read = 1;
        let read = ops.get_note("n.md").unwrap();
        assert_eq!(read["hash"], third["hash"]);
        assert_eq!(read["content"], "third\n");
        refused("n.md", read["hash"].as_str());
        assert_eq!(saved(), "third\ntheirs\n");
        let section = ops.update_managed_section("n.md", "s", "x", true, read["hash"].as_str());
        let error = section.unwrap_err().to_string();
        assert!(error.contains("get_note"), "{error}");
        assert_eq!(saved(), "third\ntheirs\n");

        // Who names the text that they have read, knows the new one.
        let read = ops.get_note("n.md").unwrap();
        let section = ops
            .update_managed_section("n.md", "s", "x", true, read["hash"].as_str())
            .unwrap();
        assert_eq!(section["hash"], ops.get_note("n.md").unwrap()["hash"]);

        // This is not the way to a new note.
        for hash in [None, Some(""), Some("0")] {
            refused("new.md", hash);
        }
        assert!(!root.path().join("new.md").exists());
    }

    #[test]
    fn a_long_note_is_read_as_a_whole() {
        let root = TempDir::new().unwrap();
        let text = "a line \r\n".repeat(300_000);
        std::fs::write(root.path().join("n.md"), &text).unwrap();
        let read = build_test_ops(root.path()).get_note("n.md").unwrap();
        assert!(read["content"] == text.as_str());
        assert_eq!(
            read["hash"],
            blake3::hash(text.as_bytes()).to_hex().as_str()
        );

        // What cannot be given as text is not read, and has no hash.
        std::fs::write(root.path().join("n.md"), b"a \xff").unwrap();
        assert!(build_test_ops(root.path()).get_note("n.md").is_err());
    }

    #[test]
    fn a_preview_is_bound_to_similar_facts_but_does_not_tell_their_hash() {
        const FACT: &str = "---\ntype: fact\ntitle: Tea\nscope: user\nstatus: active\n---\n";
        let root = TempDir::new().unwrap();
        let path = "facts/a.md";
        write_note(root.path(), path, &format!("{FACT}I drink tea.\n"));
        let ops = build_test_ops(root.path());
        let save = |token: Option<&str>| {
            ops.memory_save(
                "Tea at night",
                "I drink tea at night.",
                None,
                "user",
                None,
                "explicit",
                None,
                None,
                None,
                None,
                false,
                token.is_some(),
                token,
            )
        };
        let hash = || {
            ops.get_note(path).unwrap()["hash"]
                .as_str()
                .unwrap()
                .to_string()
        };

        let preview = save(None).unwrap();
        assert_eq!(preview["candidates"][0]["path"], path);
        assert!(!preview.to_string().contains(&hash()), "{preview}");
        let list = ops.memory_list(None, None, None).unwrap();
        assert_eq!(list["facts"][0]["path"], path);
        assert!(!list.to_string().contains(&hash()), "{list}");

        let token = preview["preview_token"].as_str().unwrap();
        write_note(root.path(), path, &format!("{FACT}I drink tea.\n\nMore.\n"));
        let error = save(Some(token)).unwrap_err().to_string();
        assert!(error.contains("preview_token invalid"), "{error}");

        let preview = save(None).unwrap();
        assert!(!preview.to_string().contains(&hash()), "{preview}");
        save(preview["preview_token"].as_str()).unwrap();
    }

    #[test]
    fn a_listed_task_can_be_changed_but_its_hash_is_not_that_of_the_note() {
        let root = TempDir::new().unwrap();
        let note = root.path().join("n.md");
        for text in ["- [ ] task [due:: 2026-01-01]", "a\r\n- [ ] task\r\nb\r\n"] {
            std::fs::write(&note, text).unwrap();
            let ops = build_test_ops(root.path());
            let tasks = ops.list_tasks(None, None).unwrap();
            let task_hash = tasks[0]["task_hash"].as_str().unwrap();
            assert_ne!(ops.get_note("n.md").unwrap()["hash"], task_hash);
            ops.update_task_status("n.md", task_hash, "done").unwrap();
            let saved = std::fs::read_to_string(&note).unwrap();
            assert!(saved.contains("- [x] task"), "{saved}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_fact_that_is_a_link_can_be_read_but_not_changed() {
        const FACT: &str =
            "---\ntype: fact\ntitle: Tea\nscope: user\nstatus: active\n---\nI drink tea.\n";
        let root = TempDir::new().unwrap();
        std::fs::create_dir_all(root.path().join("actual")).unwrap();
        std::fs::create_dir_all(root.path().join("facts")).unwrap();
        std::fs::write(root.path().join("actual/a.md"), FACT).unwrap();
        let link = root.path().join("facts/a.md");
        std::os::unix::fs::symlink("../actual/a.md", &link).unwrap();
        let ops = build_test_ops(root.path());
        let read = ops.get_note("facts/a.md").unwrap();
        let hash = read["hash"].as_str().unwrap();

        let update = ops.memory_update(
            "facts/a.md",
            hash,
            None,
            Some("I drink milk."),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            None,
            false,
        );
        let supersede = ops.memory_supersede(
            "facts/a.md",
            hash,
            "Milk",
            "I drink milk.",
            None,
            "user",
            None,
            "explicit",
            None,
            None,
            None,
            false,
            false,
            None,
        );
        let delete = ops.memory_delete("facts/a.md", hash, true);
        for result in [update, supersede, delete] {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("facts/a.md is a link"), "{error}");
        }
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&link).unwrap(), FACT);
        assert_eq!(
            std::fs::read_dir(root.path().join("facts"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn a_fact_saved_before_it_is_deleted_stays() {
        let root = TempDir::new().unwrap();
        write_note(
            root.path(),
            "facts/a.md",
            "---\ntype: fact\nscope: user\n---\nOne.\n",
        );
        let engine = FailingVaultEngine::default();
        let ops = build_test_ops_with_engine(root.path(), Arc::new(engine.clone()));
        let read = ops.get_note("facts/a.md").unwrap();
        // After the first look at it, which finds the expected text.
        engine.failures.lock().unwrap().saves_after_read = 1;
        let deleted = ops.memory_delete("facts/a.md", read["hash"].as_str().unwrap(), true);
        let error = deleted.unwrap_err().to_string();
        assert!(error.contains("write conflict"), "{error}");
        let saved = std::fs::read_to_string(root.path().join("facts/a.md")).unwrap();
        assert!(saved.ends_with("theirs\n"), "{saved}");
    }

    #[test]
    fn a_note_saved_while_it_is_changed_keeps_both() {
        type Change = fn(&LocalOps) -> Result<Value>;
        let append: Change = |ops| ops.append_to_note("n.md", "mine");
        let toggle: Change = |ops| {
            let hash = notesmith_tasks::task_content_hash("- [ ] task");
            ops.update_task_status("n.md", &hash, "done")
        };
        let section: Change =
            |ops| ops.update_managed_section("n.md", "s", "- in it\n", true, None);
        for (change, mine) in [
            (append, "theirs\nmine"),
            (toggle, "- [x] task\n"),
            (section, "- in it\n"),
        ] {
            let root = TempDir::new().unwrap();
            let note = root.path().join("n.md");
            std::fs::write(&note, "- [ ] task\n").unwrap();
            let engine = FailingVaultEngine::default();
            let ops = build_test_ops_with_engine(root.path(), Arc::new(engine.clone()));

            engine.failures.lock().unwrap().saves_after_read = 2;
            // The caller has not seen what is there now.
            assert_eq!(change(&ops).unwrap().get("hash"), None);
            let saved = std::fs::read_to_string(&note).unwrap();
            assert!(saved.contains(mine), "{saved}");
            assert_eq!(saved.matches("theirs\n").count(), 2, "{saved}");

            std::fs::write(&note, "- [ ] task\n").unwrap();
            engine.failures.lock().unwrap().saves_after_read = usize::MAX;
            let error = change(&ops).unwrap_err().to_string();
            assert!(error.contains("write conflict for n.md"), "{error}");
            assert!(error.contains("saved again each time"), "{error}");
            assert!(!std::fs::read_to_string(&note).unwrap().contains(mine));
        }
    }

    #[test]
    fn memory_update_requires_expected_hash_and_preserves_unknown_fields() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Existing.md",
            "---\n\
             type: fact\n\
             title: Existing\n\
             description: Old description.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             custom_field:\n\
               nested: keep-me\n\
             tags: [fact, legacy]\n\
             ---\n\
             # Existing\n\
\n\
             Old description.\n\
\n\
             Extra context stays here.\n",
        );
        let ops = build_test_ops(temp_dir.path());
        let current_hash = ops.get_note("facts/Existing.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();
        let preview = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                Some("Updated Title"),
                Some("New claim text."),
                Some("New description."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["legacy".to_string(), "updated".to_string()]),
                false,
                None,
                false,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();

        let applied = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                Some("Updated Title"),
                Some("New claim text."),
                Some("New description."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["legacy".to_string(), "updated".to_string()]),
                true,
                Some(&token),
                false,
            )
            .unwrap();

        assert_eq!(applied["path"], "facts/Updated Title.md");
        let stored =
            std::fs::read_to_string(temp_dir.path().join("facts/Updated Title.md")).unwrap();
        assert!(stored.contains("nested: keep-me"));
        assert!(stored.contains("Extra context stays here."));
        assert!(stored.contains("# Updated Title"));
        assert!(stored.contains("New claim text."));
        assert!(stored.contains("tags: [fact, legacy, updated]\n"));

        let stale = ops
            .memory_update(
                "facts/Updated Title.md",
                "stale-hash",
                None,
                None,
                Some("Oops"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap_err();
        assert!(stale.to_string().contains("write conflict"));
    }

    #[test]
    fn memory_update_claim_only_preview_and_apply_preserve_existing_description() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Existing.md",
            "---\n\
             type: fact\n\
             title: Existing\n\
             description: Distinct original description.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Existing\n\
\n\
             Original claim.\n",
        );
        let ops = build_test_ops(temp_dir.path());
        let current_hash = ops.get_note("facts/Existing.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let preview = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                None,
                Some("Updated claim only."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();
        let preview_content = preview["proposed"]["content"].as_str().unwrap();
        assert!(preview_content.contains("description: Distinct original description."));
        assert!(preview_content.contains("Updated claim only."));
        assert!(!preview_content.contains("description: Updated claim only."));

        let applied = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                None,
                Some("Updated claim only."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&token),
                false,
            )
            .unwrap();
        let stored = std::fs::read_to_string(temp_dir.path().join("facts/Existing.md")).unwrap();
        assert_eq!(applied["path"], "facts/Existing.md");
        assert!(stored.contains("description: Distinct original description."));
        assert!(stored.contains("Updated claim only."));
        assert!(!stored.contains("description: Updated claim only."));
    }

    #[test]
    fn memory_update_preview_token_survives_minute_boundary_and_rejects_mismatch() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Existing.md",
            "---\n\
             type: fact\n\
             title: Existing\n\
             description: Old claim.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Existing\n\
\n\
             Old claim.\n",
        );
        let clock = TestClock::new("2026-07-10 10:59");
        let ops = build_test_ops_with_clock(temp_dir.path(), &clock);
        let current_hash = ops.get_note("facts/Existing.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let preview = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                Some("Existing"),
                Some("Updated claim."),
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();
        let proposed_content = preview["proposed"]["content"].as_str().unwrap().to_string();
        assert!(proposed_content.contains("updated: 2026-07-10 10:59"));

        clock.set("2026-07-10 11:00");
        let changed = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                Some("Existing"),
                Some("Changed again."),
                Some("Changed again."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&token),
                false,
            )
            .unwrap_err();
        assert!(
            changed
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let stale = ops
            .memory_update(
                "facts/Existing.md",
                "stale-hash",
                Some("Existing"),
                Some("Updated claim."),
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&token),
                false,
            )
            .unwrap_err();
        assert!(stale.to_string().contains("write conflict"));

        let tampered = format!("{token}x");
        let tamper_error = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                Some("Existing"),
                Some("Updated claim."),
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&tampered),
                false,
            )
            .unwrap_err();
        assert!(
            tamper_error
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let applied = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                Some("Existing"),
                Some("Updated claim."),
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&token),
                false,
            )
            .unwrap();
        assert_eq!(applied["content"], proposed_content);
    }

    #[test]
    fn memory_update_preview_token_is_process_bound_and_mac_protected() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Existing.md",
            "---\n\
             type: fact\n\
             title: Existing\n\
             description: Original description.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Existing\n\
\n\
             Original claim.\n",
        );
        let clock = TestClock::new("2026-07-10 10:59");
        let ops = build_test_ops_with_clock(temp_dir.path(), &clock);
        let current_hash = ops.get_note("facts/Existing.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let preview = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                None,
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();

        let forged = forge_unkeyed_preview_token(&token);
        let forged_err = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                None,
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&forged),
                false,
            )
            .unwrap_err();
        assert!(
            forged_err
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let mutated = format!("{}:2026-07-10 10:58", preview_token_parts(&token).0);
        let mutated_err = ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                None,
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&mutated),
                false,
            )
            .unwrap_err();
        assert!(
            mutated_err
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let separate_ops = build_test_ops_with_clock(temp_dir.path(), &clock);
        let separate_err = separate_ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                None,
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&token),
                false,
            )
            .unwrap_err();
        assert!(
            separate_err
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let cloned_ops = ops.clone();
        clock.set("2026-07-10 11:00");
        let applied = cloned_ops
            .memory_update(
                "facts/Existing.md",
                &current_hash,
                None,
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&token),
                false,
            )
            .unwrap();
        assert_eq!(applied["path"], "facts/Existing.md");

        let stale_hash_err = ops
            .memory_update(
                "facts/Existing.md",
                "stale-hash",
                None,
                Some("Updated claim."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(&token),
                false,
            )
            .unwrap_err();
        assert!(stale_hash_err.to_string().contains("write conflict"));
    }

    #[test]
    fn memory_update_rejects_non_fact_paths() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Inbox/Regular.md",
            "---\ntype: note\n---\nNot a fact.",
        );
        let ops = build_test_ops(temp_dir.path());
        let hash = ops.get_note("Inbox/Regular.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let err = ops
            .memory_update(
                "Inbox/Regular.md",
                &hash,
                None,
                None,
                Some("Still not a fact."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap_err();
        assert!(err.to_string().contains("type: fact"));
    }

    #[test]
    fn fact_note_path_validation_rejects_unsafe_forms_and_accepts_nested_paths() {
        for path in invalid_fact_paths() {
            assert!(!is_fact_note_path(path), "{path} unexpectedly accepted");
        }

        assert!(is_fact_note_path("facts/Valid.md"));
        assert!(is_fact_note_path("facts/nested/Valid.md"));
    }

    #[test]
    fn shared_fact_helpers_reject_unsafe_paths_and_accept_valid_nested_paths() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/nested/Valid.md",
            "---\n\
             type: fact\n\
             description: Valid nested fact.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Valid nested fact.\n",
        );
        let ops = build_test_ops(temp_dir.path());

        let loaded = ops.load_fact_note("facts/nested/Valid.md", true).unwrap();
        assert_eq!(loaded.path, "facts/nested/Valid.md");
        assert_eq!(
            ops.current_fact_hash("facts/nested/Valid.md").unwrap(),
            loaded.note.hash
        );

        for path in invalid_fact_paths() {
            let err = ops.load_fact_note(path, false).unwrap_err();
            assert!(
                err.to_string().contains("facts/ note paths"),
                "load_fact_note accepted {path}: {err}",
            );

            let err = ops.current_fact_hash(path).unwrap_err();
            assert!(
                err.to_string().contains("facts/ note paths"),
                "current_fact_hash accepted {path}: {err}",
            );
        }
    }

    #[test]
    fn memory_mutation_entrypoints_reject_unsafe_paths_and_accept_valid_nested_paths() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/nested/Valid.md",
            "---\n\
             type: fact\n\
             title: Valid\n\
             description: Valid nested fact.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Valid\n\
\n\
             Valid nested fact.\n",
        );
        let ops = build_test_ops(temp_dir.path());
        let nested_hash = ops.get_note("facts/nested/Valid.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        for path in invalid_fact_paths() {
            let err = ops
                .memory_update(
                    path,
                    &nested_hash,
                    None,
                    None,
                    Some("Updated."),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    false,
                    None,
                    false,
                )
                .unwrap_err();
            assert!(
                err.to_string().contains("facts/ note paths"),
                "memory_update accepted {path}: {err}",
            );

            let err = ops
                .memory_supersede(
                    path,
                    &nested_hash,
                    "Replacement",
                    "Replacement claim.",
                    None,
                    "user",
                    None,
                    "explicit",
                    Some("User statement"),
                    None,
                    None,
                    false,
                    false,
                    None,
                )
                .unwrap_err();
            assert!(
                err.to_string().contains("facts/ note paths"),
                "memory_supersede accepted {path}: {err}",
            );

            let err = ops.memory_delete(path, &nested_hash, true).unwrap_err();
            assert!(
                err.to_string().contains("facts/ note paths"),
                "memory_delete accepted {path}: {err}",
            );
        }

        let update_preview = ops
            .memory_update(
                "facts/nested/Valid.md",
                &nested_hash,
                None,
                None,
                Some("Updated nested description."),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap();
        assert_eq!(update_preview["proposed"]["path"], "facts/nested/Valid.md");

        let supersede_preview = ops
            .memory_supersede(
                "facts/nested/Valid.md",
                &nested_hash,
                "Nested Replacement",
                "Replacement claim.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                false,
                false,
                None,
            )
            .unwrap();
        assert_eq!(
            supersede_preview["proposed"]["path"],
            "facts/nested/Nested Replacement.md"
        );

        let deleted = ops
            .memory_delete("facts/nested/Valid.md", &nested_hash, true)
            .unwrap();
        assert_eq!(deleted["path"], "facts/nested/Valid.md");
    }

    #[test]
    fn a_name_taken_after_the_check_is_not_replaced() {
        let temp_dir = TempDir::new().unwrap();
        write_note(temp_dir.path(), "facts/One.md", "one\n");
        write_note(temp_dir.path(), "facts/Two.md", "two\n");
        let ops = build_test_ops(temp_dir.path());
        let hash = ops.get_note("facts/One.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let errors = [
            ops.write_or_rename_fact("facts/One.md", "facts/Two.md", &hash, "new\n")
                .unwrap_err(),
            ops.create_note("Two", Some("new"), Some("facts"), None)
                .unwrap_err(),
        ];
        for error in errors {
            assert_eq!(error.to_string(), "note already exists: facts/Two.md");
        }
        for (path, content) in [("facts/One.md", "one\n"), ("facts/Two.md", "two\n")] {
            assert_eq!(
                std::fs::read_to_string(temp_dir.path().join(path)).unwrap(),
                content
            );
        }
    }

    #[test]
    fn memory_update_title_collision_stays_in_nested_directory() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/nested/Current.md",
            "---\n\
             type: fact\n\
             title: Current\n\
             description: Current claim.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Current\n\
\n\
             Current claim.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/nested/Target.md",
            "---\n\
             type: fact\n\
             title: Target\n\
             description: Existing sibling title.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Target\n\
\n\
             Existing sibling title.\n",
        );
        let ops = build_test_ops(temp_dir.path());
        let current_hash = ops.get_note("facts/nested/Current.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let preview = ops
            .memory_update(
                "facts/nested/Current.md",
                &current_hash,
                Some("Target"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap();

        assert_eq!(preview["proposed"]["path"], "facts/nested/Target (1).md");
    }

    #[test]
    fn memory_update_rename_write_failure_rolls_back_and_returns_write_error() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Current.md",
            "---\n\
             type: fact\n\
             title: Current\n\
             description: Current claim.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Current\n\
\n\
             Current claim.\n",
        );
        let engine = FailingVaultEngine::default();
        engine.fail_write_once("facts/Renamed.md", "injected write failure");
        let ops = build_test_ops_with_engine(temp_dir.path(), Arc::new(engine));
        let current_hash = ops.get_note("facts/Current.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();
        let preview = ops
            .memory_update(
                "facts/Current.md",
                &current_hash,
                Some("Renamed"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap();
        let preview_token = preview["preview_token"].as_str().unwrap();

        let err = ops
            .memory_update(
                "facts/Current.md",
                &current_hash,
                Some("Renamed"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(preview_token),
                false,
            )
            .unwrap_err();

        assert!(err.to_string().contains("write failed"));
        assert!(err.to_string().contains("injected write failure"));
        assert!(temp_dir.path().join("facts/Current.md").exists());
        assert!(!temp_dir.path().join("facts/Renamed.md").exists());
        let current_content =
            std::fs::read_to_string(temp_dir.path().join("facts/Current.md")).unwrap();
        assert!(current_content.contains("# Current"));
        assert!(current_content.contains("Current claim."));
    }

    #[test]
    fn memory_update_rename_write_failure_reports_partial_apply_when_rollback_fails() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Current.md",
            "---\n\
             type: fact\n\
             title: Current\n\
             description: Current claim.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Current\n\
\n\
             Current claim.\n",
        );
        let engine = FailingVaultEngine::default();
        engine.fail_write_once("facts/Renamed.md", "injected write failure");
        engine.fail_move_once(
            "facts/Renamed.md",
            "facts/Current.md",
            "injected rollback failure",
        );
        let ops = build_test_ops_with_engine(temp_dir.path(), Arc::new(engine));
        let current_hash = ops.get_note("facts/Current.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();
        let preview = ops
            .memory_update(
                "facts/Current.md",
                &current_hash,
                Some("Renamed"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false,
            )
            .unwrap();
        let preview_token = preview["preview_token"].as_str().unwrap();

        let err = ops
            .memory_update(
                "facts/Current.md",
                &current_hash,
                Some("Renamed"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                Some(preview_token),
                false,
            )
            .unwrap_err();

        assert!(err.to_string().contains("partially applied"));
        assert!(err.to_string().contains("injected write failure"));
        assert!(err.to_string().contains("injected rollback failure"));
        assert!(err.to_string().contains("facts/Renamed.md"));
        assert!(!temp_dir.path().join("facts/Current.md").exists());
        assert!(temp_dir.path().join("facts/Renamed.md").exists());
        let stranded_content =
            std::fs::read_to_string(temp_dir.path().join("facts/Renamed.md")).unwrap();
        assert!(stranded_content.contains("# Current"));
        assert!(stranded_content.contains("Current claim."));
    }

    #[test]
    fn memory_supersede_title_collision_stays_in_nested_directory() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/nested/Current.md",
            "---\n\
             type: fact\n\
             title: Current\n\
             description: Current claim.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Current\n\
\n\
             Current claim.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/nested/Replacement.md",
            "---\n\
             type: fact\n\
             title: Replacement\n\
             description: Existing sibling title.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Replacement\n\
\n\
             Existing sibling title.\n",
        );
        let ops = build_test_ops(temp_dir.path());
        let current_hash = ops.get_note("facts/nested/Current.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let preview = ops
            .memory_supersede(
                "facts/nested/Current.md",
                &current_hash,
                "Replacement",
                "Replacement claim.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                false,
                false,
                None,
            )
            .unwrap();

        assert_eq!(
            preview["proposed"]["path"],
            "facts/nested/Replacement (1).md"
        );
    }

    /// Written by hand: comments, an order of its own, quotes, line endings and spaces of the user.
    const OWN_FACT: &str = "---\r\ntype: fact # do not touch\r\ntags: [fact,  drinks]\r\nscope: 'user'\r\nrating: 3\r\n\
        title: \"Tea\"\r\ndescription: I prefer tea.\r\ncertainty: explicit\r\nsource: User statement\r\nstatus: active\r\n\
        confirmed: 2026-01-01\r\nsupersedes: ''\r\ncreated: 2026-01-01\r\nupdated: 2026-01-01 # u\r\n---\r\n\r\n# Tea  \r\n\r\n\
        I prefer  \r\ntea.\r\n\r\n\r\nMore  \r\n\ttext\r\n\r\n";

    fn own_fact(root: &Path) -> (LocalOps, String) {
        std::fs::create_dir_all(root.join("facts")).unwrap();
        std::fs::write(root.join("facts/Tea.md"), OWN_FACT).unwrap();
        let ops =
            build_test_ops_with_timestamp_provider(root, Arc::new(|| "2026-05-09 14:30".into()));
        (ops, blake3::hash(OWN_FACT.as_bytes()).to_hex().to_string())
    }

    #[test]
    fn a_changed_fact_keeps_what_was_not_changed() {
        let dir = TempDir::new().unwrap();
        for (claim, status, from, to) in [
            (
                None,
                Some("retracted"),
                "status: active",
                "status: retracted",
            ),
            (
                Some("I prefer coffee."),
                None,
                "I prefer  \r\ntea.\r\n\r\n",
                "I prefer coffee.\r\n\r\n",
            ),
            (None, None, "", ""),
        ] {
            let (ops, hash) = own_fact(dir.path());
            let update = |token: Option<&str>| {
                ops.memory_update(
                    "facts/Tea.md",
                    &hash,
                    None,
                    claim,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    status,
                    None,
                    None,
                    token.is_some(),
                    token,
                    false,
                )
                .unwrap()
            };
            let preview = update(None);
            assert_eq!(
                std::fs::read_to_string(dir.path().join("facts/Tea.md")).unwrap(),
                OWN_FACT
            );
            let applied = update(preview["preview_token"].as_str());
            let found = std::fs::read_to_string(dir.path().join("facts/Tea.md")).unwrap();
            let wanted = OWN_FACT.replacen(from, to, 1);
            let wanted = wanted.replace("updated: 2026-01-01 #", "updated: 2026-05-09 14:30 #");
            assert_eq!(found, wanted);
            assert_eq!(
                applied["hash"],
                blake3::hash(found.as_bytes()).to_hex().to_string()
            );
        }
    }

    #[test]
    fn a_superseded_fact_keeps_what_was_not_changed() {
        let dir = TempDir::new().unwrap();
        let (ops, hash) = own_fact(dir.path());
        let supersede = |token: Option<&str>| {
            ops.memory_supersede(
                "facts/Tea.md",
                &hash,
                "Coffee",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                false,
                token.is_some(),
                token,
            )
            .unwrap()
        };
        let preview = supersede(None);
        supersede(preview["preview_token"].as_str());
        let found = std::fs::read_to_string(dir.path().join("facts/Tea.md")).unwrap();
        let wanted = OWN_FACT
            .replace("status: active", "status: superseded")
            .replace("updated: 2026-01-01 #", "updated: 2026-05-09 14:30 #");
        assert_eq!(found, wanted + "Superseded by [[Coffee]].\r\n");
    }

    /// The answer to `memory_update`, after its preview, and the fact.
    fn updated(ops: &LocalOps, root: &Path, fact: &str, asked: &Value) -> (Result<Value>, String) {
        let file = root.join("facts/Tea.md");
        std::fs::write(&file, fact).unwrap();
        let hash = blake3::hash(fact.as_bytes()).to_hex().to_string();
        let text = |name: &str| asked[name].as_str();
        let tags = asked["tags"].as_array();
        let tags = tags.map(|tags| tags.iter().map(|tag| tag.as_str().unwrap().into()));
        let tags: Option<Vec<String>> = tags.map(Iterator::collect);
        let update = |token: Option<&str>| {
            ops.memory_update(
                "facts/Tea.md",
                &hash,
                text("title"),
                None,
                text("description"),
                None,
                text("scope"),
                text("subject"),
                text("certainty"),
                text("source"),
                text("status"),
                text("confirmed"),
                tags.clone(),
                token.is_some(),
                token,
                false,
            )
        };
        let answer = update(None).and_then(|told| update(told["preview_token"].as_str()));
        // Another title is another file.
        (answer, std::fs::read_to_string(file).unwrap_or_default())
    }

    #[test]
    fn who_is_told_that_a_fact_was_changed_finds_the_new_value() {
        let dir = TempDir::new().unwrap();
        let (ops, _) = own_fact(dir.path());
        let mut done = 0;
        for (key, asked, wanted) in [
            ("tags", json!(["fact"]), r#"["fact"]"#),
            ("tags", json!(["topic"]), r#"["fact","topic"]"#),
            ("tags", json!([]), r#"["fact"]"#),
            ("subject", json!("topic"), r#""topic""#),
            ("subject", json!("123"), r#""123""#),
            ("subject", json!(" "), r#""""#),
            ("source", json!("true"), r#""true""#),
            ("source", json!(""), r#""""#),
            ("title", json!("topic"), r#""topic""#),
            ("description", json!("1"), r#""1""#),
            ("scope", json!("topic"), r#""topic""#),
            ("certainty", json!("explicit"), r#""explicit""#),
            ("status", json!("retracted"), r#""retracted""#),
            ("confirmed", json!("2024-01-01"), r#""2024-01-01""#),
        ] {
            for &(old, said) in super::any_value::OLD {
                let own = super::any_value::properties(key, old);
                let scope = if key == "scope" { "" } else { "scope: user\n" };
                let fact = format!("---\ntype: fact\n{scope}{own}---\n# Tea\n\nI prefer tea.\n");
                let asked = Value::Object(Map::from_iter([(key.to_string(), asked.clone())]));
                let (answer, mut found) = updated(&ops, dir.path(), &fact, &asked);
                let Ok(answer) = answer else {
                    assert_eq!(found, fact);
                    continue;
                };
                let path = answer["path"].as_str().unwrap();
                if path != "facts/Tea.md" {
                    found = std::fs::read_to_string(dir.path().join(path)).unwrap();
                    std::fs::remove_file(dir.path().join(path)).unwrap();
                }
                super::any_value::assert_is(&found, key, (old, said), wanted);
                done += 1;
            }
        }
        // The rest are values that belong to others too, and facts that are not valid.
        assert!(done > 12 * super::any_value::OLD.len(), "{done}");
    }

    #[test]
    fn what_nobody_asked_for_stays_in_a_fact() {
        let dir = TempDir::new().unwrap();
        let (ops, _) = own_fact(dir.path());
        for key in [
            "tags",
            "subject",
            "source",
            "confirmed",
            "supersedes",
            "description",
        ] {
            for (old, said) in super::any_value::OLD {
                let own = super::any_value::properties(key, old);
                let status = "status: active\n";
                let dates = "created: 2026-01-01\nupdated: 2026-05-09 14:30\n";
                let text = "# Tea\n\nI prefer tea.\n";
                let fact = format!("---\ntype: fact\nscope: user\n{own}{status}{dates}---\n{text}");
                let asked = json!({ "status": "retracted" });
                let (answer, found) = updated(&ops, dir.path(), &fact, &asked);
                if answer.is_err() {
                    assert!(super::any_value::may_be_refused((old, *said)), "{old:?}");
                    assert_eq!(found, fact);
                    continue;
                }
                assert_eq!(found, fact.replace(status, "status: retracted\n"));

                std::fs::write(dir.path().join("facts/Tea.md"), &fact).unwrap();
                let hash = blake3::hash(fact.as_bytes()).to_hex().to_string();
                let supersede = |token: Option<&str>| {
                    ops.memory_supersede(
                        "facts/Tea.md",
                        &hash,
                        "Coffee",
                        "I prefer coffee.",
                        None,
                        "user",
                        None,
                        "explicit",
                        None,
                        None,
                        None,
                        false,
                        token.is_some(),
                        token,
                    )
                    .unwrap()
                };
                supersede(supersede(None)["preview_token"].as_str());
                let found = std::fs::read_to_string(dir.path().join("facts/Tea.md")).unwrap();
                let wanted = fact.replace(status, "status: superseded\n");
                assert_eq!(found, wanted + "\nSuperseded by [[Coffee]].\n");
                std::fs::remove_file(dir.path().join("facts/Coffee.md")).unwrap();
            }
        }
    }

    #[test]
    fn the_tags_that_a_fact_has_already_stay_as_they_are_written() {
        let dir = TempDir::new().unwrap();
        let (ops, _) = own_fact(dir.path());
        for (old, new) in [
            (" ['fact',  tea, \"gone\"] # c", " ['fact',  tea, new] # c"),
            (
                "\n  - 'fact' # f\n  # t\n  -  tea\n  - gone",
                "\n  - 'fact' # f\n  # t\n  -  tea\n  - new",
            ),
        ] {
            let of = |tags: &str| {
                format!(
                    "---\ntype: fact\nscope: user\ntags:{tags}\nstatus: active\ncreated: x\nupdated: 2026-05-09 14:30\n---\n# Tea\n\nI prefer tea.\n"
                )
            };
            let asked = json!({ "tags": ["fact", "tea", "new"] });
            let (answer, found) = updated(&ops, dir.path(), &of(old), &asked);
            assert!(answer.is_ok(), "{answer:?}");
            assert_eq!(found, of(new));
        }
    }

    #[test]
    fn whatever_a_fact_has_the_memory_tools_change_only_their_lines() {
        let dir = TempDir::new().unwrap();
        let (ops, _) = own_fact(dir.path());
        let own = [
            "type: fact # t\n",
            "tags: fact, drinks\n",
            "scope: 'user'\n",
            "title: \"Tea\"\n",
            "description: |\n  About\n  tea.\n\n",
            "certainty: explicit\n",
            "source: User statement\n",
            "status: 'active'  # s\n",
            "confirmed: 2026-01-01\n",
            "supersedes: ''\n",
        ];
        let read = || std::fs::read_to_string(dir.path().join("facts/Tea.md")).unwrap();
        let mut dice = Dice(0xfac7);
        let mut done = 0;
        for round in 0..300 {
            let note = AnyNote::new(&mut dice, &own, "\n# Tea  \n\nI prefer\ntea.\n\n");
            let text = note.text();
            std::fs::write(dir.path().join("facts/Tea.md"), &text).unwrap();
            let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
            let (claim, status) = match round % 2 {
                0 => (None, Some("retracted")),
                _ => (Some("I prefer coffee."), None),
            };
            let update = |token: Option<&str>| {
                ops.memory_update(
                    "facts/Tea.md",
                    &hash,
                    None,
                    claim,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    status,
                    None,
                    None,
                    token.is_some(),
                    token,
                    false,
                )
            };
            let applied = update(None).and_then(|told| update(told["preview_token"].as_str()));
            if let Err(error) = applied {
                assert!(!note.is_read_by_all(), "{error}: {text:?}");
                assert_eq!(read(), text);
                continue;
            }
            let saved = note.saved("2026-05-09 14:30");
            let wanted = match claim {
                None => saved.replacen("'active'", "'retracted'", 1),
                Some(claim) => {
                    let start = saved.find("I prefer").unwrap();
                    let end = start + saved[start..].find("tea.").unwrap() + "tea.".len();
                    format!("{}{claim}{}", &saved[..start], &saved[end..])
                }
            };
            assert_eq!(read(), wanted, "{text:?}");
            done += 1;
        }
        assert!(done > 150, "{done}");
    }

    /// Obsidian and the index read this one, but the YAML parser that writes does not.
    #[test]
    fn a_fact_with_half_of_a_sign_is_superseded_and_updated() {
        let dir = TempDir::new().unwrap();
        let (ops, _) = own_fact(dir.path());
        let fact = "---\ntype: fact\nscope: user\na: \"\\ud83d\"\nTags: ['2024', project x]\n---\nCoffee claim.\n";
        let path = dir.path().join("facts/Half.md");
        let read = |path| std::fs::read_to_string(path).unwrap();
        for tags in [None, Some(vec!["new".to_string()])] {
            std::fs::write(&path, fact).unwrap();
            let hash = blake3::hash(fact.as_bytes()).to_hex().to_string();
            let claim = Some("Tea claim.");
            let update = |token: Option<&str>| {
                ops.memory_update(
                    "facts/Half.md",
                    &hash,
                    None,
                    claim,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    tags.clone(),
                    token.is_some(),
                    token,
                    false,
                )
                .unwrap()
            };
            update(update(None)["preview_token"].as_str());
            let changed = read(&path);
            let own_tags = "Tags: ['2024', project x]\n";
            assert!(changed.contains("a: \"\\ud83d\"\n"), "{changed}");
            assert!(changed.ends_with("Tea claim.\n"), "{changed}");
            assert!(!changed.contains("\ntags:"), "{changed}");
            assert_eq!(changed.contains(own_tags), tags.is_none(), "{changed}");
        }
        std::fs::write(&path, fact).unwrap();
        let hash = blake3::hash(fact.as_bytes()).to_hex().to_string();
        let supersede = |token: Option<&str>| {
            ops.memory_supersede(
                "facts/Half.md",
                &hash,
                "Replacement",
                "Coffee replacement claim",
                None,
                "user",
                None,
                "explicit",
                None,
                None,
                None,
                false,
                token.is_some(),
                token,
            )
            .unwrap()
        };
        supersede(supersede(None)["preview_token"].as_str());
        assert!(read(&path).contains("status: superseded\n"));
        assert!(dir.path().join("facts/Replacement.md").exists());
    }

    #[test]
    fn a_fact_that_cannot_be_changed_stays_and_gets_no_successor() {
        let dir = TempDir::new().unwrap();
        let (ops, _) = own_fact(dir.path());
        let fact = OWN_FACT.replace("status: active", "status: &s active\r\nstate: *s");
        std::fs::write(dir.path().join("facts/Tea.md"), &fact).unwrap();
        let hash = blake3::hash(fact.as_bytes()).to_hex().to_string();
        let supersede = |token: Option<&str>| {
            ops.memory_supersede(
                "facts/Tea.md",
                &hash,
                "Coffee",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                false,
                token.is_some(),
                token,
            )
        };
        for token in [None, Some("x:2026-05-09 14:30")] {
            let error = supersede(token).unwrap_err().to_string();
            assert!(error.contains("nothing was changed"), "{error}");
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("facts/Tea.md")).unwrap(),
            fact
        );
        assert!(!dir.path().join("facts/Coffee.md").exists());
    }

    #[test]
    fn the_title_and_the_claim_of_a_fact_are_changed_where_they_are() {
        for (body, title, claim, wanted) in [
            (
                "# A\n\nold\nclaim\n\nrest  \n",
                Some("B"),
                None,
                "# B\n\nold\nclaim\n\nrest  \n",
            ),
            (
                "# A\n\nold\nclaim\n\nrest  \n",
                None,
                Some("new"),
                "# A\n\nnew\n\nrest  \n",
            ),
            ("\n\n# A\r\nold", Some("B"), Some("new"), "\n\n# B\r\nnew"),
            ("old\n", Some("B"), Some("new"), "# B\n\nnew\n"),
            ("# A", None, Some("new"), "# A\n\nnew"),
            ("", Some("B"), Some("new"), "# B\n\nnew"),
            ("  \n", None, None, "  \n"),
        ] {
            assert_eq!(rebuild_fact_body(body, title, claim), wanted, "{body:?}");
        }
        for (body, wanted) in [
            ("a", "a\n\nx\n"),
            ("a\n", "a\n\nx\n"),
            ("a\r\n  \r\n", "a\r\n  \r\nx\r\n"),
            ("a\n\n\n", "a\n\n\nx\n"),
            ("", "x\n"),
            ("a x b", "a x b"),
        ] {
            assert_eq!(append_lifecycle_note(body, "x"), wanted, "{body:?}");
        }
    }

    #[test]
    fn memory_supersede_marks_old_fact_and_links_both_directions() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Old.md",
            "---\n\
             type: fact\n\
             title: Old\n\
             description: I prefer tea.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Old\n\
\n\
             I prefer tea.\n",
        );
        let ops = build_test_ops(temp_dir.path());
        let old_hash = ops.get_note("facts/Old.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();
        let preview = ops
            .memory_supersede(
                "facts/Old.md",
                &old_hash,
                "New",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                Some(vec!["beverage".to_string()]),
                false,
                false,
                None,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();

        let applied = ops
            .memory_supersede(
                "facts/Old.md",
                &old_hash,
                "New",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                Some(vec!["beverage".to_string()]),
                false,
                true,
                Some(&token),
            )
            .unwrap();

        assert_eq!(applied["new_path"], "facts/New.md");
        let old_stored = std::fs::read_to_string(temp_dir.path().join("facts/Old.md")).unwrap();
        assert!(old_stored.contains("status: superseded"));
        assert!(old_stored.contains("Superseded by [[New]]"));
        let new_stored = std::fs::read_to_string(temp_dir.path().join("facts/New.md")).unwrap();
        assert!(
            new_stored.contains("supersedes: '[[Old]]'")
                || new_stored.contains("supersedes: \"[[Old]]\"")
        );
        assert!(new_stored.contains("Supersedes [[Old]]"));

        let stale = ops
            .memory_supersede(
                "facts/Old.md",
                "stale-hash",
                "Newest",
                "I prefer espresso.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                false,
                false,
                None,
            )
            .unwrap_err();
        assert!(stale.to_string().contains("write conflict"));
    }

    #[test]
    fn memory_supersede_preview_token_survives_minute_boundary_and_rejects_mismatch() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Old.md",
            "---\n\
             type: fact\n\
             title: Old\n\
             description: I prefer tea.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             # Old\n\
\n\
             I prefer tea.\n",
        );
        let clock = TestClock::new("2026-07-10 10:59");
        let ops = build_test_ops_with_clock(temp_dir.path(), &clock);
        let old_hash = ops.get_note("facts/Old.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let preview = ops
            .memory_supersede(
                "facts/Old.md",
                &old_hash,
                "New",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                Some(vec!["beverage".to_string()]),
                false,
                false,
                None,
            )
            .unwrap();
        let token = preview["preview_token"].as_str().unwrap().to_string();
        let proposed_content = preview["proposed"]["content"].as_str().unwrap().to_string();
        assert!(proposed_content.contains("updated: 2026-07-10 10:59"));

        clock.set("2026-07-10 11:00");
        let changed = ops
            .memory_supersede(
                "facts/Old.md",
                &old_hash,
                "New",
                "I prefer espresso.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                Some(vec!["beverage".to_string()]),
                false,
                true,
                Some(&token),
            )
            .unwrap_err();
        assert!(
            changed
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let stale = ops
            .memory_supersede(
                "facts/Old.md",
                "stale-hash",
                "New",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                Some(vec!["beverage".to_string()]),
                false,
                true,
                Some(&token),
            )
            .unwrap_err();
        assert!(stale.to_string().contains("write conflict"));

        let tampered = format!("{token}x");
        let tamper_error = ops
            .memory_supersede(
                "facts/Old.md",
                &old_hash,
                "New",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                Some(vec!["beverage".to_string()]),
                false,
                true,
                Some(&tampered),
            )
            .unwrap_err();
        assert!(
            tamper_error
                .to_string()
                .contains("preview_token invalid or expired")
        );

        let applied = ops
            .memory_supersede(
                "facts/Old.md",
                &old_hash,
                "New",
                "I prefer coffee.",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                Some(vec!["beverage".to_string()]),
                false,
                true,
                Some(&token),
            )
            .unwrap();
        assert_eq!(applied["new_path"], "facts/New.md");
        let stored = std::fs::read_to_string(temp_dir.path().join("facts/New.md")).unwrap();
        assert_eq!(stored, proposed_content);
    }

    #[test]
    fn memory_delete_requires_confirmation_hash_and_rejects_examples() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Delete Me.md",
            "---\n\
             type: fact\n\
             description: Delete me.\n\
             scope: user\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Delete me.\n",
        );
        write_note(
            temp_dir.path(),
            "facts/examples/Seed.md",
            "---\n\
             type: fact\n\
             description: Example seed.\n\
             scope: user\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Example seed.\n",
        );
        let ops = build_test_ops(temp_dir.path());
        let hash = ops.get_note("facts/Delete Me.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();

        let not_confirmed = ops
            .memory_delete("facts/Delete Me.md", &hash, false)
            .unwrap_err();
        assert!(not_confirmed.to_string().contains("confirmation"));

        let stale = ops
            .memory_delete("facts/Delete Me.md", "stale-hash", true)
            .unwrap_err();
        assert!(stale.to_string().contains("write conflict"));

        let deleted = ops
            .memory_delete("facts/Delete Me.md", &hash, true)
            .unwrap();
        assert_eq!(deleted["deleted"], true);
        assert!(!temp_dir.path().join("facts/Delete Me.md").exists());

        let example_hash = ops.get_note("facts/examples/Seed.md").unwrap()["hash"]
            .as_str()
            .unwrap()
            .to_string();
        let example_err = ops
            .memory_delete("facts/examples/Seed.md", &example_hash, true)
            .unwrap_err();
        assert!(example_err.to_string().contains("example facts"));
    }

    #[test]
    fn query_sql_returns_rows() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Inbox/Query Me.md",
            "---\ntype: note\n---\nBody",
        );
        let ops = build_test_ops(temp_dir.path());

        let result = ops
            .query_sql("SELECT path, title FROM v_notes ORDER BY path")
            .unwrap();
        assert_eq!(result["columns"], json!(["path", "title"]));
        assert_eq!(result["row_count"], 1);
    }

    #[test]
    fn time_query_filters_by_created_field() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Journal/May Note.md",
            "---\ntype: note\ncreated: 2020-05-15\n---\nSpring planning",
        );
        write_note(
            temp_dir.path(),
            "Journal/June Note.md",
            "---\ntype: note\ncreated: 2020-06-15\n---\nSummer planning",
        );
        let ops = build_test_ops(temp_dir.path());

        let result = ops
            .time_query("May 2020", Some("created"), None, None)
            .unwrap();
        assert_eq!(result["date_field"], "created");
        assert_eq!(result["match_count"], 1);
        let notes = result["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["path"], "Journal/May Note.md");
        assert_eq!(notes[0]["source"], "note");

        // A whole-year range captures both notes.
        let year = ops.time_query("2020", Some("created"), None, None).unwrap();
        assert_eq!(year["match_count"], 2);
    }

    #[test]
    fn time_query_combines_with_keyword() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Journal/Launch.md",
            "---\ntype: note\ncreated: 2020-05-10\n---\nLaunch timeline discussion",
        );
        write_note(
            temp_dir.path(),
            "Journal/Groceries.md",
            "---\ntype: note\ncreated: 2020-05-11\n---\nBuy milk and eggs",
        );
        let ops = build_test_ops(temp_dir.path());

        let result = ops
            .time_query("May 2020", Some("created"), Some("launch"), None)
            .unwrap();
        let notes = result["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["path"], "Journal/Launch.md");
    }

    #[test]
    fn time_query_includes_periodic_notes_by_period() {
        let temp_dir = TempDir::new().unwrap();
        // Daily note with a period-parseable filename but no `created` field.
        write_note(
            temp_dir.path(),
            "2020-05-10.md",
            "---\ntype: daily\n---\nDaily log entry",
        );
        let ops = build_test_ops(temp_dir.path());

        let result = ops
            .time_query("May 2020", Some("created"), None, None)
            .unwrap();
        let notes = result["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["path"], "2020-05-10.md");
        assert_eq!(notes[0]["source"], "periodic");
        assert_eq!(notes[0]["period_kind"], "daily");
    }

    #[test]
    fn time_query_rejects_bad_date_field() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());
        let err = ops
            .time_query("last week", Some("bogus"), None, None)
            .unwrap_err();
        assert!(err.to_string().contains("invalid date_field"));
    }

    #[test]
    fn time_query_rejects_unparseable_expression() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());
        assert!(ops.time_query("not a time zzz", None, None, None).is_err());
    }

    #[test]
    fn related_notes_ranks_by_link_graph() {
        let temp_dir = TempDir::new().unwrap();
        // Hub links to two spokes; Spoke A links back to Hub; Cousin shares the
        // Spoke A neighbour with Hub (bibliographic coupling).
        write_note(
            temp_dir.path(),
            "Hub.md",
            "---\ntype: note\n---\nSee [[Spoke A]] and [[Spoke B]].",
        );
        write_note(
            temp_dir.path(),
            "Spoke A.md",
            "---\ntype: note\n---\nBack to [[Hub]].",
        );
        write_note(temp_dir.path(), "Spoke B.md", "---\ntype: note\n---\nLeaf.");
        write_note(
            temp_dir.path(),
            "Cousin.md",
            "---\ntype: note\n---\nAlso mentions [[Spoke A]].",
        );
        let ops = build_test_ops(temp_dir.path());

        let result = ops.related_notes("Hub.md", 10).unwrap();
        assert_eq!(result["path"], "Hub.md");
        assert_eq!(result["embeddings_used"], false);
        let related = result["related"].as_array().unwrap();
        let paths: Vec<&str> = related
            .iter()
            .map(|r| r["path"].as_str().unwrap())
            .collect();
        // Directly-linked spokes outrank the coupling-only cousin.
        assert_eq!(paths, vec!["Spoke A.md", "Spoke B.md", "Cousin.md"]);

        let cousin = related.iter().find(|r| r["path"] == "Cousin.md").unwrap();
        assert_eq!(cousin["directly_linked"], false);
        assert_eq!(cousin["shared_neighbors"], 1);
        assert_eq!(cousin["embedding_similarity"], Value::Null);

        let spoke_a = related.iter().find(|r| r["path"] == "Spoke A.md").unwrap();
        assert_eq!(spoke_a["directly_linked"], true);
    }

    #[test]
    fn related_notes_respects_limit_and_excludes_self() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "A.md",
            "---\ntype: note\n---\n[[B]] [[C]] [[D]]",
        );
        write_note(temp_dir.path(), "B.md", "---\ntype: note\n---\nb");
        write_note(temp_dir.path(), "C.md", "---\ntype: note\n---\nc");
        write_note(temp_dir.path(), "D.md", "---\ntype: note\n---\nd");
        let ops = build_test_ops(temp_dir.path());

        let result = ops.related_notes("A.md", 2).unwrap();
        let related = result["related"].as_array().unwrap();
        assert_eq!(related.len(), 2);
        assert!(related.iter().all(|r| r["path"] != "A.md"));
    }

    #[test]
    fn related_notes_errors_for_missing_note() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());
        assert!(ops.related_notes("Nope.md", 10).is_err());
    }

    #[test]
    fn parse_search_query_extracts_filter_tokens() {
        let (text, filters) = parse_search_query(
            "renewal risks customer:Acme audience:internal tag:renewal path:Meetings/",
        );
        assert_eq!(text, "renewal risks");
        assert!(
            matches!(filters.fields.get("customers"), Some(FieldFilter::One(v)) if v == "[[Acme]]")
        );
        assert!(
            matches!(filters.fields.get("audience"), Some(FieldFilter::One(v)) if v == "internal")
        );
        assert_eq!(filters.tags, vec!["renewal".to_string()]);
        assert_eq!(filters.path_prefix.as_deref(), Some("Meetings/"));

        // Quoted values keep spaces; repeated keys OR together.
        let (text, filters) = parse_search_query(r#"pricing customer:"Acme Corp" customer:Globex"#);
        assert_eq!(text, "pricing");
        assert!(matches!(
            filters.fields.get("customers"),
            Some(FieldFilter::Any(v)) if v == &vec!["[[Acme Corp]]".to_string(), "[[Globex]]".to_string()]
        ));

        // Times and URLs stay text; token-free queries parse to empty filters.
        let (text, filters) = parse_search_query("standup at 12:30 https://example.com/x");
        assert_eq!(text, "standup at 12:30 https://example.com/x");
        assert!(filters.is_empty());
    }

    #[test]
    fn vault_search_filters_scope_results_by_metadata() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Meetings/2026/07/acme.md",
            "---\nkind: meeting\ncustomers:\n  - \"[[Acme]]\"\ntags: [renewal]\n---\n# Acme sync\n\nRenewal risks were discussed.",
        );
        write_note(
            temp_dir.path(),
            "Meetings/2026/07/globex.md",
            "---\nkind: meeting\ncustomers:\n  - \"[[Globex]]\"\n---\n# Globex sync\n\nRenewal timeline was discussed.",
        );
        write_note(
            temp_dir.path(),
            "Inbox/scratch.md",
            "# Scratch\n\nLoose renewal thoughts.",
        );
        let ops = build_test_ops(temp_dir.path());

        let paths_for = |filters: serde_json::Value| -> Vec<String> {
            let filters: SearchFilters = serde_json::from_value(filters).unwrap();
            let hits = ops
                .vault_search("renewal", Some(10), Some(&filters))
                .unwrap();
            let mut paths = hits
                .as_array()
                .unwrap()
                .iter()
                .map(|hit| hit["path"].as_str().unwrap().to_string())
                .collect::<Vec<_>>();
            paths.sort();
            paths
        };

        // Exact list membership scopes the hybrid/lexical search.
        assert_eq!(
            paths_for(json!({"fields": {"customers": "[[Acme]]"}})),
            vec!["Meetings/2026/07/acme.md"]
        );

        // An array value is OR within the key.
        assert_eq!(
            paths_for(json!({"fields": {"customers": ["[[Acme]]", "[[Globex]]"]}})),
            vec!["Meetings/2026/07/acme.md", "Meetings/2026/07/globex.md"]
        );

        // Multiple filter kinds AND together.
        assert_eq!(
            paths_for(json!({"path_prefix": "Meetings/"})),
            vec!["Meetings/2026/07/acme.md", "Meetings/2026/07/globex.md"]
        );
        assert_eq!(
            paths_for(json!({"tags": ["renewal"]})),
            vec!["Meetings/2026/07/acme.md"]
        );
        assert_eq!(
            paths_for(json!({"fields": {"customers": "[[Globex]]"}, "path_prefix": "Meetings/"})),
            vec!["Meetings/2026/07/globex.md"]
        );

        // A filter matching nothing yields empty results, not an error.
        assert_eq!(
            paths_for(json!({"fields": {"customers": "[[Nobody]]"}})),
            Vec::<String>::new()
        );

        // Empty filters behave exactly like no filters.
        let unfiltered = ops.vault_search("renewal", Some(10), None).unwrap();
        assert_eq!(
            paths_for(json!({})).len(),
            unfiltered.as_array().unwrap().len()
        );
        assert_eq!(unfiltered.as_array().unwrap().len(), 3);
    }

    #[test]
    fn list_notes_filters_by_list_field_membership_and_kind() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Meetings/2026/07/acme-globex.md",
            "---\nkind: meeting\ncustomers:\n  - \"[[Acme]]\"\n  - \"[[Globex]]\"\n---\n# Sync",
        );
        write_note(
            temp_dir.path(),
            "Meetings/2026/07/acmecorp.md",
            "---\nkind: meeting\ncustomers:\n  - \"[[AcmeCorp]]\"\n---\n# Other",
        );
        write_note(
            temp_dir.path(),
            "Inbox/scratch.md",
            "---\nkind: note\n---\n# Scratch",
        );
        let ops = build_test_ops(temp_dir.path());

        // `kind` satisfies the type filter (not just legacy `type`).
        let meetings = ops.list_notes(Some("meeting"), None, None).unwrap();
        assert_eq!(meetings.as_array().unwrap().len(), 2);

        // Exact list membership: matches the multi-customer meeting, and
        // "[[Acme]]" must not substring-match "[[AcmeCorp]]".
        let mut fields = HashMap::new();
        fields.insert("customers".to_string(), "[[Acme]]".to_string());
        let results = ops
            .list_notes(Some("meeting"), Some(&fields), None)
            .unwrap();
        let results = results.as_array().unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["path"], "Meetings/2026/07/acme-globex.md");
        assert_eq!(results[0]["type"], "meeting");
    }

    #[test]
    fn list_tasks_filters_by_inherited_note_fields() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Meetings/2026/07/acme-sync.md",
            "---\nkind: meeting\ncustomers:\n  - \"[[Acme]]\"\n---\n# Sync\n\n- [ ] send proposal [due:: 2026-07-24]\n- [ ] side quest [customers:: [[Solo]]]\n",
        );
        write_note(
            temp_dir.path(),
            "Inbox/scratch.md",
            "---\nkind: note\n---\n# Scratch\n\n- [ ] unrelated task\n",
        );
        let ops = build_test_ops(temp_dir.path());

        let mut fields = HashMap::new();
        fields.insert("customers".to_string(), "[[Acme]]".to_string());
        let results = ops.list_tasks(None, Some(&fields)).unwrap();
        let results = results.as_array().unwrap();

        // The task inherits the note's customers; the sibling task's
        // task-level customers override excludes it from Acme results.
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["text"], "send proposal");
        assert_eq!(results[0]["due"], "2026-07-24");
        assert_eq!(results[0]["fields"]["customers"], json!(["[[Acme]]"]));
        assert_eq!(results[0]["fields"]["due"], json!(["2026-07-24"]));

        // The override task is still findable under its own customer.
        let mut solo = HashMap::new();
        solo.insert("customers".to_string(), "[[Solo]]".to_string());
        let solo_results = ops.list_tasks(None, Some(&solo)).unwrap();
        let solo_results = solo_results.as_array().unwrap();
        assert_eq!(solo_results.len(), 1);
        assert_eq!(solo_results[0]["text"], "side quest");
    }

    #[test]
    fn list_notes_filters_by_type() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Customers/Acme.md",
            "---\ntype: customer\ncustomer: Acme\nstate: Active\n---\n# Acme",
        );
        write_note(
            temp_dir.path(),
            "Inbox/Scratch.md",
            "---\ntype: note\n---\n# Scratch",
        );
        let ops = build_test_ops(temp_dir.path());

        let results = ops.list_notes(Some("customer"), None, None).unwrap();
        let results = results.as_array().unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["path"], "Customers/Acme.md");
    }

    #[test]
    fn vault_stats_summarises_structure() {
        let temp_dir = TempDir::new().unwrap();
        // Hub links to Spoke; Spoke is linked-to; Lonely has no links at all.
        write_note(
            temp_dir.path(),
            "Notes/Hub.md",
            "---\ntype: note\ntags: [project, active]\n---\nSee [[Spoke]] for details.",
        );
        write_note(
            temp_dir.path(),
            "Notes/Spoke.md",
            "---\ntype: note\ntags: [project]\n---\nSpoke body.",
        );
        write_note(
            temp_dir.path(),
            "Notes/Lonely.md",
            "---\ntype: note\ntags: [archive]\n---\nNo links here.",
        );
        let ops = build_test_ops(temp_dir.path());

        let stats = ops.vault_stats(None).unwrap();

        let totals = &stats["totals"];
        assert_eq!(totals["notes"], 3);
        assert_eq!(totals["tags"], 3); // project, active, archive
        assert_eq!(totals["links"], 1); // Hub -> Spoke (resolved)
        assert_eq!(totals["orphans"], 1); // Lonely only

        // project is the most-used tag (Hub + Spoke).
        let tags = stats["tags"].as_array().unwrap();
        assert_eq!(tags[0]["tag"], "project");
        assert_eq!(tags[0]["note_count"], 2);

        // Spoke is the sole backlink target.
        let backlinks = stats["backlinks"].as_array().unwrap();
        assert_eq!(backlinks.len(), 1);
        assert_eq!(backlinks[0]["path"], "Notes/Spoke.md");
        assert_eq!(backlinks[0]["backlink_count"], 1);

        // Lonely is the only orphan; Hub (outgoing) and Spoke (incoming) are not.
        let orphans = stats["orphans"].as_array().unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0]["path"], "Notes/Lonely.md");
    }

    #[test]
    fn a_note_whose_links_nobody_knows_is_told_as_such() {
        let dir = TempDir::new().unwrap();
        let many = "\n".repeat((1 << 22) + 1);
        // The save pipeline takes away the empty lines at the end.
        let large = format!("[[Small]] #tag{many}");
        write_note_verbatim(dir.path(), "Large.md", &large);
        write_note(dir.path(), "Small.md", "text");
        let ops = build_test_ops(dir.path());

        let stats = ops.vault_stats(None).unwrap();
        let unknown = stats["unknown"].as_array().unwrap();
        assert_eq!(stats["totals"]["unknown"], 1);
        assert_eq!(unknown[0]["path"], "Large.md");
        let reason = "the note has too many lines to be parsed";
        assert_eq!(unknown[0]["reason"], reason);
        // It is not one without links.
        assert_eq!(stats["totals"]["orphans"], 1);
        assert_eq!(stats["orphans"][0]["path"], "Small.md");

        let related = ops.related_notes("Large.md", 5).unwrap();
        assert_eq!(related["links_unknown"], reason);
        assert_eq!(related["unknown_notes"], 0);
        let related = ops.related_notes("Small.md", 5).unwrap();
        assert_eq!(related["links_unknown"], Value::Null);
        assert_eq!(related["unknown_notes"], 1);
    }

    #[test]
    fn inbox_add_refuses_a_folder_where_no_notes_belong() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        for folder in ["../other", ".git", ".notesmith/scripts"] {
            let mut config = vault_config();
            config.capture.folder = folder.to_string();
            let ops = build_test_ops_with_vault_config(&root, config);
            let error = ops.inbox_add("text", None).unwrap_err().to_string();
            assert!(error.contains("Invalid path"), "{folder}: {error}");
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn inbox_add_keeps_earlier_notes_of_the_same_name() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());
        let texts: Vec<_> = (0..5).map(|number| format!("text {number}")).collect();
        let kept: Vec<_> = texts
            .iter()
            .map(|text| ops.inbox_add(text, Some("Same")).unwrap())
            .collect::<Vec<_>>()
            .iter()
            .map(|created| {
                let path = created["path"].as_str().unwrap();
                std::fs::read_to_string(temp_dir.path().join(path)).unwrap()
            })
            .collect();
        assert_eq!(kept, texts);
    }

    #[test]
    fn inbox_add_writes_capture_note() {
        let temp_dir = TempDir::new().unwrap();
        let ops = build_test_ops(temp_dir.path());

        let created = ops
            .inbox_add("Captured thought", Some("Quick Note"))
            .unwrap();
        let path = created["path"].as_str().unwrap();
        assert!(path.starts_with("Inbox/"));
        assert!(path.ends_with("Quick Note.md"));
        let stored = std::fs::read_to_string(temp_dir.path().join(path)).unwrap();
        assert_eq!(stored, "Captured thought");
    }

    /// A note whose human-owned bytes are deliberately hostile to a whole-note
    /// rewrite: trailing spaces, a tab, an unterminated HTML comment, a CRLF
    /// marker line, and an `updated:` stamp that must not be refreshed.
    const MANAGED_SECTION_NOTE: &str = concat!(
        "---\ntitle: Daily\nupdated: 2026-09-01 08:00\n---\n\n",
        "## Focus\nHuman focus text with trailing spaces.   \n",
        "\tIndented human note with a trailing tab.\t\n",
        "<!-- an incomplete comment\n\n",
        "<!-- notesmith:section:begin briefing/meetings -->\n",
        "- stale meeting\n",
        "<!-- notesmith:section:end briefing/meetings -->\r\n\n",
        "<!-- notesmith:section:begin briefing/tasks -->\n",
        "- stale task\n",
        "<!-- notesmith:section:end briefing/tasks -->\n",
    );

    /// Write bytes exactly as given — unlike `write_note`, which runs the save
    /// pipeline and would strip the very whitespace these tests are about.
    fn write_note_verbatim(root: &Path, path: &str, content: &str) {
        let engine = NativeVaultEngine;
        engine
            .write(root, &VaultPath::new(path.to_string()), None, content)
            .unwrap();
    }

    #[test]
    fn update_managed_section_preserves_every_byte_outside_the_markers() {
        let temp_dir = TempDir::new().unwrap();
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", MANAGED_SECTION_NOTE);
        let ops = build_test_ops(temp_dir.path());

        let result = ops
            .update_managed_section(
                "Daily/Today.md",
                "briefing/meetings",
                "- 09:30 standup",
                true,
                None,
            )
            .unwrap();
        assert_eq!(result["appended"], json!(false));
        assert_eq!(result["changed"], json!(true));

        let stored = std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap();
        let cut = |note: &str| {
            let begin = note
                .find("<!-- notesmith:section:begin briefing/meetings -->")
                .unwrap();
            let end = note
                .find("<!-- notesmith:section:end briefing/meetings -->")
                .unwrap();
            (note[..begin].to_string(), note[end..].to_string())
        };
        assert_eq!(cut(&stored), cut(MANAGED_SECTION_NOTE));
        assert!(stored.contains("- 09:30 standup\n"));
        assert!(!stored.contains("- stale meeting"));
    }

    #[test]
    fn update_managed_section_never_restamps_updated_frontmatter() {
        // The deliberate product decision: "outside the markers is inviolable"
        // includes the frontmatter, so the save pipeline is not run here.
        let temp_dir = TempDir::new().unwrap();
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", MANAGED_SECTION_NOTE);
        let ops = build_test_ops(temp_dir.path());

        ops.update_managed_section("Daily/Today.md", "briefing/tasks", "- do it", true, None)
            .unwrap();

        let stored = std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap();
        let frontmatter_end = "---\ntitle: Daily\nupdated: 2026-09-01 08:00\n---\n";
        assert!(stored.starts_with(frontmatter_end), "frontmatter changed");
    }

    #[test]
    fn update_managed_section_appends_when_the_pair_is_missing() {
        let temp_dir = TempDir::new().unwrap();
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", MANAGED_SECTION_NOTE);
        let ops = build_test_ops(temp_dir.path());

        let result = ops
            .update_managed_section(
                "Daily/Today.md",
                "briefing/email",
                "- inbox zero",
                true,
                None,
            )
            .unwrap();
        assert_eq!(result["appended"], json!(true));

        let stored = std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap();
        assert_eq!(
            stored,
            format!(
                "{MANAGED_SECTION_NOTE}\n\
                 <!-- notesmith:section:begin briefing/email -->\n\
                 - inbox zero\n\
                 <!-- notesmith:section:end briefing/email -->\n"
            )
        );
    }

    #[test]
    fn update_managed_section_rejects_a_missing_pair_without_append() {
        let temp_dir = TempDir::new().unwrap();
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", MANAGED_SECTION_NOTE);
        let ops = build_test_ops(temp_dir.path());

        let error = ops
            .update_managed_section("Daily/Today.md", "briefing/email", "x", false, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("section_not_found"), "{error}");

        let stored = std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap();
        assert_eq!(stored, MANAGED_SECTION_NOTE);
    }

    #[test]
    fn update_managed_section_rejects_malformed_layouts_without_writing() {
        let temp_dir = TempDir::new().unwrap();
        let broken = concat!(
            "Body\n",
            "<!-- notesmith:section:begin s -->\n",
            "a\n",
            "<!-- notesmith:section:begin s -->\n",
            "b\n",
            "<!-- notesmith:section:end s -->\n",
        );
        write_note_verbatim(temp_dir.path(), "Daily/Broken.md", broken);
        let ops = build_test_ops(temp_dir.path());

        let error = ops
            .update_managed_section("Daily/Broken.md", "s", "x", true, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("duplicate_begin_marker"), "{error}");
        assert_eq!(
            std::fs::read_to_string(temp_dir.path().join("Daily/Broken.md")).unwrap(),
            broken
        );
    }

    #[test]
    fn update_managed_section_is_idempotent() {
        let temp_dir = TempDir::new().unwrap();
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", MANAGED_SECTION_NOTE);
        let ops = build_test_ops(temp_dir.path());

        ops.update_managed_section("Daily/Today.md", "briefing/tasks", "- one", true, None)
            .unwrap();
        let first = std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap();

        let second_result = ops
            .update_managed_section("Daily/Today.md", "briefing/tasks", "- one", true, None)
            .unwrap();
        let second = std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap();

        assert_eq!(first, second);
        assert_eq!(second_result["changed"], json!(false));
    }

    #[test]
    fn update_managed_section_cannot_touch_another_section() {
        let temp_dir = TempDir::new().unwrap();
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", MANAGED_SECTION_NOTE);
        let ops = build_test_ops(temp_dir.path());

        ops.update_managed_section("Daily/Today.md", "briefing/meetings", "- new", true, None)
            .unwrap();

        let stored = std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap();
        let tail = |note: &str| {
            let start = note
                .find("<!-- notesmith:section:begin briefing/tasks -->")
                .unwrap();
            note[start..].to_string()
        };
        assert_eq!(tail(&stored), tail(MANAGED_SECTION_NOTE));
    }

    #[test]
    fn update_managed_section_reports_a_conflict_for_a_stale_hash() {
        let temp_dir = TempDir::new().unwrap();
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", MANAGED_SECTION_NOTE);
        let ops = build_test_ops(temp_dir.path());
        let stale_hash = blake3::hash(MANAGED_SECTION_NOTE.as_bytes())
            .to_hex()
            .to_string();

        // Simulate a concurrent human edit landing after the caller read.
        let edited = MANAGED_SECTION_NOTE.replace("## Focus", "## Focus (edited by a human)");
        write_note_verbatim(temp_dir.path(), "Daily/Today.md", &edited);

        let error = ops
            .update_managed_section(
                "Daily/Today.md",
                "briefing/meetings",
                "- new",
                true,
                Some(&stale_hash),
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("write conflict"), "{error}");
        assert_eq!(
            std::fs::read_to_string(temp_dir.path().join("Daily/Today.md")).unwrap(),
            edited
        );
    }

    #[test]
    fn read_only_allows_reads() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "facts/Readable.md",
            "---\ntype: fact\ndescription: Visible fact.\nscope: user\nstatus: active\ntags: [fact]\n---\nVisible fact.",
        );
        let ops = ReadOnlyOps::new(build_test_ops(temp_dir.path()));

        let fetched = ops.get_note("facts/Readable.md").unwrap();
        assert!(fetched["content"].as_str().unwrap().contains("Visible"));
        assert!(ops.list_notes(None, None, None).is_ok());
        assert!(ops.search_notes("Visible", None).is_ok());
        assert!(ops.memory_recall("Visible", None, Some(5)).is_ok());
        assert!(ops.memory_list(None, None, Some(5)).is_ok());
    }

    #[test]
    fn read_only_blocks_every_write() {
        let temp_dir = TempDir::new().unwrap();
        write_note(
            temp_dir.path(),
            "Inbox/Existing.md",
            "---\ntype: note\n---\nBody",
        );
        let ops = ReadOnlyOps::new(build_test_ops(temp_dir.path()));

        assert!(ops.create_note("New", None, None, None).is_err());
        assert!(
            ops.update_note("Inbox/Existing.md", "changed", None)
                .is_err()
        );
        assert!(
            ops.update_managed_section("Inbox/Existing.md", "briefing/tasks", "x", true, None)
                .is_err()
        );
        assert!(ops.append_to_note("Inbox/Existing.md", "more").is_err());
        assert!(ops.archive_note("Inbox/Existing.md").is_err());
        assert!(
            ops.update_task_status("Inbox/Existing.md", "deadbeef", "done")
                .is_err()
        );
        assert!(ops.inbox_add("nope", None).is_err());
        assert!(ops.create_daily_note(None).is_err());
        assert!(ops.create_from_template("generic-note", None).is_err());
        assert!(
            ops.memory_save(
                "Fact",
                "Claim",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                None,
                false,
                false,
                None
            )
            .is_err()
        );
        assert!(
            ops.memory_update(
                "facts/Missing.md",
                "hash",
                None,
                None,
                Some("description"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                None,
                false
            )
            .is_err()
        );
        assert!(
            ops.memory_supersede(
                "facts/Missing.md",
                "hash",
                "New",
                "Claim",
                None,
                "user",
                None,
                "explicit",
                Some("User statement"),
                None,
                None,
                false,
                false,
                None
            )
            .is_err()
        );
        assert!(ops.memory_delete("facts/Missing.md", "hash", true).is_err());

        // The blocked writes must not have touched the filesystem.
        let stored = std::fs::read_to_string(temp_dir.path().join("Inbox/Existing.md")).unwrap();
        assert!(stored.contains("Body"));
        assert!(!stored.contains("changed"));
        assert!(!stored.contains("more"));
    }

    #[test]
    fn read_only_error_names_the_operation() {
        let temp_dir = TempDir::new().unwrap();
        let ops = ReadOnlyOps::new(build_test_ops(temp_dir.path()));
        let err = ops.create_note("X", None, None, None).unwrap_err();
        assert!(err.to_string().contains("create_note"));
        assert!(err.to_string().contains("read-only"));
    }

    #[test]
    fn malformed_frontmatter_does_not_panic() {
        let temp_dir = TempDir::new().unwrap();
        // Broken YAML frontmatter (mapping value where a scalar is expected).
        write_note(
            temp_dir.path(),
            "Inbox/Broken.md",
            "---\nslack: slack: slack://x\n---\nBody text",
        );
        write_note(
            temp_dir.path(),
            "Inbox/Good.md",
            "---\ntype: note\n---\nGood body",
        );
        let ops = build_test_ops(temp_dir.path());

        // Listing tolerates the malformed note and still returns the good one.
        let results = ops.list_notes(None, None, None).unwrap();
        let paths: Vec<&str> = results
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["path"].as_str().unwrap())
            .collect();
        assert!(paths.contains(&"Inbox/Good.md"));

        // Reading the broken note degrades gracefully rather than panicking.
        let fetched = ops.get_note("Inbox/Broken.md").unwrap();
        assert!(fetched["content"].as_str().unwrap().contains("Body text"));

        // Fact-memory listing skips malformed fact candidates without panicking.
        write_note(
            temp_dir.path(),
            "facts/Broken Fact.md",
            "---\ntype: fact:\nstatus: active\n---\nBroken fact body",
        );
        let ops = build_test_ops(temp_dir.path());
        let memory = ops.memory_list(None, None, Some(10)).unwrap();
        assert!(memory["facts"].as_array().unwrap().is_empty());
    }

    /// Build `LocalOps` with an on-disk cache and a populated `embeddings.db`,
    /// so that `hybrid_search()` *could* construct a hybrid searcher. The embed
    /// flag is the only thing gating it. Data dir is overridden to `data_root`
    /// so `embeddings_db_path` resolves under the temp dir.
    fn build_gated_ops(
        root: &Path,
        cache_dir: &Path,
        vault: &str,
        embed_enabled: bool,
    ) -> LocalOps {
        let engine = NativeVaultEngine;
        let notes = engine.scan(root).unwrap();

        // On-disk cache is required for the hybrid path (it ATTACHes the cache
        // for metadata filters; an in-memory cache short-circuits to lexical).
        let cache = VaultCache::open(&cache_dir.join("cache.db")).unwrap();
        cache
            .reindex_with_periodic(vault, &notes, &vault_config().periodic)
            .unwrap();
        let search_index = SearchIndex::open_in_memory().unwrap();
        search_index.reindex(vault, &notes).unwrap();

        let mut config = vault_config();
        config.name = vault.to_string();
        config.embed.enabled = embed_enabled;

        LocalOps::new(
            vault.to_string(),
            root.to_path_buf(),
            cache,
            search_index,
            config,
        )
    }

    /// The per-vault `[embed] enabled` flag gates the query-time hybrid path
    /// (ADR 0018 §9.1): a disabled vault is lexical-only even with a populated
    /// `embeddings.db` on disk; enabling it lets the hybrid searcher be built.
    #[test]
    fn hybrid_search_gated_by_embed_enabled_flag() {
        let _env_guard = data_home_env_lock();
        let vault_name = "ops-embed-gate";
        let data_root = TempDir::new().unwrap();
        // SAFETY: env override for a single, self-contained test path. Other
        // tests use disabled vaults and never resolve embeddings_db_path.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", data_root.path());
        }

        let vault = TempDir::new().unwrap();
        write_note(
            vault.path(),
            "Inbox/Semantic.md",
            "---\ntype: note\n---\nSemantic content worth embedding",
        );

        // Populate a real embeddings.db with the same (hash) embedder the
        // query path uses, so a hybrid searcher would open cleanly.
        let db_path = notesmith_embed::embeddings_db_path(vault_name).unwrap();
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        {
            let store = notesmith_embed::EmbeddingStore::open(&db_path).unwrap();
            let embedder = notesmith_embed::HashEmbedder::default();
            let worker = notesmith_embed::EmbedWorker::new(
                vault_name.to_string(),
                vault.path().to_path_buf(),
                &store,
                &embedder,
            );
            worker.run().unwrap();
        }

        let cache_disabled = TempDir::new().unwrap();
        let disabled = build_gated_ops(vault.path(), cache_disabled.path(), vault_name, false);
        assert!(
            disabled.hybrid_search().is_none(),
            "disabled vault must stay lexical-only despite embeddings.db"
        );

        let cache_enabled = TempDir::new().unwrap();
        let enabled = build_gated_ops(vault.path(), cache_enabled.path(), vault_name, true);
        assert!(
            enabled.hybrid_search().is_some(),
            "enabled vault with embeddings.db must use the hybrid searcher"
        );

        // SAFETY: paired with the set_var above.
        unsafe {
            std::env::remove_var("XDG_DATA_HOME");
        }
    }

    #[test]
    fn memory_recall_uses_hybrid_search_when_embeddings_are_available() {
        let _env_guard = data_home_env_lock();
        let vault_name = "ops-memory-recall-hybrid";
        let data_root = TempDir::new().unwrap();
        unsafe {
            std::env::set_var("XDG_DATA_HOME", data_root.path());
        }

        let vault = TempDir::new().unwrap();
        write_note(
            vault.path(),
            "facts/Coffee.md",
            "---\n\
             type: fact\n\
             description: Prefer coffee before launch reviews.\n\
             scope: user\n\
             certainty: explicit\n\
             source: User statement\n\
             status: active\n\
             tags: [fact]\n\
             ---\n\
             Prefer coffee before launch reviews.\n",
        );

        let db_path = notesmith_embed::embeddings_db_path(vault_name).unwrap();
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        {
            let store = notesmith_embed::EmbeddingStore::open(&db_path).unwrap();
            let embedder = notesmith_embed::HashEmbedder::default();
            let worker = notesmith_embed::EmbedWorker::new(
                vault_name.to_string(),
                vault.path().to_path_buf(),
                &store,
                &embedder,
            );
            worker.run().unwrap();
        }

        let cache_enabled = TempDir::new().unwrap();
        let ops = build_gated_ops(vault.path(), cache_enabled.path(), vault_name, true);
        let result = ops.memory_recall("coffee", None, Some(5)).unwrap();
        assert_eq!(result["embeddings_used"], true);
        let fact = &result["facts"].as_array().unwrap()[0];
        assert_eq!(fact["path"], "facts/Coffee.md");
        assert!(fact["semantic_rank"].as_u64().is_some());

        unsafe {
            std::env::remove_var("XDG_DATA_HOME");
        }
    }
}
