//! After a note or a folder moved, the index says of each link that it leads to the same note as before, or the note that has it is named.
//! It is asked anew for whole vaults, and so knows nothing of how the links were updated.

use notesmith_core::VaultEngine;
use notesmith_index::VaultCache;
use notesmith_vault::{NativeVaultEngine, links_on_disk, note_paths, rename_new, update_links};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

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

const FOLDERS: [&str; 9] = [
    "",
    "",
    ".hidden/",
    "a/",
    "caf\u{e9}/",
    "cafe\u{301}/",
    "a/b c/",
    "A/",
    "100%/",
];
/// Two are the same but for the form of the accent, two but for the capitals, and two if `%20` is read.
const NAMES: [&str; 10] = [
    "Foo",
    "foo",
    "Bar",
    "B\u{fc}cher",
    "Bu\u{308}cher",
    "x (y) & z",
    "New",
    "it's",
    "b c",
    "b%20c",
];
const TITLES: [&str; 4] = ["Alias", "alias", "Foo", "B\u{fc}cher"];

/// Where the links of each note lead, in their order.
type Targets = BTreeMap<String, Vec<To>>;

#[derive(Clone, Debug, PartialEq)]
enum To {
    /// The file itself, if the path is a link on the disk.
    Note(PathBuf),
    OtherFile,
    Nowhere,
}

fn targets(root: &Path) -> (VaultCache, Targets) {
    let cache = VaultCache::open_in_memory().unwrap();
    let notes = NativeVaultEngine.scan(root).unwrap();
    cache.reindex("v", &notes).unwrap();
    let others = note_paths(root).others;
    cache.set_other_files("v", &others, &[]).unwrap();
    let mut all = Targets::new();
    {
        let conn = cache.connection();
        let mut select = conn
            .prepare("SELECT source_path, resolved_path, is_to_other FROM links ORDER BY rowid")
            .unwrap();
        let rows = select.query_map([], |row| {
            Ok((row.get(0)?, row.get::<_, Option<String>>(1)?, row.get(2)?))
        });
        for (note, target, is_to_other) in rows.unwrap().map(Result::unwrap) {
            let to = match (target, is_to_other) {
                (Some(path), _) => To::Note(fs::canonicalize(root.join(path)).unwrap()),
                (None, true) => To::OtherFile,
                (None, false) => To::Nowhere,
            };
            all.entry(note).or_default().push(to);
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
        "100%/",
    ]);
    let name = match random.below(5) {
        0 => random.of(&TITLES),
        _ => random.of(&NAMES),
    };
    let path = format!("{folder}{name}");
    if random.below(12) == 0 {
        return format!("![[{folder}pic.png]]");
    }
    match random.below(9) {
        _ if random.below(10) == 0 => "[a](100%/Foo.md)".to_string(),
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
        5 => format!("![a]({}.md)", path.replace(' ', "%20")),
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
        text += &match random.below(4) {
            // An address counts only if there is nothing else.
            3 => format!("up: '{}'\n", link(random).replace('\'', "''")),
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

/// A file or nothing at a place that is free, and where it leads.
#[cfg(unix)]
fn link_on_the_disk(random: &mut Random, root: &Path, outside: &Path, notes: &[&str], to: &str) {
    let ending = if random.below(8) == 0 { "png" } else { "md" };
    let place = format!("{}{}.{ending}", random.of(&FOLDERS), random.of(&NAMES));
    let target = match random.below(9) {
        0 => outside.join("private.md"),
        1 => outside.join("other.md"),
        // It leads nowhere before, and maybe to a note then.
        2 => root.join(to),
        // Maybe to another link, or through a folder that is one.
        3 => root
            .join(random.of(&FOLDERS))
            .join(format!("{}.md", random.of(&NAMES))),
        4 => root.join("to a").join(format!("{}.md", random.of(&NAMES))),
        _ => root.join(random.of(notes)),
    };
    let (file, folder) = (root.join(&place), root.join(&place));
    let folder = folder.parent().unwrap();
    fs::create_dir_all(folder).unwrap();
    // From the folder that it is in, which can move.
    let up: PathBuf = (folder.strip_prefix(root).unwrap().components())
        .map(|_| "..")
        .collect();
    let target = match target.strip_prefix(root) {
        Ok(path) if random.below(2) == 0 => up.join(path),
        _ => target,
    };
    // Another file may be there.
    let _ = std::os::unix::fs::symlink(target, file);
}

#[test]
fn each_link_leads_where_it_did_or_its_note_is_named() {
    let (mut moves, mut changed, mut named, mut needless, mut broken, mut unread) =
        (0, 0, 0, 0, 0, 0);
    let first = std::env::var("FIRST_VAULT").map_or(1, |it| it.parse().unwrap());
    let count = std::env::var("VAULTS").map_or(600, |it| it.parse().unwrap());
    for seed in first..first + count {
        let random = &mut Random(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        let dir = tempfile::tempdir().unwrap();
        let dir = fs::canonicalize(dir.path()).unwrap();
        let (root, outside) = (dir.join("vault"), dir.join("outside"));
        for folder in [&root, &outside] {
            fs::create_dir_all(folder).unwrap();
        }
        let mut notes = BTreeSet::new();
        for _ in 0..8 {
            let path = format!("{}{}.md", random.of(&FOLDERS), random.of(&NAMES));
            fs::create_dir_all(root.join(&path).parent().unwrap()).unwrap();
            fs::write(root.join(&path), note(random)).unwrap();
            notes.insert(path);
        }
        if random.below(6) == 0 {
            for path in ["100%/Foo.md", "100%/b%20c.md"] {
                fs::create_dir_all(root.join("100%")).unwrap();
                fs::write(root.join(path), note(random)).unwrap();
                notes.insert(path.to_string());
            }
        }
        if random.below(2) == 0 {
            fs::write(root.join("pic.png"), "").unwrap();
        }
        let notes: Vec<_> = notes.iter().map(String::as_str).collect();
        let private = ["private.md", "other.md"].map(|name| (outside.join(name), note(random)));
        for (file, text) in &private {
            fs::write(file, text).unwrap();
        }
        let (from, to) = if random.below(3) == 0 {
            let folders = ["a", "caf\u{e9}", "a/b c", "cafe\u{301}"];
            let from = random.of(&folders);
            (from.to_string(), format!("{from} 2"))
        } else {
            let to = format!("{}{}.md", random.of(&FOLDERS), random.of(&NAMES));
            (random.of(&notes).to_string(), to)
        };
        // To a name that needs a code in an address, which another note can have in its name.
        let (from, to) = match notes.contains(&"100%/Foo.md") && random.below(2) == 0 {
            true => ("100%/Foo.md".to_string(), "100%/b c.md".to_string()),
            false => (from, to),
        };
        #[cfg(unix)]
        std::os::unix::fs::symlink("a", root.join("to a")).unwrap();
        #[cfg(unix)]
        for _ in 0..random.below(8) {
            link_on_the_disk(random, &root, &outside, &notes, &to);
        }
        // Sometimes the link itself moves.
        let links = links_on_disk(&root);
        let from = match links.keys().next() {
            Some(link)
                if random.below(4) == 0 && from.ends_with(".md") && link.ends_with(".md") =>
            {
                link.clone()
            }
            _ => from,
        };
        let (cache, before) = targets(&root);
        let known = cache.known_before_move("v", links.clone()).unwrap();
        if !root.join(&from).exists() || fs::symlink_metadata(root.join(&to)).is_ok() {
            continue;
        }
        fs::create_dir_all(root.join(&to).parent().unwrap()).unwrap();
        let notes_before: BTreeMap<_, _> = (note_paths(&root).found.into_iter())
            .map(|path| (path.clone(), fs::canonicalize(root.join(path)).unwrap()))
            .collect();
        rename_new(&root.join(&from), &root.join(&to)).unwrap();
        if random.below(4) == 0 {
            // Somebody saves another note there at once.
            let path = match from.ends_with(".md") {
                true => root.join(&from),
                false => root.join(&from).join("Foo.md"),
            };
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "new\n").unwrap();
        }
        // It can also be named by a path through a folder that is a link.
        let way = random.below(3) == 0 && cfg!(unix);
        let named_as = |path: &str| match path.strip_prefix("a/") {
            Some(rest) if way && path.ends_with(".md") => format!("to a/{rest}"),
            _ => path.to_string(),
        };
        let now = |path: &str| match path.strip_prefix(&from) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{to}{rest}"),
            _ => path.to_string(),
        };
        let file_now = |file: &Path| match file.strip_prefix(&root) {
            Ok(path) => root.join(now(path.to_str().unwrap())),
            Err(_) => file.to_path_buf(),
        };
        let result = update_links(&root, &[(&named_as(&from), &named_as(&to))], &known).unwrap();
        for (file, text) in &private {
            assert_eq!(&fs::read_to_string(file).unwrap(), text);
        }
        moves += 1;
        changed += result.links;
        named += result.not_updated.len();
        let (_, after) = targets(&root);
        for (note, old) in before {
            let file = file_now(&notes_before[&note]);
            let note = now(&note);
            // A link on the disk that leads to this note no more.
            if fs::canonicalize(root.join(&note)).ok().as_ref() != Some(&file) {
                broken += 1;
                continue;
            }
            let is_named = result.not_updated.contains(&note);
            unread += usize::from(is_named && !file.starts_with(&root));
            let new = after.get(&note).cloned().unwrap_or_default();
            let old = old.into_iter().map(|to| match to {
                To::Note(file) => To::Note(file_now(&file)),
                to => to,
            });
            let old: Vec<_> = old.collect();
            // One that led nowhere may lead to a note now.
            let is_right = old.len() == new.len()
                && (old.iter().zip(&new)).all(|(old, new)| *old == To::Nowhere || old == new);
            needless += usize::from(is_right && is_named);
            assert!(
                is_right || is_named,
                "vault {seed}, {from:?} is {to:?}, {links:?}: {note} led to {old:?}, and now to {new:?}\n{}",
                fs::read_to_string(root.join(&note)).unwrap(),
            );
        }
    }
    println!(
        "{moves} moves, {changed} links changed, {named} notes named, {needless} though nothing is missing, {broken} links on the disk broken, {unread} notes outside named"
    );
    #[cfg(unix)]
    assert!(moves > 300 && changed > 200 && broken > 50 && unread > 10);
}
