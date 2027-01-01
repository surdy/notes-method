//! What has to hold for every text.

#[path = "common/joined.rs"]
mod joined;

use joined::write;
mod common;
#[path = "common/slow.rs"]
mod slow;
#[path = "common/time.rs"]
mod time;

use notesmith_ofm::html::Options;
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{Document, Kind, NoFiles, NodeId, Refusal, count_all, parse, parse_counting};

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
                    Kind::Document
                        | Kind::Yaml
                        | Kind::Target
                        | Kind::Fragment
                        | Kind::Alias
                        | Kind::Destination
                        | Kind::Title
                        | Kind::Alt
                        | Kind::Label
                        | Kind::TableCell
                        | Kind::CalloutKind
                        | Kind::CalloutMetadata
                )
        );
        if let Some(parent) = note.parent(id) {
            let outer = note.span(parent);
            assert!(
                outer.start <= span.start && span.end <= outer.end,
                "{source:?}"
            );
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
        Kind::Escape => {
            // In a title, a line ending can be what is escaped.
            let is_one = text.starts_with('\\') && (text.len() == 2 || text == "\\\r\n");
            assert!(is_one, "{text:?} in {:?}", note.source(note.root()));
        }
        // It is one, has nothing else in it, and has no `;` that is left behind.
        Kind::Entity => {
            let name = text.strip_prefix('&').unwrap();
            let name = name.strip_suffix(';').unwrap_or(name);
            let name = name.strip_prefix('#').unwrap_or(name);
            assert!(!name.is_empty(), "{text:?}");
            assert!(name.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        }
        // Nothing is left out, but in a container what belongs to it at the starts of lines, and a line ending behind maths.
        Kind::Paragraph | Kind::Info | Kind::Html | Kind::InlineHtml => {
            let mut at = note.span(id).start;
            let mut left_out = String::new();
            for child in note.children(id) {
                let span = note.span(child);
                let gap = &text[at - note.span(id).start..span.start - note.span(id).start];
                assert!(gap.is_empty() || is_after_line_ending(note, at), "{text:?}");
                left_out.push_str(gap);
                at = span.end;
                // The line ending right behind `$$…$$` goes, by obsidian-sandbox/Benches/Bicycle stand.
                if note.kind(child) == (Kind::Math { is_display: true }) {
                    let after = &text[at - note.span(id).start..];
                    at += match after.as_bytes() {
                        [b'\r', b'\n', ..] => 2,
                        [b'\r' | b'\n', ..] => 1,
                        _ => 0,
                    };
                }
            }
            let rest = &text[at - note.span(id).start..];
            // Without an end, HTML goes to the end of its container, where a line can have only what
            // belongs to that.
            assert!(
                rest.is_empty() || (note.kind(id) == Kind::Html && is_after_line_ending(note, at))
            );
            left_out.push_str(rest);
            assert!(is_marker(note, id, &left_out), "{left_out:?} in {text:?}");
        }
        // Only a space or a line ending is, on both sides.
        Kind::CodeSpan if !is_contained(note, id) => {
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

fn is_after_line_ending(note: &Document, at: usize) -> bool {
    note.source(note.root())[..at].ends_with(['\n', '\r'])
}

fn is_contained(note: &Document, id: NodeId) -> bool {
    let mut above = std::iter::successors(note.parent(id), |id| note.parent(*id));
    above.any(|id| {
        matches!(
            note.kind(id),
            Kind::Quote | Kind::Callout(_) | Kind::Item | Kind::FootnoteDefinition
        )
    })
}

/// Whether a container can take this off the starts of its lines.
fn is_marker(note: &Document, id: NodeId, text: &str) -> bool {
    text.is_empty()
        || (is_contained(note, id) && text.chars().all(|it| matches!(it, '>' | ' ' | '\t')))
}

#[test]
fn random_notes() {
    const PIECES: [&str; 112] = [
        "\n> [!a] ",
        "\n> [!a|b]- ",
        "[!a]+ ",
        "\n>> [!",
        "\n> ",
        "- [ ] ",
        "\n- [x] ",
        "[ ] ",
        "[^1]",
        "^[",
        "\n[^1]: ",
        "\n\n[^2]: ",
        "[",
        "[",
        "]",
        "]",
        "](",
        "](",
        ")",
        "(",
        "][",
        "[]",
        "![",
        "]: ",
        "\n\n[a]: ",
        "[a]",
        "\"",
        "'",
        "\n'",
        "&",
        "&amp;",
        "&copy",
        "&#",
        "&#x1",
        ";",
        "<a ",
        "</a>",
        "<b",
        "/>",
        "<div>",
        "\n<pre>",
        "</pre>",
        "<!--",
        "-->",
        "--",
        "<?",
        "?>",
        "<!A ",
        "<![CDATA[",
        "]]>",
        "=\"",
        "\"",
        "'",
        "://",
        "@",
        "www.",
        "a.b",
        "HTTPS://",
        "https://a.b/",
        "a@b.c",
        ".",
        "<x://y>",
        "<a@b",
        "\n===\n",
        "***",
        " #",
        "#",
        "![[",
        "a",
        "b ",
        " ",
        "  ",
        "    ",
        "\t",
        "\n",
        "\n\n",
        "\r\n",
        "\r",
        "*",
        "**",
        "_",
        "~~",
        "==",
        "`",
        "```\n",
        "[",
        "](",
        ")",
        "[^",
        "[[",
        "]]",
        "<",
        ">",
        "- ",
        "1. ",
        "# ",
        "---",
        "---\n",
        "|",
        "\\|",
        "|\n",
        "a|\n-|\n",
        "\n|-|:-:|\n",
        "$$",
        "%%",
        "\\",
        "é",
        "🎉",
        "\u{a0}",
        "\u{feff}",
        "\u{2028}",
        "\u{b}",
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
    let patterns = [common::all(3_000), common::deep(3_000)].concat();
    patterns.iter().for_each(|(_, text)| check(text));
}

/// Counted, because times differ from run to run. Each block counts as twenty, however short it is.
#[test]
fn steps_grow_with_the_note() {
    let per_byte = |text: &str| {
        parse_counting(text).map_or(f64::INFINITY, |it| it.1 as f64) / text.len() as f64
    };
    let (small, large) = (common::all(1 << 14), common::all(1 << 18));
    for ((name, small), (_, large)) in small.iter().zip(&large) {
        let (small, large) = (per_byte(small), per_byte(large));
        assert!(large <= small * 1.05 + 0.1, "{name}: {small}, then {large}");
        assert!(large <= 31.0, "{name}: {large} steps for each byte");
    }
}

/// The example `slow` does this with more texts and longer ones, and with their times.
#[test]
fn random_texts_take_no_longer_if_they_are_longer() {
    let per_byte = |text: &str| count_all(text).unwrap() as f64 / text.len() as f64;
    for text in slow::texts(1).take(1_000) {
        let growth = text.growth([1 << 12, 1 << 15], per_byte).1;
        assert!(growth <= 3.0, "{text:?}: {growth} times as much");
        let is_refused = parse(&text.of_length(1 << 15)).is_err();
        assert!(!is_refused || text.has_containers(), "{text:?} is refused");
    }
}

/// Each level of lists looks at blank lines again, and a line is only one byte. This is the most that was
/// found for what is not deep. With four levels, 1 MiB of them is refused.
#[test]
fn blank_lines_in_lists_take_the_most() {
    for depth in 1..=3 {
        let indentation = |depth| "  ".repeat(depth);
        let mut text: String = (0..depth).map(|it| indentation(it) + "- a\n").collect();
        text += &"\n".repeat(1 << 18);
        text += &(indentation(depth) + "b\n");
        let steps = parse_counting(&text).unwrap().1 as f64 / text.len() as f64;
        assert!(steps <= 22.5 + 33.0 * depth as f64, "{depth}: {steps}");
    }
}

/// Exact, so that no part of the parser stops counting without a word. If a number changes, that has to be
/// meant.
#[test]
fn steps_are_counted() {
    let expected = [
        ("a b\n", 40),
        ("# a\n===\n***\n a\n--\n", 177),
        ("%%\na\n%%\na\n$$\nb\n$$\n", 134),
        ("```a\nb\n```\n\tc\n\n", 104),
        ("a ` `b` ``\\*\n", 119),
        ("a   \nb\n", 65),
        ("[[a#b|c]] ![[a]]\n", 119),
        ("> a\n  > b\nc\n1\n\n", 215),
        ("- a\n  b\n\n   \n- c\nd\n12. e\n", 470),
        ("-   a\n\n\u{a0}b\n", 190),
        ("- [ ] a\n- [x]\n- [\u{e9}]\tb\n", 253),
        ("> [!a|b]-   c\n>\n> d\n", 198),
        ("> [!a b c\n", 137),
        ("<b>\n\n<p>\nc\n\n<!--\n-->", 199),
        ("a <b c='d'> </b> <e\n", 143),
        ("a <!--b--> <!c d> <?e?> <![CDATA[f]]>\n", 216),
        ("<a://b> <a@b> <c\n", 120),
        ("a &amp; &copyb &c; &#65; & b\n", 214),
        ("```&amp;\\&#65\n```\n<a://b&amp;c&d>\n", 256),
        ("a *b **c** _d* ***e\n", 168),
        ("a ~~b ~~~ __c d_e__ _ f\n", 179),
        ("a ** ******** b\n", 146),
        ("[a](b 'c') ![d](<e>)\n", 178),
        ("[a](b(c) \"d [e] [f][g [h\n", 223),
        ("a_b@c.d e@f www.g_h &copy@ &lt;\n", 263),
        ("https://a.b/c(d)).;&lt; www.e.f\n", 228),
        ("www.a.b/c)(d)www.e.f\n", 172),
        ("a #b_c#1 #2 $d$ #e\n", 121),
        ("a ^b ^c\n\n^d\n", 123),
        ("==www.a.b/c==d www.e\n", 156),
        ("a %%b%% %%c\n", 84),
        ("a $b$ $$c$$ $d $$e\n", 114),
        ("a[^1] ^[b `c`] ^[d\n\n", 274),
        ("[^1]: a\nb\n\n\n    c\n\n", 215),
        ("a\n$$ b\n\nc $$\n$$d\n", 125),
        ("a\n%% b\n\nc %% d\n", 153),
        ("a|b\n-|:-\n c\\||d|\n", 127),
        ("[a]: b\n[c d]: <e> 'f'\n\n[a][c D] [e]\n", 251),
    ];
    let counted = expected.map(|(source, _)| (source, parse_counting(source).unwrap().1));
    assert_eq!(counted, expected);
}

/// What each level looks at again has to be counted, or the budget does not hold.
#[test]
fn all_levels_count() {
    for character in ["1", "`", "*", "\u{a0}"] {
        // Each ends in a way that shows only there that the line starts nothing.
        let line = character.repeat(1_000) + "b ` *\n";
        let more = "b\n".to_string() + &line.repeat(3);
        let steps = |text: &str| parse_counting(text).unwrap().1;
        let once = steps(&more);
        let all = steps(&("> - ".repeat(25) + "a\n" + &more));
        assert!(all > once + 25_000, "{character:?}: {all}, once {once}");
    }
}

/// It is refused before it takes long.
#[test]
fn deep_blocks_have_a_budget() {
    for (name, text) in common::deep(1 << 13) {
        assert!(parse(&text).is_ok(), "{name}");
    }
    for (name, text) in common::deep(1 << 20) {
        let refusal = parse(&text).err();
        assert!(
            matches!(refusal, None | Some(Refusal::TooMuchWork)),
            "{name}"
        );
    }
}

/// Coarse, for work that nobody counted. A pattern that is 16 times as long may take 64 times as long,
/// as other programs that use the caches make it slower too. If the time was quadratic, it would be 256.
#[test]
fn time_grows_with_the_note() {
    let time = |text: &str| {
        let run = || {
            let note = parse(text).unwrap();
            write(&note, "a.md", &Options::default(), &NoFiles).unwrap();
            // Deep links are refused, but only after most of the work.
            let _ = extract(&note, "a.md", &NoFiles);
        };
        (0..5).map(|_| time::time_of(run)).fold(f64::MAX, f64::min)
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
            "typed values behind an open one",
            "typed values without a text behind an open one",
            "typed directions in values behind an open one",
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

/// A thread of a test has 2 MiB of stack. This one has a small part of that. The texts are made outside of it,
/// because that takes more, if it is not optimized.
#[test]
fn nothing_recurses() {
    let texts = common::all(1 << 18);
    let run = || {
        for (_, text) in texts {
            let note = parse(&text).unwrap();
            assert!(note.walk().count() > 0);
        }
    };
    let thread = std::thread::Builder::new().stack_size(64 << 10);
    thread.spawn(run).unwrap().join().unwrap();
}
