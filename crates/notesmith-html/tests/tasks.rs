//! Which checkboxes say that they are a task, and which one.

use notesmith_html::{TASK_ATTRIBUTE, render_to_html_opts, render_to_html_with_tasks};
use pretty_assertions::assert_eq;
use regex::Regex;
use std::path::Path;

/// Every line that looks like a task is one here. The mark is the line, as letters and digits.
fn render(markdown: &str) -> String {
    render_to_html_with_tasks(markdown, true, |line| Some(mark(line)))
}

fn mark(line: &str) -> String {
    let word = |c: char| match c {
        ' ' => '_',
        c if c.is_ascii_alphanumeric() => c,
        _ => '.',
    };
    line.chars().map(word).collect()
}

/// For each checkbox its mark, if it has one.
fn marks(markdown: &str) -> Vec<Option<String>> {
    let input = Regex::new("<input[^>]*>").unwrap();
    let value = Regex::new(&format!(r#" {TASK_ATTRIBUTE}="([^"]*)""#)).unwrap();
    input
        .find_iter(&render(markdown))
        .map(|tag| {
            value
                .captures(tag.as_str())
                .map(|found| found[1].to_string())
        })
        .collect()
}

fn some(line: &str) -> Option<String> {
    Some(mark(line))
}

#[test]
fn each_box_has_its_own_line() {
    let note = "- [ ] **Same**\n- [x] Same\n  - [-] in *it*\n- [?] ==a== [[b|c]]\n\n---\n\n- [ ] ![[d]]\r\n\n- [x] loose\n";
    assert_eq!(
        marks(note),
        [
            some("- [ ] **Same**"),
            some("- [x] Same"),
            some("  - [-] in *it*"),
            some("- [?] ==a== [[b|c]]"),
            some("- [ ] ![[d]]"),
            some("- [x] loose"),
        ]
    );
}

#[test]
fn a_box_is_not_taken_for_a_hidden_task_with_the_same_text() {
    let hidden = [
        "<!--\n- [ ] Same\n-->",
        "%%\n- [ ] Same\n%%",
        "text\n\n    - [ ] Same",
        "```\n- [ ] Same\n```",
        "<div>\n- [ ] Same\n</div>",
    ];
    let shown = [
        "* [ ] Same",
        "* [ ] Same %%not rendered%%",
        "1. [ ] Same",
        "> - [ ] Same",
        "<ul><li><input type=\"checkbox\"> Same</li><li>Other</li></ul>",
        "<ul><li><input type=\"checkbox\" disabled=\"\" />\nSame</li></ul>",
    ];
    for hidden in hidden {
        for shown in shown {
            for note in [
                format!("{shown}\n\n{hidden}\n"),
                format!("{hidden}\n\n{shown}\n"),
            ] {
                assert!(!render(&note).contains(TASK_ATTRIBUTE), "{note}");
            }
        }
    }
}

#[test]
fn html_in_a_note_cannot_have_the_mark() {
    for fake in [
        r#"<input type="checkbox" data-toggle-task="fake"> a"#,
        r#"<input type="checkbox" DATA-toggle-TASK=fake> a"#,
        r#"<b title='[[x" data-toggle-task="fake|y]]'>a</b>"#,
        r#"[[x" data-toggle-task="fake|y]]"#,
        r#"![[x" data-toggle-task="fake]]"#,
    ] {
        let html = render(&format!("{fake}\n\n- [ ] real\n"));
        assert_eq!(
            html.to_lowercase().matches(TASK_ATTRIBUTE).count(),
            1,
            "{html}"
        );
    }
    let html = render("`data-toggle-task`\n");
    assert_eq!(html, "<p><code>data-toggle&#45;task</code></p>\n");
}

#[test]
fn only_lines_with_a_mark_have_one() {
    let html = render_to_html_with_tasks("- [ ] a\n- [ ] b\n", true, |line| {
        line.ends_with('b').then(|| "yes".to_string())
    });
    assert_eq!(html.matches(TASK_ATTRIBUTE).count(), 1);
    assert!(html.contains(&format!(
        r#"<input {TASK_ATTRIBUTE}="yes" type="checkbox" disabled="" /> b"#
    )));
}

fn notes_below(folder: &Path, notes: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            notes_below(&path, notes);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            notes.extend(std::fs::read_to_string(&path).ok());
        }
    }
}

/// Nothing else of the page changes, and no note keeps a word that was put in.
#[test]
fn the_rest_is_rendered_as_without_marks() {
    let mut notes: Vec<String> = [
        "- [ ] ",
        "- [ ]  \n\na\n",
        "- [ ] %%a%%",
        "- [ ] %%a\n\nb%%\n- [ ]   %%c%%\n",
        "1. a\n- [ ] \n  b\n",
        "- [ ] \n- [ ] %%a%%\n- [ ]    b\n- [ ] _c_ `d`\n- [ ] <!-- e -->\n- [ ] # f\n",
        "- [ ] a | b\n  --- | ---\n  c | d\n",
        "- [ ] a\n  ===\n- [ ] [^1]\n\n[^1]: - [ ] b\n- [ ] c\n",
        "- [ ] [a]: b\n- [ ] ---\n- [ ] - [ ] c\n- [ ] > d\n",
        "- [ ] a %%b\n- [ ] c%% d\n==a\n- [ ] b==\n[[a\n- [ ] b]]\n",
        "> [!todo] a\n> - [ ] b\n>\n> c\n- [ ] d\n",
        "- [ ] a\r- [ ] b\r\n- [\t] c\n- [é] d\n",
    ]
    .map(String::from)
    .to_vec();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-fixtures");
    for vault in [
        "obsidian-sandbox",
        "obsidian-export-vault",
        "malformed-vault",
    ] {
        notes_below(&fixtures.join(vault), &mut notes);
    }
    let attribute = Regex::new(&format!(r#" {TASK_ATTRIBUTE}="[^"]*""#)).unwrap();
    let mut boxes = 0;
    for note in &notes {
        for hardbreaks in [true, false] {
            let html = render_to_html_with_tasks(note, hardbreaks, |line| Some(mark(line)));
            boxes += attribute.find_iter(&html).count();
            let without = attribute.replace_all(&html, "");
            assert_eq!(without, render_to_html_opts(note, hardbreaks), "{note}");
        }
    }
    assert!(boxes > 50, "{boxes}");
}
