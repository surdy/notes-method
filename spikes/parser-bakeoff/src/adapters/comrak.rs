use super::Candidate;
use crate::tree::{Align, Kind, Node, Target, merge_texts};
use comrak::nodes::{ListType, NodeValue, Sourcepos, TableAlignment};
use comrak::{Arena, Options, format_html, parse_document};

pub const CANDIDATE: Candidate = Candidate {
    name: "comrak",
    parse,
    own_html: Some(own_html),
    only_parse: Some(|text| {
        parse_document(&Arena::new(), text, &options());
    }),
};

fn options() -> Options<'static> {
    let mut options = Options::default();
    let extension = &mut options.extension;
    extension.strikethrough = true;
    extension.table = true;
    extension.autolink = true;
    extension.tasklist = true;
    extension.footnotes = true;
    extension.inline_footnotes = true;
    extension.front_matter_delimiter = Some("---".into());
    extension.math_dollars = true;
    extension.wikilinks_title_after_pipe = true;
    extension.highlight = true;
    extension.ofm_callouts = true;
    extension.ofm_comments = true;
    extension.ofm_block_ids = true;
    options.parse.relaxed_tasklist_matching = true;
    options.parse.leave_footnote_definitions = true;
    options.parse.leave_link_reference_definitions = true;
    options.render.r#unsafe = true;
    options
}

fn own_html(text: &str) -> String {
    let arena = Arena::new();
    let options = options();
    let mut html = String::new();
    // Writing to a string cannot fail.
    let _ = format_html(parse_document(&arena, text, &options), &options, &mut html);
    html
}

struct Source<'a> {
    text: &'a str,
    /// Where each line starts.
    lines: Vec<usize>,
}

impl Source<'_> {
    fn new(text: &str) -> Source<'_> {
        // comrak does not count a byte order mark, and ends lines at `\r`, too.
        let mark = if text.starts_with('\u{feff}') { 3 } else { 0 };
        let bytes = text.as_bytes();
        let mut lines = vec![mark];
        for at in mark..bytes.len() {
            if bytes[at] == b'\n' || (bytes[at] == b'\r' && bytes.get(at + 1) != Some(&b'\n')) {
                lines.push(at + 1);
            }
        }
        Source { text, lines }
    }

    fn span(&self, position: Sourcepos) -> Option<std::ops::Range<usize>> {
        let offset = |line: usize, column: usize| {
            Some(self.lines.get(line.checked_sub(1)?)? + column.checked_sub(1)?)
        };
        let start = offset(position.start.line, position.start.column)?;
        // The end is the last byte. Column 0 means that the last line is empty.
        let end = self.lines.get(position.end.line.checked_sub(1)?)? + position.end.column;
        (start <= end && end <= self.text.len()).then_some(start..end)
    }
}

fn parse(text: &str) -> Node {
    let arena = Arena::new();
    let root = parse_document(&arena, text, &options());
    let nodes = convert(root, &Source::new(text));
    nodes
        .into_iter()
        .next()
        .unwrap_or(Node::new(Kind::Document, None))
}

fn convert(node: comrak::nodes::Node<'_>, source: &Source) -> Vec<Node> {
    let children = || {
        merge_texts(
            node.children()
                .flat_map(|child| convert(child, source))
                .collect(),
        )
    };
    let ast = node.data();
    let target = |link: &comrak::nodes::NodeLink| Target {
        url: link.url.clone(),
        title: link.title.clone(),
        reference: link.reference.is_some(),
    };
    let list = |list: &comrak::nodes::NodeList| Kind::List {
        start: (list.list_type == ListType::Ordered).then_some(list.start as u64),
        loose: !list.tight,
    };
    let kind = match &ast.value {
        NodeValue::Document => Kind::Document,
        NodeValue::FrontMatter(text) => {
            let inner = text
                .trim_end()
                .strip_prefix("---")
                .and_then(|text| text.strip_suffix("---"));
            let inner = inner.unwrap_or_default();
            Kind::Frontmatter(inner.trim_matches(['\n', '\r']).to_string())
        }
        // There is no callout in the common tree. Its title is a paragraph.
        NodeValue::BlockQuote | NodeValue::Callout(_) => Kind::Quote,
        NodeValue::CalloutTitle => return children(),
        NodeValue::List(value) => list(value),
        NodeValue::Item(_) => Kind::Item { task: None },
        NodeValue::TaskItem(task) => Kind::Item {
            task: Some(task.symbol.unwrap_or(' ')),
        },
        NodeValue::CodeBlock(code) => Kind::CodeBlock {
            info: code.info.clone(),
            text: code.literal.clone(),
        },
        NodeValue::HtmlBlock(html) => Kind::HtmlBlock(html.literal.clone()),
        NodeValue::Paragraph => Kind::Paragraph,
        NodeValue::Heading(heading) => Kind::Heading(heading.level),
        NodeValue::ThematicBreak(_) => Kind::Rule,
        NodeValue::LinkReferenceDefinition(_) | NodeValue::FootnoteDefinition(_) => {
            Kind::Definition
        }
        NodeValue::Table(table) => Kind::Table(
            table
                .alignments
                .iter()
                .map(|align| match align {
                    TableAlignment::None => Align::None,
                    TableAlignment::Left => Align::Left,
                    TableAlignment::Center => Align::Center,
                    TableAlignment::Right => Align::Right,
                })
                .collect(),
        ),
        NodeValue::TableRow(_) => Kind::Row,
        NodeValue::TableCell => Kind::Cell,
        NodeValue::Text(text) => Kind::Text(text.to_string()),
        NodeValue::SoftBreak => Kind::SoftBreak,
        NodeValue::LineBreak => Kind::HardBreak,
        NodeValue::Code(code) => Kind::Code(code.literal.clone()),
        NodeValue::HtmlInline(html) => Kind::Html(html.clone()),
        NodeValue::Emph(_) => Kind::Emphasis,
        NodeValue::Strong(_) => Kind::Strong,
        NodeValue::Strikethrough(_) => Kind::Strike,
        NodeValue::Highlight => Kind::Highlight,
        NodeValue::Link(link) => Kind::Link(target(link)),
        NodeValue::Image(link) => Kind::Image(target(link)),
        NodeValue::WikiLink(link) => Kind::Wiki {
            target: link.url.clone(),
            embed: link.embed,
        },
        NodeValue::Math(math) => Kind::Math {
            source: math.literal.clone(),
            display: math.display_math,
        },
        NodeValue::FootnoteReference(reference) => Kind::FootnoteRef(reference.name.clone()),
        NodeValue::CommentInline(_) | NodeValue::MultilineComment(_) | NodeValue::BlockId(_) => {
            Kind::Comment
        }
        other => panic!("no counterpart for {}", other.xml_node_name()),
    };
    vec![Node::new(kind, source.span(ast.sourcepos)).with(children())]
}
