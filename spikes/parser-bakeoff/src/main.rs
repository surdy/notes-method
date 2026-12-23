//! Which parser agrees best with Obsidian? See README.md.

mod adapters;
mod positions;
mod score;
mod scratch;
mod skeleton;
mod speed;
mod tree;
mod writer;

use std::path::Path;

const USAGE: &str = "usage: parser-bakeoff score | causes | groups [NAME] | failures | diff CASE | adapters | positions [NAME] | speed";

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
    if std::env::var_os("BAKEOFF_PANICS").is_none() {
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
        Some("speed") => speed::print(&vaults()?),
        _ => println!("{USAGE}"),
    }
    Ok(())
}
