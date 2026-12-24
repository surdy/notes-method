//! How much memory a note takes. The only test of its program, so that no other one is counted.
//!
//! See the numbers with `cargo test -p notesmith-ofm --test memory -- --nocapture`.

mod common;

use cap::Cap;
use notesmith_ofm::{Refusal, parse};
use std::alloc::System;

#[global_allocator]
static MEMORY: Cap<System> = Cap::new(System, usize::MAX);

/// Bytes for each byte of the note.
const KEPT: f64 = 32.0;
/// The same. To move the nodes to a larger vector can take 24 more for a moment, which this does not
/// see. Often the system can avoid it.
const PEAK: f64 = 40.0;
/// Whatever the note is, by the budgets of lines and of nodes.
const MOST: usize = 160 << 20;

#[test]
fn memory_is_bounded() {
    let mut patterns = common::all(1 << 20);
    patterns.push(("20 MiB in one line", "iVBORw0KGgo".repeat((20 << 20) / 11)));
    let too_much = "a\n".repeat(8 << 20);
    let too_many_nodes = "a\n".repeat(2_200_000);
    // The highest use cannot be reset. So the peak is that of all patterns so far.
    let before = MEMORY.allocated();
    for (name, text) in &patterns {
        let start = MEMORY.allocated();
        let note = parse(text);
        let bytes = text.len() as f64;
        let kept = (MEMORY.allocated() - start) as f64 / bytes;
        let peak = (MEMORY.max_allocated() - before) as f64 / f64::from(1 << 20);
        println!("{name:<28} keeps {kept:5.2}, peak so far {peak:5.2} for each byte");
        assert_eq!(note.refusal(), None);
        assert!(kept <= KEPT, "{name} keeps {kept}");
        assert!(peak <= PEAK, "{name} takes {peak}");
    }
    for (text, refusal) in [
        (too_much, Refusal::TooManyLines),
        (too_many_nodes, Refusal::TooManyNodes),
    ] {
        let start = MEMORY.allocated();
        let note = parse(&text);
        assert_eq!(note.refusal(), Some(refusal));
        assert!(MEMORY.allocated() - start < 1024);
        let peak = MEMORY.max_allocated() - before;
        println!("{refusal:?} takes at most {} MiB", peak >> 20);
        assert!(peak <= MOST);
    }
}
