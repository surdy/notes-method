//! After a note or a folder moved, the index says of each link that it leads to the same note as before, or the note that has it is named.
//! It is asked anew for whole vaults, and so knows nothing of how the links were updated.

use notesmith_core::VaultEngine;
use notesmith_index::VaultCache;
use notesmith_vault::{NativeVaultEngine, note_paths, rename_new, update_links};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// xorshift64
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % count
    }

    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }
}

const FOLDERS: [&str; 8] = [
    "",
    "",
    ".hidden/",
    "a/",
    "caf\u{e9}/",
    "cafe\u{301}/",
    "a/b c/",
    "A/",
];
/// Two are the same but for the form of the accent, and two but for the capitals.
const NAMES: [&str; 8] = [
    "Foo",
    "foo",
    "Bar",
    "B\u{fc}cher",
    "Bu\u{308}cher",
    "x (y) & z",
    "New",
    "it's",
];
const TITLES: [&str; 4] = ["Alias", "alias", "Foo", "B\u{fc}cher"];

/// What each note leads to, and with how many links. Notes that are not there, and files that are none, are left out.
fn targets(root: &Path) -> (VaultCache, BTreeMap<String, BTreeMap<String, usize>>) {
    let cache = VaultCache::open_in_memory().unwrap();
    let notes = NativeVaultEngine.scan(root).unwrap();
    cache.reindex("v", &notes).unwrap();
    let mut all: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    {
        let conn = cache.connection();
        let mut select = conn
            .prepare("SELECT source_path, resolved_path FROM links WHERE resolved_path IS NOT NULL")
            .unwrap();
        let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        for (note, target) in rows.unwrap().map(Result::unwrap) {
            *all.entry(note).or_default().entry(target).or_default() += 1;
        }
    }
    (cache, all)
}

fn link(random: &mut Random) -> String {
    let folder = random.of(&[
        "",
        "",
        "./",
        "../",
        "a/",
        "caf\u{e9}/",
        "cafe\u{301}/",
        "a/b c/",
        "a/b\u{a0}c/",
    ]);
    let name = match random.below(5) {
        0 => random.of(&TITLES),
        _ => random.of(&NAMES),
    };
    let path = format!("{folder}{name}");
    match random.below(8) {
        0 => format!("![[{path}#h]]"),
        1 => format!("[[{path}.md|b]]"),
        2 => format!("[a](<{path}.md>)"),
        3 => format!(
            "[a]({}.md \"t\")",
            path.replace(' ', "%20").replace('\u{a0}', "%C2%A0")
        ),
        4 => format!(
            "[a]({}.md)",
            path.replace('&', "&amp;")
                .replace(' ', "&#32;")
                .replace('/', "&sol;")
                .replace('o', "&#111;")
        ),
        _ => format!("[[{path}]]"),
    }
}

fn note(random: &mut Random) -> String {
    let mut text = String::new();
    if random.below(2) == 0 {
        text += "---\n";
        if random.below(2) == 0 {
            text += &format!("title: {}\n", random.of(&TITLES));
        }
        let value = format!("see {} and {}", link(random), link(random));
        text += &match random.below(3) {
            0 => format!("up: '{}'\n", value.replace('\'', "''")),
            1 => format!(
                "up: \"{}\"\n",
                value.replace('"', "\\\"").replace('F', "\\x46")
            ),
            _ => format!("up: >-\n  {value}\n\n  {}\n", link(random)),
        };
        text += "---\n";
    }
    for _ in 0..random.below(5) {
        text += &format!("{}\n\n", link(random));
    }
    text
}

#[test]
fn each_link_leads_where_it_did_or_its_note_is_named() {
    let (mut moves, mut changed, mut named, mut needless) = (0, 0, 0, 0);
    for seed in 1..=600_u64 {
        let random = &mut Random(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir(&root).unwrap();
        let mut notes = BTreeSet::new();
        for _ in 0..9 {
            let path = format!("{}{}.md", random.of(&FOLDERS), random.of(&NAMES));
            fs::create_dir_all(root.join(&path).parent().unwrap()).unwrap();
            fs::write(root.join(&path), note(random)).unwrap();
            notes.insert(path);
        }
        let notes: Vec<_> = notes.iter().map(String::as_str).collect();
        #[cfg(unix)]
        for number in 0..random.below(3) {
            let place = format!(
                "{}link {number}.md",
                if random.below(2) == 0 { "" } else { "links/" }
            );
            fs::create_dir_all(root.join(&place).parent().unwrap()).unwrap();
            let target = root.join(random.of(&notes));
            std::os::unix::fs::symlink(target, root.join(place)).unwrap();
        }
        let (from, to) = if random.below(4) == 0 {
            let folders = ["a", "caf\u{e9}", "a/b c", "cafe\u{301}"];
            let from = random.of(&folders);
            (from.to_string(), format!("{from} 2"))
        } else {
            let to = format!("{}{}.md", random.of(&FOLDERS), random.of(&NAMES));
            (random.of(&notes).to_string(), to)
        };
        let (cache, before) = targets(&root);
        let known = cache.known_before_move("v", &from).unwrap();
        if !root.join(&from).exists() || root.join(&to).exists() {
            continue;
        }
        fs::create_dir_all(root.join(&to).parent().unwrap()).unwrap();
        #[cfg(unix)]
        let links: Vec<_> = (note_paths(&root).found.into_iter())
            .filter_map(|path| Some((fs::read_link(root.join(&path)).ok()?, path)))
            .collect();
        rename_new(&root.join(&from), &root.join(&to)).unwrap();
        let now = |path: &str| match path.strip_prefix(&from) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{to}{rest}"),
            _ => path.to_string(),
        };
        // As their user would do it: they lead to the note that moved.
        #[cfg(unix)]
        for (target, path) in links {
            let target = target.strip_prefix(&root).unwrap().to_str().unwrap();
            fs::remove_file(root.join(now(&path))).unwrap();
            std::os::unix::fs::symlink(root.join(now(target)), root.join(now(&path))).unwrap();
        }
        let result = update_links(&root, &[(&from, &to)], &known).unwrap();
        moves += 1;
        changed += result.links;
        named += result.not_updated.len();
        let (_, after) = targets(&root);
        for (note, old) in before {
            let note = now(&note);
            let old: BTreeMap<_, _> = (old.iter())
                .map(|(path, count)| (now(path), *count))
                .collect();
            let new = after.get(&note).cloned().unwrap_or_default();
            // One that led nowhere may lead to a note now.
            let is_right = (old.iter()).all(|(path, count)| new.get(path) >= Some(count));
            needless += usize::from(is_right && result.not_updated.contains(&note));
            assert!(
                is_right || result.not_updated.contains(&note),
                "vault {seed}, {from:?} is {to:?}: {note} led to {old:?}, and now to {new:?}\n{}",
                fs::read_to_string(root.join(&note)).unwrap(),
            );
        }
    }
    println!(
        "{moves} moves, {changed} links changed, {named} notes named, {needless} though nothing is missing"
    );
    assert!(moves > 300 && changed > 200, "{moves} {changed}");
}
