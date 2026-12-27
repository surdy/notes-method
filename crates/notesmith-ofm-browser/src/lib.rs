//! Reads a page as a browser does.

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, QualName, local_name, ns, parse_fragment};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// The name has `svg:` before it if it is one of a drawing.
    Element(usize, String, BTreeMap<String, String>),
    Text(usize, String),
}

/// What `innerHTML` of a `div` makes of it, in the order of the page. The numbers are how deep each is.
pub fn tree(html: &str) -> Vec<Node> {
    let div = QualName::new(None, ns!(html), local_name!("div"));
    let dom = parse_fragment(
        RcDom::default(),
        ParseOpts::default(),
        div,
        Vec::new(),
        true,
    )
    .one(html);
    let children = |node: &Handle, depth: usize| -> Vec<(Handle, usize)> {
        let children = node.children.borrow();
        children
            .iter()
            .rev()
            .map(|it| (it.clone(), depth))
            .collect()
    };
    let root = dom.document.children.borrow()[0].clone();
    let mut open = children(&root, 0);
    let mut nodes = Vec::new();
    while let Some((node, depth)) = open.pop() {
        match &node.data {
            NodeData::Element { name, attrs, .. } => {
                let attributes = attrs.borrow();
                let attributes = attributes
                    .iter()
                    .map(|it| (it.name.local.to_string(), it.value.to_string()));
                let name = if name.ns == ns!(html) {
                    name.local.to_string()
                } else {
                    format!("svg:{}", name.local)
                };
                nodes.push(Node::Element(depth, name, attributes.collect()));
            }
            NodeData::Text { contents } => {
                nodes.push(Node::Text(depth, contents.borrow().to_string()));
            }
            NodeData::Comment { contents } => panic!("a comment: {contents}"),
            _ => panic!("something else"),
        }
        open.extend(children(&node, depth + 1));
    }
    nodes
}
