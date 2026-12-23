use anyhow::{Context, bail};
use clap::{Args, Parser, Subcommand};
use notesmith_parity::candidates::{self, Candidate};
use notesmith_parity::corpus::{self, Vault};
use notesmith_parity::{guard, known, report};
use std::collections::BTreeSet;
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
    Check {
        /// Also fail if one of the cases in this file, from `passing`, does not pass
        #[arg(long)]
        must_pass: Option<PathBuf>,
        /// demoted.txt as it was then. What has been added to it since may fail
        #[arg(long, requires = "must_pass")]
        demoted_before: Option<PathBuf>,
    },
    /// List the cases that pass, one `<candidate> <case>` per line
    Passing,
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
    let vaults = corpus::load(&root)?;
    match command {
        Command::Guard { .. } => {}
        Command::Report {
            examples,
            all,
            chosen,
        } => {
            let results: Vec<_> = chosen
                .candidates()?
                .iter()
                .map(|candidate| report::run(&vaults, candidate.as_ref()))
                .collect();
            print_vaults(&vaults);
            print!(
                "{}",
                report::print(&results, if all { usize::MAX } else { examples })
            );
        }
        Command::Diff { case, chosen } => {
            for candidate in chosen.candidates()? {
                print!("{}", report::diff(&vaults, candidate.as_ref(), &case)?);
            }
        }
        Command::Check {
            must_pass,
            demoted_before,
        } => {
            let before = match must_pass {
                Some(path) => known::passed(&read(&path)?)?,
                None => BTreeSet::new(),
            };
            let acknowledged = match demoted_before {
                Some(path) => {
                    let demoted = root.join(known::DEMOTED);
                    let now = if demoted.exists() {
                        read(&demoted)?
                    } else {
                        String::new()
                    };
                    known::acknowledged(&read(&path)?, &now)?
                }
                None => BTreeSet::new(),
            };
            return check(&root, &vaults, &before, &acknowledged);
        }
        Command::Passing => {
            for candidate in candidates::all() {
                let results = report::run(&vaults, candidate.as_ref());
                for case in known::passing(&results) {
                    println!("{case}");
                }
            }
        }
        Command::Promote | Command::Accept => {
            let accept = matches!(command, Command::Accept);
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

fn check(
    root: &Path,
    vaults: &[Vault],
    before: &BTreeSet<String>,
    acknowledged: &BTreeSet<String>,
) -> anyhow::Result<ExitCode> {
    let mut ok = true;
    let mut fail = |title: &str, lines: &[String]| {
        if !lines.is_empty() {
            ok = false;
            println!("FAILED: {title}\n  {}\n", lines.join("\n  "));
        }
    };
    for vault in vaults {
        let title = format!(
            "{}: the notes or the capture are not what they were when Obsidian saw them; run tools/obsidian-parity/refresh.sh",
            vault.name
        );
        fail(&title, &vault.drift);
    }
    let mut all = Vec::new();
    for candidate in candidates::all() {
        let name = candidate.name();
        let results = report::run(vaults, candidate.as_ref());
        let verdict = known::judge(&results, &known::read(&known::path(root, name))?);
        fail(
            &format!("{name}: these fail and are not known failures"),
            &verdict.regressed,
        );
        fail(
            &format!("{name}: these known failures are not cases; run `accept`"),
            &verdict.stale,
        );
        all.push(results);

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
    let lost = known::demoted(&all, before, &BTreeSet::new());
    let (given_up, lost): (Vec<_>, Vec<_>) = lost
        .into_iter()
        .partition(|line| acknowledged.contains(line));
    fail(
        &format!(
            "these passed before this change, and now fail or are gone. If that is right, add \
             them to the end of {} below a comment that says why",
            known::DEMOTED
        ),
        &lost,
    );
    if !given_up.is_empty() {
        println!(
            "Given up by this change, as {} says:\n  {}\n",
            known::DEMOTED,
            given_up.join("\n  ")
        );
    }
    if ok {
        println!("no case regressed");
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn read(path: &Path) -> anyhow::Result<String> {
    std::fs::read_to_string(path).with_context(|| path.display().to_string())
}

fn check_change(root: &Path, base: &str, head: &str) -> anyhow::Result<ExitCode> {
    let touched = guard::touched(root, base, head, &candidates::crates())?;
    for (side, paths) in [("parser", &touched.parser), ("judge", &touched.judge)] {
        for path in paths {
            println!("{side}: {path}");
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
