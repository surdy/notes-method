//! What each save adds to a note: when it was saved, and nothing else.

use chrono::Local;
use serde_yaml::{Mapping, Value};

use crate::property_edit::with_dates;

/// [`apply_save_pipeline_with_timestamp`] with the time now.
pub fn apply_save_pipeline(content: &str) -> String {
    apply_save_pipeline_with_timestamp(content, &now_timestamp())
}

/// The note with `updated` set to this time, and `created` too if it is missing. All other bytes stay as the author wrote them.
///
/// A note without properties stays as it is. So does one whose properties cannot be read, or whose `updated` is written in a way that
/// cannot be changed safely, such as a list. A wrong date is better than a note that says something else.
pub fn apply_save_pipeline_with_timestamp(content: &str, timestamp: &str) -> String {
    with_dates(content, timestamp).unwrap_or_else(|| content.to_string())
}

fn now_timestamp() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn parse_frontmatter_mapping(raw_frontmatter: &str) -> Option<Mapping> {
    if raw_frontmatter.trim().is_empty() {
        return Some(Mapping::new());
    }

    match serde_yaml::from_str::<Value>(raw_frontmatter).ok()? {
        Value::Mapping(mapping) => Some(mapping),
        Value::Null => Some(Mapping::new()),
        _ => None,
    }
}
