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
    notes_and_files,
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

pub(super) struct Folder {
    /// That of the vault, or the path as it was given.
    pub(super) name: String,
    pub(super) root: PathBuf,
    /// Those of the vault, if there is one.
    statuses: Option<TaskStatusMap>,
}

impl Folder {
    pub(super) fn find(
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
        (Self::New, "new", "New"),
        (Self::Gone, "gone", "Gone"),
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
    /// Tasks whose line has another number, because of the properties, and because of a CR alone.
    moved: usize,
    moved_by_cr: usize,
    counts: BTreeMap<(Kind, Why), Count>,
    changes: Vec<(String, Change)>,
    /// Notes that are too large, and the reason. The tasks that they had are among the changes.
    refused: Vec<(String, String)>,
    /// Links to files that are not in the folder.
    outside: Vec<String>,
    unreadable: Vec<String>,
    /// They were there when the folder was looked at, and not any more when they were read.
    missing: Vec<String>,
}

impl Report {
    fn of(folder: &Folder) -> anyhow::Result<Self> {
        let default = TaskStatusMap::default();
        let statuses = folder.statuses.as_ref().unwrap_or(&default);
        let mut notes = notes_and_files(&folder.root);
        notes.found.sort_unstable();
        let mut report = Self {
            unreadable: notes.unreadable,
            ..Self::default()
        };
        for (path, file) in notes.found {
            report.read(path, &file, &folder.root, statuses);
        }
        Ok(report)
    }

    fn read(&mut self, path: String, file: &Path, root: &Path, statuses: &TaskStatusMap) {
        match fs::read_to_string(file) {
            Ok(text) => {
                if leads_out(root, file) {
                    self.outside.push(path.clone());
                }
                self.add(path, &text, statuses);
            }
            // Deleted or renamed meanwhile.
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.missing.push(path),
            Err(_) => self.unreadable.push(path),
        }
    }

    fn add(&mut self, path: String, text: &str, statuses: &TaskStatusMap) {
        self.notes += 1;
        let found = compare(text, statuses);
        if let Some(reason) = found.refused {
            self.refused.push((path.clone(), reason.to_string()));
        }
        self.before += found.before;
        self.now += found.now;
        self.moved += found.moved;
        self.moved_by_cr += found.moved_by_cr;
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
        if self.moved_by_cr > 0 {
            let moved = some(self.moved_by_cr, "task");
            writeln!(
                to,
                "Another line number: {moved}, because a CR without LF ends a line, too"
            )?;
        }
        if !self.refused.is_empty() {
            let notes = some(self.refused.len(), "note");
            writeln!(
                to,
                "Too large to be read as Obsidian does, and so without tasks: {notes}"
            )?;
        }
        if !self.outside.is_empty() {
            writeln!(to, "{}: {}", OUTSIDE, some(self.outside.len(), "note"))?;
        }
        if !self.unreadable.is_empty() {
            writeln!(
                to,
                "Could not be read, and not counted: {}",
                self.unreadable.len()
            )?;
        }
        if !self.missing.is_empty() {
            let missing = self.missing.len();
            writeln!(to, "Not there any more, and not counted: {missing}")?;
        }
        if folder.statuses.is_none() {
            writeln!(
                to,
                "There is no vault.toml, so only the statuses that Notesmith comes with count."
            )?;
        }
        if with_notes {
            if !to.ends_with("\n\n") {
                writeln!(to)?;
            }
            writeln!(to, "Notes and lines:")?;
            for (path, change) in &self.changes {
                let (path, line, why) = (shown(path), change.line, change.why.text());
                writeln!(to, "  {path}:{line}: {}, {why}", Kind::of(change).name())?;
            }
            for (path, reason) in &self.refused {
                writeln!(to, "  {}: without tasks, because {reason}", shown(path))?;
            }
            for path in &self.outside {
                writeln!(to, "  {}: a link to a file outside", shown(path))?;
            }
            for path in &self.unreadable {
                writeln!(to, "  {}: could not be read", shown(path))?;
            }
            for path in &self.missing {
                writeln!(to, "  {}: not there any more", shown(path))?;
            }
            writeln!(to)?;
        } else if !(self.changes.is_empty()
            && self.refused.is_empty()
            && self.outside.is_empty()
            && self.unreadable.is_empty()
            && self.missing.is_empty())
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
            "other_line_number": self.moved + self.moved_by_cr,
            "too_large": self.refused.len(),
            "outside": self.outside.len(),
            "unreadable": self.unreadable.len(),
            "missing": self.missing.len(),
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
            let refused = refused.map(|(path, reason)| json!({ "path": path, "reason": reason }));
            json["too_large_notes"] = refused.collect();
            json["outside_paths"] = json!(self.outside);
            json["unreadable_paths"] = json!(self.unreadable);
            json["missing_paths"] = json!(self.missing);
        }
        json
    }
}

/// The index has such notes, so they count here too.
pub(super) const OUTSIDE: &str =
    "Links to files outside of the folder, which are counted as in the index";

/// Whether the file is a symbolic link to one that is not in this folder.
pub(super) fn leads_out(root: &Path, file: &Path) -> bool {
    fs::symlink_metadata(file).is_ok_and(|it| it.is_symlink())
        && root
            .canonicalize()
            .and_then(|root| Ok(!file.canonicalize()?.starts_with(root)))
            .unwrap_or(false)
}

pub(super) fn some(count: usize, what: &str) -> String {
    let end = if count == 1 { "" } else { "s" };
    format!("{count} {what}{end}")
}

/// A name from elsewhere can have characters that steer the terminal, or that change the order in which it is read.
pub(super) fn shown(path: &str) -> String {
    let mut shown = String::new();
    for it in path.chars() {
        if it.is_control() || is_invisible(it) {
            shown.extend(it.escape_default());
        } else {
            shown.push(it);
        }
    }
    shown
}

/// Format characters and line ends of Unicode, without the two joiners, which the names of some languages and emoji need.
fn is_invisible(it: char) -> bool {
    matches!(it, '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}'
        | '\u{180e}' | '\u{200b}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e007f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_that_is_gone_meanwhile_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let mut report = Report::default();
        let file = dir.path().join("a.md");
        report.read(
            "a.md".to_string(),
            &file,
            dir.path(),
            &TaskStatusMap::default(),
        );
        let folder = Folder {
            name: "work".to_string(),
            root: dir.path().to_path_buf(),
            statuses: Some(TaskStatusMap::default()),
        };
        let text = report.text(&folder, true);
        assert!(text.starts_with("work: 0 notes\n"), "{text}");
        assert!(text.contains("\nNot there any more, and not counted: 1\n\nNotes and lines:\n  a.md: not there any more\n"), "{text}");
        assert!(report.text(&folder, false).contains("add --notes"));
        assert_eq!(report.json(&folder, true)["missing_paths"], json!(["a.md"]));
        // Also with nothing to tell above the list.
        assert!(!Report::default().text(&folder, true).contains("\n\n\n"));
    }

    #[test]
    fn names_cannot_steer_the_terminal() {
        assert_eq!(
            shown("a\u{202e}b\u{1b}\u{9b}\u{2028}\u{feff}"),
            "a\\u{202e}b\\u{1b}\\u{9b}\\u{2028}\\u{feff}"
        );
        // With an accent of its own, a joiner, and other scripts.
        let name = "e\u{301} \u{1f469}\u{200d}\u{1f4bb} \u{645}\u{6cc}\u{200c}\u{62e} \u{65e5}";
        assert_eq!(shown(name), name);
    }
}
