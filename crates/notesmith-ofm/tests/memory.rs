//! How much memory a note takes. The only test of its program, so that no other one is counted.
//!
//! See the numbers with `cargo test -p notesmith-ofm --test memory -- --nocapture`.

mod common;

use notesmith_ofm::{Refusal, parse};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const SIZE: usize = 1 << 18;
/// Bytes for each byte of the note: a node of 24 for each, and little else.
const KEPT: f64 = 25.0;
/// The same. A piece of a line with 12 more.
const PEAK: f64 = 38.0;
/// Whatever the note is, by the budgets of lines, of nodes and of markers.
const MOST: usize = 180 << 20;

/// Counts what is in use, and the most that was. The parser itself has no `unsafe` code, but there
/// is no other way to count.
struct Counting;

static USED: AtomicUsize = AtomicUsize::new(0);
static PEAK_USED: AtomicUsize = AtomicUsize::new(0);

fn add(bytes: usize) {
    let used = USED.fetch_add(bytes, Relaxed) + bytes;
    PEAK_USED.fetch_max(used, Relaxed);
}

// SAFETY: everything is passed on to the allocator of the system as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        add(layout.size());
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, start: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller keeps the rules of `dealloc`.
        unsafe { System.dealloc(start, layout) }
    }

    /// Counts the old and the new place, as both can be there until the copy is done.
    unsafe fn realloc(&self, start: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        add(size);
        USED.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller keeps the rules of `realloc`.
        unsafe { System.realloc(start, layout, size) }
    }
}

#[global_allocator]
static MEMORY: Counting = Counting;

/// What a note has kept and what it took at most, in bytes.
fn measure(text: &str) -> (Result<(), Refusal>, usize, usize) {
    let before = USED.load(Relaxed);
    PEAK_USED.store(before, Relaxed);
    let note = parse(text);
    let kept = USED.load(Relaxed) - before;
    let peak = PEAK_USED.load(Relaxed) - before;
    (note.map(drop), kept, peak)
}

#[test]
fn memory_is_bounded() {
    let mut counted = Vec::<u8>::with_capacity(1000);
    let before = USED.load(Relaxed);
    PEAK_USED.store(before, Relaxed);
    counted.reserve_exact(3000);
    assert_eq!(PEAK_USED.load(Relaxed) - before, 3000, "both places count");
    assert_eq!(USED.load(Relaxed) - before, 2000);

    let mut patterns = common::all(SIZE);
    patterns.push(("20 MiB in one line", "iVBORw0KGgo".repeat((20 << 20) / 11)));
    // Its second part of nodes is not half full, and must be cut to size.
    patterns.push(("a small note", "a\n".repeat(3_000)));
    for (name, text) in &patterns {
        let (result, kept, peak) = measure(text);
        let per_byte = |bytes: usize| bytes as f64 / text.len() as f64;
        let (kept, peak) = (per_byte(kept), per_byte(peak));
        println!("{name:<30} keeps {kept:5.2} and takes {peak:5.2} for each byte");
        assert_eq!(result, Ok(()));
        assert!(kept <= KEPT, "{name} keeps {kept}");
        // A small note takes a whole part of nodes for a moment.
        assert!(text.len() < SIZE / 2 || peak <= PEAK, "{name} takes {peak}");
    }
    for (text, refusal) in [
        ("a\n".repeat(4_300_000), Refusal::TooManyLines),
        ("a\n".repeat(2_200_000), Refusal::TooManyNodes),
        ("`\\a``\\".repeat(2_200_000), Refusal::TooManyMarkers),
    ] {
        let (result, kept, peak) = measure(&text);
        println!("{refusal:?} takes {} MiB", peak >> 20);
        assert_eq!(result, Err(refusal));
        assert_eq!(kept, 0);
        assert!(peak <= MOST);
    }
}
