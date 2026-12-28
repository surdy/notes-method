//! How long pages with embedded notes take, with the worst vaults that were found, and with many files.
//!
//! `cargo run --release -p notesmith-ofm --example vault`

use notesmith_ofm::html::{Options, write, write_parts};
use notesmith_ofm::{Files, Resolver, parse};
use std::borrow::Cow;
use std::collections::HashMap;
use std::error::Error;
use std::time::Instant;

/// All paths, and the texts of some of them.
struct Vault {
    files: Files,
    texts: HashMap<String, String>,
}

impl Vault {
    fn new(notes: Vec<(&str, String)>, others: &[String]) -> Self {
        let paths = notes.iter().map(|(path, _)| *path);
        let paths = paths.chain(others.iter().map(String::as_str));
        Self {
            files: Files::new(paths),
            texts: notes
                .into_iter()
                .map(|(path, text)| (path.to_string(), text))
                .collect(),
        }
    }
}

impl Resolver for Vault {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.files.file(note, link)
    }

    fn address(&self, file: &str) -> Option<String> {
        Some(file.to_string())
    }

    fn text(&self, file: &str, most: usize) -> Option<Cow<'_, str>> {
        let text = self.texts.get(file).map(String::as_str);
        // Whatever has none is short.
        let text = text.unwrap_or("A short note.\n");
        (text.len() <= most).then_some(Cow::Borrowed(text))
    }
}

fn report(name: &str, note: &str, vault: &Vault) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let page = write(&parse(note)?, "a.md", &Options::default(), vault);
    let time = start.elapsed().as_secs_f64() * 1000.0;
    let (length, notes, cards) = page.map_or((0, 0, 0), |page| {
        let notes = page.matches("markdown-embed-content").count();
        let cards = page.matches("mod-generic").count();
        (page.len(), notes, cards)
    });
    let mib = |length: usize| length as f64 / f64::from(1 << 20);
    let start = Instant::now();
    let page = write_parts(&parse(note)?, "a.md", &Options::default(), 1, vault);
    let time_of_parts = start.elapsed().as_secs_f64() * 1000.0;
    let parts = page.map_or(Vec::new(), |page| page.parts);
    let of_parts = parts.iter().map(|it| it.frame.len() + it.html.len()).sum();
    println!(
        "{time:9.1} ms {:7.1} MiB {notes:8} {cards:8} | {time_of_parts:9.1} ms {:7.1} MiB {:8}  {name}",
        mib(length),
        mib(of_parts),
        parts.len()
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("time, length of the page, embedded notes, cards | in parts: time, length, how many");
    let embeds = |count: usize| "![[b]]\n".repeat(count);
    let mib = |text: &str| text.repeat((1 << 20) / text.len());
    let big = [
        ("a large note of text", mib("Some words of a note. ")),
        ("a large note of short lines", mib("a\n\n")),
        ("a large note of links", mib("[[a]] ")),
        ("a large note of emphasis", mib("*a* ")),
        ("a large note of HTML", mib("<b>a</b> ")),
        ("a large note of HTML that never ends", mib("<b><p>a\n\n")),
        ("a large note of deep HTML", {
            format!("{}{}", "<i title=a>".repeat(390), mib("<b></b>"))
        }),
        ("a large note of code", mib("```\n```\n")),
        ("a large note of lazy lines", {
            format!("{}a\n{}", "> ".repeat(100), mib("a\n"))
        }),
    ];
    for (name, text) in big {
        let vault = Vault::new(vec![("a.md", String::new()), ("b.md", text)], &[]);
        report(&format!("{name}, once"), &embeds(1), &vault)?;
        report(&format!("{name}, 100,000 times"), &embeds(100_000), &vault)?;
    }
    let headings: String = (0..50_000)
        .map(|it| format!("# {it}\n\na ^b{it}\n\n"))
        .collect();
    let vault = Vault::new(vec![("a.md", String::new()), ("b.md", headings)], &[]);
    let of_each = |mark: &str| -> String {
        (0..50_000)
            .map(|it| format!("![[b#{mark}{it}]]\n"))
            .collect()
    };
    report("each section of a note of 50,000", &of_each(""), &vault)?;
    report("each block of a note of 50,000", &of_each("^b"), &vault)?;
    // The most parts, each as short as it can be.
    let vault = Vault::new(
        vec![
            ("a.md", String::new()),
            ("b.md", String::new()),
            ("c.zip", String::new()),
        ],
        &[],
    );
    report(
        "empty notes, 180,000 times",
        &"![[b]]".repeat(180_000),
        &vault,
    )?;
    report(
        "cards, 100,000 times",
        &"![[c.zip]]".repeat(100_000),
        &vault,
    )?;
    for count in [10, 100, 1000, 100_000] {
        let vault = Vault::new(vec![("a.md", String::new()), ("b.md", embeds(count))], &[]);
        let name = format!("a note that embeds itself {count} times");
        report(&name, "![[b]]", &vault)?;
        report(&format!("{name}, {count} times"), &embeds(count), &vault)?;
        report(
            &format!("a page that embeds itself {count} times"),
            &"![[a]]\n".repeat(count),
            &vault,
        )?;
    }
    for count in [1_000, 500_000] {
        let paths = |name: &dyn Fn(usize) -> String| (0..count).map(name).collect::<Vec<_>>();
        let vaults = [
            (
                "of other names",
                paths(&|it| format!("folder {}/note {it}.md", it % 1000)),
            ),
            (
                "of the same name",
                paths(&|it| format!("folder {it}/note.md")),
            ),
            (
                "deep, of the same name",
                paths(&|it| format!("{}{it}/note.md", "folder/".repeat(20))),
            ),
        ];
        for (name, paths) in vaults {
            let start = Instant::now();
            let vault = Vault::new(vec![("a.md", String::new())], &paths);
            let made = start.elapsed().as_secs_f64() * 1000.0;
            println!("{made:9.1} ms to make a vault with {count} files, {name}");
            let note = |link: &dyn Fn(usize) -> String| -> String {
                (0..100_000)
                    .map(|it| format!("![[{}]]\n", link(it)))
                    .collect()
            };
            let of = format!("100,000 embeds, {count} files {name}");
            report(&of, &note(&|it| format!("note {}", it % count)), &vault)?;
            report(
                &format!("{of}, one of them"),
                &note(&|_| "note".into()),
                &vault,
            )?;
            report(
                &format!("{of}, with a folder"),
                &note(&|it| format!("folder {it}/note")),
                &vault,
            )?;
            report(
                &format!("{of}, not there"),
                &note(&|it| format!("x{it}.png")),
                &vault,
            )?;
        }
    }
    Ok(())
}
