//! The properties of a note: the values of its YAML, each with its place.

use crate::source::{Steps, offset};
use crate::yaml::{Budget, Read, Stop, plain_value, push};
use std::cmp::Ordering;
use std::fmt::{self, Write};
use std::ops::Range;

/// All of them, with their keys in the order that Obsidian has. That is the one of the note, but whole numbers
/// come first, from the lowest up, as in any object of JavaScript.
///
/// Made by [`crate::metadata::extract`]. It is flat, so dropping it takes no stack, however deep the values are.
#[derive(Clone, PartialEq)]
pub struct Properties<'s> {
    source: &'s str,
    nodes: Vec<Node>,
    /// The parts of all lists and mappings, together for each. In a list both are the same.
    parts: Vec<[u32; 2]>,
    /// Texts that are not in the note as they are.
    texts: Vec<String>,
    /// Of those that have an anchor or a tag, in the order of their numbers.
    marks: Vec<(u32, MarkPlaces)>,
    /// What a key was that is a list or a mapping, by the number of its name in [`Properties::texts`], in their order.
    blocks: Vec<(u32, Kept)>,
    /// Bytes in names of keys that are lists or mappings.
    names: usize,
    root: u32,
    budget: Budget,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Node {
    kept: Kept,
    start: u32,
    end: u32,
    /// Nodes that it stands for, with all that aliases in it stand for. A long text counts for more.
    size: u32,
    depth: u16,
    /// Of a key, what it was before it became a name.
    was: Was,
    /// [`HAS_TEXT`] and [`IS_ALIAS`].
    is: u8,
}

/// It is a text, a number or the like, or has one in it.
const HAS_TEXT: u8 = 1;
/// It stands for another.
const IS_ALIAS: u8 = 2;

impl Node {
    fn is_alias(&self) -> bool {
        self.is & IS_ALIAS != 0
    }

    /// And was none of the others before it became a key. An alias is written as it is, however long its name is.
    fn is_text(&self) -> bool {
        let is_text = matches!(self.kept, Kept::There(_) | Kept::Own(_));
        is_text && !self.is_alias() && matches!(self.was, Was::Text | Was::Other)
    }
}

/// Where its anchor and its tag are.
pub(crate) type MarkPlaces = [Option<[u32; 2]>; 2];

/// Only keys of one kind can be the same. Two that are not give the same name, of which the last counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Was {
    Null,
    Bool,
    Number,
    Text,
    /// A list or a mapping. None of these is the same as another.
    Block,
    /// Nor of these: it was not a number, or is no key.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kept {
    Null,
    Bool(bool),
    Number(f64),
    /// In the note.
    There([u32; 2]),
    /// In [`Properties::texts`].
    Own(u32),
    /// The first of its parts, and how many it has.
    List([u32; 2]),
    Mapping([u32; 2]),
}

impl Kept {
    pub(crate) fn there(range: Range<usize>) -> Self {
        Self::There([offset(range.start), offset(range.end)])
    }
}

/// A property, an item, or a key.
#[derive(Clone, Copy)]
pub struct Value<'a> {
    all: &'a Properties<'a>,
    id: u32,
}

/// What a [`Value`] is.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Data<'a> {
    /// Also if nothing is there.
    Null,
    /// `true` or `false`, but not `yes` or `on`.
    Bool(bool),
    /// JavaScript has no other numbers than these, so large ones are not exact, and -0 is not 0.
    Number(f64),
    /// Anything else, such as a date or a time.
    Text(&'a str),
    /// `- a`, or `[a]`.
    List(List<'a>),
    /// `a: b`, or `{a: b}`.
    Mapping(Mapping<'a>),
}

/// The items of a list.
#[derive(Clone)]
pub struct List<'a> {
    all: &'a Properties<'a>,
    parts: std::slice::Iter<'a, [u32; 2]>,
}

/// The keys of a mapping with their values. A key is always a [`Data::Text`], and none is there twice.
#[derive(Clone)]
pub struct Mapping<'a> {
    all: &'a Properties<'a>,
    parts: std::slice::Iter<'a, [u32; 2]>,
}

impl<'a> Iterator for List<'a> {
    type Item = Value<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let [id, _] = *self.parts.next()?;
        Some(Value { all: self.all, id })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.parts.size_hint()
    }
}

impl<'a> Iterator for Mapping<'a> {
    type Item = (Value<'a>, Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let all = self.all;
        let [key, value] = self.parts.next()?.map(|id| Value { all, id });
        Some((key, value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.parts.size_hint()
    }
}

impl ExactSizeIterator for List<'_> {}
impl ExactSizeIterator for Mapping<'_> {}

impl<'a> Value<'a> {
    /// What it is.
    pub fn data(self) -> Data<'a> {
        let Some(node) = self.all.node(self.id) else {
            return Data::Null;
        };
        let all = self.all;
        match node.kept {
            Kept::Null => Data::Null,
            Kept::Bool(value) => Data::Bool(value),
            Kept::Number(value) => Data::Number(value),
            Kept::There(_) | Kept::Own(_) => Data::Text(all.text(node.kept)),
            Kept::List(parts) => Data::List(List {
                all,
                parts: all.parts(parts).iter(),
            }),
            Kept::Mapping(parts) => Data::Mapping(Mapping {
                all,
                parts: all.parts(parts).iter(),
            }),
        }
    }

    /// The text, if it is one. Every key is.
    pub fn text(self) -> Option<&'a str> {
        match self.data() {
            Data::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Where it is, in bytes of the text that was parsed. With its quotes, but without its tag and anchor. An alias
    /// has its own place, and what is in it that of what it stands for. Nothing has an empty place, after what
    /// it belongs to.
    pub fn span(self) -> Range<usize> {
        self.all.span(self.id)
    }
}

impl fmt::Debug for Value<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.data().fmt(f)
    }
}

impl fmt::Debug for List<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.clone()).finish()
    }
}

impl fmt::Debug for Mapping<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.clone()).finish()
    }
}

impl fmt::Debug for Properties<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.iter().fmt(f)
    }
}

/// What a value ends with, see [`Properties::last`].
#[derive(Default)]
pub(crate) struct Last {
    pub(crate) has_text: bool,
    /// It is a `|` or a `>`.
    pub(crate) is_literal: bool,
    /// Where the first and the last list or mapping of lines start that it is in.
    pub(crate) blocks: Option<[usize; 2]>,
}

impl<'s> Properties<'s> {
    /// The outermost ones. There is always one at least.
    pub fn iter(&self) -> Mapping<'_> {
        let parts = match self.node(self.root).map(|root| root.kept) {
            Some(Kept::Mapping(parts)) => self.parts(parts),
            _ => &[],
        };
        Mapping {
            all: self,
            parts: parts.iter(),
        }
    }

    pub(crate) fn new(source: &'s str, budget: Budget) -> Self {
        Self {
            source,
            nodes: Vec::new(),
            parts: Vec::new(),
            texts: Vec::new(),
            marks: Vec::new(),
            blocks: Vec::new(),
            names: 0,
            root: 0,
            budget,
        }
    }

    pub(crate) fn set_root(&mut self, root: u32) {
        self.root = root;
    }

    fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    fn parts(&self, [first, count]: [u32; 2]) -> &[[u32; 2]] {
        let first = first as usize;
        self.parts
            .get(first..first + count as usize)
            .unwrap_or_default()
    }

    fn text(&self, kept: Kept) -> &str {
        match kept {
            Kept::There([start, end]) => self.source.get(start as usize..end as usize),
            Kept::Own(at) => self.texts.get(at as usize).map(String::as_str),
            _ => None,
        }
        .unwrap_or_default()
    }

    fn text_of(&self, id: u32) -> &str {
        self.node(id).map_or("", |node| self.text(node.kept))
    }

    pub(crate) fn has_text(&self, id: u32) -> bool {
        self.node(id).is_some_and(|node| node.is & HAS_TEXT != 0)
    }

    pub(crate) fn span(&self, id: u32) -> Range<usize> {
        let node = self.node(id);
        node.map_or(0..0, |node| node.start as usize..node.end as usize)
    }

    /// The last that is in it. A block text without a line has nothing.
    pub(crate) fn last(&self, mut id: u32, steps: &mut Steps) -> Last {
        let mut found = Last::default();
        while let Some(node) = self.node(id) {
            steps.add(1);
            let start = node.start as usize;
            let source = self.source.get(start..node.end as usize);
            let source = source.unwrap_or_default();
            let last = match node.kept {
                Kept::List(parts) | Kept::Mapping(parts) => self.parts(parts).last(),
                _ if source.starts_with(['|', '>']) => {
                    found.has_text = self.text(node.kept).contains(|it| it != '\n');
                    found.is_literal = true;
                    break;
                }
                _ => {
                    found.has_text = !source.is_empty();
                    break;
                }
            };
            match last {
                Some([_, value]) if !source.starts_with(['[', '{', '*']) => id = *value,
                _ => {
                    found.has_text = true;
                    break;
                }
            }
            found.blocks = Some([found.blocks.map_or(start, |[first, _]| first), start]);
        }
        found
    }

    pub(crate) fn size(&self, id: u32) -> u32 {
        self.node(id).map_or(0, |node| node.size)
    }

    fn push(&mut self, node: Node) -> Read<u32> {
        if self.nodes.len() >= self.budget.nodes || node.depth > self.budget.depth {
            return Err(Stop::TooLarge);
        }
        let id = offset(self.nodes.len());
        let room = self.nodes.try_reserve(1);
        room.map_err(|_| Stop::OutOfMemory)?;
        self.nodes.push(node);
        Ok(id)
    }

    /// Not for lists and mappings.
    pub(crate) fn add(&mut self, kept: Kept, span: Range<usize>) -> Read<u32> {
        self.push(Node {
            kept,
            start: offset(span.start),
            end: offset(span.end),
            size: 1 + offset(self.text(kept).len() / 64),
            depth: 0,
            was: Was::Other,
            is: HAS_TEXT,
        })
    }

    pub(crate) fn add_own(&mut self, text: String, span: Range<usize>) -> Read<u32> {
        let kept = self.own(text)?;
        self.add(kept, span)
    }

    fn own(&mut self, text: String) -> Read<Kept> {
        let kept = Kept::Own(offset(self.texts.len()));
        let room = self.texts.try_reserve(1);
        room.map_err(|_| Stop::OutOfMemory)?;
        self.texts.push(text);
        Ok(kept)
    }

    /// Another node for the same value, at its own place.
    pub(crate) fn copy(&mut self, id: u32, span: Range<usize>, is_alias: bool) -> Read<u32> {
        let node = *self.node(id).ok_or(Stop::Malformed)?;
        self.push(Node {
            start: offset(span.start),
            end: offset(span.end),
            is: node.is & HAS_TEXT | if is_alias { IS_ALIAS } else { 0 },
            ..node
        })
    }

    /// Of the last one that was made.
    pub(crate) fn set_marks(&mut self, id: u32, marks: MarkPlaces) -> Read<()> {
        let room = self.marks.try_reserve(1);
        room.map_err(|_| Stop::OutOfMemory)?;
        self.marks.push((id, marks));
        Ok(())
    }

    fn marks_of(&self, id: u32) -> MarkPlaces {
        let at = self.marks.binary_search_by_key(&id, |(id, _)| *id);
        let marks = at.ok().and_then(|at| self.marks.get(at));
        marks.map_or([None; 2], |(_, places)| *places)
    }

    pub(crate) fn set_end(&mut self, id: u32, end: usize) {
        if let Some(node) = self.nodes.get_mut(id as usize) {
            node.end = offset(end);
        }
    }

    /// Of what is in `open` after `first`.
    pub(crate) fn close_list(
        &mut self,
        open: &mut Vec<[u32; 2]>,
        first: usize,
        start: usize,
    ) -> Read<u32> {
        self.close(open, first, start, Kept::List)
    }

    /// The same, with keys. If one is there twice, there are no properties.
    pub(crate) fn close_mapping(
        &mut self,
        open: &mut Vec<[u32; 2]>,
        first: usize,
        start: usize,
        steps: &mut Steps,
    ) -> Read<u32> {
        let mut bytes = 0;
        for [key, _] in open.iter().skip(first) {
            self.make_name(*key, steps)?;
            bytes += 1 + self.text_of(*key).len();
        }
        let parts = open.get_mut(first..).unwrap_or_default();
        steps.add(bytes.saturating_mul(parts.len().max(1).ilog2() as usize + 1));
        if steps.are_too_many() {
            return Err(Stop::TooLarge);
        }
        let was = |id| self.node(id).map(|node| node.was);
        let name = |id| self.text_of(id);
        // Keys have their numbers in the order of the note.
        parts.sort_unstable_by(|[a, _], [b, _]| {
            let names = name(*a).cmp(name(*b));
            names.then_with(|| (was(*a), a).cmp(&(was(*b), b)))
        });
        let mut before: Option<u32> = None;
        // The last of those that are kept, and the key whose value it has.
        let (mut count, mut last) = (0, 0);
        for at in 0..parts.len() {
            let Some([key, value]) = parts.get(at).copied() else {
                break;
            };
            let twin = before.filter(|before| name(*before) == name(key));
            if twin.is_some_and(|twin| {
                was(twin) == was(key) && !matches!(was(key), Some(Was::Block | Was::Other))
            }) {
                return Err(Stop::Malformed);
            }
            before = Some(key);
            if twin.is_none() {
                if let Some(place) = parts.get_mut(count) {
                    *place = [key, value];
                }
                (count, last) = (count + 1, key);
            } else if let Some(place) = parts.get_mut(count - 1) {
                // The place of the first, and the value of the last.
                let is_later = key > last;
                last = last.max(key);
                *place = [place[0].min(key), if is_later { value } else { place[1] }];
            }
        }
        if let Some(parts) = parts.get_mut(..count) {
            parts.sort_unstable_by(|[a, _], [b, _]| match (index(name(*a)), index(name(*b))) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => a.cmp(b),
            });
        }
        open.truncate(first + count);
        self.close(open, first, start, Kept::Mapping)
    }

    fn close(
        &mut self,
        open: &mut Vec<[u32; 2]>,
        first: usize,
        start: usize,
        kept: fn([u32; 2]) -> Kept,
    ) -> Read<u32> {
        let parts = open.get(first..).unwrap_or_default();
        let mut node = Node {
            kept: kept([offset(self.parts.len()), offset(parts.len())]),
            start: offset(start),
            end: offset(start),
            size: 1,
            depth: 0,
            was: Was::Other,
            is: 0,
        };
        for [key, value] in parts {
            let Some(inner) = self.node(*value) else {
                continue;
            };
            let key = if key == value { 0 } else { self.size(*key) };
            node.size = node.size.saturating_add(inner.size).saturating_add(key);
            node.depth = node.depth.max(inner.depth);
            node.end = node.end.max(inner.end);
            node.is |= inner.is & HAS_TEXT;
        }
        node.depth = node.depth.saturating_add(1);
        let room = self.parts.try_reserve(parts.len());
        room.map_err(|_| Stop::OutOfMemory)?;
        self.parts.extend_from_slice(parts);
        open.truncate(first);
        self.push(node)
    }

    /// JavaScript has only texts for keys.
    fn make_name(&mut self, id: u32, steps: &mut Steps) -> Read<()> {
        let Some(node) = self.node(id).copied() else {
            return Ok(());
        };
        let mut name = String::new();
        let (kept, was) = match node.kept {
            Kept::Null => (Some(Kept::There([node.start; 2])), Was::Null),
            Kept::Bool(value) => {
                push(&mut name, if value { "true" } else { "false" })?;
                (None, Was::Bool)
            }
            Kept::Number(value) => {
                push_number(&mut name, value)?;
                let was = if value.is_nan() {
                    Was::Other
                } else {
                    Was::Number
                };
                (None, was)
            }
            Kept::There(_) | Kept::Own(_) => (Some(node.kept), Was::Text),
            Kept::List(_) | Kept::Mapping(_) => {
                self.push_flow(&mut name, id, steps)?;
                self.names += name.len();
                (None, Was::Block)
            }
        };
        let kept = match kept {
            Some(kept) => kept,
            None => self.own(name)?,
        };
        if let (Kept::Own(text), Was::Block) = (kept, was) {
            let room = self.blocks.try_reserve(1);
            room.map_err(|_| Stop::OutOfMemory)?;
            self.blocks.push((text, node.kept));
        }
        if let Some(node) = self.nodes.get_mut(id as usize) {
            (node.kept, node.was) = (kept, was);
        }
        Ok(())
    }

    /// A list or a mapping as `[ a, b ]` or `{ a: b }`, as the npm package `yaml` writes it. What is wider than 80 has a
    /// line for each part, by properties/boundary-yaml-key-list-long. That is known only at its end, so all is written
    /// again then. It also keeps comments and blank lines, by captures that are not in the corpus yet.
    fn push_flow(&self, name: &mut String, id: u32, steps: &mut Steps) -> Read<()> {
        let mut has_lines = Vec::new();
        self.push_parts(name, id, &mut has_lines, false, steps)?;
        if has_lines.contains(&true) {
            name.clear();
            self.push_parts(name, id, &mut has_lines, true, steps)?;
        }
        Ok(())
    }

    /// `has_lines` is for each list and mapping, in the order of their starts. It is an answer at first, and then counts.
    fn push_parts(
        &self,
        name: &mut String,
        id: u32,
        has_lines: &mut Vec<bool>,
        is_second: bool,
        steps: &mut Steps,
    ) -> Read<()> {
        let mut open: Vec<Open> = Vec::new();
        let mut count = 0;
        let mut next = Some(id);
        loop {
            steps.add(1);
            if steps.are_too_many() || self.names + name.len() > self.budget.names {
                return Err(Stop::TooLarge);
            }
            let node = next.take().and_then(|id| Some((id, self.node(id)?)));
            if let Some((id, node)) = node {
                let kept = self.before_name(node);
                let parts = match kept {
                    // The outermost is a key itself, and its marks are not in its name.
                    Kept::List(parts) | Kept::Mapping(parts) if !node.is_alias() => parts,
                    _ => {
                        let taken = open.last().map_or(0, |open| match open.before_value {
                            0 => open.marks + open.marks_of_key,
                            key => key,
                        });
                        let before = name.len();
                        let from =
                            self.push_broken(name, id, node, [taken, open.len() * 4], steps)?;
                        let marks = width(name, before..from);
                        if let Some(list) = open.last_mut().filter(|open| !open.is_mapping) {
                            list.marks += marks;
                        }
                        continue;
                    }
                };
                let is_mapping = matches!(kept, Kept::Mapping(_));
                let is_wide = is_second && has_lines.get(count).copied().unwrap_or_default();
                let is_value = open.last().is_some_and(|open| open.is_after_key);
                if is_wide && is_value {
                    // The space after the key was for something short.
                    name.pop();
                    push_line(name, open.len() * 4, steps)?;
                }
                let before = name.len();
                if !open.is_empty() {
                    self.push_marks(name, id, if is_mapping { "!!map" } else { "!!seq" })?;
                }
                let start = name.len();
                let own = width(name, before..start);
                let around = open.last().map_or(0, |open| open.marks + open.marks_of_key);
                let marks = own + around;
                match open.last_mut() {
                    Some(list) if !list.is_mapping => list.marks += own,
                    Some(mapping) if mapping.is_in_key.is_some() => mapping.marks_of_key = own,
                    _ => {}
                }
                push(name, if is_mapping { "{" } else { "[" })?;
                let is_flow = !self.is_block(id);
                let is_pair = !is_flow && open.last().is_some_and(|open| open.is_flow);
                open.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
                open.push(Open {
                    parts: self.parts(parts).iter(),
                    is_mapping,
                    is_wide,
                    is_after_key: false,
                    start,
                    count,
                    commas: (parts[1] as usize).saturating_sub(1),
                    is_flow,
                    is_pair,
                    before: node.start as usize + usize::from(is_flow),
                    after: node.end as usize,
                    ends_with: End::Nothing,
                    has_lines: false,
                    is_in_key: None,
                    has_value: false,
                    before_value: 0,
                    marks,
                    marks_of_key: 0,
                });
                count += 1;
                if !is_second {
                    has_lines.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
                    has_lines.push(false);
                }
            }
            let depth = open.len() * 4;
            let Some(last) = open.last_mut() else {
                return Ok(());
            };
            if let Some([key, value]) = last.is_in_key.take() {
                (last.is_after_key, last.before_value) = (false, 0);
                let place = [depth, last.marks];
                let (has_value, ..) =
                    self.end_key(name, [key, value], [true, false, false], place, steps)?;
                last.has_value |= has_value;
                next = has_value.then_some(value);
                continue;
            }
            let is_first = name.len() == last.start + 1;
            let Some([key, value]) = last.parts.next() else {
                // One behind the last part of a pair is in it, by captures that are not in the corpus yet.
                if last.ends_with != End::Block {
                    last.has_lines |= self.push_last_comment(name, last, steps)?;
                }
                if last.is_wide {
                    push_line(name, depth - 4, steps)?;
                } else if !is_first {
                    push(name, " ")?;
                }
                push(name, if last.is_mapping { "}" } else { "]" })?;
                if !is_second && !last.is_wide {
                    // The package counts one more for each comma.
                    let text = name.get(last.start..).unwrap_or_default();
                    let width = text.encode_utf16().take(WIDEST + 1).count();
                    steps.add(width);
                    last.is_wide =
                        last.has_lines || width + last.commas > WIDEST || text.contains('\n');
                }
                if let Some(place) = has_lines.get_mut(last.count) {
                    *place = last.is_wide;
                }
                let has_lines = last.is_wide;
                open.pop();
                if let Some(last) = open.last_mut() {
                    last.has_lines |= has_lines;
                }
                continue;
            };
            if !is_first {
                push(name, ",")?;
            }
            let start = if last.is_mapping { *key } else { *value };
            let is_flow = last.is_flow || last.is_pair;
            let gap = last.before..self.around(start, is_flow).start;
            let mut gap = self.source.get(gap).unwrap_or_default();
            if last.is_flow && last.ends_with == End::Block {
                gap = below_pair(gap);
            }
            let place = match (is_first, last.is_flow, last.ends_with) {
                (true, ..) => Gap::First,
                (_, true, _) => Gap::Flow,
                (.., End::Block) => Gap::BelowBlock,
                (.., End::Nothing) if !last.is_mapping => Gap::BelowNothing,
                _ => Gap::Block,
            };
            last.has_lines |= push_gap(name, gap, place, depth - 2, steps)?;
            last.before = self.around(*value, is_flow).end;
            if last.is_mapping {
                last.before = last.before.max(self.span(*key).end);
                if is_flow {
                    last.before = self.end_of_pair([*key, *value], last.before, steps);
                }
            }
            last.ends_with = match self.node(*value) {
                _ if self.is_block(*value) => End::Block,
                Some(node) if node.start == node.end => End::Nothing,
                _ => End::Something,
            };
            if last.is_wide {
                push_line(name, depth - 2, steps)?;
            } else {
                push(name, " ")?;
            }
            next = Some(*value);
            if last.is_mapping {
                let key_node = self.node(*key);
                let is_block = key_node.is_some_and(|key| key.was == Was::Block);
                let is_marked = is_block || key_node.is_some_and(Node::is_alias);
                push(name, if is_marked { "? " } else { "" })?;
                if is_block && !key_node.is_some_and(Node::is_alias) {
                    last.is_in_key = Some([*key, *value]);
                    next = Some(*key);
                    continue;
                }
                let from = name.len();
                let (has_value, width, marks_of_key) = self.end_key(
                    name,
                    [*key, *value],
                    [is_marked, is_flow, last.has_value],
                    [depth, last.marks],
                    steps,
                )?;
                let written = name.get(from..).unwrap_or_default();
                last.is_after_key = has_value && !written.contains('\n');
                last.has_value |= has_value;
                (last.before_value, last.marks_of_key) = (width, marks_of_key);
                next = next.filter(|_| has_value);
            }
        }
    }

    /// The key, if it is no list and no mapping, for which `is_marked` says whether it is after a `?`, and what is up to its
    /// value. `is_flow` says whether they are in brackets. `depth` is the indentation of what is in the key, if it has lines, and
    /// `marks` as in `Open`. Says whether there is a value, how much is before that on the line, which also counts if a comment is in
    /// between, and how wide the marks of the key are. `is_below_value` says whether a key before it has a value.
    fn end_key(
        &self,
        name: &mut String,
        [key, value]: [u32; 2],
        [is_marked, is_flow, is_below_value]: [bool; 3],
        [depth, marks]: [usize; 2],
        steps: &mut Steps,
    ) -> Read<(bool, usize, usize)> {
        let Some(node) = self.node(key) else {
            return Ok((false, 0, 0));
        };
        let mut marks_of_key = 0;
        let has_marks = self.marks_of(value) != [None; 2];
        let has_value = has_marks || self.node(value).is_some_and(|node| node.start < node.end);
        // Nothing can also have a `:` before it, which the name has too.
        let end = node.end as usize;
        let start = self
            .node(value)
            .map_or(end, |_| self.around(value, is_flow).start);
        let between = self.source.get(end..start);
        let between = between.unwrap_or_default();
        steps.add(between.len());
        let has_colon = has_value || between.contains(':');
        let before = name.len();
        if node.is_alias() || !is_marked {
            // One with a value is on one line, and so is one behind such a key, by captures that are not in the corpus yet.
            let from = if has_colon || is_below_value {
                let from = self.push_scalar(name, key, node, steps)?;
                if !has_colon && node.is_text() {
                    self.break_lines(name, [before, from], marks, depth, steps)?;
                }
                from
            } else {
                self.push_broken(name, key, node, [marks, depth], steps)?
            };
            marks_of_key = width(name, before..from);
            if !has_colon && name.len() == before {
                push(name, "?")?;
            }
        }
        if !has_colon {
            return Ok((false, 0, 0));
        }
        if is_marked {
            push_line(name, depth - 2, steps)?;
        }
        push(name, ":")?;
        let written = name.get(before..).unwrap_or_default();
        steps.add(written.len());
        let width = if is_marked {
            0
        } else {
            written.encode_utf16().count() + 1
        };
        if has_value {
            let from = name.len();
            push_gap(name, between, Gap::Value, depth, steps)?;
            if name.len() > from {
                push_line(name, depth, steps)?;
            } else {
                push(name, " ")?;
            }
        }
        Ok((has_value, width, marks_of_key))
    }

    /// With its anchor and its tag, if it is nothing but those. A comment can be behind them, before the place that it has itself.
    /// By captures that are not in the corpus yet.
    fn around(&self, id: u32, is_flow: bool) -> Range<usize> {
        let span = self.span(id);
        if !is_flow || !span.is_empty() {
            return span;
        }
        let marks = || self.marks_of(id).into_iter().flatten();
        let start = marks().map(|[start, _]| start as usize).min();
        let end = marks().map(|[_, end]| end as usize).max();
        start.unwrap_or(span.start)..end.unwrap_or(span.end)
    }

    /// Of a pair in brackets with nothing behind its `:`, that is right behind the `:`, and `end` of any other.
    fn end_of_pair(&self, [key, value]: [u32; 2], end: usize, steps: &mut Steps) -> usize {
        if !self.span(value).is_empty() || self.marks_of(value) != [None; 2] {
            return end;
        }
        let key = self.span(key).end;
        let between = self.source.get(key..end).unwrap_or_default();
        let line = between.split(['\n', '\r']).next().unwrap_or_default();
        steps.add(line.len());
        let colon = split_comment(line).0.find(':');
        colon.map_or(end, |at| key + at + 1)
    }

    /// Of a key that was a list or a mapping, this is that.
    fn before_name(&self, node: &Node) -> Kept {
        let Kept::Own(text) = node.kept else {
            return node.kept;
        };
        if node.was != Was::Block {
            return node.kept;
        }
        let at = self.blocks.binary_search_by_key(&text, |(text, _)| *text);
        let block = at.ok().and_then(|at| self.blocks.get(at));
        block.map_or(node.kept, |(_, kept)| *kept)
    }

    /// It is a list or a mapping without brackets.
    pub(crate) fn is_block(&self, id: u32) -> bool {
        self.node(id).is_some_and(|node| {
            let has_parts = matches!(self.before_name(node), Kept::List(_) | Kept::Mapping(_));
            let start = self.source.as_bytes().get(node.start as usize);
            has_parts && !node.is_alias() && !matches!(start, Some(b'[' | b'{'))
        })
    }

    /// The one behind the last part, if no `,` is before it.
    fn push_last_comment(&self, name: &mut String, last: &Open, steps: &mut Steps) -> Read<bool> {
        let rest = self.source.get(last.before..).unwrap_or_default();
        let length = last.after.saturating_sub(last.before);
        let inside = rest.get(..length).unwrap_or_default();
        let first_line = |text: &'s str| text.split(['\n', '\r']).next().unwrap_or_default();
        // In a list all lines are asked. In a mapping it is only the first, and so it is in a pair, if there is something behind
        // its `:`, by captures that are not in the corpus yet.
        let is_nothing = last.is_pair && last.ends_with == End::Nothing;
        let rest = if is_nothing || (last.is_flow && !last.is_mapping) {
            inside
        } else if last.is_flow {
            first_line(inside)
        } else {
            // It ends before its comment. Behind it can be a `]` and a long line.
            let blank = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            steps.add(blank);
            match rest.as_bytes().get(blank) {
                Some(b'#') => first_line(rest),
                _ => "",
            }
        };
        steps.add(rest.len());
        let mut lines = lines(rest).map(split_comment);
        let found = lines.find(|(marks, comment)| comment.is_some() || marks.contains(','));
        if let Some((marks, Some(comment))) = found
            && !marks.contains(',')
        {
            // Behind an anchor alone there is one already.
            push(name, if name.ends_with(' ') { "" } else { " " })?;
            push(name, comment)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Breaks the text behind `from`, if it is too long: at single spaces, and in double quotes also in a word, with a `\`
    /// at the end of the line. `before` is where its anchor and its tag start, and `taken` how wide the key before it is, or the
    /// marks around it.
    ///
    /// As the package does it. But it writes the line endings of a text in double quotes as they are, breaks characters
    /// of two halves in the middle, and writes `undefined` where a first line has no room, all of which it does not here.
    fn break_lines(
        &self,
        name: &mut String,
        [before, from]: [usize; 2],
        taken: usize,
        spaces: usize,
        steps: &mut Steps,
    ) -> Read<()> {
        let most = WIDEST.saturating_sub(spaces).max(LEAST_ROOM);
        let text = name.get(from..).unwrap_or_default();
        steps.add(text.len());
        if text.encode_utf16().take(most + 2).count() <= most + 1 {
            return Ok(());
        }
        let marks = name.get(before..from).unwrap_or_default();
        let taken = taken + marks.encode_utf16().count();
        let is_own_line = taken > WIDEST - LEAST_ROOM;
        let first = if is_own_line || taken == 0 {
            spaces
        } else {
            taken
        };
        let breaks = breaks(text, [WIDEST.saturating_sub(first), most])?;
        // Many short lines that are far in can be longer than the note.
        if text.len() + (breaks.len() + 1) * spaces > self.budget.names {
            return Err(Stop::TooLarge);
        }
        let mut all = String::new();
        if is_own_line {
            push_line(&mut all, spaces, steps)?;
        }
        let mut start = 0;
        for Break { end, next } in breaks {
            push(&mut all, text.get(start..end).unwrap_or_default())?;
            push(&mut all, if end == next { "\\" } else { "" })?;
            push_line(&mut all, spaces, steps)?;
            if steps.are_too_many() {
                return Err(Stop::TooLarge);
            }
            start = next;
        }
        push(&mut all, text.get(start..).unwrap_or_default())?;
        name.truncate(from);
        // The space after the key was for something on its line.
        if is_own_line && before == from && name.ends_with(": ") {
            name.pop();
        }
        push(name, &all)
    }

    /// The anchor and the tag, each with a space. `lone` is what a `!` alone stands for.
    fn push_marks(&self, name: &mut String, id: u32, lone: &str) -> Read<()> {
        let [anchor, tag] = self.marks_of(id).map(|place| {
            let place = place.map(|[start, end]| start as usize..end as usize);
            place.and_then(|place| self.source.get(place))
        });
        if let Some(anchor) = anchor {
            push(name, anchor)?;
            push(name, " ")?;
        }
        if let Some(tag) = tag {
            let tag = if tag == "!" { lone } else { tag };
            let long = tag.strip_prefix("!<").and_then(|tag| tag.strip_suffix('>'));
            let known = long.and_then(|tag| tag.strip_prefix("tag:yaml.org,2002:"));
            push(name, if known.is_some() { "!!" } else { "" })?;
            let own = long.filter(|tag| tag.starts_with('!'));
            push(name, known.or(own).unwrap_or(tag))?;
            push(name, " ")?;
        }
        Ok(())
    }

    /// What is no list and no mapping, or a key that was none. Says where it starts behind its anchor and its tag.
    fn push_scalar(
        &self,
        name: &mut String,
        id: u32,
        node: &Node,
        steps: &mut Steps,
    ) -> Read<usize> {
        if !node.is_alias() {
            self.push_marks(name, id, "!")?;
        }
        let from = name.len();
        self.push_text(name, id, node, steps)?;
        Ok(from)
    }

    /// As [`Self::push_scalar`], but with a text on more than one line if it is too long, see [`Self::break_lines`], or if it has blank lines
    /// and is not in double quotes: these stay, by captures that are not in the corpus yet.
    fn push_broken(
        &self,
        name: &mut String,
        id: u32,
        node: &Node,
        [taken, spaces]: [usize; 2],
        steps: &mut Steps,
    ) -> Read<usize> {
        let before = name.len();
        let source = self.source.as_bytes().get(node.start as usize);
        let has_blank_lines = node.is_text()
            && !matches!(source, Some(b'"' | b'|' | b'>'))
            && self.text(node.kept).contains('\n');
        if !has_blank_lines {
            let from = self.push_scalar(name, id, node, steps)?;
            if node.is_text() {
                self.break_lines(name, [before, from], taken, spaces, steps)?;
            }
            return Ok(from);
        }
        self.push_marks(name, id, "!")?;
        let from = name.len();
        let quote = if source == Some(&b'\'') { "'" } else { "" };
        push(name, quote)?;
        let text = self.text(node.kept);
        steps.add(text.len());
        let count = text.split('\n').count();
        let mut lines = text.split('\n').zip(1..).peekable();
        let (mut place, mut taken) = ([before, from], taken);
        while let Some((line, _)) = lines.next() {
            for (at, part) in line.split('\'').enumerate() {
                push(name, if at > 0 { quote } else { "" })?;
                push(name, if at > 0 { "'" } else { "" })?;
                push(name, part)?;
            }
            let is_last = lines.peek().is_none();
            push(name, if is_last { quote } else { "" })?;
            self.break_lines(name, place, taken, spaces, steps)?;
            if is_last {
                break;
            }
            push(name, "\n")?;
            // Of blank lines only the last has the indentation of the text below.
            if lines
                .peek()
                .is_some_and(|(line, at)| !line.is_empty() || *at == count)
            {
                push_line(name, spaces, steps)?;
            }
            (place, taken) = ([name.len(); 2], 0);
            if steps.are_too_many() || self.names + name.len() > self.budget.names {
                return Err(Stop::TooLarge);
            }
        }
        Ok(from)
    }

    fn push_text(&self, name: &mut String, id: u32, node: &Node, steps: &mut Steps) -> Read<()> {
        let source = self.source.get(node.start as usize..node.end as usize);
        let source = source.unwrap_or_default();
        steps.add(source.len());
        if node.is_alias() {
            return push(name, source);
        }
        let text = self.text(node.kept);
        let plain = source.trim_matches(['"', '\'']);
        let is_plain = !source.starts_with(['"', '\'', '|', '>']);
        match (node.kept, node.was) {
            (Kept::Null, _) | (_, Was::Null) => return push(name, source),
            (Kept::Bool(_), _) | (_, Was::Bool) => return push(name, plain),
            (Kept::Number(value), _) => return push_as_written(name, plain, value),
            (_, Was::Number) => {
                if let Some(Kept::Number(value)) = plain_value(plain) {
                    return push_as_written(name, plain, value);
                }
            }
            _ => {}
        }
        let has_lines = text.contains('\n');
        let has_marks = text.contains([',', '[', ']', '{', '}']);
        let [_, tag] = self.marks_of(id);
        let is_mark = text.ends_with(':') || matches!(text, "-" | "?");
        let is_other = tag.is_some() && plain_value(text).is_some();
        if is_plain && !has_lines && !has_marks && !is_mark && !is_other {
            return push(name, text);
        }
        let has_quotes = is_plain && text.contains('"') && !text.contains('\'');
        if !has_lines && (source.starts_with('\'') || has_quotes) {
            push(name, "'")?;
            for (at, part) in text.split('\'').enumerate() {
                push(name, if at > 0 { "''" } else { "" })?;
                push(name, part)?;
            }
            return push(name, "'");
        }
        push_quoted(name, text)
    }
}

/// A list or a mapping in the name of a key that is not at its end.
struct Open<'a> {
    parts: std::slice::Iter<'a, [u32; 2]>,
    is_mapping: bool,
    /// Each part has its own line.
    is_wide: bool,
    /// Its next part comes after a key on the same line.
    is_after_key: bool,
    /// Where it starts in the name.
    start: usize,
    /// How many started before it.
    count: usize,
    commas: usize,
    /// It has brackets in the note.
    is_flow: bool,
    /// It is a mapping without brackets in brackets, such as `[a: b]`.
    is_pair: bool,
    /// Where the last part ends in the note, or where the first can start.
    before: usize,
    after: usize,
    ends_with: End,
    /// The key that is written now, if that is a list or a mapping, and its value.
    is_in_key: Option<[u32; 2]>,
    /// One of its keys so far has a value.
    has_value: bool,
    /// How wide the key is that its next part comes after, with its `: `.
    before_value: usize,
    /// How wide the anchors and tags are of all that it is in, and in a list also those of the items before. The package
    /// leaves room for them in the first line of a text, by a capture that is not in the corpus yet.
    marks: usize,
    /// The same of the key of its next part.
    marks_of_key: usize,
    /// Something in it cannot be on one line with the rest.
    has_lines: bool,
}

/// What the last part of a list or a mapping is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Nothing,
    /// A list or a mapping without brackets, to which a comment on its last line belongs. In brackets it can be a pair.
    Block,
    Something,
}

/// What a part of a list or a mapping comes after.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gap {
    /// The start.
    First,
    /// Another part, in brackets.
    Flow,
    /// Another part, on lines.
    Block,
    /// The same, and that is a list or a mapping on lines itself.
    BelowBlock,
    /// An item of a list on lines in which there is nothing. Blank lines behind it do not count.
    BelowNothing,
    /// Its key.
    Value,
}

fn width(name: &str, part: std::ops::Range<usize>) -> usize {
    let part = name.get(part).unwrap_or_default();
    part.encode_utf16().count()
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').flat_map(|line| {
        let line = line.strip_suffix('\r').unwrap_or(line);
        line.split('\r')
    })
}

/// A pair such as `a: b` in a list in brackets has the comment on its last line, if no `,` is before that, by captures that are not
/// in the corpus yet. This is what comes then.
fn below_pair(gap: &str) -> &str {
    let line = gap.split(['\n', '\r']).next().unwrap_or_default();
    match split_comment(line) {
        (marks, Some(_)) if !marks.contains(',') => {
            let rest = gap.get(line.len()..).unwrap_or_default();
            let below = rest.strip_prefix("\r\n");
            let below = below.or_else(|| rest.strip_prefix(['\n', '\r']));
            below.unwrap_or(rest)
        }
        _ => gap,
    }
}

/// What is before a comment, and the comment.
fn split_comment(line: &str) -> (&str, Option<&str>) {
    let mut before = None;
    let start = line.bytes().position(|byte| {
        let is_apart = matches!(before, None | Some(b' ' | b'\t'));
        before = Some(byte);
        byte == b'#' && is_apart
    });
    let parts = start.and_then(|at| line.split_at_checked(at));
    parts.map_or((line, None), |(before, comment)| (before, Some(comment)))
}

/// The comments and the blank lines before a part, as the package writes them: the first comment is indented, those
/// after it are not, and of several blank lines there is one. Says whether one is behind the part before.
fn push_gap(
    name: &mut String,
    gap: &str,
    place: Gap,
    spaces: usize,
    steps: &mut Steps,
) -> Read<bool> {
    if !gap.contains(['\n', '\r']) {
        return Ok(false);
    }
    steps.add(gap.len());
    let mark = if place == Gap::Flow { ',' } else { '-' };
    let mut is_after_mark = false;
    let mut is_blank = false;
    let mut has_comment = false;
    // It has one behind the part before, and that is after the `,` in the note.
    let mut is_behind = None;
    let last = lines(gap).count() - 1;
    for (at, line) in lines(gap).enumerate() {
        let (marks, comment) = split_comment(line);
        is_after_mark |= marks.contains(mark);
        let can_be_behind = match place {
            Gap::First | Gap::Value => false,
            Gap::Flow => at == 0 || !is_after_mark,
            Gap::Block | Gap::BelowBlock => at == 0,
            Gap::BelowNothing => true,
        };
        if let Some(comment) = comment {
            if can_be_behind && is_behind.is_none() {
                is_behind = Some(is_after_mark);
                if place != Gap::BelowBlock {
                    push(name, " ")?;
                    push(name, comment)?;
                }
                continue;
            }
            push(name, if is_blank { "\n" } else { "" })?;
            if has_comment {
                push(name, "\n")?;
            } else {
                push_line(name, spaces, steps)?;
            }
            push(name, comment)?;
            has_comment = true;
            is_blank = false;
        } else if at > 0 && at < last && marks.trim().is_empty() {
            is_blank |= has_comment
                || match place {
                    Gap::First | Gap::Value => !is_after_mark,
                    Gap::Flow => is_after_mark && is_behind != Some(true),
                    Gap::Block | Gap::BelowBlock => !is_after_mark,
                    Gap::BelowNothing => false,
                };
        }
    }
    push(name, if is_blank { "\n" } else { "" })?;
    Ok(is_behind.is_some())
}

/// A line of a text ends at `end`, and the next one starts at `next`. A space is in between, or nothing.
struct Break {
    end: usize,
    next: usize,
}

/// Where to break a text for lines that have room for so much, the first one and the others.
fn breaks(text: &str, [first, most]: [usize; 2]) -> Read<Vec<Break>> {
    let is_quoted = text.starts_with('"');
    let is_space = |it: char| matches!(it, ' ' | '\t');
    let mut breaks = Vec::new();
    // The places are those of JavaScript, except in a [`Break`].
    let (mut start, mut limit) = (0, first);
    let mut space = None;
    let mut before = (0, 0, '"');
    // The last escape: where it starts, and its last character.
    let mut escape = None;
    let mut at = 0;
    let mut rest = text.char_indices().peekable();
    while let Some((byte, character)) = rest.next() {
        let place = at;
        at += character.len_utf16();
        let is_text = rest.peek().is_some_and(|(_, next)| !is_space(*next));
        if character == ' ' && !is_space(before.2) && is_text {
            space = Some((byte, place));
        }
        if is_quoted && character == '\\' {
            let more = match rest.peek() {
                Some((_, 'x')) => 3,
                Some((_, 'u')) => 5,
                Some((_, 'U')) => 9,
                _ => 1,
            };
            for _ in 0..more {
                at += usize::from(rest.next().is_some());
            }
            escape = Some((byte, place, at - 1));
        }
        let last = at - 1;
        if last >= limit {
            let found = if let Some((byte, place)) = space.take() {
                Some((byte, byte + 1, place + 1))
            } else if !is_quoted {
                None
            } else if is_space(before.2) {
                // Behind all of them, so not yet if this is one more.
                (!is_space(character)).then_some((byte, byte, place))
            } else {
                let (byte, place) = match escape {
                    Some((byte, place, last_of_it)) if last <= last_of_it + 1 => (byte, place),
                    _ if place < limit => (byte, place),
                    _ => (before.0, before.1),
                };
                Some((byte, byte, place))
            };
            if let Some((end, next, place)) = found.filter(|(.., place)| *place > start) {
                breaks.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
                breaks.push(Break { end, next });
                (start, limit) = (place, place + most);
            }
        }
        before = (byte, place, character);
    }
    Ok(breaks)
}

const WIDEST: usize = 80;
/// What a line has room for at least, however far in it is.
const LEAST_ROOM: usize = 20;

fn push_line(text: &mut String, spaces: usize, steps: &mut Steps) -> Read<()> {
    steps.add(spaces);
    text.try_reserve(spaces + 1)
        .map_err(|_| Stop::OutOfMemory)?;
    text.push('\n');
    text.extend(std::iter::repeat_n(' ', spaces));
    Ok(())
}

/// In double quotes.
fn push_quoted(text: &mut String, inside: &str) -> Read<()> {
    push(text, "\"")?;
    let is_special = |it: char| it < ' ' || it == '"' || it == '\\';
    for part in inside.split_inclusive(is_special) {
        let Some(last) = part.chars().last().filter(|last| is_special(*last)) else {
            push(text, part)?;
            continue;
        };
        push(text, part.strip_suffix(last).unwrap_or_default())?;
        let short = match last {
            '\0' => '0',
            '\u{7}' => 'a',
            '\u{8}' => 'b',
            '\t' => 't',
            '\n' => 'n',
            '\u{b}' => 'v',
            '\u{c}' => 'f',
            '\r' => 'r',
            '\u{1b}' => 'e',
            '"' | '\\' => last,
            _ => {
                push(text, "\\x")?;
                for shift in [4, 0] {
                    let digit = char::from_digit(u32::from(last) >> shift & 15, 16);
                    push(text, digit.unwrap_or_default().encode_utf8(&mut [0; 4]))?;
                }
                continue;
            }
        };
        push(text, "\\")?;
        push(text, short.encode_utf8(&mut [0; 4]))?;
    }
    push(text, "\"")
}

/// A number in the way that it was written: with `0x`, `0o` or an exponent, or with as many digits after the point.
fn push_as_written(text: &mut String, source: &str, number: f64) -> Read<()> {
    if number.is_nan() {
        return push(text, ".nan");
    }
    if number.is_infinite() {
        return push(text, if number > 0.0 { ".inf" } else { "-.inf" });
    }
    let mut digits = Digits::default();
    if source.contains(['x', 'o']) {
        let mut rest = number;
        while digits.length < digits.bytes.len() && (rest >= 1.0 || digits.length == 0) {
            let radix = if source.contains('x') { 16.0 } else { 8.0 };
            // It is less than 16.
            let digit = char::from_digit((rest % radix) as u32, 16).unwrap_or_default();
            digits.write_char(digit).map_err(|_| Stop::OutOfMemory)?;
            rest = (rest / radix).floor();
        }
        push(text, if source.contains('x') { "0x" } else { "0o" })?;
        for digit in digits.text().chars().rev() {
            push(text, digit.encode_utf8(&mut [0; 4]))?;
        }
        return Ok(());
    }
    if source.contains(['e', 'E']) {
        write!(digits, "{number:e}").map_err(|_| Stop::OutOfMemory)?;
        let (number, exponent) = digits.text().split_once('e').unwrap_or_default();
        push(text, number)?;
        push(text, if exponent.starts_with('-') { "e" } else { "e+" })?;
        return push(text, exponent);
    }
    let from = text.len();
    if number == 0.0 && number.is_sign_negative() {
        push(text, "-")?;
    }
    push_number(text, number)?;
    let written = text.get(from..).unwrap_or_default();
    let given = source.split_once('.').map_or(0, |(_, digits)| digits.len());
    if given == 0 || !source.ends_with('0') || written.contains('e') {
        return Ok(());
    }
    let there = written
        .split_once('.')
        .map_or(0, |(_, digits)| digits.len());
    push(text, if there == 0 { "." } else { "" })?;
    for _ in there..given {
        push(text, "0")?;
    }
    Ok(())
}

/// The names that JavaScript puts first.
fn index(name: &str) -> Option<u32> {
    let is_number = name.bytes().all(|byte| byte.is_ascii_digit());
    if !is_number || (name.starts_with('0') && name.len() > 1) || name.len() > 10 {
        return None;
    }
    name.parse().ok().filter(|index| *index < u32::MAX)
}

/// As JavaScript prints it.
pub(crate) fn push_number(text: &mut String, number: f64) -> Read<()> {
    /// `write!` alone would ask for memory that may not be there.
    struct Out<'t>(&'t mut String);
    impl Write for Out<'_> {
        fn write_str(&mut self, more: &str) -> fmt::Result {
            push(self.0, more).map_err(|_| fmt::Error)
        }
    }
    let size = number.abs();
    let mut out = Out(text);
    let written = if number.is_infinite() {
        out.write_str(if number > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        })
    } else if size >= 1e21 {
        // Rust has no `+`.
        let mut digits = Digits::default();
        write!(digits, "{number:e}").and_then(|()| {
            let (digits, exponent) = digits.text().split_once('e').unwrap_or_default();
            write!(out, "{digits}e+{exponent}")
        })
    } else if size != 0.0 && size < 1e-6 {
        write!(out, "{number:e}")
    } else {
        // Without the sign of -0.
        write!(out, "{}", number + 0.0)
    };
    written.map_err(|_| Stop::OutOfMemory)
}

/// Room for any number with an exponent.
#[derive(Default)]
struct Digits {
    bytes: [u8; 32],
    length: usize,
}

impl Digits {
    fn text(&self) -> &str {
        let bytes = self.bytes.get(..self.length).unwrap_or_default();
        std::str::from_utf8(bytes).unwrap_or_default()
    }
}

impl Write for Digits {
    fn write_str(&mut self, more: &str) -> fmt::Result {
        let end = self.length + more.len();
        let room = self.bytes.get_mut(self.length..end).ok_or(fmt::Error)?;
        room.copy_from_slice(more.as_bytes());
        self.length = end;
        Ok(())
    }
}
