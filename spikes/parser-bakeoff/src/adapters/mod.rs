//! From each candidate's own result to the common tree. Nothing here may correct a candidate.

mod comrak;
mod markdown_rs;
mod pulldown;
pub mod reference;

use crate::tree::Node;

pub struct Candidate {
    pub name: &'static str,
    pub parse: fn(&str) -> Node,
    /// What the candidate's own writer makes of the same options, to check the adapter.
    pub own_html: Option<fn(&str) -> String>,
    /// Only the parser, to measure its time.
    pub only_parse: Option<fn(&str)>,
}

pub fn all() -> Vec<Candidate> {
    vec![
        comrak::CANDIDATE,
        markdown_rs::CANDIDATE,
        pulldown::CANDIDATE,
        reference::CANDIDATE,
        crate::scratch::CANDIDATE,
    ]
}
