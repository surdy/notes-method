use anyhow::{Context, bail, ensure};
use clap::{Args, Parser, Subcommand};
use notesmith_parity::candidates::{self, Candidate};
use notesmith_parity::corpus::{self, Vault};
use notesmith_parity::{guard, held_back, known, report, waived};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Compare Notesmith with saved captures of Obsidian. See crates/notesmith-parity/README.md.
#[derive(Parser)]
struct Cli {
    /// The repository to work on
    #[arg(long, global = true, default_value = ".")]
    root: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Score the candidates side by side and group their differences
    Report {
        /// How many cases to show for each group
        #[arg(long, default_value_t = 1)]
        examples: usize,
        /// Show every case
        #[arg(long)]
        all: bool,
        /// Only one vault or one feature, for example `commonmark` or `tables`
        #[arg(long, value_name = "NAME")]
        only: Option<String>,
        #[command(flatten)]
        chosen: Chosen,
    },
    /// Show every difference in one case, named as in the report
    Diff {
        case: String,
        #[command(flatten)]
        chosen: Chosen,
    },
    /// Fail if a case fails that is not a known failure, or a fixture is not what was captured
    Check,
    /// Score the cases that are kept outside the repository. Prints only numbers
    HeldBack,
    /// Print what differs in each note as lines of JSON, for tools/obsidian-fuzz
    Failures {
        #[arg(long)]
        candidate: String,
        /// Only the notes listed in this file, one `<vault>/<note>` on each line
        #[arg(long)]
        notes: Option<PathBuf>,
        /// Also give every note the cases that this repository gives its notes, so that what is
        /// said about one does not depend on the others
        #[arg(long, value_name = "REPOSITORY")]
        like: Option<PathBuf>,
    },
    /// Print the hash of this program, which tells tools/obsidian-fuzz whether it is another one
    Fingerprint,
    /// List all cases, one `<pass|fail> <candidate> <case>` per line
    Cases,
    /// Fail if a case has another verdict than before and acknowledged.txt does not say why
    Changes {
        /// The repository as it was before
        #[arg(long)]
        base_root: PathBuf,
        /// What `cases` printed there
        #[arg(long)]
        before: PathBuf,
        /// What `cases` prints now
        #[arg(long)]
        after: PathBuf,
        /// The parser has not changed, so a failing case that passes now needs a reason, too
        #[arg(long)]
        same_parser: bool,
    },
    /// Take the cases that pass now off the lists of known failures
    Promote,
    /// Add the cases that fail to the lists of known failures, and drop those that are gone
    Accept,
    /// Fail if the parser and what judges it both changed since BASE
    Guard {
        #[arg(long)]
        base: String,
        #[arg(long, default_value = "HEAD")]
        head: String,
    },
}

#[derive(Args)]
struct Chosen {
    /// Only this candidate; can be repeated
    #[arg(long)]
    candidate: Vec<String>,
}

impl Chosen {
    fn candidates(&self) -> anyhow::Result<Vec<Box<dyn Candidate>>> {
        let mut all = candidates::all();
        for name in &self.candidate {
            if !all.iter().any(|candidate| candidate.name() == name) {
                bail!("there is no candidate {name}");
            }
        }
        if !self.candidate.is_empty() {
            all.retain(|candidate| self.candidate.iter().any(|name| name == candidate.name()));
        }
        Ok(all)
    }
}

fn main() -> anyhow::Result<ExitCode> {
    let Cli { root, command } = Cli::parse();
    if let Command::Guard { base, head } = &command {
        return check_change(&root, base, head);
    }
    if let Command::Changes {
        base_root,
        before,
        after,
        same_parser,
    } = &command
    {
        let acknowledged = known::acknowledged(
            &read(&base_root.join(known::ACKNOWLEDGED))?,
            &read(&root.join(known::ACKNOWLEDGED))?,
        )?;
        let changes = known::changes(
            &known::verdicts(&read(before)?)?,
            &known::verdicts(&read(after)?)?,
        );
        return Ok(check_verdicts(&changes, &acknowledged, *same_parser));
    }
    if let Command::Fingerprint = &command {
        let program = std::env::current_exe().context("this program")?;
        let program = std::fs::read(&program).with_context(|| program.display().to_string())?;
        println!("{:x}", Sha256::digest(program));
        return Ok(ExitCode::SUCCESS);
    }
    if let Command::HeldBack = &command {
        return score_held_back(&root);
    }
    let vaults = corpus::load(&root)?;
    match command {
        Command::Guard { .. }
        | Command::Changes { .. }
        | Command::HeldBack
        | Command::Fingerprint => {}
        Command::Report {
            examples,
            all,
            only,
            chosen,
        } => {
            let waivers = waived::read(&root)?;
            let mut results = Vec::new();
            for candidate in chosen.candidates()? {
                let mut all = report::run(&vaults, candidate.as_ref());
                all.waive(&root, &vaults, candidate.as_ref(), &waivers)?;
                results.push(all);
            }
            if let Some(name) = only {
                for results in &mut results {
                    results.only(&name);
                    ensure!(
                        !results.cases.is_empty(),
                        "there is no vault and no feature {name}"
                    );
                }
            }
            print_vaults(&vaults);
            print!(
                "{}",
                report::print(&results, if all { usize::MAX } else { examples })
            );
        }
        Command::Diff { case, chosen } => {
            let waivers = waived::read(&root)?;
            for candidate in chosen.candidates()? {
                let diff = report::diff(&root, &vaults, candidate.as_ref(), &waivers, &case)?;
                print!("{diff}");
            }
        }
        Command::Failures {
            candidate,
            notes,
            like,
        } => {
            let mut used = report::used(&vaults);
            if let Some(like) = like {
                used.extend(report::used(&corpus::load(&like)?));
            }
            let only = notes.map(|path| read(&path)).transpose()?;
            let chosen = Chosen {
                candidate: vec![candidate],
            };
            print_failures(
                &vaults,
                chosen.candidates()?[0].as_ref(),
                &used,
                only.as_deref(),
            )?;
        }
        Command::Check => return check(&root, &vaults),
        Command::Cases => {
            for candidate in candidates::all() {
                let results = report::run(&vaults, candidate.as_ref());
                for case in known::cases(&results) {
                    println!("{case}");
                }
            }
        }
        Command::Promote | Command::Accept => {
            let accept = matches!(command, Command::Accept);
            if accept {
                print_helpers(&vaults);
            }
            for candidate in candidates::all() {
                let path = known::path(&root, candidate.name());
                let mut known = if accept && !path.exists() {
                    Default::default()
                } else {
                    known::read(&path)?
                };
                let verdict = known::judge(&report::run(&vaults, candidate.as_ref()), &known);
                let (name, before) = (candidate.name(), known.len());
                if accept {
                    known.extend(verdict.regressed);
                    known.retain(|case| !verdict.stale.contains(case));
                } else {
                    known.retain(|case| !verdict.promotable.contains(case));
                }
                known::write(&path, &known)?;
                println!(
                    "{name}: {before} known failures before, {} now",
                    known.len()
                );
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn score_held_back(root: &Path) -> anyhow::Result<ExitCode> {
    let vaults = held_back::load(root, &held_back::folder(|name| std::env::var_os(name))?)?;
    // A panic is counted as a failure, but its message may quote the note.
    std::panic::set_hook(Box::new(|_| {}));
    for candidate in candidates::all() {
        let results = report::run(&vaults, candidate.as_ref());
        println!("{}", candidate.name());
        print!("{}", held_back::score(&vaults, &results));
    }
    Ok(ExitCode::SUCCESS)
}

/// Two lines for each note: that it is begun, and what differs. So whoever reads them knows
/// which note it was if this ends or never does.
fn print_failures(
    vaults: &[Vault],
    candidate: &dyn Candidate,
    used: &BTreeSet<String>,
    only: Option<&str>,
) -> anyhow::Result<()> {
    let only: Option<BTreeSet<&str>> = only.map(|text| text.lines().collect());
    let mut out = std::io::stdout().lock();
    for vault in vaults {
        let single = report::Single::new(vault, candidate, used);
        for document in vault.documents.iter().filter(|note| vault.is_case(note)) {
            let note = format!("{}/{}", vault.name, document.path);
            if only.as_ref().is_some_and(|only| !only.contains(&*note)) {
                continue;
            }
            writeln!(out, "{}", json!({ "begin": note }))?;
            let failures: Vec<_> = single
                .cases(document)
                .iter()
                .filter(|case| !case.passes())
                .map(|case| {
                    let (left, approved) = single.without_approved(document, case);
                    let mut said = json!({ "kind": case.kind, "approved": approved });
                    if let Some(found) = left {
                        said["feature"] = found.feature.into();
                        said["group"] = found.group.into();
                        said["path"] = found.path.into();
                        said["obsidian"] = found.obsidian.into();
                        said["candidate"] = found.candidate.into();
                    }
                    said
                })
                .collect();
            writeln!(out, "{}", json!({ "note": note, "failures": failures }))?;
        }
    }
    Ok(())
}

fn print_vaults(vaults: &[Vault]) {
    for vault in vaults {
        println!("{}: {} notes", vault.name, vault.documents.len());
        for (path, reason) in &vault.rejected {
            println!("  not compared, no capture: {path} ({reason})");
        }
        for line in &vault.drift {
            println!("  OUT OF DATE: {line}");
        }
    }
    println!();
}

fn print_runs(root: &Path, vaults: &[Vault]) -> anyhow::Result<()> {
    for vault in vaults {
        let name = &vault.name;
        match &corpus::runs(root, vault)?[..] {
            [notes] => println!("{name}: all {notes} notes captured in one run"),
            runs => {
                let counts = runs.iter().enumerate();
                let counts: Vec<_> = counts
                    .map(|(run, notes)| format!("{notes} from run {run}"))
                    .collect();
                println!("{name}: NOT one full capture, notes: {}", counts.join(", "));
            }
        }
    }
    println!();
    Ok(())
}

fn print_helpers(vaults: &[Vault]) {
    for vault in vaults {
        for path in vault.helpers() {
            println!(
                "{}/{path} is no case but there for others to link to, because it has the name of its folder",
                vault.name
            );
        }
    }
}

/// Prints what is wrong, and remembers that something was.
#[derive(Default)]
struct Failures(bool);

impl Failures {
    fn add<'a>(&mut self, title: &str, lines: impl IntoIterator<Item = &'a String>) {
        let lines: Vec<_> = lines.into_iter().map(String::as_str).collect();
        if !lines.is_empty() {
            self.0 = true;
            println!("FAILED: {title}\n  {}\n", lines.join("\n  "));
        }
    }

    fn exit_code(&self) -> ExitCode {
        if self.0 {
            return ExitCode::FAILURE;
        }
        println!("nothing to complain about");
        ExitCode::SUCCESS
    }
}

fn check(root: &Path, vaults: &[Vault]) -> anyhow::Result<ExitCode> {
    print_runs(root, vaults)?;
    print_helpers(vaults);
    let mut failures = Failures::default();
    for vault in vaults {
        let title = format!(
            "{}: the notes or the capture are not what they were when Obsidian saw them; run tools/obsidian-parity/refresh.sh",
            vault.name
        );
        failures.add(&title, &vault.drift);
    }
    let waivers = waived::read(root)?;
    let candidates = candidates::all();
    let names: Vec<_> = candidates.iter().map(|it| it.name()).collect();
    failures.add(
        &format!("{}: there is no such candidate", waived::WAIVED),
        &waived::of_nobody(&waivers, &names),
    );
    failures.add(
        &format!("{} and {} do not fit", waived::WAIVED, waived::PAGES),
        &waived::unmatched(root, &waivers)?,
    );
    for candidate in candidates {
        let name = candidate.name();
        let results = report::run(vaults, candidate.as_ref());
        let known = known::read(&known::path(root, name))?;
        failures.add(
            &format!(
                "{name}: these waivers are wrong; change {} before the parser",
                waived::WAIVED
            ),
            &waived::mistakes(&waivers, &results, &known),
        );
        let verdict = known::judge(&results, &known);
        failures.add(
            &format!("{name}: these fail and are not known failures"),
            &verdict.regressed,
        );
        failures.add(
            &format!("{name}: these known failures are not cases; run `accept`"),
            &verdict.stale,
        );
        let promotable = verdict.promotable.len();
        if promotable > 0 {
            let message = format!(
                "{name}: {promotable} known failures pass now. Run `cargo run -p notesmith-parity -- promote` \
                 in a change of its own"
            );
            println!("{message}\n  {}\n", verdict.promotable.join("\n  "));
            if std::env::var_os("GITHUB_ACTIONS").is_some() {
                println!("::warning title=Obsidian parity::{message}");
            }
        }
    }
    Ok(failures.exit_code())
}

fn check_verdicts(
    changes: &known::Changes,
    acknowledged: &BTreeSet<String>,
    same_parser: bool,
) -> ExitCode {
    let mut failures = Failures::default();
    let file = known::ACKNOWLEDGED;
    let how =
        format!("If that is right, add them to the end of {file} below a comment that says why");
    let open = changes.unexplained(acknowledged, same_parser);
    failures.add(
        &format!("these passed before this change, and now fail or are gone. {how}"),
        &open.lost,
    );
    failures.add(
        &format!(
            "these failed before this change and pass now, though the parser is the same. {how}"
        ),
        &open.won,
    );
    let pointless = changes.pointless(acknowledged);
    failures.add(
        &format!("this change adds these to {file}, but does nothing to them"),
        &pointless,
    );
    let explained: Vec<_> = acknowledged.difference(&pointless).cloned().collect();
    if !explained.is_empty() {
        println!("Acknowledged in {file}:\n  {}\n", explained.join("\n  "));
    }
    failures.exit_code()
}

fn read(path: &Path) -> anyhow::Result<String> {
    std::fs::read_to_string(path).with_context(|| path.display().to_string())
}

fn check_change(root: &Path, base: &str, head: &str) -> anyhow::Result<ExitCode> {
    let touched = guard::touched(root, base, head)?;
    for (side, paths) in [("parser", &touched.parser), ("judge", &touched.judge)] {
        for line in guard::by_folder(paths, &touched.added) {
            println!("{side}: {line}");
        }
    }
    if let Some(why) = touched.exception {
        println!("both sides are allowed: {why}");
    }
    if touched.allowed() {
        return Ok(ExitCode::SUCCESS);
    }
    println!(
        "\nFAILED: this changes the parser and also the captures, rules or known failures that judge it.\n\
         Split it. See crates/notesmith-parity/README.md"
    );
    Ok(ExitCode::FAILURE)
}
