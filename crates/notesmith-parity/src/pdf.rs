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
        if viewer.shows_file {
            result.push_str(&without_height(&tag));
        } else {
            result.push_str(tag.source);
        }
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

/// What is in the embed, if that is a viewer and nothing else.
fn viewer(html: &str, embed: &Tag) -> Option<Viewer> {
    let mut expected = ["pdf-toolbar", "pdf-container", "canvasWrapper"].into_iter();
    let mut parts = 0;
    let mut open: Vec<&str> = Vec::new();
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
                Some(name) if name == tag.name => continue,
                None if embed.name == tag.name => break tag.text.start,
                _ => return None,
            }
        }
        if open.is_empty() {
            let class = expected.next()?;
            if tag.name != "div" || tag.attribute("class") != Some(class) {
                return None;
            }
            parts += 1;
        }
        if tag.name == "input" {
            // Obsidian removes this attribute from HTML in a note, so not even a copy of a
            // whole viewer has it.
            is_obsidians |= tag.attribute("autocorrect") == Some("off");
            if tag.has_class("pdf-page-input") {
                pages = tag.attribute("max");
            }
        }
        if !tag.is_void() {
            open.push(tag.name);
        }
    };
    (parts >= 2 && is_obsidians).then_some(Viewer {
        end,
        shows_file: pages? != "0",
    })
}

/// The viewer adds its height to the end of `style`. It follows from the size of the pages
/// and the width of the window, or from `#height=` in `src`.
fn without_height(tag: &Tag) -> String {
    let unchanged = || tag.source.to_string();
    let Some((attribute, style)) = tag.find("style") else {
        return unchanged();
    };
    let declarations = style.strip_suffix("px;").and_then(|style| {
        let (before, height) = style.rsplit_once("height: ")?;
        let is_number = height.parse::<f64>().is_ok();
        (is_number && (before.is_empty() || before.ends_with("; "))).then(|| before.trim_end())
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

struct Tag<'a> {
    text: Range<usize>,
    /// Where to look for the next one.
    next: usize,
    source: &'a str,
    name: &'a str,
    is_end: bool,
}

impl<'a> Tag<'a> {
    /// Where the attribute is in the tag, and its value as it is written.
    fn find(&self, wanted: &str) -> Option<(Range<usize>, &'a str)> {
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

    fn attribute(&self, name: &str) -> Option<&'a str> {
        self.find(name).map(|(_, value)| value)
    }

    fn has_class(&self, class: &str) -> bool {
        let classes = self.attribute("class").unwrap_or_default();
        classes.split_ascii_whitespace().any(|name| name == class)
    }

    fn is_embed(&self) -> bool {
        let classes = ["internal-embed", "pdf-embed", "is-loaded"];
        !self.is_end
            && classes.iter().all(|class| self.has_class(class))
            && self.attribute("src").is_some()
    }

    fn is_void(&self) -> bool {
        matches!(
            self.name,
            "area"
                | "base"
                | "br"
                | "col"
                | "embed"
                | "hr"
                | "img"
                | "input"
                | "link"
                | "meta"
                | "source"
                | "track"
                | "wbr"
        )
    }
}

/// The first tag from `at` on that is not in a comment or in text such as that of a script.
fn next_tag(html: &str, mut at: usize) -> Option<Tag<'_>> {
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
