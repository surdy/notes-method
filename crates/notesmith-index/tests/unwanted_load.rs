//! A load that is not wanted any more ends between two notes.

use std::cell::Cell;

use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::{SearchIndex, VaultCache, WaitBudget};

#[test]
fn a_load_that_is_not_wanted_any_more_leaves_the_indexes_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let note = |path: &str| -> Note {
        notesmith_vault::parse_note(&VaultName::new("v"), &VaultPath::new(path), "word")
    };
    let cache = VaultCache::open(&dir.path().join("cache.sqlite")).unwrap();
    let search = SearchIndex::open(&dir.path().join("search")).unwrap();
    cache.reindex("v", &[note("old.md")]).unwrap();
    search.reindex("v", &[note("old.md")]).unwrap();

    let new = [note("a.md"), note("b.md"), note("c.md")];
    let asked = Cell::new(0);
    let is_wanted = || {
        asked.set(asked.get() + 1);
        anyhow::ensure!(asked.get() < 3, "not wanted");
        Ok(())
    };
    let mut budget = WaitBudget::default();
    let periodic = Default::default();
    let ended = cache.first_reindex("v", &new, &periodic, &mut budget, &is_wanted);
    assert!(format!("{:#}", ended.unwrap_err()).contains("not wanted"));
    assert_eq!(asked.replace(0), 3);
    let ended = search.first_reindex("v", &new, &mut budget, &is_wanted);
    assert!(format!("{:#}", ended.unwrap_err()).contains("not wanted"));
    assert_eq!(asked.get(), 3);

    let paths = cache.hashes_in_folder("v", "").unwrap().into_keys();
    assert_eq!(paths.collect::<Vec<_>>(), ["old.md"]);
    let found = search.search("word", 9).unwrap();
    let paths = found.iter().map(|result| result.path.as_str());
    assert_eq!(paths.collect::<Vec<_>>(), ["old.md"]);
    // Nothing is locked.
    search.reindex("v", &new).unwrap();
    cache.reindex("v", &new).unwrap();
}
