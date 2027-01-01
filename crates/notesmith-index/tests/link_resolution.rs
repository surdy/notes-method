//! To which note a link leads, and that this stays right when other notes change.

use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::VaultCache;
use notesmith_vault::parse_note;
use std::collections::{BTreeMap, BTreeSet};

const VAULT: &str = "v";

fn note(path: &str, text: &str) -> Note {
    parse_note(&VaultName::new(VAULT), &VaultPath::new(path), text)
}

fn cache(notes: &[Note]) -> VaultCache {
    let cache = VaultCache::open_in_memory().unwrap();
    cache.reindex(VAULT, notes).unwrap();
    cache
}

/// The note, what the link says, and where it leads.
type Resolved = BTreeSet<(String, String, Option<String>)>;

fn resolved(cache: &VaultCache) -> Resolved {
    let conn = cache.connection();
    let mut select = conn
        .prepare("SELECT source_path, raw_target, resolved_path FROM links")
        .unwrap();
    let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

/// All links that lead to a file that is no note, by what they say.
fn to_others(cache: &VaultCache) -> BTreeSet<(String, String)> {
    let conn = cache.connection();
    let mut select = conn
        .prepare("SELECT source_path, raw_target FROM links WHERE is_to_other")
        .unwrap();
    let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

fn strings(paths: &[&str]) -> Vec<String> {
    paths.iter().map(ToString::to_string).collect()
}

fn dangling(cache: &VaultCache) -> Vec<String> {
    let conn = cache.connection();
    let mut select = conn
        .prepare("SELECT raw_target FROM v_dangling_links ORDER BY raw_target")
        .unwrap();
    let rows = select.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// The app has the same cases in its tests.
#[test]
fn links_lead_where_the_app_says() {
    #[derive(serde::Deserialize)]
    struct Group {
        about: String,
        notes: Vec<Vec<String>>,
        #[serde(default)]
        files: Vec<String>,
        links: Vec<(String, String, Option<String>)>,
    }
    let cases = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-fixtures/link-resolution/cases.json"
    );
    let groups: Vec<Group> =
        serde_json::from_str(&std::fs::read_to_string(cases).unwrap()).unwrap();
    assert_eq!(groups.len(), 7);
    for group in groups {
        let mut texts: BTreeMap<&str, String> = BTreeMap::new();
        for note in &group.notes {
            let title = note.get(1).map(|it| format!("---\ntitle: \"{it}\"\n---\n"));
            texts.insert(&note[0], title.unwrap_or_default());
        }
        for (from, link, _) in &group.links {
            *texts.get_mut(from.as_str()).unwrap() += &format!("[[{link}]]\n\n");
        }
        let notes: Vec<_> = texts.iter().map(|(path, text)| note(path, text)).collect();
        // The library writes what a link says in Unicode's form C.
        let wanted: Resolved = group.links.into_iter().collect();
        for is_first in [true, false] {
            let cache = VaultCache::open_in_memory().unwrap();
            let set = || cache.set_other_files(VAULT, &group.files, &[]).unwrap();
            if is_first {
                set();
            }
            // One by one, and the last first, which is no order that anything may depend on.
            for note in notes.iter().rev() {
                cache.update_note(VAULT, note).unwrap();
            }
            if !is_first {
                set();
            }
            assert_eq!(resolved(&cache), wanted, "{}", group.about);
            cache.reindex(VAULT, &notes).unwrap();
            assert_eq!(resolved(&cache), wanted, "{}, anew", group.about);
        }
    }
}

/// macOS can have the letters of a file name in parts, and links have them in codes.
#[test]
fn a_link_finds_a_file_whose_name_is_written_in_another_way() {
    let file = "x/Bu\u{308}cher.md";
    let text = "[b](B%C3%BCcher.md) [b](Bu%CC%88cher.md) [[B\u{fc}cher]] [[bu\u{308}cher]]";
    let cache = cache(&[note(file, ""), note("n.md", text)]);
    let found = resolved(&cache);
    assert!(!found.is_empty());
    assert!(
        found.iter().all(|it| it.2.as_deref() == Some(file)),
        "{found:?}"
    );
    assert!(dangling(&cache).is_empty());
}

#[test]
fn links_in_markdown_and_in_properties_lead_somewhere_too() {
    let cache = cache(&[
        note(
            "a/n.md",
            "[a](Foo.md) [b](../My%20note.md#part) [c](Title) [d](gone.md) [e](gone) [f](pic.png) [g](https://e.org/x.md) [h](#x) ![i](pic.png)\n\n[j]\n\n[j]: Foo.md\n",
        ),
        note("a/Foo.md", ""),
        note("Foo.md", ""),
        note("My note.md", ""),
        note("t.md", "---\ntitle: Title\n---\n"),
        note(
            "p.md",
            "---\nup: \"[x](a/Foo.md)\"\nto: \"[[Title]]\"\n---\n",
        ),
    ]);
    let found = resolved(&cache);
    let lead = |from: &str, link: &str| {
        let mut all = found.iter().filter(|it| it.0 == from && it.1 == link);
        let one = all.next().unwrap_or_else(|| panic!("no {link}: {found:?}"));
        one.2.as_deref()
    };
    // The whole path of a file comes before one that is nearer, also in Markdown.
    assert_eq!(lead("a/n.md", "Foo.md"), Some("Foo.md"));
    assert_eq!(lead("a/n.md", "../My note.md#part"), Some("My note.md"));
    assert_eq!(lead("a/n.md", "Title"), Some("t.md"));
    for link in ["gone.md", "gone", "pic.png", "https://e.org/x.md"] {
        assert_eq!(lead("a/n.md", link), None, "{link}");
    }
    assert_eq!(lead("p.md", "a/Foo.md"), Some("a/Foo.md"));
    assert_eq!(lead("p.md", "Title"), Some("t.md"));
    // Whether a picture is there the cache does not know, but for an embed it was always here.
    assert_eq!(dangling(&cache), ["gone", "gone.md"]);
}

/// A picture comes before a note whose name is that of the picture and `.md`.
#[test]
fn other_files_come_and_go() {
    let cache = cache(&[
        note(
            "a/n.md",
            "![c](<../s/c d.png>) ![[c d.png]] [[x.pdf]] ![[none.png]]",
        ),
        note("s/c d.png.md", ""),
        note("t.md", "---\ntitle: x.pdf\n---\n"),
        note("x.md", "[[s/c d.png]]"),
    ]);
    let leads = || {
        let all = resolved(&cache).into_iter().filter_map(|it| it.2);
        all.collect::<Vec<_>>()
    };
    let (chart, title) = ("s/c d.png.md", "t.md");
    assert_eq!(leads(), [chart, chart, title, chart]);
    assert_eq!(dangling(&cache), ["none.png"]);

    let hash = |path: &str| cache.hash_of_note(VAULT, path).unwrap().unwrap();
    let change = |gone: &[&str], new: &[&str]| {
        let notes = cache.change_other_files(VAULT, &strings(gone), &strings(new));
        let notes = notes.unwrap().into_iter();
        notes
            .inspect(|(path, its)| assert_eq!(*its, hash(path)))
            .map(|it| it.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(change(&[], &["s/C d.PNG", "s/other.png"]), [chart]);
    assert_eq!(leads(), [title]);
    assert_eq!(to_others(&cache).len(), 3);
    assert_eq!(dangling(&cache), ["none.png"]);
    let like = cache.files_like_notes(VAULT).unwrap();
    assert_eq!(
        like,
        [(chart.to_string(), ["s/C d.PNG".to_string()].into())].into()
    );

    // In another folder it only has the name.
    assert_eq!(
        change(&["s/C d.PNG"], &["y/c d.png", "x.pdf"]),
        [chart, title]
    );
    assert_eq!(leads(), [chart, chart]);
    assert_eq!(
        change(&["y/c d.png", "x.pdf"], &["none.png"]),
        [chart, title]
    );
    assert_eq!(leads(), [chart, chart, title, chart]);
    assert!(dangling(&cache).is_empty());
}

#[test]
fn the_list_has_each_other_file_once() {
    let like = |count: usize| (0..count).map(move |i| format!("{i:02}/c.png"));
    let notes: Vec<_> = like(20).map(|path| note(&(path + ".md"), "")).collect();
    let cache = cache(&notes);
    let files: Vec<_> = like(30).collect();
    cache.set_other_files(VAULT, &files, &[]).unwrap();
    let found = cache.files_like_notes(VAULT).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found["00/c.png.md"].iter().eq(&files));
}

#[test]
fn other_files_that_could_not_be_looked_at_stay() {
    let cache = cache(&[]);
    let set = |files: &[&str], unreadable: &[&str]| {
        let unreadable = strings(unreadable);
        cache
            .set_other_files(VAULT, &strings(files), &unreadable)
            .unwrap();
        cache
            .other_files_in_folder(VAULT, "")
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>()
    };
    let all = ["a/b.png", "a0.png", "ab/c.png", "d.png"];
    assert_eq!(set(&all, &[]), all);
    assert_eq!(set(&["e.png"], &["a"]), ["a/b.png", "e.png"]);
    assert_eq!(set(&[], &[""]), ["a/b.png", "e.png"]);
    assert_eq!(set(&all, &[]), all);
    let below = cache.other_files_in_folder(VAULT, "a").unwrap();
    assert_eq!(below, ["a/b.png".to_string()].into());
    assert!(cache.has_other_file(VAULT, "d.png").unwrap());
    assert!(!cache.has_other_file(VAULT, "D.png").unwrap());
    // The notes are others.
    cache.reindex(VAULT, &[note("n.md", "")]).unwrap();
    assert_eq!(set(&all, &[]), all);
}

/// Changes a vault at random, and compares it with one that was made anew.
#[test]
fn after_each_change_the_links_are_those_of_a_new_index() {
    let mut state = 7_u32;
    let mut random = move |below: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as usize % below
    };
    const OTHERS: [&str; 5] = ["k", "a/k.png", "x/K.png", "u\u{308}.png", "\u{fc}.png"];
    const PATHS: [&str; 15] = [
        "n.md",
        "N.md",
        "a/n.md",
        "a/b/n.md",
        "c/m.md",
        "m.md",
        "a/m.md",
        "n.md.md",
        "u\u{308}.md",
        "a/\u{fc}.md",
        "k.md",
        "b/k.md",
        "k.png.md",
        "b/\u{fc}.png.md",
        "u\u{308}.png.md",
    ];
    const TITLES: [&str; 7] = ["m", "M", "x/y", "n", "Title", "\u{fc}", "k.png"];
    const LINKS: [&str; 18] = [
        "[[n]]",
        "[[N.md]]",
        "[[a/n]]",
        "[[../m]]",
        "[[m]]",
        "[[x/y]]",
        "[[title]]",
        "[[u\u{308}]]",
        "[[k#h]]",
        "![[k]]",
        "[l](m.md)",
        "[l](../n)",
        "[[b/k]]",
        "[[/m]]",
        "![[k.png]]",
        "![l](a/k.png)",
        "[[/k.png]]",
        "[[\u{fc}.png]]",
    ];
    let cache = cache(&[]);
    let mut texts: BTreeMap<&str, String> = BTreeMap::new();
    let mut others = BTreeSet::new();
    let (mut found, mut found_others) = (0, 0);
    for step in 0..600 {
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        for _ in 0..1 + random(3) {
            let path = PATHS[random(PATHS.len())];
            if random(3) == 0 {
                texts.remove(path);
                changed.retain(|it| *it != path);
                removed.push(path.to_string());
                continue;
            }
            let mut text = String::new();
            if random(2) == 0 {
                text = format!("---\ntitle: \"{}\"\n---\n", TITLES[random(TITLES.len())]);
            }
            for _ in 0..random(4) {
                text += LINKS[random(LINKS.len())];
                text += "\n\n";
            }
            texts.insert(path, text);
            if !changed.contains(&path) {
                changed.push(path);
            }
        }
        match random(3) {
            0 => {
                for path in &removed {
                    if !texts.contains_key(path.as_str()) {
                        cache.remove_note(VAULT, path).unwrap();
                    }
                }
                for path in &changed {
                    cache.update_note(VAULT, &note(path, &texts[path])).unwrap();
                }
            }
            _ => {
                let changed: Vec<_> = changed.iter().map(|it| note(it, &texts[it])).collect();
                cache
                    .apply(VAULT, &removed, &changed, &Default::default())
                    .unwrap();
            }
        }
        if random(4) == 0 {
            let other = OTHERS[random(OTHERS.len())].to_string();
            let is_new = others.insert(other.clone());
            if !is_new {
                others.remove(&other);
            }
            let (new, gone) = if is_new {
                (vec![other], vec![])
            } else {
                (vec![], vec![other])
            };
            cache.change_other_files(VAULT, &gone, &new).unwrap();
        }
        let all: Vec<_> = texts.iter().map(|(path, text)| note(path, text)).collect();
        let new = VaultCache::open_in_memory().unwrap();
        let files: Vec<_> = others.iter().cloned().collect();
        new.set_other_files(VAULT, &files, &[]).unwrap();
        new.reindex(VAULT, &all).unwrap();
        assert_eq!(to_others(&cache), to_others(&new), "step {step}: {texts:?}");
        found_others += to_others(&new).len();
        let anew = resolved(&new);
        found += anew.iter().filter(|it| it.2.is_some()).count();
        assert_eq!(resolved(&cache), anew, "step {step}: {texts:?}");
    }
    assert!(found > 1000, "{found}");
    assert!(found_others > 100, "{found_others}");
}
