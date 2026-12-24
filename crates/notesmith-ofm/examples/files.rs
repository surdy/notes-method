//! Prints how long it takes to find files in vaults that are hard for it. Not a test, because times
//! differ from machine to machine: `cargo run --release -p notesmith-ofm --example files [FILES]`, by
//! default 50,000.

use notesmith_ofm::metadata::extract;
use notesmith_ofm::{Files, Resolver, parse};
use std::hint::black_box;
use std::time::Instant;

type Path = fn(usize) -> String;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let count = match std::env::args().nth(1) {
        Some(count) => count.parse()?,
        None => 50_000,
    };
    let vaults: [(&str, Path); 3] = [
        ("different names", |it| {
            format!("notes/{}/{it}.md", it % 1000)
        }),
        ("one name", |it| format!("notes/{it}/index.md")),
        ("one name, two folders", |it| match it % 2 {
            0 => format!("a/{it:07}/c/index.md"),
            _ => format!("b/{it:07}/dd/index.md"),
        }),
    ];
    // The third is nowhere, and the last is far from the note.
    let links = ["index", "7/index", "x/index", "dd/index"];
    println!("{count} files: to make it, and the longest and the mean time of a link");
    for (name, path) in vaults {
        let paths: Vec<_> = (0..count).map(path).collect();
        let start = Instant::now();
        let files = Files::new(paths.iter().map(String::as_str));
        let made = start.elapsed().as_secs_f64() * 1e3;
        let mut times = Vec::new();
        for link in links {
            let start = Instant::now();
            for _ in 0..1_000 {
                black_box(files.file("a/0000002/a.md", black_box(link)));
            }
            times.push(start.elapsed().as_secs_f64() * 1e6 / 1_000.0);
        }
        let longest = times.iter().copied().fold(0.0, f64::max);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        println!("{made:8.1} ms {longest:8.2} µs {mean:8.2} µs  {name}");
        // Each is asked for, because they differ. Most are nowhere, so they are looked for twice.
        let text: String = (0..20_000)
            .map(|it| format!("[[{it:x}/dd/index]]\n"))
            .collect();
        let note = parse(&text)?;
        let start = Instant::now();
        black_box(extract(&note, "a/0000002/a.md", &files)?);
        let time = start.elapsed().as_secs_f64() * 1e3;
        println!(
            "{time:8.1} ms for a note of {} KiB with 20,000 links",
            text.len() >> 10
        );
    }
    Ok(())
}
