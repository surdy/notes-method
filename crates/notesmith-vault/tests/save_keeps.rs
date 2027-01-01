//! Saving a note changes the values of `updated` and `created`, and no other byte.

mod any_note;
mod any_value;

use any_note::{AnyNote, Dice};
use notesmith_vault::{
    Changes, NotChangeable, Properties, append_text, apply_save_pipeline_with_timestamp,
    change_properties, keep_negative_zeros, note_with, set_properties, set_told_properties,
};
use pretty_assertions::assert_eq;
use serde_yaml::{Mapping, Value};

const NOW: &str = "2026-05-09 14:30";

fn save(note: &str) -> String {
    apply_save_pipeline_with_timestamp(note, NOW)
}

fn yaml(text: &str) -> Mapping {
    serde_yaml::from_str(text).unwrap()
}

fn set_all(all: &mut Changes, properties: &Mapping) {
    for (key, value) in properties {
        all.set(key.as_str().unwrap(), value.clone());
    }
}

/// In both ways, which have to say the same.
fn set(note: &str, properties: &str) -> Result<String, NotChangeable> {
    let set = set_properties(note, &yaml(properties));
    let changed = change_properties(note, |all| set_all(all, &yaml(properties)));
    assert_eq!(set, changed, "{note:?}");
    set
}

fn without(note: &str, key: &str) -> Result<String, NotChangeable> {
    change_properties(note, |all| all.remove(key))
}

#[test]
fn only_the_two_dates_are_written() {
    // `N` is the time of the save.
    for (note, saved) in [
        (
            "---\nupdated: 2024-01-02 10:00\ncreated: 2024-01-01\n---\nb",
            "---\nupdated: N\ncreated: 2024-01-01\n---\nb",
        ),
        (
            "---\nupdated: 2024-01-02\ncreated:\n---\n",
            "---\nupdated: N\ncreated:\n---\n",
        ),
        (
            "---\nz: 1\na: 2\n---\nb",
            "---\nz: 1\na: 2\ncreated: N\nupdated: N\n---\nb",
        ),
        (
            "---\n# why\nupdated:   '2024-01-02'   # by hand\ncreated: x\n\n# end\n---\n",
            "---\n# why\nupdated:   'N'   # by hand\ncreated: x\n\n# end\n---\n",
        ),
        (
            "---\r\n\"updated\" : \"x\"\t\r\nk: 'a'\r\n---\r\nb\r\n",
            "---\r\n\"updated\" : \"N\"\t\r\nk: 'a'\r\ncreated: N\r\n---\r\nb\r\n",
        ),
        // The new line ends like the one above it.
        (
            "---\r\na: 1\n---\r\nb\r\nc\nd",
            "---\r\na: 1\ncreated: N\nupdated: N\n---\r\nb\r\nc\nd",
        ),
        (
            "---\na: 1\r\n---\nb",
            "---\na: 1\r\ncreated: N\r\nupdated: N\r\n---\nb",
        ),
        (
            "---\nupdated:\ncreated: x\n---\n",
            "---\nupdated: N\ncreated: x\n---\n",
        ),
        (
            "---\nupdated:  # soon\ncreated: x\n---\n",
            "---\nupdated: N  # soon\ncreated: x\n---\n",
        ),
        (
            "---\nupdated: ~\ncreated: [a]\n---\n",
            "---\nupdated: N\ncreated: [a]\n---\n",
        ),
        ("---\n---\n", "---\ncreated: N\nupdated: N\n---\n"),
        ("---\n---", "---\ncreated: N\nupdated: N\n---"),
        (
            "---\n\n# only this\n---\nb",
            "---\n\n# only this\ncreated: N\nupdated: N\n---\nb",
        ),
        (
            "---\n  a: 1\n  b: 2\n---\n",
            "---\n  a: 1\n  b: 2\n  created: N\n  updated: N\n---\n",
        ),
        (
            "\u{feff}---\na: 1\n---\nb",
            "\u{feff}---\na: 1\ncreated: N\nupdated: N\n---\nb",
        ),
        // Of a text over several lines nothing is taken for a property.
        (
            "---\na: |\n  updated: x\n\n---\n",
            "---\na: |\n  updated: x\n\ncreated: N\nupdated: N\n---\n",
        ),
        (
            "---\nb: {updated: x}\ncreated: y\n---\nupdated: z\n---\n",
            "---\nb: {updated: x}\ncreated: y\nupdated: N\n---\nupdated: z\n---\n",
        ),
        (
            "---\nl:\n- a\n-  b\ncreated: \"c\"\n---\n",
            "---\nl:\n- a\n-  b\ncreated: \"c\"\nupdated: N\n---\n",
        ),
        (
            "---\na: &x 1\nb: *x\n---\n",
            "---\na: &x 1\nb: *x\ncreated: N\nupdated: N\n---\n",
        ),
    ] {
        assert_eq!(save(note), saved.replace('N', NOW), "{note:?}");
        assert_eq!(save(&save(note)), save(note), "{note:?}");
    }
}

/// The app has the same cases in `note-source.test.ts`, as it has to know these notes again.
#[test]
fn signs_that_look_like_spaces_are_part_of_a_name_or_a_value() {
    for sign in ['\u{a0}', '\u{feff}', '\u{2003}', '\u{3000}'] {
        for own in [
            format!("updated{sign}: x"),
            format!("up{sign}dated: x"),
            format!("a: {sign}b{sign}"),
            format!("a: b{sign}# c"),
            format!("a{sign}# b: c"),
            format!("a:{sign}b: c"),
        ] {
            let note = format!("---\n{own}\n---\nhere");
            let saved = format!("---\n{own}\ncreated: {NOW}\nupdated: {NOW}\n---\nhere");
            assert_eq!(save(&note), saved, "{own:?}");
        }
        for (value, saved) in [
            (format!("{sign}x"), NOW.to_string()),
            (format!("x{sign}"), NOW.to_string()),
            (format!("x{sign}# c"), NOW.to_string()),
            (
                format!("x # {sign}c{sign}"),
                format!("{NOW} # {sign}c{sign}"),
            ),
            (format!("\"{sign}x{sign}\""), format!("\"{NOW}\"")),
        ] {
            let note = |value| format!("---\ncreated: {sign}\nupdated: {value}\n---\nhere");
            assert_eq!(save(&note(&value)), note(&saved), "{value:?}");
        }
    }
}

#[test]
fn notes_without_dates_that_can_be_set_are_saved_as_they_are() {
    for note in [
        "",
        "\n\n",
        "\u{feff}",
        "text  \n\ttabs\t\r\nmixed\n\n\n",
        "no end",
        "---\na: 1\nno second fence",
        " ---\na: 1\n---\n",
        "text\n---\nupdated: x\n---\n",
        "```\ncode  \n```  ",
        // Not readable.
        "---\na: [1\n---\n  b  \n",
        "---\nupdated: 1\nupdated: 2\n---\n",
        "---\na: 1\na: 2\n---\n",
        "---\n- a\n- b\n---\n",
        "---\njust text\n---\n",
        "---\na: 1\n...\n---\n",
        // Written in a way that has more than a value on the line of the name.
        "---\nupdated: [2024-01-01]\n---\n",
        "---\nupdated:\n  - 2024-01-01\n---\n",
        "---\nupdated: {a: b}\n---\n",
        "---\nupdated: |\n  2024-01-01\n---\n",
        "---\nupdated: 2024-01-01\n  10:00\n---\n",
        "---\nupdated: \"2024-01-01\n  10:00\"\n---\n",
        "---\nupdated:\n  2024-01-01\n---\n",
        "---\nupdated: &a 2024-01-01\nb: *a\n---\n",
        "---\na: &a 2024-01-01\nupdated: *a\n---\n",
        "---\nupdated: !x 2024-01-01\n---\n",
        "---\n? updated\n: 2024-01-01\n---\n",
        "---\n{updated: 2024-01-01, a: 1}\n---\n",
        "---\n{\nupdated: 2024-01-01\n}\n---\n",
        "---\n{}\n---\n",
        // The empty lines are a part of the text, and there would be one more.
        "---\na: |+\n  b\n\n---\n",
        "---\n&a a: 1\n---\n",
    ] {
        assert_eq!(save(note), note);
    }
}

#[test]
fn a_property_that_changes_leaves_the_others() {
    let top = "---\n# mine\nz: 'one'   # why\n\nlist:\n  - a   # first\n  - b\nflow: [a,  b]\nlong: >-\n  x\n  y\n\nempty:\nquoted: \"a: b\"\nodd: a\u{a0}\n1: a\n---\nbody  \n";
    for (new, from, to) in [
        ("z: two", "'one'   #", "'two'   #"),
        ("z: it's", "'one'", "'it''s'"),
        ("z: 3", "'one'", "3"),
        ("z: [a, b]", " 'one'   # why", "\n- a\n- b"),
        ("list: [c]", "\n  - a   # first\n  - b\n", "\n  - c\n"),
        ("list: []", "\n  - a   # first\n  - b\n", " []\n"),
        ("list: c", "\n  - a   # first\n  - b\n", " c\n"),
        ("flow: [a, b, c]", " [a,  b]", " [a,  b,  c]"),
        ("long: x", " >-\n  x\n  y\n", " x\n"),
        ("long: \"x\\ny\"", " >-\n  x\n  y\n", " |-\n  x\n  y\n"),
        ("empty: true", "empty:", "empty: true"),
        ("empty: {a: 1}", "empty:", "empty:\n  a: 1"),
        ("quoted: \"a\\nb\"", "\"a: b\"", "\"a\\nb\""),
        ("quoted: null", "\"a: b\"", "null"),
        (
            "'new: name': 'yes'",
            "\n---\nbody",
            "\n'new: name': yes\n---\nbody",
        ),
        ("new: ''", "\n---\nbody", "\nnew: ''\n---\nbody"),
        ("odd: x", " a\u{a0}\n", " x\n"),
        ("odd: [x]", " a\u{a0}\n", "\n- x\n"),
        ("1: x", "\n1: a", "\n1: x"),
        ("empty: '# no'", "empty:", "empty: '# no'"),
        // The same as before.
        ("z: one", "", ""),
        ("flow: [a, b]", "", ""),
    ] {
        for end in ["\n", "\r\n"] {
            let note = top.replace('\n', end);
            let wanted = top.replacen(from, to, 1).replace('\n', end);
            let found = match new.starts_with("1:") {
                // `1` is a number for one parser and a text for the other.
                true => change_properties(&note, |all| all.set("1", "x")),
                false => set(&note, new),
            };
            assert_eq!(found, Ok(wanted), "{new}");
        }
    }
}

#[test]
fn a_property_is_taken_away_with_its_lines_only() {
    let top = "---\n# mine\nz: 'one'   # why\n\n# of the list\nlist:\n  - a\n  - b # last\n\nlong: |\n  x\n\n  y\n\nempty:\n---\nbody";
    for (key, lines) in [
        ("z", "z: 'one'   # why\n"),
        ("list", "list:\n  - a\n  - b # last\n"),
        ("long", "long: |\n  x\n\n  y\n"),
        ("empty", "empty:\n"),
        ("not there", ""),
    ] {
        for end in ["\n", "\r\n"] {
            let note = top.replace('\n', end);
            let wanted = top.replacen(lines, "", 1).replace('\n', end);
            assert_eq!(without(&note, key), Ok(wanted), "{key}");
        }
    }
    let only = without("---\na: 1\n---\nb", "a");
    assert_eq!(only.unwrap(), "---\n---\nb");
}

#[test]
fn a_note_without_properties_gets_some_only_if_one_is_added() {
    for (note, wanted) in [
        ("", "---\na: 1\n---\n"),
        ("b\r\nc", "---\r\na: 1\r\n---\r\nb\r\nc"),
        ("\u{feff}b", "\u{feff}---\na: 1\n---\nb"),
        ("b\rc\r", "---\na: 1\n---\nb\rc\r"),
        ("---\nb", "---\na: 1\n---\n---\nb"),
    ] {
        assert_eq!(set(note, "a: 1").unwrap(), wanted);
        assert_eq!(set(note, "{}").unwrap(), note);
        assert_eq!(without(note, "a").unwrap(), note);
    }
}

#[test]
fn what_would_change_other_properties_is_refused() {
    use NotChangeable::{NoPlace, Unreadable};
    let place = |key: &str| Err(NoPlace(key.to_string()));
    for (note, wanted) in [
        ("---\na: &x 1\nb: *x\n---\n", place("a")),
        ("---\n? a\n: 1\nb: 2\n---\n", Err(Unreadable)),
        ("---\nb: 2\n? a\n: 1\n---\n", place("a")),
        ("---\n{a: 1, b: 2}\n---\n", Err(Unreadable)),
        ("---\na: 1\na: 2\n---\n", Err(Unreadable)),
        ("---\n- a\n---\n", Err(Unreadable)),
        // A second block above them would make them text.
        (
            "---\nb: 1\n--- \ntext",
            Ok("---\nb: 1\na: 3\n--- \ntext".to_string()),
        ),
    ] {
        assert_eq!(set(note, "a: 3"), wanted, "{note:?}");
    }
}

#[test]
fn a_value_is_written_so_that_it_is_read_as_the_same() {
    let texts = [
        "",
        " ",
        "~",
        "null",
        "yes",
        "no",
        "on",
        "1",
        "1.0",
        "1e3",
        "0x1F",
        "0o17",
        "017",
        "1_000",
        "12:30:45",
        ".inf",
        "-",
        "- a",
        "a: b",
        "a #b",
        "# a",
        "'",
        "\"",
        "\\",
        "a\tb",
        "\t",
        "a\nb",
        "a\n",
        "\n",
        "\n\na\n\n",
        "a\r\nb",
        "\r",
        "[[a]]",
        "{a}",
        "*a",
        "&a",
        "!a",
        "%a",
        "@a",
        "`a`",
        "|",
        ">",
        "? a",
        ": a",
        ",",
        "---",
        "...",
        "a\n---\nb",
        "a\n...\n",
        "\u{85}",
        "\u{2028}",
        "\u{feff}",
        "é",
        "😀",
        "\u{7f}",
        "\u{1}",
        "2024-01-01",
        "<<",
        "=",
        "true",
        "a ",
        " a",
        "  a\nb",
        "\ta\nb",
    ];
    for text in texts {
        for old in [
            "",
            " x",
            " 'x'",
            " \"x\"",
            " [x]",
            "\n  - x",
            " |\n  x\n  y",
        ] {
            let note = format!("---\nk: 1\na:{old}\nz: 2 # c\n---\nb");
            for value in [
                Value::from(text),
                Value::Sequence(vec![text.into(), text.into()]),
                Value::Mapping(Mapping::from_iter([("b".into(), text.into())])),
            ] {
                let changed = change_properties(&note, |all| {
                    all.set("a", value.clone());
                    all.set("new", value.clone());
                });
                let changed = changed.unwrap_or_else(|error| panic!("{note:?} {value:?}: {error}"));
                assert!(changed.starts_with("---\nk: 1\na:"), "{changed:?}");
                assert!(changed.contains("\nz: 2 # c\n"), "{changed:?}");
                assert!(changed.ends_with("\n---\nb"), "{changed:?}");
                // Read by the other parser, too.
                let read = notesmith_vault::extract_frontmatter(&changed).0.unwrap();
                assert_eq!((&yaml(&read)["a"], &yaml(&read)["new"]), (&value, &value));
            }
        }
    }
}

#[test]
fn the_last_of_several_changes_of_a_property_counts() {
    let note = "---\na: 1\n2: x\n---\nb";
    let changed = change_properties(note, |all| {
        assert_eq!(all.get("2"), Some(&"x".into()));
        all.set("a", 5);
        all.remove("a");
        assert_eq!(all.get("a"), None);
        all.set("a", 3);
        all.set("2", "y");
        assert_eq!(all.get("2"), Some(&"y".into()));
        all.set("new", 1);
        all.remove("new");
    });
    assert_eq!(changed.unwrap(), "---\na: 3\n2: y\n---\nb");
}

/// Whatever was there. Only a value that belongs to others too is refused.
#[test]
fn who_is_told_that_a_value_was_set_finds_it() {
    let mut done = 0;
    for &(old, said) in any_value::OLD {
        for new in any_value::NEW {
            let note = format!("---\n{}---\nb", any_value::properties("k", old));
            let one = yaml(&format!("k: {new}"));
            for changed in [
                set_properties(&note, &one),
                change_properties(&note, |all| set_all(all, &one)),
            ] {
                let Ok(changed) = changed else {
                    assert!(any_value::may_be_refused((old, said)), "{old:?} to {new}");
                    continue;
                };
                any_value::assert_is(&changed, "k", (old, said), new);
                done += 1;
            }
        }
    }
    let all = 2 * any_value::OLD.len() * any_value::NEW.len();
    assert!(done >= all - 4 * any_value::NEW.len(), "{done} of {all}");
}

/// A value that looks the same to a careless comparison is still another one, and is written.
#[test]
fn only_a_value_that_is_the_same_stays_as_it_is_written() {
    let int = |number: i64| Value::from(number);
    for (old, new, written) in [
        (
            "9007199254740992",
            int(9007199254740993),
            "9007199254740993",
        ),
        (
            "9007199254740993",
            int(9007199254740992),
            "9007199254740992",
        ),
        (
            "-9007199254740993",
            int(-9007199254740992),
            "-9007199254740992",
        ),
        (
            "9007199254740992.0",
            int(9007199254740993),
            "9007199254740993",
        ),
        (
            "9.007199254740992e15",
            int(9007199254740993),
            "9007199254740993",
        ),
        (
            "9223372036854775807",
            int(i64::MAX - 1),
            "9223372036854775806",
        ),
        (
            "9223372036854775807",
            Value::from(1u64 << 63),
            "9223372036854775808",
        ),
        (
            "18446744073709551615",
            Value::from(u64::MAX - 1),
            "18446744073709551614",
        ),
        (
            "-9223372036854775808",
            int(i64::MIN + 1),
            "-9223372036854775807",
        ),
        (
            "0.1",
            Value::from(0.10000000000000002),
            "0.10000000000000002",
        ),
        ("0", Value::from(-0.0), "-0.0"),
        ("0.0", Value::from(-0.0), "-0.0"),
        ("-0.0", int(0), "0"),
        ("-0", int(0), "0"),
        ("0", Value::from(-0.0), "-0.0"),
        (
            "9007199254740993.0",
            int(9007199254740992),
            "9007199254740992",
        ),
        (
            "9.007199254740993e15",
            int(9007199254740992),
            "9007199254740992",
        ),
        (
            "-9007199254740993.0",
            int(-9007199254740992),
            "-9007199254740992",
        ),
        ("1000", int(100), "100"),
        // They are the same for some programs only.
        ("0x1F", int(31), "31"),
        ("017", int(17), "17"),
        ("+.inf", Value::from(f64::INFINITY), ".inf"),
        ("1", Value::from("1"), "'1'"),
        ("'1'", int(1), "1"),
        ("true", Value::from("true"), "'true'"),
        ("'true'", Value::from(true), "true"),
        ("null", Value::from("null"), "'null'"),
        ("''", Value::Null, "null"),
        (
            "2024-01-01T12:00:00Z",
            "2024-01-01T13:00:00+01:00".into(),
            "2024-01-01T13:00:00+01:00",
        ),
        ("2024-01-01", "2024-01-01 00:00".into(), "2024-01-01 00:00"),
        ("caf\u{e9}", "cafe\u{301}".into(), "cafe\u{301}"),
        ("cafe\u{301}", "caf\u{e9}".into(), "caf\u{e9}"),
        ("a", "A".into(), "A"),
    ] {
        let note = format!("---\na: {old} # c\nl: [{old}]\n---\nb");
        let wanted = format!("---\na: {written} # c\nl: [{old}]\n---\nb");
        let one = Mapping::from_iter([("a".into(), new.clone())]);
        assert_eq!(set_properties(&note, &one), Ok(wanted.clone()));
        let changed = change_properties(&note, |all| set_all(all, &one));
        assert_eq!(changed, Ok(wanted));

        // In a list too.
        let one = Mapping::from_iter([("l".into(), Value::Sequence(vec![new.clone()]))]);
        let found = set_properties(&note, &one).unwrap();
        assert_eq!(
            found,
            change_properties(&note, |all| set_all(all, &one)).unwrap()
        );
        let read = notesmith_vault::extract_frontmatter(&found).0.unwrap();
        assert_eq!(format!("{:?}", yaml(&read)["l"][0]), format!("{new:?}"));
    }
    // The same number, written in another way.
    for (old, new) in [
        ("1.0", int(1)),
        ("1", Value::from(1.0)),
        ("1e3", int(1000)),
        ("+5", int(5)),
        // A float cannot say more digits.
        ("9007199254740993.0", Value::from(9007199254740992.0)),
        ("9007199254740993", Value::from(9007199254740992.0)),
        ("0.10000000000000000001", Value::from(0.1)),
        ("5.", int(5)),
        ("1.50e1", int(15)),
        ("9007199254740993.0", int(9007199254740993)),
        ("9.007199254740993e15", int(9007199254740993)),
        ("0.0", int(0)),
        ("0e7", int(0)),
        ("-0", Value::from(-0.0)),
        (".5", Value::from(0.5)),
        ("9007199254740992.0", int(9007199254740992)),
        ("9007199254740993", int(9007199254740993)),
        ("18446744073709551615", Value::from(u64::MAX)),
        ("1e300", Value::from(1e300)),
        (".nan", Value::from(f64::NAN)),
        ("-.inf", Value::from(f64::NEG_INFINITY)),
        ("-0.0", Value::from(-0.0)),
    ] {
        let note = format!("---\na: {old} # c\n---\nb");
        let one = Mapping::from_iter([("a".into(), new)]);
        assert_eq!(set_properties(&note, &one), Ok(note.clone()));
        assert_eq!(change_properties(&note, |all| set_all(all, &one)), Ok(note));
    }
    // Of a number that has no place in 64 bits, a request has only the first digits.
    let note = "---\na: 18446744073709551616\n---\n";
    for (new, digits) in [
        (Value::from(18446744073709551616.0), "18446744073709551616"),
        (Value::from(18446744073709555712.0), "1.8446744073709556e19"),
        (Value::from(u64::MAX), "18446744073709551615"),
    ] {
        let one = Mapping::from_iter([("a".into(), new)]);
        let wanted = note.replace("18446744073709551616", digits);
        assert_eq!(set_properties(note, &one), Ok(wanted));
    }
    // What an alias stands for is not looked up, so that nothing is said to be there that is not.
    let note = "---\nb: &x 9007199254740993\na: *x\n---\n";
    let one = Mapping::from_iter([("a".into(), int(9007199254740992))]);
    let wanted = note.replace("*x", "9007199254740992");
    assert_eq!(set_properties(note, &one), Ok(wanted));
    let one = Mapping::from_iter([("a".into(), Value::from(9007199254740992.0))]);
    assert_ne!(set_properties(note, &one).unwrap(), note);
}

/// Items that our reader and writer of YAML do not give back as they are written.
const ODD_ITEMS: &[&str] = &[
    "a",
    "'b'",
    "\"c\\u0064\"",
    "1.0",
    "1e3",
    "0x10",
    "0o7",
    "-0",
    ".inf",
    ".NaN",
    "18446744073709551615",
    "9007199254740993.0",
    "2024-01-01",
    "2024-01-01T12:00:00Z",
    "yes",
    "~",
    "TRUE",
    "!t e",
    "!!str 5",
    "!<tag:yaml.org,2002:str> f",
    "&v g",
    "*w",
    "{a: -0,  'b': 0x1F}",
    "{z: 7, 2: -0}",
    "[ -0,1.0 ]",
    "!t {a: 1}",
    "\"h # i\"",
];

#[test]
fn items_that_nobody_names_keep_their_bytes() {
    // How the items are put together, and where a new one goes.
    let note = |parts: &[&str], (start, before, after, last): (&str, &str, &str, &str)| {
        let count = parts.len();
        let items = parts.iter().enumerate().map(|(at, item)| {
            let after = if at + 1 == count { last } else { after };
            format!("{before}{item}{after}")
        });
        format!(
            "w: &w x\nk:{start}{}\nz: 1 # z\n",
            items.collect::<String>()
        )
    };
    let lines = [
        ("", "\n- ", "", ""),
        (" # of k", "\n  - ", "", ""),
        (" &l", "\n- ", "", ""),
        ("\n", "\n    - ", "", "\n\n# below"),
    ];
    let brackets = [
        (" [", "", ", ", "] # c"),
        (" &l [ ", "", ", ", " ]"),
        (" [", "", ",", "]"),
        (" [", "\n  ", ",", "\n]"),
        (" [", "\n  ", ",", ",\n]"),
        (" [", "\n    ", ", # why", "\n  # end\n]"),
    ];
    let new = Value::from("new");
    for style in lines.into_iter().chain(brackets) {
        for end in ["\n", "\r\n"] {
            let of =
                |parts: &[&str]| format!("---\n{}---\nb", note(parts, style)).replace('\n', end);
            for (first, item) in ODD_ITEMS.iter().enumerate() {
                let next = ODD_ITEMS[(first + 1) % ODD_ITEMS.len()];
                // The one that goes is at the start, in the middle or at the end, and a new one comes.
                for (old, kept) in [
                    (vec![*item, "gone", next], vec![*item, next]),
                    (vec!["gone", item, next], vec![*item, next]),
                    (vec![*item, next, "gone"], vec![*item, next]),
                    (vec!["gone", item, "gone"], vec![*item]),
                    (vec![*item, next], vec![*item, next]),
                ] {
                    let before = of(&old);
                    let is_gone = |it: &Value| it == "gone";
                    let less = change_properties(&before, |all| {
                        all.change_items("k", is_gone, vec![]);
                    });
                    // With a comment behind each comma, the one of the last item stays with its comma.
                    if !style.2.contains('#') {
                        assert_eq!(less.as_ref(), Ok(&of(&kept)), "{before:?}");
                    }
                    let added = change_properties(&before, |all| {
                        all.change_items("k", is_gone, vec![new.clone()]);
                    });
                    let wanted: Vec<_> = kept.iter().copied().chain(["new"]).collect();
                    let (added, wanted) = (added.unwrap(), of(&wanted));
                    match style.2.contains('#') {
                        true => kept
                            .iter()
                            .for_each(|it| assert!(added.contains(it), "{added:?}")),
                        false => assert_eq!(added, wanted, "{before:?}"),
                    }
                }
            }
        }
    }
}

#[test]
fn comments_stay_with_the_items_that_stay() {
    for (list, goes, wanted) in [
        (
            "\n# all\n- a # of a\n# of b\n- gone # of it\n# of c\n-   c   # last\n# end",
            "gone",
            "\n# all\n- a # of a\n# of b\n# of c\n-   c   # last\n- new\n# end",
        ),
        (
            " [\n  a, # of a\n  gone, # of it\n  # of c\n  c # last\n]",
            "gone",
            " [\n  a, # of a\n  # of c\n  c, # last\n  new\n]",
        ),
        (" [a, # of a\n gone]", "gone", " [a, # of a\n new]"),
        (" [a,b,  gone]", "gone", " [a,b,  new]"),
        (" [gone, # of it\n a]", "gone", " [a,\n new]"),
        (" one # c", "", "\n- one # c\n- new"),
        (" 0x10 # c", "", "\n- 0x10 # c\n- new"),
        (" !t 'one'", "", "\n- !t 'one'\n- new"),
        (" {a: -0}", "", "\n- {a: -0}\n- new"),
        (" !t [a, -0]", "", "\n- !t [a, -0]\n- new"),
        (" [a, a: 1]", "", " [a, a: 1, new]"),
        (" []", "", "\n- new"),
        (" ~", "", "\n- new"),
        (
            "\n- |\n  a\n\n  b\n\n- gone\n\n",
            "gone",
            "\n- |\n  a\n\n  b\n\n- new\n\n",
        ),
        (
            "\n- - a\n  - -0\n- b: -0\n  c: 1",
            "",
            "\n- - a\n  - -0\n- b: -0\n  c: 1\n- new",
        ),
        ("\n-\n- !t\n- &x", "", "\n-\n- !t\n- &x\n- new"),
        // Over more than one line, but only texts.
        (" >-\n  one", "", "\n- one\n- new"),
    ] {
        let note = format!("---\nk:{list}\nz: 1\n---\nb");
        let changed = change_properties(&note, |all| {
            all.change_items("k", |item| item == goes, vec!["new".into()]);
        });
        let wanted = format!("---\nk:{wanted}\nz: 1\n---\nb");
        assert_eq!(changed, Ok(wanted), "{note:?}");
    }
    // The items are elsewhere, so a new list has to be written. That is only done if nothing is lost.
    let note = |item: &str| format!("---\nl: &l [a, {item}]\nk: *l\n---\nb");
    let added = |note: &str| {
        change_properties(note, |all| {
            all.change_items("k", |_| false, vec!["new".into()]);
        })
    };
    let wanted = "---\nl: &l [a, 'b']\nk:\n- a\n- b\n- new\n---\nb";
    assert_eq!(added(&note("'b'")).unwrap(), wanted);
    for item in ["-0", "1.0", "!t b", "~", "{a: 1}"] {
        let refused = Err(NotChangeable::NoPlace("k".to_string()));
        assert_eq!(added(&note(item)), refused, "{item}");
    }
}

#[test]
fn items_can_be_changed_more_than_once() {
    let note = "---\nk: ['a', 1.0, b]\nl: 'x'\n---\nb";
    let changed = change_properties(note, |all| {
        all.change_items("k", |item| item == "b", vec!["c".into()]);
        all.change_items("k", |item| item == "c", vec!["d".into()]);
        all.change_items("k", |_| false, vec![]);
        all.change_items("l", |_| false, vec!["y".into()]);
        all.change_items("l", |item| item == "y", vec!["z".into()]);
        let now = |name: &str| all.get(name).unwrap().as_sequence().unwrap().len();
        assert_eq!((now("k"), now("l")), (3, 2));
    });
    let wanted = "---\nk: ['a', 1.0, d]\nl:\n- 'x'\n- z\n---\nb";
    assert_eq!(changed.unwrap(), wanted);
    let changed = change_properties(note, |all| {
        all.set("k", "s");
        all.change_items("k", |_| false, vec!["t".into()]);
        all.change_items("l", |_| true, vec![]);
    });
    assert_eq!(changed.unwrap(), "---\nk: [s, t]\n---\nb");
}

#[test]
fn of_a_list_that_is_set_only_the_other_items_are_written() {
    let block = "\n- 'a' # of a\n- 1.0\n-  c # of c";
    for (old, new, wanted) in [
        (" ['a',  1.0, c]", "[a, 1, c, d]", " ['a',  1.0, c, d]"),
        (" ['a',  1.0, c]", "[a, c]", " ['a', c]"),
        (" ['a', 1.0, c]", "[a, 2, c]", " ['a', 2, c]"),
        (" ['a', 1.0, c]", "[x, a, 1, c]", " [x, 'a', 1.0, c]"),
        (" ['a', 1.0, c]", "[c, a, 1]", " [c, 'a', 1.0]"),
        (
            " ['a', c]",
            "['p, q', '1', a, [x], {y: 1}]",
            " [\"p, q\", '1', 'a', [\"x\"], {\"y\":1}]",
        ),
        (
            block,
            "[a, 1, x, c]",
            "\n- 'a' # of a\n- 1.0\n- x\n-  c # of c",
        ),
        (block, "[c]", "\n-  c # of c"),
        (
            block,
            "[a, {b: [1]}, c]",
            "\n- 'a' # of a\n- b:\n  - 1\n-  c # of c",
        ),
        (
            block,
            "[a, \"x\\n\", c]",
            "\n- 'a' # of a\n- \"x\\n\"\n-  c # of c",
        ),
        (" ['a' , b]", "[a]", " ['a']"),
        (" ['a']", "[a, \"x\\ny\", z]", " ['a', \"x\\ny\", z]"),
        (" [b, 'a' # last\n ]", "[a]", " ['a' # last\n ]"),
        // Nothing of it stays.
        (block, "[x]", "\n- x"),
        (" !t ['a', 1.0]", "[a, 1]", " ['a', 1.0]"),
        ("\n- !t a\n- 'b'", "[a, b]", "\n- a\n- 'b'"),
    ] {
        for end in ["\n", "\r\n"] {
            let of = |list: &str| format!("---\nk:{list}\nz: 1\n---\nb").replace('\n', end);
            let changed = set(&of(old), &format!("k: {new}"));
            assert_eq!(changed, Ok(of(wanted)), "{old:?} to {new}");
        }
    }
}

#[test]
fn what_somebody_was_told_of_an_item_brings_it_back() {
    let note = "---\nk: [.inf, 0x10, !t a, b]\nl: [.inf]\n---\nb";
    let told = yaml("k: [null, 16, a, b]\nl: [null, 1]");
    let new = yaml("k: [null, 16, a, c]\nl: [null, x]");
    let changed = set_told_properties(note, &new, &told).unwrap();
    // The two lists of `l` do not fit together, so nothing is known.
    let wanted = "---\nk: [.inf, 0x10, !t a, c]\nl: [null, x]\n---\nb";
    assert_eq!(changed, wanted);
    let changed = set_properties(note, &yaml("k: [null, 16, a, b]")).unwrap();
    assert_eq!(changed, note.replace(".inf, 0x10, !t a", "null, 16, a"));
}

/// Wherever the tag is, the value is not the same as without it.
#[test]
fn a_tag_is_found_wherever_it_is() {
    for (old, new) in [
        (" !t\n- a", "[a]"),
        (" !t # c\n- a", "[a]"),
        (" # c\n !t a", "a"),
        (" !<tag:yaml.org,2002:str> a", "a"),
        (" &b !t a", "a"),
        (" !t", "''"),
        ("\n- a # c\n- !t\n  b", "[a, b]"),
        (" [a, !t b]", "[a, b]"),
        (" [[a],!t b]", "[[a], b]"),
        (" {a: !t 1}", "{a: 1}"),
        (" {b: 2, !t a: 1}", "{a: 1, b: 2}"),
        (" {2: !t a, 1: b}", "{'1': b, '2': a}"),
    ] {
        let note = format!("---\nk:{old}\nz: 1\n---\nb");
        let changed = set(&note, &format!("k: {new}")).unwrap();
        assert!(
            !changed.contains("!t") && !changed.contains("!<"),
            "{changed:?}"
        );
        assert_eq!(
            any_value::value(&changed, "k"),
            yaml(&format!("k: {new}"))["k"]
        );
    }
    // An alias does not say what it stands for.
    let note = "---\nl: &l !t a\nk: *l\n---\nb";
    assert_eq!(set(note, "k: a").unwrap(), note.replace("*l", "a"));
    for (old, new) in [
        (" ['!t', a]", "['!t', a]"),
        (" [a!t, b]", "[a!t, b]"),
        (" # !t\n  a", "a"),
        ("\n- a # !t\n- b", "[a, b]"),
        (" &b a", "a"),
        (" {2: a, 1: b}", "{'1': b, '2': a}"),
    ] {
        let note = format!("---\nk:{old}\nz: 1\n---\nb");
        assert_eq!(set(&note, &format!("k: {new}")), Ok(note));
    }
}

#[test]
fn minus_zeros_are_told_where_they_are() {
    // All names are texts, and whole numbers come first, as for Obsidian.
    for (written, told) in [
        ("{z: 7, 2: -0}", "{'2': N, z: 7}"),
        ("{2: -0, z: 7, 1: 0}", "{'1': 0, '2': N, z: 7}"),
        (
            "{z: -0, 0x10: 0, 1.0: -0, 7: 1}",
            "{'1': N, '7': 1, '16': 0, z: N}",
        ),
        ("{'2': -0, 1: 0, -0: -0}", "{'0': N, '1': 0, '2': N}"),
        ("{b: -0, true: 0, ~: -0}", "{b: N, 'true': 0, '': N}"),
        ("[{z: 7, 2: -0}, -0, 0]", "[{'2': N, z: 7}, N, 0]"),
        (
            "{z: {b: 1, 3: {y: 0, 1: -0}}, 2: 0}",
            "{'2': 0, z: {'3': {'1': N, y: 0}, b: 1}}",
        ),
        ("{z: 7, 2: &a -0, 1: *a}", "{'1': N, '2': N, z: 7}"),
        ("{*root : -0, z: 7}", "{'2': N, z: 7}"),
        ("{z: {*root : -0}, *root : 0}", "{'2': 0, z: {'2': N}}"),
    ] {
        let note = format!("---\nroot: &root 2\nk: {written}\n---\n");
        let mut found = Properties::of_note(&note).frontmatter.unwrap();
        keep_negative_zeros(&note, &mut found);
        let wanted = yaml(&format!("k: {}", told.replace('N', "-0.0")));
        assert_eq!(
            format!("{:?}", found.fields["k"]),
            format!("{:?}", wanted["k"]),
            "{written}"
        );
    }
}

/// Properties as people write them, with comments.
const ORDINARY: [&str; 7] = [
    "title: A # the title\ntags: [a, b] # mine\nstatus: open\n",
    "# about\ntitle: A\n\n# tags\ntags:\n  - a # first\n  - b\n\n# end\n",
    "tags:\n- a\n- b\naliases: []\nup: \"[[A]]\" # link\ndate: 2024-01-01\n",
    "tags: a\nrating: 5 # of 10\nnested:\n  a: 1 # one\n  b: [x, y]\n",
    "tags: # none yet\nlist: [\n  a, # A\n  b\n]\ndone: false\n",
    "summary: >-\n  a # no comment\n  b\ntext: |\n  c\n\n  d\ntags: ['#a', \"b\"]\n",
    "url: https://x.y/#z\ncolor: '#fff' # white\ntags: [a] \nempty:\n",
];

/// What people change in them, and whether that can be done.
fn ordinary_changes(note: &str) -> Vec<(String, bool)> {
    let found = Properties::of_note(note);
    let all = found.frontmatter.as_ref().unwrap();
    let told: Mapping = (all.fields.iter())
        .map(|(key, value)| (key.as_str().into(), value.clone()))
        .collect();
    let mut tried = Vec::new();
    let mut add = |what: String, key: &str, changed: Result<String, NotChangeable>| {
        if let Ok(changed) = &changed {
            let after = Properties::of_note(changed).frontmatter.unwrap();
            for (name, value) in all.fields.iter().filter(|(name, _)| *name != key) {
                assert_eq!(after.fields.get(name), Some(value), "{what}: {changed:?}");
            }
        }
        tried.push((what, changed.is_ok()));
    };
    let set = |key: &str, new: Value| {
        set_told_properties(note, &Mapping::from_iter([(key.into(), new)]), &told)
    };
    add(
        "as told".into(),
        "",
        set_told_properties(note, &told, &told),
    );
    add("new one".into(), "", set("new", 1.into()));
    let tags = found.tags_name();
    let tagged = change_properties(note, |all| {
        all.change_items(tags, |_| false, vec!["new".into()]);
    });
    add("one more tag".into(), tags, tagged);
    for (key, value) in &all.fields {
        add(format!("{key} removed"), key, without(note, key));
        let mut values = vec!["x".into(), Value::Null, vec![Value::from("x")].into()];
        if let Value::Sequence(items) = value {
            let more = |at: usize| {
                let mut items = items.clone();
                items.insert(at, "new".into());
                Value::from(items)
            };
            values.extend([more(0), more(items.len())]);
            values.push(items.iter().rev().cloned().collect::<Vec<_>>().into());
            values.extend((0..items.len()).map(|at| {
                let mut items = items.clone();
                items.remove(at);
                Value::from(items)
            }));
        }
        for new in values {
            add(format!("{key} to {new:?}"), key, set(key, new));
        }
    }
    tried
}

#[test]
fn no_ordinary_change_is_refused() {
    let mut count = 0;
    for properties in ORDINARY {
        for end in ["\n", "\r\n"] {
            let note = format!("---\n{properties}---\ntext\n").replace('\n', end);
            for (what, is_done) in ordinary_changes(&note) {
                assert!(is_done, "{what} in {note:?}");
                count += 1;
            }
        }
    }
    assert!(count > 200, "{count}");
}

#[test]
fn only_a_value_that_another_property_uses_cannot_be_changed() {
    let note = "---\na: &x [1, 2] # anchor\nb: *x\ntags: [t]\n---\ntext\n";
    for (what, is_done) in ordinary_changes(note) {
        assert_eq!(is_done, !what.starts_with("a "), "{what}");
    }
}

/// How many of the empty lines above the closing fence belong to a text is a question of the reader. Whatever it tells, it has to be so
/// after a change too.
#[test]
fn a_text_at_the_end_of_the_properties_is_told_the_same_after_each_change() {
    let told = |note: &str| {
        let found = Properties::of_note(note);
        assert_eq!(found.unknown, None, "{note:?}");
        found.frontmatter.unwrap().fields
    };
    let (mut refused, mut all) = (0, 0);
    for mark in ["|", "|-", "|+", ">", ">-", ">+", "|+2", "|+ # c"] {
        for (start, text) in [("k:", "k"), ("k:\n- a\n-", "l"), ("k:\n  m:", "m")] {
            for empty in 0..4 {
                for end in ["\n", "\r\n"] {
                    let indent = if text == "m" { "    " } else { "  " };
                    let lines = "\n".repeat(empty);
                    let note = format!("---\nz: 1\n{start} {mark}\n{indent}t\n{lines}---\nb")
                        .replace('\n', end);
                    let before = told(&note);
                    let k = before["k"].clone();
                    let as_told: Mapping = before
                        .iter()
                        .map(|(key, value)| (key.as_str().into(), value.clone()))
                        .collect();
                    assert_eq!(set_properties(&note, &as_told).as_ref(), Ok(&note));

                    let mut check = |changed: Result<String, NotChangeable>, wanted: &Value| {
                        all += 1;
                        let Ok(changed) = changed else {
                            refused += 1;
                            return;
                        };
                        assert_eq!(
                            told(&changed).get("k"),
                            Some(wanted),
                            "{note:?} to {changed:?}"
                        );
                        assert!(changed.ends_with(&format!("---{end}b")), "{changed:?}");
                    };
                    check(set_properties(&note, &yaml("new: 2")), &k);
                    check(set_properties(&note, &yaml("z: [2]")), &k);
                    check(change_properties(&note, |all| all.remove("z")), &k);
                    check(Ok(save(&note)), &k);
                    if let Value::Sequence(items) = &k {
                        let other: Vec<_> = items.iter().rev().cloned().collect();
                        let more: Vec<_> = items.iter().cloned().chain(["c".into()]).collect();
                        for new in [other, more.clone()] {
                            let new = Value::from(new);
                            let asked = Mapping::from_iter([("k".into(), new.clone())]);
                            check(set_properties(&note, &asked), &new);
                        }
                        let added = change_properties(&note, |all| {
                            all.change_items("k", |_| false, vec!["c".into()])
                        });
                        check(added, &more.into());
                    }
                }
            }
        }
    }
    assert!(refused * 4 < all, "{refused} of {all} refused");
}

/// Whoever calls it may have the entries in another order than the note.
#[test]
fn minus_zeros_go_by_the_name_and_not_by_the_place() {
    let note = "---\nk: {1: 5, 2: -0, z: 0}\n---\n";
    let mut found = Properties::of_note(note).frontmatter.unwrap();
    found
        .fields
        .insert("k".into(), yaml("{z: 0, '1': 5, '2': 0}").into());
    keep_negative_zeros(note, &mut found);
    let wanted = Value::from(yaml("{z: 0, '1': 5, '2': -0.0}"));
    assert_eq!(format!("{:?}", found.fields["k"]), format!("{wanted:?}"));
}

#[test]
fn of_a_long_list_the_items_around_a_change_stay_as_they_are_written() {
    let count = 2_000;
    let note = |items: &[String]| format!("---\nk: [{}]\n---\nb", items.join(",  "));
    let items: Vec<_> = (0..count).map(|it| format!("'{it}'")).collect();
    let all: Vec<Value> = (0..count).map(|it| it.to_string().into()).collect();
    let set = |all: &[Value]| {
        let one = Mapping::from_iter([("k".into(), Value::Sequence(all.to_vec()))]);
        set_properties(&note(&items), &one).unwrap()
    };
    assert!(set(&all[1..]) == note(&items[1..]));
    assert!(set(&all[..count - 1]) == note(&items[..count - 1]));
    let without = |at: usize| [&all[..at], &all[at + 1..]].concat();
    assert!(set(&without(1_000)) == note(&[&items[..1_000], &items[1_001..]].concat()));
}

/// A list on one line is as long as the line, so to read the line again for each item would take minutes here.
#[test]
fn long_lists_take_no_longer_for_each_item() {
    let count = 64_000;
    let numbers: Vec<Value> = (0..count).map(Value::from).collect();
    let texts: Vec<_> = (0..count).map(|it| it.to_string()).collect();
    let entries: Vec<_> = (0..count).map(|it| format!("{{a: {it}}}")).collect();
    let maps = (0..count).map(|it| Value::Mapping(Mapping::from_iter([("a".into(), it.into())])));
    let maps: Vec<_> = maps.collect();
    let start = std::time::Instant::now();
    for (list, items) in [
        (format!(" [{}]", texts.join(",")), &numbers),
        (format!(" [{}]", texts.join(", ")), &numbers),
        (format!("\n- {}", texts.join("\n- ")), &numbers),
        (format!(" [{}]", entries.join(",")), &maps),
    ] {
        let note = format!("---\nk:{list}\n---\nb");
        let mut new = items.clone();
        let same = Mapping::from_iter([("k".into(), Value::Sequence(new.clone()))]);
        // Not `assert_eq`, as it would compare all lines of the two in its message.
        assert!(
            set_properties(&note, &same).unwrap() == note,
            "{}",
            &note[..40]
        );
        *new.last_mut().unwrap() = "x".into();
        let other = Mapping::from_iter([("k".into(), Value::Sequence(new))]);
        let changed = set_properties(&note, &other).unwrap();
        let all_but_last = list.rfind("63999").unwrap() - 6;
        let end = &changed[changed.len() - 40..];
        assert!(changed[..all_but_last] == note[..all_but_last], "{end}");
        assert!(changed.len() < note.len(), "{end}");
    }
    let taken = start.elapsed();
    assert!(taken.as_secs() < 60, "{taken:?}");
}

#[test]
fn text_is_added_with_the_line_endings_of_the_note() {
    for (note, text, wanted) in [
        ("a", "b", "a\nb"),
        ("a\n", "b", "a\nb"),
        ("a\r\nb", "c\nd\n", "a\r\nb\r\nc\r\nd\r\n"),
        ("a\r\n", "b\r\nc", "a\r\nb\r\nc"),
        ("a\n\n\n", "b\r\nc  ", "a\n\n\nb\nc  "),
        ("a", "b\r\nc", "a\r\nb\r\nc"),
        ("", "b", "b"),
        ("\u{feff}", "b", "\u{feff}b"),
        ("a  ", "b", "a  \nb"),
        // A CR alone is not written, but one that is there stays.
        ("a\rb", "c\nd", "a\rb\nc\nd"),
        ("a\r", "c\r\nd\re", "a\rc\r\nd\re"),
        ("a\r\nb\r", "c\nd", "a\r\nb\rc\r\nd"),
    ] {
        assert_eq!(append_text(note, text), wanted);
    }
}

#[test]
fn a_new_note_has_its_text_as_it_was_given() {
    let some = yaml("b: 1\na: [x]");
    for (body, wanted) in [
        ("t  \n\n\n", "---\nb: 1\na:\n- x\n---\nt  \n\n\n"),
        ("t\r\nu", "---\r\nb: 1\r\na:\r\n- x\r\n---\r\nt\r\nu"),
        ("t\ru\r", "---\nb: 1\na:\n- x\n---\nt\ru\r"),
        ("t\r\nu\r", "---\r\nb: 1\r\na:\r\n- x\r\n---\r\nt\r\nu\r"),
    ] {
        assert_eq!(note_with(&some, body).unwrap(), wanted);
    }
    assert_eq!(note_with(&Mapping::new(), "t").unwrap(), "---\n---\nt");
}

#[test]
fn whatever_a_note_has_only_the_two_dates_change() {
    let mut dice = Dice(0x5eed);
    for _ in 0..20_000 {
        let note = AnyNote::new(&mut dice, &[], "");
        assert_eq!(save(&note.text()), note.saved(NOW), "{:?}", note.text());
    }
}
