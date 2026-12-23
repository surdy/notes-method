use super::Candidate;
use crate::tree::{Align, Kind, Node as Common, Target, merge_texts};
use markdown::mdast::{AlignKind, Node};
use markdown::{CompileOptions, Constructs, Options, ParseOptions, to_html_with_options, to_mdast};
use std::collections::HashMap;

pub const CANDIDATE: Candidate = Candidate {
    name: "markdown-rs",
    parse,
    own_html: Some(|text| {
        let options = Options {
            parse: options(),
            compile: CompileOptions {
                allow_dangerous_html: true,
                allow_dangerous_protocol: true,
                gfm_tagfilter: false,
                ..CompileOptions::gfm()
            },
        };
        to_html_with_options(text, &options).unwrap_or_default()
    }),
    only_parse: Some(|text| {
        let _ = to_mdast(text, &options());
    }),
};

fn options() -> ParseOptions {
    ParseOptions {
        constructs: Constructs {
            frontmatter: true,
            math_flow: true,
            math_text: true,
            ..Constructs::gfm()
        },
        gfm_strikethrough_single_tilde: false,
        ..ParseOptions::gfm()
    }
}

type Definitions = HashMap<String, (String, String)>;

fn parse(text: &str) -> Common {
    // It fails only for MDX, which is off.
    let tree = to_mdast(text, &options()).unwrap_or_else(|error| panic!("{error}"));
    let mut definitions = Definitions::new();
    define(&tree, &mut definitions);
    convert(&tree, &definitions).remove(0)
}

/// References are left open in this tree. The first definition counts.
fn define(node: &Node, definitions: &mut Definitions) {
    if let Node::Definition(link) = node {
        let target = (link.url.clone(), link.title.clone().unwrap_or_default());
        definitions.entry(link.identifier.clone()).or_insert(target);
    }
    for child in node.children().into_iter().flatten() {
        define(child, definitions);
    }
}

fn convert(node: &Node, definitions: &Definitions) -> Vec<Common> {
    let children = || -> Vec<Common> {
        let children = node.children().into_iter().flatten();
        merge_texts(
            children
                .flat_map(|child| convert(child, definitions))
                .collect(),
        )
    };
    let span = node.position().map(|at| at.start.offset..at.end.offset);
    let direct = |url: &String, title: &Option<String>| Target {
        url: url.clone(),
        title: title.clone().unwrap_or_default(),
        reference: false,
    };
    let defined = |identifier: &String| {
        let (url, title) = definitions.get(identifier).cloned().unwrap_or_default();
        Target {
            url,
            title,
            reference: true,
        }
    };
    let kind = match node {
        Node::Root(_) => Kind::Document,
        Node::Yaml(yaml) => Kind::Frontmatter(yaml.value.clone()),
        Node::Paragraph(_) => Kind::Paragraph,
        Node::Heading(heading) => Kind::Heading(heading.depth),
        Node::Blockquote(_) => Kind::Quote,
        Node::List(list) => Kind::List {
            start: list.ordered.then(|| list.start.unwrap_or(1).into()),
            loose: list.spread
                || list
                    .children
                    .iter()
                    .any(|item| matches!(item, Node::ListItem(item) if item.spread)),
        },
        Node::ListItem(item) => Kind::Item {
            task: item.checked.map(|checked| if checked { 'x' } else { ' ' }),
        },
        Node::Code(code) => Kind::CodeBlock {
            info: code.lang.clone().unwrap_or_default(),
            // The tree leaves out the last line ending.
            text: if code.value.is_empty() {
                String::new()
            } else {
                format!("{}\n", code.value)
            },
        },
        Node::Html(html) => {
            let inline = Kind::Html(html.value.clone());
            return vec![Common::new(inline, span)];
        }
        Node::ThematicBreak(_) => Kind::Rule,
        Node::Definition(_) | Node::FootnoteDefinition(_) => Kind::Definition,
        Node::Table(table) => Kind::Table(
            table
                .align
                .iter()
                .map(|align| match align {
                    AlignKind::None => Align::None,
                    AlignKind::Left => Align::Left,
                    AlignKind::Center => Align::Center,
                    AlignKind::Right => Align::Right,
                })
                .collect(),
        ),
        Node::TableRow(_) => Kind::Row,
        Node::TableCell(_) => Kind::Cell,
        // Line endings are part of the text.
        Node::Text(text) => return split_lines(&text.value, span),
        Node::Break(_) => Kind::HardBreak,
        Node::InlineCode(code) => Kind::Code(code.value.clone()),
        Node::Emphasis(_) => Kind::Emphasis,
        Node::Strong(_) => Kind::Strong,
        Node::Delete(_) => Kind::Strike,
        Node::Link(link) => Kind::Link(direct(&link.url, &link.title)),
        Node::Image(image) => Kind::Image(direct(&image.url, &image.title)),
        Node::LinkReference(link) => Kind::Link(defined(&link.identifier)),
        Node::ImageReference(image) => Kind::Image(defined(&image.identifier)),
        Node::InlineMath(math) => Kind::Math {
            source: math.value.clone(),
            display: false,
        },
        Node::Math(math) => Kind::Math {
            source: math.value.clone(),
            display: true,
        },
        Node::FootnoteReference(reference) => Kind::FootnoteRef(reference.identifier.clone()),
        other => panic!("no counterpart for {other:?}"),
    };
    let blocks = matches!(kind, Kind::Document | Kind::Quote | Kind::Item { .. });
    let mut children = children();
    if blocks {
        for child in &mut children {
            if let Kind::Html(html) = &child.kind {
                child.kind = Kind::HtmlBlock(html.clone());
            }
        }
    }
    vec![Common::new(kind, span).with(children)]
}

fn split_lines(text: &str, span: Option<std::ops::Range<usize>>) -> Vec<Common> {
    let mut nodes = Vec::new();
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            nodes.push(Common::new(Kind::SoftBreak, None));
        }
        if !line.is_empty() {
            let whole = if text.contains('\n') {
                None
            } else {
                span.clone()
            };
            nodes.push(Common::new(
                Kind::Text(line.trim_end_matches('\r').into()),
                whole,
            ));
        }
    }
    nodes
}
