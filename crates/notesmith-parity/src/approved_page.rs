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
        if theirs.has_class(BASE_BLOCK) && ours.name() == "pre" {
            let code = base_as_code(note, &obsidian[..=at])?;
            let end = subtree_ends(obsidian)[at];
            obsidian.splice(at..end, code);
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

/// The last of these nodes is a block with a base. How Obsidian would show it if it had another language.
fn base_as_code(note: &str, until: &[Node]) -> Option<Tree> {
    let is_one = |node: &&Node| {
        node.has_class(BASE_BLOCK) || node.name() == "code" && node.has_class("language-base")
    };
    let index = until.iter().filter(is_one).count() - 1;
    let source = bases(note).into_iter().nth(index)??;
    let html = format!(
        "<pre class=\"language-base\"><code class=\"language-base is-loaded\"></code>\
         <button class=\"copy-code-button\">{COPY_ICON}</button></pre>"
    );
    let mut code = parse(&html).ok()?;
    let depth = until.last()?.depth;
    for node in &mut code {
        node.depth += depth;
    }
    if !source.is_empty() {
        let depth = depth + 2;
        let data = Data::Text(source);
        code.insert(2, Node { depth, data });
    }
    Some(code)
}

/// The text of every block of code with the language `base`, or nothing if it is not certain. That a block may be no
/// block, for example because it is in a comment, does not matter: then others are taken for each other and count.
fn bases(note: &str) -> Vec<Option<String>> {
    let mut found = Vec::new();
    let mut lines = note.lines();
    while let Some(line) = lines.next() {
        let Some(start) = line.find("```").or_else(|| line.find("~~~")) else {
            continue;
        };
        let (container, fence) = line.split_at(start);
        let sign = fence.chars().next().unwrap_or_default();
        let language = fence.trim_start_matches(sign);
        let length = fence.len() - language.len();
        // What is in other blocks is theirs.
        let mut source = Some(String::new());
        for line in lines.by_ref() {
            // The same quotes and lists. A line can only have less than that if nothing else is on it.
            let end = line.char_indices().nth(container.chars().count());
            let (before, rest) = line.split_at(end.map_or(line.len(), |(end, _)| end));
            let closing = rest.trim();
            if closing.len() >= length && closing.chars().all(|char| char == sign) {
                break;
            }
            let quotes = |text: &str| text.matches('>').count();
            let is_right = before.chars().all(|char| matches!(char, ' ' | '>'))
                && (quotes(before) == quotes(container));
            source = source
                .filter(|_| is_right)
                .map(|source| source + rest + "\n");
        }
        let language = language.split_whitespace().next();
        if language.is_some_and(|language| language.eq_ignore_ascii_case("base")) {
            found.push(source.filter(|_| !container.contains('\t')));
        }
    }
    found
}

const COPY_ICON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" \
    fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" \
    stroke-linejoin=\"round\" class=\"svg-icon lucide-copy\"><rect x=\"8\" y=\"8\" width=\"14\" \
    height=\"14\" rx=\"2\" ry=\"2\"></rect><path d=\"M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 \
    2 .9 2 \
    2\"></path></svg>";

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

/// Takes the block out of both pages in which they part, if it has HTML with which nobody can say where its tags
/// should be. Without these tags the block must be the same on both.
fn in_block(
    note: &str,
    written: &Written,
    obsidian: &mut Tree,
    candidate: &mut Tree,
    at: usize,
) -> Option<String> {
    let theirs = block(obsidian, at);
    let broken = broken(note, written, &obsidian[theirs.clone()])?;
    let left = &obsidian[theirs.clone()];
    // Without a tag, ours can be more than one block. Up to here the pages are the same.
    let mut ours = theirs.start..block(candidate, at).end;
    while !is_same_without(&broken, left, &candidate[ours.clone()], at - theirs.start) {
        // Far more than it can be.
        if ours.end >= candidate.len() || ours.len() > 2 * left.len() {
            return None;
        }
        ours.end = block(candidate, ours.end + 1).end;
    }
    obsidian.drain(theirs);
    candidate.drain(ours);
    let why = match broken {
        Broken::Links { why, .. } => why.to_string(),
        Broken::Paragraph { name, .. } => format!("{name} in a paragraph"),
    };
    Some(format!("approved: {why}, so without the block"))
}

/// Whether the blocks are the same but for the tags that nobody can say where to put. They part at `at`.
fn is_same_without(broken: &Broken, left: &[Node], right: &[Node], at: usize) -> bool {
    match broken {
        Broken::Links { may_go, .. } => {
            let is_link = |node: &Node| node.name() == "a";
            let has = |block: &[Node], link: &Node| {
                let mut links = block.iter().filter(|node| is_link(node));
                links.any(|other| other.data == link.data)
            };
            let may_go = |link: &Node| matches!(&link.data, Data::Element { attrs, .. } if may_go.contains(attrs));
            without(left, |_, node| is_link(node)) == without(right, |_, node| is_link(node))
                && right
                    .iter()
                    .filter(|node| is_link(node))
                    .all(|link| has(left, link))
                && left
                    .iter()
                    .filter(|node| is_link(node))
                    .all(|link| may_go(link) || has(right, link))
        }
        Broken::Paragraph { name, depth } => {
            // The one that Obsidian's page has in pieces.
            let ends = subtree_ends(left);
            let is_it = |node: &Node| node.depth == *depth && node.name() == *name;
            let is_piece = |at: usize, node: &Node| {
                let is_before = left.get(ends[at]).is_some_and(is_it);
                let is_after = (0..at).any(|other| ends[other] == at && is_it(&left[other]));
                node.name() == "p"
                    && node.depth == *depth
                    && (is_before || is_after || ends[at] == at + 1)
            };
            let Some(whole) = around(right, at, |node| node.name() == "p") else {
                return false;
            };
            without(left, |at, node| is_piece(at, node) || is_it(node))
                == without(right, |at, _| at == whole)
        }
    }
}

/// Without these elements, but with all that is in them.
fn without(block: &[Node], gone: impl Fn(usize, &Node) -> bool) -> Tree {
    let mut result = Tree::with_capacity(block.len());
    let mut open: Vec<usize> = Vec::new();
    for (at, node) in block.iter().enumerate() {
        open.retain(|depth| *depth < node.depth);
        if gone(at, node) {
            open.push(node.depth);
            continue;
        }
        let mut node = node.clone();
        node.depth -= open.len();
        result.push(node);
        let last = result.len() - 1;
        join_texts(&mut result, last);
    }
    result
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

enum Broken {
    /// It is not certain where links end, and those with these attributes may be missing.
    Links {
        why: &'static str,
        may_go: Vec<BTreeMap<String, String>>,
    },
    /// This element, so deep, has ended the paragraph that it is in.
    Paragraph { name: &'static str, depth: usize },
}

/// Why a block of Obsidian's page cannot be compared.
fn broken(note: &str, written: &Written, block: &[Node]) -> Option<Broken> {
    let ends = subtree_ends(block);
    let is_paragraph = |at: usize| block.get(at).is_some_and(|node| node.name() == "p");
    let is_cell = |node: &Node| matches!(node.name(), "td" | "th");
    for (at, node) in block.iter().enumerate() {
        let depth = node.depth;
        let inside = at + 1..ends[at];
        let is_beside = |other: usize| is_paragraph(other) && block[other].depth == depth;
        let is_split =
            is_beside(ends[at]) || (0..at).any(|other| ends[other] == at && is_beside(other));
        match (node.name(), &node.data) {
            ("form", _) if is_split => {
                return Some(Broken::Paragraph {
                    name: "form",
                    depth,
                });
            }
            ("dialog", _) if is_split => {
                return Some(Broken::Paragraph {
                    name: "dialog",
                    depth,
                });
            }
            ("a", Data::Element { attrs, .. }) => {
                let is_child = |other: &&Node| {
                    other.depth == depth + 1 && matches!(other.data, Data::Element { .. })
                };
                if depth == 0
                    && block[inside.clone()].iter().filter(is_child).count() > BLOCKS_IN_LINK
                {
                    return Some(Broken::Links {
                        why: "link that is not closed around many blocks",
                        may_go: vec![attrs.clone()],
                    });
                }
                let is_open_marquee =
                    note.matches("<marquee").count() > note.matches("</marquee").count();
                let is_in_marquee = |inner: &usize| {
                    let marquee = around(block, *inner, |node| node.name() == "marquee");
                    marquee.is_some_and(|marquee| marquee > at)
                        && !block[at..*inner].iter().any(is_cell)
                };
                let mut may_go = written.links_in_links.clone();
                if is_open_marquee {
                    for inner in inside.filter(is_in_marquee) {
                        if let ("a", Data::Element { attrs, .. }) =
                            (block[inner].name(), &block[inner].data)
                        {
                            may_go.push(attrs.clone());
                        }
                    }
                }
                let is_here = block.iter().any(|node| {
                    matches!(&node.data, Data::Element { name, attrs } if name == "a" && may_go.contains(attrs))
                });
                if is_here {
                    return Some(Broken::Links {
                        why: "link in a link",
                        may_go,
                    });
                }
            }
            _ => {}
        }
    }
    None
}
