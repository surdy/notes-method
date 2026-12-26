//! Which elements a browser has open at a place of a page, by the rules of HTML for building a tree.
//!
//! A browser repairs a page as a whole. An element of a note can close one of the writer, and one that is not
//! closed takes in all that comes after it. [`Elements`] follows that, so that the page has no end tag that a browser
//! would not find a start for: it could close something around the page. Where it does not know better, the browser
//! still decides, because the tags stay where they are.
//!
//! Written from the HTML standard, 13.2.6 "Tree construction". Not in it: `form`, frames, SVG and MathML, which a
//! page does not have but for the writer's icons, and what a second and later `<body>` or `<html>` adds.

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
/// How many elements a browser starts again because they are still open in a block that ended. After that many, they end
/// with their block. Else 400 of them in each of 100,000 paragraphs were 40 million elements.
const MOST_AGAIN: usize = 10_000;

/// How many blocks that started in an element its end tag gets through.
const MOST_BLOCKS: usize = 8;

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
}

/// An element that starts again, or a place that this does not go beyond.
struct Format {
    element: Option<&'static Element>,
    number: u32,
    is_open: bool,
}

/// What an end tag does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Closes,
    /// Nothing, so it has to go.
    Nothing,
    /// A `</p>` without a start makes a paragraph.
    Paragraph,
}

#[derive(Default)]
pub(crate) struct Elements {
    open: Vec<Open>,
    formats: Vec<Format>,
    /// Numbers for [`Format`].
    count: u32,
    of_note: usize,
    /// How many of these are open, because each tag asks for that.
    selects: usize,
    quotes_and_items: usize,
    places: usize,
    /// Start tags of the note that went because of [`DEEPEST`], and wait for their end tags.
    beyond: usize,
    again: usize,
    /// The directions of the cells that have ended.
    pub(crate) cells: Vec<u32>,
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

    fn last_is(&self, name: &str) -> bool {
        self.open.last().is_some_and(|it| it.element.name == name)
    }

    /// Closes this one and all in it.
    fn close(&mut self, at: usize) {
        while self.open.len() > at {
            let Some(last) = self.open.pop() else {
                return;
            };
            self.closed(&last);
        }
    }

    fn closed(&mut self, open: &Open) {
        self.beyond = 0;
        self.of_note -= usize::from(open.is_of_note);
        self.selects -= usize::from(open.element.name == "select");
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

    fn push(&mut self, element: &'static Element, is_of_note: bool, number: u32) {
        if self.open.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        self.of_note += usize::from(is_of_note);
        self.selects += usize::from(element.name == "select");
        self.quotes_and_items += usize::from(element.is_quote_or_item());
        self.places += usize::from(element.has_place());
        self.open.push(Open {
            element,
            is_of_note,
            direction: 0,
            number,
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

    /// A start tag. None if it does not count, and then it has to go. Else those that have to end before it, see
    /// [`Self::again`].
    pub(crate) fn start(
        &mut self,
        element: &'static Element,
        is_of_note: bool,
    ) -> Option<Vec<&'static Element>> {
        if is_of_note && self.selects > 0 {
            // Not all browsers read others there.
            if !matches!(element.name, "option" | "optgroup" | "hr") {
                return None;
            }
        }
        if is_of_note && self.of_note >= DEEPEST && !element.is_void() {
            self.beyond += 1;
            return None;
        }
        if element.is(PART) {
            return self.start_part(element, is_of_note).then(Vec::new);
        }
        if self.last_is("colgroup") {
            self.close(self.open.len() - 1);
        }
        match element.name {
            "table" => {
                let part = self.find_any(Element::is_part, |_| false);
                let part = part.and_then(|at| self.open.get(at));
                // In a cell or a caption there can be another one. Elsewhere it ends the one around it.
                if part.is_some_and(|it| !(it.element.is(PART) && it.element.is(SCOPE))) {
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
            "rp" | "rt" if self.find("ruby", |it| it.is(SCOPE)).is_some() => {
                self.close_implied(&["rp", "rt", "p", "li", "dd", "dt", "option", "optgroup"]);
            }
            "button" => {
                if let Some(at) = self.find("button", |it| it.is(SCOPE)) {
                    self.close(at);
                }
            }
            "a" => {
                self.end_format(element);
                // Also where a browser stops, as links do not go into one another.
                self.end_link();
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
        let ended = if element.is_in_text() {
            self.again()
        } else {
            Vec::new()
        };
        if element.is_void() {
            return Some(ended);
        }
        let number = if element.is(FORMAT) {
            self.push_format(Some(element))
        } else {
            0
        };
        self.push(element, is_of_note, number);
        if element.has_place() {
            self.push_format(None);
        }
        Some(ended)
    }

    fn end_link(&mut self) {
        let last = self
            .formats
            .iter()
            .rev()
            .take_while(|it| it.element.is_some());
        let mut links = last.filter(|it| it.element.is_some_and(|it| it.name == "a"));
        let Some(number) = links.next().map(|it| it.number) else {
            return;
        };
        self.formats.retain(|it| it.number != number);
        if let Some(at) = self.open.iter().rposition(|it| it.number == number) {
            let ended = self.open.remove(at);
            self.closed(&ended);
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
        self.find("p", |it| it.is(SCOPE) || it.name == "button")
    }

    /// The item before this one, if that is still open.
    fn end_item(&mut self, names: &[&str]) {
        let is_item = |it: &Element| names.contains(&it.name);
        let stops = |it: &Element| it.is(SPECIAL) && !matches!(it.name, "address" | "div" | "p");
        if let Some(at) = self.find_any(is_item, stops) {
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
            ("tr", 0) => &["tbody"],
            ("td" | "th", 0) => &["tbody", "tr"],
            ("td" | "th", 1) => &["tr"],
            _ => &[],
        };
        for name in implied {
            if let Some(element) = Element::find(name) {
                self.push(element, false, 0);
            }
        }
        if !element.is_void() {
            self.push(element, is_of_note, 0);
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
            return End::Nothing;
        }
        if is_of_note
            && self.selects > 0
            && !matches!(element.name, "option" | "optgroup" | "select")
        {
            return End::Nothing;
        }
        if element.is(FORMAT) {
            if let Some(is_ended) = self.end_format(element) {
                return if is_ended { End::Closes } else { End::Nothing };
            }
        }
        let is_scope = |it: &Element| it.is(SCOPE);
        let found = match element.name {
            "p" => {
                let Some(at) = self.paragraph() else {
                    return End::Paragraph;
                };
                Some(at)
            }
            "li" => self.find("li", |it| is_scope(it) || matches!(it.name, "ol" | "ul")),
            _ if element.is_heading() => self.find_any(Element::is_heading, is_scope),
            _ if element.is(PART) || element.name == "table" => {
                self.find(element.name, |it| it.name == "table")
            }
            "button" | "marquee" | "select" => self.find(element.name, is_scope),
            _ if element.is(BLOCK) => self.find(element.name, is_scope),
            _ => self.find(element.name, |it| it.is(SPECIAL)),
        };
        let Some(at) = found else {
            return End::Nothing;
        };
        self.close(at);
        if element.name == "marquee" {
            self.leave_place();
        }
        End::Closes
    }

    /// The "adoption agency algorithm". None if there is none that would start again, else whether the end tag does
    /// something.
    fn end_format(&mut self, element: &'static Element) -> Option<bool> {
        let is_place = |it: &Format| it.element.is_none();
        let is_it = |it: &Format| it.element.is_some_and(|it| it.name == element.name);
        let last = self
            .formats
            .iter()
            .rposition(|it| is_it(it) || is_place(it));
        let index = last?;
        let format = self.formats.get(index).filter(|it| !is_place(it))?;
        let number = format.number;
        if !format.is_open {
            self.formats.remove(index);
            return Some(true);
        }
        let open = self.open.iter().rposition(|it| it.number == number);
        let Some(open) = open else {
            return Some(false);
        };
        let inside = |it: &(usize, &Open)| it.0 > open;
        let inside = self.open.iter().enumerate().rev().take_while(inside);
        if inside.clone().any(|(_, it)| it.element.is(SCOPE)) {
            return Some(false);
        }
        // It ends in all blocks that started in it, and they stay open.
        let blocks = inside.filter(|(_, it)| it.element.is(SPECIAL));
        let blocks: usize = blocks.count();
        if blocks == 0 {
            self.close(open);
            self.formats.remove(index);
            return Some(true);
        }
        let after = self.open.iter().enumerate().skip(open + 1);
        let mut after = after.filter(|(_, it)| it.element.is(SPECIAL));
        let last = after.nth(blocks.min(MOST_BLOCKS) - 1)?.0;
        if blocks < MOST_BLOCKS {
            self.close(last + 1);
        }
        let last = self.leave_between(open, last);
        if blocks < MOST_BLOCKS {
            let ended = self.open.remove(open);
            self.closed(&ended);
            self.formats.retain(|it| it.number != number);
        } else if let Some(moved) = self.open.get_mut(open..=last) {
            // A browser stops there. It is still open in the last one that it has come to.
            moved.rotate_left(1);
        }
        Some(true)
    }

    /// What is between an element that ends and the blocks in it, up to the one at `last`, is not in them any more. But the
    /// elements that would start again are, if they are among the last three before a block. Says where `last` is then.
    fn leave_between(&mut self, open: usize, mut last: usize) -> usize {
        let mut count = 0;
        for at in (open + 1..=last).rev() {
            let Some(it) = self.open.get(at) else {
                continue;
            };
            count = if it.element.is(SPECIAL) { 0 } else { count + 1 };
            let number = it.number;
            let is_format =
                it.element.is(FORMAT) && self.formats.iter().any(|it| it.number == number);
            if count == 0 || (is_format && count <= 3) {
                continue;
            }
            self.formats
                .retain(|it| it.element.is_none() || it.number != number);
            let ended = self.open.remove(at);
            self.closed(&ended);
            last -= 1;
        }
        last
    }

    /// Whether it is in a table and in no cell of any. What is no part of the table, a browser moves before it.
    pub(crate) fn is_before_cells(&self) -> bool {
        let last = self.open.last().map(|it| it.element);
        last.is_some_and(Element::is_part) && self.places == 0
    }

    /// Before text, or an element in it: the elements that are still open though their block has ended start again.
    /// Those in what is returned have to end instead.
    pub(crate) fn again(&mut self) -> Vec<&'static Element> {
        let is_done = |it: &Format| it.element.is_none() || it.is_open;
        let first = self
            .formats
            .iter()
            .rposition(is_done)
            .map_or(0, |at| at + 1);
        let mut ended = Vec::new();
        for index in first..self.formats.len() {
            let Some(format) = self.formats.get_mut(index) else {
                break;
            };
            let (Some(element), number) = (format.element, format.number) else {
                break;
            };
            if self.again < MOST_AGAIN {
                self.again += 1;
                format.is_open = true;
                self.push(element, true, number);
            } else if ended.try_reserve(1).is_err() {
                self.refusal = Some(Refusal::OutOfMemory);
                return ended;
            } else {
                ended.push(element);
            }
        }
        // Not those that have started again before the last ones ended.
        self.formats.truncate(self.formats.len() - ended.len());
        ended.reverse();
        ended
    }

    /// The next end tag at the end of the page, until nothing would go on after it.
    pub(crate) fn finish(&mut self) -> Option<&'static Element> {
        // What would start again is always the last.
        let last = self.formats.last();
        if last.is_some_and(|it| it.element.is_some() && !it.is_open) {
            return self.formats.pop()?.element;
        }
        let element = self.open.last()?.element;
        let before = (self.open.len(), self.formats.len());
        self.end(element, false);
        if before == (self.open.len(), self.formats.len()) {
            self.close(self.open.len() - 1);
        }
        Some(element)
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
