//! What is left of a page if only its structure counts. Obsidian's page and the page of every
//! candidate go through the same function.
//!
//! - Kept: paragraphs, headings, lists with their start, items with their task character,
//!   quotes, code blocks with their language, tables with their alignment, dividers, line
//!   breaks, emphasis, strong, strikethrough, highlights, code, links and embeds with their
//!   target, math, and all text.
//! - Dropped: all other attributes, buttons, icons, checkboxes, comments, and white space that
//!   nobody sees, which is all but one space inside a line, and all beside blocks and breaks.
//! - Any other element is replaced by what is in it.

use crate::writer::percent_decode;
use notesmith_parity::html::{Data, Node, Tree, subtree_ends};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub depth: usize,
    /// An element with what is kept of its attributes, or `"` and the text.
    pub what: String,
}

const DROPPED: &[&str] = &["button", "input", "script", "style"];
const BLOCKS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "blockquote",
    "pre",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "hr",
    "br",
];
const INLINES: &[&str] = &["em", "strong", "del", "mark", "code", "a"];

pub fn skeleton(tree: &Tree) -> Vec<Item> {
    let ends = subtree_ends(tree);
    let mut items: Vec<Item> = Vec::new();
    // For each element around the node: its depth before, and whether it was kept.
    let mut around: Vec<(usize, bool)> = Vec::new();
    let mut code_ends = 0;
    let mut index = 0;
    while let Some(node) = tree.get(index) {
        around.retain(|(depth, _)| *depth < node.depth);
        let depth = around.iter().filter(|(_, kept)| *kept).count();
        let name = node.name();
        if let Data::Text(text) = &node.data {
            push_text(&mut items, depth, text, index < code_ends);
            index += 1;
            continue;
        }
        if DROPPED.contains(&name) || name.starts_with("svg:") || name == "#comment" {
            index = ends[index];
            continue;
        }
        let what = describe(node, tree.get(index + 1));
        around.push((node.depth, what.is_some()));
        if let Some(what) = what {
            let is_leaf = what.starts_with("embed");
            if name == "pre" {
                code_ends = ends[index];
            }
            items.push(Item { depth, what });
            if is_leaf {
                index = ends[index];
                continue;
            }
        }
        index += 1;
    }
    trim(items)
}

fn describe(node: &Node, child: Option<&Node>) -> Option<String> {
    let attribute = |name| node.attr(name).unwrap_or_default();
    let name = node.name();
    if name == "img" || node.has_class("internal-embed") {
        return Some(format!("embed {}", percent_decode(attribute("src"))));
    }
    if node.has_class("math") {
        return Some(format!("math block={}", node.has_class("math-block")));
    }
    Some(match name {
        "ol" => format!("ol {}", node.attr("start").unwrap_or("1")),
        "li" => match node.attr("data-task") {
            Some(task) => format!("li [{task}]"),
            None => "li".into(),
        },
        "td" | "th" => format!("{name} {}", attribute("align")).trim_end().into(),
        "a" => format!("a {}", percent_decode(attribute("href"))),
        "pre" => {
            let class = child.map(|code| code.attr("class").unwrap_or_default());
            let class = class
                .and_then(|class| class.split(' ').next())
                .unwrap_or_default();
            format!("pre {}", class.trim_start_matches("language-"))
                .trim_end()
                .into()
        }
        _ if BLOCKS.contains(&name) || INLINES.contains(&name) => name.into(),
        _ => return None,
    })
}

fn push_text(items: &mut Vec<Item>, depth: usize, text: &str, verbatim: bool) {
    let mut kept = String::from("\"");
    for char in text.chars() {
        let is_space = matches!(char, ' ' | '\t' | '\n' | '\r');
        if verbatim || !is_space {
            kept.push(char);
        } else if !kept.ends_with(' ') {
            kept.push(' ');
        }
    }
    // Two texts are next to each other where an element between them was dropped.
    match items.last_mut() {
        Some(last) if last.depth == depth && last.what.starts_with('"') => {
            last.what.push_str(&kept[1..])
        }
        _ => items.push(Item { depth, what: kept }),
    }
}

/// Leave one space between two words of a line, and none at its edges, as a browser does.
fn trim(mut items: Vec<Item>) -> Vec<Item> {
    /// What the line has so far.
    #[derive(Clone, Copy)]
    enum Line {
        Nothing,
        Text(usize),
        Other,
    }
    fn end(line: &mut Line, items: &mut [Item]) {
        if let Line::Text(last) = *line {
            let length = items[last].what.trim_end_matches(' ').len();
            items[last].what.truncate(length);
        }
        *line = Line::Nothing;
    }
    let mut line = Line::Nothing;
    // Depths of the blocks around the item, and of the code block.
    let mut blocks: Vec<usize> = Vec::new();
    let mut code: Option<usize> = None;
    for index in 0..items.len() {
        let depth = items[index].depth;
        while blocks.pop_if(|block| *block >= depth).is_some() {
            end(&mut line, &mut items);
        }
        code = code.filter(|code| *code < depth);
        let name = items[index].what.split(' ').next().unwrap_or_default();
        if BLOCKS.contains(&name) {
            if name == "pre" {
                code = Some(depth);
            }
            end(&mut line, &mut items);
            blocks.push(depth);
        } else if code.is_some() {
        } else if name.starts_with('"') {
            let after_space = match line {
                Line::Nothing => true,
                Line::Text(last) => items[last].what.ends_with(' '),
                Line::Other => false,
            };
            let mut text = items[index].what[1..].replace("  ", " ");
            if after_space {
                text = text.trim_start_matches(' ').to_string();
            }
            if !text.is_empty() {
                line = Line::Text(index);
            }
            items[index].what = format!("\"{text}");
        } else if matches!(name, "embed" | "math") {
            line = Line::Other;
        }
    }
    end(&mut line, &mut items);
    items.retain(|item| item.what != "\"");
    items
}

/// As text, to show it.
pub fn show(items: &[Item]) -> String {
    let line = |item: &Item| format!("{}{}\n", "  ".repeat(item.depth.min(40)), item.what);
    items.iter().map(line).collect()
}
