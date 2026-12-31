//! Saving a note changes the values of `updated` and `created`, and no other byte.

mod any_note;
mod any_value;

use any_note::{AnyNote, Dice};
use notesmith_vault::{
    Changes, NotChangeable, append_text, apply_save_pipeline_with_timestamp, change_properties,
    note_with, set_properties,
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
        ("z: [a, b]", " 'one'   # why", "\n- a\n- b   # why"),
        ("list: [c]", "\n  - a   # first\n  - b\n", "\n- c\n"),
        ("list: []", "\n  - a   # first\n  - b\n", " []\n"),
        ("list: c", "\n  - a   # first\n  - b\n", " c\n"),
        ("flow: [a, b, c]", " [a,  b]", "\n- a\n- b\n- c"),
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
