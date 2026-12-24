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
        ("headings", "# a\n"),
        ("empty headings", "#\n"),
        ("headings with a line below", "a\n=\n"),
        ("lines across the page", "***\n"),
        ("hashes in a heading", "# "),
        ("dashes with spaces", "- "),
        ("a line below nothing", "a\n==-\n"),
        ("comments", "%%\n# a\n"),
        ("open emphasis", "_a "),
        ("open links", "[a]("),
        ("open wikilinks", "[[a "),
        ("open brackets", "["),
        ("open embeds", "![["),
        ("wikilinks", "[[a]]"),
        ("wikilinks with all parts", "[[a#|b]]"),
        ("wikilinks with empty parts", "[[#|]] "),
        ("wikilinks that are not normal", "[[\u{a0}a\u{a0}b#|]]"),
        ("open images", "![a "),
        ("open tags", "<a b=\""),
        ("quotes", "> "),
        ("lists", "- "),
        ("nested emphasis", "*a **b "),
        ("mail signs", "@ "),
        ("code", "`a`"),
        ("code and text", "`a` "),
        ("code in paragraphs", "`a`\n\n"),
        ("code over lines", "`\na\n` "),
        ("line endings escaped", "\\\n"),
        ("indented code", "\ta\n"),
        ("indented blank lines", "\ta\n\t\n\t\n\t\n"),
        ("fenced code", "```\n```\n"),
        ("fences with escapes", "~~~\\*\\*\\*\n~~~\n"),
        ("fences that are no fences", "```a`\n"),
        ("short blocks of code", "\ta\n~~~\n~~~\n"),
        ("ampersands", "&"),
        ("backticks", "`"),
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
    patterns.push(("fenced code without an end", after("```\n", "a\n")));
    patterns.push(("blank lines in code", after("```\n", "\n")));
    patterns.push(("a long line below", after("a\n", "=")));
    patterns.push(("a long line below, with an end", after("a\n", "-") + "a"));
    patterns.push(("a long line across", after("a\nb\n", "* ") + "a"));
    patterns.push(("a comment without an end", after("%%\n", "# a\n---\n")));
    // No run of backticks has an end, and each asks for all lengths up to its own.
    let runs = |lengths: &mut dyn Iterator<Item = usize>| {
        let mut text = String::new();
        for length in lengths.take_while(|length| length * length <= 2 * bytes) {
            text.push_str(&"`".repeat(length));
            text.push('a');
        }
        text
    };
    let rising = runs(&mut (1..));
    let longest = rising.rsplit('a').nth(1).map_or(0, str::len);
    patterns.push(("falling runs", runs(&mut (1..=longest).rev())));
    // Escaped, each run is one shorter than what could be its end.
    patterns.push(("falling runs, escaped", {
        let runs = (1..=longest)
            .rev()
            .map(|length| "\\".to_string() + &"`".repeat(length));
        runs.collect::<Vec<_>>().join("a")
    }));
    patterns.push(("rising runs", rising));
    patterns.push(("one long run, then short ones", {
        format!("{}{}", "`".repeat(bytes / 2), repeat("a``", bytes / 2))
    }));
    let line = |levels| ">".repeat(levels) + " a\n";
    patterns.push(("100 quotes in each line", repeat(&line(100), bytes)));
    patterns.push(("more quotes than there can be", repeat(&line(1000), bytes)));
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

/// Lines without a marker belong to all the quotes above them, and each quote looks at all of them. So the
/// parser may refuse such a note, if it is long.
pub fn lazy(bytes: usize) -> Vec<(&'static str, String)> {
    let lines = [
        ("lazy lines", "b\n"),
        ("lazy lines with a space", " b\n"),
        ("lazy lines with a marker", "*b\n"),
        ("lazy lines that are nearly rules", "***b\n"),
    ];
    let quotes = ">".repeat(100) + " a\n";
    let after = |line: &str| quotes.clone() + &line.repeat(bytes / line.len());
    lines.map(|(name, line)| (name, after(line))).to_vec()
}
