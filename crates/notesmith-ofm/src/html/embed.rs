//! Files of the vault that a page shows in place: pictures, sounds, films, and a card for others.
//!
//! The rules are those of the captures in `links/embed-…`. An embedded note is still text, see #318.

use super::{Writer, size};
use crate::wikilink::{self, Wikilink};
use crate::{Kind, NodeId};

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

/// All of `embed-images`, `embed-audio` and `embed-video`, and those that Obsidian's help names too. In any case, by
/// `link-case/picture`.
const ENDINGS: [(Shown, &[&str]); 6] = [
    (Shown::Note, &["md"]),
    (
        Shown::Picture,
        &["avif", "bmp", "gif", "jpeg", "jpg", "png", "svg", "webp"],
    ),
    (Shown::Sound, &["3gp", "flac", "m4a", "mp3", "ogg", "wav"]),
    (Shown::Film, &["mkv", "mov", "mp4", "ogv", "webm"]),
    (Shown::Pdf, &["pdf"]),
    (Shown::Canvas, &["canvas"]),
];

impl Shown {
    fn of(file: &str) -> Self {
        let (_, ending) = parts(file);
        let is_one = |endings: &[&str]| endings.iter().any(|it| it.eq_ignore_ascii_case(ending));
        let found = ENDINGS.iter().find(|(_, endings)| is_one(endings));
        found.map_or(Self::Card, |(shown, _)| *shown)
    }
}

/// The name of a file without the end that says what it is, and that. It is empty if there is none.
fn parts(path: &str) -> (&str, &str) {
    let name = name(path);
    name.rsplit_once('.').unwrap_or((name, ""))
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
    /// The width and the height. Empty if there is none.
    size: [&'t str; 2],
}

impl<'t> Embed<'t> {
    /// `alias` is the text that the note gives, with the size. If there is only a size, the text is the link as it is, by
    /// `picture-markdown-width-only`. It does not get the ` > ` that it has without a size, by the page of
    /// `![[three.pdf#height=300|400x300]]` that the README of `notesmith-parity` has.
    fn with_alias(link: &'t str, alias: &'t str) -> Self {
        let (text, size) = size(alias);
        let is_only_size = text.is_empty() && !alias.is_empty();
        Self {
            link,
            alt: Some(if is_only_size { link } else { text }),
            size,
        }
    }

    fn plain(link: &'t str, alt: Option<&'t str>) -> Self {
        Self {
            link,
            alt,
            size: [""; 2],
        }
    }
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
        let embed = if link.hidden.is_some() {
            Embed::with_alias(&link.link, &link.shown)
        } else {
            Embed::plain(&link.link, Some(&link.shown))
        };
        self.file(id, &embed);
    }

    /// `![alt](address)`, if the address is in the vault. Its title is lost, by `embed-images/picture-markdown-title`.
    pub(super) fn embed_by_address(&mut self, id: NodeId, address: &str) {
        let alias = self.part(id, Kind::Alt);
        let embed = match &alias {
            Some(alias) => Embed::with_alias(address, alias),
            // commonmark/images/bea6f60d2c
            None => Embed::plain(address, None),
        };
        self.file(id, &embed);
    }

    fn file(&mut self, id: NodeId, embed: &Embed) {
        let link = wikilink::path(embed.link);
        let Some(file) = self.resolver.file(self.path, link) else {
            self.missing(embed, link);
            return self.close_inline("</span>");
        };
        match Shown::of(&file) {
            Shown::Note => {
                let text = self.note.source(id);
                return self.texts(text);
            }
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
                self.open_embed("canvas-embed inline-embed is-loaded", embed);
                self.html.push(r#"<div class="embed-title">"#);
                self.push_name(CANVAS, parts(&file).0);
            }
            Shown::Card => {
                self.open_embed("file-embed mod-generic is-loaded", embed);
                self.html.push(r#"<div class="file-embed-title">"#);
                self.push_name(FILE, name(&file));
            }
        }
        self.close_inline("</span>");
    }

    fn missing(&mut self, embed: &Embed, link: &str) {
        // As with a link, one without an end is a note: embed-missing/note, pdf, markdown-note. That any other end is that of
        // a file is a guess.
        let (_, ending) = parts(link);
        let is_note = ending.is_empty() || ending.eq_ignore_ascii_case("md");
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
        self.html.push(r#"<span class="internal-embed "#);
        self.html.push(classes);
        self.html.push("\"");
        self.html.push_attribute("src", embed.link);
        self.push_text_and_size(embed.alt, embed.size);
        self.html.push(">");
    }

    fn push_text_and_size(&mut self, alt: Option<&str>, [width, height]: [&str; 2]) {
        if let Some(alt) = alt {
            self.html.push_attribute("alt", alt);
        }
        for (name, value) in [("width", width), ("height", height)] {
            if !value.is_empty() {
                self.html.push_attribute(name, value);
            }
        }
    }

    fn push_name(&mut self, icon: (&str, &str), name: &str) {
        self.html.push(r#"<span class="file-embed-icon">"#);
        self.push_icon(icon);
        self.html.push("</span> ");
        self.html.push_text(name);
        self.html.push("</div>");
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
