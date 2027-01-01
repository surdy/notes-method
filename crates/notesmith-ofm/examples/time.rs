//! Prints how long the hardest texts take, the slowest first. Not a test, because times differ from
//! machine to machine: `cargo run --release -p notesmith-ofm --example time [BYTES]`, by default 1 MiB.

#[path = "../tests/common/mod.rs"]
mod common;
#[path = "../tests/common/yaml.rs"]
mod yaml;

use notesmith_ofm::html::{Options, write_parts};
use notesmith_ofm::metadata::extract;
use notesmith_ofm::{NoFiles, Resolver, parse_counting};
use std::time::Instant;

/// Has a file for each link, so that a page has as much as it can for each embed.
struct AllFiles;

impl Resolver for AllFiles {
    fn file(&self, _note: &str, link: &str) -> Option<String> {
        Some(link.into())
    }

    fn address(&self, file: &str) -> Option<String> {
        Some(file.into())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = match std::env::args().nth(1) {
        Some(bytes) => bytes.parse()?,
        None => 1 << 20,
    };
    let mut rows = Vec::new();
    let yaml = yaml::all(bytes).into_iter();
    let yaml = yaml.map(|(name, _, yaml)| {
        let name: &str = format!("YAML: {name}").leak();
        (name, format!("---\n{yaml}\n---\n"))
    });
    for (name, text) in [common::all(bytes), common::deep(bytes), yaml.collect()].concat() {
        let mut best = [f64::MAX; 3];
        let mut per_byte = 0.0;
        for _ in 0..5 {
            let mut start = Instant::now();
            let mut lap = || {
                let time = start.elapsed().as_secs_f64() * 1000.0;
                start = Instant::now();
                time
            };
            let note = parse_counting(&text);
            let parse = lap();
            // If it takes too much, all that counts is how long it took to say so.
            let Ok((note, steps)) = note else {
                best = [best[0].min(parse), f64::NAN, f64::NAN];
                continue;
            };
            // A page can be refused for its length, which also takes time.
            let page = write_parts(&note, "a.md", &Options::default(), 1, &AllFiles);
            let write = lap();
            // So can its metadata, for links in links.
            let metadata = extract(&note, "a.md", &NoFiles);
            let times = [parse, write, lap()];
            drop((page, metadata));
            for (best, time) in best.iter_mut().zip(times) {
                *best = best.min(time);
            }
            per_byte = steps as f64 / text.len() as f64;
        }
        rows.push((name, best, per_byte));
    }
    rows.sort_by(|a, b| b.1[0].total_cmp(&a.1[0]));
    println!("milliseconds to parse, to write and for metadata, and steps for each byte");
    for (name, [parse, write, metadata], steps) in rows {
        println!("{parse:8.1} {write:8.1} {metadata:8.1} {steps:6.1}  {name}");
    }
    Ok(())
}
