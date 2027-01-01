//! Makes the page of a note into one for other programs, such as a mail or a word processor.
//!
//! It is made from the finished page in parts, as the reading view has it, see [`write_parts`]. There each `<` starts a tag, each value is in double
//! quotes, and all is escaped. What a browser does with nodes is done here with text, so a paragraph with an embedded note becomes
//! a `div`: in one text a browser would end it before the note.
//!
//! **Nothing gets into a copy that is not in one of the lists here**: elements in [`KEPT`], attributes in [`is_kept`], and
//! addresses in [`link`] and [`picture`]. So a new class or attribute of the page is not in a copy until somebody wants it there.
//!
//! **Nor what somebody who reads the page does not see**: what is hidden, see [`is_left_out`], or cannot be read because of its styles, see [`Look`].
//!
//! The other program has no styles for it, and drops those in the head. So each element has its own, without variables or anything else that is
//! new, and the most simple elements have none.

use super::host::{Reach, reach_of};
use super::look::{Look, Own};
use super::own::{own_look, own_look_in_copy};
use super::{Html, MOST_HTML, Options, Page, picture, write_parts};
use crate::{Document, Refusal, Resolver};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;

/// It can begin with an `<li>` that is in no list. The `article` keeps a browser from looking for one further out.
const START: &str = concat!(
    "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body><article style=\"",
    "color:#1f2937;background:#ffffff;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;",
    "font-size:16px;line-height:1.6\">"
);
const END: &str = "</article></body>\n</html>";

/// Something of the copy around what is on the page, with a style that is not that of the page.
struct Around {
    name: &'static str,
    style: &'static str,
    /// Behind its start tag.
    inside: &'static str,
    end: &'static str,
}

/// Around the name of something that is not in a copy.
const NAME: Around = Around {
    name: "span",
    style: "color:#57606a",
    inside: "",
    end: "</span>",
};
const TAG: Around = Around {
    name: "span",
    style: "color:#2563eb",
    inside: "",
    end: "</span>",
};
/// What was a paragraph, but has a block in it, for which a browser would end it.
const PARAGRAPH: &str = "margin:1em 0";
/// Not a `div`, as its content can begin with an `<li>` too.
const EMBEDDED_NOTE: Around = Around {
    name: "section",
    style: "margin:1em 0;padding:0 0 0 1em;border-left:3px solid #d0d7de",
    inside: "",
    end: "</section>",
};
const BOX: Around = Around {
    name: "div",
    style: "",
    inside: "",
    end: "</div>",
};
/// A browser makes it as wide as what is in it, whatever the note says.
const BOX_OF_FIELDS: Around = Around {
    style: "min-width:min-content",
    ..BOX
};
const TITLE_OF_NOTE: Around = Around {
    name: "div",
    style: "font-weight:600",
    inside: "",
    end: "</div>",
};
const SOURCE: Around = Around {
    name: "pre",
    style: concat!(
        "padding:1em;border:1px solid #d0d7de;background:#f6f8fa;",
        "font-family:Consolas,Menlo,monospace;font-size:0.9em;white-space:pre-wrap"
    ),
    inside: "<code>",
    end: "</code></pre>",
};
/// A formula on lines of its own. In a text it can only be code.
const FORMULA: Around = Around {
    name: "div",
    style: "margin:1em 0;text-align:center",
    inside: "<code style=\"font-family:Consolas,Menlo,monospace;white-space:pre-wrap\">",
    end: "</code></div>",
};
const FORMULA_IN_TEXT: Around = Around {
    name: "code",
    style: "font-family:Consolas,Menlo,monospace",
    inside: "",
    end: "</code>",
};

/// Without its end tag, and what is in it is never on the page.
const VOID: [&str; 7] = ["br", "col", "hr", "img", "input", "source", "wbr"];

macro_rules! kept {
    ($($name:literal)*) => { [$(($name, concat!("</", $name, ">"))),*] };
}

/// The elements that stay, with their ends. They do nothing but look like something. In order.
///
/// Not there, so that only their text stays: what somebody can use or that moves (`button`, `select`, `textarea`, `marquee` and others). `details`,
/// `audio`, `video` and `input` have rules of their own.
static KEPT: [(&str, &str); 75] = kept![
    "a" "abbr" "acronym" "address" "article" "aside" "b" "bdi" "bdo" "big" "blockquote" "br" "caption" "center" "cite" "code" "col"
    "colgroup" "dd" "del" "dfn" "dir" "div" "dl" "dt" "em" "figcaption" "figure" "font" "footer" "h1" "h2" "h3" "h4" "h5" "h6" "header"
    "hgroup" "hr" "i" "ins" "kbd" "li" "main" "mark" "menu" "nav" "ol" "p" "pre" "q" "rt" "ruby" "s" "samp" "section" "small"
    "span" "strike" "strong" "sub" "sup" "table" "tbody" "td" "tfoot" "th" "thead" "time" "tr" "tt" "u" "ul" "var" "wbr"
];

/// Whether an element of a copy has this attribute as the page has it. None of these has an address, and none names something.
fn is_kept(element: &str, name: &str) -> bool {
    match name {
        "dir" | "lang" | "title" => true,
        "align" | "bgcolor" | "valign" => {
            matches!(
                element,
                "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th" | "col" | "colgroup"
            ) || name == "align"
        }
        "colspan" | "rowspan" | "scope" => matches!(element, "td" | "th"),
        "span" => matches!(element, "col" | "colgroup"),
        "border" | "cellpadding" | "cellspacing" => element == "table",
        "width" | "height" => matches!(element, "img" | "table" | "td" | "th" | "col" | "hr"),
        "start" | "reversed" => element == "ol",
        "value" => element == "li",
        "color" | "face" | "size" => element == "font",
        "alt" => element == "img",
        _ => false,
    }
}

/// How many bytes a picture of the vault may have to be in a copy.
pub const MOST_PICTURE: usize = 5 << 20;
/// And all of them together. One that is there twice counts twice, as its bytes are there twice.
pub const MOST_PICTURES: usize = 20 << 20;

/// The page that [`write_parts`] makes, as a whole document that looks like something in programs that know nothing of Notesmith.
///
/// It has no address from [`Resolver::address`], which is not asked, no names of folders but those that the note shows, and no class, `data-` attribute or script. A
/// link to another note is only its text, and a file of the vault its name.
///
/// Only pictures of the vault and those that the note has in an address with `data:` are in it themselves. `pictures` gives the bytes of a file, or nothing if it has more than so many. What is
/// not known to be a picture by these bytes, or would be more than [`MOST_PICTURE`] or [`MOST_PICTURES`], is there by its name. The page can be shown to anybody who may read
/// the note and all that it embeds.
///
/// [`Options::most_html`] is for the page and for the copy, each by itself, and without the bytes of pictures.
pub fn write_copy(
    note: &Document,
    path: &str,
    options: &Options,
    resolver: &dyn Resolver,
    pictures: &dyn Fn(&str, usize) -> Option<Vec<u8>>,
) -> Result<String, Refusal> {
    let names = OnlyNumbers {
        inner: resolver,
        start: format!("copied-file:{}:", options.footnotes),
        files: RefCell::default(),
    };
    // No note can have the attribute that this is in, so nobody has to guess it.
    let page = write_parts(note, path, options, 0, &names)?;
    let files = Files {
        start: names.start,
        all: names.files.into_inner(),
        bytes: pictures,
    };
    copy_of(&page, options.most_html.min(MOST_HTML), &files)
}

/// Gives a file a number in place of its address. The page can have an address as text too, such as in a `<textarea>` that never ends, and
/// nobody may learn there where a file is. In front of the number is what makes the footnotes of the page its own, so no note can write one.
struct OnlyNumbers<'a> {
    inner: &'a dyn Resolver,
    start: String,
    /// In the order of the numbers. One can be there several times.
    files: RefCell<Vec<String>>,
}

impl Resolver for OnlyNumbers<'_> {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.inner.file(note, link)
    }

    fn text(&self, file: &str, most: usize) -> Option<Cow<'_, str>> {
        self.inner.text(file, most)
    }

    fn address(&self, file: &str) -> Option<String> {
        let mut files = self.files.borrow_mut();
        files.try_reserve(1).ok()?;
        files.push(file.to_string());
        Some(format!("{}{}", self.start, files.len() - 1))
    }
}

/// The files of the vault on the page.
struct Files<'p> {
    start: String,
    all: Vec<String>,
    bytes: &'p dyn Fn(&str, usize) -> Option<Vec<u8>>,
}

impl Files<'_> {
    fn at(&self, address: &str) -> Option<&str> {
        // A film can have a place behind it.
        let number = address.strip_prefix(&self.start)?.split('#').next()?;
        let number: usize = number.parse().ok()?;
        self.all.get(number).map(String::as_str)
    }
}

fn copy_of(page: &Page, most: usize, files: &Files) -> Result<String, Refusal> {
    let length = page.parts.iter().map(|it| it.html.len()).sum();
    let noted = noted(page)?;
    let mut copy = Copy {
        html: Html::new(length, most),
        page,
        texts: Vec::new(),
        open: Vec::new(),
        skipped: 0,
        links: 0,
        pre: 0,
        noted,
        files,
        bytes_left: MOST_PICTURES,
        no_pictures: HashSet::new(),
        name: None,
        look: Look::PAGE,
        look_in_copy: Look::PAGE,
        own: Own::default(),
    };
    copy.html.push(START);
    if let Some(note) = page.parts.first() {
        copy.begin(&note.html, 0)?;
    }
    while let Some(text) = copy.texts.last_mut() {
        if copy.html.refusal.is_some() {
            break;
        }
        match text.pieces.next() {
            Some(Piece::Text(text)) if copy.shows(text) => copy.html.push(text),
            Some(Piece::Text(_)) => {}
            Some(Piece::Tag(tag)) if tag.is_end => copy.end(tag.name),
            Some(Piece::Tag(tag)) => copy.start(&tag)?,
            None => copy.leave(),
        }
    }
    copy.html.push(END);
    copy.html.finish()
}

/// What has to be known of an element before its content is read, by where the names of their tags are in memory:
///
/// - The paragraphs that have an embedded note in them. That note has blocks, and as HTML in one text they would end the paragraph.
/// - Each `pre` with a `code` directly in it. Only around such a one `note-dress.ts` puts a box.
fn noted(page: &Page) -> Result<HashSet<usize>, Refusal> {
    let mut found = HashSet::new();
    for part in &page.parts {
        let mut open: Vec<&str> = Vec::new();
        for piece in Pieces(&part.html) {
            let Piece::Tag(tag) = piece else { continue };
            if tag.is_end {
                if open.last().is_some_and(|name| *name == tag.name) {
                    open.pop();
                }
                continue;
            }
            // `note-page.ts` keeps of a `slot` only what is in it.
            let mut around = open.iter().rev().filter(|it| **it != "slot");
            let is_code = tag.name == "code";
            if let Some(name) = around.next().filter(|it| is_code && **it == "pre") {
                let memory = found.try_reserve(1);
                memory.map_err(|_| Refusal::OutOfMemory)?;
                found.insert(place_of(name));
            }
            if tag.is_embedded_note() {
                for name in open.iter().rev().filter(|name| **name == "p") {
                    let memory = found.try_reserve(1);
                    memory.map_err(|_| Refusal::OutOfMemory)?;
                    // Then those further out are known too.
                    if !found.insert(place_of(name)) {
                        break;
                    }
                }
            }
            if !VOID.contains(&tag.name) {
                open.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                open.push(tag.name);
            }
        }
    }
    Ok(found)
}

fn place_of(name: &str) -> usize {
    name.as_ptr() as usize
}

/// The content of a part, or the frame around that.
struct Text<'p> {
    pieces: Pieces<'p>,
    /// Which part it is of.
    part: usize,
    /// How many elements were open before it.
    open: usize,
}

struct Copy<'p> {
    html: Html,
    page: &'p Page,
    /// What is written now, after what that is in.
    texts: Vec<Text<'p>>,
    open: Vec<Open<'p>>,
    /// How many of the open elements are left out with all that is in them.
    skipped: usize,
    links: usize,
    pre: usize,
    /// By [`noted`].
    noted: HashSet<usize>,
    files: &'p Files<'p>,
    /// Of [`MOST_PICTURES`].
    bytes_left: usize,
    /// Files that are none, or are too long. They are not read again.
    no_pictures: HashSet<String>,
    /// Of the embed that is open, for the picture in it.
    name: Option<&'p str>,
    /// Of the element whose tag was read last.
    look: Look,
    /// The same element with the styles that the copy has. The reading view has others, and some of the note are not in the copy.
    look_in_copy: Look,
    /// What the page has for that element.
    own: Own,
}

/// An element of the page whose end has not come yet.
struct Open<'p> {
    name: &'p str,
    /// What the copy has at its end. Nothing if only its text stays.
    end: &'static str,
    is_skipped: bool,
    is_link: bool,
    /// Of a callout, for its title.
    colour: Option<&'static str>,
    is_title: bool,
    /// Whether one is directly in it, so that it is a callout of Markdown.
    has_title: bool,
    look: Look,
    look_in_copy: Look,
}

impl<'p> Copy<'p> {
    /// Of what is directly in the element that is open.
    fn look_around(&self) -> Look {
        self.open.last().map_or(Look::PAGE, |open| open.look)
    }

    /// Whether this text of the page is in the copy.
    fn shows(&self, text: &str) -> bool {
        let is_blank = || text.trim().is_empty();
        self.skipped == 0 && (self.look_around().shows_text() || is_blank())
    }

    fn look_around_in_copy(&self) -> Look {
        self.open
            .last()
            .map_or(Look::PAGE, |open| open.look_in_copy)
    }

    /// Finds out how the element with this tag looks. In the copy it is as what it is in, until it has a style there.
    fn look_at(&mut self, tag: &Tag) {
        let around = self.look_around();
        self.own = own_look(tag, &around);
        self.own.frame.is_boxed |= tag.name == "pre" && self.noted.contains(&place_of(tag.name));
        let style = tag.value("style").map(meaning).unwrap_or_default();
        self.look = around.inside(&self.own, &style);
        self.look_in_copy = self.look_around_in_copy();
    }

    /// The style of the element in the copy: ours, and then that of the note, which counts more. `own` is what a browser has for it.
    ///
    /// **Text that the reading view shows can be seen in the copy too.** There the element can have a colour or a size from the page, or from a
    /// style of the note for something that the copy does not have. If the copy would have none, it gets one.
    fn push_style(&mut self, own: &Own, ours: &str, of_note: &str) {
        let around = self.look_around_in_copy();
        let look_with = |styles: [&str; 4]| {
            let mut all = String::new();
            for style in styles.into_iter().filter(|it| !it.is_empty()) {
                all.push_str(style);
                all.push(';');
            }
            around.inside(own, &meaning(&all))
        };
        let mut styles = ["", ours, of_note, ""];
        self.look_in_copy = look_with(styles);
        if self.look.shows_text() && !self.look_in_copy.shows_text() {
            let look = self.look_in_copy;
            let (before, behind) = match (look.has_colour(), look.has_size()) {
                (true, _) => ("font-size:16px", "font-size:16px!important"),
                (false, true) => ("color:#1f2937", "color:#1f2937!important"),
                (false, false) => (
                    "color:#1f2937;font-size:16px",
                    "color:#1f2937!important;font-size:16px!important",
                ),
            };
            styles = [before, ours, of_note, ""];
            self.look_in_copy = look_with(styles);
            // The note can also take back what is before its own style.
            if !self.look_in_copy.shows_text() {
                styles = ["", ours, of_note, behind];
                self.look_in_copy = look_with(styles);
            }
        }
        let mut start = " style=\"";
        for style in styles.into_iter().filter(|it| !it.is_empty()) {
            self.html.push(start);
            self.html.push(style);
            start = ";";
        }
        if start == ";" {
            self.html.push("\"");
        }
    }

    /// Goes on with this text, and then with the one that is open now.
    fn begin(&mut self, text: &'p str, part: usize) -> Result<(), Refusal> {
        let memory = self.texts.try_reserve(1);
        memory.map_err(|_| Refusal::OutOfMemory)?;
        self.texts.push(Text {
            pieces: Pieces(text),
            part,
            open: self.open.len(),
        });
        Ok(())
    }

    /// The text has ended. Nothing in it can be open then, but if something is, it ends here.
    fn leave(&mut self) {
        let open = self.texts.pop().map_or(0, |text| text.open);
        while self.open.len() > open {
            if let Some(open) = self.open.pop() {
                self.close(&open);
            }
        }
    }

    fn end(&mut self, name: &str) {
        // They are in one another, see `clean.rs`. If one is not, it changes nothing.
        let is_in_text = self
            .texts
            .last()
            .is_some_and(|text| self.open.len() > text.open);
        if is_in_text && self.open.last().is_some_and(|open| open.name == name) {
            if let Some(open) = self.open.pop() {
                self.close(&open);
            }
        }
    }

    fn close(&mut self, open: &Open) {
        self.html.push(open.end);
        self.skipped -= usize::from(open.is_skipped);
        self.links -= usize::from(open.is_link);
        self.pre -= usize::from(open.name == "pre");
    }

    fn start(&mut self, tag: &Tag<'p>) -> Result<(), Refusal> {
        let is_void = VOID.contains(&tag.name);
        self.look_at(tag);
        if self.skipped > 0 || !self.look.is_there() || is_left_out(tag) || self.is_icon(tag) {
            return if is_void {
                Ok(())
            } else {
                self.push_open(tag, "", true)
            };
        }
        if is_void {
            self.void(tag);
            return Ok(());
        }
        if let Some(part) = tag.part().filter(|_| tag.is_embedded_note()) {
            // A part is only in one with a lower number, so this ends.
            let is_after = self.texts.last().is_some_and(|text| part > text.part);
            if let Some(note) = self.page.parts.get(part).filter(|_| is_after) {
                self.wrap(tag, &EMBEDDED_NOTE)?;
                return self.begin(&note.frame, part);
            }
        }
        if tag.has_class("internal-embed") {
            let name = name_of(tag);
            if tag.has_class("image-embed") {
                self.name = Some(name);
                return self.push_text_of(tag, "");
            }
            let is_shown = !tag.has_class("media-embed") || !self.look.is_empty();
            if is_shown && self.look.shows_text() {
                self.push_name(name);
            }
            return self.push_open(tag, "", true);
        }
        match tag.name {
            "a" => self.link(tag),
            // Nobody can play it there. The reading view has a link for a page of another site too.
            "audio" | "video" => {
                self.address(tag);
                self.push_open(tag, "", true)
            }
            // All of it is there, as nobody can open it.
            "details" => self.wrap(tag, &BOX),
            "fieldset" => self.wrap(tag, &BOX_OF_FIELDS),
            "summary" | "legend" => self.wrap(tag, &TITLE_OF_NOTE),
            // Text of one would run into that of the next.
            "option" => self.push_text_of(tag, " "),
            "div" if tag.has_class("mermaid") => self.wrap(tag, &SOURCE),
            "div" if tag.has_class("math") => self.wrap(tag, &FORMULA),
            "span" if tag.has_class("math") => self.wrap(tag, &FORMULA_IN_TEXT),
            "div" if tag.has_class("markdown-embed-title") => self.wrap(tag, &TITLE_OF_NOTE),
            "div" if tag.has_class("callout") => self.callout(tag),
            "div" if tag.has_class("callout-title") => {
                let colour = self.open.iter().rev().find_map(|it| it.colour);
                let style = format!("font-weight:600;color:{}", colour.unwrap_or("inherit"));
                self.html.push("<div");
                self.push_style(&Own::default(), &style, style_of_note(tag));
                self.html.push(">");
                self.push_open(tag, "</div>", false)
            }
            "div" if self.is_only_for_app(tag) => {
                self.push_text_of(tag, "")?;
                // This one is empty.
                if tag.has_class("markdown-preview-view") {
                    let part = self.texts.last().map_or(0, |text| text.part);
                    if let Some(note) = self.page.parts.get(part) {
                        return self.begin(&note.html, part);
                    }
                }
                Ok(())
            }
            "p" if self.noted.contains(&place_of(tag.name)) => {
                self.element(tag, "div", PARAGRAPH);
                self.push_open(tag, "</div>", false)
            }
            name => match kept(name) {
                Some((name, end)) => {
                    self.element(tag, name, self.style(tag));
                    self.push_open(tag, end, false)
                }
                None => self.push_text_of(tag, ""),
            },
        }
    }

    /// Of the title of a callout. A note can have these classes elsewhere, and then they mean nothing.
    fn is_icon(&self, tag: &Tag) -> bool {
        let is_in_title = self.open.last().is_some_and(|it| it.is_title);
        is_in_title && (tag.has_class("callout-icon") || tag.has_class("callout-fold"))
    }

    /// Whether it is a box of a callout or of an embedded note that only the app needs. **A note can have elements with these classes too**, which
    /// are like any other. So it goes by where they are: no note can have a `callout-title`, or anything in the frame of a part.
    fn is_only_for_app(&self, tag: &Tag) -> bool {
        let around = self.open.last();
        let part = self
            .texts
            .last()
            .and_then(|it| self.page.parts.get(it.part));
        part.is_some_and(|part| tag.is_in(&part.frame))
            || around.is_some_and(|it| it.is_title) && tag.has_class("callout-title-inner")
            || around.is_some_and(|it| it.has_title) && tag.has_class("callout-content")
    }

    fn push_open(
        &mut self,
        tag: &Tag<'p>,
        end: &'static str,
        is_skipped: bool,
    ) -> Result<(), Refusal> {
        let memory = self.open.try_reserve(1);
        memory.map_err(|_| Refusal::OutOfMemory)?;
        self.skipped += usize::from(is_skipped);
        self.pre += usize::from(tag.name == "pre");
        let is_title = tag.has_class("callout-title");
        if let Some(around) = self.open.last_mut() {
            around.has_title |= is_title;
        }
        self.open.push(Open {
            name: tag.name,
            end,
            is_skipped,
            is_link: false,
            colour: None,
            is_title,
            has_title: false,
            look: self.look,
            look_in_copy: self.look_in_copy,
        });
        Ok(())
    }

    fn wrap(&mut self, tag: &Tag<'p>, around: &Around) -> Result<(), Refusal> {
        self.html.push("<");
        self.html.push(around.name);
        self.push_style(&Own::default(), around.style, style_of_note(tag));
        self.html.push(">");
        self.html.push(around.inside);
        self.push_open(tag, around.end, false)
    }

    /// The element is not in the copy, but what is in it. `behind` is nothing or a blank.
    fn push_text_of(&mut self, tag: &Tag<'p>, behind: &'static str) -> Result<(), Refusal> {
        let end = match (self.begin_visible(), behind) {
            (false, _) => behind,
            (true, "") => "</span>",
            (true, _) => "</span> ",
        };
        self.push_open(tag, end, false)
    }

    /// Begins a `span` if the text of the element could not be seen in the copy without one, and says so.
    fn begin_visible(&mut self) -> bool {
        let is_needed = self.look.shows_text() && !self.look_in_copy.shows_text();
        if is_needed {
            self.html.push("<span");
            self.push_style(&Own::default(), "", "");
            self.html.push(">");
        }
        is_needed
    }

    /// Its start tag, with our style before that of the note, which counts more.
    fn element(&mut self, tag: &Tag, name: &str, own: &str) {
        self.html.push("<");
        self.html.push(name);
        self.push_id(tag);
        for (name, value) in tag.attributes() {
            // Nobody finds a hint on what cannot be seen.
            if is_kept(tag.name, name) && (name != "title" || self.look.shows_text()) {
                self.push_escaped_attribute(name, value);
            }
        }
        self.push_style(&own_look_in_copy(tag, &self.own), own, style_of_note(tag));
        self.html.push(">");
    }

    fn push_direction(&mut self, tag: &Tag) {
        if let Some(direction) = tag.value("dir") {
            self.push_escaped_attribute("dir", direction);
        }
    }

    /// It is in double quotes on the page.
    fn push_escaped_attribute(&mut self, name: &str, value: &str) {
        for part in [" ", name, "=\"", value, "\""] {
            self.html.push(part);
        }
    }

    fn style(&self, tag: &Tag) -> &'static str {
        match tag.name {
            "blockquote" => {
                "margin:1em 0;padding:0.25em 1em;border-left:4px solid #cbd5e1;color:#475569"
            }
            "pre" => concat!(
                "padding:1em;border:1px solid #d0d7de;background:#f6f8fa;",
                "font-family:Consolas,Menlo,monospace;font-size:0.9em;white-space:pre-wrap"
            ),
            "code" if self.pre > 0 => "",
            "code" => concat!(
                "padding:0.1em 0.3em;background:#f3f4f6;",
                "font-family:Consolas,Menlo,monospace;font-size:0.9em"
            ),
            "table" => "border-collapse:collapse",
            // A browser has it in the middle.
            "th" if tag.value("align").is_none() => {
                "padding:0.4em 0.75em;border:1px solid #d0d7de;background:#f6f8fa;text-align:left"
            }
            "th" => "padding:0.4em 0.75em;border:1px solid #d0d7de;background:#f6f8fa",
            "td" => "padding:0.4em 0.75em;border:1px solid #d0d7de",
            "hr" => "border:0;border-top:1px solid #d0d7de",
            "li" if tag.has_class("task-list-item") => "list-style-type:none",
            "section" | "div" if tag.has_class("footnotes") => "font-size:0.9em",
            "img" => "max-width:100%",
            "mark" => match tag.value("data-highlight") {
                Some("red") => "background:#ffc9c9",
                Some("orange") => "background:#ffd8a8",
                Some("green") => "background:#b2f2bb",
                Some("blue") => "background:#a5d8ff",
                Some("purple") => "background:#d0bfff",
                _ => "background:#fff3a3",
            },
            _ => "",
        }
    }

    fn void(&mut self, tag: &Tag) {
        match tag.name {
            "img" => self.picture(tag),
            "input" if tag.value("type") == Some("checkbox") => {
                let is_checked = tag.value("checked").is_some();
                let mark = if is_checked { "\u{2611} " } else { "\u{2610} " };
                // A browser draws it, so it is there without a colour or a size of the text too.
                self.look = Look::PAGE;
                let has_begun = self.begin_visible();
                self.html.push(mark);
                self.html.push(if has_begun { "</span>" } else { "" });
            }
            name => {
                if let Some((name, _)) = kept(name) {
                    self.element(tag, name, self.style(tag));
                }
            }
        }
    }

    fn picture(&mut self, tag: &Tag) {
        let name = self.name.take();
        if self.look.is_nothing() {
            return;
        }
        let source = tag.value("src").map(meaning).unwrap_or_default();
        let files = self.files;
        let file = files.at(&source);
        // That of an embed has no folders in it.
        let text = name.or(tag.value("alt").filter(|it| !it.is_empty()));
        let bytes = match file {
            Some(file) => self.bytes_of(file),
            None => {
                let most = self.bytes_left.min(MOST_PICTURE);
                let bytes = picture::in_address(source.trim_start(), most);
                bytes.and_then(|bytes| self.counted(bytes))
            }
        };
        if bytes.is_none() && !is_of_web(&source) {
            match (text, file) {
                (Some(text), _) => self.push_name(text),
                (None, Some(file)) => {
                    self.push_file(file);
                }
                (None, None) => {}
            }
            return;
        }
        self.html.push("<img");
        if let Some((kind, bytes)) = bytes {
            self.html.push(" src=\"data:");
            self.html.push(kind);
            self.html.push(";base64,");
            picture::push(&mut self.html, &bytes);
            self.html.push("\"");
        } else {
            self.html.push_attribute("src", &source);
        }
        if let Some(text) = text {
            self.push_escaped_attribute("alt", text);
        }
        for (name, value) in tag.attributes() {
            if name != "alt" && is_kept("img", name) {
                self.push_escaped_attribute(name, value);
            }
        }
        self.html.push(" style=\"max-width:100%");
        if let Some(style) = tag.value("style").filter(|it| !it.is_empty()) {
            self.html.push(";");
            self.html.push(style);
        }
        self.html.push("\">");
    }

    /// Of a picture of the vault, with its type, if it may be in the copy.
    fn bytes_of(&mut self, file: &str) -> Option<(&'static str, Vec<u8>)> {
        if self.no_pictures.contains(file) {
            return None;
        }
        let most = self.bytes_left.min(MOST_PICTURE);
        let bytes = (self.files.bytes)(file, most).filter(|it| it.len() <= most);
        let found = bytes.and_then(|bytes| self.counted(bytes));
        if found.is_none() && self.no_pictures.try_reserve(1).is_ok() {
            self.no_pictures.insert(file.to_string());
        }
        found
    }

    /// If these are a picture, with its type and without what nobody sees in it. Then there is room for it from now on.
    fn counted(&mut self, bytes: Vec<u8>) -> Option<(&'static str, Vec<u8>)> {
        // What is left out counts too, as somebody has to read it.
        self.bytes_left = self.bytes_left.checked_sub(bytes.len())?;
        let (kind, bytes) = picture::for_others(&bytes)?;
        self.html.most = self.html.most.saturating_add(picture::length(bytes.len()));
        Some((kind, bytes))
    }

    fn link(&mut self, tag: &Tag<'p>) -> Result<(), Refusal> {
        if tag.has_class("tag") {
            return self.wrap(tag, &TAG);
        }
        let address = tag.value("href").map(meaning).unwrap_or_default();
        let is_of_footnote = tag.has_class("footnote-link") || tag.has_class("footnote-backref");
        // There can be no link in a link: a browser would end the outer one. An embedded note can have some.
        let is_link = self.links == 0
            && !tag.has_class("internal-link")
            && (link(&address) || is_of_footnote && address.starts_with("#fn"));
        if !is_link {
            return self.push_text_of(tag, "");
        }
        self.html.push("<a");
        self.html.push_attribute("href", &address);
        self.push_id(tag);
        for (name, value) in tag.attributes() {
            if is_kept("a", name) {
                self.push_escaped_attribute(name, value);
            }
        }
        self.push_style(&Own::default(), "color:#2563eb", style_of_note(tag));
        self.html.push(">");
        self.push_open(tag, "</a>", false)?;
        if let Some(open) = self.open.last_mut() {
            open.is_link = true;
            self.links += 1;
        }
        Ok(())
    }

    /// Of a footnote and its references. No other is there, and no note can have one of these, see `IDS` in `clean.rs`.
    fn push_id(&mut self, tag: &Tag) {
        let id = tag.value("id").unwrap_or_default();
        if id.starts_with("fn-") || id.starts_with("fnref-") {
            self.push_escaped_attribute("id", id);
        }
    }

    fn callout(&mut self, tag: &Tag<'p>) -> Result<(), Refusal> {
        let (colour, background) = colours_of(tag.value("data-callout").unwrap_or_default());
        self.html.push("<div");
        self.push_direction(tag);
        let style = format!(
            "margin:1em 0;padding:0.75em 1em;border-left:4px solid {colour};background:{background}"
        );
        self.push_style(&Own::default(), &style, style_of_note(tag));
        self.html.push(">");
        self.push_open(tag, "</div>", false)?;
        if let Some(open) = self.open.last_mut() {
            open.colour = Some(colour);
        }
        Ok(())
    }

    /// `text` is escaped.
    fn push_name(&mut self, text: &str) {
        self.begin_name();
        self.html.push(text);
        self.html.push(NAME.end);
    }

    /// Its name without the folders.
    fn push_file(&mut self, file: &str) {
        self.begin_name();
        self.html.push_text(last(file));
        self.html.push(NAME.end);
    }

    fn begin_name(&mut self) {
        self.html.push("<");
        self.html.push(NAME.name);
        self.push_style(&Own::default(), NAME.style, "");
        self.html.push(">");
    }

    /// Of a film or a sound in HTML of the note.
    fn address(&mut self, tag: &Tag) {
        if !self.look.shows_text() || self.look.is_nothing() {
            return;
        }
        let address = tag.value("src").map(meaning).unwrap_or_default();
        let files = self.files;
        if let Some(file) = files.at(&address) {
            return self.push_file(file);
        }
        if !link(&address) {
            return;
        }
        if self.links > 0 {
            let has_begun = self.begin_visible();
            self.html.push_value(&address);
            return self.html.push(if has_begun { "</span>" } else { "" });
        }
        self.html.push("<a");
        self.html.push_attribute("href", &address);
        self.push_style(&Own::default(), "color:#2563eb", "");
        self.html.push(">");
        self.html.push_value(&address);
        self.html.push("</a>");
    }
}

fn style_of_note<'p>(tag: &Tag<'p>) -> &'p str {
    tag.value("style").unwrap_or_default()
}

/// What the note says for an embed, or the name of the file without its folders.
fn name_of<'p>(tag: &Tag<'p>) -> &'p str {
    let link = tag.value("src").unwrap_or_default();
    let file = link.split('#').next().unwrap_or_default();
    // Without a text of its own it is the link, with ` > ` for each `#`.
    let is_own = |text: &&str| !text.is_empty() && text.split(" &gt; ").next() != Some(file);
    let text = tag.value("alt").filter(is_own);
    text.unwrap_or_else(|| last(file))
}

fn last(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// With all that is in it: what the page does not show, and what only the app can use.
///
/// These are all of the elements in `open.rs` whose text no browser shows. That of a `meter`, a `progress` or an `rp` is for browsers that do not know them, and a
/// `title` belongs in the head. That of `audio` and `video` is left out too, but they can have an address.
fn is_left_out(tag: &Tag) -> bool {
    let is_hidden = |name| tag.value(name).is_some();
    let is_ours = |class| tag.has_class(class);
    matches!(tag.name, "svg" | "meter" | "progress" | "rp" | "title")
        // Without them, nothing of it is on the page.
        || tag.name == "audio" && !is_hidden("controls")
        || ["hidden", "popover"].into_iter().any(is_hidden)
        || ["copy-code-button", "frontmatter"].into_iter().any(is_ours)
}

fn kept(name: &str) -> Option<(&'static str, &'static str)> {
    let at = KEPT.binary_search_by(|(it, _)| (*it).cmp(name)).ok()?;
    KEPT.get(at).copied()
}

/// Of a kind of callout: of its title and border, and behind its text.
fn colours_of(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "abstract" | "summary" | "tldr" | "info" | "todo" => ("#0e7490", "#ecfeff"),
        "tip" | "hint" | "important" => ("#0f766e", "#f0fdfa"),
        "success" | "check" | "done" => ("#15803d", "#f0fdf4"),
        "question" | "help" | "faq" | "warning" | "caution" | "attention" => ("#b45309", "#fffbeb"),
        "failure" | "fail" | "missing" | "danger" | "error" | "bug" => ("#b91c1c", "#fef2f2"),
        "example" => ("#6d28d9", "#f5f3ff"),
        "quote" | "cite" => ("#57606a", "#f6f8fa"),
        _ => ("#1d4ed8", "#eff6ff"),
    }
}

/// Whether a link of a copy can lead there. Nothing on the computer of whoever opens it, such as the daemon of Notesmith. It can be in their network, as
/// nothing goes there until they click on it.
fn link(address: &str) -> bool {
    let has = |start: &str| after(address, start).is_some_and(|rest| !rest.is_empty());
    reach(address) >= Some(Reach::Near) || ["mailto:", "tel:", "sms:"].into_iter().any(has)
}

/// Whether a picture of a copy can be there. It loads by itself, so not in the network of whoever opens it either.
fn is_of_web(address: &str) -> bool {
    reach(address) == Some(Reach::Far)
}

/// Nothing if it is none of the web.
fn reach(address: &str) -> Option<Reach> {
    let rest = after(address, "https://").or_else(|| after(address, "http://"));
    rest.map(reach_of)
}

/// What is behind this start, in whatever case that is.
pub(super) fn after<'a>(address: &'a str, start: &str) -> Option<&'a str> {
    let (begin, rest) = address.split_at_checked(start.len())?;
    begin.eq_ignore_ascii_case(start).then_some(rest)
}

/// What a value of the page says. It has no other references than these.
fn meaning(value: &str) -> Cow<'_, str> {
    if !value.contains('&') {
        return Cow::Borrowed(value);
    }
    let value = value.replace("&lt;", "<").replace("&gt;", ">");
    let value = value.replace("&quot;", "\"").replace("&nbsp;", "\u{a0}");
    Cow::Owned(value.replace("&amp;", "&"))
}

enum Piece<'p> {
    /// Escaped, as it is on the page.
    Text(&'p str),
    Tag(Tag<'p>),
}

pub(super) struct Tag<'p> {
    pub(super) name: &'p str,
    is_end: bool,
    /// Behind the name.
    attributes: &'p str,
}

impl<'p> Tag<'p> {
    /// `text` is what is between `<` and `>`.
    fn new(text: &'p str) -> Self {
        let (is_end, text) = match text.strip_prefix('/') {
            Some(text) => (true, text),
            None => (false, text),
        };
        let end = text.find([' ', '\n', '/']).unwrap_or(text.len());
        let (name, attributes) = text.split_at_checked(end).unwrap_or((text, ""));
        Self {
            name,
            is_end,
            attributes,
        }
    }

    /// Their names and values, as they are on the page. One without a value has an empty one.
    fn attributes(&self) -> impl Iterator<Item = (&'p str, &'p str)> + use<'p> {
        let mut rest = self.attributes;
        std::iter::from_fn(move || {
            rest = rest.trim_start_matches([' ', '\n']);
            let end = rest.find([' ', '\n', '=']).unwrap_or(rest.len());
            let (name, behind) = rest.split_at_checked(end)?;
            if name.is_empty() {
                return None;
            }
            let (value, behind) = match behind.strip_prefix("=\"") {
                Some(behind) => behind.split_once('"')?,
                None => ("", behind),
            };
            rest = behind;
            Some((name, value))
        })
    }

    pub(super) fn value(&self, name: &str) -> Option<&'p str> {
        self.attributes()
            .find_map(|(it, value)| (it == name).then_some(value))
    }

    /// Some classes are only of the writer, see `CLASSES` in `clean.rs`. **A note can have all others too**, and then they mean no more than
    /// the styles that the page has for them.
    pub(super) fn has_class(&self, class: &str) -> bool {
        let classes = self.value("class").unwrap_or_default();
        classes.split_ascii_whitespace().any(|it| it == class)
    }

    /// The number of the part that belongs here.
    fn part(&self) -> Option<usize> {
        let (_, number) = self.value("data-ns-part")?.split_once(' ')?;
        number.parse().ok()
    }

    /// Whether it is written in this very text.
    fn is_in(&self, text: &str) -> bool {
        let start = place_of(text);
        (start..start + text.len()).contains(&place_of(self.name))
    }

    pub(super) fn is_embedded_note(&self) -> bool {
        self.name == "span" && self.has_class("internal-embed") && self.has_class("markdown-embed")
    }
}

/// Of a text that is left of the page, in order.
struct Pieces<'p>(&'p str);

impl<'p> Iterator for Pieces<'p> {
    type Item = Piece<'p>;

    fn next(&mut self) -> Option<Piece<'p>> {
        if self.0.is_empty() {
            return None;
        }
        let Some(inside) = self.0.strip_prefix('<') else {
            let (text, rest) = self
                .0
                .split_at_checked(self.0.find('<').unwrap_or(self.0.len()))?;
            self.0 = rest;
            return Some(Piece::Text(text));
        };
        // No value has one in it, as all are escaped.
        let (inside, rest) = inside.split_once('>')?;
        self.0 = rest;
        Some(Piece::Tag(Tag::new(inside)))
    }
}
