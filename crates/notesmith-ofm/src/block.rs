//! Which lines make which block.

use crate::chars::{is_blank, is_white_space};
use crate::container::{quote, starts_quote};
use crate::inline::{Inlines, add_unescaped};
use crate::source::{Lines, Piece, Steps, offset};
use crate::tree::{Builder, Kind, Refusal};

/// Adds the frontmatter, if there is any, and returns the lines after it.
///
/// From captures. One thing is a guess: that a fence may have white space at its end is only
/// captured for spaces after the last one.
pub(crate) fn frontmatter<'p>(
    source: &str,
    lines: &'p mut [Piece],
    tree: &mut Builder,
    steps: &mut Steps,
) -> &'p mut [Piece] {
    let mut is_fence = |line: &Piece| {
        let text = line.text(source);
        steps.add(text.len());
        text.strip_prefix("---").is_some_and(is_blank)
    };
    let Some((first, rest)) = lines.split_first().filter(|(first, _)| is_fence(first)) else {
        return lines;
    };
    let Some(count) = rest.iter().position(is_fence) else {
        return lines;
    };
    let (yaml, rest) = rest.split_at_checked(count).unwrap_or_default();
    let Some(last) = rest.first() else {
        return lines;
    };
    if tree.open(Kind::Frontmatter, first.start) {
        if let (Some(from), Some(to)) = (yaml.first(), yaml.last()) {
            tree.leaf(Kind::Yaml, from.start, to.text_end);
        }
        tree.close(last.text_end);
    }
    lines.get_mut(count + 2..).unwrap_or_default()
}

/// Something with blocks inside, of which some are still to be read: the note, or a quote.
struct Container {
    /// The first line that is still to be read, and the one after the last. They are numbers in the list
    /// of pieces, where what belongs to the container is taken off their starts.
    next: usize,
    after: usize,
    /// Whether its last line has its line ending.
    is_ended: bool,
    /// The next line is in a comment that started before it.
    is_hidden: bool,
    /// Where it ends in the file.
    end: u32,
}

/// All blocks after the frontmatter, in the order of the note, because `inlines` goes along from block
/// to block. What is in a container is read as soon as its lines are known. That is done here and not
/// by a call, so that the depth takes no stack.
///
/// `most_steps` is for blocks that are deep in one another, where each level looks at all lines again.
pub(crate) fn blocks(
    source: &str,
    pieces: &mut [Piece],
    most_steps: u64,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    let mut open = Vec::new();
    let mut opened = Some(Container {
        next: 0,
        after: pieces.len(),
        is_ended: true,
        is_hidden: false,
        end: offset(source.len()),
    });
    loop {
        if let Some(container) = opened.take() {
            if open.try_reserve(1).is_err() {
                tree.refuse(Refusal::OutOfMemory);
                return;
            }
            open.push(container);
        }
        if steps.count() > most_steps {
            tree.refuse(Refusal::TooMuchWork);
        }
        let Some(container) = open.last_mut().filter(|_| !tree.is_refused()) else {
            return;
        };
        let lines = pieces.get_mut(container.next..container.after);
        let lines = lines.unwrap_or_default();
        if Lines::new(lines, container.is_ended).get(0).is_none() {
            tree.close(container.end);
            open.pop();
        } else {
            opened = block(source, lines, container, inlines, tree, steps);
        }
    }
}

/// Reads the first block of the lines that are left in a container. If it is a container too, it is
/// returned, and nothing in it is read.
fn block(
    source: &str,
    pieces: &mut [Piece],
    within: &mut Container,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<Container> {
    let lines = Lines::new(pieces, within.is_ended);
    let first = lines.get(0)?;
    let text = first.text(source);
    // Before it is known to be no quote, only its start may be looked at: each quote in another one gets
    // the same line again.
    let after_blank = text.trim_start_matches([' ', '\t']);
    steps.add(text.len() - after_blank.len() + 20);
    let was_hidden = within.is_hidden;
    let opens_comment = !was_hidden && opens_comment(text);
    // Of the first line, and then of what is after it.
    let is_first_hidden = was_hidden || opens_comment;
    let is_hidden = opens_comment || was_hidden && !closes_comment(&first, source, steps);
    // The order decides what a line is that could be several of them.
    let count = if after_blank.is_empty() {
        1
    } else if let Some(count) = indented_code(source, lines, tree, steps) {
        count
    } else if let Some(count) = fenced_code(source, lines, tree, steps) {
        count
    } else if !is_first_hidden && starts_quote(text) && tree.has_room_for(1) {
        let count = quote(source, pieces, steps);
        let last = pieces.get(count.checked_sub(1)?)?;
        let quote = Container {
            next: within.next,
            after: within.next + count,
            is_ended: false,
            is_hidden: false,
            end: last.text_end,
        };
        within.next = quote.after;
        return tree.open(Kind::Quote, first.start).then_some(quote);
    } else if let Some(heading) = heading(source, lines, steps).filter(|_| !is_first_hidden) {
        add_heading(source, lines, &heading, inlines, tree, steps);
        heading.count
    } else if !is_first_hidden && is_thematic_break(text, steps) {
        tree.leaf(Kind::ThematicBreak, first.start, first.text_end);
        1
    } else {
        paragraph(source, lines, is_hidden, inlines, tree, steps)
    };
    let mut more = lines.take(count).iter().skip(1);
    within.is_hidden = is_hidden && !more.any(|line| closes_comment(&line, source, steps));
    within.next += count.max(1);
    None
}

/// Whether a line that has no `>` ends the quote before it instead of going on with it. The lines after
/// it can matter too: they are those of the block that the quote is in.
///
/// The list is that of remark-parse 8.0.3, `interruptBlockquote` in `lib/parser.js` with the option
/// `commonmark`, © Titus Wormer, © Christopher Jeffrey, MIT, see THIRD-PARTY.md. HTML does not yet.
pub(crate) fn interrupts_quote(source: &str, lines: &[Piece], steps: &mut Steps) -> bool {
    let Some(line) = lines.first() else {
        return false;
    };
    let text = line.text(source);
    // Most lines cannot start anything, and each quote in another one looks at all of them again.
    let interrupts = match text.trim_start_matches([' ', '\t']).as_bytes().first() {
        Some(b'`' | b'~') => opening_fence(text).is_some(),
        Some(b'#') => opening_hashes(text).is_some(),
        Some(b'*' | b'-' | b'_' | b'+' | b'0'..=b'9') => {
            is_thematic_break(text, steps) || interrupts_with_list(text)
        }
        _ => false,
    };
    interrupts
        || code_indentation(text).is_some()
        || lines
            .get(1)
            .is_some_and(|below| setext_heading(source, line, below, steps).is_some())
}

/// How long the indentation is that makes a line code.
fn code_indentation(line: &str) -> Option<usize> {
    match line.as_bytes() {
        [b' ', b' ', b' ', b' ', ..] => Some(4),
        [b'\t', ..] => Some(1),
        _ => None,
    }
}

/// Returns how many lines it has.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/code-indented.js`, © Titus Wormer, © Christopher
/// Jeffrey, and on trim-trailing-lines 1.1.4, © Titus Wormer, both MIT, see THIRD-PARTY.md.
/// Changed: ported to work on lines.
fn indented_code(
    source: &str,
    lines: Lines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let indentation = |line: &Piece| code_indentation(line.text(source));
    let first = lines.get(0)?;
    indentation(&first)?;
    // Blank lines at the end count if they are indented, but are not content.
    let mut last = first;
    let mut count = 0;
    let mut with_content = 0;
    for (index, line) in lines.iter().enumerate() {
        let text = line.text(source);
        if let Some(indentation) = indentation(&line) {
            let has_content = text.len() > indentation;
            if has_content {
                with_content = index + 1;
            }
            // The end of the note is no reason to have a line with nothing else.
            if has_content || line.is_ended() {
                last = line;
                count = index + 1;
            }
        } else {
            steps.add(text.len());
            if !is_blank(text) || !line.is_ended() {
                break;
            }
        }
    }
    if tree.open(Kind::IndentedCode, first.start) {
        add_code(lines.take(with_content), false, tree, |line| {
            indentation(line).unwrap_or(line.text(source).len())
        });
        tree.close(last.text_end);
    }
    Some(count)
}

struct Fence {
    /// How many spaces and tabs there are before it.
    indentation: usize,
    marker: u8,
    length: usize,
}

/// Opens code, if the line is no indented code. Also returns what is after it.
fn opening_fence(line: &str) -> Option<(Fence, &str)> {
    let fence = line.trim_start_matches([' ', '\t']);
    let marker = *fence.as_bytes().first()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let after = fence.trim_start_matches(char::from(marker));
    let length = fence.len() - after.len();
    if length < 3 || (marker == b'`' && after.contains('`')) {
        return None;
    }
    let fence = Fence {
        indentation: line.len() - fence.len(),
        marker,
        length,
    };
    Some((fence, after.trim_matches([' ', '\t'])))
}

impl Fence {
    fn is_closed_by(&self, line: &str) -> bool {
        let fence = line.trim_start_matches(' ');
        let after = fence.trim_start_matches(char::from(self.marker));
        line.len() - fence.len() < 4 && fence.len() - after.len() >= self.length && is_blank(after)
    }
}

/// Returns how many lines it has.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/code-fenced.js`, © Titus Wormer, © Christopher
/// Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work on lines.
fn fenced_code(source: &str, lines: Lines, tree: &mut Builder, steps: &mut Steps) -> Option<usize> {
    let first = lines.get(0)?;
    let rest = lines.skip(1);
    let text = first.text(source);
    if !text.trim_start_matches([' ', '\t']).starts_with(['`', '~']) {
        return None;
    }
    steps.add(2 * text.len());
    let (fence, info) = opening_fence(text)?;
    let is_closing = |line: Piece| {
        let text = line.text(source);
        steps.add(text.len());
        fence.is_closed_by(text)
    };
    let closing = rest.iter().position(is_closing);
    let content = rest.take(closing.unwrap_or(rest.len()));
    // Without a closing fence it has all of the rest, with its last line ending.
    let end = match closing.and_then(|index| rest.get(index)) {
        Some(line) => line.text_end,
        None => lines.get(lines.len() - 1)?.end,
    };
    if tree.open(Kind::FencedCode, first.start) {
        if !info.is_empty() {
            let blank = text.len() - text.trim_end_matches([' ', '\t']).len();
            let info_end = first.text_end - offset(blank);
            let info_start = info_end - offset(info.len());
            if tree.open(Kind::Info, info_start) {
                add_unescaped(source, info_start, info_end, tree, steps);
                tree.close(info_end);
            }
        }
        add_code(content, closing.is_none(), tree, |line| {
            let spaces = line.text(source).bytes().take_while(|byte| *byte == b' ');
            spaces.take(fence.indentation).count()
        });
        tree.close(end);
    }
    Some(1 + content.len() + usize::from(closing.is_some()))
}

/// `indentation` is how much of a line is left out.
fn add_code(
    lines: Lines,
    with_last_ending: bool,
    tree: &mut Builder,
    indentation: impl Fn(&Piece) -> usize,
) {
    for (index, line) in lines.iter().enumerate() {
        let start = line.start + offset(indentation(&line));
        let is_last = index + 1 == lines.len();
        let with_ending = !is_last || with_last_ending;
        tree.text(start, if with_ending { line.end } else { line.text_end });
    }
}

struct Heading {
    level: u8,
    /// Its text, without its marks and the white space around it.
    content: Piece,
    /// How many lines it has.
    count: usize,
}

/// A part of a line.
fn content(line: &Piece, start: usize, end: usize) -> Piece {
    let [start, end] = [start, end].map(|at| line.start + offset(at));
    Piece {
        start,
        text_end: end,
        end,
    }
}

/// Of both kinds. What starts with marks has only one line, whatever is below it.
fn heading(source: &str, lines: Lines, steps: &mut Steps) -> Option<Heading> {
    let line = lines.get(0)?;
    atx_heading(source, &line, steps)
        .or_else(|| setext_heading(source, &line, &lines.get(1)?, steps))
}

fn add_heading(
    source: &str,
    lines: Lines,
    heading: &Heading,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    let (first, last) = (lines.get(0), lines.get(heading.count - 1));
    if let (Some(first), Some(last)) = (first, last) {
        if tree.open(Kind::Heading(heading.level), first.start) {
            inlines.parse(source, &[heading.content], tree, steps);
            tree.close(last.text_end);
        }
    }
}

/// Based on remark-parse 8.0.3, `lib/tokenize/heading-atx.js`, © Titus Wormer, © Christopher Jeffrey,
/// MIT, see THIRD-PARTY.md. Changed: ported to work on lines.
fn atx_heading(source: &str, line: &Piece, steps: &mut Steps) -> Option<Heading> {
    let text = line.text(source);
    let (level, rest) = opening_hashes(text)?;
    steps.add(2 * text.len());
    let start = text.len() - rest.trim_start_matches([' ', '\t']).len();
    // Hashes at the end go if there is a space or a tab before them, or nothing else.
    let after = text.get(text.trim_end_matches([' ', '\t', '#']).len()..);
    let end = text.len() - after.unwrap_or_default().trim_start_matches('#').len();
    let end = end.max(start);
    Some(Heading {
        level,
        content: content(line, start, end),
        count: 1,
    })
}

/// The level of a heading that starts with its marks, and what is after them.
fn opening_hashes(line: &str) -> Option<(u8, &str)> {
    let marks = line.trim_start_matches([' ', '\t']);
    let rest = marks.trim_start_matches('#');
    let level = u8::try_from(marks.len() - rest.len()).ok()?;
    let is_heading = matches!(level, 1..=6) && (rest.is_empty() || rest.starts_with([' ', '\t']));
    is_heading.then_some((level, rest))
}

/// A line of text with a line of `=` or `-` below it, and nothing else in that.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/heading-setext.js`, © Titus Wormer, © Christopher
/// Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work on lines.
fn setext_heading(source: &str, line: &Piece, below: &Piece, steps: &mut Steps) -> Option<Heading> {
    let underline = below.text(source).as_bytes();
    let marker = *underline.first()?;
    let level = match marker {
        b'=' => 1,
        b'-' => 2,
        _ => return None,
    };
    let count = underline.iter().take_while(|byte| **byte == marker).count();
    steps.add(count);
    let text = line.text(source);
    if count < underline.len() || starts_list(text) || is_thematic_break(text, steps) {
        return None;
    }
    steps.add(2 * text.len());
    // A line that is indented further is code.
    let start = text.len() - text.trim_start_matches(' ').len();
    let end = text.trim_end_matches([' ', '\t']).len();
    Some(Heading {
        level,
        content: content(line, start, end),
        count: 2,
    })
}

/// Based on remark-parse 8.0.3, `lib/tokenize/thematic-break.js`, © Titus Wormer, © Christopher
/// Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work on lines.
fn is_thematic_break(line: &str, steps: &mut Steps) -> bool {
    let marks = line.trim_start_matches([' ', '\t']).as_bytes();
    let Some(marker @ (b'*' | b'-' | b'_')) = marks.first() else {
        return false;
    };
    // Tabs are only allowed before the first one.
    let end = marks
        .iter()
        .position(|byte| byte != marker && *byte != b' ');
    steps.add(2 * end.unwrap_or(marks.len()));
    end.is_none() && marks.iter().filter(|byte| *byte == marker).count() >= 3
}

/// Whether a list starts here, which the parser does not read yet. Until it does, what is in one must
/// not be taken for a heading of the note. To go with the next change.
fn starts_list(line: &str) -> bool {
    let marker = line.trim_start_matches([' ', '\t']);
    let digits = marker.bytes().take_while(u8::is_ascii_digit).count();
    let after = match marker.as_bytes().get(digits..).unwrap_or_default() {
        [b'-' | b'*' | b'+', after @ ..] if digits == 0 => after,
        [b'.' | b')', after @ ..] if digits > 0 => after,
        _ => return false,
    };
    matches!(after, [] | [b' ' | b'\t', ..])
}

/// Only a bullet or the number 1 can interrupt something.
fn interrupts_with_list(line: &str) -> bool {
    let marker = line.trim_start_matches([' ', '\t']);
    starts_list(line)
        && (!marker.starts_with(|first: char| first.is_ascii_digit())
            || marker.starts_with("1.")
            || marker.starts_with("1)"))
}

/// `%%` alone on a line. Until #321 reads comments, what is in one is text, and must not be taken for a
/// heading of the note, by `in-comments/heading--then-text-whole-block`.
fn opens_comment(line: &str) -> bool {
    let rest = line.trim_start_matches([' ', '\t']).strip_prefix("%%");
    rest.is_some_and(is_blank)
}

fn closes_comment(line: &Piece, source: &str, steps: &mut Steps) -> bool {
    let text = line.text(source);
    steps.add(text.len());
    text.contains("%%")
}

/// Returns how many lines it has. The first is part of it, whatever it is.
fn paragraph(
    source: &str,
    lines: Lines,
    mut is_hidden: bool,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> usize {
    let first = lines.get(0).map_or("", |line| line.text(source));
    let is_list = starts_list(first);
    let more = lines.skip(1).iter();
    let continues = |line: &Piece| {
        let is_unread = is_list || is_hidden;
        is_hidden = is_hidden && !closes_comment(line, source, steps);
        continues_paragraph(line, source, is_unread, steps)
    };
    let count = 1 + more.take_while(continues).count();
    let lines = lines.take(count).pieces();
    if let (Some(first), Some(last)) = (lines.first(), lines.last()) {
        if tree.open(Kind::Paragraph, first.start) {
            inlines.parse(source, lines, tree, steps);
            tree.close(last.text_end);
        }
    }
    count
}

/// Whether a line that follows one of a paragraph belongs to it too.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/paragraph.js` with the option `commonmark`, © Titus
/// Wormer, © Christopher Jeffrey, and on trim 0.0.1, © TJ Holowaychuk, both MIT, see
/// THIRD-PARTY.md. Changed: ported to work on one line at a time. Lists and HTML do not interrupt
/// a paragraph yet, and nothing but code interrupts what will be a list or a comment.
fn continues_paragraph(line: &Piece, source: &str, is_unread: bool, steps: &mut Steps) -> bool {
    let text = line.text(source);
    steps.add(2 * text.len());
    let spaces = text.bytes().take_while(|byte| *byte == b' ').count();
    match text.as_bytes().get(spaces) {
        // Even if there is nothing else in the line.
        Some(b'\t') => true,
        Some(_) if spaces >= 4 => true,
        Some(b'`' | b'~') if opening_fence(text).is_some() => false,
        Some(b'>') if !is_unread => false,
        Some(b'#') if !is_unread && opening_hashes(text).is_some() => false,
        Some(b'*' | b'-' | b'_') if !is_unread && is_thematic_break(text, steps) => false,
        // The end of the note goes along with its last line.
        _ if !line.is_ended() => true,
        _ => !text.chars().all(is_white_space),
    }
}
