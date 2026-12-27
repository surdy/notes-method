//! What `failures` calls approved, on metadata as Obsidian gives it.

use notesmith_parity::approved::{callouts, corrected};
use notesmith_parity::html;
use notesmith_parity::json::{self, Json};
use notesmith_parity::metadata::same;
use serde_json::{Value, json};

fn read(value: &Value) -> Json {
    json::parse(&value.to_string()).unwrap()
}

/// An entry as Obsidian has it, with line, column and offset of each end, and with more fields.
fn with(more: Value, start: [i32; 3], end: [i32; 3]) -> Value {
    let mut entry = theirs(start, end, None);
    for (name, value) in more.as_object().unwrap() {
        entry[name] = value.clone();
    }
    entry
}

fn theirs(start: [i32; 3], end: [i32; 3], original: Option<&str>) -> Value {
    let point = |[line, col, offset]: [i32; 3]| json!({"line": line, "col": col, "offset": offset});
    let mut entry = json!({"position": {"start": point(start), "end": point(end)}});
    if let Some(original) = original {
        entry["original"] = json!(original);
    }
    entry
}

/// What becomes of the only entry in `field`, if the candidate has it from byte `start` to `end`, and
/// Obsidian shows these callouts.
fn entry_with(
    note: &str,
    callouts: &[&str],
    field: &str,
    theirs: &Value,
    [start, end]: [usize; 2],
) -> Option<Json> {
    let metadata = read(&json!({"cache": {field: [theirs]}}));
    let ours = read(&json!([{"position": {"start": start, "end": end}}]));
    let callouts: Vec<String> = callouts.iter().map(|name| name.to_string()).collect();
    let made = corrected(&metadata, note.as_bytes(), &callouts, field, &ours)?;
    match made.get("cache")?.get(field)? {
        Json::List(entries) => entries.first().cloned(),
        _ => None,
    }
}

fn entry(note: &str, field: &str, theirs: &Value, start: usize, end: usize) -> Option<Json> {
    entry_with(note, &["n"], field, theirs, [start, end])
}

/// Whatever the order of the keys.
fn is(found: Option<Json>, wanted: &Value) -> bool {
    found.is_some_and(|found| same(&found, &read(wanted)))
}

#[test]
fn positions_below_the_title_of_a_nested_callout() {
    let tag = |name| json!({ "tag": name });
    for (note, callouts, field, wrong, right, bytes) in [
        (
            "> >[!n] a\n[[l]]",
            &["n"][..],
            "links",
            theirs([1, 2, 12], [1, 7, -1], Some("> >[!n] a\n[[")),
            theirs([1, 0, 10], [1, 5, 15], Some("[[l]]")),
            [10, 15],
        ),
        (
            ">>[!n] a\n[[l]] and some more text here #tt",
            &["n"],
            "links",
            theirs([1, 1, 10], [1, 6, 15], Some("[l]] ")),
            theirs([1, 0, 9], [1, 5, 14], Some("[[l]]")),
            [9, 14],
        ),
        // The brackets of the task count, but the item takes off only two spaces.
        (
            "- [ ] >[!n] t #z0\n  c #z1 bbbbbbbbbbbbbbbbb",
            &["n"],
            "tags",
            with(tag("#z1"), [1, 8, 26], [1, 11, 29]),
            with(tag("#z1"), [1, 4, 22], [1, 7, 25]),
            [22, 25],
        ),
        // The title is itself on such a line.
        (
            "- [ ] >[!n] a\n>>[!M|x]- u\nc #z2 bbbbbbbbbbb",
            &["n", "m"],
            "tags",
            with(tag("#z2"), [2, 8, 34], [2, 11, 37]),
            with(tag("#z2"), [2, 2, 28], [2, 5, 31]),
            [28, 31],
        ),
        // On a later line of the item, which takes off only two of its spaces.
        (
            "1.\n   >[!n] é #z0\r\nc #z1 bbbbbbbbbbbbbbbbbbbb",
            &["n"],
            "tags",
            with(tag("#z1"), [2, 4, 23], [2, 7, 26]),
            with(tag("#z1"), [2, 2, 21], [2, 5, 24]),
            [22, 25],
        ),
        (
            "- [ ] >[!n] a\n[^a]: bbbbbbbbbb",
            &["n"],
            "footnotes",
            with(json!({"id": "a"}), [1, 6, 20], [1, 22, -1]),
            with(json!({"id": "a"}), [1, 0, 14], [1, 16, 30]),
            [14, 30],
        ),
        (
            ">>[!n] a\n^[x] bbbbbb",
            &["n"],
            "footnotes",
            with(json!({"id": "[inline0"}), [1, 3, 12], [1, 4, 13]),
            with(json!({"id": "[inline0"}), [1, 2, 11], [1, 3, 12]),
            [11, 12],
        ),
    ] {
        let found = entry_with(note, callouts, field, &wrong, bytes);
        assert!(is(found, &right), "{note:?}");
    }
}

const ITEM: &str = "- [ ] >[!n] a\n>+ bbbbbbbbbbbbbbb\n> c";

#[test]
fn an_item_of_which_only_one_end_is_there() {
    let wrong = theirs([1, 6, 20], [2, 3, 36], None);
    let right = theirs([1, 1, 15], [2, 3, 36], None);
    assert!(is(entry(ITEM, "listItems", &wrong, 15, 36), &right));
    // Nothing but the mark of the item is right.
    for start in (0..36).filter(|start| *start != 15) {
        assert_eq!(entry(ITEM, "listItems", &wrong, start, 36), None, "{start}");
    }
    // Which of two items it is does not follow from the position.
    let two = ITEM.replace("+ bb", "+ + ");
    assert_eq!(entry(&two, "listItems", &wrong, 15, 36), None);
}

#[test]
fn a_block_is_where_its_item_is() {
    let note = "- [ ] >[!n] a\n>+ bbbbbbbbbbb ^x\n> c";
    let block = with(json!({"id": "x"}), [1, 6, 20], [1, 21, 35]);
    let found = |items: &Value, start| {
        let metadata = read(&json!({"cache": {"blocks": {"x": block}, "listItems": items}}));
        let ours = read(&json!({"x": {"position": {"start": start, "end": 30}}}));
        corrected(&metadata, note.as_bytes(), &["n".into()], "blocks", &ours)
    };
    let right = with(json!({"id": "x"}), [1, 1, 15], [1, 16, 30]);
    let corrected = found(&json!([block]), 15).unwrap();
    let blocks = corrected.get("cache").unwrap().get("blocks").unwrap();
    assert!(is(blocks.get("x").cloned(), &right));
    assert_eq!(found(&json!([block]), 17), None);
    assert_eq!(found(&json!([]), 15), None);
    assert_eq!(found(&json!([right]), 15), None);
}

#[test]
fn only_what_obsidian_shows_as_a_callout() {
    let tag = |start, end| with(json!({"tag": "#tag"}), start, end);
    for (note, wrong, bytes) in [
        (
            "> >[!n](url)\nx #tag bbbbbbbb",
            tag([1, 4, 17], [1, 8, 21]),
            [15, 19],
        ),
        (
            "> >[!n]a\nx #tag bbbbbbbb",
            tag([1, 4, 13], [1, 8, 17]),
            [11, 15],
        ),
        (
            "> >[!n]-a\nx #tag bbbbbbbb",
            tag([1, 4, 14], [1, 8, 18]),
            [12, 16],
        ),
        (
            "> >[!n [x] a\nx #tag bbbbbbbb",
            tag([1, 4, 17], [1, 8, 21]),
            [15, 19],
        ),
    ] {
        for shown in [&[][..], &["n"]] {
            let found = entry_with(note, shown, "tags", &wrong, bytes);
            assert_eq!(found, None, "{note:?}");
        }
    }
    // It looks like one, but the page has none, another or more.
    let (note, wrong) = ("> >[!n] a\nx #tag bbbbbbbb", tag([1, 4, 14], [1, 8, 18]));
    assert!(entry(note, "tags", &wrong, 12, 16).is_some());
    for shown in [&[][..], &["m"], &["n", "n"]] {
        let found = entry_with(note, shown, "tags", &wrong, [12, 16]);
        assert_eq!(found, None);
    }
    let page = r#"<div class="callout" data-callout="n"><p>class="callout"</p><b data-callout="x"></b></div>"#;
    assert_eq!(callouts(&html::parse(page).unwrap()), ["n"]);
}

#[test]
fn what_is_there_has_to_be_such_an_entry() {
    let wrong = |tag| with(json!({ "tag": tag }), [1, 4, 14], [1, 8, 18]);
    let note = "> >[!n] a\nx #tag bbbbbbbb";
    assert!(entry(note, "tags", &wrong("#tag"), 12, 16).is_some());
    assert_eq!(entry(note, "tags", &wrong("#tab"), 12, 16), None);
    for field in ["links", "embeds", "footnoteRefs"] {
        assert_eq!(entry(note, field, &wrong("#tag"), 12, 16), None);
    }
}

#[test]
fn everything_else_has_to_be_right() {
    let wrong = theirs([1, 2, 12], [1, 7, -1], Some("> >[!n] a\n[["));
    let good = "> >[!n] a\n[[l]]";
    assert!(entry(good, "links", &wrong, 10, 15).is_some());
    // Nothing is around the callout, it has no title, or it is no callout.
    for note in ["  >[!n] a\n[[l]]", "> >[!nn]\n[[l]]", "> >[a] bb\n[[l]]"] {
        let other = theirs([1, 2, 12], [1, 7, -1], Some(&note[..12]));
        assert_eq!(entry(note, "links", &other, 10, 15), None, "{note:?}");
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
