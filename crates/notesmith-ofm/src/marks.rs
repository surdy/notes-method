//! Finds where emphasis, strong and strikethrough end.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/emphasis.js`, `lib/tokenize/strong.js` and
//! `lib/tokenize/delete.js`, © Titus Wormer, © Christopher Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to
//! work on lines, and nothing is searched twice. There each marker reads on from its own place, to the end of
//! the text. But which run of markers can end one does not depend on where it started. So the next one is
//! kept, and the search goes on after it.

use crate::chars::is_white_space;
use crate::source::{Answer, Content, Place, Steps, offset};
use crate::tree::Kind;

/// Where the content starts, where it ends, and where the markers after it end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Found {
    pub(crate) from: Place,
    pub(crate) to: Place,
    pub(crate) after: Place,
}

/// For questions in the order of the note.
#[derive(Debug, Default)]
pub(crate) struct Marks {
    /// Those of `*`, and those of `_`.
    emphasis: [Answer<Run>; 2],
    strong: [Answer<Run>; 2],
    /// Its two markers.
    strikethrough: Answer<Place>,
    /// Where the run ends that was asked for last.
    run_end: u32,
}

/// Markers beside each other, but for one with a backslash before it.
#[derive(Clone, Copy, Debug)]
struct Run {
    start: Place,
    length: u32,
    /// There is one with a backslash right before the first.
    is_after_escape: bool,
}

impl Run {
    /// How long it is in this content, whose end can be one of its markers.
    fn length_in(&self, content: &Content) -> u32 {
        let end = content.end.at.min(self.start.at + self.length);
        end.saturating_sub(self.start.at)
    }
}

impl Marks {
    /// What the marker at `start` opens, if anything does. Whatever is in between does not count, be it code, a
    /// tag or a link.
    pub(crate) fn find(
        &mut self,
        content: &Content,
        start: Place,
        steps: &mut Steps,
    ) -> Option<(Kind, Found)> {
        let marker = *content.rest(start).first()?;
        if start.at >= self.run_end {
            let line = content.lines.get(start.line)?;
            let run = run(content.bytes(start.at, line.text_end), marker);
            steps.add(run as usize);
            self.run_end = start.at + run;
        }
        let length = self.run_end.min(content.end.at) - start.at;
        steps.add(2);
        if marker == b'~' {
            let found = self.strikethrough(content, start, length, steps)?;
            return Some((Kind::Strikethrough, found));
        }
        let strong = self.strong(content, start, marker, length, steps);
        let strong = strong.map(|found| (Kind::Strong, found));
        strong.or_else(|| {
            let found = self.emphasis(content, start, marker, length, steps)?;
            Some((Kind::Emphasis, found))
        })
    }

    /// The last two of the next run of two or more end it, unless there is only white space before them.
    fn strong(
        &mut self,
        content: &Content,
        start: Place,
        marker: u8,
        length: u32,
        steps: &mut Steps,
    ) -> Option<Found> {
        let found = |to: Place| Found {
            from: start.after(2),
            to,
            after: to.after(2),
        };
        match length {
            0 | 1 | 4 => return None,
            2 | 3 => {}
            _ => return Some(found(start.after(length - 2))),
        }
        let from = start.after(length);
        if length == 2 && run_after_white_space(content, from, marker, steps) == 2 {
            return None;
        }
        let known = self.strong.get_mut(usize::from(marker == b'_'))?;
        let run = known.get(from, || {
            next_run(content, from, marker, steps, |run, _| run.length >= 2)
        })?;
        let length = run.length_in(content);
        (length >= 2).then(|| found(run.start.after(length - 2)))
    }

    /// Two markers beside each other are a part of the content. So a run of an even length does nothing, and
    /// what decides is the first odd one: if it is a single marker, it ends the emphasis, and if not, there is
    /// none. A `_` does nothing either, if a word goes on after it.
    fn emphasis(
        &mut self,
        content: &Content,
        start: Place,
        marker: u8,
        length: u32,
        steps: &mut Steps,
    ) -> Option<Found> {
        if length % 2 == 0 {
            return None;
        }
        let from = start.after(length);
        if length == 1 && run_after_white_space(content, from, marker, steps) % 2 == 1 {
            return None;
        }
        let known = self.emphasis.get_mut(usize::from(marker == b'_'))?;
        let run = known.get(from, || {
            next_run(content, from, marker, steps, |run, next| {
                let is_in_word = marker == b'_'
                    && run.length == 1
                    && !run.is_after_escape
                    && next.is_some_and(|next| next.is_ascii_alphanumeric());
                run.length % 2 == 1 && !is_in_word
            })
        })?;
        let is_end = run.length_in(content) == 1 && !run.is_after_escape;
        is_end.then(|| Found {
            from: start.after(1),
            to: run.start,
            after: run.start.after(1),
        })
    }

    /// The next two that have no white space before them end it. Backslashes do not count.
    fn strikethrough(
        &mut self,
        content: &Content,
        start: Place,
        length: u32,
        steps: &mut Steps,
    ) -> Option<Found> {
        if length < 2 {
            return None;
        }
        let from = start.after(2);
        let to = if length >= 4 {
            from
        } else {
            if content.character(from).is_some_and(is_white_space) {
                return None;
            }
            let from = start.after(length);
            let find = || next_strikethrough_end(content, from, steps);
            self.strikethrough.get(from, find)?
        };
        let after = to.after(2);
        (after.at <= content.end.at).then_some(Found { from, to, after })
    }
}

/// The length of the run that is there after some white space, or right there, and 0 if there is none. It can
/// have no backslash before it.
fn run_after_white_space(content: &Content, from: Place, marker: u8, steps: &mut Steps) -> u32 {
    let mut place = from;
    loop {
        let rest = content.text(place);
        let text = rest.trim_start_matches(is_white_space);
        steps.add(rest.len() - text.len() + 1);
        if !text.is_empty() {
            let length = run(text.as_bytes(), marker);
            steps.add(length as usize);
            return length;
        }
        let Some(next) = content.next_line(place) else {
            return 0;
        };
        place = next;
    }
}

/// The next run that counts, by its length and what is after it on its line. It is looked for in the whole
/// block, because another content will ask for what is after the end of this one.
fn next_run(
    content: &Content,
    from: Place,
    marker: u8,
    steps: &mut Steps,
    counts: impl Fn(&Run, Option<u8>) -> bool,
) -> (u32, Option<Run>) {
    for (index, line) in content.lines.iter().enumerate().skip(from.line) {
        let start = if index == from.line {
            from.at
        } else {
            line.start
        };
        let mut at = start;
        let mut is_after_escape = false;
        while let [first, rest @ ..] = content.bytes(at, line.text_end) {
            if *first == marker {
                let length = 1 + run(rest, marker);
                let run = Run {
                    start: Place { line: index, at },
                    length,
                    is_after_escape,
                };
                let next = rest.get(length as usize - 1).copied();
                at += length;
                if counts(&run, next) {
                    steps.add((at - start) as usize);
                    return (run.start.at, Some(run));
                }
            } else {
                at += if *first == b'\\' { 2 } else { 1 };
            }
            is_after_escape = *first == b'\\' && rest.first() == Some(&marker);
        }
        steps.add((line.text_end - start) as usize + 1);
    }
    (content.block_end(), None)
}

fn next_strikethrough_end(
    content: &Content,
    from: Place,
    steps: &mut Steps,
) -> (u32, Option<Place>) {
    for (index, line) in content.lines.iter().enumerate().skip(from.line) {
        let start = if index == from.line {
            from.at
        } else {
            line.start
        };
        let mut at = start;
        while let [first, rest @ ..] = content.bytes(at, line.text_end) {
            if *first != b'~' {
                at += 1;
                continue;
            }
            let length = 1 + run(rest, b'~');
            let before = content.source.get(line.start as usize..at as usize);
            let before = before.and_then(|before| before.chars().next_back());
            // Of three the first can be before the other two.
            let skipped = u32::from(before.is_none_or(is_white_space));
            if length >= 2 + skipped {
                let end = Place {
                    line: index,
                    at: at + skipped,
                };
                steps.add((at + length - start) as usize);
                return (end.at, Some(end));
            }
            at += length;
        }
        steps.add((line.text_end - start) as usize + 1);
    }
    (content.block_end(), None)
}

fn run(text: &[u8], marker: u8) -> u32 {
    offset(text.iter().take_while(|byte| **byte == marker).count())
}
