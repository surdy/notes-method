//! Obsidian's metadata, field by field, and what a candidate has for each field.

use crate::json::{self, Json, Text};
use crate::rules::{self, Counts, FootnoteSections, Offsets, normalize_field};
use anyhow::bail;
use std::collections::BTreeMap;

/// The fields of one document. A field that is `None` is known to have nothing in it. A
/// field that is not there at all is one the candidate knows nothing about.
pub type Fields = BTreeMap<String, Option<Json>>;

/// The order of all properties, at every level.
pub const FRONTMATTER_ORDER: &str = "frontmatterOrder";

pub struct Obsidian {
    pub fields: Fields,
    /// Early versions of the capture tool sorted all keys.
    pub has_key_order: bool,
}

/// Read a file that the capture tool saved for the document `file`.
pub fn obsidian_fields(text: &str, file: &[u8], counts: &mut Counts) -> anyhow::Result<Obsidian> {
    fields(json::parse(text)?, file, counts)
}

/// The same for metadata that was read already.
pub fn fields(metadata: Json, file: &[u8], counts: &mut Counts) -> anyhow::Result<Obsidian> {
    let Json::Object(entries) = metadata else {
        bail!("not an object");
    };
    let offsets = Offsets::new(file);
    let mut fields = Fields::new();
    let mut has_key_order = false;
    let mut has_cache = false;
    for (name, value) in entries {
        if name != *"cache" {
            fields.insert(name.to_string(), Some(value));
            continue;
        }
        let Json::Object(cache) = value else {
            bail!("the cache is not an object");
        };
        has_cache = true;
        let sections = cache.iter().find(|(name, _)| *name == *"sections");
        let footnotes = sections.and_then(|(_, list)| FootnoteSections::find(list, &offsets));
        for (name, mut value) in cache {
            if name == *"v" && value == Json::integer(2) {
                counts.add(&rules::CACHE_VERSION, 1);
            } else if name == *"frontmatter" {
                fields.insert(name.to_string(), Some(value));
            } else {
                has_key_order |= !has_sorted_keys(&value);
                if let Some(footnotes) = &footnotes {
                    if name == *"sections" {
                        footnotes.convert_sections(&mut value, counts);
                    } else if name == *"blocks" {
                        footnotes.convert_block(&mut value, counts);
                    }
                }
                let value = normalize_field(value, &offsets, counts);
                fields.insert(name.to_string(), Some(value));
            }
        }
    }
    if !has_cache {
        bail!("no cache");
    }
    if has_key_order {
        if let Some(Some(frontmatter)) = fields.get("frontmatter") {
            let order = keys_in_order(frontmatter);
            fields.insert(FRONTMATTER_ORDER.into(), Some(order));
        }
    }
    Ok(Obsidian {
        fields,
        has_key_order,
    })
}

/// Equal but for the order of keys. An object with a key that is there twice equals nothing.
pub fn same(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::List(a), Json::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Json::Object(a), Json::Object(b)) => {
            let (keys, others) = (by_key(a), by_key(b));
            keys.len() == a.len()
                && others.len() == b.len()
                && keys.len() == others.len()
                && keys
                    .iter()
                    .all(|(key, value)| others.get(key).is_some_and(|other| same(value, other)))
        }
        _ => a == b,
    }
}

fn by_key(entries: &[(Text, Json)]) -> BTreeMap<&Text, &Json> {
    entries.iter().map(|(key, value)| (key, value)).collect()
}

pub fn keys_in_order(value: &Json) -> Json {
    fn visit(value: &Json, path: &str, keys: &mut Vec<Json>) {
        match value {
            Json::List(items) => {
                for (index, item) in items.iter().enumerate() {
                    visit(item, &format!("{path}[{index}]"), keys);
                }
            }
            Json::Object(entries) => {
                for (key, value) in entries {
                    let dot = if path.is_empty() { "" } else { "." };
                    let path = format!("{path}{dot}{key}");
                    keys.push(Json::text(&path));
                    visit(value, &path, keys);
                }
            }
            _ => {}
        }
    }
    let mut keys = Vec::new();
    visit(value, "", &mut keys);
    Json::List(keys)
}

/// Obsidian itself makes positions with `start` before `end`, so in a file that has any, all
/// keys are sorted only if the capture tool did it.
fn has_sorted_keys(value: &Json) -> bool {
    match value {
        Json::List(items) => items.iter().all(has_sorted_keys),
        Json::Object(entries) => {
            entries.is_sorted_by(|(a, _), (b, _)| a <= b)
                && entries.iter().all(|(_, value)| has_sorted_keys(value))
        }
        _ => true,
    }
}

/// In how many objects the two have the same keys in another order.
pub fn reordered(a: &Json, b: &Json) -> usize {
    match (a, b) {
        (Json::List(a), Json::List(b)) => a.iter().zip(b).map(|(a, b)| reordered(a, b)).sum(),
        (Json::Object(entries), Json::Object(others)) => {
            let same_keys = entries.len() == others.len()
                && entries
                    .iter()
                    .all(|(key, _)| others.iter().any(|(other, _)| other == key));
            let moved = entries.iter().zip(others).any(|((a, _), (b, _))| a != b);
            let inside = entries.iter().filter_map(|(key, value)| {
                let (_, other) = others.iter().find(|(other, _)| other == key)?;
                Some(reordered(value, other))
            });
            usize::from(same_keys && moved) + inside.sum::<usize>()
        }
        _ => 0,
    }
}
