//! Calls comrak so that no note can overflow the stack.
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

use comrak::{Options, markdown_to_html};
use std::thread;

/// So many levels need no thread of their own.
const LEVELS_ON_ANY_STACK: usize = 500;

/// Measured: about 205 in release and 430 in debug builds.
const STACK_BYTES_PER_LEVEL: usize = 1024;

/// For everything but the recursion.
const STACK_BYTES_BASE: usize = 512 * 1024;

/// Like [`markdown_to_html`] with footnotes, for a note with any nesting.
pub(crate) fn render(markdown: &str, mut options: Options<'_>) -> String {
    options.extension.footnotes = may_have_footnotes(markdown);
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
