//! Files of the vault that a page shows in place: notes, pictures, sounds, films, and a card for others.
//!
//! The rules are those of the captures in `links/embed-…`.

use super::parts::Parts;
use super::{Context, Writer, is_alone, is_from_right, size};
use crate::clean::{self, Reader};
use crate::footnote::Footnotes;
use crate::part::Part;
use crate::source::{Steps, offset};
use crate::wikilink::{self, Wikilink};
use crate::{BUDGET, Budget, Document, Kind, NodeId, Refusal, Resolver, parse_within};
use std::borrow::Cow;

/// How many notes can be embedded in one another, by `embed-cycles/chain-of-twelve`. It is the only thing that ends notes that embed
/// themselves, as in Obsidian.
const DEEPEST_NOTE: usize = 5;

/// What all embedded notes of a page can take, in bytes to look at. So much is some three seconds at most, by `examples/vault.rs`. A real note
/// takes some 50 times its length, so it is enough for about 20 MiB of them.
const MOST_WORK: u64 = 1 << 30;

/// What a node takes until it is on the page, and what each byte of the page does.
const PER_NODE: u64 = 64;
const PER_BYTE: u64 = 2;
/// What each byte of a note takes that has HTML, or is in one that has, before [`clean`](crate::clean::clean) has read it.
const PER_BYTE_OF_HTML: u64 = 64;

/// What it takes to ask for a note, at least.
const TO_ASK: u64 = 1 << 10;

/// How long the notes can be together that are embedded in one another.
const MOST_BYTES: usize = 1 << 26;

/// What is left for embedded notes. All notes of a page share it.
#[derive(Clone, Copy)]
pub(super) struct Embeds<'a> {
    /// Those of the note that the page is of. The text is the one that is shown, which the resolver may not have.
    path: &'a str,
    text: &'a str,
    /// The page can be so long with one. If one did not fit, there is none after it.
    most_html: usize,
    /// In bytes to look at.
    work: u64,
    /// How many there were. Each has its own ids of footnotes, which count on from those of the page.
    count: u64,
    footnotes: u64,
    /// In how many this one is, and what is left for those in it.
    depth: usize,
    bytes: usize,
    nodes: usize,
}

impl<'a> Embeds<'a> {
    pub(super) fn new(path: &'a str, text: &'a str, footnotes: u64, most_html: usize) -> Self {
        Self {
            path,
            text,
            most_html: most_html / 2,
            work: MOST_WORK,
            count: 0,
            footnotes,
            depth: 0,
            bytes: MOST_BYTES,
            nodes: BUDGET.nodes,
        }
    }

    /// Fails if so much is not left. Then nothing is, because what was tried has been done.
    fn take(&mut self, work: u64) -> Result<(), Refusal> {
        let left = self.work.checked_sub(work);
        self.work = left.unwrap_or_default();
        left.map(|_| ()).ok_or(Refusal::TooMuchWork)
    }

    /// Reads a text of this length within what is left.
    fn parse<'s>(
        &mut self,
        bytes: usize,
        parse: impl FnOnce(Budget, &mut Steps) -> Result<Document<'s>, Refusal>,
    ) -> Result<Document<'s>, Refusal> {
        let most = BUDGET.steps + BUDGET.steps_per_byte * bytes as u64;
        let budget = Budget {
            nodes: self.nodes,
            steps: most.min(self.work),
            steps_per_byte: 0,
            ..BUDGET
        };
        let mut steps = Steps::default();
        let note = parse(budget, &mut steps);
        self.take(steps.count())?;
        let note = note?;
        self.take(PER_NODE * note.len() as u64)?;
        Ok(note)
    }

    pub(super) fn is_embedded(&self) -> bool {
        self.depth > 0
    }

    /// Another number for each, and one that does not look like that of the page. Based on SplitMix64 by Sebastiano Vigna, which is
    /// in the public domain.
    fn ending(&self) -> u64 {
        let mut it = self
            .footnotes
            .wrapping_add(self.count.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        it = (it ^ (it >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        it = (it ^ (it >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        it ^ (it >> 31)
    }
}

/// Lucide's, see `THIRD-PARTY.md`.
const FILE: (&str, &str) = (
    "file",
    concat!(
        r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12"#,
        r#"a2 2 0 0 1-2 2z"></path><path d="M14 2v5a1 1 0 0 0 1 1h5"></path>"#
    ),
);
const CANVAS: (&str, &str) = (
    "layout-dashboard",
    concat!(
        r#"<rect x="3" y="3" width="7" height="9" rx="1"></rect><rect x="14" y="3" width="7" height="5" rx="1"></rect>"#,
        r#"<rect x="14" y="12" width="7" height="9" rx="1"></rect><rect x="3" y="16" width="7" height="5" rx="1"></rect>"#
    ),
);

/// How a page shows a file, by the end of its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Note,
    Picture,
    Sound,
    Film,
    Pdf,
    Canvas,
    /// With its name only. Also a base (`.base`), for which Obsidian has a table that a program fills.
    Card,
}

/// All of `embed-images`, `embed-audio` and `embed-video`, those that Obsidian's help names too, and `oga`. In any case, by
/// `link-case/picture`. `m4v`, `ico` and `apng` have a card, by trial captures.
///
/// With the type of the content. It is empty for what a page does not load from an address.
const ENDINGS: [(&str, Shown, &str); 24] = [
    ("md", Shown::Note, ""),
    ("avif", Shown::Picture, "image/avif"),
    ("bmp", Shown::Picture, "image/bmp"),
    ("gif", Shown::Picture, "image/gif"),
    ("jpeg", Shown::Picture, "image/jpeg"),
    ("jpg", Shown::Picture, "image/jpeg"),
    ("png", Shown::Picture, "image/png"),
    ("svg", Shown::Picture, "image/svg+xml"),
    ("webp", Shown::Picture, "image/webp"),
    ("3gp", Shown::Sound, "audio/3gpp"),
    ("flac", Shown::Sound, "audio/flac"),
    ("m4a", Shown::Sound, "audio/mp4"),
    ("mp3", Shown::Sound, "audio/mpeg"),
    ("oga", Shown::Sound, "audio/ogg"),
    ("ogg", Shown::Sound, "audio/ogg"),
    ("opus", Shown::Sound, "audio/ogg"),
    ("wav", Shown::Sound, "audio/wav"),
    ("mkv", Shown::Film, "video/x-matroska"),
    ("mov", Shown::Film, "video/quicktime"),
    ("mp4", Shown::Film, "video/mp4"),
    ("ogv", Shown::Film, "video/ogg"),
    ("webm", Shown::Film, "video/webm"),
    ("pdf", Shown::Pdf, ""),
    ("canvas", Shown::Canvas, ""),
];

/// The type of a file that a page shows as a picture, a sound or a film, by the end of its name. None for all others.
/// So whoever answers for [`Resolver::address`](crate::Resolver::address) can send just what a page asks for.
pub fn media_type(file: &str) -> Option<&'static str> {
    let (_, _, media_type) = ending(file)?;
    (!media_type.is_empty()).then_some(media_type)
}

fn ending(file: &str) -> Option<&'static (&'static str, Shown, &'static str)> {
    let (_, ending) = parts(file);
    ENDINGS
        .iter()
        .find(|(it, ..)| it.eq_ignore_ascii_case(ending))
}

impl Shown {
    fn of(file: &str) -> Self {
        ending(file).map_or(Self::Card, |(_, shown, _)| *shown)
    }
}

/// The name of a file without the end that says what it is, and that. It is empty if there is none, as in `.png`, by a
/// capture that is not in the corpus yet.
fn parts(path: &str) -> (&str, &str) {
    let name = name(path);
    let parts = name.rsplit_once('.').filter(|(name, _)| !name.is_empty());
    parts.unwrap_or((name, ""))
}

fn name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// What the note says about an embed.
struct Embed<'t> {
    /// With a heading or a block.
    link: &'t str,
    /// None is not even an attribute.
    alt: Option<&'t str>,
    /// The width and the height.
    size: Option<[f64; 2]>,
    /// Not one with an address.
    is_link: bool,
    /// The direction of the text that a link in its place would show. An embed with an address has none.
    is_from_right: Option<bool>,
}

impl<'t> Embed<'t> {
    /// `shown` is the text of the embed, with the size. That can be the link itself, as in `![[30]]`. If there is only a size, the text is the link as it is, by
    /// `picture-markdown-width-only`. It does not get the ` > ` that it has without a size, by the page of
    /// `![[three.pdf#height=300|400x300]]` that the README of `notesmith-parity` has.
    fn new(link: &'t str, shown: &'t str) -> Self {
        let (text, size) = size(shown);
        let text = text.trim();
        let is_only_size = text.is_empty() && size.is_some();
        Self {
            link,
            alt: Some(if is_only_size { link } else { text }),
            size,
            is_link: false,
            is_from_right: None,
        }
    }
}

/// Where the content of an embedded note starts, on the page and in what is known of that. If it is nothing but a table, also where
/// its direction is.
struct Place {
    start: usize,
    direction: Option<usize>,
    directions: usize,
    notes: usize,
    embedded: usize,
    /// The content is a part of its own, with this number.
    part: Option<usize>,
}

/// The resolver can have the note that the page is of in another form of Unicode.
#[inline(never)]
fn text_of<'t>(
    file: &str,
    embeds: &Embeds<'t>,
    resolver: &'t dyn Resolver,
) -> Result<Cow<'t, str>, Refusal> {
    let text = if wikilink::normal(file)? == wikilink::normal(embeds.path)? {
        Some(Cow::Borrowed(embeds.text))
    } else {
        resolver.text(file, embeds.bytes)
    };
    let text = text.filter(|text| text.len() <= embeds.bytes);
    text.ok_or(Refusal::TooManyBytes)
}

impl Writer<'_> {
    /// `![[link|alias]]`
    pub(super) fn embed(&mut self, id: NodeId) {
        let link = match Wikilink::of(self.note, id) {
            Ok(link) => link,
            Err(refusal) => {
                self.html.refusal = Some(refusal);
                return;
            }
        };
        let mut embed = Embed::new(&link.link, &link.shown);
        embed.is_link = true;
        embed.is_from_right = is_from_right(&link.shown);
        if self.table.is_alone {
            self.embed_in_cell(&link.shown, |writer| writer.file(&embed));
        } else {
            self.file(&embed);
        }
    }

    /// `![alt](address)`, if the address is in the vault. Its title is lost, by `embed-images/picture-markdown-title`.
    pub(super) fn embed_by_address(&mut self, id: NodeId, address: &str) {
        let alias = self.part(id, Kind::Alt);
        let embed = match &alias {
            Some(alias) => Embed::new(address, alias),
            // commonmark/images/bea6f60d2c
            None => Embed {
                link: address,
                alt: None,
                size: None,
                is_link: false,
                is_from_right: None,
            },
        };
        if self.table.is_alone {
            self.embed_in_cell("", |writer| writer.file(&embed));
        } else {
            self.file(&embed);
        }
    }

    fn file(&mut self, embed: &Embed) {
        let link = wikilink::path(embed.link);
        let Some(file) = self.resolver.file(self.path, link) else {
            self.missing(embed, link);
            return self.close_inline("</span>");
        };
        // What the innermost note embeds is a card, also a picture.
        let is_too_deep = self.embeds.depth >= DEEPEST_NOTE;
        let shown = if is_too_deep {
            Shown::Card
        } else {
            Shown::of(&file)
        };
        match shown {
            Shown::Note if self.embedded_note(embed, &file) => {}
            Shown::Picture => {
                self.open_embed("media-embed image-embed is-loaded", embed);
                self.html.push("<img");
                // An empty text is one of the embed, but not of the picture: embed-images/pipe-only.
                let alt = embed.alt.filter(|alt| !alt.is_empty());
                self.push_text_and_size(alt, embed.size);
                self.push_file_address(&file, "");
                self.html.push(">");
            }
            Shown::Sound => {
                self.open_embed("media-embed audio-embed is-loaded", embed);
                self.html
                    .push(r#"<audio controls="" controlslist="nodownload""#);
                self.push_file_address(&file, "");
                self.html.push("></audio>");
            }
            Shown::Film => {
                self.open_embed("media-embed video-embed is-loaded", embed);
                self.html.push(r#"<video controls="" preload="metadata""#);
                // Of the first picture, also if the link names a time: embed-video/from-a-second.
                self.push_file_address(&file, "#t=0.001");
                self.html.push(r#" style=""></video>"#);
            }
            // Whoever shows it puts the viewer in there.
            Shown::Pdf => self.open_embed("pdf-embed is-loaded", embed),
            Shown::Canvas => {
                self.start_embed("canvas-embed inline-embed is-loaded", embed);
                self.card(&file, "embed-title", CANVAS, parts(&file).0);
            }
            Shown::Card | Shown::Note => {
                self.start_embed("file-embed mod-generic is-loaded", embed);
                self.card(&file, "file-embed-title", FILE, name(&file));
            }
        }
        self.close_inline("</span>");
    }

    /// Whether it is on the page now. If not, the page is as it was, and nothing is wrong with it.
    fn embedded_note(&mut self, embed: &Embed, file: &str) -> bool {
        let (length, directions, most) = (
            self.html.text.len(),
            self.html.directions.len(),
            self.html.most,
        );
        let (notes, embedded) = (self.html.notes.len(), self.html.embedded.len());
        let marks = (self.html.marks.len(), self.html.length_of_marks);
        let whole = self.html.length();
        let before = self.parts.as_ref().map(Parts::state).unwrap_or_default();
        let others = |writer: &Self| writer.parts.as_ref().map_or(0, |it| it.others);
        self.html.most = most.min(self.embeds.most_html.saturating_sub(before.others));
        let written = self.write_note(embed, file);
        let written = self.html.refusal.take().map_or(written, Err);
        let bytes = (others(self) + self.html.length()).saturating_sub(before.others + whole);
        let paid = self.embeds.take(PER_BYTE * bytes as u64);
        let written = written.and(paid);
        if let Some(parts) = self.parts.as_mut().filter(|_| written.is_err()) {
            if let Some(page) = parts.back_to(before) {
                self.html = page;
            }
        }
        // What went into parts is not there for the page any more.
        self.html.most = most.saturating_sub(others(self) - before.others);
        match written {
            Ok(()) => true,
            // That can be another one the next time, so it is not hidden.
            Err(Refusal::OutOfMemory) => {
                self.html.refusal = Some(Refusal::OutOfMemory);
                true
            }
            Err(refusal) => {
                self.html.text.truncate(length);
                self.html.directions.truncate(directions);
                self.html.notes.truncate(notes);
                self.html.embedded.truncate(embedded);
                self.html.truncate_marks(marks.0, marks.1);
                if refusal == Refusal::TooMuchHtml {
                    // Or it is tried for each that comes, and fails near the end.
                    self.embeds.most_html = before.others + whole;
                }
                false
            }
        }
    }

    /// Calls itself for the notes in this one, but not more than [`DEEPEST_NOTE`] times, see [`Writer::file`]. So what is needed only
    /// before or after the writer of the note is in functions of its own, which must not be a part of this one: all that is here is on the
    /// stack five times.
    fn write_note(&mut self, embed: &Embed, file: &str) -> Result<(), Refusal> {
        let mut embeds = self.embeds;
        if embeds.work == 0 {
            return Err(Refusal::TooMuchWork);
        }
        if self.html.length() >= self.html.most {
            return Err(Refusal::TooMuchHtml);
        }
        if self.parts.as_ref().is_some_and(Parts::is_full) {
            return Err(Refusal::TooMuchHtml);
        }
        self.embeds.take(TO_ASK)?;
        let text = text_of(file, &embeds, self.resolver)?;
        let part = embed.link.split_once('#').map(|(_, part)| part);
        let note = self.embedded(&text, part)?;
        embeds = self.embeds;
        embeds.count += 1;
        embeds.depth += 1;
        embeds.bytes -= text.len();
        embeds.nodes = embeds.nodes.saturating_sub(note.len());
        let footnotes = Footnotes::of(&note)?;
        // By `embed-blocks/table`, and by a trial capture not with a footnote.
        let is_table = is_alone(&note) && footnotes.all.is_empty();
        let place = self.open_note(embed, file, &note, is_table)?;
        // Its writer is not on the stack.
        let mut writer = self.writer_of(file, &note, &footnotes, embeds)?;
        for writer in &mut writer {
            writer.write_all();
            self.embeds.work = writer.embeds.work;
            self.embeds.count = writer.embeds.count;
            self.embeds.most_html = writer.embeds.most_html;
            std::mem::swap(&mut self.html, &mut writer.html);
            std::mem::swap(&mut self.parts, &mut writer.parts);
        }
        self.close_note(file, &place)
    }

    /// The one writer for an embedded note, which goes on with the page. The page is in there until it is taken back.
    #[inline(never)]
    fn writer_of<'n>(
        &mut self,
        file: &'n str,
        note: &'n Document<'n>,
        footnotes: &'n Footnotes,
        embeds: Embeds<'n>,
    ) -> Result<Vec<Writer<'n>>, Refusal>
    where
        Self: 'n,
    {
        let mut writer = Vec::new();
        if writer.try_reserve_exact(1).is_err() {
            return Err(Refusal::OutOfMemory);
        }
        let context = Context {
            path: file,
            resolver: self.resolver,
            strict: self.strict,
            ending: embeds.ending(),
            embeds,
            is_in_html: self.is_in_html || self.has_html,
            parts: self.parts.take(),
        };
        let html = std::mem::take(&mut self.html);
        writer.push(Writer::new(note, footnotes, context, html));
        Ok(writer)
    }

    /// All of an embedded note that is before its content.
    #[inline(never)]
    fn open_note(
        &mut self,
        embed: &Embed,
        file: &str,
        note: &Document,
        is_table: bool,
    ) -> Result<Place, Refusal> {
        self.start_embed("markdown-embed inline-embed is-loaded", embed);
        let mut part = None;
        if let Some(parts) = &mut self.parts {
            part = Some(parts.start(&mut self.html, file)?);
        } else {
            self.html.push(">");
        }
        self.html
            .push(r#"<div class="embed-title markdown-embed-title">"#);
        // By `embed-sections/empty` also if the part has no name.
        if !embed.link.contains('#') {
            self.html.push_text(parts(file).0);
        }
        self.html.push(concat!(
            r#"</div><div class="markdown-embed-content">"#,
            r#"<div class="markdown-preview-view markdown-rendered show-indentation-guide"#
        ));
        let first = note.first_child(note.root());
        if first.is_some_and(|first| note.kind(first) == Kind::Frontmatter) {
            self.html.push(" mod-frontmatter mod-ui");
        }
        let direction = self.html.text.len() + r#"" dir=""#.len();
        self.html.push(if is_table {
            r#"" dir="ltr" style="overflow-x: auto;">"#
        } else {
            "\">"
        });
        if let Some(parts) = &mut self.parts {
            self.html.push("</div></div>");
            parts.end_frame(&mut self.html)?;
        }
        Ok(Place {
            start: self.html.text.len(),
            direction: is_table.then_some(direction),
            directions: self.html.directions.len(),
            notes: self.html.notes.len(),
            embedded: self.html.embedded.len(),
            part,
        })
    }

    /// Reads the HTML of an embedded note, and ends it.
    #[inline(never)]
    fn close_note(&mut self, file: &str, place: &Place) -> Result<(), Refusal> {
        // On its own, before anything around it is. So it cannot end or change that, whatever its HTML says.
        if let Some(refusal) = self.html.refusal {
            return Err(refusal);
        }
        if let Some(number) = place.part {
            return self.close_part(file, number, place.direction);
        }
        if self.is_in_html || self.has_html || self.html.notes.len() > place.notes {
            let own =
                self.html
                    .split_off(place.start, place.directions, place.notes, place.embedded);
            self.embeds.take(PER_BYTE_OF_HTML * own.text.len() as u64)?;
            let (cleaned, _) = own.cleaned(
                file,
                self.resolver,
                clean::Place::Embedded,
                Reader::default(),
            )?;
            self.html.push(&cleaned);
            if self.html.embedded.try_reserve(1).is_err() {
                return Err(Refusal::OutOfMemory);
            }
            let content = (offset(place.start), offset(self.html.text.len()));
            self.html.embedded.push(content);
        }
        // By a trial capture of a table with nothing but Hebrew. That the first letter counts is a guess.
        if let Some(direction) = place.direction {
            let table = self.html.text.get(place.start..);
            let direction = direction..direction + "ltr".len();
            if table.and_then(is_from_right) == Some(true)
                && self.html.text.get(direction.clone()) == Some("ltr")
            {
                self.html.text.replace_range(direction, "rtl");
            }
        }
        self.html.push("</div></div>");
        Ok(())
    }

    /// The content is all that is there now. Then the page goes on that was before it.
    fn close_part(
        &mut self,
        file: &str,
        number: usize,
        direction: Option<usize>,
    ) -> Result<(), Refusal> {
        let own = std::mem::take(&mut self.html);
        let html = if own.notes.is_empty() && !own.has_marks {
            own.finish()?
        } else {
            self.embeds.take(PER_BYTE_OF_HTML * own.text.len() as u64)?;
            own.cleaned(file, self.resolver, clean::Place::Part, Reader::default())?
                .0
        };
        if let Some(parts) = &mut self.parts {
            let direction = direction.filter(|_| parts.is_from_right(&html) == Some(true));
            self.html = parts.end(number, html, direction)?;
        }
        Ok(())
    }

    /// The note, or the part of it with this name.
    fn embedded<'s>(&mut self, text: &'s str, part: Option<&str>) -> Result<Document<'s>, Refusal> {
        let parse = |budget, steps: &mut Steps| parse_within(text, budget, steps);
        let note = self.embeds.parse(text.len(), parse)?;
        let Some(name) = part else {
            return Ok(note);
        };
        // It goes over the note, and over its text.
        self.embeds
            .take(PER_NODE * note.len() as u64 + text.len() as u64)?;
        let Some(part) = Part::find(&note, name)? else {
            return Ok(note);
        };
        drop(note);
        let parse = |budget, steps: &mut Steps| part.parse(text, budget, steps);
        self.embeds.parse(text.len(), parse)
    }

    fn missing(&mut self, embed: &Embed, link: &str) {
        // As with a link, one without an end is a note: embed-missing/note, pdf, markdown-note. So is `v1.2 notes`, but not `a.b`. By
        // trial captures any end does so that has more than letters and digits, or only digits.
        let (_, ending) = parts(link);
        let is_made = ["md", "canvas", "base"];
        let is_note = !ending.bytes().all(|it| it.is_ascii_alphanumeric())
            || ending.bytes().all(|it| it.is_ascii_digit())
            || is_made.iter().any(|it| ending.eq_ignore_ascii_case(it));
        self.open_embed(
            if is_note {
                "is-loaded file-embed mod-empty"
            } else {
                "is-loaded file-embed mod-empty-attachment"
            },
            embed,
        );
        self.html.push("\u{201c}");
        self.html.push_text(embed.link);
        self.html.push(if is_note {
            "\u{201d} is not created yet. Click to create."
        } else {
            "\u{201d} could not be found."
        });
    }

    fn open_embed(&mut self, classes: &str, embed: &Embed) {
        self.start_embed(classes, embed);
        self.html.push(">");
    }

    /// Without the end of its tag.
    fn start_embed(&mut self, classes: &str, embed: &Embed) {
        self.html.push("<span ");
        // Only a cell of the note that the embed is in can ask for it, and only if that has HTML.
        if self.has_html || !self.html.notes.is_empty() {
            self.html.has_marks = true;
            self.html
                .push(clean::mark_of_embed(embed.is_link, embed.is_from_right));
        }
        self.html.push(r#"class="internal-embed "#);
        self.html.push(classes);
        self.html.push("\"");
        self.html.push_attribute("src", embed.link);
        self.push_text_and_size(embed.alt, embed.size);
    }

    fn push_text_and_size(&mut self, alt: Option<&str>, size: Option<[f64; 2]>) {
        if let Some(alt) = alt {
            self.html.push_attribute("alt", alt);
        }
        self.html.push_size(size);
    }

    /// The rest of the start tag, and what is in the element. That is a part, as it has a `div`. If there cannot be more parts, it
    /// has none: then it is only text with an icon, and stays where it is.
    fn card(&mut self, file: &str, class: &str, icon: (&str, &str), name: &str) {
        if self.parts.as_ref().is_some_and(Parts::is_full) {
            self.html.push(">");
            return self.push_name(icon, name);
        }
        let Some(before) = self.parts.as_ref().map(Parts::state) else {
            self.html.push(">");
            return self.push_card(class, icon, name);
        };
        let most = self.html.most;
        let started = self.parts.as_mut().map(|it| it.start(&mut self.html, file));
        let mut written = started.map_or(Ok(()), |it| it.map(|_| ()));
        if written.is_ok() {
            self.push_card(class, icon, name);
        }
        let Some(parts) = &mut self.parts else {
            return;
        };
        if written.is_ok() {
            written = parts.end_card(&mut self.html);
        }
        if let Err(refusal) = written {
            if let Some(page) = parts.back_to(before) {
                self.html = page;
            }
            self.html.refusal = Some(refusal);
        }
        self.html.most = most.saturating_sub(parts.others - before.others);
    }

    fn push_card(&mut self, class: &str, icon: (&str, &str), name: &str) {
        self.html.push("<div class=\"");
        self.html.push(class);
        self.html.push("\">");
        self.push_name(icon, name);
        self.html.push("</div>");
    }

    fn push_name(&mut self, icon: (&str, &str), name: &str) {
        self.html.push(r#"<span class="file-embed-icon">"#);
        self.push_icon(icon);
        self.html.push("</span> ");
        self.html.push_text(name);
    }

    /// From where a page loads it, if the caller says so.
    fn push_file_address(&mut self, file: &str, end: &str) {
        if let Some(mut address) = self.resolver.address(file) {
            match wikilink::push(&mut address, end) {
                Ok(()) => self.html.push_attribute("src", &address),
                Err(refusal) => self.html.refusal = Some(refusal),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Files, Resolver, parse, parse_counting};
    use std::cell::RefCell;

    struct Vault {
        files: Files,
        texts: Vec<(&'static str, &'static str)>,
        /// How long each text could be that was asked for.
        most: RefCell<Vec<usize>>,
    }

    impl Resolver for Vault {
        fn file(&self, note: &str, link: &str) -> Option<String> {
            self.files.file(note, link)
        }

        /// Does not care about how long it can be.
        fn text(&self, file: &str, most: usize) -> Option<Cow<'_, str>> {
            self.most.borrow_mut().push(most);
            let text = self.texts.iter().find(|(path, _)| *path == file);
            text.map(|(_, text)| Cow::Borrowed(*text))
        }
    }

    const NOTES: [(&str, &str); 4] = [
        ("b.md", "Some *text* of b.\n"),
        ("c.md", "c ![[b]]\n\n# d\n\ne ^f\n"),
        ("g.md", "![[b]] ![[c#d]] ![[c#^f]]"),
        ("h.md", "Some <i>text</i> of h.\n"),
    ];

    /// The page, what is left of the work, and how long each text could be.
    fn write_with(source: &str, change: impl Fn(&mut Embeds)) -> (String, u64, Vec<usize>) {
        write_with_parts(source, change, None)
    }

    fn write_with_parts(
        source: &str,
        change: impl Fn(&mut Embeds),
        parts: Option<Parts>,
    ) -> (String, u64, Vec<usize>) {
        let vault = Vault {
            files: Files::new(NOTES.map(|(path, _)| path)),
            texts: NOTES.to_vec(),
            most: RefCell::default(),
        };
        let note = parse(source).unwrap();
        let footnotes = Footnotes::of(&note).unwrap();
        let mut embeds = Embeds::new("a.md", source, 0, 1 << 20);
        change(&mut embeds);
        let context = Context {
            path: "a.md",
            resolver: &vault,
            strict: false,
            ending: 0,
            embeds,
            is_in_html: false,
            parts,
        };
        let html = crate::html::Html::new(source.len(), 1 << 20);
        let mut writer = Writer::new(&note, &footnotes, context, html);
        writer.write_all();
        let work = writer.embeds.work;
        (writer.html.finish().unwrap(), work, vault.most.take())
    }

    fn notes(page: &str) -> usize {
        page.matches("markdown-embed-content").count()
    }

    /// To ask for a note, to read it, and to write it.
    fn work(text: &str, embed: &str) -> u64 {
        let (note, steps) = parse_counting(text).unwrap();
        let (page, ..) = write_with(embed, |_| {});
        // The last tag is written after the note is counted.
        let bytes = page.len() - "<p dir=\"auto\"></span></p>".len();
        TO_ASK + steps + PER_NODE * note.len() as u64 + PER_BYTE * bytes as u64
    }

    #[test]
    fn all_notes_of_a_page_share_its_work() {
        let used = |source: &str| MOST_WORK - write_with(source, |_| {}).1;
        let (of_b, of_c) = (work(NOTES[0].1, "![[b]]"), work(NOTES[1].1, "![[c]]"));
        assert_eq!(used("![[b]]"), of_b);
        assert_eq!(used("![[b]] ![[b]]"), 2 * of_b);
        // What is in another one counts for both.
        assert_eq!(used("![[c]]"), of_b + of_c);
        assert_eq!(used("![[c]] ![[b]]"), 2 * of_b + of_c);
        // To find a part takes more, and then it is read once more.
        assert!(used("![[c#d]]") > TO_ASK + 2 * PER_NODE * 5);
    }

    /// But for the mark on the element, and the names of the files.
    #[test]
    fn parts_take_the_same_work() {
        for source in [
            "![[b]]",
            "![[c]]",
            "![[g]] ![[b]]",
            "![[h]]",
            "![[h]] ![[h]]",
        ] {
            let parts = Parts::new("a.md", 1).unwrap();
            let (page, left, _) = write_with(source, |_| {});
            let of_parts = left - write_with_parts(source, |_| {}, Some(parts)).1;
            // Those in others count for each that they are in.
            let most = PER_BYTE * 50 * 2 * notes(&page) as u64;
            assert!((1..=most).contains(&of_parts), "{source}: {of_parts}");
        }
    }

    #[test]
    fn a_page_goes_on_without_notes_when_the_work_is_done() {
        let of_b = work(NOTES[0].1, "![[b]]");
        let source = "![[b]] ![[b]] ![[b]] end";
        let notes = |most| {
            let (page, left, _) = write_with(source, |it| it.work = most);
            assert!(page.ends_with(" end</p>"), "{page}");
            assert_eq!(notes(&page) + page.matches("mod-generic").count(), 3);
            (notes(&page), left)
        };
        assert_eq!(notes(3 * of_b), (3, 0));
        assert_eq!(notes(2 * of_b), (2, 0));
        // One that needs more than there is left is not shown, by however little it is.
        assert_eq!(notes(3 * of_b - 1), (2, 0));
        assert_eq!(notes(of_b), (1, 0));
        for less in 1..=of_b {
            assert_eq!(notes(of_b - less), (0, 0), "{less}");
        }
        // Nor is one that is around it.
        let of_c = of_b + work(NOTES[1].1, "![[c]]");
        let count = |most| self::notes(&write_with("![[c]]", |it| it.work = most).0);
        assert_eq!([count(of_c), count(of_c - 1)], [2, 0]);
        let of_part = MOST_WORK - write_with("![[c#d]]", |_| {}).1;
        let count = |most| self::notes(&write_with("![[c#d]]", |it| it.work = most).0);
        assert_eq!([count(of_part), count(of_part - 1)], [1, 0]);
        assert_eq!(notes(TO_ASK + 1), (0, 0));
        assert_eq!(notes(0), (0, 0));
    }

    #[test]
    fn notes_in_one_another_share_their_size() {
        let (b, g) = (NOTES[0].1.len(), NOTES[2].1.len());
        let of = |change: &dyn Fn(&mut Embeds)| {
            let (page, _, most) = write_with("![[g]] ![[b]]", change);
            (notes(&page), most)
        };
        // Those beside one another do not.
        let most = vec![100, 100 - g, 100 - g, 100 - g, 100];
        assert_eq!(of(&|it| it.bytes = 100), (5, most));
        // Whatever the resolver gives, a note that is too long is not shown.
        assert_eq!(of(&|it| it.bytes = g + b).0, 3);
        assert_eq!(of(&|it| it.bytes = g).0, 2);
        assert_eq!(of(&|it| it.bytes = b).0, 1);
        let nodes = |text: &str| parse(text).unwrap().len();
        let (b, c, g) = (nodes(NOTES[0].1), nodes(NOTES[1].1), nodes(NOTES[2].1));
        assert!(b < c && c < g + b, "{b} {c} {g}");
        assert_eq!(of(&|it| it.nodes = g + c).0, 5);
        assert_eq!(of(&|it| it.nodes = g + b).0, 3);
        assert_eq!(of(&|it| it.nodes = g).0, 2);
    }
}
