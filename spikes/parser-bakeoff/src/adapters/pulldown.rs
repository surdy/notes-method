use super::Candidate;
use crate::tree::{Align, Kind, Node, Target, merge_texts};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, html};

pub const CANDIDATE: Candidate = Candidate {
    name: "pulldown-cmark",
    parse,
    own_html: Some(|text| {
        let mut page = String::new();
        html::push_html(&mut page, Parser::new_ext(text, options()));
        page
    }),
    // Half of the work happens while the events are read.
    only_parse: Some(|text| {
        Parser::new_ext(text, options())
            .into_offset_iter()
            .for_each(drop);
    }),
};

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
}

fn parse(text: &str) -> Node {
    let mut open = vec![Node::new(Kind::Document, Some(0..text.len()))];
    for (event, span) in Parser::new_ext(text, options()).into_offset_iter() {
        let leaf = |kind| Node::new(kind, Some(span.clone()));
        let node = match event {
            Event::Start(tag) => {
                open.push(leaf(start(tag)));
                continue;
            }
            Event::End(_) => {
                let Some(node) = open.pop() else { continue };
                close(node)
            }
            Event::Text(text) => match open.last_mut().map(|node| &mut node.kind) {
                Some(Kind::CodeBlock { text: all, .. } | Kind::Frontmatter(all)) => {
                    all.push_str(&text);
                    continue;
                }
                _ => leaf(Kind::Text(text.to_string())),
            },
            Event::Html(html) => match open.last_mut().map(|node| &mut node.kind) {
                Some(Kind::HtmlBlock(all)) => {
                    all.push_str(&html);
                    continue;
                }
                _ => leaf(Kind::Html(html.to_string())),
            },
            Event::InlineHtml(html) => leaf(Kind::Html(html.to_string())),
            Event::Code(code) => leaf(Kind::Code(code.to_string())),
            Event::InlineMath(source) => leaf(Kind::Math {
                source: source.to_string(),
                display: false,
            }),
            Event::DisplayMath(source) => leaf(Kind::Math {
                source: source.to_string(),
                display: true,
            }),
            Event::FootnoteReference(name) => leaf(Kind::FootnoteRef(name.to_string())),
            Event::SoftBreak => leaf(Kind::SoftBreak),
            Event::HardBreak => leaf(Kind::HardBreak),
            Event::Rule => leaf(Kind::Rule),
            Event::TaskListMarker(checked) => {
                // The paragraph of a loose item is open, too.
                for node in open.iter_mut().rev() {
                    if let Kind::Item { task } = &mut node.kind {
                        *task = Some(if checked { 'x' } else { ' ' });
                        break;
                    }
                }
                continue;
            }
        };
        if let Some(parent) = open.last_mut() {
            parent.children.push(node);
        }
    }
    let mut document = open.remove(0);
    document.children = merge_texts(std::mem::take(&mut document.children));
    document
}

fn start(tag: Tag) -> Kind {
    let target = |kind: LinkType, url: &str, title: &str| Target {
        url: if kind == LinkType::Email {
            format!("mailto:{url}")
        } else {
            url.to_string()
        },
        title: title.to_string(),
        reference: matches!(
            kind,
            LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut
        ),
    };
    match tag {
        Tag::Paragraph => Kind::Paragraph,
        Tag::Heading { level, .. } => Kind::Heading(level as u8),
        Tag::BlockQuote(_) => Kind::Quote,
        Tag::CodeBlock(kind) => Kind::CodeBlock {
            info: match kind {
                CodeBlockKind::Indented => String::new(),
                CodeBlockKind::Fenced(info) => info.to_string(),
            },
            text: String::new(),
        },
        Tag::HtmlBlock => Kind::HtmlBlock(String::new()),
        // Only the paragraphs in the items say whether it is loose. See `close`.
        Tag::List(start) => Kind::List {
            start,
            loose: false,
        },
        Tag::Item => Kind::Item { task: None },
        Tag::FootnoteDefinition(_) => Kind::Definition,
        Tag::Table(align) => Kind::Table(
            align
                .iter()
                .map(|align| match align {
                    Alignment::None => Align::None,
                    Alignment::Left => Align::Left,
                    Alignment::Center => Align::Center,
                    Alignment::Right => Align::Right,
                })
                .collect(),
        ),
        Tag::TableHead | Tag::TableRow => Kind::Row,
        Tag::TableCell => Kind::Cell,
        Tag::Emphasis => Kind::Emphasis,
        Tag::Strong => Kind::Strong,
        Tag::Strikethrough => Kind::Strike,
        Tag::Link {
            link_type: LinkType::WikiLink { .. },
            dest_url,
            ..
        } => Kind::Wiki {
            target: dest_url.to_string(),
            embed: false,
        },
        Tag::Image {
            link_type: LinkType::WikiLink { .. },
            dest_url,
            ..
        } => Kind::Wiki {
            target: dest_url.to_string(),
            embed: true,
        },
        Tag::Link {
            link_type,
            dest_url,
            title,
            ..
        } => Kind::Link(target(link_type, &dest_url, &title)),
        Tag::Image {
            link_type,
            dest_url,
            title,
            ..
        } => Kind::Image(target(link_type, &dest_url, &title)),
        Tag::MetadataBlock(_) => Kind::Frontmatter(String::new()),
        other => panic!("no counterpart for {other:?}"),
    }
}

fn close(mut node: Node) -> Node {
    match &mut node.kind {
        Kind::List { loose, .. } => {
            let mut inside = node.children.iter().flat_map(|item| &item.children);
            *loose = inside.any(|child| child.kind == Kind::Paragraph && child.span.is_some());
        }
        Kind::Frontmatter(text) => *text = text.trim_end_matches(['\n', '\r']).to_string(),
        // In a tight list the text is directly in the item. The other candidates have a
        // paragraph there, too, which the writer leaves out. This one has no position.
        Kind::Item { .. } => {
            let mut children: Vec<Node> = Vec::new();
            for child in std::mem::take(&mut node.children) {
                if child.is_block() {
                    children.push(child);
                    continue;
                }
                match children.last_mut() {
                    Some(last) if last.kind == Kind::Paragraph && last.span.is_none() => {
                        last.children.push(child);
                    }
                    _ => children.push(Node::new(Kind::Paragraph, None).with(vec![child])),
                }
            }
            node.children = children;
        }
        _ => {}
    }
    node
}
