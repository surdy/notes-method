//! Which links lead elsewhere since the index goes by the rules of `notesmith-ofm` (#326). `notesmith vault index-changes` reports it.
//!
//! Before, a link counted for each note with its title, its path or the end of its path. A link to its own note led nowhere. All of
//! this can go when nobody comes from a version of before any more.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use notesmith_core::Note;

use crate::VaultCache;

/// How it is another one. A link has one of these at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeadsElsewhere {
    /// It led to notes, and leads to none now. There should not be any.
    Nowhere,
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
            Self::Nowhere => "led to a note, and to none now",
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

/// How many links there are that could lead to a note, and which of them lead elsewhere, by note and line.
pub fn link_changes(notes: &[Note]) -> anyhow::Result<(usize, Vec<LinkChange>)> {
    const VAULT: &str = "v";
    let cache = VaultCache::open_in_memory()?;
    cache.reindex(VAULT, notes)?;
    let conn = cache.connection();
    let mut select = conn.prepare("SELECT path, title FROM notes")?;
    let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let before = Before::of(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    let mut select = conn.prepare(
        "SELECT l.source_path, l.line_number, l.target_path, l.is_markdown, l.resolved_path,
                EXISTS (SELECT 1 FROM v_dangling_links d WHERE d.source_path = l.source_path AND d.raw_target = l.raw_target)
         FROM links l WHERE l.target_path IS NOT NULL ORDER BY l.source_path, l.line_number",
    )?;
    let mut rows = select.query([])?;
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
                None if row.get(5)? => Some(LeadsElsewhere::NoNoteInMarkdown),
                None => None,
            }
        } else {
            how(&before.leads(&path, &target), now.as_deref())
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

fn how(before: &BTreeSet<&str>, now: Option<&str>) -> Option<LeadsElsewhere> {
    match now {
        None if before.is_empty() => None,
        None => Some(LeadsElsewhere::Nowhere),
        Some(_) if before.is_empty() => Some(LeadsElsewhere::Somewhere),
        Some(now) if !before.contains(now) => Some(LeadsElsewhere::Another),
        Some(_) if before.len() > 1 => Some(LeadsElsewhere::OneOfSeveral),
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

    fn leads(&self, source: &str, target: &str) -> BTreeSet<&str> {
        let file = format!("{target}.md");
        let whole = [target, &file].map(|it| self.paths.get_key_value(it));
        let whole = whole.into_iter().flatten().map(|(path, ())| path);
        let titles = self.titles.get(target).into_iter().flatten();
        let ends = self.ends.get(&file.to_ascii_lowercase());
        let all = whole.chain(titles).chain(ends.into_iter().flatten());
        all.map(String::as_str).filter(|it| *it != source).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notesmith_core::{VaultName, VaultPath};

    #[test]
    fn each_link_that_leads_elsewhere_has_its_reason() {
        let note = |(path, text): (&str, &str)| {
            notesmith_vault::parse_note(&VaultName::new("v"), &VaultPath::new(path), text)
        };
        let notes = [
            (
                "a/n.md",
                "---\nup: '[[m]]'\n---\n[[m]]\n[[only]]\n[[n]]\n[[gone]]\n[[t]]\n[x](only.md)\n[x](gone.md)\n[x](c.pdf)\n[[a/m#x]]\n![[STRA\u{df}E]]\n",
            ),
            ("a/m.md", ""),
            ("b/m.md", ""),
            ("c/only.md", ""),
            ("c/T.md", ""),
            ("d/x.md", "---\ntitle: t\n---\n"),
            ("stra\u{df}e.md", ""),
        ]
        .map(note);
        let (count, changes) = link_changes(&notes).unwrap();
        assert_eq!(count, 11);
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
            ]
        );
        assert!(changes.iter().all(|it| it.path == "a/n.md"));
    }
}
