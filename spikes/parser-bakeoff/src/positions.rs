//! Do the candidates say where things are? Three checks:
//!
//! - **sound**: a span is inside the file, between characters, inside its parent's and not
//!   before the end of the node before it.
//! - **exact**: the text at the span of an inline node starts and ends with the markers of such
//!   a node. This finds spans that are off by the prefix of a container or a line ending.
//! - **Obsidian's**: sections, headings, list items, links and embeds in Obsidian's metadata have
//!   a node of that kind with that very span. Only in notes whose structure the candidate gets
//!   right, because elsewhere the node may not exist.

use crate::adapters;
use crate::score::{contained, notes, obsidian, ours};
use crate::skeleton::skeleton;
use crate::tree::{Kind, Node};
use notesmith_parity::corpus::Vault;
use notesmith_parity::json::Json;
use notesmith_parity::metadata::obsidian_fields;
use notesmith_parity::rules::Counts;
use std::collections::BTreeMap;
use std::ops::Range;

/// How many there are, how many are right, and some that are not.
#[derive(Default)]
struct Tally {
    all: usize,
    right: usize,
    /// Right but for white space at the end, which some candidates count in.
    nearly: usize,
    wrong: Vec<String>,
}

impl Tally {
    fn add(&mut self, right: bool, what: impl FnOnce() -> String) {
        self.all += 1;
        self.right += usize::from(right);
        if !right {
            self.wrong.push(what());
        }
    }
}

type Tallies = BTreeMap<String, Tally>;

/// With the name of a candidate, also what is wrong.
pub fn print(vaults: &[Vault], name: Option<&str>) {
    for candidate in adapters::all() {
        if name.is_some_and(|name| name != candidate.name) {
            continue;
        }
        let mut tallies = Tallies::new();
        for (vault, document, text) in notes(vaults) {
            let case = format!("{}/{}", vault.name, document.path);
            let Ok(tree) = contained(|| Ok((candidate.parse)(text))) else {
                continue;
            };
            for child in &tree.children {
                check(child, &(0..text.len()), text, &case, &mut tallies);
            }
            let same = obsidian(document, 0).is_ok_and(|theirs| {
                ours(&candidate, text, 0).is_ok_and(|ours| skeleton(&theirs) == skeleton(&ours))
            });
            let metadata = document.metadata.as_ref().ok().and_then(|metadata| {
                obsidian_fields(metadata, text.as_bytes(), &mut Counts::default()).ok()
            });
            if let (true, Some(metadata)) = (same, metadata) {
                for (field, value) in metadata.fields {
                    let Some(Json::List(entries)) = value else {
                        continue;
                    };
                    for entry in &entries {
                        compare(&field, entry, &tree, text, &case, &mut tallies);
                    }
                }
            }
        }
        println!("=== {}", candidate.name);
        for (
            check,
            Tally {
                all,
                right,
                nearly,
                wrong,
            },
        ) in tallies
        {
            print!("{check:<34} {right:>6} of {all:>6}");
            if check.starts_with("Obsidian") {
                print!(", {nearly:>6} without white space at the end");
            }
            println!();
            if name.is_some() {
                for case in wrong.iter().take(12) {
                    println!("    {}", case.chars().take(200).collect::<String>());
                }
            }
        }
    }
}

fn check(node: &Node, parent: &Range<usize>, text: &str, case: &str, tallies: &mut Tallies) {
    let name = name(&node.kind);
    // The adapters make some paragraphs and texts up, which have no span.
    let made_up = matches!(node.kind, Kind::Text(_) | Kind::Paragraph | Kind::SoftBreak);
    if let Some(span) = &node.span {
        let slice = text.get(span.clone());
        let sound = slice.is_some() && parent.start <= span.start && span.end <= parent.end;
        tallies.entry("sound".into()).or_default().add(sound, || {
            format!(
                "{case}: {name} {span:?} in {parent:?} {:?}",
                slice.unwrap_or("not text")
            )
        });
        if let Some(markers) = markers(&node.kind) {
            let exact = slice.is_some_and(|slice| {
                markers.iter().any(|(start, end)| {
                    slice.len() >= start.len() + end.len()
                        && slice.starts_with(start)
                        && slice.ends_with(end)
                })
            });
            tallies
                .entry(format!("exact {name}"))
                .or_default()
                .add(exact, || {
                    format!("{case}: {span:?} {:?}", slice.unwrap_or("not text"))
                });
        }
    } else if !made_up {
        tallies
            .entry("has a span".into())
            .or_default()
            .add(false, || format!("{case}: {name}"));
    }
    let mut inside = node.span.clone().unwrap_or(parent.clone());
    for child in &node.children {
        check(child, &inside, text, case, tallies);
        if let Some(span) = &child.span {
            inside.start = inside.start.max(span.end.min(inside.end));
        }
    }
}

fn name(kind: &Kind) -> String {
    let name = format!("{kind:?}");
    name.split([' ', '(', '{'])
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

fn markers(kind: &Kind) -> Option<&'static [(&'static str, &'static str)]> {
    Some(match kind {
        Kind::Emphasis => &[("*", "*"), ("_", "_")],
        Kind::Strong => &[("**", "**"), ("__", "__")],
        Kind::Strike => &[("~", "~")],
        Kind::Highlight => &[("==", "==")],
        Kind::Code(_) => &[("`", "`")],
        // The last one is an address without any markers.
        Kind::Link(_) => &[
            ("[", ")"),
            ("[", "]"),
            ("<", ">"),
            ("http", ""),
            ("www.", ""),
            ("", ".com"),
        ],
        Kind::Image(_) => &[("![", ")"), ("![", "]")],
        Kind::Wiki { embed: false, .. } => &[("[[", "]]")],
        Kind::Wiki { embed: true, .. } => &[("![[", "]]")],
        Kind::Math { .. } => &[("$", "$")],
        Kind::FootnoteRef(_) => &[("[^", "]")],
        _ => return None,
    })
}

fn compare(field: &str, entry: &Json, tree: &Node, text: &str, case: &str, tallies: &mut Tallies) {
    let position = |name| entry.get("position")?.get(name)?.as_index();
    let (Some(start), Some(end)) = (position("start"), position("end")) else {
        return;
    };
    let section = match entry.get("type") {
        Some(Json::Text(name)) => name.to_string(),
        _ => String::new(),
    };
    let is_that: fn(&Kind) -> bool = match (field, section.as_str()) {
        ("sections", "paragraph") => |kind| matches!(kind, Kind::Paragraph),
        ("sections" | "headings", "heading" | "") => |kind| matches!(kind, Kind::Heading(_)),
        ("sections", "code") => |kind| matches!(kind, Kind::CodeBlock { .. }),
        ("sections", "list") => |kind| matches!(kind, Kind::List { .. }),
        ("sections", "blockquote" | "callout") => |kind| matches!(kind, Kind::Quote),
        ("sections", "table") => |kind| matches!(kind, Kind::Table(_)),
        ("sections", "thematicBreak") => |kind| matches!(kind, Kind::Rule),
        ("sections", "html") => |kind| matches!(kind, Kind::HtmlBlock(_)),
        ("listItems", _) => |kind| matches!(kind, Kind::Item { .. }),
        ("links" | "embeds", _) => {
            |kind| matches!(kind, Kind::Link(_) | Kind::Image(_) | Kind::Wiki { .. })
        }
        _ => return,
    };
    let trimmed = |span: &Range<usize>| {
        let end = text
            .get(span.clone())
            .map_or(span.end, |text| span.start + text.trim_end().len());
        span.start..end
    };
    let place = start..end;
    let found = has(tree, is_that, &|span| *span == place);
    let nearly = found || has(tree, is_that, &|span| trimmed(span) == trimmed(&place));
    let tally = tallies
        .entry(format!("Obsidian's {field} {section}"))
        .or_default();
    tally.nearly += usize::from(nearly);
    tally.add(found, || {
        format!(
            "{case}: {start}..{end} {:?}",
            text.get(start..end).unwrap_or("not text")
        )
    });
}

fn has(node: &Node, is_that: fn(&Kind) -> bool, is_there: &dyn Fn(&Range<usize>) -> bool) -> bool {
    (is_that(&node.kind) && node.span.as_ref().is_some_and(is_there))
        || node
            .children
            .iter()
            .any(|child| has(child, is_that, is_there))
}
