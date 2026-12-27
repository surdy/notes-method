//! Marks the checkboxes of a rendered note with the task that each of them is.
//!
//! Neither the text of a box nor its place tells which line it comes from: other lines can have the
//! same text and be in a comment, in code or in HTML. So the note is rendered a second time, with a
//! word that nobody can guess in the line, between `- [ ] ` and its text. Where it comes out directly
//! behind a checkbox, that box was made from this line.
//!
//! The page is the first rendering, without the words. It gets the marks only if the second one is
//! the same but for the words and the white space around them, so that each place in one is known in
//! the other.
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
/// The tag of a checkbox as comrak and `convert_extended_tasks` write it.
static BOX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^<input type="checkbox" (?:checked="" )?disabled=""(?: /| data-task="[^"]{1,20}"|)>"#,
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

impl TaskWords {
    pub(crate) fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// `html` with the marks, which come from the same note `with_words`.
    pub(crate) fn mark_boxes(self, html: String, with_words: Option<&str>) -> HtmlWithTasks {
        let html = match with_words.and_then(|with_words| self.places(&html, with_words)) {
            Some(places) => self.insert_marks(&html, &places),
            None => html,
        };
        HtmlWithTasks {
            html,
            key: self.word,
        }
    }

    /// Where in `html` the tags of tasks begin, and the number of the task. `None` if the two texts
    /// differ. Goes through both texts once.
    fn places(&self, html: &str, with_words: &str) -> Option<Vec<(usize, usize)>> {
        let mut places = Vec::new();
        let mut inputs = html.match_indices("<input").map(|(at, _)| at).peekable();
        let mut parts = with_words.split(self.word.as_str());
        let mut part = parts.next()?;
        let mut at = 0;
        for next in parts {
            let part_before = part.trim_end();
            at += html[at..]
                .strip_prefix(part_before)
                .map(|_| part_before.len())?;
            // The last box in front of this word. No other word can belong to it.
            let mut input = None;
            while let Some(start) = inputs.next_if(|&start| start < at) {
                input = Some(start);
            }
            let (index, rest) = next.split_once('e')?;
            let index = index.parse().ok()?;
            if let Some(start) = input.filter(|&start| ends_with_box(&html[start..at])) {
                places.push((start, index));
            }
            at = html.len() - html[at..].trim_start().len();
            part = rest.trim_start();
        }
        (&html[at..] == part).then_some(places)
    }

    fn insert_marks(&self, html: &str, places: &[(usize, usize)]) -> String {
        let mut out = String::with_capacity(html.len() + 100 * places.len());
        let mut done = 0;
        for &(start, index) in places {
            let Some(mark) = self.marks.get(index) else {
                continue;
            };
            let end = start + "<input".len();
            out.push_str(&html[done..end]);
            out.push_str(&format!(r#" {TASK_ATTRIBUTE}="{} {mark}""#, self.word));
            done = end;
        }
        out.push_str(&html[done..]);
        out
    }
}

/// Whether the checkbox at the start is all there is. In a list with empty lines a paragraph begins
/// behind it.
fn ends_with_box(html: &str) -> bool {
    BOX_RE
        .find(html)
        .is_some_and(|tag| matches!(html[tag.end()..].trim(), "" | "<p>"))
}

/// Letters and digits only, which mean nothing in Markdown and stay as they are in HTML.
fn random_word() -> String {
    let random = || RandomState::new().hash_one(0);
    format!("task{:016x}{:016x}n", random(), random())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: &str = r#"<input type="checkbox" disabled="" />"#;

    /// `with_words` has `@0 ` where the word of the first task is.
    fn marked(html: &str, with_words: &str) -> usize {
        let (_, words) = add_words("- [ ] a\n- [ ] b\n", |_| Some("mark".into()));
        let with_words = with_words
            .replace("@0", &format!("{}0e", words.word))
            .replace("@1", &format!("{}1e", words.word));
        let result = words.mark_boxes(html.to_string(), Some(&with_words));
        let marks = format!(r#" {TASK_ATTRIBUTE}="{} mark""#, result.key);
        assert_eq!(result.html.replace(&marks, ""), html);
        result.html.matches(&marks).count()
    }

    #[test]
    fn no_box_is_marked_if_the_texts_differ() {
        let html = format!("{BOX} a{BOX} b");
        assert_eq!(marked(&html, &format!("{BOX} @0 a{BOX}\n@1   b")), 2);
        for other in [
            format!("{BOX} @0 a{BOX} @1 c"),
            format!("{BOX} @0 a{BOX} @1 b!"),
            format!("{BOX} @0 a{BOX} @1 "),
            format!("{BOX} @0 a {BOX} @1 b"),
            format!("{BOX} @0 a @1 b"),
            format!("{BOX}{BOX} @0 a{BOX} @1 b"),
            "@0 @1".to_string(),
        ] {
            assert_eq!(marked(&html, &other), 0, "{other}");
        }
    }

    #[test]
    fn only_a_box_directly_in_front_is_marked() {
        for (html, count) in [
            (format!("{BOX} @0 a"), 1),
            (format!("{BOX} \n<p>@0 a"), 1),
            (format!("{BOX} x @0 a"), 0),
            (format!("{BOX} <p><p>@0 a"), 0),
            (format!("{BOX} @0 @1 a"), 1),
            (r#"<input type="checkbox"> @0 a"#.to_string(), 0),
        ] {
            let plain = html.replace("@0 ", "").replace("@1 ", "");
            assert_eq!(marked(&plain, &html), count, "{html}");
        }
    }
}
