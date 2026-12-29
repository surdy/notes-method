//! What the maintainer has approved to be different on a page, see docs/obsidian-differences.md.
//!
//! Like `approved`, this excuses no case, and only `failures` asks for it, for `tools/obsidian-fuzz`.
//!
//! Whether something is there is decided by Obsidian's page, not by the text of the note: a tag in code or
//! in the title of a link is no element there. `reconcile` goes to the first place where the two pages part. If a
//! rule is about what Obsidian has there, it makes the approved change to Obsidian's page, or takes that one
//! thing out of both, and looks for the next place. So everything else on the page still counts.
//!
//! Some approved HTML comes out so differently that nobody can say what exactly the page should be, for example a
//! link in a link. There is no rule for that, so it is reported.
//!
//! A rule says nothing if it could also be about something that Obsidian made of Markdown.

use crate::compare::{self, Difference};
use crate::html::{Data, Node, Tree, parse, subtree_ends};
use crate::pdf::{Tag, next_tag};
use std::borrow::Cow;
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

pub struct Reconciled {
    /// The rules that were needed, in the order of their names.
    pub approved: BTreeSet<String>,
    /// What is left.
    pub difference: Option<Difference>,
}

/// What of Obsidian's page cannot be seen any more once it is a tree.
#[derive(Default)]
pub struct Written {
    /// With nothing in place of what `without_live_parts` takes out.
    pub html: String,
    /// The rules that it has applied.
    approved: BTreeSet<String>,
}

/// The texts that a page can be made of.
pub struct Notes<'a> {
    pub note: Cow<'a, str>,
    /// Path and text of all others of the vault, for those that are embedded.
    pub others: Vec<(&'a str, Cow<'a, str>)>,
}

impl Notes<'_> {
    /// Whether something is or may be so in the note that this place of Obsidian's page is of, or in one that this is
    /// embedded in. Of several files with the name of an embedded one, any is enough.
    fn any_at(&self, obsidian: &Tree, at: usize, wanted: impl Fn(&str) -> bool) -> bool {
        if wanted(&self.note) {
            return true;
        }
        let mut place = Some(at);
        while let Some(embed) = place.and_then(|at| embed_around(obsidian, at)) {
            let src = obsidian[embed].attr("src").unwrap_or_default();
            let name = name_of_note(src.split('#').next().unwrap_or_default());
            let others = self.others.iter();
            let mut texts = others
                .filter(|(path, _)| name_of_note(path) == name)
                .map(|(_, text)| text)
                .peekable();
            // Without a name it is a part of the note around it.
            if !name.is_empty() && texts.peek().is_none() || texts.any(|text| wanted(text)) {
                return true;
            }
            let mut before = (0..embed).rev();
            place = before.find(|&at| obsidian[at].depth < obsidian[embed].depth);
        }
        false
    }

    /// All tags of this note and of those that the page has embedded.
    fn tags(&self, page: &Tree) -> Vec<Node> {
        let embeds = page.iter().filter(|node| node.has_class("internal-embed"));
        let names: BTreeSet<String> = embeds
            .filter_map(|embed| Some(name_of_note(embed.attr("src")?.split('#').next()?)))
            .collect();
        let others = self.others.iter();
        let embedded = others.filter(|(path, _)| names.contains(&name_of_note(path)));
        let mut tags = tags_of(&self.note);
        tags.extend(embedded.flat_map(|(_, text)| tags_of(text)));
        tags
    }

    /// Whether there are as many tags like this image, outside of code and comments, in the note that it is of as the
    /// page has there. If not, one is of Markdown.
    fn has_as_html(&self, page: &Tree, image: &Node) -> bool {
        let mut images: BTreeMap<Option<usize>, usize> = BTreeMap::new();
        for at in (0..page.len()).filter(|&at| page[at].data == image.data) {
            *images.entry(embed_around(page, at)).or_default() += 1;
        }
        images.iter().all(|(embed, count)| {
            let src = embed.and_then(|embed| page[embed].attr("src"));
            let name = name_of_note(
                src.and_then(|src| src.split('#').next())
                    .unwrap_or_default(),
            );
            let others = self.others.iter();
            let mut texts = others
                .filter(|(path, _)| name_of_note(path) == name)
                .map(|(_, text)| &**text)
                .chain(name.is_empty().then_some(&*self.note));
            texts.any(|text| {
                let tags = tags_in(&without_code(text));
                tags.iter().filter(|tag| is_of_tag(image, tag)).count() >= *count
            })
        })
    }
}

/// An element, without what is in it, for each place where a browser could read one if it began right there. Which of
/// these are in code or in a comment, nothing here tells: a parser that reads all of the note sees nothing behind a
/// `<title>` in code. A tag in a quote can go on over lines with its signs, so the note is read without them, too.
fn tags_of(note: &str) -> Vec<Node> {
    let mut tags = tags_in(note);
    tags.extend(tags_in(&without_signs(note)));
    tags
}

/// Without what a quote can have in front of its lines.
fn without_signs(note: &str) -> String {
    let lines = note.split('\n');
    let lines: Vec<&str> = lines
        .map(|line| line.trim_start_matches([' ', '\t', '>']))
        .collect();
    lines.join("\n")
}

fn tags_in(note: &str) -> Vec<Node> {
    let mut tags = Vec::new();
    for (at, _) in note.match_indices('<') {
        let rest = &note[at + 1..];
        if !rest.starts_with(|char: char| char.is_ascii_alphabetic()) {
            continue;
        }
        let is_end = |char: char| char.is_ascii_whitespace() || matches!(char, '/' | '>');
        let (name, rest) = rest.split_at(rest.find(is_end).unwrap_or(rest.len()));
        // A cell, for example, would be nothing without its table.
        let element = end_of_start(rest).and_then(|end| parse(&format!("<b{}", &rest[..end])).ok());
        let Some(mut element) = element.and_then(|tree| tree.into_iter().next()) else {
            continue;
        };
        if let Data::Element { name: own, .. } = &mut element.data {
            *own = match name.to_ascii_lowercase().as_str() {
                "image" => "img".to_string(),
                "svg" => "svg:svg".to_string(),
                name => name.to_string(),
            };
        }
        tags.push(element);
    }
    tags
}

/// Without code and comments, as far as their signs tell. More can be gone, but then an image is only told without need.
fn without_code(note: &str) -> String {
    let is_indented = |line: &&str| {
        let line = line.trim_start_matches("> ").trim_start_matches('>');
        line.starts_with("    ") || line.starts_with('\t')
    };
    let lines: Vec<&str> = note.split('\n').filter(|line| !is_indented(line)).collect();
    let note = without_signs(&lines.join("\n"));
    let mut left = String::new();
    let mut rest = &*note;
    while let Some(at) = rest.find(['`', '~', '<', '%']) {
        left.push_str(&rest[..at]);
        rest = &rest[at..];
        let sign = &rest[..1];
        let length = rest.len() - rest.trim_start_matches(sign).len();
        let is_escaped = left.ends_with('\\');
        let inside = &rest[length..];
        let end_of = |inside: &str, end: &str| inside.find(end).map(|at| at + end.len());
        // What is not closed goes on to the end of the note.
        let to_end = |end: Option<usize>| Some(end.unwrap_or(rest.len()));
        let end = match sign {
            "<" if rest.starts_with("<!--") => to_end(end_of(rest, "-->")),
            "%" if length >= 2 => to_end(end_of(&rest[2..], "%%").map(|end| 2 + end)),
            "`" | "~" if length >= 3 => {
                to_end(end_of(inside, &rest[..length]).map(|end| length + end))
            }
            // It ends in the same paragraph, at as many signs.
            "`" if !is_escaped => {
                let paragraph = &inside[..inside.find("\n\n").unwrap_or(inside.len())];
                let mut runs = paragraph.match_indices(&rest[..length]);
                let end = runs.find(|(at, _)| {
                    !paragraph[..*at].ends_with('`') && !paragraph[at + length..].starts_with('`')
                });
                end.map(|(at, _)| 2 * length + at)
            }
            _ => None,
        };
        // An escaped sign is not a part of the others.
        let text = if is_escaped { 1 } else { length };
        // What was apart may not become a tag.
        left.push_str(if end.is_some() { "\n" } else { &rest[..text] });
        rest = &rest[end.unwrap_or(text)..];
    }
    left + rest
}

/// Behind the `>` of a start tag, of which this is all behind its name.
fn end_of_start(tag: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        at += tag[at..].find(['>', '='])? + 1;
        if tag[..at].ends_with('>') {
            return Some(at);
        }
        let value = tag[at..].trim_ascii_start();
        if let Some(quote) = value
            .chars()
            .next()
            .filter(|char| matches!(char, '"' | '\''))
        {
            let start = tag.len() - value.len() + 1;
            at = start + tag[start..].find(quote)? + 1;
        }
    }
}

fn embed_around(page: &Tree, at: usize) -> Option<usize> {
    around(page, at, |node| node.has_class("internal-embed"))
}

fn name_of_note(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or_default().to_lowercase();
    name.strip_suffix(".md").map(String::from).unwrap_or(name)
}

/// The first difference that no rule is about. The trees are normalized, and Obsidian's is of
/// `written`.
pub fn reconcile(
    notes: &Notes,
    written: &Written,
    mut obsidian: Tree,
    mut candidate: Tree,
) -> Reconciled {
    let mut approved = written.approved.clone();
    let tags = notes.tags(&obsidian);
    // Every rule takes something away, so this ends. It only must not take long.
    for _ in 0..MOST_CHANGES {
        let Some(at) = first_difference(&obsidian, &candidate) else {
            break;
        };
        let Some(why) = at_place(notes, &tags, &mut obsidian, &mut candidate, at) else {
            break;
        };
        approved.insert(why);
    }
    Reconciled {
        approved,
        difference: compare::html(&obsidian, &candidate).or_else(|| kept(notes, &candidate)),
    }
}

/// The first thing on the candidate's page of which it is decided that it goes. It is wrong also if Obsidian has it.
pub fn kept(notes: &Notes, candidate: &Tree) -> Option<Difference> {
    let tags = LazyCell::new(|| notes.tags(candidate));
    (0..candidate.len()).find_map(|at| {
        let what = format!("{} is still there", kept_of(notes, &tags, candidate, at)?);
        Some(compare::wrong_node(candidate, at, &what))
    })
}

/// What of this node ought to be gone. Some of it can be right, as the library itself writes it. That is so if the
/// element is like one of the library, and none of the note is like it.
fn kept_of(
    notes: &Notes,
    tags: &LazyCell<Vec<Node>, impl FnOnce() -> Vec<Node>>,
    candidate: &Tree,
    at: usize,
) -> Option<String> {
    let node = &candidate[at];
    let Data::Element { name, attrs } = &node.data else {
        return None;
    };
    let is_right = |is_like_it: bool| is_like_it && !tags.iter().any(|tag| is_of_tag(node, tag));
    let is_gone = match name.as_str() {
        "iframe" | "webview" | "template" | "form" | "dialog" | "mathml:math" | "noscript"
        | "xmp" | "plaintext" => true,
        // An icon or a diagram of the app.
        "svg:svg" => !is_right(
            node.has_class("svg-icon")
                || around(candidate, at, |node| node.has_class("mermaid")).is_some(),
        ),
        "select" | "option" | "optgroup" | "hr" => false,
        _ => around(candidate, at, |node| node.name() == "select").is_some(),
    };
    if is_gone {
        return Some("the element".to_string());
    }
    let is_made = is_made_by_the_app(node);
    // A footnote has these, and one in another has no class that could tell.
    let is_footnote = matches!(name.as_str(), "sup" | "li");
    let mut attributes = attrs.iter();
    let (wrong, _) = attributes.find(|(attribute, value)| match attribute.as_str() {
        // One of several is enough, as a browser takes the first that it knows.
        "role" => value
            .split_ascii_whitespace()
            .any(|role| is_acting("role", role)),
        acting if is_acting(acting, value) => true,
        "class" => value.split_ascii_whitespace().any(is_name_of_the_app) && !is_right(is_made),
        "style" => {
            // The library, too, lets what is around a table scroll. That says nothing about the rest.
            let (scrolls, rest): (Vec<_>, Vec<_>) =
                declarations(value).into_iter().partition(is_scrolling);
            let has_it = |tag: &Node| {
                declarations(tag.attr("style").unwrap_or_default())
                    .iter()
                    .any(is_scrolling)
            };
            let mut tags = tags.iter();
            !scrolls.is_empty() && tags.any(|tag| has_it(tag) && is_of_tag(node, tag))
                || rest
                    .iter()
                    .any(|(style, value)| !is_kept(name, style, value))
                    && !is_right(is_made)
        }
        "rel" => name == "a" && *value != "noopener nofollow",
        "name" if name == "img" => true,
        "id" | "name" if ID_STARTS.iter().any(|start| value.starts_with(start)) => true,
        "id" | "name" if FOOTNOTES.iter().any(|start| value.starts_with(start)) => {
            !is_right(is_made || is_footnote)
        }
        "src" if name == "img" => {
            let mut texts = notes.others.iter().map(|(_, text)| &**text);
            is_from_file(&notes.note, value)
                || texts.any(|note| is_from_file(note, value))
                || is_other_data(node) && !notes.has_as_html(candidate, node)
        }
        data => {
            let is_like_it = is_made
                || is_footnote && data == "data-footnote-id"
                || data == "data-callout-fold" && attrs.contains_key("data-callout");
            is_data_of_the_app(data) && !is_right(is_like_it)
        }
    })?;
    Some(format!("attribute {wrong}"))
}

/// Whether the library could have made this element of HTML in the note, with all that it has.
fn is_of_tag(node: &Node, tag: &Node) -> bool {
    let Data::Element { attrs, .. } = &node.data else {
        return false;
    };
    node.name() == tag.name()
        && attrs.iter().all(|(name, value)| {
            let is_added = matches!(name.as_str(), "rel" | "target" | "dir" | "referrerpolicy");
            let has_it = |written: &str| match name.as_str() {
                "class" => are_words_of(value, written),
                "style" => {
                    let written = declarations(written);
                    let ours = declarations(value);
                    ours.iter()
                        .all(|it| written.contains(it) || is_scrolling(it))
                }
                // It can go on over lines.
                _ => value.split_whitespace().eq(written.split_whitespace()),
            };
            // In SVG, some names have capitals. The library also adds a style where the tag has none.
            let written = tag.attr(&name.to_ascii_lowercase());
            is_added
                || written
                    .or((name == "style").then_some(""))
                    .is_some_and(has_it)
        })
}

/// What the library adds to an element so that a table in it can scroll.
fn is_scrolling((style, value): &(String, String)) -> bool {
    style == "overflow-x" && value == "auto"
}

fn are_words_of(words: &str, others: &str) -> bool {
    let mut words = words.split_ascii_whitespace();
    words.all(|word| others.split_ascii_whitespace().any(|other| other == word))
}

const MOST_CHANGES: usize = 1000;

/// Whether something is so deep that the library stops there. This can also be seen in the metadata.
pub fn is_too_deep(obsidian: &Tree) -> bool {
    let (mut quotes, mut lists, mut callouts) = (Vec::new(), Vec::new(), Vec::new());
    obsidian.iter().any(|node| {
        for (open, is_one, most) in [
            (&mut quotes, node.name() == "blockquote", QUOTES),
            (&mut lists, matches!(node.name(), "ul" | "ol"), LISTS),
            (&mut callouts, node.has_class("callout"), CALLOUTS),
        ] {
            while open.last().is_some_and(|depth| *depth >= node.depth) {
                open.pop();
            }
            if is_one {
                open.push(node.depth);
            }
            if open.len() > most {
                return true;
            }
        }
        node.depth >= ELEMENTS && matches!(node.data, Data::Element { .. })
    })
}

/// What is wrong with a page of which something is too deep. It is shown as text there, with the signs of Markdown,
/// so it can look different, but every letter and digit is still to be there, in this order.
pub fn lost_below_limit(obsidian: &Tree, candidate: &Tree) -> Option<Difference> {
    // Each with its node and its place in the text there.
    let letters = |tree: &Tree| {
        let mut letters = Vec::new();
        for (at, node) in tree.iter().enumerate() {
            if let Data::Text(text) = &node.data {
                let all = text.char_indices();
                let all = all.filter(|(_, char)| char.is_alphanumeric());
                letters.extend(all.map(|(byte, char)| (char, at, byte)));
            }
        }
        letters
    };
    let mut ours = letters(candidate).into_iter();
    let is_there = letters(obsidian).into_iter().all(|(char, at, _)| {
        let is_name = LazyCell::new(|| is_name_of_callout(obsidian, at));
        ours.any(|(our, at, byte)| {
            our == char
                || our.to_lowercase().eq(char.to_lowercase())
                    && *is_name
                    && is_in_sign_of_callout(&candidate[at], byte)
        })
    });
    (!is_there)
        .then(|| compare::html(obsidian, candidate))
        .flatten()
}

/// Whether this is the title that a callout without one gets of its name. In the note this can have other capitals.
fn is_name_of_callout(page: &Tree, at: usize) -> bool {
    let is_title = |node: &Node| node.has_class("callout-title-inner");
    let callout = around(page, at, |node| node.attr("data-callout").is_some());
    let name = callout.and_then(|callout| page[callout].attr("data-callout"));
    let name = name.unwrap_or_default().replace('-', " ");
    let mut chars = name.chars();
    let first = chars.next().map(char::to_uppercase);
    let title: String = first.into_iter().flatten().chain(chars).collect();
    matches!(&page[at].data, Data::Text(text) if *text == title)
        && around(page, at, is_title).is_some()
}

/// Whether this place in a text is in the `[!name]` of a callout that is shown as it is written.
fn is_in_sign_of_callout(text: &Node, byte: usize) -> bool {
    let Data::Text(text) = &text.data else {
        return false;
    };
    let before = text[..byte].rfind("[!");
    before.is_some_and(|start| !text[start..byte].contains(']'))
}

pub const TOO_DEEP: &str = "approved: limit of nesting";

/// So many in one another are the most that the library shows.
const QUOTES: usize = 400;
const LISTS: usize = 200;
/// Fewer in titles, which nothing here tells apart.
const CALLOUTS: usize = 133;
const ELEMENTS: usize = 400;

// --- The text of the page -----------------------------------------------------------------------

/// Obsidian's page without what it draws for other files and sites. That has `div`s, with which
/// the paragraph around it would end when the page is parsed.
///
/// A frame with a web address becomes an `iframe` again. An embedded base becomes the
/// card of any other file, which is how it is approved to look. Of a block with a base only the element stays.
/// A paragraph ends before a table in it.
pub fn without_live_parts(html: &str) -> Written {
    let mut written = Written::default();
    let result = &mut written.html;
    let (mut copied, mut at) = (0, 0);
    while let Some(tag) = next_tag(html, at) {
        at = tag.next;
        if tag.is_end || !matches!(tag.name, "div" | "span") {
            continue;
        }
        let new = if tag.attribute("class") == Some("webview-frame") {
            let view = next_tag(html, at).filter(|view| view.name == "webview");
            view.and_then(|view| {
                Some(format!(
                    "<iframe src=\"{}\"></iframe>",
                    view.attribute("src")?
                ))
            })
        } else if !tag.has_class("bases-embed") {
            None
        } else if tag.has_class("internal-embed") {
            let new = card(&tag);
            if new.is_some() {
                written
                    .approved
                    .insert("approved: embedded base".to_string());
            }
            new
        } else {
            tag.has_class(BASE_BLOCK)
                .then(|| format!("<div class=\"{BASE_BLOCK}\"></div>"))
        };
        if let (Some(new), Some(end)) = (new, end_of(html, &tag)) {
            result.push_str(&html[copied..tag.text.start]);
            result.push_str(&new);
            (copied, at) = (end, end);
        }
    }
    result.push_str(&html[copied..]);
    if let Some(new) = without_tables_in_paragraphs(&written.html) {
        written.html = new;
        written
            .approved
            .insert("approved: table in a paragraph".to_string());
    }
    written
}

/// As a browser reads it from a standard page: a `<table>` ends the `<p>` that it is right inside of, all behind it
/// comes behind the `<p>`, and the `</p>` makes an empty one. If the table is all there is, Obsidian lets the
/// paragraph scroll, which goes too, and gives it a direction also where others have none. `None` if there is no such table, or if no browser wrote the text.
///
/// A table that is in something else in the `<p>` stays, so it counts, and so does one in a `<p>` with another element
/// that ends it.
fn without_tables_in_paragraphs(html: &str) -> Option<String> {
    const SCROLLS: &str = "overflow-x: auto;";
    struct Open<'a> {
        tag: Tag<'a>,
        /// Where the first table in it starts, and where the last one ends.
        tables: Option<Range<usize>>,
        is_other_between_tables: bool,
        is_other_block_in_it: bool,
    }
    let mut open: Vec<Open> = Vec::new();
    let mut changes: Vec<(Range<usize>, String)> = Vec::new();
    let mut at = 0;
    while let Some(tag) = next_tag(html, at) {
        at = tag.next;
        if !tag.is_end {
            if ENDS_PARAGRAPH.contains(&tag.name) {
                let around = open.iter_mut().rev();
                for around in around.take_while(|around| around.tag.name != "table") {
                    around.is_other_block_in_it = true;
                }
            }
            if !tag.is_void() {
                open.push(Open {
                    tag,
                    tables: None,
                    is_other_between_tables: false,
                    is_other_block_in_it: false,
                });
            }
            continue;
        }
        let ended = open.pop().filter(|open| open.tag.name == tag.name)?;
        if tag.name == "table" {
            if let Some(around) = open.last_mut().filter(|around| around.tag.name == "p") {
                let start = ended.tag.text.start;
                if let Some(tables) = &mut around.tables {
                    around.is_other_between_tables |= tables.end != start;
                    tables.end = tag.text.end;
                } else {
                    around.tables = Some(start..tag.text.end);
                }
            }
        }
        let Some(tables) = ended.tables.filter(|_| !ended.is_other_block_in_it) else {
            continue;
        };
        let start = ended.tag.text.clone();
        if (start.end..tag.text.start) == tables && !ended.is_other_between_tables {
            let name = start.start + "<p".len();
            changes.push((name..name, format!(" {ONLY_A_TABLE}=\"\"")));
            if let Some((place, style)) = ended.tag.find("style") {
                let place = start.start + place.start..start.start + place.end;
                if style == SCROLLS {
                    changes.push((place, String::new()));
                } else if let Some(rest) = style.strip_suffix(SCROLLS)
                    && let Some(rest) = rest.strip_suffix(' ').filter(|rest| rest.ends_with(';'))
                {
                    changes.push((place, format!("style=\"{rest}\"")));
                }
            }
        }
        changes.push((tables.start..tables.start, "</p>".to_string()));
        changes.push((tag.text, format!("<p {BEHIND_TABLE}=\"\"></p>")));
    }
    if changes.is_empty() || !open.is_empty() {
        return None;
    }
    changes.sort_by_key(|(place, _)| place.start);
    let mut new = String::with_capacity(html.len() + 32 * changes.len());
    let mut copied = 0;
    for (place, text) in changes {
        new.push_str(&html[copied..place.start]);
        new.push_str(&text);
        copied = place.end;
    }
    new.push_str(&html[copied..]);
    Some(new)
}

/// The elements before which a browser ends a `<p>`, without `<table>`.
const ENDS_PARAGRAPH: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "listing",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "plaintext",
    "pre",
    "search",
    "section",
    "summary",
    "ul",
    "xmp",
];

/// Marks the empty paragraph that a `</p>` makes behind a table. No note has this attribute on Obsidian's page.
const BEHIND_TABLE: &str = "behind-table";
/// Marks the paragraph around a table that is all there is in it.
const ONLY_A_TABLE: &str = "only-a-table";

/// Whether the candidate has such a paragraph, which may have the direction of any other or not. Obsidian's may have
/// the one of the table in it, and says nothing for the candidate's, which is empty. Not if the
/// direction can be one of the note, as that one may be lost.
fn is_around_table(theirs: &Node, ours: &Node, is_from_note: impl Fn() -> bool) -> bool {
    let is_marked = theirs.attr(BEHIND_TABLE).is_some() || theirs.attr(ONLY_A_TABLE).is_some();
    let plain = |node: &Node, directions: &[&str]| {
        let mut node = without(&without(node, BEHIND_TABLE), ONLY_A_TABLE);
        if let Data::Element { attrs, .. } = &mut node.data
            && let Some(style) = attrs.get_mut("style")
        {
            // Obsidian writes all of it anew.
            *style = format!("{:?}", declarations(style));
        }
        match node.attr("dir") {
            Some(dir) if directions.contains(&dir) => without(&node, "dir"),
            _ => node,
        }
    };
    let is_same = |all: &[&str]| plain(theirs, all) == plain(ours, &["auto"]);
    is_marked && (is_same(&["auto"]) || is_same(&["auto", "ltr", "rtl"]) && !is_from_note())
}

fn may_have_direction(note: &str) -> bool {
    let tags = tags_of(note);
    tags.iter()
        .any(|tag| tag.name() == "p" && tag.attr("dir").is_some())
}

const BASE_BLOCK: &str = "block-language-base";

/// As Obsidian shows a file of a type that it does not know.
fn card(embed: &Tag) -> Option<String> {
    let src = embed.attribute("src")?;
    let file = src.split('#').next()?;
    let name = file.rsplit('/').next()?;
    let mut rest = String::new();
    for other in ["alt", "width", "height"] {
        if let Some(value) = embed.attribute(other) {
            rest += &format!(" {other}=\"{value}\"");
        }
    }
    Some(format!(
        "<span class=\"internal-embed file-embed mod-generic is-loaded\" src=\"{src}\"{rest}>\
         <div class=\"file-embed-title\"><span class=\"file-embed-icon\">{ICON}</span> {name}</div></span>"
    ))
}

const ICON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" \
    fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" \
    class=\"svg-icon lucide-file\"><path d=\"M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 \
    3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z\"></path><path d=\"M14 2v5a1 1 0 0 0 1 1h5\"></path></svg>";

/// Behind the end tag that belongs to this start tag. Chromium wrote the page, so there is one.
fn end_of(html: &str, start: &Tag) -> Option<usize> {
    let (mut depth, mut at) = (1, start.next);
    while depth > 0 {
        let tag = next_tag(html, at)?;
        at = tag.next;
        if tag.name == start.name {
            depth = if tag.is_end { depth - 1 } else { depth + 1 };
        }
    }
    Some(at)
}

// --- One place ----------------------------------------------------------------------------------

fn first_difference(obsidian: &Tree, candidate: &Tree) -> Option<usize> {
    let most = obsidian.len().max(candidate.len());
    (0..most).find(|&at| obsidian.get(at) != candidate.get(at))
}

/// Changes the pages where they part, if a rule is about that.
fn at_place(
    notes: &Notes,
    tags: &[Node],
    obsidian: &mut Tree,
    candidate: &mut Tree,
    at: usize,
) -> Option<String> {
    let note = &*notes.note;
    if let Some(select) = around(obsidian, at, |node| node.name() == "select") {
        if keep_choices(obsidian, select) {
            return why("select with more than choices");
        }
    }
    let theirs = obsidian.get(at)?;
    if let Some(ours) = candidate.get(at) {
        let is_from_note = || notes.any_at(obsidian, at, may_have_direction);
        if is_around_table(theirs, ours, is_from_note) {
            obsidian[at] = ours.clone();
            return why("table in a paragraph");
        }
        if let Some(found) = attributes(tags, theirs, ours) {
            let (name, new) = found;
            obsidian[at] = new;
            return why(name);
        }
        if let Some(new) = with_name_of_browser(note, obsidian, at, ours) {
            obsidian[at] = new;
            return why("id or name of the browser");
        }
        let src = theirs.attr("src").unwrap_or_default();
        if theirs.name() == "img" && is_from_file(note, src) && *ours == without(theirs, "src") {
            obsidian[at] = ours.clone();
            return why("image with a file: address");
        }
        if is_other_data(theirs)
            && is_markdown_data(note, obsidian)
            && *ours == without(theirs, "src")
        {
            obsidian[at] = ours.clone();
            return why("Markdown image with a data: address that is no image");
        }
        if theirs.has_class(BASE_BLOCK) && ours.name() == "pre" {
            let code = base_as_code(note, obsidian, at)?;
            let end = subtree_ends(obsidian)[at];
            obsidian.splice(at..end, code);
            return why("block with a base");
        }
        if theirs.name() == "iframe"
            && theirs.depth == ours.depth
            && is_link_to(&candidate[at..subtree_ends(candidate)[at]], theirs)
        {
            remove(obsidian, at);
            remove(candidate, at);
            return why("iframe");
        }
    }
    let at = place_of_element(obsidian, candidate, at)?;
    let name = match obsidian[at].name() {
        // Not an icon or a diagram of the app.
        "svg:svg" if is_in(note, "<svg") && !obsidian[at].has_class("svg-icon") => "svg",
        "mathml:math" if is_in(note, "<math") => "math",
        "template" if is_in(note, "<template") => "template",
        "iframe" if is_in(note, "<iframe") && is_without_address(&obsidian[at]) => {
            "iframe without an address"
        }
        name @ ("form" | "dialog") if is_in(note, &format!("<{name}")) => {
            let name = name.to_string();
            unwrap(obsidian, at);
            return why(&name);
        }
        _ => return None,
    };
    remove(obsidian, at);
    why(name)
}

/// Whether the note has this at all. If not, it is from the app or an embedded note, and counts. That it is there
/// says little, since it may be in code.
fn is_in(note: &str, what: &str) -> bool {
    note.to_ascii_lowercase()
        .contains(&what.to_ascii_lowercase())
}

fn why(name: &str) -> Option<String> {
    Some(format!("approved: {name}"))
}

/// The element is where the pages part, or right behind a text that goes on with other text if the
/// element is not there.
fn place_of_element(obsidian: &Tree, candidate: &Tree, at: usize) -> Option<usize> {
    let theirs = obsidian.get(at)?;
    let Data::Text(before) = &theirs.data else {
        return Some(at);
    };
    let Data::Text(ours) = &candidate.get(at)?.data else {
        return None;
    };
    let next = obsidian.get(at + 1)?;
    (theirs.depth == candidate[at].depth && next.depth == theirs.depth && ours.starts_with(before))
        .then_some(at + 1)
}

/// The innermost node around this one, or this one, that is as wanted.
fn around(tree: &[Node], at: usize, wanted: impl Fn(&Node) -> bool) -> Option<usize> {
    let mut depth = tree.get(at)?.depth + 1;
    (0..=at).rev().find(|&at| {
        let is_around = tree[at].depth < depth;
        depth = depth.min(tree[at].depth);
        is_around && wanted(&tree[at])
    })
}

/// Without the node and all that is in it.
fn remove(tree: &mut Tree, at: usize) {
    let end = subtree_ends(tree)[at];
    tree.drain(at..end);
    join_texts(tree, at);
}

/// Without the element, but with all that is in it.
fn unwrap(tree: &mut Tree, at: usize) {
    let end = subtree_ends(tree)[at];
    for node in &mut tree[at + 1..end] {
        node.depth -= 1;
    }
    tree.remove(at);
    join_texts(tree, end - 1);
    join_texts(tree, at);
}

/// Two texts next to each other are one if nothing is between them any more. `at` is the second.
fn join_texts(tree: &mut Tree, at: usize) {
    let Some([before, after]) = at.checked_sub(1).and_then(|start| tree.get_mut(start..=at)) else {
        return;
    };
    let is_same = before.depth == after.depth;
    if let (Data::Text(before), Data::Text(after), true) = (&mut before.data, &after.data, is_same)
    {
        before.push_str(after);
        tree.remove(at);
    }
}

/// Leaves only choices in a dropdown, and the text of the rest. Whether there was anything else.
fn keep_choices(tree: &mut Tree, select: usize) -> bool {
    let mut any = false;
    let mut at = select + 1;
    while tree
        .get(at)
        .is_some_and(|node| node.depth > tree[select].depth)
    {
        let is_other = matches!(tree[at].data, Data::Element { .. })
            && !matches!(tree[at].name(), "option" | "optgroup" | "hr");
        if is_other {
            unwrap(tree, at);
            any = true;
        } else {
            at += 1;
        }
    }
    any
}

fn without(node: &Node, attribute: &str) -> Node {
    let mut node = node.clone();
    if let Data::Element { attrs, .. } = &mut node.data {
        attrs.remove(attribute);
    }
    node
}

/// Whether the address of an image holds a file that does not say it is an image.
fn is_other_data(image: &Node) -> bool {
    let src = image.attr("src").unwrap_or_default().to_ascii_lowercase();
    image.name() == "img" && src.starts_with("data:") && !src.starts_with("data:image/")
}

/// Whether such an address in the page is from Markdown. The image itself does not tell. HTML would have `<img`, or
/// `<image`, of which browsers make the same, in the note or in an embedded one.
fn is_markdown_data(note: &str, page: &[Node]) -> bool {
    is_in(note, "data:")
        && !is_in(note, "<im")
        && !page.iter().any(|node| node.has_class("internal-embed"))
}

/// Whether an image has the address of a file, which the note says it has. Obsidian writes it as one of its own, but
/// none in the vault. It leaves one that names no file.
fn is_from_file(note: &str, src: &str) -> bool {
    if src.trim_start().to_ascii_lowercase().starts_with("file:") {
        return true;
    }
    let Some(path) = src
        .strip_prefix("app://vault-id/")
        .filter(|path| !path.starts_with("vault/"))
    else {
        return false;
    };
    let small = note.to_ascii_lowercase();
    small.match_indices("file:").any(|(at, scheme)| {
        let address = &note[at + scheme.len()..];
        let mut open = 0;
        let end = match note[..at].chars().next_back() {
            Some('<') => address.find('>'),
            Some(quote @ ('"' | '\'')) => address.find(quote),
            _ => address.find(|char: char| {
                open += i32::from(char == '(') - i32::from(char == ')');
                open < 0 || char.is_ascii_whitespace() || matches!(char, '>' | '"' | '\'')
            }),
        };
        let address = address[..end.unwrap_or(address.len())].trim_start_matches('/');
        decoded(address) == decoded(path)
    })
}

/// In small letters, and with what the codes in an address stand for.
fn decoded(address: &str) -> String {
    let digit = |byte: Option<&u8>| char::from(*byte?).to_digit(16);
    let mut bytes = Vec::new();
    let mut rest = address.as_bytes();
    while let [first, after @ ..] = rest {
        let code = digit(after.first()).zip(digit(after.get(1)));
        match code.filter(|_| *first == b'%') {
            Some((high, low)) => {
                bytes.push((high * 16 + low) as u8);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).to_lowercase()
}

fn is_link_to(link: &[Node], frame: &Node) -> bool {
    // Any other address, such as one with `javascript:`, may not become a link.
    let is_web = |src: &&str| {
        src.split_once("://").is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        })
    };
    // As a browser reads it.
    let read = |address: &str| address.trim_ascii().replace(['\n', '\r', '\t'], "");
    let Some(src) = frame.attr("src").map(read) else {
        return false;
    };
    // Obsidian's page has a `/` behind a bare host.
    let host = src.strip_suffix('/').filter(|rest| {
        let host = rest.split_once("://").map(|(_, host)| host);
        host.is_some_and(|host| !host.is_empty() && !host.contains(['/', '?', '#']))
    });
    let [
        Node {
            data: Data::Element { name, attrs },
            ..
        },
        Node {
            data: Data::Text(text),
            ..
        },
    ] = link
    else {
        return false;
    };
    let is_right = |(name, value): (&String, &String)| match name.as_str() {
        "href" => {
            let address = read(value);
            text.trim_ascii() == value.trim_ascii()
                && (address == src || Some(address.as_str()) == host || in_ascii(&address) == src)
        }
        "class" => value == "external-link",
        "rel" => value == "noopener nofollow",
        "target" => value == "_blank",
        _ => false,
    };
    is_web(&src.as_str()) && name == "a" && attrs.len() == 4 && attrs.iter().all(is_right)
}

/// Whether a frame shows no other page: it has no address, which Obsidian also takes away if it is not allowed, or
/// one that stands for an empty page.
fn is_without_address(frame: &Node) -> bool {
    frame.attr("src").is_none_or(|src| {
        let src = src.trim().to_ascii_lowercase();
        src.is_empty() || src.starts_with("about:")
    })
}

/// As Obsidian's page has the address of a frame: spaces, and what is not in ASCII, as codes.
fn in_ascii(address: &str) -> String {
    let codes = address.bytes().map(|byte| match byte {
        b' ' | 0x80.. => format!("%{byte:02X}"),
        _ => char::from(byte).to_string(),
    });
    codes.collect()
}

/// How Obsidian would show this block with a base if it had another language.
fn base_as_code(note: &str, obsidian: &Tree, at: usize) -> Option<Tree> {
    let bases = obsidian.iter().filter(|node| node.has_class(BASE_BLOCK));
    if obsidian[at].depth > 0 || bases.count() != 1 {
        return None;
    }
    let source = base_source(note)?;
    let html = format!(
        "<pre class=\"language-base\"><code class=\"language-base is-loaded\"></code>\
         <button class=\"copy-code-button\">{COPY_ICON}</button></pre>"
    );
    let mut code = parse(&html).ok()?;
    if !source.is_empty() {
        let data = Data::Text(source);
        code.insert(2, Node { depth: 2, data });
    }
    Some(code)
}

/// The text of the only block of code in a note, if that has the language `base` and is in no quote, item or callout.
/// Nothing if anything in the note could hide it or be shown instead: another fence, HTML, a comment, a formula or an
/// embedded note.
fn base_source(note: &str) -> Option<String> {
    if ["<", "%%", "$$", "![["]
        .iter()
        .any(|other| note.contains(other))
    {
        return None;
    }
    let is_fence = |line: &str| line.contains("```") || line.contains("~~~");
    let mut lines = note.lines().skip_while(|line| !is_fence(line));
    let fence = lines.next()?;
    let sign = fence
        .chars()
        .next()
        .filter(|sign| matches!(sign, '`' | '~'))?;
    let info = fence.trim_start_matches(sign);
    let length = fence.len() - info.len();
    let language = info.split_whitespace().next()?;
    if length < 3 || is_fence(info) || !language.eq_ignore_ascii_case("base") {
        return None;
    }
    let mut source = String::new();
    for line in lines.by_ref() {
        if is_fence(line) {
            let end = line.trim_end();
            let is_end = end.len() >= length && end.chars().all(|char| char == sign);
            return (is_end && !lines.any(is_fence)).then_some(source);
        }
        source += line;
        source.push('\n');
    }
    Some(source)
}

const COPY_ICON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" \
    fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" \
    stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" \
    height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 \
    2 .9 2 \
    2\"></path></svg>";

// --- Attributes ---------------------------------------------------------------------------------

/// Obsidian's element with one of the approved changes, if the candidate has this change.
fn attributes(tags: &[Node], theirs: &Node, ours: &Node) -> Option<(&'static str, Node)> {
    let (
        Data::Element { name, attrs },
        Data::Element {
            name: other,
            attrs: ours,
        },
    ) = (&theirs.data, &ours.data)
    else {
        return None;
    };
    if name != other {
        return None;
    }
    let is_free = !is_made_by_the_app(theirs);
    for (attribute, value) in attrs {
        let ours = ours.get(attribute);
        if ours == Some(value) {
            continue;
        }
        let of_the_app = "names of the app";
        let is_gone = ours.is_none();
        let why = match attribute.as_str() {
            "style"
                if is_free && is_allowed_style(name, value, ours.map_or("", String::as_str)) =>
            {
                "style with other properties"
            }
            "rel" if name == "a" && ours.is_some_and(|ours| ours == "noopener nofollow") => "rel",
            "class" if is_free && are_classes_left(value, ours.map_or("", String::as_str)) => {
                of_the_app
            }
            "id" | "name"
                if is_free
                    && is_gone
                    && ID_STARTS
                        .iter()
                        .chain(&FOOTNOTES)
                        .any(|start| value.starts_with(start)) =>
            {
                "id or name of the app"
            }
            "name" if name == "img" && is_gone => "name of an image",
            acting if is_free && is_gone && is_acting(acting, value) => {
                "attribute that acts by itself"
            }
            data if is_free && is_gone && is_data_of_the_app(data) => of_the_app,
            _ => continue,
        };
        // One of these tags is the cause. What Obsidian adds to a class is no name of the app.
        let is_from_note = tags.iter().any(|tag| {
            let written = tag.attr(attribute).filter(|_| tag.name() == name);
            written.is_some_and(|written| match attribute.as_str() {
                "class" => {
                    let classes = value.split_ascii_whitespace();
                    let mut gone = classes.filter(|class| is_name_of_the_app(class));
                    gone.all(|class| are_words_of(class, written))
                }
                "style" => {
                    // A browser writes all of it anew if Obsidian lets the element scroll, such as `flex: 1` as
                    // `flex: 1 1 0%`, but it leaves the names.
                    let ours = declarations(ours.map_or("", String::as_str));
                    let theirs = declarations(value);
                    let mut gone = theirs.iter().filter(|it| !ours.contains(it));
                    let written = declarations(written);
                    gone.all(|(gone, _)| written.iter().any(|(name, _)| name == gone))
                }
                _ => written == value,
            })
        });
        if !is_from_note {
            continue;
        }
        let mut attrs = attrs.clone();
        match ours {
            Some(ours) => attrs.insert(attribute.clone(), ours.clone()),
            None => attrs.remove(attribute),
        };
        let data = Data::Element {
            name: name.clone(),
            attrs,
        };
        let depth = theirs.depth;
        return Some((why, Node { depth, data }));
    }
    None
}

/// Whether the attribute does something by itself or to something else in the app. Of `tabindex`, 0 and -1 stay, however
/// they are written, and of `role` this is only told if it is a single one.
fn is_acting(name: &str, value: &str) -> bool {
    match name {
        "tabindex" => !matches!(integer_of(value), Some(0 | -1)),
        "role" => ROLES
            .iter()
            .any(|role| role.eq_ignore_ascii_case(value.trim_ascii())),
        _ => ACTING.contains(&name),
    }
}

/// As a browser reads a number in an attribute: what is behind the digits does not matter.
fn integer_of(value: &str) -> Option<i64> {
    let value = value.trim_ascii_start();
    let (sign, digits) = match value.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, value.strip_prefix('+').unwrap_or(value)),
    };
    let end = digits.find(|char: char| !char.is_ascii_digit());
    let number: i64 = digits[..end.unwrap_or(digits.len())].parse().ok()?;
    Some(sign * number)
}

const ACTING: &[&str] = &[
    "autoplay",
    "popovertarget",
    "popovertargetaction",
    "command",
    "commandfor",
    "usemap",
    "ismap",
    "pattern",
    "for",
    "aria-live",
    "aria-modal",
    "aria-owns",
];
const ROLES: &[&str] = &[
    "alert",
    "log",
    "status",
    "timer",
    "marquee",
    "dialog",
    "alertdialog",
    "application",
];

/// Obsidian's element with the `id` or `name` that it takes away because an object of the browser has a property of
/// this name. Only if this very element has it in the note.
fn with_name_of_browser(note: &str, obsidian: &Tree, at: usize, ours: &Node) -> Option<Node> {
    let theirs = &obsidian[at];
    let missing = ["id", "name"].into_iter().find(|name| {
        let is_known = |value: &str| BROWSER.split(' ').any(|known| known == value);
        theirs.attr(name).is_none() && ours.attr(name).is_some_and(is_known)
    })?;
    let written = written_as(note, obsidian, at)?;
    let value = ours
        .attr(missing)
        .filter(|value| written.attr(missing) == Some(value))?;
    let mut new = theirs.clone();
    if let Data::Element { attrs, .. } = &mut new.data {
        attrs.insert(missing.to_string(), value.to_string());
    }
    (theirs.name() == ours.name()).then_some(new)
}

/// The element as HTML in the note has it. Nothing if it could be from Markdown, if it is in an embedded note, or if the
/// note has more or fewer tags of this name than Obsidian's page, as nothing tells then which is which: one may be in
/// code or in a comment.
fn written_as(note: &str, obsidian: &Tree, at: usize) -> Option<Node> {
    let name = obsidian[at].name();
    let is_embedded = embed_around(obsidian, at).is_some();
    if MARKDOWN.contains(&name) || is_made_by_the_app(&obsidian[at]) || is_embedded {
        return None;
    }
    let is_one = |node: &&Node| node.name() == name;
    let note = parse(note).ok()?;
    let written: Vec<&Node> = note.iter().filter(is_one).collect();
    let is_same = written.len() == obsidian.iter().filter(is_one).count();
    let place = obsidian[..at].iter().filter(is_one).count();
    is_same.then(|| written[place].clone())
}

/// Elements that Markdown makes without anything that `is_made_by_the_app` could tell.
const MARKDOWN: &[&str] = &[
    "p",
    "em",
    "strong",
    "del",
    "mark",
    "code",
    "pre",
    "blockquote",
    "ul",
    "ol",
    "li",
    "hr",
    "br",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "img",
    "sup",
];

/// What Obsidian 1.16.2 took away of these: the properties of a page, of a form and of what they are made of.
const BROWSER: &str = "\
    ATTRIBUTE_NODE CDATA_SECTION_NODE COMMENT_NODE DOCUMENT_FRAGMENT_NODE DOCUMENT_NODE \
    DOCUMENT_POSITION_CONTAINED_BY DOCUMENT_POSITION_CONTAINS DOCUMENT_POSITION_DISCONNECTED \
    DOCUMENT_POSITION_FOLLOWING DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC \
    DOCUMENT_POSITION_PRECEDING DOCUMENT_TYPE_NODE ELEMENT_NODE ENTITY_NODE \
    ENTITY_REFERENCE_NODE NOTATION_NODE PROCESSING_INSTRUCTION_NODE TEXT_NODE URL \
    __defineGetter__ __defineSetter__ __lookupGetter__ __lookupSetter__ __proto__ acceptCharset \
    accessKey action activeElement activeViewTransition addClass addEventListener adoptNode \
    adoptedStyleSheets after alinkColor all anchors animate append appendChild appendText \
    applets ariaActiveDescendantElement ariaAtomic ariaAutoComplete ariaBrailleLabel \
    ariaBrailleRoleDescription ariaBusy ariaChecked ariaColCount ariaColIndex ariaColIndexText \
    ariaColSpan ariaControlsElements ariaCurrent ariaDescribedByElements ariaDescription \
    ariaDetailsElements ariaDisabled ariaErrorMessageElements ariaExpanded ariaFlowToElements \
    ariaHasPopup ariaHidden ariaInvalid ariaKeyShortcuts ariaLabel ariaLabelledByElements \
    ariaLevel ariaLive ariaModal ariaMultiLine ariaMultiSelectable ariaNotify ariaOrientation \
    ariaPlaceholder ariaPosInSet ariaPressed ariaReadOnly ariaRelevant ariaRequired \
    ariaRoleDescription ariaRowCount ariaRowIndex ariaRowIndexText ariaRowSpan ariaSelected \
    ariaSetSize ariaSort ariaValueMax ariaValueMin ariaValueNow ariaValueText assignedSlot \
    attachInternals attachShadow attributeStyleMap attributes autocapitalize autocomplete \
    autofocus baseURI before bgColor blur body browsingTopics captureEvents \
    caretPositionFromPoint caretRangeFromPoint characterSet charset checkValidity \
    checkVisibility childElementCount childNodes children classList className clear click \
    clientHeight clientLeft clientTop clientWidth cloneNode close closest \
    compareDocumentPosition compatMode computedStyleMap constructor constructorWin contains \
    contentEditable contentType cookie createAttribute createAttributeNS createCDATASection \
    createComment createDiv createDocumentFragment createEl createElement createElementNS \
    createEvent createExpression createNSResolver createNodeIterator createProcessingInstruction \
    createRange createSpan createSvg createTextNode createTreeWalker currentCSSZoom \
    currentScript customElementRegistry dataset defaultView designMode detach dir dispatchEvent \
    doc doctype documentElement documentURI domain draggable editContext elementFromPoint \
    elementTiming elements elementsFromPoint embeds empty encoding enctype enterKeyHint evaluate \
    execCommand exitFullscreen exitPictureInPicture exitPointerLock featurePolicy fgColor find \
    findAll firstChild firstElementChild focus fonts forms fragmentDirective fullscreen \
    fullscreenElement fullscreenEnabled getAnimations getAttr getAttribute getAttributeNS \
    getAttributeNames getAttributeNode getAttributeNodeNS getBoundingClientRect getClientRects \
    getCssPropertyValue getElementById getElementsByClassName getElementsByName \
    getElementsByTagName getElementsByTagNameNS getHTML getRootNode getSelection hasAttribute \
    hasAttributeNS hasAttributes hasChildNodes hasClass hasFocus hasOwnProperty \
    hasPointerCapture hasPrivateToken hasRedemptionRecord hasStorageAccess \
    hasUnpartitionedCookieAccess head hidden hide hidePopover id images implementation \
    importNode indexOf inert innerHTML innerHeight innerText innerWidth inputEncoding inputMode \
    insertAdjacentElement insertAdjacentHTML insertAdjacentText insertAfter insertBefore \
    instanceOf isActiveElement isConnected isContentEditable isDefaultNamespace isEqualNode \
    isPrototypeOf isSameNode isShown lang lastChild lastElementChild lastModified length \
    linkColor links localName location lookupNamespaceURI lookupPrefix matchParent matches \
    method moveBefore name namespaceURI nextElementSibling nextSibling noValidate nodeName \
    nodeType nodeValue nonce normalize off offsetHeight offsetLeft offsetParent offsetTop \
    offsetWidth on onClickEvent onNodeInserted onWindowMigrated onabort onanimationcancel \
    onanimationend onanimationiteration onanimationstart onauxclick onbeforecopy onbeforecut \
    onbeforeinput onbeforematch onbeforepaste onbeforetoggle onbeforexrselect onblur oncancel \
    oncanplay oncanplaythrough onchange onclick onclose oncommand \
    oncontentvisibilityautostatechange oncontextlost oncontextmenu oncontextrestored oncopy \
    oncuechange oncut ondblclick ondrag ondragend ondragenter ondragleave ondragover ondragstart \
    ondrop ondurationchange onemptied onended onerror onfocus onformdata onfreeze \
    onfullscreenchange onfullscreenerror ongotpointercapture oninput oninvalid onkeydown \
    onkeypress onkeyup onload onloadeddata onloadedmetadata onloadstart onlostpointercapture \
    onmousedown onmouseenter onmouseleave onmousemove onmouseout onmouseover onmouseup \
    onmousewheel onpaste onpause onplay onplaying onpointercancel onpointerdown onpointerenter \
    onpointerleave onpointerlockchange onpointerlockerror onpointermove onpointerout \
    onpointerover onpointerrawupdate onpointerup onprerenderingchange onprogress onratechange \
    onreadystatechange onreset onresize onresume onscroll onscrollend onscrollsnapchange \
    onscrollsnapchanging onsearch onsecuritypolicyviolation onseeked onseeking onselect \
    onselectionchange onselectstart onslotchange onstalled onsubmit onsuspend ontimeupdate \
    ontoggle ontransitioncancel ontransitionend ontransitionrun ontransitionstart \
    onvisibilitychange onvolumechange onwaiting onwebkitanimationend onwebkitanimationiteration \
    onwebkitanimationstart onwebkitfullscreenchange onwebkitfullscreenerror \
    onwebkittransitionend onwheel open outerHTML outerText ownerDocument parentElement \
    parentNode part pictureInPictureElement pictureInPictureEnabled plugins pointerLockElement \
    popover prefix prepend prerendering previousElementSibling previousSibling \
    propertyIsEnumerable queryCommandEnabled queryCommandIndeterm queryCommandState \
    queryCommandSupported queryCommandValue querySelector querySelectorAll readyState referrer \
    rel relList releaseEvents releasePointerCapture remove removeAttribute removeAttributeNS \
    removeAttributeNode removeChild removeClass removeEventListener replaceChild replaceChildren \
    replaceWith reportValidity requestFullscreen requestPointerLock requestStorageAccess \
    requestSubmit reset role rootElement scripts scroll scrollBy scrollHeight scrollIntoView \
    scrollIntoViewIfNeeded scrollLeft scrollTo scrollTop scrollWidth scrollingElement setAttr \
    setAttribute setAttributeNS setAttributeNode setAttributeNodeNS setAttrs setChildrenInPlace \
    setCssProps setCssStyles setHTML setHTMLUnsafe setPointerCapture setText shadowRoot show \
    showPopover slot spellcheck startViewTransition style styleSheets submit tabIndex tagName \
    target textContent timeline title toLocaleString toString toggle toggleAttribute toggleClass \
    togglePopover toggleVisibility translate trigger valueOf virtualKeyboardPolicy \
    visibilityState vlinkColor wasDiscarded webkitCancelFullScreen \
    webkitCurrentFullScreenElement webkitExitFullscreen webkitFullscreenElement \
    webkitFullscreenEnabled webkitHidden webkitIsFullScreen webkitMatchesSelector \
    webkitRequestFullScreen webkitRequestFullscreen webkitVisibilityState when win write writeln \
    writingSuggestions xmlEncoding xmlStandalone xmlVersion";

/// Names that the app acts on, and that the library therefore takes out of raw HTML. This is its list
/// as of issue #322, which may still change before that is merged. Only these, and in this case.
const CLASSES: &[&str] = &[
    "audio-embed",
    "canvas-embed",
    "contains-task-list",
    "copy-code-button",
    "embed-title",
    "external-link",
    "file-embed",
    "file-embed-icon",
    "file-embed-title",
    "footnote-backref",
    "footnote-link",
    "footnote-ref",
    "footnotes",
    "frontmatter",
    "image-embed",
    "inline-embed",
    "internal-embed",
    "internal-link",
    "is-checked",
    "math",
    "math-block",
    "math-inline",
    "media-embed",
    "mermaid",
    "node-insert-event",
    "pdf-embed",
    "tag",
    "task-list-item",
    "task-list-item-checkbox",
    "video-embed",
    "callout-body",
    "callout-title",
    "wikilink",
    "callout-abstract",
    "callout-bug",
    "callout-danger",
    "callout-example",
    "callout-failure",
    "callout-info",
    "callout-note",
    "callout-question",
    "callout-quote",
    "callout-success",
    "callout-tip",
    "callout-todo",
    "callout-warning",
    "note-html",
    "ns-highlighted-code",
    "editor-surface",
    "cm-lp-table-context-menu",
    "agent-notelink",
];
const DATA: &[&str] = &[
    "callout-fold",
    "footnote-id",
    "footref",
    "heading",
    "highlight",
    "href",
    "task",
    "tooltip-position",
    "fold",
    "path",
    "target",
    "note-target",
    "mode",
    "theme",
    "theme-switching",
    "tone",
    "toggle-task",
];
const ID_STARTS: [&str; 3] = ["__", "notesmithCaptures", "requestIdleCallback"];
/// Those of footnotes.
const FOOTNOTES: [&str; 2] = ["fn-", "fnref-"];

fn is_data_of_the_app(attribute: &str) -> bool {
    let data = attribute.strip_prefix("data-");
    data.is_some_and(|data| data.starts_with("ns-") || DATA.contains(&data))
}

fn is_name_of_the_app(class: &str) -> bool {
    class.starts_with("svelte-") || CLASSES.contains(&class)
}

/// Whether nothing but names of the app is missing.
fn are_classes_left(theirs: &str, ours: &str) -> bool {
    let left = |classes: &str| {
        let classes = classes.split_ascii_whitespace();
        classes.map(String::from).collect::<Vec<_>>()
    };
    let (theirs, ours) = (left(theirs), left(ours));
    let mut rest = ours.iter().peekable();
    let is_right = theirs
        .iter()
        .all(|class| rest.next_if(|next| *next == class).is_some() || is_name_of_the_app(class));
    is_right && rest.next().is_none() && ours.len() < theirs.len()
}

/// Whether Obsidian could have made this element of Markdown. Then a missing name is no approved
/// change but a mistake. If HTML in the note looks the same, nobody can tell, and it counts, too.
fn is_made_by_the_app(node: &Node) -> bool {
    // An element that Markdown makes has no other classes than those of Obsidian.
    let is_ours = |class: &str| {
        is_name_of_the_app(class)
            || class.starts_with("mod-")
            || class.starts_with("callout")
            || class.starts_with("markdown-")
            || class.starts_with("language-")
            || matches!(
                class,
                "is-loaded" | "interactive-child" | "bases-embed" | "has-list-bullet"
            )
    };
    let has = |name: &str| node.attr(name).is_some();
    node.classes().all(is_ours)
        && match node.name() {
            // Such a link of Markdown always has the name of the note twice.
            "a" if node.has_class("internal-link") => {
                node.attr("href").is_none() || node.attr("href") == node.attr("data-href")
            }
            "a" => has("class"),
            "li" => has("class") || has("data-footnote-id"),
            "input" | "ul" | "ol" | "sup" | "section" | "pre" | "button" | "span" | "div"
            | "img" => has("class"),
            "mark" => has("data-highlight"),
            name => matches!(name.as_bytes(), [b'h', b'1'..=b'6']) && has("data-heading"),
        }
}

/// Whether the candidate has nothing but declarations of Obsidian's, in the same order, and all that the library keeps.
fn is_allowed_style(element: &str, theirs: &str, ours: &str) -> bool {
    let (theirs, ours) = (declarations(theirs), declarations(ours));
    // The last one of a property wins, also of one that is a part of another, such as `margin-top`.
    let mut rest = ours.iter().peekable();
    let is_right = theirs
        .iter()
        .all(|it| rest.next_if(|next| *next == it).is_some() || !is_kept(element, &it.0, &it.1));
    is_right && rest.next().is_none() && ours.len() < theirs.len()
}

/// Name and value of each, in their order. How many spaces there are means nothing, except in a text in quotes.
fn declarations(style: &str) -> Vec<(String, String)> {
    let mut parts = vec![String::new()];
    let mut quote = None;
    let mut chars = style.chars();
    while let Some(char) = chars.next() {
        let part = parts.last_mut().expect("there is always one");
        match (quote, char) {
            (None, ';') => {
                parts.push(String::new());
                continue;
            }
            (None, _) if char.is_ascii_whitespace() => {
                if !part.is_empty() && !part.ends_with(' ') {
                    part.push(' ');
                }
                continue;
            }
            (None, '"' | '\'') => quote = Some(char),
            (Some(open), _) if open == char => quote = None,
            _ => {}
        }
        part.push(char);
        if char == '\\' {
            part.extend(chars.next());
        }
    }
    let parts = parts.iter().map(|part| part.trim_matches(' '));
    parts
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (name, value) = part.split_once(':').unwrap_or((part, ""));
            let name = name.trim_end_matches(' ').to_ascii_lowercase();
            (name, value.trim_start_matches(' ').to_string())
        })
        .collect()
}

/// The properties of text, colour, size and space.
const STYLES: &[&str] = &[
    "color",
    "background",
    "background-color",
    "border",
    "border-bottom",
    "border-left",
    "border-right",
    "border-top",
    "border-color",
    "border-style",
    "border-width",
    "border-bottom-color",
    "border-bottom-style",
    "border-bottom-width",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "border-collapse",
    "border-radius",
    "border-spacing",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "line-height",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-transform",
    "vertical-align",
    "white-space",
    "width",
    "word-break",
    "word-spacing",
    // Only for images and the like.
    "height",
    "max-height",
];

/// Whether this stays. If not, it goes. What is approved is in docs/obsidian-differences.md: only text, colour, size and
/// space count, and sizes only up to about 1,000 pixels. The properties and numbers are how the library does that.
fn is_kept(element: &str, name: &str, value: &str) -> bool {
    is_known_style(element, name) && is_plain(value)
}

fn is_known_style(element: &str, name: &str) -> bool {
    let is_sized = matches!(element, "img" | "video" | "audio");
    STYLES.contains(&name) && (is_sized || !matches!(name, "height" | "max-height"))
}

/// The functions of these are kept.
const COLOURS: &[&str] = &[
    "rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch",
];

/// The largest number with each unit.
const SIZES: &[(&str, f64)] = &[
    ("", 1000.0),
    ("px", 1000.0),
    ("%", 1000.0),
    ("pt", 750.0),
    ("mm", 260.0),
    ("ch", 120.0),
    ("ex", 120.0),
    ("pc", 62.0),
    ("em", 60.0),
    ("rem", 60.0),
    ("cm", 26.0),
    ("in", 10.0),
];

/// Whether a value has only words, colours, texts and numbers, none of them negative or too large.
fn is_plain(value: &str) -> bool {
    let mut rest = value.trim();
    if rest.is_empty() {
        return false;
    }
    while let Some(first) = rest.chars().next() {
        let length = match first {
            // One of `!important`.
            ' ' | ',' | '/' | '!' => 1,
            '\'' | '"' => match rest[1..].find(first) {
                Some(end) if !rest[1..=end].contains(['\\', '(', '<', ';']) => end + 2,
                _ => return false,
            },
            _ => {
                let start = first.len_utf8();
                let end = rest[start..].find([' ', ',', '/', '!', '\'', '"', '(', '#']);
                end.map_or(rest.len(), |end| end + start)
            }
        };
        let word = &rest[..length];
        rest = &rest[length..];
        let is_all = |is_right: fn(char) -> bool| word[1..].chars().all(is_right);
        let is_right = match first {
            ' ' | ',' | '/' | '!' | '\'' | '"' => true,
            '#' => is_all(|char| char.is_ascii_hexdigit()),
            '0'..='9' | '.' => is_small_number(word),
            'a'..='z' | 'A'..='Z' if rest.starts_with('(') => {
                let is_colour = COLOURS.contains(&word.to_ascii_lowercase().as_str());
                let Some(end) = rest.find(')') else {
                    return false;
                };
                let is_simple = |char: char| {
                    char.is_ascii_alphanumeric() || matches!(char, ' ' | '.' | ',' | '%' | '/')
                };
                let inside = &rest[1..end];
                rest = &rest[end + 1..];
                is_colour && inside.chars().all(is_simple)
            }
            'a'..='z' | 'A'..='Z' => is_all(|char| char.is_ascii_alphanumeric() || char == '-'),
            _ => false,
        };
        if !is_right {
            return false;
        }
    }
    true
}

fn is_small_number(word: &str) -> bool {
    let end = word.find(|char: char| !char.is_ascii_digit() && char != '.');
    let (number, unit) = word.split_at(end.unwrap_or(word.len()));
    let unit = unit.to_ascii_lowercase();
    let most = SIZES.iter().find(|(name, _)| *name == unit);
    let number = number.parse::<f64>().ok();
    number
        .zip(most)
        .is_some_and(|(number, (_, most))| number <= *most)
}
