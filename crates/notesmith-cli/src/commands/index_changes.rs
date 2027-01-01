//! `notesmith vault index-changes`: what reading links, tags, inline fields and properties as Obsidian does changes in the index of a vault. It only reads.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    path::Path,
};

use notesmith_config::GlobalConfig;
use notesmith_core::{Note, VaultName, VaultPath};
use notesmith_index::link_changes::{LeadsElsewhere, LinkChange, link_changes};
use notesmith_vault::{
    index_changes::{Change, What, Why, compare},
    notes_and_files, parse_note,
};
use serde_json::{Value, json};

use super::{
    task_changes::{Folder, OUTSIDE, leads_out, shown, some},
    vault::OutputFormat,
};

pub(super) fn cmd_index_changes(
    global_config: &GlobalConfig,
    target: Option<&str>,
    cwd: &Path,
    with_notes: bool,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let folder = Folder::find(global_config, target, cwd)?;
    let report = Report::of(&folder.root)?;
    let text = match format {
        OutputFormat::Text => report.text(&folder.name, with_notes),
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

/// What people call them, and what they are called in JSON.
const WHATS: [(What, &str, &str); 9] = [
    (What::Link, "Links, `[[a]]`", "links"),
    (What::Embed, "Embeds, `![[a]]`", "embeds"),
    (
        What::MarkdownLink,
        "Markdown links to files",
        "markdown_links",
    ),
    (What::ExternalLink, "Links to elsewhere", "external_links"),
    (What::Tag, "Tags, once for each note", "tags"),
    (What::Field, "Inline fields, `[a:: b]`", "inline_fields"),
    (What::Property, "Properties, `a: b`", "properties"),
    (What::PropertyLink, "Links in properties", "property_links"),
    (
        What::PropertyTag,
        "Tags only in properties, once for each note",
        "property_tags",
    ),
];

fn key_of(what: What) -> &'static str {
    let it = WHATS.iter().find(|it| it.0 == what);
    it.map_or("", |it| it.2)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Lost,
    New,
    Other,
}

const KINDS: [(Kind, &str); 3] = [
    (Kind::Lost, "lost"),
    (Kind::New, "new"),
    (Kind::Other, "other"),
];

impl Kind {
    fn of(change: &Change) -> Self {
        match (change.was, change.is) {
            (true, false) => Self::Lost,
            (false, _) => Self::New,
            (true, true) => Self::Other,
        }
    }

    fn name(self) -> &'static str {
        KINDS[self as usize].1
    }
}

#[derive(Default)]
struct Count {
    all: usize,
    notes: usize,
}

/// What the index needs to know where links lead. The texts of a whole vault would take too much memory.
fn without_body(path: &str, text: &str) -> Note {
    let mut note = parse_note(&VaultName::new("v"), &VaultPath::new(path), text);
    note.body = String::new();
    note.raw_frontmatter = None;
    note.tasks = Vec::new();
    note.blocks = Vec::new();
    note.inline_fields = Vec::new();
    note
}

#[derive(Default)]
struct Report {
    notes: usize,
    before: BTreeMap<What, usize>,
    now: BTreeMap<What, usize>,
    /// Links whose line has another number.
    moved: usize,
    counts: BTreeMap<(What, Kind, Why), Count>,
    changes: Vec<(String, Change)>,
    /// Links that could lead to a note.
    links: usize,
    /// Those that lead elsewhere.
    leads: Vec<LinkChange>,
    /// Notes that are too large, and the reason. What they had is among the changes.
    refused: Vec<(String, String)>,
    /// Those with a part that is nested too deep.
    cut_off: Vec<String>,
    /// Links to files that are not in the folder.
    outside: Vec<String>,
    unreadable: Vec<String>,
    /// They were there when the folder was looked at, and not any more when they were read.
    missing: Vec<String>,
}

impl Report {
    fn of(root: &Path) -> anyhow::Result<Self> {
        let mut parsed = Vec::new();
        let mut notes = notes_and_files(root);
        notes.found.sort_unstable();
        let mut report = Self {
            unreadable: notes.unreadable,
            ..Self::default()
        };
        for (path, file) in notes.found {
            match fs::read_to_string(&file) {
                Ok(text) => {
                    if leads_out(root, &file) {
                        report.outside.push(path.clone());
                    }
                    parsed.push(without_body(&path, &text));
                    report.add(path, &text);
                }
                // Deleted or renamed meanwhile.
                Err(error) if error.kind() == io::ErrorKind::NotFound => report.missing.push(path),
                Err(_) => report.unreadable.push(path),
            }
        }
        (report.links, report.leads) = link_changes(&parsed, &notes.others)?;
        Ok(report)
    }

    fn leads(&self) -> BTreeMap<LeadsElsewhere, Count> {
        let mut counts: BTreeMap<LeadsElsewhere, Count> = BTreeMap::new();
        let mut last = BTreeMap::new();
        for change in &self.leads {
            let count = counts.entry(change.how).or_default();
            count.all += 1;
            if last.insert(change.how, &change.path) != Some(&change.path) {
                count.notes += 1;
            }
        }
        counts
    }

    fn add(&mut self, path: String, text: &str) {
        self.notes += 1;
        let found = compare(text);
        if let Some(reason) = found.refused {
            self.refused.push((path.clone(), reason.to_string()));
        }
        if found.is_cut_off {
            self.cut_off.push(path.clone());
        }
        for (all, its) in [
            (&mut self.before, &found.before),
            (&mut self.now, &found.now),
        ] {
            for (what, count) in its {
                *all.entry(*what).or_default() += count;
            }
        }
        self.moved += found.moved;
        let mut seen = Vec::new();
        for change in found.changes {
            let key = (change.what, Kind::of(&change), change.why);
            let count = self.counts.entry(key).or_default();
            count.all += 1;
            if !seen.contains(&key) {
                seen.push(key);
                count.notes += 1;
            }
            self.changes.push((path.clone(), change));
        }
    }

    fn of_kind(&self, what: What, kind: Kind) -> impl Iterator<Item = (Why, &Count)> {
        let range = self.counts.iter();
        range.filter_map(move |((its, of, why), count)| {
            ((*its, *of) == (what, kind)).then_some((*why, count))
        })
    }

    fn sum(&self, what: What, kind: Kind) -> usize {
        self.of_kind(what, kind).map(|(_, it)| it.all).sum()
    }

    fn text(&self, name: &str, with_notes: bool) -> String {
        let mut text = String::new();
        // A `String` takes everything.
        let _ = self.write(&mut text, name, with_notes);
        text
    }

    fn write(&self, to: &mut String, name: &str, with_notes: bool) -> std::fmt::Result {
        writeln!(to, "{}: {}", shown(name), some(self.notes, "note"))?;
        for (what, title, _) in WHATS {
            let count = |counts: &BTreeMap<What, usize>| counts.get(&what).copied().unwrap_or(0);
            let (before, now) = (count(&self.before), count(&self.now));
            let [lost, new, other] = KINDS.map(|(kind, _)| self.sum(what, kind));
            writeln!(
                to,
                "\n{title}: {before} so far, {now} as in Obsidian: {lost} lost, {new} new, {other} not the same"
            )?;
            for (kind, name) in KINDS {
                for (why, Count { all, notes }) in self.of_kind(what, kind) {
                    let notes = some(*notes, "note");
                    writeln!(to, "{all:>7}  {name}: {} (in {notes})", why.text())?;
                }
            }
        }
        writeln!(
            to,
            "\nWhere they lead: {} could lead to a note, {} otherwise than so far",
            some(self.links, "link"),
            self.leads.len()
        )?;
        for (how, Count { all, notes }) in self.leads() {
            let notes = some(notes, "note");
            writeln!(to, "{all:>7}  {} (in {notes})", how.text())?;
        }
        writeln!(to)?;
        if self.moved > 0 {
            let moved = some(self.moved, "link");
            writeln!(
                to,
                "Another line number: {moved}, because the lines of the properties count too"
            )?;
        }
        if !self.refused.is_empty() {
            let notes = some(self.refused.len(), "note");
            writeln!(
                to,
                "Too large to be read as Obsidian does, and marked as unknown in the index: {notes}"
            )?;
        }
        if !self.cut_off.is_empty() {
            let notes = some(self.cut_off.len(), "note");
            writeln!(
                to,
                "With a part that is nested too deep to be read, so that some may be missing, as the index says: {notes}"
            )?;
        }
        if !self.outside.is_empty() {
            writeln!(to, "{}: {}", OUTSIDE, some(self.outside.len(), "note"))?;
        }
        let unread = [
            ("Could not be read", self.unreadable.len()),
            ("Not there any more", self.missing.len()),
        ];
        for (what, count) in unread.into_iter().filter(|(_, count)| *count > 0) {
            writeln!(to, "{what}, and not counted: {count}")?;
        }
        let has_notes = !(self.changes.is_empty()
            && self.leads.is_empty()
            && self.refused.is_empty()
            && self.cut_off.is_empty()
            && self.outside.is_empty()
            && self.unreadable.is_empty()
            && self.missing.is_empty());
        if with_notes {
            if !to.ends_with("\n\n") {
                writeln!(to)?;
            }
            writeln!(to, "Notes and lines:")?;
            for (path, it) in &self.changes {
                let (path, line, kind) = (shown(path), it.line, Kind::of(it).name());
                let what = match it.what {
                    What::Property => "property".to_string(),
                    what => key_of(what).trim_end_matches('s').replace('_', " "),
                };
                writeln!(to, "  {path}:{line}: {what} {kind}, {}", it.why.text())?;
            }
            for it in &self.leads {
                let (path, line, how) = (shown(&it.path), it.line.unwrap_or(1), it.how.text());
                writeln!(to, "  {path}:{line}: {how}")?;
            }
            for (path, reason) in &self.refused {
                writeln!(to, "  {}: unknown, because {reason}", shown(path))?;
            }
            for path in &self.cut_off {
                writeln!(to, "  {}: some may be missing", shown(path))?;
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
        } else if has_notes {
            writeln!(to, "To see the notes and lines, add --notes.")?;
        }
        writeln!(to, "Nothing was changed: this command only reads.")
    }

    fn json(&self, folder: &Folder, with_notes: bool) -> Value {
        let mut json = json!({
            "name": folder.name,
            "root": folder.root,
            "notes": self.notes,
            "other_line_number": self.moved,
            "too_large": self.refused.len(),
            "too_deep": self.cut_off.len(),
            "outside": self.outside.len(),
            "unreadable": self.unreadable.len(),
            "missing": self.missing.len(),
        });
        for (what, _, key) in WHATS {
            let mut of_what = json!({
                "so_far": self.before.get(&what).copied().unwrap_or(0),
                "as_in_obsidian": self.now.get(&what).copied().unwrap_or(0),
            });
            for (kind, name) in KINDS {
                let counts = self.of_kind(what, kind).map(|(why, Count { all, notes })| {
                    json!({ "reason": why.text(), "count": all, "notes": notes })
                });
                of_what[name] = counts.collect();
            }
            json[key] = of_what;
        }
        let leads = self.leads();
        let leads = leads.iter().map(|(how, Count { all, notes })| {
            json!({ "reason": how.text(), "count": all, "notes": notes })
        });
        json["where_links_lead"] =
            json!({ "links": self.links, "other": leads.collect::<Value>() });
        if with_notes {
            let leads = self.leads.iter().map(|it| {
                json!({ "path": it.path, "line": it.line.unwrap_or(1), "reason": it.how.text() })
            });
            json["links_that_lead_elsewhere"] = leads.collect();
            let changes = self.changes.iter().map(|(path, it)| {
                let (what, kind) = (key_of(it.what), Kind::of(it).name());
                json!({ "path": path, "line": it.line, "what": what, "change": kind, "reason": it.why.text() })
            });
            json["changes"] = changes.collect();
            let refused = self.refused.iter();
            let refused = refused.map(|(path, reason)| json!({ "path": path, "reason": reason }));
            json["too_large_notes"] = refused.collect();
            json["too_deep_paths"] = json!(self.cut_off);
            json["outside_paths"] = json!(self.outside);
            json["unreadable_paths"] = json!(self.unreadable);
            json["missing_paths"] = json!(self.missing);
        }
        json
    }
}
