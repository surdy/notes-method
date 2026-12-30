//! `followLine` of the app follows the place of a link into a text that is not saved yet, without the rules of what a place is. Its
//! test reads random texts and where their places are by the parser, from a file that is written here.

use notesmith_ofm::NoFiles;
use notesmith_ofm::html::{Options, write_parts_at};
use serde_json::{Value, json};

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../ui/app/src/lib/editor/follow-line.cases.json"
);

#[rustfmt::skip]
const LINES: &[&str] = &[
    "text", "more text", "Far", "A", "# A", "## A", "## Far", "# Far", "### B", "# Far ^id", "## Caf\u{e9}", "# Cafe\u{301}", "#tag",
    "===", "---", "-", "=", "- a", "- text", "1. a", "+ b", "- a ^id", "2. b ^id", "- # Far", "  text", "  ## Far", "    text",
    "\ttext", "  - b ^id", "> a", ">", "> ## Far", "> text ^id", "> [!note] a", "text ^id", "^id", "^ID", "text ^other", "[^1]: a",
    "[^1]: a ^id", "[a]: b", "| a | b |", "|---|---|", "--- | ---", "```", "~~~", "`a", "b`", "%%", "%% a", "a %% b", "a %%", "$$",
    "a $$ b", "$$ a", "<!--", "-->", "<!-- a", "<div>", "</div>", "<h2>Far</h2>", "a: b", "***", "![[b]]", "a\\",
];
/// Most changes are of these, as nothing is followed otherwise.
const PLAIN: &[&str] = &[
    "text",
    "more text",
    "Far",
    "- a",
    "> a",
    "| a | b |",
    "1. a",
];
const NAMES: &[&str] = &[
    "Far",
    "A",
    "A#Far",
    "Far#B",
    "A#B",
    "Caf\u{e9}",
    "^id",
    "^id",
    "^id",
];

/// Found by a long search: a text, the same with changes, and the place. Each is followed wrongly without one of the rules.
#[rustfmt::skip]
const FOUND: &[(&str, &str, &str)] = &[
    ("---\n## A\n", "---\n## A\n---\n~~~", "A"),
    ("---\n^id\n", "---\n^id\n\n---\n\n# Far\n", "^id"),
    ("\n- a\nFar\n2. b ^id", "\nFar\n2. b ^id", "^id"),
    ("# Far ^id\n\n<!--\n\nA\n- a ^id", "# Far ^id\n\na $$ b\n\nA\n- a ^id", "^id"),
    ("| a |\n^id\n\n\ntext\n$$ a\n\n# Far ^id", "| a |\n^id\n\n\ntext\n\n\n- a\n$$ a\n\n# Far ^id", "^id"),
    ("Far\n  - b ^id\n$$\n\n- a\ntext", "Far\n  - b ^id\n$$\n\n\nFar\n- a", "^id"),
    ("a $$ b\n# Far ^id\n\n- a ^id\n[^1]: a ^id\n$$\n", "a $$ b\n# Far ^id\n\n- a ^id\n[^1]: a ^id\n$$\n\n- a\n\n\nFar", "^id"),
];

struct Random(u64);

impl Random {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut it = self.0;
        it = (it ^ (it >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        it = (it ^ (it >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((it ^ (it >> 31)) % most as u64) as usize
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }

    fn lines(&mut self, most: usize, plain: usize) -> Vec<&'static str> {
        let count = self.below(most + 1);
        let line = |_| match self.below(10) {
            0..4 => "",
            it if it < 4 + plain => self.one(PLAIN),
            _ => self.one(LINES),
        };
        (0..count).map(line).collect()
    }
}

/// The line where the place starts, from 1.
fn line_of(text: &str, name: &str) -> Option<usize> {
    let note = notesmith_ofm::parse(text).unwrap();
    let page = write_parts_at(
        &note,
        "Note.md",
        &Options::default(),
        1,
        &NoFiles,
        Some(name),
    )
    .unwrap();
    page.at.map(|at| text[..at].matches('\n').count() + 1)
}

fn cases(count: usize, seed: u64) -> Vec<Value> {
    let mut random = Random(seed);
    let found = FOUND.iter().map(|(saved, now, name)| {
        let line = line_of(saved, name).expect("no place");
        json!([saved, now, name, line, line_of(now, name)])
    });
    let mut cases: Vec<_> = found.collect();
    while cases.len() < count {
        let mut lines = random.lines(12, 2);
        if random.below(8) == 0 {
            lines.insert(0, "---");
        }
        let name = random.one(NAMES);
        let saved = lines.join("\n");
        let Some(line) = line_of(&saved, name) else {
            continue;
        };
        for _ in 0..=random.below(2) {
            let start = random.below(lines.len() + 1);
            let end = lines.len().min(start + random.below(3));
            let plain = if random.below(3) == 0 { 0 } else { 6 };
            let new = random.lines(4, plain);
            lines.splice(start..end, new);
        }
        let now = lines.join("\n");
        if now != saved {
            let after = line_of(&now, name);
            cases.push(json!([saved, now, name, line, after]));
        }
    }
    cases
}

/// To write the file, set `WRITE_FOLLOWED_LINES` to 1. With `<count> <seed> <file>` it writes others, for a longer search.
#[test]
fn the_file_for_the_app_has_the_lines_of_the_parser() {
    let write = std::env::var("WRITE_FOLLOWED_LINES").unwrap_or_default();
    let text = |count, seed| {
        let lines: Vec<_> = cases(count, seed).iter().map(Value::to_string).collect();
        format!("[\n{}\n]\n", lines.join(",\n"))
    };
    if let [count, seed, file] = write.split(' ').collect::<Vec<_>>()[..] {
        std::fs::write(file, text(count.parse().unwrap(), seed.parse().unwrap())).unwrap();
        return;
    }
    let text = text(3000, 1);
    if write == "1" {
        std::fs::write(FILE, &text).unwrap();
    }
    let file = std::fs::read_to_string(FILE).unwrap();
    assert!(
        file == text,
        "{FILE} is old: run this test with WRITE_FOLLOWED_LINES=1"
    );
}
