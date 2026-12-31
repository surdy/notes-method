//! Saving a note changes the values of `updated` and `created`, and no other byte.

use notesmith_vault::{
    NotChangeable, append_text, apply_save_pipeline_with_timestamp, change_properties, note_with,
    set_properties,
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

/// In both ways, which have to say the same.
fn set(note: &str, properties: &str) -> Result<String, NotChangeable> {
    let set = set_properties(note, &yaml(properties));
    let changed = change_properties(note, |all| all.extend(yaml(properties)));
    assert_eq!(set, changed, "{note:?}");
    set
}

fn without(note: &str, key: &str) -> Result<String, NotChangeable> {
    change_properties(note, |all| {
        all.shift_remove(key);
    })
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
                true => change_properties(&note, |all| {
                    all.insert(1.into(), "x".into());
                }),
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
        // Properties for Obsidian, but not for us yet. A second block above them would make them text.
        ("---\nb: 1\n--- \ntext", Err(Unreadable)),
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
                    all.insert("a".into(), value.clone());
                    all.insert("new".into(), value.clone());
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
    ] {
        assert_eq!(note_with(&some, body).unwrap(), wanted);
    }
    assert_eq!(note_with(&Mapping::new(), "t").unwrap(), "---\n---\nt");
}

/// The same numbers each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.roll(of.len())]
    }

    /// With any line ending instead of each `\n`.
    fn ends(&mut self, text: &str) -> String {
        let parts = text.split_inclusive('\n').map(|line| match self.roll(2) {
            0 => line.replace('\n', "\r\n"),
            _ => line.to_string(),
        });
        parts.collect()
    }
}

#[test]
fn whatever_a_note_has_only_the_two_dates_change() {
    let entries = [
        "# comment\n",
        "\n",
        "   \n",
        "# updated: no\n",
        "KEY: 1\n",
        "KEY:   'a'  \n",
        "KEY: \"a # b\" # c\n",
        "KEY:\n",
        "KEY: [a,\n  b]\n",
        "KEY:\n  - a\n  -   b # c\n",
        "KEY:\n- updated: 1\n",
        "KEY: |\n  updated: 2\n\n    x  \n",
        "KEY: >+\n  a\n\n\n",
        "KEY:\n  updated: 1\n  b: {c: d}\n",
        "KEY: a\n  b\n",
        "KEY: 'a\n\n  b'\n",
        "'KEY': 😀 ü\t\n",
        "KEY : 2024-01-01\n",
        "KEY: &KEY x\n",
        "KEY: !t x\n",
    ];
    let bodies = [
        "text\n",
        "hard  \nbreak\\\n",
        "\t- [ ] tab\t\n",
        "\n\n\n",
        "```\ncode   \n\n```\n",
        "---\n",
        "updated: 1\n",
        "\u{a0} \n",
        "> q  \n",
        "%%c%%",
        "x",
    ];
    let spaces = ["", "", " ", "  # c", "\t"];
    let mut dice = Dice(0x5eed);
    let (mut dated, mut kept) = (0, 0);
    for _ in 0..20_000 {
        let mark = dice.one(&["", "", "", "\u{feff}"]);
        let has_updated = dice.roll(3) > 0;
        let has_created = dice.roll(2) > 0;
        let (count, at) = (dice.roll(6), dice.roll(6));
        let mut note = mark.to_string() + &dice.ends("---\n");
        let mut saved = note.clone();
        for index in 0..=count {
            let entry = dice.one(&entries).replace("KEY", &format!("k{index}"));
            let entry = dice.ends(&entry);
            note += &entry;
            saved += &entry;
            if index == at.min(count) && has_updated {
                let quote = dice.one(&["", "'", "\""]);
                let value = dice.one(&["2024-01-02", "2024-01-02 10:00", "x", "12"]);
                let rest = dice.one(&spaces).to_string() + &dice.ends("\n");
                note += &format!("updated: {quote}{value}{quote}{rest}");
                saved += &format!("updated: {quote}{NOW}{quote}{rest}");
            }
            if index == at.min(count) && has_created {
                let created = dice.one(&[
                    "created: 2020-01-01  # c\n",
                    "created: [a]\n",
                    "created:\n  a: 1\n",
                ]);
                let created = dice.ends(created);
                note += &created;
                saved += &created;
            }
        }
        let end = if note.ends_with("\r\n") { "\r\n" } else { "\n" };
        if !has_created {
            saved += &format!("created: {NOW}{end}");
        }
        if !has_updated {
            saved += &format!("updated: {NOW}{end}");
        }
        let mut below = dice.ends("---\n");
        for _ in 0..dice.roll(5) {
            let part = dice.one(&bodies);
            below += &dice.ends(part);
        }
        note += &below;
        saved += &below;
        let found = save(&note);
        if found == note {
            kept += 1;
        } else {
            assert_eq!(found, saved, "{note:?}");
            dated += 1;
        }
    }
    // Hardly any of these is written in a way that is left alone.
    assert!(dated > 19_000, "{dated} dated, {kept} kept");
}
