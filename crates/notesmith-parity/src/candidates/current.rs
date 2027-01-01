//! What Notesmith does today: `notesmith-html` as the daemon calls it, and what the vault
//! parser and the index extract.

use super::{Candidate, Renderer};
use crate::corpus::{Document, Vault};
use crate::json::Json;
use crate::metadata::Fields;
use anyhow::{Context, anyhow};
use notesmith_core::{Link, LinkType, Note, SourcePosition, VaultName, VaultPath};
use notesmith_index::{CacheIndexer, schema::create_schema};
use rusqlite::{Connection, Row};
use serde_yaml::Value;
use std::collections::BTreeMap;
use std::panic::catch_unwind;

pub struct Current;

impl Candidate for Current {
    fn name(&self) -> &'static str {
        "current"
    }

    fn open<'a>(&'a self, vault: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(Open::new(vault))
    }
}

struct Open {
    vault: String,
    /// What could be parsed. The daemon, too, leaves out a note that it cannot read.
    notes: BTreeMap<String, Result<Note, String>>,
    index: anyhow::Result<Connection>,
}

impl Open {
    fn new(vault: &Vault) -> Self {
        let name = VaultName::new(&vault.name);
        let read = |path: &str, text: &str| {
            let path = VaultPath::new(path);
            catch_unwind(|| notesmith_vault::parse_note(&name, &path, text))
                .map_err(|_| "the vault parser panicked".to_string())
        };
        let notes: BTreeMap<_, _> = vault
            .documents
            .iter()
            .map(|document| {
                let note = text(document)
                    .map_err(|error| error.to_string())
                    .and_then(|text| read(&document.path, text));
                (document.path.clone(), note)
            })
            .collect();
        // They are no cases, but links lead to them.
        let made: Vec<_> = (vault.made.iter())
            .filter_map(|(path, text)| read(path, text).ok())
            .collect();
        Self {
            vault: vault.name.clone(),
            index: index(&vault.name, notes.values().flatten().chain(&made)),
            notes,
        }
    }

    /// The answer to a query about one note.
    fn query<T>(
        &self,
        sql: &str,
        path: &str,
        read: fn(&Row) -> rusqlite::Result<T>,
    ) -> anyhow::Result<Vec<T>> {
        let index = self
            .index
            .as_ref()
            .map_err(|error| anyhow!("no index: {error:#}"))?;
        let mut statement = index.prepare(sql)?;
        let rows = statement.query_map([&self.vault, path], read)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn index<'a>(vault: &str, notes: impl Iterator<Item = &'a Note>) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    create_schema(&connection)?;
    let notes: Vec<_> = notes.cloned().collect();
    CacheIndexer::new(&connection).index_all(vault, &notes)?;
    Ok(connection)
}

fn text(document: &Document) -> anyhow::Result<&str> {
    let file = document.file.as_ref().map_err(|error| anyhow!("{error}"))?;
    std::str::from_utf8(file).context("the vault engine does not read files that are not UTF-8")
}

impl Renderer for Open {
    // As `render_note_html` in notesmith-http does it.
    fn html(&self, document: &Document, strict_line_breaks: bool) -> anyhow::Result<String> {
        let body = notesmith_html::strip_frontmatter(text(document)?);
        Ok(notesmith_html::render_to_html_opts(
            body,
            !strict_line_breaks,
        ))
    }

    /// Not here, because there is no counterpart: headings, sections, footnotes, footnoteRefs,
    /// frontmatterPosition, and resolvedLinks, since the index stores no resolved path.
    fn metadata(&self, document: &Document) -> anyhow::Result<Fields> {
        let note = self.notes.get(&document.path).context("not in the vault")?;
        let note = note.as_ref().map_err(|error| anyhow!("{error}"))?;
        // Places in a `Note` count from the start of the file.
        let source = Source {
            text: text(document)?,
        };
        let path = document.path.as_str();

        let frontmatter = note.frontmatter.as_ref().map(|frontmatter| {
            // A hash map, so the order of the properties is already lost.
            let fields: BTreeMap<_, _> = frontmatter.fields.iter().collect();
            Json::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.as_str().into(), yaml(value)))
                    .collect(),
            )
        });
        let frontmatter_links: Vec<(String, Option<String>)> = self.query(
            "SELECT raw_target, link_text FROM links WHERE vault_name = ?1 AND source_path = ?2
             AND source = 'frontmatter' ORDER BY raw_target, link_text",
            path,
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let frontmatter_links = frontmatter_links
            .into_iter()
            .map(|(target, text)| {
                let mut fields = vec![("link".into(), Json::text(target))];
                fields.extend(text.map(|text| ("displayText".into(), Json::text(text))));
                Json::Object(fields)
            })
            .collect();
        // Those of the text, as in the list of Obsidian. It has the tags of the properties only in `frontmatter`. A `Note` does not say where they are.
        let tags = note.text_tags.iter();
        let tags = tags
            .map(|tag| Json::object([("tag", Json::text(format!("#{tag}")))]))
            .collect();
        let mut unresolved: BTreeMap<String, i128> = BTreeMap::new();
        for target in self.query(
            "SELECT raw_target FROM v_dangling_links WHERE vault_name = ?1 AND source_path = ?2",
            path,
            |row| row.get(0),
        )? {
            *unresolved.entry(target).or_default() += 1;
        }
        let unresolved = unresolved
            .into_iter()
            .map(|(target, count)| (target.as_str().into(), Json::integer(count)))
            .collect();

        let links = |wanted: fn(&LinkType) -> bool| {
            let links = note.links.iter().filter(|link| wanted(&link.link_type));
            links.map(|link| source.link(link)).collect()
        };
        // Obsidian lists every item, Notesmith only tasks.
        let items = note.tasks.iter().map(|task| {
            Json::object([
                ("position", source.position(&task.position)),
                ("task", Json::text(task.status_char.to_string())),
            ])
        });
        let blocks = note.blocks.iter().filter_map(|block| {
            let id = block.block_id.as_deref()?;
            let position = source.position(&block.position);
            let block = Json::object([("id", Json::text(id)), ("position", position)]);
            Some((id.into(), block))
        });
        let blocks: Vec<_> = blocks.collect();

        Ok(Fields::from([
            // Obsidian has this list, if only an empty one, whenever there is frontmatter.
            (
                "frontmatterLinks".into(),
                frontmatter
                    .is_some()
                    .then_some(Json::List(frontmatter_links)),
            ),
            ("frontmatter".into(), frontmatter),
            // Obsidian does not list links to other sites.
            (
                "links".into(),
                list(links(|kind| {
                    !matches!(kind, LinkType::Embed | LinkType::ExternalLink)
                })),
            ),
            (
                "embeds".into(),
                list(links(|kind| matches!(kind, LinkType::Embed))),
            ),
            ("tags".into(), list(tags)),
            ("listItems".into(), list(items.collect())),
            (
                "blocks".into(),
                (!blocks.is_empty()).then_some(Json::Object(blocks)),
            ),
            ("unresolvedLinks".into(), Some(Json::Object(unresolved))),
        ]))
    }
}

/// Obsidian leaves out a list that has nothing in it.
fn list(items: Vec<Json>) -> Option<Json> {
    (!items.is_empty()).then_some(Json::List(items))
}

struct Source<'a> {
    text: &'a str,
}

impl Source<'_> {
    fn position(&self, position: &SourcePosition) -> Json {
        let start = position.offset;
        let end = start + position.length;
        Json::object([
            ("start", Json::integer(start as i128)),
            ("end", Json::integer(end as i128)),
        ])
    }

    fn link(&self, link: &Link) -> Json {
        let start = link.position.offset;
        let original = self.text.get(start..start + link.position.length);
        let target = match link.link_type {
            LinkType::Anchor => format!("#{}", link.target),
            _ => link.target.clone(),
        };
        let mut fields = vec![
            ("link".into(), Json::text(target)),
            ("original".into(), Json::text(original.unwrap_or_default())),
            ("position".into(), self.position(&link.position)),
        ];
        if let Some(text) = &link.display_text {
            fields.push(("displayText".into(), Json::text(text)));
        }
        Json::Object(fields)
    }
}

/// YAML as JavaScript would hold it.
fn yaml(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(flag) => Json::Bool(*flag),
        Value::Number(number) => match (number.as_i64(), number.as_u64()) {
            (Some(number), _) => Json::integer(number.into()),
            (_, Some(number)) => Json::integer(number.into()),
            _ => Json::float(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => Json::text(text),
        Value::Sequence(items) => Json::List(items.iter().map(yaml).collect()),
        Value::Mapping(entries) => Json::Object(
            entries
                .iter()
                .map(|(key, value)| {
                    let key = match yaml(key) {
                        Json::Text(key) => key,
                        other => other.to_string().as_str().into(),
                    };
                    (key, yaml(value))
                })
                .collect(),
        ),
        Value::Tagged(tagged) => {
            Json::object([(tagged.tag.to_string().as_str(), yaml(&tagged.value))])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus;
    use notesmith_index::VaultCache;
    use notesmith_ofm::normal_path;
    use notesmith_vault::can_be_other_file;
    use serde_json::value::RawValue;
    use std::path::Path;

    /// `unresolvedLinks` only tells whether links lead somewhere. This is about where, for those to notes: the index does not say to which
    /// other file one leads.
    #[test]
    fn links_lead_to_the_notes_that_obsidian_says() {
        const IN_TEXTS: [&str; 3] = [
            "link-properties/embed.md",
            "link-properties/text-with-more.md",
            "properties/boundary-link-in-list.md",
        ];
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut wrong = Vec::new();
        let (mut count, mut to_others) = (0, 0);
        for vault in corpus::load(&repository).unwrap() {
            let name = VaultName::new(&vault.name);
            let texts = vault.documents.iter();
            let texts = texts.filter_map(|it| Some((&it.path, text(it).ok()?)));
            let made = vault.made.iter().map(|(path, text)| (path, text.as_str()));
            let notes = texts.chain(made).map(|(path, text)| {
                notesmith_vault::parse_note(&name, &VaultPath::new(path), text)
            });
            let notes: Vec<_> = notes.collect();
            let others = vault.files.iter().filter(|path| can_be_other_file(path));
            let others: Vec<_> = others.cloned().collect();
            let cache = VaultCache::open_in_memory().unwrap();
            cache.set_other_files(&vault.name, &others, &[]).unwrap();
            cache.reindex(&vault.name, &notes).unwrap();

            let index = cache.connection();
            let mut select = index
                .prepare(
                    // One that says no more than `#Heading` leads to its own note, and the index has no target for it.
                    "SELECT iif(target_path IS NULL, source_path, resolved_path), is_to_other
                     FROM links WHERE source_path = ?1 AND kind <> 'external_link'",
                )
                .unwrap();
            for document in &vault.documents {
                let Ok(metadata) = &document.metadata else {
                    continue;
                };
                // Others of the fields can be nested too deep for a `Value`.
                let metadata: BTreeMap<&str, &RawValue> = serde_json::from_str(metadata).unwrap();
                let resolved = metadata.get("resolvedLinks").map_or("{}", |it| it.get());
                let resolved: BTreeMap<String, u64> = serde_json::from_str(resolved).unwrap();
                let (mut wanted, mut wanted_others) = (BTreeMap::new(), 0);
                for (path, times) in resolved {
                    if can_be_other_file(&path) {
                        wanted_others += times;
                    } else {
                        wanted.insert(path, times);
                    }
                }
                let (mut found, mut found_others) = (BTreeMap::new(), 0);
                let rows = select.query_map([&document.path], |row| {
                    Ok((row.get::<_, Option<String>>(0)?, row.get::<_, bool>(1)?))
                });
                for (note, is_to_other) in rows.unwrap().map(Result::unwrap) {
                    if let Some(note) = note {
                        *found.entry(normal_path(&note)).or_default() += 1;
                    }
                    found_others += u64::from(is_to_other);
                }
                count += wanted.values().sum::<u64>();
                to_others += wanted_others;
                // Difference 29: these have a link inside a longer text of a property.
                let has_more = IN_TEXTS.contains(&document.path.as_str());
                if has_more == ((&found, found_others) == (&wanted, wanted_others)) {
                    let (vault, path) = (&vault.name, &document.path);
                    wrong.push(format!(
                        "{vault}/{path}: {found:?} {found_others}, but {wanted:?} {wanted_others}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{} of {count}: {wrong:#?}", wrong.len());
        assert!(count > 500 && to_others > 20, "{count} {to_others}");
    }

    /// Notes that git cannot hold were there for Obsidian.
    #[test]
    fn a_link_leads_to_a_note_that_is_no_file_of_the_corpus() {
        let missing = || Err("not captured".to_string());
        let note = Document {
            path: "a.md".into(),
            file: Ok("[[Made]] [[Missing]]".into()),
            pages: [missing(), missing()],
            metadata: Err("not captured".into()),
        };
        let mut vault = Vault {
            name: "v".into(),
            by_feature: false,
            documents: vec![note],
            files: vec!["a.md".into()],
            made: BTreeMap::new(),
            rejected: Vec::new(),
            drift: Vec::new(),
        };
        let unresolved = |vault: &Vault| {
            let fields = Current.open(vault).metadata(&vault.documents[0]).unwrap();
            fields["unresolvedLinks"].as_ref().map(ToString::to_string)
        };
        assert_eq!(unresolved(&vault).as_deref(), Some("{Made: 1, Missing: 1}"));
        vault.made.insert("Made.md".into(), String::new());
        assert_eq!(unresolved(&vault).as_deref(), Some("{Missing: 1}"));
    }
}
