//! To which note each link leads. The rules are those of `notesmith-ofm`, which are Obsidian's. Only if no file has the name does the
//! title of a note count, and only for a wikilink.
//!
//! The answer stands beside each link, and depends on all other notes. A link can only lead to a note with its last part as the name of
//! the file or as the end of the title. So after a change only the links with these names are asked for again, and the library only needs to know the notes
//! with that name.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use notesmith_ofm::{Files, Resolver, normal_path};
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
        let mut select = conn.prepare_cached(
            "SELECT DISTINCT name_key FROM links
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

/// The notes to whose file a link with this key can lead.
struct Notes<'a> {
    conn: &'a Connection,
    vault_name: &'a str,
    key: &'a str,
    files: Files,
    /// The paths in the vault, by how [`Files`] writes them.
    paths: HashMap<String, String>,
}

struct Row {
    id: i64,
    source: String,
    target: String,
    is_markdown: bool,
    resolved: Option<String>,
}

impl<'a> Notes<'a> {
    fn with(conn: &'a Connection, vault_name: &'a str, key: &'a str) -> rusqlite::Result<Self> {
        let mut select = conn.prepare_cached(
            "SELECT path FROM notes WHERE vault_name = ?1 AND name_key IN (?2, ?2 || '.md')",
        )?;
        let found = select.query_map([vault_name, key], |row| row.get::<_, String>(0))?;
        let mut paths = HashMap::new();
        for path in found {
            let path = path?;
            let normal = normal_path(&path);
            // Two files can have names that only the disk tells apart. Then it is the one that is written as the library does.
            if normal == path || !paths.contains_key(&normal) {
                paths.insert(normal, path);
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
            "SELECT rowid, source_path, target_path, is_markdown, resolved_path FROM links
             WHERE vault_name = ?1 AND name_key = ?2",
            params![self.vault_name, self.key],
        )
    }

    fn resolve_in(&self, source: &str) -> rusqlite::Result<()> {
        self.resolve(
            "SELECT rowid, source_path, target_path, is_markdown, resolved_path FROM links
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
                is_markdown: row.get(3)?,
                resolved: row.get(4)?,
            })
        })?;
        // By what the link says. It is the same for all notes that have it.
        let mut titles: HashMap<String, Option<String>> = HashMap::new();
        let mut update = self
            .conn
            .prepare_cached("UPDATE links SET resolved_path = ?2 WHERE rowid = ?1")?;
        for row in rows.collect::<rusqlite::Result<Vec<_>>>()? {
            let file = self.files.file(&row.source, &row.target);
            let resolved = match file {
                Some(file) => self.paths.get(&file).cloned(),
                None if row.is_markdown => None,
                None => match titles.get(&row.target) {
                    Some(known) => known.clone(),
                    None => {
                        let found = self.by_title(&row.target)?;
                        titles.insert(row.target, found.clone());
                        found
                    }
                },
            };
            if resolved != row.resolved {
                update.execute(params![row.id, resolved])?;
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
        let wanted = normal_path(title);
        let best = best.into_iter().min_by_key(|(path, title)| {
            let is_other = normal_path(title) != wanted;
            (is_other, path.encode_utf16().count(), path.clone())
        });
        Ok(best.map(|(path, _)| path))
    }
}
