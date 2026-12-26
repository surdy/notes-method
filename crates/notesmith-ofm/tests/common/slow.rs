//! Random texts that repeat something short, to find what takes longer than it should. Used by the example
//! `slow` and by a test.

/// Something of each rule, and what other rules look for in it. **A new rule adds its marks here.**
#[allow(dead_code)]
const PIECES: &[&str] = &[
    // Callouts.
    "> [!a] ",
    "\n> [!a|b]- ",
    "\n> > [!a]\n",
    "[!",
    "[!a]",
    // Tasks.
    "- [ ] ",
    "\n- [x] ",
    "\n  - [ ] ",
    "[ ] ",
    // Footnotes.
    "[^1]",
    "[^",
    "^[",
    "^[",
    "\n\n[^1]: ",
    "\n    ",
    // Text, white space and what ends lines and blocks.
    "a",
    "a",
    "b",
    "1",
    "\u{e9}",
    " ",
    " ",
    "  ",
    "    ",
    "\t",
    "\u{a0}",
    "\u{2028}",
    "\n",
    "\n",
    "\n\n",
    "\n\n",
    "\r",
    "\r\n",
    "  \n",
    "\\\n",
    // Tables.
    "|",
    "|",
    "|\n",
    "\n|",
    "\\|",
    "|a\n|-\n",
    "\n|-|:-:|\n",
    // Blocks.
    "# ",
    "\n# ",
    " #",
    "\n===",
    "\n---",
    "\n***\n",
    "> ",
    "\n> ",
    "- ",
    "\n- ",
    "\n  - ",
    "1. ",
    "\n  ",
    "\n    ",
    "```",
    "\n```\n",
    "~~~",
    "\n~~~",
    // Code, escapes and entities.
    "`",
    "`",
    "``",
    "`a`",
    "\\",
    "\\",
    "\\*",
    "\\]",
    "\\)",
    "&",
    "&lt",
    "&lt;",
    "&#1",
    "&#x",
    ";",
    "&nGt;",
    "&notA",
    // Emphasis and strikethrough.
    "*",
    "*",
    "**",
    "***",
    "_",
    "__",
    "~~",
    "~",
    "*a*",
    "**a**",
    "_a_",
    "~~a~~",
    // Raw HTML, and addresses in `<…>`.
    "<",
    ">",
    "</",
    "/>",
    "<a ",
    "<a b>",
    "</a>",
    "<b c='",
    "<b c=\"",
    "=",
    "'",
    "\"",
    "<!--",
    "-->",
    "--",
    "<?",
    "?>",
    "<!A ",
    "<![CDATA[",
    "]]>",
    "<a://b",
    "<a://b>",
    "<a@b",
    "<div>",
    // Tags and block ids.
    "^",
    " ^a",
    " ^a\n\n",
    "\n^a\n",
    "#",
    "#a",
    "$",
    "$$",
    "$a$",
    " #a/",
    " #1",
    // Addresses without markers.
    "@",
    "a@",
    "a@b.c",
    ".",
    "+",
    "www.",
    "www.a.b",
    "https://",
    "https://a.b/",
    "HTTP://",
    ")",
    "&copy;",
    // Embeds.
    "![[",
    "![[a]]",
    "![[b.png|",
    "|3x4]]",
    // Links, images, references and definitions.
    "[",
    "[",
    "]",
    "]",
    "(",
    ")",
    "](",
    "](",
    "](a)",
    "](<",
    ">)",
    " '",
    "')",
    "][",
    "[a]",
    "[a][",
    "![",
    "![a](b)",
    "]: ",
    "\n\n[a]: ",
    "[a]: b\n",
    "\n'",
    // Obsidian's own.
    "[[",
    "]]",
    "[[a]]",
    "![[",
    "|",
    "%%",
    "%%",
    "%%\n",
    "\n%%\n",
    "%",
    "==",
    "$$",
    "^",
];

/// The same for the YAML of properties, which is no note.
#[allow(dead_code)]
const YAML: &[&str] = &[
    "a",
    "a",
    "1",
    "\u{e9}",
    " ",
    " ",
    "  ",
    "\t",
    "\n",
    "\n",
    "\n ",
    "\n  ",
    "\n\n",
    "\r",
    "\r\n",
    ":",
    ": ",
    "a: ",
    "\na: ",
    "\n  a: ",
    ":\n",
    "- ",
    "\n- ",
    "\n  - ",
    "-",
    "? ",
    "\n? ",
    "?",
    "\n: ",
    "[",
    "[",
    "]",
    "]",
    "{",
    "{",
    "}",
    "}",
    ",",
    ", ",
    "[a]",
    "{a: b}",
    "[a, b]: ",
    "[]",
    "{{a}}",
    "\"",
    "\"",
    "'",
    "'",
    "''",
    "\"a\"",
    "'a'",
    "\\",
    "\\\n",
    "\\n",
    "\\u00e9",
    "|",
    "|\n",
    "|+\n",
    ">\n",
    ">-\n",
    "|2\n",
    "#",
    " # a\n",
    "\n# a",
    "...",
    "\n...\n",
    "%",
    "&a ",
    "&b ",
    "*a",
    "*a ",
    "*b, ",
    "!",
    "!a ",
    "!!str ",
    "0x1",
    "1.5",
    "null",
    "~",
    ".nan",
    "\"[[a]]\"",
    "\"[a](b)\"",
    "[[a]]",
];

/// What can be an item, also in brackets.
const VALUES: &[&str] = &[
    "b",
    "1",
    "1.5e3",
    "~",
    "2025-01-01",
    "b c",
    "\"b\"",
    "'b'",
    "\"\\\"b\\n\"",
    "\"[[b]]\"",
    "\"[b](c)\"",
    "\"[[b\"",
    "[]",
    "[b, 1]",
    "{b: 1, 2: c}",
    "{{b}}",
    "{[b, c]: 1}",
    "&b c",
    "!!str 1",
    "[[b]]",
];

/// Stands for how many are before it, so that no two are the same.
const NUMBER: char = '\u{e000}';

/// Keys that are not there twice, and anchors. The first of these come before all of the second.
const NUMBERED: &[&str] = &[
    "\nk\u{e000}: b",
    "\nk\u{e000}: &a\u{e000} b",
    "\nk\u{e000}: &a\u{e000} [b, c]",
    "\n&a\u{e000} k\u{e000}: b",
    "\nk\u{e000}: &a b",
    "\n[a, \u{e000}]: b",
    "\n? [&a\u{e000} b, \u{e000}]\n: c",
    "\n{\u{e000}: [b, \"c d\"]}: e",
    "\n\u{e000}: b",
];
const NUMBERED_LATER: &[&str] = &[
    "\nl\u{e000}: *a\u{e000}",
    "\nl\u{e000}: [*a\u{e000}, *a\u{e000}]",
    "\n? [*a\u{e000}, \u{e000}]\n: b",
    "\nl\u{e000}: b",
    "\nl\u{e000}: {b: *a}",
];

/// What can be in a key that goes on for long.
const IN_KEYS: &[&str] = &[
    "b, ",
    "b c, ",
    "\"b c\", ",
    "\"\\\"\", ",
    "'b', ",
    "[b, c], ",
    "{b, c}, ",
    "{b: c}, ",
    "&a b, ",
    "!!str 1, ",
    "b\n ,",
    "b, # c\n ",
    "\n\n b, ",
    "[], ",
    "\"\\n\", ",
];

/// What can be in double quotes.
const IN_QUOTES: &[&str] = &[
    "b", "\u{e9}", " ", "'", ": ", "\\n", "\\\"", "\\\\", "\\u00e9", "\\ud83d", "\n ", "\n\n ",
    "\\\n ",
];

/// Any piece, in any place.
#[derive(Clone, Debug)]
pub struct Text {
    before: String,
    /// All of the first come first, and then all of the second, which can be empty.
    repeated: [String; 2],
    after: String,
}

impl Text {
    /// About as long as this.
    pub fn of_length(&self, bytes: usize) -> String {
        let [first, second] = &self.repeated;
        let count = (bytes / (first.len() + second.len())).max(1);
        // Each has numbers of its own.
        let all = |text: &str| -> String {
            let numbered = |it: usize| text.replace(NUMBER, &it.to_string());
            if text.contains(NUMBER) {
                (0..count).map(numbered).collect()
            } else {
                text.repeat(count)
            }
        };
        let (first, second) = (all(first), all(second));
        format!("{}{first}{second}{}", self.before, self.after)
    }

    /// The steps for each byte at the large length, and how many times those at the small one that is.
    ///
    /// They have to be counted without a limit. With one, a text that takes the square of its length is refused before that shows.
    ///
    /// An odd number of fences hides what is after them, and an even one does not. So the small length is that of two
    /// numbers in a row, and the one that takes more counts.
    pub fn growth(&self, [small, large]: [usize; 2], per_byte: impl Fn(&str) -> f64) -> (f64, f64) {
        let one_more = small + self.repeated.concat().len();
        let [small, one_more, large] =
            [small, one_more, large].map(|bytes| per_byte(&self.of_length(bytes)));
        (large, large / small.max(one_more))
    }

    /// Whether blocks can be in blocks, where a note can be refused for its work.
    #[allow(dead_code)]
    pub fn has_containers(&self) -> bool {
        let all = self.of_length(1);
        ['>', '-', '*', '1']
            .iter()
            .any(|marker| all.contains(*marker))
    }
}

/// The same ones for the same seed.
#[allow(dead_code)]
pub fn texts(seed: u64) -> impl Iterator<Item = Text> {
    made_of(PIECES, seed, true)
}

/// YAML without its fences.
#[allow(dead_code)]
pub fn yaml(seed: u64) -> impl Iterator<Item = Text> {
    made_of(YAML, seed, false)
}

fn made_of(
    pieces: &'static [&'static str],
    seed: u64,
    is_note: bool,
) -> impl Iterator<Item = Text> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut below = move |count: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % count as u64) as usize
    };
    std::iter::from_fn(move || {
        let mut some = |least: usize, most: usize| -> String {
            let count = least + below(most - least + 1);
            (0..count).map(|_| pieces[below(pieces.len())]).collect()
        };
        let mut text = Text {
            before: some(0, 3),
            repeated: [some(1, 6), some(0, 4)],
            after: some(0, 3),
        };
        if !is_note {
            // Most of these end at their first mistake, so most are something right that goes on for long.
            let mut one = |pieces: &[&str]| pieces[below(pieces.len())].to_string();
            let kind = one(&[
                "", "", "list", "list", "flow", "pairs", "\"", "\"", "'", "|", "b", "dropped",
                "numbered", "key", "key", "word",
            ]);
            let (before, after) = match &*kind {
                "" => return Some(text),
                "list" | "pairs" => ("a:".to_string(), ""),
                "flow" => ("a: [".to_string(), "]"),
                "dropped" => (one(&["? [a]\n  ", "? \"a\"\n  b"]), ""),
                "numbered" => (String::new(), ""),
                "key" => (one(&["? [", "? [[[", "a:\n  ? ["]), ""),
                "word" => (one(&["? [\"", "? {b: \"", "? [[[[[[[[\""]), ""),
                "|" => (one(&["a: |\n", "a: >\n", "a: |2+\n"]), ""),
                quote => (format!("a: {quote}"), if quote == "b" { "" } else { quote }),
            };
            // What the brackets need at their end.
            let after = match &*before {
                "? [" | "a:\n  ? [" => "]",
                "? [[[" => "]]]",
                "? [\"" => "\"]",
                "? {b: \"" => "\"}",
                "? [[[[[[[[\"" => "\"]]]]]]]]",
                _ => after,
            };
            if kind == "numbered" {
                return Some(Text {
                    before,
                    repeated: [one(NUMBERED), one(NUMBERED_LATER)],
                    after: String::new(),
                });
            }
            let mut part = || match &*kind {
                "key" => one(IN_KEYS),
                "word" => (0..3).map(|_| one(IN_QUOTES)).collect(),
                "list" => format!("\n- {}", one(VALUES)),
                "pairs" => format!("\n- a: {}\n  b: {}", one(VALUES), one(VALUES)),
                "flow" => one(VALUES) + ", ",
                "\"" => (0..3).map(|_| one(IN_QUOTES)).collect(),
                "'" => one(&["b", " ", "''", "\"", "\\", "\n ", "\n\n ", ": "]),
                "dropped" => one(&[
                    "b", " ", " ", "\t", "\"b\"", "'", "[b]", "\n  ", ":b", "&a ",
                ]),
                "|" => one(&["  b\n", "  b\n", "\n", "   b\n", "  # b\n"]),
                _ => one(&[" b", "\n c", "\n\n c", "#", "\n  - c", "\n  d\te"]),
            };
            return Some(Text {
                before,
                repeated: [part(), part()],
                after: after.to_string(),
            });
        }
        // What is found in these is often dropped, and must not be read again for all that start later: in a
        // comment, in a table, and where no level is left.
        let run = "*".repeat(400);
        let (start, end) = match below(8) {
            0 => ("a %%", "%%"),
            1 => ("a|b\n-|-\n", "|"),
            2 => (&*run, &*run),
            _ => return Some(text),
        };
        text.before.insert_str(0, start);
        text.after.insert_str(0, end);
        Some(text)
    })
}
