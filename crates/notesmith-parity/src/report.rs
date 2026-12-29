//! Scores candidates and reports how they differ from Obsidian.

use crate::approved;
use crate::approved::behind_comment::{self, Forgotten};
use crate::approved_page::{self, Notes};
use crate::candidates::{Candidate, Renderer};
use crate::compare::{self, Difference};
use crate::corpus::{Document, PAGES, Page, Vault};
use crate::html::{self, Tree};
use crate::json::{self, Json};
use crate::known;
use crate::metadata::{self, Fields, Obsidian, obsidian_fields, reordered};
use crate::parts;
use crate::pdf;
use crate::rules::{self, Counts, Recorded, normalize_html};
use crate::waived::{self, Waiver};
use anyhow::{Context, anyhow};
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

pub struct Results {
    pub candidate: String,
    pub cases: Vec<Case>,
    pub obsidian_rules: Counts,
    pub candidate_rules: Counts,
    /// Notes whose capture has lost the order of the properties.
    pub without_key_order: usize,
    decided: Decided,
}

/// What is to be there instead in the cases that have a waiver, with its class.
#[derive(Default)]
pub struct Decided(BTreeMap<String, (String, Expected)>);

enum Expected {
    /// As it is in the file, and as a browser reads it.
    Page(String, Tree),
    Field(Json),
}

/// What the candidate has in a case: the very answer that the outcome is about.
enum Answer {
    Page(parts::Answer, Tree),
    /// By its name.
    Field(String, Option<Json>),
    /// It did not answer, or cannot be compared.
    Unusable(Difference),
}

impl Decided {
    pub fn read(repository: &Path, waivers: &[Waiver], candidate: &str) -> anyhow::Result<Self> {
        let own = waivers.iter().filter(|it| it.candidate == candidate);
        let read = own.map(|Waiver { class, case, .. }| {
            Ok((
                case.clone(),
                (class.clone(), Expected::read(repository, case)?),
            ))
        });
        Ok(Decided(read.collect::<anyhow::Result<_>>()?))
    }

    fn waived(&self, case: &str, answer: Answer) -> Option<Waived> {
        let (class, expected) = self.0.get(case)?;
        let other = match (expected, answer) {
            (_, Answer::Unusable(difference)) => Some(difference),
            (Expected::Page(text, expected), Answer::Page(answer, ours)) => {
                compare::html(expected, &ours)
                    .or_else(|| misplaced(&answer, text, Recorded::default()))
            }
            (Expected::Field(expected), Answer::Field(field, ours)) => {
                compare::metadata(&field, Some(expected), ours.as_ref())
            }
            // The name of the case says which of the two it is.
            (Expected::Page(..), Answer::Field(..)) | (Expected::Field(_), Answer::Page(..)) => {
                Some(Difference::failure("waiver", "of another kind", ""))
            }
        };
        let class = class.clone();
        Some(Waived { class, other })
    }
}

impl Expected {
    /// Fails if the file is not there, or is none that an answer can be compared with.
    fn read(repository: &Path, case: &str) -> anyhow::Result<Self> {
        Ok(if case.contains(" :: metadata/") {
            Expected::Field(waived::field(repository, case)?)
        } else {
            let (text, page) = waived_page(repository, case)?;
            Expected::Page(text, page)
        })
    }
}

/// Whether what is recorded for a case can be used.
pub(crate) fn check_waiver(repository: &Path, case: &str) -> anyhow::Result<()> {
    Expected::read(repository, case).map(drop)
}

pub struct Case {
    /// `<vault>/<document> :: <kind>`
    pub id: String,
    pub vault: String,
    /// Only in the vaults of the corpus.
    pub feature: Option<String>,
    /// `html/strict-off`, `html/strict-on` or `metadata/<field>`
    pub kind: String,
    pub outcome: Outcome,
    /// Only if it fails.
    pub waived: Option<Waived>,
}

/// That a difference in this case is decided.
pub struct Waived {
    pub class: String,
    /// The first difference from what is to be there instead. Then the waiver does not count.
    pub other: Option<Difference>,
}

/// Only `Pass` and `Fail` count for the score. Which cases those are depends on Obsidian alone,
/// so candidates can be compared.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Obsidian has something here, and the candidate has the same.
    Pass,
    Fail(Difference),
    /// Neither side has anything here.
    Empty,
    /// Obsidian has nothing here, and the candidate has something or does not answer. A
    /// failure like any other, except that it is not in the score.
    Extra(Difference),
}

impl Outcome {
    fn new(obsidian_has_nothing: bool, difference: Option<Difference>) -> Self {
        match (obsidian_has_nothing, difference) {
            (false, None) => Outcome::Pass,
            (false, Some(difference)) => Outcome::Fail(difference),
            (true, None) => Outcome::Empty,
            (true, Some(difference)) => Outcome::Extra(difference),
        }
    }

    pub fn difference(&self) -> Option<&Difference> {
        match self {
            Outcome::Fail(difference) | Outcome::Extra(difference) => Some(difference),
            Outcome::Pass | Outcome::Empty => None,
        }
    }
}

impl Case {
    /// Whether it is as it should be, though not always to the candidate's credit.
    pub fn passes(&self) -> bool {
        self.outcome.difference().is_none()
    }

    /// Whether it is not as in Obsidian, but as it is to be instead.
    pub fn is_waived(&self) -> bool {
        self.waived.as_ref().is_some_and(|it| it.other.is_none())
    }
}

pub fn run(vaults: &[Vault], candidate: &dyn Candidate) -> Results {
    run_with(vaults, candidate, Decided::default())
}

/// The same, and says which differences are decided.
pub fn run_with(vaults: &[Vault], candidate: &dyn Candidate, decided: Decided) -> Results {
    let mut results = Results::new(candidate, decided);
    let metadata: Vec<Vec<_>> = vaults
        .iter()
        .map(|vault| {
            scored(vault)
                .map(|document| obsidian_metadata(document, &mut results.obsidian_rules))
                .collect()
        })
        .collect();
    let used = used_by(metadata.iter().flatten().flatten());
    for (vault, metadata) in vaults.iter().zip(metadata) {
        let renderer = contain(|| Ok(candidate.open(vault)));
        for (document, obsidian) in scored(vault).zip(metadata) {
            results.compare(&renderer, vault, document, obsidian, &used);
        }
    }
    results
}

/// Every field that Obsidian uses anywhere is a case for every document.
fn used_by<'a>(metadata: impl Iterator<Item = &'a Obsidian>) -> BTreeSet<String> {
    let fields = metadata.flat_map(|obsidian| obsidian.fields.keys());
    fields.cloned().collect()
}

/// The fields for which `run` makes a case of every document in these vaults.
pub fn used(vaults: &[Vault]) -> BTreeSet<String> {
    let documents = vaults.iter().flat_map(scored);
    let metadata = documents.map(|document| obsidian_metadata(document, &mut Counts::default()));
    used_by(metadata.flatten().collect::<Vec<_>>().iter())
}

/// The cases of a single note, as `run` finds them if `used` is what Obsidian uses anywhere.
pub struct Single<'a> {
    vault: &'a Vault,
    used: &'a BTreeSet<String>,
    candidate: &'a dyn Candidate,
    renderer: Opened<'a>,
}

impl<'a> Single<'a> {
    pub fn new(vault: &'a Vault, candidate: &'a dyn Candidate, used: &'a BTreeSet<String>) -> Self {
        Single {
            vault,
            used,
            candidate,
            renderer: contain(|| Ok(candidate.open(vault))),
        }
    }

    pub fn cases(&self, document: &Document) -> Vec<Case> {
        let mut results = Results::new(self.candidate, Decided::default());
        let obsidian = obsidian_metadata(document, &mut results.obsidian_rules);
        results.compare(&self.renderer, self.vault, document, obsidian, self.used);
        results.cases
    }

    /// What has to be fixed in a case that fails, and what is approved to be different in it.
    pub fn without_approved(
        &self,
        document: &Document,
        case: &Case,
    ) -> (Option<Difference>, Vec<String>) {
        let approved = match case.kind.strip_prefix("metadata/") {
            Some(field) => self.metadata_without_approved(document, field),
            None => self.page_without_approved(document, &case.kind),
        };
        match (case.outcome.difference(), approved) {
            (None, _) => (None, Vec::new()),
            (Some(_), Some((left, approved))) if !approved.is_empty() => (left, approved),
            (difference, _) => (difference.cloned(), Vec::new()),
        }
    }

    fn page_without_approved(
        &self,
        document: &Document,
        kind: &str,
    ) -> Option<(Option<Difference>, Vec<String>)> {
        let index = PAGES.iter().position(|(page, _)| *page == kind)?;
        let page = document.pages[index].as_ref().ok()?;
        let renderer = self.renderer.as_ref().ok()?;
        let answer =
            contain(|| parts::Answer::of(renderer.as_ref(), document, PAGES[index].1)).ok()?;
        let ours = candidate_page(&answer, &mut Counts::default()).ok()?;
        let written = approved_page::without_live_parts(&page.html);
        let live = Page {
            html: written.html.clone(),
            vault_id: page.vault_id.clone(),
            mermaid: page.mermaid.clone(),
        };
        let theirs = obsidian_page(&live, &mut Counts::default()).ok()?;
        if approved_page::is_too_deep(&theirs) {
            let left = approved_page::lost_below_limit(&theirs, &ours);
            return Some((left, vec![approved_page::TOO_DEEP.into()]));
        }
        document.file.as_ref().ok()?;
        let notes = notes(self.vault, document, &theirs);
        let mut left = approved_page::reconcile(&notes, &written, theirs, ours);
        if left.difference.is_none()
            && let Some(both) = in_the_app(&answer, &live.html, recorded(&live))
        {
            let (theirs, ours) = both.ok()?;
            left = approved_page::reconcile(&notes, &written, theirs, ours);
        }
        Some((left.difference, left.approved.into_iter().collect()))
    }

    fn metadata_without_approved(
        &self,
        document: &Document,
        field: &str,
    ) -> Option<(Option<Difference>, Vec<String>)> {
        let renderer = self.renderer.as_ref().ok()?;
        let ours = contain(|| renderer.metadata(document)).ok()?;
        let page = html::parse(&document.pages[0].as_ref().ok()?.html).ok()?;
        if approved_page::is_too_deep(&page) {
            return Some((None, vec![approved_page::TOO_DEEP.into()]));
        }
        let ours = ours.get(field)?.as_ref()?;
        let file = document.file.as_ref().ok()?;
        let theirs = json::parse(document.metadata.as_ref().ok()?).ok()?;
        let mut approved = Vec::new();
        let mut take = |found: Option<Json>, theirs: Json, why: &str| match found {
            Some(corrected) => {
                approved.push(why.to_string());
                corrected
            }
            None => theirs,
        };
        let found = approved::corrected(&theirs, file, &approved::callouts(&page), field, ours);
        let theirs = take(found, theirs, approved::WHY);
        let theirs = Forgotten::ALL
            .into_iter()
            .fold(theirs, |theirs, forgotten| {
                let found = behind_comment::corrected(forgotten, &theirs, file, field, ours);
                take(found, theirs, forgotten.why())
            });
        if approved.is_empty() {
            return None;
        }
        let theirs = metadata::fields(theirs, file, &mut Counts::default()).ok()?;
        let theirs = theirs.fields.get(field)?.as_ref();
        // If something else is wrong with it, nothing says which of the two it was.
        let is_all = compare::metadata(field, theirs, Some(ours)).is_none();
        is_all.then_some((None, approved))
    }
}

/// The texts that this page of a note can be made of.
fn notes<'a>(vault: &'a Vault, document: &'a Document, page: &Tree) -> Notes<'a> {
    // To read all of a vault for each of its notes would take long.
    let has_embed = page.iter().any(|node| node.has_class("internal-embed"));
    let text = |document: &'a Document| Some(String::from_utf8_lossy(document.file.as_ref().ok()?));
    let files = vault.documents.iter().filter(|_| has_embed);
    let files = files.filter_map(|other| Some((&*other.path, text(other)?)));
    let made = vault.made.iter();
    let made = made.map(|(path, text)| (path.as_str(), Cow::from(text)));
    Notes {
        note: text(document).unwrap_or_default(),
        others: files.chain(made).collect(),
    }
}

fn scored(vault: &Vault) -> impl Iterator<Item = &Document> {
    let documents = vault.documents.iter();
    documents.filter(|document| vault.is_case(document))
}

impl Results {
    fn new(candidate: &dyn Candidate, decided: Decided) -> Self {
        Results {
            candidate: candidate.name().to_string(),
            cases: Vec::new(),
            obsidian_rules: Counts::default(),
            candidate_rules: Counts::default(),
            without_key_order: 0,
            decided,
        }
    }

    /// Adds all cases of a note.
    fn compare(
        &mut self,
        renderer: &Opened,
        vault: &Vault,
        document: &Document,
        obsidian: Result<Obsidian, Difference>,
        used: &BTreeSet<String>,
    ) {
        for (index, (kind, _)) in PAGES.iter().enumerate() {
            let (outcome, answer) = compare_page(renderer, vault, document, index, self);
            self.push(vault, document, kind, outcome, answer);
        }
        match obsidian {
            Ok(obsidian) => {
                let compared = compare_metadata(renderer, document, obsidian, used, self);
                for (field, outcome, answer) in compared {
                    let kind = format!("metadata/{field}");
                    self.push(vault, document, &kind, outcome, answer);
                }
            }
            Err(difference) => {
                let outcome = Outcome::Fail(difference.clone());
                let answer = Answer::Unusable(difference);
                self.push(vault, document, "metadata", outcome, answer);
            }
        }
    }

    /// Leave out all but one vault or one feature.
    pub fn only(&mut self, name: &str) {
        self.cases
            .retain(|case| case.vault == name || case.feature.as_deref() == Some(name));
    }

    fn push(
        &mut self,
        vault: &Vault,
        document: &Document,
        kind: &str,
        outcome: Outcome,
        answer: Answer,
    ) {
        let id = case_id(vault, document, kind);
        let fails = outcome.difference().is_some();
        // `check` says so if there is a waiver for one that passes.
        let waived = fails.then(|| self.decided.waived(&id, answer)).flatten();
        self.cases.push(Case {
            id,
            vault: vault.name.clone(),
            feature: vault.feature(document).map(String::from),
            kind: kind.to_string(),
            outcome,
            waived,
        });
    }

    fn count(&self, kind: &str, wanted: impl Fn(&Case) -> bool) -> usize {
        let cases = self.cases.iter();
        cases
            .filter(|case| case.kind == kind && wanted(case))
            .count()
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

fn recorded(page: &Page) -> Recorded<'_> {
    Recorded {
        is_obsidian: true,
        vault_id: page.vault_id.as_deref(),
        mermaid: Some(&page.mermaid),
    }
}

/// Obsidian's side of a page.
fn obsidian_page(page: &Page, counts: &mut Counts) -> Result<Tree, String> {
    let html = pdf::empty_viewers(&page.html, counts);
    normalize_html(html::parse_written(&html)?, recorded(page), counts)
}

/// The two trees to compare for a page in parts, by the same rules: the one that `expected` was written from, and
/// the one in the app.
fn in_the_app(
    answer: &parts::Answer,
    expected: &str,
    recorded: Recorded,
) -> Option<Result<(Tree, Tree), String>> {
    let ignored = &mut Counts::default();
    let ours = answer.in_the_app()?;
    let both = || {
        let ours = normalize_html(ours?, Recorded::default(), ignored)?;
        let html = if recorded.is_obsidian {
            pdf::empty_viewers(expected, ignored)
        } else {
            expected.to_string()
        };
        let expected = normalize_html(html::as_written(&html)?, recorded, ignored)?;
        Ok((expected, ours))
    };
    Some(both())
}

/// What is in another place in the app than in the tree that `expected` was written from. For pages that read the
/// same. Without parts there is no telling.
fn misplaced(answer: &parts::Answer, expected: &str, recorded: Recorded) -> Option<Difference> {
    match in_the_app(answer, expected, recorded)? {
        Ok((expected, ours)) => compare::html(&expected, &ours).map(|found| Difference {
            group: format!("{MISPLACED}: {}", found.group),
            ..found
        }),
        Err(error) => Some(Difference::failure("no answer", "unusable HTML", error)),
    }
}

const MISPLACED: &str = "in another place, though the page reads the same";

fn candidate_page(answer: &parts::Answer, counts: &mut Counts) -> Result<Tree, String> {
    normalize_html(answer.tree()?, Recorded::default(), counts)
}

/// The answer is there also if the capture cannot be used, as what is decided does not need it.
fn compare_page(
    renderer: &Opened,
    vault: &Vault,
    document: &Document,
    index: usize,
    results: &mut Results,
) -> (Outcome, Answer) {
    let page = document.pages[index].as_ref().map_err(unusable);
    let obsidian = page.and_then(|page| {
        let tree = obsidian_page(page, &mut results.obsidian_rules).map_err(unusable)?;
        Ok((tree, page))
    });
    let candidate = renderer
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|renderer| {
            contain(|| parts::Answer::of(renderer.as_ref(), document, PAGES[index].1))
        })
        .and_then(|answer| {
            let page = candidate_page(&answer, &mut results.candidate_rules)
                .map_err(|error| Difference::failure("no answer", "unusable HTML", error))?;
            Ok((answer, page))
        });
    let outcome = match (&obsidian, &candidate) {
        (Err(difference), _) => Outcome::Fail(difference.clone()),
        (Ok((obsidian, page)), Ok((answer, ours))) => {
            let difference = compare::html(obsidian, ours);
            let difference = difference
                .or_else(|| misplaced(answer, &page.html, recorded(page)))
                .or_else(|| approved_page::kept(&notes(vault, document, ours), ours));
            Outcome::new(obsidian.is_empty(), difference)
        }
        (Ok((obsidian, _)), Err(difference)) => {
            Outcome::new(obsidian.is_empty(), Some(difference.clone()))
        }
    };
    (
        outcome,
        candidate.map_or_else(Answer::Unusable, |(answer, page)| {
            Answer::Page(answer, page)
        }),
    )
}

fn obsidian_metadata(document: &Document, counts: &mut Counts) -> Result<Obsidian, Difference> {
    let file = document.file.as_ref().map_err(unusable)?;
    let text = document.metadata.as_ref().map_err(unusable)?;
    obsidian_fields(text, file, counts).map_err(unusable)
}

fn compare_metadata(
    renderer: &Opened,
    document: &Document,
    mut obsidian: Obsidian,
    used: &BTreeSet<String>,
    results: &mut Results,
) -> Vec<(String, Outcome, Answer)> {
    if !obsidian.has_key_order && obsidian.fields.contains_key("frontmatter") {
        results.without_key_order += 1;
    }
    let candidate = renderer
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|renderer| contain(|| renderer.metadata(document)));
    let (mut candidate, failure): (Fields, _) = match candidate {
        Ok(fields) => (fields, None),
        Err(failure) => (Fields::new(), Some(failure)),
    };

    let mut fields = used.clone();
    // Having nothing in a field that Obsidian does not know is no news.
    let own = candidate.iter().filter(|(_, value)| !is_nothing(value));
    fields.extend(own.map(|(field, _)| field.clone()));
    let mut outcomes = Vec::new();
    for field in fields {
        let theirs = obsidian.fields.remove(&field).flatten();
        let nothing = is_nothing(&theirs);
        let mut answer = None;
        let difference = match (candidate.remove(&field), &failure) {
            (_, Some(failure)) => {
                answer = Some(Answer::Unusable(failure.clone()));
                Some(failure.clone())
            }
            (Some(ours), None) => {
                if let (Some(theirs), Some(ours)) = (&theirs, &ours) {
                    let times = reordered(theirs, ours);
                    results.obsidian_rules.add(&rules::KEY_ORDER, times);
                }
                let twice = ours.as_ref().and_then(Json::duplicate_key);
                if let Some(key) = twice {
                    let found =
                        Difference::failure(&field, "a key is there twice", key.to_string());
                    answer = Some(Answer::Unusable(found.clone()));
                    Some(found)
                } else {
                    let found = compare::metadata(&field, theirs.as_ref(), ours.as_ref());
                    answer = Some(Answer::Field(field.clone(), ours));
                    found
                }
            }
            (None, None) if nothing => None,
            (None, None) => Some(Difference::failure(&field, NO_COUNTERPART, "")),
        };
        let answer = answer.unwrap_or_else(|| Answer::Field(field.clone(), None));
        outcomes.push((field, Outcome::new(nothing, difference), answer));
    }
    outcomes
}

fn is_nothing(value: &Option<Json>) -> bool {
    value.as_ref().is_none_or(Json::is_empty)
}

const NO_COUNTERPART: &str = "the candidate has no such field";

/// The report as text. `examples` is how many cases to list for each group.
pub fn print(all: &[Results], examples: usize) -> String {
    let mut text = String::new();
    text.push_str(
        "Right answers of all that Obsidian gives. Not in the score: empty on both sides, and\n\
         extra, where only the candidate has something. Waived is what is as\n\
         decided instead, see waived.txt. Failing is all else.\n\n",
    );
    print_scores(&mut text, all);
    for results in all {
        print_groups(&mut text, results, examples);
        print_waived(&mut text, results);
    }
    print_rules(&mut text, all);
    text
}

/// What to group cases by, if anything.
type Part = fn(&Case) -> Option<&str>;

fn print_scores(text: &mut String, all: &[Results]) {
    let kinds: BTreeSet<&str> = all
        .iter()
        .flat_map(|results| results.cases.iter().map(|case| case.kind.as_str()))
        .collect();
    let mut row = |name: &str, cells: Vec<String>| {
        let _ = write!(text, "{name:<40}");
        for cell in cells {
            let _ = write!(text, " {cell:<44}");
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
    let count = |wanted: fn(&Case) -> bool| {
        let count = |results: &Results| results.cases.iter().filter(|it| wanted(it)).count();
        all.iter().map(|it| count(it).to_string()).collect()
    };
    row("all waived", count(Case::is_waived));
    row(
        "all failing, with extra",
        count(|case| !case.passes() && !case.is_waived()),
    );
    for kind in kinds {
        let cells = all.iter().map(|results| score(results, kind)).collect();
        row(kind, cells);
    }
    row(
        "all metadata of a note",
        all.iter().map(whole_notes).collect(),
    );

    let parts: [(&str, Part); 2] = [
        ("set", |case| Some(&case.vault)),
        ("feature", |case| case.feature.as_deref()),
    ];
    for (title, part) in parts {
        let cases = all.iter().flat_map(|results| &results.cases);
        let names: BTreeSet<&str> = cases.filter_map(part).collect();
        if names.is_empty() {
            continue;
        }
        row("", Vec::new());
        row(&format!("pages, metadata by {title}"), Vec::new());
        for name in names {
            let cell = |results: &Results| {
                let score = |start: &str| {
                    let cases = results.cases.iter().filter(|case| part(case) == Some(name));
                    counts(cases.filter(|case| case.kind.starts_with(start)))
                };
                format!("{}, {}", score("html"), score("metadata"))
            };
            row(name, all.iter().map(cell).collect());
        }
    }
}

/// How many are right, of those where Obsidian has something.
pub fn passing<'a>(cases: impl Iterator<Item = &'a Case>) -> String {
    let (mut passing, mut all) = (0, 0);
    for case in cases {
        match case.outcome {
            Outcome::Pass => passing += 1,
            Outcome::Fail(_) => {}
            Outcome::Empty | Outcome::Extra(_) => continue,
        }
        all += 1;
    }
    format!("{passing}/{all}")
}

/// The same, and how many of the others are waived and how many fail.
fn counts<'a>(cases: impl Iterator<Item = &'a Case> + Clone) -> String {
    let mut text = passing(cases.clone());
    let failing = cases.filter(|case| matches!(case.outcome, Outcome::Fail(_)));
    let (waived, failing): (Vec<_>, Vec<_>) = failing.partition(|case| case.is_waived());
    for (count, name) in [(waived.len(), "waived"), (failing.len(), "failing")] {
        if count > 0 {
            let _ = write!(text, " {count} {name}");
        }
    }
    text
}

/// Of the notes in which Obsidian finds any metadata, those with nothing wrong in it.
pub fn whole_notes(results: &Results) -> String {
    // Whether Obsidian has anything there, and whether all of it is right.
    let mut notes: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    let cases = results.cases.iter();
    for case in cases.filter(|case| case.kind.starts_with("metadata")) {
        let (counts, passes) = notes.entry(known::note(&case.id)).or_insert((false, true));
        *counts |= matches!(case.outcome, Outcome::Pass | Outcome::Fail(_));
        *passes &= case.passes();
    }
    let notes: Vec<_> = notes.values().filter(|(counts, _)| *counts).collect();
    let passing = notes.iter().filter(|(_, passes)| *passes).count();
    format!("{passing}/{}", notes.len())
}

fn score(results: &Results, kind: &str) -> String {
    let cases = results.cases.iter().filter(|case| case.kind == kind);
    let mut score = counts(cases);
    let empty = results.count(kind, |case| case.outcome == Outcome::Empty);
    let is_extra = |case: &Case| matches!(case.outcome, Outcome::Extra(_));
    let extra = results.count(kind, |case| is_extra(case) && !case.is_waived());
    let waived = results.count(kind, |case| is_extra(case) && case.is_waived());
    for (count, name) in [(empty, "empty"), (extra, "extra"), (waived, "waived extra")] {
        if count > 0 {
            let _ = write!(score, " {count} {name}");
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
            .filter(|case| case.kind.starts_with("html") == of_html && !case.is_waived())
        {
            if let Some(found) = case.outcome.difference() {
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

fn print_waived(text: &mut String, results: &Results) {
    let mut classes: BTreeMap<&str, Vec<(&Case, Option<&Difference>)>> = BTreeMap::new();
    for case in &results.cases {
        if let Some(Waived { class, other }) = &case.waived {
            let cases = classes.entry(class).or_default();
            cases.push((case, other.as_ref()));
        }
    }
    if classes.is_empty() {
        return;
    }
    let _ = writeln!(text, "\nWaivers of {}\n", results.candidate);
    for (class, cases) in classes {
        let waived = cases.iter().filter(|(_, other)| other.is_none()).count();
        let _ = writeln!(text, "{waived:>5}  {class}");
        for (case, other) in cases {
            if let Some(other) = other {
                let _ = writeln!(text, "         not {}", case.id);
                let _ = writeln!(
                    text,
                    "           what is decided differs in {}: {}",
                    other.feature, other.group
                );
                if !other.path.is_empty() {
                    let _ = writeln!(text, "           at       {}", shorten_path(&other.path));
                    let _ = writeln!(text, "           decided  {}", other.obsidian);
                }
                let _ = writeln!(
                    text,
                    "           {:<8} {}",
                    results.candidate, other.candidate
                );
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

/// What a candidate makes of a page, as it is and normalized.
fn our_page(
    renderer: &dyn Renderer,
    document: &Document,
    index: usize,
) -> anyhow::Result<(parts::Answer, Tree)> {
    let answer = parts::Answer::of(renderer, document, PAGES[index].1)?;
    let page = candidate_page(&answer, &mut Counts::default()).map_err(anyhow::Error::msg)?;
    Ok((answer, page))
}

/// The page that is to be there instead of that of Obsidian. By the same rules as one of a candidate.
fn waived_page(repository: &Path, case: &str) -> anyhow::Result<(String, Tree)> {
    let text = waived::page(repository, case)?;
    let page = html::parse_written(&text)
        .and_then(|page| normalize_html(page, Recorded::default(), &mut Counts::default()))
        .map_err(anyhow::Error::msg);
    let page = page.with_context(|| format!("the page of {case} in {}", waived::PAGES))?;
    Ok((text, page))
}

fn our_field(
    renderer: &dyn Renderer,
    document: &Document,
    field: &str,
) -> anyhow::Result<Option<Json>> {
    let ours = renderer.metadata(document)?.remove(field).flatten();
    if let Some(key) = ours.as_ref().and_then(Json::duplicate_key) {
        anyhow::bail!("{key} is there twice");
    }
    Ok(ours)
}

/// The note of a case, and its kind.
fn find<'v>(vaults: &'v [Vault], case: &str) -> anyhow::Result<(&'v Vault, &'v Document, String)> {
    let find = |vault: &Vault, document: &Document| {
        let kind = case.strip_prefix(&case_id(vault, document, ""))?;
        Some(kind.to_string())
    };
    vaults
        .iter()
        .flat_map(|vault| vault.documents.iter().map(move |it| (vault, it)))
        .find_map(|(vault, document)| Some((vault, document, find(vault, document)?)))
        .with_context(|| format!("there is no case {case}"))
}

/// Every difference in one case. If it has a waiver, then also from what is to be there instead.
pub fn diff(
    repository: &Path,
    vaults: &[Vault],
    candidate: &dyn Candidate,
    waivers: &[Waiver],
    case: &str,
) -> anyhow::Result<String> {
    let (vault, document, kind) = find(vaults, case)?;
    let renderer = candidate.open(vault);
    let ignored = &mut Counts::default();
    let has_waiver = |it: &Waiver| it.case == case && it.candidate == candidate.name();
    let is_waived = waivers.iter().any(has_waiver);
    let mut decided = None;
    let text = if let Some(index) = PAGES.iter().position(|(name, _)| *name == kind) {
        let page = document.pages[index]
            .as_ref()
            .map_err(|error| anyhow!("{error}"))?;
        let obsidian = obsidian_page(page, ignored).map_err(anyhow::Error::msg)?;
        let (answer, ours) = our_page(renderer.as_ref(), document, index)?;
        let differences = |text: &str, expected: &Tree, recorded| {
            if compare::html(expected, &ours).is_some() {
                return compare::html_diff(expected, &ours);
            }
            match in_the_app(&answer, text, recorded) {
                Some(Ok((expected, ours))) if compare::html(&expected, &ours).is_some() => {
                    format!("{MISPLACED}:\n{}", compare::html_diff(&expected, &ours))
                }
                Some(Err(error)) => format!("{error}\n"),
                _ => approved_page::kept(&notes(vault, document, &ours), &ours)
                    .map_or(String::new(), |found| {
                        format!("{}: {}\n", found.path, found.group)
                    }),
            }
        };
        if is_waived {
            let (text, expected) = waived_page(repository, case)?;
            decided = Some(differences(&text, &expected, Recorded::default()));
        }
        differences(&page.html, &obsidian, recorded(page))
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
        let ours = our_field(renderer.as_ref(), document, field)?;
        if is_waived {
            let expected = waived::field(repository, case)?;
            decided = Some(compare::metadata_diff(
                field,
                Some(&expected),
                ours.as_ref(),
            ));
        }
        compare::metadata_diff(field, theirs.as_ref(), ours.as_ref())
    };
    let mut text = side_by_side("Obsidian", candidate.name(), &text);
    if let Some(decided) = decided {
        text.push('\n');
        text.push_str(&side_by_side("What is decided", candidate.name(), &decided));
    }
    Ok(text)
}

fn side_by_side(expected: &str, candidate: &str, differences: &str) -> String {
    if differences.is_empty() {
        return format!("{expected}: no difference\n");
    }
    format!("- {expected}\n+ {candidate}\n\n{differences}")
}
