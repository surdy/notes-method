//! Which checkboxes say that they are a task, and which one.

use notesmith_html::{
    HtmlWithTasks, TASK_ATTRIBUTE, render_to_html_opts, render_to_html_with_tasks,
};
use pretty_assertions::assert_eq;
use regex::Regex;
use std::path::Path;
use std::time::{Duration, Instant};

/// Half of them ordinary notes, half of them odd ones.
const RANDOM_NOTES: usize = 3_000;

/// Every line that looks like a task is one here. The mark is the line, as letters and digits.
fn render(markdown: &str) -> HtmlWithTasks {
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
    let HtmlWithTasks { html, key } = render(markdown);
    let input = Regex::new("<input[^>]*>").unwrap();
    let value = Regex::new(&format!(r#" {TASK_ATTRIBUTE}="{key} ([^"]*)""#)).unwrap();
    input
        .find_iter(&html)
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
                assert!(!render(&note).html.contains(TASK_ATTRIBUTE), "{note}");
            }
        }
    }
}

/// What the note has stays as it is, also where a browser would not decode an entity. The key is in
/// our own marks only.
#[test]
fn html_in_a_note_cannot_have_the_key() {
    for own in [
        r#"<input type="checkbox" data-toggle-task="fake"> a"#,
        r#"<b title='[[x" data-toggle-task="fake|y]]'>a</b>"#,
        r#"<style>p::before { content: "data-toggle-task"; }</style>"#,
        "<style>\n- [ ] data-toggle-task\n</style>",
        r#"<textarea>data-toggle-task</textarea><b title="DATA-toggle-task">b</b>"#,
        "`data-toggle-task`",
    ] {
        for task in ["", "- [ ] real\n"] {
            let note = format!("{own}\n\n{task}");
            let HtmlWithTasks { html, key } = render(&note);
            let ours = format!(r#" {TASK_ATTRIBUTE}="{key} {}""#, mark("- [ ] real"));
            let count = usize::from(!task.is_empty());
            assert_eq!(html.matches(&ours).count(), count, "{html}");
            assert_eq!(html.matches(&key).count(), count, "{html}");
            assert_eq!(html.replace(&ours, ""), render_to_html_opts(&note, true));
        }
    }
    assert_ne!(render("a").key, render("a").key);
}

#[test]
fn only_lines_with_a_mark_have_one() {
    let HtmlWithTasks { html, key } =
        render_to_html_with_tasks("- [ ] a\n- [ ] b\n", true, |line| {
            line.ends_with('b').then(|| "yes".to_string())
        });
    assert_eq!(html.matches(TASK_ATTRIBUTE).count(), 1);
    assert!(html.contains(&format!(
        r#"<input {TASK_ATTRIBUTE}="{key} yes" type="checkbox" disabled="" /> b"#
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

/// The page without the marks, and how many there are.
fn without_marks(markdown: &str, hardbreaks: bool) -> (String, usize) {
    let HtmlWithTasks { html, key } =
        render_to_html_with_tasks(markdown, hardbreaks, |line| Some(mark(line)));
    let attribute = Regex::new(&format!(r#" {TASK_ATTRIBUTE}="{key} [^"]*""#)).unwrap();
    let count = attribute.find_iter(&html).count();
    (attribute.replace_all(&html, "").into_owned(), count)
}

#[test]
fn white_space_behind_a_box_stays() {
    for note in [
        "- [/] &nbsp;&nbsp;&nbsp;Text\n",
        "- [ ] &nbsp;&nbsp;&nbsp;Text\n",
        "- [/]   Text\n",
        "- [ ]   Text\n",
        "- [/] \u{a0}\u{3000}Text\n",
        "- [x]\tText\n- [ ] \tText\n",
    ] {
        let expected = (render_to_html_opts(note, true), 1);
        assert_eq!(without_marks(note, true), expected, "{note}");
    }
}

/// Pieces of a note put together at random. The text of each task is there only once, so that it
/// tells which line a box is from.
struct RandomNotes(u64);

impl RandomNotes {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % limit
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }

    fn note(&mut self, odd: bool) -> String {
        let mut note = String::new();
        for line in 0..1 + self.below(8) {
            if odd {
                note += self.pick(&["", "", "", "  ", "    ", "> ", "\t", "1. ", "- "]);
            }
            if self.below(3) > 0 {
                note += "- [";
                note += self.pick(&[" ", " ", "x", "/", "-", "?", "\"", "&", "é"]);
                note += "] ";
                if odd {
                    note += self.pick(&[
                        "", "", " ", "  ", "&nbsp;", "\u{a0}", "\t", "`", "<b>", "#", "%%", "[",
                        "==",
                    ]);
                }
                note += self.pick(&["", "**bold** ", "[[a|b]] ", "`code` ", "_it_ "]);
                note += &format!("n{line}z");
            }
            if odd {
                note += self.pick(&[
                    "", "", " ", "  ", "%%", "`", "==", "]]", "-->", "\\", "|", ": x",
                ]);
            } else {
                note += self.pick(&["", "", " #tag", " text", " %%hidden%%"]);
            }
            note += self.pick(if odd {
                &[
                    "\n",
                    "\n",
                    "\n\n",
                    "\r\n",
                    "\r",
                    "\n---\n",
                    "\n<!--\n",
                    "\n-->\n",
                    "\n```\n",
                    "\n<div>\n",
                    "\n</div>\n\n",
                    "\n%%\n",
                ]
            } else {
                &[
                    "\n",
                    "\n",
                    "\n\n",
                    "\n\ntext\n\n",
                    "\n\n# Title\n\n",
                    "\n  - inner\n",
                ]
            });
        }
        note
    }
}

#[test]
fn random_notes_are_rendered_as_without_marks() {
    let id = Regex::new("n[0-9]z").unwrap();
    let mut random = RandomNotes(0x2545_f491_4f6c_dd1d);
    for round in 0..RANDOM_NOTES {
        let odd = round % 2 == 1;
        let note = random.note(odd);
        let (html, count) = without_marks(&note, true);
        let plain = render_to_html_opts(&note, true);
        assert_eq!(html, plain, "{note:?}");

        // A box with a mark stands in front of the text of its own line.
        let HtmlWithTasks { html, key } = render(&note);
        for part in html.split("<input").skip(1) {
            let Some(value) = part.strip_prefix(&format!(r#" {TASK_ATTRIBUTE}="{key} "#)) else {
                continue;
            };
            let (value, text) = value.split_once('"').unwrap();
            let own = id.find(value).unwrap().as_str();
            // A comment can hide the text, but not the box.
            if plain.contains(own) {
                assert_eq!(id.find(text).map(|it| it.as_str()), Some(own), "{note:?}");
            }
        }
        if !odd {
            // Each box, as none of them is written in HTML.
            assert_eq!(count, plain.matches("<input").count(), "{note:?}");
        }
    }
}

/// Each step goes over the text once, whether or not the tasks are shown.
#[test]
fn many_tasks_take_no_long_time() {
    let tasks = "- [ ] a\n".repeat(100_000);
    for (note, count) in [
        (tasks.clone(), 100_000),
        (format!("<div>\n{tasks}</div>\n"), 0),
        (
            format!("<div><input type=\"checkbox\" disabled=\"\" data-task=\"\n{tasks}</div>\n"),
            0,
        ),
    ] {
        let start = Instant::now();
        let plain = render_to_html_opts(&note, true);
        let once = start.elapsed();
        let start = Instant::now();
        let html = render(&note).html;
        let marked = start.elapsed();
        assert_eq!(html.matches(TASK_ATTRIBUTE).count(), count);
        assert!(html.len() >= plain.len());
        assert!(
            marked < once * 6 + Duration::from_secs(2),
            "{marked:?}, {once:?}"
        );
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
    let mut boxes = 0;
    for note in &notes {
        for hardbreaks in [true, false] {
            let plain = render_to_html_opts(note, hardbreaks);
            let (html, count) = without_marks(note, hardbreaks);
            assert_eq!(html, plain, "{note}");
            boxes += count;
        }
    }
    assert!(boxes > 50, "{boxes}");
}
