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
use std::collections::BTreeSet;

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
        let Some(why) = at_place(note, &mut obsidian, &mut candidate, at) else {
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
    written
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
    if let Some(rest) = without_hidden(note, obsidian, candidate, at) {
        *candidate = rest;
        return why("text with < beside a comment");
    }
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
        if let Some(new) = with_name_of_browser(note, obsidian, at, ours) {
            obsidian[at] = new;
            return why("id or name of the browser");
        }
        if theirs.name() == "img" && is_from_file(note, theirs) && *ours == without(theirs, "src") {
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

/// Obsidian writes such an address as one of its own, but none in the vault. It leaves one that names no file.
fn is_from_file(note: &str, image: &Node) -> bool {
    let src = image.attr("src").unwrap_or_default();
    if src.to_ascii_lowercase().starts_with("file:") {
        return true;
    }
    let is_outside = src
        .strip_prefix("app://vault-id/")
        .is_some_and(|path| !path.starts_with("vault/"));
    is_outside && is_in(note, "file:")
}

fn is_link_to(link: &[Node], frame: &Node) -> bool {
    // Any other address, such as one with `javascript:`, may not become a link.
    let is_web = |src: &&str| {
        src.split_once("://").is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        })
    };
    let Some(src) = frame.attr("src").filter(is_web) else {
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
            data: Data::Text(_),
            ..
        },
    ] = link
    else {
        return false;
    };
    let is_right = |(name, value): (&String, &String)| match name.as_str() {
        "href" => value == src || Some(value.as_str()) == host || in_ascii(value) == *src,
        "class" => value == "external-link",
        "rel" => value == "noopener nofollow",
        "target" => value == "_blank",
        _ => false,
    };
    name == "a" && attrs.contains_key("href") && attrs.iter().all(is_right)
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

/// The candidate without the paragraph that Obsidian hides at this place, if the pages then go on alike.
///
/// Obsidian hides an element that has no other in it if there is a comment in it and its text has a `<` that could
/// begin a tag. This is only about a paragraph that is in nothing else, with this text only once in the note, between
/// blank lines. Nothing else in the note may have a `<` or could hide a text.
fn without_hidden(note: &str, obsidian: &Tree, candidate: &Tree, at: usize) -> Option<Tree> {
    let is_top = |node: &Node| node.depth == 0;
    let start = [Some(at), Some(at + 1), around(candidate, at, is_top)];
    let paragraph = Node {
        depth: 0,
        data: Data::Element {
            name: "p".to_string(),
            attrs: [("dir".to_string(), "auto".to_string())].into(),
        },
    };
    let mut starts = start.into_iter().flatten();
    let start = starts.find(|start| candidate.get(*start) == Some(&paragraph))?;
    let end = subtree_ends(candidate)[start];
    let [Data::Text(text)] = [&candidate.get(start + 1)?.data] else {
        return None;
    };
    let text = text.trim();
    let mut behind = text.split('<').skip(1).map(|rest| rest.chars().next());
    let begins_tag = |next: Option<char>| {
        next.is_some_and(|char| char.is_ascii_alphanumeric() || matches!(char, '_' | '/' | '!'))
    };
    if end != start + 2 || !behind.any(begins_tag) {
        return None;
    }

    let (before, after) = around_hidden(note, text)?;
    let texts = |nodes: &[Node]| nodes.iter().filter_map(text_of).collect::<String>();
    // What is in front of it on the page is so in the note, too, and what is behind it.
    let is_right_place = is_within(&texts(&candidate[..start]), &before)
        && is_within(&texts(&candidate[end..]), &after);
    if !is_right_place {
        return None;
    }
    let mut rest = candidate.clone();
    remove(&mut rest, start);
    let goes_on = first_difference(obsidian, &rest).is_none_or(|next| next > at);
    goes_on.then_some(rest)
}

/// What the note has in front of and behind this text, which has a comment in it or beside it.
fn around_hidden(note: &str, text: &str) -> Option<(String, String)> {
    let (note, mut plain, mut comments) = (note.replace("\r\n", "\n"), String::new(), Vec::new());
    let mut rest = note.as_str();
    while let Some((before, comment)) = rest.split_once("<!--") {
        plain += before;
        comments.push(plain.len());
        rest = comment.split_once("-->")?.1;
    }
    plain += rest;
    let (before, after) = plain.split_once(text)?;
    let is_space = |char: char| matches!(char, ' ' | '\t');
    let first = before.trim_end_matches(is_space);
    let last = after.trim_start_matches(is_space);
    let has_comment = comments
        .iter()
        .any(|at| (first.len()..=plain.len() - last.len()).contains(at));
    let is_alone = (first.is_empty() || first.ends_with("\n\n"))
        && (last.trim().is_empty() || last.starts_with("\n\n"));
    let hides = |part: &str| {
        let signs = ["<", "%%", "$$", "```", "~~~"];
        part.starts_with("---") || signs.into_iter().any(|sign| part.contains(sign))
    };
    (has_comment && is_alone && !hides(before) && !hides(after))
        .then(|| (before.to_string(), after.to_string()))
}

/// Whether the text has all these letters and digits in this order, with others between them.
fn is_within(page: &str, note: &str) -> bool {
    let mut note = note.chars();
    let mut letters = page.chars().filter(|char| char.is_alphanumeric());
    letters.all(|letter| note.any(|char| char == letter))
}

fn text_of(node: &Node) -> Option<&str> {
    match &node.data {
        Data::Text(text) => Some(text),
        _ => None,
    }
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

/// The element as HTML in the note has it. Nothing if it could be from Markdown, or if the note has more or fewer tags
/// of this name than Obsidian's page, as nothing tells then which is which: one may be in code or in a comment.
fn written_as(note: &str, obsidian: &Tree, at: usize) -> Option<Node> {
    let name = obsidian[at].name();
    if MARKDOWN.contains(&name) || is_made_by_the_app(&obsidian[at]) {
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
