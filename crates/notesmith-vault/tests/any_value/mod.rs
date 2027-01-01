//! Values that a property can have before it gets another one. Each writer that says it is done has to have written the new one.
#![allow(dead_code)]

use serde_yaml::{Mapping, Value};

/// How a value is written, and what it says as JSON. None if that is not for a test to decide, as with a tag. Then it is never the
/// same as another one.
pub const OLD: &[(&str, Option<&str>)] = &[
    ("", Some("null")),
    (" ~", Some("null")),
    (" null # c", Some("null")),
    (" topic", Some(r#""topic""#)),
    (" 'topic' # c", Some(r#""topic""#)),
    (" fact", Some(r#""fact""#)),
    (" fact, topic", Some(r#""fact, topic""#)),
    (" ''", Some(r#""""#)),
    (" ' topic '", Some(r#"" topic ""#)),
    (" |\n  topic", Some(r#""topic\n""#)),
    (" >-\n  topic", Some(r#""topic""#)),
    (" 2024-01-01", Some(r#""2024-01-01""#)),
    (" 2024-01-01 10:00:00", Some(r#""2024-01-01 10:00:00""#)),
    (" true", Some("true")),
    (" 'true'", Some(r#""true""#)),
    (" yes", Some(r#""yes""#)),
    (" 0", Some("0")),
    (" -0", Some("-0.0")),
    (" -0.0", Some("-0.0")),
    (" 1", Some("1")),
    (" 1.0", Some("1")),
    (" '1'", Some(r#""1""#)),
    (" 123", Some("123")),
    (" 1.23e2", Some("123")),
    (" 0x7B", None),
    (" 0.1", Some("0.1")),
    (" 9007199254740992", Some("9007199254740992")),
    (" 9007199254740993", Some("9007199254740993")),
    (" 9007199254740993.0", Some("9007199254740993")),
    (" 9.007199254740993e15", Some("9007199254740993")),
    (" -9007199254740993.0", Some("-9007199254740993")),
    (" 0.10000000000000000001", Some("0.1")),
    (HUGE, Some("1.8446744073709552e19")),
    (" 1e300", None),
    (" [18446744073709551615, -0.0, .inf]", None),
    ("\n  a: -0\n  b: [-0, 0]", None),
    (" .nan", None),
    (" .inf", None),
    (" []", Some("[]")),
    (" [topic]", Some(r#"["topic"]"#)),
    ("\n- topic # c\n- drinks", Some(r#"["topic","drinks"]"#)),
    ("\n  - fact\n  - topic", Some(r#"["fact","topic"]"#)),
    (" [fact]", Some(r#"["fact"]"#)),
    (" [Fact]", Some(r#"["Fact"]"#)),
    (" [ fact, 'fact' ]", Some(r#"["fact","fact"]"#)),
    (" [123]", Some("[123]")),
    (" [topic, 123, ~, '', [topic], {a: 1}]", None),
    (" [-0]", Some("[-0.0]")),
    (" [9007199254740993.0]", Some("[9007199254740993]")),
    (" {a: 1}", Some(r#"{"a":1}"#)),
    ("\n  a: 1.0", Some(r#"{"a":1}"#)),
    (" !t topic", None),
    (" !t &v topic", None),
    (" &v !t topic", None),
    (" [!t topic]", None),
    (" ['x !t', topic]", Some(r#"["x !t","topic"]"#)),
    (" *w", None),
    (" &v topic", Some(r#""topic""#)),
];

/// Our own reader does not take it, so some writers refuse the note.
const HUGE: &str = " 18446744073709551616";

/// Whether a writer may answer that it cannot change the value.
pub fn may_be_refused((old, said): (&str, Option<&str>)) -> bool {
    said.is_none() || old == HUGE
}

/// What a property is to be, as [`OLD`] says it.
pub const NEW: &[&str] = &[
    "null",
    r#""topic""#,
    r#""""#,
    r#""null""#,
    r#""true""#,
    r#""1""#,
    r#""123""#,
    r#""2024-01-01""#,
    r#""a\nb""#,
    "true",
    "false",
    "0",
    "-0.0",
    "1",
    "123",
    "0.1",
    "0.10000000000000002",
    "1.8446744073709552e19",
    "9007199254740992",
    "9007199254740993",
    "-9007199254740992",
    "[]",
    r#"["topic"]"#,
    r#"["x !t","topic"]"#,
    r#"["fact"]"#,
    r#"["fact","topic"]"#,
    "[123]",
    "[0]",
    "[9007199254740992]",
    r#"{"a":1}"#,
    r#"{"a":2}"#,
];

/// The properties around `key`, which is written like `old`.
pub fn properties(key: &str, old: &str) -> String {
    format!("w: &w x\n{key}:{old}\nz: 1 # z\n")
}

/// The lines of `key` in a note made with [`properties`]. All others have to be there still.
pub fn lines<'n>(note: &'n str, key: &str) -> &'n str {
    let start = note.find(&format!("w: &w x\n{key}:")).expect(note) + "w: &w x\n".len();
    let end = start + note[start..].find("\nz: 1 # z\n").expect(note);
    &note[start..end]
}

pub fn value(note: &str, key: &str) -> Value {
    let top = notesmith_vault::extract_frontmatter(note).0.expect(note);
    let all: Mapping = serde_yaml::from_str(&top).expect(note);
    all[key].clone()
}

/// After a writer said that the value is `new`.
pub fn assert_is(note: &str, key: &str, (old, said): (&str, Option<&str>), new: &str) {
    let found = lines(note, key);
    if said == Some(new) {
        assert_eq!(found, format!("{key}:{old}"), "it had the value {new}");
        return;
    }
    assert_ne!(found, format!("{key}:{old}"), "it did not become {new}");
    // It stays as it is written, now as an item.
    let is_item = said.is_some_and(|said| new == format!("[{said}]"));
    if is_item && found == format!("{key}:\n-{old}") {
        return;
    }
    let wanted: Value = serde_yaml::from_str(new).unwrap();
    let found = value(note, key);
    assert_eq!(
        format!("{found:?}"),
        format!("{wanted:?}"),
        "{old:?} to {new}"
    );
}
