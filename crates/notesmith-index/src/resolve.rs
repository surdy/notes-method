//! To which note each link leads. The rules are those of `notesmith-ofm`, which are Obsidian's. Only if no file has the name does the
//! title of a note count.
//!
//! The answer stands beside each link, and depends on all other notes. A link can only lead to a note with its last part as the name of
//! the file or as the end of the title. So after a change only the links with these names are asked for again, and the library only needs to know the notes
//! with that name.
//!
//! Files that are no notes count as well: `[[chart.png]]` leads to the picture, and only without it to a note `chart.png.md`. So the
//! cache has their paths, and no link leads to a note as long as one of them fits.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use notesmith_ofm::{Files, Resolver, normal_path};
use notesmith_vault::{Known, title_order};
use rusqlite::{Connection, OptionalExtension, params};

use crate::stop::check_not_stopping;

/// What is the same for all names that a link does not tell apart.
pub(crate) fn key_of(text: &str) -> String {
    normal_path(text).to_lowercase()
}

/// The key of the last part of a path or of what a link says.
pub(crate) fn name_key(path: &str) -> String {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    key_of(name)
}

/// What a link can say of a note: its place and its title.
#[derive(PartialEq, Eq)]
struct Named {
    path: String,
    title: Option<String>,
}

impl Named {
    /// The name keys of all links that can lead to it.
    fn keys(&self) -> impl Iterator<Item = String> {
        let file = name_key(&self.path);
        let without_end = file.strip_suffix(".md").map(str::to_string);
        let title = self.title.as_deref().map(name_key);
        [Some(file), without_end, title].into_iter().flatten()
    }
}

/// Which links a change of some notes can lead elsewhere.
pub(crate) struct Affected {
    before: Vec<(String, Option<Named>)>,
}

impl Affected {
    /// To be made before the change, with the paths of all notes that it can change.
    pub(crate) fn by<'p>(
        conn: &Connection,
        vault_name: &str,
        paths: impl IntoIterator<Item = &'p str>,
    ) -> rusqlite::Result<Self> {
        let paths: BTreeSet<_> = paths.into_iter().collect();
        let before = paths.into_iter().map(|path| {
            let named = named(conn, vault_name, path)?;
            Ok((path.to_string(), named))
        });
        Ok(Self {
            before: before.collect::<rusqlite::Result<_>>()?,
        })
    }

    /// To be called after the change, in the same transaction.
    pub(crate) fn resolve(self, conn: &Connection, vault_name: &str) -> anyhow::Result<()> {
        let mut keys = BTreeSet::new();
        for (path, before) in &self.before {
            let after = named(conn, vault_name, path)?;
            if *before != after {
                keys.extend(before.iter().chain(&after).flat_map(Named::keys));
            }
        }
        for key in &keys {
            check_not_stopping()?;
            Notes::with(conn, vault_name, key)?.resolve_all()?;
        }
        // The links in the notes themselves are new, whatever they lead to.
        let mut own: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        // The `+` keeps SQLite from the index on the names, for which it would read all links of the vault for each note.
        let mut select = conn.prepare_cached(
            "SELECT DISTINCT +name_key FROM links
             WHERE vault_name = ?1 AND source_path = ?2 AND name_key IS NOT NULL",
        )?;
        for (path, _) in &self.before {
            let rows = select.query_map([vault_name, path], |row| row.get::<_, String>(0))?;
            for key in rows {
                let key = key?;
                if !keys.contains(&key) {
                    own.entry(key).or_default().push(path);
                }
            }
        }
        for (key, sources) in &own {
            check_not_stopping()?;
            let notes = Notes::with(conn, vault_name, key)?;
            for source in sources {
                notes.resolve_in(source)?;
            }
        }
        Ok(())
    }
}

/// For all links of a vault. `check` is asked now and then whether to go on.
pub(crate) fn resolve_vault(
    conn: &Connection,
    vault_name: &str,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut select = conn.prepare(
        "SELECT DISTINCT name_key FROM links WHERE vault_name = ?1 AND name_key IS NOT NULL",
    )?;
    let keys = select.query_map([vault_name], |row| row.get::<_, String>(0))?;
    for key in keys.collect::<rusqlite::Result<Vec<_>>>()? {
        check()?;
        Notes::with(conn, vault_name, &key)?.resolve_all()?;
    }
    Ok(())
}

/// What has to be known of a vault before a note or folder moves.
pub(crate) fn known_before_move(
    conn: &Connection,
    vault_name: &str,
    links_on_disk: BTreeMap<String, PathBuf>,
) -> rusqlite::Result<Known> {
    // Without a title, a note has the name of its file for one, which moves with it. By itself SQLite would go through all notes with the
    // same title for each of them.
    let mut titles = conn.prepare_cached(
        "SELECT path, title FROM notes WHERE vault_name = ?1 AND EXISTS (
             SELECT 1 FROM fields INDEXED BY idx_fields_note_key WHERE vault_name = ?1 AND note_path = path AND key = 'title' AND value = title
         )",
    )?;
    let titles = titles.query_map([vault_name], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut links = conn.prepare_cached(
        "SELECT DISTINCT target_path FROM links INDEXED BY idx_links_source
         WHERE vault_name = ?1 AND source_path = ?2 AND name_key IS NOT NULL",
    )?;
    let links_in = links_on_disk.keys().map(|note| {
        let links = links.query_map([vault_name, note], |row| row.get(0))?;
        Ok((note.clone(), links.collect::<rusqlite::Result<_>>()?))
    });
    Ok(Known {
        links_in: links_in.collect::<rusqlite::Result<_>>()?,
        titles: titles.collect::<rusqlite::Result<_>>()?,
        links_on_disk,
    })
}

fn named(conn: &Connection, vault_name: &str, path: &str) -> rusqlite::Result<Option<Named>> {
    let mut select =
        conn.prepare_cached("SELECT path, title FROM notes WHERE vault_name = ?1 AND path = ?2")?;
    let found = select.query_row([vault_name, path], |row| {
        Ok(Named {
            path: row.get(0)?,
            title: row.get(1)?,
        })
    });
    found.optional()
}

/// Takes files that are no notes out of the cache and puts others in. In a transaction of the caller.
pub(crate) fn change_other_files(
    conn: &Connection,
    vault_name: &str,
    removed: &[String],
    added: &[String],
) -> anyhow::Result<()> {
    let mut keys = BTreeSet::new();
    let mut remove =
        conn.prepare_cached("DELETE FROM other_files WHERE vault_name = ?1 AND path = ?2")?;
    for path in removed {
        remove.execute([vault_name, path])?;
        keys.insert(name_key(path));
    }
    let mut add = conn.prepare_cached(
        "INSERT OR REPLACE INTO other_files (vault_name, path, name_key) VALUES (?1, ?2, ?3)",
    )?;
    for path in added {
        let key = name_key(path);
        add.execute([vault_name, path, &key])?;
        keys.insert(key);
    }
    let mut is_linked = conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM links WHERE vault_name = ?1 AND name_key = ?2)",
    )?;
    for key in &keys {
        check_not_stopping()?;
        if is_linked.query_row([vault_name, key], |row| row.get(0))? {
            Notes::with(conn, vault_name, key)?.resolve_all()?;
        }
    }
    Ok(())
}

/// For each note that some links find by a name that a file can have as well, such as `chart.png`: its path and the key of the name.
fn for_each_like_a_file(
    conn: &Connection,
    vault_name: &str,
    mut with: impl FnMut(&str, &str) -> rusqlite::Result<()>,
) -> rusqlite::Result<()> {
    let mut select = conn.prepare_cached(
        "SELECT path, name_key, title_key FROM notes
         WHERE vault_name = ?1 AND (name_key LIKE '%.%.md' OR title_key LIKE '%.%')
         ORDER BY path",
    )?;
    let mut rows = select.query([vault_name])?;
    while let Some(row) = rows.next()? {
        let (path, file): (String, String) = (row.get(0)?, row.get(1)?);
        let title: Option<String> = row.get(2)?;
        let file = file.strip_suffix(".md").unwrap_or_default();
        let title = title.as_deref().map(name_key).unwrap_or_default();
        for key in [file, title.as_str()] {
            if !key.is_empty() {
                with(&path, key)?;
            }
        }
    }
    Ok(())
}

/// The other files with the name of a note or its title, by the path of the first such note. Whoever resolves links on his own has to
/// know them, and needs no others. Each is there once, as thousands of notes and files can have one name.
pub(crate) fn files_like_notes(
    conn: &Connection,
    vault_name: &str,
) -> rusqlite::Result<HashMap<String, BTreeSet<String>>> {
    let mut all: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut select = conn
        .prepare_cached("SELECT path FROM other_files WHERE vault_name = ?1 AND name_key = ?2")?;
    let mut known = HashSet::new();
    for_each_like_a_file(conn, vault_name, |note, key| {
        if !known.insert(key.to_string()) {
            return Ok(());
        }
        for file in select.query_map([vault_name, key], |row| row.get(0))? {
            all.entry(note.to_string()).or_default().insert(file?);
        }
        Ok(())
    })?;
    Ok(all)
}

/// The files to which a link with this key can lead.
struct Notes<'a> {
    conn: &'a Connection,
    vault_name: &'a str,
    key: &'a str,
    files: Files,
    /// The paths in the vault, by how [`Files`] writes them, and whether it is a note.
    paths: HashMap<String, (String, bool)>,
}

struct Row {
    id: i64,
    source: String,
    target: String,
    to: To,
}

/// Where a link leads.
#[derive(Clone, PartialEq)]
enum To {
    Note(String),
    OtherFile,
    Nowhere,
}

impl<'a> Notes<'a> {
    fn with(conn: &'a Connection, vault_name: &'a str, key: &'a str) -> rusqlite::Result<Self> {
        let mut select = conn.prepare_cached(
            "SELECT path, 1 FROM notes WHERE vault_name = ?1 AND name_key IN (?2, ?2 || '.md')
             UNION ALL SELECT path, 0 FROM other_files WHERE vault_name = ?1 AND name_key = ?2",
        )?;
        let found = select.query_map([vault_name, key], |row| Ok((row.get(0)?, row.get(1)?)))?;
        // Not by SQLite, which would go through all notes for that.
        let mut found = found.collect::<rusqlite::Result<Vec<(String, bool)>>>()?;
        found.sort_unstable();
        let mut paths = HashMap::new();
        for (path, is_note) in found {
            let normal = normal_path(&path);
            // Two files can have names that only the disk tells apart. Then it is the one that is written as the library does, or else the
            // first by the alphabet. The reading view and the app do the same.
            if normal == path || !paths.contains_key(&normal) {
                paths.insert(normal, (path, is_note));
            }
        }
        Ok(Self {
            conn,
            vault_name,
            key,
            files: Files::new(paths.keys().map(String::as_str)),
            paths,
        })
    }

    fn resolve_all(&self) -> rusqlite::Result<()> {
        self.resolve(
            "SELECT rowid, source_path, target_path, resolved_path, is_to_other FROM links
             WHERE vault_name = ?1 AND name_key = ?2",
            params![self.vault_name, self.key],
        )
    }

    fn resolve_in(&self, source: &str) -> rusqlite::Result<()> {
        self.resolve(
            "SELECT rowid, source_path, target_path, resolved_path, is_to_other FROM links
             WHERE vault_name = ?1 AND name_key = ?2 AND source_path = ?3",
            params![self.vault_name, self.key, source],
        )
    }

    fn resolve(&self, select: &str, which: impl rusqlite::Params) -> rusqlite::Result<()> {
        let mut select = self.conn.prepare_cached(select)?;
        let rows = select.query_map(which, |row| {
            Ok(Row {
                id: row.get(0)?,
                source: row.get(1)?,
                target: row.get(2)?,
                to: match (row.get(3)?, row.get(4)?) {
                    (Some(note), _) => To::Note(note),
                    (None, true) => To::OtherFile,
                    (None, false) => To::Nowhere,
                },
            })
        })?;
        // By what the link says. It is the same for all notes that have it.
        let mut titles: HashMap<String, Option<String>> = HashMap::new();
        let mut update = self.conn.prepare_cached(
            "UPDATE links SET resolved_path = ?2, is_to_other = ?3 WHERE rowid = ?1",
        )?;
        for row in rows.collect::<rusqlite::Result<Vec<_>>>()? {
            let file = self.files.file(&row.source, &row.target);
            let to = match file.and_then(|file| self.paths.get(&file)) {
                Some((note, true)) => To::Note(note.clone()),
                Some((_, false)) => To::OtherFile,
                None => {
                    let titled = match titles.get(&row.target) {
                        Some(known) => known.clone(),
                        None => {
                            let found = self.by_title(&row.target)?;
                            titles.insert(row.target, found.clone());
                            found
                        }
                    };
                    titled.map_or(To::Nowhere, To::Note)
                }
            };
            if to != row.to {
                let (note, is_to_other) = match to {
                    To::Note(note) => (Some(note), false),
                    To::OtherFile => (None, true),
                    To::Nowhere => (None, false),
                };
                update.execute(params![row.id, note, is_to_other])?;
            }
        }
        Ok(())
    }

    /// The note with this title. If there are more, one that is written with the same capitals, and then the one with the shortest path.
    fn by_title(&self, title: &str) -> rusqlite::Result<Option<String>> {
        let mut select = self.conn.prepare_cached(
            "SELECT path, title FROM notes WHERE vault_name = ?1 AND title_key = ?2",
        )?;
        let rows = select.query_map([self.vault_name, &key_of(title)], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let best = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let best = best
            .into_iter()
            .min_by_key(|(path, other)| title_order(title, other, path));
        Ok(best.map(|(path, _)| path))
    }
}
