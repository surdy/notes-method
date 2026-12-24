//! What has to hold for every text.

mod common;

use notesmith_ofm::html::{Options, write};
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{Document, Kind, NoFiles, NodeId, parse, parse_counting};
use std::time::Instant;

/// Spans are on characters, inside of their parent and in order, and blocks have all of the text but
/// white space and byte order marks.
fn check(source: &str) {
    let note = parse(source).unwrap();
    let mut covered = vec![false; source.len()];
    for id in note.walk() {
        let (kind, span) = (note.kind(id), note.span(id));
        assert!(source.get(span.clone()).is_some(), "{source:?} {span:?}");
        assert!(
            !span.is_empty()
                || matches!(
                    kind,
                    Kind::Document | Kind::Yaml | Kind::Target | Kind::Fragment | Kind::Alias
                )
        );
        if let Some(parent) = note.parent(id) {
            let outer = note.span(parent);
            assert!(outer.start <= span.start && span.end <= outer.end);
        }
        if let Some(next) = note.next_sibling(id) {
            assert!(span.end <= note.span(next).start, "{source:?}");
        }
        check_text(&note, id);
        if matches!(note.parent(id), Some(parent) if parent == note.root()) {
            covered[span].fill(true);
        }
    }
    for (at, character) in source.char_indices() {
        let left_out = character.is_whitespace() || character == '\u{feff}';
        assert!(covered[at] || left_out, "{source:?} loses {at}");
    }
}

fn check_text(note: &Document, id: NodeId) {
    let text = note.source(id);
    let is_line_ending = |text| matches!(text, "\n" | "\r" | "\r\n");
    match note.kind(id) {
        // A text does not end where it could go on.
        Kind::Text => {
            let next = note.next_sibling(id).filter(|next| {
                let (next_kind, start) = (note.kind(*next), note.span(*next).start);
                next_kind == Kind::Text && start == note.span(id).end
            });
            assert_eq!(next, None);
        }
        Kind::HardBreak => {
            let after = text.strip_prefix('\\');
            let spaces = text.trim_start_matches(' ');
            let after = after.or((text.len() - spaces.len() >= 2).then_some(spaces));
            assert!(after.is_some_and(is_line_ending));
        }
        Kind::Escape => assert!(text.len() == 2 && text.starts_with('\\')),
        // Nothing is left out.
        Kind::Paragraph | Kind::Info => {
            let whole: String = note.children(id).map(|child| note.source(child)).collect();
            assert_eq!(whole, text);
        }
        // Only a space or a line ending is, on both sides.
        Kind::CodeSpan => {
            let inside: String = note.children(id).map(|child| note.source(child)).collect();
            let start = text.trim_start_matches('`');
            let fence = &text[..text.len() - start.len()];
            let content = text[fence.len()..].strip_suffix(fence).unwrap();
            assert!(!inside.is_empty());
            let (before, after) = content.split_once(inside.as_str()).unwrap();
            let is_padding = |text| text == " " || is_line_ending(text);
            assert!((before.is_empty() && after.is_empty()) || is_padding(before));
            assert_eq!(before.is_empty(), after.is_empty());
            assert!(after.is_empty() || is_padding(after));
        }
        _ => {}
    }
}

#[test]
fn random_notes() {
    const PIECES: [&str; 45] = [
        "\n===\n", "***", " #", "#", "![[", "a", "b ", " ", "  ", "    ", "\t", "\n", "\n\n",
        "\r\n", "\r", "*", "**", "_", "~~", "==", "`", "```\n", "[", "](", ")", "[^", "[[", "]]",
        "<", ">", "- ", "1. ", "# ", "---", "---\n", "|", "$$", "%%", "\\", "é", "🎉", "\u{a0}",
        "\u{feff}", "\u{2028}", "\u{b}",
    ];
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for round in 0..100_000 {
        let mut text = ["", "---\n", "\u{feff}"][round % 3].to_string();
        for _ in 0..next(24) {
            text.push_str(PIECES[next(PIECES.len())]);
        }
        check(&text);
    }
}

#[test]
fn hard_patterns() {
    common::all(3_000).iter().for_each(|(_, text)| check(text));
}

/// Counted, because times differ from run to run.
#[test]
fn steps_grow_with_the_note() {
    let per_byte = |text: &str| parse_counting(text).unwrap().1 as f64 / text.len() as f64;
    let (small, large) = (common::all(1 << 14), common::all(1 << 18));
    for ((name, small), (_, large)) in small.iter().zip(&large) {
        let (small, large) = (per_byte(small), per_byte(large));
        assert!(large <= small * 1.05, "{name}: {small}, then {large}");
        assert!(large <= 12.0, "{name}: {large} steps for each byte");
    }
}

/// Coarse, for work that nobody counted. A pattern that is 16 times as long may take 64 times as long
/// on a busy machine. If the time was quadratic, it would be 256.
#[test]
fn time_grows_with_the_note() {
    let time = |text: &str| {
        let run = |_| {
            let start = Instant::now();
            let note = parse(text).unwrap();
            write(&note, "a.md", &Options::default(), &NoFiles).unwrap();
            extract(&note, "a.md", &NoFiles).unwrap();
            start.elapsed().as_secs_f64()
        };
        (0..5).map(run).fold(f64::MAX, f64::min)
    };
    let (small, large) = (common::all(1 << 14), common::all(1 << 18));
    for ((name, small), (_, large)) in small.iter().zip(&large) {
        if [
            "code in paragraphs",
            "code and text",
            "lines",
            "paragraphs",
            "wikilinks",
            "open wikilinks",
        ]
        .contains(name)
        {
            let ratio = time(large) / time(small);
            assert!(ratio <= 64.0, "{name} takes {ratio} times as long");
        }
    }
}

/// A drawing or a picture is a few very long lines, and the rest of its note must not be lost.
#[test]
fn a_very_long_line_is_no_reason_to_refuse() {
    let picture = "iVBORw0KGgo".repeat((20 << 20) / 11);
    let source = format!("[[First]] #tag\n\n![](data:image/png;base64,{picture})\n\n[[Last]]\n");
    let (note, steps) = parse_counting(&source).unwrap();
    let blocks: Vec<_> = note.children(note.root()).collect();
    assert_eq!(blocks.len(), 3);
    assert_eq!(note.source(blocks[0]), "[[First]] #tag");
    assert_eq!(note.source(blocks[2]), "[[Last]]");
    assert!(steps <= 10 * source.len() as u64);
}

/// A thread of a test has 2 MiB of stack. This one has a small part of that.
#[test]
fn nothing_recurses() {
    let run = || {
        for (_, text) in common::all(1 << 18) {
            let note = parse(&text).unwrap();
            assert!(note.walk().count() > 0);
        }
    };
    let thread = std::thread::Builder::new().stack_size(64 << 10);
    thread.spawn(run).unwrap().join().unwrap();
}
