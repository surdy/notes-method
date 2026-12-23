//! Which parser agrees best with Obsidian? See README.md.

mod adapters;
mod held_back;
mod positions;
mod robust;
mod score;
mod scratch;
mod skeleton;
mod speed;
mod tree;
mod writer;

use std::path::Path;

const USAGE: &str = "usage: parser-bakeoff score | causes | groups [NAME] | failures | diff CASE | adapters | positions [NAME] | speed | nesting | random | held-back";

fn main() -> anyhow::Result<()> {
    // The writer and the adapters recurse, and some notes nest thousands of levels.
    let run = std::thread::Builder::new().stack_size(4 << 30).spawn(run)?;
    run.join().map_err(|_| anyhow::anyhow!("panicked"))?
}

fn run() -> anyhow::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let argument = arguments.get(1).map(String::as_str);
    let root = std::env::var("BAKEOFF_REPOSITORY").unwrap_or("../..".into());
    let vaults = || notesmith_parity::corpus::load(Path::new(&root));
    // A panic of a candidate is counted. Its message would only be in the way.
    // With notes that are held back it would also quote them.
    let is_secret = arguments
        .first()
        .is_some_and(|command| command == "held-back");
    if is_secret || std::env::var_os("BAKEOFF_PANICS").is_none() {
        std::panic::set_hook(Box::new(|_| {}));
    }
    match arguments.first().map(String::as_str) {
        Some("score") => score::print(&vaults()?),
        Some("causes") => score::causes(&vaults()?),
        Some("groups") => score::groups(&vaults()?, argument),
        Some("failures") => score::failures(&vaults()?),
        Some("diff") => score::diff(&vaults()?, argument.unwrap_or_default()),
        Some("adapters") => score::check_adapters(&vaults()?),
        Some("positions") => positions::print(&vaults()?, argument),
        Some("nesting") => robust::nesting()?,
        Some("nest") => robust::nest(&arguments[1..])?,
        Some("random") => robust::random(),
        Some("held-back") => held_back::print(Path::new(&root))?,
        Some("speed") => speed::print(&vaults()?),
        _ => println!("{USAGE}"),
    }
    Ok(())
}
