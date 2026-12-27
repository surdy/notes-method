//! What `failures` calls undecided, on metadata as Obsidian gives it.

use notesmith_parity::json::{self, Json};
use notesmith_parity::metadata::same;
use notesmith_parity::undecided::corrected;
use serde_json::{Value, json};

fn read(value: &Value) -> Json {
    json::parse(&value.to_string()).unwrap()
}

/// An entry as Obsidian has it, with line, column and offset of each end.
fn theirs(start: [i32; 3], end: [i32; 3], original: Option<&str>) -> Value {
    let point = |[line, col, offset]: [i32; 3]| json!({"line": line, "col": col, "offset": offset});
    let mut entry = json!({"position": {"start": point(start), "end": point(end)}});
    if let Some(original) = original {
        entry["original"] = json!(original);
    }
    entry
}

/// What becomes of the only entry in `field`, if the candidate has it from byte `start` to `end`.
fn entry(note: &str, field: &str, theirs: &Value, start: usize, end: usize) -> Option<Json> {
    let metadata = read(&json!({"cache": {field: [theirs]}}));
    let ours = read(&json!([{"position": {"start": start, "end": end}}]));
    let made = corrected(&metadata, note.as_bytes(), field, &ours)?;
    match made.get("cache")?.get(field)? {
        Json::List(entries) => entries.first().cloned(),
        _ => None,
    }
}

/// Whatever the order of the keys.
fn is(found: Option<Json>, wanted: &Value) -> bool {
    found.is_some_and(|found| same(&found, &read(wanted)))
}

#[test]
fn positions_below_the_title_of_a_nested_callout() {
    for (note, wrong, right, start, end) in [
        (
            "> >[!n] a\n[[l]]",
            theirs([1, 2, 12], [1, 7, -1], Some("> >[!n] a\n[[")),
            theirs([1, 0, 10], [1, 5, 15], Some("[[l]]")),
            10,
            15,
        ),
        (
            ">>[!n] a\n[[l]] and some more text here #tt",
            theirs([1, 1, 10], [1, 6, 15], Some("[l]] ")),
            theirs([1, 0, 9], [1, 5, 14], Some("[[l]]")),
            9,
            14,
        ),
        // The brackets of the task count, but the item takes off only two spaces.
        (
            "- [ ] >[!n] t #z0\n  c #z1 bbbbbbbbbbbbbbbbb",
            theirs([1, 8, 26], [1, 11, 29], None),
            theirs([1, 4, 22], [1, 7, 25], None),
            22,
            25,
        ),
        // The title is itself on such a line.
        (
            "- [ ] >[!n] a\n>>[!m] u\nc #z2 bbbbbbbbbbb",
            theirs([2, 8, 31], [2, 11, 34], None),
            theirs([2, 2, 25], [2, 5, 28], None),
            25,
            28,
        ),
        // On a later line of the item.
        (
            "1.\n   >[!n] é #z0\r\nc #z1 bbbbbbbbbbbbbbbbbbbb",
            theirs([2, 5, 24], [2, 8, 27], None),
            theirs([2, 2, 21], [2, 5, 24], None),
            22,
            25,
        ),
    ] {
        let found = entry(note, "tags", &wrong, start, end);
        assert!(is(found, &right), "{note:?}");
    }
}

#[test]
fn an_item_of_which_only_one_end_is_there() {
    let note = "- [ ] >[!n] a\n>+ bbbbbbbbbbbbbbb\n> c";
    let wrong = theirs([1, 6, 20], [2, 3, 36], None);
    let right = theirs([1, 1, 15], [2, 3, 36], None);
    assert!(is(entry(note, "listItems", &wrong, 15, 36), &right));
}

#[test]
fn everything_else_has_to_be_right() {
    let wrong = theirs([1, 2, 12], [1, 7, -1], Some("> >[!n] a\n[["));
    let good = "> >[!n] a\n[[l]]";
    assert!(entry(good, "links", &wrong, 10, 15).is_some());
    // Nothing is around the callout, it has no title, or it is no callout.
    for note in ["  >[!n] a\n[[l]]", "> >[!nn]\n[[l]]", "> >[a] bb\n[[l]]"] {
        let other = theirs([1, 2, 12], [1, 7, -1], Some(&note[..12]));
        let is_one = entry(note, "links", &other, 10, 15).is_some();
        // Only spaces before it may be those of an item.
        assert_eq!(is_one, note.starts_with(' '), "{note:?}");
    }
    // The candidate is somewhere else.
    assert_eq!(entry(good, "links", &wrong, 11, 15), None);
    assert_eq!(entry(good, "links", &wrong, 0, 5), None);
    // Too far for this rule, another text, and an offset that does not fit.
    for other in [
        theirs([1, 3, 13], [1, 8, -1], Some("> >[!n] a\n[[l")),
        theirs([1, 2, 12], [1, 7, -1], Some("[[l]]")),
        theirs([1, 2, 11], [1, 7, -1], Some("> >[!n] a\n[")),
    ] {
        assert_eq!(entry(good, "links", &other, 10, 15), None, "{other}");
    }
    // The line after it is right again, and no other field has this.
    let below = theirs([2, 2, 14], [2, 7, -1], None);
    assert_eq!(entry("> >[!n] a\nb\n[[l]]", "links", &below, 12, 17), None);
    let section = theirs([1, 2, 12], [1, 7, -1], None);
    assert_eq!(entry(good, "sections", &section, 10, 15), None);
}

#[test]
fn offsets_count_utf_16() {
    let note = "> >[!n] a\n[[🙂🙂]]bb🙂";
    let wrong = theirs([1, 2, 12], [1, 10, 20], Some("\u{1f642}\u{1f642}]]bb"));
    let right = theirs([1, 0, 10], [1, 8, 18], Some("[[🙂🙂]]"));
    assert!(is(entry(note, "links", &wrong, 10, 22), &right));
    let text = json::Text::from_utf16(&[0x61, 0xd83d, 0x62]);
    assert_eq!(Json::Text(text), json::parse(r#""a\ud83db""#).unwrap());
}
