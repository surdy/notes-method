//! `notesmith vault task-changes`: what reading tasks as Obsidian does changes in the lists of a vault. It only reads.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use anyhow::Context;
use notesmith_config::{GlobalConfig, VaultConfig, detect_vault, walk_up_for_vault};
use notesmith_core::TaskStatusMap;
use notesmith_vault::{
    note_paths,
    task_changes::{Change, Why, compare},
};
use serde_json::{Value, json};

use super::vault::OutputFormat;

pub(super) fn cmd_task_changes(
    global_config: &GlobalConfig,
    target: Option<&str>,
    cwd: &Path,
    with_notes: bool,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let folder = Folder::find(global_config, target, cwd)?;
    let report = Report::of(&folder)?;
    let text = match format {
        OutputFormat::Text => report.text(&folder, with_notes),
        OutputFormat::Json => {
            serde_json::to_string_pretty(&report.json(&folder, with_notes))? + "\n"
        }
    };
    match io::stdout().lock().write_all(text.as_bytes()) {
        // Such as `head`, which reads only the start.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

struct Folder {
    /// That of the vault, or the path as it was given.
    name: String,
    root: PathBuf,
    /// Those of the vault, if there is one.
    statuses: Option<TaskStatusMap>,
}

impl Folder {
    fn find(
        global_config: &GlobalConfig,
        target: Option<&str>,
        cwd: &Path,
    ) -> anyhow::Result<Self> {
        let (name, root) = match target {
            None => {
                let vault = detect_vault(cwd, None, global_config)?;
                (vault.name, vault.root)
            }
            Some(target) => match global_config.vault(target) {
                Some(vault) => (target.to_string(), vault.path.clone()),
                None => (target.to_string(), cwd.join(target)),
            },
        };
        // Not the same as a vault without notes.
        fs::read_dir(&root).with_context(|| {
            let known = global_config.vaults.contains_key(&name);
            let what = if known {
                "the folder of"
            } else {
                "no vault and no folder that can be read:"
            };
            format!("{what} {name} ({})", root.display())
        })?;
        // Also for a folder in a vault.
        let vault = walk_up_for_vault(&root.canonicalize()?)?;
        let config = vault.map(|vault| VaultConfig::load_from_vault(&vault.root));
        let statuses = config.transpose()?.map(|config| {
            config.task_statuses.log_problems(&name);
            config.task_statuses.map().clone()
        });
        Ok(Self {
            name,
            root,
            statuses,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    New,
    Gone,
    Other,
}

impl Kind {
    const ALL: [(Self, &str, &str); 3] = [
        (Self::New, "new", "New, because Obsidian has them"),
        (
            Self::Gone,
            "gone",
            "Gone, because they are none in Obsidian",
        ),
        (Self::Other, "other", "In both, but not the same"),
    ];

    fn of(change: &Change) -> Self {
        match (change.was, change.is) {
            (false, _) => Self::New,
            (true, false) => Self::Gone,
            (true, true) => Self::Other,
        }
    }

    fn name(self) -> &'static str {
        Self::ALL[self as usize].1
    }
}

#[derive(Default)]
struct Count {
    tasks: usize,
    open: usize,
    notes: usize,
}

#[derive(Default)]
struct Report {
    notes: usize,
    before: usize,
    now: usize,
    /// Tasks whose line has another number.
    moved: usize,
    counts: BTreeMap<(Kind, Why), Count>,
    changes: Vec<(String, Change)>,
    /// Notes that are too large, with how many tasks they had, and the reason.
    refused: Vec<(String, usize, String)>,
    unreadable: Vec<String>,
}

impl Report {
    fn of(folder: &Folder) -> anyhow::Result<Self> {
        let default = TaskStatusMap::default();
        let statuses = folder.statuses.as_ref().unwrap_or(&default);
        let mut paths = note_paths(&folder.root);
        paths.found.sort_unstable();
        let mut report = Self {
            unreadable: paths.unreadable,
            ..Self::default()
        };
        for path in paths.found {
            match fs::read_to_string(folder.root.join(&path)) {
                Ok(text) => report.add(path, &text, statuses),
                // Deleted meanwhile.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => report.unreadable.push(path),
            }
        }
        Ok(report)
    }

    fn add(&mut self, path: String, text: &str, statuses: &TaskStatusMap) {
        self.notes += 1;
        let found = match compare(text, statuses) {
            Ok(found) => found,
            Err((had, reason)) => {
                self.before += had;
                self.refused.push((path, had, reason.to_string()));
                return;
            }
        };
        self.before += found.before;
        self.now += found.now;
        self.moved += found.moved;
        let mut seen = Vec::new();
        for change in found.changes {
            let key = (Kind::of(&change), change.why);
            let count = self.counts.entry(key).or_default();
            count.tasks += 1;
            count.open += usize::from(change.is_open);
            if !seen.contains(&key) {
                seen.push(key);
                count.notes += 1;
            }
            self.changes.push((path.clone(), change));
        }
    }

    fn of_kind(&self, kind: Kind) -> impl Iterator<Item = (Why, &Count)> {
        let counts = self.counts.iter();
        counts.filter_map(move |((it, why), count)| (*it == kind).then_some((*why, count)))
    }

    fn text(&self, folder: &Folder, with_notes: bool) -> String {
        let mut text = String::new();
        // A `String` takes everything.
        let _ = self.write(&mut text, folder, with_notes);
        text
    }

    fn write(&self, to: &mut String, folder: &Folder, with_notes: bool) -> std::fmt::Result {
        let (name, before, now) = (shown(&folder.name), self.before, self.now);
        writeln!(to, "{name}: {}", some(self.notes, "note"))?;
        writeln!(to, "Tasks as Notesmith has counted them so far: {before}")?;
        writeln!(to, "Tasks as in Obsidian: {now}")?;
        for (kind, _, title) in Kind::ALL {
            let tasks: usize = self.of_kind(kind).map(|(_, it)| it.tasks).sum();
            let open: usize = self.of_kind(kind).map(|(_, it)| it.open).sum();
            if tasks == 0 {
                writeln!(to, "\n{title}: 0")?;
                continue;
            }
            writeln!(to, "\n{title}: {tasks}, {open} of them open")?;
            for (why, Count { tasks, open, notes }) in self.of_kind(kind) {
                let notes = some(*notes, "note");
                writeln!(to, "{tasks:>7}  {} ({open} open, in {notes})", why.text())?;
            }
        }
        writeln!(to)?;
        if self.moved > 0 {
            let moved = some(self.moved, "task");
            writeln!(
                to,
                "Another line number: {moved}, because the lines of the properties count too"
            )?;
        }
        if !self.refused.is_empty() {
            let had: usize = self.refused.iter().map(|(_, had, _)| had).sum();
            let (notes, had) = (some(self.refused.len(), "note"), some(had, "task"));
            writeln!(to, "Too large to have tasks: {notes}, with {had} so far")?;
        }
        if !self.unreadable.is_empty() {
            writeln!(
                to,
                "Could not be read, and not counted: {}",
                self.unreadable.len()
            )?;
        }
        if folder.statuses.is_none() {
            writeln!(
                to,
                "There is no vault.toml, so only the statuses that Notesmith comes with count."
            )?;
        }
        if with_notes {
            writeln!(to, "\nNotes and lines:")?;
            for (path, change) in &self.changes {
                let (path, line, why) = (shown(path), change.line, change.why.text());
                writeln!(to, "  {path}:{line}: {}, {why}", Kind::of(change).name())?;
            }
            for (path, had, reason) in &self.refused {
                writeln!(
                    to,
                    "  {}: {} gone, {reason}",
                    shown(path),
                    some(*had, "task")
                )?;
            }
            for path in &self.unreadable {
                writeln!(to, "  {}: could not be read", shown(path))?;
            }
            writeln!(to)?;
        } else if !(self.changes.is_empty()
            && self.refused.is_empty()
            && self.unreadable.is_empty())
        {
            writeln!(to, "To see the notes and lines, add --notes.")?;
        }
        writeln!(to, "Nothing was changed: this command only reads.")
    }

    fn json(&self, folder: &Folder, with_notes: bool) -> Value {
        let mut json = json!({
            "name": folder.name,
            "root": folder.root,
            "has_vault_config": folder.statuses.is_some(),
            "notes": self.notes,
            "tasks_so_far": self.before,
            "tasks_as_in_obsidian": self.now,
            "other_line_number": self.moved,
            "too_large": self.refused.len(),
            "unreadable": self.unreadable.len(),
        });
        for (kind, name, _) in Kind::ALL {
            let counts = self.of_kind(kind).map(|(why, Count { tasks, open, notes })| {
                json!({ "reason": why.text(), "tasks": tasks, "open": open, "notes": notes })
            });
            json[name] = counts.collect();
        }
        if with_notes {
            let changes = self.changes.iter().map(|(path, it)| {
                let (kind, why) = (Kind::of(it).name(), it.why.text());
                json!({ "path": path, "line": it.line, "change": kind, "reason": why, "open": it.is_open })
            });
            json["changes"] = changes.collect();
            let refused = self.refused.iter();
            let refused = refused.map(|(path, had, reason)| {
                json!({ "path": path, "tasks_so_far": had, "reason": reason })
            });
            json["too_large_notes"] = refused.collect();
            json["unreadable_paths"] = json!(self.unreadable);
        }
        json
    }
}

fn some(count: usize, what: &str) -> String {
    let end = if count == 1 { "" } else { "s" };
    format!("{count} {what}{end}")
}

/// A name from elsewhere can have characters that steer the terminal.
fn shown(path: &str) -> String {
    let mut shown = String::new();
    for it in path.chars() {
        if it.is_control() {
            shown.extend(it.escape_default());
        } else {
            shown.push(it);
        }
    }
    shown
}
