//! How long the candidates take, as ratios, because the machine is shared: each time is the best
//! of several runs, with the candidates taking turns.
//!
//! The second part repeats a piece of text, and doubles how often. A parser that needs more than
//! twice the time for twice the text, again and again, has a worst case that a note can trigger.

use crate::adapters::{self, Candidate};
use crate::score::{contained, notes};
use notesmith_parity::corpus::Vault;
use std::time::{Duration, Instant};

const ROUNDS: usize = 7;
/// Past this, doubling the text once more says nothing new.
const ENOUGH: Duration = Duration::from_millis(1500);

/// What is repeated, what comes before all of it and what comes after.
const PATTERNS: [(&str, &str, &str, &str); 22] = [
    ("open emphasis", "", "*a ", ""),
    ("open strong", "", "**a ", ""),
    ("open emphasis of both kinds", "", "*a _b ", ""),
    ("closed in the wrong order", "", "*a **a ", "b** b*"),
    ("underscores in words", "", "_a_b ", ""),
    ("nested emphasis", "", "*a **b ", ""),
    ("open brackets", "", "[", ""),
    ("open brackets and text", "", "[a", ""),
    ("nested brackets", "", "[a](b", ""),
    ("open images", "", "![[](", ""),
    ("open wikilinks", "", "[[a ", ""),
    ("open highlights", "", "==a ", ""),
    ("open math", "", "$a ", ""),
    ("open comments", "", "%a %%", ""),
    ("backticks of all lengths", "", "", "backticks"),
    ("open tags", "", "<a ", ""),
    ("open HTML comments", "", "a <!-- ", ""),
    ("nested quotes", "", "> ", "a"),
    ("nested lists", "", "- ", "a"),
    ("definitions", "", "[a]: b\n", ""),
    (
        "table rows without cells",
        "|a|a|a|a|\n|-|-|-|-|\n",
        "a\n",
        "",
    ),
    ("quote and list markers", "", "> - ", "\n"),
];

/// The same with what closes it repeated as often: what opens, and what closes.
const CLOSED: [(&str, &str, &str); 4] = [
    ("closed emphasis", "*a* ", ""),
    ("closed links", "[a](b) ", ""),
    ("nested emphasis, closed", "*a **b ", "c** d* "),
    ("nested links, closed", "[a ", "](b) "),
];

pub fn print(vaults: &[Vault]) {
    let candidates: Vec<Candidate> = adapters::all()
        .into_iter()
        .filter(|candidate| candidate.only_parse.is_some())
        .collect();
    print!("{:<34}", "");
    for candidate in &candidates {
        print!("  {:>16}", candidate.name);
    }
    println!("\ntime for the same text, 1.0 is the fastest");
    let is_large = |path: &str| path.starts_with("large-inputs");
    let small = notes(vaults).filter(|(_, document, _)| !is_large(&document.path));
    let small: Vec<&str> = small.map(|(_, _, text)| text).collect();
    row("all other notes", &candidates, &small);
    row(
        "all other notes, as one",
        &candidates,
        &[&small.join("\n\n").repeat(10)],
    );
    for (_, document, text) in notes(vaults).filter(|(_, document, _)| is_large(&document.path)) {
        let name = document
            .path
            .trim_start_matches("large-inputs/")
            .trim_end_matches(".md");
        row(name, &candidates, &[text]);
    }
    println!(
        "\ntext that is repeated: time for 1 KiB of the longest one / its growth when doubled"
    );
    for (name, before, piece, after) in PATTERNS {
        print!("{name:<34}");
        for candidate in &candidates {
            let text = |length: usize| match after {
                // Each run of backticks is one longer than the one before.
                "backticks" => {
                    let runs = (length as f64 * 2.0).sqrt() as usize;
                    (1..runs)
                        .map(|length| "e".to_string() + &"`".repeat(length))
                        .collect()
                }
                _ => format!("{before}{}{after}", piece.repeat(length / piece.len())),
            };
            print!("  {:>16}", growth(candidate, text));
        }
        println!();
    }
    for (name, open, close) in CLOSED {
        print!("{name:<34}");
        for candidate in &candidates {
            let text = |length: usize| {
                let count = length / (open.len() + close.len());
                format!("{}{}", open.repeat(count), close.repeat(count))
            };
            print!("  {:>16}", growth(candidate, text));
        }
        println!();
    }
}

fn time(candidate: &Candidate, texts: &[&str]) -> Option<Duration> {
    let parse = candidate.only_parse?;
    let start = Instant::now();
    contained(|| {
        texts.iter().for_each(|text| parse(text));
        Ok(())
    })
    .ok()?;
    Some(start.elapsed())
}

fn row(name: &str, candidates: &[Candidate], texts: &[&str]) {
    let mut best = vec![Some(Duration::MAX); candidates.len()];
    for _ in 0..ROUNDS {
        for (candidate, best) in candidates.iter().zip(&mut best) {
            *best = best.and_then(|best| Some(best.min(time(candidate, texts)?)));
        }
    }
    let fastest = best
        .iter()
        .flatten()
        .min()
        .copied()
        .unwrap_or_default()
        .as_secs_f64();
    print!("{name:<34}");
    for best in best {
        let cell = best.map(|best| format!("{:.1}", best.as_secs_f64() / fastest));
        print!("  {:>16}", cell.unwrap_or("panicked".into()));
    }
    println!();
}

fn growth(candidate: &Candidate, text: impl Fn(usize) -> String) -> String {
    let mut last = None;
    let mut growth = 0.0;
    for power in 10..18 {
        let text = text(1 << power);
        let Some(time) = (0..3).map(|_| time(candidate, &[&text])).min().flatten() else {
            return "panicked".into();
        };
        if let Some((_, last)) = last {
            growth = time.as_secs_f64() / Duration::as_secs_f64(&last);
        }
        last = Some((
            time.as_secs_f64() * 1e6 / (text.len() as f64 / 1024.0),
            time,
        ));
        if time > ENOUGH {
            break;
        }
    }
    let per_kilobyte = last.map(|(time, _)| time).unwrap_or_default();
    format!("{per_kilobyte:.0} µs / {growth:.1}")
}
