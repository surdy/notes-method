//! What the YAML of a note says. Names of cases are in `test-fixtures/obsidian-parity`, but those of
//! `properties/boundary-yaml-…` are captured and not in the corpus yet. What has none is by the public npm package `yaml`
//! 2.9.1, with which all captures agree if a lone CR ends a line. See "Open" in `plans/ofm-parser-design.md`.

#[path = "common/slow.rs"]
mod slow;
#[path = "common/time.rs"]
mod time;
#[path = "common/yaml.rs"]
mod yaml;

use notesmith_ofm::metadata::{
    Metadata, NoProperties, count_for_yaml, extract, property_tags, wikilinks_in,
};
use notesmith_ofm::properties::{Data, Mapping, Value};
use notesmith_ofm::{Kind, NoFiles, frontmatter, parse};

fn note(yaml: &str) -> String {
    format!("---\n{yaml}\n---\n")
}

fn with<T>(yaml: &str, take: impl FnOnce(&Metadata) -> T) -> T {
    let source = note(yaml);
    let note = parse(&source).unwrap();
    take(&extract(&note, "a.md", &NoFiles).unwrap())
}

/// In the way of JSON, or why there is nothing.
fn read(yaml: &str) -> String {
    with(yaml, |metadata| {
        match &metadata.frontmatter.as_ref().unwrap().properties {
            Ok(properties) => mapping(properties.iter()),
            Err(reason) => format!("{reason:?}"),
        }
    })
}

fn mapping(entries: Mapping) -> String {
    let entry = |(key, value): (Value, _)| format!("{}: {}", key.text().unwrap(), show(value));
    format!("{{{}}}", entries.map(entry).collect::<Vec<_>>().join(", "))
}

fn show(value: Value) -> String {
    match value.data() {
        Data::Null => "null".into(),
        Data::Bool(value) => value.to_string(),
        Data::Number(number) => number.to_string(),
        Data::Text(text) => format!("{text:?}"),
        Data::List(items) => format!("[{}]", items.map(show).collect::<Vec<_>>().join(", ")),
        Data::Mapping(entries) => mapping(entries),
        _ => unreachable!(),
    }
}

/// Of the only property, `a`.
fn check(value: &str, expected: &str) {
    assert_eq!(read(&format!("a: {value}")), format!("{{a: {expected}}}"));
}

fn check_all(cases: &[(&str, &str)]) {
    for (yaml, expected) in cases {
        assert_eq!(read(yaml), *expected, "{yaml:?}");
    }
}

fn are_malformed(cases: &[&str]) {
    for yaml in cases {
        assert_eq!(read(yaml), "Malformed", "{yaml:?}");
    }
}

#[test]
fn values() {
    // properties/boundary-numbers
    for (text, number) in [
        ("0", "0"),
        ("-0", "-0"),
        ("1e3", "1000"),
        ("0x1F", "31"),
        ("010", "10"),
        ("0777", "777"),
        ("08", "8"),
        ("-010", "-10"),
        ("010.5", "10.5"),
        (".5", "0.5"),
        ("12345678901234567890", "12345678901234567000"),
        (".inf", "inf"),
        (".nan", "NaN"),
    ] {
        let number: f64 = number.parse().unwrap();
        check(text, &number.to_string());
    }
    check("1_000", "\"1_000\"");
    // Those of YAML 1.1 are texts, by properties/boundary-booleans, and so are dates, by boundary-dates and
    // malformed-impossible-date.
    for text in ["yes", "no", "on", "y", "10:30", "2023-02-30", "2024-02-29"] {
        check(text, &format!("{text:?}"));
    }
    for (text, value) in [("True", "true"), ("FALSE", "false"), ("true", "true")] {
        check(text, value);
    }
    // properties/boundary-nulls
    for text in ["", "null", "~"] {
        check(text, "null");
    }
    check("\"\"", "\"\"");
    // No capture.
    for (text, value) in [
        ("0o17", "15"),
        ("0o8", "\"0o8\""),
        ("0x", "\"0x\""),
        ("1.", "1"),
        ("+.5", "0.5"),
        ("1e+3", "1000"),
        ("-.inf", "-inf"),
        ("+.inf", "inf"),
        ("+.INF", "inf"),
        ("-", "Malformed"),
        ("+", "\"+\""),
        (".", "\".\""),
        ("1e", "\"1e\""),
        ("+0x1", "\"+0x1\""),
        ("tRue", "\"tRue\""),
        ("NULL", "null"),
        ("1 2", "\"1 2\""),
    ] {
        if value == "Malformed" {
            are_malformed(&[&format!("a: {text}")]);
        } else {
            check(text, value);
        }
    }
}

#[test]
fn texts() {
    // frontmatter/unicode-escapes, tabs/boundary-in-frontmatter-value
    check(r#""\u00e9\U0001F600""#, "\"é😀\"");
    check(r"'\u00e9'", r#""\\u00e9""#);
    check("\tb", "\"b\"");
    // No capture.
    check("b#c", "\"b#c\"");
    check("b # c", "\"b\"");
    check("b :c", "\"b :c\"");
    check("\"b\n\n  c \\\n  d\\\n\n  e\"", r#""b\nc d e""#);
    check("\"b \t\n  c\"", "\"b c\"");
    check(r#""\x41\ud83d\ude00\ud83d\/\ \t""#, "\"A😀\u{fffd}/ \\t\"");
    check(r#""b\nc \"d\" \\ e""#, r#""b\nc \"d\" \\ e""#);
    let others = "\"\\0\\a\\b\\t\\\t\\v\\f\\r\\e\\ \\N\\_\\L\\P\"";
    let expected = "\0\u{7}\u{8}\t\t\u{b}\u{c}\r\u{1b} \u{85}\u{a0}\u{2028}\u{2029}";
    check(others, &format!("{expected:?}"));
    check(r#""\ud83d\u0041""#, "\"\u{fffd}A\"");
    check("'it''s'", "\"it's\"");
    check("'b\n\n\n  c'", r#""b\n\nc""#);
    check("b\n  c\n\n  d # e", r#""b c\nd""#);
    check("b\n  - c", "\"b - c\"");
    // boundary-yaml-quote-escaped-at-end, boundary-yaml-single-quote-never-closed-then-empty
    check("'two\nempty: ''", r#""two empty: '""#);
    check_all(&[
        ("a: \"b\\\"", "{a: \"b\\\"\"}"),
        ("a: \"b c\\\"\nd: \"e\"", r#"{a: "b c\"", d: "e"}"#),
        // boundary-yaml-cr-in-text
        ("a: b\rc: d", r#"{a: "b", c: "d"}"#),
        ("a: |\r  b\rc: 1", r#"{a: "b\n", c: 1}"#),
        ("# a\rb: 1", "{b: 1}"),
    ]);
    are_malformed(&[
        r#"a: "\q""#,
        r#"a: "\u00g0""#,
        r#"a: "\U00110000""#,
        r#"a: "b" c"#,
        r#"a: "b"#,
        "a: \"b\rc\"",
        "a: [\"b\\\"",
        "a: 'b''\nc: 1",
        "a: \"b\nc\"",
        "a: \"b\\\nc\"",
        "a: 'b",
        "a: b\n c # d\n e",
        "a: @b",
        "a: `b`",
        "a: %b",
        "a: ,b",
        "a: \"b\"#c",
    ]);
}

#[test]
fn block_texts() {
    // line-endings/boundary-crlf-properties, frontmatter/boundary-dashes-inside-value
    check("|\r\n  c\r\n  d", r#""c\nd\n""#);
    check("|\n  b\n  ---\n  c", r#""b\n---\nc\n""#);
    // No capture.
    check("|-\n b", "\"b\"");
    check("|+\n b\n\n", r#""b\n\n""#);
    check("|\n b\n\n", r#""b\n""#);
    check("|2\n   b", r#"" b\n""#);
    check("|-2 # c\n   b", "\" b\"");
    check("|\n \n  b", r#""\nb\n""#);
    check("|\n  b\n   \n  c", r#""b\n \nc\n""#);
    check("|", "\"\"");
    check("|1\n  \n \n", "\"\"");
    // A single line of spaces counts, by captures that are not in the corpus yet.
    check("|+\n   ", r#""\n""#);
    check(">+\n   ", r#""\n""#);
    check("|+\n", r#""""#);
    check("|\n   ", r#""""#);
    check("|+1\n  \n\n", r#""\n\n""#);
    check("|\n b\n   \n", r#""b\n  \n""#);
    check(
        ">\n b\n c\n\n d\n  e\n f\n\n  g\n\n\n h",
        r#""b c\nd\n e\nf\n\n g\n\n\nh\n""#,
    );
    check(">\n\n b\n c", r#""\nb c\n""#);
    check(">\n \tb\n c", r#""\tb\nc\n""#);
    check_all(&[
        ("a: |\n b\n# c\nd: 1", r#"{a: "b\n", d: 1}"#),
        ("a:\n  b: |2\n     c", r#"{a: {b: " c\n"}}"#),
        ("a: |\nb: 1", r#"{a: "", b: 1}"#),
        ("a:\n  - |\n   b\n  - c", r#"{a: ["b\n", "c"]}"#),
    ]);
    are_malformed(&[
        "a: |0\n b",
        "a: |2+3\n b",
        "a: |# c\n b",
        "a: | b",
        "a: |9\n   b",
        "a: |\n   \n  b",
        "a: |\n  b\n c",
        "a: |\n\tb",
        "a: |\n\t\nb: 1",
        "a: |\n  b\n \t# c",
    ]);
}

#[test]
fn blocks() {
    check_all(&[
        // properties/malformed-tags-map, malformed-aliases-nested, frontmatter/unicode-nbsp-in-key
        ("a:\n  b: c", r#"{a: {b: "c"}}"#),
        ("a:\n  - [b, c]\n  - d: e", r#"{a: [["b", "c"], {d: "e"}]}"#),
        ("a\u{a0}b: 1", "{a\u{a0}b: 1}"),
        // No capture.
        ("a:\n  b:\n    - 1\n    - c: 2", "{a: {b: [1, {c: 2}]}}"),
        ("a:\n- b\n- c\nd: 1", r#"{a: ["b", "c"], d: 1}"#),
        ("# b\na: 1 # c\n\n# d", "{a: 1}"),
        (
            "a:\n - b: 1\n   c: 2\n -\n   d: 3\n - - e",
            r#"{a: [{b: 1, c: 2}, {d: 3}, ["e"]]}"#,
        ),
        ("a:\n-\n- b", r#"{a: [null, "b"]}"#),
        ("? a\n: b\n? c\nd : 1", r#"{a: "b", c: null, d: 1}"#),
        ("? - a\n: - b", r#"{[ a ]: ["b"]}"#),
        // boundary-yaml-key-empty, boundary-yaml-colon-on-next-line, boundary-yaml-colon-after-list
        (": a", r#"{: "a"}"#),
        ("a: 1\na\n  : b", "Malformed"),
        ("a: b\n  : c", r#"{a: "b", : "c"}"#),
        ("a: 1\nb\n  : c", r#"{a: 1, b: "c"}"#),
        ("x: [1, 2]: y", r#"{x: [1, 2], : "y"}"#),
        // What does not belong after a key with a `?` is nothing: boundary-yaml-explicit-key-then-list
        ("? a\n- b\nc: 1", "{a: null, c: 1}"),
        ("? a\n  : 1", "{a: 1}"),
        ("?\n  : a", r#"{: "a"}"#),
        // What is on the line of such a `:` is further in than that.
        ("a: b\n  : c\n  d", "Malformed"),
        ("a: b\n  : c\n   d", r#"{a: "b", : "c d"}"#),
        ("a: b\n  :\n c", r#"{a: "b", : "c"}"#),
        ("b\n  : c", "Malformed"),
        // What does not belong below a key is dropped, but not a `:`.
        ("? a\n  b\n  - c\n  : d", r#"{a b - c: "d"}"#),
        ("? [a]\n  b\n  : c", r#"{[ a ]: null, : "c"}"#),
        ("? a\n- b\n  : c", "{a: null}"),
        // boundary-yaml-byte-order-mark-second-line
        ("# n\n\u{feff}a: 1", "{a: 1}"),
        ("a: 1\n\u{feff}b: 2", "{a: 1, \u{feff}b: 2}"),
        // boundary-yaml-tab-alone
        ("a:\n\t\nb: 1", "Malformed"),
        ("a:\n\n\t\nb: 1", "{a: null, b: 1}"),
        ("a:\n\t\n\n", "{a: null}"),
        ("a:\n\t ", "Malformed"),
        ("a:\n- \t!x b", "Malformed"),
        ("a:\n- \tb", r#"{a: ["b"]}"#),
        // A line with a tab is not blank.
        ("a: b\n\n \t\n  c", r#"{a: "b\n\nc"}"#),
        ("a: b\n \t\n  c", r#"{a: "b\nc"}"#),
        ("a: b\n\t\n  c", "Malformed"),
        ("a: 'b\n\t\n c'", "Malformed"),
        ("a:\n  b: c\n \t\n   d", "Malformed"),
        // Captured, but not in the corpus yet: one below a mapping there is dropped with it. The others are by the package.
        ("? [a]\n  b: 2\n  : c", "{[ a ]: null}"),
        ("? [a]\n  b: 2\n: c", r#"{[ a ]: null, : "c"}"#),
        ("? [a]\n   b: 2\n  : c", r#"{[ a ]: null, : "c"}"#),
        ("? [a]\n  b\n   c: 2\n  : c\nd: 1", "{[ a ]: null, d: 1}"),
        ("? [a]\n  \"b\\\" # \" : 2\n  : c", "{[ a ]: null}"),
        // Quotes and brackets in a word are none.
        ("? [a]\n  b [c: d]\n  : e", "{[ a ]: null}"),
        ("? [a]\n  b 'c: d'\n  : e", "{[ a ]: null}"),
        ("? [a]\n  b '  : d\n  : e", "{[ a ]: null}"),
        ("? [a]\n  'c: d'\n  : e", r#"{[ a ]: null, : "e"}"#),
        ("? [a]\n  b  \t : d\n  : e", "{[ a ]: null}"),
        ("? [a]\n  !t &x [b, \"]\"]: 2\n  : c", "{[ a ]: null}"),
        ("? [a]\n  {b: 2}\n  : c", r#"{[ a ]: null, : "c"}"#),
        ("? [a]\n  b # d: 2\n   : c", r#"{[ a ]: null, : "c"}"#),
        ("? [a]\n  - b: 2\n  : c", r#"{[ a ]: null, : "c"}"#),
        ("? [a]\n  - b\n   : c", "{[ a ]: null}"),
        ("? [a]\n  ? b\n  : c", "{[ a ]: null}"),
        // Behind a blank line no key in brackets can be, but these lines are in the text.
        ("a: |+\n  b\n\n\n[c]: 1", r#"{a: "b\n\n\n", [ c ]: 1}"#),
        (
            "a:\n  b: >+\n    c\n\n[d]: 1",
            r#"{a: {b: "c\n\n"}, [ d ]: 1}"#,
        ),
        ("a: |\n  b\n\n[c]: 1", "Malformed"),
        // As in the package, a comment without a space can be further out than its value, and then the text goes on there.
        ("a:\n#b\n  c\nd: 1", "Malformed"),
        ("a:\n# b\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        ("a:\n #b\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        // Nor can a text go on where one is that is right below an empty line.
        ("a:\n\n# b\n  c\nd: 1", "Malformed"),
        ("a:\n\n#\n  1\nd: 1", "Malformed"),
        ("a: &x\n# b\n\n# c\n# d\n  !t e\nf: 1", "Malformed"),
        ("a:\n\n# b\n  c\nd", r#"{a: "c d"}"#),
        ("a:\n  -\n\n# b\n    c\n  - d", r#"{a: ["c - d"]}"#),
        ("a:\n\n# b\n  \"c\"\nd: 1", r#"{a: "c", d: 1}"#),
        ("a:\n\n # b\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        ("a:\n \n# b\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        ("a:\n# b\n\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        ("a:\r\n\r\n# b\r\n  c\r\nd: 1", r#"{a: "c", d: 1}"#),
        ("a:\n#b\n  - c\nd: 1", r#"{a: ["c"], d: 1}"#),
        ("a:\n#b\n  c\nd", r#"{a: "c d"}"#),
        (
            "x:\n  a:\n #b\n   #c\n # d\n    e\n f",
            r#"{x: {a: "e f"}}"#,
        ),
        ("x:\n  a:\n #b\n    e\nf", "Malformed"),
        ("a:\n#b\n !t\n c\nd", r#"{a: "c d"}"#),
        // Only below something it is dropped, or else the note has it before its first `---`.
        ("\u{feff}\u{feff}a: 1", "{\u{feff}a: 1}"),
        (" a: 1\n b: 2", "{a: 1, b: 2}"),
        ("a:\n \tb", r#"{a: "b"}"#),
        ("a: 1\n\t\nb: 2\n\t# c", "{a: 1, b: 2}"),
        ("a: 1\n...\n# b", "{a: 1}"),
        ("a: 1\n...b: 1", "{a: 1, ...b: 1}"),
        ("\u{feff}a: 1", "{a: 1}"),
        ("---x: 1", "{---x: 1}"),
        ("a:\u{a0}b: 1", "{a:\u{a0}b: 1}"),
        ("\"a\": 1\n'b' : 2", "{a: 1, b: 2}"),
    ]);
    // frontmatter/malformed-colon-in-value, malformed-tab-indent, malformed-duplicate-key, unicode-nbsp-alone-in-line,
    // and broken-yaml of the malformed vault
    are_malformed(&[
        "a: b: c",
        "a:\n\tb: 1",
        "a: 1\na: 2",
        "a: b\n\u{a0}",
        "type: note\nnested:\n  key: value\n    bad-indent: broken",
    ]);
    // No capture.
    are_malformed(&[
        "a: 1\n...\nb: 1",
        "a: 1\n---  b\nc: 1",
        "a: 1\n--- b: c",
        "a:\n  &x - b",
        "\"a\n  b\": 1",
        "a: 1\n\"b\n  c\": 1",
        "  a: 1\n \tb: 2",
        "a: - b",
        "a: ? b",
        "a: : b",
        "a:\n  b: 1\n c: 2",
        "a:\n  b: 1\n   c: 2",
        "a:\n - b\n- c",
        "a:\n  - b\n  c: 1",
        " a: 1\nb: 2",
        "-\ta: 1",
        "a: b\n  c: d",
        "a: b\n\tc",
        "\"a\":1",
        "a\nb: 1",
        "%YAML 1.2\na: 1",
    ]);
    // frontmatter/boundary-empty, boundary-comment-only, malformed-list-document, malformed-no-space-after-colon,
    // unicode-nbsp-before-value. The others have no capture.
    for yaml in [
        "",
        " ",
        "\n",
        "# a",
        "a",
        "a:1",
        "a:\u{a0}b",
        "- a",
        "[a]",
        "{}",
        "...",
    ] {
        assert_eq!(read(yaml), "Nothing", "{yaml:?}");
    }
}

/// Trial captures of `properties/tab-comment-…`, `comment-one-in-then-list-key` and `document-end-then-percent`, and
/// the package around them.
#[test]
fn comments_behind_tabs_and_lines_after_the_end() {
    are_malformed(&[
        "a:\n\t# b\n  c\nd: 1",
        "a:\n\n\t# b\n  c\nd: 1",
        "a:\n\t#\n  c\nd: 1",
        // By the package. The spaces before the tab count.
        "x:\n  a:\n \t# b\n   c\n  d: 1",
        "x:\n  a:\n  \t# b\n   c\n  d: 1",
        "a:\n\t# b\n  # e\n  c\nd: 1",
    ]);
    check_all(&[
        ("a:\n\t# b\n  c", r#"{a: "c"}"#),
        ("a:\n\t# b\n  \"c\"\nd: 1", r#"{a: "c", d: 1}"#),
        // By the package.
        ("a:\n \t# b\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        // Not right behind the first tab it does not touch, however far out it is.
        ("a:\n\t # b\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        ("a:\n\t\t# b\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        ("x:\n  a:\n\t #b\n   c\n  d: 1", r#"{x: {a: "c", d: 1}}"#),
        ("x:\n  a:\n \t\t#b\n   c\n  d: 1", r#"{x: {a: "c", d: 1}}"#),
        ("a:\n\t # b\n  |\nd: 1", r#"{a: "", d: 1}"#),
        ("x:\n  a:\n   \t# b\n   c\n  d: 1", r#"{x: {a: "c", d: 1}}"#),
        ("a:\n\t# b\n  - c\nd: 1", r#"{a: ["c"], d: 1}"#),
        ("a: 1\n\t# b\nd: 1", "{a: 1, d: 1}"),
        // No other line that starts with a `%` counts.
        ("a: b\n...\n%c: 1", r#"{a: "b"}"#),
        // By the package.
        ("a: b\n... # c\n%\n\n# d\n%e # f", r#"{a: "b"}"#),
        ("a: b\n...\n%YAML 1.2", r#"{a: "b"}"#),
        ("a: b\n...\n%YAML \t10.23 # c d", r#"{a: "b"}"#),
        ("a: b\n...\n%TAG ! c", r#"{a: "b"}"#),
        ("a: b\n...\n%yaml", r#"{a: "b"}"#),
    ]);
    are_malformed(&[
        "a: b\n...\n %c",
        "a: b\n...\n%c\nd",
        "%c\na: b",
        "a: b\n%c",
        "a: b\n...\n%YAML",
        "a: b\n...\n%YAML 1",
        "a: b\n...\n%YAML 1.",
        "a: b\n...\n%YAML .2",
        "a: b\n...\n%YAML 1.2.3",
        "a: b\n...\n%YAML 1.2 3",
        "a: b\n...\n%YAML # 1.2",
        "a: b\n...\n%TAG c",
        "a: b\n...\n%TAG c d e",
    ]);
}

/// Which comments and blank lines belong to the entry before a key. Only the first here is captured, as
/// `comment-one-in-then-list-key`, and the last of the second list, as `malformed-yaml-explicit-key-odd-signs-over-lines`.
/// The others are by the package.
#[test]
fn what_is_between_two_entries() {
    let together = [
        "a: 1\n # n",
        "a: 1\n\n # n",
        "a: 1 # n",
        "a: 1 # n\n # n",
        "a: 1\n # n\n\n  # n",
        "a: |\n  1",
        "a: |\n",
        "a:\n- 1\n # n",
        // As far in as the list, or further out than one in it.
        "a:\n  - 1\n  # n\n",
        "a:\n  - 1\n# n\n   # n\n",
        "a:\n  - - 1\n   # n\n",
        "a:\n  - b: 1\n    # n\n",
        "a:\n  -\n# n\n",
        "a:\n  b:\n\n",
        "a:\n  - 1\n   # n",
        "a: 1\r\n # n\r",
        "a:\r  - 1\r  # n\r",
    ];
    let apart = [
        "a: 1\n",
        "a: 1\n# n",
        "a: 1\n\t# n",
        "a: 1\n # n\n",
        "a: 1\n# n\n # n",
        "a: 1\n # n\n# n",
        "a: 1 # n\n",
        "a: 1\n   ",
        "a:\r  - 1\r  \r",
        "a: |\n  1\n",
        "a: |\n  1\n # n",
        "a: |\n\n",
        "a:\n- 1\n# n\n # n",
        "a:\n  - 1\n # n",
        "a:\n  - 1\n   # n\n",
        "a:\n  - 1\n   # n\n # n",
        "a:\n  - - 1\n     # n\n",
        "a: [1,\n  2]\n",
    ];
    for before in together {
        let read = |after: &str| read(&format!("{before}\n{after}"));
        let list = read("[k]: v");
        assert!(list.ends_with(r#", [ k ]: "v"}"#), "{before:?} {list}");
        let empty = read("? : v");
        assert!(empty.ends_with(", { : v }: null}"), "{before:?} {empty}");
    }
    for before in apart {
        let read = |after: &str| read(&format!("{before}\n{after}"));
        assert_eq!(read("[k]: v"), "Malformed", "{before:?}");
        let empty = read("? : v");
        assert!(empty.ends_with(r#", : "v"}"#), "{before:?} {empty}");
    }
    // Without a value a key in brackets can always be there.
    for before in ["a:\n", "a:\n# n", "? a\n", "a:\n # n\n"] {
        let list = read(&format!("{before}\n[k]: v"));
        assert!(list.ends_with(r#", [ k ]: "v"}"#), "{before:?} {list}");
        let empty = read(&format!("{before}\n? : v"));
        assert!(empty.ends_with(r#", : "v"}"#), "{before:?} {empty}");
    }
    for before in [
        "a:\n# n\n # n",
        "? - a\n",
        "?\n",
        "? |\n  a\n",
        "? ? a\n [&\n",
    ] {
        let empty = read(&format!("{before}\n? : v"));
        assert!(empty.ends_with(", { : v }: null}"), "{before:?} {empty}");
    }
    check_all(&[
        // What is dropped is something.
        ("? a\n\n- b\n? : c", "{a: null, { : c }: null}"),
        ("? a\n# n\n- b\n # n\n? : c", "{a: null, { : c }: null}"),
        // malformed-yaml-explicit-key-odd-signs-over-lines
        ("?  1|\n  [&\n\n? : ?*\n  #", r#"{1| [&: null, : "?*"}"#),
        (
            "a: 1\n\n? &x : b: v\n       c: *x",
            r#"{a: 1, : {b: "v", c: null}}"#,
        ),
        ("a: 1\n\n? : v\n   w", r#"{a: 1, : "v w"}"#),
        ("a: 1\n\n?\n  : v", r#"{a: 1, : "v"}"#),
        ("a: 1\n\n? k: v\n: 1", "{a: 1, { k: v }: 1}"),
        // In a mapping that is further in, no key in brackets is behind a value, but one is behind a comment there.
        ("x:\n  a:\n  [k]: v", r#"{x: {a: null, [ k ]: "v"}}"#),
        (
            "x:\n  a:\n    - 1\n    # n\n  [k]: v",
            r#"{x: {a: [1], [ k ]: "v"}}"#,
        ),
        (
            "x:\n  a: |\n    1\n  [k]: v",
            r#"{x: {a: "1\n", [ k ]: "v"}}"#,
        ),
        ("x:\n  a: 1\n   # n\n  ? : v", "{x: {a: 1, { : v }: null}}"),
    ]);
    are_malformed(&[
        "a: 1\n\n? : v\n  w",
        "a: 1\n\n?  : v\n   w",
        "x:\n  a: 1\n  [k]: v",
        "x:\n  a: 1\n   # n\n  [k]: v",
    ]);
}

/// Behind the `|` of a key. Only the first is captured, as `malformed-yaml-explicit-key-block-text-with-star`.
#[test]
fn what_is_dropped_behind_the_mark_of_a_block_text() {
    check_all(&[
        ("?\n  |  *", "{: null}"),
        ("? | *\n: 1\nb: 2", "{: 1, b: 2}"),
        ("? |+ 'a", "{: null}"),
        ("? > \"a\"", "{: null}"),
        ("? | &", "{: null}"),
        ("? | !a", "{: null}"),
    ]);
    are_malformed(&[
        "? | a",
        "? | []",
        "? | *\n",
        "? | *\nb: 1",
        "? | *\n\n: 1",
        "? | *\n  : 1",
        "a: | *",
        "? - | *",
    ]);
}

#[test]
fn brackets() {
    check_all(&[
        // frontmatter/malformed-json
        (
            r#"{"a": 1, "b": [1, {"c": null}]}"#,
            "{a: 1, b: [1, {c: null}]}",
        ),
        ("a: [b, c]\nd: {e: 1}", r#"{a: ["b", "c"], d: {e: 1}}"#),
        // link-properties/without-quotes
        ("see: [[Tower]]", r#"{see: [["Tower"]]}"#),
        // No capture.
        (
            "a: [b: 1, ? c, d:, : e]",
            r#"{a: [{b: 1}, {c: null}, {d: null}, {: "e"}]}"#,
        ),
        (
            r#"a: ["b":1, c:1, :d, ::]"#,
            r#"{a: [{b: 1}, "c:1", ":d", {:: null}]}"#,
        ),
        ("a: {b, c: , \"d\" :1, }", "{a: {b: null, c: null, d: 1}}"),
        ("a: [b\n c, # d\n]", r#"{a: ["b c"]}"#),
        ("a: [[b]\n]", r#"{a: [["b"]]}"#),
        ("a:\n  b: [\n  ]", "{a: {b: []}}"),
        ("a: {b\n : c}", r#"{a: {b: "c"}}"#),
        ("a: [-b, b#c]", r#"{a: ["-b", "b#c"]}"#),
        ("title: {{title}}", "{title: {{ title }: null}}"),
        // boundary-yaml-tag-touching-list-in-brackets
        ("a: [![b]]", r#"{a: [["b"]]}"#),
    ]);
    // boundary-yaml-tag-touching-list-in-mapping, boundary-yaml-key-list-behind-blank-line
    are_malformed(&["{a: 1, b: ![true]}", "a: 1\n\n[b]: c", "a: 1\n# n\n[b]: c"]);
    check_all(&[
        ("a:\n\n[b]: c", r#"{a: null, [ b ]: "c"}"#),
        ("a: 1\n[b]: c", r#"{a: 1, [ b ]: "c"}"#),
    ]);
    // frontmatter/malformed-unclosed-list
    are_malformed(&["a: [1, 2", "a: [b\nc: d"]);
    are_malformed(&[
        "a: [b,, c]",
        "a: [,]",
        "a: {,}",
        "a: [-]",
        "a: [- b]",
        "a: [b\n : c]",
        "a: [\n1\n]",
        "a: [\n\tb]",
        "a: [b] c",
        "a: [b]# c",
        "a: [b}",
        "a: [[b\n]]",
        "a:\n  b: [\n ]",
        "a: {b: 1, b: 2}",
        "a: [|b]",
        "a: [#b\n ]",
        "[a]:1",
    ]);
}

/// Only `boundary-yaml-alias-…`, `-tag-…` and `-merge-key` have captures, for the usual ones.
#[test]
fn anchors_aliases_and_tags() {
    check_all(&[
        ("a: &x 1\nb: *x", "{a: 1, b: 1}"),
        ("a: &x [1]\nb: [*x, *x]", "{a: [1], b: [[1], [1]]}"),
        ("a: &x\n  c: 1\n<<: *x", "{a: {c: 1}, <<: {c: 1}}"),
        ("&x a: 1\nb: *x", r#"{a: 1, b: "a"}"#),
        // The key becomes a text, but not what it was.
        ("&x 1: a\nb:\n  c: *x", r#"{1: "a", b: {c: 1}}"#),
        ("a:\n  &x 1: b\nc: *x", r#"{a: {1: "b"}, c: 1}"#),
        ("&x\na: 1", "{a: 1}"),
        ("a: &x\nb: *x", "{a: null, b: null}"),
        (
            "a: &x 1\nb: &x 2\nc: *x\n*x : 3",
            "{2: 3, a: 1, b: 2, c: 2}",
        ),
        ("a: &x\n  !y 1\nb: *x", r#"{a: "1", b: "1"}"#),
        (
            "a: !!str 1\nb: !!int \"1\"\nc: !!int b\nd: !!null",
            r#"{a: "1", b: 1, c: "b", d: null}"#,
        ),
        (
            "a: !!float 1\nb: !!float 1.5\nc: !!bool \"true\"",
            r#"{a: "1", b: 1.5, c: true}"#,
        ),
        (
            "a: !<tag:yaml.org,2002:str> 1\nb: !x\nc: ! 1",
            r#"{a: "1", b: "", c: "1"}"#,
        ),
        (
            "a: [&b[1], !x\"c\", !é, !é d]",
            r#"{a: [[1], "c", "é", "é d"]}"#,
        ),
        ("a:\n  &x\n  ? b", "{a: {b: null}}"),
        ("a: !!int 1.5", r#"{a: "1.5"}"#),
        ("a: [? b\n  : c]", r#"{a: [{b: "c"}]}"#),
        ("a: [!x, &b , !!str]", r#"{a: ["", null, ""]}"#),
        ("a: !x [b]", r#"{a: ["b"]}"#),
    ]);
    are_malformed(&[
        "a: *x",
        "a: *x\nb: &x 1",
        "a: &x [*x]",
        "a: &x 1\nb: &x [*x]",
        "a: &x 1\n*x: 2",
        "a: &x 1\nb: !y *x",
        "a: &x &y 1",
        "a: &x\n  &y 1",
        "a: !x !y 1",
        "a: &",
        "a: *",
        "a: !e!x 1",
        "a: !<x",
        "a: ![[b]]",
        "a: &\"[[b]]\"",
        "a: !é",
        "a: [!é: b]",
        "a: [&x[b]: c]",
        "a: !!",
        "a: [!! b]",
        "&x ? a",
        "a: 1\n!x ? b",
        "a: &x - b",
        "a: !-% b",
        "a: !a%2 b",
    ]);
}

#[test]
fn keys() {
    check_all(&[
        // properties/boundary-numeric-keys
        ("b: 1\n10: 2\na: 3\n2: 4", "{2: 4, 10: 2, b: 1, a: 3}"),
        // No capture. Only the first ten digits can be such numbers.
        (
            "-1: a\n4294967295: b\n4294967294: c\n01: d\n1.5: e\n\"02\": f\n0: g",
            r#"{0: "g", 1: "d", 4294967294: "c", -1: "a", 4294967295: "b", 1.5: "e", 02: "f"}"#,
        ),
        (
            "0x1F: a\n1e21: b\n1e-7: c\n1e6: d",
            r#"{31: "a", 1000000: "d", 1e+21: "b", 1e-7: "c"}"#,
        ),
        ("-0: 1\na: 2\n[-0]: 3", "{0: 1, a: 2, [ -0 ]: 3}"),
        (
            "True: 1\n~: 2\n.inf: 3\n.nan: 4\n.NaN: 5",
            "{true: 1, : 2, Infinity: 3, NaN: 5}",
        ),
        // The first gives the place, and the last the value.
        ("true: 1\na: 2\n\"true\": 3", "{true: 3, a: 2}"),
        ("\"\": 1\na: 2\n~: 3", "{: 3, a: 2}"),
        ("[a, \"b\", 'c', 010]: 1", "{[ a, \"b\", 'c', 10 ]: 1}"),
        (
            "[]: 1\n{}: 2\n[a]: 3\n? [a]\n: 4",
            "{[]: 1, {}: 2, [ a ]: 4}",
        ),
        // As the package writes them: boundary-yaml-template-as-key, boundary-yaml-key-list-with-tag,
        // boundary-yaml-key-list-long
        ("{{a: b}: c}: 1", "{{\n  ? { a: b }\n  : c\n}: 1}"),
        ("{{a}}: 1", "{{ ? { a } }: 1}"),
        ("[!a]: b\n[&a c]: d", r#"{[ !a "" ]: "b", [ &a c ]: "d"}"#),
        ("a: &x [1]\n*x : 2\n[*x]: 3", "{a: [1], *x: 2, [ *x ]: 3}"),
        ("[1e3, 0x1F, 1.50]: b", r#"{[ 1e+3, 0x1f, 1.50 ]: "b"}"#),
        ("a:\n  ? ::", "{a: {{ \":\": }: null}}"),
        (
            "? - a, b\n  - |\n   c\"\\\n: 1",
            r#"{[ "a, b", "c\"\\\n" ]: 1}"#,
        ),
    ]);
    are_malformed(&[
        "1: a\n1.0: b",
        "~: 1\nnull: 2",
        "a:\n  b: 1\n  b: 2",
        "a: 1\n\"a\": 1",
    ]);
    // The rest is by the package `yaml`. A `:` right below a `?` is that of a key of nothing.
    check_all(&[
        ("?\n: a\nb: 1", r#"{: "a", b: 1}"#),
        ("? a\n:\n? b", "{a: null, b: null}"),
        (
            r#"? [!<tag:yaml.org,2002:str> 1, !<tag:yaml.org,2002:int> 2]"#,
            r#"{[ !!str "1", !!int 2 ]: null}"#,
        ),
        (
            r#"? ['a"b''c', "d'e", 'f"g', "h'i\"j", 'k''l']"#,
            r#"{[ 'a"b''c', "d'e", 'f"g', "h'i\"j", 'k''l' ]: null}"#,
        ),
        // A `!` alone has a name before a list or a mapping.
        (
            "? [! [a], &x ! {b: ! 1}]",
            r#"{[ !!seq [ a ], &x !!map { b: ! "1" } ]: null}"#,
        ),
        // Without quotes in the note, and with both kinds in the text.
        (
            "? - a\"b, 'c\n  - d\"e, f\n  - d'e, f",
            r#"{[ "a\"b, 'c", 'd"e, f', "d'e, f" ]: null}"#,
        ),
        // A tab behind the `#` is as a space.
        ("a:\n#\tb\n  c\nd: 1", r#"{a: "c", d: 1}"#),
        ("?\n  !!str : a", r#"{: "a"}"#),
        ("?\n  &b : a\nc: *b", r#"{: "a", c: null}"#),
        ("? !!str : a", r#"{{ !!str "": a }: null}"#),
        // A tab alone below a key is wrong only at the end.
        ("?\n\t\nb: 1", "{: null, b: 1}"),
        ("? a\n\t\nb: 1", "{a: null, b: 1}"),
        ("? a\n \t", "{a: null}"),
        ("? a\n- b\n\t", "{a: null}"),
        ("a:\n  b:\n   \t", "{a: {b: null}}"),
        ("a:\n      #b\n  c\n  d\ne: 1", r#"{a: "c d", e: 1}"#),
        ("a:\n#b\n  c:\n   d\nf: 1", r#"{a: {c: "d"}, f: 1}"#),
        ("? [a]\n  &x \"b: 2\"\n  : c", r#"{[ a ]: null, : "c"}"#),
        ("? [a]\n  [\"b]: 2\", c]\n  : c", r#"{[ a ]: null, : "c"}"#),
        ("a:\n\n\t# b", "{a: null}"),
        ("a:\n  b:\n\t\nc: 1", "{a: {b: null}, c: 1}"),
        ("a:\n-\n\t\n- c", r#"{a: [null, "c"]}"#),
        ("a:\n  b:\n   \t\n  c: 1", "{a: {b: null, c: 1}}"),
        ("a:\n\t\n\n", "{a: null}"),
        ("? a\n: b\n\t", r#"{a: "b"}"#),
    ]);
    are_malformed(&[
        // An open text goes on over a blank line, so an escaped quote before that is not its last character.
        "a: \"b\\\"\n\nd: \"e\"",
        "a: 'b''\n\nd: 'e'",
        "a\n  : 1",
        "\"a\"\n  : 1",
        "[a]\n  : 1",
        "- a\n  : 1",
        "a:\n\n\t",
        "a:\n  b:\n\t\n  c: 1",
        "a:\n  b:\n  \t\n  c: 1",
        "a:\n  ?\n  \t",
        "a:\r\n# b\r\n\t ",
        "a:\n  b:\n  \t",
        "a:\n  -\n \t",
        "?\n\t",
        "? a\n\t",
        "? a\n\n# b\n\t",
        "a:\n  ? b\n\t",
        "? a\n:\n\t",
        "? a\n:\n\t\nb: 1",
    ]);
    let long = "é".repeat(1024);
    assert_eq!(read(&format!("{long}: 1")), format!("{{{long}: 1}}"));
    are_malformed(&[&format!("{long}é: 1"), &format!("a: [{long}é: 1]")]);
    assert_eq!(read(&format!("? {long}é\n: 1")), format!("{{{long}é: 1}}"));
}

/// The first of each is captured, but not in the corpus yet. The others are by the package `yaml`.
#[test]
fn names_of_keys_have_lines() {
    // What is wider than 80, where each comma counts twice.
    let name = |last: &str| {
        let parts = "b, ".repeat(18) + last;
        (format!("? [{parts}]"), format!("{{[ {parts} ]: null}}"))
    };
    let (yaml, expected) = name("bbbb");
    assert_eq!(read(&yaml), expected);
    let (yaml, expected) = name("bbbbb");
    let in_lines = expected.replace(", ", ",\n  ").replace("[ ", "[\n  ");
    assert_eq!(read(&yaml), in_lines.replace(" ]", "\n]"));
    let word = |count: usize| vec!["abcd"; count].join(" ");
    let (long, end) = (word(15), word(2));
    let check_name = |yaml: &str, name: &str| {
        assert_eq!(
            read(&format!("{yaml}: 1")),
            format!("{{{name}: 1}}"),
            "{yaml:?}"
        );
    };
    // Long texts break at a space, up to where that is before column 80.
    check_name(
        &format!("{{{{{long} {end}}}}}"),
        &format!(
            "{{\n  ? {{\n      {}\n        abcd {end}\n    }}\n}}",
            word(14)
        ),
    );
    check_name(
        &format!("[{long} {end}, 'b']"),
        &format!("[\n  {long}\n    {end},\n  'b'\n]"),
    );
    check_name(
        &format!("[{long} ab, b]"),
        &format!("[\n  {long} ab,\n  b\n]"),
    );
    check_name(
        &format!("[{long} abc, b]"),
        &format!("[\n  {long}\n    abc,\n  b\n]"),
    );
    check_name(
        &format!("['{long} {end}', b]"),
        &format!("[\n  '{long}\n    {end}',\n  b\n]"),
    );
    let wide = "&abcdefghijkl";
    // In quotes in a word, but not in an escape, nor in a character of two halves.
    for (count, first, second) in [
        (72, "\\\"", "bbb, "),
        (73, "", "\\\"bbb, "),
        (72, "😀", "😀😀, "),
        (74, "", "😀😀😀, "),
    ] {
        let start = "a".repeat(count);
        check_name(
            &format!("[\"{start}{first}{second}\"]"),
            &format!("[\n  \"{start}{first}\\\n    {second}\"\n]"),
        );
    }
    // An alias as a key has a line of its own, and takes no room.
    let alias = read(&format!("b: {wide} 1\n? {{*abcdefghijkl : {}}}", word(16)));
    assert!(
        alias.contains(&format!("  : {}\n    abcd\n", word(15))),
        "{alias}"
    );
    // There is room for 20, however far in.
    let (open, close) = ("[".repeat(20), "]".repeat(20));
    let name = read(&format!("? {open}{}{close}", word(8)));
    let lines = name.lines().filter(|line| line.contains("abcd"));
    let lines: Vec<_> = lines.map(str::trim).collect();
    assert_eq!(lines, ["abcd", &word(4), &word(3)]);
    // Not in two, and not before a value.
    let spaces = long.replace(' ', "  ");
    check_name(
        &format!("[{spaces}, b]"),
        &format!("[\n  {spaces},\n  b\n]"),
    );
    check_name(
        &format!("{{{long} {end}: 1}}"),
        &format!("{{\n  {long} {end}: 1\n}}"),
    );
    // An anchor or a tag takes from the first line also what is in its list, or behind it in the same. Captured, but not
    // in the corpus yet. The others are by the package.
    let text = "bb xxxxxxxxxxxxxxx xxxxxxxxxxxxxxxxxxxxxxxx long word a q-z";
    check_name(
        &format!("[[[[[&x [{text}]]]]]]"),
        &format!("[\n  [\n      [ [ [ &x [ {text} ] ] ] ]\n    ]\n]"),
    );
    check_name(
        &format!("[&x [{long} ab]]"),
        &format!("[\n  &x [\n      {long} ab\n    ]\n]"),
    );
    check_name(
        &format!("{{&xyzuv a: [{long}]}}"),
        &format!(
            "{{\n  &xyzuv a:\n    [\n      {}\n        abcd\n    ]\n}}",
            word(14)
        ),
    );
    check_name(
        &format!("[&xyz [&ab [{long}]]]"),
        &format!(
            "[\n  &xyz [\n      &ab [\n          {}\n            abcd\n        ]\n    ]\n]",
            word(14)
        ),
    );
    check_name(
        &format!("[&xyzuv b, [{long}]]"),
        &format!(
            "[\n  &xyzuv b,\n  [\n      {}\n        abcd\n    ]\n]",
            word(14)
        ),
    );
    check_name(
        &format!("[&xyzuv {{a: [{long}]}}]"),
        &format!(
            "[\n  &xyzuv {{\n      a:\n        [\n          {}\n            abcd\n        ]\n    }}\n]",
            word(14)
        ),
    );
    // The same with a wide one, for a list, a text and a value, and with a key, which counts instead.
    let broken = |count: usize, spaces: usize| {
        format!("{}\n{}{}", word(13), " ".repeat(spaces), word(count))
    };
    for (yaml, name) in [
        (
            format!("[{wide} b, [{}]]", word(15)),
            format!("[\n  {wide} b,\n  [\n      {}\n    ]\n]", broken(2, 8)),
        ),
        (
            format!("[{wide} b, {}]", word(16)),
            format!("[\n  {wide} b,\n  {}\n]", broken(3, 4)),
        ),
        (
            format!("[{wide} [b], {}]", word(16)),
            format!("[\n  {wide} [ b ],\n  {}\n]", broken(3, 4)),
        ),
        (
            format!("{{? {wide} [a] : {}}}", word(16)),
            format!("{{\n  ? {wide} [ a ]\n  : {}\n}}", broken(3, 4)),
        ),
        (
            format!("{{{wide} a: [{}]}}", word(15)),
            format!("{{\n  {wide} a:\n    [\n      {}\n    ]\n}}", broken(2, 8)),
        ),
        (
            format!("{{a: {wide} b, c: [{}]}}", word(15)),
            format!(
                "{{\n  a: {wide} b,\n  c:\n    [\n      {}\n        abcd\n    ]\n}}",
                word(14)
            ),
        ),
        (
            format!("{{{wide} a: b, ? [c] : {}}}", word(16)),
            format!(
                "{{\n  {wide} a: b,\n  ? [ c ]\n  : {}\n    abcd\n}}",
                word(15)
            ),
        ),
        (
            format!("[{wide} {{a: {}}}]", word(16)),
            format!(
                "[\n  {wide} {{\n      a: {}\n        abcd\n    }}\n]",
                word(15)
            ),
        ),
    ] {
        check_name(&yaml, &name);
    }
    let word = "a".repeat(90);
    check_name(
        &format!("[a {word} b c, b]"),
        &format!("[\n  a\n    {word}\n    b c,\n  b\n]"),
    );
    for (yaml, name) in [
        // Comments and blank lines stay.
        ("? [a, # n\n   b]\n", "[\n  a, # n\n  b\n]"),
        ("? - a\n\n  - b\n", "[\n  a,\n\n  b\n]"),
        ("? [a # n\n   , b]\n", "[\n  a, # n\n  b\n]"),
        ("? [a, b # n\n  ]\n", "[\n  a,\n  b # n\n]"),
        ("? [a, b, # n\n  ]\n", "[ a, b ]"),
        ("? [ # n\n  a, b]\n", "[\n  # n\n  a,\n  b\n]"),
        ("? [\n\n\n  a]\n", "[\n\n  a\n]"),
        ("? [a\n\n  , b]\n", "[ a, b ]"),
        ("? [a, # n\n\n   b]\n", "[\n  a, # n\n  b\n]"),
        (
            "? [a,\n # n\n # m\n\n b]\n",
            "[\n  a,\n  # n\n# m\n\n  b\n]",
        ),
        ("? - a # n\n  # m\n  - b\n", "[\n  a, # n\n  # m\n  b\n]"),
        ("? -\n\n    a\n", "[ a ]"),
        (
            "? - - a # n\n  - c\n",
            "[\n  [\n      a # n\n    ],\n  c\n]",
        ),
        (
            "? {a: # n\n   1, b: 2}\n",
            "{\n  a:\n    # n\n    1,\n  b: 2\n}",
        ),
        ("? a:\n\n    - 1\n", "{\n  a:\n\n    [ 1 ]\n}"),
        ("? - - a # n\n", "[\n  [\n      a # n\n    ]\n]"),
        ("? - a: 1 # n\n", "[\n  {\n      a: 1 # n\n    }\n]"),
        (
            "? a:\n    - 1 # n\n",
            "{\n  a:\n    [\n      1 # n\n    ]\n}",
        ),
        (
            "? a:\n    - 1 # n\n  b: 2\n",
            "{\n  a:\n    [\n      1 # n\n    ],\n  b: 2\n}",
        ),
        ("? [&a#b c]\n", "[ &a#b c ]"),
        ("? [x,\n &a#b c]\n", "[ x, &a#b c ]"),
        ("? [\"-\", '?']\n", "[ \"-\", '?' ]"),
        ("? -\n\n  - b\n", "[ , b ]"),
        ("? -\n  # n\n  - b\n", "[\n  , # n\n  b\n]"),
        ("? [!t [b], &x {b: 1}]\n", "[ !t [ b ], &x { b: 1 } ]"),
        ("? b\":: c\n", "{ 'b\":': c }"),
        (
            "? [-.inf, .inf, 0.1000000000000000055511]\n",
            "[ -.inf, .inf, 0.1 ]",
        ),
        ("? {a: &x }\n", "{ a: &x  }"),
        ("? {-: a}\n", "{ \"-\": a }"),
        ("? [?: a]\n", "[ { \"?\": a } ]"),
    ] {
        check_name(yaml, name);
    }
}

/// They stay, but not in double quotes, and not in a key that has a value or is behind one that has. Captured, but not in the corpus yet.
#[test]
fn blank_lines_in_texts_in_names_of_keys() {
    for (key, name) in [
        ("{a\n\n b}", "{\n  a\n\n    b\n}"),
        ("[a\n\n b]", "[\n  a\n\n    b\n]"),
        ("{a\n\n\n b}", "{\n  a\n\n\n    b\n}"),
        ("[a\n\n b, c]", "[\n  a\n\n    b,\n  c\n]"),
        ("[c, a\n\n b]", "[\n  c,\n  a\n\n    b\n]"),
        ("{a: b\n\n c}", "{\n  a: b\n\n    c\n}"),
        ("{a\n\n b: c}", "{ \"a\\nb\": c }"),
        ("{a: 1, b\n\n c}", "{ a: 1, \"b\\nc\" }"),
        ("{b\n\n c: 1, d: 2}", "{ \"b\\nc\": 1, d: 2 }"),
        ("[[a\n\n b]]", "[\n  [\n      a\n\n        b\n    ]\n]"),
        ("[{a\n\n b}]", "[\n  {\n      a\n\n        b\n    }\n]"),
        ("{\"a\n\n b\"}", "{ \"a\\nb\" }"),
        ("['a\n\n b']", "[\n  'a\n\n    b'\n]"),
        ("[a\n\n b\n\n c]", "[\n  a\n\n    b\n\n    c\n]"),
        ("[aaaa\n\n     b]", "[\n  aaaa\n\n    b\n]"),
        (
            "[a\n\n b, 'c d', \"e\"]",
            "[\n  a\n\n    b,\n  'c d',\n  \"e\"\n]",
        ),
        ("{a: {b\n\n c: 1}}", "{ a: { \"b\\nc\": 1 } }"),
        (
            "{a: [b\n\n c]}",
            "{\n  a:\n    [\n      b\n\n        c\n    ]\n}",
        ),
        ("{? a\n\n b : c}", "{ \"a\\nb\": c }"),
        ("[a: b\n\n c]", "[\n  {\n      a: b\n\n        c\n    }\n]"),
        (
            "{abcdefghijkl: b\n\n word word word word word word word word word word word word word word}",
            "{\n  abcdefghijkl: b\n\n    word word word word word word word word word word word word word word\n}",
        ),
        (
            "[abcdefghijkl: b\n\n word word word word word word word word word word word word word word]",
            "[\n  {\n      abcdefghijkl: b\n\n        word word word word word word word word word word word word word word\n    }\n]",
        ),
        (
            "{abcdefghijkl: b\n\n word word word word word word word word word word word word word word word}",
            "{\n  abcdefghijkl: b\n\n    word word word word word word word word word word word word word word word\n}",
        ),
        (
            "[abcdefghijkl: b\n\n word word word word word word word word word word word word word word word]",
            "[\n  {\n      abcdefghijkl: b\n\n        word word word word word word word word word word word word word word\n        word\n    }\n]",
        ),
        (
            "{abcdefghijkl: b\n\n word word word word word word word word word word word word word word word word}",
            "{\n  abcdefghijkl: b\n\n    word word word word word word word word word word word word word word word\n    word\n}",
        ),
        (
            "[abcdefghijkl: b\n\n word word word word word word word word word word word word word word word word]",
            "[\n  {\n      abcdefghijkl: b\n\n        word word word word word word word word word word word word word word\n        word word\n    }\n]",
        ),
        (
            "{abcdefghijkl: b\n\n word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word}",
            "{\n  abcdefghijkl: b\n\n    word word word word word word word word word word word word word word word\n    word word word word word word word word word word word word word word word\n}",
        ),
        (
            "[abcdefghijkl: b\n\n word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word]",
            "[\n  {\n      abcdefghijkl: b\n\n        word word word word word word word word word word word word word word\n        word word word word word word word word word word word word word word\n        word word\n    }\n]",
        ),
        (
            "[&abcdefghij a\n\n word word word word word word word word word word word word word word word word word]",
            "[\n  &abcdefghij a\n\n    word word word word word word word word word word word word word word word\n    word word\n]",
        ),
        (
            "[&abcdefghij a\n\n word word word word word word word word word word word word word word word word word xx]",
            "[\n  &abcdefghij a\n\n    word word word word word word word word word word word word word word word\n    word word xx\n]",
        ),
        (
            "[a\n\n word word word word word word word word word word word word word word word word word]",
            "[\n  a\n\n    word word word word word word word word word word word word word word word\n    word word\n]",
        ),
        (
            "[a\n\n word word word word word word word word word word word word word word word word word xx]",
            "[\n  a\n\n    word word word word word word word word word word word word word word word\n    word word xx\n]",
        ),
        (
            "[!!str a\n\n word word word word word word word word word word word word word word word word word]",
            "[\n  !!str a\n\n    word word word word word word word word word word word word word word word\n    word word\n]",
        ),
        (
            "[!!str a\n\n word word word word word word word word word word word word word word word word word xx]",
            "[\n  !!str a\n\n    word word word word word word word word word word word word word word word\n    word word xx\n]",
        ),
        (
            "{b: {a\n\n word word word word word word word word word word word word word word word word word}}",
            "{\n  b:\n    {\n      a\n\n        word word word word word word word word word word word word word word\n        word word word\n    }\n}",
        ),
        (
            "[[[a\n\n word word word word word word word word word word word word word word word word word]]]",
            "[\n  [\n      [\n          a\n\n            word word word word word word word word word word word word word\n            word word word word\n        ]\n    ]\n]",
        ),
        (
            "{abcdefghijkl\n\n word word word word word word word word word word word word word word word word word}",
            "{\n  abcdefghijkl\n\n    word word word word word word word word word word word word word word word\n    word word\n}",
        ),
        (
            "{a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a \n\n b}",
            "{\n  a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a\n    a a a a a a a a a a a a\n\n    b\n}",
        ),
        ("{b\n\n c, d}", "{\n  b\n\n    c,\n  d\n}"),
        ("{d, b\n\n c}", "{\n  d,\n  b\n\n    c\n}"),
        ("{a\n\n b,}", "{\n  a\n\n    b\n}"),
        ("{'a\n\n b'}", "{\n  'a\n\n    b'\n}"),
        ("{a: 'b\n\n c'}", "{\n  a: 'b\n\n    c'\n}"),
        ("[&x a\n\n b]", "[\n  &x a\n\n    b\n]"),
        ("{&x a\n\n b}", "{\n  &x a\n\n    b\n}"),
        ("{a: &x b\n\n c}", "{\n  a: &x b\n\n    c\n}"),
        ("[!!str a\n\n b]", "[\n  !!str a\n\n    b\n]"),
        ("{x: 1, a: b\n\n c}", "{\n  x: 1,\n  a: b\n\n    c\n}"),
        ("{? a\n\n b}", "{\n  a\n\n    b\n}"),
        ("{? a\n\n b : }", "{ \"a\\nb\": }"),
        ("{a\n\n b: }", "{ \"a\\nb\": }"),
        ("['it''s\n\n b']", "[\n  'it''s\n\n    b'\n]"),
        (
            "[a\n\n word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word]",
            "[\n  a\n\n    word word word word word word word word word word word word word word word\n    word word word word word word word word word word word word word word word\n]",
        ),
        (
            "['a\n\n word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word']",
            "[\n  'a\n\n    word word word word word word word word word word word word word word word\n    word word word word word word word word word word word word word word word'\n]",
        ),
        (
            "[word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word\n\n b]",
            "[\n  word word word word word word word word word word word word word word word\n    word word word word word word word word word word word word word word word\n\n    b\n]",
        ),
        (
            "{word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word: a\n\n b}",
            "{\n  word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word: a\n\n    b\n}",
        ),
        (
            "{a: word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word\n\n b}",
            "{\n  a: word word word word word word word word word word word word word word word\n    word word word word word word word word word word word word word word word\n\n    b\n}",
        ),
        ("['a\n\n ']", "[\n  'a\n\n    '\n]"),
        ("['\n\n a']", "[\n  '\n\n    a'\n]"),
        ("[\"a\n\n b\", c\n\n d]", "[\n  \"a\\nb\",\n  c\n\n    d\n]"),
        ("{a: \"b\n\n c\"}", "{ a: \"b\\nc\" }"),
        (
            "{[a\n\n b]: c}",
            "{\n  ? [\n      a\n\n        b\n    ]\n  : c\n}",
        ),
        ("{[a\n\n b]}", "{\n  ? [\n      a\n\n        b\n    ]\n}"),
        (
            "[[a\n\n b, c], d]",
            "[\n  [\n      a\n\n        b,\n      c\n    ],\n  d\n]",
        ),
        (
            "{a: 1, b: {c\n\n d}}",
            "{\n  a: 1,\n  b:\n    {\n      c\n\n        d\n    }\n}",
        ),
        ("{a, b: c\n\n d}", "{\n  a,\n  b: c\n\n    d\n}"),
        ("{a\n\n b, c\n\n d}", "{\n  a\n\n    b,\n  c\n\n    d\n}"),
        (
            "[a\n\n b c\n d e\n\n\n f]",
            "[\n  a\n\n    b c d e\n\n\n    f\n]",
        ),
        ("[a\n\n b's]", "[\n  a\n\n    b's\n]"),
        ("[a\n\n \"b\"]", "[\n  a\n\n    \"b\"\n]"),
    ] {
        assert_eq!(
            read(&format!("? {key}\n: 1")),
            format!("{{{name}: 1}}"),
            "{key:?}"
        );
    }
}

/// Unlike a text of that length. By the package `yaml`.
#[test]
fn long_aliases_in_names_of_keys_stay_whole() {
    for (anchor, alias) in [(1, 81), (59, 77), (61, 30), (90, 90)] {
        let (anchor, alias) = ("b".repeat(anchor), "a".repeat(alias));
        let yaml = format!("a: &{alias} value\n? [&{anchor} b, *{alias}]\n: 1\n");
        let name = format!("[\n  &{anchor} b,\n  *{alias}\n]");
        assert_eq!(
            read(&yaml),
            format!("{{a: \"value\", {name}: 1}}"),
            "{yaml}"
        );
    }
}

/// The first one is captured, but not in the corpus yet. The others are by the package `yaml`.
#[test]
fn long_words_in_names_of_keys_are_broken() {
    // `~a9` is nine letters.
    let long = |text: &str| {
        let (mut all, mut rest) = (String::new(), text);
        while let Some((before, after)) = rest.split_once('~') {
            let letter = &after[..after.chars().next().unwrap().len_utf8()];
            let count = &after[letter.len()..];
            let end = count.find(|it: char| !it.is_ascii_digit()).unwrap();
            all += before;
            all += &letter.repeat(count[..end].parse().unwrap());
            rest = &count[end..];
        }
        all + rest
    };
    for (yaml, name) in [
        (r#"["~a100", b]"#, "[\n  \"~a74\\\n    ~a26\",\n  b\n]"),
        (
            r#"["~a150", b]"#,
            "[\n  \"~a74\\\n    ~a75\\\n    a\",\n  b\n]",
        ),
        (r#"["~a75", b]"#, "[\n  \"~a75\",\n  b\n]"),
        (r#"["~a76", b]"#, "[\n  \"~a74\\\n    aa\",\n  b\n]"),
        ("['~a100', b]", "[\n  '~a100',\n  b\n]"),
        // At a space before that, if there is one.
        (r#"["~a75 bb", b]"#, "[\n  \"~a75\n    bb\",\n  b\n]"),
        (r#"["~a76 bb", b]"#, "[\n  \"~a74\\\n    aa bb\",\n  b\n]"),
        (r#"["~a74  "]"#, "[\n  \"~a74  \\\n    \"\n]"),
        // Not in an escape, and not in a character.
        (
            r#"["~a72\"~b9", b]"#,
            "[\n  \"~a72\\\"\\\n    ~b9\",\n  b\n]",
        ),
        (
            r#"["~a75\"~b9", b]"#,
            "[\n  \"~a75\\\n    \\\"~b9\",\n  b\n]",
        ),
        (
            r#"["~a76\"~b9", b]"#,
            "[\n  \"~a74\\\n    aa\\\"~b9\",\n  b\n]",
        ),
        (
            r#"["~a70\x01~b9", b]"#,
            "[\n  \"~a70\\x01\\\n    ~b9\",\n  b\n]",
        ),
        (
            r#"["~a71\x01~b9", b]"#,
            "[\n  \"~a71\\\n    \\x01~b9\",\n  b\n]",
        ),
        (r#"["~é73🎉🎉", b]"#, "[\n  \"~é73\\\n    🎉🎉\",\n  b\n]"),
        // A tag, an anchor and a key before it count, but not for whether it is too long.
        (r#"[!t "~a75", b]"#, "[\n  !t \"~a75\",\n  b\n]"),
        (r#"[!t "~a76", b]"#, "[\n  !t \"~a75\\\n    a\",\n  b\n]"),
        (r#"{~k10: "~a100"}"#, "{\n  ~k10: \"~a66\\\n    ~a34\"\n}"),
        (
            r#"{~k40: !t "~a100"}"#,
            "{\n  ~k40: !t \"~a33\\\n    ~a67\"\n}",
        ),
        (
            "{~k58: ~a16 ~b16 ~c50}",
            "{\n  ~k58: ~a16\n    ~b16 ~c50\n}",
        ),
        (
            r#"{? [b] : "~a100"}"#,
            "{\n  ? [ b ]\n  : \"~a74\\\n    ~a26\"\n}",
        ),
        // With more than 60 of them it has its own line.
        (
            r#"{~k58: "~a100"}"#,
            "{\n  ~k58: \"~a18\\\n    ~a75\\\n    ~a7\"\n}",
        ),
        (
            r#"{~k59: "~a100"}"#,
            "{\n  ~k59:\n    \"~a74\\\n    ~a26\"\n}",
        ),
        ("{~k59: ~a77}", "{\n  ~k59: ~a77\n}"),
        ("{~k59: ~a78}", "{\n  ~k59:\n    ~a78\n}"),
        ("{~k59: !t ~a78}", "{\n  ~k59: !t \n    ~a78\n}"),
        ("[!~t59 ~a78]", "[\n  !~t59 \n    ~a78\n]"),
        (
            "{~k59:\n # n\n ~a78}",
            "{\n  ~k59:\n    # n\n    \n    ~a78\n}",
        ),
    ] {
        let read = read(&long(&format!("? {yaml}\n: 1")));
        assert_eq!(read, long(&format!("{{{name}: 1}}")), "{yaml:?}");
    }
}

#[test]
fn values_have_places() {
    let source = "\u{feff}---\r\né: \"b\" # c\r\nd:\r\n  - !x e\r\n  - |\r\n   f\r\n  - \r\ng: &a [1, h]\r\ni: *a\r\n---\r\n";
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let properties = metadata.frontmatter.unwrap().properties.unwrap();
    let mut places = Vec::new();
    fn add<'s>(value: Value, source: &'s str, places: &mut Vec<&'s str>) {
        places.push(&source[value.span()]);
        match value.data() {
            Data::List(items) => items.for_each(|it| add(it, source, places)),
            Data::Mapping(entries) => entries.for_each(|(key, value)| {
                add(key, source, places);
                add(value, source, places);
            }),
            _ => {}
        }
    }
    for (key, value) in properties.iter() {
        add(key, source, &mut places);
        add(value, source, &mut places);
    }
    let expected = [
        "é",
        "\"b\"",
        "d",
        "- !x e\r\n  - |\r\n   f\r\n  -",
        "e",
        "|\r\n   f",
        "",
        "g",
        "[1, h]",
        "1",
        "h",
        "i",
        "*a",
        "1",
        "h",
    ];
    assert_eq!(places, expected);
    let shown = format!("{properties:?}");
    assert!(
        shown.contains(r#"Text("d"): List([Text("e"), Text("f\n"), Null])"#),
        "{shown}"
    );
}

#[test]
fn links() {
    let links = |yaml: &str| {
        with(yaml, |metadata| {
            assert_eq!(metadata.links, []);
            // links/link-properties/list: they count like those in the text.
            let count = metadata.unresolved_links.iter().map(|(_, count)| count);
            let count = count.sum::<u32>() as usize;
            assert_eq!(count, metadata.frontmatter_links.len());
            assert_eq!(metadata.resolved_links, []);
            let links = metadata.frontmatter_links.iter();
            let source = note(yaml);
            let shown = links.map(|it| {
                let place = &source[it.span.clone()];
                format!(
                    "{} {} {} {} {place}",
                    it.key, it.link, it.original, it.shown
                )
            });
            shown.collect::<Vec<_>>()
        })
    };
    // properties/boundary-link-in-list, boundary-link-nested, links/link-properties/markdown
    let yaml = "related:\n  - \"[[target]]\"\n  - '[[target|Shown]]'\n  - \"see [[target]]\"";
    let expected = [
        "related.0 target [[target]] target \"[[target]]\"",
        "related.1 target [[target|Shown]] Shown '[[target|Shown]]'",
    ];
    assert_eq!(links(yaml), expected);
    let yaml = "a:\n  b:\n    - \"[[target#Part]]\"\nc: \"[t](../shared/Tower.md)\"";
    let expected = [
        "a.b.0 target#Part [[target#Part]] target > Part \"[[target#Part]]\"",
        "c ../shared/Tower.md [t](../shared/Tower.md) t \"[t](../shared/Tower.md)\"",
    ];
    assert_eq!(links(yaml), expected);
    let items = "a: [".to_string() + &"b, ".repeat(123) + "'[[c]]']";
    assert_eq!(links(&items), ["a.123 c [[c]] c '[[c]]'"]);
    let items = "a: [".to_string() + &"b, ".repeat(10) + "'[[c]]']";
    assert_eq!(links(&items), ["a.10 c [[c]] c '[[c]]'"]);
    // links/link-properties/embed, text-with-more and without-quotes, properties/malformed-unclosed-link,
    // boundary-markdown-link
    for value in [
        "\"![[buoy.png]]\"",
        "\"at [[Tower]]\"",
        "[[Tower]]",
        "\"[[target\"",
        "https://example.com",
        // No capture.
        "\"[a](https://example.com)\"",
        "\"[a]\"",
        "\"[a](b) \"",
        "\"[a]: b)\"",
        "\"- [[a]]\"",
    ] {
        assert!(links(&format!("a: {value}")).is_empty(), "{value}");
    }
}

/// Whatever is wrong in the YAML, the rest of the note counts, and its text is there.
#[test]
fn a_note_does_not_fail_with_its_yaml() {
    let deep = "[".repeat(600) + &"]".repeat(600);
    let more = deep.replace('[', "[&b ");
    let nested = |levels: usize| format!("a: {}{}", "[".repeat(levels), "]".repeat(levels));
    for (yaml, reason) in [
        ("a: [".to_string(), NoProperties::Malformed),
        (format!("a: {deep}"), NoProperties::TooLarge),
        (format!("a: {more}"), NoProperties::TooLarge),
        (format!("a: {}", "[".repeat(600)), NoProperties::TooLarge),
        (nested(512), NoProperties::TooLarge),
        // Each is not deep, but what they stand for is.
        (
            format!(
                "{}\nb: {}*a{}",
                nested(300).replace(": ", ": &a "),
                "[".repeat(300),
                "]".repeat(300)
            ),
            NoProperties::TooLarge,
        ),
        (
            format!("a: [{}]", "b,".repeat(1 << 20)),
            NoProperties::TooLarge,
        ),
    ] {
        let source = note(&yaml) + "# b\n[[c]]\n";
        let parsed = parse(&source).unwrap();
        let metadata = extract(&parsed, "a.md", &NoFiles).unwrap();
        let frontmatter = metadata.frontmatter.unwrap();
        assert_eq!(frontmatter.properties, Err(reason));
        assert_eq!(frontmatter.yaml, yaml);
        assert_eq!(metadata.frontmatter_links, []);
        assert_eq!((metadata.headings.len(), metadata.links.len()), (1, 1));
        assert_eq!(metadata.sections.len(), 3);
    }
    // large-inputs/malformed-yaml-nesting has 200, and boundary-size-lists-300 is captured, but not in the corpus yet. With
    // 1,000 there are no properties: properties/boundary-yaml-lists-1000
    assert!(read(&nested(511)).starts_with("{a: ["));
}

/// `boundary-yaml-alias-99-times` has properties, and `boundary-yaml-alias-100-times` has none.
#[test]
fn aliases_have_a_limit() {
    let times = |anchor: &str, name: &str, count: usize| {
        let list = vec![format!("*{name}"); count].join(", ");
        read(&format!("{anchor}\nz: [{list}]"))
    };
    assert!(times("a: &x [1]", "x", 99).starts_with("{a: [1]"));
    assert_eq!(times("a: &x [1]", "x", 100), "TooLarge");
    assert_eq!(times("a: &x 1", "x", 100), "TooLarge");
    // Captured with 150, but not in the corpus yet.
    assert_eq!(times("a: &x", "x", 100), "TooLarge");
    // Not captured: aliases of aliases count for each other, and an empty list does not count.
    let twice = "a: &x [1]\nb: &y [*x, *x]";
    assert!(times(twice, "y", 32).starts_with("{a: [1]"));
    assert_eq!(times(twice, "y", 33), "TooLarge");
    assert!(times("a: &x []", "x", 150).starts_with("{a: []"));
}

/// Counted, as in `tests/robust.rs`.
#[test]
fn steps_grow_with_the_yaml() {
    let (small, large) = (yaml::all(1 << 13), yaml::all(1 << 17));
    for ((name, has_properties, small), (_, _, large)) in small.iter().zip(&large) {
        let per_byte = |yaml: &str| {
            let (reason, steps) = count_for_yaml(yaml).unwrap();
            (reason, steps as f64 / yaml.len() as f64)
        };
        let ((_, small), (reason, large)) = (per_byte(small), per_byte(large));
        assert_eq!(reason.is_none(), *has_properties, "{name}: {reason:?}");
        assert!(large <= small * 1.5 + 0.1, "{name}: {small}, then {large}");
        println!("{large:5.1} {name}");
        assert!(large <= 30.0, "{name}: {large} steps for each byte");
    }
}

/// Coarse, for work that nobody counted. YAML that is 16 times as long may take 64 times as long, as other
/// programs that use the caches make it slower too. If the time was quadratic, it would be 256.
#[test]
fn time_grows_with_the_yaml() {
    let time = |yaml: &str, times: usize| {
        let run = || {
            count_for_yaml(yaml).unwrap();
        };
        (0..times)
            .map(|_| time::time_of(run))
            .fold(f64::MAX, f64::min)
    };
    let (small, large) = (yaml::all(1 << 13), yaml::all(1 << 17));
    for ((name, _, small), (_, _, large)) in small.iter().zip(&large) {
        let ratio = time(large, 2) / time(small, 5);
        assert!(ratio <= 64.0, "{name} takes {ratio} times as long");
    }
}

/// The example `slow` does this with more texts and longer ones, and with their times.
#[test]
fn random_yaml_takes_no_longer_if_it_is_longer() {
    let mut have_properties = 0;
    for text in slow::yaml(1).take(3_000) {
        let per_byte = |yaml: &str| count_for_yaml(yaml).unwrap().1 as f64 / yaml.len() as f64;
        let (steps, growth) = text.growth([1 << 12, 1 << 15], per_byte);
        assert!(growth <= 3.0, "{text:?}: {growth} times as much");
        // As much as there may be, without what is allowed for short ones.
        assert!(steps <= 64.0, "{text:?}: {steps} steps for each byte");
        let reason = count_for_yaml(&text.of_length(1 << 12)).unwrap().0;
        have_properties += usize::from(reason.is_none());
    }
    assert!(have_properties > 1_000, "{have_properties}");
}

/// Nothing calls itself. So even without optimizing, this is enough, with the parser for the links.
#[test]
fn the_deepest_takes_little_stack() {
    let deep = |start: &str, end: &str| format!("{}1{}", start.repeat(600), end.repeat(600));
    let mut texts = vec![
        deep("[", "]"),
        deep("{a: ", "}"),
        deep("- ", ""),
        deep("? ", ""),
    ];
    texts.push((0..600).map(|it| " ".repeat(it) + "a:\n").collect());
    texts.push((0..511).map(|it| " ".repeat(it) + "a:\n").collect());
    texts.push(format!("a: {}'[[b]]'{}", "[".repeat(511), "]".repeat(511)));
    texts.push(format!("{}b{}: 1", "[".repeat(511), "]".repeat(511)));
    let run = move || {
        texts
            .iter()
            .map(|it| count_for_yaml(it).unwrap().0)
            .collect::<Vec<_>>()
    };
    let thread = std::thread::Builder::new().stack_size(64 << 10);
    let found = thread.spawn(run).unwrap().join().unwrap();
    let too_large = Some(NoProperties::TooLarge);
    assert_eq!(found[..5], [too_large; 5]);
    assert_eq!(found[5..], [None; 3]);
}

/// The fences alone are where the tree has them.
#[test]
fn fences_alone() {
    let mut have_some = 0;
    let parts = [
        "---",
        "--- ",
        "---\t",
        " ---",
        "----",
        "a: b",
        "",
        "---\u{a0}",
    ];
    let endings = ["\n", "\r\n", "\r"];
    for number in 0..parts.len().pow(3) * endings.len() * 3 {
        let mut rest = number;
        let mut next = |count: usize| {
            let this = rest % count;
            rest /= count;
            this
        };
        let mut text = "\u{feff}".repeat(next(3));
        let ending = endings[next(3)];
        for part in ["---", parts[next(8)], parts[next(8)], parts[next(8)]] {
            text += part;
            text += ending;
        }
        for text in [&text[..], text.trim_end_matches(['\r', '\n'])] {
            let note = parse(text).unwrap();
            let first = note.children(note.root()).next();
            let node = first.filter(|it| note.kind(*it) == Kind::Frontmatter);
            let found = frontmatter(text);
            assert_eq!(found.is_some(), node.is_some(), "{text:?}");
            let (Some(found), Some(node)) = (found, node) else {
                continue;
            };
            have_some += 1;
            let metadata = extract(&note, "a.md", &NoFiles).unwrap();
            let yaml = metadata.frontmatter.unwrap().yaml;
            assert_eq!(&text[found.yaml], yaml, "{text:?}");
            let rest = &text[note.span(node).end..];
            let ending = endings.iter().rev().find_map(|it| rest.strip_prefix(it));
            let rest = rest.strip_prefix("\r\n").or(ending).unwrap_or(rest);
            assert_eq!(&text[found.body..], rest, "{text:?}");
        }
    }
    assert!(have_some > 1_000, "{have_some}");
    // Also for a note without a tree.
    let many = format!("---\na: b\n---\n{}", "\n".repeat((1 << 22) + 1));
    assert!(parse(&many).is_err());
    assert_eq!(frontmatter(&many).unwrap().body, 13);
}

#[test]
fn wikilinks_in_a_text() {
    for (text, wanted) in [
        ("a", &[][..]),
        ("[[b]]", &["[[b]] b"]),
        (
            "see [[b]] and ![[c#d|e f]]!",
            &["[[b]] b", "[[c#d|e f]] c#d = e f"],
        ),
        ("[[ b |  ]]", &["[[ b |  ]] b = "]),
        ("`[[b]]` \\[[c]]", &["[[b]] b", "[[c]] c"]),
        ("[[[b]]]", &["[[[b]] [b"]),
        ("[[[[b]]", &["[[[b]] [b"]),
        ("[[b [[c]]", &["[[c]] c"]),
        ("[[]] [[b", &[]),
        ("[[b\nc]] [[d]]", &["[[b\nc]] b\nc", "[[d]] d"]),
        (
            "[b](c.md) [[\u{fc}\u{a0}b]]",
            &["[[\u{fc}\u{a0}b]] \u{fc} b"],
        ),
    ] {
        let found = wikilinks_in(text).unwrap();
        let found = found.iter().map(|it| {
            let alias = it.alias.as_ref().map(|it| format!(" = {it}"));
            format!(
                "{} {}{}",
                &text[it.span.clone()],
                it.link,
                alias.unwrap_or_default()
            )
        });
        assert_eq!(found.collect::<Vec<_>>(), wanted, "{text:?}");
    }
    // One search ends where the next one starts.
    let started = std::time::Instant::now();
    assert!(wikilinks_in(&"[[a ".repeat(1 << 20)).unwrap().is_empty());
    assert!(wikilinks_in(&"[".repeat(1 << 22)).unwrap().is_empty());
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

/// By what Obsidian says of a vault of notes with one of these each.
#[test]
fn tags_in_properties() {
    for (yaml, wanted) in [
        ("tags: [one, two]", &["one", "two"][..]),
        ("tags: one", &["one"]),
        ("tags: one two", &[]),
        ("tags: one, two", &[]),
        ("tags: one,two", &[]),
        ("tags: ['#one', two]", &["one", "two"]),
        ("tags:\n  - one two\n  - three", &["three"]),
        ("tag: one", &[]),
        ("Tags: [one]", &["one"]),
        ("TAGS: one", &["one"]),
        ("tags: 2024", &[]),
        ("tags: [2024, a1, '2025', true, null]", &["a1"]),
        ("tags:", &[]),
        ("tags: {a: b}", &[]),
        ("tags: [[a, b], {c: d}, e/f]", &["e/f"]),
        ("tags: ' one '", &["one"]),
        (
            "tags: ['', ' ', '#', '##a', 'a#b', 'a!b', 'c.d', 'e\u{a0}f']",
            &[],
        ),
        (
            "tags: ['\u{fc}ber', '\u{1f600}', 2024-01-01]",
            &["\u{fc}ber", "\u{1f600}", "2024-01-01"],
        ),
        ("tags: '[[a]]'", &[]),
        ("tags: [One, one]", &["One", "one"]),
        ("\"tags\": one", &["one"]),
        ("'tags ': one", &[]),
        ("a: b", &[]),
        // Only the first counts, whatever it is.
        ("tags: [a]\nTags: [b]", &["a"]),
        ("Tags: [b]\ntags: [a]", &["b"]),
        ("TAGS: [c]\nTags: [b]\ntags: [a]", &["c"]),
        ("tags:\nTags: [b]", &[]),
        ("tags: []\nTags: [b]", &[]),
        ("Tags: 5\ntags: [a]", &[]),
    ] {
        with(yaml, |metadata| {
            let frontmatter = metadata.frontmatter.as_ref().unwrap();
            let properties = frontmatter.properties.as_ref().unwrap();
            assert_eq!(property_tags(properties), wanted, "{yaml}");
        });
    }
}
