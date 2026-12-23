//! What can be scored against Obsidian.
//!
//! To add one, implement `Candidate` in a file with its name and list it in `all`. The guard
//! wants its library in an earlier change; see README.md.

mod current;

use crate::corpus::{Document, Vault};
use crate::metadata::Fields;

pub trait Candidate {
    /// Also names its list of known failures.
    fn name(&self) -> &'static str;

    /// The crates of this workspace that it is built from, including those that its crates
    /// depend on. The guard counts them as the parser.
    fn crates(&self) -> &'static [&'static str];

    /// Get ready for the documents of one vault, which may link to each other.
    fn open<'a>(&'a self, vault: &'a Vault) -> Box<dyn Renderer + 'a>;
}

pub trait Renderer {
    /// URLs of files in the vault start with `app://vault-id/`.
    fn html(&self, document: &Document, strict_line_breaks: bool) -> anyhow::Result<String>;

    /// In the shape of Obsidian's metadata, but a position is `{start, end}` in bytes. Leave
    /// out the fields that the candidate knows nothing about; they are reported as missing.
    fn metadata(&self, document: &Document) -> anyhow::Result<Fields>;
}

pub fn all() -> Vec<Box<dyn Candidate>> {
    vec![Box::new(current::Current)]
}

/// What all candidates are built from.
pub fn crates() -> Vec<&'static str> {
    let mut crates: Vec<_> = all().iter().flat_map(|one| one.crates()).copied().collect();
    crates.sort_unstable();
    crates.dedup();
    crates
}
