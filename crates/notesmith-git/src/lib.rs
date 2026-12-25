//! notesmith-git: Opt-in git timers and sync helpers using git2

mod held_deletions;
pub mod ops;
pub mod timers;

pub use held_deletions::HeldDeletions;
