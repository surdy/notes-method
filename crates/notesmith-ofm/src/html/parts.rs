//! A page in parts, for the app: each embedded note by itself, and where it was only a mark.
//!
//! As one text a page cannot be as Obsidian has it, because an embedded note has `div`s, and a browser that reads a `div`
//! ends the paragraph that it is in. In a tree nothing ends, so the app reads each part alone and puts one into the other.

use super::{Html, Options, is_from_right, write_with};
use std::ops::Range;

use crate::footnote::Number;
use crate::{Document, NodeId, Refusal, Resolver, part, wikilink};

/// How many parts a page can have, with the first. A note or a card that would be one more has only its icon and its name, which can be
/// where text can be. The app has to clean each,
/// and without this `examples/vault.rs` has pages with 200,000.
pub const MOST_PARTS: usize = 5_000;

/// A note and all that it embeds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The first is the note itself. A part comes after the one that it is in.
    pub parts: Vec<Part>,
    /// Where the place of [`write_parts_at`] starts, in bytes from the start of the note. Also if no element on the page has it.
    pub at: Option<usize>,
    /// Of [`Asked::has_headings`], in the order of the note.
    pub headings: Vec<Heading>,
    /// If a [`At::Byte`] is in what the page shows: how much text the element with the place has before it, without embedded notes. In UTF-16
    /// code units, as in browsers. If no element has the place, it counts from the start of the page. None also if a browser moves text in
    /// the table that one of the two is in.
    pub before: Option<usize>,
}

/// A heading of the note itself, wherever it stands: in a quote or in a list too, but not one that is HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// Where it starts, in bytes from the start of the note. Its element has `data-ns-heading="{key} {start}"`, if it is on the page.
    pub start: usize,
    /// From 1 to 6.
    pub level: u8,
    /// What the page shows of it, without tags and numbers of footnotes. No more than about [`LONGEST_HEADING`].
    pub text: String,
}

/// In bytes.
pub const LONGEST_HEADING: usize = 1_000;
/// The headings behind these are not in the list. They are on the page as always.
pub const MOST_HEADINGS: usize = 10_000;

/// Where the reader wants to be.
#[derive(Clone, Copy, Debug)]
pub enum At<'a> {
    /// What a link says after its first `#`.
    Link(&'a str),
    /// A place in the text, in bytes from the start of the note, such as that of a word that was searched for. The element is that of
    /// the last block that starts there or before, so it is near also if that text is not on the page, such as a comment.
    Byte(usize),
}

/// What an app can ask for besides the page.
#[derive(Clone, Copy, Debug, Default)]
pub struct Asked<'a> {
    /// Where the reader wants to be.
    pub at: Option<At<'a>>,
    /// Whether the page is to come with a list of its headings.
    pub has_headings: bool,
}

/// One note on a page, or the card of a file. **Each of the two texts is read alone**, as a fragment, and never joined with another one: what is good in
/// one can end something in the other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    /// Whose text it is, or which file has the card, as the resolver calls it. Links in it start from here.
    pub file: String,
    /// The title and the boxes around the content, which goes into the empty `.markdown-preview-view`. All of it is of the writer.
    /// Empty for the first. A card is all here, and has no such element.
    pub frame: String,
    /// The content, which can begin with an `<li>` that is in no list, as in Obsidian. **So put it into the tree of an element, by `innerHTML` or
    /// as a fragment. As text of a longer page it goes only into an element that stops a browser from looking for an item further out: a
    /// `section` or an `article` with nothing else in it.** In a `div`, a browser would end the item around the `div` there, and what follows
    /// would be out of its place. The `section` can be in an item, a cell, a quote or beside paragraphs. It must not be in a `p`, a
    /// link, a button or a `select`, which the content can end too. Then it ends nothing around it, and nothing of it is open behind it.
    ///
    /// **Do not write a document that has it in it as HTML and read that again.** A browser puts what is in a table but in no
    /// cell before the table, so `<div><h1><table><h1>x` becomes a heading in a heading. No HTML gives that tree, and
    /// read again it is another one. Use this text each time.
    ///
    /// The HTML of the note is there only as far as it is allowed, by the lists in `open.rs`, `clean.rs` and
    /// `style.rs`. All of its text is escaped, and no address runs a script.
    pub html: String,
}

/// The page of a note in parts. **An embedded note is only an empty `span`, and so is each other embed that has a `div` in it, such as the
/// card of a file.** Pictures, sounds, films and what is said of a missing file can be in a paragraph, so they are on the page. What is a part is only an empty `span` with `data-ns-part="{key} {number}"`**, and all that belongs into that
/// is the part with this number in the list. The number is always higher than that of the part that has the `span`. Each part
/// but the first has exactly one: if it is gone, because it was in a `select` for example, so is the part, with all in it.
///
/// Each checkbox of the first part has `data-ns-mark="{key} {place}"`: where the character in its box is, in bytes from the start of the
/// note. The same one can be there twice, for a footnote that is in both lists. Embedded notes have none.
///
/// `key` is another one for each page, and in the attributes it has 16 digits, `{key:016x}`. A note can have neither attribute, whatever its HTML says, and
/// with the key the reader can be sure of that. In a `textarea` that never ends, the key can stand in the text.
///
/// `path`, that of the note, and `resolver` are for embeds. A link does not say on the page whether its file is there.
///
/// Goes over the tree once. Fails if all parts together, with the names of their files, are longer than [`Options::most_html`], or if there
/// is no memory. Notes are embedded up to five in one another. All of them together have a budget of time, of memory and of
/// half of the page. Whatever goes beyond it or beyond [`MOST_PARTS`], or cannot be read, is a card with the name of its file, and the page
/// is never refused for an embedded note.
pub fn write_parts(
    note: &Document,
    path: &str,
    options: &Options,
    key: u64,
    resolver: &dyn Resolver,
) -> Result<Page, Refusal> {
    write_parts_at(note, path, options, key, resolver, None)
}

/// The same for a reader who wants to be `at` a place of the note: what a link says after its first `#`. The element that starts there
/// has `data-ns-at="{key}"`; before HTML of the note there is an empty `span` with it. None has it if there is no such place, or if what is
/// there is not on the page, as in a `select`, or is in a table and in no cell. The rest of the page is the same as without it. An embedded note that has such a
/// place too does not count.
pub fn write_parts_at(
    note: &Document,
    path: &str,
    options: &Options,
    key: u64,
    resolver: &dyn Resolver,
    at: Option<&str>,
) -> Result<Page, Refusal> {
    let asked = Asked {
        at: at.map(At::Link),
        has_headings: false,
    };
    write_parts_for(note, path, options, key, resolver, asked)
}

/// The same for a place of any kind, and with a list of the headings if that is asked for.
pub fn write_parts_for(
    note: &Document,
    path: &str,
    options: &Options,
    key: u64,
    resolver: &dyn Resolver,
    asked: Asked,
) -> Result<Page, Refusal> {
    let parts = parts_for(note, path, key, asked)?;
    let at = parts.at.map(|at| match at {
        Wanted::Node(id) => note.span(id).start,
        Wanted::Byte { byte, .. } => byte,
    });
    let (html, parts) = write_with(note, path, options, resolver, parts)?;
    page_of(html, parts, at)
}

/// What is before the page is written, and must not be on the stack then.
#[inline(never)]
fn parts_for(note: &Document, path: &str, key: u64, asked: Asked) -> Result<Parts, Refusal> {
    let mut parts = Parts::new(path, key)?;
    // A page without the place is better than none, if there is too much in the note to look for it.
    parts.at = match asked.at {
        Some(At::Link(name)) => match part::place(note, name) {
            Err(Refusal::OutOfMemory) => return Err(Refusal::OutOfMemory),
            found => found.ok().flatten().map(Wanted::Node),
        },
        Some(At::Byte(byte)) => Some(Wanted::Byte { byte, last: None }),
        None => None,
    };
    parts.has_headings = asked.has_headings;
    Ok(parts)
}

/// And what is after it.
#[inline(never)]
pub(super) fn page_of(html: String, parts: Parts, at: Option<usize>) -> Result<Page, Refusal> {
    let Parts {
        all: mut parts,
        mut headings,
        before,
        ..
    } = parts;
    if let Some(first) = parts.first_mut() {
        first.html = html;
    }
    let parts = without_lost(parts)?;
    // Those in footnotes come last on the page, and can be there twice.
    headings.sort_unstable_by_key(|it| it.start);
    headings.dedup_by_key(|it| it.start);
    Ok(Page {
        parts,
        at,
        headings,
        before,
    })
}

/// The place of the reader in the first part.
#[derive(Clone, Copy)]
pub(super) enum Wanted {
    Node(NodeId),
    /// `last` is where the block starts that is the nearest so far.
    Byte {
        byte: usize,
        last: Option<usize>,
    },
}

/// What is there beside the page that is written now. All embedded notes hand it on, and leave an empty one until they have it back.
#[derive(Default)]
pub(super) struct Parts {
    key: Number,
    /// Where the reader wants to be, in the first part.
    pub(super) at: Option<Wanted>,
    pub(super) has_headings: bool,
    pub(super) headings: Vec<Heading>,
    /// See [`Page::before`].
    pub(super) before: Option<usize>,
    /// Each is there from its start on, so one in another has a higher number.
    all: Vec<Part>,
    /// The pages that go on after the embedded note in them, the innermost last.
    waiting: Vec<Html>,
    /// How long all are together without the page that is written now, with the names of the files.
    pub(super) others: usize,
}

/// To go back to, if an embedded note does not fit.
#[derive(Clone, Copy, Default)]
pub(super) struct State {
    all: usize,
    waiting: usize,
    pub(super) others: usize,
}

impl Parts {
    pub(super) fn new(path: &str, key: u64) -> Result<Self, Refusal> {
        let mut parts = Self {
            key: Number::hexadecimal(key),
            at: None,
            has_headings: false,
            headings: Vec::new(),
            before: None,
            all: Vec::new(),
            waiting: Vec::new(),
            others: 0,
        };
        parts.add(path)?;
        Ok(parts)
    }

    fn add(&mut self, file: &str) -> Result<(), Refusal> {
        let mut part = Part::default();
        wikilink::push(&mut part.file, file)?;
        self.all.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
        self.all.push(part);
        self.others += file.len();
        Ok(())
    }

    pub(super) fn is_full(&self) -> bool {
        self.all.len() >= MOST_PARTS
    }

    pub(super) fn state(&self) -> State {
        State {
            all: self.all.len(),
            waiting: self.waiting.len(),
            others: self.others,
        }
    }

    /// Forgets all since then. Returns the page of then, if it is not the one that is written now.
    pub(super) fn back_to(&mut self, state: State) -> Option<Html> {
        self.all.truncate(state.all);
        self.others = state.others;
        self.waiting.truncate(state.waiting + 1);
        (self.waiting.len() > state.waiting).then(|| self.waiting.pop())?
    }

    /// An attribute that no note can have.
    pub(super) fn push_mark(&self, html: &mut Html, name: &str, number: usize) {
        html.push(" data-ns-");
        html.push(name);
        html.push("=\"");
        html.push(self.key.text().trim_start_matches('-'));
        html.push(" ");
        html.push(Number::decimal(crate::source::offset(number)).text());
        html.push("\"");
    }

    /// The attribute that says where the reader wants to be. No note can have it.
    pub(super) fn place(&self) -> Result<String, Refusal> {
        let mut mark = String::new();
        for text in [
            " data-ns-at=\"",
            self.key.text().trim_start_matches('-'),
            "\"",
        ] {
            wikilink::push(&mut mark, text)?;
        }
        Ok(mark)
    }

    /// Ends the open tag on the page, puts that aside, and starts the frame of a new part. Returns its number.
    pub(super) fn start(&mut self, html: &mut Html, file: &str) -> Result<usize, Refusal> {
        let number = self.all.len();
        self.push_mark(html, "part", number);
        html.push(">");
        if let Some(refusal) = html.refusal {
            return Err(refusal);
        }
        let used = html.text.len() + file.len();
        let most = html.most.checked_sub(used).ok_or(Refusal::TooMuchHtml)?;
        let memory = self.waiting.try_reserve(1);
        memory.map_err(|_| Refusal::OutOfMemory)?;
        self.add(file)?;
        self.others += html.text.len();
        let page = std::mem::replace(html, Html::new(0, most));
        self.waiting.push(page);
        Ok(number)
    }

    /// That of the last part. Then its content starts.
    pub(super) fn end_frame(&mut self, html: &mut Html) -> Result<(), Refusal> {
        let frame = std::mem::take(html);
        let most = frame.most.saturating_sub(frame.text.len());
        let frame = frame.finish()?;
        self.others += frame.len();
        if let Some(part) = self.all.last_mut() {
            part.frame = frame;
        }
        *html = Html::new(0, most);
        Ok(())
    }

    /// The card is all of the part. Then the page goes on.
    pub(super) fn end_card(&mut self, html: &mut Html) -> Result<(), Refusal> {
        self.end_frame(html)?;
        let number = self.all.len().saturating_sub(1);
        *html = self.end(number, String::new(), None)?;
        Ok(())
    }

    /// By the first letter, as [`is_from_right`]. That can be in a part within this one, of which there are not more than five.
    pub(super) fn is_from_right(&self, html: &str) -> Option<bool> {
        let mut from = 0;
        for Place { tag, number, .. } in places(html) {
            let before = html.get(from..tag.start).and_then(is_from_right);
            let found = before.or_else(|| {
                let part = self.all.get(number)?;
                is_from_right(&part.frame).or_else(|| self.is_from_right(&part.html))
            });
            if found.is_some() {
                return found;
            }
            from = tag.end;
        }
        html.get(from..).and_then(is_from_right)
    }

    /// Returns the page that goes on. `direction` is where the frame has one that has to be from right to left.
    pub(super) fn end(
        &mut self,
        number: usize,
        html: String,
        direction: Option<usize>,
    ) -> Result<Html, Refusal> {
        self.others += html.len();
        if let Some(part) = self.all.get_mut(number) {
            part.html = html;
            let direction = direction.map(|it| it..it + "ltr".len());
            if let Some(direction) =
                direction.filter(|it| part.frame.get(it.clone()) == Some("ltr"))
            {
                part.frame.replace_range(direction, "rtl");
            }
        }
        // There is always one.
        let page = self.waiting.pop().ok_or(Refusal::OutOfMemory)?;
        self.others -= page.text.len();
        Ok(page)
    }
}

/// A `span` that is empty until the app puts a part into it.
struct Place {
    tag: Range<usize>,
    /// Where the number is.
    digits: Range<usize>,
    number: usize,
}

/// Those on a page, in order. In a text a `<` is always escaped, and in a value also a `>` and the quote. So what stands in a
/// `textarea` is none.
fn places(html: &str) -> impl Iterator<Item = Place> {
    let tags = html.match_indices('<').filter_map(|(start, _)| {
        let tag = html.get(start..)?;
        Some((start, tag.get(..tag.find('>')?)?))
    });
    tags.filter_map(|(start, tag)| {
        let (before, value) = tag.split_once(" data-ns-part=\"")?;
        let (key, number) = value.strip_suffix('"')?.split_once(' ')?;
        let digits = start + tag.len() - 1 - number.len();
        debug_assert_eq!(digits, start + before.len() + 15 + key.len() + 1);
        Some(Place {
            tag: start..start + tag.len() + 1,
            digits: digits..digits + number.len(),
            number: number.parse().ok()?,
        })
    })
}

/// Without those that no other one has a place for, because it was in a `select` for example. The numbers are without gaps then.
fn without_lost(mut parts: Vec<Part>) -> Result<Vec<Part>, Refusal> {
    let mut numbers = Vec::new();
    let memory = numbers.try_reserve_exact(parts.len());
    memory.map_err(|_| Refusal::OutOfMemory)?;
    numbers.resize(parts.len(), None);
    let mut count = 0;
    // The place of a part is always in one before it, so that is known by then.
    for (at, part) in parts.iter().enumerate() {
        if at == 0 || numbers.get(at) == Some(&Some(0)) {
            if let Some(number) = numbers.get_mut(at) {
                *number = Some(count);
            }
            count += 1;
            for place in places(&part.html) {
                if let Some(number) = numbers.get_mut(place.number) {
                    *number = Some(0);
                }
            }
        }
    }
    if count == parts.len() {
        return Ok(parts);
    }
    let mut number = numbers.iter();
    parts.retain(|_| number.next().is_some_and(Option::is_some));
    for part in &mut parts {
        let mut html = String::new();
        let memory = html.try_reserve_exact(part.html.len());
        memory.map_err(|_| Refusal::OutOfMemory)?;
        let mut from = 0;
        for Place { digits, number, .. } in places(&part.html) {
            let number = numbers.get(number).copied().flatten().unwrap_or(number);
            html.push_str(part.html.get(from..digits.start).unwrap_or_default());
            // Never a longer one.
            html.push_str(Number::decimal(crate::source::offset(number)).text());
            from = digits.end;
        }
        html.push_str(part.html.get(from..).unwrap_or_default());
        part.html = html;
    }
    Ok(parts)
}
