//! Calls comrak so that no note can overflow the stack or take minutes.
//!
//! # The stack
//!
//! comrak 0.36 parses and renders without recursion, except when it resolves footnotes:
//! `find_footnote_definitions`, `find_footnote_references` and `cleanup_footnote_definitions` in
//! its `parser/mod.rs` recurse over the whole tree, even in a note without footnotes. A stack
//! overflow cannot be caught and ends the process, so here
//!
//! - a note that has nothing like a footnote is parsed without that extension, which makes no
//!   difference to its HTML, and any other
//! - gets a thread with a stack for as many levels as it could possibly have, unless these are so
//!   few that every stack has room for them. The memory of a stack is used only as far as the
//!   recursion goes, so a bound that is far too high costs next to nothing.
//!
//! No note loses its formatting, whatever its size. If there is no memory for the thread, its
//! footnotes are not resolved.
//!
//! # The time
//!
//! At a `]` whose `[` begins a footnote, comrak collects all the text between the two. That is
//! quadratic for footnotes in one another, such as `^[^[^[a]]]`, and nothing else in comrak's
//! handling of brackets is. So a note where this could take long gets no footnotes, either. It
//! takes thousands of them in one another, or left open, in the same paragraph.

use comrak::{Options, markdown_to_html};
use std::thread;

/// So many levels need no thread of their own.
const LEVELS_ON_ANY_STACK: usize = 500;

/// Measured: about 205 in release and 430 in debug builds.
const STACK_BYTES_PER_LEVEL: usize = 1024;

/// For everything but the recursion.
const STACK_BYTES_BASE: usize = 512 * 1024;

/// How many bytes comrak may collect for the names of footnotes, by [`max_collected`]. It takes
/// about a quarter of a second for so many, and an ordinary note stays far below.
const MAX_COLLECTED: usize = 50_000_000;

/// Like [`markdown_to_html`] with footnotes, for any note.
pub(crate) fn render(markdown: &str, mut options: Options<'_>) -> String {
    options.extension.footnotes =
        may_have_footnotes(markdown) && max_collected(markdown) <= MAX_COLLECTED;
    if !options.extension.footnotes {
        return markdown_to_html(markdown, &options);
    }

    let levels = max_levels(markdown);
    if levels <= LEVELS_ON_ANY_STACK {
        return markdown_to_html(markdown, &options);
    }

    let stack = levels
        .saturating_mul(STACK_BYTES_PER_LEVEL)
        .saturating_add(STACK_BYTES_BASE);
    let rendered = thread::scope(|scope| {
        thread::Builder::new()
            .name("render-note".to_string())
            .stack_size(stack)
            .spawn_scoped(scope, || markdown_to_html(markdown, &options))
            .ok()
            .map(|thread| thread.join())
    });
    match rendered {
        Some(Ok(html)) => html,
        // A panic is for the caller, as if there were no thread.
        Some(Err(panic)) => std::panic::resume_unwind(panic),
        None => {
            options.extension.footnotes = false;
            markdown_to_html(markdown, &options)
        }
    }
}

/// Whether the footnote extension could change the HTML of the note.
///
/// comrak looks for `[^name]:` in the source, and for a `[` whose next node is text that begins
/// with `^`. That is `^` itself, or an escape or entity for it.
fn may_have_footnotes(markdown: &str) -> bool {
    markdown.contains("[^") || markdown.contains(r"[\^") || markdown.contains("[&")
}

/// An upper bound for the bytes that comrak collects at the `]` of footnotes.
///
/// It collects at most the paragraph for each `[`. For `[^name]` it is only the name, so these are
/// not counted, however many there are. Brackets are not paired up here: a `]` may be in code, and
/// then does not close anything.
fn max_collected(markdown: &str) -> usize {
    let mut total = 0usize;
    let mut paragraph = 0usize;
    let mut openers = 0usize;
    for line in markdown.split_inclusive('\n') {
        if line.trim_matches([' ', '\t', '\r', '\n']).is_empty() {
            total = total.saturating_add(openers.saturating_mul(paragraph));
            (paragraph, openers) = (0, 0);
            continue;
        }
        paragraph += line.len();
        openers += line
            .split('[')
            .skip(1)
            .filter(|rest| rest.starts_with(['^', '\\', '&']) && !is_plain_name(rest))
            .count();
    }
    total.saturating_add(openers.saturating_mul(paragraph))
}

/// Whether the `[` before `rest`, which goes up to the next `[`, is closed by the first `]`.
fn is_plain_name(rest: &str) -> bool {
    rest.find([']', '`', '\\', '<', '&', '\r'])
        .is_some_and(|end| rest.as_bytes()[end] == b']')
}

/// An upper bound for the depth of comrak's tree.
///
/// Every node that can contain others takes at least one of these characters for itself. A list
/// marker makes two, the list and the item. Only paragraphs, headings and the parts of tables do
/// without, and these cannot be in one another.
fn max_levels(markdown: &str) -> usize {
    const OTHERS: usize = 8;
    let markers: usize = markdown
        .bytes()
        .map(|byte| match byte {
            b'*' | b'-' | b'+' | b'.' | b')' => 2,
            b'>' | b'_' | b'~' | b'[' => 1,
            _ => 0,
        })
        .sum();
    markers + OTHERS
}

#[cfg(test)]
mod tests {
    use super::{MAX_COLLECTED, max_collected};

    #[test]
    fn many_ordinary_footnotes_are_resolved() {
        let references = "Some words[^smith-2020], more[^2]. ".repeat(20_000);
        let definitions = "[^2]: a [link](https://example.com) and `[^a]`\n".repeat(20_000);
        assert_eq!(max_collected(&references), 0);
        assert_eq!(max_collected(&definitions), 0);
        let regexes = "    s/[^\\/]*//; s/[^\"\\]//\n".repeat(400);
        assert!(max_collected(&regexes) <= MAX_COLLECTED);
    }

    #[test]
    fn footnotes_in_one_another_are_counted() {
        let nested = |levels| "^[".repeat(levels) + "x" + &"]".repeat(levels);
        assert!(max_collected(&nested(1_000)) <= MAX_COLLECTED);
        assert!(max_collected(&nested(10_000)) > MAX_COLLECTED);
        // comrak does not see the `]` in code.
        assert!(max_collected(&("[^`]`".repeat(10_000) + &"]".repeat(10_000))) > MAX_COLLECTED);
        // Every paragraph is on its own.
        assert!(max_collected(&"[^ [^ a ]]\n\n".repeat(100_000)) <= MAX_COLLECTED);
    }
}
