//! Reads the YAML of properties: one document of YAML 1.2 with the values of its core schema, as Obsidian has them.
//!
//! Our own, after the specification at <https://yaml.org/spec/1.2.2/>. What Obsidian makes of a text is by its
//! captures. Where there is none, it is by what the public npm package `yaml` answers, which gives the same as Obsidian
//! for all of them. Its source was not read. See "Properties" in `plans/ofm-parser-design.md`.
//!
//! One pass, and nothing is read twice but the blank lines after a text. Nothing calls itself: what is open is in
//! lists, [`Block`] for lines and [`Flow`] for brackets.

use crate::properties::{Kept, MarkPlaces, Properties};
use crate::source::{Steps, offset};
use std::collections::HashMap;
use std::ops::Range;

/// Why there are no values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Malformed,
    /// Beyond the budget.
    TooLarge,
    OutOfMemory,
}

pub(crate) type Read<T> = Result<T, Stop>;

/// What bounds the time and the memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Budget {
    /// Bytes to look at: these, and so many for each byte of the YAML.
    pub(crate) steps: u64,
    pub(crate) steps_per_byte: u64,
    /// Values and keys, each of 32 bytes, and 8 more for its place in a list or a mapping.
    pub(crate) nodes: usize,
    /// Lists and mappings in one another, also through aliases. This is for whoever goes over them with a function that
    /// calls itself. Nothing here does.
    pub(crate) depth: u16,
    /// What aliases stand for, in nodes. Without it, a few lines can stand for more than any memory has.
    pub(crate) aliased: u32,
    /// Bytes in the names of keys that are lists or mappings.
    pub(crate) names: usize,
}

pub(crate) const BUDGET: Budget = Budget {
    steps: 1 << 20,
    // The most that was found is 23, for random texts with `? ` and `{{a}}` in turn.
    steps_per_byte: 64,
    nodes: 1 << 20,
    // `large-inputs/boundary-size-lists-300` has values, and `properties/boundary-yaml-lists-1000` has none.
    depth: 512,
    aliased: 100_000,
    names: 1 << 20,
};

/// For how much each anchor can count, see [`Reader::is_used_too_often`].
const MOST_ALIASES: u32 = 100;

/// A key that is not marked by a `?` ends in its line, and is no longer.
const LONGEST_KEY: usize = 1024;

/// `yaml` is the place of the YAML in the note, and all places in the answer are in the note too. The value of the whole is
/// whatever it is, also if that is no mapping.
pub(crate) fn read<'s>(
    source: &'s str,
    yaml: Range<usize>,
    budget: Budget,
    steps: &mut Steps,
) -> Read<Properties<'s>> {
    let length = yaml.len() as u64;
    steps.allow(budget.steps + budget.steps_per_byte * length);
    let end = document_end(source, yaml.clone(), steps)?;
    let (start, below) = start_of_document(source.get(yaml.start..end).unwrap_or_default(), steps);
    let (start, below) = (yaml.start + start, yaml.start + below);
    let mut reader = Reader {
        text: source.get(..end).unwrap_or_default(),
        at: start,
        line: start,
        has_tab: false,
        comment: None,
        blocks: Vec::new(),
        flow: 0,
        is_joined: false,
        tree: Properties::new(source, budget),
        open: Vec::new(),
        anchors: HashMap::new(),
        used: HashMap::new(),
        aliases: Vec::new(),
        aliased: 0,
        steps,
        budget,
    };
    let root = reader.document()?;
    reader.skip()?;
    if !reader.is_end() {
        return Err(Stop::Malformed);
    }
    // Beside a `---` there can be no list and no mapping without brackets.
    if reader.tree.span(root).start < below && reader.tree.is_block(root) {
        return Err(Stop::Malformed);
    }
    reader.tree.set_root(root);
    Ok(reader.tree)
}

/// Behind a byte order mark, and also behind a `---` that follows one, by captures that are not in the corpus yet. Without the mark
/// that would be the end of the properties. Only comments and blank lines can be before it, also behind marks of their own. The second place is where the line below
/// it starts, if it is there.
fn start_of_document(yaml: &str, steps: &mut Steps) -> (usize, usize) {
    const MARK: char = '\u{feff}';
    let mut at = 0;
    for line in yaml.split_inclusive(['\n', '\r']) {
        steps.add(line.len());
        let text = line.strip_prefix(MARK);
        let after = text.and_then(|text| text.strip_prefix("---"));
        let is_apart = |it: &&str| it.is_empty() || it.starts_with([' ', '\t', '\n', '\r']);
        if let Some(after) = after.filter(is_apart) {
            let below = at + line.len();
            return (below - after.len(), below);
        }
        if !is_nothing(text.unwrap_or(line)) {
            break;
        }
        at += line.len();
    }
    let mark = if yaml.starts_with(MARK) {
        MARK.len_utf8()
    } else {
        0
    };
    (mark, 0)
}

/// Only white space, or a comment.
fn is_nothing(line: &str) -> bool {
    let text = line.trim_start_matches([' ', '\t', '\n', '\r']);
    text.is_empty() || text.starts_with('#')
}

/// Where a `...` is, after which there can only be comments and lines with a `%`. A second document is wrong.
fn document_end(source: &str, yaml: Range<usize>, steps: &mut Steps) -> Read<usize> {
    let mut at = yaml.start;
    let mut end = None;
    for line in source
        .get(yaml.clone())
        .unwrap_or_default()
        // A CRLF ends two then, the second with nothing in it.
        .split_inclusive(['\n', '\r'])
    {
        steps.add(line.len());
        let line_end = line.trim_end_matches(['\n', '\r']);
        let after = |mark| {
            let after = line_end.strip_prefix(mark);
            after.filter(|after: &&str| after.is_empty() || after.starts_with([' ', '\t']))
        };
        if end.is_some() {
            if !is_nothing(line_end) && !is_directive(line_end) {
                return Err(Stop::Malformed);
            }
        } else if after("---").is_some() {
            return Err(Stop::Malformed);
        } else if let Some(rest) = after("...") {
            if !is_nothing(rest) {
                return Err(Stop::Malformed);
            }
            end = Some(at);
        }
        at += line.len();
    }
    Ok(end.unwrap_or(yaml.end))
}

/// Whether it is a line for the next document, which starts with a `%`. What is behind that can be anything but for the two
/// names that YAML has, by properties/document-end-then-percent, and by the package for these.
fn is_directive(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('%') else {
        return false;
    };
    let words = rest.split([' ', '\t']).filter(|word| !word.is_empty());
    let mut words = words.take_while(|word| !word.starts_with('#'));
    let (name, first, second) = (words.next(), words.next(), words.next());
    match name {
        Some("YAML") => second.is_none() && first.is_some_and(is_version),
        Some("TAG") => second.is_some() && words.next().is_none(),
        _ => true,
    }
}

/// Two numbers with a dot between.
fn is_version(word: &str) -> bool {
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|it| it.is_ascii_digit());
    word.split_once('.')
        .is_some_and(|(one, two)| is_number(one) && is_number(two))
}

/// What can stand before a value.
#[derive(Clone, Copy, Debug, Default)]
struct Marks<'s> {
    anchor: Option<&'s str>,
    tag: Option<&'s str>,
    places: MarkPlaces,
}

impl<'s> Marks<'s> {
    fn are_none(&self) -> bool {
        self.anchor.is_none() && self.tag.is_none()
    }

    /// No value has two of a kind.
    fn and(self, more: Self) -> Read<Self> {
        if (self.anchor.is_some() && more.anchor.is_some())
            || (self.tag.is_some() && more.tag.is_some())
        {
            return Err(Stop::Malformed);
        }
        Ok(Self {
            anchor: self.anchor.or(more.anchor),
            tag: self.tag.or(more.tag),
            places: std::array::from_fn(|at| {
                let [own, more] = [self.places, more.places].map(|places| places.get(at).copied());
                own.flatten().or(more.flatten())
            }),
        })
    }
}

/// A text that is in the YAML as it is, or that had to be put together.
#[derive(Debug)]
enum Text {
    There(Range<usize>),
    Own(String),
}

/// Something that was read, before its anchor and its tag count.
#[derive(Debug)]
enum Found {
    /// Without quotes, so it can be a number and the like.
    Plain(Text),
    Quoted(Text),
    /// A list, a mapping or an alias.
    Node(u32),
}

/// A list or a mapping of lines that is not at its end.
struct Block<'s> {
    column: isize,
    start: usize,
    /// The first of its parts in [`Reader::open`].
    first: usize,
    /// Its own.
    marks: Marks<'s>,
    waits_for: Wait,
}

/// For which value a [`Block`] waits.
#[derive(Clone, Copy)]
enum Wait {
    Item,
    /// After a `?`, which is at this place.
    Key(usize),
    /// That of this key.
    Value(u32),
}

/// A `[` or a `{` that is not at its end.
struct Flow<'s> {
    is_mapping: bool,
    start: usize,
    first: usize,
    /// The start of the entry, and of its line.
    entry: usize,
    line: usize,
    /// The entry has a `?`.
    is_marked: bool,
    /// If its value is next.
    key: Option<u32>,
    /// See [`Reader::is_joined`].
    is_joined: bool,
    /// Those before the brackets that are open in this one.
    marks: Marks<'s>,
}

/// Where a value is looked for. `parent` is the column of what it belongs to. `can_nest` says whether a list or a
/// mapping can start on this line, and `is_value` that it is after a key, where a list needs no spaces.
#[derive(Clone, Copy)]
struct Before {
    parent: isize,
    can_nest: bool,
    is_value: bool,
    /// It is after a `?`.
    is_key: bool,
    /// The lines after the first of a value are further in than this, if it starts on this line.
    lines: isize,
}

/// What was found there.
enum Next {
    /// All of a value.
    Value(u32),
    /// A block starts, whose first value is there.
    Inside(Before),
}

/// A state to go back to.
type Mark = (usize, usize, bool);

struct Reader<'s, 'b> {
    /// The note up to the end of the YAML.
    text: &'s str,
    at: usize,
    /// Where the line starts.
    line: usize,
    /// There is a tab between the start of the line, or its last mark, and here.
    has_tab: bool,
    /// The column of the comment that is the furthest out, of those before the value that is read, on lines of their own and
    /// either without white space behind their `#`, or behind a tab, or at the start of the line below an empty one.
    comment: Option<isize>,
    blocks: Vec<Block<'s>>,
    /// `[` and `{` in one another.
    flow: usize,
    /// Nothing is between the last mark of a value in brackets and the value.
    is_joined: bool,
    tree: Properties<'s>,
    /// The parts of all lists and mappings that are not at their end yet. In a list both are the same.
    open: Vec<[u32; 2]>,
    anchors: HashMap<&'s str, u32>,
    /// How often each value with an anchor counts, and the most that is in it. Only for those that have an alias.
    used: HashMap<u32, [u32; 2]>,
    /// Where each alias is, and its value.
    aliases: Vec<[u32; 2]>,
    aliased: u32,
    steps: &'b mut Steps,
    budget: Budget,
}

impl<'s> Reader<'s, '_> {
    // Where it is.

    fn byte(&self, after: usize) -> Option<u8> {
        self.text.as_bytes().get(self.at + after).copied()
    }

    fn is_end(&self) -> bool {
        self.at >= self.text.len()
    }

    /// How long the line ending is that is so far ahead. A lone CR is one.
    fn line_ending(&self, after: usize) -> Option<usize> {
        match self.byte(after)? {
            b'\n' => Some(1),
            b'\r' if self.byte(after + 1) == Some(b'\n') => Some(2),
            b'\r' => Some(1),
            _ => None,
        }
    }

    fn is_line_end(&self) -> bool {
        self.is_end() || self.line_ending(0).is_some()
    }

    /// Whether a mark can end there.
    fn is_space(&self, after: usize) -> bool {
        matches!(self.byte(after), None | Some(b' ' | b'\t' | b'\n' | b'\r'))
    }

    /// `,`, `[`, `]`, `{` or `}` in one of the last two.
    fn is_flow_mark(&self, after: usize) -> bool {
        self.flow > 0 && self.byte(after).is_some_and(is_flow_mark)
    }

    /// A `-`, `?` or `:` that is one, and not the start of a text.
    fn is_mark(&self, mark: u8) -> bool {
        self.byte(0) == Some(mark) && (self.is_space(1) || (mark != b'-' && self.is_flow_mark(1)))
    }

    fn column(&self) -> isize {
        column(self.line, self.at)
    }

    /// Asked in each loop.
    fn work(&mut self, bytes: usize) -> Read<()> {
        self.steps.add(bytes);
        if self.steps.are_too_many() {
            return Err(Stop::TooLarge);
        }
        Ok(())
    }

    fn mark(&self) -> Mark {
        (self.at, self.line, self.has_tab)
    }

    fn back(&mut self, mark: Mark) {
        (self.at, self.line, self.has_tab) = mark;
    }

    // White space.

    fn next_line(&mut self, ending: usize) {
        self.at += ending;
        self.line = self.at;
        self.has_tab = false;
    }

    fn spaces(&mut self) -> Read<()> {
        while let Some(byte @ (b' ' | b'\t')) = self.byte(0) {
            self.work(1)?;
            self.has_tab |= byte == b'\t';
            self.at += 1;
        }
        Ok(())
    }

    /// Goes over white space, line endings and comments. Says whether it is on another line now.
    fn skip(&mut self) -> Read<bool> {
        let mut is_new = false;
        loop {
            self.spaces()?;
            self.work(1)?;
            if let Some(ending) = self.line_ending(0) {
                self.next_line(ending);
                is_new = true;
            } else if self.byte(0) == Some(b'#') && self.is_after_space() {
                // Right behind the first tab, and else without a space of its own if there is no tab. By
                // properties/tab-comment-then-text and its neighbours, and by the package with white space behind the tab.
                let before = self.text.get(self.line..self.at).unwrap_or_default();
                let indent = before.find('\t').unwrap_or(before.len());
                let touches = if self.has_tab {
                    indent + 1 == before.len()
                } else {
                    !self.is_space(1)
                };
                // One at the start of a line, and right below an empty one.
                let above = self.text.get(..self.at).unwrap_or_default();
                let is_apart = above.ends_with("\n\n");
                if is_new && (touches || is_apart) {
                    let least = self.comment.unwrap_or(isize::MAX);
                    // The tab itself has no width.
                    self.comment = Some(column(0, indent).min(least));
                }
                self.rest_of_line()?;
            } else {
                return Ok(is_new);
            }
        }
    }

    /// Whether there is only white space before this place in the line. It is read backwards, or else all marks of a line
    /// would read what is before the first.
    fn starts_line(&mut self, at: usize) -> Read<bool> {
        let before = self.text.as_bytes().get(self.line..at).unwrap_or_default();
        let is_text = |byte: &u8| !matches!(byte, b' ' | b'\t');
        let text = before.iter().rposition(is_text);
        let spaces = text.map_or(before.len(), |text| before.len() - text - 1);
        self.work(spaces)?;
        Ok(text.is_none())
    }

    fn is_after_space(&self) -> bool {
        let before = self.text.as_bytes().get(self.line..self.at);
        matches!(before.and_then(<[u8]>::last), None | Some(b' ' | b'\t'))
    }

    /// Up to its line ending.
    fn rest_of_line(&mut self) -> Read<&'s str> {
        let rest = self.text.get(self.at..).unwrap_or_default();
        let line = rest.split(['\n', '\r']).next().unwrap_or_default();
        self.work(line.len() + 1)?;
        self.at += line.len();
        Ok(line)
    }

    /// After a value there can only be a comment.
    fn end_of_value(&mut self) -> Read<()> {
        let from = self.at;
        self.spaces()?;
        let is_comment = self.byte(0) == Some(b'#') && self.at > from;
        if self.is_line_end() || is_comment {
            Ok(())
        } else {
            Err(Stop::Malformed)
        }
    }

    /// Goes to the next line of a text, whose start is not part of it. It has to be further in than what the text
    /// belongs to.
    fn next_line_of_text(&mut self, ending: usize, parent: isize) -> Read<bool> {
        self.next_line(ending);
        while self.byte(0) == Some(b' ') {
            self.work(1)?;
            self.at += 1;
        }
        let is_inside = self.column() > parent;
        self.spaces()?;
        self.work(1)?;
        // As in the package, a tab does not make a blank line.
        Ok(is_inside || (self.is_line_end() && !self.has_tab))
    }

    // Anchors, tags and aliases.

    fn marks(&mut self) -> Read<Marks<'s>> {
        let mut marks = Marks::default();
        loop {
            let from = self.at;
            let more = match self.byte(0) {
                Some(b'&') => {
                    let name = self.name()?;
                    // A value does not contain itself.
                    self.anchors.remove(name);
                    Marks {
                        anchor: Some(name),
                        tag: None,
                        places: [Some([offset(from), offset(self.at)]), None],
                    }
                }
                Some(b'!') => {
                    self.tag()?;
                    Marks {
                        anchor: None,
                        tag: self.text.get(from..self.at),
                        places: [None, Some([offset(from), offset(self.at)])],
                    }
                }
                _ => return Ok(marks),
            };
            let is_open = matches!(self.byte(0), Some(b'[' | b'{'));
            if !self.is_space(0) && (is_open || !self.is_flow_mark(0)) {
                // In brackets it needs no space, if it is no key.
                if self.flow == 0 {
                    return Err(Stop::Malformed);
                }
                self.is_joined = true;
            }
            marks = marks.and(more)?;
            self.spaces()?;
        }
    }

    /// Of an anchor or an alias, after its mark.
    fn name(&mut self) -> Read<&'s str> {
        self.at += 1;
        let from = self.at;
        while !self.is_space(0) && !self.byte(0).is_some_and(is_flow_mark) {
            self.work(1)?;
            self.at += 1;
        }
        let name = self.text.get(from..self.at).unwrap_or_default();
        if name.is_empty() {
            return Err(Stop::Malformed);
        }
        Ok(name)
    }

    fn tag(&mut self) -> Read<()> {
        let from = self.at;
        self.at += 1;
        if self.byte(0) == Some(b'<') {
            while self.byte(0) != Some(b'>') {
                if self.is_space(0) {
                    return Err(Stop::Malformed);
                }
                self.work(1)?;
                self.at += 1;
            }
            self.at += 1;
            return Ok(());
        }
        while self.byte(0).is_some_and(|byte| {
            byte.is_ascii_alphanumeric() || b"-#;/?:@&=+$_.!~*'()%".contains(&byte)
        }) {
            self.work(1)?;
            self.at += 1;
        }
        // Only `!` and `!!` have a meaning without a line that gives them one.
        let name = self.text.get(from..self.at).unwrap_or_default();
        let mut codes = name.split('%').skip(1);
        let is_code = |code: &str| {
            let digits = code.as_bytes().get(..2);
            digits.is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
        };
        if !codes.all(is_code) {
            return Err(Stop::Malformed);
        }
        let after = name.strip_prefix("!!").or(name.strip_prefix('!'));
        if name == "!!" || after.is_some_and(|name| name.contains('!')) {
            return Err(Stop::Malformed);
        }
        Ok(())
    }

    fn alias(&mut self) -> Read<u32> {
        let from = self.at;
        let name = self.name()?;
        let target = self.anchors.get(name).copied().ok_or(Stop::Malformed)?;
        self.aliased = self.aliased.saturating_add(self.tree.size(target));
        if self.aliased > self.budget.aliased || self.is_used_too_often(target, offset(from))? {
            return Err(Stop::TooLarge);
        }
        self.tree.copy(target, from..self.at, true)
    }

    /// Each anchor counts for the times that it is used, and for what the anchors count for that are used in it. More than
    /// 100 are too many, by properties/boundary-yaml-alias-99-times and -100-times. How those count that are in one another is
    /// what the package answers.
    fn is_used_too_often(&mut self, target: u32, at: u32) -> Read<bool> {
        let used = match self.used.get(&target) {
            Some([times, inside]) => [times + 1, *inside],
            None => [2, self.most_inside(target)?],
        };
        let room = self.used.try_reserve(1);
        room.map_err(|_| Stop::OutOfMemory)?;
        self.used.insert(target, used);
        let room = self.aliases.try_reserve(1);
        room.map_err(|_| Stop::OutOfMemory)?;
        self.aliases.push([at, target]);
        Ok(used[0].saturating_mul(used[1]) > MOST_ALIASES)
    }

    /// The most that an alias in it counts for, 1 for any other text, and 0 for nothing.
    fn most_inside(&mut self, target: u32) -> Read<u32> {
        let span = self.tree.span(target);
        let first = self
            .aliases
            .partition_point(|[at, _]| *at < offset(span.start));
        let mut most = u32::from(self.tree.has_text(target));
        for at in first..self.aliases.len() {
            self.work(1)?;
            let Some([at, other]) = self.aliases.get(at).copied() else {
                break;
            };
            if at >= offset(span.end) {
                break;
            }
            let [times, inside] = self.used.get(&other).copied().unwrap_or_default();
            most = most.max(times.saturating_mul(inside));
        }
        Ok(most)
    }

    // Values.

    fn add(&mut self, marks: Marks<'s>, found: Found, span: Range<usize>) -> Read<u32> {
        let id = match found {
            Found::Node(id) => id,
            Found::Quoted(text) if marks.tag.is_none() => self.text_node(text, span)?,
            Found::Plain(text) | Found::Quoted(text) => {
                let characters = match &text {
                    Text::There(range) => self.text.get(range.clone()).unwrap_or_default(),
                    Text::Own(text) => text,
                };
                self.steps.add(characters.len());
                match value(characters, marks.tag) {
                    Some(value) => self.tree.add(value, span)?,
                    None => self.text_node(text, span)?,
                }
            }
        };
        if !marks.are_none() {
            self.tree.set_marks(id, marks.places)?;
        }
        if let Some(name) = marks.anchor {
            let room = self.anchors.try_reserve(1);
            room.map_err(|_| Stop::OutOfMemory)?;
            self.anchors.insert(name, id);
        }
        Ok(id)
    }

    /// The name that a key gets is not for the aliases of its anchor.
    fn add_key(&mut self, marks: Marks<'s>, found: Found, span: Range<usize>) -> Read<u32> {
        let key = self.add(marks, found, span.clone())?;
        if marks.anchor.is_some() {
            let copy = self.tree.copy(key, span, false)?;
            self.tree.set_marks(copy, marks.places)?;
            return Ok(copy);
        }
        Ok(key)
    }

    fn text_node(&mut self, text: Text, span: Range<usize>) -> Read<u32> {
        match text {
            Text::There(text) => self.tree.add(Kept::there(text), span),
            Text::Own(text) => self.tree.add_own(text, span),
        }
    }

    /// Nothing is there, which is a value too.
    fn empty(&mut self, marks: Marks<'s>, at: usize) -> Read<u32> {
        self.add(marks, Found::Plain(Text::There(at..at)), at..at)
    }

    fn keep(&mut self, part: [u32; 2]) -> Read<()> {
        self.open.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
        self.open.push(part);
        Ok(())
    }

    fn check_depth(&self) -> Read<()> {
        if self.blocks.len() + self.flow >= usize::from(self.budget.depth) {
            return Err(Stop::TooLarge);
        }
        Ok(())
    }

    // Blocks.

    /// Reads all values of all blocks.
    fn document(&mut self) -> Read<u32> {
        let mut before = Before {
            parent: -1,
            can_nest: true,
            is_value: false,
            is_key: false,
            lines: -1,
        };
        self.byte_order_mark()?;
        loop {
            let mut next = self.value(before)?;
            before = loop {
                match next {
                    Next::Inside(before) => break before,
                    Next::Value(id) => match self.blocks.pop() {
                        Some(block) => next = self.after_value(block, id)?,
                        None => return Ok(id),
                    },
                }
            };
        }
    }

    fn open_block(&mut self, block: Block<'s>) -> Read<()> {
        self.check_depth()?;
        let room = self.blocks.try_reserve(1);
        room.map_err(|_| Stop::OutOfMemory)?;
        self.blocks.push(block);
        Ok(())
    }

    fn value(&mut self, before: Before) -> Read<Next> {
        let Before {
            parent,
            mut can_nest,
            is_value,
            is_key,
            lines,
        } = before;
        // Those on lines of their own are of the whole value, and others of its first key.
        let mut outer = Marks::default();
        self.comment = None;
        // The lines after the first of a value have to be further in than a `:` that is the first in the line.
        let line = self.text.get(self.line..self.at).unwrap_or_default();
        let is_first = line.ends_with(':') && self.starts_line(self.at - 1)?;
        let mut line_parent = if is_first { self.column() - 1 } else { lines };
        loop {
            let from = self.at;
            let is_below = self.skip()?;
            if is_below {
                can_nest = true;
                // Such a comment that is less far in has the lines after the first go on where it is.
                line_parent = self.comment.map_or(parent, |it| parent.min(it - 1));
                let is_list = is_value && self.column() == parent && self.is_mark(b'-');
                if self.is_end() || (self.column() <= parent && !is_list) {
                    // A last line of white space alone counts as if there were something in it.
                    if self.is_end() && self.starts_line(self.at)? {
                        self.check_tab(parent)?;
                    }
                    let is_next = is_value && !is_key && !self.is_end() && self.column() == parent;
                    if is_next && self.is_tab_below(from, parent) {
                        return Err(Stop::Malformed);
                    }
                    return self.empty(outer, from).map(Next::Value);
                }
                self.check_tab(parent)?;
            } else if self.is_end() {
                return self.empty(outer, from).map(Next::Value);
            }
            let start = self.at;
            let has_tab = self.has_tab;
            let marks = self.marks()?;
            // As in the package, a tab after a `-` is wrong before an anchor or a tag.
            if has_tab && can_nest && !marks.are_none() {
                return Err(Stop::Malformed);
            }
            // The `:` of a key of nothing, also behind an anchor or a tag of that.
            if is_key && is_below && self.is_mark(b':') {
                return self.empty(outer.and(marks)?, self.at).map(Next::Value);
            }
            let can_nest = can_nest && !has_tab;
            if marks.are_none() || !(self.is_line_end() || self.byte(0) == Some(b'#')) {
                return self.node(line_parent, start, can_nest, [outer, marks]);
            }
            outer = outer.and(marks)?;
        }
    }

    /// The next line has nothing but white space, and a tab no further in than the key, by
    /// properties/boundary-yaml-tab-alone. That is wrong if the next key of the same mapping follows.
    fn is_tab_below(&mut self, from: usize, parent: isize) -> bool {
        self.steps.add(self.at - from);
        let below = self.text.get(from..self.at).unwrap_or_default();
        let ending = below.find(['\n', '\r']).unwrap_or(below.len());
        let below = below.get(ending..).unwrap_or_default();
        let after_ending = below.strip_prefix("\r\n").or(below.get(1..));
        let below = after_ending.unwrap_or_default();
        let spaces = below.len() - below.trim_start_matches(' ').len();
        let has_tab = below.as_bytes().get(spaces) == Some(&b'\t');
        has_tab && column(0, spaces) <= parent && {
            let after = below.trim_start_matches([' ', '\t']);
            after.starts_with(['\n', '\r'])
        }
    }

    /// One below blank lines and comments is not part of the first key.
    fn byte_order_mark(&mut self) -> Read<()> {
        let start = self.mark();
        let is_there = self.skip()?;
        let rest = self.text.get(self.at..).unwrap_or_default();
        if is_there && self.at == self.line && rest.starts_with('\u{feff}') {
            self.at += '\u{feff}'.len_utf8();
            self.line = self.at;
        } else {
            self.back(start);
        }
        Ok(())
    }

    /// Tabs do not count as indentation.
    fn check_tab(&mut self, parent: isize) -> Read<()> {
        let indentation = self.text.as_bytes().get(self.line..self.at);
        let mut bytes = indentation.unwrap_or_default().iter();
        let spaces = bytes.position(|byte| *byte != b' ');
        self.work(spaces.unwrap_or(self.at - self.line))?;
        if spaces.is_some_and(|spaces| column(0, spaces) <= parent) {
            return Err(Stop::Malformed);
        }
        Ok(())
    }

    /// `start` is before its marks.
    fn node(
        &mut self,
        parent: isize,
        start: usize,
        can_nest: bool,
        [outer, inner]: [Marks<'s>; 2],
    ) -> Read<Next> {
        let column = column(self.line, start);
        let block = Block {
            column,
            start,
            first: self.open.len(),
            marks: outer,
            waits_for: Wait::Item,
        };
        if self.is_mark(b'-') {
            if !can_nest || !inner.are_none() {
                return Err(Stop::Malformed);
            }
            return self.item(block);
        }
        if self.is_mark(b'?') || self.is_mark(b':') {
            if !can_nest {
                return Err(Stop::Malformed);
            }
            return self.entry(block, inner, None);
        }
        let from = self.at;
        if let Some(b'|' | b'>') = self.byte(0) {
            let (text, end) = self.literal(parent)?;
            let text = Found::Quoted(Text::Own(text));
            return self
                .add(outer.and(inner)?, text, from..end)
                .map(Next::Value);
        }
        let line = self.line;
        let first = self.one_line(parent)?;
        let after = self.mark();
        self.spaces()?;
        if self.is_mark(b':') {
            let is_key = self.line == line && self.is_short(from, after.0)?;
            if can_nest && is_key {
                let first = Some((first, from..after.0));
                return self.entry(block, inner, first);
            }
            if can_nest || !matches!(self.text.as_bytes().get(from), Some(b'[' | b'{')) {
                return Err(Stop::Malformed);
            }
            return self
                .add(outer.and(inner)?, first, from..after.0)
                .map(Next::Value);
        }
        self.back(after);
        let marks = outer.and(inner)?;
        let found = self.rest_of(first, from, parent)?;
        self.check_alias(from, marks)?;
        let end = self.at;
        self.end_of_value()?;
        self.add(marks, found, from..end).map(Next::Value)
    }

    /// What has a `*` stands for something that has its own marks.
    fn check_alias(&self, from: usize, marks: Marks) -> Read<()> {
        let is_alias = self.text.as_bytes().get(from) == Some(&b'*');
        if is_alias && !marks.are_none() {
            return Err(Stop::Malformed);
        }
        Ok(())
    }

    fn is_short(&mut self, from: usize, to: usize) -> Read<bool> {
        let text = self.text.get(from..to).unwrap_or_default();
        if text.len() <= LONGEST_KEY {
            return Ok(true);
        }
        // In brackets, one key can be in many others.
        self.work(LONGEST_KEY)?;
        Ok(text.chars().nth(LONGEST_KEY).is_none())
    }

    /// Of a list, at its `-`.
    fn item(&mut self, block: Block<'s>) -> Read<Next> {
        self.work(1)?;
        let parent = block.column;
        self.open_block(block)?;
        Ok(Next::Inside(self.after_mark(parent, false)))
    }

    /// After a `-` or a `?`, or the `:` below that, a block can start on the same line.
    fn after_mark(&mut self, parent: isize, is_value: bool) -> Before {
        self.at += 1;
        self.has_tab = false;
        Before {
            parent,
            can_nest: true,
            is_value,
            is_key: false,
            lines: parent,
        }
    }

    /// The last block has the value that it waited for.
    fn after_value(&mut self, mut block: Block<'s>, id: u32) -> Read<Next> {
        let end = self.at;
        let column = block.column;
        let is_over = match block.waits_for {
            Wait::Item => {
                self.keep([id, id])?;
                let next = self.next(column)?;
                if next.is_some_and(|next| next > column) {
                    return Err(Stop::Malformed);
                }
                if next.is_some() && self.is_mark(b'-') {
                    return self.item(block);
                }
                let list = self
                    .tree
                    .close_list(&mut self.open, block.first, block.start)?;
                let place = block.start..block.start;
                let list = self.add(block.marks, Found::Node(list), place)?;
                return Ok(Next::Value(list));
            }
            Wait::Key(from) => {
                let key = self.add_key(Marks::default(), Found::Node(id), from..from)?;
                let mut next = self.next(column)?;
                if next.is_some() && self.is_mark(b':') {
                    block.waits_for = Wait::Value(key);
                    self.open_block(block)?;
                    return Ok(Next::Inside(self.after_mark(column, true)));
                }
                // As in the package, also behind blank lines and comments.
                let line = self.text.get(self.line..self.at).unwrap_or_default();
                if next.is_none() && line.starts_with('\t') {
                    return Err(Stop::Malformed);
                }
                let value = self.empty(Marks::default(), end)?;
                self.keep([key, value])?;
                // What does not belong there is dropped, by properties/boundary-yaml-explicit-key-then-list.
                let is_list = next == Some(column) && self.is_mark(b'-');
                // But a `:` has a key of nothing again, unless it is in what is dropped.
                let has_parts = matches!(self.byte(0), Some(b'-' | b'|' | b'>'));
                let start = next;
                let mut has_key = false;
                while next.is_some_and(|next| next > column || (is_list && self.is_mark(b'-'))) {
                    let is_inside = if has_key {
                        next >= start
                    } else {
                        has_parts && next > start
                    };
                    if self.is_mark(b':') && !is_inside {
                        break;
                    }
                    let line = self.rest_of_line()?;
                    if !has_parts && !has_key {
                        // The white space behind each word is read again.
                        self.work(2 * line.len())?;
                        has_key = starts_with_key(line);
                    }
                    next = self.next(column)?;
                }
                next.is_none()
            }
            Wait::Value(key) => {
                self.keep([key, id])?;
                let next = self.next(column)?;
                // A `:` further in, or behind brackets, belongs to a key of nothing, by
                // properties/boundary-yaml-colon-after-list.
                if next.is_some_and(|next| next > column) && !self.is_mark(b':') {
                    return Err(Stop::Malformed);
                }
                next.is_none()
            }
        };
        if !is_over {
            let marks = self.marks()?;
            return self.entry(block, marks, None);
        }
        let mapping = self.close_mapping(block.first, block.start)?;
        let place = block.start..block.start;
        let mapping = self.add(block.marks, Found::Node(mapping), place)?;
        Ok(Next::Value(mapping))
    }

    fn close_mapping(&mut self, first: usize, start: usize) -> Read<u32> {
        let open = &mut self.open;
        self.tree.close_mapping(open, first, start, self.steps)
    }

    /// Of a mapping, at its key, or after that if it has been read. The marks are before it.
    fn entry(
        &mut self,
        mut block: Block<'s>,
        marks: Marks<'s>,
        key: Option<(Found, Range<usize>)>,
    ) -> Read<Next> {
        self.work(1)?;
        let column = block.column;
        if key.is_none() && self.is_mark(b'?') {
            if !marks.are_none() {
                return Err(Stop::Malformed);
            }
            if self.is_apart(&block, true)? {
                let start = self.mark();
                self.at += 1;
                self.spaces()?;
                let lines = self.column();
                let marks = self.marks()?;
                if self.is_mark(b':') {
                    block.waits_for = Wait::Value(self.empty(marks, self.at)?);
                    self.open_block(block)?;
                    return Ok(Next::Inside(Before {
                        lines,
                        ..self.after_mark(column, true)
                    }));
                }
                self.back(start);
            }
            block.waits_for = Wait::Key(self.at);
            self.open_block(block)?;
            return Ok(Next::Inside(Before {
                is_key: true,
                ..self.after_mark(column, true)
            }));
        }
        let line = self.line;
        let (key, span) = match key {
            Some(key) => key,
            None => {
                if matches!(self.byte(0), Some(b'[' | b'{')) && self.is_apart(&block, false)? {
                    return Err(Stop::Malformed);
                }
                let from = self.at;
                let key = if self.is_mark(b':') {
                    Found::Plain(Text::There(from..from))
                } else {
                    self.one_line(column)?
                };
                let end = self.at;
                self.spaces()?;
                (key, from..end)
            }
        };
        let is_key = self.line == line && self.is_short(span.start, span.end)?;
        // After another entry it can be on a later line, further in.
        let can_be_below = is_key && self.open.len() > block.first && span.start < span.end;
        let is_below = can_be_below && !self.is_mark(b':');
        if is_below && self.next(column)?.is_none_or(|next| next == column) {
            return Err(Stop::Malformed);
        }
        if !is_key || !self.is_mark(b':') {
            return Err(Stop::Malformed);
        }
        self.check_alias(span.start, marks)?;
        block.waits_for = Wait::Value(self.add_key(marks, key, span)?);
        self.open_block(block)?;
        if is_below {
            return Ok(Next::Inside(self.after_mark(column, true)));
        }
        self.at += 1;
        Ok(Next::Inside(Before {
            parent: column,
            can_nest: false,
            is_value: true,
            is_key: false,
            lines: column,
        }))
    }

    /// Whether a blank line or a comment is between the entry before and this key, so that the key starts anew. Then it
    /// cannot be in brackets, by properties/boundary-yaml-key-list-behind-blank-line. And a `?` is dropped that has a
    /// `:` behind it, by properties/malformed-yaml-explicit-key-odd-signs-over-lines.
    ///
    /// Comments that are further in than the key belong to the entry before, by
    /// properties/comment-one-in-then-list-key. All else here is by the package.
    fn is_apart(&mut self, block: &Block, is_marked: bool) -> Read<bool> {
        let before = self.open.get(block.first..).and_then(<[_]>::last);
        let Some([key, value]) = before.copied() else {
            return Ok(false);
        };
        let between = self.text.get(self.tree.span(value).end..self.at);
        let between = between.unwrap_or_default();
        self.steps.add(between.len());
        let last = self.tree.last(value, self.steps);
        if !last.has_text && !last.is_literal {
            // Below nothing, a key in brackets can always be there. So can one with a `?`, if a list or a mapping is above it.
            let is_below_block =
                last.blocks.is_some() || self.tree.last(key, self.steps).blocks.is_some();
            if !is_marked || is_below_block {
                return Ok(false);
            }
        }
        // The columns of the first and the last list or mapping of lines in that entry.
        let blocks = match last.blocks {
            Some([first, last]) => Some([self.column_of(first)?, self.column_of(last)?]),
            None => None,
        };
        let blocks = blocks.filter(|[first, _]| *first > 0);
        let least = blocks.map_or(block.column + 1, |[first, _]| first);
        let (mut is_closed, mut is_below, mut is_attached) = (false, false, true);
        // The first is the rest of the last line of that entry.
        let mut rest = split_line(between).map_or("", |(_, rest)| rest);
        if last.is_literal && !last.has_text {
            // It has one that is blank.
            let blank = split_line(rest).filter(|(line, _)| line.trim_start().is_empty());
            rest = blank.map_or(rest, |(_, rest)| rest);
        }
        while let Some((line, after)) = split_line(rest) {
            rest = after;
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let column = column(0, spaces);
            let text = line.trim_start_matches([' ', '\t']);
            let is_comment = text.starts_with('#');
            is_below = true;
            if !is_comment && !text.is_empty() {
                // It was dropped behind a key with a `?`.
                is_attached = true;
                continue;
            }
            is_attached = is_comment && column >= least;
            if is_attached && blocks.is_some_and(|[_, last]| column <= last || is_closed) {
                return Ok(false);
            }
            is_closed |= is_comment && !is_attached;
        }
        if last.is_literal {
            return Ok(is_below);
        }
        let is_inside = !is_marked && block.column > 0;
        Ok(is_inside || !is_attached || (is_closed && last.has_text))
    }

    /// Of a place on any line before this one.
    fn column_of(&mut self, at: usize) -> Read<isize> {
        let before = self.text.get(..at).unwrap_or_default();
        let line = before.rfind(['\n', '\r']).map_or(0, |ending| ending + 1);
        self.work(at - line)?;
        Ok(column(line, at))
    }

    /// Goes to the next that is something, and says its column. None if that is further out than this.
    fn next(&mut self, column: isize) -> Read<Option<isize>> {
        self.skip()?;
        if self.is_end() || self.column() < column {
            return Ok(None);
        }
        if self.has_tab && self.starts_line(self.at)? {
            return Err(Stop::Malformed);
        }
        Ok(Some(self.column()))
    }

    // Texts.

    /// What can be a key: of a text without quotes only the part on this line.
    fn one_line(&mut self, parent: isize) -> Read<Found> {
        match self.byte(0) {
            Some(quote @ (b'"' | b'\'')) => self.quoted(quote, parent).map(Found::Quoted),
            Some(b'[' | b'{') => self.flow(parent).map(Found::Node),
            Some(b'*') => self.alias().map(Found::Node),
            _ => {
                self.check_start()?;
                let from = self.at;
                self.plain_line()?;
                Ok(Found::Plain(Text::There(from..self.at)))
            }
        }
    }

    /// The same with the other lines, if it is no key.
    fn rest_of(&mut self, found: Found, from: usize, parent: isize) -> Read<Found> {
        match found {
            Found::Plain(_) => self.plain_lines(from, parent).map(Found::Plain),
            found => Ok(found),
        }
    }

    fn check_start(&self) -> Read<()> {
        let is_wrong = match self.byte(0) {
            Some(b'-' | b'?' | b':') => self.is_space(1) || self.is_flow_mark(1),
            Some(byte) => is_flow_mark(byte) || b"#&*!|>'\"%@`".contains(&byte),
            None => false,
        };
        if is_wrong {
            return Err(Stop::Malformed);
        }
        Ok(())
    }

    /// Goes to the end of the text on this line, before the spaces after it.
    fn plain_line(&mut self) -> Read<()> {
        let mut end = self.at;
        while !self.is_line_end() {
            self.work(1)?;
            match self.byte(0) {
                Some(b' ' | b'\t') => {
                    self.at += 1;
                    if self.byte(0) == Some(b'#') {
                        break;
                    }
                    continue;
                }
                Some(b':') if self.is_mark(b':') => break,
                _ if self.is_flow_mark(0) => break,
                _ => {}
            }
            self.at += 1;
            end = self.at;
        }
        self.at = end;
        Ok(())
    }

    /// Goes on at the end of its first line.
    fn plain_lines(&mut self, from: usize, parent: isize) -> Read<Text> {
        let mut all = Text::There(from..self.at);
        loop {
            self.work(1)?;
            let end = self.mark();
            self.spaces()?;
            let mut endings = 0;
            let mut is_inside = true;
            while let Some(ending) = self.line_ending(0).filter(|_| is_inside) {
                is_inside = self.next_line_of_text(ending, parent)?;
                endings += 1;
            }
            let is_other = self.byte(0) == Some(b'#') || self.is_flow_mark(0);
            let is_value = self.is_mark(b':');
            // In brackets it is wrong if it is not further in, wherever that is found.
            let is_over = endings == 0 || self.is_end() || is_other || is_value;
            if is_over || !is_inside {
                self.back(end);
                return Ok(all);
            }
            let from = self.at;
            self.plain_line()?;
            let line = self.text.get(from..self.at).unwrap_or_default();
            let text = self.own(&mut all)?;
            fold(text, endings)?;
            push(text, line)?;
        }
    }

    fn own<'t>(&self, text: &'t mut Text) -> Read<&'t mut String> {
        if let Text::There(range) = text {
            let mut own = String::new();
            push(&mut own, self.text.get(range.clone()).unwrap_or_default())?;
            *text = Text::Own(own);
        }
        match text {
            Text::Own(own) => Ok(own),
            Text::There(_) => Err(Stop::Malformed),
        }
    }

    /// As in the package, one that is not closed is still a text if its last character is an escaped quote, but not in
    /// brackets. It goes on to the end of all, or up to a line that is not further in, if there is a quote below that.
    /// By properties/boundary-yaml-quote-escaped-at-end and boundary-yaml-single-quote-never-closed-then-empty.
    fn quoted(&mut self, quote: u8, parent: isize) -> Read<Text> {
        self.at += 1;
        let from = self.at;
        // As long as it is as it stands there.
        let mut all = Text::There(from..from);
        // No quote closes it.
        let mut is_open = false;
        loop {
            let length = match self.next_special(self.at, quote)? {
                Some(length) => length,
                None if self.is_end() && self.ends_with(from, quote) => return Ok(all),
                None => return Err(Stop::Malformed),
            };
            let part = self.at..self.at + length;
            self.at = part.end;
            let is_quote = self.byte(0) == Some(quote);
            if is_quote && self.byte(1) != Some(quote) || (is_quote && quote == b'"') {
                self.at += 1;
                if let Text::Own(text) = &mut all {
                    push(text, self.text.get(part).unwrap_or_default())?;
                    return Ok(all);
                }
                return Ok(Text::There(from..part.end));
            }
            let part = self.text.get(part).unwrap_or_default();
            let before = self.mark();
            let mut ending = self.line_ending(0);
            if ending.is_none() {
                let text = self.own(&mut all)?;
                push(text, part)?;
                if quote == b'\'' {
                    // Two single quotes are one.
                    push(text, "'")?;
                    self.at += 2;
                    continue;
                }
                self.at += 1;
                ending = self.line_ending(0);
                if ending.is_none() {
                    self.escape(text)?;
                    continue;
                }
            }
            let is_escaped = self.at > before.0;
            let mut endings = 0;
            while let Some(ending) = self.line_ending(0).filter(|_| endings == 0 || !is_escaped) {
                if !self.next_line_of_text(ending, parent)? && !is_open {
                    is_open = self.flow == 0 && !self.is_closed_below(quote)?;
                    if !is_open {
                        self.back(before);
                        // A blank line is part of the text then, and it has no end.
                        let is_text = endings == 0 && self.flow == 0 && self.ends_with(from, quote);
                        return if is_text {
                            Ok(all)
                        } else {
                            Err(Stop::Malformed)
                        };
                    }
                }
                endings += 1;
            }
            let text = self.own(&mut all)?;
            if !is_escaped {
                push(text, part.trim_end_matches([' ', '\t']))?;
                fold(text, endings)?;
            }
        }
    }

    /// How far it is to the next that is more than a character in quotes.
    fn next_special(&mut self, from: usize, quote: u8) -> Read<Option<usize>> {
        let rest = self.text.as_bytes().get(from..).unwrap_or_default();
        let is_special = |byte: &u8| {
            matches!(byte, b'\n' | b'\r') || *byte == quote || (*byte == b'\\' && quote == b'"')
        };
        let length = rest.iter().position(is_special);
        self.work(length.unwrap_or(rest.len()) + 1)?;
        Ok(length)
    }

    /// Whether the text up to here, without its first quote, ends with one.
    fn ends_with(&self, from: usize, quote: u8) -> bool {
        let text = self.text.as_bytes().get(from..self.at);
        self.flow == 0 && text.and_then(<[u8]>::last) == Some(&quote)
    }

    /// The same quotes are never looked at twice, because the next text with them starts there.
    fn is_closed_below(&mut self, quote: u8) -> Read<bool> {
        let mut at = self.at;
        while let Some(length) = self.next_special(at, quote)? {
            at += length;
            let next = |after: usize| self.text.as_bytes().get(at + after).copied();
            if next(0) == Some(quote) && (quote == b'"' || next(1) != Some(quote)) {
                return Ok(true);
            }
            let is_pair = matches!(next(0), Some(b'\\' | b'\''));
            at += 1 + usize::from(is_pair);
        }
        Ok(false)
    }

    /// After its backslash.
    fn escape(&mut self, text: &mut String) -> Read<()> {
        let code = self.byte(0).ok_or(Stop::Malformed)?;
        self.at += 1;
        let character = match code {
            b'0' => '\0',
            b'a' => '\u{7}',
            b'b' => '\u{8}',
            b't' | b'\t' => '\t',
            b'n' => '\n',
            b'v' => '\u{b}',
            b'f' => '\u{c}',
            b'r' => '\r',
            b'e' => '\u{1b}',
            b' ' => ' ',
            b'"' => '"',
            b'/' => '/',
            b'\\' => '\\',
            b'N' => '\u{85}',
            b'_' => '\u{a0}',
            b'L' => '\u{2028}',
            b'P' => '\u{2029}',
            b'x' => self.code_point(2)?,
            b'u' => self.code_point(4)?,
            b'U' => self.code_point(8)?,
            _ => return Err(Stop::Malformed),
        };
        push(text, character.encode_utf8(&mut [0; 4]))
    }

    /// Half of a pair is U+FFFD, because no text in Rust can have it.
    fn code_point(&mut self, digits: usize) -> Read<char> {
        let number = self.hexadecimal(digits).ok_or(Stop::Malformed)?;
        self.at += digits;
        if number > u32::from(char::MAX) {
            return Err(Stop::Malformed);
        }
        if (0xd800..0xdc00).contains(&number)
            && self.byte(0) == Some(b'\\')
            && self.byte(1) == Some(b'u')
        {
            self.at += 2;
            let low = self.hexadecimal(4);
            if let Some(low) = low.filter(|low| (0xdc00..0xe000).contains(low)) {
                self.at += 4;
                let number = 0x10000 + ((number - 0xd800) << 10) + (low - 0xdc00);
                return Ok(char::from_u32(number).unwrap_or('\u{fffd}'));
            }
            self.at -= 2;
        }
        Ok(char::from_u32(number).unwrap_or('\u{fffd}'))
    }

    fn hexadecimal(&self, digits: usize) -> Option<u32> {
        let digits = self.text.get(self.at..self.at + digits)?;
        let is_number = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
        u32::from_str_radix(digits, 16).ok().filter(|_| is_number)
    }

    /// After `|` and `>`. Returns the end of its last line too, which is a blank one after a `+`, and is at the start of the next then.
    fn literal(&mut self, parent: isize) -> Read<(String, usize)> {
        let is_folded = self.byte(0) == Some(b'>');
        self.at += 1;
        let mut chomping = None;
        let mut indentation = None;
        while !self.is_space(0) {
            match self.byte(0) {
                Some(mark @ (b'+' | b'-')) if chomping.is_none() => chomping = Some(mark),
                Some(digit @ b'1'..=b'9') if indentation.is_none() => {
                    let outer = usize::try_from(parent).unwrap_or(0);
                    indentation = Some(outer + usize::from(digit - b'0'));
                }
                _ => return Err(Stop::Malformed),
            }
            self.at += 1;
        }
        let mut end = self.at;
        if self.is_dropped_line()? {
            return Ok((String::new(), end));
        }
        self.end_of_value()?;
        self.rest_of_line()?;
        let is_given = indentation.is_some();
        let least = usize::try_from(parent + 1).unwrap_or(0);
        let mut text = String::new();
        // The most spaces on a line before the first text, and the empty lines since the last.
        let (mut most, mut empty, mut lines) = (0, 0, 0);
        let mut has_spaces = false;
        let (mut has_text, mut is_all_blank) = (false, true);
        let mut was_further_in = false;
        while let Some(ending) = self.line_ending(0) {
            let before = self.mark();
            self.next_line(ending);
            let line = self.rest_of_line()?;
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let is_blank = spaces == line.len();
            if !is_blank {
                let indentation = *indentation.get_or_insert(spaces.max(least));
                if spaces < indentation {
                    // Without a text on it, this could be a line between others.
                    if line.trim_start_matches(' ').starts_with('\t') {
                        return Err(Stop::Malformed);
                    }
                    self.back(before);
                    break;
                }
                if !has_text && !is_given && most > indentation {
                    return Err(Stop::Malformed);
                }
                is_all_blank = false;
            }
            lines += usize::from(!self.is_end());
            has_spaces |= spaces > 0;
            let line = indentation.and_then(|indentation| line.get(indentation..));
            let line = line.unwrap_or_default();
            if line.is_empty() {
                most = most.max(spaces);
                empty += usize::from(!self.is_end());
                continue;
            }
            let is_further_in = line.starts_with([' ', '\t']);
            if !has_text {
                push_line_endings(&mut text, empty)?;
            } else if is_folded && !was_further_in && !is_further_in {
                fold(&mut text, empty + 1)?;
            } else {
                push_line_endings(&mut text, empty + 1)?;
            }
            push(&mut text, line)?;
            (has_text, was_further_in, empty) = (true, is_further_in, 0);
            end = self.at;
        }
        // Without a text, spaces that are further in do not count.
        if is_all_blank {
            text.clear();
            // One without its line ending counts if it is the only one, by captures that are not in the corpus yet.
            (has_text, empty) = (false, lines.max(has_spaces.into()));
        }
        if has_text && chomping != Some(b'-') {
            push(&mut text, "\n")?;
        }
        if chomping == Some(b'+') {
            // They are part of it, so a key in brackets can be right below.
            end = self.at;
            push_line_endings(&mut text, empty)?;
        }
        Ok((text, end))
    }

    /// Behind the `|` of a key with a `?`, what starts as a value does is dropped with its line, if that is the last or
    /// the `:` is right below. By properties/malformed-yaml-explicit-key-block-text-with-star, and the package.
    fn is_dropped_line(&mut self) -> Read<bool> {
        let block = self.blocks.last();
        let Some(column) = block.and_then(|block| match block.waits_for {
            Wait::Key(_) => Some(block.column),
            _ => None,
        }) else {
            return Ok(false);
        };
        let start = self.mark();
        self.spaces()?;
        if !matches!(self.byte(0), Some(b'*' | b'&' | b'!' | b'"' | b'\'')) {
            self.back(start);
            return Ok(false);
        }
        self.rest_of_line()?;
        let end = self.mark();
        if let Some(ending) = self.line_ending(0) {
            self.next_line(ending);
            self.spaces()?;
            if !self.is_mark(b':') || self.column() != column {
                return Err(Stop::Malformed);
            }
        }
        self.back(end);
        Ok(true)
    }

    // Lists and mappings in brackets.

    /// Reads all brackets that are in each other.
    fn flow(&mut self, parent: isize) -> Read<u32> {
        let mut open = Vec::new();
        self.open_flow(&mut open)?;
        // What was read, and whether it has quotes or brackets.
        let mut found: Option<(u32, bool)> = None;
        loop {
            let mut flow = open.pop().ok_or(Stop::Malformed)?;
            let is_node_next = match found.take() {
                Some((id, is_closed)) => {
                    let is_next = self.after_flow_node(&mut flow, id, is_closed, parent)?;
                    if !is_next {
                        self.after_entry(&flow, parent)?;
                    }
                    is_next
                }
                None => {
                    self.skip_in_flow(parent)?;
                    if self.byte(0) == Some(flow.close()) {
                        self.at += 1;
                        let id = self.close_flow(&flow)?;
                        self.flow = open.len();
                        let Some(outer) = open.last() else {
                            return Ok(id);
                        };
                        let place = flow.start..flow.start;
                        found = Some((self.add_key(outer.marks, Found::Node(id), place)?, true));
                        continue;
                    }
                    self.start_entry(&mut flow, parent)?;
                    true
                }
            };
            let mut is_open = false;
            if is_node_next {
                self.is_joined = false;
                flow.marks = self.marks()?;
                flow.is_joined = self.is_joined;
                // By properties/boundary-yaml-tag-touching-list-in-brackets and -in-mapping.
                if self.is_joined && (flow.is_mapping || flow.is_marked || flow.key.is_some()) {
                    return Err(Stop::Malformed);
                }
                self.skip_in_flow(parent)?;
                is_open = matches!(self.byte(0), Some(b'[' | b'{'));
                if !is_open {
                    found = Some(self.flow_scalar(flow.marks, parent)?);
                }
            }
            // It has the room that it had.
            open.push(flow);
            if is_open {
                self.open_flow(&mut open)?;
            }
        }
    }

    fn open_flow(&mut self, open: &mut Vec<Flow<'s>>) -> Read<()> {
        self.check_depth()?;
        open.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
        open.push(Flow {
            is_mapping: self.byte(0) == Some(b'{'),
            start: self.at,
            first: self.open.len(),
            entry: self.at,
            line: self.line,
            is_marked: false,
            key: None,
            is_joined: false,
            marks: Marks::default(),
        });
        self.flow = open.len();
        self.at += 1;
        Ok(())
    }

    fn close_flow(&mut self, flow: &Flow) -> Read<u32> {
        let id = if flow.is_mapping {
            self.close_mapping(flow.first, flow.start)?
        } else {
            self.tree
                .close_list(&mut self.open, flow.first, flow.start)?
        };
        self.tree.set_end(id, self.at);
        Ok(id)
    }

    fn start_entry(&mut self, flow: &mut Flow, parent: isize) -> Read<()> {
        if self.byte(0) == Some(b',') {
            return Err(Stop::Malformed);
        }
        (flow.entry, flow.line, flow.key) = (self.at, self.line, None);
        flow.is_marked = self.is_mark(b'?');
        if flow.is_marked {
            self.at += 1;
            self.skip_in_flow(parent)?;
        }
        Ok(())
    }

    /// Says whether the value of a key is next. In a list, a key with its value is a mapping with nothing else.
    fn after_flow_node(
        &mut self,
        flow: &mut Flow,
        id: u32,
        is_closed: bool,
        parent: isize,
    ) -> Read<bool> {
        let (key, value) = match flow.key {
            Some(key) => (key, id),
            None => {
                let end = self.at;
                self.skip_in_flow(parent)?;
                // After quotes and brackets it needs no space.
                let has_value = self.is_mark(b':') || (is_closed && self.byte(0) == Some(b':'));
                if has_value {
                    if flow.is_joined {
                        return Err(Stop::Malformed);
                    }
                    if !flow.is_mapping && !flow.is_marked {
                        let is_key = self.line == flow.line && self.is_short(flow.entry, end)?;
                        if !is_key {
                            return Err(Stop::Malformed);
                        }
                    }
                    flow.key = Some(id);
                    self.at += 1;
                    self.skip_in_flow(parent)?;
                    return Ok(true);
                }
                if !flow.is_mapping && !flow.is_marked {
                    self.keep([id, id])?;
                    return Ok(false);
                }
                (id, self.empty(Marks::default(), end)?)
            }
        };
        let first = self.open.len();
        self.keep([key, value])?;
        if !flow.is_mapping {
            let pair = self.close_mapping(first, flow.entry)?;
            self.keep([pair, pair])?;
        }
        Ok(false)
    }

    /// There is a comma, or the end.
    fn after_entry(&mut self, flow: &Flow, parent: isize) -> Read<()> {
        self.skip_in_flow(parent)?;
        match self.byte(0) {
            Some(b',') => self.at += 1,
            Some(byte) if byte == flow.close() => {}
            _ => return Err(Stop::Malformed),
        }
        Ok(())
    }

    /// Lines have to be further in, but for one that starts with the end of all brackets.
    fn skip_in_flow(&mut self, parent: isize) -> Read<()> {
        if !self.skip()? || self.is_end() {
            return Ok(());
        }
        let is_close = self.flow == 1 && matches!(self.byte(0), Some(b']' | b'}'));
        if is_close && self.column() == parent {
            return Ok(());
        }
        if self.column() <= parent {
            return Err(Stop::Malformed);
        }
        self.check_tab(parent)
    }

    /// Says whether it has quotes.
    fn flow_scalar(&mut self, marks: Marks<'s>, parent: isize) -> Read<(u32, bool)> {
        let from = self.at;
        if matches!(self.byte(0), Some(b',' | b']' | b'}')) || self.is_mark(b':') {
            return Ok((self.empty(marks, from)?, false));
        }
        self.check_alias(from, marks)?;
        let first = self.one_line(parent)?;
        let is_closed = matches!(first, Found::Quoted(_));
        let found = self.rest_of(first, from, parent)?;
        Ok((self.add_key(marks, found, from..self.at)?, is_closed))
    }
}

impl Flow<'_> {
    fn close(&self) -> u8 {
        if self.is_mapping { b'}' } else { b']' }
    }
}

/// The first line, and what is behind its ending. A lone CR is one.
fn split_line(text: &str) -> Option<(&str, &str)> {
    let (line, rest) = text.split_at_checked(text.find(['\n', '\r'])?)?;
    let after = rest.strip_prefix("\r\n").or(rest.get(1..));
    Some((line, after.unwrap_or_default()))
}

/// Before the first is -1.
fn column(line: usize, at: usize) -> isize {
    isize::try_from(at.saturating_sub(line)).unwrap_or(isize::MAX)
}

/// Whether a line of what is dropped starts with a key. One that goes on below is not looked for.
fn starts_with_key(mut line: &str) -> bool {
    while line.starts_with(['&', '!']) {
        let end = line.find([' ', '\t']).unwrap_or(line.len());
        line = line.get(end..).unwrap_or_default().trim_start();
    }
    let is_key = |after: &str| {
        let after = after.trim_start_matches([' ', '\t']).strip_prefix(':');
        after.is_some_and(|it| it.is_empty() || it.starts_with([' ', '\t']))
    };
    let mut quote = None;
    let mut depth = 0;
    let mut before = ' ';
    for (at, character) in line.char_indices() {
        let is_escaped = quote == Some('"') && before == '\\';
        let after = line.get(at + character.len_utf8()..).unwrap_or_default();
        let was_open = quote.is_some() || depth > 0;
        match (quote, character) {
            (Some(open), _) if character == open && !is_escaped => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if at == 0 || depth > 0 => quote = Some(character),
            (None, '[' | '{') if at == 0 || depth > 0 => depth += 1,
            (None, ']' | '}') if depth > 0 => depth -= 1,
            (None, '#') if before == ' ' || before == '\t' => return false,
            (None, '?') if at == 0 && (after.is_empty() || after.starts_with(' ')) => return true,
            _ => {}
        }
        before = if is_escaped { ' ' } else { character };
        // What is behind white space was looked at before that.
        let is_word = at == 0 || !matches!(character, ' ' | '\t');
        if is_word
            && quote.is_none()
            && depth == 0
            && (is_key(after) || (!was_open && at == 0 && is_key(line)))
        {
            return true;
        }
    }
    false
}

fn is_flow_mark(byte: u8) -> bool {
    matches!(byte, b',' | b'[' | b']' | b'{' | b'}')
}

pub(crate) fn push(text: &mut String, more: &str) -> Read<()> {
    crate::wikilink::push(text, more).map_err(|_| Stop::OutOfMemory)
}

/// One line ending is a space, and of several the first goes.
fn fold(text: &mut String, endings: usize) -> Read<()> {
    match endings {
        1 => push(text, " "),
        _ => push_line_endings(text, endings.saturating_sub(1)),
    }
}

fn push_line_endings(text: &mut String, count: usize) -> Read<()> {
    text.try_reserve(count).map_err(|_| Stop::OutOfMemory)?;
    text.extend(std::iter::repeat_n('\n', count));
    Ok(())
}

/// What a text stands for, if it is not a text.
fn value(text: &str, tag: Option<&str>) -> Option<Kept> {
    let Some(tag) = tag else {
        return plain_value(text);
    };
    let name = tag.strip_prefix("!!").or_else(|| {
        let name = tag.strip_prefix("!<tag:yaml.org,2002:")?;
        name.strip_suffix('>')
    })?;
    // Whatever does not look like it stays a text.
    plain_value(text).filter(|value| match value {
        Kept::Null => name == "null",
        Kept::Bool(_) => name == "bool",
        Kept::Number(_) => {
            let is_whole = is_whole(text);
            (name == "int" && is_whole) || (name == "float" && !is_whole)
        }
        _ => false,
    })
}

fn is_whole(text: &str) -> bool {
    text.starts_with("0x") || text.starts_with("0o") || !text.contains(['.', 'e', 'E'])
}

pub(crate) fn plain_value(text: &str) -> Option<Kept> {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Some(Kept::Null),
        "true" | "True" | "TRUE" => return Some(Kept::Bool(true)),
        "false" | "False" | "FALSE" => return Some(Kept::Bool(false)),
        ".nan" | ".NaN" | ".NAN" => return Some(Kept::Number(f64::NAN)),
        "-.inf" | "-.Inf" | "-.INF" => return Some(Kept::Number(f64::NEG_INFINITY)),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => {
            return Some(Kept::Number(f64::INFINITY));
        }
        _ => {}
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8)] {
        if let Some(digits) = text.strip_prefix(prefix) {
            return in_radix(digits, radix).map(Kept::Number);
        }
    }
    let number = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (number, exponent) = match number.split_once(['e', 'E']) {
        Some((number, exponent)) => (number, Some(exponent)),
        None => (number, None),
    };
    let are_digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    let is_number = are_digits(whole) && are_digits(part) && !(whole.is_empty() && part.is_empty());
    let is_exponent = |text: &str| {
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        !digits.is_empty() && are_digits(digits)
    };
    if !is_number || !exponent.is_none_or(is_exponent) {
        return None;
    }
    text.parse().ok().map(Kept::Number)
}

fn in_radix(digits: &str, radix: u32) -> Option<f64> {
    if digits.is_empty() {
        return None;
    }
    let mut number = 0.0;
    for digit in digits.chars() {
        number = number * f64::from(radix) + f64::from(digit.to_digit(radix)?);
    }
    Some(number)
}

#[cfg(test)]
#[path = "../tests/common/yaml.rs"]
mod hard;

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Budget = Budget {
        steps: 1 << 20,
        steps_per_byte: 0,
        nodes: 9,
        depth: 4,
        aliased: 6,
        names: 10,
    };

    fn stop(yaml: &str, budget: Budget) -> Option<Stop> {
        read(yaml, 0..yaml.len(), budget, &mut Steps::default()).err()
    }

    #[test]
    fn yaml_beyond_the_budget_is_too_large() {
        let stop = |yaml: &str| stop(yaml, SMALL);
        // The mapping, its key, the list and six items.
        assert_eq!(stop("a: [1, 2, 3, 4, 5, 6]"), None);
        assert_eq!(stop("a: [1, 2, 3, 4, 5, 6, 7]"), Some(Stop::TooLarge));
        assert_eq!(stop("a: [[[]]]"), None);
        assert_eq!(stop("a: [[[[]]]]"), Some(Stop::TooLarge));
        // Three nodes each time.
        assert_eq!(stop("a: &a [1, 2]\nb: *a\nc: *a"), None);
        assert_eq!(stop("a: &a [[[]]]\nb: [*a]"), Some(Stop::TooLarge));
        assert_eq!(stop("a: &a [1, 2, 3]\nb: *a\nc: *a"), Some(Stop::TooLarge));
        // A long text counts for more.
        let long = |length| format!("a: &a {}\nb: *a", "b".repeat(length));
        assert_eq!(stop(&long(64 * 6 - 1)), None);
        assert_eq!(stop(&long(64 * 6)), Some(Stop::TooLarge));
        // Also as a key.
        let long = |length| format!("a: &a {{{}: 1}}\nb: *a\nc: *a", "d".repeat(length));
        assert_eq!(stop(&long(63)), None);
        assert_eq!(stop(&long(64)), Some(Stop::TooLarge));
        assert_eq!(stop("[a, bcd]: 1"), None);
        assert_eq!(stop("[a, bcd]: 1\n[a, bce]: 1"), Some(Stop::TooLarge));
    }

    /// Each line of a text in a name has the spaces of all lists around it. They count before they are written.
    #[test]
    fn many_lines_far_in_are_too_large() {
        let names = |names| Budget { names, ..BUDGET };
        let words = "ab ".repeat(100);
        let key = format!("? {}{words}{}", "[".repeat(20), "]".repeat(20));
        let read = |most| {
            let mut steps = Steps::default();
            let found = read(&key, 0..key.len(), names(most), &mut steps);
            (found.err(), steps.count())
        };
        let (found, all) = read(BUDGET.names);
        assert_eq!(found, None);
        // What is before the text has less than 2,000 bytes, and with its lines the text has more.
        let (found, count) = read(2_000);
        assert_eq!(found, Some(Stop::TooLarge));
        assert!(count + 1_000 < all, "{count} of {all}");
    }

    /// Wherever it ends. No part of the reader goes on for long after that.
    #[test]
    fn the_budget_of_work_holds() {
        for (name, _, yaml) in hard::all(1 << 12) {
            let read_within = |most| {
                let budget = Budget {
                    steps: most,
                    steps_per_byte: 0,
                    ..BUDGET
                };
                let mut steps = Steps::default();
                let stop = read(&yaml, 0..yaml.len(), budget, &mut steps).err();
                (stop, steps.count())
            };
            let (expected, all) = read_within(u64::MAX);
            assert_eq!(read_within(all).0, expected, "{name}");
            for most in [1, all / 4, all / 2, all * 3 / 4, all - 1] {
                let (stop, count) = read_within(most);
                assert_eq!(stop, Some(Stop::TooLarge), "{name}: {most} of {all}");
                let more = (count - most) as f64 / yaml.len() as f64;
                assert!(more <= 14.0, "{name}: {more} more for each byte");
            }
        }
    }
}
