//! What a hostile or unlucky note does to a parser, other than taking long.

use crate::adapters::{self, Candidate};
use crate::score::contained;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Nesting, closed again if there is something to close.
const NESTS: [(&str, &str, &str); 5] = [
    ("quotes", "> ", ""),
    ("lists", "- ", ""),
    ("emphasis", "*a **b ", "c** d* "),
    ("links", "[a ", "](b) "),
    ("open brackets", "[", ""),
];
const DEPTHS: [usize; 3] = [1_000, 10_000, 100_000];
/// What the main thread of a program usually gets on Linux.
const STACK: usize = 8 << 20;
const PATIENCE: Duration = Duration::from_secs(20);

fn timed() -> impl Iterator<Item = Candidate> {
    adapters::all()
        .into_iter()
        .filter(|candidate| candidate.only_parse.is_some())
}

/// A stack overflow ends the process, so each try gets one.
pub fn nesting() -> anyhow::Result<()> {
    let program = std::env::current_exe()?;
    print!("{:<24}", "with a stack of 8 MiB");
    timed().for_each(|candidate| print!("  {:>16}", candidate.name));
    println!();
    for (index, (name, ..)) in NESTS.iter().enumerate() {
        for depth in DEPTHS {
            print!("{:<24}", format!("{depth} {name}"));
            for candidate in timed() {
                let mut child = Command::new(&program)
                    .args([
                        "nest",
                        candidate.name,
                        &index.to_string(),
                        &depth.to_string(),
                    ])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                let start = Instant::now();
                let result = loop {
                    match child.try_wait()? {
                        Some(status) if status.success() => break "fine",
                        Some(status) if status.code().is_some() => break "panicked",
                        Some(_) => break "ABORTED",
                        None if start.elapsed() > PATIENCE => {
                            child.kill()?;
                            child.wait()?;
                            break "over 20 s";
                        }
                        None => std::thread::sleep(Duration::from_millis(5)),
                    }
                };
                print!("  {result:>16}");
            }
            println!();
        }
    }
    Ok(())
}

/// One of the tries above.
pub fn nest(arguments: &[String]) -> anyhow::Result<()> {
    let [name, index, depth] = arguments else {
        anyhow::bail!("used by `nesting`")
    };
    let (_, open, close) = NESTS[index.parse::<usize>()?];
    let depth = depth.parse()?;
    let text = format!("{}a{}\n", open.repeat(depth), close.repeat(depth));
    let parse = timed()
        .find(|candidate| candidate.name == name)
        .and_then(|it| it.only_parse);
    let parse = parse.ok_or_else(|| anyhow::anyhow!("no such candidate"))?;
    let run = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || parse(&text))?;
    run.join().map_err(|_| anyhow::anyhow!("panicked"))
}

const PIECES: [&str; 44] = [
    "a", "b ", " ", "  ", "    ", "\t", "\n", "\n\n", "\r\n", "*", "**", "_", "__", "~~", "==",
    "`", "```\n", "[", "]", "(", ")", "[^", "[[", "]]", "![", "](", "]: ", "<", ">", "> ", "- ",
    "+ ", "1. ", "[ ] ", "# ", "---\n", "===\n", "|", "| - |\n", "$", "$$\n", "%%", "\\",
    "é\u{a0}",
];

/// How many of many random notes each candidate panics on.
pub fn random() {
    const NOTES: usize = 40_000;
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let candidates: Vec<_> = timed().collect();
    let mut panics: Vec<Vec<String>> = vec![Vec::new(); candidates.len()];
    for _ in 0..NOTES {
        let length = 1 + next(40);
        let text: String = (0..length).map(|_| PIECES[next(PIECES.len())]).collect();
        for (candidate, panics) in candidates.iter().zip(&mut panics) {
            let Some(parse) = candidate.only_parse else {
                continue;
            };
            let parse = || {
                parse(&text);
                Ok(())
            };
            if contained(parse).is_err() {
                panics.push(text.clone());
            }
        }
    }
    for (candidate, panics) in candidates.iter().zip(panics) {
        println!(
            "{}: panicked on {} of {NOTES}",
            candidate.name,
            panics.len()
        );
        panics
            .iter()
            .min_by_key(|text| text.len())
            .into_iter()
            .for_each(|text| println!("  {text:?}"));
    }
}
