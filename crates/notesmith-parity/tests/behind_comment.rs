//! Positions behind the end of a comment, with metadata as Obsidian 1.16.2 gives it.

use notesmith_parity::approved::behind_comment::{Forgotten, corrected};
use notesmith_parity::json::{self, Json};
use notesmith_parity::metadata::same;

/// The note, Obsidian's `sections`, its `listItems` with the parent and the name of each, a field, an entry in it with
/// its tag or name, and the text that is at the right place. Places are `line:column@offset`.
type Case<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str, &'a str);

/// Obsidian does not count the first byte order mark.
fn without_mark(note: &str) -> &str {
    note.strip_prefix('\u{feff}').unwrap_or(note)
}

fn units(note: &str) -> Vec<u16> {
    without_mark(note).encode_utf16().collect()
}

fn position(place: &str) -> String {
    let point = |point: &str| {
        let (line, rest) = point.split_once(':').unwrap();
        let (col, offset) = rest.split_once('@').unwrap();
        format!(r#"{{"line": {line}, "col": {col}, "offset": {offset}}}"#)
    };
    let (start, end) = place.split_once('-').unwrap();
    format!(
        r#""position": {{"start": {}, "end": {}}}"#,
        point(start),
        point(end)
    )
}

/// The text between two offsets as JSON, also half a character.
fn escaped(note: &str, place: &str) -> String {
    let offset = |point: &str| point.rsplit('@').next().unwrap().parse::<usize>().unwrap();
    let (start, end) = place.split_once('-').unwrap();
    let units = &units(note)[offset(start)..offset(end)];
    units.iter().map(|unit| format!("\\u{unit:04x}")).collect()
}

fn entry(note: &str, field: &str, entry: &str) -> String {
    let (place, name) = entry.split_once(' ').unwrap_or((entry, ""));
    let position = position(place);
    match field {
        "tags" => format!(r#"{{{position}, "tag": "{name}"}}"#),
        "links" | "embeds" => {
            format!(r#"{{{position}, "original": "{}"}}"#, escaped(note, place))
        }
        _ if name.is_empty() => format!("{{{position}}}"),
        _ => format!(r#"{{{position}, "id": "{name}"}}"#),
    }
}

/// With what `more` puts in the place of the entry.
fn metadata((note, sections, items, field, one, _): Case, more: &str) -> Json {
    let list = |entries: &str, write: &dyn Fn(&str, &str) -> String| {
        let entries = entries.split("; ").filter(|entry| !entry.is_empty());
        let entries = entries.map(|entry| {
            let (first, rest) = entry.split_once(' ').unwrap();
            write(first, rest)
        });
        format!("[{}]", entries.collect::<Vec<_>>().join(", "))
    };
    let sections = list(sections, &|name, place| {
        format!(r#"{{"type": "{name}", {}}}"#, position(place))
    });
    let mut items = list(items, &|place, rest| {
        let (parent, name) = rest.split_once(' ').unwrap_or((rest, ""));
        let name = if name.is_empty() {
            String::new()
        } else {
            format!(r#", "id": "{name}""#)
        };
        format!(r#"{{{}, "parent": {parent}{name}}}"#, position(place))
    });
    let entry = entry(note, field, one);
    let mut others = String::new();
    if field == "listItems" {
        // The entry is one of them already.
        let place = position(one.split(' ').next().unwrap());
        assert!(items.contains(&place), "{note}");
        items = items.replacen(&place, more, usize::from(!more.is_empty()));
    } else {
        let entry = if more.is_empty() { &entry } else { more };
        others = format!(r#", "{field}": [{entry}]"#);
    }
    let all = format!(r#"{{"cache": {{"sections": {sections}, "listItems": {items}{others}}}}}"#);
    json::parse(&all).expect(&all)
}

/// The number of the entry in its field.
fn index((note, _, items, field, one, _): Case) -> usize {
    if field != "listItems" {
        return 0;
    }
    let place = one.split(' ').next().unwrap();
    items
        .split("; ")
        .position(|item| item.starts_with(place))
        .expect(note)
}

/// What the candidate has, with the entry at these bytes.
fn candidate(case: Case, start: usize, end: usize) -> Json {
    let entry = format!(r#"{{"position": {{"start": {start}, "end": {end}}}}}"#);
    let mut entries = vec!["{}".to_string(); index(case)];
    entries.push(entry);
    json::parse(&format!("[{}]", entries.join(", "))).unwrap()
}

/// From where to where the right text is, in bytes: the first one from where Obsidian has the entry.
fn right((note, _, _, _, one, text): Case) -> (usize, usize) {
    let from: usize = one.split(['@', '-']).nth(1).unwrap().parse().unwrap();
    let mark = note.len() - without_mark(note).len();
    let unit = |at: usize| units(&note[..at]).len();
    let starts = note.match_indices(text).map(|(at, _)| at);
    let start = starts
        .filter(|&at| at >= mark && unit(at) >= from)
        .min()
        .expect(note);
    (start, start + text.len())
}

fn found(case: Case, metadata: &Json, bytes: (usize, usize)) -> Option<Json> {
    let candidate = candidate(case, bytes.0, bytes.1);
    let mut all = Forgotten::ALL
        .into_iter()
        .filter_map(|it| corrected(it, metadata, case.0.as_bytes(), case.3, &candidate));
    let found = all.next();
    assert!(all.next().is_none(), "two reasons: {case:?}");
    found
}

/// Where Obsidian is too early at one end or at both, by two places or by one.
const WRONG: &[Case] = &[
    (
        "%%\n%%- [[a]]",
        "comment 0:0@0-1:2@5; list 1:2@5-1:9@12",
        "1:2@5-1:9@12 -1",
        "links",
        "1:2@5-1:7@10",
        "[[a]]",
    ),
    (
        "%%\n%%[^1]: ^[b] c",
        "comment 0:0@0-1:2@5; footnoteDefinition 1:2@5-1:14@17; text 2:0@17-2:0@17; element 2:0@17-2:0@17",
        "",
        "footnotes",
        "1:8@11-1:9@12 [inline0",
        "b",
    ),
    (
        "%%\n%%- [[a]] [[a]] [[a]]",
        "comment 0:0@0-1:2@5; list 1:2@5-1:21@24",
        "1:2@5-1:21@24 -1",
        "links",
        "1:14@17-1:19@22",
        "[[a]]",
    ),
    (
        "%%\n%%- #a#a #a",
        "comment 0:0@0-1:2@5; list 1:2@5-1:11@14",
        "1:2@5-1:11@14 -1",
        "tags",
        "1:7@10-1:9@12 #a",
        "#a",
    ),
    (
        "%%\n%%> [x\n> y](z) #t",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-2:10@20",
        "",
        "links",
        "1:2@5-2:7@17",
        "[x\n> y](z)",
    ),
    (
        "%%\n%%- ![x](y) #t",
        "comment 0:0@0-1:2@5; list 1:2@5-1:14@17",
        "1:2@5-1:14@17 -1",
        "embeds",
        "1:2@5-1:9@12",
        "![x](y)",
    ),
    (
        "%%\n%%- ![x](y) #t",
        "comment 0:0@0-1:2@5; list 1:2@5-1:14@17",
        "1:2@5-1:14@17 -1",
        "tags",
        "1:10@13-1:12@15 #t",
        "#t",
    ),
    (
        "%%\n%%> [a]: x\n> [a]",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-2:5@19",
        "",
        "referenceLinks",
        "1:2@5-1:8@11 a",
        "[a]: x",
    ),
    (
        "%%\n%%> [^1]: a",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-1:11@14",
        "",
        "footnotes",
        "1:2@5-1:9@12 1",
        "[^1]: a",
    ),
    (
        "%%\n%%- [^1]: [[a]]\n      b",
        "comment 0:0@0-1:2@5; list 1:2@5-2:7@26",
        "1:2@5-2:7@26 -1",
        "footnotes",
        "1:2@5-2:7@26 1",
        "[^1]: [[a]]\n      b",
    ),
    (
        "%%\n%%- `a` ^[b [[c]]] d",
        "comment 0:0@0-1:2@5; list 1:2@5-1:20@23; text 2:0@23-2:0@23; element 2:0@23-2:0@23",
        "1:2@5-1:20@23 -1",
        "footnotes",
        "1:8@11-1:15@18 [inline0",
        "b [[c]]",
    ),
    (
        "%%\n%%> [!n]- a [[b]] [^1]\n\n[^1]: c",
        "comment 0:0@0-1:2@5; callout 1:2@5-1:22@25; footnoteDefinition 3:0@27-3:7@34; text 4:0@34-4:0@34; element 4:0@34-4:0@34",
        "",
        "footnoteRefs",
        "1:16@19-1:20@23 1",
        "[^1]",
    ),
    (
        "%%\n%%> [!n]+ a #t ^c",
        "comment 0:0@0-1:2@5; callout 1:2@5-1:17@20",
        "",
        "tags",
        "1:10@13-1:12@15 #t",
        "#t",
    ),
    (
        "%%\n%%> - 🙂 [[a]] #t",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-1:17@20",
        "1:2@5-1:15@18 -1",
        "links",
        "1:7@10-1:12@15",
        "[[a]]",
    ),
    (
        "%%\n%%> - 🙂 [[a]] #t",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-1:17@20",
        "1:2@5-1:15@18 -1",
        "listItems",
        "1:2@5-1:15@18",
        "- 🙂 [[a]] #t",
    ),
    (
        "%%\n%%- b\n\n  - c",
        "comment 0:0@0-1:2@5; list 1:2@5-3:5@15",
        "1:2@5-1:3@6 -1; 3:2@12-3:5@15 1",
        "listItems",
        "1:2@5-1:3@6",
        "- b",
    ),
    (
        "%%\n%%- b\n\t- ",
        "comment 0:0@0-1:2@5; list 1:2@5-2:3@12",
        "1:2@5-1:3@6 -1; 2:1@10-2:3@12 1",
        "listItems",
        "1:2@5-1:3@6",
        "- b",
    ),
    (
        "%%\n%%- - a",
        "comment 0:0@0-1:2@5; list 1:2@5-1:7@10",
        "1:2@5-1:7@10 -1; 1:2@5-1:5@8 -1",
        "listItems",
        "1:2@5-1:5@8",
        "- a",
    ),
    (
        "%%\n%%- - a\n  - b",
        "comment 0:0@0-1:2@5; list 1:2@5-2:5@16",
        "1:2@5-2:5@16 -1; 1:2@5-1:5@8 -1; 2:2@13-2:5@16 -1",
        "listItems",
        "1:2@5-1:5@8",
        "- a",
    ),
    (
        "%%\n%%- - a\n    - b",
        "comment 0:0@0-1:2@5; list 1:2@5-2:7@18",
        "1:2@5-2:7@18 -1; 1:2@5-1:5@8 -1; 2:4@15-2:7@18 1",
        "listItems",
        "1:2@5-1:5@8",
        "- a",
    ),
    (
        "%%\n%%> - a\n>   - b",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-2:7@18",
        "1:2@5-1:5@8 -1; 2:4@15-2:7@18 1",
        "listItems",
        "1:2@5-1:5@8",
        "- a",
    ),
    (
        "%%\n%%1. > - [[a]] #t ^c",
        "comment 0:0@0-1:2@5; list 1:2@5-1:20@23",
        "1:2@5-1:20@23 -1; 1:5@8-1:18@21 -1 c",
        "listItems",
        "1:5@8-1:18@21 c",
        "- [[a]] #t ^c",
    ),
    (
        "%%\n%%1. > - [[a]] #t ^c",
        "comment 0:0@0-1:2@5; list 1:2@5-1:20@23",
        "1:2@5-1:20@23 -1; 1:5@8-1:18@21 -1 c",
        "blocks",
        "1:5@8-1:18@21 c",
        "- [[a]] #t ^c",
    ),
    (
        "%%\n%%- b ^c\n\n  - d",
        "comment 0:0@0-1:2@5; list 1:2@5-3:5@18",
        "1:2@5-1:6@9 -1 c; 3:2@15-3:5@18 1",
        "blocks",
        "1:2@5-1:6@9 c",
        "- b ^c",
    ),
    (
        "%%\n%%- - a ^c\n    - b",
        "comment 0:0@0-1:2@5; list 1:2@5-2:7@21",
        "1:2@5-2:7@21 -1; 1:2@5-1:8@11 -1 c; 2:4@18-2:7@21 1",
        "blocks",
        "1:2@5-1:8@11 c",
        "- a ^c",
    ),
    (
        "%%\n%% - b\n   - c",
        "comment 0:0@0-1:2@5; list 1:2@5-2:6@16",
        "1:2@5-1:4@7 -1; 2:3@13-2:6@16 1",
        "listItems",
        "1:2@5-1:4@7",
        " - b",
    ),
    (
        "%%\n%%10) b\n    - c",
        "comment 0:0@0-1:2@5; list 1:2@5-2:7@18",
        "1:2@5-1:5@8 -1; 2:4@15-2:7@18 1",
        "listItems",
        "1:2@5-1:5@8",
        "10) b",
    ),
    (
        "%%\r\nb\r\n%%- b\r\n\t- ",
        "comment 0:0@0-2:2@9; list 2:2@9-3:3@17",
        "2:2@9-2:3@10 -2; 3:1@15-3:3@17 2",
        "listItems",
        "2:2@9-2:3@10",
        "- b",
    ),
    (
        "\u{feff}%%\nb\n%%- [[a]] #t",
        "comment 0:0@0-2:2@7; list 2:2@7-2:12@17",
        "2:2@7-2:12@17 -2",
        "links",
        "2:2@7-2:7@12",
        "[[a]]",
    ),
    (
        "%%\nb c %%- [[a]]",
        "comment 0:0@0-1:6@9; list 1:6@9-1:13@16",
        "1:6@9-1:13@16 -1",
        "links",
        "1:6@9-1:11@14",
        "[[a]]",
    ),
    (
        "   %%\nb\n   %%- [[a]] #t",
        "comment 0:0@0-2:5@13; list 2:5@13-2:15@23",
        "2:5@13-2:15@23 -2",
        "links",
        "2:5@13-2:10@18",
        "[[a]]",
    ),
    (
        "a\n%%\nb\n%%- b\n  - c",
        "paragraph 0:0@0-0:1@1; comment 1:0@2-3:2@9; list 3:2@9-4:5@18",
        "3:2@9-3:3@10 -3; 4:2@15-4:5@18 3",
        "listItems",
        "3:2@9-3:3@10",
        "- b",
    ),
    (
        "---\na: 1\n---\n%%\n%%- [[a]]",
        "yaml 0:0@0-2:3@12; comment 3:0@13-4:2@18; list 4:2@18-4:9@25",
        "4:2@18-4:9@25 -4",
        "links",
        "4:2@18-4:7@23",
        "[[a]]",
    ),
    (
        "%%\n%%- [[a]]\n- [[b]]\n\n%%\nc\n%%- [[d]] #t",
        "comment 0:0@0-1:2@5; list 1:2@5-2:7@20; comment 4:0@22-6:2@29; list 6:2@29-6:12@39",
        "1:2@5-1:9@12 -1; 2:0@13-2:7@20 -1; 6:2@29-6:12@39 -6",
        "links",
        "6:2@29-6:7@34",
        "[[d]]",
    ),
    (
        "%%\n\n%%[^1]: [[a]] #t",
        "comment 0:0@0-2:2@6; footnoteDefinition 2:2@6-2:16@20",
        "",
        "links",
        "2:6@10-2:11@15",
        "[[a]]",
    ),
    (
        "%%\n%%- b #t\n  - c",
        "comment 0:0@0-1:2@5; list 1:2@5-2:5@17",
        "1:2@5-1:6@9 -1; 2:2@14-2:5@17 1",
        "listItems",
        "1:2@5-1:6@9",
        "- b #t",
    ),
    (
        "%%\n%%-   [[a]]",
        "comment 0:0@0-1:2@5; list 1:2@5-1:11@14",
        "1:2@5-1:11@14 -1",
        "links",
        "1:4@7-1:9@12",
        "[[a]]",
    ),
    // At the start of a comment.
    (
        "a%%b\n%%- [[a]]",
        "paragraph 0:0@0-0:4@4; comment 1:0@5-1:9@14",
        "",
        "links",
        "1:2@7-1:7@12",
        "[[a]]",
    ),
    (
        "%%a%% %%\nb\n%%[^1]: [[a]] #t",
        "paragraph 0:0@0-1:1@10; comment 2:0@11-2:16@27",
        "",
        "footnoteRefs",
        "2:0@11-2:4@15 1",
        "[^1]",
    ),
    (
        "%%a%% %%\nb\n%%- [[a]] #t",
        "paragraph 0:0@0-1:1@10; comment 2:0@11-2:12@23",
        "",
        "links",
        "2:2@13-2:7@18",
        "[[a]]",
    ),
    (
        "%%[[a]]",
        "comment 0:0@0-0:7@7",
        "",
        "links",
        "0:0@0-0:5@5",
        "[[a]]",
    ),
    (
        "%% [[a]]",
        "comment 0:0@0-0:8@8",
        "",
        "links",
        "0:1@1-0:6@6",
        "[[a]]",
    ),
    (
        "%%[[a]] [[b]]",
        "comment 0:0@0-0:13@13",
        "",
        "links",
        "0:6@6-0:11@11",
        "[[b]]",
    ),
    (
        "%%#a #b",
        "comment 0:0@0-0:7@7",
        "",
        "tags",
        "0:3@3-0:5@5 #b",
        "#b",
    ),
    (
        "x\n\n%%[[a]]\n[[b]]\n%%\n\n[[c]]",
        "paragraph 0:0@0-0:1@1; comment 2:0@3-4:2@19; paragraph 6:0@21-6:5@26",
        "",
        "links",
        "2:0@3-2:5@8",
        "[[a]]",
    ),
    (
        "%%^[b]",
        "comment 0:0@0-0:6@6; text 1:0@6-1:0@6; element 1:0@6-1:0@6",
        "",
        "footnotes",
        "0:2@2-0:3@3 [inline0",
        "b",
    ),
    (
        "%%[^1]",
        "comment 0:0@0-0:6@6",
        "",
        "footnoteRefs",
        "0:0@0-0:4@4 1",
        "[^1]",
    ),
    (
        "%%[a](b)",
        "comment 0:0@0-0:8@8",
        "",
        "links",
        "0:0@0-0:6@6",
        "[a](b)",
    ),
    (
        "%%![[a]]",
        "comment 0:0@0-0:8@8",
        "",
        "embeds",
        "0:0@0-0:6@6",
        "![[a]]",
    ),
    (
        "%%😀 [[a]]",
        "comment 0:0@0-0:10@10",
        "",
        "links",
        "0:3@3-0:8@8",
        "[[a]]",
    ),
    (
        "%%- [[a]]",
        "comment 0:0@0-0:9@9",
        "",
        "links",
        "0:2@2-0:7@7",
        "[[a]]",
    ),
    (
        "%%[[a]]\r\n[[b]]\r\n%%",
        "comment 0:0@0-2:2@18",
        "",
        "links",
        "0:0@0-0:5@5",
        "[[a]]",
    ),
    (
        "\u{feff}%%[[a]]",
        "comment 0:0@0-0:7@7",
        "",
        "links",
        "0:0@0-0:5@5",
        "[[a]]",
    ),
    (
        " %%[[a]]",
        "comment 0:0@0-0:8@8",
        "",
        "links",
        "0:0@0-0:5@5",
        "[[a]]",
    ),
    (
        "   %%#a",
        "comment 0:0@0-0:7@7",
        "",
        "tags",
        "0:0@0-0:2@2 #a",
        "#a",
    ),
    (
        "%%\n%%%%- [[a]]",
        "comment 0:0@0-1:2@5; comment 1:2@5-1:11@14",
        "",
        "links",
        "1:4@7-1:9@12",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}%%[[a]]",
        "comment 0:1@1-0:8@8",
        "",
        "links",
        "0:1@1-0:6@6",
        "[[a]]",
    ),
    // Behind two byte order marks.
    (
        "\u{feff}\u{feff}- a\n  - b",
        "list 0:1@1-1:5@10",
        "0:1@1-0:3@3 -1; 1:2@7-1:5@10 0",
        "listItems",
        "0:1@1-0:3@3",
        "- a",
    ),
    (
        "\u{feff}\u{feff}- [[a]]",
        "list 0:1@1-0:8@8",
        "0:1@1-0:8@8 -1",
        "links",
        "0:2@2-0:7@7",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}> [[a]]",
        "blockquote 0:1@1-0:8@8",
        "",
        "links",
        "0:2@2-0:7@7",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}> [!n] [[a]]",
        "callout 0:1@1-0:13@13",
        "",
        "links",
        "0:7@7-0:12@12",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}[^1]: [[a]]",
        "footnoteDefinition 0:1@1-0:12@12",
        "",
        "links",
        "0:6@6-0:11@11",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}- [ ] #a",
        "list 0:1@1-0:9@9",
        "0:1@1-0:9@9 -1",
        "tags",
        "0:6@6-0:8@8 #a",
        "#a",
    ),
    (
        "\u{feff}\u{feff}- ![[a]] [^1]\n\n[^1]: c",
        "list 0:1@1-0:14@14; footnoteDefinition 2:0@16-2:7@23",
        "0:1@1-0:14@14 -1",
        "footnoteRefs",
        "0:9@9-0:13@13 1",
        "[^1]",
    ),
    (
        "\u{feff}\u{feff}- ^[c]",
        "list 0:1@1-0:7@7; text 1:0@7-1:0@7; element 1:0@7-1:0@7",
        "0:1@1-0:7@7 -1",
        "footnotes",
        "0:4@4-0:5@5 [inline0",
        "c",
    ),
    (
        "\u{feff}\u{feff}> - [[a]]",
        "blockquote 0:1@1-0:10@10",
        "0:2@2-0:9@9 -1",
        "listItems",
        "0:2@2-0:9@9",
        "- [[a]]",
    ),
    (
        "\u{feff}\u{feff}- - [[a]]",
        "list 0:1@1-0:10@10",
        "0:1@1-0:10@10 -1; 0:2@2-0:9@9 0",
        "listItems",
        "0:2@2-0:9@9",
        "- [[a]]",
    ),
    (
        "\u{feff}\u{feff}- 😀 [[a]]",
        "list 0:1@1-0:11@11",
        "0:1@1-0:11@11 -1",
        "links",
        "0:5@5-0:10@10",
        "[[a]]",
    ),
];

/// Where it is right, though the note has such a comment or something like it.
const RIGHT: &[Case] = &[
    (
        "%%\n%%> - a ^c\n>   - b",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-2:7@21",
        "1:2@5-1:8@11 -1; 2:4@18-2:7@21 1",
        "blocks",
        "1:2@5-2:7@21 c",
        "> - a ^c\n>   - b",
    ),
    (
        "%%\n%%> a\n> #t#t",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-2:6@15",
        "",
        "tags",
        "2:2@11-2:4@13 #t",
        "#t",
    ),
    (
        "%%\n%%- [[a]]",
        "comment 0:0@0-1:2@5; list 1:2@5-1:9@12",
        "1:2@5-1:9@12 -1",
        "listItems",
        "1:2@5-1:9@12",
        "- [[a]]",
    ),
    (
        "%%\n%%> a ^c",
        "comment 0:0@0-1:2@5; blockquote 1:2@5-1:8@11",
        "",
        "blocks",
        "1:2@5-1:8@11 c",
        "> a ^c",
    ),
    (
        "%%\n%%[^1]: a ^c",
        "comment 0:0@0-1:2@5; footnoteDefinition 1:2@5-1:12@15",
        "",
        "footnotes",
        "1:2@5-1:12@15 1",
        "[^1]: a ^c",
    ),
    (
        "%%\n%%- - a\n    - b",
        "comment 0:0@0-1:2@5; list 1:2@5-2:7@18",
        "1:2@5-2:7@18 -1; 1:2@5-1:5@8 -1; 2:4@15-2:7@18 1",
        "listItems",
        "1:2@5-2:7@18",
        "- - a\n    - b",
    ),
    (
        "%%\n%%- b\n  > c",
        "comment 0:0@0-1:2@5; list 1:2@5-2:5@14",
        "1:2@5-2:5@14 -1",
        "listItems",
        "1:2@5-2:5@14",
        "- b\n  > c",
    ),
    (
        "%%\n%%- a\n- b",
        "comment 0:0@0-1:2@5; list 1:2@5-2:3@12",
        "1:2@5-1:5@8 -1; 2:0@9-2:3@12 -1",
        "listItems",
        "1:2@5-1:5@8",
        "- a",
    ),
    (
        "%%\n%%> [!n]\n> [[a]]",
        "comment 0:0@0-1:2@5; callout 1:2@5-2:7@19",
        "",
        "links",
        "2:2@14-2:7@19",
        "[[a]]",
    ),
    (
        "%%\n%%[[a]]",
        "comment 0:0@0-1:2@5; paragraph 1:2@5-1:7@10",
        "",
        "links",
        "1:2@5-1:7@10",
        "[[a]]",
    ),
    (
        "%%a%%\n- [[a]]",
        "paragraph 0:0@0-0:5@5; list 1:0@6-1:7@13",
        "1:0@6-1:7@13 -1",
        "links",
        "1:2@8-1:7@13",
        "[[a]]",
    ),
    (
        "%%a%%- [[a]]",
        "paragraph 0:0@0-0:12@12",
        "",
        "links",
        "0:7@7-0:12@12",
        "[[a]]",
    ),
    (
        "%%\n%%- [[a]] and\n%%b%%- [[c]]",
        "comment 0:0@0-1:2@5; list 1:2@5-2:12@29",
        "1:2@5-2:12@29 -1",
        "links",
        "2:7@24-2:12@29",
        "[[c]]",
    ),
    (
        "a\n%%\nb\n%%- b\n  - c",
        "paragraph 0:0@0-0:1@1; comment 1:0@2-3:2@9; list 3:2@9-4:5@18",
        "3:2@9-3:3@10 -3; 4:2@15-4:5@18 3",
        "listItems",
        "4:2@15-4:5@18",
        "- c",
    ),
];

/// Where it is wrong too, but does not say enough of the comment, or is wrong in another way.
const ELSE: &[Case] = &[
    (
        "- %%\n  %%- [[a]]",
        "list 0:0@0-1:11@16",
        "0:0@0-1:4@9 -1; 1:4@9-1:11@16 0",
        "links",
        "1:4@9-1:9@14",
        "[[a]]",
    ),
    (
        "   %%\nb\n   %%[^1]: [[a]] #t",
        "comment 0:0@0-2:5@13; footnoteDefinition 2:5@13-2:19@27",
        "",
        "links",
        "2:6@14-2:11@19",
        "[[a]]",
    ),
    (
        "%%\n%% - b\n  - c",
        "comment 0:0@0-1:2@5; list 1:2@5-2:5@15",
        "1:2@5-1:6@9 -1; 2:0@10-2:5@15 -1",
        "listItems",
        "1:2@5-1:6@9",
        "- b",
    ),
    (
        "%%[[a]]%%",
        "paragraph 0:0@0-0:9@9",
        "",
        "links",
        "0:2@2-0:7@7",
        "[[a]]",
    ),
    (
        "%%\n[[a]]\n%%",
        "comment 0:0@0-2:2@11",
        "",
        "links",
        "1:0@3-1:5@8",
        "[[a]]",
    ),
    (
        "> %%[[a]]",
        "blockquote 0:0@0-0:9@9",
        "",
        "links",
        "0:2@2-0:7@7",
        "[[a]]",
    ),
    (
        "- %%[[a]]",
        "list 0:0@0-0:9@9",
        "0:0@0-0:9@9 -1",
        "links",
        "0:2@2-0:7@7",
        "[[a]]",
    ),
    (
        "%%%[[a]]",
        "paragraph 0:0@0-0:8@8",
        "",
        "links",
        "0:3@3-0:8@8",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}[[a]]",
        "paragraph 0:1@1-0:6@6",
        "",
        "links",
        "0:1@1-0:6@6",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}# a [[b]]",
        "heading 0:1@1-0:10@10",
        "",
        "links",
        "0:5@5-0:10@10",
        "[[b]]",
    ),
    (
        "\u{feff}\u{feff}> a\n> [[b]]",
        "blockquote 0:1@1-1:7@12",
        "",
        "links",
        "1:2@7-1:7@12",
        "[[b]]",
    ),
    (
        "\u{feff}\u{feff}\n- [[a]]",
        "list 1:0@2-1:7@9",
        "1:0@2-1:7@9 -1",
        "links",
        "1:2@4-1:7@9",
        "[[a]]",
    ),
    (
        "\u{feff}\u{feff}\u{feff}- [[a]]",
        "paragraph 0:1@1-0:9@9",
        "",
        "links",
        "0:4@4-0:9@9",
        "[[a]]",
    ),
    (
        "\u{feff}- [[a]]",
        "list 0:0@0-0:7@7",
        "0:0@0-0:7@7 -1",
        "links",
        "0:2@2-0:7@7",
        "[[a]]",
    ),
];

#[test]
fn both_ends_come_right() {
    for &case in WRONG {
        let (note, _, _, field, one, text) = case;
        let made =
            found(case, &metadata(case, ""), right(case)).unwrap_or_else(|| panic!("{case:?}"));
        // The right place, as Obsidian would write it.
        let start = without_mark(&note[..right(case).0]);
        let point = |before: &str| {
            let line = before.matches('\n').count();
            let col = before.rsplit('\n').next().unwrap().encode_utf16();
            format!("{line}:{}@{}", col.count(), before.encode_utf16().count())
        };
        let place = format!("{}-{}", point(start), point(&format!("{start}{text}")));
        let name = one
            .split_once(' ')
            .map(|(_, name)| format!(" {name}"))
            .unwrap_or_default();
        let wanted = if field == "listItems" {
            position(&place)
        } else {
            entry(note, field, &format!("{place}{name}"))
        };
        // Nothing else changes.
        assert!(same(&made, &metadata(case, &wanted)), "{case:?}\n{made:?}");
    }
}

#[test]
fn the_candidate_has_to_be_right() {
    for &case in WRONG {
        let (start, end) = right(case);
        let metadata = metadata(case, "");
        for (start, end) in [
            (start - 1, end),
            (start + 1, end),
            (start, end - 1),
            (start, end + 1),
            (start - 2, end - 2),
            (start - 2, end),
            (start, end - 2),
        ] {
            assert!(found(case, &metadata, (start, end)).is_none(), "{case:?}");
        }
    }
}

#[test]
fn everything_else_counts() {
    for &case in RIGHT.iter().chain(ELSE) {
        let (start, end) = right(case);
        let metadata = metadata(case, "");
        for shift in [0, 2] {
            for (start, end) in [
                (start, end),
                (start + shift, end + shift),
                (start, end + shift),
                (start + shift, end),
                (start - 2, end - 2),
            ] {
                assert!(found(case, &metadata, (start, end)).is_none(), "{case:?}");
            }
        }
    }
}

#[test]
fn what_obsidian_has_must_fit() {
    let case = WRONG[0];
    let (note, sections, items, field, one, text) = case;
    let is_found = |case: Case| found(case, &metadata(case, ""), right(case)).is_some();
    assert!(is_found(case));
    for sections in [
        "",
        "list 1:2@5-1:9@12",
        "comment 0:0@0-1:2@5",
        "comment 0:0@0-1:2@5; paragraph 1:2@5-1:9@12",
        "comment 0:0@0-1:2@5; heading 1:2@5-1:9@12",
        "paragraph 0:0@0-1:2@5; list 1:2@5-1:9@12",
        // Not one behind the other, not several lines, and not at such a place.
        "comment 0:0@0-1:1@4; list 1:2@5-1:9@12",
        "comment 1:0@3-1:2@5; list 1:2@5-1:9@12",
        "comment 0:0@0-1:3@6; list 1:3@6-1:9@12",
        "comment 0:0@0-1:2@6; list 1:2@6-1:9@12",
        "comment 0:0@0-0:5@5; list 0:5@5-1:9@12",
        "comment 0:0@0-1:2@5; list 1:3@6-1:9@12",
    ] {
        assert!(
            !is_found((note, sections, items, field, one, text)),
            "{sections}"
        );
    }
    for one in [
        "0:0@5-0:5@10",
        "1:3@5-1:8@10",
        "1:2@5-1:7@11",
        "1:3@6-1:8@11",
        "1:2@5-1:7@9",
        "1:4@7-1:9@12",
    ] {
        assert!(
            !is_found((note, sections, items, field, one, text)),
            "{one}"
        );
    }
    // `original` is the text at the wrong place, and what is at the right one is such an entry.
    for original in ["[[a]]", "", "- [[b"] {
        let entry = format!(r#"{{{}, "original": "{original}"}}"#, position(one));
        assert!(
            found(case, &metadata(case, &entry), right(case)).is_none(),
            "{original}"
        );
    }
    for (field, name) in [
        ("tags", " #a"),
        ("embeds", ""),
        ("footnoteRefs", " a"),
        ("footnotes", " 1"),
        ("headings", ""),
    ] {
        let one = format!("{one}{name}");
        assert!(
            !is_found((note, sections, items, field, &one, text)),
            "{field}"
        );
    }
    // Obsidian is one place too early here. A candidate that is one too late is wrong.
    for (note, one) in [
        ("%%\n%%>[[a]]", "1:2@5-1:7@10"),
        ("%%\n%%>[[a]])", "1:2@5-1:7@10"),
    ] {
        let sections = "comment 0:0@0-1:2@5; blockquote 1:2@5-1:8@11";
        let case = (note, sections, "", "links", one, "[");
        assert!(
            found(case, &metadata(case, ""), (7, 12)).is_none(),
            "{note}"
        );
    }
    // What Obsidian would have if it were too early in these places, which it is not.
    for (note, sections, one, text) in [
        ("\n- [[a]]", "list 1:0@1-1:7@8", "1:1@2-1:6@7", "[[a]]"),
        (
            "\u{feff}\u{feff}\n- [[a]]",
            "list 1:0@2-1:7@9",
            "1:1@3-1:6@8",
            "[[a]]",
        ),
        (
            "\u{feff}\u{feff}%%[[a]]",
            "comment 0:1@1-0:8@8",
            "0:2@2-0:7@7",
            "[[a]]",
        ),
        ("a%[[b]]", "comment 0:0@0-0:7@7", "0:0@0-0:5@5", "[[b]]"),
        (
            "%%[x\ny](z)",
            "comment 0:0@0-1:5@10",
            "0:0@0-1:5@10",
            "[x\ny](z)",
        ),
    ] {
        assert!(
            !is_found((note, sections, "", "links", one, text)),
            "{note}"
        );
    }
    // Items of which nothing tells one from the other.
    let two = "1:2@5-1:3@6 -1; 1:2@5-1:3@6 -1; 3:2@12-3:5@15 1";
    let sections = "comment 0:0@0-1:2@5; list 1:2@5-3:5@15";
    let case = (
        "%%\n%%- b\n\n  - c",
        sections,
        two,
        "listItems",
        "1:2@5-1:3@6",
        "- b",
    );
    assert!(!is_found(case));
    // An end that is too early for another reason: no list is below, or it is another item's.
    let list = "comment 0:0@0-1:2@5; list 1:2@5-3:5@19";
    let quote = "comment 0:0@0-1:2@5; blockquote 1:2@5-1:7@10";
    for (note, sections, items, one, text) in [
        (
            "%%\n%%- abc\n- b\n  - c",
            list,
            "1:2@5-1:5@8 -1; 2:0@11-2:3@14 -1; 3:2@17-3:5@20 2",
            "1:2@5-1:5@8",
            "- abc",
        ),
        (
            "%%\n%%- abc",
            sections,
            "1:2@5-1:5@8 -1; 1:4@7-1:7@10 1",
            "1:2@5-1:5@8",
            "- abc",
        ),
        // Not all of the line, and not an item.
        (
            "%%\n%%- bc\n\n  - c",
            sections,
            "1:2@5-1:3@6 -1; 3:2@13-3:5@16 1",
            "1:2@5-1:3@6",
            "- b",
        ),
        ("%%\n%%> abc", quote, "1:2@5-1:5@8 -1", "1:2@5-1:5@8", "abc"),
    ] {
        assert!(
            !is_found((note, sections, items, "listItems", one, text)),
            "{note}"
        );
    }
}
