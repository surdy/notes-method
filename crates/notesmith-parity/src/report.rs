//! Scores candidates and reports how they differ from Obsidian.

use crate::candidates::{Candidate, Renderer};
use crate::compare::{self, Difference};
use crate::corpus::{Document, PAGES, Page, Vault};
use crate::html::{self, Data, Tree};
use crate::json::Json;
use crate::metadata::{Fields, Obsidian, obsidian_fields, reordered};
use crate::rules::{self, Counts, normalize_html};
use anyhow::{Context, anyhow};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub struct Results {
    pub candidate: String,
    pub cases: Vec<Case>,
    pub obsidian_rules: Counts,
    pub candidate_rules: Counts,
    /// Notes whose capture has lost the order of the properties.
    pub without_key_order: usize,
}

pub struct Case {
    /// `<vault>/<document> :: <kind>`
    pub id: String,
    /// `html/strict-off`, `html/strict-on` or `metadata/<field>`
    pub kind: String,
    pub outcome: Outcome,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Pass {
        /// Neither side has anything here, so passing was easy.
        empty: bool,
        /// Part of it cannot be compared.
        unseen: bool,
    },
    Fail(Difference),
}

impl Case {
    pub fn passes(&self) -> bool {
        matches!(self.outcome, Outcome::Pass { .. })
    }
}

pub fn run(vaults: &[Vault], candidate: &dyn Candidate) -> Results {
    let mut results = Results {
        candidate: candidate.name().to_string(),
        cases: Vec::new(),
        obsidian_rules: Counts::default(),
        candidate_rules: Counts::default(),
        without_key_order: 0,
    };
    for vault in vaults {
        let renderer = contain(|| Ok(candidate.open(vault)));
        for document in &vault.documents {
            for (index, (kind, _)) in PAGES.iter().enumerate() {
                let outcome = match compare_page(&renderer, document, index, &mut results) {
                    Ok((obsidian, candidate)) => match compare::html(&obsidian, &candidate) {
                        Some(difference) => Outcome::Fail(difference),
                        None => Outcome::Pass {
                            empty: obsidian.is_empty(),
                            unseen: obsidian
                                .iter()
                                .any(|node| matches!(node.data, Data::Unseen(_))),
                        },
                    },
                    Err(difference) => Outcome::Fail(difference),
                };
                results.push(vault, document, kind, outcome);
            }
            match compare_metadata(&renderer, document, &mut results) {
                Ok(fields) => {
                    for (field, outcome) in fields {
                        results.push(vault, document, &format!("metadata/{field}"), outcome);
                    }
                }
                Err(difference) => {
                    results.push(vault, document, "metadata", Outcome::Fail(difference));
                }
            }
        }
    }
    results
}

impl Results {
    fn push(&mut self, vault: &Vault, document: &Document, kind: &str, outcome: Outcome) {
        self.cases.push(Case {
            id: case_id(vault, document, kind),
            kind: kind.to_string(),
            outcome,
        });
    }

    fn passing(&self, of: impl Fn(&Case) -> bool) -> (usize, usize) {
        let cases = self.cases.iter().filter(|case| of(case));
        cases.fold((0, 0), |(passing, all), case| {
            (passing + usize::from(case.passes()), all + 1)
        })
    }
}

/// One line, whatever the file is called.
fn case_id(vault: &Vault, document: &Document, kind: &str) -> String {
    let path = document.path.replace('\\', "\\\\").replace('\n', "\\n");
    format!("{}/{path} :: {kind}", vault.name)
}

/// A panic is a result like any other and costs only the document it happens on.
fn contain<T>(work: impl FnOnce() -> anyhow::Result<T>) -> Result<T, Difference> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(Difference::failure(
            "no answer",
            "error",
            format!("{error:#}"),
        )),
        Err(panic) => {
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("no message");
            Err(Difference::failure("no answer", "panicked", message))
        }
    }
}

fn unusable(error: impl ToString) -> Difference {
    Difference::failure("capture", "unusable", error.to_string())
}

type Opened<'a> = Result<Box<dyn Renderer + 'a>, Difference>;

fn compare_page(
    renderer: &Opened,
    document: &Document,
    index: usize,
    results: &mut Results,
) -> Result<(Tree, Tree), Difference> {
    let Page { html, vault_id } = document.pages[index].as_ref().map_err(unusable)?;
    let obsidian = normalize_html(
        html::parse(html),
        vault_id.as_deref(),
        &mut results.obsidian_rules,
    );
    let renderer = renderer.as_ref().map_err(Clone::clone)?;
    let html = contain(|| renderer.html(document, PAGES[index].1))?;
    let candidate = normalize_html(html::parse(&html), None, &mut results.candidate_rules);
    Ok((obsidian, candidate))
}

fn compare_metadata(
    renderer: &Opened,
    document: &Document,
    results: &mut Results,
) -> Result<Vec<(String, Outcome)>, Difference> {
    let file = document.file.as_ref().map_err(unusable)?;
    let text = document.metadata.as_ref().map_err(unusable)?;
    let Obsidian {
        fields: mut obsidian,
        has_key_order,
    } = obsidian_fields(text, file, &mut results.obsidian_rules).map_err(unusable)?;
    if !has_key_order && obsidian.contains_key("frontmatter") {
        results.without_key_order += 1;
    }
    let renderer = renderer.as_ref().map_err(Clone::clone)?;
    let mut candidate: Fields = contain(|| renderer.metadata(document))?;
    for field in candidate.keys() {
        obsidian.entry(field.clone()).or_default();
    }

    let mut outcomes = Vec::new();
    for (field, theirs) in obsidian {
        let nothing = theirs.as_ref().is_none_or(Json::is_empty);
        let outcome = match candidate.remove(&field) {
            Some(ours) => {
                if let (Some(theirs), Some(ours)) = (&theirs, &ours) {
                    let times = reordered(theirs, ours);
                    results.obsidian_rules.add(&rules::KEY_ORDER, times);
                }
                match compare::metadata(&field, theirs.as_ref(), ours.as_ref()) {
                    Some(difference) => Outcome::Fail(difference),
                    None => Outcome::Pass {
                        empty: nothing,
                        unseen: false,
                    },
                }
            }
            // Obsidian has nothing here either, which is not to the candidate's credit.
            None if nothing => continue,
            None => Outcome::Fail(Difference::failure(&field, NO_COUNTERPART, "")),
        };
        outcomes.push((field, outcome));
    }
    Ok(outcomes)
}

const NO_COUNTERPART: &str = "the candidate has no such field";

/// The report as text. `examples` is how many cases to list for each group.
pub fn print(all: &[Results], examples: usize) -> String {
    let mut text = String::new();
    print_scores(&mut text, all);
    for results in all {
        print_groups(&mut text, results, examples);
    }
    print_rules(&mut text, all);
    text
}

fn print_scores(text: &mut String, all: &[Results]) {
    let kinds: BTreeSet<&str> = all
        .iter()
        .flat_map(|results| results.cases.iter().map(|case| case.kind.as_str()))
        .collect();
    let mut row = |name: &str, cells: Vec<String>| {
        let _ = write!(text, "{name:<30}");
        for cell in cells {
            let _ = write!(text, " {cell:<22}");
        }
        while text.ends_with(' ') {
            text.pop();
        }
        text.push('\n');
    };
    row(
        "",
        all.iter()
            .map(|results| results.candidate.clone())
            .collect(),
    );
    for kind in kinds {
        let cells = all.iter().map(|results| score(results, kind)).collect();
        row(kind, cells);
    }
    let whole = |results: &Results| {
        let mut notes: BTreeMap<&str, bool> = BTreeMap::new();
        for case in results
            .cases
            .iter()
            .filter(|case| case.kind.starts_with("metadata"))
        {
            let note = case.id.rsplit_once(" :: ").map_or("", |(note, _)| note);
            *notes.entry(note).or_insert(true) &= case.passes();
        }
        format!(
            "{}/{}",
            notes.values().filter(|passes| **passes).count(),
            notes.len()
        )
    };
    row("all metadata of a note", all.iter().map(whole).collect());
}

fn score(results: &Results, kind: &str) -> String {
    let (passing, cases) = results.passing(|case| case.kind == kind);
    let count = |wanted: fn(&Outcome) -> bool| {
        let cases = results.cases.iter();
        cases
            .filter(|case| case.kind == kind && wanted(&case.outcome))
            .count()
    };
    let mut score = format!("{passing}/{cases}");
    for (name, count) in [
        (
            "empty",
            count(|outcome| matches!(outcome, Outcome::Pass { empty: true, .. })),
        ),
        (
            "not all seen",
            count(|outcome| matches!(outcome, Outcome::Pass { unseen: true, .. })),
        ),
    ] {
        if count > 0 {
            let _ = write!(score, " ({count} {name})");
        }
    }
    score
}

fn print_groups(text: &mut String, results: &Results, examples: usize) {
    for (title, of_html) in [("HTML", true), ("Metadata", false)] {
        let mut groups: BTreeMap<(&str, &str), Vec<(&Case, &Difference)>> = BTreeMap::new();
        for case in results
            .cases
            .iter()
            .filter(|case| case.kind.starts_with("html") == of_html)
        {
            if let Outcome::Fail(found) = &case.outcome {
                let key = (found.feature.as_str(), found.group.as_str());
                groups.entry(key).or_default().push((case, found));
            }
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|(_, cases)| Reverse(cases.len()));
        let _ = writeln!(
            text,
            "\n{title} of {}: {} groups by first difference\n",
            results.candidate,
            groups.len()
        );
        for ((feature, group), cases) in groups {
            let _ = writeln!(text, "{:>5}  {feature}: {group}", cases.len());
            for (case, found) in cases.iter().take(examples) {
                let _ = writeln!(text, "         {}", case.id);
                if !found.path.is_empty() {
                    let _ = writeln!(text, "           at       {}", shorten_path(&found.path));
                    let _ = writeln!(text, "           Obsidian {}", found.obsidian);
                }
                if !found.candidate.is_empty() {
                    let _ = writeln!(
                        text,
                        "           {:<8} {}",
                        results.candidate, found.candidate
                    );
                }
            }
            if examples > 0 && cases.len() > examples {
                let _ = writeln!(text, "         and {} more", cases.len() - examples);
            }
        }
    }
}

/// Deeply nested notes have very long paths, and their end is what matters.
fn shorten_path(path: &str) -> &str {
    let start = path.len().saturating_sub(200);
    let start = (start..path.len()).find(|&at| path.is_char_boundary(at));
    &path[start.unwrap_or(0)..]
}

fn print_rules(text: &mut String, all: &[Results]) {
    let _ = write!(text, "\n{:<18} {:<8}", "Rule applied to", "Obsidian");
    for results in all {
        let _ = write!(text, " {:<8}", results.candidate);
    }
    text.push('\n');
    for rule in rules::ALL {
        // Obsidian's side is the same for every candidate.
        let obsidian = all
            .first()
            .map_or(0, |results| results.obsidian_rules.get(rule));
        let _ = write!(text, "{:<18} {obsidian:<8}", rule.id);
        for results in all {
            let _ = write!(text, " {:<8}", results.candidate_rules.get(rule));
        }
        let _ = writeln!(text, " removes {}", rule.removes);
    }
    let _ = writeln!(text, "\nWhat nobody will notice:");
    for rule in rules::ALL
        .iter()
        .filter(|rule| !rule.blind_to.starts_with("nothing"))
    {
        let _ = writeln!(text, "- {} ({})", rule.blind_to, rule.id);
    }
    let unordered = all.first().map_or(0, |results| results.without_key_order);
    if unordered > 0 {
        let _ = writeln!(
            text,
            "- the order of properties, in {unordered} notes: the capture tool sorted them"
        );
    }
}

/// Every difference in one case.
pub fn diff(vaults: &[Vault], candidate: &dyn Candidate, case: &str) -> anyhow::Result<String> {
    let find = |vault: &Vault, document: &Document| {
        let kind = case.strip_prefix(&case_id(vault, document, ""))?;
        Some(kind.to_string())
    };
    let (vault, document, kind) = vaults
        .iter()
        .flat_map(|vault| {
            vault
                .documents
                .iter()
                .map(move |document| (vault, document))
        })
        .find_map(|(vault, document)| Some((vault, document, find(vault, document)?)))
        .with_context(|| format!("there is no case {case}"))?;

    let renderer = candidate.open(vault);
    let ignored = &mut Counts::default();
    let text = if let Some(index) = PAGES.iter().position(|(name, _)| *name == kind) {
        let Page { html, vault_id } = document.pages[index]
            .as_ref()
            .map_err(|error| anyhow!("{error}"))?;
        let obsidian = normalize_html(html::parse(html), vault_id.as_deref(), ignored);
        let ours = renderer.html(document, PAGES[index].1)?;
        let candidate = normalize_html(html::parse(&ours), None, ignored);
        match compare::html(&obsidian, &candidate) {
            Some(_) => compare::html_diff(&obsidian, &candidate),
            None => String::new(),
        }
    } else {
        let field = kind
            .strip_prefix("metadata/")
            .context("not a kind of case")?;
        let file = document.file.as_ref().map_err(|error| anyhow!("{error}"))?;
        let text = document
            .metadata
            .as_ref()
            .map_err(|error| anyhow!("{error}"))?;
        let theirs = obsidian_fields(text, file, ignored)?
            .fields
            .remove(field)
            .flatten();
        let ours = renderer.metadata(document)?.remove(field).flatten();
        compare::metadata_diff(field, theirs.as_ref(), ours.as_ref())
    };
    Ok(if text.is_empty() {
        "no difference\n".to_string()
    } else {
        format!("- Obsidian\n+ {}\n\n{text}", candidate.name())
    })
}
