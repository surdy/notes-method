//! Not a candidate. An old parser that behaves much like Obsidian, run as it is by
//! `reference/dump.mjs`, shows that the writer can reach a high score. It knows nothing of
//! Obsidian's own syntax.

use super::Candidate;
use crate::tree::{Align, Kind, Node, Target, merge_texts};
use anyhow::Context;
use notesmith_parity::rules::Offsets;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub const CANDIDATE: Candidate = Candidate {
    name: "reference",
    parse,
    own_html: None,
    only_parse: None,
};

type Trees = HashMap<String, Value>;

static TREES: OnceLock<Trees> = OnceLock::new();

fn read(json: &str) -> serde_json::Result<Trees> {
    // Some notes nest deeper than JSON usually does.
    let mut json = serde_json::Deserializer::from_str(json);
    json.disable_recursion_limit();
    HashMap::deserialize(&mut json)
}

/// Run the parser on these texts, through pipes, so that they are not written anywhere. It has
/// to be called before the first use. Errors say nothing about the texts.
pub fn ask(texts: &[&str]) -> anyhow::Result<()> {
    let program = std::env::var("BAKEOFF_REFERENCE_PROGRAM").unwrap_or("reference/dump.mjs".into());
    let trees = || {
        let mut node = Command::new("node")
            .arg(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        serde_json::to_writer(node.stdin.take()?, texts).ok()?;
        let output = node.wait_with_output().ok()?;
        let json = String::from_utf8(output.stdout).ok()?;
        output.status.success().then(|| read(&json).ok())?
    };
    let trees = trees().context("the reference parser did not run")?;
    TREES
        .set(trees)
        .ok()
        .context("the reference parser was asked too late")
}

/// Trees by the text that they are from.
fn trees() -> &'static Trees {
    TREES.get_or_init(|| {
        let path = std::env::var("BAKEOFF_REFERENCE").unwrap_or("reference/trees.json".into());
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{path}: {error}; run reference/dump.mjs first"));
        read(&text).unwrap_or_else(|error| panic!("{path}: {error}"))
    })
}

type Definitions<'a> = HashMap<&'a str, &'a Value>;

fn parse(text: &str) -> Node {
    let Some(tree) = trees().get(text) else {
        panic!("the reference parser failed on this text, or has not seen it");
    };
    let mut definitions = Definitions::new();
    define(tree, &mut definitions);
    let offsets = Offsets::new(text.as_bytes());
    convert(tree, &definitions, &offsets).remove(0)
}

fn string<'a>(node: &'a Value, name: &str) -> &'a str {
    node[name].as_str().unwrap_or_default()
}

fn list(node: &Value) -> &[Value] {
    node["children"].as_array().map_or(&[], Vec::as_slice)
}

fn define<'a>(node: &'a Value, definitions: &mut Definitions<'a>) {
    if node["type"] == "definition" {
        definitions
            .entry(string(node, "identifier"))
            .or_insert(node);
    }
    for child in list(node) {
        define(child, definitions);
    }
}

fn convert(node: &Value, definitions: &Definitions, offsets: &Offsets) -> Vec<Node> {
    let mut children = merge_texts(
        list(node)
            .iter()
            .flat_map(|child| convert(child, definitions, offsets))
            .collect(),
    );
    let offset = |name: &str| offsets.byte(node["position"][name]["offset"].as_u64()? as usize);
    let span = offset("start")
        .zip(offset("end"))
        .map(|(start, end)| start..end);
    let target = |from: &Value, reference| Target {
        url: string(from, "url").into(),
        title: string(from, "title").into(),
        reference,
    };
    let defined = || {
        let definition = definitions.get(string(node, "identifier"));
        definition.map(|definition| target(definition, true))
    };
    let text = || string(node, "value").to_string();
    let kind = match string(node, "type") {
        "root" => Kind::Document,
        "paragraph" => Kind::Paragraph,
        "heading" => Kind::Heading(node["depth"].as_u64().unwrap_or(1) as u8),
        "blockquote" => Kind::Quote,
        "list" => Kind::List {
            start: (node["ordered"] == true).then(|| node["start"].as_u64().unwrap_or(1)),
            loose: node["spread"] == true || list(node).iter().any(|item| item["spread"] == true),
        },
        "listItem" => Kind::Item {
            task: node["checked"]
                .as_bool()
                .map(|checked| if checked { 'x' } else { ' ' }),
        },
        "code" => Kind::CodeBlock {
            info: string(node, "lang").into(),
            text: if text().is_empty() {
                String::new()
            } else {
                text() + "\n"
            },
        },
        "html" => return vec![Node::new(Kind::Html(text()), span)],
        "thematicBreak" => Kind::Rule,
        "definition" => Kind::Definition,
        "table" => Kind::Table(
            node["align"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|align| match align.as_str() {
                    Some("left") => Align::Left,
                    Some("center") => Align::Center,
                    Some("right") => Align::Right,
                    _ => Align::None,
                })
                .collect(),
        ),
        "tableRow" => Kind::Row,
        "tableCell" => Kind::Cell,
        "text" => {
            let mut nodes = Vec::new();
            for (index, line) in text().split('\n').enumerate() {
                if index > 0 {
                    nodes.push(Node::new(Kind::SoftBreak, None));
                }
                if !line.is_empty() {
                    nodes.push(Node::new(Kind::Text(line.into()), None));
                }
            }
            return nodes;
        }
        "break" => Kind::HardBreak,
        "inlineCode" => Kind::Code(text()),
        "emphasis" => Kind::Emphasis,
        "strong" => Kind::Strong,
        "delete" => Kind::Strike,
        "link" => Kind::Link(target(node, false)),
        "image" => Kind::Image(target(node, false)),
        // Whoever uses the tree has to turn what is not defined back into text.
        "linkReference" | "imageReference" => match defined() {
            Some(target) if string(node, "type") == "linkReference" => Kind::Link(target),
            Some(target) => Kind::Image(target),
            None => return undefined(node, children),
        },
        other => panic!("no counterpart for {other}"),
    };
    if matches!(kind, Kind::Document | Kind::Quote | Kind::Item { .. }) {
        for child in &mut children {
            if let Kind::Html(html) = &child.kind {
                child.kind = Kind::HtmlBlock(html.clone());
            }
        }
    }
    vec![Node::new(kind, span).with(children)]
}

fn undefined(node: &Value, children: Vec<Node>) -> Vec<Node> {
    let text = |text: String| Node::new(Kind::Text(text), None);
    let suffix = match string(node, "referenceType") {
        "collapsed" => "][]".to_string(),
        "full" => format!("][{}]", string(node, "label")),
        _ => "]".to_string(),
    };
    if node["type"] == "imageReference" {
        return vec![text(format!("![{}{suffix}", string(node, "alt")))];
    }
    let mut nodes = vec![text("[".into())];
    nodes.extend(children);
    nodes.push(text(suffix));
    nodes
}
