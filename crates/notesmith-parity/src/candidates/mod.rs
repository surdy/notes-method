//! What can be scored against Obsidian.
//!
//! To add one, implement `Candidate` in a file with its name and list it in `all`. The guard
//! wants its library in an earlier change; see README.md.

mod current;
mod ofm;

use crate::corpus::{Document, Vault};
use crate::metadata::Fields;
use crate::parts::Parts;

pub trait Candidate {
    /// Also names its list of known failures.
    fn name(&self) -> &'static str;

    /// Get ready for the documents of one vault, which may link to each other.
    fn open<'a>(&'a self, vault: &'a Vault) -> Box<dyn Renderer + 'a>;
}

pub trait Renderer {
    /// URLs of files in the vault start with `app://vault-id/`.
    fn html(&self, document: &Document, strict_line_breaks: bool) -> anyhow::Result<String>;

    /// The same page with each embedded note apart, for a candidate that has it so. Then this is
    /// what is compared, and nothing asks for `html`.
    fn parts(&self, _: &Document, _strict_line_breaks: bool) -> anyhow::Result<Option<Parts>> {
        Ok(None)
    }

    /// In the shape of Obsidian's metadata, but a position is `{start, end}` in bytes. Leave
    /// out the fields that the candidate knows nothing about; they are reported as missing.
    fn metadata(&self, document: &Document) -> anyhow::Result<Fields>;
}

pub fn all() -> Vec<Box<dyn Candidate>> {
    vec![Box::new(current::Current), Box::new(ofm::Ofm)]
}
