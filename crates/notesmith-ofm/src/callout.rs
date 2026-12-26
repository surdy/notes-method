//! The mark that makes a quote a callout, `[!kind|metadata]`, and what its kind stands for.

use crate::chars::is_white_space;
use crate::footnote::lower_case;
use crate::source::Steps;
use crate::tree::{Fold, Refusal};
use std::ops::Range;

/// The mark, by places in its line.
pub(crate) struct Mark {
    pub(crate) kind: Range<usize>,
    pub(crate) metadata: Option<Range<usize>>,
    pub(crate) fold: Fold,
    /// Where the title starts, which can be the end of the line.
    pub(crate) title: usize,
}

/// The mark that the first line of a quote starts with. Nothing can be before it, not even a space, by
/// `callouts/boundary-spaces-before-bracket`.
///
/// Its kind can be anything up to the first `]`, also a space, but not nothing, by `callouts/malformed-no-type`. Nothing is read in it, not even
/// an escape. Right after that there can be a `+`
/// or a `-`. Then the line has to end, or have white space, also U+00A0, of which one character is not part of the title, by
/// `callouts/malformed-title-touching` and by captures that are not in the corpus yet. A title of nothing but white space is none.
pub(crate) fn opening(line: &str, steps: &mut Steps) -> Option<Mark> {
    let inside = line.strip_prefix("[!")?;
    let length = inside.find(']');
    steps.add(length.unwrap_or(inside.len()) + 4);
    let inside = inside.get(..length?).filter(|it| !it.is_empty())?;
    let after = line.get(inside.len() + 3..)?;
    let (fold, after) = match after.as_bytes().first() {
        Some(b'+') => (Fold::Open, after.get(1..)?),
        Some(b'-') => (Fold::Closed, after.get(1..)?),
        _ => (Fold::None, after),
    };
    let title = match after.strip_prefix(is_white_space) {
        None if !after.is_empty() => return None,
        title => title.unwrap_or_default(),
    };
    let text = title.trim_start_matches(is_white_space);
    steps.add(title.len() - text.len());
    let title = if text.is_empty() { "" } else { title };
    // The first `|` ends the kind, by `callouts/boundary-metadata`.
    let bar = inside.find('|');
    let kind = 2..2 + bar.unwrap_or(inside.len());
    let metadata = bar.map(|bar| 3 + bar..2 + inside.len());
    Some(Mark {
        kind: trimmed(line, kind),
        metadata: metadata.map(|metadata| trimmed(line, metadata)),
        fold,
        title: line.len() - title.len(),
    })
}

/// Without the white space around it. Of nothing but white space it is the end.
fn trimmed(line: &str, place: Range<usize>) -> Range<usize> {
    let text = line.get(place.clone()).unwrap_or_default();
    let start = place.end - text.trim_start_matches(is_white_space).len();
    let end = place.start + text.trim_end_matches(is_white_space).len();
    start..end.max(start)
}

/// What the page calls a kind: in lower case and with one `-` for all white space between two words, by
/// `callouts/boundary-type-with-space` and by captures that are not in the corpus yet.
pub(crate) fn name(kind: &str) -> Result<String, Refusal> {
    // At the end of a word a sigma is another letter, by such a capture. Only the function of `str` knows where words end, and
    // it aborts without enough memory. So that is asked for here: the text, and its copy when it grows, which is twice as long.
    let kind = if kind.contains('Σ') {
        let mut room = String::new();
        let is_there = room.try_reserve_exact(3 * kind.len());
        is_there.map_err(|_| Refusal::OutOfMemory)?;
        // Otherwise the compiler may leave it out, as nothing is done with it.
        drop(std::hint::black_box(room));
        kind.to_lowercase().into()
    } else {
        lower_case(kind)?
    };
    let mut name = String::new();
    let room = name.try_reserve_exact(kind.len());
    room.map_err(|_| Refusal::OutOfMemory)?;
    let mut is_between = false;
    name.extend(kind.chars().filter_map(|it| {
        let is_first = !std::mem::replace(&mut is_between, is_white_space(it));
        match is_white_space(it) {
            true => is_first.then_some('-'),
            false => Some(it),
        }
    }));
    Ok(name)
}

/// The title of a callout that has none: its name with a space for each `-`, and with a capital letter, by
/// `callouts/boundary-box-own-type-with-dash`. JavaScript changes the first half of a character that has two, which is nothing.
pub(crate) fn title(name: &str) -> impl Iterator<Item = char> + '_ {
    let mut rest = name.chars();
    let first = rest.next();
    let is_whole = first.is_some_and(|it| it.len_utf16() == 1);
    let capital = first.filter(|_| is_whole).map(char::to_uppercase);
    let first = first.filter(|_| !is_whole);
    let all = capital.into_iter().flatten().chain(first).chain(rest);
    all.map(|it| if it == '-' { ' ' } else { it })
}

/// The name of the icon that a kind has, and its shapes. They are Lucide's, see `THIRD-PARTY.md`, and here because Obsidian's
/// page has them. By `callouts/boundary-type-…`.
pub(crate) fn icon(name: &str) -> (&'static str, &'static str) {
    match name {
        "info" => (
            "info",
            concat!(
                r#"<circle cx="12" cy="12" r="10"></circle>"#,
                r#"<path d="M12 16v-4"></path>"#,
                r#"<path d="M12 8h.01"></path>"#,
            ),
        ),
        "todo" => (
            "check-circle-2",
            concat!(
                r#"<circle cx="12" cy="12" r="10"></circle>"#,
                r#"<path d="m9 12 2 2 4-4"></path>"#,
            ),
        ),
        "warning" | "caution" | "attention" => (
            "alert-triangle",
            concat!(
                r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"></path>"#,
                r#"<path d="M12 9v4"></path>"#,
                r#"<path d="M12 17h.01"></path>"#,
            ),
        ),
        "tip" | "hint" | "important" => (
            "flame",
            r#"<path d="M12 3q1 4 4 6.5t3 5.5a1 1 0 0 1-14 0 5 5 0 0 1 1-3 1 1 0 0 0 5 0c0-2-1.5-3-1.5-5q0-2 2.5-4"></path>"#,
        ),
        "quote" | "cite" => (
            "quote",
            concat!(
                r#"<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"></path>"#,
                r#"<path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"></path>"#,
            ),
        ),
        "abstract" | "summary" | "tldr" => (
            "clipboard-list",
            concat!(
                r#"<rect x="8" y="2" width="8" height="4" rx="1" ry="1"></rect>"#,
                r#"<path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"></path>"#,
                r#"<path d="M12 11h4"></path>"#,
                r#"<path d="M12 16h4"></path>"#,
                r#"<path d="M8 11h.01"></path>"#,
                r#"<path d="M8 16h.01"></path>"#,
            ),
        ),
        "success" | "check" | "done" => ("check", r#"<path d="M20 6 9 17l-5-5"></path>"#),
        "question" | "help" | "faq" => (
            "help-circle",
            concat!(
                r#"<circle cx="12" cy="12" r="10"></circle>"#,
                r#"<path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"></path>"#,
                r#"<path d="M12 17h.01"></path>"#,
            ),
        ),
        "failure" | "fail" | "missing" => (
            "x",
            concat!(
                r#"<path d="M18 6 6 18"></path>"#,
                r#"<path d="m6 6 12 12"></path>"#,
            ),
        ),
        "danger" | "error" => (
            "zap",
            r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"></path>"#,
        ),
        "bug" => (
            "bug",
            concat!(
                r#"<path d="M12 20v-9"></path>"#,
                r#"<path d="M14 7a4 4 0 0 1 4 4v3a6 6 0 0 1-12 0v-3a4 4 0 0 1 4-4z"></path>"#,
                r#"<path d="M14.12 3.88 16 2"></path>"#,
                r#"<path d="M21 21a4 4 0 0 0-3.81-4"></path>"#,
                r#"<path d="M21 5a4 4 0 0 1-3.55 3.97"></path>"#,
                r#"<path d="M22 13h-4"></path>"#,
                r#"<path d="M3 21a4 4 0 0 1 3.81-4"></path>"#,
                r#"<path d="M3 5a4 4 0 0 0 3.55 3.97"></path>"#,
                r#"<path d="M6 13H2"></path>"#,
                r#"<path d="m8 2 1.88 1.88"></path>"#,
                r#"<path d="M9 7.13V6a3 3 0 1 1 6 0v1.13"></path>"#,
            ),
        ),
        "example" => (
            "list",
            concat!(
                r#"<path d="M3 5h.01"></path>"#,
                r#"<path d="M3 12h.01"></path>"#,
                r#"<path d="M3 19h.01"></path>"#,
                r#"<path d="M8 5h13"></path>"#,
                r#"<path d="M8 12h13"></path>"#,
                r#"<path d="M8 19h13"></path>"#,
            ),
        ),
        _ => (
            "pencil",
            concat!(
                r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"></path>"#,
                r#"<path d="m15 5 4 4"></path>"#,
            ),
        ),
    }
}
