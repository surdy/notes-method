//! Compares what Notesmith makes of a note with what Obsidian made of it.
//!
//! See `README.md` for the rules, the known failures and the check in CI.

pub mod approved;
pub mod approved_page;
pub mod candidates;
pub mod compare;
pub mod corpus;
pub mod guard;
pub mod held_back;
pub mod html;
pub mod json;
pub mod known;
pub mod metadata;
pub mod parts;
pub mod pdf;
pub mod report;
pub mod rules;
pub mod waived;
