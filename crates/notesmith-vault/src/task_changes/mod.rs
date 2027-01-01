//! What the tasks from the tree (#325) change in a vault: which tasks the lists of before did not have, which they had and
//! which are none, and why. `notesmith vault task-changes` reports it, and the tests see to it that every difference has a reason.
//!
//! "Before" is [`tasks_before`], "now" is [`extract`]. All of this can go when nobody comes from a version of before any more.

mod before;

use crate::syntax::extract;
use notesmith_core::{Task, TaskStatusMap};
use notesmith_ofm::{Document, Kind, NodeId, Refusal, parse};
use std::collections::BTreeMap;
use std::ops::Range;

pub use before::parse_tasks as tasks_before;

/// Why a task is new, gone or another one. If there are several reasons, it is the first one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// New.
    InCallout,
    /// New.
    InQuote,
    /// New.
    InFootnote,
    /// New: `1. [ ]`.
    Numbered,
    /// New: `* [ ]` or `+ [ ]`.
    OtherMarker,
    /// New: there is `code` in its line, or one begins there.
    HasCode,
    /// New: a tab or several spaces, where the lists wanted one space.
    OtherSpace,
    /// New: the second box on a line, or one behind something that is not text, such as a comment.
    SeveralOnLine,
    /// New: for Obsidian the properties end sooner.
    BelowProperties,
    /// New: something above it looked like the start of code, and is none.
    NoCodeAbove,
    /// Gone.
    InComment,
    /// Gone.
    InHtml,
    /// Gone.
    InFormula,
    /// Gone: code, most often because it is indented by four spaces or more.
    InCode,
    /// Gone: Obsidian has the properties of the note there.
    InProperties,
    /// Gone: an emoji in the box.
    Emoji,
    /// Gone: a space that Obsidian takes for text, such as a no-break space, is before the marker.
    SpaceIsText,
    /// Gone: it goes on with the text above, as it is indented too far for a list.
    GoesOn,
    /// Both have it, but with another text or other fields: `[[a:: b]]` and `\[a:: b]` are none, and one in `code` neither.
    OtherText,
    /// Only here does a CR alone end a line. This is the reason only if nothing else explains it.
    LoneCr,
    /// Gone: the parser refuses the whole note.
    TooLarge,
    /// Gone: a part of the note is too deep to be read, and nobody knows whether this is in it.
    TooDeep,
    /// None of these. There should not be any.
    Unknown,
}

impl Why {
    /// For people.
    pub fn text(self) -> &'static str {
        match self {
            Self::InCallout => "in a callout",
            Self::InQuote => "in a quote",
            Self::InFootnote => "in a footnote",
            Self::Numbered => "in a numbered list, `1. [ ]`",
            Self::OtherMarker => "with `*` or `+` instead of `-`",
            Self::HasCode => "with `code` in its line",
            Self::OtherSpace => "with a tab or several spaces beside the box",
            Self::SeveralOnLine => "not the first thing on its line",
            Self::BelowProperties => "where the properties end sooner",
            Self::NoCodeAbove => "below something that looked like the start of code",
            Self::InComment => "in a comment",
            Self::InHtml => "in HTML",
            Self::InFormula => "in a formula",
            Self::InCode => "is code, most often because of its indentation",
            Self::InProperties => "in the properties",
            Self::Emoji => "with an emoji in its box",
            Self::SpaceIsText => "behind a special space, such as a no-break space",
            Self::GoesOn => "goes on with the text above, as it is indented too far",
            Self::OtherText => "with another text or other fields",
            Self::LoneCr => "in a line that a CR without LF ends",
            Self::TooLarge => "in a note that is too large to be read as Obsidian does",
            Self::TooDeep => "in a note with a part that is nested too deep to be read",
            Self::Unknown => "for another reason",
        }
    }
}

/// A task that is not the same in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// In the file.
    pub line: usize,
    /// Of the character in its box, in bytes of the file.
    pub mark: usize,
    /// Whether it was in the lists.
    pub was: bool,
    /// Whether it is now. If both, its text or its fields are others.
    pub is: bool,
    /// Whether its status is an open one.
    pub is_open: bool,
    /// The first reason.
    pub why: Why,
}

/// The tasks of one note, before and now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// How many there were.
    pub before: usize,
    /// How many there are.
    pub now: usize,
    /// How many are in both, but had the number of another line, because lines were counted without the properties.
    pub moved: usize,
    /// The same, but because a CR alone ends a line, above it or in the properties.
    pub moved_by_cr: usize,
    /// If so, the note has no tasks any more, and all that it had are among the changes.
    pub refused: Option<Refusal>,
    /// In the order of the note.
    pub changes: Vec<Change>,
}

/// Compares both ways for one note.
pub fn compare(content: &str, statuses: &TaskStatusMap) -> Changes {
    let (_, body) = crate::index_changes::before::extract_frontmatter(content);
    let start = content.len() - body.len();
    let old = tasks_before(body, statuses);
    let above = content[..start].matches('\n').count();
    let tree = match parse(content) {
        Ok(tree) => tree,
        Err(refusal) => {
            let gone = old.iter().map(|task| Change {
                line: task.position.line + above,
                mark: start + task.mark,
                was: true,
                is: false,
                is_open: task.status_group.is_open(),
                why: Why::TooLarge,
            });
            return Changes {
                before: old.len(),
                changes: gone.collect(),
                refused: Some(refusal),
                ..Changes::default()
            };
        }
    };
    let new = extract(&tree, statuses).tasks;
    let mut found = Changes {
        before: old.len(),
        now: new.len(),
        ..Changes::default()
    };
    // By the place of the box, as a line can have several.
    let mut old: BTreeMap<usize, Task> = old
        .into_iter()
        .map(|mut task| {
            task.position.offset += start;
            (task.mark + start, task)
        })
        .collect();
    let taken = Taken::new(&tree);
    let first_code = content.find(['`', '~']).unwrap_or(content.len());
    let mut last_line = None;
    let marks = tree.walk().filter(|id| tree.kind(*id) == Kind::TaskMark);
    for (it, id) in new.iter().zip(marks) {
        let is_first = last_line.replace(it.task.position.offset) != Some(it.task.position.offset);
        let was = old.remove(&it.mark.start);
        let why = match &was {
            Some(was) => {
                let line = it.task.position.line;
                if line != was.position.line + above {
                    found.moved_by_cr += 1;
                } else if above > 0 {
                    found.moved += 1;
                }
                let is_same =
                    was.content == it.task.content && was.inline_fields == it.task.inline_fields;
                if is_same {
                    continue;
                }
                // The line up to the CR, read as before: is that the same as now?
                let cut = &content[line_at(content, it.mark.start).start..];
                let cut = cut.split(['\r', '\n']).next().unwrap_or_default();
                let cut = tasks_before(cut, statuses);
                if has_lone_cr(content, it.mark.start)
                    && cut.iter().any(|cut| {
                        cut.content == it.task.content && cut.inline_fields == it.task.inline_fields
                    })
                {
                    Why::LoneCr
                } else {
                    Why::OtherText
                }
            }
            None if !is_first => why_new(&tree, content, id).unwrap_or(Why::SeveralOnLine),
            None => why_new(&tree, content, id).unwrap_or_else(|| {
                let line = line_at(content, it.mark.start);
                if it.mark.start < start {
                    Why::BelowProperties
                } else if content[line.clone()].contains('`') {
                    Why::HasCode
                } else if first_code < line.start {
                    Why::NoCodeAbove
                } else if has_lone_cr(content, it.mark.start) {
                    Why::LoneCr
                } else {
                    Why::Unknown
                }
            }),
        };
        found.changes.push(Change {
            line: it.task.position.line,
            mark: it.mark.start,
            was: was.is_some(),
            is: true,
            is_open: it.task.status_group.is_open(),
            why,
        });
    }
    for (mark, task) in old {
        found.changes.push(Change {
            line: task.position.line + above,
            mark,
            was: true,
            is: false,
            is_open: task.status_group.is_open(),
            why: why_gone(&tree, &taken, content, task.position.offset, mark),
        });
    }
    found.changes.sort_by_key(|it| it.mark);
    found
}

/// The line with this byte, for which only LF ends one.
fn line_at(content: &str, at: usize) -> Range<usize> {
    let start = content[..at].rfind('\n').map_or(0, |it| it + 1);
    let end = content[at..].find('\n').map_or(content.len(), |it| at + it);
    start..end
}

fn has_lone_cr(content: &str, at: usize) -> bool {
    let line = &content[line_at(content, at)];
    line.trim_end_matches('\r').contains('\r')
}

/// If the box and what is around it say why.
fn why_new(tree: &Document, content: &str, id: NodeId) -> Option<Why> {
    let mark = tree.span(id);
    let mut around = tree.parent(id);
    // That of the item is right above that of its mark.
    let item = around.map_or(mark.start, |id| tree.span(id).start);
    while let Some(id) = around {
        match tree.kind(id) {
            Kind::Callout(_) => return Some(Why::InCallout),
            Kind::Quote => return Some(Why::InQuote),
            Kind::FootnoteDefinition => return Some(Why::InFootnote),
            _ => around = tree.parent(id),
        }
    }
    let marker = &content[item..];
    let line = line_at(content, mark.start);
    let before = &content[line.start..item];
    let before_cr = before.rfind('\r');
    if marker.starts_with(|it: char| it.is_ascii_digit()) {
        Some(Why::Numbered)
    } else if marker.starts_with(['*', '+']) {
        Some(Why::OtherMarker)
    } else if !before[before_cr.map_or(0, |it| it + 1)..].trim().is_empty() {
        Some(Why::SeveralOnLine)
    } else if !(marker.starts_with("- [") && content[mark.end..].starts_with("] ")) {
        Some(Why::OtherSpace)
    } else if before_cr.is_some() {
        Some(Why::LoneCr)
    } else {
        None
    }
}

fn why_gone(tree: &Document, taken: &Taken, content: &str, line: usize, mark: usize) -> Why {
    let marker = mark - "- [".len();
    if let Some(why) = taken.at(marker) {
        why
    } else if tree.is_cut_off() {
        Why::TooDeep
    } else if content[line..marker].contains(|it| !matches!(it, ' ' | '\t')) {
        Why::SpaceIsText
    } else if content[mark..]
        .chars()
        .next()
        .is_some_and(|it| it.len_utf16() > 1)
    {
        Why::Emoji
    } else if marker > line {
        Why::GoesOn
    } else if has_lone_cr(content, mark) {
        Why::LoneCr
    } else {
        Why::Unknown
    }
}

/// What has no list in it, in the order of the note. None is in another one.
struct Taken(Vec<(Range<usize>, Why)>);

impl Taken {
    fn new(tree: &Document) -> Self {
        let mut taken: Vec<(Range<usize>, Why)> = Vec::new();
        for id in tree.walk() {
            let why = match tree.kind(id) {
                Kind::Frontmatter => Why::InProperties,
                Kind::IndentedCode | Kind::FencedCode | Kind::CodeSpan => Why::InCode,
                Kind::Html | Kind::InlineHtml => Why::InHtml,
                Kind::Comment => Why::InComment,
                Kind::Math { .. } | Kind::MathBlock => Why::InFormula,
                _ => continue,
            };
            let span = tree.span(id);
            if taken.last().is_none_or(|last| last.0.end <= span.start) {
                taken.push((span, why));
            }
        }
        Self(taken)
    }

    fn at(&self, byte: usize) -> Option<Why> {
        let before = self.0.partition_point(|(span, _)| span.start <= byte);
        let (span, why) = self.0.get(before.checked_sub(1)?)?;
        span.contains(&byte).then_some(*why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `+` for a new one, `-` for one that is gone, `~` for another text.
    fn changes(text: &str) -> Vec<(char, usize, Why)> {
        let found = compare(text, &TaskStatusMap::default()).changes;
        let sign = |it: &Change| match (it.was, it.is) {
            (false, true) => '+',
            (true, false) => '-',
            _ => '~',
        };
        found.iter().map(|it| (sign(it), it.line, it.why)).collect()
    }

    #[test]
    fn every_reason_has_its_example() {
        for (text, sign, why) in [
            ("> [!todo]\n> 1. [ ] a", '+', Why::InCallout),
            ("> - [ ] a", '+', Why::InQuote),
            ("b[^1]\n\n[^1]: - [ ] a", '+', Why::InFootnote),
            ("1. [ ] a `b`", '+', Why::Numbered),
            ("* [ ] a", '+', Why::OtherMarker),
            ("- [ ] a `b`", '+', Why::HasCode),
            ("-   [ ] a", '+', Why::OtherSpace),
            ("- [ ]\ta", '+', Why::OtherSpace),
            ("- - [ ] a", '+', Why::SeveralOnLine),
            ("---\na: b\n--- \n- [ ] a\n---\n", '+', Why::BelowProperties),
            ("a ` b\n\n- [ ] c\n\nd ` e", '+', Why::NoCodeAbove),
            ("%%\n- [ ] a\n%%", '-', Why::InComment),
            ("<div>\n- [ ] a\n</div>", '-', Why::InHtml),
            ("$$\n- [ ] a\n$$", '-', Why::InFormula),
            ("a\n\n    - [ ] b", '-', Why::InCode),
            ("- [\u{1f389}] a", '-', Why::Emoji),
            ("\u{a0}- [ ] a", '-', Why::SpaceIsText),
            ("a\n    - [ ] b", '-', Why::GoesOn),
            ("- [ ] a [[b:: c]]", '~', Why::OtherText),
            ("- [ ] a\rb", '~', Why::LoneCr),
        ] {
            let found = changes(text);
            let is_it = matches!(found[..], [(its, _, it)] if (its, it) == (sign, why));
            assert!(is_it, "{text:?} {found:?}");
        }
        assert!(changes("- [ ] a\n  - [x] b [c:: d]\n").is_empty());
    }

    #[test]
    fn counts_and_lines() {
        let text = "---\na: b\n---\n- [ ] a\n- [x] b\n* [x] c\n%%\n- [ ] d\n%%\n";
        let found = compare(text, &TaskStatusMap::default());
        assert_eq!((found.before, found.now, found.moved), (3, 3, 2));
        let [new, gone] = found.changes[..] else {
            panic!("{found:?}");
        };
        assert_eq!(
            (new.line, new.is_open, new.why),
            (6, false, Why::OtherMarker)
        );
        assert_eq!(
            (gone.line, gone.is_open, gone.why),
            (8, true, Why::InComment)
        );
        let long = format!("---\na: [b]\n---\n- [ ] a\n{}", "\n".repeat((1 << 22) + 1));
        let refused = compare(&long, &TaskStatusMap::default());
        assert_eq!((refused.before, refused.now, refused.moved), (1, 0, 0));
        assert_eq!(refused.refused, Some(Refusal::TooManyLines));
        let gone = Change {
            line: 4,
            mark: 18,
            was: true,
            is: false,
            is_open: true,
            why: Why::TooLarge,
        };
        assert_eq!(refused.changes, [gone]);
    }

    #[test]
    fn what_may_be_too_deep_says_so() {
        let deep = |count: usize| {
            let lines = (0..count).map(|it| format!("{}- [ ] a\n", "  ".repeat(it)));
            let mut found = changes(&lines.collect::<String>());
            found.dedup_by_key(|it| (it.0, it.2));
            found.iter().map(|it| (it.0, it.2)).collect::<Vec<_>>()
        };
        assert_eq!(deep(20), []);
        assert_eq!(deep(250), [('-', Why::TooDeep)]);
    }

    #[test]
    fn a_lone_cr_is_blamed_only_if_nothing_else_explains_it() {
        for (text, wanted) in [
            ("-  [x] a\rb\n", vec![('+', 1, Why::OtherSpace)]),
            ("- [ ] a `b`\rc\n", vec![('+', 1, Why::HasCode)]),
            ("\u{a0}- [ ] a\rb\n", vec![('-', 1, Why::SpaceIsText)]),
            ("- [\u{1f600}] a\rb\n", vec![('-', 1, Why::Emoji)]),
            ("p\n    - [ ] a\rb\n", vec![('-', 2, Why::GoesOn)]),
            ("p\r- - [ ] a\n", vec![('+', 2, Why::SeveralOnLine)]),
            ("p\r- [ ] a\n", vec![('+', 2, Why::LoneCr)]),
            ("p `c`\r- [ ] a\n", vec![('+', 2, Why::LoneCr)]),
            ("- [ ] a\rb\n", vec![('~', 1, Why::LoneCr)]),
            ("- [ ] a [b:: c]\r[d:: e]\n", vec![('~', 1, Why::LoneCr)]),
            ("- [ ] a [[b:: c]]\rd\n", vec![('~', 1, Why::OtherText)]),
        ] {
            assert_eq!(changes(text), wanted, "{text:?}");
        }
    }

    #[test]
    fn another_line_number_has_the_right_reason() {
        for (text, moved, moved_by_cr) in [
            ("- [ ] a\n- [ ] b\n", 0, 0),
            ("---\na: b\n---\n- [ ] a\n- [ ] b\n", 2, 0),
            ("- [ ] a\rb\n- [ ] c\n", 0, 1),
            ("---\na: b\n---\n- [ ] a\rb\n- [ ] c\n", 1, 1),
        ] {
            let found = compare(text, &TaskStatusMap::default());
            assert_eq!(
                (found.moved, found.moved_by_cr),
                (moved, moved_by_cr),
                "{text:?}"
            );
        }
    }
}
