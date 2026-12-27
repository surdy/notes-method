//! Differences from Obsidian that are decided. For each there is the page that Notesmith is to have instead.

use crate::known;
use crate::report::Results;
use anyhow::{Context, ensure};
use std::collections::BTreeSet;
use std::path::Path;
use walkdir::WalkDir;

pub const WAIVED: &str = "test-fixtures/obsidian-parity/waived.txt";
/// The pages, each called like its note: `<vault>/<note>.html` for both cases, or `<vault>/<note>.strict-on.html`
/// and `<vault>/<note>.strict-off.html`. A field of the metadata is `<vault>/<note>.<field>.json`.
pub const PAGES: &str = "test-fixtures/obsidian-parity/waived";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiver {
    /// The first line of its paragraph.
    pub class: String,
    pub candidate: String,
    pub case: String,
}

pub fn read(repository: &Path) -> anyhow::Result<Vec<Waiver>> {
    let path = repository.join(WAIVED);
    let text = std::fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    parse(&text).context(WAIVED)
}

/// Each paragraph has comments with the class, the date and who decided, then its cases. One with nothing but
/// comments is about the file.
pub fn parse(text: &str) -> anyhow::Result<Vec<Waiver>> {
    let mut waivers: Vec<Waiver> = Vec::new();
    let mut seen = BTreeSet::new();
    let lines: Vec<&str> = text.lines().collect();
    for paragraph in lines.split(|line| line.trim().is_empty()) {
        let comments = paragraph.iter().take_while(|line| line.starts_with('#'));
        let comments: Vec<_> = comments.map(|line| line[1..].trim()).collect();
        let cases = &paragraph[comments.len()..];
        let Some(first) = cases.first() else {
            continue;
        };
        let class = comments.first().copied().unwrap_or_default();
        ensure!(!class.is_empty(), "no class above: {first}");
        ensure!(
            is_decided(&comments.join(" ")),
            "no \"Decided by the maintainer on <date>\" above: {first}"
        );
        for line in cases {
            let (candidate, case) = line.split_once(' ').unwrap_or_default();
            let kind = case.strip_prefix(known::note(case)).unwrap_or_default();
            ensure!(
                !known::note(case).is_empty()
                    && (kind.starts_with(" :: html/") || kind.starts_with(" :: metadata/")),
                "not a candidate and a case: {line}"
            );
            ensure!(seen.insert(*line), "there twice: {line}");
            waivers.push(Waiver {
                class: class.to_string(),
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

/// Which files can have what a case is to be, below [`PAGES`]: the one for both pages, and its own.
fn files(case: &str) -> Vec<String> {
    let note = known::note(case);
    let (_, kind) = case.rsplit_once(" :: ").unwrap_or_default();
    match kind.split_once('/') {
        Some(("metadata", field)) => vec![format!("{note}.{field}.json")],
        Some((_, setting)) => vec![format!("{note}.html"), format!("{note}.{setting}.html")],
        None => Vec::new(),
    }
}

/// What is to be there in a case, a page or a field of the metadata. One line break at the end is of the file.
pub fn page(repository: &Path, case: &str) -> anyhow::Result<String> {
    let folder = repository.join(PAGES);
    let mut found = files(case)
        .into_iter()
        .filter(|it| folder.join(it).is_file());
    let file = found.next();
    let file = file.with_context(|| format!("{case} has no page in {PAGES}"))?;
    if let Some(other) = found.next() {
        anyhow::bail!("{case} has two pages in {PAGES}: {file} and {other}");
    }
    let page = std::fs::read_to_string(folder.join(&file)).with_context(|| file.clone())?;
    Ok(page.strip_suffix('\n').unwrap_or(&page).to_string())
}

/// Entries without a page or with two, and pages without an entry.
pub fn unmatched(repository: &Path, waivers: &[Waiver]) -> anyhow::Result<Vec<String>> {
    let mut unmatched = Vec::new();
    for waiver in waivers {
        if let Err(error) = page(repository, &waiver.case) {
            unmatched.push(format!("{error:#}"));
        }
    }
    let known: BTreeSet<_> = waivers.iter().flat_map(|it| files(&it.case)).collect();
    let folder = repository.join(PAGES);
    if folder.exists() {
        for entry in WalkDir::new(&folder).sort_by_file_name() {
            let entry = entry?;
            let file = crate::corpus::slashed(entry.path(), &folder);
            if !entry.file_type().is_dir() && !known.contains(&file) {
                unmatched.push(format!("{file} is the page of no case"));
            }
        }
    }
    Ok(unmatched)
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
