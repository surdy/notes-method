//! A vault in memory, and how much work SQLite has with it.
#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use notesmith_config::VaultConfig;
use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_ops::LocalOps;
use notesmith_templates::TemplateEngine;
use notesmith_vault::parse_note;

pub const VAULT: &str = "work";

pub struct Vault {
    pub cache: Arc<VaultCache>,
    pub ops: LocalOps,
    _root: tempfile::TempDir,
}

pub fn note(path: &str, text: &str) -> Note {
    parse_note(&VaultName::new(VAULT), &VaultPath::new(path), text)
}

pub fn vault(notes: &[Note]) -> Vault {
    let cache = Arc::new(VaultCache::open_in_memory().unwrap());
    cache.reindex(VAULT, notes).unwrap();
    let root = tempfile::tempdir().unwrap();
    let ops = LocalOps::from_shared(
        VAULT.to_string(),
        root.path().to_path_buf(),
        Arc::clone(&cache),
        Arc::new(SearchIndex::open_in_memory().unwrap()),
        Arc::new(TemplateEngine::new(root.path().to_path_buf(), None)),
        VaultConfig::default(),
        LocalOps::new_preview_signing_key(),
    );
    Vault {
        cache,
        ops,
        _root: root,
    }
}

/// Runs a query without `Ops::query_sql`, which ends the count of [`work`].
pub fn read_all(cache: &VaultCache, sql: &str) {
    let conn = cache.connection();
    let mut statement = conn.prepare(sql).unwrap();
    let mut rows = statement.query([]).unwrap();
    while rows.next().unwrap().is_some() {}
}

/// The work of SQLite for `run`, in tens of its steps.
pub fn work(cache: &VaultCache, run: impl FnOnce()) -> u64 {
    let count = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&count);
    cache.connection().progress_handler(
        10,
        Some(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            false
        }),
    );
    run();
    cache.connection().progress_handler(0, None::<fn() -> bool>);
    let work = count.load(Ordering::Relaxed);
    assert!(work > 0, "nothing was counted");
    work
}
