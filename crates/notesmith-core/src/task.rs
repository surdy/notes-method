use crate::link::SourcePosition;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A parsed task from a note.
/// Status is stored as raw character + resolved group for maximum flexibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    /// The raw checkbox character (e.g., ' ', 'x', '/', 'b', 'w', 'h', '-')
    pub status_char: char,
    /// Resolved status group: "open" or "done"
    pub status_group: StatusGroup,
    /// The task text content (without the checkbox)
    pub content: String,
    /// Its line. In a `Note` it counts from the start of the file, unlike the positions of links and the like,
    /// which count from the end of the properties.
    pub position: SourcePosition,
    /// Inline fields on the task line (e.g., [due:: 2026-06-01])
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub inline_fields: HashMap<String, String>,
    /// Content hash for anchoring (blake3 of the task line)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// Where the character in its box is, in bytes of the file. No two tasks of a note have the same.
    /// Only for the index, so it is not in JSON.
    #[serde(skip)]
    pub mark: usize,
    /// Its line as it is in the file, with its marker and all before it. Of several tasks on one line, each has
    /// its part of it. Only for the index, too.
    #[serde(skip)]
    pub source: String,
}

/// The two status groups. Users can add any character and map it to a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusGroup {
    Open,
    Done,
}

impl StatusGroup {
    pub fn is_open(&self) -> bool {
        matches!(self, StatusGroup::Open)
    }
}

/// Configuration for a single task status character
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskStatusConfig {
    pub label: String,
    pub group: StatusGroup,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// The full task status configuration mapping characters to their meanings
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskStatusMap {
    #[serde(flatten)]
    pub statuses: HashMap<char, TaskStatusConfig>,
}

impl Default for TaskStatusMap {
    fn default() -> Self {
        let mut statuses = HashMap::new();
        statuses.insert(
            ' ',
            TaskStatusConfig {
                label: "Todo".into(),
                group: StatusGroup::Open,
                icon: Some("circle".into()),
            },
        );
        statuses.insert(
            'x',
            TaskStatusConfig {
                label: "Done".into(),
                group: StatusGroup::Done,
                icon: Some("check".into()),
            },
        );
        statuses.insert(
            '/',
            TaskStatusConfig {
                label: "In Progress".into(),
                group: StatusGroup::Open,
                icon: Some("half-circle".into()),
            },
        );
        statuses.insert(
            'b',
            TaskStatusConfig {
                label: "Blocked".into(),
                group: StatusGroup::Open,
                icon: Some("stop".into()),
            },
        );
        statuses.insert(
            'w',
            TaskStatusConfig {
                label: "Waiting".into(),
                group: StatusGroup::Open,
                icon: Some("clock".into()),
            },
        );
        statuses.insert(
            'h',
            TaskStatusConfig {
                label: "On Hold".into(),
                group: StatusGroup::Open,
                icon: Some("pause".into()),
            },
        );
        statuses.insert(
            '-',
            TaskStatusConfig {
                label: "Cancelled".into(),
                group: StatusGroup::Done,
                icon: Some("dash".into()),
            },
        );
        Self { statuses }
    }
}

/// The names by which programs ask for the statuses that Notesmith comes with. They stay,
/// whatever label a vault gives these characters.
const NAMES: [(char, &str); 7] = [
    (' ', "todo"),
    ('/', "in_progress"),
    ('b', "blocked"),
    ('w', "waiting"),
    ('h', "on_hold"),
    ('x', "done"),
    ('-', "cancelled"),
];

impl TaskStatusMap {
    /// Resolve the status group for a given character.
    /// A capital letter without a status counts as the small one, and unknown characters as "open".
    pub fn resolve_group(&self, c: char) -> StatusGroup {
        self.statuses
            .get(&c)
            .or_else(|| self.statuses.get(&c.to_ascii_lowercase()))
            .map(|cfg| cfg.group)
            .unwrap_or(StatusGroup::Open)
    }

    /// The name of a status in lists and requests. One that a vault adds has that of its label,
    /// such as `needs_review` for "Needs Review". Without a name of its own, it is the character.
    pub fn name(&self, c: char) -> String {
        let name = NAMES.iter().find(|(mark, _)| *mark == c);
        if let Some((_, name)) = name {
            return name.to_string();
        }
        if c == 'X' {
            return "done".to_string();
        }
        let name = self.name_by_label(c);
        // Of several with the same label, one has the name.
        let is_first = |name: &String| {
            let mut before = self.statuses.keys().filter(|other| **other < c);
            !before.any(|other| self.name_by_label(*other).as_ref() == Some(name))
        };
        name.filter(is_first).unwrap_or_else(|| c.to_string())
    }

    /// [`Self::name`] for the rows of a list, which have the character as a text. Works out each once.
    pub fn names(&self) -> impl FnMut(&str) -> String + '_ {
        let mut names = HashMap::new();
        move |mark| {
            let mark = mark.chars().next().unwrap_or(' ');
            let name = names.entry(mark).or_insert_with(|| self.name(mark));
            name.clone()
        }
    }

    /// Only letters, digits and `_`, so it is safe wherever a name can be.
    fn name_by_label(&self, c: char) -> Option<String> {
        if c == 'X' || NAMES.iter().any(|(mark, _)| *mark == c) {
            return None;
        }
        let label = self.label(c)?.to_lowercase();
        let words = label.split(|it: char| !it.is_alphanumeric());
        let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
        let name = words.join("_");
        // A single character stands for itself.
        let is_taken = name.chars().count() < 2 || NAMES.iter().any(|(_, known)| *known == name);
        (!is_taken).then_some(name)
    }

    /// The character for the name of a status, or for the character itself.
    pub fn by_name(&self, name: &str) -> Result<char, String> {
        if let Some((mark, _)) = NAMES.iter().find(|(_, known)| *known == name) {
            return Ok(*mark);
        }
        let mut characters = name.chars();
        if let (Some(mark), None) = (characters.next(), characters.next()) {
            return Ok(mark);
        }
        let mut own: Vec<_> = self.statuses.keys().copied().collect();
        own.sort_unstable();
        own.retain(|mark| self.name_by_label(*mark).is_some());
        if let Some(mark) = own.iter().find(|mark| self.name(**mark) == name) {
            return Ok(*mark);
        }
        let own = own.into_iter().map(|mark| self.name(mark) + ", ");
        Err(format!(
            "unknown status '{name}'; expected todo, in_progress, blocked, waiting, on_hold, done, cancelled, {}or a single status character",
            own.filter(|name| name.chars().count() > 3)
                .collect::<String>()
        ))
    }

    /// Get the label for a status character
    pub fn label(&self, c: char) -> Option<&str> {
        self.statuses.get(&c).map(|cfg| cfg.label.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_status_map_covers_standard_markers() {
        let statuses = TaskStatusMap::default();

        assert_eq!(statuses.label(' '), Some("Todo"));
        assert_eq!(statuses.label('/'), Some("In Progress"));
        assert_eq!(statuses.label('x'), Some("Done"));
        assert_eq!(statuses.label('-'), Some("Cancelled"));
        assert_eq!(statuses.resolve_group('x'), StatusGroup::Done);
        assert_eq!(statuses.resolve_group(' '), StatusGroup::Open);
    }

    #[test]
    fn unknown_status_char_defaults_to_open_group() {
        let statuses = TaskStatusMap::default();

        assert_eq!(statuses.resolve_group('!'), StatusGroup::Open);
        assert_eq!(statuses.label('!'), None);
    }

    #[test]
    fn a_capital_letter_counts_as_the_small_one() {
        let mut statuses = TaskStatusMap::default();
        assert_eq!(statuses.resolve_group('X'), StatusGroup::Done);
        let own = |group| TaskStatusConfig {
            label: "Own".into(),
            group,
            icon: None,
        };
        statuses.statuses.insert('c', own(StatusGroup::Done));
        assert_eq!(statuses.resolve_group('C'), StatusGroup::Done);
        statuses.statuses.insert('C', own(StatusGroup::Open));
        assert_eq!(statuses.resolve_group('C'), StatusGroup::Open);
    }

    #[test]
    fn the_names_of_the_defaults() {
        let statuses = TaskStatusMap::default();
        for (mark, name) in NAMES {
            assert!(statuses.label(mark).is_some());
            assert_eq!(statuses.name(mark), name);
            assert_eq!(statuses.by_name(name), Ok(mark));
        }
        assert_eq!(statuses.statuses.len(), NAMES.len());
        // As before there were statuses of a vault.
        for (mark, name) in [('X', "done"), ('B', "B"), ('!', "!"), ('\'', "'")] {
            assert_eq!(statuses.name(mark), name);
        }
        assert_eq!(statuses.by_name("X"), Ok('X'));
        assert_eq!(statuses.by_name("'"), Ok('\''));
        for unknown in ["", "Todo", "needs_review", "!!"] {
            assert_eq!(
                statuses.by_name(unknown),
                Err(format!(
                    "unknown status '{unknown}'; expected todo, in_progress, blocked, waiting, on_hold, done, cancelled, or a single status character"
                ))
            );
        }
    }

    #[test]
    fn a_status_of_a_vault_has_the_name_of_its_label() {
        let mut statuses = TaskStatusMap::default();
        for (mark, label) in [
            ('!', "Needs Review"),
            ('?', "needs -- review"),
            ('d', "Done"),
            ('e', "E"),
            ('f', "\"><script>alert('1')</script>"),
            ('g', "';-- "),
            ('i', "Überfällig"),
            ('/', "Doing"),
        ] {
            let status = TaskStatusConfig {
                label: label.into(),
                group: StatusGroup::Open,
                icon: None,
            };
            statuses.statuses.insert(mark, status);
        }
        for (mark, name) in [
            ('!', "needs_review"),
            // This one has the name already.
            ('?', "?"),
            // This is `x`.
            ('d', "d"),
            // This would be the character.
            ('e', "e"),
            ('f', "script_alert_1_script"),
            ('g', "g"),
            ('i', "überfällig"),
            ('/', "in_progress"),
        ] {
            assert_eq!(statuses.name(mark), name);
            assert_eq!(statuses.by_name(name), Ok(mark));
        }
        assert_eq!(statuses.by_name("done"), Ok('x'));
        let error = statuses.by_name("doing").unwrap_err();
        assert!(
            error.contains(
                "cancelled, needs_review, script_alert_1_script, überfällig, or a single"
            ),
            "{error}"
        );
    }

    #[test]
    fn custom_status_map_deserializes_with_flattened_keys() {
        let yaml = r#"
"!":
  label: Needs Review
  group: open
  icon: alert
"c":
  label: Closed
  group: done
"#;
        let statuses: TaskStatusMap = serde_yaml::from_str(yaml).unwrap();

        assert_eq!(statuses.label('!'), Some("Needs Review"));
        assert_eq!(statuses.resolve_group('c'), StatusGroup::Done);
    }

    #[test]
    fn status_group_reports_open_state() {
        assert!(StatusGroup::Open.is_open());
        assert!(!StatusGroup::Done.is_open());
    }
}
