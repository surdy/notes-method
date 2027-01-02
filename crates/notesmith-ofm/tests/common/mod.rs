//! Texts that are hard on parsers. Some are only text to the parser today. They are here for the
//! syntax to come.

/// Each about `bytes` long.
pub fn all(bytes: usize) -> Vec<(&'static str, String)> {
    let repeated = [
        ("escapes", "\\a"),
        ("escaped markers", "\\*"),
        ("entities", "&lt"),
        ("entities of two characters", "&nGt;"),
        (
            "entities with long names",
            "&CounterClockwiseContourIntegral;",
        ),
        ("numbers", "&#1"),
        ("numbers that are none", "&#x;"),
        ("ampersands", "&"),
        ("ampersands and a letter", "&a"),
        ("names that are none", "&notABC"),
        ("names that are none, with an end", "&aaaaaa;"),
        ("lines that start with an entity", "&#32;\n"),
        ("addresses with an entity", "<a://&gt;> "),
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
        ("comments with text after the mark", "%%a\n"),
        ("comments in a line", "%%a%% b\n"),
        ("maths with text after the mark", "$$a\n- b\n\n"),
        ("marks that open no maths", "$$a $b\n"),
        ("maths", "$a$ #b "),
        ("maths without an end", "$a "),
        ("maths of two marks without an end", "$$$a "),
        ("maths in blocks", "$$\na\n$$\n"),
        ("maths of two marks", "$$a$$ "),
        ("maths in one letter", "$a$"),
        ("highlights", "==a== "),
        ("highlights without an end", "==a "),
        ("marks of highlights behind spaces", "==a ==b "),
        ("marks of highlights", "="),
        ("highlights over lines", "==a\nb== "),
        ("dollars", "$"),
        ("dollars that end nothing", "$a $1"),
        ("dollars in lines", "a $$\n"),
        ("maths over lines", "$a\nb$ "),
        ("maths in items", "- $$a\n"),
        ("maths in quotes", "> $$a\n\n"),
        ("dollars in emphasis", "*$a* "),
        ("marks that open no comment", "%%a %b\n"),
        ("comments in one line", "%%a%% "),
        ("comments behind each other", "a%%%%b\n"),
        ("percent signs", "%"),
        ("percent signs in lines", "a %%\n"),
        ("comments in items", "- %%a\n"),
        ("comments in quotes", "> %%a\n\n"),
        ("open emphasis", "_a "),
        ("open emphasis of all kinds", "**a *b __c _d ~~e "),
        ("emphasis of all kinds", "*a*b_c_**d**~~e~~"),
        ("emphasis that crosses", "*a_b**c__d~~e"),
        ("runs of three", "a***"),
        ("runs of four", "a****"),
        ("runs that end nothing", "*a** "),
        ("runs that grow and end nothing", "_a__ b___ "),
        ("underscores in a word", "_a"),
        ("markers with spaces", "* "),
        ("pairs of markers with spaces", "a ** "),
        ("escaped ends", "*a\\*"),
        ("escaped ends of a run", "**a\\***"),
        ("tildes with spaces", "a ~~ "),
        ("ends after a space", "~~a ~~ "),
        ("single tildes", "~a"),
        ("markers on their lines", "a\n_\n"),
        ("code that crosses emphasis", "*`*a`"),
        ("tags that cross emphasis", "*<b c='*'>"),
        ("open links", "[a]("),
        ("links", "[a](b)"),
        ("short links", "[](a)"),
        ("links with titles", "[a](b 'c')"),
        ("links in angle brackets", "[a](<b> \"c\") "),
        ("links with escapes", "[a](\\*\\*'\\*') "),
        ("links with entities", "[&lt](&lt;'&lt')"),
        ("links over lines", "[a](\nb\n'\n')\n"),
        ("links with emphasis", "*[a*](b)"),
        ("links that cross code", "[a`](b)`"),
        ("open addresses of links", "[a](<b"),
        ("open titles", "[a](b 'c"),
        ("open titles of all kinds", "[a](b 'c [a](b \"c [a](b (c "),
        ("titles that end twice", "[a](b 'c' "),
        ("titles that do not end the link", "[a](b 'c'd"),
        ("links with parentheses", "[a](b(c"),
        ("parentheses and spaces", "[a](b( "),
        ("spaces before a title", "[a](b   "),
        ("lines before a title", "[a](b\n\u{a0}"),
        ("links in links", "[a [b](c) "),
        ("links in links that a tag opens", "[a</a>"),
        ("tags in links", "[<a></a>](b)"),
        ("links that a tag closes", "<a b> [c](d) "),
        ("images", "![a](b)"),
        ("images of all parts", "![&lt;\\*](b 'c')"),
        ("open images in images", "![!["),
        ("images in links", "[![a](b)](c)"),
        ("references", "[a]"),
        ("references with labels", "[a][b]"),
        ("references without labels", "[a][]"),
        ("references of white space", "[ \u{a0} ]"),
        ("image references", "![a][b] "),
        ("open references", "[a]["),
        ("open definitions", "[a]: b\n[a"),
        ("definitions", "[a]: b\n"),
        ("definitions with titles", "[a]: b 'c'\n"),
        ("definitions and their references", "[a]: b\n\n[a]\n\n"),
        ("definitions with open titles", "[a]: b 'c\n\n"),
        ("definitions with late titles", "[a]: b\n'c\n\n"),
        ("definitions with open addresses", "[a]: <b\n\n"),
        ("definitions with open labels", "[a\n\n"),
        ("definitions with open brackets", "[a [b\n\n"),
        ("definitions in quotes", "> [a]: b\n\n"),
        ("footnotes", "[^a]^[b]"),
        ("references to footnotes", "[^a] "),
        ("references to footnotes in links", "[[^a]](b)"),
        ("labels of footnotes without an end", "[^a"),
        ("labels of footnotes in a word", "[^"),
        ("footnotes in the text", "a^[b] "),
        ("footnotes in footnotes", "^[^[a]] "),
        ("footnotes in the text without an end", "^[a "),
        ("empty footnotes", "^[]"),
        ("footnotes over lines", "^[a\nb]\n"),
        ("footnotes with code", "^[`a]`] "),
        ("footnotes behind backticks of tags", "<a b='`'>^[c]</a>"),
        ("footnotes behind code without an end", "^[a``"),
        ("definitions of footnotes", "[^a]: b\n"),
        ("definitions of footnotes apart", "[^a]: b\n\n"),
        ("definitions of footnotes with a list", "[^a]: - b\nc\n"),
        (
            "definitions of footnotes with blank lines",
            "[^a]: b\n\n\n    c\n",
        ),
        (
            "definitions of footnotes and their references",
            "[^a]: b\n\n[^a]\n\n",
        ),
        (
            "definitions of footnotes and definitions",
            "[^a]: b\n[c]: 'd\n",
        ),
        ("definitions of footnotes and open labels", "[^a]: b\n[c\n"),
        ("definitions of footnotes in quotes", "> [^a]: b\n\n"),
        ("definitions of footnotes in definitions", "[^a]: [^b]: c\n"),
        ("open wikilinks", "[[a "),
        ("open brackets", "["),
        ("open embeds", "![["),
        ("embeds of notes", "![[a]]"),
        ("embeds of files", "![[a.b|c|1x2]] "),
        ("wikilinks", "[[a]]"),
        ("wikilinks with all parts", "[[a#|b]]"),
        ("wikilinks with empty parts", "[[#|]] "),
        ("wikilinks that are not normal", "[[\u{a0}a\u{a0}b#|]]"),
        ("open images", "![a "),
        ("open tags", "<a b=\""),
        ("open links in HTML", "<a "),
        ("tags", "<a>"),
        ("tags with values", "<b c=d e='f'>"),
        ("open tags with names", "<a b c=d "),
        ("open values", "<a b='<a c=\""),
        ("values with U+00A0", "a <b c=\u{a0}d"),
        ("brackets", "<"),
        ("open end tags", "</a "),
        ("open comments", "<!-- "),
        ("comments of a dash", "a <!--b- "),
        ("open instructions", "a <?"),
        ("instructions", "a <?b?>"),
        ("instructions that share an end", "<?>"),
        ("instructions that end with U+2028", "a <?\u{2028}"),
        ("declarations", "a <!b c>"),
        ("character data", "a <![CDATA[b]]>"),
        ("open instructions of lines", "a <?\n"),
        ("open declarations", "a <!a b "),
        ("open declarations of spaces", "a <!a  "),
        ("open character data", "a <![CDATA["),
        ("open addresses", "<a://b"),
        ("open mail addresses", "<a@b"),
        ("open schemes", "<a"),
        ("addresses", "<a://b>"),
        ("addresses that end late", "<a://b "),
        ("blocks of HTML", "<p>\n\n"),
        ("blocks of a comment", "<!---->\n"),
        ("single tags", "<b>\n\n"),
        ("quotes", "> "),
        ("lists", "- "),
        ("empty items", "-\n"),
        ("callouts", "> [!a] b\n\n"),
        ("callouts of nothing", ">[! ]\n\n"),
        ("callouts with an icon", ">[!bug]-\n>b\n\n"),
        ("callouts with content", "> [!a|b]- c\n> d\n\n"),
        ("callouts in titles", "> [!a] "),
        ("marks of callouts", "[!a] "),
        ("marks of callouts in one quote", "> [!a] b\n"),
        ("marks of callouts without an end", "> [!a "),
        ("callouts in items", "- > [!a] b\n"),
        ("tasks", "- [ ] a\n"),
        ("tasks in each other", "- [ ] "),
        ("tasks with nothing", "- [x] \n"),
        ("tasks of two paragraphs", "- [x] a\n\n  b\n"),
        ("tasks with a definition", "- [ ] [a]: b\n"),
        ("boxes", "[ ] "),
        ("boxes that are none", "- [ ]a\n"),
        ("items of two paragraphs", "- a\n\n  b\n"),
        ("items with a list", "- a\n  - b\n"),
        ("quotes apart", ">\n\n"),
        ("nested emphasis", "*a **b "),
        ("block ids", "a ^b\n\n"),
        ("block ids of items", "- a ^b\n"),
        ("block ids alone", "a\n\n^b\n\n"),
        ("carets", " ^a"),
        ("tags of Obsidian", "#a"),
        ("tags of Obsidian, apart", "#a "),
        ("tags of Obsidian in links", "[#a](b)"),
        ("numbers that are no tags", " #1"),
        ("dollars before digits", "$1"),
        ("dollars that stay open", "a $b "),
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
        ("addresses without markers", "https://a.b "),
        ("tables", "|a|\n|-|\n\n"),
        ("tables without rows", "||\n|-\n\n"),
        ("tables in quotes", "> |a\n> |-\n> |b\n\n"),
        ("lines that are nearly a table", "|a|\n|-|b\n\n"),
        ("open addresses without markers", "https://a.b/"),
        ("open hosts", "www."),
        ("hosts that are none", "www.a_b"),
        ("hosts that end at once", "www.."),
        ("hosts in emphasis", "_www.a_"),
        ("hosts in strong", "__www.a_b__"),
        ("schemes", "https://"),
        ("schemes in capitals", "\\*HTTPS://"),
        ("names of mails", "a@"),
        ("names of mails that start emphasis", "_a@"),
        ("mails", "a@b.c "),
        ("mails without an end", "a@b.c-"),
        ("mails without a name", "@b.c"),
        ("entities before an `@`", "&copy@"),
        ("addresses with entities at the end", "www.a.b/&copy; "),
        ("addresses with parentheses", "www.a.b/(c)) "),
        ("addresses that parentheses end", "www.a.b/c)"),
        (
            "addresses that parentheses end, and others",
            "www.a.b/(c))*www.d.e*",
        ),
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
    for (name, marker) in [
        ("a run of stars", "*"),
        ("a run of underscores", "_"),
        ("a run of tildes", "~"),
        ("a run of escaped stars", "\\*"),
    ] {
        patterns.push((name, after("a ", marker)));
    }
    // The first ends at the end, and the others ask for it too.
    patterns.push(("emphasis of open emphasis", after("a ", "_a") + "_"));
    patterns.push((
        "strikethrough of open strikethrough",
        after("a ", "~~a ") + "b~~",
    ));
    patterns.push(("spaces after a star", after("a *", " ") + "*"));
    patterns.push(("lines after a star", after("a *", "\u{2028}\n") + "*"));
    let half = |text: &str| repeat(text, bytes / 2);
    for (name, start, text, end) in [
        ("parentheses after an address", "www.a.b/", ")", ""),
        (
            "words in parentheses after an address",
            "www.a.b/",
            "c)",
            "",
        ),
        ("marks after an address", "www.a.b/", ".", ""),
        ("a long host that is none", "", "www.", "a_b"),
        ("schemes and a host that is none", "", "https://www.", "a_b"),
        ("a host of underscores", "a ", "_www.a", "_"),
        ("a long mail that is none", "", "a.", "@b.c-"),
        ("a long mail of underscores", "", "_a", "@b.c-"),
        ("a long host of a mail that is none", "a@", "b.", "-"),
        ("a long name in an address", "www.a.b/&", "c", ";"),
    ] {
        patterns.push((name, after(start, text) + end));
    }
    patterns.push((
        "hosts in the name of a long mail that is none",
        half("www.") + "@" + &half("b.") + "-",
    ));
    patterns.push(("brackets that all end", half("[") + &half("]")));
    patterns.push(("links in each other", half("[") + &half("](a)")));
    patterns.push(("images in each other", half("![") + &half("](a)")));
    patterns.push((
        "links in each other that tags open",
        half("[</a>") + &half("](a)"),
    ));
    patterns.push(("references in each other", half("[") + &half("][a]")));
    patterns.push(("ends without a start", after("a", "](b)")));
    patterns.push((
        "parentheses in an address",
        format!("[a]({}{})", half("("), half(")")),
    ));
    patterns.push(("open parentheses in an address", after("[a](", "(")));
    patterns.push(("spaces in an address", after("[a](", " ") + "b)"));
    patterns.push(("spaces after an address", after("[a](b", " ") + "c)"));
    patterns.push((
        "lines after an address",
        after("a [a](b", "\u{2028}\n") + "c)",
    ));
    patterns.push((
        "links and one title at the end",
        after("a ", "[a](b 'c ") + "')",
    ));
    patterns.push((
        "links and one `>` at the end",
        after("a ", "[a](<b ") + ">)",
    ));
    patterns.push(("a long label", after("[", "a") + "]: b"));
    patterns.push((
        "a long label twice",
        format!("[{0}]: b\n\n[{0}]", half("\u{130}")),
    ));
    patterns.push(("spaces in a label", after("[a", " ") + "]: b"));
    patterns.push(("a definition of blank lines", after("[a]: b '", "\n") + "'"));
    patterns.push((
        "a definition of open lines",
        after("[a]: b 'c\n", " \n") + "' d",
    ));
    patterns.push((
        "definitions and one title at the end",
        after("", "[a]: b 'c\n\n") + "'",
    ));
    patterns.push((
        "definitions and one `>` at the end",
        after("", "[a]: <b\n\n") + ">",
    ));
    patterns.push((
        "definitions and one `]` at the end",
        after("", "[a\n\n") + "]: b",
    ));
    patterns.push(("references to one definition", after("[a]: b\n\n", "[a] ")));
    let start = "[^a]: b\n\n";
    patterns.push(("references to one footnote", after(start, "[^a] ")));
    patterns.push((
        "references in one footnote",
        after("^[", "[^a] ") + "]\n\n[^a]: b",
    ));
    patterns.push(("footnotes in each other", half("^[") + &half("]")));
    patterns.push(("lines of a footnote", after("a[^b]\n\n[^b]:", "\tc\n\n")));
    patterns.push((
        "lines right below a footnote",
        after("a[^b]\n\n[^b]: c\n", "[c\n"),
    ));
    patterns.push((
        "blank lines of a footnote",
        after("a[^b]\n\n[^b]: c\n", " \n"),
    ));
    patterns.push((
        "a long label of a footnote",
        format!("a[^{0}]\n\n[^{0}]: b", half("\u{130}")),
    ));
    patterns.push(("definitions with a long line", after("[^a]:", " [^b]:")));
    // All others have a name of their own.
    let mut names = String::new();
    for number in 0.. {
        if names.len() >= bytes {
            break;
        }
        names.push_str(&format!("[{number:x}]: b\n\n[{number:x}]\n\n"));
    }
    patterns.push(("definitions of many names", names));
    let line = "[</a>".repeat(90) + &"](a)".repeat(90) + "\n\n";
    patterns.push(("90 levels of links", repeat(&line, bytes)));
    // What is found is dropped, because of a mark at its end that belongs to something around it, or because
    // there is no level left. All that start later have the same end.
    let run = "*".repeat(400);
    for (name, start, end) in [
        ("dropped in a comment", "a %%", "%%"),
        ("dropped in a table", "a|b\n-|-\n", "|"),
        ("dropped in a highlight", "a ==", "=="),
        ("dropped at the last level", &*run, "a"),
    ] {
        for (part, end_of_part) in [
            ("<a@b", ">"),
            ("<x://", ">"),
            ("<!A ", ">"),
            ("<b ", ">"),
            ("<b c=d", ">"),
            ("<?", "?>"),
            ("<!--", "-->"),
            ("<![CDATA[", "]]>"),
            ("[a](", " 'c')"),
            ("[a](<", "> 'c')"),
            ("[a](b 'c ", "')"),
            ("![a](", " 'c')"),
            ("![a](b 'c ", "')"),
            ("[a](b(", ")".repeat(bytes / 6).as_str()),
            ("[", "](b)"),
            ("![", "](b)"),
            ("[a][", "]"),
            ("[[a", "]]"),
            ("`", "``"),
            ("www.a.b/", " "),
            ("https://a.b", " "),
            ("www.a.b/&", " "),
            ("a@b.c|", " "),
        ] {
            let rest = if start == run { &*run } else { "" };
            let text = after(start, part) + end + end_of_part + rest;
            let name = format!("{name}: {part}").leak();
            patterns.push((name, text));
        }
    }
    patterns.push(("100 levels of strong", repeat(&format!("a{run} "), bytes)));
    let line = format!("*a __b ~~c {run} d~~ e__ f*\n");
    patterns.push(("100 levels of strong in others", repeat(&line, bytes)));
    patterns.push(("cells without columns", after("|a\n|-\n", "|")));
    patterns.push(("cells with a letter", after("a|\n-|\n", "a|")));
    patterns.push(("escaped cells", after("a|\n-|\n", "\\|")));
    patterns.push(("empty rows", after("|a\n|-\n", "||\n")));
    patterns.push(("short rows", after("a|\n-|\n", "a|\n")));
    patterns.push(("rows from right to left", after("a|\n:-:|\n", "\u{5d0}|\n")));
    patterns.push((
        "rows with links",
        after("a|b|c\n-|-|-\n", "[a](b)|[[c|d]]\n"),
    ));
    patterns.push(("columns", half("|") + "\n" + &half("|-")));
    patterns.push(("rows in turns", after("", "a|\n-|\n|b|\n|-|\n")));
    patterns.push((
        "columns that are none",
        half("|") + "\n" + &half("|-") + "a",
    ));
    patterns.push(("a long name", after("a &", "a")));
    patterns.push(("a long number", after("a &#", "1") + ";"));
    patterns.push(("an address of entities", after("<a://", "&lt") + ">"));
    patterns.push(("an address of ampersands", after("<a://", "&") + ">"));
    patterns.push(("code with entities after its fence", after("```", "&lt")));
    patterns.push(("frontmatter without an end", after("---\n", "a: 1\n")));
    patterns.push(("fenced code without an end", after("```\n", "a\n")));
    patterns.push(("blank lines in code", after("```\n", "\n")));
    patterns.push(("a long line below", after("a\n", "=")));
    patterns.push(("a long line below, with an end", after("a\n", "-") + "a"));
    patterns.push(("a long line across", after("a\nb\n", "* ") + "a"));
    patterns.push(("a comment without an end", after("%%\n", "# a\n---\n")));
    patterns.push(("a comment of blank lines", after("%%\n", "\n")));
    patterns.push(("a comment of open links", after("%%\n", "[a](\n\n")));
    patterns.push(("a comment of open code", after("%%\n", "`a\n\n``")));
    patterns.push(("ends of comments", after("%%\n", "%%a\n")));
    patterns.push(("a tag without an end", after("a <b ", "c ")));
    patterns.push(("a tag of spaces", after("<b", " ")));
    patterns.push(("a tag of U+00A0", after("a <b c=", "\u{a0}")));
    patterns.push(("a value of U+00A0", after("a <b c=", "d\u{a0}")));
    patterns.push((
        "values that are apart by U+00A0",
        after("a <b c=d", "\u{a0}c=d"),
    ));
    patterns.push(("a comment without an end in HTML", after("<!--\n", "a\n\n")));
    patterns.push(("a script without an end", after("<script>\n", "</")));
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
    let line = "- ".repeat(100) + "a\n";
    patterns.push(("100 lists in each line", repeat(&line, bytes)));
    let line = "> [!a] ".repeat(100) + "b\n\n";
    patterns.push(("100 callouts in titles in each line", repeat(&line, bytes)));
    patterns.push(("a long kind", after("> [!", "\u{130}") + "] a"));
    patterns.push(("a long kind without an end", after("> [!", "a")));
    patterns.push((
        "a long kind of white space",
        after("> [!", "\u{a0}") + "] a",
    ));
    patterns.push(("a kind of sigmas", after("> [!", "Σ'") + "] a"));
    patterns.push(("a kind of sigmas far apart", after("> [!Σ", "'") + "Σ] a"));
    // In lower case they are longer.
    patterns.push(("a kind that grows", after("> [!Σ", "Ⱥ") + "] a"));
    patterns.push(("a title of white space", after("> [!a]", " ")));
    patterns.push(("items with two lists", repeat("- - a\n  * b\n", bytes)));
    patterns.push(("lists of one item", after("- a\n", "  - b\n  * c\n")));
    patterns.push(("empty lines of a callout", after("> [!a]- b\n", ">\n")));
    patterns.push((
        "definitions of a callout",
        after("> [!a]- b\n", "> [a]: b\n"),
    ));
    // Each is one level deeper, and there are as many as the square root of the length.
    let mut callouts = String::new();
    for depth in 1.. {
        if callouts.len() >= bytes {
            break;
        }
        callouts.push_str(&">".repeat(depth));
        callouts.push_str("[!a]\n");
    }
    patterns.push(("deep callouts", callouts));
    let line = "- [ ] ".repeat(100) + "a\n";
    patterns.push(("100 tasks in each line", repeat(&line, bytes)));
    patterns.push(("definitions of a task", after("- [ ] ", "[a]: b\n  ")));
    patterns.push(("paragraphs of a task", after("- [ ] ", "a\n\n  ")));
    let class = repeat("b ", bytes / 2);
    patterns.push((
        "embeds in code with a long class",
        format!(
            "<code class=\"{class}language-a\">{}",
            repeat("![[a]]", bytes / 2)
        ),
    ));
    patterns.push((
        "a value over many directions",
        after("<main title=\"a\n\n", "b\n\n"),
    ));
    patterns.push((
        "a value over directions that are typed",
        after("<main title='a\n\n", "b dir=\"auto\" ") + "'>",
    ));
    patterns.push((
        "a value over marks that are typed",
        after("<main title='a\n\n# b", "\" data-ns-heading=x") + "\n\nc'>",
    ));
    patterns.push((
        "values over directions in tags of their own",
        after("", "<i title='a\n\nb\n\n'>"),
    ));
    patterns.push((
        "typed directions in a tag",
        after("<main title=\"a\n\n\"", "b dir=\"auto\" "),
    ));
    patterns.push((
        "typed values behind an open one",
        after("<div x=\"\n\n\" ", "b=\"c\" "),
    ));
    patterns.push((
        "typed values without a text behind an open one",
        after("<div x=\"\n\n\" ", "b=\"\" "),
    ));
    patterns.push((
        "typed directions in values behind an open one",
        after("<div x=\"\n\n\" ", "b=' dir=\"auto\"' "),
    ));
    patterns.push((
        "values without an end over links",
        after("", "<i title=\"a\n\n[[b]]\n\n"),
    ));
    patterns.push((
        "texts beside a table",
        after("<table>", "b</td> </td><c></c>"),
    ));
    patterns.push(("elements beside a table", after("<table>", "<br> ")));
    patterns.push((
        "tables with something beside their cells",
        after("", "<table><b>a</b></table>"),
    ));
    patterns.push((
        "tables in what moves out of tables",
        after("", "<table><div>a"),
    ));
    patterns.push((
        "tables in cells with something beside them",
        after(
            "",
            "<table><i>a</i><td><table><i>b</i><td>c</table></table>",
        ),
    ));
    patterns.push((
        "items that stay in their tables",
        after("<li>", "<table><div><li>a<b></b>"),
    ));
    patterns
}

/// Here each level of blocks looks at all of the text again. The parser may refuse such a note, if it is
/// long.
pub fn deep(bytes: usize) -> Vec<(&'static str, String)> {
    let quotes = ">".repeat(100) + " a\n";
    let lists = "- ".repeat(100) + "a\n";
    let both = "> - ".repeat(100) + "a\n";
    let after = |start: &str, line: &str| format!("{start}{}", line.repeat(bytes / line.len()));
    vec![
        ("lazy lines below quotes", after(&quotes, "b\n")),
        ("lazy lines with a space", after(&quotes, " b\n")),
        ("lazy lines with a marker", after(&quotes, "*b\n")),
        ("lazy lines nearly across", after(&quotes, "***b\n")),
        ("lazy lines of a tag", after(&quotes, "<zz\n")),
        (
            "lazy lines of digits",
            after(&both, &("1".repeat(99) + "\n")),
        ),
        (
            "lazy lines of backticks",
            after(&both, &("`".repeat(98) + "a`\n")),
        ),
        ("lazy lines below lists", after(&lists, "b\n")),
        ("lazy lines below both", after(&both, "b\n")),
        ("indented lines below lists", after(&lists, "    b\n")),
        // Each of its marks starts a list, until there are too many, but only its end shows that.
        ("a long line that is no rule", after("", "* ") + "a *"),
    ]
}
