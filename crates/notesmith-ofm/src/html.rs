//! Writes a note as the HTML that Obsidian makes of it.
//!
//! The target are the captures: the same elements, attributes and white space, except for the
//! colours of code, which need another program. To add a kind of node, say in `Writer::start` what
//! comes before its children, and in `Writer::end` what comes after them.

use crate::address::{file_in_vault, in_vault, meaning, part, shows, trim};
use crate::bare::{self, missing_scheme};
use crate::callout;
use crate::chars::is_white_space;
use crate::clean::{Mark, Place, Reader, clean, leaves_nothing};
use crate::entity::{self, Rules};
use crate::footnote::{self, Footnotes, Number, lower_case};
use crate::maths;
use crate::properties::push_number;
use crate::raw_html::{is_mail, without_scheme};
use crate::source::{Steps, lines, offset};
use crate::wikilink::{self, Wikilink};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;

use crate::{Alignment, Colour, Document, Fold, Kind, NodeId, Refusal, Resolver};

mod embed;
mod parts;

pub use embed::media_type;

use embed::Embeds;
use parts::Parts;
pub use parts::{
    Asked, At, Heading, LONGEST_HEADING, MOST_HEADINGS, MOST_PARTS, Page, Part, write_parts,
    write_parts_at, write_parts_for,
};

/// The settings of Obsidian that change a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// If not, which is what Obsidian starts with, each line ending in a text is a line break.
    pub strict_line_breaks: bool,
    /// How many bytes the page may have, or it is refused. More than [`MOST_HTML`] counts as that.
    pub most_html: usize,
    /// Obsidian ends the ids of footnotes with a random number. Pages that are shown together need different ones, or a
    /// link leads to the footnote of another page.
    pub footnotes: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            strict_line_breaks: false,
            most_html: MOST_HTML,
            footnotes: 0,
        }
    }
}

/// In bytes. A short block of code becomes 70 times as long, so the note alone is no bound.
pub const MOST_HTML: usize = 128 << 20;

/// What all icons start with, up to their name.
const ICON: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" "#,
    r#"stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" "#,
    r#"class="svg-icon lucide-"#,
);

/// The icon is Lucide's, see `THIRD-PARTY.md`. It is here because Obsidian's page has it.
pub(crate) const COPY_BUTTON: &str = concat!(
    r#"<button class="copy-code-button"><svg xmlns="http://www.w3.org/2000/svg" width="24" "#,
    r#"height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" "#,
    r#"stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-copy">"#,
    r#"<rect x="8" y="8" width="14" height="14" rx="2" ry="2"></rect>"#,
    r#"<path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"></path></svg></button>"#,
);

/// The page of a note, which can begin with an `<li>` that is in no list, as in Obsidian. **So put it into the tree of an element, by `innerHTML` or
/// as a fragment. As text of a longer page it goes only into an element that stops a browser from looking for an item further out: a
/// `section` or an `article` with nothing else in it.** In a `div`, a browser would end the item around the `div` there, and what follows
/// would be out of its place. The `section` can be in an item, a cell, a quote or beside paragraphs. It must not be in a `p`, a
/// link, a button or a `select`, which a page can end too. Then the page ends nothing around it, and nothing of it is open behind it.
///
/// **Do not write a document that has the page in it as HTML and read that again.** A browser puts what is in a table but in no
/// cell before the table, so `<div><h1><table><h1>x` becomes a heading in a heading. No HTML gives that tree, and
/// read again it is another one. Use the page that this returns each time.
///
/// Goes over the tree once. Fails if the page is longer than [`Options::most_html`], or if there
/// is no memory.
///
/// The HTML of the note is on the page only as far as it is allowed, by the lists in `open.rs`, `clean.rs` and
/// `style.rs`. All of its text is escaped, and no address runs a script.
/// `path`, that of the note, and `resolver` are for embeds. A link does not say on the page whether its file is
/// there.
///
/// Embedded notes are on the page too, up to five in one another. All of them together have a budget of time, of memory and of
/// half of the page. Whatever goes beyond it, or cannot be read, is a card with the name of its file, and the page
/// is never refused for an embedded note.
pub fn write(
    note: &Document,
    path: &str,
    options: &Options,
    resolver: &dyn Resolver,
) -> Result<String, Refusal> {
    write_with(note, path, options, resolver, None).map(|(html, _)| html)
}

/// With `parts`, embedded notes go there and not on the page.
///
/// Little of this may be on the stack while the page is written, as for `Writer::write_note`. So what is before and after that is in functions of
/// their own, which must not be a part of this one.
fn write_with(
    note: &Document,
    path: &str,
    options: &Options,
    resolver: &dyn Resolver,
    parts: Option<Parts>,
) -> Result<(String, Option<Parts>), Refusal> {
    let footnotes = Footnotes::of(note)?;
    let place = if parts.is_some() {
        Place::Part
    } else {
        Place::Page
    };
    let mut writer = first_writer(note, path, options, resolver, parts, &footnotes)?;
    for writer in &mut writer {
        writer.write_all();
    }
    finished(writer, place)
}

/// The one writer for the note that the page is of. It is not on the stack.
#[inline(never)]
fn first_writer<'a>(
    note: &'a Document<'a>,
    path: &'a str,
    options: &Options,
    resolver: &'a dyn Resolver,
    parts: Option<Parts>,
    footnotes: &'a Footnotes,
) -> Result<Vec<Writer<'a>>, Refusal> {
    let text = note.source(note.root());
    let others = parts.as_ref().map_or(0, |it| it.others);
    let whole = options.most_html.min(MOST_HTML);
    let most = whole.checked_sub(others).ok_or(Refusal::TooMuchHtml)?;
    let context = Context {
        path,
        resolver,
        strict: options.strict_line_breaks,
        ending: options.footnotes,
        embeds: Embeds::new(path, text, options.footnotes, whole),
        is_in_html: false,
        parts,
    };
    let mut writer = Writer::new(note, footnotes, context, Html::new(text.len(), most));
    if let Some(parts::Wanted::Byte { byte, .. }) = writer.parts.as_ref().and_then(|it| it.at) {
        writer.html.hit = text.get(byte..).map(|rest| rest.as_ptr() as usize);
    }
    let mut all = Vec::new();
    let memory = all.try_reserve_exact(1);
    memory.map_err(|_| Refusal::OutOfMemory)?;
    all.push(writer);
    Ok(all)
}

/// The page that this one writer has written.
#[inline(never)]
fn finished(mut writer: Vec<Writer>, place: Place) -> Result<(String, Option<Parts>), Refusal> {
    // There is always one.
    let mut writer = writer.pop().ok_or(Refusal::OutOfMemory)?;
    let is_clean = writer.html.notes.is_empty() && !writer.html.has_marks;
    let at = writer.html.place().map(|at| {
        // The page that is to be cleaned does not have them yet.
        at + if is_clean {
            writer.html.length_of_marks(writer.html.place)
        } else {
            0
        }
    });
    let mark = match writer.parts.as_ref().filter(|_| at.is_some()) {
        Some(parts) => parts.place()?,
        None => String::new(),
    };
    let (html, before) = if is_clean {
        let html = &writer.html;
        let found = html.found.map(|it| it as usize);
        let start = html.place.map_or(0, |it| it as usize);
        let before = found.and_then(|it| length_shown(&html.text, start, it));
        (with_place(writer.html.finish()?, at, &mark)?, before)
    } else {
        let hit = writer.html.found.map(|it| writer.html.finished(it));
        let reader = Reader {
            place: at.map(|at| (at, mark.as_str())),
            hit,
            marks: &[],
        };
        writer
            .html
            .cleaned(writer.path, writer.resolver, place, reader)?
    };
    if let Some(parts) = &mut writer.parts {
        parts.before = before;
    }
    Ok((html, writer.parts))
}

/// What a writer has to know besides its note.
struct Context<'a> {
    path: &'a str,
    resolver: &'a dyn Resolver,
    strict: bool,
    /// Of the ids of footnotes.
    ending: u64,
    embeds: Embeds<'a>,
    /// One of the notes that this one is in has HTML.
    is_in_html: bool,
    /// Embedded notes are to go there.
    parts: Option<Parts>,
}

/// None if the vault has no such file, by `link-markdown/by-reference-embedded`. For one that it has, the address
/// from which a page loads it, if [`Resolver::address`] knows one.
fn file_by_address(
    path: &str,
    resolver: &dyn Resolver,
    address: &str,
) -> Result<Option<Option<String>>, Refusal> {
    let Some(link) = file_in_vault(address)? else {
        return Ok(None);
    };
    let file = resolver.file(path, wikilink::path(&link));
    Ok(file.map(|file| resolver.address(&file)))
}

/// Without a look at its children.
fn is_written_at_once(kind: Kind) -> bool {
    let is_image = matches!(kind, Kind::Image | Kind::ImageReference);
    is_image
        || !is_shown(kind)
        || matches!(
            kind,
            Kind::Info | Kind::Wikilink | Kind::Embed | Kind::InlineFootnote
        )
        || kind.is_part()
}

/// The footnotes within those that have their text in place. Obsidian has a second list for them, by
/// `footnotes/boundary-inline-nested` and `boundary-note-inline-with-reference`. They go by their labels there, and one with its
/// own text has a number for that, by captures that are not in the corpus yet.
#[derive(Default)]
struct Inner {
    /// What is written now is in one of these.
    is_open: bool,
    /// In the order in which they first come. The second list has those that are there when it starts.
    all: Vec<Entry>,
    /// The numbers that are the label of a reference without a definition that came before one with its own text got that number, and
    /// that one. For Obsidian it is what the label leads to then, so it is in the list twice.
    early: HashMap<u32, Option<NodeId>>,
    /// Those in the list, and all with their own text. These have a number.
    known: HashMap<NodeId, u32>,
    /// The last number that was given.
    number: u32,
    /// The numbers that are the label of a definition, once they are asked for. In order.
    labels: Option<Vec<u32>>,
    /// The footnote that is written now, if its last paragraph gets the link of the second list too.
    last: Option<NodeId>,
}

/// Of the second list.
#[derive(Clone, Copy)]
enum Entry {
    Footnote(NodeId),
    /// See [`Inner::early`].
    Early(u32),
}

/// What a page shows from a file of the vault.
enum Embedded {
    /// `![[link]]`
    Link,
    /// `![alt](address)`, with its address there.
    Address(String),
}

struct Writer<'a> {
    note: &'a Document<'a>,
    path: &'a str,
    resolver: &'a dyn Resolver,
    footnotes: &'a Footnotes,
    /// What ends the ids of footnotes.
    ending: Number,
    inner: Inner,
    strict: bool,
    html: Html,
    embeds: Embeds<'a>,
    is_in_html: bool,
    parts: Option<Parts>,
    /// Where this note starts on the page.
    begin: usize,
    code: Code,
    trim: Trim,
    /// The last thing was a line ending that is no line break.
    is_after_line: bool,
    /// The last block that ended was a paragraph without its element.
    is_after_bare_text: bool,
    /// The next paragraph has the checkbox of this mark in front of its text.
    with_checkbox: Option<NodeId>,
    /// Where the content of the last item starts. A definition is not on the page, so what is after it can be there.
    item: usize,
    /// The link whose element is open.
    open_link: Option<NodeId>,
    has_html: bool,
    /// The last address that is only text.
    plain_address: Option<NodeId>,
    /// What had to end with a link before its own end, see [`Writer::leave_link`]. The innermost is last.
    lost: Vec<NodeId>,
    /// Where the page has what a definition says, for links and for images. A definition stands in the note once, but
    /// each reference writes it again. So it is only read for the first, and copied for all others.
    definitions: HashMap<(NodeId, bool), Written>,
    table: Table,
}

/// The table that is open. There is no other one in it.
#[derive(Default)]
struct Table {
    columns: Vec<Alignment>,
    /// How many cells the row has so far.
    cells: usize,
    is_head: bool,
    has_body: bool,
    /// The page has nothing else. Then its cells have directions, and only then.
    is_alone: bool,
    /// The same, if the HTML of the note before it leaves nothing on the page.
    is_behind_html: bool,
    /// Where the page has `auto` for the open cell.
    direction: usize,
    /// From where on the page can say another one, and whether it is one from right to left, if that is known.
    rest: usize,
    is_from_right: Option<bool>,
}

/// Two parts of the page: its start and its end for each. An image has its address and its title. A link has all up
/// to its class, and only the address, which can be in the first or after it.
type Written = [(usize, usize); 2];

const LABEL: &str = " aria-label=\"";

/// The page starts with a tag, so nothing that is copied is there.
const NOWHERE: (usize, usize) = (0, 0);

/// What an external link or an image says besides its text.
#[derive(Clone, Copy)]
enum Target<'t> {
    New(&'t str, &'t Option<String>),
    /// The same as there.
    Again(Written),
}

/// What the text is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Code {
    No,
    Block,
    /// A block with a language.
    Coloured,
    Maths,
    Span,
    /// HTML of the note, which [`clean`] reads.
    Html,
}

/// After a line break, Obsidian takes white space off the start of the next node, but not of those
/// after it, even if nothing is left. For it, text goes on across line endings that are no breaks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trim {
    No,
    Next,
    /// It is a text, and so far all of it was white space.
    Text,
}

impl<'a> Writer<'a> {
    fn new(
        note: &'a Document<'a>,
        footnotes: &'a Footnotes,
        context: Context<'a>,
        html: Html,
    ) -> Self {
        let begin = html.text.len();
        Self {
            note,
            path: context.path,
            resolver: context.resolver,
            footnotes,
            ending: Number::hexadecimal(context.ending),
            inner: Inner::default(),
            strict: context.strict,
            html,
            embeds: context.embeds,
            is_in_html: context.is_in_html,
            parts: context.parts,
            begin,
            code: Code::No,
            trim: Trim::No,
            is_after_line: false,
            is_after_bare_text: false,
            with_checkbox: None,
            item: begin,
            open_link: None,
            has_html: note.has_html(),
            plain_address: None,
            lost: Vec::new(),
            definitions: HashMap::new(),
            table: Table {
                is_alone: is_alone(note) && footnotes.all.is_empty(),
                is_behind_html: is_behind_html(note) && footnotes.all.is_empty(),
                ..Table::default()
            },
        }
    }
}

impl Writer<'_> {
    fn write_all(&mut self) {
        self.write(self.note.root());
        self.write_footnotes();
    }

    /// A node and all that is in it.
    fn write(&mut self, top: NodeId) {
        let note = self.note;
        let mut next = Some(top);
        while let Some(id) = next.filter(|_| self.html.refusal.is_none()) {
            // Not in there, as another note can start here.
            match self.start(id) {
                Some(Embedded::Link) => self.embed(id),
                Some(Embedded::Address(address)) => self.embed_by_address(id, &address),
                None => {}
            }
            next = note
                .first_child(id)
                .filter(|_| !is_written_at_once(note.kind(id)) && !self.is_beyond(id));
            // What has no children left ends, and with the last child its parent.
            let mut last = next.is_none().then_some(id);
            while let Some(id) = last {
                self.end(id);
                if id == top {
                    return;
                }
                next = note.next_sibling(id);
                last = note.parent(id).filter(|_| next.is_none());
            }
        }
    }

    /// The lists below everything else.
    fn write_footnotes(&mut self) {
        let footnotes = self.footnotes;
        if footnotes.all.is_empty() {
            return;
        }
        // One line ending is that of the last block, by captures of notes without any that are not in the corpus yet.
        if self.html.text.len() > self.begin {
            self.html.push("\n");
        }
        self.html
            .push("\n\n<section class=\"footnotes\"><hr><ol>\n");
        for (index, footnote) in footnotes.all.iter().enumerate() {
            if self.html.refusal.is_some() {
                return;
            }
            let number = offset(index) + 1;
            self.html.push("<li");
            for name in [" data-footnote-id=\"", " id=\""] {
                self.html.push(name);
                self.push_id("fn-", number, 0);
                self.html.push("\"");
            }
            self.html.push(" dir=\"auto\">");
            self.inner.is_open = self.note.kind(footnote.node) == Kind::InlineFootnote;
            self.write_children(footnote.node);
            let last = self.note.children(footnote.node).last();
            if last.is_none_or(|it| self.note.kind(it) != Kind::Paragraph) {
                self.push_ways_back(footnote.node, "");
            }
            self.html.push("</li>\n");
        }
        self.html.push("</ol></section>");
        // What only the second list refers to is not in it, by `large-inputs/boundary-nested-inline-footnotes-300`.
        let footnotes = self.second_list();
        if footnotes.is_empty() {
            return;
        }
        let has_lines = self.has_long_footnote(&footnotes);
        self.html.push("\n<div class=\"footnotes\">\n<hr>\n<ol>\n");
        for id in footnotes {
            if self.html.refusal.is_some() {
                return;
            }
            self.html.push("<li");
            self.push_inner_name(" id=\"fn-", id);
            self.html.push(" dir=\"auto\">");
            // The references in the text of a definition are like any other.
            self.inner.is_open = self.note.kind(id) == Kind::InlineFootnote;
            self.write_inner_footnote(id, has_lines);
            self.html.push("</li>\n");
        }
        self.html.push("</ol>\n</div>");
    }

    fn second_list(&mut self) -> Vec<NodeId> {
        let inner = &mut self.inner;
        let mut list = Vec::new();
        if list.try_reserve_exact(inner.all.len()).is_err() {
            self.html.refusal = Some(Refusal::OutOfMemory);
            return list;
        }
        list.extend(inner.all.iter().filter_map(|entry| match entry {
            Entry::Footnote(id) => Some(*id),
            Entry::Early(number) => inner.early.get(number).copied().flatten(),
        }));
        list
    }

    /// If one footnote of the second list has more than one part, all in the list have lines of their own, by captures that are not in
    /// the corpus yet. What is not shown is a part too, and so are links back that no paragraph can take, for which there is one more.
    fn has_long_footnote(&self, footnotes: &[NodeId]) -> bool {
        let is_paragraph = |id| self.note.kind(id) == Kind::Paragraph;
        footnotes.iter().any(|id| {
            let mut parts = self.note.children(*id);
            match (self.note.kind(*id), parts.next()) {
                (Kind::InlineFootnote, _) => false,
                (_, None) => self.footnotes.number(*id).is_some(),
                (_, Some(first)) => !is_paragraph(first) || parts.next().is_some(),
            }
        })
    }

    /// Without lines, there is only one paragraph, which has no element there. Links that no paragraph can take stand behind the last
    /// block, by a trial capture of `a[^1] b^[c[^1]]` with `[^1]: - d`.
    fn write_inner_footnote(&mut self, id: NodeId, has_lines: bool) {
        let is_inline = self.note.kind(id) == Kind::InlineFootnote;
        if !has_lines {
            let paragraph = self.note.first_child(id).filter(|_| !is_inline);
            self.write_children(paragraph.unwrap_or(id));
            if paragraph.is_some() {
                self.push_ways_back(id, "");
            }
            return self.push_inner_ways_back(id);
        }
        if is_inline {
            self.html.push("\n<p>");
            self.write_children(id);
            self.push_inner_ways_back(id);
            return self.html.push("</p>\n");
        }
        let last = self.note.children(id).last();
        let ends_with_text = last.is_some_and(|it| self.note.kind(it) == Kind::Paragraph);
        self.inner.last = ends_with_text.then_some(id);
        for block in self.note.children(id) {
            if is_shown(self.note.kind(block)) {
                self.html.push("\n");
                self.write_one(block);
            }
        }
        self.html.push("\n");
        if !ends_with_text {
            let has_ways_back = self.footnotes.number(id).is_some();
            self.push_ways_back(id, "\n");
            self.html.push(if has_ways_back { "\n<p>" } else { "<p>" });
            self.push_inner_way_back(id);
            self.html.push("</p>\n");
        }
    }

    /// To the first reference of the second list, once for each time that it is there.
    fn push_inner_ways_back(&mut self, id: NodeId) {
        self.push_inner_way_back(id);
        let number = self.inner.known.get(&id).copied().unwrap_or_default();
        if self.inner.early.contains_key(&number) {
            self.push_inner_way_back(id);
        }
    }

    /// Only this address is encoded.
    fn push_inner_way_back(&mut self, id: NodeId) {
        self.html.push("<a href=\"#fnref-");
        match self.inner.known.get(&id).filter(|number| **number > 0) {
            Some(number) => self.html.push(Number::decimal(*number).text()),
            None => match lower_case(footnote::label(self.note, id)) {
                Ok(label) => self.html.push_address(&label),
                Err(refusal) => self.html.refusal = Some(refusal),
            },
        }
        self.html.push(concat!(
            r#"" class="footnote-backref" target="_blank" rel="noopener nofollow">"#,
            "\u{21a9}</a>"
        ));
    }

    /// Nothing is before what comes next.
    fn start_anew(&mut self) {
        self.trim = Trim::No;
        self.is_after_line = false;
        self.is_after_bare_text = false;
    }

    /// A block.
    fn write_one(&mut self, id: NodeId) {
        self.start_anew();
        self.write(id);
    }

    /// All inlines of a text. Each can depend on the one before it, as what is behind a line break does.
    fn write_children(&mut self, id: NodeId) {
        self.start_anew();
        for child in self.note.children(id) {
            self.write(child);
        }
    }

    /// The first reference has no number of its own.
    fn push_id(&mut self, start: &str, number: u32, before: u32) {
        self.html.push(start);
        self.html.push(Number::decimal(number).text());
        if before > 0 {
            self.html.push("-");
            self.html.push(Number::decimal(before).text());
        }
        self.html.push(self.ending.text());
    }

    /// From a footnote to each of its references, with something between two.
    fn push_ways_back(&mut self, footnote: NodeId, between: &str) {
        let number = self.footnotes.number(footnote).unwrap_or_default();
        let index = number.checked_sub(1);
        let footnote = index.and_then(|index| self.footnotes.all.get(index as usize));
        for before in 0..footnote.map_or(0, |it| it.references) {
            if self.html.refusal.is_some() {
                return;
            }
            self.html.push(if before > 0 { between } else { "" });
            self.html
                .push("<a class=\"footnote-backref footnote-link\" href=\"#");
            self.push_id("fnref-", number, before);
            self.html.push(concat!(
                r#"" target="_blank" rel="noopener nofollow">"#,
                "\u{21a9}\u{fe0e}</a>"
            ));
        }
    }

    /// The number of a footnote, as a link to it.
    fn reference(&mut self, id: NodeId) {
        let is_inline = self.note.kind(id) == Kind::InlineFootnote;
        if self.inner.is_open {
            self.inner_reference(id, is_inline);
        } else {
            self.numbered_reference(id, is_inline);
        }
        self.close_inline("");
    }

    fn numbered_reference(&mut self, id: NodeId, is_inline: bool) {
        let number = self.footnotes.reference(id);
        self.html.push("<sup class=\"footnote-ref\"");
        if let Some((number, before)) = number {
            for name in [" data-footnote-id=\"", " id=\""] {
                self.html.push(name);
                self.push_id("fnref-", number, before);
                self.html.push("\"");
            }
        }
        self.html.push(">");
        let is_in_link = self.leave_link_with(id, "</sup>");
        self.html.push("<a class=\"footnote-link\"");
        if let Some((number, _)) = number {
            self.html.push(" href=\"#");
            self.push_id("fn-", number, 0);
            self.html.push("\"");
        }
        let label = footnote::label(self.note, id);
        let name = match lower_case(label) {
            Ok(name) => name,
            Err(refusal) => {
                self.html.refusal = Some(refusal);
                return;
            }
        };
        match number {
            Some((number, _)) if is_inline => {
                // An empty one has none, by `footnotes/malformed-numbered-empty-inline`.
                if self.note.first_child(id).is_some() {
                    match footnote::name_of_inline(number) {
                        Ok(name) => self.html.push_attribute("data-footref", &name),
                        Err(refusal) => self.html.refusal = Some(refusal),
                    }
                }
            }
            _ => {
                let name = name.trim_matches(is_white_space);
                self.html.push_attribute("data-footref", name);
            }
        }
        self.html
            .push(r#" target="_blank" rel="noopener nofollow">"#);
        match number {
            Some((number, before)) => {
                self.html.push(Number::decimal(number).text());
                if before > 0 {
                    self.html.push("-");
                    self.html.push(Number::decimal(before).text());
                }
            }
            None => self.html.push_text(label),
        }
        self.html
            .push(if is_in_link { "</a>" } else { "</a></sup>" });
    }

    /// One in a footnote that has its text in place. It is shown by its label, whether or not that has a definition. Here the
    /// first one with it counts, and not the last. By captures that are not in the corpus yet.
    fn inner_reference(&mut self, id: NodeId, is_inline: bool) {
        let target = if is_inline {
            Some(id)
        } else {
            let last = self.note.footnote(id);
            last.map(|last| self.note.first_footnote(last))
        };
        let added = match target {
            Some(target) => self.add_inner(target, is_inline),
            None => self.add_early(id),
        };
        if let Err(refusal) = added {
            self.html.refusal = Some(refusal);
            return;
        }
        self.html.push("<sup");
        self.push_inner_name(" id=\"fnref-", id);
        self.html.push(">");
        let is_in_link = self.leave_link_with(id, "</sup>");
        self.html.push("<a");
        self.push_inner_name(" href=\"#fn-", id);
        self.html
            .push(r#" class="footnote-ref" target="_blank" rel="noopener nofollow">"#);
        if is_inline {
            let number = self.inner.known.get(&id).copied().unwrap_or_default();
            self.html.push(Number::decimal(number).text());
        } else {
            self.html.push_text(footnote::label(self.note, id));
        }
        self.html
            .push(if is_in_link { "</a>" } else { "</a></sup>" });
    }

    /// A reference to nothing, see [`Inner::early`].
    fn add_early(&mut self, reference: NodeId) -> Result<(), Refusal> {
        let out_of_memory = |_| Refusal::OutOfMemory;
        let inner = &mut self.inner;
        let number = footnote::number_in_label(self.note, reference);
        // No definition has it, so up to the last number all lead to one.
        let number = number.filter(|it| *it > inner.number && !inner.early.contains_key(it));
        if let Some(number) = number {
            inner.early.try_reserve(1).map_err(out_of_memory)?;
            inner.early.insert(number, None);
            inner.all.try_reserve(1).map_err(out_of_memory)?;
            inner.all.push(Entry::Early(number));
        }
        Ok(())
    }

    /// One with its own text gets the next number that is not the label of a definition. If it is written again, as one within another
    /// one that is in the list twice, it gets another one.
    fn add_inner(&mut self, target: NodeId, is_inline: bool) -> Result<(), Refusal> {
        let out_of_memory = |_| Refusal::OutOfMemory;
        let inner = &mut self.inner;
        if !is_inline && inner.known.contains_key(&target) {
            return Ok(());
        }
        let mut number = 0;
        if is_inline {
            let labels = match &mut inner.labels {
                Some(labels) => labels,
                labels => labels.insert(footnote::numbers(self.note)?),
            };
            inner.number += 1;
            while labels.binary_search(&inner.number).is_ok() {
                inner.number += 1;
            }
            number = inner.number;
            if let Some(footnote) = inner.early.get_mut(&number) {
                *footnote = Some(target);
            }
        }
        inner.known.try_reserve(1).map_err(out_of_memory)?;
        inner.known.insert(target, number);
        inner.all.try_reserve(1).map_err(out_of_memory)?;
        inner.all.push(Entry::Footnote(target));
        Ok(())
    }

    /// The start of an attribute, and the label of this reference or footnote in lower case, or its number.
    fn push_inner_name(&mut self, start: &str, id: NodeId) {
        self.html.push(start);
        if self.note.kind(id) == Kind::InlineFootnote {
            let number = self.inner.known.get(&id).copied().unwrap_or_default();
            self.html.push(Number::decimal(number).text());
        } else {
            match lower_case(footnote::label(self.note, id)) {
                // By captures that are not in the corpus yet, unlike for a link back.
                Ok(label) => self.html.push_value(label.trim_end_matches(is_white_space)),
                Err(refusal) => self.html.refusal = Some(refusal),
            }
        }
        self.html.push("\"");
    }

    /// Gives what comes here from a file. That can be a note, for which all of this is called again. So this must not call the writer of it, and
    /// must not be a part of what does: it takes much of the stack.
    #[inline(never)]
    fn start(&mut self, id: NodeId) -> Option<Embedded> {
        let kind = self.note.kind(id);
        let text = self.note.source(id);
        let parent = self.note.parent(id).map(|parent| self.note.kind(parent));
        let above = self.note.parent(id);
        let is_first = || above.and_then(|it| self.note.first_child(it)) == Some(id);
        if !is_shown(kind) {
            // In a text, it is the node after a line break, as in `comments/boundary-hidden-at-end-of-item-line`. But as the first of
            // what is in that node it is none, by captures that are not in the corpus yet.
            if kind == Kind::Comment && !(self.trim == Trim::Next && is_first()) {
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            return None;
        }
        if kind == Kind::TaskMark {
            self.checkbox(id);
            return None;
        }
        // A text loses its white space also as the first of what is in the next node, but nothing else does, and no text that is
        // further in. By captures that are not in the corpus yet.
        if self.trim == Trim::Next && !matches!(kind, Kind::Text | Kind::Entity) && is_first() {
            self.trim = Trim::No;
        }
        if matches!(
            parent,
            Some(
                Kind::Document
                    | Kind::Quote
                    | Kind::CalloutContent
                    | Kind::List { .. }
                    | Kind::Item
            )
        ) {
            let is_first = self.html.text.len() == self.item;
            if self.html.text.len() > self.begin && !(is_first && self.is_bare(id)) {
                self.html.push("\n");
            }
            self.trim = Trim::No;
            self.is_after_line = false;
            self.is_after_bare_text = false;
        }
        if parent == Some(Kind::FootnoteDefinition) {
            self.trim = Trim::No;
            self.is_after_line = false;
        }
        // Unlike in a quote, by `callouts/minimal-note`.
        let has_direction = matches!(parent, Some(Kind::Document | Kind::CalloutContent));
        match kind {
            Kind::Document
            | Kind::CalloutTitle
            | Kind::TaskMark
            | Kind::Info
            | Kind::Target
            | Kind::Fragment
            | Kind::Alias => {}
            Kind::FootnoteReference | Kind::InlineFootnote => self.reference(id),
            Kind::Definition
            | Kind::FootnoteDefinition
            | Kind::BlockId
            | Kind::Comment
            | Kind::CalloutKind
            | Kind::CalloutMetadata
            | Kind::Destination
            | Kind::Title
            | Kind::Alt
            | Kind::Label => {}
            Kind::Link | Kind::Image => {
                if let Some((address, title)) = self.target(id) {
                    let of_vault = if kind == Kind::Image {
                        file_in_vault(&address)
                    } else {
                        in_vault(&address)
                    };
                    match of_vault {
                        Ok(Some(address)) if kind == Kind::Link => self.link(id, &address, &title),
                        Ok(Some(address)) => return Some(Embedded::Address(address)),
                        Ok(None) => {
                            let target = Target::New(&address, &title);
                            self.external(id, kind == Kind::Image, target);
                        }
                        Err(refusal) => self.html.refusal = Some(refusal),
                    }
                }
            }
            Kind::Reference | Kind::ImageReference => match self.note.definition(id) {
                Some(definition) => {
                    self.write_reference(id, definition, kind == Kind::ImageReference);
                }
                None if kind == Kind::Reference => self.text("[", false),
                None => {
                    self.text("![", false);
                    if let Some(alt) = self.part(id, Kind::Alt) {
                        self.text(&alt, false);
                    }
                    self.end_of_text(id);
                }
            },
            Kind::Wikilink => {
                self.leave_link(id);
                match Wikilink::of(self.note, id) {
                    Ok(link) => {
                        let is_new = matches!(link.shown, Cow::Owned(_));
                        let is_in_it = is_new && self.html.move_hit(text, &link.shown);
                        self.wikilink(&link);
                        if is_in_it {
                            self.html.hit = None;
                        }
                    }
                    Err(refusal) => self.html.refusal = Some(refusal),
                }
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::Embed => return Some(Embedded::Link),
            // Upper case counts only at the start of a text, and here a line ending is a part of one. By captures that are not in the
            // corpus yet.
            Kind::Address if self.is_after_line && bare::has_scheme_in_upper_case(text) => {
                self.plain_address = Some(id);
            }
            Kind::Address => {
                self.leave_link(id);
                self.address(text);
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::Tag => {
                self.leave_link(id);
                self.html.push(r#"<a class="tag""#);
                self.html.push_attribute("href", text);
                self.html
                    .push(r#" target="_blank" rel="noopener nofollow">"#);
                self.html.push_text(text);
                self.html.push("</a>");
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::InlineHtml => {
                self.code = Code::Html;
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::Html => {
                // The elements are those of the note, so what says it is before them.
                self.open(id, "");
                self.code = Code::Html;
            }
            Kind::Frontmatter => self.html.push(concat!(
                r#"<pre class="frontmatter language-yaml" style="display: none;">"#,
                r#"<code class="language-yaml is-loaded">"#
            )),
            Kind::Yaml => self.yaml(text),
            Kind::Paragraph if has_direction => {
                self.open(id, "<p");
                self.html.push(r#" dir="auto">"#);
            }
            Kind::Paragraph if self.is_bare(id) => {}
            Kind::Paragraph => {
                self.open(id, "<p");
                self.html.push(">");
                if let Some(mark) = self.with_checkbox.take() {
                    self.push_checkbox(mark);
                }
            }
            Kind::Quote => {
                self.open(id, "<blockquote");
                self.html.push(r#" dir="auto">"#);
            }
            Kind::Callout(fold) => self.callout(id, fold),
            Kind::CalloutContent => {
                let callout = self.note.parent(id).map(|id| self.note.kind(id));
                self.html.push(r#"<div class="callout-content""#);
                self.html
                    .push(if callout == Some(Kind::Callout(Fold::Closed)) {
                        r#" style="display: none;">"#
                    } else {
                        ">"
                    });
            }
            Kind::List { is_ordered, .. } => {
                self.open(id, if is_ordered { "<ol" } else { "<ul" });
                match first_number(text) {
                    Ok(number) if is_ordered && number != "1" => {
                        self.html.push_attribute("start", &number);
                    }
                    Ok(_) => {}
                    Err(refusal) => self.html.refusal = Some(refusal),
                }
                let has_tasks = |list| self.note.children(list).any(|it| self.task(it).is_some());
                if has_tasks(id) {
                    self.html.push(r#" class="contains-task-list""#);
                }
                self.html.push(">");
            }
            Kind::Item => {
                self.open(id, "<li");
                if let Some(mark) = self.task(id) {
                    let mark = self.note.source(mark);
                    self.html.push(if is_checked(mark) {
                        r#" class="task-list-item is-checked""#
                    } else {
                        r#" class="task-list-item""#
                    });
                    let mark = mark.trim_matches(is_white_space);
                    self.html.push_attribute("data-task", mark);
                }
                self.html.push(r#" dir="auto">"#);
                self.item = self.html.text.len();
            }
            Kind::Heading(level) => {
                self.html.push("<h");
                self.open(id, digit(level));
                let content = self.note.content(id);
                self.html.push_attribute("data-heading", content);
                let is_listed = !self.embeds.is_embedded();
                if let Some(parts) = self.parts.as_ref().filter(|_| is_listed) {
                    if parts.has_headings && parts.headings.len() < parts::MOST_HEADINGS {
                        self.html
                            .push_mark("heading", parts.key, offset(self.note.span(id).start));
                        self.html.said = Some(String::new());
                    }
                }
                self.html.push(r#" dir="auto">"#);
            }
            Kind::ThematicBreak => {
                self.open(id, "<hr");
                self.html.push(">");
            }
            Kind::Table => self.open_table(id),
            Kind::TableRow => {
                if !self.table.is_head && !self.table.has_body {
                    self.table.has_body = true;
                    self.html.push("<tbody>\n");
                }
                self.html.push("<tr>\n");
                self.table.cells = 0;
            }
            Kind::TableColumn(_) => {}
            // It is one line, so nothing in it is after a line break.
            Kind::TableCell => self.open_cell(),
            Kind::IndentedCode => {
                self.code = Code::Block;
                self.open(id, "<pre");
                self.html.push("><code>");
            }
            Kind::FencedCode => {
                self.fence(id);
            }
            // Whoever draws it finds the LaTeX there. The class is what Obsidian adds when it has drawn it.
            Kind::Math { is_display } => {
                self.code = Code::Maths;
                if self.trim == Trim::Text {
                    self.trim = Trim::No;
                }
                self.find_direction();
                self.html.push(if is_display {
                    r#"<span class="math math-block is-loaded">"#
                } else {
                    r#"<span class="math math-inline is-loaded">"#
                });
                self.table.rest = self.html.text.len();
            }
            Kind::MathBlock => {
                self.code = Code::Maths;
                self.open(id, "<div");
                self.html.push(r#" class="math math-block is-loaded">"#);
            }
            Kind::CodeSpan => {
                self.code = Code::Span;
                if self.trim == Trim::Text {
                    self.trim = Trim::No;
                }
                self.html.push("<code>");
            }
            Kind::Emphasis => self.open_inline("<em>"),
            Kind::Strong => self.open_inline("<strong>"),
            Kind::Strikethrough => self.open_inline("<del>"),
            Kind::Highlight(colour) => {
                self.html.push(r#"<mark data-highlight=""#);
                self.html.push(colour.map_or("", Colour::name));
                self.open_inline(r#"">"#);
            }
            Kind::Escape => {
                self.html.push_text(text.get(1..).unwrap_or_default());
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::Entity => self.entity(text),
            Kind::HardBreak => self.line_break(),
            Kind::Text => self.texts(text),
        }
        None
    }

    /// The start of the tag of a block. It says so if the reader wants to be there.
    fn open(&mut self, id: NodeId, tag: &str) {
        self.html.push(tag);
        if self.is_place(id) {
            self.html.place = Some(offset(self.html.text.len()));
        }
    }

    fn is_place(&mut self, id: NodeId) -> bool {
        // Embedded notes have nodes with the same number.
        let parts = self.parts.as_mut().filter(|_| !self.embeds.is_embedded());
        match parts.and_then(|it| it.at.as_mut()) {
            // An item of a footnote can come twice.
            Some(parts::Wanted::Node(at)) => *at == id && self.html.place.is_none(),
            Some(parts::Wanted::Byte { byte, last }) => {
                let start = self.note.span(id).start;
                // The blocks of footnotes come last, wherever they stand.
                let is_nearer = start <= *byte && last.is_none_or(|last| last <= start);
                let is_it = is_nearer && self.html.found.is_none();
                if is_it {
                    *last = Some(start);
                }
                is_it
            }
            None => false,
        }
    }

    fn end_heading(&mut self, id: NodeId, level: u8) {
        let (Some(said), Some(parts)) = (self.html.said.take(), &mut self.parts) else {
            return;
        };
        if parts.headings.try_reserve(1).is_err() {
            self.html.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        parts.headings.push(parts::Heading {
            start: self.note.span(id).start,
            level,
            text: said,
        });
    }

    fn child(&self, id: NodeId, kind: Kind) -> Option<NodeId> {
        // There are few, and what is looked for is among the first.
        let mut children = self.note.children(id).take(4);
        children.find(|id| self.note.kind(*id) == kind)
    }

    /// Without that a callout cannot be folded, by captures that are not in the corpus yet. So can one with a content of which the page has nothing, such
    /// as a definition.
    fn has_content(&self, callout: NodeId) -> bool {
        self.child(callout, Kind::CalloutContent).is_some()
    }

    /// All of it up to its title, and that too if the note has none.
    fn callout(&mut self, id: NodeId, fold: Fold) {
        let kind = self.child(id, Kind::CalloutKind);
        let name = match callout::name(kind.map_or("", |kind| self.note.source(kind))) {
            Ok(name) => name,
            Err(refusal) => {
                self.html.refusal = Some(refusal);
                return;
            }
        };
        let metadata = self.child(id, Kind::CalloutMetadata);
        let metadata = metadata.map_or("", |metadata| self.note.source(metadata));
        let has_title = self.child(id, Kind::CalloutTitle).is_some();
        self.open(id, "<div");
        self.html.push(match fold {
            Fold::None => r#" class="callout""#,
            Fold::Closed if self.has_content(id) => {
                r#" class="callout is-collapsible is-collapsed""#
            }
            _ => r#" class="callout is-collapsible""#,
        });
        self.html.push_attribute("data-callout", &name);
        self.html.push(match fold {
            Fold::None => r#" data-callout-fold="""#,
            Fold::Open => r#" data-callout-fold="+""#,
            Fold::Closed => r#" data-callout-fold="-""#,
        });
        self.html.push_attribute("data-callout-metadata", metadata);
        self.html.push(if has_title {
            r#" dir="auto"><div class="callout-title">"#
        } else {
            r#"><div class="callout-title" dir="auto">"#
        });
        self.html.push(r#"<div class="callout-icon">"#);
        self.push_icon(callout::icon(&name));
        self.html.push(r#"</div><div class="callout-title-inner">"#);
        if !has_title {
            for character in callout::title(&name) {
                self.html.push_text(character.encode_utf8(&mut [0; 4]));
            }
            self.end_of_title(id, fold);
        }
    }

    /// With the arrow that folds the callout.
    fn end_of_title(&mut self, callout: NodeId, fold: Fold) {
        self.html.push("</div>");
        if fold != Fold::None && self.has_content(callout) {
            self.html.push(if fold == Fold::Closed {
                r#"<div class="callout-fold is-collapsed">"#
            } else {
                r#"<div class="callout-fold">"#
            });
            self.push_icon(("chevron-down", r#"<path d="m6 9 6 6 6-6"></path>"#));
            self.html.push("</div>");
        }
        self.html.push("</div>");
    }

    fn push_icon(&mut self, (name, shapes): (&str, &str)) {
        for part in [ICON, name, "\">", shapes, "</svg>"] {
            self.html.push(part);
        }
    }

    /// The mark of an item that is a task.
    fn task(&self, item: NodeId) -> Option<NodeId> {
        let first = self.note.first_child(item);
        first.filter(|it| self.note.kind(*it) == Kind::TaskMark)
    }

    /// Goes into the paragraph that the item starts with. If it starts with something else, also with what is not on the page, or has nothing, the checkbox
    /// is on a line of its own, by `in-tasks/heading--one-at-once` and
    /// `block-ids/boundary-caret-behind-task-mark`.
    fn checkbox(&mut self, mark: NodeId) {
        let first = self.note.next_sibling(mark);
        let paragraph = first.filter(|it| self.note.kind(*it) == Kind::Paragraph);
        match paragraph {
            Some(it) if !self.is_bare(it) => self.with_checkbox = Some(mark),
            None => {
                self.html.push("\n");
                self.push_checkbox(mark);
            }
            Some(_) => {
                self.push_checkbox(mark);
                self.item = self.html.text.len();
            }
        }
    }

    fn push_checkbox(&mut self, mark: NodeId) {
        self.html
            .push(r#"<input class="task-list-item-checkbox" type="checkbox""#);
        if is_checked(self.note.source(mark)) {
            self.html.push(r#" checked="""#);
        }
        // Tasks of embedded notes are in other files.
        if let Some(parts) = self.parts.as_ref().filter(|_| !self.embeds.is_embedded()) {
            self.html
                .push_mark("mark", parts.key, offset(self.note.span(mark).start));
        }
        self.html.push(">");
    }

    fn texts(&mut self, text: &str) {
        for (line, is_ended) in lines(text) {
            self.text(line, is_ended);
            if is_ended {
                self.line_ending();
            }
        }
    }

    /// The text of a child, if it is there and not empty.
    fn part(&mut self, id: NodeId, kind: Kind) -> Option<String> {
        let part = part(self.note, id, kind)?;
        match meaning(self.note, part) {
            Ok(text) => Some(text).filter(|text| !text.is_empty()),
            Err(refusal) => {
                self.html.refusal = Some(refusal);
                None
            }
        }
    }

    /// The address and the title of a link, an image or a definition. An empty title is none, but not one of white space.
    /// That around a title goes, by captures that are not in the corpus yet.
    fn target(&mut self, id: NodeId) -> Option<(String, Option<String>)> {
        let address = self.part(id, Kind::Destination).unwrap_or_default();
        let mut title = self.part(id, Kind::Title);
        if let Some(title) = &mut title {
            trim(title);
        }
        self.html.refusal.is_none().then_some((address, title))
    }

    fn write_reference(&mut self, id: NodeId, definition: NodeId, is_image: bool) {
        let key = (definition, is_image);
        if let Some(written) = self.definitions.get(&key) {
            self.external(id, is_image, Target::Again(*written));
        } else if let Some((address, title)) = self.target(definition) {
            let written = self.external(id, is_image, Target::New(&address, &title));
            // If the address is not on the page, there is nothing to copy. A link has that only with the address in its own text.
            let [_, address] = written;
            if !is_image && address == NOWHERE {
                return;
            }
            if self.definitions.try_reserve(1).is_err() {
                self.html.refusal = Some(Refusal::OutOfMemory);
                return;
            }
            self.definitions.insert(key, written);
        }
    }

    fn external(&mut self, id: NodeId, is_image: bool, target: Target) -> Written {
        if is_image {
            self.image(id, target)
        } else {
            self.external_link(id, target)
        }
    }

    /// What `write` adds to the page, or a copy of what there is.
    fn write_or_copy(
        &mut self,
        known: Option<(usize, usize)>,
        write: impl FnOnce(&mut Html),
    ) -> (usize, usize) {
        let start = self.html.text.len();
        match known {
            Some(place) => self.html.push_again(place),
            None => write(&mut self.html),
        }
        known.unwrap_or((start, self.html.text.len()))
    }

    /// Ends a reference that has no definition, and so is text.
    fn end_of_text(&mut self, id: NodeId) {
        self.text("]", false);
        if part(self.note, id, Kind::Label).is_some() {
            let label = self.part(id, Kind::Label).unwrap_or_default();
            self.text("[", false);
            self.html.push_text(&label);
            self.html.push("]");
        }
    }

    /// A link cannot be in another one: a browser ends the outer one where the inner one starts, as in
    /// `in-link-text/wikilink--in-markdown-link`. What is in between ends too. Emphasis starts again after it,
    /// but not strikethrough, by the rules of HTML. With HTML of the note only the browser knows what is open, so it is
    /// left to it.
    fn leave_link(&mut self, inner: NodeId) {
        self.leave_link_with(inner, "");
    }

    /// `first` ends what was started for the inner one. Says whether there was a link.
    fn leave_link_with(&mut self, inner: NodeId, first: &str) -> bool {
        let Some(outer) = self.open_link.take().filter(|_| !self.has_html) else {
            return false;
        };
        self.html.push(first);
        // There are at most as many as inlines can be in one another.
        let above = std::iter::successors(self.note.parent(inner), |id| self.note.parent(*id));
        let mut between = Vec::new();
        for id in above.take_while(|id| *id != outer) {
            if between.try_reserve(1).is_err() {
                self.html.refusal = Some(Refusal::OutOfMemory);
                return true;
            }
            between.push(id);
        }
        for id in &between {
            self.html.push(match self.note.kind(*id) {
                Kind::Emphasis => "</em>",
                Kind::Strong => "</strong>",
                Kind::Strikethrough => "</del>",
                Kind::Highlight(_) => "</mark>",
                _ => "",
            });
        }
        self.html.push("</a>");
        for id in between.iter().rev() {
            match self.note.kind(*id) {
                Kind::Emphasis => self.html.push("<em>"),
                Kind::Strong => self.html.push("<strong>"),
                Kind::Strikethrough | Kind::Highlight(_) => {
                    if self.lost.try_reserve(1).is_err() {
                        self.html.refusal = Some(Refusal::OutOfMemory);
                        return true;
                    }
                    self.lost.push(*id);
                }
                _ => {}
            }
        }
        true
    }

    /// To a file of the vault.
    fn link(&mut self, id: NodeId, address: &str, title: &Option<String>) {
        self.leave_link(id);
        self.html.push("<a");
        self.push_address_in_vault(address);
        self.html.push(r#" class="internal-link""#);
        if let Some(title) = title {
            self.html.push_attribute("title", title);
        }
        self.html
            .push(r#" target="_blank" rel="noopener nofollow""#);
        self.open_inline(">");
        self.open_link = Some(id);
    }

    /// All references are such links, by `note-links/boundary-reference`.
    fn external_link(&mut self, id: NodeId, target: Target) -> Written {
        self.leave_link(id);
        self.html.push("<a");
        let (known, address, title) = match target {
            Target::New(address, title) => (None, address, title),
            Target::Again(known) => (Some(known), "", &None),
        };
        let mut href = None;
        let start = self.write_or_copy(known.map(|[start, _]| start), |html| {
            if !is_program(address.chars()) {
                html.push(" href=\"");
                let at = html.text.len();
                html.push_address(address);
                href = Some((at, html.text.len()));
                html.push("\"");
            }
            if let Some(title) = title {
                html.push_attribute("title", title);
            }
            html.push(r#" class="external-link" rel="noopener nofollow""#);
        });
        // A browser shows it above the link, so there is none if the text says the same, by a capture that is not in
        // the corpus yet. One that runs a program is only there, so it is written first and goes again.
        let mut place = known.map(|[_, address]| address).or(href);
        let before = self.html.text.len();
        if place.is_none() {
            self.html.push(LABEL);
            place = Some(self.write_or_copy(None, |html| html.push_address(address)));
        }
        let (from, to) = place.unwrap_or(NOWHERE);
        let written = self.html.text.get(from..to).unwrap_or_default();
        if !shows(self.note, id, written, self.strict) {
            if self.html.text.len() == before {
                self.html.push(LABEL);
                self.write_or_copy(place, |_| {});
            }
            self.html.push(r#"" data-tooltip-position="top""#);
        } else if self.html.text.len() > before {
            self.html.text.truncate(before);
            place = None;
        }
        self.html.push(r#" target="_blank""#);
        self.open_inline(">");
        self.open_link = Some(id);
        [start, place.unwrap_or(NOWHERE)]
    }

    /// From another site, or by reference. As in Obsidian, a browser loads it as soon as it has the page.
    fn image(&mut self, id: NodeId, target: Target) -> Written {
        let (known, address, title) = match target {
            Target::New(address, title) => (None, address, title),
            Target::Again(known) => (Some(known), "", &None),
        };
        let alt = self.part(id, Kind::Alt).unwrap_or_default();
        let (text, size) = size(&alt);
        let text = text.trim_matches(is_white_space);
        self.html.push("<img");
        // Not one to this note, by captures that are not in the corpus yet.
        let is_here = address.starts_with('#');
        let file = (!is_here).then(|| self.file_by_address(address)).flatten();
        let source = self.write_or_copy(known.map(|[source, _]| source), |html| {
            // Obsidian has an address of its own for files of the computer, by
            // `links/boundary-picture-other-schemes`. There is none here, and a page has no business with them.
            let is_file = starts_with(address.chars(), "file:");
            if let Some(address) = file {
                if let Some(address) = address {
                    html.push_attribute("src", &address);
                }
            } else if is_picture(address) || (!is_file && !is_program(address.chars())) {
                html.push(" src=\"");
                html.push_address(address);
                html.push("\"");
            }
        });
        // If there is nothing but the size or white space, it is still there, by `links/boundary-picture-with-size`.
        if text.is_empty() && !alt.is_empty() {
            self.html.push(r#" alt="""#);
        }
        if !text.is_empty() {
            self.html.push_attribute("alt", text);
        }
        let title = self.write_or_copy(known.map(|[_, title]| title), |html| {
            if let Some(title) = title {
                html.push_attribute("title", title);
            }
        });
        self.html.push_size(size);
        self.close_inline(r#" referrerpolicy="no-referrer">"#);
        [source, title]
    }

    fn file_by_address(&mut self, address: &str) -> Option<Option<String>> {
        file_by_address(self.path, self.resolver, address).unwrap_or_else(|refusal| {
            self.html.refusal = Some(refusal);
            None
        })
    }

    /// The two attributes that say where a link in the vault leads. The first is as in Obsidian, and left out if
    /// a browser would run it as a program: see `raw-html/boundary-javascript-link` and `boundary-data-url-link`.
    ///
    /// Both have the address as it stands. A browser ignores white space and control characters before the scheme
    /// and in it, see [`without_blanks`].
    fn push_address_in_vault(&mut self, address: &str) {
        if !is_program(without_blanks(address)) {
            self.html.push_attribute("href", address);
        }
        self.html.push_attribute("data-href", address);
    }

    fn open_table(&mut self, id: NodeId) {
        // In an embedded note its elements are around it too, and it stays as if something was there.
        if self.table.is_behind_html && !self.embeds.is_embedded() {
            match leaves_nothing(&self.html.text, &self.html.notes, self.html.most) {
                Ok(is_nothing) => self.table.is_alone = is_nothing,
                Err(refusal) => self.html.refusal = Some(refusal),
            }
        }
        let table = &mut self.table;
        (table.is_head, table.has_body) = (true, false);
        table.columns.clear();
        let after_head = self.note.children(id).skip(1);
        for column in after_head.map_while(|id| match self.note.kind(id) {
            Kind::TableColumn(alignment) => Some(alignment),
            _ => None,
        }) {
            if table.columns.try_reserve(1).is_err() {
                self.html.refusal = Some(Refusal::OutOfMemory);
                return;
            }
            table.columns.push(column);
        }
        self.open(id, "<table");
        self.html.push(">\n<thead>\n");
    }

    /// Whether it is a cell that the page has not, because there is no column for it.
    fn is_beyond(&self, id: NodeId) -> bool {
        self.note.kind(id) == Kind::TableCell && self.table.cells > self.table.columns.len()
    }

    fn open_cell(&mut self) {
        let alignment = self.table.columns.get(self.table.cells).copied();
        self.table.cells += 1;
        let Some(alignment) = alignment else {
            return;
        };
        self.html
            .push(if self.table.is_head { "<th" } else { "<td" });
        self.html.push(match alignment {
            Alignment::None => "",
            Alignment::Left => r#" align="left""#,
            Alignment::Center => r#" align="center""#,
            Alignment::Right => r#" align="right""#,
        });
        if self.table.is_alone {
            self.html.push(" dir=\"");
            self.table.direction = self.html.text.len();
            self.html.push("auto\"");
        }
        self.html.push(">");
        self.table.rest = self.html.text.len();
        self.table.is_from_right = None;
    }

    /// Looks at what the open cell has got since the last time.
    fn find_direction(&mut self) {
        // Only saves time.
        if !self.table.is_alone {
            return;
        }
        let rest = self.html.text.get(self.table.rest..).unwrap_or_default();
        self.table.is_from_right = self.table.is_from_right.or_else(|| is_from_right(rest));
        self.table.rest = self.html.text.len();
    }

    /// The same for a formula that ends here, for which the letters count that are drawn.
    fn find_direction_of_maths(&mut self) {
        if self.table.is_alone && self.table.is_from_right.is_none() {
            let latex = self.html.text.get(self.table.rest..).unwrap_or_default();
            self.table.is_from_right = maths::direction(latex, is_letter_from_right);
        }
        self.table.rest = self.html.text.len();
    }

    /// For the direction of a cell, an embed is the text that a link in its place would show, and one with an address none, whatever the
    /// page has there. By captures that are not in the corpus yet.
    /// In a table of HTML the cleaner does it, see [`clean::mark_of_embed`](crate::clean::mark_of_embed).
    fn embed_in_cell(&mut self, shown: &str, write: impl FnOnce(&mut Self)) {
        self.find_direction();
        let table = &mut self.table;
        table.is_from_right = table.is_from_right.or_else(|| is_from_right(shown));
        write(self);
        self.table.rest = self.html.text.len();
    }

    fn close_cell(&mut self) {
        if self.table.cells > self.table.columns.len() {
            return;
        }
        if self.table.is_alone {
            self.find_direction();
            if let Some(is_from_right) = self.table.is_from_right {
                let directions = &mut self.html.directions;
                if directions.try_reserve(1).is_err() {
                    self.html.refusal = Some(Refusal::OutOfMemory);
                    return;
                }
                directions.push(offset(self.table.direction) * 2 + u32::from(is_from_right));
            }
        }
        self.html.push(if self.table.is_head {
            "</th>\n"
        } else {
            "</td>\n"
        });
    }

    /// Whether the links back to the references go into this paragraph. By `footnotes/boundary-note-inline-with-reference-defined-as-inline-only` alone they are there in the second list
    /// too, if the definition is in both.
    fn is_end_of_footnote(&self, id: NodeId) -> bool {
        let parent = self.note.parent(id).map(|id| self.note.kind(id));
        parent == Some(Kind::FootnoteDefinition) && self.note.next_sibling(id).is_none()
    }

    /// Without a closing fence, code has the line ending below it too, but only there. By
    /// `in-footnotes/code-block--unclosed-after-blank-line` and `footnotes/boundary-note-definition-fence-not-indented`. At the end
    /// of a note there may be none, by captures that are not in the corpus yet.
    fn is_open_code_of_footnote(&self, code: NodeId) -> bool {
        let parent = self.note.parent(code).map(|id| self.note.kind(id));
        let end = self.note.span(code).end;
        let is_open = || {
            let last = self.note.children(code).last();
            last.is_some_and(|last| {
                self.note.kind(last) != Kind::Info && self.note.span(last).end == end
            })
        };
        let source = self.note.source(self.note.root());
        let is_ended = || matches!(source.as_bytes().get(end), Some(b'\n' | b'\r'));
        parent == Some(Kind::FootnoteDefinition)
            && self.note.kind(code) == Kind::FencedCode
            && is_open()
            && is_ended()
    }

    /// The paragraphs of a list without blank lines have no element, nor has that of a title.
    fn is_bare(&self, id: NodeId) -> bool {
        let mut above = std::iter::successors(self.note.parent(id), |id| self.note.parent(*id));
        let above = [above.next(), above.next()].map(|id| id.map(|id| self.note.kind(id)));
        let is_tight = |list| matches!(list, Kind::List { is_loose, .. } if !is_loose);
        self.note.kind(id) == Kind::Paragraph
            && match above {
                [Some(Kind::Item), Some(list)] => is_tight(list),
                [above, _] => above == Some(Kind::CalloutTitle),
            }
    }

    fn end(&mut self, id: NodeId) {
        let kind = self.note.kind(id);
        if kind == Kind::Item {
            // Not if there are only definitions, by `links/boundary-link-definition-in-item-and-quote`.
            let is_shown = |id| is_shown(self.note.kind(id));
            if self.note.children(id).any(is_shown) && !self.is_after_bare_text {
                self.html.push("\n");
            }
            self.html.push("</li>");
        }
        if matches!(
            kind,
            Kind::Item | Kind::List { .. } | Kind::Quote | Kind::Callout(_)
        ) {
            self.is_after_bare_text = false;
        }
        match kind {
            Kind::Paragraph if self.is_bare(id) => {
                self.is_after_bare_text = true;
                // What comes now is not the first, even if this has nothing but an id.
                self.item = usize::MAX;
            }
            Kind::List { is_ordered, .. } => {
                self.html
                    .push(if is_ordered { "\n</ol>" } else { "\n</ul>" });
            }
            Kind::Frontmatter => self.end_code(),
            Kind::Paragraph if self.is_end_of_footnote(id) => {
                if let Some(footnote) = self.note.parent(id) {
                    self.push_ways_back(footnote, "");
                    if let Some(id) = self.inner.last.take() {
                        self.push_inner_ways_back(id);
                    }
                }
                self.html.push("</p>");
            }
            Kind::Paragraph => self.html.push("</p>"),
            Kind::Html | Kind::InlineHtml => {
                self.code = Code::No;
                self.close_inline("");
            }
            Kind::Address if self.plain_address == Some(id) => {}
            Kind::Address => self.html.push("</a>"),
            Kind::Emphasis => self.close_inline("</em>"),
            Kind::Strong => self.close_inline("</strong>"),
            Kind::Strikethrough | Kind::Highlight(_) if self.lost.last() == Some(&id) => {
                self.lost.pop();
                self.close_inline("");
            }
            Kind::Strikethrough => self.close_inline("</del>"),
            Kind::Highlight(_) => self.close_inline("</mark>"),
            Kind::Reference if self.note.definition(id).is_none() => self.end_of_text(id),
            Kind::Link | Kind::Reference => {
                let is_open = self.open_link == Some(id);
                self.open_link = self.open_link.filter(|_| !is_open);
                self.close_inline(if is_open || self.has_html { "</a>" } else { "" });
            }
            Kind::Quote => self.html.push("\n</blockquote>"),
            Kind::Callout(_) => self.html.push("</div>"),
            Kind::CalloutContent => self.html.push("\n</div>"),
            Kind::CalloutTitle => {
                let callout = self.note.parent(id).unwrap_or(id);
                if let Kind::Callout(fold) = self.note.kind(callout) {
                    self.end_of_title(callout, fold);
                }
            }
            Kind::Table => self.html.push(if self.table.has_body {
                "</tbody>\n</table>"
            } else {
                "</table>"
            }),
            Kind::TableRow => {
                while self.table.cells < self.table.columns.len() && self.html.refusal.is_none() {
                    self.open_cell();
                    self.close_cell();
                }
                self.html.push("</tr>\n");
                if std::mem::take(&mut self.table.is_head) {
                    self.html.push("</thead>\n");
                }
            }
            Kind::TableCell => self.close_cell(),
            Kind::Heading(level) => {
                self.html.push("</h");
                self.html.push(digit(level));
                self.html.push(">");
                self.end_heading(id, level);
            }
            Kind::IndentedCode | Kind::FencedCode => {
                self.code = Code::No;
                let has_content = |id| self.note.kind(id) != Kind::Info;
                if self.note.children(id).take(2).any(has_content) {
                    self.html.push("\n");
                }
                if self.is_open_code_of_footnote(id) {
                    self.html.push("\n");
                }
                if self.is_diagram(id) {
                    self.html.push("</div>");
                } else {
                    self.end_code();
                }
            }
            Kind::Math { .. } => {
                self.code = Code::No;
                self.find_direction_of_maths();
                self.close_inline("</span>");
            }
            Kind::MathBlock => {
                self.code = Code::No;
                self.html.push("</div>");
            }
            Kind::CodeSpan => {
                self.code = Code::No;
                self.trim = Trim::No;
                self.is_after_line = false;
                self.html.push("</code>");
            }
            _ => {}
        }
    }

    /// Its first child counts as the node after a line break: `a`, two spaces, a line ending
    /// and `_ b_` gives `<em>b</em>`, which is captured, but not in the corpus.
    fn open_inline(&mut self, tag: &str) {
        self.html.push(tag);
        if self.trim == Trim::Text {
            self.trim = Trim::No;
        }
        self.is_after_line = false;
    }

    fn close_inline(&mut self, tag: &str) {
        self.html.push(tag);
        self.trim = Trim::No;
        self.is_after_line = false;
    }

    fn end_code(&mut self) {
        self.html.push("</code>");
        self.html.push(COPY_BUTTON);
        self.html.push("</pre>");
    }

    /// Obsidian draws only this spelling. The page has the source, for whoever draws it.
    fn is_diagram(&self, code: NodeId) -> bool {
        self.note.kind(code) == Kind::FencedCode && language(self.note, code).eq("mermaid".chars())
    }

    /// The classes are those that Prism, which colours the code in Obsidian, leaves behind. It takes
    /// any language of ASCII word characters and `-`, also if it does not know it. For it the name also ends at a
    /// form feed or U+00A0. What is after that is a class too, by `code-blocks/malformed-language-with-form-feed`
    /// and `unicode-language-with-nbsp`.
    fn fence(&mut self, code: NodeId) {
        self.code = Code::Block;
        let language = || language(self.note, code);
        let name = || language().take_while(|it| !is_white_space(*it));
        let is_known = |it: char| it.is_ascii_alphanumeric() || matches!(it, '_' | '-');
        if language().next().is_none() {
            self.open(code, "<pre");
            self.html.push("><code>");
        } else if language().eq("mermaid".chars()) {
            self.open(code, "<div");
            self.html.push(r#" class="mermaid node-insert-event">"#);
        } else if name().next().is_some() && name().all(is_known) {
            self.open(code, "<pre");
            self.html.push(r#" class="language-"#);
            name().for_each(|it| self.html.push_lower_case(it));
            self.html.push(r#""><code class=""#);
            if self.html.push_classes(language().skip(name().count())) {
                self.html.push(" ");
            }
            self.html.push("language-");
            name().for_each(|it| self.html.push_lower_case(it));
            self.html.push(r#" is-loaded">"#);
            self.code = Code::Coloured;
        } else {
            self.open(code, "<pre");
            self.html.push(r#" class="language-none"><code class=""#);
            let classes = "language-".chars().chain(language());
            self.html.push_classes(classes);
            self.html.push(r#" language-none is-loaded">"#);
            self.code = Code::Coloured;
        }
    }

    /// An address, in `<…>` or without. If it runs a program, it is left out, as in a wikilink. Its entities are read
    /// before that is asked, or `&#106;avascript:` would be none.
    fn address(&mut self, text: &str) {
        let in_brackets = text.strip_prefix('<').and_then(|it| it.strip_suffix('>'));
        // As the note has it, or the one that is missing. The text on the page is without it.
        let (scheme, address) = match in_brackets {
            None => (missing_scheme(text), text),
            Some(address) if is_mail(address) => match without_scheme(address) {
                rest if rest.len() == address.len() => ("mailto:", rest),
                rest => (address.strip_suffix(rest).unwrap_or_default(), rest),
            },
            Some(address) => ("", address),
        };
        // The text on the page follows other rules: `&copy` is one there.
        let source = address;
        let decoded = |rules| entity::decoded(address, rules);
        let (address, shown) = match (decoded(Rules::Address), decoded(Rules::Text)) {
            (Ok(address), Ok(shown)) => (address, shown),
            (Err(refusal), _) | (_, Err(refusal)) => {
                self.html.refusal = Some(refusal);
                return;
            }
        };
        self.html.push("<a");
        if !scheme.is_empty() || !is_program(address.chars()) {
            self.html.push(" href=\"");
            self.html.push(scheme);
            self.html.push_address(&address);
            self.html.push("\"");
        }
        self.html
            .push(r#" class="external-link" rel="noopener nofollow""#);
        let is_plain = |(at, _)| !needs_encoding(&address, at);
        if !scheme.is_empty()
            || address != source
            || address != shown
            || !address.char_indices().all(is_plain)
        {
            self.html.push(" aria-label=\"");
            self.html.push(scheme);
            self.html.push_address(&address);
            self.html.push(r#"" data-tooltip-position="top""#);
        }
        self.html.push(r#" target="_blank">"#);
    }

    fn wikilink(&mut self, link: &Wikilink) {
        self.html.push(r#"<a class="internal-link""#);
        self.push_address_in_vault(&link.link);
        if let Some(hidden) = &link.hidden {
            self.html.push_attribute("aria-label", hidden);
            self.html.push(r#" data-tooltip-position="top""#);
        }
        self.html
            .push(r#" target="_blank" rel="noopener nofollow">"#);
        self.html.push_text(&link.shown);
        self.html.push("</a>");
    }

    /// It is coloured too.
    fn yaml(&mut self, text: &str) {
        for (line, is_ended) in lines(text) {
            self.html.push_coloured(line);
            if is_ended {
                self.html.push("\n");
            }
        }
    }

    /// For Obsidian it is a text of its own, by how remark-parse 8 puts texts together. So only white space
    /// right after a line break goes.
    fn entity(&mut self, entity: &str) {
        let Some((_, meaning)) = entity::find(entity, Rules::Text, &mut Steps::default()) else {
            return;
        };
        for character in meaning.characters() {
            if self.trim != Trim::Next || !is_white_space(character) {
                self.trim = Trim::No;
                self.html.push_text(character.encode_utf8(&mut [0; 4]));
            }
        }
        self.trim = Trim::No;
        self.is_after_line = false;
    }

    /// A line of text, or a part of one.
    fn text(&mut self, text: &str, is_ended: bool) {
        let mut text = text;
        match self.code {
            Code::Block => return self.html.push_text(text),
            Code::Coloured => return self.html.push_coloured(text),
            // The white space at its start goes after a line break, by captures that are not in the corpus yet.
            Code::Maths if self.trim != Trim::No => {
                let rest = text.trim_start_matches(is_white_space);
                if !rest.is_empty() {
                    self.trim = Trim::No;
                }
                return self.html.push_maths(rest);
            }
            Code::Maths => return self.html.push_maths(text),
            Code::Html => return self.html.push_note(text),
            Code::No | Code::Span => {}
        }
        if self.trim != Trim::No {
            text = text.trim_start_matches(is_white_space);
            if !text.is_empty() {
                self.trim = Trim::No;
            } else if self.trim == Trim::Next {
                self.trim = Trim::Text;
            }
        }
        if self.code == Code::No {
            if self.is_after_line {
                text = text.trim_start_matches([' ', '\t']);
            }
            self.is_after_line = false;
            if is_ended {
                // A tab before a line break stays.
                let blank: &[char] = if self.strict { &[' ', '\t'] } else { &[' '] };
                text = text.trim_end_matches(blank);
            }
        }
        self.html.push_text(text);
    }

    fn line_ending(&mut self) {
        match self.code {
            // It is white space at the start too.
            Code::Maths if self.trim != Trim::No => {}
            Code::Block | Code::Coloured | Code::Maths => self.html.push("\n"),
            Code::Html => self.html.push_note("\n"),
            Code::No if !self.strict => self.line_break(),
            _ if self.trim != Trim::No => self.trim = Trim::Text,
            Code::Span => self.html.push(" "),
            Code::No => {
                self.html.push("\n");
                self.is_after_line = true;
            }
        }
    }

    fn line_break(&mut self) {
        self.html.push("<br>\n");
        self.trim = Trim::Next;
        self.is_after_line = false;
    }
}

/// Whether a task with this mark is done, which any character but a space says, also a tab or U+00A0, by
/// `task-list-items/malformed-checkbox-tab-in-box` and `unicode-checkbox-nbsp-in-box`.
fn is_checked(mark: &str) -> bool {
    mark != " "
}

/// Whether the page has anything of this node, at its place.
fn is_shown(kind: Kind) -> bool {
    !matches!(
        kind,
        Kind::Definition | Kind::FootnoteDefinition | Kind::BlockId | Kind::Comment
    )
}

/// Whether a table is all that the page has, by `tables/boundary-grid-then-comment` and the like. The frontmatter
/// counts as something else, and a definition does not, by captures that are not in the corpus yet.
fn is_alone(note: &Document) -> bool {
    let blocks = note.children(note.root()).map(|id| note.kind(id));
    let mut shown = blocks.filter(|kind| is_shown(*kind));
    shown.next() == Some(Kind::Table) && shown.next().is_none()
}

/// The same with HTML before it, which can be only a comment for example. Behind it that counts, as there is a line ending before it.
fn is_behind_html(note: &Document) -> bool {
    let blocks = note.children(note.root()).map(|id| note.kind(id));
    let shown = blocks.filter(|kind| is_shown(*kind));
    let mut rest = shown.skip_while(|kind| *kind == Kind::Html);
    note.has_html() && rest.next() == Some(Kind::Table) && rest.next().is_none()
}

/// Whether the text of a part of the page is written from right to left, by its first letter. None without any, by
/// `tables/unicode-cells`.
pub(crate) fn is_from_right(html: &str) -> Option<bool> {
    // What a tag or a character reference ends with, while in one. A `>` in an attribute is always escaped.
    let mut end = None;
    let letter = html.chars().find(|character| {
        // An `&` of a note can also be there for itself.
        if end == Some(';') && (character.is_whitespace() || *character == '<') {
            end = None;
        }
        if end.is_some() {
            end = end.filter(|end| end != character);
            return false;
        }
        end = match character {
            '<' => Some('>'),
            '&' => Some(';'),
            _ => None,
        };
        character.is_alphabetic()
    })?;
    is_letter_from_right(letter)
}

/// Nothing if it is no letter.
pub(crate) fn is_letter_from_right(character: char) -> Option<bool> {
    let is_from_right = matches!(
        character,
        '\u{590}'..='\u{8ff}'
            | '\u{fb1d}'..='\u{fdff}'
            | '\u{fe70}'..='\u{fefc}'
            | '\u{10800}'..='\u{10fff}'
            | '\u{1e800}'..='\u{1efff}'
    );
    character.is_alphabetic().then_some(is_from_right)
}

/// The page with other directions than `auto` where they are known, each a letter shorter. A cell is only known when
/// it is written, and to change it there would move what [`Written`] says. In place, because a page can be long.
pub(crate) fn with_directions(page: String, directions: &mut [u32]) -> String {
    if directions.is_empty() {
        return page;
    }
    // A cell comes after those of a note that is embedded in it.
    directions.sort_unstable();
    let mut page = page.into_bytes();
    let (mut from, mut to) = (0, 0);
    let ends = directions.iter().map(|it| ((it / 2) as usize, it % 2 == 1));
    for (at, is_from_right) in ends {
        move_back(&mut page, from..at, to);
        to += at - from;
        let direction = if is_from_right { b"rtl" } else { b"ltr" };
        if let Some(place) = page.get_mut(to..to + direction.len()) {
            place.copy_from_slice(direction);
        }
        to += direction.len();
        from = at + "auto".len();
    }
    let end = page.len();
    move_back(&mut page, from..end, to);
    page.truncate(to + end - from);
    // Whole characters are moved, so there is always one.
    String::from_utf8(page).unwrap_or_default()
}

/// Of ranges that are in it, and go to a place before them.
pub(crate) fn move_back(page: &mut [u8], range: std::ops::Range<usize>, to: usize) {
    if to < range.start {
        page.copy_within(range, to);
    }
}

/// Of an ordered list, as JavaScript writes it: without the zeros before it, and with more than 15 digits as
/// the nearest number of 64 bits, by `lists/malformed-start-of-…-digits`.
fn first_number(list: &str) -> Result<Cow<'_, str>, Refusal> {
    let list = list.trim_start_matches([' ', '\t']);
    let end = list.find(|it: char| !it.is_ascii_digit());
    let digits = list.get(..end.unwrap_or(list.len())).unwrap_or_default();
    let number = match digits.trim_start_matches('0') {
        "" if !digits.is_empty() => return Ok("0".into()),
        number if number.len() <= 15 => return Ok(number.into()),
        number => number.parse().unwrap_or(f64::INFINITY),
    };
    // lists/malformed-item-number-of-400-digits
    if number == f64::INFINITY {
        return Ok("Infinity".into());
    }
    // More than any number has below: 21 digits, or 17 with a point and `e+308`.
    let mut text = String::new();
    text.try_reserve_exact(32)
        .map_err(|_| Refusal::OutOfMemory)?;
    // Writing to a text with room for it does not fail.
    if number < 1e21 {
        let _ = write!(text, "{number}");
    } else {
        let _ = write!(text, "{number:e}");
        if let Some(at) = text.find('e') {
            text.insert(at + 1, '+');
        }
    }
    Ok(text.into())
}

/// Of a heading.
fn digit(level: u8) -> &'static str {
    match level {
        1 => "1",
        2 => "2",
        3 => "3",
        4 => "4",
        5 => "5",
        _ => "6",
    }
}

/// Whether the character that starts here is written as `%` and its bytes in an address, by
/// `autolinks/unicode-path`. What has that form already stays, by `external-link--bare-before-markup`.
fn needs_encoding(address: &str, at: usize) -> bool {
    match address.as_bytes().get(at..).unwrap_or_default() {
        [b'%', first, second, ..] => !(first.is_ascii_hexdigit() && second.is_ascii_hexdigit()),
        [first, ..] => !(first.is_ascii_alphanumeric() || b";/?:@&=+$,-_.!~*'()#".contains(first)),
        [] => false,
    }
}

/// A path of a file as a part of an address, for [`Resolver::address`]. What an address can have stays as it is, but not `#`,
/// `?` or `%`, which mean something else there. By `embed-images/name-with-space` and trial captures; of `*` and `:` it is a guess.
pub fn encoded(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:@&=+$,;-_.!*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Whether Obsidian takes the address for a program, whatever the case: `data:`, and any scheme of letters that ends with `script` and has
/// others before that, by captures that are not in the corpus yet. So these are `javascript:` and `vbscript:`, which browsers run or
/// have run. With [`Html::push_address`] white space and control characters are written as `%09` and the like, and then there is no
/// scheme: `java%09script:` is the name of a file.
pub(crate) fn is_program(address: impl Iterator<Item = char> + Clone) -> bool {
    const SCRIPT: &str = "script";
    let letters = address.clone().take_while(char::is_ascii_alphabetic);
    let letters = letters.count();
    let is_scheme = address.clone().nth(letters) == Some(':');
    let is_script = || {
        let before = letters.checked_sub(SCRIPT.len()).filter(|it| *it > 0);
        before.is_some_and(|before| starts_with(address.clone().skip(before), SCRIPT))
    };
    is_scheme && (is_script() || starts_with(address.clone(), "data:"))
}

/// An address without what Obsidian leaves out before it asks for a program: more than a browser does. By captures that are not in the corpus
/// yet, but for a guess about most of U+2000 to U+2029.
pub(crate) fn without_blanks(address: &str) -> impl Iterator<Item = char> + Clone {
    address.chars().filter(|it| {
        !matches!(it, '\0'..=' ' | '\u{a0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'..='\u{2029}' | '\u{205f}' | '\u{3000}')
    })
}

/// In upper or lower case.
pub(crate) fn starts_with(address: impl Iterator<Item = char>, start: &str) -> bool {
    let address = address.map(|character| character.to_ascii_lowercase());
    address.take(start.len()).eq(start.chars())
}

/// An address with a picture in it is no danger in an image, by `raw-html/boundary-image-data-url`. Only if `data:` is in small letters, by
/// captures that are not in the corpus yet.
fn is_picture(address: &str) -> bool {
    let content = address.strip_prefix("data:");
    content.is_some_and(|content| starts_with(content.chars(), "image/"))
}

/// The text of an image, and its width and height, by `embed-images/markdown-text-and-size`. They are what is
/// after the last `|`, or all of it, if that is one number or two with an `x`, with spaces between them or without. A zero
/// is none, by `embed-images/width-zero`, also if the other one is there.
pub(crate) fn size(alt: &str) -> (&str, Option<[f64; 2]>) {
    let (text, size) = alt.rsplit_once('|').unwrap_or(("", alt));
    let (width, height) = size.split_once('x').unwrap_or((size, "0"));
    let number = |text: &str| {
        let digits = text.trim();
        let is_number = digits.bytes().all(|it| it.is_ascii_digit());
        digits.parse().ok().filter(|_| is_number)
    };
    match (number(width), number(height)) {
        (Some(width), Some(height)) => (text.trim(), Some([width, height])),
        _ => (alt, None),
    }
}

/// The language of code: up to the first space or tab after the fence, which can be an entity too. No text, because a copy of it can be as long as the note.
fn language<'a>(note: &'a Document<'a>, code: NodeId) -> impl Iterator<Item = char> + use<'a> {
    let info = note.first_child(code);
    let info = info.filter(|id| note.kind(*id) == Kind::Info);
    let parts = info.into_iter().flat_map(|info| note.children(info));
    let characters = parts.flat_map(|id| {
        let text = note.source(id);
        let (text, entity) = match note.kind(id) {
            Kind::Escape => (text.get(1..), None),
            Kind::Entity => (None, entity::find(text, Rules::Text, &mut Steps::default())),
            _ => (Some(text), None),
        };
        let meaning = entity.map(|(_, meaning)| meaning.characters());
        let text = text.unwrap_or_default().chars();
        text.chain(meaning.into_iter().flatten())
    });
    characters.take_while(|it| !matches!(it, ' ' | '\t'))
}

/// The page so far. If it cannot get longer, it stays as it is, and [`Html::finish`] says why.
#[derive(Default)]
pub(crate) struct Html {
    pub(crate) text: String,
    /// Where a cell has to have another direction than `auto`, twice, and one more if that is from right to left. A page is not
    /// longer than 128 MiB.
    directions: Vec<u32>,
    most: usize,
    pub(crate) refusal: Option<Refusal>,
    /// Where it has HTML of the note as it stands. Until [`clean`] has read it, it is not safe.
    notes: Vec<(u32, u32)>,
    /// Where it has the content of embedded notes that [`clean`] has read.
    embedded: Vec<(u32, u32)>,
    /// Where it has to say that the reader wants to be there: in a tag behind the name, or before HTML of the note. That is not in `text`, so
    /// that all else is the same with it and without it.
    place: Option<u32>,
    /// It has what only [`clean`] takes off, see [`mark_of_embed`](crate::clean::mark_of_embed).
    has_marks: bool,
    /// What the app finds things by, in order. That is not in `text` either until all is written.
    marks: Vec<Mark>,
    length_of_marks: usize,
    /// The text of the heading that is written now, if somebody wants to have it.
    said: Option<String>,
    /// Where a text of the note is that somebody looks for: its address in memory, by which it is known in whatever slice it comes.
    hit: Option<usize>,
    /// Where that is on the page.
    found: Option<u32>,
}

impl Html {
    /// Most pages are little longer than their note.
    pub(crate) fn new(note: usize, most: usize) -> Self {
        let mut html = Self {
            text: String::new(),
            directions: Vec::new(),
            most,
            refusal: None,
            notes: Vec::new(),
            embedded: Vec::new(),
            place: None,
            has_marks: false,
            marks: Vec::new(),
            length_of_marks: 0,
            said: None,
            hit: None,
            found: None,
        };
        html.reserve((note + note / 8 + 512).min(most));
        html
    }

    fn reserve(&mut self, more: usize) {
        if self.text.try_reserve_exact(more).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
        }
    }

    /// Does not escape anything.
    pub(crate) fn push(&mut self, html: &str) {
        if self.refusal.is_some() {
            return;
        }
        let length = self.text.len() + html.len();
        if length + self.length_of_marks > self.most {
            self.refusal = Some(Refusal::TooMuchHtml);
            return;
        }
        if length > self.text.capacity() {
            // Twice as much, so that few copies are made, but not beyond the most.
            let capacity = (2 * self.text.capacity()).min(self.most).max(length);
            self.reserve(capacity - self.text.len());
        }
        if self.refusal.is_none() {
            self.text.push_str(html);
        }
    }

    /// How long it is with its marks.
    fn length(&self) -> usize {
        self.text.len() + self.length_of_marks
    }

    /// Of those before this place.
    fn length_of_marks(&self, place: Option<u32>) -> usize {
        let is_before = |it: &&Mark| Some(it.at) < place;
        self.marks.iter().take_while(is_before).map(Mark::len).sum()
    }

    /// An attribute that no note can have, for the tag that is open.
    fn push_mark(&mut self, name: &'static str, key: u64, number: u32) {
        let mark = Mark {
            at: offset(self.text.len()),
            name,
            key,
            number,
        };
        if self.length() + mark.len() > self.most {
            self.refusal = self.refusal.or(Some(Refusal::TooMuchHtml));
        }
        if self.refusal.is_some() {
            return;
        }
        if self.marks.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        self.length_of_marks += mark.len();
        self.marks.push(mark);
    }

    /// Goes back to a page that was this long, with so many marks of this length.
    fn truncate_marks(&mut self, count: usize, length: usize) {
        self.marks.truncate(count);
        self.length_of_marks = length;
    }

    /// HTML of the note.
    fn push_note(&mut self, html: &str) {
        let start = offset(self.text.len());
        let (before, html) = self.at_hit(html);
        self.push(before);
        self.note_hit(html);
        self.push(html);
        let end = offset(self.text.len());
        if let Some(last) = self.notes.last_mut().filter(|it| it.1 == start) {
            last.1 = end;
        } else if self.notes.try_reserve(1).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
        } else {
            self.notes.push((start, end));
        }
    }

    /// What the page has between two places. By a copy, because `String::extend_from_within` needs Rust 1.87, and
    /// asks for memory without a way to refuse.
    pub(crate) fn push_again(&mut self, (start, end): (usize, usize)) {
        let text = self.text.get(start..end).unwrap_or_default();
        let mut copy = String::new();
        if copy.try_reserve_exact(text.len()).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        copy.push_str(text);
        self.push(&copy);
    }

    /// As a browser writes text. It drops a NUL when it reads one, which some programs do not.
    pub(crate) fn push_text(&mut self, text: &str) {
        self.say(text);
        let (before, text) = self.at_hit(text);
        self.push_plain(before);
        self.note_hit(text);
        self.push_plain(text);
    }

    fn push_plain(&mut self, text: &str) {
        self.push_escaped(text, |character| match character {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '\u{a0}' => Some("&nbsp;"),
            '\0' => Some(""),
            _ => None,
        });
    }

    /// The same text in the list of headings. A heading has no line endings.
    fn say(&mut self, text: &str) {
        let Some(said) = &mut self.said else {
            return;
        };
        let left = parts::LONGEST_HEADING.saturating_sub(said.len());
        let end = text.char_indices().map(|(at, it)| at + it.len_utf8());
        let end = end.take_while(|end| *end <= left).last().unwrap_or(0);
        let text = text.get(..end).unwrap_or_default();
        if let Err(refusal) = wikilink::push(said, text) {
            self.refusal = Some(refusal);
        }
    }

    /// The text up to what is looked for, and from there on. The second is all of it if that is not in it.
    fn at_hit<'t>(&self, text: &'t str) -> (&'t str, &'t str) {
        let start = text.as_ptr() as usize;
        let at = self.hit.and_then(|hit| hit.checked_sub(start));
        at.filter(|at| *at < text.len())
            .and_then(|at| text.split_at_checked(at))
            .unwrap_or(("", text))
    }

    /// If what is looked for is in the `source` of a link, it is at the same place of the name that is `shown` for that from now on. The
    /// name has the same letters, but ` > ` for each `#`. Until that name is gone, it has to be taken back.
    fn move_hit(&mut self, source: &str, shown: &str) -> bool {
        let Some(at) = self
            .hit
            .and_then(|hit| hit.checked_sub(source.as_ptr() as usize))
            .filter(|at| *at < source.len())
        else {
            return false;
        };
        let is_name = |it: &char| !it.is_whitespace() && !matches!(it, '#' | '>' | '[');
        let before = source.get(..at).unwrap_or_default();
        let count = before.chars().filter(is_name).count();
        let mut names = shown.char_indices().filter(|(_, it)| is_name(it));
        let is_same = |(at, _): &(usize, char)| {
            let rest = source.get(before.len()..).unwrap_or_default();
            shown.get(*at..).and_then(|it| it.chars().next()) == rest.chars().next()
        };
        let place = names.nth(count).filter(is_same);
        self.hit = place.map(|(at, _)| shown.as_ptr() as usize + at);
        true
    }

    /// Before the second of these goes on the page.
    fn note_hit(&mut self, text: &str) {
        if !text.is_empty() && self.hit == Some(text.as_ptr() as usize) {
            // A definition can be there twice. The first is the one that counts.
            self.hit = None;
            self.found = Some(offset(self.text.len()));
        }
    }

    /// The colours have cost code each U+00A0, by `code-blocks/unicode-nbsp-in-coloured-code` and
    /// `frontmatter/unicode-nbsp-before-value`. Plain code keeps it (`unicode-nbsp-in-plain-code`). That a
    /// language that Obsidian does not know is like one that it knows is a guess.
    pub(crate) fn push_coloured(&mut self, text: &str) {
        for (index, part) in text.split('\u{a0}').enumerate() {
            if index > 0 {
                self.push(" ");
            }
            self.push_text(part);
        }
    }

    /// As LaTeX, each U+00A0 is the six characters `&nbsp;` in Obsidian, by captures that are not in the corpus yet. MathJax
    /// has an error for it, but else the LaTeX would not be the same.
    fn push_maths(&mut self, text: &str) {
        for (index, part) in text.split('\u{a0}').enumerate() {
            if index > 0 {
                self.push("&amp;nbsp;");
            }
            self.push_text(part);
        }
    }

    /// In double quotes. All that is not encoded is ASCII, and only `&` of it has to be escaped.
    fn push_address(&mut self, address: &str) {
        const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
        // What stays as it is goes in one piece, because an address can be long and be there many times.
        let mut start = 0;
        for (at, byte) in address.bytes().enumerate() {
            let is_encoded = needs_encoding(address, at);
            if !is_encoded && byte != b'&' {
                continue;
            }
            self.push(address.get(start..at).unwrap_or_default());
            start = at + 1;
            if !is_encoded {
                self.push("&amp;");
                continue;
            }
            let digit = |of: u8| DIGITS.get(usize::from(of)).copied().unwrap_or_default();
            let encoded = [b'%', digit(byte / 16), digit(byte % 16)];
            self.push(std::str::from_utf8(&encoded).unwrap_or_default());
        }
        self.push(address.get(start..).unwrap_or_default());
    }

    /// With a space before it. The name is ours.
    pub(crate) fn push_attribute(&mut self, name: &str, value: &str) {
        self.push(" ");
        self.push(name);
        self.push("=\"");
        self.push_value(value);
        self.push("\"");
    }

    /// Of an attribute, or a part of it.
    pub(crate) fn push_value(&mut self, value: &str) {
        self.push_escaped(value, |character| match character {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '"' => Some("&quot;"),
            '\u{a0}' => Some("&nbsp;"),
            '\0' => Some("\u{fffd}"),
            _ => None,
        });
    }

    /// As JavaScript prints numbers, which is how 20 nines become a 1 with 20 zeros.
    fn push_size(&mut self, size: Option<[f64; 2]>) {
        let sizes = size.unwrap_or_default();
        for (name, number) in ["width", "height"].into_iter().zip(sizes) {
            if number == 0.0 {
                continue;
            }
            let mut text = String::new();
            match push_number(&mut text, number) {
                Ok(()) => self.push_attribute(name, &text),
                Err(_) => self.refusal = Some(Refusal::OutOfMemory),
            }
        }
    }

    pub(crate) fn push_lower_case(&mut self, character: char) {
        self.push(character.to_ascii_lowercase().encode_utf8(&mut [0; 4]));
    }

    /// In double quotes, as a browser writes a list of them: with one space between two, whatever white space of
    /// ASCII there is. Returns whether there is any.
    fn push_classes(&mut self, classes: impl Iterator<Item = char>) -> bool {
        let is_between = |it: &char| matches!(it, '\t' | '\n' | '\u{c}' | '\r' | ' ');
        let mut classes = classes.skip_while(is_between).peekable();
        let start = self.text.len();
        let mut end = start;
        while let Some(character) = classes.next() {
            if !is_between(&character) {
                self.push_class(character);
            } else if classes.peek().is_some_and(|next| !is_between(next)) {
                self.push(" ");
            }
            if !is_white_space(character) {
                end = self.text.len();
            }
        }
        // At the end no other white space stays either, such as U+00A0, by captures that are not in the corpus yet.
        self.text.truncate(end);
        end > start
    }

    fn push_class(&mut self, character: char) {
        self.push_value(character.encode_utf8(&mut [0; 4]));
    }

    fn push_escaped(&mut self, text: &str, escape: fn(char) -> Option<&'static str>) {
        let mut start = 0;
        for (at, character) in text.char_indices() {
            if let Some(escaped) = escape(character) {
                self.push(text.get(start..at).unwrap_or_default());
                self.push(escaped);
                start = at + character.len_utf8();
            }
        }
        self.push(text.get(start..).unwrap_or_default());
    }

    /// Where [`Self::place`] is when the page is finished.
    fn place(&self) -> Option<usize> {
        self.place.map(|it| self.finished(it))
    }

    /// Where this place is when the page has its directions, each of which makes it a letter shorter.
    fn finished(&self, place: u32) -> usize {
        let before = self.directions.iter().filter(|it| *it / 2 < place).count();
        (place as usize).saturating_sub(before)
    }

    /// The page with the HTML of the note, as far as it is allowed, and [`Page::before`].
    fn cleaned(
        mut self,
        path: &str,
        resolver: &dyn Resolver,
        place: Place,
        reader: Reader,
    ) -> Result<(String, Option<usize>), Refusal> {
        let (mut notes, mut embedded) = (
            std::mem::take(&mut self.notes),
            std::mem::take(&mut self.embedded),
        );
        // Each direction makes the page a letter shorter.
        self.directions.sort_unstable();
        for (start, end) in notes.iter_mut().chain(&mut embedded) {
            for place in [start, end] {
                *place -= offset(self.directions.partition_point(|it| *it / 2 < *place));
            }
        }
        let mut marks = std::mem::take(&mut self.marks);
        for mark in &mut marks {
            mark.at -= offset(self.directions.partition_point(|it| *it / 2 < mark.at));
        }
        let reader = Reader {
            marks: &marks,
            ..reader
        };
        let most = self.most;
        let page = self.finish()?;
        let file = |address: &str| file_by_address(path, resolver, address);
        clean(&page, &notes, &embedded, most, place, reader, &file)
    }

    /// Takes all from this place on into one of its own.
    fn split_off(
        &mut self,
        start: usize,
        directions: usize,
        notes: usize,
        embedded: usize,
    ) -> Self {
        let from = offset(start);
        let mut html = Self {
            most: self.most.saturating_sub(start),
            ..Self::default()
        };
        let rest = self.text.get(start..).unwrap_or_default();
        if html.text.try_reserve_exact(rest.len()).is_err() {
            html.refusal = Some(Refusal::OutOfMemory);
            return html;
        }
        html.text.push_str(rest);
        self.text.truncate(start);
        let places = |all: &mut Vec<(u32, u32)>, count: usize| {
            let mut own = Vec::new();
            own.try_reserve_exact(all.len().saturating_sub(count))
                .ok()?;
            own.extend(
                all.drain(count..)
                    .map(|(start, end)| (start - from, end - from)),
            );
            Some(own)
        };
        let own = (
            places(&mut self.notes, notes),
            places(&mut self.embedded, embedded),
        );
        let count = self.directions.len().saturating_sub(directions);
        match own {
            (Some(notes), Some(embedded)) if html.directions.try_reserve_exact(count).is_ok() => {
                (html.notes, html.embedded) = (notes, embedded);
                let all = self.directions.drain(directions..);
                html.directions.extend(all.map(|it| it - 2 * from));
            }
            _ => html.refusal = Some(Refusal::OutOfMemory),
        }
        html
    }

    pub(crate) fn finish(mut self) -> Result<String, Refusal> {
        if let Some(refusal) = self.refusal {
            return Err(refusal);
        }
        self.directions.sort_unstable();
        for mark in &mut self.marks {
            mark.at -= offset(self.directions.partition_point(|it| *it / 2 < mark.at));
        }
        let page = with_directions(self.text, &mut self.directions);
        if self.marks.is_empty() {
            return Ok(cut_to_size(page));
        }
        let mut all = String::new();
        let memory = all.try_reserve_exact(page.len() + self.length_of_marks);
        memory.map_err(|_| Refusal::OutOfMemory)?;
        let mut from = 0;
        for mark in &self.marks {
            let at = mark.at as usize;
            all.push_str(page.get(from..at).unwrap_or_default());
            mark.each_piece(&mut |piece| all.push_str(piece));
            from = at;
        }
        all.push_str(page.get(from..).unwrap_or_default());
        Ok(all)
    }
}

/// How much text a browser shows between two places of this page, in UTF-16 code units. The first can be in a tag: then it is the start of that
/// element. All `<` and `>` that the page has are those of its tags.
pub(crate) fn length_shown(page: &str, from: usize, to: usize) -> Option<usize> {
    let before = page.get(..from)?;
    let tag = before
        .rfind('<')
        .filter(|tag| before.rfind('>') < Some(*tag));
    let between = page.get(tag.unwrap_or(from)..to)?;
    let mut pieces = between.split('<');
    let first = length_of_text(pieces.next().unwrap_or_default(), false);
    let others = pieces.map(|piece| {
        let (tag, text) = piece.split_once('>').unwrap_or_default();
        let name = tag.split(' ').next().unwrap_or_default();
        length_of_text(text, matches!(name, "pre" | "textarea" | "listing"))
    });
    Some(first + others.sum::<usize>())
}

/// Without the line ending at the start, if `is_cut`: a browser drops it there.
fn length_of_text(text: &str, is_cut: bool) -> usize {
    // Each line ending is a line feed for a browser.
    let plain = |text: &str| text.encode_utf16().count() - text.matches("\r\n").count();
    let mut starts_with_line = text.starts_with(['\r', '\n']);
    let (mut length, mut start, mut at) = (0, 0, 0);
    while let Some(found) = text.get(at..).and_then(|rest| rest.find('&')) {
        at += found;
        let rest = text.get(at..).unwrap_or_default();
        let Some((end, meaning)) = entity::find(rest, Rules::Text, &mut Steps::default()) else {
            at += 1;
            continue;
        };
        starts_with_line |= at == 0 && meaning.characters().eq(['\n']);
        length += plain(text.get(start..at).unwrap_or_default());
        length += meaning.characters().map(char::len_utf16).sum::<usize>();
        at += end;
        start = at;
    }
    length += plain(text.get(start..).unwrap_or_default());
    length - usize::from(is_cut && starts_with_line)
}

fn with_place(mut page: String, at: Option<usize>, mark: &str) -> Result<String, Refusal> {
    if let Some(at) = at.filter(|at| page.is_char_boundary(*at)) {
        let memory = page.try_reserve_exact(mark.len());
        memory.map_err(|_| Refusal::OutOfMemory)?;
        page.insert_str(at, mark);
    }
    Ok(page)
}

/// Gives back what the page did not need, if it is much. `shrink_to_fit` could abort the program.
fn cut_to_size(text: String) -> String {
    let mut copy = String::new();
    if text.len() >= text.capacity() / 4 * 3 || copy.try_reserve_exact(text.len()).is_err() {
        return text;
    }
    copy.push_str(&text);
    copy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_is_too_long_is_refused() {
        let page = |pushes: usize| {
            let mut html = Html::new(1, 1000);
            (0..pushes).for_each(|_| html.push_text("ab"));
            assert!(html.text.capacity() <= 1000);
            html.finish()
        };
        assert_eq!(page(500), Ok("ab".repeat(500)));
        assert_eq!(page(501), Err(Refusal::TooMuchHtml));
    }

    #[test]
    fn a_page_is_cut_to_size() {
        let mut html = Html::new(1000, 5000);
        html.push("a");
        let page = html.finish().unwrap();
        assert_eq!((page.as_str(), page.capacity()), ("a", 1));
    }
}
