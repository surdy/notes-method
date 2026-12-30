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
use std::collections::BTreeSet;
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

    /// Whether this image is surely of a tag in the note around it. Markdown needs `![` for one, so where that is
    /// anywhere, code and comments too, it could be of Markdown, and counts.
    fn has_as_html(&self, page: &Tree, image: usize) -> bool {
        let src = embed_around(page, image).and_then(|embed| page[embed].attr("src"));
        let name = src.and_then(|src| src.split('#').next());
        let name = name_of_note(name.unwrap_or_default());
        let others = self.others.iter();
        let texts: Vec<&str> = others
            .filter(|(path, _)| name_of_note(path) == name)
            .map(|(_, text)| &**text)
            .chain(name.is_empty().then_some(&*self.note))
            .collect();
        let image = &page[image];
        let is_same = |tag: &Node| is_of_tag(image, tag) && has_all_of_tag(image, tag);
        !texts.is_empty()
            && texts
                .iter()
                .all(|text| !text.contains("![") && tags_of(text).iter().any(is_same))
    }
}

/// An element, without what is in it, for each place where a browser could read one if it began right there. Which of
/// these are in code or in a comment, nothing here tells: a parser that reads all of the note sees nothing behind a
/// `<title>` in code. A tag in a quote can go on over lines with its signs, so the note is read without them, too.
fn tags_of(note: &str) -> Vec<Node> {
    let lines = note.split('\n');
    let without_signs: Vec<&str> = lines
        .map(|line| line.trim_start_matches([' ', '\t', '>']))
        .collect();
    let without_signs = without_signs.join("\n");
    let mut tags = Vec::new();
    for note in [note, &without_signs] {
        for (at, _) in note.match_indices('<') {
            let rest = &note[at + 1..];
            if !rest.starts_with(|char: char| char.is_ascii_alphabetic()) {
                continue;
            }
            let is_end = |char: char| char.is_ascii_whitespace() || matches!(char, '/' | '>');
            let (name, rest) = rest.split_at(rest.find(is_end).unwrap_or(rest.len()));
            // A cell, for example, would be nothing without its table.
            let element =
                end_of_start(rest).and_then(|end| parse(&format!("<b{}", &rest[..end])).ok());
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
    }
    tags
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
    let evidence = Evidence::of(notes, &obsidian);
    // Every rule takes something away, so this ends. It only must not take long.
    for _ in 0..MOST_CHANGES {
        let Some(at) = first_difference(&obsidian, &candidate) else {
            break;
        };
        let Some(why) = at_place(notes, &evidence, &mut obsidian, &mut candidate, at) else {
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
        "dir" => !is_direction(value),
        idle if is_idle(name, idle) => !is_right(is_made),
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
                    .any(|declaration| declaration.fate_on(name) != Fate::Stays)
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
                || is_other_data(node) && !notes.has_as_html(candidate, at)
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

/// Whether the image also has all that the tag has, but for what the library drops of one. It drops more, but odd things,
/// with which an image only counts without need.
fn has_all_of_tag(node: &Node, tag: &Node) -> bool {
    let Data::Element { attrs, .. } = &tag.data else {
        return false;
    };
    attrs.iter().all(|(name, written)| {
        let has_it = |ours: &str| match name.as_str() {
            "class" => are_words_of(written, ours),
            "style" => {
                let ours = declarations(ours);
                declarations(written).iter().all(|it| ours.contains(it))
            }
            // `is_of_tag` compares the rest.
            _ => true,
        };
        let is_dropped = is_acting(name, written) || name == "name" || name.starts_with("on");
        is_dropped || node.attr(name).is_some_and(has_it)
    })
}

/// What the library adds to an element so that a table in it can scroll.
fn is_scrolling(declaration: &Declaration) -> bool {
    declaration.name == "overflow-x"
        && matches!(&*declaration.value, [Css::Word(value)] if value == "auto")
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
/// The title `Note` that Obsidian makes of `[!note]` is told, too: nothing here knows whether the note has that title.
pub fn lost_below_limit(obsidian: &Tree, candidate: &Tree) -> Option<Difference> {
    let letters = |tree: &Tree| {
        let texts = tree.iter().filter_map(|node| match &node.data {
            Data::Text(text) => Some(text.as_str()),
            _ => None,
        });
        let letters = texts.flat_map(str::chars);
        letters
            .filter(|char| char.is_alphanumeric())
            .collect::<Vec<_>>()
    };
    let mut ours = letters(candidate).into_iter();
    let is_there = letters(obsidian)
        .into_iter()
        .all(|char| ours.any(|our| our == char));
    (!is_there)
        .then(|| compare::html(obsidian, candidate))
        .flatten()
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
        let new = if matches!(
            tag.attribute("class"),
            Some("webview-frame" | "webview-frame node-insert-event")
        ) {
            let inside = next_tag(html, at);
            // Obsidian only fills it when it is seen, which it is not in closed details.
            let is_empty = inside
                .as_ref()
                .is_some_and(|inside| inside.is_end && inside.text.start == at);
            match inside.filter(|inside| inside.name == "webview") {
                Some(view) => view
                    .attribute("src")
                    .map(|src| format!("<iframe src=\"{src}\"></iframe>")),
                None => is_empty.then(|| format!("<iframe {NOT_SEEN}=\"\"></iframe>")),
            }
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
    // Of each such paragraph, where its first table starts, where it ends, and where its name does if there is nothing else in it.
    let mut found: Vec<(usize, Range<usize>, Option<usize>)> = Vec::new();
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
        let name = start.start + "<p".len();
        let is_alone = (start.end..tag.text.start) == tables && !ended.is_other_between_tables;
        if is_alone {
            if let Some((place, style)) = ended.tag.find("style") {
                let place = start.start + place.start..start.start + place.end;
                if style == SCROLLS {
                    changes.push((place, format!("{SCROLLED}=\"\"")));
                } else if let Some(rest) = style.strip_suffix(SCROLLS)
                    && let Some(rest) = rest.strip_suffix(' ').filter(|rest| rest.ends_with(';'))
                {
                    changes.push((place, format!("style=\"{rest}\" {SCROLLED}=\"\"")));
                }
            }
        }
        changes.push((tables.start..tables.start, "</p>".to_string()));
        found.push((tables.start, tag.text, is_alone.then_some(name)));
    }
    found.sort_by_key(|(table, ..)| *table);
    for (number, (_, end, name)) in found.into_iter().enumerate() {
        changes.push((end, format!("<p {BEHIND_TABLE}=\"{number}\"></p>")));
        changes.extend(name.map(|at| (at..at, format!(" {ONLY_A_TABLE}=\"{number}\""))));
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

/// Marks a frame that Obsidian has not filled yet, so that its address is not there.
const NOT_SEEN: &str = "not-seen";
/// Marks the empty paragraph that a `</p>` makes behind a table, with the number of the first table among all such. No
/// note has this attribute on Obsidian's page.
const BEHIND_TABLE: &str = "behind-table";
/// Marks the paragraph around a table that is all there is in it, with the same number.
const ONLY_A_TABLE: &str = "only-a-table";
/// Marks one that Obsidian lets scroll.
const SCROLLED: &str = "scrolled";

/// Whether the candidate has such a paragraph, which may have the direction of any other or not. Obsidian's may have
/// the one of the table in it, and says nothing for the candidate's, which is empty. Not if the
/// direction can be one of the note, as that one may be lost.
fn is_around_table(theirs: &Node, ours: &Node, is_from_note: impl Fn() -> bool) -> bool {
    let is_marked = theirs.attr(BEHIND_TABLE).is_some() || theirs.attr(ONLY_A_TABLE).is_some();
    let plain = |node: &Node, directions: &[&str]| {
        let mut node = without(
            &without(&without(node, BEHIND_TABLE), ONLY_A_TABLE),
            SCROLLED,
        );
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

/// Whether the candidate has the direction that the note gives this paragraph. Obsidian writes the one of the table over
/// it. The candidate's paragraph is empty, so that it does nothing.
fn has_own_direction(of_note: &Node, theirs: &Node, ours: &Node) -> bool {
    let direction = ours.attr("dir").filter(|value| is_direction(value));
    direction.is_some()
        && of_note.attr("dir") == direction
        && without(&without(&without(theirs, ONLY_A_TABLE), SCROLLED), "dir")
            == without(ours, "dir")
}

/// This paragraph of Obsidian's page with the style that the note gives it, if the candidate has that, and if Obsidian lets
/// the paragraph scroll, so that its browser has written the same style anew.
fn with_own_style(of_note: &Node, theirs: &Node, ours: &Node) -> Option<Node> {
    let style = ours.attr("style")?;
    let (before, after) = (theirs.attr("style")?, declarations(style));
    let is_same = theirs.attr(SCROLLED).is_some()
        && before != style
        && declarations(of_note.attr("style")?) == after
        && are_anew(&declarations(before), &after);
    let mut new = theirs.clone();
    if let Data::Element { attrs, .. } = &mut new.data {
        attrs.insert("style".to_string(), style.to_string());
    }
    is_same.then_some(new)
}

/// What the note says of the page, collected once.
struct Evidence {
    tags: Vec<Node>,
    /// By the numbers in `BEHIND_TABLE` and `ONLY_A_TABLE`.
    paragraphs: Vec<Option<Paragraph>>,
    /// Whether every frame of the note is one of the page, so that none is in code, and none of the page is written by hand.
    are_all_frames_on_page: bool,
}

/// One of HTML in the note that a table ends, as a browser reads it.
struct Paragraph {
    paragraph: Node,
    /// What is between it and the table, because it is in the table, but in no cell.
    moved: String,
    /// Whether a `</p>` behind the table makes an empty paragraph.
    has_end: bool,
}

impl Evidence {
    fn of(notes: &Notes, obsidian: &Tree) -> Self {
        let tags = notes.tags(obsidian);
        let written = parse(&notes.note).unwrap_or_default();
        let frames = frames_in_details(obsidian);
        let is_by_hand = |tag: &Node| tag.has_class("webview-frame");
        Self {
            paragraphs: paragraphs_of(&written, obsidian).unwrap_or_default(),
            are_all_frames_on_page: frames == frames_in_details(&written)
                && !obsidian.iter().any(|node| node.has_class("internal-embed"))
                && !tags.iter().any(is_by_hand),
            tags,
        }
    }

    /// The paragraph of the note that this one of Obsidian's page is, or that it is behind.
    fn around(&self, node: Option<&Node>) -> Option<&Paragraph> {
        let node = node?;
        let number = node.attr(BEHIND_TABLE).or(node.attr(ONLY_A_TABLE))?;
        self.paragraphs.get(number.parse::<usize>().ok()?)?.as_ref()
    }
}

/// Of all frames, in their order, whether each is in details.
fn frames_in_details(tree: &Tree) -> Vec<bool> {
    let frames = (0..tree.len()).filter(|&at| tree[at].name() == "iframe");
    let is_in = |at| around(tree, at, |node| node.name() == "details").is_some();
    frames.map(is_in).collect()
}

/// The paragraphs around tables on Obsidian's page, in the order of the tables, as the note has them. None if the
/// note has more or fewer, and none for one with other elements or another text up to the end of the table.
fn paragraphs_of(note: &Tree, obsidian: &Tree) -> Option<Vec<Option<Paragraph>>> {
    let behind: Vec<usize> = (0..obsidian.len())
        .filter(|&at| obsidian[at].attr(BEHIND_TABLE).is_some())
        .collect();
    if behind.is_empty() {
        return None;
    }
    let ends = subtree_ends(note);
    let tables = (0..note.len()).filter(|&at| note[at].name() == "table");
    let of_note: Vec<(usize, usize)> = tables
        .filter_map(|table| {
            let start = sibling_before(note, table, &["p", "table"])?;
            (note[start].name() == "p").then_some((start, table))
        })
        .collect();
    if of_note.len() != behind.len() {
        return None;
    }
    let their_ends = subtree_ends(obsidian);
    let mut all: Vec<Option<Paragraph>> = of_note.iter().map(|_| None).collect();
    for end in behind {
        let number: usize = obsidian[end].attr(BEHIND_TABLE)?.parse().ok()?;
        let (start, table) = *of_note.get(number)?;
        let theirs = sibling_before(obsidian, end, &["p"])?;
        let first =
            siblings(obsidian, &their_ends, theirs).find(|&at| obsidian[at].name() == "table")?;
        let is_same = names_and_texts(&note[start + 1..ends[table]])
            == names_and_texts(&obsidian[theirs + 1..their_ends[first]]);
        let next = siblings(note, &ends, table).find(|&at| note[at].name() == "p");
        all[number] = is_same.then(|| Paragraph {
            paragraph: note[start].clone(),
            moved: names_and_texts(&note[ends[start]..table]),
            has_end: next.is_some_and(|next| ends[next] == next + 1),
        });
    }
    Some(all)
}

/// The next one before this with one of these names, in the same element.
fn sibling_before(tree: &Tree, at: usize, names: &[&str]) -> Option<usize> {
    let depth = tree[at].depth;
    let mut before = (0..at).rev().take_while(|&at| tree[at].depth >= depth);
    before.find(|&at| tree[at].depth == depth && names.contains(&tree[at].name()))
}

/// All behind this one in the same element.
fn siblings<'a>(tree: &'a Tree, ends: &'a [usize], at: usize) -> impl Iterator<Item = usize> + 'a {
    let depth = tree[at].depth;
    let next = move |at: usize| {
        Some(ends[at]).filter(|&at| tree.get(at).is_some_and(|node| node.depth == depth))
    };
    std::iter::successors(next(at), move |&at| next(at))
}

/// In one text, without white space and comments.
fn names_and_texts(nodes: &[Node]) -> String {
    let all = nodes.iter().map(|node| match &node.data {
        Data::Text(text) => text.split_whitespace().collect(),
        Data::Comment(_) => String::new(),
        Data::Element { name, .. } => format!("<{name}>"),
    });
    all.collect()
}

/// What is in a table but in no cell comes before the table. In Obsidian that is in the paragraph around the table, and
/// here behind it. Only if a browser that reads the note has just that between the two.
fn move_out_of_table(
    evidence: &Evidence,
    obsidian: &mut Tree,
    candidate: &Tree,
    at: usize,
) -> Option<()> {
    let paragraph = around(obsidian, at, |node| node.name() == "p")?;
    let depth = obsidian[paragraph].depth;
    let end = subtree_ends(obsidian)[paragraph];
    let mut behind = obsidian[end..]
        .iter()
        .take_while(|node| node.depth >= depth)
        .filter(|node| node.depth == depth);
    let next = behind.find(|node| node.name() == "p")?;
    let between = &evidence.around(Some(next))?.moved;
    let ours = subtree_ends(candidate).get(paragraph).copied()?;
    let table = (ours..candidate.len())
        .take_while(|&at| candidate[at].depth >= depth)
        .find(|&at| candidate[at].depth == depth && candidate[at].name() == "table")?;
    let moved = names_and_texts(&candidate[ours..table]);
    let mut inside = candidate[paragraph + 1..table].to_vec();
    let seam = ours - paragraph - 1;
    for node in &mut inside[seam..] {
        node.depth += 1;
    }
    join_texts(&mut inside, seam);
    let is_right = !moved.is_empty() && moved == *between && inside == obsidian[paragraph + 1..end];
    is_right.then(|| {
        obsidian.splice(
            paragraph + 1..end,
            candidate[paragraph + 1..table].iter().cloned(),
        );
    })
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
    evidence: &Evidence,
    obsidian: &mut Tree,
    candidate: &mut Tree,
    at: usize,
) -> Option<String> {
    let note = &*notes.note;
    let tags = &*evidence.tags;
    if let Some(select) = around(obsidian, at, |node| node.name() == "select") {
        if keep_choices(obsidian, select) {
            return why("select with more than choices");
        }
    }
    let is_there = candidate.get(at).is_some_and(|ours| ours.name() == "p");
    if obsidian.get(at)?.attr(BEHIND_TABLE).is_some()
        && !is_there
        && evidence
            .around(obsidian.get(at))
            .is_some_and(|it| !it.has_end)
    {
        remove(obsidian, at);
        return why("table in a paragraph");
    }
    if move_out_of_table(evidence, obsidian, candidate, at).is_some() {
        return why("table in a paragraph");
    }
    let theirs = obsidian.get(at)?;
    if let Some(ours) = candidate.get(at) {
        let of_note = evidence.around(Some(theirs)).map(|it| &it.paragraph);
        if of_note.is_some_and(|of_note| has_own_direction(of_note, theirs, ours)) {
            obsidian[at] = ours.clone();
            return why("table in a paragraph");
        }
        if let Some(new) = of_note.and_then(|of_note| with_own_style(of_note, theirs, ours)) {
            obsidian[at] = new;
            return why(ANEW);
        }
        let is_from_note = || notes.any_at(obsidian, at, may_have_direction);
        let is_behind = theirs.attr(BEHIND_TABLE).is_some();
        let is_too_many = is_behind && evidence.around(Some(theirs)).is_some_and(|it| !it.has_end);
        if !is_too_many && is_around_table(theirs, ours, is_from_note) {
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
            && is_link_of(
                evidence,
                &candidate[at..subtree_ends(candidate)[at]],
                obsidian,
                at,
            )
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
        "iframe"
            if is_in(note, "<iframe")
                && is_without_address(&obsidian[at])
                && obsidian[at].attr(NOT_SEEN).is_none() =>
        {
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
            (text == value || text == value.trim_ascii())
                && (address == src || Some(address.as_str()) == host || in_ascii(&address) == src)
        }
        "class" => value == "external-link",
        "rel" => value == "noopener nofollow",
        "target" => value == "_blank",
        _ => false,
    };
    is_web(&src.as_str()) && name == "a" && attrs.len() == 4 && attrs.iter().all(is_right)
}

/// Whether this links to the frame that Obsidian has at this place. If that has no address yet, only if all frames of the
/// note have this one.
fn is_link_of(evidence: &Evidence, link: &[Node], obsidian: &Tree, at: usize) -> bool {
    let frame = &obsidian[at];
    if frame.attr(NOT_SEEN).is_none() {
        return is_link_to(link, frame);
    }
    let mut frames = evidence.tags.iter().filter(|tag| tag.name() == "iframe");
    around(obsidian, at, |node| node.name() == "details").is_some()
        && evidence.are_all_frames_on_page
        && frames.all(|frame| is_link_to(link, frame))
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
            "style" if is_free && ours.is_some_and(|ours| is_written_anew(value, ours)) => ANEW,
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
            "dir" if is_free && is_gone && !is_direction(value) => "direction that does not exist",
            idle if is_free && is_gone && is_idle(name, idle) => "attribute without an effect",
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
                    // A browser writes all of it anew if Obsidian lets the element scroll, such as `outline-offset: 0` as
                    // `outline-offset: 0px`, but it leaves the names.
                    let ours = declarations(ours.map_or("", String::as_str));
                    let theirs = declarations(value);
                    let mut gone = theirs.iter().filter(|it| !ours.contains(it));
                    let written = declarations(written);
                    let is_anew = why == ANEW;
                    let mut other = ours
                        .iter()
                        .filter(|it| is_anew && !is_scrolling(it) || !theirs.contains(it));
                    gone.all(|gone| written.iter().any(|it| it.name == gone.name))
                        && other.all(|it| written.contains(it))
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

/// In any capitals, but a browser takes no spaces around it.
fn is_direction(value: &str) -> bool {
    ["ltr", "rtl", "auto"]
        .iter()
        .any(|direction| direction.eq_ignore_ascii_case(value))
}

/// Whether the attribute has no effect on this element of HTML. Only those that broken tags have, such as
/// `<p <img src="a.png">`.
fn is_idle(element: &str, name: &str) -> bool {
    let with_it: &[&str] = match name {
        "src" => &[
            "img", "audio", "video", "source", "track", "embed", "iframe", "frame", "input",
            "script", "webview",
        ],
        "href" => &["a", "area", "link", "base"],
        _ => return false,
    };
    !element.contains(':') && !with_it.contains(&element)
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
    let is_anew = lets_scroll(&theirs) && lets_scroll(&ours);
    let is_same = |it: &Declaration, our: &Declaration| it == our || is_anew && is_anew_of(it, our);
    // The last one of a property wins, also of one that is a part of another, such as `margin-top`.
    let mut rest = ours.iter().peekable();
    let is_right = theirs.iter().all(|it| {
        rest.next_if(|our| is_same(it, our)).is_some() || it.fate_on(element) == Fate::Goes
    });
    is_right && rest.next().is_none() && ours.len() < theirs.len()
}

const ANEW: &str = "style that a browser writes anew";

/// Obsidian lets what is around a table scroll. With that a browser writes the whole style anew, such as `#888` as
/// `rgb(136, 136, 136)`. Whether both say the same, one by one.
fn is_written_anew(theirs: &str, ours: &str) -> bool {
    let (theirs, ours) = (declarations(theirs), declarations(ours));
    lets_scroll(&theirs) && are_anew(&theirs, &ours)
}

fn are_anew(theirs: &[Declaration], ours: &[Declaration]) -> bool {
    let mut pairs = theirs.iter().zip(ours);
    theirs.len() == ours.len() && pairs.all(|(theirs, ours)| is_anew_of(theirs, ours))
}

fn lets_scroll(style: &[Declaration]) -> bool {
    style.last().is_some_and(is_scrolling)
}

/// Only for colours with a `#`, for a 0 without a unit, and for capitals. A browser also makes other values shorter or
/// longer, which counts.
fn is_anew_of(theirs: &Declaration, ours: &Declaration) -> bool {
    if theirs == ours {
        return true;
    }
    let mut rest = &*theirs.value;
    let mut all = ours.value.iter();
    let is_same = all.all(|part| {
        let length = match part {
            Css::Hash(colour) => length_of_colour(rest, colour),
            Css::Word(word) => match rest.first() {
                Some(Css::Word(anew)) => (*anew == word.to_ascii_lowercase()).then_some(1),
                _ => None,
            },
            Css::Number { number, unit, .. } if *number == 0.0 && unit.is_empty() => {
                let is_zero = |anew: &Css| {
                    matches!(anew, Css::Number { number, unit, .. }
                        if *number == 0.0 && matches!(&**unit, "" | "px"))
                };
                rest.first().is_some_and(is_zero).then_some(1)
            }
            part => (rest.first() == Some(part)).then_some(1),
        };
        rest = &rest[length.unwrap_or(0)..];
        length.is_some()
    });
    is_same && rest.is_empty() && theirs.name == ours.name && !ours.name.starts_with("--")
}

/// How many parts are this colour, written with `rgb` or `rgba`.
fn length_of_colour(css: &[Css], colour: &str) -> Option<usize> {
    let digits: Option<Vec<u32>> = colour.chars().map(|char| char.to_digit(16)).collect();
    let digits = digits?;
    let parts: Vec<u32> = match digits.len() {
        3 | 4 => digits.iter().map(|digit| digit * 17).collect(),
        6 | 8 => digits
            .chunks(2)
            .map(|pair| pair[0] * 16 + pair[1])
            .collect(),
        _ => return None,
    };
    let is_clear = parts.get(3).is_some_and(|alpha| *alpha < 255);
    let (name, count) = if is_clear { ("rgba", 4) } else { ("rgb", 3) };
    let mut css = css.iter();
    if css.next() != Some(&Css::Function(name.to_string())) {
        return None;
    }
    for (at, part) in parts[..count].iter().enumerate() {
        let Some(Css::Number {
            is_negative: false,
            number,
            unit,
            ..
        }) = css.next()
        else {
            return None;
        };
        // The last one is a share of 1, with three digits at most.
        let number = if at == 3 {
            (number * 255.0).round()
        } else {
            *number
        };
        let sign = if at + 1 == count { ')' } else { ',' };
        if !unit.is_empty() || number != f64::from(*part) || css.next() != Some(&Css::Sign(sign)) {
            return None;
        }
    }
    Some(1 + 2 * count)
}

/// One of a style, as a browser reads it. Comments are not in it, and spaces only where they mean something.
#[derive(PartialEq, Debug)]
struct Declaration {
    /// In small letters. Empty if no browser can read this one.
    name: String,
    value: Vec<Css>,
}

/// All of a style, in their order.
fn declarations(style: &str) -> Vec<Declaration> {
    let mut all = Vec::new();
    let mut rest = Vec::new();
    // What closes the brackets that are open. A `;` in brackets ends nothing.
    let mut open = Vec::new();
    for part in css_of(style).into_iter().chain([Css::Sign(';')]) {
        match part {
            Css::Function(_) | Css::Sign('(') => open.push(')'),
            Css::Sign('[') => open.push(']'),
            Css::Sign('{') => open.push('}'),
            Css::Sign(sign) if open.last() == Some(&sign) => {
                open.pop();
            }
            Css::Sign(';') if open.is_empty() => {
                all.extend(declaration_of(std::mem::take(&mut rest)));
                continue;
            }
            _ => {}
        }
        rest.push(part);
    }
    // What is not closed ends with the style. The last part is the `;` from above.
    rest.pop();
    all.extend(declaration_of(rest));
    all
}

fn has_declaration(style: &str) -> bool {
    let is_readable = |it: &Declaration| !it.name.is_empty() && !it.value.is_empty();
    declarations(style).iter().any(is_readable)
}

fn declaration_of(mut parts: Vec<Css>) -> Option<Declaration> {
    if let [Css::Word(name), Css::Sign(':'), ..] = &*parts {
        let name = name.to_ascii_lowercase();
        parts.drain(..2);
        return Some(Declaration { name, value: parts });
    }
    (!parts.is_empty()).then(|| Declaration {
        name: String::new(),
        value: parts,
    })
}

/// The properties of text, colour, size, space, columns and the bullets of lists, and how an image fits.
const STYLES: &str = "\
    accent-color background background-color background-image border border-block border-block-color \
    border-block-end border-block-end-color border-block-end-style border-block-end-width \
    border-block-start border-block-start-color border-block-start-style border-block-start-width \
    border-block-style border-block-width border-bottom border-bottom-color border-bottom-left-radius \
    border-bottom-right-radius border-bottom-style border-bottom-width border-collapse border-color \
    border-end-end-radius border-end-start-radius border-inline border-inline-color border-inline-end \
    border-inline-end-color border-inline-end-style border-inline-end-width border-inline-start \
    border-inline-start-color border-inline-start-style border-inline-start-width border-inline-style \
    border-inline-width border-left border-left-color border-left-style border-left-width border-radius \
    border-right border-right-color border-right-style border-right-width border-spacing \
    border-start-end-radius border-start-start-radius border-style border-top border-top-color \
    border-top-left-radius border-top-right-radius border-top-style border-top-width border-width \
    box-sizing color column-count column-gap columns direction font font-family font-kerning font-size \
    font-stretch font-style font-variant font-variant-alternates font-variant-caps \
    font-variant-east-asian font-variant-ligatures font-variant-numeric font-variant-position \
    font-weight gap hyphens inline-size letter-spacing line-break line-height list-style \
    list-style-image list-style-position list-style-type margin margin-block margin-block-end \
    margin-block-start margin-bottom margin-inline margin-inline-end margin-inline-start margin-left \
    margin-right margin-top max-inline-size max-width min-block-size min-height min-inline-size \
    min-width object-fit opacity overflow-wrap padding padding-block padding-block-end \
    padding-block-start padding-bottom padding-inline padding-inline-end padding-inline-start \
    padding-left padding-right padding-top row-gap tab-size text-align text-align-last text-decoration \
    text-decoration-color text-decoration-line text-decoration-skip-ink text-decoration-style \
    text-indent text-justify text-shadow text-transform text-underline-position text-wrap text-wrap-mode \
    text-wrap-style unicode-bidi vertical-align white-space white-space-collapse width word-break \
    word-spacing word-wrap";

/// These go, because docs/obsidian-differences.md names them, with a `*` for all that begin so. All others that are not in
/// `STYLES` are open.
const GOES: &str = "\
    aspect-ratio box-shadow display float font-size-adjust outline outline-color outline-offset \
    outline-style outline-width writing-mode zoom \
    \
    flex* order grid* justify-* align-* place-* -webkit-box-* column-width column-height column-wrap \
    column-rule* column-fill column-span text-decoration-thickness text-decoration-skip \
    text-decoration-inset text-underline-offset text-emphasis* -webkit-text-stroke* \
    -webkit-text-fill-color font-feature-settings font-variation-settings font-synthesis* font-palette \
    font-optical-sizing font-language-override font-variant-emoji font-width font-smooth \
    -webkit-font-smoothing -moz-osx-font-smoothing text-rendering text-size-adjust text-overflow \
    line-clamp text-orientation text-combine-upright text-box* text-autospace text-spacing-trim \
    text-align-all hyphenate-* hanging-punctuation ruby-* quotes caret-color color-scheme \
    scrollbar-color print-color-adjust forced-color-adjust -webkit-tap-highlight-color fill* stroke* \
    stop-* flood-* lighting-color paint-order color-interpolation* marker* vector-effect shape-rendering \
    text-anchor dominant-baseline alignment-baseline baseline-shift background-size background-position* \
    background-repeat* background-clip background-origin background-attachment background-blend-mode \
    border-image* box-decoration-break caption-side table-layout empty-cells counter-* content \
    initial-letter* orphans widows object-position image-rendering image-orientation appearance resize \
    field-sizing cursor scrollbar-width scrollbar-gutter position* top right bottom left inset* z-index \
    clear isolation transform* translate scale rotate perspective* backface-visibility offset* \
    shape-outside shape-margin shape-image-threshold margin-trim anchor-* overflow overflow-x overflow-y \
    overflow-block overflow-inline overflow-clip-margin overflow-anchor overscroll-behavior* clip \
    clip-path clip-rule visibility content-visibility mask* contain contain-* container* \
    -webkit-text-security filter backdrop-filter mix-blend-mode transition* animation* scroll-* \
    timeline-scope view-timeline* view-transition-* will-change all pointer-events user-select \
    touch-action -webkit-user-drag -webkit-user-modify -webkit-touch-callout break-* page-break-* page \
    size speak* --* mso-* tab-stops panose-1 ime-mode layout-grid* -webkit-margin-* -webkit-padding-*";

/// These only stay for images, sound, video, lines and some fields.
const HEIGHTS: &[&str] = &["height", "max-height", "block-size", "max-block-size"];
const WITH_HEIGHT: &[&str] = &["img", "audio", "video", "hr", "input", "progress", "meter"];

#[derive(PartialEq, Clone, Copy, Debug)]
enum Fate {
    Stays,
    Goes,
    /// docs/obsidian-differences.md does not say. So it counts if the library drops it, and also if it does not.
    Open,
}

impl Declaration {
    /// By difference 2 and "Styles that go" in docs/obsidian-differences.md. One reason to go is enough.
    fn fate_on(&self, element: &str) -> Fate {
        let is_in = |names: &str, name: &str| {
            names.split(' ').any(|it| match it.strip_suffix('*') {
                Some(start) => name.starts_with(start),
                None => it == name,
            })
        };
        let name = &*self.name;
        let has = |signs: &[char]| {
            let mut parts = self.value.iter();
            parts.any(|part| matches!(part, Css::Sign(sign) if signs.contains(sign)))
        };
        // A browser can go on right behind a `}` there, so that more than this one would go.
        // Nor does the document say what is right if a missing quote takes the next declaration with it.
        let takes_more = |part: &Css| matches!(part, Css::Unclosed(text) if has_declaration(text));
        if has(&['{']) || self.value.iter().any(takes_more) {
            return Fate::Open;
        }
        // Such as `-moz-columns`. All of these go.
        let is_known = |name: &str| is_in(GOES, name) || is_in(STYLES, name);
        let has_prefix = ["-webkit-", "-moz-", "-ms-", "-o-"]
            .iter()
            .any(|start| name.strip_prefix(start).is_some_and(is_known));
        let is_height = HEIGHTS.contains(&name);
        if is_in(GOES, name)
            || has_prefix
            || is_height && !WITH_HEIGHT.contains(&element)
            || is_bad_value(name, &self.value)
        {
            Fate::Goes
        } else if has(&['\'', '"']) {
            // The document says nothing about a text that does not end on its line.
            Fate::Open
        } else if name.is_empty() {
            Fate::Goes
        } else if is_height || is_in(STYLES, name) {
            Fate::Stays
        } else {
            Fate::Open
        }
    }
}

/// The functions of these are kept.
const COLOURS: &[&str] = &[
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "hwb",
    "lab",
    "lch",
    "oklab",
    "oklch",
    "color",
    "color-mix",
    "light-dark",
    "contrast-color",
    "device-cmyk",
];

/// In a background, and at most four in one. The limits for a whole page are not here.
const GRADIENTS: &[&str] = &["linear-gradient", "radial-gradient", "conic-gradient"];

const ANGLES: &[&str] = &["deg", "grad", "rad", "turn"];

/// The largest number with each unit, which is how the library reads "up to about 1,000 pixels".
const SIZES: &[(&str, f64)] = &[
    ("", 1000.0),
    ("px", 1000.0),
    ("%", 1000.0),
    ("q", 1040.0),
    ("pt", 750.0),
    ("mm", 260.0),
    ("ch", 120.0),
    ("ex", 120.0),
    ("pc", 62.0),
    ("em", 60.0),
    ("rem", 60.0),
    ("cm", 26.0),
    ("in", 10.0),
    ("lh", 6.0),
];

/// Units of the window, each also with `s`, `l` or `d` before it.
const WINDOW: &[&str] = &["vw", "vh", "vi", "vb", "vmin", "vmax"];

/// Units that go by the size of the text of the element.
const OF_THE_TEXT: &[&str] = &["em", "ex", "ch", "lh"];

/// `columns` with a plain number from 1 to 4, and a width if there is one, and `column-count` with only the number.
fn are_few_columns(style: &str, value: &[Css]) -> bool {
    let is_count = |part: &&Css| {
        matches!(part, Css::Number { number, unit, written: Digits(true), .. }
            if unit.is_empty() && (1.0..=4.0).contains(number))
    };
    let is_width = |part: &&Css| match part {
        Css::Number { unit, .. } => {
            !matches!(&**unit, "" | "%") && SIZES.iter().any(|(name, _)| name == unit)
        }
        Css::Word(word) => word.eq_ignore_ascii_case("auto"),
        _ => false,
    };
    let value = match value {
        [value @ .., Css::Sign('!'), Css::Word(word)] if word.eq_ignore_ascii_case("important") => {
            value
        }
        _ => value,
    };
    let widths = value.iter().filter(is_width).count();
    value.iter().any(|part| is_count(&part))
        && value.len() == 1 + widths
        && widths <= usize::from(style == "columns")
}

fn most(style: &str, unit: &str) -> Option<f64> {
    let is_of = |starts: &[&str]| starts.iter().any(|start| style.starts_with(start));
    let ends = |ends: &[&str]| ends.iter().any(|end| style.ends_with(end));
    match unit {
        // Of the size of the text around it.
        "%" if matches!(style, "font" | "font-size") => Some(6000.0),
        // Of the place around it, so 100 are all of it.
        "%" if is_of(&["margin", "padding"])
            || ends(&["width", "height", "inline-size", "block-size"])
            || ends(&["gap", "-spacing", "-indent"]) =>
        {
            Some(100.0)
        }
        unit if ANGLES.contains(&unit) => Some(f64::MAX),
        // About 20 pixels, a fiftieth of the others.
        _ if style == "text-shadow" && unit != "%" => SIZES
            .iter()
            .find(|(name, _)| *name == unit)
            .map(|(_, most)| *most / 50.0),
        _ => SIZES
            .iter()
            .find(|(name, _)| *name == unit)
            .map(|(_, most)| *most),
    }
}

/// Whether a value lets any style go. One part is enough.
fn is_bad_value(style: &str, value: &[Css]) -> bool {
    #[derive(PartialEq)]
    enum In {
        Colour,
        Other,
    }
    let is_window = |unit: &str| {
        WINDOW.contains(&unit)
            || unit
                .strip_prefix(['s', 'l', 'd'])
                .is_some_and(|unit| WINDOW.contains(&unit))
    };
    let mut open = Vec::new();
    let (mut gradients, mut shadows) = (0, 1);
    // What is right behind a `/` in `font`.
    let mut is_height = style == "line-height";
    if value.is_empty()
        || matches!(style, "columns" | "column-count") && !are_few_columns(style, value)
    {
        return true;
    }
    for part in value {
        let is_bad = match part {
            Css::Word(word) => {
                let word = word.to_ascii_lowercase();
                let is_slow = matches!(&*word, "balance" | "pretty");
                word == "-webkit-fill-available"
                    || is_slow && matches!(style, "text-wrap" | "text-wrap-style")
            }
            Css::Text(text) | Css::Unclosed(text) => {
                matches!(style, "list-style" | "list-style-type") && text.chars().count() > 20
            }
            Css::Function(name) if COLOURS.contains(&&*name.to_ascii_lowercase()) => {
                open.push(In::Colour);
                false
            }
            Css::Function(name) => {
                let name = name.to_ascii_lowercase();
                let name = name.strip_prefix("repeating-").unwrap_or(&name);
                open.push(In::Other);
                gradients += 1;
                let is_gradient = GRADIENTS.contains(&name)
                    && open.len() == 1
                    && gradients <= 4
                    && matches!(style, "background" | "background-image");
                !is_gradient
            }
            Css::Address(_) => true,
            Css::Number {
                is_negative: true, ..
            } => true,
            Css::Number { unit, .. } if is_window(unit) => true,
            Css::Number { number, unit, .. } => match open.last() {
                Some(In::Colour) => !matches!(&**unit, "" | "%") && !ANGLES.contains(&&**unit),
                None if is_height => !unit.is_empty() || !(1.0..=10.0).contains(number),
                None if style == "text-shadow" && OF_THE_TEXT.contains(&&**unit) => true,
                None if matches!(style, "vertical-align" | "text-decoration") => true,
                _ => most(style, unit).is_none_or(|most| *number > most),
            },
            Css::Sign(')') => open.pop().is_none(),
            Css::Sign(',') if open.is_empty() => {
                shadows += 1;
                style == "text-shadow" && shadows > 4
            }
            Css::Hash(colour) => !colour.chars().all(|char| char.is_ascii_hexdigit()),
            Css::Sign(sign) => !matches!(sign, ',' | '/' | '!' | '\'' | '"'),
        };
        if is_bad {
            return true;
        }
        is_height = style == "line-height" || style == "font" && *part == Css::Sign('/');
    }
    false
}

/// A part of a style, as a browser reads it.
#[derive(PartialEq, Debug)]
enum Css {
    Word(String),
    /// With its `(`.
    Function(String),
    /// All of a `url(…)` without quotes.
    Address(String),
    Text(String),
    Number {
        is_negative: bool,
        number: f64,
        /// In small letters.
        unit: String,
        written: Digits,
    },
    /// A text that goes on to the end of the style, because its quote is missing.
    Unclosed(String),
    /// What is behind a `#`.
    Hash(String),
    /// Anything else, also a quote of a text that does not end on its line.
    Sign(char),
}

/// Whether a number has nothing but digits. `2.0` is the same size as `2`, but no number of columns.
#[derive(Debug)]
struct Digits(bool);

impl PartialEq for Digits {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

fn css_of(style: &str) -> Vec<Css> {
    let style = style
        .replace("\r\n", "\n")
        .replace(['\r', '\u{c}'], "\n")
        .replace('\0', "\u{fffd}");
    let mut css = Vec::new();
    let mut rest = &*style;
    while let Some(first) = rest.chars().next() {
        let part;
        (part, rest) = if is_css_space(first) {
            rest = &rest[1..];
            continue;
        } else if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment.split_once("*/").map_or("", |(_, behind)| behind);
            continue;
        } else if let Some(behind) = rest.strip_prefix("<!--") {
            // The `--` is no part of a word.
            css.extend("<!--".chars().map(Css::Sign));
            rest = behind;
            continue;
        } else if let Some(word) = rest.strip_prefix('@').filter(|rest| starts_word(rest)) {
            // Also `@url`, so that no address begins there.
            let (word, behind) = css_name(word);
            css.push(Css::Sign('@'));
            (Css::Word(word), behind)
        } else if let Some((number, behind)) = css_number(rest) {
            let written = &rest[..rest.len() - behind.len()];
            let written = Digits(written.bytes().all(|byte| byte.is_ascii_digit()));
            let (unit, behind) = match behind.strip_prefix('%') {
                Some(behind) => ("%".to_string(), behind),
                None if starts_word(behind) => css_name(behind),
                None => (String::new(), behind),
            };
            let number = Css::Number {
                is_negative: first == '-',
                number,
                unit: unit.to_ascii_lowercase(),
                written,
            };
            (number, behind)
        } else if starts_word(rest) {
            let (word, behind) = css_name(rest);
            match behind.strip_prefix('(') {
                Some(inside) if word.eq_ignore_ascii_case("url") => {
                    let start = inside.trim_start_matches(is_css_space);
                    if start.starts_with(['"', '\'']) {
                        (Css::Function(word), inside)
                    } else {
                        let (address, behind) = css_address(start);
                        (Css::Address(address), behind)
                    }
                }
                Some(inside) => (Css::Function(word), inside),
                None => (Css::Word(word), behind),
            }
        } else if matches!(first, '\'' | '"') {
            css_text(&rest[1..], first)
        } else {
            let behind = &rest[first.len_utf8()..];
            match css_name(behind) {
                (name, behind) if first == '#' && !name.is_empty() => (Css::Hash(name), behind),
                _ => (Css::Sign(first), behind),
            }
        };
        css.push(part);
    }
    css
}

fn is_css_space(char: char) -> bool {
    matches!(char, ' ' | '\t' | '\n')
}

/// A number at the start, without its sign, and what is behind it.
fn css_number(css: &str) -> Option<(f64, &str)> {
    let digits = |css: &str| {
        css.len()
            - css
                .trim_start_matches(|char: char| char.is_ascii_digit())
                .len()
    };
    let css = css.strip_prefix(['+', '-']).unwrap_or(css);
    let mut end = digits(css);
    if let Some(part) = css[end..].strip_prefix('.')
        && digits(part) > 0
    {
        end += 1 + digits(part);
    }
    if end == 0 {
        return None;
    }
    // Such as `1e2`, but not `1em`.
    if let Some(power) = css[end..].strip_prefix(['e', 'E']) {
        let unsigned = power.strip_prefix(['+', '-']).unwrap_or(power);
        if digits(unsigned) > 0 {
            end = css.len() - unsigned.len() + digits(unsigned);
        }
    }
    Some((css[..end].parse().ok()?, &css[end..]))
}

fn is_of_name(char: char) -> bool {
    char.is_ascii_alphanumeric() || matches!(char, '-' | '_') || !char.is_ascii()
}

/// Not with a digit, also not behind a `-`, and a `-` alone is none.
fn starts_word(css: &str) -> bool {
    let starts = |css: &str| {
        css.starts_with(|char: char| is_of_name(char) && !char.is_ascii_digit())
            || css
                .strip_prefix('\\')
                .is_some_and(|css| css_escaped(css).is_some())
    };
    css.starts_with("--") || starts(css.strip_prefix('-').unwrap_or(css))
}

/// All that can be in a word from here on, and what is behind it.
fn css_name(css: &str) -> (String, &str) {
    let mut name = String::new();
    let mut rest = css;
    while let Some(char) = rest.chars().next() {
        let behind = &rest[char.len_utf8()..];
        (_, rest) = if is_of_name(char) {
            (name.push(char), behind)
        } else if char == '\\'
            && let Some((escaped, behind)) = css_escaped(behind)
        {
            (name.push(escaped), behind)
        } else {
            break;
        };
    }
    (name, rest)
}

/// An address up to its `)`.
fn css_address(css: &str) -> (String, &str) {
    let mut address = String::new();
    let mut rest = css;
    while let Some(char) = rest.chars().next() {
        rest = &rest[char.len_utf8()..];
        match (char == '\\').then(|| css_escaped(rest)).flatten() {
            _ if char == ')' => break,
            Some((escaped, behind)) => {
                address.push(escaped);
                rest = behind;
            }
            None => address.push(char),
        }
    }
    (address, rest)
}

/// A text up to this quote or to the end, and what is behind it. If its line ends before that, no browser can read it, and
/// goes on in the next line.
fn css_text(css: &str, quote: char) -> (Css, &str) {
    let mut text = String::new();
    let mut rest = css;
    while let Some(char) = rest.chars().next() {
        if char == '\n' {
            return (Css::Sign(quote), rest);
        }
        rest = &rest[char.len_utf8()..];
        if char == quote {
            return (Css::Text(text), rest);
        }
        if char != '\\' {
            text.push(char);
        } else if let Some((escaped, behind)) = css_escaped(rest).filter(|_| !rest.is_empty()) {
            text.push(escaped);
            rest = behind;
        } else {
            // The text goes on in the next line, and nothing of the end of this one is in it.
            rest = rest.strip_prefix('\n').unwrap_or(rest);
        }
    }
    (Css::Unclosed(text), rest)
}

/// The character that is written behind a `\`, itself or as its number, and what is behind that. None at the end of a line.
fn css_escaped(css: &str) -> Option<(char, &str)> {
    let digits = css
        .bytes()
        .take(6)
        .take_while(u8::is_ascii_hexdigit)
        .count();
    if digits == 0 {
        let Some(char) = css.chars().next() else {
            return Some((char::REPLACEMENT_CHARACTER, css));
        };
        return (char != '\n').then(|| (char, &css[char.len_utf8()..]));
    }
    let char = u32::from_str_radix(&css[..digits], 16)
        .ok()
        .filter(|number| *number != 0)
        .and_then(char::from_u32);
    let behind = &css[digits..];
    let behind = behind.strip_prefix(is_css_space).unwrap_or(behind);
    Some((char.unwrap_or(char::REPLACEMENT_CHARACTER), behind))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All names in the table of the document, and no others, go. So each has been decided.
    #[test]
    fn the_document_names_each_style_that_goes() {
        let document = include_str!("../../../docs/obsidian-differences.md");
        let (_, styles) = document.split_once("### Styles that go\n").unwrap();
        let (styles, _) = styles.split_once("\n## ").unwrap();
        let (_, table) = styles.split_once("| Group | Styles |").unwrap();
        let named: Vec<&str> = styles.split('`').skip(1).step_by(2).collect();
        for name in GOES.split(' ') {
            let of = name.split_once("outline-").map_or(name, |_| "outline");
            assert!(named.contains(&of), "{name} is not in the document");
            assert!(
                !STYLES
                    .split(' ')
                    .any(|it| Some(it) == name.strip_suffix('*')
                        || it == name
                        || name
                            .strip_suffix('*')
                            .is_some_and(|start| it.starts_with(start))),
                "{name} stays, too"
            );
        }
        for row in table.lines().filter(|line| line.starts_with("| ")) {
            let names = row.split(" | ").nth(1).unwrap();
            for name in names.split('`').skip(1).step_by(2) {
                let mut known = GOES.split(' ').chain(STYLES.split(' '));
                assert!(known.any(|it| it == name), "{name}");
            }
        }
    }
}
