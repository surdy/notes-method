//! Changes the items of a list in the text of a note.
//!
//! The list is taken apart into its items, with the comment on the line of each, and what is on lines of its own between them. Then it is
//! put together again. An item that stays keeps its bytes and its comment, wherever it goes. A comment on its own line stays where it is
//! among the lines, whatever becomes of the items.

use serde_yaml::Value as Yaml;
use std::collections::HashMap;
use std::ops::Range;

use crate::property_edit::{
    Style, break_after, ending_at, ends_a_line, is_blank_or_comment, json, line_start, value_of,
};

/// An item of a list that changes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    /// The one with this number in the old list.
    Old(usize),
    New(Yaml),
}

/// How the items of an old list are compared with new ones.
pub(crate) struct Matching<'a, I> {
    /// What somebody was told of the old items. An item that comes back like that is the old one. Not used if it has another length.
    pub told: &'a [Yaml],
    /// For each old item what it can be looked up by. None if no new one can be the same.
    pub keys: Vec<Option<Key>>,
    pub key_of: fn(&Yaml) -> Option<Key>,
    /// Whether they are really the same.
    pub is: I,
}

/// Two values that are the same have the same `exact` text. Only numbers that somebody has rounded are looked up by the other one.
pub(crate) struct Key {
    /// With all digits.
    pub exact: String,
    /// With each number as the nearest `f64`.
    pub rounded: String,
    /// For an old value, whether a number in it has more digits than an `f64`. For a new one, whether there is an `f64` in it.
    pub is_rounded: bool,
}

impl Key {
    pub fn of(text: String) -> Self {
        Self {
            rounded: text.clone(),
            exact: text,
            is_rounded: false,
        }
    }

    /// Of a list, or of entries with their names.
    pub fn of_all(parts: impl Iterator<Item = Option<(String, Self)>>) -> Option<Self> {
        let mut parts = parts.collect::<Option<Vec<_>>>()?;
        // The two readers have entries in another order. Items have no name, and stay as they are.
        parts.sort_by(|(one, _), (other, _)| one.cmp(other));
        let all = |text: fn(&Self) -> &str| {
            let texts = parts
                .iter()
                .map(|(name, key)| format!("{name}{}", text(key)));
            format!("[{}]", texts.collect::<Vec<_>>().join(","))
        };
        Some(Self {
            exact: all(|key| &key.exact),
            rounded: all(|key| &key.rounded),
            is_rounded: parts.iter().any(|(_, key)| key.is_rounded),
        })
    }
}

/// The items of the new list. Each takes an old one that is the same, if there is one left: that at the same place, counted from the
/// start or the end, or the first one.
pub(crate) fn same_items(new: &[Yaml], with: Matching<impl Fn(usize, &Yaml) -> bool>) -> Vec<Item> {
    // -0 and 0 are the same number, but not the same text.
    let texts = |all: &[Yaml]| -> Vec<_> { all.iter().map(|it| format!("{it:?}")).collect() };
    let old = with.keys.len();
    let told = match with.told.len() == old {
        true => texts(with.told),
        false => Vec::new(),
    };
    let texts = texts(new);
    let is = |at: usize, to: usize| {
        told.get(at).is_some_and(|told| *told == texts[to]) || (with.is)(at, &new[to])
    };

    let mut is_used = vec![false; old];
    let mut taken: Vec<Option<usize>> = vec![None; new.len()];
    let shorter = old.min(new.len());
    let from_start = (0..shorter).map(|at| (at, at));
    let from_end = (1..=shorter).map(|at| (old - at, new.len() - at));
    for (at, to) in from_start.chain(from_end) {
        if !is_used[at] && taken[to].is_none() && is(at, to) {
            is_used[at] = true;
            taken[to] = Some(at);
        }
    }

    let mut by_told: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, told) in told.iter().enumerate() {
        by_told.entry(told).or_default().push(at);
    }
    let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_rounded: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, key) in with.keys.iter().enumerate() {
        if let Some(key) = key {
            by_key.entry(&key.exact).or_default().push(at);
            if key.is_rounded {
                by_rounded.entry(&key.rounded).or_default().push(at);
            }
        }
    }
    // For each new value the places where it is, and the old items that are the same. Of these, all before the first left are used.
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (to, text) in texts.iter().enumerate() {
        groups.entry(text).or_default().push(to);
    }
    for (text, places) in &groups {
        let one = &new[places[0]];
        if places.iter().any(|to| taken[*to].is_none()) {
            let key = (with.key_of)(one);
            let exact = key.as_ref().and_then(|key| by_key.get(key.exact.as_str()));
            let rounded = key.as_ref().filter(|key| key.is_rounded);
            let rounded = rounded.and_then(|key| by_rounded.get(key.rounded.as_str()));
            let same = exact.into_iter().chain(rounded).flatten().copied();
            let mut left: Vec<_> = same
                .filter(|at| !is_used[*at] && (with.is)(*at, one))
                .chain(by_told.get(text).into_iter().flatten().copied())
                .filter(|at| !is_used[*at])
                .collect();
            left.sort_unstable();
            left.dedup();
            let free = places.iter().filter(|to| taken[**to].is_none());
            for (to, at) in free.copied().collect::<Vec<_>>().into_iter().zip(left) {
                is_used[at] = true;
                taken[to] = Some(at);
            }
        }
        // Those that are the same keep their order.
        let mut order: Vec<_> = places.iter().filter_map(|to| taken[*to]).collect();
        order.sort_unstable();
        let mut order = order.into_iter();
        for to in places {
            if taken[*to].is_some() {
                taken[*to] = order.next();
            }
        }
    }
    let items = taken.into_iter().zip(new);
    items
        .map(|(at, new)| at.map_or_else(|| Item::New(new.clone()), Item::Old))
        .collect()
}

/// The list at `list` with these items, and where it ends. `above` is what is to be between the colon and the list, and `old` has the place
/// of each old value. None if it is written in a way that is not known here.
pub(crate) fn with_items(
    note: &str,
    above: &str,
    list: Range<usize>,
    old: &[Range<usize>],
    items: &[Item],
    style: Style,
    indent: &str,
) -> Option<(usize, String)> {
    match note.as_bytes().get(list.start)? {
        b'[' => {
            let changed = Brackets::read(note, &list, old)?.with(items, style, indent)?;
            Some((list.end, format!("{above}{changed}")))
        }
        b'-' => Lines::read(note, &list, old)?.with(above, items, style),
        _ => None,
    }
}

/// The comments that are on lines of their own in a list. They stay if all of it goes.
pub(crate) fn own_comments(
    note: &str,
    list: &Range<usize>,
    old: &[Range<usize>],
) -> Option<String> {
    let mut comments = String::new();
    match note.as_bytes().get(list.start)? {
        b'[' => {
            let list = Brackets::read(note, list, old)?;
            for line in list.between.iter().flat_map(|it| &it.lines) {
                let line = line.trim_start_matches(['\r', '\n']);
                if !line.trim().is_empty() {
                    comments.push_str(line);
                    comments.push_str(list.line_end);
                }
            }
        }
        b'-' => {
            let lines = Lines::read(note, list, old)?;
            for gap in (0..lines.items.len()).map(|at| lines.gap(at)) {
                comments.push_str(&only_comments(gap));
            }
        }
        _ => return None,
    }
    Some(comments)
}

/// Of whole lines those with a comment.
fn only_comments(lines: &str) -> String {
    let lines = lines.split_inclusive('\n');
    lines.filter(|line| !line.trim().is_empty()).collect()
}

/// A value that is no list, and what is around it.
pub(crate) struct Single {
    /// Behind the colon.
    pub start: usize,
    /// Its tag or anchor, or the value. Before it there can be comments.
    pub value: Range<usize>,
    /// Whether the comment behind it is about the value, and not about the property.
    pub has_comment: bool,
}

impl Single {
    /// A list in place of it, each item on its own line. `Item::Old(0)` is the value. None if that has more than one line.
    pub fn with(
        &self,
        note: &str,
        items: &[Item],
        style: Style,
        indent: &str,
    ) -> Option<(Range<usize>, String)> {
        let written = &note[self.value.clone()];
        let rest = &note[self.value.end..];
        let line_end = rest.find('\n');
        let line_end = line_end.map_or("\n", |at| ending_at(note, self.value.end + at));
        let rest = rest.split(['\n', '\r']).next().unwrap_or_default();
        let comment = match rest.trim_start().starts_with('#') {
            true => rest,
            false => "",
        };

        let mut changed = String::new();
        if items.is_empty() {
            changed.push_str(" []");
        }
        let above = note.get(self.start..self.value.start)?.trim_end();
        changed.push_str(above);
        if !self.has_comment && !comment.is_empty() {
            if !above.is_empty() {
                changed.push_str(line_end);
                changed.push_str(indent);
            }
            changed.push_str(comment);
        }
        for item in items {
            changed.push_str(line_end);
            changed.push_str(indent);
            match item {
                Item::Old(_) if written.contains(['\n', '\r']) || is_blank_or_comment(written) => {
                    return None;
                }
                Item::Old(_) => {
                    changed.push_str("- ");
                    changed.push_str(written);
                    changed.push_str(comment);
                }
                Item::New(new) => changed.push_str(&line_of(new, style, line_end, indent)?),
            }
        }
        Some((self.start..self.value.end + comment.len(), changed))
    }
}

/// What is between the items stays between the same lines. This says for each such place, from before the first old item to behind the last
/// one, before which of the new items it is now.
fn places_between(items: &[Item], old: usize) -> Vec<usize> {
    if items.len() == old && items.iter().all(|item| matches!(item, Item::Old(_))) {
        // They only have another order.
        return (0..=old).collect();
    }
    let kept = items
        .iter()
        .enumerate()
        .filter_map(|(to, item)| match item {
            Item::Old(at) => Some((*at, to)),
            Item::New(_) => None,
        });
    let mut places = Vec::with_capacity(old + 1);
    let mut free = 0;
    for (at, to) in in_order(kept.collect())
        .into_iter()
        .chain([(old, items.len())])
    {
        // One at a time before the new ones, and all others before the next one that did not move.
        while places.len() < at {
            places.push(free.min(to));
            free += 1;
        }
        places.push(to);
        free = to + 1;
    }
    places
}

/// As many of the items as possible that did not move against each other: the longest part of the list in which `at` always gets higher.
fn in_order(items: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    // For each length the item with the lowest `at` at which such a part can end, and for each item the one before it.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::with_capacity(items.len());
    for (number, (at, _)) in items.iter().enumerate() {
        let length = ends.partition_point(|end| items[*end].0 < *at);
        before.push(length.checked_sub(1).map(|it| ends[it]));
        match ends.get_mut(length) {
            Some(end) => *end = number,
            None => ends.push(number),
        }
    }
    let mut longest = Vec::with_capacity(ends.len());
    let mut next = ends.last().copied();
    while let Some(number) = next {
        longest.push(items[number]);
        next = before[number];
    }
    longest.reverse();
    longest
}

/// `- a`, each on lines of its own.
struct Lines<'n> {
    note: &'n str,
    indent: &'n str,
    line_end: &'static str,
    /// Whole lines, with the comment behind the item.
    items: Vec<Range<usize>>,
}

impl<'n> Lines<'n> {
    fn read(note: &'n str, list: &Range<usize>, old: &[Range<usize>]) -> Option<Self> {
        let mut indent = None;
        let mut items: Vec<Range<usize>> = Vec::with_capacity(old.len());
        for value in old {
            let dash = skip(note, items.last().map_or(list.start, |last| last.end));
            let line = line_start(note, dash);
            let before = &note[line..dash];
            if *indent.get_or_insert(before) != before || !note[dash..].starts_with('-') {
                return None;
            }
            let written = note.get(dash..value.end.max(dash + 1))?;
            let end = dash + written.trim_end_matches([' ', '\t', '\n', '\r']).len();
            let mut end = next_line(note, end)?;
            // Empty lines below belong to nobody, unless they are a part of the text.
            if keeps_empty_lines(written) {
                let mut below = end;
                while let Some(next) = next_line(note, below) {
                    if !note[below..next].trim().is_empty() {
                        break;
                    }
                    below = next;
                }
                // At the end of the properties they do not count.
                if !note[below..].starts_with("---") {
                    end = below;
                }
            }
            items.push(line..end);
        }
        let first = items.first()?;
        let line_end = match note[first.clone()].ends_with("\r\n") {
            true => "\r\n",
            false => "\n",
        };
        Some(Self {
            note,
            indent: indent?,
            line_end,
            items,
        })
    }

    /// The lines before this item. Those above the first one do not belong to the list.
    fn gap(&self, at: usize) -> &'n str {
        match at.checked_sub(1).zip(self.items.get(at)) {
            Some((before, item)) => &self.note[self.items[before].end..item.start],
            None => "",
        }
    }

    fn with(&self, above: &str, items: &[Item], style: Style) -> Option<(usize, String)> {
        let end = self.items.last()?.end;
        // Each item has the spaces before it.
        let above = above.trim_end_matches(' ');
        let mut changed = String::new();
        let mut gaps = places_between(items, self.items.len())
            .into_iter()
            .enumerate()
            .peekable();
        for to in 0..=items.len() {
            while let Some((gap, _)) = gaps.next_if(|(_, place)| *place == to) {
                changed.push_str(self.gap(gap));
            }
            match items.get(to) {
                Some(Item::Old(at)) => changed.push_str(&self.note[self.items.get(*at)?.clone()]),
                Some(Item::New(new)) => {
                    changed.push_str(self.indent);
                    changed.push_str(&line_of(new, style, self.line_end, self.indent)?);
                    changed.push_str(self.line_end);
                }
                None => {}
            }
        }
        if !items.is_empty() {
            return Some((end, format!("{above}{changed}")));
        }
        // Behind the colon, or behind the anchor.
        let mark = skip(above, 0);
        let place = match above[mark..].starts_with('&') {
            true => mark + above[mark..].find(|it: char| it.is_whitespace())?,
            false => 0,
        };
        let (before, after) = above.split_at(place);
        Some((end, format!("{before} []{after}{changed}")))
    }
}

/// Where the next line starts.
fn next_line(note: &str, at: usize) -> Option<usize> {
    let end = at + note[at..].find(['\n', '\r'])?;
    Some(end + break_after(note, end).len())
}

/// Whether there is a text below `|+` or `>+` in it, or something that looks like that.
fn keeps_empty_lines(written: &str) -> bool {
    let mut marks = written.match_indices(['|', '>']);
    marks.any(|(at, _)| written.bytes().skip(at + 1).take(2).any(|it| it == b'+'))
}

/// `- a` without its line ending.
fn line_of(new: &Yaml, style: Style, line_end: &str, indent: &str) -> Option<String> {
    if matches!(style, Style::Json) || ends_a_line(new) {
        return Some(format!("- {}", json(new)?));
    }
    let text = serde_yaml::to_string(&[new]).ok()?;
    let text = text.trim_end_matches('\n');
    Some(text.replace('\n', &format!("{line_end}{indent}")))
}

/// `[a, b]`.
struct Brackets<'n> {
    items: Vec<&'n str>,
    /// Before each item, and before the `]`.
    between: Vec<Between<'n>>,
    line_end: &'static str,
}

/// What is between two items, or between a bracket and an item.
struct Between<'n> {
    /// All of it.
    written: &'n str,
    /// Spaces before the comma, on the line of the item.
    after: &'n str,
    has_comma: bool,
    /// The comment on the line of the item or bracket before, with the spaces before it.
    comment: &'n str,
    /// Lines that have no item, with the line ending before each.
    lines: Vec<String>,
    /// What is directly before the next item: spaces, and the line ending if it is on a new line.
    lead: String,
}

impl<'n> Between<'n> {
    fn read(note: &'n str, start: usize) -> Self {
        let end = skip_with_comma(note, start);
        let written = &note[start..end];
        let mut lines = written.split_inclusive('\n');
        let first = lines.next().unwrap_or_default();
        let (first, mut line_end) = without_end(first);
        let hash = first.find('#').unwrap_or(first.len());
        let comma = first[..hash].find(',');
        let spaces = first[..hash].rfind(',').map_or(0, |at| at + 1);
        let mut found = Self {
            written,
            after: comma.map_or("", |at| &first[..at]),
            has_comma: comma.is_some(),
            comment: match hash < first.len() {
                true => &first[spaces..],
                false => "",
            },
            lines: Vec::new(),
            lead: match line_end {
                "" => first[spaces..].to_string(),
                _ => String::new(),
            },
        };
        for line in lines {
            let (line, next_end) = without_end(line);
            let hash = line.find('#').unwrap_or(line.len());
            found.has_comma |= line[..hash].contains(',');
            let is_only_comma = line.trim() == ",";
            let text = format!(
                "{line_end}{}{}",
                line[..hash].replace(',', ""),
                &line[hash..]
            );
            match next_end {
                "" => found.lead = text,
                _ if !is_only_comma => found.lines.push(text),
                _ => {}
            }
            line_end = next_end;
        }
        if written.ends_with('\n') {
            found.lead = line_end.to_string();
        }
        found
    }
}

/// The line and its ending.
fn without_end(line: &str) -> (&str, &'static str) {
    match line.strip_suffix('\n') {
        None => (line, ""),
        Some(line) => match line.strip_suffix('\r') {
            Some(line) => (line, "\r\n"),
            None => (line, "\n"),
        },
    }
}

impl<'n> Brackets<'n> {
    fn read(note: &'n str, list: &Range<usize>, old: &[Range<usize>]) -> Option<Self> {
        let mut found = Self {
            items: Vec::with_capacity(old.len()),
            between: Vec::with_capacity(old.len() + 1),
            line_end: match note.get(list.clone())?.contains("\r\n") {
                true => "\r\n",
                false => "\n",
            },
        };
        let mut at = list.start + 1;
        for number in 0..=old.len() {
            let between = Between::read(note, at);
            let start = at + between.written.len();
            found.between.push(between);
            if note[start..].starts_with(']') != (number == old.len()) {
                return None;
            }
            match old.get(number) {
                Some(value) => {
                    let item = note.get(start..value.end)?;
                    let item = item.trim_end_matches([' ', '\t', '\n', '\r']);
                    found.items.push(item);
                    at = start + item.len();
                }
                None if start + 1 != list.end => return None,
                None => {}
            }
        }
        Some(found)
    }

    /// `indent` is that of the name.
    fn with(&self, items: &[Item], style: Style, indent: &str) -> Option<String> {
        let count = self.items.len();
        let places = places_between(items, count);
        let first = &self.between[0];
        let last = &self.between[count];
        let has_lines = self.between.iter().any(|it| !it.lines.is_empty());
        if items.is_empty() && !has_lines && first.comment.is_empty() {
            return Some("[]".to_string());
        }
        // How the items are put behind each other.
        let lead = match &self.between[count.saturating_sub(1)].lead {
            lead if count > 1 || lead.contains('\n') => lead,
            _ => " ",
        };

        let mut changed = String::from("[");
        let mut gaps = 0;
        for to in 0..=items.len() {
            let before = to.checked_sub(1).map(|before| &items[before]);
            let next = items.get(to);
            let start = gaps;
            while places.get(gaps) == Some(&to) {
                gaps += 1;
            }
            let own_lines = || (start..gaps).filter(|gap| !self.between[*gap].lines.is_empty());
            // Between two that were next to each other, all stays.
            let as_before = match (before, next) {
                (None, Some(Item::Old(0))) => Some(0),
                (Some(Item::Old(before)), Some(Item::Old(next))) if before + 1 == *next => {
                    Some(*next)
                }
                (Some(Item::Old(before)), None) if before + 1 == count => Some(count),
                _ => None,
            };
            let as_before = as_before.filter(|at| {
                let own = Some(*at).filter(|at| !self.between[*at].lines.is_empty());
                own_lines().eq(own)
            });
            if let Some(at) = as_before {
                changed.push_str(self.between[at].written);
            } else {
                let behind = match before {
                    Some(Item::Old(at)) => Some(self.between.get(at + 1)?),
                    _ => None,
                };
                if before.is_some() && (next.is_some() || last.has_comma) {
                    changed.push_str(behind.map_or("", |it| it.after));
                    changed.push(',');
                }
                let comment = match before {
                    None => first.comment,
                    Some(_) => behind.map_or("", |it| it.comment),
                };
                changed.push_str(comment);
                let mut is_comment = !comment.is_empty();
                for line in own_lines().flat_map(|gap| &self.between[gap].lines) {
                    changed.push_str(line);
                    is_comment = true;
                }
                let lead = match next {
                    None => &last.lead,
                    Some(_) if to == 0 => &first.lead,
                    Some(Item::Old(at)) if *at > 0 => &self.between[*at].lead,
                    Some(_) => lead,
                };
                // A comment goes to the end of its line.
                if is_comment && !lead.contains('\n') {
                    changed.push_str(self.line_end);
                    // The line has to be further in than the name.
                    for _ in lead.len()..=indent.len() {
                        changed.push(' ');
                    }
                }
                changed.push_str(lead);
            }
            match next {
                Some(Item::Old(at)) => changed.push_str(self.items.get(*at)?),
                Some(Item::New(new)) => changed.push_str(&in_line(new, style)?),
                None => {}
            }
        }
        changed.push(']');
        Some(changed)
    }
}

/// A value between brackets.
fn in_line(new: &Yaml, style: Style) -> Option<String> {
    let is_single = !matches!(new, Yaml::Sequence(_) | Yaml::Mapping(_) | Yaml::Tagged(_));
    if is_single && matches!(style, Style::Yaml) {
        let value = value_of(new, style)?;
        let value = value.trim_start();
        let is_quoted = value.starts_with(['\'', '"']);
        if !value.contains('\n') && (is_quoted || !value.contains([',', '[', ']', '{', '}', ':'])) {
            return Some(value.to_string());
        }
    }
    json(new)
}

/// The next place that is no space and not in a comment.
pub(crate) fn skip(note: &str, start: usize) -> usize {
    let mut rest = &note[start..];
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\n', '\r']);
        rest = match rest.as_bytes().first() {
            Some(b'#') => rest.trim_start_matches(|it| !matches!(it, '\n' | '\r')),
            _ => return note.len() - rest.len(),
        };
    }
}

/// [`skip`], also over one comma.
fn skip_with_comma(note: &str, start: usize) -> usize {
    let at = skip(note, start);
    match note[at..].starts_with(',') {
        true => skip(note, at + 1),
        false => at,
    }
}
