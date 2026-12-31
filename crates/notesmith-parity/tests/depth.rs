//! How deep things can be in one another. The maintainer decided on these sizes, number 13 in
//! docs/obsidian-differences.md, and that page, the design and the pages in `waived/` have the same numbers.

use notesmith_ofm::html::{Options, write_parts};
use notesmith_ofm::{NoFiles, parse};

/// With so many in one another.
type Note = fn(usize) -> String;

fn page(note: &str) -> String {
    let note = parse(note).unwrap();
    let page = write_parts(&note, "a.md", &Options::default(), 1, &NoFiles).unwrap();
    // Nothing is embedded, so the first one is the whole page.
    assert_eq!(page.parts.len(), 1);
    page.parts.into_iter().next().unwrap().html
}

/// How many the page has if the note has as many of them in one another as `count` says.
fn found(note: Note, mark: &str, count: usize) -> usize {
    page(&note(count)).matches(mark).count()
}

#[test]
fn what_is_deeper_is_text() {
    let quotes = |count| format!("{}a", "> ".repeat(count));
    let lists = |count| format!("{}a", "- ".repeat(count));
    let callouts = |count| -> String {
        let lines = (1..=count).map(|depth| format!("{}[!note] a\n", "> ".repeat(depth)));
        lines.collect()
    };
    let titles = |count| format!("{}a", "> [!note] ".repeat(count));
    let links = |count| format!("{}b{}", "[a </a> ".repeat(count), "](c)".repeat(count));
    let all: [(Note, &str, usize); 5] = [
        (quotes, "<blockquote", 400),
        (lists, "<ul", 200),
        (callouts, "class=\"callout\"", 199),
        (titles, "class=\"callout\"", 133),
        (links, "<a ", 101),
    ];
    for (note, mark, most) in all {
        assert_eq!(found(note, mark, most), most, "{mark}");
        for more in [1, 2, 300] {
            assert_eq!(found(note, mark, most + more), most, "{mark}, {more} more");
        }
    }
}
