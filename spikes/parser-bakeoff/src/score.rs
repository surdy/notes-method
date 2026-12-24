//! Two scores, both by note, for the page with "Strict line breaks" off and on.
//!
//! - **strict**: the page of the shared writer is the same as Obsidian's by the comparison and
//!   the normalization rules of `notesmith-parity`, as they are.
//! - **structural**: the skeletons of both pages are the same. See `skeleton.rs`.

use crate::adapters::{self, Candidate};
use crate::skeleton::{Item, show, skeleton};
use crate::writer;
use notesmith_parity::corpus::{Document, SHARED, Vault};
use notesmith_parity::html::{self, Tree};
use notesmith_parity::rules::{Counts, Recorded, normalize_html};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub const SETS: [&str; 2] = ["commonmark", "gfm"];

/// The notes of the visible corpus that have text and a capture.
pub fn notes(vaults: &[Vault]) -> impl Iterator<Item = (&Vault, &Document, &str)> {
    vaults
        .iter()
        .filter(|vault| vault.by_feature)
        .flat_map(|vault| {
            // Shared notes are only there for others to link to.
            let is_case = |document: &&Document| vault.feature(document) != Some(SHARED);
            vault
                .documents
                .iter()
                .filter(is_case)
                .filter_map(move |document| {
                    let file = document.file.as_ref().ok()?;
                    Some((vault, document, std::str::from_utf8(file).ok()?))
                })
        })
}

/// Obsidian's page as `notesmith-parity` would compare it.
pub fn obsidian(document: &Document, page: usize) -> Result<Tree, String> {
    let page = document.pages[page].as_ref().map_err(Clone::clone)?;
    let recorded = Recorded {
        vault_id: page.vault_id.as_deref(),
        mermaid: Some(&page.mermaid),
    };
    normalize_html(html::parse(&page.html)?, recorded, &mut Counts::default())
}

pub fn contained<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("panicked".into()))
}

pub fn ours(candidate: &Candidate, text: &str, page: usize) -> Result<Tree, String> {
    contained(|| {
        let tree = writer::render(&(candidate.parse)(text), text, page == 1)?;
        normalize_html(tree, Recorded::default(), &mut Counts::default())
    })
}

#[derive(Default, Clone, Copy)]
struct Score {
    strict: [usize; 2],
    structural: usize,
    notes: usize,
}

pub fn print(vaults: &[Vault]) {
    let candidates = adapters::all();
    // By set, then by feature.
    let mut scores: BTreeMap<(u8, String), Vec<Score>> = BTreeMap::new();
    for (vault, document, text) in notes(vaults) {
        let feature = vault.feature(document).unwrap_or_default();
        let mut rows = vec![
            (1, format!("{}/{feature}", vault.name)),
            (0, vault.name.clone()),
        ];
        if SETS.contains(&vault.name.as_str()) {
            rows.push((0, "both specifications".into()));
        }
        for (index, candidate) in candidates.iter().enumerate() {
            let mut score = Score {
                notes: 1,
                ..Score::default()
            };
            for page in [0, 1] {
                let (Ok(theirs), Ok(ours)) =
                    (obsidian(document, page), ours(candidate, text, page))
                else {
                    continue;
                };
                score.strict[page] = usize::from(theirs == ours);
                if page == 0 {
                    score.structural = usize::from(skeleton(&theirs) == skeleton(&ours));
                }
            }
            for row in &rows {
                let row = scores.entry(row.clone()).or_default();
                row.resize(candidates.len(), Score::default());
                let sum = &mut row[index];
                sum.strict = [0, 1].map(|page| sum.strict[page] + score.strict[page]);
                sum.structural += score.structural;
                sum.notes += score.notes;
            }
        }
    }
    println!("strict with line breaks off / on, structural\n");
    print!("{:<58} {:>5}", "", "notes");
    for candidate in &candidates {
        print!("  {:>16}", candidate.name);
    }
    println!();
    for ((_, name), row) in scores {
        print!("{name:<58} {:>5}", row[0].notes);
        for Score {
            strict: [off, on],
            structural,
            ..
        } in row
        {
            print!("  {:>16}", format!("{off}/{on} {structural}"));
        }
        println!();
    }
}

/// The candidate's own page and the one from its common tree must have the same skeleton. If
/// they do, the adapter, the writer and the skeleton have lost nothing.
pub fn check_adapters(vaults: &[Vault]) {
    for candidate in adapters::all() {
        let Some(own_html) = candidate.own_html else {
            continue;
        };
        let (mut same, mut others) = (0, Vec::new());
        for (vault, document, text) in notes(vaults) {
            if !SETS.contains(&vault.name.as_str()) {
                continue;
            }
            let own = contained(|| {
                let page = own_html(text);
                // The last line ending would end up in an element that is still open.
                let page = page.trim_end();
                Ok(writer::sanitize(html::parse(page)?))
            });
            let shared = ours(&candidate, text, 1);
            match (own, shared) {
                (Ok(own), Ok(shared)) if skeleton(&own) == skeleton(&shared) => same += 1,
                _ => others.push(format!("{}/{}", vault.name, document.path)),
            }
        }
        println!("{}: {same} the same, {} not", candidate.name, others.len());
        for other in others {
            println!("  {other}");
        }
    }
}

pub fn diff(vaults: &[Vault], case: &str) {
    for (vault, document, text) in notes(vaults) {
        if !format!("{}/{}", vault.name, document.path).contains(case) {
            continue;
        }
        println!("=== {}/{}\n{text:?}", vault.name, document.path);
        let theirs = obsidian(document, 0).unwrap_or_default();
        println!("--- obsidian\n{}", show(&skeleton(&theirs)));
        for candidate in adapters::all() {
            match ours(&candidate, text, 0) {
                Ok(ours) if ours == theirs => println!("--- {}: the same", candidate.name),
                Ok(ours) if skeleton(&ours) == skeleton(&theirs) => {
                    let first = notesmith_parity::compare::html(&theirs, &ours);
                    println!("--- {}: the same structure\n{first:#?}", candidate.name);
                }
                Ok(ours) => println!("--- {}\n{}", candidate.name, show(&skeleton(&ours))),
                Err(error) => println!("--- {}: {error}", candidate.name),
            }
        }
    }
}

/// Every note of the specifications whose structure some candidate gets wrong, and who does.
pub fn failures(vaults: &[Vault]) {
    let candidates = adapters::all();
    for (vault, document, text) in notes(vaults) {
        if !SETS.contains(&vault.name.as_str()) {
            continue;
        }
        let Ok(theirs) = obsidian(document, 0).map(|tree| skeleton(&tree)) else {
            continue;
        };
        let wrong = candidates.iter().filter(|candidate| {
            ours(candidate, text, 0).map_or(true, |tree| skeleton(&tree) != theirs)
        });
        let wrong: String = wrong
            .filter_map(|candidate| candidate.name.chars().next())
            .collect();
        if !wrong.is_empty() {
            println!("{}/{}\t{wrong}\t{text:?}", vault.name, document.path);
        }
    }
}

/// How many of the notes that a candidate gets wrong have which cause, by `causes.txt`.
pub fn causes(vaults: &[Vault]) {
    let mut cause_of: BTreeMap<&str, &str> = BTreeMap::new();
    let mut cause = "";
    let lines = include_str!("../causes.txt").lines();
    for line in lines.filter(|line| !line.is_empty() && !line.starts_with('#')) {
        match line.strip_prefix("  ") {
            Some(case) => _ = cause_of.insert(case, cause),
            None => cause = line,
        }
    }
    let candidates = adapters::all();
    let mut counts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (vault, document, text) in notes(vaults) {
        if !SETS.contains(&vault.name.as_str()) {
            continue;
        }
        let Ok(theirs) = obsidian(document, 0).map(|tree| skeleton(&tree)) else {
            continue;
        };
        let case = format!("{}/{}", vault.name, document.path);
        let cause = cause_of
            .get(case.trim_end_matches(".md"))
            .unwrap_or(&"not sorted yet");
        for (index, candidate) in candidates.iter().enumerate() {
            let is_wrong = ours(candidate, text, 0).map_or(true, |tree| skeleton(&tree) != theirs);
            let row = counts
                .entry(cause)
                .or_insert_with(|| vec![0; candidates.len()]);
            row[index] += usize::from(is_wrong);
        }
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.retain(|(_, row)| row.iter().sum::<usize>() > 0);
    counts.sort_by_key(|(_, row)| std::cmp::Reverse(row[0]));
    print!("{:<34}", "");
    candidates
        .iter()
        .for_each(|candidate| print!("  {:>14}", candidate.name));
    println!();
    for (cause, row) in counts {
        print!("{cause:<34}");
        row.iter().for_each(|count| print!("  {count:>14}"));
        println!();
    }
}

/// Names what a pair of skeletons differ in, by the note and by what is on either side.
pub fn groups(vaults: &[Vault], name: Option<&str>) {
    let candidates = adapters::all();
    let candidates: Vec<_> = candidates
        .iter()
        .filter(|candidate| name.is_none_or(|name| name == candidate.name))
        .collect();
    for candidate in candidates {
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (vault, document, text) in notes(vaults) {
            if !SETS.contains(&vault.name.as_str()) {
                continue;
            }
            let Ok(theirs) = obsidian(document, 0).map(|tree| skeleton(&tree)) else {
                continue;
            };
            let ours = ours(candidate, text, 0).map(|tree| skeleton(&tree));
            let group = match ours {
                Ok(ours) if ours == theirs => continue,
                Ok(ours) => first_difference(&theirs, &ours),
                Err(error) => error,
            };
            let feature = document.path.split('/').next().unwrap_or_default();
            groups
                .entry(group)
                .or_default()
                .push(format!("{feature}: {text:?}"));
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|(_, cases)| std::cmp::Reverse(cases.len()));
        println!("=== {}", candidate.name);
        for (group, cases) in groups {
            println!("{:>4}  {group}", cases.len());
            for case in cases {
                println!("        {}", case.chars().take(160).collect::<String>());
            }
        }
    }
}

fn first_difference(theirs: &[Item], ours: &[Item]) -> String {
    let index = (0..theirs.len().max(ours.len()))
        .find(|&index| theirs.get(index) != ours.get(index))
        .unwrap_or_default();
    let name = |item: Option<&Item>| match item {
        Some(item) if item.what.starts_with('"') => "text".to_string(),
        Some(item) => item.what.split(' ').next().unwrap_or_default().to_string(),
        None => "end".to_string(),
    };
    format!(
        "{} instead of {}",
        name(ours.get(index)),
        name(theirs.get(index))
    )
}
