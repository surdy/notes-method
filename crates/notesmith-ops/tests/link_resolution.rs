//! `v_dangling_links` and `vault_stats` both resolve the targets of links to notes. This
//! compares them with the rules written out in Rust, and sees that the work they take
//! grows with the vault and not with links times notes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use notesmith_config::VaultConfig;
use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_ops::{LocalOps, Ops};
use notesmith_templates::TemplateEngine;
use notesmith_vault::parse_note;
use serde_json::json;

const VAULT: &str = "links";

struct Vault {
    cache: Arc<VaultCache>,
    ops: LocalOps,
    _root: tempfile::TempDir,
}

/// A vault with notes of these paths, titles (or none) and targets of links.
fn vault(notes: &[(String, Option<String>, Vec<String>)]) -> Vault {
    let notes = notes
        .iter()
        .map(|(path, title, targets)| {
            let mut text = String::new();
            if let Some(title) = title {
                text += &format!("---\ntitle: \"{title}\"\n---\n");
            }
            for target in targets {
                text += &format!("[[{target}]]\n");
            }
            parse_note(
                &VaultName::new(VAULT),
                &VaultPath::new(path.as_str()),
                &text,
            )
        })
        .collect::<Vec<Note>>();
    let cache = Arc::new(VaultCache::open_in_memory().unwrap());
    cache.reindex(VAULT, &notes).unwrap();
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

/// The source and target of every link in `v_dangling_links`.
fn dangling(cache: &VaultCache) -> BTreeSet<(String, String)> {
    cache
        .connection()
        .prepare("SELECT source_path, raw_target FROM v_dangling_links")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Whether a link to `target` means the note: by its title, by its path with or without
/// `.md`, or by the end of its path in any case.
fn means(target: &str, path: &str, title: Option<&str>) -> bool {
    let stem = path.rsplit('/').next().unwrap().trim_end_matches(".md");
    let file = format!("{target}.md");
    title.unwrap_or(stem) == target
        || path == target
        || path == file
        || path
            .to_ascii_lowercase()
            .ends_with(&format!("/{}", file.to_ascii_lowercase()))
}

#[test]
fn links_find_their_notes_by_the_same_rules_everywhere() {
    const FOLDERS: [&str; 6] = ["", "a/", "a/b/", "A/B/", "a_b/", "x%/a/"];
    const NAMES: [&str; 8] = ["n", "N", "a_b", "axb", "50%", "500", "ਨੋਟ", "b"];

    let mut state = 1_u32;
    let mut random = move |below: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as usize % below
    };
    let mut resolved_links = 0;
    let mut dangling_links = 0;
    for _ in 0..60 {
        let mut notes = BTreeMap::new();
        for _ in 0..12 {
            let mut name = |random: &mut dyn FnMut(usize) -> usize| {
                let folder = FOLDERS[random(FOLDERS.len())];
                format!("{folder}{}", NAMES[random(NAMES.len())])
            };
            let path = format!("{}.md", name(&mut random));
            let title = (random(4) == 0).then(|| NAMES[random(NAMES.len())].to_string());
            let targets = (0..random(4))
                .map(|_| {
                    let target = name(&mut random);
                    match random(4) {
                        0 => format!("{target}.md"),
                        _ => target,
                    }
                })
                .collect::<Vec<_>>();
            notes.insert(path, (title, targets));
        }
        let notes = notes
            .into_iter()
            .map(|(path, (title, targets))| (path, title, targets))
            .collect::<Vec<_>>();

        let mut expected_dangling = BTreeSet::new();
        let mut edges = BTreeSet::new();
        for (source, _, targets) in &notes {
            for target in targets {
                let found = notes
                    .iter()
                    .filter(|(path, title, _)| {
                        path != source && means(target, path, title.as_deref())
                    })
                    .map(|(path, ..)| (source.clone(), path.clone()))
                    .collect::<Vec<_>>();
                if found.is_empty() {
                    expected_dangling.insert((source.clone(), target.clone()));
                }
                edges.extend(found);
            }
        }
        let linked = edges
            .iter()
            .flat_map(|(source, target)| [source, target])
            .collect::<BTreeSet<_>>();
        let mut backlinks = BTreeMap::<&str, i64>::new();
        for (_, target) in &edges {
            *backlinks.entry(target).or_default() += 1;
        }

        let vault = vault(&notes);
        assert_eq!(dangling(&vault.cache), expected_dangling, "{notes:?}");
        let stats = vault.ops.vault_stats(Some(200)).unwrap();
        assert_eq!(stats["totals"]["links"], edges.len(), "{notes:?}");
        assert_eq!(
            stats["totals"]["orphans"],
            notes.len() - linked.len(),
            "{notes:?}"
        );
        let counted = stats["backlinks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| {
                let count = note["backlink_count"].as_i64().unwrap();
                (note["path"].as_str().unwrap(), count)
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(counted, backlinks, "{notes:?}");
        resolved_links += edges.len();
        dangling_links += expected_dangling.len();
    }
    assert!(resolved_links > 300 && dangling_links > 300);
}

#[test]
fn the_name_in_a_link_is_not_a_pattern() {
    let vault = vault(&[
        (
            "notes/source.md".into(),
            None,
            vec!["a_b".into(), "50%".into(), "sub/c_d".into(), "C D".into()],
        ),
        ("notes/axb.md".into(), None, vec![]),
        ("notes/500.md".into(), None, vec![]),
        ("notes/sub/c-d.md".into(), None, vec![]),
        ("notes/c d.md".into(), None, vec![]),
    ]);

    let targets = dangling(&vault.cache)
        .into_iter()
        .map(|(_, target)| target)
        .collect::<Vec<_>>();
    assert_eq!(targets, ["50%", "a_b", "sub/c_d"]);
    let stats = vault.ops.vault_stats(None).unwrap();
    assert_eq!(stats["totals"]["links"], 1);
    assert_eq!(
        stats["backlinks"],
        json!([{ "path": "notes/c d.md", "title": "c d", "backlink_count": 1 }])
    );
}

#[test]
fn a_note_that_is_changed_or_removed_is_found_by_its_new_state() {
    let vault = vault(&[
        ("source.md".into(), None, vec!["b/c".into()]),
        ("a/b/c.md".into(), None, vec![]),
    ]);
    let note = |text: &str| parse_note(&VaultName::new(VAULT), &VaultPath::new("a/b/c.md"), text);
    assert!(dangling(&vault.cache).is_empty());

    vault.cache.update_note(VAULT, &note("changed")).unwrap();
    assert!(dangling(&vault.cache).is_empty());

    vault.cache.remove_note(VAULT, "a/b/c.md").unwrap();
    assert_eq!(dangling(&vault.cache).len(), 1);

    vault.cache.update_note(VAULT, &note("back")).unwrap();
    assert!(dangling(&vault.cache).is_empty());
    vault.cache.reindex(VAULT, &[]).unwrap();
    vault.cache.update_note(VAULT, &note("alone")).unwrap();
    assert_eq!(vault.ops.vault_stats(None).unwrap()["totals"]["links"], 0);
}

/// The work of SQLite for `run`, in tens of its steps.
fn work(cache: &VaultCache, run: impl FnOnce()) -> u64 {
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
    count.load(Ordering::Relaxed)
}

#[test]
fn the_work_grows_with_the_vault_and_not_with_links_times_notes() {
    let build = |notes: usize| {
        let note = |index: usize| {
            let targets = vec![
                format!("Note {}", index * 7 % notes),
                format!("f{}/README", index * 3 % notes),
                format!("Missing {index}"),
                format!("gone{index}/README"),
            ];
            // One name for half of the notes, as in a vault with a note for every folder.
            if index % 2 == 0 {
                (format!("top/f{index}/README.md"), None, targets)
            } else {
                (format!("top/Note {index}.md"), None, targets)
            }
        };
        vault(&(0..notes).map(note).collect::<Vec<_>>())
    };
    let (small, large) = (build(100), build(400));

    let lint = |vault: &Vault| {
        work(&vault.cache, || {
            assert!(!dangling(&vault.cache).is_empty());
        })
    };
    let stats = |vault: &Vault| {
        work(&vault.cache, || {
            vault.ops.vault_stats(None).unwrap();
        })
    };
    let (few, many) = (lint(&small), lint(&large));
    assert!(many < few * 6, "dangling links: {few}, {many}");
    let (few, many) = (stats(&small), stats(&large));
    assert!(many < few * 6, "vault_stats: {few}, {many}");
}
