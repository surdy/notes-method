//! The structural score of the cases that are kept outside the repository. Prints numbers per set
//! and nothing that could tell what the cases are: no name, no feature, no text, no reason.

use crate::adapters::{self, reference};
use crate::score::{SETS, notes, obsidian, ours};
use crate::skeleton::skeleton;
use notesmith_parity::held_back;
use std::collections::BTreeMap;
use std::path::Path;

pub fn print(repository: &Path) -> anyhow::Result<()> {
    // Checks the seal, and fails without a word about what is in the folder.
    let folder = held_back::folder(|name| std::env::var_os(name))?;
    let vaults = held_back::load(repository, &folder)?;
    let texts: Vec<&str> = notes(&vaults).map(|(_, _, text)| text).collect();
    reference::ask(&texts)?;

    let candidates = adapters::all();
    // For each set, which candidates are right about each note.
    let mut right: BTreeMap<&str, Vec<Vec<bool>>> = BTreeMap::new();
    for (vault, document, text) in notes(&vaults) {
        let theirs = obsidian(document, 0).map(|tree| skeleton(&tree));
        let row = candidates.iter().map(|candidate| {
            let ours = ours(candidate, text, 0).map(|tree| skeleton(&tree));
            theirs.is_ok() && theirs == ours
        });
        right.entry(&vault.name).or_default().push(row.collect());
    }
    let specifications: Vec<_> = SETS
        .iter()
        .filter_map(|set| right.get(set))
        .flatten()
        .collect();
    let handwritten: Vec<_> = right.get("handwritten").into_iter().flatten().collect();

    println!("structural, line breaks off\n");
    print!("{:<34} {:>5}", "", "notes");
    candidates
        .iter()
        .for_each(|candidate| print!("  {:>14}", candidate.name));
    println!();
    let rows = right
        .iter()
        .map(|(set, rows)| (*set, rows.iter().collect()));
    for (set, rows) in rows.chain([("both specifications", specifications.clone())]) {
        print!("{set:<34} {:>5}", rows.len());
        for index in 0..candidates.len() {
            print!("  {:>14}", rows.iter().filter(|row| row[index]).count());
        }
        println!();
    }
    println!("\nnotes that only the first / only the second gets right");
    println!("{:<34} {:>14}  {:>14}", "", "specifications", "handwritten");
    for (first, one) in candidates.iter().enumerate() {
        for (second, other) in candidates.iter().enumerate().skip(first + 1) {
            let differ = |rows: &[&Vec<bool>]| {
                let only = |a: usize, b: usize| rows.iter().filter(|row| row[a] && !row[b]).count();
                format!("{} / {}", only(first, second), only(second, first))
            };
            println!(
                "{:<34} {:>14}  {:>14}",
                format!("{} : {}", one.name, other.name),
                differ(&specifications),
                differ(&handwritten)
            );
        }
    }
    Ok(())
}
