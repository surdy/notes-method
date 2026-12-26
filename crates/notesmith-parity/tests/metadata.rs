use notesmith_parity::json::{self, Json};
use notesmith_parity::metadata::{Obsidian, obsidian_fields, same};
use notesmith_parity::rules::{self, Counts};
use std::fs;

fn fields(text: &str, file: &str) -> (Obsidian, Counts) {
    let mut counts = Counts::default();
    let obsidian = obsidian_fields(text, file.as_bytes(), &mut counts).unwrap();
    (obsidian, counts)
}

fn shown(obsidian: &Obsidian, field: &str) -> Option<String> {
    obsidian.fields[field].as_ref().map(Json::to_string)
}

#[test]
fn every_field_is_there_also_ones_nobody_has_heard_of() {
    let (obsidian, counts) = fields(
        r#"{"cache": {"new": [1], "v": 2}, "resolvedLinks": {"a.md": 1}, "unresolvedLinks": {}}"#,
        "x",
    );
    assert_eq!(
        obsidian.fields.keys().collect::<Vec<_>>(),
        ["new", "resolvedLinks", "unresolvedLinks"]
    );
    assert_eq!(shown(&obsidian, "resolvedLinks").unwrap(), "{a.md: 1}");
    assert_eq!(counts.get(&rules::CACHE_VERSION), 1);
}

#[test]
fn cache_version_hides_only_a_v_of_2_in_the_cache_itself() {
    let (obsidian, counts) = fields(r#"{"cache": {"v": 3}}"#, "x");
    assert_eq!(shown(&obsidian, "v").unwrap(), "3");
    assert_eq!(counts.get(&rules::CACHE_VERSION), 0);
    let (obsidian, _) = fields(r#"{"cache": {"frontmatter": {"v": 2}, "v": 2}}"#, "x");
    assert_eq!(shown(&obsidian, "frontmatter").unwrap(), "{v: 2}");
}

#[test]
fn positions_are_converted_but_not_the_users_own_properties() {
    let position = r#"{"start": {"line": 0, "col": 2, "offset": 2}, "end": {"line": 0, "col": 3, "offset": 3}}"#;
    let text = format!(
        r#"{{"cache": {{"frontmatter": {{"position": {position}}}, "frontmatterPosition": {position},
            "blocks": {{"b": {{"position": {position}}}}}}}}}"#
    );
    let (obsidian, _) = fields(&text, "😀b");
    assert_eq!(
        shown(&obsidian, "frontmatterPosition").unwrap(),
        "{start: 4, end: 5}"
    );
    assert_eq!(
        shown(&obsidian, "blocks").unwrap(),
        "{b: {position: {start: 4, end: 5}}}"
    );
    assert!(
        shown(&obsidian, "frontmatter")
            .unwrap()
            .contains("offset: 2")
    );
}

#[test]
fn property_order_is_a_field_only_if_the_capture_kept_it() {
    let sorted = r#"{"cache": {"frontmatter": {"a": 1, "b": 2}, "frontmatterPosition":
        {"end": {"col": 1, "line": 0, "offset": 1}, "start": {"col": 0, "line": 0, "offset": 0}}}}"#;
    let (obsidian, _) = fields(sorted, "x");
    assert!(!obsidian.has_key_order);
    assert!(!obsidian.fields.contains_key("frontmatterOrder"));

    let as_obsidian_has_it = r#"{"cache": {"frontmatterPosition": {"start": {"line": 0, "col": 0, "offset": 0},
        "end": {"line": 0, "col": 1, "offset": 1}}, "frontmatter": {"a": 1, "b": {"d": 1, "c": 2}}}}"#;
    let (obsidian, _) = fields(as_obsidian_has_it, "x");
    assert!(obsidian.has_key_order);
    assert_eq!(
        shown(&obsidian, "frontmatterOrder").unwrap(),
        r#"["a", "b", "b.d", "b.c"]"#
    );
}

#[test]
fn unusable_metadata_is_an_error() {
    for text in [
        "",
        "[]",
        "{}",
        r#"{"cache": null}"#,
        r#"{"cache": {"a": }}"#,
    ] {
        assert!(
            obsidian_fields(text, b"x", &mut Counts::default()).is_err(),
            "{text}"
        );
    }
}

const FOOTNOTE: &str = "a[^1]\n\n[^1]: note\n";
const FOOTNOTE_CACHE: &str = include_str!(
    "../../../test-fixtures/obsidian-parity/captures/handwritten/metadata/footnotes/minimal-reference.json"
);

/// What a candidate has to give for `FOOTNOTE`.
const FOOTNOTE_SECTIONS: &str = r#"[
    {"type": "paragraph", "position": {"start": 0, "end": 5}},
    {"type": "footnoteDefinition", "position": {"start": 7, "end": 17}},
    {"type": "text", "position": {"start": 17, "end": 17}},
    {"type": "element", "position": {"start": 17, "end": 17}}
]"#;

fn matches(obsidian: &Obsidian, sections: &str) -> bool {
    let sections = json::parse(sections).unwrap();
    same(obsidian.fields["sections"].as_ref().unwrap(), &sections)
}

#[test]
fn a_candidate_has_to_give_the_sections_behind_footnotes() {
    let (obsidian, counts) = fields(FOOTNOTE_CACHE, FOOTNOTE);
    assert!(matches(&obsidian, FOOTNOTE_SECTIONS));
    assert_eq!(counts.get(&rules::FOOTNOTE_SECTIONS), 2);

    let text = r#"{"type": "text", "position": {"start": 17, "end": 17}}"#;
    let element = text.replace("text", "element");
    let last = format!("{text},\n    {element}");
    let first = r#"{"type": "paragraph", "position": {"start": 0, "end": 5}}"#;
    for (from, to) in [
        // One is missing, or both.
        (format!("{text},"), String::new()),
        (format!(",\n    {element}"), String::new()),
        (format!(",\n    {last}"), String::new()),
        // A wrong type, order, offset or place.
        (element.clone(), text.into()),
        (text.into(), text.replace("text", "paragraph")),
        (last.clone(), format!("{element}, {text}")),
        (text.into(), text.replace("17", "18")),
        (element.clone(), element.replace("17", "16")),
        (text.into(), text.replace(r#""end": 17"#, r#""end": 18"#)),
        (first.into(), format!("{last}, {first}")),
        (last.clone(), format!("{last}, {last}")),
    ] {
        let wrong = FOOTNOTE_SECTIONS.replacen(&from, &to, 1);
        assert_ne!(wrong, FOOTNOTE_SECTIONS, "{from}");
        assert!(!matches(&obsidian, &wrong), "hidden: {from} -> {to}");
    }
    let moved = FOOTNOTE_SECTIONS
        .replacen(&format!(",\n    {last}"), "", 1)
        .replacen(first, &format!("{last}, {first}"), 1);
    assert!(!matches(&obsidian, &moved));
}

#[test]
fn sections_behind_footnotes_have_the_byte_offset_of_the_end_before_them() {
    // The last section ends where the text of the note ends.
    for (vault, captures, note) in [
        (
            "corpus/handwritten",
            "handwritten",
            "footnotes/minimal-inline",
        ),
        // An emoji and other characters of several bytes before it.
        (
            "corpus/handwritten",
            "handwritten",
            "footnotes/unicode-inline",
        ),
        (
            "corpus/handwritten",
            "handwritten",
            "line-endings/boundary-crlf-footnote",
        ),
        (
            "corpus/handwritten",
            "handwritten",
            "large-inputs/boundary-many-footnotes",
        ),
        // No line end at the end.
        (
            "corpus/interactions",
            "interactions",
            "in-link-text/inline-footnote--in-markdown-link",
        ),
        (
            "../../golden-vault",
            "golden-vault",
            "General/OFM Edge Cases",
        ),
    ] {
        let root = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test-fixtures/obsidian-parity"
        );
        let file = fs::read_to_string(format!("{root}/{vault}/{note}.md")).unwrap();
        let cache = format!("{root}/captures/{captures}/metadata/{note}.json");
        let (obsidian, counts) = fields(&fs::read_to_string(cache).unwrap(), &file);
        assert_eq!(counts.get(&rules::FOOTNOTE_SECTIONS), 2, "{note}");
        let sections = shown(&obsidian, "sections").unwrap();
        assert!(!sections.contains("line"), "{note}");
        let end = file.trim_end().len();
        let position = format!("position: {{start: {end}, end: {end}}}");
        let last = format!("{{type: \"text\", {position}}}, {{type: \"element\", {position}}}]");
        assert!(sections.ends_with(&last), "{note}: {sections}");
    }
}

const NAMED: &str = "a[^1]\n\n[^1]: b ^c\n";
const NAMED_CACHE: &str = include_str!(
    "../../../test-fixtures/obsidian-parity/captures/handwritten/metadata/footnotes/boundary-note-definition-with-block-id.json"
);

#[test]
fn a_block_id_in_a_footnote_has_the_offset_of_the_sections_behind_it() {
    let (obsidian, counts) = fields(NAMED_CACHE, NAMED);
    assert_eq!(counts.get(&rules::FOOTNOTE_SECTIONS), 3);
    let matches = |field: &str, right: &str| {
        let right = json::parse(right).unwrap();
        same(obsidian.fields[field].as_ref().unwrap(), &right)
    };

    let blocks = r#"{"c": {"position": {"start": 17, "end": 17}, "id": "c"}}"#;
    assert!(matches("blocks", blocks));
    for (from, to) in [
        (r#""start": 17"#, r#""start": 7"#),
        (r#""start": 17"#, r#""start": 18"#),
        (r#""end": 17"#, r#""end": 18"#),
        (r#""id": "c""#, r#""id": "d""#),
        (r#""c": {"#, r#""d": {"#),
        (blocks, "{}"),
    ] {
        let wrong = blocks.replacen(from, to, 1);
        assert_ne!(wrong, blocks, "{from}");
        assert!(!matches("blocks", &wrong), "hidden: {from} -> {to}");
    }

    let element = r#"{"type": "element", "position": {"start": 17, "end": 17}, "id": "c"}"#;
    let definition = r#""footnoteDefinition", "position": {"start": 7, "end": 17}"#;
    let sections = FOOTNOTE_SECTIONS
        .replacen(definition, &format!(r#"{definition}, "id": "c""#), 1)
        .replacen(&element.replace(r#", "id": "c""#, ""), element, 1);
    assert!(matches("sections", &sections), "{sections}");
    for to in [
        element.replace(r#", "id": "c""#, ""),
        element.replace(r#""id": "c""#, r#""id": "d""#),
        element.replace(r#""start": 17"#, r#""start": 16"#),
        element.replace(r#""end": 17"#, r#""end": 18"#),
        element.replace("element", "text"),
    ] {
        let wrong = sections.replacen(element, &to, 1);
        assert_ne!(wrong, sections, "{to}");
        assert!(!matches("sections", &wrong), "hidden: {to}");
    }
}

#[test]
fn only_the_block_of_the_sections_behind_footnotes_may_be_inconsistent() {
    let point = r#"{"line": 3, "col": 0, "offset": 17}"#;
    let (sections, blocks) = NAMED_CACHE.split_once(r#""blocks""#).unwrap();
    let check = |sections: &str, blocks: &str| {
        let (obsidian, counts) = fields(&format!(r#"{sections}"blocks"{blocks}"#), NAMED);
        let lines = |field| shown(&obsidian, field).unwrap().matches("line").count();
        let count = counts.get(&rules::FOOTNOTE_SECTIONS);
        (count, lines("sections"), lines("blocks"))
    };
    assert_eq!(check(sections, blocks), (3, 0, 0));
    for other in [
        blocks.replacen(point, r#"{"line": 4, "col": 0, "offset": 17}"#, 1),
        blocks.replace(point, r#"{"line": 3, "col": 1, "offset": 17}"#),
        blocks.replace(point, r#"{"line": 3, "col": 0, "offset": 16}"#),
        blocks.replacen(r#""id": "c""#, r#""id": "d""#, 1),
        blocks.replacen(r#""id": "c""#, r#""id": "c", "more": 1"#, 1),
    ] {
        assert_ne!(other, blocks);
        assert_eq!(check(sections, &other), (2, 0, 2), "{other}");
    }

    // The sections are not as expected, so nothing is known of the block either.
    let id = sections.rfind(r#""id": "c""#).unwrap();
    let (start, end) = sections.split_at(id);
    for other in [
        format!("{start}{}", end.replacen(r#""id": "c""#, r#""id": 1"#, 1)),
        format!("{start}\"more\": 1, {end}"),
        sections.replace(point, r#"{"line": 4, "col": 0, "offset": 17}"#),
    ] {
        assert_eq!(check(&other, blocks), (0, 4, 2), "{other}");
    }
    // `element` has no id, so the block is another one.
    let other =
        format!("{start}{}", end.replacen(r#""id": "c""#, "", 1)).replacen("},\n    \n", "}\n", 1);
    assert_eq!(check(&other, blocks), (2, 0, 2), "{other}");
}

#[test]
fn the_sections_behind_footnotes_may_be_behind_a_block_id_that_is_no_section() {
    let file = "a[^1]\n\n[^1]: b\n\n^c\n";
    let cache = include_str!(
        "../../../test-fixtures/obsidian-parity/captures/handwritten/metadata/footnotes/boundary-note-definition-then-block-id-alone.json"
    );
    let (obsidian, counts) = fields(cache, file);
    assert_eq!(counts.get(&rules::FOOTNOTE_SECTIONS), 2);
    let sections = shown(&obsidian, "sections").unwrap();
    assert!(!sections.contains("line"), "{sections}");
    assert!(sections.contains("{start: 7, end: 14}"), "{sections}");
    let position = "position: {start: 18, end: 18}";
    let last = format!("{{type: \"text\", {position}}}, {{type: \"element\", {position}}}]");
    assert!(sections.ends_with(&last), "{sections}");
}

#[test]
fn no_line_is_left_in_the_notes_on_footnotes() {
    let root = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-fixtures/obsidian-parity"
    );
    let mut named = 0;
    for note in fs::read_dir(format!("{root}/corpus/handwritten/footnotes")).unwrap() {
        let note = note.unwrap().path();
        let name = note.file_stem().unwrap().to_str().unwrap();
        let cache = format!("{root}/captures/handwritten/metadata/footnotes/{name}.json");
        let (obsidian, counts) = fields(
            &fs::read_to_string(cache).unwrap(),
            &fs::read_to_string(&note).unwrap(),
        );
        named += usize::from(counts.get(&rules::FOOTNOTE_SECTIONS) == 3);
        for (field, value) in &obsidian.fields {
            let value = value.as_ref().unwrap().to_string();
            assert!(!value.contains("line: "), "{name}: {field}: {value}");
        }
    }
    assert!(named > 0);
}

#[test]
fn only_the_sections_behind_footnotes_may_be_inconsistent() {
    let added = r#"{"line": 3, "col": 0, "offset": 17}"#;
    let (before, sections) = FOOTNOTE_CACHE.split_once(r#""sections""#).unwrap();
    let check = |sections: &str| {
        let (obsidian, counts) = fields(&format!(r#"{before}"sections"{sections}"#), FOOTNOTE);
        let left = shown(&obsidian, "sections")
            .unwrap()
            .matches("line")
            .count();
        (counts.get(&rules::FOOTNOTE_SECTIONS), left)
    };
    assert_eq!(sections.matches(added).count(), 4);
    assert_eq!(check(sections), (2, 0));

    // Each position that stays has two lines.
    let everywhere = |to: &str| sections.replace(added, to);
    for other in [
        everywhere(r#"{"line": 4, "col": 0, "offset": 17}"#),
        everywhere(r#"{"line": 3, "col": 1, "offset": 17}"#),
        everywhere(r#"{"line": 3, "col": 0, "offset": 16}"#),
        everywhere(r#"{"line": 3, "col": 0, "offset": 17, "more": 1}"#),
        sections.replacen(r#""text""#, r#""paragraph""#, 1),
        sections.replacen(r#""element""#, r#""text""#, 1),
        sections.replacen(r#""type": "text""#, r#""id": "a", "type": "text""#, 1),
    ] {
        assert_ne!(other, sections);
        assert_eq!(check(&other), (0, 4), "{other}");
    }
    // Only one of the four points is different.
    for (index, _) in sections.match_indices(added) {
        let (start, end) = (&sections[..index], &sections[index + added.len()..]);
        let other = format!(r#"{start}{{"line": 2, "col": 0, "offset": 17}}{end}"#);
        assert_eq!(check(&other), (0, 4), "{other}");
    }
    // The section before them does not make sense either.
    let end = r#"{"line": 2, "col": 10, "offset": 17}"#;
    let other = sections.replacen(end, r#"{"line": 2, "col": 9, "offset": 17}"#, 1);
    assert_ne!(other, sections);
    assert_eq!(check(&other), (0, 6));
    // They are not the last ones, or there is nothing before them.
    let point = r#"{"line": 0, "col": 0, "offset": 0}"#;
    let another =
        format!(r#"{{"type": "paragraph", "position": {{"start": {point}, "end": {point}}}}}"#);
    let (list, rest) = sections.rsplit_once(']').unwrap();
    assert_eq!(check(&format!("{list}, {another}]{rest}")), (0, 4));
    let position = format!(r#""position": {{"start": {added}, "end": {added}}}"#);
    let alone =
        format!(r#": [{{"type": "text", {position}}}, {{"type": "element", {position}}}]{rest}"#);
    assert_eq!(check(&alone), (0, 4));

    // Another field has no such sections.
    let elsewhere = format!(r#"{before}"blocks"{sections}"#);
    let (obsidian, counts) = fields(&elsewhere, FOOTNOTE);
    assert_eq!(counts.get(&rules::FOOTNOTE_SECTIONS), 0);
    assert!(shown(&obsidian, "blocks").unwrap().contains("line: 3"));
}
