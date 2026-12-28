//! HTML as a tree that can be compared node by node.

use crate::pdf::next_tag;
use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, QualName, local_name, ns, parse_fragment};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::collections::BTreeMap;
use std::fmt;

/// A tree as the list of its nodes in document order. Two trees are equal exactly when
/// their lists are, and however deep the nesting, nothing here has to recurse.
pub type Tree = Vec<Node>;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Node {
    pub depth: usize,
    pub data: Data,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Data {
    Element {
        name: String,
        attrs: BTreeMap<String, String>,
    },
    Text(String),
    Comment(String),
}

/// Chrome, too, puts no element deeper than this.
pub const MAX_DEPTH: usize = 512;
/// How many bytes to parse before looking at the depth again. The parser takes time in
/// proportion to the depth for every tag, so checking only at the end would be too late.
const CHUNK: usize = 4 * 1024;

/// Parse as a browser would when it assigns `innerHTML` of a `div`. Fails if the result is
/// nested deeper than `MAX_DEPTH`.
pub fn parse(html: &str) -> Result<Tree, String> {
    Ok(nodes(&read(html)?))
}

/// The tree that such a text was written from. A browser that writes a page gives each element its end, and a
/// `div` in a `p` stays there, though a browser that reads that text ends the `p` before it.
///
/// The names are without that of SVG and MathML. A text that nobody wrote like that, without all its ends, gives another
/// tree than a browser.
pub fn as_written(html: &str) -> Result<Tree, String> {
    // No rule of the parser is about these names, so each element ends where the text says.
    const OTHER: &str = "x-";
    let mut other = String::with_capacity(html.len() * 5 / 4);
    let mut at = 0;
    while let Some(tag) = next_tag(html, at) {
        other.push_str(&html[at..tag.text.start]);
        let slash = if tag.is_end { "/" } else { "" };
        let rest = &html[tag.text.start + 1 + slash.len()..tag.text.end];
        other.push_str(&format!("<{slash}{OTHER}{rest}"));
        if tag.is_void() && !tag.is_end {
            other.push_str(&format!("</{OTHER}{}>", tag.name));
        }
        // That of a `style`, for example, which has no tags.
        let raw = &html[tag.text.end..tag.next];
        other.push_str(&raw.replace('&', "&amp;").replace('<', "&lt;"));
        at = tag.next;
    }
    other.push_str(&html[at..]);
    let mut tree = parse(&other)?;
    for node in &mut tree {
        if let Data::Element { name, .. } = &mut node.data
            && let Some(own) = name.strip_prefix(OTHER)
        {
            *name = own.to_string();
        }
    }
    Ok(tree)
}

pub(crate) fn read(html: &str) -> Result<RcDom, String> {
    let div = QualName::new(None, ns!(html), local_name!("div"));
    let mut parser = parse_fragment(
        RcDom::default(),
        ParseOpts::default(),
        div,
        Vec::new(),
        true,
    );
    let mut rest = html;
    while !rest.is_empty() {
        let end = (CHUNK..rest.len()).find(|&at| rest.is_char_boundary(at));
        let (chunk, after) = rest.split_at(end.unwrap_or(rest.len()));
        parser.process(chunk.into());
        rest = after;
        check_depth(&parser.tokenizer.sink.sink, false)?;
    }
    let dom = parser.finish();
    check_depth(&dom, true)?;
    Ok(dom)
}

/// What `read` has read.
pub(crate) fn nodes(dom: &RcDom) -> Tree {
    // The fragment is wrapped in an `html` element.
    let mut open: Vec<(Handle, usize)> = Vec::new();
    for root in dom.document.children.borrow().iter() {
        open.extend(
            root.children
                .borrow()
                .iter()
                .map(|child| (child.clone(), 0)),
        );
    }
    open.reverse();
    let mut tree = Tree::new();
    while let Some((node, depth)) = open.pop() {
        let first_child = open.len();
        let data = match &node.data {
            NodeData::Element {
                name,
                attrs,
                template_contents,
                ..
            } => {
                if let Some(contents) = &*template_contents.borrow() {
                    let children = contents.children.borrow();
                    open.extend(children.iter().map(|child| (child.clone(), depth + 1)));
                }
                Data::Element {
                    name: if name.ns == ns!(html) {
                        name.local.to_string()
                    } else if name.ns == ns!(svg) {
                        format!("svg:{}", name.local)
                    } else {
                        format!("mathml:{}", name.local)
                    },
                    attrs: attrs
                        .borrow()
                        .iter()
                        .map(|attr| (attribute_name(&attr.name), attr.value.to_string()))
                        .collect(),
                }
            }
            NodeData::Text { contents } => Data::Text(contents.borrow().to_string()),
            NodeData::Comment { contents } => Data::Comment(contents.to_string()),
            // The parser makes none of these inside a fragment.
            NodeData::Document
            | NodeData::Doctype { .. }
            | NodeData::ProcessingInstruction { .. } => continue,
        };
        tree.push(Node { depth, data });
        let children = node.children.borrow();
        open.extend(children.iter().map(|child| (child.clone(), depth + 1)));
        open[first_child..].reverse();
    }
    tree
}

/// Look at the whole tree, or only at where the parser is adding to it.
fn check_depth(dom: &RcDom, whole: bool) -> Result<(), String> {
    let first = |children: &[Handle]| match children {
        _ if whole => 0,
        // What does not belong in a table ends up in front of it.
        [.., last] if is_table(last) => children.len().saturating_sub(2),
        _ => children.len().saturating_sub(1),
    };
    // The document and the `html` element around the fragment are not part of it.
    let mut open = vec![(dom.document.clone(), 0)];
    while let Some((node, depth)) = open.pop() {
        if depth > MAX_DEPTH + 1 {
            return Err(format!("nested deeper than {MAX_DEPTH} levels"));
        }
        if let NodeData::Element {
            template_contents, ..
        } = &node.data
        {
            if let Some(contents) = &*template_contents.borrow() {
                let children = &contents.children.borrow()[..];
                let children = children[first(children)..].iter();
                open.extend(children.map(|child| (child.clone(), depth + 1)));
            }
        }
        let children = &node.children.borrow()[..];
        let children = children[first(children)..].iter();
        open.extend(children.map(|child| (child.clone(), depth + 1)));
    }
    Ok(())
}

fn is_table(node: &Handle) -> bool {
    matches!(&node.data, NodeData::Element { name, .. } if name.local == local_name!("table"))
}

fn attribute_name(name: &QualName) -> String {
    match &name.prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{}", name.local),
        _ => name.local.to_string(),
    }
}

/// For each node the index just past its last descendant.
pub fn subtree_ends(tree: &[Node]) -> Vec<usize> {
    let mut ends = vec![tree.len(); tree.len()];
    let mut open: Vec<usize> = Vec::new();
    for (index, node) in tree.iter().enumerate() {
        while let Some(&last) = open.last().filter(|last| tree[**last].depth >= node.depth) {
            ends[last] = index;
            open.pop();
        }
        open.push(index);
    }
    ends
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&str> {
        match &self.data {
            Data::Element { attrs, .. } => attrs.get(name).map(String::as_str),
            _ => None,
        }
    }

    pub fn name(&self) -> &str {
        match &self.data {
            Data::Element { name, .. } => name,
            Data::Text(_) => "#text",
            Data::Comment(_) => "#comment",
        }
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.classes().any(|name| name == class)
    }

    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class")
            .unwrap_or_default()
            .split_ascii_whitespace()
    }
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.data {
            Data::Element { name, attrs } => {
                write!(f, "<{name}")?;
                for (name, value) in attrs {
                    write!(f, " {name}={value:?}")?;
                }
                f.write_str(">")
            }
            Data::Text(text) => write!(f, "{text:?}"),
            Data::Comment(text) => write!(f, "<!--{text}-->"),
        }
    }
}
