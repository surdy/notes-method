//! Looks for texts that take longer than they should: random short ones of all marks, repeated many times.
//!
//! ```text
//! cargo run --release -p notesmith-ofm --example slow [COUNT [SEED]]
//! ```
//!
//! It prints those with the most bytes looked at and the most time, in nanoseconds for each byte, at 128 KiB.
//! It fails if one takes more for each byte there than at 8 KiB, by far. That is how a rule shows that reads the
//! same text again and again. It also fails if a note is refused in which no block can be in another one.
//! Then it does the same with random YAML, most of which is malformed.
//! `tests/robust.rs` does the same with fewer texts, and without the time.

#[path = "../tests/common/slow.rs"]
mod slow;

use notesmith_ofm::html::{Options, write};
use notesmith_ofm::metadata::{NoProperties, count_for_yaml, extract};
use notesmith_ofm::{NoFiles, parse, parse_counting};
use std::hint::black_box;
use std::time::Instant;

const SMALL: usize = 1 << 13;
const LARGE: usize = 1 << 17;
/// How much more is still no sign. What grows by the square takes 16 times as much.
const MOST_GROWTH: f64 = 3.0;

struct Found {
    text: slow::Text,
    /// Bytes looked at, for each byte. None, if the note was refused.
    steps: Option<f64>,
    growth: f64,
    /// For parsing, the page and the metadata.
    times: [f64; 3],
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let mut number = |default| arguments.next().map_or(default, |it| it.parse().unwrap());
    let (count, seed) = (number(3_000), number(1));
    let mut all: Vec<_> = slow::texts(seed)
        .take(count as usize)
        .map(measure)
        .collect();
    let mut print = |name, key: fn(&Found) -> f64| {
        all.sort_by(|a, b| key(b).total_cmp(&key(a)));
        println!("the most {name}");
        for found in all.iter().take(5) {
            println!("{:8.1} {:?}", key(found), found.text);
        }
    };
    print("time to parse", |it| it.times[0]);
    print("time for the page", |it| it.times[1]);
    print("time for the metadata", |it| it.times[2]);
    print("bytes looked at", |it| it.steps.unwrap_or(0.0));
    print("bytes more than for a small note", |it| it.growth);
    let is_refused = |it: &&Found| it.steps.is_none();
    println!("{} are refused", all.iter().filter(is_refused).count());
    let is_wrong =
        |it: &&Found| it.growth > MOST_GROWTH || (it.steps.is_none() && !it.text.has_containers());
    let mut wrong: Vec<_> = all.iter().filter(is_wrong).map(|it| &it.text).collect();
    let mut yaml: Vec<_> = slow::yaml(seed)
        .take(count as usize)
        .map(measure_yaml)
        .collect();
    let mut print = |name, key: fn(&Yaml) -> f64| {
        yaml.sort_by(|a, b| key(b).total_cmp(&key(a)));
        println!("YAML, the most {name}");
        for found in yaml.iter().take(5) {
            println!("{:8.1} {:?}", key(found), found.text);
        }
    };
    print("time", |it| it.time);
    print("bytes looked at", |it| it.steps);
    print("bytes more than for a short one", |it| it.growth);
    let has = |reason| yaml.iter().filter(|it| it.reason == reason).count();
    println!(
        "{} have properties, {} are malformed, {} too large",
        has(None),
        has(Some(NoProperties::Malformed)),
        has(Some(NoProperties::TooLarge))
    );
    let is_wrong = |it: &&Yaml| it.growth > MOST_GROWTH;
    wrong.extend(yaml.iter().filter(is_wrong).map(|it| &it.text));
    assert!(wrong.is_empty(), "take too long: {wrong:#?}");
}

struct Yaml {
    text: slow::Text,
    reason: Option<NoProperties>,
    steps: f64,
    growth: f64,
    time: f64,
}

fn measure_yaml(text: slow::Text) -> Yaml {
    let per_byte = |yaml: &str| {
        let (_, steps) = count_for_yaml(yaml).ok()?;
        Some(steps as f64 / yaml.len() as f64)
    };
    let (steps, growth) = text.growth([SMALL, LARGE], per_byte);
    let yaml = text.of_length(LARGE);
    let mut time = f64::MAX;
    let mut reason = None;
    for _ in 0..2 {
        let start = Instant::now();
        reason = black_box(count_for_yaml(&yaml)).unwrap().0;
        time = time.min(start.elapsed().as_nanos() as f64 / yaml.len() as f64);
    }
    Yaml {
        text,
        reason,
        steps: steps.unwrap_or(0.0),
        growth,
        time,
    }
}

fn measure(text: slow::Text) -> Found {
    let per_byte = |source: &str| {
        let steps = parse_counting(source).ok()?.1;
        Some(steps as f64 / source.len() as f64)
    };
    let (steps, growth) = text.growth([SMALL, LARGE], per_byte);
    let source = text.of_length(LARGE);
    let mut times = [f64::MAX; 3];
    for _ in 0..2 {
        let mut start = Instant::now();
        let mut stop = |at: usize| {
            times[at] = times[at].min(start.elapsed().as_nanos() as f64 / source.len() as f64);
            start = Instant::now();
        };
        let note = parse(&source);
        stop(0);
        let Ok(note) = note else { continue };
        black_box(write(&note, "a.md", &Options::default(), &NoFiles)).ok();
        stop(1);
        black_box(extract(&note, "a.md", &NoFiles)).ok();
        stop(2);
    }
    let times = times.map(|time| if time == f64::MAX { 0.0 } else { time });
    Found {
        text,
        steps,
        growth,
        times,
    }
}
