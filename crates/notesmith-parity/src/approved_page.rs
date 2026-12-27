//! What the maintainer has approved to be different on a page, see docs/obsidian-differences.md.
//!
//! Like `approved`, this excuses no case, and only `failures` asks for it, for `tools/obsidian-fuzz`.
//!
//! Whether something is there is decided by Obsidian's page, not by the text of the note: a tag in code or
//! in the title of a link is no element there. `reconcile` goes to the first place where the two pages part. If a
//! rule is about what Obsidian has there, it makes the approved change to Obsidian's page, or takes that one
//! thing out of both, and looks for the next place. So everything else on the page still counts.
//!
//! Some HTML comes out so differently that nobody can say what exactly the page should be. Then the block of
//! the note is left out, never more of the page, and `Reconciled::approved` says so.
//!
//! A rule says nothing if it could also be about something that Obsidian made of Markdown.

use crate::compare::{self, Difference};
use crate::html::{Data, Node, Tree, parse, subtree_ends};
use crate::pdf::{Tag, next_tag};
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
    /// The attributes of links that are in another link, where a browser would end that one.
    links_in_links: Vec<BTreeMap<String, String>>,
}

/// The first difference that no rule is about. The trees are normalized, and Obsidian's is of
/// `written`. `note` is its text.
pub fn reconcile(
    note: &str,
    written: &Written,
    mut obsidian: Tree,
    mut candidate: Tree,
) -> Reconciled {
    let mut approved = written.approved.clone();
    // Every rule takes something away, so this ends. It only must not take long.
    for _ in 0..MOST_CHANGES {
        let Some(at) = first_difference(&obsidian, &candidate) else {
            break;
        };
        let found = in_block(note, written, &mut obsidian, &mut candidate, at)
            .or_else(|| at_place(note, &mut obsidian, &mut candidate, at));
        let Some(why) = found else {
            break;
        };
        approved.insert(why);
    }
    Reconciled {
        approved,
        difference: compare::html(&obsidian, &candidate),
    }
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
pub fn without_live_parts(html: &str) -> Written {
    let mut written = Written {
        links_in_links: links_in_links(html),
        ..Written::default()
    };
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
    written
}

/// Only those for which nothing begins anew, as it does in a cell. Both links of a `marquee` that is closed stay,
/// and an embedded note is put into the page when that is made.
fn links_in_links(html: &str) -> Vec<BTreeMap<String, String>> {
    let (mut found, mut open, mut at) = (Vec::new(), Vec::<Tag>::new(), 0);
    while let Some(tag) = next_tag(html, at) {
        at = tag.next;
        if tag.is_end {
            // Chromium wrote the page, so this is the end of the last one.
            open.pop();
            continue;
        }
        if tag.name == "a" {
            let mut around = open.iter().rev();
            let is_stop = |tag: &&Tag| {
                matches!(tag.name, "a" | "td" | "th" | "marquee") || tag.has_class("internal-embed")
            };
            if around.find(is_stop).is_some_and(|tag| tag.name == "a") {
                let end = html[tag.text.end..]
                    .find('<')
                    .map_or(html.len(), |end| tag.text.end + end);
                let link = parse(&html[tag.text.start..end]).unwrap_or_default();
                if let Some(Data::Element { attrs, .. }) = link.first().map(|node| &node.data) {
                    found.push(attrs.clone());
                }
            }
        }
        if !tag.is_void() {
            open.push(tag);
        }
    }
    found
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
fn at_place(note: &str, obsidian: &mut Tree, candidate: &mut Tree, at: usize) -> Option<String> {
    if let Some(select) = around(obsidian, at, |node| node.name() == "select") {
        if keep_choices(obsidian, select) {
            return why("select with more than choices");
        }
    }
    let theirs = obsidian.get(at)?;
    if let Some(ours) = candidate.get(at) {
        if let Some(found) = attributes(note, theirs, ours) {
            let (name, new) = found;
            obsidian[at] = new;
            return why(name);
        }
        if theirs.depth == ours.depth && is_block_with_base(note, theirs, candidate, at) {
            let end = subtree_ends(obsidian)[at];
            let as_code = candidate[at..subtree_ends(candidate)[at]].to_vec();
            obsidian.splice(at..end, as_code);
            return why("block with a base");
        }
        if theirs.name() == "iframe" && theirs.depth == ours.depth && is_link_to(ours, theirs) {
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
        name @ ("form" | "dialog") if is_in(note, &format!("<{name}")) => {
            let name = name.to_string();
            unwrap(obsidian, at);
            return why(&name);
        }
        "img" if is_from_file(note, &obsidian[at]) => {
            let shown = obsidian[at].attr("alt").unwrap_or_default().to_string();
            if shown.is_empty() {
                remove(obsidian, at);
            } else {
                obsidian[at].data = Data::Text(shown);
                join_texts(obsidian, at + 1);
                join_texts(obsidian, at);
            }
            return why("image with a file: address");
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

/// Obsidian writes such an address as one of its own, but none in the vault.
fn is_from_file(note: &str, image: &Node) -> bool {
    let src = image.attr("src").unwrap_or_default();
    let is_outside = src
        .strip_prefix("app://vault-id/")
        .is_some_and(|path| !path.starts_with("vault/"));
    is_outside && is_in(note, "file:")
}

fn is_link_to(link: &Node, frame: &Node) -> bool {
    let address = |node: &Node, name| {
        node.attr(name)
            .map(|it| it.trim_end_matches('/').to_string())
    };
    link.name() == "a"
        && address(link, "href").is_some()
        && address(link, "href") == address(frame, "src")
}

/// Whether the candidate has code there, all of it from the note.
fn is_block_with_base(note: &str, theirs: &Node, candidate: &Tree, at: usize) -> bool {
    let [pre, code, rest @ ..] = &candidate[at..subtree_ends(candidate)[at]] else {
        return false;
    };
    let source = match rest {
        [
            Node {
                data: Data::Text(source),
                depth,
            },
            ..,
        ] if *depth == code.depth + 1 => source.as_str(),
        _ => "",
    };
    theirs.has_class(BASE_BLOCK)
        && pre.name() == "pre"
        && code.name() == "code"
        && code.has_class("language-base")
        && source.lines().all(|line| note.contains(line.trim()))
}

// --- Attributes ---------------------------------------------------------------------------------

/// Obsidian's element with one of the approved changes, if the candidate has this change.
fn attributes(note: &str, theirs: &Node, ours: &Node) -> Option<(&'static str, Node)> {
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
                if is_free && is_gone && ID_STARTS.iter().any(|start| value.starts_with(start)) =>
            {
                "id or name of the app"
            }
            "name" if name == "img" && is_gone => "name of an image",
            data if is_free
                && is_gone
                && data
                    .strip_prefix("data-")
                    .is_some_and(|data| DATA.contains(&data)) =>
            {
                of_the_app
            }
            _ => continue,
        };
        let left = |class: &&str| {
            ours.is_some_and(|ours| ours.split_ascii_whitespace().any(|left| left == *class))
        };
        let is_from_note = match attribute.as_str() {
            "class" => value
                .split_ascii_whitespace()
                .filter(|class| !left(class))
                .all(|class| is_in(note, class)),
            "id" => is_in(note, value),
            name => is_in(note, name),
        };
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
];
const ID_STARTS: [&str; 3] = ["fn-", "fnref-", "__"];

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
            "a" => has("class"),
            "li" => has("class") || has("data-footnote-id"),
            "input" | "ul" | "ol" | "sup" | "section" | "pre" | "button" | "span" | "div"
            | "img" => has("class"),
            "mark" => has("data-highlight"),
            name => matches!(name.as_bytes(), [b'h', b'1'..=b'6']) && has("data-heading"),
        }
}

/// Whether the candidate has nothing but declarations of Obsidian's, and all that the library keeps.
fn is_allowed_style(element: &str, theirs: &str, ours: &str) -> bool {
    let (theirs, ours) = (declarations(theirs), declarations(ours));
    let mut missing = theirs.iter().filter(|it| !ours.contains(it)).peekable();
    let is_any_missing = missing.peek().is_some();
    is_any_missing
        && ours.iter().all(|it| theirs.contains(it))
        && missing.all(|(name, value)| !is_kept(element, name, value))
}

fn declarations(style: &str) -> Vec<(String, String)> {
    let parts = style.split(';').filter(|part| !part.trim().is_empty());
    let parts = parts.map(|part| part.split_once(':').unwrap_or((part, "")));
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    parts
        .map(|(name, value)| (words(name).to_ascii_lowercase(), words(value)))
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

/// Whether the library surely keeps this. Nothing here can tell what it does close to its limit for sizes.
fn is_kept(element: &str, name: &str, value: &str) -> bool {
    let is_sized = matches!(element, "img" | "video");
    let is_known = STYLES.contains(&name) && (is_sized || !matches!(name, "height" | "max-height"));
    is_known && is_plain(value)
}

/// Pixels, and so 100 %.
const LARGEST: f64 = 900.0;

/// Whether a value has only words, colours, texts and numbers, none of them negative or larger than a page.
fn is_plain(value: &str) -> bool {
    let mut rest = value.trim();
    if rest.is_empty() {
        return false;
    }
    while let Some(first) = rest.chars().next() {
        let length = match first {
            ' ' | ',' | '/' => 1,
            '\'' | '"' => match rest[1..].find(first) {
                Some(end) if !rest[1..=end].contains(['\\', '(', '<']) => end + 2,
                _ => return false,
            },
            '#' => {
                let digits = rest[1..].bytes().take_while(u8::is_ascii_hexdigit).count();
                if !(3..=8).contains(&digits) {
                    return false;
                }
                1 + digits
            }
            _ => rest
                .find([' ', ',', '/', '\'', '"', '(', '#'])
                .unwrap_or(rest.len()),
        };
        let word = &rest[..length];
        rest = &rest[length..];
        if first.is_ascii_digit() || first == '.' {
            if !is_small_number(word) {
                return false;
            }
        } else if rest.starts_with('(') {
            let is_colour =
                ["rgb", "rgba", "hsl", "hsla"].contains(&word.to_ascii_lowercase().as_str());
            let Some(end) = rest.find(')').filter(|_| is_colour) else {
                return false;
            };
            let is_simple =
                |char: char| char.is_ascii_digit() || matches!(char, ' ' | '.' | ',' | '%' | '/');
            if !rest[1..end].chars().all(is_simple) {
                return false;
            }
            rest = &rest[end + 1..];
        } else {
            let is_word = |char: char| char.is_ascii_alphabetic() || char == '-';
            let is_other = matches!(first, ' ' | ',' | '/' | '\'' | '"' | '#');
            if !is_other && !(first.is_ascii_alphabetic() && word.chars().all(is_word)) {
                return false;
            }
        }
    }
    true
}

fn is_small_number(word: &str) -> bool {
    let end = word.find(|char: char| !char.is_ascii_digit() && char != '.');
    let (number, unit) = word.split_at(end.unwrap_or(word.len()));
    let pixels = match unit.to_ascii_lowercase().as_str() {
        "" | "px" => 1.0,
        "em" | "rem" | "pc" => 16.0,
        "ex" | "ch" => 8.0,
        "pt" => 1.34,
        "cm" => 38.0,
        "mm" => 3.8,
        "in" => 96.0,
        "%" => 9.0,
        _ => return false,
    };
    number
        .parse::<f64>()
        .is_ok_and(|number| number * pixels <= LARGEST)
}

// --- A whole block ------------------------------------------------------------------------------

/// Takes the block out of both pages in which they part, if it has HTML with which nobody can say what the
/// page should be. What comes behind it must be the same again.
fn in_block(
    note: &str,
    written: &Written,
    obsidian: &mut Tree,
    candidate: &mut Tree,
    at: usize,
) -> Option<String> {
    // The candidate has text right where the block begins.
    let (mut at, mut begins) = (at, None);
    if let (Some(theirs), Some(Data::Text(ours))) =
        (obsidian.get(at), candidate.get(at).map(|node| &node.data))
    {
        if let (true, Data::Text(between)) = (is_between(theirs), &theirs.data) {
            begins = ours.strip_prefix(between.as_str()).map(String::from);
        }
    }
    if begins.is_some() {
        at += 1;
    }
    let theirs = block(obsidian, at);
    let (why, rest) = broken(note, written, &obsidian[theirs.clone()])?;
    let page = candidate;
    let mut candidate = page.clone();
    if let Some(text) = begins {
        candidate[at - 1] = obsidian[at - 1].clone();
        let data = Data::Text(text);
        candidate.insert(at, Node { depth: 0, data });
    }
    // The candidate may have more or fewer blocks for it.
    let mut ours = block(&candidate, at.min(candidate.len()));
    ours.start = theirs.start;
    let same = |end: usize| {
        let (theirs, ours) = (&obsidian[theirs.end..], &candidate[end..]);
        theirs.iter().zip(ours).take_while(|(a, b)| a == b).count()
    };
    let (mut best, mut most) = (ours.end, same(ours.end));
    while ours.end < candidate.len() && best + most < candidate.len() {
        ours.end = block(&candidate, ours.end + 1).end;
        if same(ours.end) > most {
            (best, most) = (ours.end, same(ours.end));
        }
    }
    let (theirs_left, ours_left) = (&obsidian[theirs.clone()], &candidate[theirs.start..best]);
    let is_right = match rest {
        Rest::Text => words(theirs_left) == words(ours_left),
        Rest::TextAndClasses => {
            words(theirs_left) == words(ours_left)
                && with_class(theirs_left) == with_class(ours_left)
        }
        Rest::Shows(shown) => words(ours_left).contains(&shown),
    };
    if !is_right {
        return None;
    }
    let start = theirs.start;
    obsidian.drain(theirs);
    candidate.drain(start..best);
    *page = candidate;
    Some(format!("approved: {why}, so without the block"))
}

fn with_class(block: &[Node]) -> Vec<&Data> {
    let elements = block.iter().filter(|node| node.classes().next().is_some());
    elements.map(|node| &node.data).collect()
}

/// All text, without space, which may be different where a tag was.
fn words(block: &[Node]) -> String {
    let texts = block.iter().filter_map(|node| match &node.data {
        Data::Text(text) => Some(text.split_whitespace()),
        _ => None,
    });
    texts.flatten().collect()
}

fn is_between(node: &Node) -> bool {
    match &node.data {
        Data::Text(text) => node.depth == 0 && text.contains('\n') && text.trim().is_empty(),
        _ => false,
    }
}

/// The nodes between two line endings that are in nothing.
fn block(tree: &Tree, at: usize) -> Range<usize> {
    let at = at.min(tree.len());
    let start = tree[..at]
        .iter()
        .rposition(is_between)
        .map_or(0, |at| at + 1);
    let end = tree[at..].iter().position(is_between);
    start..end.map_or(tree.len(), |end| at + end)
}

/// A link that is not closed is approved to be different around more blocks than this.
const BLOCKS_IN_LINK: usize = 8;

/// Elements that Obsidian makes of Markdown, and others in which a note can be embedded.
const OF_MARKDOWN: &[&str] = &[
    "a",
    "blockquote",
    "br",
    "button",
    "code",
    "del",
    "div",
    "em",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "img",
    "input",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "section",
    "span",
    "strong",
    "sup",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "tr",
    "ul",
    "audio",
    "video",
    "iframe",
    "svg:svg",
    "svg:path",
];

/// Whether this belongs to the text of an embedded note.
fn is_part(node: &Node) -> bool {
    match &node.data {
        Data::Text(text) => !text.trim().is_empty(),
        _ => !node.has_class("frontmatter"),
    }
}

/// How deep the blocks of an embedded note are. They are in one more element of the app.
fn content_depth(content: &[Node]) -> usize {
    let is_view = content
        .get(1)
        .is_some_and(|node| node.has_class("markdown-preview-view"));
    content[0].depth + if is_view { 2 } else { 1 }
}

/// What still has to be right in a block that cannot be compared. Such HTML is about which tags there are, and where.
enum Rest {
    Text,
    /// Also what the app makes, so that only bare tags may be different.
    TextAndClasses,
    /// We have this as text.
    Shows(String),
}

/// Why a block of Obsidian's page cannot be compared.
fn broken(note: &str, written: &Written, block: &[Node]) -> Option<(&'static str, Rest)> {
    let ends = subtree_ends(block);
    let beside = |at: usize| {
        // The one before is the last whose end is here.
        let before = (0..at)
            .rev()
            .find(|&other| ends[other] == at && block[other].depth == block[at].depth);
        [before, Some(ends[at])]
            .into_iter()
            .flatten()
            .filter_map(|other| block.get(other))
    };
    let inside = |at: usize| &block[at + 1..ends[at]];
    let is_cell = |node: &Node| matches!(node.name(), "td" | "th");
    let mut lines = note.trim_end().split(['\n', '\r']);
    let blank_line = lines.any(|line| line.trim_matches([' ', '\t', '>']).is_empty());
    for (at, node) in block.iter().enumerate() {
        match node.name() {
            // It has ended the paragraph that it is in.
            name @ ("form" | "dialog") if beside(at).any(|other| other.name() == "p") => {
                let is_form = name == "form";
                return Some((
                    if is_form {
                        "form in a paragraph"
                    } else {
                        "dialog in a paragraph"
                    },
                    Rest::Text,
                ));
            }
            "a" => {
                let is_child = |other: &&Node| {
                    other.depth == node.depth + 1 && matches!(other.data, Data::Element { .. })
                };
                if node.depth == 0 && inside(at).iter().filter(is_child).count() > BLOCKS_IN_LINK {
                    return Some(("link that is not closed around many blocks", Rest::Text));
                }
                let is_open_marquee =
                    note.matches("<marquee").count() > note.matches("</marquee").count();
                let is_in_marquee = |inner: usize| {
                    let marquee = around(block, inner, |node| node.name() == "marquee");
                    marquee.is_some_and(|marquee| marquee > at)
                        && !block[at..inner].iter().any(is_cell)
                };
                let is_link = |inner: &usize| block[*inner].name() == "a";
                let is_in_link = matches!(&node.data, Data::Element { attrs, .. } if written.links_in_links.contains(attrs))
                    || is_open_marquee && (at + 1..ends[at]).filter(is_link).any(is_in_marquee);
                if is_in_link {
                    return Some(("link in a link", Rest::Text));
                }
            }
            // The title and the content of a note in a paragraph are behind it once the page is parsed.
            _ if node.has_class("markdown-embed") || node.has_class("markdown-embed-content") => {
                let is_html = |at: usize| {
                    let parent = around(&block[..at], at.wrapping_sub(1), |node| {
                        node.depth < block[at].depth
                    });
                    let is_in_list =
                        parent.is_some_and(|parent| matches!(block[parent].name(), "ul" | "ol"));
                    match (&block[at].data, block[at].name()) {
                        (Data::Element { .. }, "li") => !is_in_list,
                        (Data::Element { .. }, "div" | "span") => {
                            block[at].classes().next().is_none()
                        }
                        (Data::Element { .. }, name) => !OF_MARKDOWN.contains(&name),
                        _ => false,
                    }
                };
                let is_in_html = (0..at).any(|other| ends[other] > at && is_html(other));
                let parts: Vec<_> = (at + 1..ends[at])
                    .filter(|&part| {
                        block[part].depth == content_depth(&block[at..ends[at]])
                            && is_part(&block[part])
                    })
                    .collect();
                let mut border = parts.first().into_iter().chain(parts.last());
                if is_in_html || border.any(|&part| is_html(part)) {
                    return Some((
                        "embedded note with HTML at its border",
                        Rest::TextAndClasses,
                    ));
                }
            }
            _ => {}
        }
        // Obsidian puts the tag of the block below into the value. We show what is behind it as text.
        let shown = |value: &String| {
            let mut parts = value.split("\n<").skip(1);
            let part =
                parts.find(|part| part.starts_with(|char: char| char.is_ascii_lowercase()))?;
            let (_, shown) = part.split_once('>')?;
            let shown = shown.split(['<', '\n']).next()?;
            Some(shown.split_whitespace().collect::<String>())
        };
        if let (Data::Element { attrs, .. }, true) = (&node.data, blank_line) {
            let mut others = attrs.iter().filter(|(name, _)| *name != "data-heading");
            if let Some(shown) = others.find_map(|(_, value)| shown(value)) {
                return Some(("quoted value over a blank line", Rest::Shows(shown)));
            }
        }
    }
    None
}
