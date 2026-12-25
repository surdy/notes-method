//! The properties of a note: the values of its YAML, each with its place.

use crate::source::{Steps, offset};
use crate::yaml::{Budget, Read, Stop, push};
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
}

/// Only keys of one kind can be the same. Two that are not give the same name, of which the last counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Was {
    Null,
    Bool,
    Number,
    Text,
    /// A list or a mapping, or what is not a number. None of these is the same as another.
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
        let node = self.all.node(self.id);
        node.map_or(0..0, |node| node.start as usize..node.end as usize)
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
    pub(crate) fn copy(&mut self, id: u32, span: Range<usize>) -> Read<u32> {
        let node = *self.node(id).ok_or(Stop::Malformed)?;
        self.push(Node {
            start: offset(span.start),
            end: offset(span.end),
            ..node
        })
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
            if twin.is_some_and(|twin| was(twin) == was(key) && was(key) != Some(Was::Other)) {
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
        };
        for [key, value] in parts {
            let Some(inner) = self.node(*value) else {
                continue;
            };
            let key = if key == value { 0 } else { self.size(*key) };
            node.size = node.size.saturating_add(inner.size).saturating_add(key);
            node.depth = node.depth.max(inner.depth);
            node.end = node.end.max(inner.end);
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
                (None, Was::Other)
            }
        };
        let kept = match kept {
            Some(kept) => kept,
            None => self.own(name)?,
        };
        if let Some(node) = self.nodes.get_mut(id as usize) {
            (node.kept, node.was) = (kept, was);
        }
        Ok(())
    }

    /// A list or a mapping as `[ a, b ]` or `{ a: b }`, by the npm package `yaml` alone. That breaks long ones into
    /// lines, which this does not.
    fn push_flow(&self, name: &mut String, id: u32, steps: &mut Steps) -> Read<()> {
        // What is left of each that is open.
        let mut open: Vec<(std::slice::Iter<[u32; 2]>, bool)> = Vec::new();
        let mut next = Some(id);
        loop {
            steps.add(1);
            if steps.are_too_many() || self.names + name.len() > self.budget.names {
                return Err(Stop::TooLarge);
            }
            if let Some(node) = next.take().and_then(|id| self.node(id)) {
                let (parts, is_mapping) = match node.kept {
                    Kept::List(parts) => (parts, false),
                    Kept::Mapping(parts) => (parts, true),
                    _ => {
                        self.push_scalar(name, node, steps)?;
                        continue;
                    }
                };
                push(name, if is_mapping { "{" } else { "[" })?;
                open.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
                open.push((self.parts(parts).iter(), is_mapping));
            }
            let Some((parts, is_mapping)) = open.last_mut() else {
                return Ok(());
            };
            let Some([key, value]) = parts.next() else {
                let is_empty = name.ends_with(['[', '{']);
                push(name, if is_empty { "" } else { " " })?;
                push(name, if *is_mapping { "}" } else { "]" })?;
                open.pop();
                continue;
            };
            push(
                name,
                if name.ends_with(['[', '{']) {
                    " "
                } else {
                    ", "
                },
            )?;
            next = Some(*value);
            if *is_mapping && !self.push_key(name, *key, *value, steps)? {
                next = None;
            }
        }
    }

    /// Says whether it has a value.
    fn push_key(&self, name: &mut String, key: u32, value: u32, steps: &mut Steps) -> Read<bool> {
        let Some(node) = self.node(key) else {
            return Ok(false);
        };
        let is_nothing = self.node(value).is_none_or(|node| node.start == node.end);
        // Nothing can also have a `:` before it, which the name has too.
        let start = self.node(value).map_or(node.end, |node| node.start);
        let between = self.source.get(node.end as usize..start as usize);
        let between = between.unwrap_or_default();
        let has_mark = !is_nothing || between.contains(':');
        steps.add(if is_nothing { between.len() } else { 0 });
        // A list or a mapping has its name already.
        let is_marked = node.was == Was::Other;
        if is_marked {
            push(name, "? ")?;
            push(name, self.text(node.kept))?;
        } else {
            self.push_scalar(name, node, steps)?;
        }
        if has_mark {
            push(name, if is_marked { " :" } else { ":" })?;
        }
        if !is_nothing {
            push(name, " ")?;
        }
        Ok(!is_nothing)
    }

    /// As it stands in the note, if that can be in brackets.
    fn push_scalar(&self, name: &mut String, node: &Node, steps: &mut Steps) -> Read<()> {
        let source = self.source.get(node.start as usize..node.end as usize);
        let source = source.unwrap_or_default();
        steps.add(source.len());
        if let (Kept::Number(value), false) = (node.kept, source.contains('.')) {
            if value == 0.0 && value.is_sign_negative() {
                push(name, "-")?;
            }
            return push_number(name, value);
        }
        let is_plain = !source.starts_with(['"', '\'']);
        let is_block = source.starts_with(['|', '>']) || source.contains('\n');
        if !is_block && !(is_plain && source.contains([',', '[', ']', '{', '}'])) {
            return push(name, source);
        }
        push(name, "\"")?;
        for part in self.text(node.kept).split_inclusive(['"', '\\', '\n']) {
            let text = part.trim_end_matches(['"', '\\', '\n']);
            push(name, text)?;
            let end = match part.get(text.len()..) {
                Some("\"") => "\\\"",
                Some("\\") => "\\\\",
                Some("\n") => "\\n",
                _ => "",
            };
            push(name, end)?;
        }
        push(name, "\"")
    }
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
fn push_number(text: &mut String, number: f64) -> Read<()> {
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
