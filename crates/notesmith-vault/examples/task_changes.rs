//! Says what the switch of #325 changes in the tasks of a vault. It only reads.
//!
//!     cargo run --release -p notesmith-vault --example task_changes -- [--notes] FOLDER…
//!
//! It prints numbers and reasons, nothing of the notes. With `--notes` it prints also the path and line of each change. Statuses
//! are the built-in ones, so tasks with a status of `[task_statuses]` in `vault.toml` count as open.

use notesmith_core::TaskStatusMap;
use notesmith_vault::note_paths;
use notesmith_vault::task_changes::{Why, compare};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Default)]
struct Count {
    tasks: usize,
    open: usize,
    notes: usize,
}

fn main() {
    let mut folders: Vec<_> = std::env::args().skip(1).collect();
    let all = folders.len();
    folders.retain(|it| it != "--notes");
    let has_notes = folders.len() < all;
    if folders.is_empty() {
        eprintln!("usage: task_changes [--notes] FOLDER…");
        std::process::exit(2);
    }
    for folder in folders {
        report(&folder, has_notes);
    }
}

fn report(folder: &str, has_notes: bool) {
    let root = Path::new(folder);
    let statuses = TaskStatusMap::default();
    let paths = note_paths(root);
    let mut unreadable = paths.unreadable.len();
    let (mut before, mut now, mut moved, mut moved_by_cr, mut refused) = (0, 0, 0, 0, 0);
    // First what is new, then what is gone, then what is another one.
    let mut counts: BTreeMap<(u8, Why), Count> = BTreeMap::new();
    let mut lines = Vec::new();
    for path in &paths.found {
        let Ok(text) = std::fs::read_to_string(root.join(path)) else {
            unreadable += 1;
            continue;
        };
        let found = compare(&text, &statuses);
        if let Some(reason) = found.refused {
            refused += 1;
            lines.push(format!("{path}: without tasks, because {reason}"));
        }
        before += found.before;
        now += found.now;
        moved += found.moved;
        moved_by_cr += found.moved_by_cr;
        let mut seen = Vec::new();
        for it in &found.changes {
            let kind = match (it.was, it.is) {
                (false, _) => 0,
                (true, false) => 1,
                (true, true) => 2,
            };
            let count = counts.entry((kind, it.why)).or_default();
            count.tasks += 1;
            count.open += usize::from(it.is_open);
            if !seen.contains(&(kind, it.why)) {
                seen.push((kind, it.why));
                count.notes += 1;
            }
            let kind = ["new", "gone", "other"][usize::from(kind)];
            lines.push(format!("{path}:{}: {kind}, {}", it.line, it.why.text()));
        }
    }
    println!("{folder}: {} notes", paths.found.len());
    println!("  tasks before {before}, after {now}");
    for (kind, title) in ["New", "Gone", "In both, but not the same"]
        .iter()
        .enumerate()
    {
        let of_kind = counts
            .iter()
            .filter(|((it, _), _)| usize::from(*it) == kind);
        let of_kind: Vec<_> = of_kind.collect();
        let tasks: usize = of_kind.iter().map(|(_, it)| it.tasks).sum();
        let open: usize = of_kind.iter().map(|(_, it)| it.open).sum();
        println!("  {title}: {tasks}, of which {open} are open");
        for ((_, why), count) in of_kind {
            let Count { tasks, open, notes } = count;
            println!(
                "    {tasks:>6} ({open} open, notes: {notes}) {}",
                why.text()
            );
        }
    }
    println!("  With another line number, because the properties count now: {moved}");
    if moved_by_cr > 0 {
        println!("  With another line number, because a CR alone ends a line: {moved_by_cr}");
    }
    if refused > 0 {
        println!("  Notes that cannot be parsed, and have no tasks now: {refused}");
    }
    if unreadable > 0 {
        println!("  Not read: {unreadable}");
    }
    if has_notes {
        lines.iter().for_each(|line| println!("  {line}"));
    }
}
