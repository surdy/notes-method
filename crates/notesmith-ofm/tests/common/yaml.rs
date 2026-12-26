//! YAML that is hard on readers, without its fences.

/// Each about `bytes` long, and whether it has properties.
pub fn all(bytes: usize) -> Vec<(&'static str, bool, String)> {
    let repeat = |part: &str, bytes: usize| part.repeat((bytes / part.len()).max(1));
    let r = |part: &str| repeat(part, bytes);
    let half = |part: &str| repeat(part, bytes / 2);
    let numbered = |line: fn(usize) -> String| {
        let mut text = String::new();
        for number in 0.. {
            text += &line(number);
            if text.len() >= bytes {
                break;
            }
        }
        text
    };
    let deep = |start: &str, inside: &str, end: &str| {
        format!("a: {}{inside}{}\n", start.repeat(200), end.repeat(200))
    };
    vec![
        ("properties", true, numbered(|it| format!("k{it}: value\n"))),
        ("a list", true, format!("a:\n{}", r("  - b\n"))),
        ("a list in brackets", true, format!("a: [{}]", r("b, "))),
        ("the shortest list", true, format!("a: [{}]", r("b,"))),
        ("pairs in brackets", true, format!("a: [{}]", r("b: c, "))),
        ("empty mappings", true, format!("a: [{}]", r("{},"))),
        ("brackets that stay open", false, r("[")),
        ("mappings that stay open", false, r("{a: ")),
        ("dashes", false, r("- ")),
        (
            "100 lists in each line",
            true,
            format!("a:\n{}", r(&(" ".to_string() + &"- ".repeat(100) + "b\n"))),
        ),
        ("question marks", false, r("? ")),
        ("a long text", true, format!("a: {}", r("b "))),
        ("a text of lines", true, format!("a: b\n{}", r(" b\n"))),
        (
            "a text of lines with blank ones",
            true,
            format!("a: b\n{}", r("\n\n\n\n b\n")),
        ),
        (
            "blank lines in a text",
            true,
            format!("a: b\n{} c", r("\n")),
        ),
        (
            "blank lines between items",
            true,
            format!("a:\n{}", r("- b\n\n\n\n")),
        ),
        ("quotes that stay open", false, format!("a: \"{}", r("b"))),
        ("quotes with lines", true, format!("a: \"{}\"", r("\n b"))),
        ("escapes", true, format!("a: \"{}\"", r("\\n"))),
        ("pairs of single quotes", true, format!("a: '{}'", r("''"))),
        ("a block text", true, format!("a: |\n{}", r("  b\n"))),
        (
            "a block text of blank lines",
            true,
            format!("a: |+\n{}", r("\n")),
        ),
        // This took 110 seconds for 1 MiB in the first draft, which looked at all blank lines again for each other.
        (
            "a block text after blank lines",
            true,
            format!("a: |\n{}{}", half("\n"), half("  b\n")),
        ),
        ("a folded text", true, format!("a: >\n{}", r("  b\n\n"))),
        ("comments", true, r("# a\n") + "a: b"),
        ("a long key", false, format!("{}: b", r("a"))),
        (
            "a long key with its mark",
            true,
            format!("? {}\n: b", r("a")),
        ),
        ("anchors", true, numbered(|it| format!("k{it}: &a{it} b\n"))),
        (
            "aliases",
            true,
            numbered(|it| format!("k{it}: &a{it} b\nl{it}: [*a{it}, *a{it}]\n")),
        ),
        (
            "aliases of a long list",
            false,
            format!("a: &a [{}]\nb: [{}]", half("b, "), half("*a, ")),
        ),
        (
            "aliases of a long text",
            false,
            format!("a: &a {}\nb: [{}]", half("b"), half("*a, ")),
        ),
        ("aliases of aliases", false, {
            let mut text = "a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n".to_string();
            for it in 1..12 {
                let items = vec![format!("*a{}", it - 1); 10].join(", ");
                text += &format!("a{it}: &a{it} [{items}]\n");
            }
            text
        }),
        (
            "anchors around a long list",
            true,
            deep("&a [", &r("b, "), "]"),
        ),
        ("tags", true, format!("a: [{}]", r("!!str b, "))),
        ("tags in one line", true, format!("a: [{}]", r("!<a> b, "))),
        (
            "long keys in long keys",
            false,
            r(&format!(
                "- {}{}{}\n",
                "{".repeat(200),
                "\u{e9}".repeat(1000),
                "}: b".repeat(200)
            )),
        ),
        (
            "short lines far in, in a key",
            false,
            format!("? {}{}{}\n", "[".repeat(500), r("ab "), "]".repeat(500)),
        ),
        (
            "a long word far in, in a key",
            false,
            format!("? {}\"{}\"{}\n", "[".repeat(500), r("ab"), "]".repeat(500)),
        ),
        (
            "long words in a key",
            true,
            format!(
                "? [{}]\n",
                r(&format!("{{b: \"{}\"}}, ", "a\\\"".repeat(40)))
            ),
        ),
        (
            "comments in a key",
            true,
            format!("? {}\n", r("- a # b\n\n  # c\n  ")),
        ),
        (
            "keys that are lists",
            true,
            numbered(|it| format!("[a, {it}]: b\n")),
        ),
        (
            "keys in keys",
            true,
            format!("a: [{}]", r(&("{".repeat(5) + "a" + &"}".repeat(5) + ", "))),
        ),
        (
            "lists that are no keys",
            true,
            format!("a: [{}]", r("[a] , ")),
        ),
        (
            "anchors on their own lines",
            true,
            format!("a:\n{}", r("- &a\n  &b c: 1\n")),
        ),
        ("spaces", true, format!("a:{}b", r(" "))),
        (
            "keys in keys far in",
            false,
            half("  ") + &half("[a, b]: !a "),
        ),
        (
            "marks behind a tab far in",
            false,
            half(" \t") + &half("? : "),
        ),
        (
            "spaces in what is dropped",
            true,
            format!("? [a]\n  b{}c\n", r(" ")),
        ),
        (
            "words in what is dropped",
            true,
            format!("? [a]\n  b{}c\n", r(" b\t")),
        ),
        (
            "lines that are dropped",
            true,
            format!("? [a]\n{}", r("  b \"c\" [d]\n")),
        ),
        ("hashes in a text", true, format!("a: {}", r("b#"))),
        ("colons in a text", true, format!("a: {}", r(":a"))),
        ("lone CR", true, format!("a: {}", r("\r b"))),
        (
            "a key twice, far apart",
            false,
            numbered(|it| format!("k{it}: value\n")) + "k0: a",
        ),
        ("long keys that start the same", true, {
            let long = "a".repeat(1_000);
            let count = (bytes / 1_010).max(1);
            (0..count).map(|it| format!("{long}{it}: b\n")).collect()
        }),
        ("whole numbers from the highest", true, {
            let count = bytes / 12;
            (0..count).rev().map(|it| format!("{it}: b\n")).collect()
        }),
        ("links", true, format!("a:\n{}", r("- \"[[b#c|d]]\"\n"))),
        (
            "links of Markdown",
            true,
            format!("a: [{}]", r("\"[b](c)\", ")),
        ),
        (
            "a link that is long",
            true,
            format!("a: \"[[{}]]\"", r("b")),
        ),
        (
            "brackets that are no link",
            true,
            format!("a: '{}'", r("[") + "]"),
        ),
        (
            "links below a long key",
            false,
            format!("? {}\n: [{}]", half("a"), half("'[[a]]', ")),
        ),
        (
            "a line for the end of the document",
            true,
            "a: b\n...\n".to_string() + &r("# c\n"),
        ),
    ]
}
