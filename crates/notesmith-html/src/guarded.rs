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
//! At a `]` whose `[` begins a footnote, comrak goes through all nodes between the two and collects
//! their text. That is quadratic for footnotes in one another, such as `^[^[^[a]]]`, and nothing
//! else in comrak's handling of brackets is. So a note where this could take long gets no
//! footnotes, either.
//!
//! What counts are footnotes that are not closed by the next `]`, or may not be, because of another
//! bracket, code or HTML in between. Any number of ordinary ones is fine, and so are as many
//! negated classes of regular expressions, `[^\s]`, and escaped brackets, `[\[12\]](url)`. It takes
//! hundreds of the others in some 100 KB without an empty line.

use comrak::{Options, markdown_to_html};
use std::thread;

/// So many levels need no thread of their own.
const LEVELS_ON_ANY_STACK: usize = 500;

/// Measured: about 205 in release and 430 in debug builds.
const STACK_BYTES_PER_LEVEL: usize = 1024;

/// For everything but the recursion.
const STACK_BYTES_BASE: usize = 512 * 1024;

/// How many bytes comrak may collect for the names of footnotes, by [`max_collected`]. It takes
/// about a quarter of a second for so many.
const MAX_COLLECTED: usize = 50_000_000;

/// A longer note may have more collected, so many times its length. This is still linear.
const MAX_COLLECTED_PER_BYTE: usize = 50;

/// Longer names of footnotes are not looked at to the end, or that would be quadratic, too.
const MAX_PLAIN_NAME: usize = 1000;

/// Like [`markdown_to_html`] with footnotes, for any note.
pub(crate) fn render(markdown: &str, mut options: Options<'_>) -> String {
    options.extension.footnotes = may_have_footnotes(markdown) && may_resolve_footnotes(markdown);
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
    render_on_stack(markdown, options, stack)
}

/// Renders on a thread with a stack of so many bytes, or without footnotes if there is none.
fn render_on_stack(markdown: &str, mut options: Options<'_>, stack: usize) -> String {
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

/// Whether comrak resolves the footnotes of the note in linear time.
fn may_resolve_footnotes(markdown: &str) -> bool {
    let limit = MAX_COLLECTED.max(markdown.len().saturating_mul(MAX_COLLECTED_PER_BYTE));
    max_collected(markdown) <= limit
}

/// An upper bound for the bytes that comrak collects at the `]` of footnotes, not counting plain
/// names, which are collected once each.
///
/// No paragraph goes on behind an empty line, so for each `[` it is at most the text up to the last
/// `]` before one. Brackets are not paired up here: a `]` may be in code, and then does not close
/// anything.
fn max_collected(markdown: &str) -> usize {
    let mut total = 0usize;
    let mut start = 0;
    let mut end = 0;
    for line in markdown.split_inclusive('\n') {
        end += line.len();
        if line.trim_matches([' ', '\t', '\r', '\n']).is_empty() {
            total = total.saturating_add(max_collected_in(&markdown[start..end]));
            start = end;
        }
    }
    total.saturating_add(max_collected_in(&markdown[start..]))
}

/// [`max_collected`] for lines without an empty one in between.
fn max_collected_in(lines: &str) -> usize {
    let Some(last_close) = lines.rfind(']') else {
        return 0;
    };
    let lines = &lines[..=last_close];
    lines
        .match_indices('[')
        .map(|(index, _)| &lines[index + 1..])
        .filter(|rest| rest.starts_with(['^', '&']) || rest.starts_with(r"\^"))
        .filter(|rest| !begins_with_plain_name(rest))
        .fold(0, |total, rest| total.saturating_add(rest.len()))
}

/// Whether the `[` before `rest` is certainly closed by the next `]`, if comrak takes it for a
/// bracket at all. Only another bracket, code, an autolink or HTML could prevent that.
fn begins_with_plain_name(rest: &str) -> bool {
    let mut bytes = rest.bytes().take(MAX_PLAIN_NAME).peekable();
    while let Some(byte) = bytes.next() {
        match byte {
            b']' => return true,
            b'[' | b'`' => return false,
            b'<' if bytes
                .peek()
                .is_some_and(|next| next.is_ascii_alphabetic() || b"/!?".contains(next)) =>
            {
                return false;
            }
            // Whatever is behind it is text, or as harmless as it would be alone.
            b'\\' => {
                bytes.next();
            }
            _ => {}
        }
    }
    false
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
    use super::*;
    use comrak::{Arena, nodes::AstNode, parse_document};

    fn options() -> Options<'static> {
        let mut options = Options::default();
        options.extension.strikethrough = true;
        options.extension.table = true;
        options.extension.footnotes = true;
        options
    }

    const FOOTNOTE: &str = "\n\nSee[^1].\n\n[^1]: note\n";

    /// Long notes, without an empty line, that have a `[^` or `[\` hundreds of times.
    #[test]
    fn footnotes_of_long_ordinary_notes_are_resolved() {
        let words = "Some words, as long as they are in a real note. ".repeat(4);
        let row = format!("| {words} [\\[12\\]](https://example.com/page#cite_note-12) |\n");
        let regex = r#"  {"name": "word", "description": "One word of the line", "pattern": "[^\\s\"']+"},"#;
        let other_regexes =
            r#"  "[^<>&]+ [^\\]]* [^\\[\\]]+ [^a-z]", "a pattern that is somewhat longer","#;
        for note in [
            format!("| a |\n| --- |\n{}", row.repeat(1_000)),
            format!(
                "> [!info]\n{}",
                format!("> {words} [\\[12\\]](u)\n").repeat(1_000)
            ),
            r"- where $[\alpha_1, \beta_1]$ is an interval, and so is $[\gamma, \delta]$"
                .repeat(1_000)
                + "\n",
            format!("```json\n{}```\n", format!("{regex}\n").repeat(1_000)),
            format!(
                "```json\n{}```\n",
                format!("{other_regexes}\n").repeat(1_000)
            ),
            format!("- {words}[^smith-2020], [&amp; Sons], [^a\\]b], [^1]\n").repeat(1_000),
            // Of a kind that counts, but only a few in a very long note.
            format!(
                "```\n{}{}```\n",
                "[^`]\n".repeat(30),
                format!("{words}\n").repeat(20_000) + "]\n"
            ),
        ] {
            let brackets = note.matches("[^").count() + note.matches(r"[\").count();
            assert!(note.len() * brackets > MAX_COLLECTED);
            let html = render(&(note + FOOTNOTE), options());
            assert!(html.contains("See<sup"));
        }
    }

    #[test]
    fn footnotes_in_one_another_are_counted() {
        let nested = |open: &str, count| open.repeat(count) + "x" + &"]".repeat(count);
        assert!(may_resolve_footnotes(&nested("^[", 1_000)));
        // The `]` in code, in HTML and behind a backslash close nothing.
        for open in [
            "^[",
            r"[\^",
            "[&Hat;",
            "[^`]`",
            "[^<a b=']'>",
            "[^<!--]-->",
            "[^<?]?>",
            r"[^\]",
        ] {
            assert!(!may_resolve_footnotes(&nested(open, 20_000)), "{open}");
        }
        // Every paragraph is on its own, and nothing is collected without a `]`.
        assert!(may_resolve_footnotes(&"[^ [^ a ]]\n\n".repeat(100_000)));
        assert_eq!(max_collected(&"^[".repeat(100_000)), 0);
    }

    #[test]
    fn plain_names() {
        for rest in [
            "^1]", r"^\s]", r"^\]]", r"^\[a\]]", r"^\\]", "^<>]", "^a < b]", "&amp;]", "^a\rb]",
            "^a\nb]",
        ] {
            assert!(begins_with_plain_name(rest), "{rest:?}");
        }
        let long = "^".to_string() + &"a".repeat(MAX_PLAIN_NAME) + "]";
        for rest in [
            "^",
            r"^\]",
            "^[a]",
            "^`]`",
            "^<a b=']'>]",
            "^</a>]",
            "^<!]>]",
            "^<?]?>]",
            &long,
        ] {
            assert!(!begins_with_plain_name(rest), "{rest:?}");
        }
    }

    #[test]
    fn no_note_has_more_levels_than_its_markers_allow() {
        fn depth<'a>(node: &'a AstNode<'a>) -> usize {
            1 + node.children().map(depth).max().unwrap_or(0)
        }
        let nested = |open: &str, close: &str| format!("{}x{}", open.repeat(50), close.repeat(50));
        for (note, at_least) in [
            (nested("> ", ""), 50),
            (nested("- ", ""), 100),
            (nested("+ ", ""), 100),
            (nested("* ", ""), 100),
            (nested("1. ", ""), 100),
            (nested("1) ", ""), 100),
            (nested("*a **b ", " b** a*"), 100),
            (nested("_a __b ", " b__ a_"), 100),
            (nested("~a ~~b ", " b~~ a~"), 100),
            (nested("![a ", "][r]") + "\n\n[r]: u\n", 50),
            (nested("[^a]: ", "") + "\n\n[^a]", 50),
            ("| a |\n| --- |\n| *a* |\n".to_string(), 5),
        ] {
            let arena = Arena::new();
            let levels = depth(parse_document(&arena, &note, &options()));
            assert!(levels > at_least, "{levels} levels in {note}");
            assert!(levels <= max_levels(&note), "{levels} levels in {note}");
        }
    }

    #[test]
    fn a_note_is_rendered_without_footnotes_if_there_is_no_memory_for_the_stack() {
        let note = format!("*a*{FOOTNOTE}");
        let html = render_on_stack(&note, options(), 1 << (usize::BITS - 2));
        assert!(html.starts_with("<p><em>a</em></p>\n<p>See"), "{html}");
        assert!(!html.contains("<sup"), "{html}");
        let html = render_on_stack(&note, options(), STACK_BYTES_BASE);
        assert!(html.contains("<sup"), "{html}");
    }
}
