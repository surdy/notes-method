//! Differences from Obsidian that are decided, and what else has to match on such a page.

use crate::html::{Data, Tree, subtree_ends};
use crate::known;
use crate::report::Results;
use anyhow::{Context, bail, ensure};
use std::collections::BTreeSet;
use std::path::Path;

pub const WAIVED: &str = "test-fixtures/obsidian-parity/waived.txt";

/// What does not count on the pages of a class, on either side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// An element with all that is in it.
    Whole(String),
    /// An element, but not what is in it.
    Around(String),
    /// An attribute of an element.
    Attribute(String, String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiver {
    /// The first line of its paragraph.
    pub class: String,
    pub parts: Vec<Part>,
    pub candidate: String,
    pub case: String,
}

pub fn read(repository: &Path) -> anyhow::Result<Vec<Waiver>> {
    let path = repository.join(WAIVED);
    let text = std::fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    parse(&text).context(WAIVED)
}

/// Each paragraph has comments with the class, the date and who decided, then a line `without:` with what does not
/// count, then its cases. One with nothing but comments is about the file.
pub fn parse(text: &str) -> anyhow::Result<Vec<Waiver>> {
    let mut waivers: Vec<Waiver> = Vec::new();
    let mut seen = BTreeSet::new();
    let lines: Vec<&str> = text.lines().collect();
    for paragraph in lines.split(|line| line.trim().is_empty()) {
        let comments = paragraph.iter().take_while(|line| line.starts_with('#'));
        let comments: Vec<_> = comments.map(|line| line[1..].trim()).collect();
        let [first, cases @ ..] = &paragraph[comments.len()..] else {
            continue;
        };
        let class = comments.first().copied().unwrap_or_default();
        ensure!(!class.is_empty(), "no class above: {first}");
        ensure!(
            is_decided(&comments.join(" ")),
            "no \"Decided by the maintainer on <date>\" above: {first}"
        );
        let parts = first
            .strip_prefix("without: ")
            .with_context(|| format!("not what is waived, `without: …`: {first}"))?;
        let parts: Vec<_> = parts.split(", ").map(part).collect::<Result<_, _>>()?;
        ensure!(!cases.is_empty(), "no cases: {class}");
        for line in cases {
            let (candidate, case) = line.split_once(' ').unwrap_or_default();
            let kind = case.strip_prefix(known::note(case)).unwrap_or_default();
            ensure!(
                !known::note(case).is_empty() && kind.starts_with(" :: html/"),
                "not a candidate and a page: {line}"
            );
            ensure!(seen.insert(*line), "there twice: {line}");
            waivers.push(Waiver {
                class: class.to_string(),
                parts: parts.clone(),
                candidate: candidate.to_string(),
                case: case.to_string(),
            });
        }
    }
    Ok(waivers)
}

fn is_decided(text: &str) -> bool {
    text.split("Decided by the maintainer on ")
        .skip(1)
        .any(|rest| {
            let date = rest.as_bytes().get(..10).unwrap_or_default();
            date.len() == 10
                && date.iter().enumerate().all(|(at, byte)| match at {
                    4 | 7 => *byte == b'-',
                    _ => byte.is_ascii_digit(),
                })
        })
}

/// `iframe`, `around form` or `img[src]`.
fn part(text: &str) -> anyhow::Result<Part> {
    let is_name = |name: &str| {
        let is_part =
            |it: char| it.is_ascii_lowercase() || it.is_ascii_digit() || "-:".contains(it);
        !name.is_empty() && name.chars().all(is_part)
    };
    let part = if let Some(name) = text.strip_prefix("around ") {
        Part::Around(name.to_string())
    } else if let Some((name, attribute)) = text.strip_suffix(']').and_then(|it| it.split_once('['))
    {
        ensure!(is_name(attribute), "not an attribute: {text}");
        Part::Attribute(name.to_string(), attribute.to_string())
    } else {
        Part::Whole(text.to_string())
    };
    match &part {
        Part::Whole(name) | Part::Around(name) | Part::Attribute(name, _) if is_name(name) => {
            Ok(part)
        }
        _ => bail!("not an element: {text}"),
    }
}

/// What is wrong with the waivers of a candidate. `known` is its list of known failures.
pub fn mistakes(waivers: &[Waiver], results: &Results, known: &BTreeSet<String>) -> Vec<String> {
    let mut mistakes = Vec::new();
    let own = waivers
        .iter()
        .filter(|waiver| waiver.candidate == results.candidate);
    for Waiver { case, .. } in own {
        let mut found = results.cases.iter().filter(|it| it.id == *case);
        let why = match found.next() {
            None => "is no case",
            Some(found) if found.passes() => "passes",
            Some(_) if !known.contains(case) => "is not on the list of known failures",
            Some(_) => continue,
        };
        mistakes.push(format!("{case} {why}"));
    }
    mistakes
}

/// Those for candidates that there are not.
pub fn of_nobody(waivers: &[Waiver], candidates: &[&str]) -> Vec<String> {
    let of_nobody = waivers
        .iter()
        .filter(|it| !candidates.contains(&it.candidate.as_str()));
    of_nobody
        .map(|it| format!("{} {}", it.candidate, it.case))
        .collect()
}

/// The page without what is waived. Text that is next to other text then is one with it.
pub fn rest(tree: &Tree, parts: &[Part]) -> Tree {
    let ends = subtree_ends(tree);
    let mut rest = Tree::new();
    // Where the elements end that only their content is left of.
    let mut around: Vec<usize> = Vec::new();
    let mut index = 0;
    while let Some(node) = tree.get(index) {
        around.retain(|end| index < *end);
        let mut node = node.clone();
        node.depth -= around.len();
        let name = node.name().to_string();
        if parts.iter().any(|it| *it == Part::Whole(name.clone())) {
            index = ends[index];
            continue;
        }
        if parts.iter().any(|it| *it == Part::Around(name.clone())) {
            around.push(ends[index]);
            index += 1;
            continue;
        }
        index += 1;
        if let Data::Element { attrs, .. } = &mut node.data {
            attrs.retain(|attribute, _| {
                !parts.contains(&Part::Attribute(name.clone(), attribute.clone()))
            });
        }
        if let (Data::Text(more), Some(last)) = (&node.data, rest.last_mut()) {
            if let (true, Data::Text(text)) = (last.depth == node.depth, &mut last.data) {
                text.push_str(more);
                continue;
            }
        }
        rest.push(node);
    }
    rest
}
