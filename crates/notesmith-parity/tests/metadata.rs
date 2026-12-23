use notesmith_parity::json::Json;
use notesmith_parity::metadata::{Obsidian, obsidian_fields};
use notesmith_parity::rules::{self, Counts};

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
