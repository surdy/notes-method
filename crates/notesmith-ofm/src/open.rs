//! Which elements a browser has open at a place of a page, by the rules of HTML for building a tree.
//!
//! A browser repairs a page as a whole. An element of a note can close one of the writer, and one that is not
//! closed takes in all that comes after it. [`Elements`] follows that and writes it out, so that nothing is left to repair:
//!
//! **On the page each end tag belongs to the last start tag that has none yet.** What a browser closes by itself has its
//! end tag, and what it starts again has a start tag. So whatever the note says, a browser that reads the page has each
//! element open only as long as the page says, also `<b>` and the others that start again in the next
//! block, which it keeps in a list of its own. It never comes to the parts of its rules that stop after so many
//! elements, and nothing of the page can go on behind it. That does not depend on whether what is here is
//! right in each case. If it is wrong, the page looks different.
//!
//! Written from the HTML standard, 13.2.6 "Tree construction", with its bounds. Not in it: `form`, frames, SVG and
//! MathML, which a page does not have but for the writer's icons, and what a second and later `<body>` or `<html>` adds.

use crate::Refusal;

/// What the rules ask about an element.
#[derive(Debug)]
pub(crate) struct Element {
    pub(crate) name: &'static str,
    kind: u8,
}

/// It has no content and no end tag.
const VOID: u8 = 1;
/// A `p` ends where it starts.
const BLOCK: u8 = 1 << 1;
/// It starts again after a block that ends while it is open.
const FORMAT: u8 = 1 << 2;
/// "Special" in the standard: other end tags do not look beyond it.
const SPECIAL: u8 = 1 << 3;
/// Nothing in it closes what is around it.
const SCOPE: u8 = 1 << 4;
/// A part of a table, which counts nowhere else.
const PART: u8 = 1 << 5;
/// Its content is text, whatever it looks like.
const TEXT: u8 = 1 << 6;

const fn element(name: &'static str, kind: u8) -> Element {
    Element { name, kind }
}

/// All that a page can have, by name. **This is the list of what is allowed**: a tag of a note with another
/// name goes. Its text stays, see `clean.rs`.
///
/// Captures show those that `raw-html/` and `commonmark/` have. The others are of the same kind, elements of HTML
/// that do nothing but look like something, and a guess: `acronym`, `address`, `article`, `aside`, `bdi`, `bdo`,
/// `big`, `cite`, `col`, `colgroup`, `caption`, `data`, `dfn`, `dir`, `em`, `fieldset`, `footer`, `h3` to `h6`, `header`,
/// `hgroup`, `label`, `legend`, `main`, `menu`, `nav`, `optgroup`, `output`, `picture`, `samp`, `strike`, `tbody`, `tfoot`,
/// `thead`, `time`, `tt`, `var` and `wbr`.
static ELEMENTS: [Element; 99] = [
    element("a", FORMAT),
    element("abbr", 0),
    element("acronym", 0),
    element("address", BLOCK | SPECIAL),
    element("article", BLOCK | SPECIAL),
    element("aside", BLOCK | SPECIAL),
    element("audio", 0),
    element("b", FORMAT),
    element("bdi", 0),
    element("bdo", 0),
    element("big", FORMAT),
    element("blockquote", BLOCK | SPECIAL),
    element("br", VOID),
    element("button", SPECIAL),
    element("caption", SPECIAL | SCOPE | PART),
    element("center", BLOCK | SPECIAL),
    element("cite", 0),
    element("code", FORMAT),
    element("col", VOID | PART),
    element("colgroup", SPECIAL | PART),
    element("data", 0),
    element("dd", BLOCK | SPECIAL),
    element("del", 0),
    element("details", BLOCK | SPECIAL),
    element("dfn", 0),
    element("dir", BLOCK | SPECIAL),
    element("div", BLOCK | SPECIAL),
    element("dl", BLOCK | SPECIAL),
    element("dt", BLOCK | SPECIAL),
    element("em", FORMAT),
    element("fieldset", BLOCK | SPECIAL),
    element("figcaption", BLOCK | SPECIAL),
    element("figure", BLOCK | SPECIAL),
    element("font", FORMAT),
    element("footer", BLOCK | SPECIAL),
    element("h1", BLOCK | SPECIAL),
    element("h2", BLOCK | SPECIAL),
    element("h3", BLOCK | SPECIAL),
    element("h4", BLOCK | SPECIAL),
    element("h5", BLOCK | SPECIAL),
    element("h6", BLOCK | SPECIAL),
    element("header", BLOCK | SPECIAL),
    element("hgroup", BLOCK | SPECIAL),
    element("hr", VOID | BLOCK),
    element("i", FORMAT),
    element("img", VOID),
    element("input", VOID),
    element("ins", 0),
    element("kbd", 0),
    element("label", 0),
    element("legend", 0),
    element("li", BLOCK | SPECIAL),
    element("main", BLOCK | SPECIAL),
    element("mark", 0),
    element("marquee", SPECIAL | SCOPE),
    element("menu", BLOCK | SPECIAL),
    element("meter", 0),
    element("nav", BLOCK | SPECIAL),
    element("ol", BLOCK | SPECIAL),
    element("optgroup", 0),
    element("option", 0),
    element("output", 0),
    element("p", BLOCK | SPECIAL),
    element("picture", 0),
    element("pre", BLOCK | SPECIAL),
    element("progress", 0),
    element("q", 0),
    element("rp", 0),
    element("rt", 0),
    element("ruby", 0),
    element("s", FORMAT),
    element("samp", 0),
    element("section", BLOCK | SPECIAL),
    element("select", SPECIAL | SCOPE),
    element("slot", 0),
    element("small", FORMAT),
    element("source", VOID),
    element("span", 0),
    element("strike", FORMAT),
    element("strong", FORMAT),
    element("sub", 0),
    element("summary", BLOCK | SPECIAL),
    element("sup", 0),
    element("table", BLOCK | SPECIAL | SCOPE),
    element("tbody", SPECIAL | PART),
    element("td", SPECIAL | SCOPE | PART),
    element("textarea", TEXT),
    element("tfoot", SPECIAL | PART),
    element("th", SPECIAL | SCOPE | PART),
    element("thead", SPECIAL | PART),
    element("time", 0),
    element("title", TEXT),
    element("tr", SPECIAL | PART),
    element("tt", FORMAT),
    element("u", FORMAT),
    element("ul", BLOCK | SPECIAL),
    element("var", 0),
    element("video", 0),
    element("wbr", VOID),
];

/// Of a note, or one of the browser's in a table: how deep they can be in one another. Tags beyond it go. A capture has 300,
/// `large-inputs/malformed-open-html`.
const DEEPEST: usize = 400;
/// How many elements start again because they are still open in a block that ended. After that many, they end
/// with their block. Else 400 of them in each of 100,000 paragraphs were 40 million elements.
const MOST_AGAIN: usize = 10_000;
/// How long all tags are together that are there again. After that, they have no attributes.
const MOST_COPIED: usize = 1 << 20;

/// How many blocks that started in an element its end tag gets through, and through how many others between two of them. Both
/// are from the standard.
const MOST_BLOCKS: usize = 8;
const MOST_BETWEEN: usize = 3;
/// How many of the same start again, by the standard, where that is the "Noah's Ark clause".
const MOST_EQUAL: usize = 3;

impl Element {
    /// In upper or lower case.
    pub(crate) fn find(name: &str) -> Option<&'static Self> {
        let name = || name.bytes().map(|byte| byte.to_ascii_lowercase());
        let order = |it: &Self| it.name.bytes().cmp(name());
        ELEMENTS.get(ELEMENTS.binary_search_by(order).ok()?)
    }

    pub(crate) fn is_part(&self) -> bool {
        self.is(PART) || self.name == "table"
    }

    fn is(&self, kind: u8) -> bool {
        self.kind & kind != 0
    }

    /// Whether it ends without an end tag where the other one starts, if nothing in it [keeps](Inside::keeps) it open.
    pub(crate) fn ends_before(&self, next: &Self) -> bool {
        match self.name {
            "p" => next.is(BLOCK),
            "li" | "option" => next.name == self.name,
            "dd" | "dt" => matches!(next.name, "dd" | "dt"),
            _ if self.is(PART) => next.is(PART) && next.level().0 <= self.level().0,
            _ => false,
        }
    }

    /// Whether a block in it does not end a paragraph that is around it.
    pub(crate) fn keeps_paragraph(&self) -> bool {
        self.is(SCOPE) || self.name == "button"
    }

    pub(crate) fn is_void(&self) -> bool {
        self.is(VOID)
    }

    pub(crate) fn is_text(&self) -> bool {
        self.is(TEXT)
    }

    pub(crate) fn is_cell(&self) -> bool {
        matches!(self.name, "td" | "th")
    }

    /// Whether nothing starts again in it that was open around it.
    fn has_place(&self) -> bool {
        self.is_cell() || matches!(self.name, "caption" | "marquee")
    }

    fn is_quote_or_item(&self) -> bool {
        matches!(self.name, "blockquote" | "li")
    }

    fn is_heading(&self) -> bool {
        matches!(self.name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
    }

    /// Whether what [`Elements::again`] says comes before it.
    fn is_in_text(&self) -> bool {
        !self.is(BLOCK | PART | TEXT) && !matches!(self.name, "rp" | "rt" | "source")
    }

    /// How deep a part of a table is in it, and whether another part can be in it.
    fn level(&self) -> (u8, bool) {
        match self.name {
            "table" => (0, true),
            "tbody" | "thead" | "tfoot" => (1, true),
            "caption" | "col" | "colgroup" => (1, false),
            "tr" => (2, true),
            _ => (3, false),
        }
    }
}

struct Open {
    element: &'static Element,
    is_of_note: bool,
    /// For a cell, where its direction is.
    direction: u32,
    /// For what starts again, which of [`Elements::formats`] it is.
    number: u32,
    /// Where its tag is on the page.
    tag: (u32, u32),
}

/// An element that starts again, or a place that this does not go beyond.
struct Format {
    element: Option<&'static Element>,
    number: u32,
    is_open: bool,
    tag: (u32, u32),
}

/// A tag that a browser would think of.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Tag {
    Start(&'static Element),
    /// The same as one that is there.
    Copy(u32, u32),
    End(&'static Element),
}

/// A tag at a place that is written already.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Insertion {
    pub(crate) at: u32,
    /// Those at the same place are sorted by it. Behind the start of a block, a later one comes first, and before
    /// it, last.
    pub(crate) order: i32,
    pub(crate) tag: Tag,
}

/// The elements that are open in one that goes, but only those that can end another one or that have its own name.
#[derive(Default)]
pub(crate) struct Inside {
    open: Vec<&'static Element>,
    /// How many are open beyond [`DEEPEST`].
    beyond: usize,
}

impl Inside {
    pub(crate) fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Whether anything that is open in `element` keeps it open where the next one of its kind starts.
    pub(crate) fn keeps(&self, element: &Element) -> bool {
        let is_item = matches!(element.name, "li" | "dd" | "dt");
        self.open.iter().any(|it| {
            if element.is(PART) {
                it.name == "table"
            } else {
                !is_item || stops_items(it)
            }
        })
    }

    /// A start tag in `outer`.
    pub(crate) fn start(
        &mut self,
        element: &'static Element,
        outer: Option<&Element>,
    ) -> Result<(), Refusal> {
        if element.is(SPECIAL) || outer.is_some_and(|it| it.name == element.name) {
            if self.open.len() < DEEPEST {
                self.open.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                self.open.push(element);
            } else {
                self.beyond += 1;
            }
        }
        Ok(())
    }

    /// Whether one was open.
    pub(crate) fn end(&mut self, element: &Element) -> bool {
        if self.beyond > 0 {
            self.beyond -= 1;
            return true;
        }
        let at = self.open.iter().rposition(|it| it.name == element.name);
        self.open.truncate(at.unwrap_or(self.open.len()));
        at.is_some()
    }
}

/// Whether an item in it does not end one that is around it.
fn stops_items(element: &Element) -> bool {
    element.is(SPECIAL) && !matches!(element.name, "address" | "div" | "p")
}

/// What an end tag does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// It ends what it can, see [`Elements::tags`].
    Done,
    /// A `</p>` without a start makes a paragraph.
    Paragraph,
}

#[derive(Default)]
pub(crate) struct Elements {
    /// The page goes into another one, in a `div`.
    pub(crate) is_embedded: bool,
    open: Vec<Open>,
    formats: Vec<Format>,
    /// Numbers for [`Format`].
    count: u32,
    of_note: usize,
    /// How many of these are open, because each tag asks for that.
    selects: usize,
    links: usize,
    quotes_and_items: usize,
    places: usize,
    /// Start tags of the note that went because of [`DEEPEST`], and wait for their end tags.
    beyond: usize,
    /// How many have started again.
    again: usize,
    /// The directions of the cells that have ended.
    pub(crate) cells: Vec<u32>,
    /// What comes before the tag that was asked about, or instead of it.
    pub(crate) tags: Vec<Tag>,
    pub(crate) insertions: Vec<Insertion>,
    copied: usize,
    pub(crate) refusal: Option<Refusal>,
}

impl Elements {
    pub(crate) fn depth(&self) -> usize {
        self.open.len()
    }

    pub(crate) fn is_in_select(&self) -> bool {
        self.selects > 0
    }

    pub(crate) fn is_in_quote_or_item(&self) -> bool {
        self.quotes_and_items > 0
    }

    /// Whether these are the last two, the inner one first.
    pub(crate) fn ends_with(&self, inner: &str, outer: &str) -> bool {
        let mut last = self.open.iter().rev().map(|it| it.element.name);
        last.next() == Some(inner) && last.next() == Some(outer)
    }

    /// The innermost with this name, if nothing around which `stops` is in between.
    fn find(&self, name: &str, stops: impl Fn(&Element) -> bool) -> Option<usize> {
        self.find_any(|it| it.name == name, stops)
    }

    fn find_any(
        &self,
        is_it: impl Fn(&Element) -> bool,
        stops: impl Fn(&Element) -> bool,
    ) -> Option<usize> {
        let from_last = self.open.iter().enumerate().rev();
        let mut found = from_last.map(|(at, it)| (at, it.element));
        found
            .find(|(_, it)| is_it(it) || stops(it))
            .filter(|(_, it)| is_it(it))
            .map(|(at, _)| at)
    }

    /// Whether it is in a table, and in no cell and no caption of that, also if other elements are between.
    pub(crate) fn is_among_cells(&self) -> bool {
        let part = self.find_any(Element::is_part, |_| false);
        let part = part.and_then(|at| self.open.get(at));
        part.is_some_and(|it| !(it.element.is(PART) && it.element.is(SCOPE)))
    }

    pub(crate) fn is_in_button(&self) -> bool {
        self.find("button", |it| it.is(SCOPE)).is_some()
    }

    fn last_is(&self, name: &str) -> bool {
        self.open.last().is_some_and(|it| it.element.name == name)
    }

    /// Closes this one and all in it.
    fn close(&mut self, at: usize) {
        while self.open.len() > at {
            let Some(last) = self.open.pop() else {
                return;
            };
            self.write(Tag::End(last.element));
            self.closed(&last);
        }
    }

    fn write(&mut self, tag: Tag) {
        if self.tags.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        self.tags.push(tag);
    }

    fn insert(&mut self, at: u32, is_behind: bool, tag: Tag) {
        if self.insertions.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        let order = i32::try_from(self.insertions.len() + 1).unwrap_or(i32::MAX);
        let order = if is_behind { -order } else { order };
        self.insertions.push(Insertion { at, order, tag });
    }

    fn copy(&mut self, element: &'static Element, (start, end): (u32, u32)) -> Tag {
        self.copied = self.copied.saturating_add((end - start) as usize);
        if self.copied > MOST_COPIED {
            Tag::Start(element)
        } else {
            Tag::Copy(start, end)
        }
    }

    fn closed(&mut self, open: &Open) {
        self.beyond = 0;
        self.of_note -= usize::from(open.is_of_note);
        self.selects -= usize::from(open.element.name == "select");
        self.links -= usize::from(open.element.name == "a");
        self.quotes_and_items -= usize::from(open.element.is_quote_or_item());
        self.places -= usize::from(open.element.has_place());
        if open.direction != 0 {
            self.push_cell(open.direction);
        }
        if open.element.is(FORMAT) {
            let mut formats = self.formats.iter_mut().rev();
            if let Some(format) = formats.find(|it| it.number == open.number) {
                format.is_open = false;
            }
        }
        // A browser leaves that of a `marquee` behind if something around it ends.
        if open.element.has_place() && open.element.name != "marquee" {
            self.leave_place();
        }
    }

    fn leave_place(&mut self) {
        let start = self.formats.iter().rposition(|it| it.element.is_none());
        self.formats.truncate(start.unwrap_or_default());
    }

    fn push_cell(&mut self, direction: u32) {
        if self.cells.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        self.cells.push(direction);
    }

    fn push(&mut self, element: &'static Element, is_of_note: bool, number: u32, tag: (u32, u32)) {
        if self.open.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        self.of_note += usize::from(is_of_note);
        self.selects += usize::from(element.name == "select");
        self.links += usize::from(element.name == "a");
        self.quotes_and_items += usize::from(element.is_quote_or_item());
        self.places += usize::from(element.has_place());
        self.open.push(Open {
            element,
            is_of_note,
            direction: 0,
            number,
            tag,
        });
    }

    fn push_format(&mut self, element: Option<&'static Element>) -> u32 {
        self.count = self.count.saturating_add(1);
        if self.formats.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
        } else {
            self.formats.push(Format {
                element,
                number: self.count,
                is_open: element.is_some(),
                tag: (0, 0),
            });
        }
        self.count
    }

    /// For the last one that started, which is a cell.
    pub(crate) fn set_direction(&mut self, at: u32) {
        if let Some(last) = self.open.last_mut() {
            last.direction = at;
        }
    }

    /// For the last one that started: where its tag is in what is written.
    pub(crate) fn set_tag(&mut self, tag: (u32, u32), html: &str) {
        let Some(last) = self.open.last_mut() else {
            return;
        };
        last.tag = tag;
        if !last.element.is(FORMAT) {
            return;
        }
        let text = |(start, end): (u32, u32)| html.get(start as usize..end as usize);
        let mut equal = 0;
        let mut first = None;
        for (index, format) in self.formats.iter_mut().enumerate().rev() {
            if format.element.is_none() {
                break;
            }
            if format.number == last.number {
                format.tag = tag;
            } else if text(format.tag) == text(tag) {
                equal += 1;
                first = Some(index);
            }
        }
        if let Some(first) = first.filter(|_| equal >= MOST_EQUAL) {
            self.formats.remove(first);
        }
    }

    /// A start tag. It has to go if it does not count.
    pub(crate) fn start(&mut self, element: &'static Element, is_of_note: bool) -> bool {
        if is_of_note && self.selects > 0 {
            // Not all browsers read others there.
            if !matches!(element.name, "option" | "optgroup" | "hr") {
                return false;
            }
        }
        if is_of_note && self.of_note >= DEEPEST && !element.is_void() {
            self.beyond += 1;
            return false;
        }
        if element.is(PART) {
            return self.start_part(element, is_of_note);
        }
        // Links do not go into one another. A browser ends this one only in part, or moves the next one out of the table.
        while element.name == "a" && self.is_in_link() {
            let before = self.link();
            self.end_format(element);
            if self.link() == before {
                return false;
            }
        }
        // An item ends one that is around it, also around a `div`. In an embedded note it needs a list, or that would be one of
        // the page that this is in.
        if self.is_embedded
            && matches!(element.name, "li" | "dd" | "dt")
            && self.find_any(stops_items, |_| false).is_none()
        {
            return false;
        }
        self.close_columns();
        match element.name {
            "table" => {
                // In a cell or a caption there can be another one. Elsewhere it ends the one around it.
                if self.is_among_cells() {
                    if let Some(at) = self.find("table", |_| false) {
                        self.close(at);
                    }
                }
            }
            "li" => self.end_item(&["li"]),
            "dd" | "dt" => self.end_item(&["dd", "dt"]),
            "option" | "optgroup" | "hr" if self.selects > 0 => {
                let is_group = element.name != "option";
                self.close_implied(&["dd", "dt", "li", "option", "p", "rp", "rt"]);
                if is_group && self.last_is("optgroup") {
                    self.close(self.open.len() - 1);
                }
            }
            "option" | "optgroup" => self.close_implied(&["option"]),
            // One of the writer, as no other is there.
            "input" => {
                if let Some(at) = self.find("select", |it| it.is(SCOPE)) {
                    self.close(at);
                }
            }
            // What an embedded note is in can be a `ruby`.
            "rp" | "rt" if self.is_embedded || self.find("ruby", |it| it.is(SCOPE)).is_some() => {
                self.close_implied(&["rp", "rt", "p", "li", "dd", "dt", "option", "optgroup"]);
            }
            "button" => {
                if let Some(at) = self.find("button", |it| it.is(SCOPE)) {
                    self.close(at);
                }
            }
            _ => {}
        }
        if element.is(BLOCK) {
            if let Some(at) = self.paragraph() {
                self.close(at);
            }
            if element.is_heading() && self.open.last().is_some_and(|it| it.element.is_heading()) {
                self.close(self.open.len() - 1);
            }
        }
        if element.is_in_text() {
            self.again();
        }
        if element.is_void() {
            return true;
        }
        let number = if element.is(FORMAT) {
            self.push_format(Some(element))
        } else {
            0
        };
        self.push(element, is_of_note, number, (0, 0));
        if element.has_place() {
            self.push_format(None);
        }
        true
    }

    /// The last link that starts again, with where it is among what is open.
    fn link(&self) -> Option<(u32, Option<usize>)> {
        let mut last = self.formats.iter().rev();
        let last = last.find(|it| it.element.is_none_or(|it| it.name == "a"))?;
        last.element?;
        let open = self.open.iter().rposition(|it| it.number == last.number);
        Some((last.number, open))
    }

    pub(crate) fn is_in_link(&self) -> bool {
        self.is_around_link() || self.link().is_some()
    }

    /// Whether one is open around this. It can be one that does not start again: a `marquee` hides it, if something around
    /// that ended it. From the page a browser would find it, as there the `marquee` has an end tag.
    fn is_around_link(&self) -> bool {
        let is_link = |it: &Element| it.name == "a";
        self.links > 0 && self.find_any(is_link, Element::has_place).is_some()
    }

    /// Nothing else can be in a `colgroup`.
    pub(crate) fn close_columns(&mut self) {
        if self.last_is("colgroup") {
            self.close(self.open.len() - 1);
        }
    }

    /// Those that end before the end of what they are in, as long as the last one is any of these.
    fn close_implied(&mut self, names: &[&str]) {
        while names.iter().any(|it| self.last_is(it)) {
            self.close(self.open.len() - 1);
        }
    }

    /// The `p` that a block ends.
    fn paragraph(&self) -> Option<usize> {
        self.find("p", Element::keeps_paragraph)
    }

    /// The item before this one, if that is still open.
    fn end_item(&mut self, names: &[&str]) {
        let is_item = |it: &Element| names.contains(&it.name);
        if let Some(at) = self.find_any(is_item, stops_items) {
            self.close(at);
        }
    }

    fn start_part(&mut self, element: &'static Element, is_of_note: bool) -> bool {
        let (level, _) = element.level();
        let parent = loop {
            let Some(at) = self.find_any(Element::is_part, |_| false) else {
                return false;
            };
            let Some(part) = self.open.get(at).map(|it| it.element) else {
                return false;
            };
            let (above, has_parts) = part.level();
            if (has_parts && above < level) || (part.name == "colgroup" && element.name == "col") {
                self.close(at + 1);
                break above;
            }
            self.close(at);
        };
        let implied: &[&str] = match (element.name, parent) {
            ("col", 0) => &["colgroup"],
            ("tr", 0) => &["tbody"],
            ("td" | "th", 0) => &["tbody", "tr"],
            ("td" | "th", 1) => &["tr"],
            _ => &[],
        };
        for name in implied {
            if let Some(element) = Element::find(name) {
                self.write(Tag::Start(element));
                self.push(element, false, 0, (0, 0));
            }
        }
        if !element.is_void() {
            self.push(element, is_of_note, 0, (0, 0));
            if element.has_place() {
                self.push_format(None);
            }
        }
        true
    }

    /// An end tag. No element without content has one.
    pub(crate) fn end(&mut self, element: &'static Element, is_of_note: bool) -> End {
        if is_of_note && self.beyond > 0 {
            self.beyond -= 1;
            return End::Done;
        }
        if is_of_note
            && self.selects > 0
            && !matches!(element.name, "option" | "optgroup" | "select")
        {
            return End::Done;
        }
        if element.name != "colgroup" {
            self.close_columns();
        }
        if element.is(FORMAT) && self.end_format(element) {
            return End::Done;
        }
        let found = self.ended_by(element);
        if found.is_none() && element.name == "p" {
            return End::Paragraph;
        }
        if let Some(at) = found {
            self.close(at);
            if element.name == "marquee" {
                self.leave_place();
            }
        }
        End::Done
    }

    /// Whether it is part of a table, but in none. Then its tags do not count.
    pub(crate) fn is_lost_part(&self, element: &Element) -> bool {
        element.is(PART) && self.find_any(Element::is_part, |_| false).is_none()
    }

    /// Whether it ends the paragraph that this is in.
    pub(crate) fn ends_paragraph(&self, element: &Element) -> bool {
        element.is(BLOCK) && self.paragraph().is_some()
    }

    /// Whether the end tag of something other than formatting ends one that is open.
    pub(crate) fn has_to_end(&self, element: &Element) -> bool {
        element.is(SPECIAL) && self.ended_by(element).is_some()
    }

    /// What its end tag ends, if it is none that starts again.
    fn ended_by(&self, element: &Element) -> Option<usize> {
        let is_scope = |it: &Element| it.is(SCOPE);
        match element.name {
            "p" => self.paragraph(),
            "li" => self.find("li", |it| is_scope(it) || matches!(it.name, "ol" | "ul")),
            _ if element.is_heading() => self.find_any(Element::is_heading, is_scope),
            _ if element.is(PART) || element.name == "table" => {
                self.find(element.name, |it| it.name == "table")
            }
            "button" | "marquee" | "select" => self.find(element.name, is_scope),
            _ if element.is(BLOCK) => self.find(element.name, is_scope),
            _ => self.find(element.name, |it| it.is(SPECIAL)),
        }
    }

    /// The "adoption agency algorithm", for which each `block` is the next "furthest block". False if there is nothing with
    /// this name that would start again.
    ///
    /// `<b>1<i>2<div>3</b>` is `<b>1<i>2</i></b><i><div><b>3</b>` then. What is written already gets
    /// tags before the block and behind its start.
    fn end_format(&mut self, element: &'static Element) -> bool {
        // One that is there, but does not start again because of [`MOST_EQUAL`].
        let last = self
            .open
            .last()
            .filter(|it| it.element.name == element.name);
        if last.is_some_and(|last| self.formats.iter().all(|it| it.number != last.number)) {
            self.close(self.open.len() - 1);
            return true;
        }
        for round in 0..MOST_BLOCKS {
            let is_it = |it: &Format| it.element.is_none_or(|it| it.name == element.name);
            let last = self.formats.iter().rposition(is_it);
            let last = last.and_then(|at| Some((at, self.formats.get(at)?)));
            let Some((index, format)) = last.filter(|(_, it)| it.element.is_some()) else {
                return round > 0;
            };
            let (number, tag) = (format.number, format.tag);
            let Some(open) = self.open.iter().rposition(|it| it.number == number) else {
                self.formats.remove(index);
                return true;
            };
            let mut inside = self.open.iter().skip(open + 1);
            if inside.clone().any(|it| it.element.is(SCOPE)) {
                return true;
            }
            let Some(between) = inside.position(|it| it.element.is(SPECIAL)) else {
                self.close(open);
                self.formats.remove(index);
                return true;
            };
            let block = open + 1 + between;
            let Some((before, behind)) = self.open.get(block).map(|it| it.tag) else {
                return true;
            };
            if self.is_heading_in_heading(open, block) {
                return true;
            }
            let mut place = None;
            for at in (open + 1..block).rev() {
                let Some(it) = self.open.get(at) else {
                    continue;
                };
                let (ended, number) = (it.element, it.number);
                self.insert(before, false, Tag::End(ended));
                let mut format = self.formats.iter().position(|it| it.number == number);
                if block - at > MOST_BETWEEN {
                    if let Some(format) = format.take().filter(|_| number != 0) {
                        self.formats.remove(format);
                    }
                }
                if number == 0 || format.is_none() {
                    let ended = self.open.remove(at);
                    self.closed(&ended);
                } else if place.is_none() {
                    place = Some(number);
                }
            }
            self.insert(before, false, Tag::End(element));
            // They go on in the block, but for the one that ends. That one is all that the block has so far.
            let mut block = open + 1;
            while let Some(it) = self.open.get(block).filter(|it| !it.element.is(SPECIAL)) {
                let (element, tag) = (it.element, it.tag);
                let copy = self.copy(element, tag);
                self.insert(before, false, copy);
                block += 1;
            }
            let copy = self.copy(element, tag);
            self.insert(behind, true, copy);
            if let Some(moved) = self.open.get_mut(open..=block) {
                moved.rotate_left(1);
            }
            // In the list it is behind the last of those then.
            let place = place.and_then(|it| self.formats.iter().position(|of| of.number == it));
            if let Some(index) = self.formats.iter().position(|it| it.number == number) {
                if let Some(moved) = place.and_then(|place| self.formats.get_mut(index..=place)) {
                    moved.rotate_left(1);
                }
            }
        }
        true
    }

    /// Whether it is in a table and in no cell of any. What is no part of the table, a browser moves before it.
    pub(crate) fn is_before_cells(&self) -> bool {
        let last = self.open.last().map(|it| it.element);
        last.is_some_and(Element::is_part) && self.places == 0
    }

    /// Whether nothing would be left between two headings without the element at `open`. A browser has one in the other
    /// then, but no page can say that: from a page, the second one ends the first. So the element does not end.
    fn is_heading_in_heading(&self, open: usize, block: usize) -> bool {
        let is_heading = |at: usize| self.open.get(at).is_some_and(|it| it.element.is_heading());
        let is_kept = |it: &Open| {
            it.number != 0 && self.formats.iter().any(|format| format.number == it.number)
        };
        let from = block.saturating_sub(MOST_BETWEEN).max(open + 1);
        is_heading(block)
            && open.checked_sub(1).is_some_and(is_heading)
            && !self.open.iter().take(block).skip(from).any(is_kept)
    }

    /// Before text. White space in a table stays where it is.
    pub(crate) fn text(&mut self, is_blank: bool) {
        let last = self.open.last().map(|it| it.element);
        let is_in_table =
            last.is_some_and(|it| it.is_part() && !it.is(SCOPE) || it.name == "table");
        if self.selects > 0 || (is_blank && is_in_table) {
            return;
        }
        self.close_columns();
        self.again();
    }

    /// Before text, or an element in it: the elements that are still open though their block has ended start again.
    fn again(&mut self) {
        let is_done = |it: &Format| it.element.is_none() || it.is_open;
        let first = self
            .formats
            .iter()
            .rposition(is_done)
            .map_or(0, |at| at + 1);
        let mut index = first;
        while index < self.formats.len() {
            if self.again >= MOST_AGAIN || self.of_note >= DEEPEST {
                self.formats.truncate(index);
                return;
            }
            let Some(format) = self.formats.get_mut(index) else {
                return;
            };
            let (Some(element), number, tag) = (format.element, format.number, format.tag) else {
                return;
            };
            self.again += 1;
            format.is_open = true;
            if element.name == "a" && self.is_around_link() {
                self.formats.remove(index);
                continue;
            }
            index += 1;
            let copy = self.copy(element, tag);
            self.write(copy);
            self.push(element, true, number, tag);
        }
    }

    /// At the end of the page.
    pub(crate) fn finish(&mut self) {
        self.close(0);
        self.formats.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_elements_are_found() {
        assert!(ELEMENTS.is_sorted_by(|a, b| a.name < b.name));
        for element in &ELEMENTS {
            let found = Element::find(&element.name.to_uppercase()).unwrap();
            assert_eq!(found.name, element.name);
        }
        for name in [
            "",
            "script",
            "style",
            "iframe",
            "svg",
            "math",
            "template",
            "noscript",
            "xmp",
            "plaintext",
            "object",
            "embed",
            "base",
            "meta",
            "link",
            "form",
            "dialog",
            "html",
            "body",
            "my-tag",
            "ab",
        ] {
            assert!(Element::find(name).is_none(), "{name}");
        }
    }
}
