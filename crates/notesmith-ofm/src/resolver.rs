/// Knows the files of the vault, which this library does not: it reads none itself.
///
/// The caller supplies it. What has no link and no embed never asks, so today nothing does.
pub trait Resolver {
    /// The path in the vault of the file that a link in this note leads to, if there is one.
    /// `link` is what the note says, without a heading, a block or an alias.
    fn file(&self, link: &str) -> Option<String>;
}

/// A vault without any files.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFiles;

impl Resolver for NoFiles {
    fn file(&self, _link: &str) -> Option<String> {
        None
    }
}
