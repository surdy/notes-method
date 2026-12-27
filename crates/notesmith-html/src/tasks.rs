//! Marks the checkboxes of a rendered note with the task that each of them is.
//!
//! Neither the text of a box nor its place tells which line it comes from: other lines can have the
//! same text and be in a comment, in code or in HTML. So a word that nobody can guess goes into the
//! line, between `- [ ] ` and its text. Where it comes out directly behind a checkbox, that box was
//! made from this line. It is taken out everywhere.
//!
//! HTML in the note can have the same attribute as our marks. But each of these begins with the word,
//! as a key, which the page is told apart from the HTML. So the rest of the note stays as it is.

use regex::Regex;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::LazyLock;

/// The attribute of a checkbox that is a task. It counts only if its value begins with the key.
pub const TASK_ATTRIBUTE: &str = "data-toggle-task";

static TASK_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*- \[.\] ").expect("valid task line regex"));
/// A checkbox as comrak and `convert_extended_tasks` write it, at the end. In a list with empty lines a
/// paragraph begins behind it.
static BOX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^<input type="checkbox" (?:checked="" )?disabled=""(?: /| data-task="[^"]*"|)>\s*(?:<p>)?$"#,
    )
    .expect("valid checkbox regex")
});

/// HTML in which the checkboxes of tasks are marked.
pub struct HtmlWithTasks {
    pub html: String,
    /// A new one each time, so that no note can know it.
    pub key: String,
}

/// The words in the lines of a note, and what they stand for.
pub(crate) struct TaskWords {
    word: String,
    marks: Vec<String>,
}

/// Puts a word into every line for which `mark` has a value for [`TASK_ATTRIBUTE`].
pub(crate) fn add_words(
    markdown: &str,
    mark: impl Fn(&str) -> Option<String>,
) -> (String, TaskWords) {
    let mut words = TaskWords {
        word: random_word(),
        marks: Vec::new(),
    };
    let mut marked = String::with_capacity(markdown.len());
    for line in markdown.split_inclusive('\n') {
        let raw = line.trim_end_matches(['\r', '\n']);
        let value = TASK_LINE_RE
            .find(raw)
            .and_then(|start| Some((start.end(), mark(raw)?)));
        if let Some((end, value)) = value {
            marked.push_str(&line[..end]);
            marked.push_str(&format!("{}{}e ", words.word, words.marks.len()));
            marked.push_str(&line[end..]);
            words.marks.push(value);
        } else {
            marked.push_str(line);
        }
    }
    (marked, words)
}

/// Takes the words out of the HTML again, and marks the boxes in front of them.
pub(crate) fn words_to_marks(html: &str, words: TaskWords) -> HtmlWithTasks {
    let mut parts = html.split(words.word.as_str());
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (index, rest) = part.split_once('e').unwrap_or(("", part));
        let mark = index
            .parse()
            .ok()
            .and_then(|index: usize| words.marks.get(index));
        let input = out
            .rfind("<input")
            .filter(|&at| BOX_RE.is_match(&out[at..]));
        if let (Some(mark), Some(at)) = (mark, input) {
            out.insert_str(
                at + "<input".len(),
                &format!(r#" {TASK_ATTRIBUTE}="{} {mark}""#, words.word),
            );
        }
        out.push_str(rest.strip_prefix(' ').unwrap_or(rest));
    }
    HtmlWithTasks {
        html: out,
        key: words.word,
    }
}

/// Letters and digits only, which mean nothing in Markdown and stay as they are in HTML.
fn random_word() -> String {
    let random = || RandomState::new().hash_one(0);
    format!("task{:016x}{:016x}n", random(), random())
}
