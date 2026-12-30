//! Finds the viewers that Obsidian makes for embedded PDFs and takes out what is in them.
//!
//! This works on the text of a page, not on its tree. An embed is usually in a paragraph, and
//! a paragraph cannot hold the viewer's `div`s: parsing the page again puts them, and the
//! rest of the paragraph, behind it. Chromium wrote the text from the tree that Obsidian had,
//! so every element has its end tag there and attributes are in double quotes. Wherever
//! something does not look like that, nothing is taken out, and the page cannot match.

use crate::rules::{Counts, PDF};
use std::ops::Range;

/// Empty every viewer. The embed itself stays, without the height that the viewer gave it.
pub fn empty_viewers(html: &str, counts: &mut Counts) -> String {
    let mut result = String::with_capacity(html.len());
    let mut copied = 0;
    let mut at = 0;
    while let Some(tag) = next_tag(html, at) {
        at = tag.next;
        if !tag.is_embed() {
            continue;
        }
        let Some(viewer) = viewer(html, &tag) else {
            continue;
        };
        counts.add(&PDF, 1);
        result.push_str(&html[copied..tag.text.start]);
        result.push_str(&without_height(&tag, viewer.shows_file));
        copied = viewer.end;
        at = viewer.end;
    }
    result.push_str(&html[copied..]);
    result
}

struct Viewer {
    /// Where the end tag of the embed starts.
    end: usize,
    /// Not so for a file that is broken or wants a password.
    shows_file: bool,
}

/// Where the search field and the field with the page number are, from the embed inwards.
const SEARCH: [&str; 5] = [
    "pdf-container",
    "pdf-content-container",
    "pdf-findbar",
    "pdf-search-wrapper",
    "search-input-container",
];
const PAGE: [&str; 2] = ["pdf-toolbar", "pdf-toolbar-left"];

/// What is in the embed, if that is a viewer and nothing else.
fn viewer(html: &str, embed: &Tag) -> Option<Viewer> {
    let mut parts = Vec::new();
    let mut open: Vec<Tag> = Vec::new();
    let mut at = embed.text.end;
    let mut pages = None;
    let mut is_obsidians = false;
    let end = loop {
        let tag = next_tag(html, at)?;
        if open.is_empty() && at != tag.text.start {
            return None; // text or a comment beside the parts
        }
        at = tag.next;
        if tag.is_end {
            match open.pop() {
                Some(start) if start.name == tag.name => continue,
                None if embed.name == tag.name => break tag.text.start,
                _ => return None,
            }
        }
        // No viewer has an embed in it. HTML in a note can have one, and then the viewer of
        // the inner embed says nothing about the outer one. Because of this, no part of a
        // page is searched more than twice, however deep the embeds are.
        if tag.has_class("internal-embed") {
            return None;
        }
        if open.is_empty() {
            if tag.name != "div" {
                return None;
            }
            parts.push(tag.attribute("class")?);
        }
        if tag.name == "input" {
            let is_in = |path: &[&str]| {
                open.len() == path.len()
                    && open
                        .iter()
                        .zip(path)
                        .all(|(tag, class)| tag.has_class(class))
            };
            // Obsidian removes this attribute from HTML in a note, so not even a copy of a
            // whole viewer has it.
            is_obsidians |= tag.attribute("autocorrect") == Some("off") && is_in(&SEARCH);
            if tag.has_class("pdf-page-input") && is_in(&PAGE) {
                pages = tag.attribute("max");
            }
        }
        if !tag.is_void() {
            open.push(tag);
        }
    };
    // The canvas is there for most files that can be shown, but not for all.
    let is_whole = matches!(
        parts[..],
        ["pdf-toolbar", "pdf-container"] | ["pdf-toolbar", "pdf-container", "canvasWrapper"]
    );
    let shows_file = pages? != "0";
    (is_obsidians && is_whole).then_some(Viewer { end, shows_file })
}

/// The viewer adds its height to the end of `style`. It follows from the size of the pages
/// and the width of the window, or from `#height=` in `src`. If the file is not shown there are
/// no pages, so any height but that from `src` is from the note.
fn without_height(tag: &Tag, shows_file: bool) -> String {
    let unchanged = || tag.source.to_string();
    let Some((attribute, style)) = tag.find("style") else {
        return unchanged();
    };
    let declarations = style.strip_suffix("px;").and_then(|style| {
        let (before, height) = style.rsplit_once("height: ")?;
        let is_viewers = if shows_file {
            is_number(height)
        } else {
            height_in_src(tag).is_some_and(|wanted| height == wanted.to_string())
        };
        (is_viewers && (before.is_empty() || before.ends_with("; "))).then(|| before.trim_end())
    });
    let Some(declarations) = declarations else {
        return unchanged();
    };
    let (before, after) = (&tag.source[..attribute.start], &tag.source[attribute.end..]);
    if declarations.is_empty() {
        format!("{}{after}", before.trim_end())
    } else {
        format!("{before}style=\"{declarations}\"{after}")
    }
}

/// Digits, perhaps with a fraction, as Chromium writes them.
fn is_number(text: &str) -> bool {
    let is_digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    is_digits(whole) && is_digits(fraction)
}

/// The height of a viewer whose `src` has `#height=`. Obsidian reads the whole number at the
/// start, also in `300.5` and `300px`, and adds 38 for the toolbar.
fn height_in_src(tag: &Tag) -> Option<u32> {
    let (_, options) = tag.attribute("src")?.split_once('#')?;
    let height = options
        .split("&amp;")
        .find_map(|option| option.strip_prefix("height="))?;
    let is_digit = |char: char| char.is_ascii_digit();
    let digits = &height[..height.find(|char| !is_digit(char)).unwrap_or(height.len())];
    digits.parse::<u32>().ok()?.checked_add(38)
}

pub(crate) struct Tag<'a> {
    pub(crate) text: Range<usize>,
    /// Where to look for the next one.
    pub(crate) next: usize,
    source: &'a str,
    pub(crate) name: &'a str,
    pub(crate) is_end: bool,
}

impl<'a> Tag<'a> {
    /// Where the attribute is in the tag, and its value as it is written.
    pub(crate) fn find(&self, wanted: &str) -> Option<(Range<usize>, &'a str)> {
        let mut at = 1 + self.name.len();
        loop {
            let start = at + self.source[at..].find(|char: char| !char.is_ascii_whitespace())?;
            let equals = start + self.source[start..].find("=\"")?;
            let value = equals + 2;
            let end = value + self.source[value..].find('"')?;
            if &self.source[start..equals] == wanted {
                return Some((start..end + 1, &self.source[value..end]));
            }
            at = end + 1;
        }
    }

    pub(crate) fn attribute(&self, name: &str) -> Option<&'a str> {
        self.find(name).map(|(_, value)| value)
    }

    pub(crate) fn has_class(&self, class: &str) -> bool {
        let classes = self.attribute("class").unwrap_or_default();
        classes.split_ascii_whitespace().any(|name| name == class)
    }

    fn is_embed(&self) -> bool {
        let classes = ["internal-embed", "pdf-embed", "is-loaded"];
        !self.is_end
            && classes.iter().all(|class| self.has_class(class))
            && self.attribute("src").is_some()
    }

    pub(crate) fn is_void(&self) -> bool {
        matches!(
            self.name,
            "area"
                | "base"
                | "basefont"
                | "bgsound"
                | "br"
                | "col"
                | "embed"
                | "frame"
                | "hr"
                | "img"
                | "input"
                | "keygen"
                | "link"
                | "meta"
                | "param"
                | "source"
                | "track"
                | "wbr"
        )
    }
}

/// The first tag from `at` on that is not in a comment or in text such as that of a script.
pub(crate) fn next_tag(html: &str, mut at: usize) -> Option<Tag<'_>> {
    loop {
        let start = at + html[at..].find('<')?;
        let rest = &html[start..];
        if rest.starts_with("<!--") {
            at = start + rest.find("-->")? + 3;
            continue;
        }
        let is_end = rest.starts_with("</");
        let inside = &rest[1 + usize::from(is_end)..];
        let name =
            &inside[..inside.find(|char: char| char.is_ascii_whitespace() || char == '>')?];
        let mut is_quoted = false;
        let length = rest.find(|char| {
            is_quoted ^= char == '"';
            char == '>' && !is_quoted
        })?;
        let end = start + length + 1;
        // What these contain is no HTML.
        let is_raw = matches!(
            name,
            "iframe"
                | "noembed"
                | "noframes"
                | "noscript"
                | "plaintext"
                | "script"
                | "style"
                | "xmp"
        );
        let next = if is_raw && !is_end {
            end + html[end..].find(&format!("</{name}>"))?
        } else {
            end
        };
        let tag = Tag {
            text: start..end,
            next,
            source: &rest[..=length],
            name,
            is_end,
        };
        return Some(tag);
    }
}
