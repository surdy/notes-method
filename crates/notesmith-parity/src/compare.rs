//! Where two results part, and what to call that place.

use crate::html::{Data, Node, Tree};
use crate::json::{Json, Text};
use crate::metadata::same;
use similar::{Algorithm, capture_diff_slices_deadline};
use std::time::{Duration, Instant};

/// How many elements a group is named after, from the innermost.
const GROUP_DEPTH: usize = 8;
/// How much of a long value to show, in characters.
const SHOWN: usize = 100;

/// The first difference between Obsidian and a candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    /// The syntax or metadata field it is about.
    pub feature: String,
    /// Where it is without positions, and what kind of difference it is. Cases that share
    /// a feature and a group are likely to have the same cause.
    pub group: String,
    /// The exact place.
    pub path: String,
    pub obsidian: String,
    pub candidate: String,
}

impl Difference {
    /// There is nothing to compare: a panic, a missing file, a field with no counterpart.
    pub fn failure(feature: &str, group: &str, detail: impl Into<String>) -> Self {
        Self {
            feature: feature.into(),
            group: group.into(),
            path: String::new(),
            obsidian: String::new(),
            candidate: detail.into(),
        }
    }
}

pub fn html(obsidian: &Tree, candidate: &Tree) -> Option<Difference> {
    let index = (0..obsidian.len().max(candidate.len()))
        .find(|&index| obsidian.get(index) != candidate.get(index))?;
    let (ours, theirs) = (candidate.get(index), obsidian.get(index));
    // Where both have a node, the deeper one is a child that the other side does not have.
    let (tree, node, what) = match (theirs, ours) {
        (Some(theirs), Some(ours)) if theirs.depth == ours.depth => {
            (obsidian, theirs, difference(theirs, ours))
        }
        (theirs, Some(ours)) if theirs.is_none_or(|theirs| theirs.depth < ours.depth) => {
            (candidate, ours, "not in Obsidian".to_string())
        }
        (Some(theirs), _) => (obsidian, theirs, "missing".to_string()),
        (None, _) => return None,
    };
    let line = ancestors(tree, index);
    let names: Vec<_> = line.iter().map(|&at| tree[at].name()).collect();
    let skipped = names.len().saturating_sub(GROUP_DEPTH);
    let dots = if skipped > 0 { "… > " } else { "" };
    let path: Vec<_> = line.iter().map(|&at| numbered(tree, at)).collect();
    let (obsidian, candidate) = excerpts(theirs, ours);
    Some(Difference {
        feature: feature(tree, &line, node),
        group: format!("{dots}{}: {what}", names[skipped..].join(" > ")),
        path: path.join(" > "),
        obsidian,
        candidate,
    })
}

pub fn metadata(
    field: &str,
    obsidian: Option<&Json>,
    candidate: Option<&Json>,
) -> Option<Difference> {
    let show = |value: Option<&Json>| shorten(&show_json(value), 0);
    let Some(first) = differences(field, obsidian, candidate).into_iter().next() else {
        // Whatever kept it from being found, it must not pass.
        return (!same_or_nothing(obsidian, candidate)).then(|| Difference {
            feature: field.to_string(),
            group: format!("{field}: {UNLOCATED}"),
            path: field.to_string(),
            obsidian: show(obsidian),
            candidate: show(candidate),
        });
    };
    Some(Difference {
        feature: field.to_string(),
        group: format!("{}: {}", first.at.group, first.what),
        path: first.at.path,
        obsidian: show(first.obsidian),
        candidate: show(first.candidate),
    })
}

/// Every difference in a field, with what each side has.
pub fn metadata_diff(field: &str, obsidian: Option<&Json>, candidate: Option<&Json>) -> String {
    let found = differences(field, obsidian, candidate);
    if found.is_empty() && !same_or_nothing(obsidian, candidate) {
        let (theirs, ours) = (show_json(obsidian), show_json(candidate));
        return format!("{field}: {UNLOCATED}\n- {theirs}\n+ {ours}\n");
    }
    found
        .iter()
        .map(|found| {
            let (theirs, ours) = (show_json(found.obsidian), show_json(found.candidate));
            format!("{}: {}\n- {theirs}\n+ {ours}\n", found.at.path, found.what)
        })
        .collect()
}

const UNLOCATED: &str = "different, but nobody knows where";

fn same_or_nothing(a: Option<&Json>, b: Option<&Json>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

fn show_json(value: Option<&Json>) -> String {
    value.map_or("nothing".to_string(), Json::to_string)
}

/// A node of the candidate's page that is wrong whatever Obsidian has.
pub fn wrong_node(candidate: &Tree, index: usize, what: &str) -> Difference {
    let line = ancestors(candidate, index);
    let path: Vec<_> = line.iter().map(|&at| numbered(candidate, at)).collect();
    let node = &candidate[index];
    let (_, excerpt) = excerpts(None, Some(node));
    Difference {
        feature: feature(candidate, &line, node),
        group: format!("{}: {what}", node.name()),
        path: path.join(" > "),
        obsidian: String::new(),
        candidate: excerpt,
    }
}

/// Every difference between two trees, as a diff of their nodes.
pub fn html_diff(obsidian: &Tree, candidate: &Tree) -> String {
    let lines = |tree: &Tree| -> Vec<String> {
        tree.iter()
            .map(|node| format!("{}{node}", "  ".repeat(node.depth.min(40))))
            .collect()
    };
    let (obsidian, candidate) = (lines(obsidian), lines(candidate));
    let deadline = Some(Instant::now() + Duration::from_secs(10));
    capture_diff_slices_deadline(Algorithm::Myers, &obsidian, &candidate, deadline)
        .iter()
        .flat_map(|op| op.iter_changes(&obsidian, &candidate))
        .map(|change| format!("{}{}\n", change.tag(), change.value()))
        .collect()
}

fn difference(theirs: &Node, ours: &Node) -> String {
    match (&theirs.data, &ours.data) {
        (
            Data::Element {
                name: a,
                attrs: theirs,
            },
            Data::Element {
                name: b,
                attrs: ours,
            },
        ) if a == b => {
            let mut names: Vec<&str> = theirs
                .iter()
                .filter(|(name, value)| ours.get(*name) != Some(value))
                .map(|(name, _)| name.as_str())
                .chain(
                    ours.keys()
                        .filter(|name| !theirs.contains_key(*name))
                        .map(String::as_str),
                )
                .collect();
            names.sort_unstable();
            format!("attributes {}", names.join(", "))
        }
        (Data::Text(_), Data::Text(_)) | (Data::Comment(_), Data::Comment(_)) => "text".into(),
        _ => format!("{} instead", ours.name()),
    }
}

/// The node and everything it is in, outermost first.
fn ancestors(tree: &Tree, index: usize) -> Vec<usize> {
    let mut line = vec![index];
    let mut depth = tree[index].depth;
    for at in (0..index).rev() {
        if tree[at].depth < depth {
            depth = tree[at].depth;
            line.push(at);
        }
    }
    line.reverse();
    line
}

/// The node's name and its number among its siblings of that name.
fn numbered(tree: &Tree, index: usize) -> String {
    let node = &tree[index];
    let before = tree[..index]
        .iter()
        .rev()
        .take_while(|other| other.depth >= node.depth)
        .filter(|other| other.depth == node.depth && other.name() == node.name())
        .count();
    format!("{}:{}", node.name(), before + 1)
}

fn feature(tree: &Tree, line: &[usize], node: &Node) -> String {
    if let (Data::Text(text), 1) = (&node.data, line.len()) {
        if text.trim().is_empty() {
            return "white space between blocks".into();
        }
    }
    let marked = line.iter().rev().find_map(|&at| marked_feature(&tree[at]));
    marked.unwrap_or(tree[line[0]].name()).to_string()
}

/// The piece of syntax that this element stands for.
fn marked_feature(node: &Node) -> Option<&'static str> {
    let by_class = node.classes().find_map(|class| match class {
        "math" => Some("math"),
        "mermaid" => Some("diagram"),
        "internal-link" | "wikilink" => Some("internal link"),
        "external-link" => Some("external link"),
        "tag" => Some("tag"),
        "frontmatter" => Some("frontmatter"),
        "task-list-item" => Some("task"),
        _ if class.starts_with("callout") => Some("callout"),
        _ if class.starts_with("footnote") => Some("footnote"),
        _ if class.contains("embed") => Some("embed"),
        _ => None,
    });
    by_class.or(match node.name() {
        "pre" | "code" => Some("code"),
        "table" | "thead" | "tbody" | "tr" | "th" | "td" => Some("table"),
        "blockquote" => Some("quote"),
        "ul" | "ol" | "li" => Some("list"),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some("heading"),
        "hr" => Some("divider"),
        "img" => Some("image"),
        "a" => Some("link"),
        "mark" => Some("highlight"),
        "del" | "s" => Some("strikethrough"),
        "strong" | "em" => Some("emphasis"),
        "p" => Some("paragraph"),
        _ => None,
    })
}

fn excerpts(theirs: Option<&Node>, ours: Option<&Node>) -> (String, String) {
    let show = |node: Option<&Node>| node.map_or("nothing".to_string(), Node::to_string);
    let (theirs, ours) = (show(theirs), show(ours));
    let same = theirs
        .chars()
        .zip(ours.chars())
        .take_while(|(a, b)| a == b)
        .count();
    (shorten(&theirs, same), shorten(&ours, same))
}

/// Cut a long text down to what is around the character at `focus`.
fn shorten(text: &str, focus: usize) -> String {
    let length = text.chars().count();
    if length <= SHOWN {
        return text.to_string();
    }
    let start = focus.saturating_sub(SHOWN / 2).min(length - SHOWN);
    let middle: String = text.chars().skip(start).take(SHOWN).collect();
    let before = if start > 0 { "…" } else { "" };
    let after = if start + SHOWN < length { "…" } else { "" };
    format!("{before}{middle}{after}")
}

struct At {
    path: String,
    group: String,
    depth: usize,
}

struct Found<'a> {
    at: At,
    what: String,
    obsidian: Option<&'a Json>,
    candidate: Option<&'a Json>,
}

/// Collect the differences, in Obsidian's order.
fn walk<'a>(
    field: &str,
    at: At,
    obsidian: Option<&'a Json>,
    candidate: Option<&'a Json>,
    found: &mut Vec<Found<'a>>,
) {
    let what = match (obsidian, candidate) {
        (None, None) => return,
        (Some(_), None) => "missing".into(),
        (None, Some(_)) => "not in Obsidian".into(),
        (Some(theirs), Some(ours)) if same(theirs, ours) => return,
        (Some(Json::List(theirs)), Some(Json::List(ours))) => {
            for index in 0..theirs.len().max(ours.len()) {
                let at = At {
                    path: format!("{}[{index}]", at.path),
                    group: format!("{}[]", at.group),
                    depth: at.depth + 1,
                };
                walk(field, at, theirs.get(index), ours.get(index), found);
            }
            return;
        }
        (Some(theirs @ Json::Object(a)), Some(ours @ Json::Object(b))) => {
            let extra = b.iter().filter(|(key, _)| find(theirs, key).is_none());
            for (key, _) in a.iter().chain(extra) {
                let name = if is_users_key(field, at.depth) {
                    "*".into()
                } else {
                    key.to_string()
                };
                let at = At {
                    path: format!("{}.{key}", at.path),
                    group: format!("{}.{name}", at.group),
                    depth: at.depth + 1,
                };
                walk(field, at, find(theirs, key), find(ours, key), found);
            }
            return;
        }
        (Some(theirs), Some(ours)) if kind(theirs) == kind(ours) => "value".into(),
        (Some(theirs), Some(ours)) => format!("{} instead of {}", kind(ours), kind(theirs)),
    };
    found.push(Found {
        at,
        what,
        obsidian,
        candidate,
    });
}

fn find<'a>(object: &'a Json, key: &Text) -> Option<&'a Json> {
    match object {
        Json::Object(entries) => entries
            .iter()
            .find(|(other, _)| other == key)
            .map(|(_, value)| value),
        _ => None,
    }
}

fn differences<'a>(
    field: &str,
    obsidian: Option<&'a Json>,
    candidate: Option<&'a Json>,
) -> Vec<Found<'a>> {
    let at = At {
        path: field.to_string(),
        group: field.to_string(),
        depth: 0,
    };
    let mut found = Vec::new();
    walk(field, at, obsidian, candidate, &mut found);
    found
}

/// Whether the keys at this depth come from the note, so that they do not name a group.
fn is_users_key(field: &str, depth: usize) -> bool {
    match field {
        "frontmatter" => true,
        "blocks" | "resolvedLinks" | "unresolvedLinks" => depth == 0,
        _ => false,
    }
}

fn kind(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "boolean",
        Json::Number(_) => "number",
        Json::Text(_) => "text",
        Json::List(_) => "list",
        Json::Object(_) => "object",
    }
}
