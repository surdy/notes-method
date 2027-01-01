//! The properties of a note as the index has them, for lists of notes.

use rusqlite::{Connection, params};
use serde_json::{Map, Value};

/// The properties of a note, and its tags.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteProperties {
    /// By their names. `tags` has [`Self::tags`], whatever the note calls them, and is empty if none of what it has there is a tag.
    pub fields: Map<String, Value>,
    /// All tags of the note, also those in its text, sorted. They have no `#`.
    pub tags: Vec<String>,
}

/// Reads the properties of one note.
pub fn note_properties(
    conn: &Connection,
    vault_name: &str,
    path: &str,
) -> rusqlite::Result<NoteProperties> {
    let mut select = conn.prepare_cached(
        "SELECT key, value, value_type FROM fields WHERE vault_name = ?1 AND note_path = ?2 ORDER BY key",
    )?;
    let rows = select.query_map(params![vault_name, path], |row| {
        let value: String = row.get(1)?;
        Ok((row.get(0)?, json_value(&value, &row.get::<_, String>(2)?)))
    })?;
    let mut fields = rows.collect::<rusqlite::Result<Map<String, Value>>>()?;
    let mut select = conn.prepare_cached(
        "SELECT tag FROM tags WHERE vault_name = ?1 AND note_path = ?2 ORDER BY tag",
    )?;
    let rows = select.query_map(params![vault_name, path], |row| row.get(0))?;
    let tags = rows.collect::<rusqlite::Result<Vec<String>>>()?;
    if !tags.is_empty() || fields.contains_key("tags") {
        fields.insert("tags".to_string(), Value::from(tags.clone()));
    }
    Ok(NoteProperties { fields, tags })
}

/// The index has lists as YAML, which it has written itself.
fn json_value(value: &str, value_type: &str) -> Value {
    let text = || Value::from(value);
    match value_type {
        "boolean" => Value::from(value == "true"),
        "number" => {
            let whole = value.parse::<i64>().map(Value::from);
            let whole = whole.or_else(|_| value.parse::<u64>().map(Value::from));
            whole.unwrap_or_else(|_| value.parse::<f64>().map_or_else(|_| text(), Value::from))
        }
        "list" => serde_yaml::from_str(value).unwrap_or_else(|_| text()),
        _ => text(),
    }
}
