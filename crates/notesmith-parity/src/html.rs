//! HTML as a tree that can be compared node by node.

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
    /// Where a rule has taken out something that cannot be compared.
    Unseen(&'static str),
}

/// Parse as a browser would when it assigns `innerHTML` of a `div`.
pub fn parse(html: &str) -> Tree {
    let div = QualName::new(None, ns!(html), local_name!("div"));
    let dom = parse_fragment(
        RcDom::default(),
        ParseOpts::default(),
        div,
        Vec::new(),
        true,
    )
    .one(html);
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

fn attribute_name(name: &QualName) -> String {
    match &name.prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{}", name.local),
        _ => name.local.to_string(),
    }
}

/// The index just past the last descendant of the node at `index`.
pub fn subtree_end(tree: &[Node], index: usize) -> usize {
    let depth = tree[index].depth;
    tree[index + 1..]
        .iter()
        .position(|node| node.depth <= depth)
        .map_or(tree.len(), |offset| index + 1 + offset)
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
            Data::Unseen(_) => "#unseen",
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
            Data::Unseen(what) => write!(f, "[{what}, not compared]"),
        }
    }
}
