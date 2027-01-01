//! Which links lead elsewhere since the index goes by the rules of `notesmith-ofm` (#326). `notesmith vault index-changes` reports it.
//!
//! Before, a link counted for each note with its title, its path or the end of its path. A link to its own note led nowhere. All of
//! this can go when nobody comes from a version of before any more.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use notesmith_core::Note;

use crate::VaultCache;

/// How it is another one. A link has one of these at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeadsElsewhere {
    /// It led to notes, and leads to none now: there is another file with its name.
    Nowhere,
    /// It leads to a file that is no note, and was among the links that lead nowhere.
    OtherFile,
    /// It counted for several notes, and leads to one of them.
    OneOfSeveral,
    /// It leads to a note that it did not count for.
    Another,
    /// It led nowhere, and leads to a note now.
    Somewhere,
    /// Nobody asked where a link in Markdown leads. Now it leads to a note.
    Markdown,
    /// The same, but there is no such note, so it is among the links without one.
    NoNoteInMarkdown,
}

impl LeadsElsewhere {
    /// For people.
    pub fn text(self) -> &'static str {
        match self {
            Self::Nowhere => "led to a note, and leads to another file now",
            Self::OtherFile => "leads to a file that is no note, and counted as leading nowhere",
            Self::OneOfSeveral => "counted for several notes, and leads to one of them now",
            Self::Another => "leads to another note",
            Self::Somewhere => "led to no note, and leads to one now",
            Self::Markdown => "a link in Markdown to a note, for which nobody asked",
            Self::NoNoteInMarkdown => {
                "a link in Markdown to a note that is not there, for which nobody asked"
            }
        }
    }
}

/// A link that leads elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkChange {
    /// The note that has it.
    pub path: String,
    /// None in properties.
    pub line: Option<usize>,
    pub how: LeadsElsewhere,
}

/// How many links there are that could lead to a note, and which of them lead elsewhere, by note and line. `other_files` are those that are
/// no notes.
pub fn link_changes(
    notes: &[Note],
    other_files: &[String],
) -> anyhow::Result<(usize, Vec<LinkChange>)> {
    const VAULT: &str = "v";
    let cache = VaultCache::open_in_memory()?;
    cache.set_other_files(VAULT, other_files, &[])?;
    cache.reindex(VAULT, notes)?;
    changes_in(&cache)
}

/// `cache` has only this vault.
fn changes_in(cache: &VaultCache) -> anyhow::Result<(usize, Vec<LinkChange>)> {
    let conn = cache.connection();
    let mut select = conn.prepare("SELECT path, title FROM notes")?;
    let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let before = Before::of(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    // All at once: for one link, SQLite would look at all of them.
    let mut select = conn.prepare("SELECT source_path, raw_target FROM v_dangling_links")?;
    let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let dangling = rows.collect::<rusqlite::Result<HashSet<(String, String)>>>()?;
    let mut select = conn.prepare(
        "SELECT source_path, line_number, target_path, is_markdown, resolved_path, is_to_other, raw_target
         FROM links WHERE target_path IS NOT NULL ORDER BY source_path, line_number",
    )?;
    let mut rows = select.query([])?;
    // Many links say the same, and a name can be that of thousands of notes.
    let mut known: HashMap<String, BTreeSet<&str>> = HashMap::new();
    let mut count = 0;
    let mut changes = Vec::new();
    while let Some(row) = rows.next()? {
        count += 1;
        let path: String = row.get(0)?;
        let target: String = row.get(2)?;
        let now: Option<String> = row.get(4)?;
        let how = if row.get(3)? {
            match now {
                Some(_) => Some(LeadsElsewhere::Markdown),
                None if dangling.contains(&(path.clone(), row.get(6)?)) => {
                    Some(LeadsElsewhere::NoNoteInMarkdown)
                }
                None => None,
            }
        } else {
            let led = known.get(&target);
            let led = match led {
                Some(led) => led,
                None => known.entry(target.clone()).or_insert(before.leads(&target)),
            };
            match how(led, &path, now.as_deref()) {
                None if row.get(5)? => Some(LeadsElsewhere::OtherFile),
                how => how,
            }
        };
        if let Some(how) = how {
            changes.push(LinkChange {
                path,
                line: row.get::<_, Option<i64>>(1)?.map(|it| it as usize),
                how,
            });
        }
    }
    Ok((count, changes))
}

/// `before` are the notes with the name. The `source` of the link did not count.
fn how(before: &BTreeSet<&str>, source: &str, now: Option<&str>) -> Option<LeadsElsewhere> {
    let count = before.len() - usize::from(before.contains(source));
    match now {
        None if count == 0 => None,
        None => Some(LeadsElsewhere::Nowhere),
        Some(_) if count == 0 => Some(LeadsElsewhere::Somewhere),
        Some(now) if now == source || !before.contains(now) => Some(LeadsElsewhere::Another),
        Some(_) if count > 1 => Some(LeadsElsewhere::OneOfSeveral),
        Some(_) => None,
    }
}

/// The notes by all that a link could say of them before.
#[derive(Default)]
struct Before {
    titles: HashMap<String, Vec<String>>,
    paths: BTreeMap<String, ()>,
    /// By each end of the path that begins behind a `/`, with small letters for A to Z.
    ends: HashMap<String, Vec<String>>,
}

impl Before {
    fn of(notes: Vec<(String, Option<String>)>) -> Self {
        let mut before = Self::default();
        for (path, title) in notes {
            for (slash, _) in path.match_indices('/') {
                let end = path[slash + 1..].to_ascii_lowercase();
                before.ends.entry(end).or_default().push(path.clone());
            }
            if let Some(title) = title {
                before.titles.entry(title).or_default().push(path.clone());
            }
            before.paths.insert(path, ());
        }
        before
    }

    fn leads(&self, target: &str) -> BTreeSet<&str> {
        let file = format!("{target}.md");
        let whole = [target, &file].map(|it| self.paths.get_key_value(it));
        let whole = whole.into_iter().flatten().map(|(path, ())| path);
        let titles = self.titles.get(target).into_iter().flatten();
        let ends = self.ends.get(&file.to_ascii_lowercase());
        let all = whole.chain(titles).chain(ends.into_iter().flatten());
        all.map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notesmith_core::{VaultName, VaultPath};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Not by the time, which says more about the computer.
    #[test]
    fn the_work_grows_with_the_links() {
        let work = |count: usize| {
            let notes: Vec<_> = (0..count)
                .map(|i| {
                    let path = VaultPath::new(format!("a{i}/README.md"));
                    let text = "[[README]] [x](README.md) [x](gone.md) [[gone]]";
                    notesmith_vault::parse_note(&VaultName::new("v"), &path, text)
                })
                .collect();
            let cache = VaultCache::open_in_memory().unwrap();
            cache.reindex("v", &notes).unwrap();
            let steps = Arc::new(AtomicU64::new(0));
            let counter = Arc::clone(&steps);
            let count_it = move || {
                counter.fetch_add(1, Ordering::Relaxed);
                false
            };
            cache.connection().progress_handler(10, Some(count_it));
            let (links, changes) = changes_in(&cache).unwrap();
            assert_eq!((links, changes.len()), (4 * count, 3 * count));
            steps.load(Ordering::Relaxed)
        };
        let (few, many) = (work(1000), work(4000));
        assert!(few > 0 && many < 5 * few, "{few}, {many}");
    }

    #[test]
    fn each_link_that_leads_elsewhere_has_its_reason() {
        let note = |(path, text): (&str, &str)| {
            notesmith_vault::parse_note(&VaultName::new("v"), &VaultPath::new(path), text)
        };
        let notes = [
            (
                "a/n.md",
                "---\nup: '[[m]]'\n---\n[[m]]\n[[only]]\n[[n]]\n[[gone]]\n[[t]]\n[x](only.md)\n[x](gone.md)\n[x](c.pdf)\n[[a/m#x]]\n![[STRA\u{df}E]]\n[[t.png]]\n![[c.pdf]]\n![[d.pdf]]\n",
            ),
            ("a/m.md", ""),
            ("b/m.md", ""),
            ("c/only.md", ""),
            ("c/T.md", ""),
            ("d/x.md", "---\ntitle: t\n---\n"),
            ("stra\u{df}e.md", ""),
            ("t.png.md", ""),
        ]
        .map(note);
        let (count, changes) =
            link_changes(&notes, &["T.png".to_string(), "c.pdf".to_string()]).unwrap();
        assert_eq!(count, 14);
        let found: Vec<_> = changes.iter().map(|it| (it.line, it.how)).collect();
        use LeadsElsewhere::*;
        assert_eq!(
            found,
            [
                (None, OneOfSeveral),
                (Some(4), OneOfSeveral),
                (Some(6), Somewhere),
                (Some(8), OneOfSeveral),
                (Some(9), Markdown),
                (Some(10), NoNoteInMarkdown),
                (Some(13), Somewhere),
                (Some(14), Nowhere),
                (Some(15), OtherFile),
            ]
        );
        assert!(changes.iter().all(|it| it.path == "a/n.md"));
    }
}
