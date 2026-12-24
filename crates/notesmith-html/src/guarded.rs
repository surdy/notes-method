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
//! What counts are footnotes in one another, and those that hold code, HTML or a link, because these
//! can hide the `]` that ends them. Any number of others is fine, and so are as many negated classes
//! of regular expressions, `[^\s]`, and escaped brackets, `[\[12\]](url)`. It takes hundreds of the
//! first kind in some 100 KB without an empty line, or more than ten in a note of several MB.

use comrak::{Options, markdown_to_html};
use std::thread;

/// So many levels need no thread of their own.
const LEVELS_ON_ANY_STACK: usize = 500;

/// Measured: about 205 in release and 430 in debug builds.
const STACK_BYTES_PER_LEVEL: usize = 1024;

/// For everything but the recursion.
const STACK_BYTES_BASE: usize = 512 * 1024;

/// How much of [`max_work`] comrak may have with the names of footnotes in any note: at most
/// about a second in a release build.
const MAX_WORK: usize = 16_000_000 * WORK_PER_NODE;

/// A longer note may take so many times the work of going through all its nodes once. This is still
/// linear, but up to about 13 s more for 10 MB.
const MAX_ROUNDS: usize = 10;

/// Going to a node takes some 60 ns in a large tree, in which more bytes than this can be copied.
const WORK_PER_NODE: usize = 64;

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
    let (work, once) = max_work(markdown);
    work <= MAX_WORK.max(once.saturating_mul(MAX_ROUNDS))
}

/// Upper bounds for the work that comrak has at the `]` of footnotes, and for going through the
/// whole note once.
///
/// The work is the number of bytes, and [`WORK_PER_NODE`] for each node.
fn max_work(markdown: &str) -> (usize, usize) {
    let mut work = 0usize;
    let mut once = 0;
    let mut start = 0;
    let mut end = 0;
    for line in markdown.split_inclusive('\n') {
        end += line.len();
        let is_empty = line.trim_matches([' ', '\t', '\r', '\n']).is_empty();
        if is_empty || end == markdown.len() {
            let (lines_work, lines_once) = max_work_in(&markdown.as_bytes()[start..end]);
            work = work.saturating_add(lines_work);
            once += lines_once;
            start = end;
        }
    }
    (work, once)
}

/// [`max_work`] for lines without an empty one in between, which no paragraph goes beyond.
///
/// The work for a footnote is what is between its brackets. These are paired up here. Where code,
/// HTML or the target of a link could hide a bracket from comrak, all open footnotes might end at
/// any `]`, so they count up to the last one.
fn max_work_in(lines: &[u8]) -> (usize, usize) {
    let last_close = lines.iter().rposition(|&byte| byte == b']');
    let mut work = 0usize;
    // The work for going through everything before the current byte once.
    let mut once = 0;
    let mut once_at_last_close = 0;
    // The brackets that are open: the value of `once` there, if it begins a footnote.
    let mut open: Vec<Option<usize>> = Vec::new();
    // Where the footnotes begin that end nobody knows where: how many, and the sum of `once`.
    let (mut unknown, mut unknown_begin) = (0usize, 0usize);
    let mut is_escaped = false;
    for (index, &byte) in lines.iter().enumerate() {
        let behind = &lines[index + 1..];
        let mut hides_brackets = false;
        match byte {
            b'[' if !is_escaped && Some(index) < last_close => {
                open.push(begins_footnote(behind).then_some(once));
            }
            b']' if !is_escaped => {
                if let Some(Some(begin)) = open.pop() {
                    work = work.saturating_add(once - begin);
                }
                hides_brackets = behind.starts_with(b"(");
            }
            // A backslash does not escape the end of code.
            b'`' => hides_brackets = true,
            b'<' => hides_brackets = !is_escaped && may_begin_html(behind),
            _ => {}
        }
        if Some(index) == last_close {
            once_at_last_close = once;
        }
        if hides_brackets {
            for begin in open.drain(..).flatten() {
                unknown += 1;
                unknown_begin = unknown_begin.saturating_add(begin);
            }
        }
        is_escaped = byte == b'\\' && !is_escaped;
        let before = index.checked_sub(1).map(|before| lines[before]);
        once += 1 + max_nodes(before, byte) * WORK_PER_NODE;
    }
    let unknown_work = unknown
        .saturating_mul(once_at_last_close)
        .saturating_sub(unknown_begin);
    (work.saturating_add(unknown_work), once)
}

/// Whether comrak could take a `[` before these bytes for the beginning of a footnote.
fn begins_footnote(behind: &[u8]) -> bool {
    behind.starts_with(b"^") || behind.starts_with(b"&") || behind.starts_with(br"\^")
}

/// Whether a `<` before these bytes could begin HTML or an autolink.
fn may_begin_html(behind: &[u8]) -> bool {
    behind
        .first()
        .is_some_and(|next| next.is_ascii_alphabetic() || b"/!?".contains(next))
}

/// How many nodes comrak makes at most because of this byte: one for it and one for text behind it.
fn max_nodes(before: Option<u8>, byte: u8) -> usize {
    match byte {
        b'\n' | b'\r' | b'_' | b'*' | b'"' | b'`' | b'\\' | b'&' | b'<' | b'[' | b']' | b'!'
        | b'$' | b'~' => 2,
        // These are part of a text that has begun.
        b'.' | b'-' | b':' | b'\'' if !before.is_some_and(|byte| byte.is_ascii_alphanumeric()) => 2,
        _ => 0,
    }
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
            assert!(note.len() * brackets > 50_000_000);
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
        assert_eq!(max_work(&"^[".repeat(100_000)).0, 0);
    }

    /// Few footnotes around so many nodes take as long as many around a long text.
    #[test]
    fn nodes_are_counted() {
        let around = |lines| "[^a".repeat(100) + &"a\n".repeat(lines) + &"]".repeat(100);
        assert!(may_resolve_footnotes(&around(10_000)));
        assert!(!may_resolve_footnotes(&around(100_000)));
        assert!(!may_resolve_footnotes(&around(1_000_000)));
        assert!(may_resolve_footnotes(&around(1_000_000).replace('\n', "b")));
    }

    /// Nothing closes these, so they must not make up for others that are closed.
    #[test]
    fn footnotes_behind_the_last_bracket_change_nothing() {
        let closed = "[^`a`".repeat(1_000) + &"]".repeat(1_000);
        let (work, once) = max_work(&closed);
        assert!(work > 100 * once);
        let open_behind = closed + &"[^`x`".repeat(1_000);
        assert_eq!(max_work(&open_behind).0, work);
    }

    #[test]
    fn footnotes_around_much_code_are_counted_once() {
        let (work, once) = max_work(&format!("[^{}]", "`a` ".repeat(1_000)));
        assert!(work > once / 2 && work <= once, "{work} of {once}");
    }

    /// The rest of the paragraph is only counted if the footnote may end behind it.
    #[test]
    fn footnotes_end_at_their_bracket() {
        let may_go_on = |rest: &str| {
            let (work, once) = max_work(&format!("[{rest}{} ]", " word".repeat(1_000)));
            work > once / 2
        };
        for rest in [
            "^1]",
            r"^\s]",
            r"^\]]",
            r"^\[a\]]",
            r"^\\]",
            "^<>]",
            "^a < b]",
            r"^\<a]",
            "&amp;]",
            "^a\rb]",
            "^a\nb]",
            "^[a]]",
            "^a[b][c]]",
            r"^\\[\\]]",
            "a]",
            r"a\[^b",
            r"\]",
            "^1](",
        ] {
            assert!(!may_go_on(rest), "{rest:?}");
        }
        for rest in [
            "^",
            "^[a]",
            r"^\]",
            r"\^",
            "&",
            "^`]`]",
            r"^\`]",
            "^<a b=']'>]",
            "^</a>]",
            "^<!]>]",
            "^<?]?>]",
            "^[a](])]",
            "a[^b",
        ] {
            assert!(may_go_on(rest), "{rest:?}");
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
