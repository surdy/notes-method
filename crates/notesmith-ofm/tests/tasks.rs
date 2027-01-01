//! Tasks: which items are some, on the page and in the metadata. Names in comments are cases of the parity corpus. What has
//! none was captured too, but is not in the corpus yet, unless it says that it is a guess.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{Kind, NoFiles, parse};

/// `☐` and `☑` stand for the two checkboxes, `<ul+>` for a list with tasks, and `<open ''>` for the item of a
/// task that is not done. All quotes are single ones.
fn page(source: &str, strict_line_breaks: bool) -> String {
    let note = parse(source).unwrap();
    let options = Options {
        strict_line_breaks,
        ..Options::default()
    };
    let page = write(&note, "a.md", &options, &NoFiles).unwrap();
    let checkbox = r#"<input class="task-list-item-checkbox" type="checkbox""#;
    page.replace(&format!("{checkbox}>"), "☐")
        .replace(&format!("{checkbox} checked=\"\">"), "☑")
        .replace(r#"<ul class="contains-task-list">"#, "<ul+>")
        .replace(r#" class="contains-task-list">"#, "+>")
        .replace(r#"<li class="task-list-item" data-task="#, "<open ")
        .replace(
            r#"<li class="task-list-item is-checked" data-task="#,
            "<done ",
        )
        .replace(" dir=\"auto\"", "")
        .replace('"', "'")
}

#[track_caller]
fn check(source: &str, expected: &str) {
    assert_eq!(page(source, false), expected, "{source:?}");
}

/// The line and the column where each item starts and ends, its parent, and its task.
fn items(source: &str) -> Vec<([u32; 4], i32, Option<char>)> {
    let note = parse(source).unwrap();
    let metadata = extract(&note, "a.md", &NoFiles).unwrap();
    let items = metadata.list_items.iter().map(|it| {
        let (start, end) = (it.position.start, it.position.end);
        let place = [start.line, start.column, end.line, end.column];
        (place, it.parent, it.task)
    });
    items.collect()
}

/// The character of each item, in one text, and `-` for one that is no task.
fn marks(source: &str) -> String {
    let marks = items(source).into_iter().map(|it| it.2.unwrap_or('-'));
    marks.collect()
}

#[test]
fn the_page_has_a_checkbox() {
    // task-list-items/minimal-asterisk, boundary-uppercase
    check(
        "* [ ] a\n* [x] b\n* [X] c\n* d\n",
        "<ul+>\n<open ''>☐a</li>\n<done 'x'>☑b</li>\n<done 'X'>☑c</li>\n<li>d</li>\n</ul>",
    );
    // task-list-items/boundary-numbered-from-seven, minimal-number-parenthesis
    check("7. [ ] a\n", "<ol start='7'+>\n<open ''>☐a</li>\n</ol>");
    check("1) [/] a\n", "<ol+>\n<done '/'>☑a</li>\n</ol>");
    // task-list-items/boundary-nested-in-plain: only its own items make a list one of tasks.
    check(
        "- a\n  - [ ] b\n- c\n",
        "<ul>\n<li>a\n<ul+>\n<open ''>☐b</li>\n</ul>\n</li>\n<li>c</li>\n</ul>",
    );
    check(
        "- a\n- [ ] b\n",
        "<ul+>\n<li>a</li>\n<open ''>☐b</li>\n</ul>",
    );
    // task-list-items/boundary-checkbox-lazy-line-below
    assert_eq!(
        page("- [ ] a\nb\n", true),
        "<ul+>\n<open ''>☐a\nb</li>\n</ul>"
    );
}

#[test]
fn where_the_checkbox_is() {
    // task-list-items/boundary-loose: in the first paragraph.
    check(
        "- [ ] a\n\n- [x] b\n\n  c\n",
        "<ul+>\n<open ''>\n<p>☐a</p>\n</li>\n<done 'x'>\n<p>☑b</p>\n<p>c</p>\n</li>\n</ul>",
    );
    check(
        "- [x] a\n\n  - [ ] b\n\n  c\n",
        "<ul+>\n<done 'x'>\n<p>☑a</p>\n<ul+>\n<open ''>☐b</li>\n</ul>\n<p>c</p>\n</li>\n</ul>",
    );
    // Before anything else it is on a line of its own.
    check(
        "- [ ] # a\n",
        "<ul+>\n<open ''>\n☐\n<h1 data-heading='a'>a</h1>\n</li>\n</ul>",
    );
    check(
        "- [ ] - [x] a\n",
        "<ul+>\n<open ''>\n☐\n<ul+>\n<done 'x'>☑a</li>\n</ul>\n</li>\n</ul>",
    );
    check(
        "- [ ] > a\n",
        "<ul+>\n<open ''>\n☐\n<blockquote>\n<p>a</p>\n</blockquote>\n</li>\n</ul>",
    );
    // Also without anything.
    check(
        "- [x]   \n- b\n",
        "<ul+>\n<done 'x'>\n☑\n</li>\n<li>b</li>\n</ul>",
    );
    check("- [ ] ^b\n", "<ul+>\n<open ''>\n☐\n</li>\n</ul>");
    // A paragraph with nothing to show is one.
    check(
        "- [ ] %%a%%\n- [x] %%b%% c\n",
        "<ul+>\n<open ''>☐</li>\n<done 'x'>☑ c</li>\n</ul>",
    );
    // What the page does not show comes before the paragraph, too.
    check(
        "- [ ] [a]: b\n  c\n- [ ] [a]: b\n",
        "<ul+>\n<open ''>\n☐\nc</li>\n<open ''>\n☐\n</li>\n</ul>",
    );
    check("- [ ] %%\n  a\n  %%\n", "<ul+>\n<open ''>\n☐\n</li>\n</ul>");
    // A guess: so it is with a blank line.
    check(
        "- [ ] [a]: b\n\n  c\n",
        "<ul+>\n<open ''>\n☐\n<p>c</p>\n</li>\n</ul>",
    );
}

#[test]
fn a_block_starts_behind_the_box() {
    let kinds = |source: &str| {
        let note = parse(source).unwrap();
        let item = note.walk().find(|id| note.kind(*id) == Kind::Item).unwrap();
        let kinds: Vec<_> = note.children(item).map(|id| note.kind(id)).collect();
        assert_eq!(kinds[0], Kind::TaskMark, "{source:?}");
        kinds[1..].to_vec()
    };
    assert_eq!(
        kinds("- [ ] # a\n  b\n"),
        [Kind::Heading(1), Kind::Paragraph]
    );
    assert_eq!(kinds("- [ ] ```\n  a\n  ```\n"), [Kind::FencedCode]);
    assert_eq!(kinds("- [ ] | a | b |\n  | - | - |\n"), [Kind::Table]);
    assert_eq!(kinds("- [ ] <div>a</div>\n"), [Kind::Html]);
    assert_eq!(kinds("- [x] <b>a</b>\n"), [Kind::Paragraph]);
    assert_eq!(kinds("- [ ] a\n  ===\n"), [Kind::Heading(1)]);
    assert_eq!(kinds("- [ ] [a]: b\n"), [Kind::Definition]);
    assert_eq!(kinds("- [ ] %%\n  a\n  %%\n"), [Kind::Comment]);
    assert_eq!(kinds("- [ ] ***\n"), [Kind::ThematicBreak]);
    assert_eq!(kinds("- [ ] \u{a0}\n"), [Kind::Paragraph]);
    // One space is that of the box, and four more make code.
    assert_eq!(kinds("- [ ]    a\n"), [Kind::Paragraph]);
    assert_eq!(kinds("- [ ]     a\n"), [Kind::IndentedCode]);
    assert_eq!(kinds("- [ ] \ta\n"), [Kind::IndentedCode]);
}

#[test]
fn what_is_in_the_box() {
    // task-list-items/boundary-checkbox-marks-in-box, malformed-checkbox-bracket-or-backslash-in-box
    let source =
        "- [\"] a\n- [*] b\n- [<] c\n- [|] d\n- [`] f\n- [\\] g\n- []] h\n- [[] i\n- [é] j\n";
    assert_eq!(marks(source), "\"*<|`\\][é");
    check("- [<] a\n", "<ul+>\n<done '&lt;'>☑a</li>\n</ul>");
    check("- [\"] a\n", "<ul+>\n<done '&quot;'>☑a</li>\n</ul>");
    // task-list-items/malformed-checkbox-tab-in-box, unicode-checkbox-nbsp-in-box: done, but the page does not say with what.
    for space in ['\t', '\u{a0}', '\u{2003}'] {
        let source = format!("- [{space}] a\n");
        check(&source, "<ul+>\n<done ''>☑a</li>\n</ul>");
        assert_eq!(marks(&source), space.to_string());
    }
    check("- [\u{200b}] a\n", "<ul+>\n<done '\u{200b}'>☑a</li>\n</ul>");
    // Two characters of UTF-16, one of them in an emoji. Escapes and entities are none.
    for mark in ["✔\u{fe0f}", "😀", "", "xx", "\\*", "&amp;", "\n  "] {
        assert_eq!(marks(&format!("- [{mark}] a\n")), "-", "{mark:?}");
    }
    // A guess: also one that is no character of Unicode.
    assert_eq!(marks("- [\u{ffff}] a\n- [\u{10000}] a\n"), "\u{ffff}-");
    check("- [\u{feff}] a\n", "<ul+>\n<done ''>☑a</li>\n</ul>");
    check("- [\0] a\n", "<ul+>\n<done '\u{fffd}'>☑a</li>\n</ul>");
}

#[test]
fn where_the_box_is() {
    // task-list-items/boundary-checkbox-tab-after-box, boundary-space-before-text
    check("- [ ]\ta\n", "<ul+>\n<open ''>☐a</li>\n</ul>");
    check("- [ ]   a\n", "<ul+>\n<open ''>☐  a</li>\n</ul>");
    assert_eq!(marks("-\t[ ] a\n"), " ");
    assert_eq!(marks("-  [x] a\n"), "x");
    // task-list-items/malformed-no-space-after, unicode-checkbox-nbsp-after-box, malformed-no-text,
    // boundary-checkbox-empty-with-children, boundary-link-after-marker, boundary-reference-named-x
    for text in [
        "[x]a",
        "[ ]\u{a0}a",
        "[x]\u{2003}a",
        "[ ]",
        "[x](a)",
        "[x][a]",
        "[x]: a",
        "[ ]\n  a",
        "    [x] a",
        "\\[ ] a",
        "**[ ] a**",
        "# [ ] a",
        "%%a%% [ ] a",
        "a [ ] b",
    ] {
        assert_eq!(marks(&format!("- {text}\n")), "-", "{text:?}");
    }
    // Only at the start of the item, not of its second line or of a later paragraph.
    assert_eq!(marks("-\n  [ ] a\n"), "-");
    assert_eq!(marks("- a\n\n  [ ] b\n"), "-");
    // And only in a list, by task-list-items/malformed-no-list.
    check("[ ] a\n", "<p>[ ] a</p>");
    check("> [ ] a\n", "<blockquote>\n<p>[ ] a</p>\n</blockquote>");
    // The second one is text, by task-list-items/boundary-two-boxes.
    check("- [ ] [x] a\n", "<ul+>\n<open ''>☐[x] a</li>\n</ul>");
}

#[test]
fn tasks_in_the_metadata() {
    // task-list-items/boundary-nested
    assert_eq!(
        items("- [ ] a\n  - [x] b\n- c\n"),
        [
            ([0, 0, 0, 7], -1, Some(' ')),
            ([1, 2, 1, 9], 0, Some('x')),
            ([2, 0, 2, 3], -1, None),
        ]
    );
    // For the item inside, the box is something before its list. But the end of the item is not that of the box.
    assert_eq!(
        items("- [ ] - [x] a\n"),
        [
            ([0, 0, 0, 13], -1, Some(' ')),
            ([0, 6, 0, 13], 0, Some('x'))
        ]
    );
    assert_eq!(
        items("- [ ] # a\n  - b\n"),
        [([0, 0, 0, 9], -1, Some(' ')), ([1, 2, 1, 5], 0, None)]
    );
    // With something after its list, an item is not above that.
    assert_eq!(
        items("- [x] a\n\n  - [ ] b\n\n  c\n"),
        [([0, 0, 4, 3], -1, Some('x')), ([2, 2, 2, 9], -2, Some(' '))]
    );
    assert_eq!(items("- [x]   \n"), [([0, 0, 0, 8], -1, Some('x'))]);
    // task-list-items/boundary-loose: the blank line belongs to the first one.
    assert_eq!(
        items("- [ ] a\n\n- [x] b\n"),
        [([0, 0, 1, 0], -1, Some(' ')), ([2, 0, 2, 7], -1, Some('x'))]
    );
    // interactions/in-quotes/task--other-state-nested
    assert_eq!(
        items("> - [ ] a\n- [x] b\n"),
        [([0, 2, 0, 9], -1, Some(' ')), ([1, 0, 1, 7], -1, Some('x'))]
    );
}

#[test]
fn ids_name_the_task() {
    // block-ids/boundary-mark-behind-task-with-child, boundary-caret-behind-task-mark
    let ids = |source: &str| {
        let note = parse(source).unwrap();
        let metadata = extract(&note, "a.md", &NoFiles).unwrap();
        let ids = metadata.block_ids.iter();
        let ids = ids.map(|it| {
            (
                it.id.to_string(),
                it.position.start.line,
                it.position.end.line,
            )
        });
        ids.collect::<Vec<_>>()
    };
    assert_eq!(ids("- [ ] a ^b\n  - [x] c\n"), [("b".into(), 0, 0)]);
    assert_eq!(ids("- a\n- [ ] ^b\n"), [("b".into(), 1, 1)]);
    assert_eq!(
        ids("- [x] a\n  ^b\n- [ ] c\n\n^d\n"),
        [("d".into(), 0, 2), ("b".into(), 0, 1)]
    );
}

#[test]
fn the_mark_has_a_place() {
    let source = "> 1. [é]  a\n";
    let note = parse(source).unwrap();
    let mark = note.walk().find(|id| note.kind(*id) == Kind::TaskMark);
    assert_eq!(note.span(mark.unwrap()), 6..8);
    let text = note.walk().last().unwrap();
    assert_eq!(note.span(text), 10..12);
}
