//! `[task_statuses]` of `vault.toml`: statuses on top of those that Notesmith comes with.
//!
//! The file belongs to the vault, which can be from anybody. So what it says is checked here once,
//! before anything else sees it. An entry that is wrong is left out and named in
//! [`TaskStatuses::problems`], and the rest counts.

use notesmith_core::{StatusGroup, TaskStatusConfig, TaskStatusMap};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// How many statuses a vault can have of its own. No list or menu can use more.
pub const MOST_STATUSES: usize = 64;
/// In characters.
pub const LONGEST_LABEL: usize = 64;
/// In characters.
pub const LONGEST_ICON: usize = 32;
/// What is shown of a key or a reason, in characters.
const LONGEST_SHOWN: usize = 120;

/// A click on the box of a task writes one of these. If `x` was open, it could never be done.
const FIXED: [char; 3] = [' ', 'x', 'X'];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TaskStatuses {
    /// As the file has it, also what is wrong, so that saving the settings of a vault loses nothing.
    raw: Value,
    map: TaskStatusMap,
    problems: Vec<TaskStatusProblem>,
}

/// An entry that does not count, or not as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStatusProblem {
    /// Such as `task_statuses."!"`.
    pub key: String,
    pub reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    label: Option<String>,
    group: Option<StatusGroup>,
    icon: Option<String>,
}

impl TaskStatuses {
    /// The defaults with the entries of the vault.
    pub fn map(&self) -> &TaskStatusMap {
        &self.map
    }

    pub fn problems(&self) -> &[TaskStatusProblem] {
        &self.problems
    }

    /// Writes the problems to the log.
    pub fn log_problems(&self, vault_name: &str) {
        for TaskStatusProblem { key, reason } in &self.problems {
            tracing::warn!("vault.toml of {vault_name}: {key}: {reason}");
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.raw.is_null()
    }

    fn new(mut raw: Value) -> Self {
        // JSON has these, and TOML cannot say them.
        remove_nulls(&mut raw);
        let mut statuses = Self {
            raw,
            ..Self::default()
        };
        let entries = match &statuses.raw {
            Value::Null => return statuses,
            Value::Object(entries) => entries,
            _ => {
                statuses.problems.push(TaskStatusProblem {
                    key: "task_statuses".to_string(),
                    reason: "it has to be a table, so it is left out".to_string(),
                });
                return statuses;
            }
        };
        // By name, so that it does not depend on the order in which the file is read.
        let mut entries: Vec<_> = entries.iter().collect();
        entries.sort_by_key(|(key, _)| *key);
        for (key, entry) in entries.iter().take(MOST_STATUSES) {
            let mut problem = |reason: &str| {
                statuses.problems.push(TaskStatusProblem {
                    key: format!("task_statuses.\"{}\"", shown(key)),
                    reason: shown(reason),
                });
            };
            match status(key, entry, &statuses.map) {
                Ok((mark, config, reason)) => {
                    if let Some(reason) = reason {
                        problem(&reason);
                    }
                    statuses.map.statuses.insert(mark, config);
                }
                Err(reason) => problem(&format!("{reason}, so it is left out")),
            }
        }
        if entries.len() > MOST_STATUSES {
            statuses.problems.push(TaskStatusProblem {
                key: "task_statuses".to_string(),
                reason: format!(
                    "only {MOST_STATUSES} of the {} entries count",
                    entries.len()
                ),
            });
        }
        statuses
    }
}

/// The status, and what of it does not count.
fn status(
    key: &str,
    entry: &Value,
    known: &TaskStatusMap,
) -> Result<(char, TaskStatusConfig, Option<String>), String> {
    let mark = mark(key)?;
    let entry: Entry = serde_json::from_value(entry.clone()).map_err(|error| error.to_string())?;
    let known = known.statuses.get(&mark);
    let label = match &entry.label {
        Some(label) => checked_label(label)?,
        None => known.map(|it| it.label.clone()).ok_or("it has no label")?,
    };
    let group = entry
        .group
        .or(known.map(|it| it.group))
        .ok_or("it has no group, \"open\" or \"done\"")?;
    let fixed = match mark {
        ' ' => StatusGroup::Open,
        _ => StatusGroup::Done,
    };
    if FIXED.contains(&mark) && group != fixed {
        return Err("the group of this status cannot be another one".to_string());
    }
    let is_icon = |icon: &String| {
        let letters = |it: char| it.is_ascii_alphanumeric() || it == '-' || it == '_';
        !icon.is_empty() && icon.len() <= LONGEST_ICON && icon.chars().all(letters)
    };
    let mut reason = None;
    let icon = match entry.icon {
        Some(icon) if is_icon(&icon) => Some(icon),
        Some(_) => {
            reason = Some(format!(
                "its icon does not count: it has to be a name of at most {LONGEST_ICON} letters, digits, - and _"
            ));
            None
        }
        None => known.and_then(|it| it.icon.clone()),
    };
    Ok((mark, TaskStatusConfig { label, group, icon }, reason))
}

/// The character between the brackets.
fn mark(key: &str) -> Result<char, String> {
    let mut characters = key.chars();
    let (Some(mark), None) = (characters.next(), characters.next()) else {
        return Err("its name has to be a single character".to_string());
    };
    if is_unseen(mark) || matches!(mark, '[' | ']') || (mark.is_whitespace() && mark != ' ') {
        return Err("a box cannot have this character".to_string());
    }
    Ok(mark)
}

fn checked_label(label: &str) -> Result<String, String> {
    let label = label.trim();
    if label.is_empty() {
        return Err("its label is empty".to_string());
    }
    if label.chars().count() > LONGEST_LABEL {
        return Err(format!(
            "its label has more than {LONGEST_LABEL} characters"
        ));
    }
    if label.chars().any(is_unseen) {
        return Err("its label has characters that cannot be seen".to_string());
    }
    Ok(label.to_string())
}

/// Characters that control a terminal, or that change how the text around them is read.
pub fn is_unseen(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}'
        )
}

/// A text of the file for the log and for answers.
fn shown(text: &str) -> String {
    let seen = |it: char| if is_unseen(it) { '\u{fffd}' } else { it };
    let mut shown: String = text.chars().take(LONGEST_SHOWN).map(seen).collect();
    if text.chars().nth(LONGEST_SHOWN).is_some() {
        shown.push('…');
    }
    shown
}

fn remove_nulls(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|_, value| !value.is_null());
            fields.values_mut().for_each(remove_nulls);
        }
        Value::Array(values) => {
            values.retain(|value| !value.is_null());
            values.iter_mut().for_each(remove_nulls);
        }
        _ => {}
    }
}

impl<'de> Deserialize<'de> for TaskStatuses {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self::new)
    }
}

impl Serialize for TaskStatuses {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.raw.serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultConfig;

    fn read(section: &str) -> TaskStatuses {
        let text = format!("name = \"v\"\n{section}");
        toml::from_str::<VaultConfig>(&text).unwrap().task_statuses
    }

    fn reasons(statuses: &TaskStatuses) -> Vec<String> {
        let problems = statuses.problems().iter();
        problems
            .map(|it| format!("{}: {}", it.key, it.reason))
            .collect()
    }

    #[test]
    fn without_the_section_there_are_the_defaults() {
        let statuses = read("");
        assert_eq!(statuses.map(), &TaskStatusMap::default());
        assert!(statuses.problems().is_empty());
        assert_eq!(statuses, TaskStatuses::default());
    }

    #[test]
    fn entries_come_on_top_of_the_defaults() {
        let statuses = read(
            r#"
            [task_statuses]
            "!" = { label = " Needs Review ", group = "open", icon = "alert" }
            c = { label = "Closed", group = "done" }
            "-" = { group = "open" }
            "/" = { label = "Doing" }
            "#,
        );
        assert_eq!(reasons(&statuses), Vec::<String>::new());
        let map = statuses.map();
        assert_eq!(
            map.statuses.len(),
            TaskStatusMap::default().statuses.len() + 2
        );
        assert_eq!(map.label('!'), Some("Needs Review"));
        assert_eq!(map.statuses[&'!'].icon.as_deref(), Some("alert"));
        assert_eq!(map.resolve_group('c'), StatusGroup::Done);
        assert_eq!(map.resolve_group('-'), StatusGroup::Open);
        assert_eq!(map.label('-'), Some("Cancelled"));
        assert_eq!(map.label('/'), Some("Doing"));
        assert_eq!(map.statuses[&'/'].icon.as_deref(), Some("half-circle"));
    }

    #[test]
    fn a_wrong_entry_is_named_and_the_rest_counts() {
        let long = "a".repeat(LONGEST_LABEL + 1);
        let statuses = read(&format!(
            r#"
            [task_statuses]
            "!" = {{ label = "Good", group = "open" }}
            "ab" = {{ label = "Two", group = "open" }}
            "" = {{ label = "None", group = "open" }}
            "]" = {{ label = "Bracket", group = "open" }}
            "\t" = {{ label = "Tab", group = "open" }}
            "\u202E" = {{ label = "Turns the text", group = "open" }}
            "1" = {{ group = "open" }}
            "2" = {{ label = "No group" }}
            "3" = {{ label = "Other group", group = "later" }}
            "4" = {{ label = "Typing mistake", group = "open", colour = "red" }}
            "5" = {{ label = "{long}", group = "open" }}
            "6" = {{ label = "a\u001Bb", group = "open" }}
            "7" = {{ label = "  ", group = "open" }}
            "8" = 5
            "9" = {{ label = "Icon", group = "open", icon = "\" onload=\"x" }}
            "x" = {{ group = "open" }}
            " " = {{ group = "done" }}
            "X" = {{ label = "Big", group = "open" }}
            "#
        ));
        let map = statuses.map();
        let own: std::collections::BTreeSet<_> = map.statuses.keys().collect();
        let mut expected: std::collections::BTreeSet<_> = [&'!', &'9'].into();
        let default = TaskStatusMap::default();
        expected.extend(default.statuses.keys());
        assert_eq!(own, expected);
        assert_eq!(map.statuses[&'9'].icon, None);
        assert_eq!(map.resolve_group('x'), StatusGroup::Done);
        assert_eq!(map.resolve_group('X'), StatusGroup::Done);
        assert_eq!(map.resolve_group(' '), StatusGroup::Open);
        // All but the good one.
        assert_eq!(statuses.problems().len(), 17, "{:#?}", reasons(&statuses));
        let all = reasons(&statuses).join("\n");
        assert!(!all.contains(['\t', '\u{1b}', '\u{202e}']), "{all}");
        assert!(all.contains("task_statuses.\"ab\": its name has to be a single character"));
        assert!(all.contains("unknown field `colour`"), "{all}");
    }

    #[test]
    fn the_section_can_be_anything_and_the_other_settings_count() {
        for section in [
            "task_statuses = 5",
            "task_statuses = [\"a\"]",
            "[[task_statuses]]\na = 1",
        ] {
            let statuses = read(section);
            assert_eq!(statuses.map(), &TaskStatusMap::default());
            assert_eq!(statuses.problems().len(), 1, "{section}");
        }
    }

    #[test]
    fn there_is_a_limit_for_the_number_and_for_what_is_shown() {
        let mut section = "[task_statuses]\n".to_string();
        for number in 0..MOST_STATUSES + 40 {
            let mark = char::from_u32(0x4e00 + number as u32).unwrap();
            section += &format!("\"{mark}\" = {{ label = \"a\", group = \"open\" }}\n");
        }
        let statuses = read(&section);
        let default = TaskStatusMap::default().statuses.len();
        assert_eq!(statuses.map().statuses.len(), default + MOST_STATUSES);
        assert_eq!(statuses.problems().len(), 1);

        let long = "k".repeat(100_000);
        let statuses = read(&format!(
            "[task_statuses]\n{long} = {{ {long} = 1 }}\n\"!\" = {{ {long} = 1 }}"
        ));
        for problem in statuses.problems() {
            assert!(problem.key.chars().count() < 200);
            assert!(problem.reason.chars().count() < 200);
        }
        assert_eq!(statuses.problems().len(), 2);
    }

    #[test]
    fn saving_keeps_what_the_file_says() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("vault.toml");
        for section in [
            "",
            "[task_statuses]\n\"!\" = { label = \"Good\", group = \"open\" }\nab = { label = 5 }\n\" \" = 7",
            "task_statuses = 5",
            "[[task_statuses]]\na = 1",
        ] {
            let text = format!("name = \"v\"\n{section}\n");
            let config: VaultConfig = toml::from_str(&text).unwrap();
            // As the app does it.
            let config: VaultConfig =
                serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap();
            config.save_to(&path).unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            assert_eq!(
                saved.contains("task_statuses"),
                !section.is_empty(),
                "{saved}"
            );
            assert_eq!(VaultConfig::load_from(&path).unwrap(), config, "{saved}");
        }
    }

    #[test]
    fn a_request_can_have_null() {
        let config: VaultConfig = serde_json::from_value(serde_json::json!({
            "name": "v",
            "task_statuses": { "!": { "label": "a", "group": "open", "icon": null }, "c": null }
        }))
        .unwrap();
        assert!(config.task_statuses.problems().is_empty());
        toml::to_string(&config.task_statuses).unwrap();
    }
}
