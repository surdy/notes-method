//! A page that comes in parts, one for each embedded note, and is put together from their trees.
//!
//! Notesmith's app does so because an embed has `div`s, also where it is in a paragraph. No text
//! can say that: a browser that reads it ends the paragraph at the first `div`. And what is wrong
//! in the HTML of one note cannot change another, as each is read alone.
//!
//! A capture is a text all the same. Obsidian's page had the `div` in the paragraph, and the text
//! that was saved does not read back like that. So the page is written as such a text too, and
//! both are read in the same way. **Only the judge does that.** The app never writes the tree as
//! HTML: that is what the parts are for.
//!
//! Then an embed inside of a paragraph and one behind it can read the same. So there is a second
//! comparison, of the tree that is in the app, `Answer::in_the_app`, with the one that Obsidian's text was
//! written from, `html::as_written`.

use crate::candidates::Renderer;
use crate::corpus::Document;
use crate::html::{self, Tree};
use html5ever::ns;
use html5ever::serialize::{SerializeOpts, TraversalScope, serialize};
use markup5ever_rcdom::{Handle, Node, NodeData, RcDom, SerializableHandle};
use std::rc::Rc;

/// On the empty `span` where an embedded note belongs: the key of the page and the number of the part.
const PART: &str = "data-ns-part";
/// On the box of a task: the key and where the task is in the file. The app takes it away, and
/// Obsidian has nothing like it.
const MARK: &str = "data-ns-mark";
/// The class of the element in the frame that has the note.
const CONTENT: &str = "markdown-preview-view";
/// The classes of the `span` of an embedded note. The card of a file does not have both.
const EMBED: [&str; 2] = ["internal-embed", "markdown-embed"];

pub struct Parts {
    /// As it is in the attributes.
    pub key: String,
    /// The first is the page itself. The number of a part is its place here.
    pub parts: Vec<Part>,
}

pub struct Part {
    /// What the embed has around the note. The first part has none. For the card of a file, it is all
    /// there is, and `html` is empty.
    pub frame: String,
    pub html: String,
}

/// What belongs into the `span` that asks for a part.
#[derive(Clone)]
struct Ready {
    nodes: Vec<Handle>,
    is_card: bool,
}

/// What a candidate has for a page.
pub enum Answer {
    Text(String),
    Parts(Parts),
}

impl Answer {
    pub fn of(
        renderer: &dyn Renderer,
        document: &Document,
        strict_line_breaks: bool,
    ) -> anyhow::Result<Self> {
        Ok(match renderer.parts(document, strict_line_breaks)? {
            Some(parts) => Self::Parts(parts),
            None => Self::Text(renderer.html(document, strict_line_breaks)?),
        })
    }

    pub fn tree(&self) -> Result<Tree, String> {
        match self {
            Self::Text(html) => html::parse(html),
            Self::Parts(parts) => parts.tree(),
        }
    }

    /// The page as it is in the app, with what is put into its places, and not as a browser reads the text of
    /// it. Without parts there is none.
    pub fn in_the_app(&self) -> Option<Result<Tree, String>> {
        match self {
            Self::Text(_) => None,
            Self::Parts(parts) => Some(parts.in_the_app()),
        }
    }
}

impl Parts {
    /// Fails if a part is not there exactly once, or if the app could do nothing sensible with it.
    pub fn tree(&self) -> Result<Tree, String> {
        let page = self.page()?;
        if self.parts.len() == 1 {
            // Nothing was put together, and it reads as the same page without parts would.
            return Ok(html::nodes(&page));
        }
        double_first_line_breaks(&page.document);
        html::parse(&text(&page.document)?)
    }

    fn in_the_app(&self) -> Result<Tree, String> {
        // Not written and read again: an `input`, for example, would lose what is in it.
        html::nodes_as_written(&self.page()?)
    }

    /// All in one tree, as in the app.
    fn page(&self) -> Result<RcDom, String> {
        let [page, embeds @ ..] = &self.parts[..] else {
            return Err("a page without parts".into());
        };
        if !page.frame.is_empty() {
            return Err("the page itself has a frame".into());
        }
        // From the last to the first, so that all that a part asks for is ready.
        let mut ready: Vec<Option<Ready>> = vec![None; self.parts.len()];
        for (at, part) in embeds.iter().enumerate().rev() {
            let number = at + 1;
            let content = html::read(&part.html)?;
            let frame = html::read(&part.frame)?;
            // The app cannot find it there.
            for template in elements(&frame.document) {
                if name(&template) != Some("template") {
                    continue;
                }
                if is_place(&template) || below(&template).iter().any(is_place) {
                    return Err(format!("the place for part {number} is in a template"));
                }
            }
            self.fill(number, &content.document, &mut ready)?;
            let mut places = Vec::new();
            for element in elements(&frame.document) {
                if attribute(&element, PART)
                    .or(attribute(&element, MARK))
                    .is_some()
                {
                    return Err(format!("the frame of part {number} has marks"));
                }
                if is_embedded_note(&element) {
                    return Err(format!("the frame of part {number} has an embedded note"));
                }
                if is_place(&element) {
                    places.push(element);
                }
            }
            // A doctype, a comment or white space is no card.
            let is_card =
                places.is_empty() && part.html.is_empty() && !elements(&frame.document).is_empty();
            match &places[..] {
                [place] if place.children.borrow().is_empty() => {
                    place.children.replace(take(&content.document));
                }
                [] if is_card => {}
                _ => return Err(format!("the frame of part {number} has no place for it")),
            }
            let nodes = take(&frame.document);
            ready[number] = Some(Ready { nodes, is_card });
        }
        let page = html::read(&page.html)?;
        self.fill(0, &page.document, &mut ready)?;
        if let Some(left) = ready.iter().position(Option::is_some) {
            return Err(format!("nothing asks for part {left}"));
        }
        Ok(page)
    }

    /// Puts what is ready where the part asks for it, and takes the marks away.
    fn fill(
        &self,
        number: usize,
        root: &Handle,
        ready: &mut [Option<Ready>],
    ) -> Result<(), String> {
        for element in elements(root) {
            let is_asking = |it: &Handle| {
                attribute(it, PART)
                    .or_else(|| attribute(it, MARK))
                    .is_some()
            };
            // The app looks for neither there.
            if name(&element) == Some("template") && below(&element).iter().any(is_asking) {
                return Err(format!("part {number} has marks in a template"));
            }
            if let Some(mark) = remove_attribute(&element, MARK) {
                let is_box = name(&element) == Some("input")
                    && attribute(&element, "type").as_deref() == Some("checkbox");
                if number != 0 || !is_box || self.number(&mark).is_none() {
                    return Err(format!("part {number} has a wrong mark: {mark:?}"));
                }
            }
            let Some(asked) = remove_attribute(&element, PART) else {
                if is_embedded_note(&element) {
                    return Err(format!(
                        "part {number} has an embedded note that is no part"
                    ));
                }
                continue;
            };
            let wrong = |why| format!("part {number} asks for {asked:?}: {why}");
            let is_place = name(&element) == Some("span") && element.children.borrow().is_empty();
            if !is_place {
                return Err(wrong("not in an empty span"));
            }
            let other = self
                .number(&asked)
                .ok_or_else(|| wrong("no number of this page"))?;
            // Otherwise a part could be in itself.
            if other <= number {
                return Err(wrong("not a later part"));
            }
            let part = ready.get_mut(other).and_then(Option::take);
            let part = part.ok_or_else(|| wrong("not there, or used before"))?;
            // An empty note without a place for it, by mistake.
            if part.is_card && is_embedded_note(&element) {
                return Err(wrong("the frame has no place for the note"));
            }
            element.children.replace(part.nodes);
        }
        Ok(())
    }

    /// The number after the key.
    fn number(&self, value: &str) -> Option<usize> {
        let number = value.strip_prefix(&self.key)?.strip_prefix(' ')?;
        let is_number = number.bytes().all(|it| it.is_ascii_digit());
        number.parse().ok().filter(|_| is_number)
    }
}

/// All below the `html` element that is around what was read, in the order of the page. The content
/// of a `template` becomes its children, or it would not be written.
fn elements(root: &Handle) -> Vec<Handle> {
    let wrapped = root.children.borrow();
    wrapped.iter().flat_map(below).collect()
}

fn below(root: &Handle) -> Vec<Handle> {
    let mut elements = Vec::new();
    let mut open = root.children.borrow().clone();
    open.reverse();
    while let Some(node) = open.pop() {
        if let NodeData::Element {
            template_contents, ..
        } = &node.data
        {
            if let Some(contents) = template_contents.take() {
                node.children.replace(contents.children.take());
            }
            elements.push(node.clone());
        }
        open.extend(node.children.borrow().iter().rev().cloned());
    }
    elements
}

/// Out of what was read, which would empty them when it is dropped, whoever else has them.
fn take(root: &Handle) -> Vec<Handle> {
    let wrapped = root.children.borrow();
    wrapped
        .iter()
        .flat_map(|html| html.children.take())
        .collect()
}

fn name(node: &Node) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } if name.ns == ns!(html) => Some(&name.local),
        _ => None,
    }
}

fn attribute(node: &Node, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    let attrs = attrs.borrow();
    let found = attrs.iter().find(|it| &*it.name.local == name);
    found.map(|it| it.value.to_string())
}

/// Where the content of a part goes. That of a `template` is not among its children.
fn is_place(element: &Handle) -> bool {
    let class = attribute(element, "class").unwrap_or_default();
    class.split_ascii_whitespace().any(|name| name == CONTENT)
}

/// Without a part of its own it falls apart where the app reads the text it is in.
fn is_embedded_note(node: &Node) -> bool {
    let class = attribute(node, "class").unwrap_or_default();
    let has = |wanted| class.split_ascii_whitespace().any(|name| name == wanted);
    EMBED.into_iter().all(has)
}

fn remove_attribute(node: &Node, name: &str) -> Option<String> {
    let value = attribute(node, name)?;
    if let NodeData::Element { attrs, .. } = &node.data {
        attrs.borrow_mut().retain(|it| &*it.name.local != name);
    }
    Some(value)
}

/// At the start of a `pre` the first one is not read.
fn double_first_line_breaks(root: &Handle) {
    for element in elements(root) {
        if !matches!(name(&element), Some("pre" | "textarea" | "listing")) {
            continue;
        }
        if let Some(first) = element.children.borrow().first()
            && let NodeData::Text { contents } = &first.data
            && contents.borrow().starts_with('\n')
        {
            let more = format!("\n{}", contents.borrow());
            contents.replace(more.into());
        }
    }
}

/// As a browser writes it.
fn text(root: &Handle) -> Result<String, String> {
    let mut written = Vec::new();
    for html in root.children.borrow().iter() {
        let options = SerializeOpts {
            traversal_scope: TraversalScope::ChildrenOnly(None),
            ..SerializeOpts::default()
        };
        let html = SerializableHandle::from(Rc::clone(html));
        serialize(&mut written, &html, options).map_err(|error| error.to_string())?;
    }
    String::from_utf8(written).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus;
    use crate::pdf::{self, Tag, next_tag};
    use crate::rules::Counts;
    use std::path::Path;

    /// Where the element with this start tag ends: before and behind its end tag.
    fn end(html: &str, start: &Tag) -> (usize, usize) {
        let (mut depth, mut at) = (1, start.next);
        loop {
            let tag = next_tag(html, at).expect("a browser wrote the end of each element");
            at = tag.next;
            if tag.name == start.name {
                depth = if tag.is_end { depth - 1 } else { depth + 1 };
            }
            if depth == 0 {
                return (tag.text.start, tag.text.end);
            }
        }
    }

    fn find<'h>(html: &'h str, name: &str, class: &str) -> Option<Tag<'h>> {
        let mut at = 0;
        loop {
            let tag = next_tag(html, at)?;
            if !tag.is_end && tag.name == name && tag.has_class(class) {
                return Some(tag);
            }
            at = tag.next;
        }
    }

    /// Obsidian's page as it would come in parts.
    fn take_apart(page: &str) -> Vec<Part> {
        let mut parts = vec![Part {
            frame: String::new(),
            html: page.into(),
        }];
        let mut number = 0;
        while number < parts.len() {
            while let Some(embed) = find(&parts[number].html, "span", "internal-embed") {
                let html = &parts[number].html;
                let (inside, _) = end(html, &embed);
                let frame = &html[embed.next..inside];
                // The class is only for `find`, and comes back below.
                let tag = &html[embed.text.start..embed.next - 1];
                let tag = tag.replacen("internal-embed", "internal-embed-", 1);
                let before = &html[..embed.text.start];
                let part = if embed.has_class("markdown-embed") {
                    let place = find(frame, "div", CONTENT).expect("a place for the note");
                    let (last, _) = end(frame, &place);
                    Some(Part {
                        frame: format!("{}{}", &frame[..place.next], &frame[last..]),
                        html: frame[place.next..last].into(),
                    })
                } else {
                    // The card of a file.
                    let is_card = frame.contains("<div");
                    is_card.then(|| Part {
                        frame: frame.into(),
                        html: String::new(),
                    })
                };
                parts[number].html = match &part {
                    Some(_) => {
                        let ask = format!("{tag} {PART}=\"k {}\">", parts.len());
                        format!("{before}{ask}{}", &html[inside..])
                    }
                    None => format!("{before}{tag}>{}", &html[embed.next..]),
                };
                parts.extend(part);
            }
            number += 1;
        }
        for part in &mut parts {
            part.html = part.html.replace("internal-embed- ", "internal-embed ");
        }
        parts
    }

    /// So putting it together adds no difference of its own, whatever is in the notes.
    #[test]
    fn the_pages_of_obsidian_come_out_as_they_were() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let vaults = corpus::load(&root).unwrap();
        let documents = vaults.iter().flat_map(|vault| &vault.documents);
        let (mut pages, mut embeds, mut wrong) = (0, 0, Vec::new());
        let mut unreadable = Vec::new();
        for document in documents {
            for page in document.pages.iter().flatten() {
                let html = pdf::empty_viewers(&page.html, &mut Counts::default());
                let Ok(expected) = html::parse(&html) else {
                    continue;
                };
                if let Err(error) = html::as_written(&html) {
                    unreadable.push(format!("{}: {error}", document.path));
                }
                let parts = take_apart(&html);
                if parts.len() == 1 {
                    continue;
                }
                pages += 1;
                embeds += parts.len() - 1;
                let key = "k".into();
                let answer = Answer::Parts(Parts { key, parts });
                let tree = answer.tree();
                let in_the_app = answer.in_the_app().unwrap();
                if tree.as_ref() != Ok(&expected) || in_the_app != html::as_written(&html) {
                    wrong.push(format!("{}: {:?}", document.path, tree.err()));
                }
            }
        }
        assert!(pages > 100, "{pages} pages, {embeds} embeds");
        // What is decided instead is written by hand.
        let mut folders = vec![root.join(crate::waived::PAGES)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|it| it == "html") {
                    let html = std::fs::read_to_string(&path).unwrap();
                    if let Err(error) = html::as_written(&html) {
                        unreadable.push(format!("{}: {error}", path.display()));
                    }
                }
            }
        }
        assert!(unreadable.is_empty(), "{unreadable:#?}");
        assert!(wrong.is_empty(), "{} of {pages}: {wrong:#?}", wrong.len());
    }
}
