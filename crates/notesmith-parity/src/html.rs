//! HTML as a tree that can be compared node by node.

use crate::pdf::{Tag, next_tag};
use html5ever::tokenizer::{
    BufferQueue, Tag as TagToken, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer,
    TokenizerOpts,
};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts, TreeSink, create_element};
use html5ever::{QualName, TokenizerResult, local_name, ns};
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

/// Parse a page that a browser has written, such as a capture, as a browser would.
///
/// But a line break right behind the start of a `pre` stays: a browser writes it as it is, though it does not read it.
pub fn parse_written(html: &str) -> Result<Tree, String> {
    Ok(nodes(&read_as(html, true)?))
}

/// The tree that such a text was written from. A browser that writes a page gives each element its end, and a
/// `div` in a `p` stays there, though a browser that reads that text ends the `p` before it.
///
/// Fails for a text that no browser wrote: with an element without its end, an end without its element, or a tag
/// that is not one. Names are in lower case.
pub fn as_written(html: &str) -> Result<Tree, String> {
    // No rule of the parser is about these names, so each element ends where the text says.
    const OTHER: &str = "x-";
    let mut other = String::with_capacity(html.len() * 5 / 4);
    let mut open: Vec<(Tag, Space)> = Vec::new();
    let mut at = 0;
    while let Some(tag) = next_tag(html, at) {
        other.push_str(&html[at..tag.text.start]);
        at = tag.next;
        let wrong = |why| format!("{why}: {}", &html[tag.text.clone()]);
        let space = if tag.is_end {
            open.pop()
                .filter(|(start, _)| start.name == tag.name)
                .ok_or_else(|| wrong("the end of no element that is open"))?
                .1
        } else {
            if !tag
                .name
                .starts_with(|first: char| first.is_ascii_alphabetic())
            {
                return Err(wrong("no tag"));
            }
            Space::of(tag.name, open.last())
        };
        let slash = if tag.is_end { "/" } else { "" };
        let rest = &html[tag.text.start + 1 + slash.len()..tag.text.end];
        let start = format!("{slash}{OTHER}{}", space.prefix());
        other.push_str(&format!("<{start}{rest}"));
        if space == Space::Html {
            // That of a `style`, for example, which has no tags.
            let raw = &html[tag.text.end..tag.next];
            other.push_str(&raw.replace('&', "&amp;").replace('<', "&lt;"));
        } else {
            // A `style` of SVG has what any other element has.
            at = tag.text.end;
        }
        if tag.is_end {
            continue;
        }
        if space == Space::Html && tag.is_void() {
            other.push_str(&format!("</{OTHER}{}>", tag.name));
        } else {
            open.push((tag, space));
        }
    }
    if let Some((tag, _)) = open.last() {
        return Err(format!("no end of: <{}>", tag.name));
    }
    let mut rest = &html[at..];
    other.push_str(rest);
    while let Some(start) = rest.find('<') {
        let comment = &rest[start..];
        let end = comment.find("-->").filter(|_| comment.starts_with("<!--"));
        rest = &comment[end.ok_or("a tag or a comment that does not end")? + 3..];
    }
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

/// Which elements the name of one is about. A browser does not write it, but it follows from those around it.
#[derive(Clone, Copy, PartialEq)]
enum Space {
    Html,
    Svg,
    MathMl,
}

impl Space {
    /// The one of an element with this name in the one that is open.
    fn of(name: &str, open: Option<&(Tag, Self)>) -> Self {
        let is = |name: &str, names: &[&str]| names.iter().any(|it| name.eq_ignore_ascii_case(it));
        let around = open.map_or(Self::Html, |(tag, space)| {
            let has_html = match space {
                Self::Html => true,
                Self::Svg => is(tag.name, &["foreignObject", "desc", "title"]),
                Self::MathMl if is(tag.name, &["annotation-xml"]) => tag
                    .attribute("encoding")
                    .is_some_and(|it| is(it, &["text/html", "application/xhtml+xml"])),
                Self::MathMl => is(tag.name, &["mi", "mo", "mn", "ms", "mtext"]),
            };
            if has_html { Self::Html } else { *space }
        });
        match around {
            Self::Html if is(name, &["svg"]) => Self::Svg,
            Self::Html if is(name, &["math"]) => Self::MathMl,
            _ => around,
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Html => "",
            Self::Svg => "svg:",
            Self::MathMl => "mathml:",
        }
    }
}

/// The nodes as they are, for comparing them with those of `as_written`.
pub(crate) fn nodes_as_written(dom: &RcDom) -> Result<Tree, String> {
    check_depth(dom, true)?;
    let mut tree: Tree = Vec::new();
    for mut node in nodes(dom) {
        match &mut node.data {
            Data::Element { name, attrs } => {
                name.make_ascii_lowercase();
                let lower = |(name, value): (String, String)| (name.to_ascii_lowercase(), value);
                *attrs = std::mem::take(attrs).into_iter().map(lower).collect();
            }
            // Nobody can see in what is written that these are two.
            Data::Text(text) => {
                if let Some(Node {
                    depth,
                    data: Data::Text(before),
                }) = tree.last_mut()
                    && *depth == node.depth
                {
                    before.push_str(text);
                    continue;
                }
            }
            Data::Comment(_) => {}
        }
        tree.push(node);
    }
    Ok(tree)
}

pub(crate) fn read(html: &str) -> Result<RcDom, String> {
    read_as(html, false)
}

fn read_as(html: &str, is_written: bool) -> Result<RcDom, String> {
    let dom = RcDom::default();
    let div = create_element(
        &dom,
        QualName::new(None, ns!(html), local_name!("div")),
        Vec::new(),
    );
    let builder = TreeBuilder::new_for_fragment(dom, div, None, TreeBuilderOpts::default());
    let options = TokenizerOpts {
        initial_state: Some(builder.tokenizer_state_for_context_elem(true)),
        ..TokenizerOpts::default()
    };
    let builder = Builder {
        builder,
        is_written,
    };
    let tokenizer = Tokenizer::new(builder, options);
    let input = BufferQueue::default();
    let mut rest = html;
    while !rest.is_empty() {
        let end = (CHUNK..rest.len()).find(|&at| rest.is_char_boundary(at));
        let (chunk, after) = rest.split_at(end.unwrap_or(rest.len()));
        input.push_back(chunk.into());
        // It stops at the end of each script, which does not run here.
        while !matches!(tokenizer.feed(&input), TokenizerResult::Done) {}
        rest = after;
        check_depth(&tokenizer.sink.builder.sink, false)?;
    }
    tokenizer.end();
    let dom = tokenizer.sink.builder.sink.finish();
    check_depth(&dom, true)?;
    Ok(dom)
}

/// Builds the tree from the tags and texts of a page.
struct Builder {
    builder: TreeBuilder<Handle, RcDom>,
    is_written: bool,
}

impl TokenSink for Builder {
    type Handle = Handle;

    fn process_token(&self, token: Token, line: u64) -> TokenSinkResult<Handle> {
        let is_start = matches!(
            token,
            Token::TagToken(TagToken {
                kind: TagKind::StartTag,
                ..
            })
        );
        let result = self.builder.process_token(token, line);
        if self.is_written && is_start {
            // Only the builder knows whether this was the start of a `pre` of HTML. If so, it leaves out a line break
            // that comes next. After anything else it does not, and an error does nothing more than that.
            let nothing = Token::ParseError("a line break may follow".into());
            let _ = self.builder.process_token(nothing, line);
        }
        result
    }

    fn end(&self) {
        self.builder.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.builder
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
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
