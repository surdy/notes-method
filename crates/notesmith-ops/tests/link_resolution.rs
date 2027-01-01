//! `v_dangling_links` and `vault_stats` both go by where the links lead. This
//! compares them with the rules written out in another way, and sees that the work they take
//! grows with the vault and not with links times notes.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{VAULT, Vault, note, vault, work};
use notesmith_index::VaultCache;
use notesmith_ops::Ops;
use serde_json::json;

/// A vault with notes of these paths, titles (or none) and targets of links.
fn linked_vault(notes: &[(String, Option<String>, Vec<String>)]) -> Vault {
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
            note(path, &text)
        })
        .collect::<Vec<_>>();
    vault(&notes)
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

/// The path of the note that a link to `target` in `source` leads to. By the whole path or its end, in any case, with or without `.md`:
/// first in or below the folder of `source`, then the shortest path, then by the alphabet. If there is none, by the title.
fn lead<'a>(
    source: &str,
    target: &str,
    notes: &'a [(String, Option<String>, Vec<String>)],
) -> Option<&'a str> {
    let lower = str::to_lowercase;
    let folder = lower(source.rsplit_once('/').map_or("", |(folder, _)| folder));
    let order = |path: &str| (path.encode_utf16().count(), path.to_string());
    for link in [lower(target), lower(target) + ".md"] {
        let paths = notes.iter().map(|(path, ..)| path.as_str());
        let whole = paths.clone().filter(|path| lower(path) == link);
        if let Some(path) = whole.min_by_key(|path| order(path)) {
            return Some(path);
        }
        // With a folder in it, that can be the end of a longer name.
        let end = if link.contains('/') {
            link
        } else {
            format!("/{link}")
        };
        let ends = paths.filter(|path| lower(path).ends_with(&end));
        let best = ends.min_by_key(|path| {
            let is_near = !folder.is_empty() && lower(path).starts_with(&format!("{folder}/"));
            (!is_near, order(path))
        });
        if best.is_some() {
            return best;
        }
    }
    let titles = notes.iter().filter_map(|(path, title, _)| {
        let title = title.as_deref()?;
        (lower(title) == lower(target)).then_some((title != target, order(path), path.as_str()))
    });
    titles.min().map(|(.., path)| path)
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
            let name = |random: &mut dyn FnMut(usize) -> usize| {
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
                match lead(source, target, &notes) {
                    None => {
                        expected_dangling.insert((source.clone(), target.clone()));
                    }
                    // A link to the note itself is a good one, but connects nothing.
                    Some(path) if path == source => {}
                    Some(path) => {
                        edges.insert((source.clone(), path.to_string()));
                    }
                }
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

        let vault = linked_vault(&notes);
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
    let vault = linked_vault(&[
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
    let vault = linked_vault(&[
        ("source.md".into(), None, vec!["b/c".into()]),
        ("a/b/c.md".into(), None, vec![]),
    ]);
    let note = |text: &str| note("a/b/c.md", text);
    assert!(dangling(&vault.cache).is_empty());

    vault.cache.update_note(VAULT, &note("changed")).unwrap();
    assert!(dangling(&vault.cache).is_empty());

    vault.cache.remove_note(VAULT, "a/b/c.md").unwrap();
    assert_eq!(dangling(&vault.cache).len(), 1);

    vault.cache.update_note(VAULT, &note("back")).unwrap();
    assert!(dangling(&vault.cache).is_empty());
    let source = common::note("source.md", "[[b/c]]");
    vault.cache.reindex(VAULT, &[source]).unwrap();
    assert_eq!(dangling(&vault.cache).len(), 1);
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
        linked_vault(&(0..notes).map(note).collect::<Vec<_>>())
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
