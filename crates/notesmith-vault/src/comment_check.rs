//! Finds the comments in the properties of a note, to see after a change whether all of them are still there.
//!
//! This is not used to make a change, and knows nothing of how one is made. So a mistake there is found here, and becomes a refusal.

use notesmith_ofm::properties::{Data, Value};
use std::collections::HashMap;
use std::ops::Range;

pub(crate) struct Comment<'n> {
    pub start: usize,
    /// Up to the line feed. For some programs a comment ends at a CR alone, and for others it does not. So what is behind one counts, and a
    /// change of that is one of the comment.
    pub text: &'n str,
}

/// All comments in this part of a note, which has these names and values. None if nobody can say where they are.
pub(crate) fn comments<'n>(
    note: &'n str,
    properties: Range<usize>,
    entries: impl Iterator<Item = (Value<'n>, Value<'n>)>,
) -> Option<Vec<Comment<'n>>> {
    // In these a `#` is a part of a text.
    let mut texts = Vec::new();
    for (key, value) in entries {
        add_name(note, key, &mut texts)?;
        add_texts(note, value, &mut texts)?;
    }
    texts.sort_unstable_by_key(|text| text.start);

    let mut found = Vec::new();
    let mut texts = texts.into_iter().peekable();
    let mut at = properties.start;
    while at < properties.end {
        while texts.next_if(|text| text.end <= at).is_some() {}
        let text = texts.peek().cloned();
        let until = text.as_ref().map_or(properties.end, |text| text.start);
        let start = match mark_in(&note[at..until.max(at)]) {
            Some(mark) => Some(at + mark),
            None => text.as_ref().and_then(|text| behind_sign(note, text)),
        };
        if let Some(start) = start {
            let line = note[start..properties.end].split('\n').next();
            let line = line.unwrap_or_default();
            found.push(Comment {
                start,
                text: line.strip_suffix('\r').unwrap_or(line),
            });
            at = start + line.len();
            if text.as_ref().is_none_or(|text| start < text.start) {
                continue;
            }
        }
        at = text.map_or(properties.end, |text| text.end.max(at));
    }
    Some(found)
}

/// The places of the names and of the values that have no others in them.
fn add_texts(note: &str, value: Value, texts: &mut Vec<Range<usize>>) -> Option<()> {
    let span = value.span();
    let is_alias = note[span.start..].starts_with('*');
    match value.data() {
        Data::List(items) if !is_alias => {
            for item in items {
                add_texts(note, item, texts)?;
            }
        }
        Data::Mapping(entries) if !is_alias => {
            for (key, value) in entries {
                add_name(note, key, texts)?;
                add_texts(note, value, texts)?;
            }
        }
        _ if span.is_empty() => {}
        _ => texts.push(span),
    }
    Some(())
}

/// A name can be a list, or have entries. The parser does not tell what is in it, so there a `#` can be anything.
fn add_name(note: &str, name: Value, texts: &mut Vec<Range<usize>>) -> Option<()> {
    let written = note.get(name.span())?;
    if written.contains(['\n', '\r']) && written.contains('#') {
        return None;
    }
    texts.push(name.span());
    Some(())
}

/// The first `#` between values that is not in a tag or in the name of an anchor.
fn mark_in(between: &str) -> Option<usize> {
    let mut is_name = false;
    between.bytes().position(|byte| {
        match byte {
            b'&' | b'!' => is_name = true,
            b' ' | b'\t' | b'\n' | b'\r' | b',' | b'[' | b'{' => is_name = false,
            _ => {}
        }
        byte == b'#' && !is_name
    })
}

/// A comment behind the `|` or `>` above a text.
fn behind_sign(note: &str, text: &Range<usize>) -> Option<usize> {
    let written = &note[text.clone()];
    let first = written.split('\n').next()?;
    let mark = first.starts_with(['|', '>']).then(|| first.find('#'));
    Some(text.start + mark??)
}

/// Where comments may go away with a change.
#[derive(Default)]
pub(crate) struct Going {
    /// All comments that start here.
    all: Vec<Range<usize>>,
    /// Those that are behind something on their line. None that has a line of its own.
    behind: Vec<Range<usize>>,
}

impl Going {
    /// All from here to the end of the line on which `written` ends.
    pub fn with_lines(&mut self, note: &str, written: Range<usize>) {
        self.all.push(to_line_end(note, written, note.len()));
    }

    /// [`Self::with_lines`], but only those that are behind something.
    pub fn behind(&mut self, note: &str, written: Range<usize>) {
        self.behind.push(to_line_end(note, written, note.len()));
    }

    /// As [`Self::behind`], but only up to the end of `written`.
    pub fn within(&mut self, written: Range<usize>) {
        self.behind.push(written);
    }

    /// Those in the items that do not stay, and behind them. `list` is a list that is written here, with the places of its values.
    pub fn with_items(
        &mut self,
        note: &str,
        list: &Range<usize>,
        values: &[Range<usize>],
        stays: impl Fn(usize) -> bool,
    ) {
        let is_block = note[list.start..].starts_with('-');
        let mut before = list.start;
        for (at, value) in values.iter().enumerate() {
            let start = match is_block && at > 0 {
                // The first line that is no comment has the dash.
                true => dash_after(note, before, value.start),
                false if is_block => list.start,
                false => value.start,
            };
            before = value.end;
            if stays(at) {
                continue;
            }
            let next = match is_block {
                true => note.len(),
                false => values.get(at + 1).map_or(list.end, |next| next.start),
            };
            self.all.push(to_line_end(note, start..value.end, next));
        }
    }

    pub fn sort(&mut self) {
        self.all.sort_unstable_by_key(|place| place.start);
        self.behind.sort_unstable_by_key(|place| place.start);
    }

    /// Once all places are known and in order.
    pub fn has(&self, note: &str, comment: &Comment) -> bool {
        let is_in = |places: &[Range<usize>]| {
            let after = places.partition_point(|place| place.start <= comment.start);
            after > 0 && places[after - 1].contains(&comment.start)
        };
        let line = note[..comment.start].rsplit(['\n', '\r']).next();
        let is_alone = line.is_none_or(|line| line.trim().is_empty());
        is_in(&self.all) || !is_alone && is_in(&self.behind)
    }
}

/// Up to the end of the line on which `written` ends, but not further than `limit`. All items of a list can be on one line, so nothing behind
/// that is read.
pub(crate) fn to_line_end(note: &str, written: Range<usize>, limit: usize) -> Range<usize> {
    let text = note[written.clone()].trim_end_matches([' ', '\t', '\n', '\r']);
    let end = written.start + text.len();
    let rest = note[end..limit.max(end)]
        .split(['\n', '\r'])
        .next()
        .unwrap_or_default();
    written.start..end + rest.len()
}

fn dash_after(note: &str, before: usize, value: usize) -> usize {
    let mut at = before;
    for line in note[before..value].split_inclusive(['\n', '\r']) {
        let text = line.trim_start_matches(' ');
        if text.starts_with('-') {
            return at + line.len() - text.len();
        }
        at += line.len();
    }
    value
}

/// Whether the new comments are the old ones, each as often as before. Of those that may go, some or all can be missing.
pub(crate) fn has_all(note: &str, old: &[Comment], mut going: Going, new: &[Comment]) -> bool {
    going.sort();
    // For each text how many may be left and how many must be.
    let mut left: HashMap<&str, (usize, usize)> = HashMap::new();
    for comment in old {
        let (may, must) = left.entry(comment.text).or_default();
        *may += 1;
        *must += usize::from(!going.has(note, comment));
    }
    for comment in new {
        match left.get_mut(comment.text) {
            Some((may, must)) if *may > 0 => {
                *may -= 1;
                *must = must.saturating_sub(1);
            }
            _ => return false,
        }
    }
    left.values().all(|(_, must)| *must == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use notesmith_ofm::{NoFiles, metadata};

    /// The comments of these properties, as they are found.
    fn found(properties: &str) -> Vec<String> {
        let note = format!("---\n{properties}\n---\n");
        let tree = notesmith_ofm::parse(&note).unwrap();
        let read = metadata::extract(&tree, "", &NoFiles).unwrap();
        let read = read.frontmatter.unwrap().properties.unwrap();
        let found = comments(&note, 4..note.len() - 4, read.iter());
        let found = found.unwrap_or_default();
        found.iter().map(|it| it.text.to_string()).collect()
    }

    #[test]
    fn each_comment_has_to_be_there_as_often_as_before() {
        let all = |texts: &[&'static str]| -> Vec<Comment> {
            let all = texts.iter().enumerate();
            all.map(|(start, text)| Comment { start, text }).collect()
        };
        let old = all(&["# a", "# b", "# a"]);
        for (new, may_go, is_right) in [
            (&["# b", "# a", "# a"][..], 0..0, true),
            (&["# b", "# a"], 0..0, false),
            (&["# b", "# a"], 0..1, true),
            (&["# b", "# a"], 1..2, false),
            (&["# b", "# a", "# a"], 0..1, true),
            (&["# b", "# a", "# a", "# a"], 0..1, false),
            (&["# b", "# a", "# a b"], 0..1, false),
            (&["# a", "# a"], 0..1, false),
        ] {
            let going = Going {
                all: vec![may_go],
                behind: Vec::new(),
            };
            assert_eq!(has_all("xxx", &old, going, &all(new)), is_right, "{new:?}");
        }
    }

    #[test]
    fn a_comment_is_found_wherever_it_is() {
        for (properties, wanted) in [
            (
                "# 1\na: b # 2\n  # 3\n# 4",
                &["# 1", "# 2", "# 3", "# 4"][..],
            ),
            ("a: b#c\n'd #e': \"f # g\" # h #i", &["# h #i"]),
            ("a: b\n  c # 1\nd: 'e\n  # f' # 2", &["# 1", "# 2"]),
            ("a: | # 1 #\n  # t\n  u # v\n# 2\nb: c", &["# 1 #", "# 2"]),
            ("a: >-\n  # t\n\n  # 1\nb: c", &[]),
            ("a:\n- | # 1\n  # t\n # 2\n- b", &["# 1", "# 2"]),
            ("a: &b#c !d#e # 1\n  f\ng: *b#c # 2", &["# 1", "# 2"]),
            (
                "a: [ # 1\n  'b#', # 2\n  # 3\n  {c: d, # 4\n  e: f}] # 5",
                &["# 1", "# 2", "# 3", "# 4", "# 5"],
            ),
            (
                "a:\n- &b # 1\n  c # 2\n- # 3\n- - d # 4\n  - e: '#' # 5",
                &["# 1", "# 2", "# 3", "# 4", "# 5"],
            ),
            ("a: # 1\nb: ~ # 2\nc: !t # 3\nd:", &["# 1", "# 2", "# 3"]),
            // In such a name nobody knows.
            ("a: {? [b, # 1\n  c]: d} # 2", &[]),
            ("a: {? [b, c]: d} # 1", &["# 1"]),
            // What comes after a CR alone is a part of it.
            ("a: # 1\r b\nc: d # 2\r\ne: f", &["# 1\r b", "# 2"]),
        ] {
            assert_eq!(found(properties), wanted, "{properties:?}");
        }
    }
}
