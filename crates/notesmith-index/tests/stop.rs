//! In a file of its own, because it stops everything in the process.

use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::{SearchIndex, VaultCache, WaitBudget, stop_indexing};

#[test]
fn indexing_stops_and_leaves_the_indexes_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let note = |path: &str| -> Note {
        notesmith_vault::parse_note(&VaultName::new("v"), &VaultPath::new(path), "word")
    };
    let cache = VaultCache::open(&dir.path().join("cache.sqlite")).unwrap();
    let search = SearchIndex::open(&dir.path().join("search")).unwrap();
    cache.reindex("v", &[note("old.md")]).unwrap();
    search.reindex("v", &[note("old.md")]).unwrap();

    stop_indexing();
    let new = [note("new.md")];
    let removed = ["old.md".to_string()];
    let periodic = Default::default();
    let mut budget = WaitBudget::default();
    cache.reindex("v", &new).unwrap_err();
    cache
        .first_reindex("v", &new, &periodic, &mut budget, &|| Ok(()))
        .unwrap_err();
    cache.apply("v", &removed, &[], &periodic).unwrap_err();
    cache.apply("v", &[], &new, &periodic).unwrap_err();
    search.reindex("v", &new).unwrap_err();
    search.apply("v", &removed, &new).unwrap_err();

    let paths = cache.hashes_in_folder("v", "").unwrap().into_keys();
    assert_eq!(paths.collect::<Vec<_>>(), ["old.md"]);
    let found = search.search("word", 9).unwrap();
    let paths = found.iter().map(|result| result.path.as_str());
    assert_eq!(paths.collect::<Vec<_>>(), ["old.md"]);
}
