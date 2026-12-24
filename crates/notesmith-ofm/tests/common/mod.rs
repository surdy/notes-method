//! Texts that are hard on parsers. Some are only text to the parser today. They are here for the
//! syntax to come.

/// Each about `bytes` long.
pub fn all(bytes: usize) -> Vec<(&'static str, String)> {
    let repeated = [
        ("escapes", "\\a"),
        ("escaped markers", "\\*"),
        ("lines", "a\n"),
        ("lines with CR LF", "a\r\n"),
        ("paragraphs", "a\n\n"),
        ("blank lines", "\n"),
        ("lines with a tab", "\t\n"),
        ("lines with U+00A0", "\u{a0}\n"),
        ("fences", "---\n"),
        ("open emphasis", "_a "),
        ("open links", "[a]("),
        ("open images", "![a "),
        ("open tags", "<a b=\""),
        ("quotes", "> "),
        ("lists", "- "),
        ("nested emphasis", "*a **b "),
        ("mail signs", "@ "),
        ("one line", "a"),
        ("one line of spaces", " "),
        (
            "one paragraph",
            "Some words of an ordinary paragraph, and *more*.\n",
        ),
    ];
    let repeat = |text: &str, bytes: usize| text.repeat(bytes / text.len());
    let mut patterns: Vec<_> = repeated
        .into_iter()
        .map(|(name, text)| (name, repeat(text, bytes)))
        .collect();
    let after = |start: &str, text| format!("{start}{}", repeat(text, bytes));
    patterns.push(("frontmatter without an end", after("---\n", "a: 1\n")));
    let quotes = ">".repeat(100) + " a\n";
    patterns.push(("lazy lines below 100 quotes", after(&quotes, "b\n")));
    // As deep as the square root of its length.
    let mut lists = String::new();
    for depth in 0.. {
        if lists.len() >= bytes {
            break;
        }
        lists.push_str(&" ".repeat(2 * depth));
        lists.push_str("- a\n");
    }
    patterns.push(("deep lists", lists));
    patterns
}
