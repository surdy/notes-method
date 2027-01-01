//! Which lines make which block.

use crate::callout;
use crate::chars::{is_blank, is_white_space};
use crate::container::{
    Item, interrupts_with_list, list, quote, starts_list, starts_quote, task_box,
};
use crate::definition::{Ahead, Definition};
use crate::footnote;
use crate::inline::{Inlines, Reading, add_part, add_parts};
use crate::raw_html::{self, End};
use crate::source::{Content, Lines, Piece, Place, Steps, offset};
use crate::table::{starts_table, table};
use crate::tag;
use crate::tree::{Builder, Kind, Refusal};
use std::ops::Range;

pub(crate) fn is_first_fence(source: &str, line: &Piece) -> bool {
    line.text(source) == "---"
}

pub(crate) fn is_last_fence(source: &str, line: &Piece) -> bool {
    line.text(source).strip_prefix("---").is_some_and(is_blank)
}

/// Adds the frontmatter, if there is any, and returns the lines after it.
///
/// From captures. Only the last fence may have spaces and tabs after it, by
/// `frontmatter/boundary-opening-fence-with-spaces`, `-tab` and `boundary-closing-fence-with-tab`. No other
/// white space may be there.
pub(crate) fn frontmatter<'p>(
    source: &str,
    lines: &'p mut [Piece],
    tree: &mut Builder,
    steps: &mut Steps,
) -> &'p mut [Piece] {
    let is_last = |line: &Piece| {
        steps.add(line.text(source).len());
        is_last_fence(source, line)
    };
    let is_first = |first: &Piece| is_first_fence(source, first);
    let Some((first, rest)) = lines.split_first().filter(|(first, _)| is_first(first)) else {
        return lines;
    };
    let Some(count) = rest.iter().position(is_last) else {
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

/// What is open, from the note to the innermost container.
enum Open {
    Blocks(Container),
    /// A list, and those of its items that are still to be read.
    List {
        /// Numbers in the list of items: its first one, the next one to read, and the one after its last.
        first: usize,
        next: usize,
        after: usize,
        /// Where its first line is in the list of pieces.
        first_line: usize,
        end: u32,
    },
    /// A callout, and those of its two parts that are still to be read, by numbers in the list of pieces.
    Callout {
        title: Option<Range<usize>>,
        content: Option<Range<usize>>,
        end: u32,
    },
}

/// Something with blocks inside, of which some are still to be read: the note, a quote, or an item.
struct Container {
    /// The first line that is still to be read, and the one after the last. They are numbers in the list
    /// of pieces, where what belongs to the container is taken off their starts.
    next: usize,
    after: usize,
    /// Whether its last line has its line ending.
    is_ended: bool,
    ahead: Ahead,
    /// Where it ends in the file.
    end: u32,
}

/// All blocks after the frontmatter, in the order of the note, because `inlines` goes along from block
/// to block. What is in a container is read as soon as its lines are known. That is done here and not
/// by a call, so that the depth takes no stack.
pub(crate) fn blocks(
    source: &str,
    pieces: &mut [Piece],
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) {
    let mut open = Vec::new();
    // Those of all open lists, one list after the other.
    let mut items = Vec::new();
    let mut opened = Some(Open::Blocks(Container {
        next: 0,
        after: pieces.len(),
        is_ended: true,
        ahead: Ahead::default(),
        end: offset(source.len()),
    }));
    loop {
        if let Some(container) = opened.take() {
            if open.try_reserve(1).is_err() {
                tree.refuse(Refusal::OutOfMemory);
                return;
            }
            open.push(container);
        }
        // Of blocks that are deep in one another, each level looks at all lines again.
        if steps.are_too_many() {
            tree.refuse(Refusal::TooMuchWork);
        }
        let Some(last) = open.last_mut().filter(|_| !tree.is_refused()) else {
            return;
        };
        let end = match last {
            Open::Blocks(container) => {
                let lines = pieces.get_mut(container.next..container.after);
                let lines = lines.unwrap_or_default();
                if Lines::new(lines, container.is_ended).get(0).is_some() {
                    opened = block(source, lines, container, &mut items, inlines, tree, steps);
                    continue;
                }
                container.end
            }
            Open::List {
                first,
                next,
                after,
                first_line,
                end,
            } => {
                if let Some(item) = items.get(*next).filter(|_| *next < *after) {
                    *next += 1;
                    let after_it = items.get(*next).filter(|_| *next < *after);
                    let number = *first_line + item.first as usize;
                    let blocks = Container {
                        next: number,
                        after: *first_line + item.after as usize,
                        is_ended: after_it.is_some_and(|next| next.first > item.after),
                        ahead: Ahead::default(),
                        end: item.end,
                    };
                    if tree.open(Kind::Item, item.start) {
                        opened = Some(Open::Blocks(blocks));
                        if let Some((start, end)) = pieces
                            .get_mut(number)
                            .and_then(|line| task_box(source, line, steps))
                        {
                            tree.leaf(Kind::TaskMark, start, end);
                        }
                    }
                    continue;
                }
                items.truncate(*first);
                *end
            }
            Open::Callout {
                title,
                content,
                end,
            } => {
                let title = title.take().map(|lines| (Kind::CalloutTitle, lines));
                let part =
                    title.or_else(|| content.take().map(|lines| (Kind::CalloutContent, lines)));
                if let Some((kind, lines)) = part {
                    opened = open_part(kind, lines, pieces, tree);
                    continue;
                }
                *end
            }
        };
        tree.close(end);
        open.pop();
    }
}

/// Reads the first block of the lines that are left in a container. If it is a container too, it is
/// returned, and nothing in it is read.
fn block(
    source: &str,
    pieces: &mut [Piece],
    within: &mut Container,
    items: &mut Vec<Item>,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<Open> {
    let lines = Lines::new(pieces, within.is_ended);
    let first = lines.get(0)?;
    let text = first.text(source);
    // Before it is known to be no quote, only its start may be looked at: each quote in another one gets
    // the same line again.
    let after_blank = text.trim_start_matches([' ', '\t']);
    steps.add(text.len() - after_blank.len() + 20);
    // The order decides what a line is that could be several of them.
    let count = if after_blank.is_empty() {
        1
    } else if let Some(count) = indented_code(source, lines, tree, steps) {
        count
    } else if let Some(count) = fenced_code(source, lines, within.end, tree, steps) {
        count
    } else if opens_comment(text, steps).is_some() {
        within.next += comment(source, pieces, within, inlines, tree, steps)?;
        return None;
    } else if let Some(count) = maths(source, lines, within.end, tree, steps) {
        count
    } else if starts_quote(text) && tree.has_room_for(1) {
        return open_quote(source, pieces, first.start, within, tree, steps);
    } else if let Some(heading) = atx_heading(source, &first, steps) {
        add_heading(source, lines, &heading, inlines, tree, steps);
        1
    } else if is_thematic_break(text, steps) {
        tree.leaf(Kind::ThematicBreak, first.start, first.text_end);
        1
    } else if starts_list(text, steps) && tree.has_room_for(2) {
        return open_list(source, pieces, first.start, within, items, tree, steps);
    } else if let Some(heading) = lines
        .get(1)
        .and_then(|below| setext_heading(source, &first, &below, steps))
    {
        add_heading(source, lines, &heading, inlines, tree, steps);
        heading.count
    } else if let Some(count) = html(source, lines, within.end, tree, steps) {
        count
    } else if footnote::opening(text, steps).is_some() && tree.has_room_for(1) {
        let is_ended = within.is_ended;
        let count = footnote::definition(source, pieces, is_ended, &mut within.ahead, steps)?;
        let last = pieces.get(count.checked_sub(1)?)?;
        // Unlike in a quote or an item, by captures of code and maths without an end that are not in the corpus yet.
        let is_ended = Lines::new(pieces, is_ended).get(count - 1);
        let blocks = Container {
            next: within.next,
            after: within.next + count,
            is_ended: is_ended.is_none_or(|line| line.is_ended()),
            ahead: Ahead::default(),
            end: last.text_end,
        };
        within.next = blocks.after;
        if !tree.open(Kind::FootnoteDefinition, first.start) {
            return None;
        }
        let label = footnote::opening(text, steps).and_then(|(label, _)| text.get(label));
        tree.define_footnote(label.unwrap_or_default(), steps);
        return Some(Open::Blocks(blocks));
    } else if let Some(count) = definition(source, lines, &mut within.ahead, tree, steps) {
        count
    } else if let Some(count) = table(source, lines, inlines, tree, steps) {
        count
    } else {
        paragraph(source, lines, inlines, tree, steps)
    };
    within.next += count.max(1);
    None
}

fn open_quote(
    source: &str,
    pieces: &mut [Piece],
    start: u32,
    within: &mut Container,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<Open> {
    let count = quote(source, pieces, within.is_ended, steps);
    let (first, below) = pieces.get_mut(..count)?.split_first_mut()?;
    let end = below.last().unwrap_or(first).text_end;
    let lines = within.next..within.next + count;
    within.next = lines.end;
    let mark = callout::opening(first.text(source), steps);
    // In a title there is one element more than in the content.
    let Some(mark) = mark.filter(|_| tree.has_room_for(3)) else {
        let quote = Container {
            next: lines.start,
            after: lines.end,
            is_ended: false,
            ahead: Ahead::default(),
            end,
        };
        let is_open = tree.open(Kind::Quote, start);
        return is_open.then_some(Open::Blocks(quote));
    };
    if !tree.open(Kind::Callout(mark.fold), start) {
        return None;
    }
    for (kind, place) in [
        (Kind::CalloutKind, Some(mark.kind)),
        (Kind::CalloutMetadata, mark.metadata),
    ] {
        if let Some(place) = place {
            let [start, end] = [place.start, place.end].map(|at| first.start + offset(at));
            tree.leaf(kind, start, end);
        }
    }
    first.start += offset(mark.title);
    let has_title = first.start < first.text_end;
    let is_empty = |line: &&mut Piece| {
        let text = line.text(source);
        steps.add(text.len() + 1);
        is_blank(text)
    };
    let empty = below.iter_mut().take_while(is_empty).count();
    Some(Open::Callout {
        title: has_title.then_some(lines.start..lines.start + 1),
        // Without a line it is not opened.
        content: Some(lines.start + 1 + empty..lines.end),
        end,
    })
}

/// The title of a callout or its content.
fn open_part(
    kind: Kind,
    lines: Range<usize>,
    pieces: &[Piece],
    tree: &mut Builder,
) -> Option<Open> {
    let all = pieces.get(lines.clone())?;
    let end = all.last()?.text_end;
    let blocks = Container {
        next: lines.start,
        after: lines.end,
        is_ended: false,
        ahead: Ahead::default(),
        end,
    };
    let is_open = tree.open(kind, all.first()?.start);
    is_open.then_some(Open::Blocks(blocks))
}

fn open_list(
    source: &str,
    pieces: &mut [Piece],
    start: u32,
    within: &mut Container,
    items: &mut Vec<Item>,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<Open> {
    let first = items.len();
    let list = match list(source, pieces, items, steps) {
        Ok(list) => list?,
        Err(refusal) => {
            tree.refuse(refusal);
            return None;
        }
    };
    let last = items.last()?;
    let first_line = within.next;
    within.next += last.after as usize;
    let kind = Kind::List {
        is_ordered: list.is_ordered,
        is_loose: list.is_loose,
    };
    tree.open(kind, start).then_some(Open::List {
        first,
        next: first,
        after: items.len(),
        first_line,
        end: last.end,
    })
}

/// Whether a line that has no `>` ends the quote before it instead of going on with it. The lines after
/// it can matter too: they are those of the block that the quote is in.
///
/// The list is that of remark-parse 8.0.3, `interruptBlockquote` in `lib/parser.js` with the option
/// `commonmark`, © Titus Wormer, © Christopher Jeffrey, MIT, see THIRD-PARTY.md.
pub(crate) fn interrupts_quote(
    source: &str,
    lines: &[Piece],
    is_ended: bool,
    steps: &mut Steps,
) -> bool {
    let Some(line) = lines.first() else {
        return false;
    };
    let text = line.text(source);
    interrupts_list(text, steps)
        // Unlike a list, by captures that are not in the corpus yet. The last line of an item has no line ending in it, by
        // a trial capture.
        || ((is_ended || lines.len() > 1) && opens_maths(line, source, steps).is_some())
        || interrupts_with_list(text)
        || interrupts_with_html(text, steps)
        || code_indentation(text).is_some()
        || lines
            .get(1)
            .is_some_and(|below| setext_heading(source, line, below, steps).is_some())
}

/// Whether a line that belongs to an item only because it follows one of its lines ends the list instead. So does a
/// comment, by `in-lists/comment--around-items`. That it ends a quote too is a guess. Maths does not end the list, by
/// captures that are not in the corpus yet.
///
/// The list is that of remark-parse 8.0.3, `interruptList` in `lib/parser.js`, © Titus Wormer,
/// © Christopher Jeffrey, MIT, see THIRD-PARTY.md.
pub(crate) fn interrupts_list(line: &str, steps: &mut Steps) -> bool {
    let marks = line.trim_start_matches([' ', '\t']).as_bytes();
    let Some(first @ (b'`' | b'~' | b'#' | b'*' | b'-' | b'_' | b'%')) = marks.first() else {
        return false;
    };
    steps.add(marks.iter().take_while(|byte| *byte == first).count());
    match first {
        b'`' | b'~' => opening_fence(line).is_some(),
        b'#' => opening_hashes(line).is_some(),
        b'%' => opens_comment(line, steps).is_some(),
        _ => is_thematic_break(line, steps),
    }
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
        add_code(lines.take(with_content), None, tree, |line| {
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

/// Returns how many lines it has. `end` is that of the block that the lines are in.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/code-fenced.js`, © Titus Wormer, © Christopher
/// Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work on lines.
fn fenced_code(
    source: &str,
    lines: Lines,
    end: u32,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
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
    // Without a closing fence it has all of the rest, with its last line ending, and with what a container
    // takes off an empty last line.
    let end = match closing.and_then(|index| rest.get(index)) {
        Some(line) => line.text_end,
        None => end,
    };
    if tree.open(Kind::FencedCode, first.start) {
        if !info.is_empty() {
            let blank = text.len() - text.trim_end_matches([' ', '\t']).len();
            let info_end = first.text_end - offset(blank);
            let info_start = info_end - offset(info.len());
            let [from, to] = [info_start, info_end].map(|at| Place { line: 0, at });
            let content = Content::of_block(source, lines.pieces())?;
            add_part(&content, Kind::Info, (from, to), Reading::Text, tree, steps);
        }
        add_code(content, closing.is_none().then_some(end), tree, |line| {
            let spaces = line.text(source).bytes().take_while(|byte| *byte == b' ');
            spaces.take(fence.indentation).count()
        });
        tree.close(end);
    }
    Some(1 + content.len() + usize::from(closing.is_some()))
}

/// Returns how many lines it has. `end` is that of the block that the lines are in.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/html-block.js`, © Titus Wormer, © Christopher Jeffrey, MIT,
/// see THIRD-PARTY.md. Changed: ported to work on lines.
fn html(
    source: &str,
    lines: Lines,
    end: u32,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let first = lines.get(0)?;
    let text = first.text(source).trim_start_matches([' ', '\t']);
    if !text.starts_with('<') {
        return None;
    }
    let start = first.text_end - offset(text.len());
    let is_tag = |steps| raw_html::is_single_tag(source, first, start, steps);
    let ending = match raw_html::opening(text, steps) {
        None if is_tag(steps) => End::EmptyLine,
        ending => ending?,
    };
    let is_last = |line: Piece| {
        let text = line.text(source);
        steps.add(2 * text.len() + 1);
        ending.is_in(text)
    };
    let last = if ending.is_in(text) {
        Some(0)
    } else {
        lines
            .skip(1)
            .iter()
            .position(is_last)
            .map(|index| index + 1)
    };
    let count = match last {
        Some(last) if ending == End::EmptyLine => last,
        Some(last) => last + 1,
        None => lines.len(),
    };
    // If its end is not there, it has the last line ending too, but for one that ends at an empty line.
    let is_ended = last.is_some() || ending == End::EmptyLine;
    let end = if is_ended {
        lines.get(count.checked_sub(1)?)?.text_end
    } else {
        end
    };
    if tree.open(Kind::Html, first.start) {
        add_code(lines.take(count), (!is_ended).then_some(end), tree, |_| 0);
        tree.close(end);
    }
    Some(count)
}

/// Returns how many lines it has.
fn definition(
    source: &str,
    lines: Lines,
    ahead: &mut Ahead,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let first = lines.get(0)?;
    let found = starts_definition(source, lines, ahead, steps)?;
    let content = Content::of_block(source, lines.pieces())?;
    if tree.open(Kind::Definition, first.start) {
        let name = tree.names().name(&content, found.label, steps);
        tree.define(name);
        add_part(
            &content,
            Kind::Label,
            found.label,
            Reading::Raw,
            tree,
            steps,
        );
        add_parts(&content, found.destination, found.title, tree, steps);
        tree.close(found.end.at);
    }
    Some(found.end.line + 1)
}

/// The definition of a link that starts in the first of these lines.
fn starts_definition(
    source: &str,
    lines: Lines,
    ahead: &mut Ahead,
    steps: &mut Steps,
) -> Option<Definition> {
    let first = lines.get(0)?;
    let text = first.text(source).trim_start_matches([' ', '\t']);
    // That of a footnote is another block, by `footnotes/malformed-space-in-label` also if it is none.
    if !text.starts_with('[') || text.starts_with("[^") {
        return None;
    }
    let content = Content::of_block(source, lines.pieces())?;
    let open = Place {
        line: 0,
        at: first.text_end - offset(text.len()),
    };
    ahead.definition(&content, open, steps)
}

/// Whether the first of these lines goes on with the definition of a footnote that the line above belongs to: if it
/// could not end a paragraph. A comment does not end it, unlike a paragraph, by `footnotes/boundary-note-definition-then-comment`, and
/// neither is it a line that is further in. But with a line below that makes a heading or a table of it, a comment starts there that
/// is not in the definition, by captures that are not in the corpus yet.
pub(crate) fn continues_footnote(
    source: &str,
    lines: Lines,
    ahead: &mut Ahead,
    steps: &mut Steps,
) -> bool {
    let Some(line) = lines.get(0) else {
        return false;
    };
    let text = line.text(source);
    let is_comment = opens_comment(text, steps).is_some();
    // Only spaces and tabs make a line blank there. In the definition, U+00A0 starts another paragraph.
    let trimmed = text.trim_start_matches(is_white_space);
    steps.add(text.len() - trimmed.len());
    if trimmed.is_empty() {
        return true;
    }
    if !is_comment && !continues_paragraph(&line, source, steps) {
        return false;
    }
    let below = lines.get(1);
    // A `|` that is the first of a line does not count here, also behind spaces, by captures that are not in the corpus yet.
    let mut row = line;
    row.start = row.text_end - offset(trimmed.len());
    let is_two = |below| {
        setext_heading(source, &line, below, steps).is_some()
            || starts_table(source, &row, below, steps)
    };
    if below.as_ref().is_some_and(is_two) {
        return false;
    }
    if footnote::opening(text, steps).is_some() {
        return false;
    }
    starts_definition(source, lines, ahead, steps).is_none()
}

/// Whether a block of HTML starts here that can interrupt something.
fn interrupts_with_html(line: &str, steps: &mut Steps) -> bool {
    raw_html::opening(line.trim_start_matches([' ', '\t']), steps).is_some()
}

/// `indentation` is how much of a line is left out. The last line has its ending only up to `last_end`.
fn add_code(
    lines: Lines,
    last_end: Option<u32>,
    tree: &mut Builder,
    indentation: impl Fn(&Piece) -> usize,
) {
    for (index, line) in lines.iter().enumerate() {
        let start = line.start + offset(indentation(&line));
        let is_last = index + 1 == lines.len();
        let last_end = last_end.map_or(line.text_end, |end| line.end.min(end));
        tree.text(start, if is_last { last_end } else { line.end });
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
            inlines.parse(source, &[heading.content], true, tree, steps);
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
    if count < underline.len() || is_thematic_break(text, steps) {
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
pub(crate) fn is_thematic_break(line: &str, steps: &mut Steps) -> bool {
    let marks = line.trim_start_matches([' ', '\t']).as_bytes();
    let Some(marker @ (b'*' | b'-' | b'_')) = marks.first() else {
        return false;
    };
    // Cheaper than to look at all of it, which each list in a line of markers would do again.
    if marks
        .last()
        .is_some_and(|last| last != marker && *last != b' ')
    {
        return false;
    }
    // Tabs are only allowed before the first one.
    let end = marks
        .iter()
        .position(|byte| byte != marker && *byte != b' ');
    steps.add(2 * end.unwrap_or(marks.len()));
    end.is_none() && marks.iter().filter(|byte| *byte == marker).count() >= 3
}

/// Whether a line starts with such a mark, `%%`, and has no other `%`. Then it opens a comment. Returns where it ends.
/// Text can follow on the line, by `comments/boundary-percent-marks-text-beside-opening-mark`, but not even one `%`, by
/// `comments/malformed-percent-marks-one-percent-on-opening-line`.
fn opens_comment(line: &str, steps: &mut Steps) -> Option<usize> {
    let (end, length) = opening_mark(line, '%', steps)?;
    (length == 2).then_some(end)
}

/// The marks at the start of a line, two or more, if it has no other one: where they end, and how many they are. Only
/// spaces can be before them, and no tab, by captures that are not in the corpus yet.
fn opening_mark(line: &str, mark: char, steps: &mut Steps) -> Option<(usize, usize)> {
    let marks = line.trim_start_matches(' ');
    let rest = marks.trim_start_matches(mark);
    let length = marks.len() - rest.len();
    // Most lines end here. The rest of them must not count, because each quote in another one gets the same line again.
    if length < 2 {
        return None;
    }
    steps.add(line.len());
    (!rest.contains(mark)).then_some((line.len() - rest.len(), length))
}

/// Adds the comment that the first line opens, and returns how many lines are done with it. If there is something
/// right after its end, that line is left, but starts there: what follows can be any block, by
/// `comments/boundary-heading-right-after-the-end` and its neighbours.
///
/// It ends at the next `%%`, whatever that is in, by `in-comments/code-block--percents-in-code`, or with what it is
/// in. All of it is one text, so there are no blocks in it, by `in-comments/footnote--definition-inside`.
fn comment(
    source: &str,
    pieces: &mut [Piece],
    within: &Container,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let lines = Lines::new(pieces, within.is_ended);
    let start = lines.get(0)?.start;
    let mark = opens_comment(lines.get(0)?.text(source), steps)?;
    let end = lines.iter().enumerate().skip(1).find_map(|(index, line)| {
        let text = line.text(source);
        let at = text.find("%%");
        steps.add(at.unwrap_or(text.len()) + 1);
        Some((index + 1, line.start + offset(at?)))
    });
    let count = end.map_or(lines.len(), |(count, _)| count);
    // By `comments/boundary-around-id-in-one-never-closed`, but captured since: without a line ending there is one.
    let can_have_id = end.is_some() || !lines.iter().last().is_some_and(|line| line.is_ended());
    let inside = pieces.get_mut(..count)?;
    inside.first_mut()?.start += offset(mark);
    let last = inside.last_mut()?;
    let mut rest = *last;
    if let Some((_, at)) = end {
        (last.text_end, last.end) = (at, at);
        rest.start = at + 2;
    }
    if tree.open(Kind::Comment, start) {
        inlines.parse(source, inside, can_have_id, tree, steps);
        tree.close(end.map_or(within.end, |(_, at)| at + 2));
    }
    if end.is_some() && rest.start < rest.text_end {
        *inside.last_mut()? = rest;
        return Some(count - 1);
    }
    Some(count)
}

/// As a comment, but with two or more `$`, by captures that are not in the corpus yet. Says how many they are, too.
/// With another `$` behind them they open nothing, by `math/malformed-empty-inline`. Nor do they without a line ending behind them that
/// belongs to the same block, by captures of `$$ a` in the title of a callout, and of an item with only `$$` and blank lines.
fn opens_maths(line: &Piece, source: &str, steps: &mut Steps) -> Option<(usize, usize)> {
    let is_ended = line.is_ended();
    opening_mark(line.text(source), '$', steps).filter(|_| is_ended)
}

/// Where the marks start that end maths, which are at least as many as those that opened it, by such captures. No other
/// `$` can be before them, and only spaces can follow, and no tab, by `math/boundary-dollar-marks-tab-after-end` and
/// `math/boundary-heading-right-after-the-end`.
fn ends_maths(line: &str, least: usize, steps: &mut Steps) -> Option<usize> {
    let (content, marks) = line.split_at_checked(line.find('$').unwrap_or(line.len()))?;
    steps.add(line.len());
    let after = marks.trim_start_matches('$');
    let is_end = marks.len() - after.len() >= least && after.trim_start_matches(' ').is_empty();
    // The LaTeX ends before the spaces there.
    is_end.then(|| content.trim_end_matches(' ').len())
}

/// Adds maths of its own lines. Returns how many it has.
///
/// Its content is what is between the marks, without the spaces right after the first one, by
/// `math/boundary-dollar-marks-percent-on-opening-line`, and without the line endings next to the marks. Each further line
/// loses at most as many spaces as there are before the first mark. But behind an empty line, one is taken as it is, and the
/// line ending before it stays, even if there is nothing but the mark: `math/boundary-dollar-marks-marks-below-text`. So of
/// several empty lines only each second one does that. By captures that are not in the corpus yet. A line with spaces is
/// not empty.
fn maths(
    source: &str,
    lines: Lines,
    end: u32,
    tree: &mut Builder,
    steps: &mut Steps,
) -> Option<usize> {
    let first = lines.get(0)?;
    let (mark, least) = opens_maths(&first, source, steps)?;
    let spaces = mark - least;
    let closing = lines.iter().enumerate().skip(1).find_map(|(index, line)| {
        let length = ends_maths(line.text(source), least, steps)?;
        Some((index, line.start + offset(length), line.text_end))
    });
    let count = closing.map_or(lines.len(), |(index, ..)| index + 1);
    if !tree.open(Kind::MathBlock, first.start) {
        return Some(count);
    }
    let rest = first.text(source).get(mark..).unwrap_or_default();
    let rest = rest.trim_start_matches(' ');
    // The line ending that is not known to stay yet, after the text up to it. Without a text there is none.
    let mut before = (
        first.text_end - offset(rest.len()),
        first.text_end,
        first.end,
    );
    if rest.is_empty() {
        before = (first.end, first.end, first.end);
    }
    let mut is_below_empty = false;
    for (index, line) in lines.iter().enumerate().take(count).skip(1) {
        let text = line.text(source);
        let is_empty = text.is_empty() && !is_below_empty;
        let taken = text.bytes().take_while(|byte| *byte == b' ');
        let taken = if is_below_empty {
            0
        } else {
            taken.take(spaces).count()
        };
        let start = line.start + offset(taken);
        let end = match closing {
            Some((last, at, _)) if last == index => (at.max(start), at.max(start)),
            _ => (line.text_end, line.end),
        };
        let is_nothing = closing.is_some_and(|(last, at, _)| last == index && at <= start);
        let is_nothing = is_nothing && !is_below_empty;
        tree.text(before.0, if is_nothing { before.1 } else { before.2 });
        before = (start, end.0, end.1);
        is_below_empty = is_empty;
    }
    // Nothing behind an empty line is like a line there.
    let is_ending_kept = is_below_empty && closing.is_none();
    tree.text(before.0, if is_ending_kept { before.2 } else { before.1 });
    tree.close(closing.map_or(end, |(.., end)| end));
    Some(count)
}

/// Returns how many lines it has. The first is part of it, whatever it is.
fn paragraph(
    source: &str,
    lines: Lines,
    inlines: &mut Inlines,
    tree: &mut Builder,
    steps: &mut Steps,
) -> usize {
    let more = lines.skip(1).iter();
    let continues =
        |line: &Piece| !steps.are_too_many() && continues_paragraph(line, source, steps);
    let count = 1 + more.take_while(continues).count();
    let below = lines.get(count);
    let lines = lines.take(count).pieces();
    let mut is_all_id = false;
    let is_apart = below.is_none_or(|below| below.start == below.text_end);
    if let [line] = lines {
        // The block before it has this id, also if that is the frontmatter, by `block-ids/boundary-caret-after-frontmatter`.
        // Without a block before it is text, by `block-ids/boundary-alone`, or else names the item or the quote that it is
        // in. After white space it is in a paragraph of its own, by `block-ids/boundary-caret-indented-after-paragraph`, and
        // so it is if the line below has white space and nothing else, by captures that are not in the corpus yet.
        if is_apart && tag::is_block_id(line.text(source), steps) {
            if tree.last().is_some() || !tree.is_outermost() {
                tree.leaf(Kind::BlockId, line.start, line.text_end);
                return count;
            }
            is_all_id = true;
        }
    }
    if let (Some(first), Some(last)) = (lines.first(), lines.last()) {
        if tree.open(Kind::Paragraph, first.start) {
            inlines.parse(source, lines, !is_all_id, tree, steps);
            tree.close(last.text_end);
        }
    }
    count
}

/// Whether a line that follows one of a paragraph belongs to it too.
///
/// Based on remark-parse 8.0.3, `lib/tokenize/paragraph.js` with the option `commonmark`, © Titus
/// Wormer, © Christopher Jeffrey, and on trim 0.0.1, © TJ Holowaychuk, both MIT, see
/// THIRD-PARTY.md. Changed: ported to work on one line at a time. A comment and maths interrupt it too, by
/// `comments/boundary-percent-marks-marks-below-text` and `math/boundary-text-around-block`.
fn continues_paragraph(line: &Piece, source: &str, steps: &mut Steps) -> bool {
    let text = line.text(source);
    steps.add(2 * text.len());
    let spaces = text.bytes().take_while(|byte| *byte == b' ').count();
    match text.as_bytes().get(spaces) {
        // Even if there is nothing else in the line.
        Some(b'\t') => true,
        Some(_) if spaces >= 4 => true,
        Some(b'`' | b'~') if opening_fence(text).is_some() => false,
        Some(b'>') => false,
        Some(b'%') if opens_comment(text, steps).is_some() => false,
        Some(b'$') if opens_maths(line, source, steps).is_some() => false,
        Some(b'#') if opening_hashes(text).is_some() => false,
        Some(b'*' | b'-' | b'_') if is_thematic_break(text, steps) => false,
        Some(b'*' | b'-' | b'+' | b'1') if interrupts_with_list(text) => false,
        Some(b'<') if interrupts_with_html(text, steps) => false,
        // The end of the note goes along with its last line.
        _ if !line.is_ended() => true,
        _ => !text.chars().all(is_white_space),
    }
}
