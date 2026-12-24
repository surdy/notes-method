//! Notes nested so deeply that comrak would overflow the stack, which cannot be caught and ends
//! the daemon (ADR 0009). They are rendered on a thread with the stack of a tokio worker.

use notesmith_html::render_to_html;

const WORKER_STACK: usize = 2 * 1024 * 1024;

/// Far more than such a stack has room for: that is about 5,000 levels in a debug build, and
/// 10,000 in a release build.
const LEVELS: usize = 20_000;

const FOOTNOTE: &str = "\n\nSee[^1].\n\n[^1]: note\n";

fn render_on_worker(note: String) -> String {
    std::thread::Builder::new()
        .stack_size(WORKER_STACK)
        .spawn(move || render_to_html(&note))
        .unwrap()
        .join()
        .unwrap()
}

/// Emphases in one another, each of its own kind so that none are joined.
fn emphases(levels: usize) -> String {
    let pairs = levels / 2;
    format!("{}x{}", "*a **b ".repeat(pairs), " b** a*".repeat(pairs))
}

fn assert_emphases(html: &str) {
    assert_eq!(html.matches("<em>").count(), LEVELS / 2);
    assert_eq!(html.matches("<strong>").count(), LEVELS / 2);
}

#[test]
fn deep_emphasis_keeps_its_formatting() {
    let html = render_on_worker(emphases(LEVELS));
    assert_emphases(&html);
}

#[test]
fn deep_emphasis_and_a_footnote_keep_their_formatting() {
    let note = format!("{}\n\nSee[^1].\n\n[^1]: note\n", emphases(LEVELS));
    let html = render_on_worker(note);
    assert_emphases(&html);
    assert!(html.contains(r#"<section class="footnotes""#));
}

#[test]
fn deep_quotes_and_a_footnote_keep_their_formatting() {
    for footnote in ["", "\n\nSee[^1].\n\n[^1]: note\n"] {
        let html = render_on_worker(format!("{}x{footnote}", "> ".repeat(LEVELS)));
        assert_eq!(html.matches("<blockquote>").count(), LEVELS);
        assert_eq!(
            html.contains(r#"<section class="footnotes""#),
            !footnote.is_empty()
        );
    }
}

#[test]
fn deep_nesting_inside_other_syntax_is_rendered() {
    let deep = emphases(LEVELS);
    let images = format!("{}x{}", "![a ".repeat(LEVELS), "](u)".repeat(LEVELS));
    for note in [
        format!("# {deep}"),
        format!("| a |\n| --- |\n| {deep} |"),
        format!("- [ ] {deep}"),
        format!("[^1]: {deep}"),
        images,
        "==a *b ".repeat(LEVELS) + &"* ==".repeat(LEVELS),
    ] {
        let html = render_on_worker(note + "\n\nSee[^1].\n\n[^1]: note\n");
        assert!(html.contains("See<sup"));
    }
}

/// Without a `[^` these are footnotes for comrak, too, so the extension must not be off. It leaves
/// the emphasis in their names alone.
#[test]
fn escaped_carets_are_still_footnotes() {
    for note in [
        r"[\^*a*]",
        "[&Hat;*a*]",
        "[&#94;*a*]",
        "[&#x5e;*a*]",
        "[^*a*]",
    ] {
        assert_eq!(render_to_html(note), "<p>[^*a*]</p>\n", "{note}");
    }
}

/// comrak takes quadratic time for these, but only where it resolves footnotes. So this does not
/// have to measure the time.
#[test]
fn footnotes_in_one_another_are_not_resolved() {
    for (open, close) in [("^[", "]"), ("[^", "]"), ("[^`]`", "]"), ("[&Hat;", "]")] {
        let nested = |count| open.repeat(count) + "x" + &close.repeat(count) + FOOTNOTE;
        assert!(render_on_worker(nested(10)).contains("<sup"), "{open}");
        assert!(!render_on_worker(nested(20_000)).contains("<sup"), "{open}");
    }
}
