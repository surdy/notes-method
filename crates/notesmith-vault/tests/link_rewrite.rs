//! What renaming a note changes in the notes that link to it.

use notesmith_vault::{Move, Moved};

/// The note that was at `path` after `from` was renamed or moved to `to`, in a vault with these files.
fn rewritten(
    files: &[&str],
    from: &str,
    to: &str,
    path: &str,
    text: &str,
) -> Result<String, String> {
    let now = |path: &str| if path == from { to } else { path }.to_string();
    let moved = |path: &&str| Moved {
        from: Some(path.to_string()),
        to: Some(now(path)),
    };
    let files = Move::new(files.iter().map(moved).collect(), &[], &[]);
    let new = files.rewrite(&now(path), text)?;
    assert_eq!(new.links > 0, new.text != text, "{text:?}");
    match new.left {
        Some(reason) => Err(reason.to_string()),
        None => Ok(new.text),
    }
}

/// `Foo.md` becomes `New.md`, and `n.md` has the text.
fn check(text: &str, wanted: &str) {
    let files = ["Foo.md", "n.md", "Other.md", "Food.md", "Foo.png"];
    let new = rewritten(&files, "Foo.md", "New.md", "n.md", text);
    assert_eq!(new.as_deref(), Ok(wanted), "{text:?}");
}

#[test]
fn each_kind_of_link_keeps_its_form() {
    for (text, wanted) in [
        (
            "[[Foo]] [[foo|a]] ![[Foo#b|c]] [[Foo#^d]]",
            "[[New]] [[New|a]] ![[New#b|c]] [[New#^d]]",
        ),
        (
            "[[ Foo ]] [[Foo.md]] [[/Foo]] [[./Foo]]",
            "[[ New ]] [[New.md]] [[/New]] [[./New]]",
        ),
        (
            "[a](Foo.md) [a](<Foo.md>) [a](./Foo.md#b \"c\")",
            "[a](New.md) [a](<New.md>) [a](./New.md#b \"c\")",
        ),
        ("[a][r]\n\n[r]: Foo.md 'b'", "[a][r]\n\n[r]: New.md 'b'"),
        (
            "| [[Foo\\|a]] |\n|-|\n| [[Foo\\|b]] |",
            "| [[New\\|a]] |\n|-|\n| [[New\\|b]] |",
        ),
        (
            "%%[[Foo]]%%\n\n%%\n[[Foo]]\n%%",
            "%%[[New]]%%\n\n%%\n[[New]]\n%%",
        ),
        (
            "\u{feff}[[Foo]]\r\n\r\n a  \r\n[[Foo]]",
            "\u{feff}[[New]]\r\n\r\n a  \r\n[[New]]",
        ),
        (
            "- [ ] [[Foo]]\n> [!note] [[Foo]]\n# [[Foo]]",
            "- [ ] [[New]]\n> [!note] [[New]]\n# [[New]]",
        ),
    ] {
        check(text, wanted);
    }
}

#[test]
fn what_is_no_link_or_leads_elsewhere_stays() {
    for text in [
        "Foo [[Food]] [[Other]] [[Foo.png]] [[Foo x]] [[a/Foo]] [[#Foo]] [[Other|Foo]] [[]]",
        "`[[Foo]]` \\[[Foo]] $[[Foo]]$ <!-- [[Foo]] --> [a](https://b.c/Foo.md) [a](Foo%zz.md)",
        "```\n[[Foo]]\n```\n\n    [[Foo]]\n\n$$\n[[Foo]]\n$$\n\n<div>\n[[Foo]] <a href=\"Foo.md\">b</a>\n</div>",
        "---\na: Foo\nb: '`'\nFoo: \"[[Other]]\"\nd: [a](https://b.c/Foo.md)\n---\n",
        "---\na: [b\nc: '[[Foo]]'\n---\n",
        "",
    ] {
        check(text, text);
    }
}

#[test]
fn only_the_bytes_of_the_link_change_in_properties() {
    for (text, wanted) in [
        (
            "---\r\nz: \"[[Foo]]\"   # [[Foo]]\r\na: ['[[Foo|x]]',   b]\r\n\r\nc:    1.0\r\n---\r\n",
            "---\r\nz: \"[[New]]\"   # [[Foo]]\r\na: ['[[New|x]]',   b]\r\n\r\nc:    1.0\r\n---\r\n",
        ),
        (
            "---\na: see [[Foo]] and [[Other]], [[Foo]]\n---",
            "---\na: see [[New]] and [[Other]], [[New]]\n---",
        ),
        (
            "---\na: '[b](Foo.md#c)'\n---",
            "---\na: '[b](New.md#c)'\n---",
        ),
        (
            "---\na: '[b](<Foo.md>)'\n---",
            "---\na: '[b](<New.md>)'\n---",
        ),
        (
            "---\na: |\n  [[Foo]]\n  b [[Foo]]\n---",
            "---\na: |\n  [[New]]\n  b [[New]]\n---",
        ),
        (
            "---\na: >-\n  b\n  [[Foo]]\n---",
            "---\na: >-\n  b\n  [[New]]\n---",
        ),
        (
            "---\na: &b '[[Foo]]'\nc: *b\nd: {e: *b}\n---",
            "---\na: &b '[[New]]'\nc: *b\nd: {e: *b}\n---",
        ),
        (
            "---\n\"[[Foo]]\": '[[Foo]]'\n---",
            "---\n\"[[Foo]]\": '[[New]]'\n---",
        ),
        (
            "---\na: \"\\u0062 [[Foo]] \\\"\"\n---",
            "---\na: \"\\u0062 [[New]] \\\"\"\n---",
        ),
        ("---\na: [b\n---\n[[Foo]]", "---\na: [b\n---\n[[New]]"),
    ] {
        check(text, wanted);
    }
}

/// Such a note stays as it is, with all of its links, and the caller hears why.
#[test]
fn what_cannot_be_changed_is_named() {
    let files = ["Foo.md", "n.md"];
    // Behind `[[` in a plain text this would start a comment.
    let text = "---\na: b [[Foo]]\n---";
    assert!(rewritten(&files, "Foo.md", "x: y.md", "n.md", text).is_err());
    let deep = "> ".repeat(200_000) + "[[Foo]]";
    if let Ok(new) = rewritten(&files, "Foo.md", "New.md", "n.md", &deep) {
        assert!(new == deep || new.ends_with("[[New]]"));
    }
}

/// From what Obsidian does, but that a written folder stays (difference 32).
#[test]
fn a_link_leads_where_it_did() {
    let two = ["a/Foo.md", "b/Foo.md", "a/n.md", "b/n.md", "n.md"];
    let taken = ["a/Foo.md", "b/New.md", "a/n.md", "b/n.md", "n.md"];
    let root = ["Foo.md", "b/New.md", "b/n.md", "n.md"];
    for (files, from, to, path, text, wanted) in [
        (
            &two[..],
            "b/Foo.md",
            "b/New.md",
            "a/n.md",
            "[[Foo]] [[b/Foo]]",
            "[[Foo]] [[b/New]]",
        ),
        (
            &two,
            "b/Foo.md",
            "b/New.md",
            "b/n.md",
            "[[Foo]] [[a/Foo]] [[b/Foo]]",
            "[[New]] [[a/Foo]] [[b/New]]",
        ),
        (
            &two,
            "b/Foo.md",
            "b/New.md",
            "n.md",
            "[[Foo]] [[a/Foo]] [[b/Foo]]",
            "[[Foo]] [[a/Foo]] [[b/New]]",
        ),
        (
            &two,
            "b/Foo.md",
            "b/New.md",
            "b/Foo.md",
            "[[Foo]] [[a/Foo]]",
            "[[New]] [[a/Foo]]",
        ),
        (
            &taken,
            "a/Foo.md",
            "a/New.md",
            "a/n.md",
            "[[Foo]] [[New]]",
            "[[New]] [[b/New]]",
        ),
        (
            &taken,
            "a/Foo.md",
            "a/New.md",
            "b/n.md",
            "[[Foo]] [[New]]",
            "[[a/New]] [[New]]",
        ),
        (
            &taken,
            "a/Foo.md",
            "a/New.md",
            "n.md",
            "[[Foo]] [[New]] [a](a/Foo.md) [b](b/New.md)",
            "[[New]] [[b/New]] [a](a/New.md) [b](b/New.md)",
        ),
        (
            &root,
            "Foo.md",
            "New.md",
            "n.md",
            "[[Foo]] [[New]] [b](New.md)",
            "[[New]] [[b/New]] [b](b/New.md)",
        ),
        (
            &root,
            "Foo.md",
            "New.md",
            "b/n.md",
            "[[Foo]] [[New]] ",
            "[[New]] [[b/New]] ",
        ),
        // Only other capitals: the links led there already.
        (
            &["Foo.md", "n.md"],
            "Foo.md",
            "foo.md",
            "n.md",
            "[[Foo]] [[foo]] [[FOO|s]] [f](Foo.md)",
            "[[foo]] [[foo]] [[foo|s]] [f](foo.md)",
        ),
        // Moved, not renamed. From the top `../` leads to the top as well.
        (
            &two,
            "a/Foo.md",
            "c/Foo.md",
            "n.md",
            "[[Foo]] [[a/Foo]] [a](a/Foo.md)",
            "[[c/Foo]] [[c/Foo]] [a](c/Foo.md)",
        ),
        (
            &two,
            "a/n.md",
            "n2.md",
            "a/n.md",
            "[[Foo]] [b](../b/Foo.md)",
            "[[Foo]] [b](../b/Foo.md)",
        ),
    ] {
        let new = rewritten(files, from, to, path, text);
        assert_eq!(
            new.as_deref(),
            Ok(wanted),
            "{from} is {to}, in {path}: {text}"
        );
    }
}

#[test]
fn names_of_all_kinds() {
    let files = ["my notes/Old Name.md", "n.md"];
    for (name, wiki, address) in [
        ("A (b) & c", "A (b) & c", "A%20(b)%20&%20c"),
        ("a) b", "a) b", "a%29%20b"),
        ("100%", "100%", "100%25"),
        (
            "caf\u{e9} \u{1f600}",
            "caf\u{e9} \u{1f600}",
            "caf\u{e9}%20\u{1f600}",
        ),
        ("a &amp; b", "a &amp; b", "a%20&%61mp;%20b"),
        ("it's \"q\"", "it's \"q\"", "it's%20%22q%22"),
    ] {
        let text = "---\na: '[[Old Name]]'\nb: \"[[Old Name]]\"\n---\n[[Old Name]] [a](my%20notes/Old%20Name.md) [b](<my notes/Old Name.md>)";
        let to = format!("my notes/{name}.md");
        let new = rewritten(&files, "my notes/Old Name.md", &to, "n.md", text).unwrap();
        let single = wiki.replace('\'', "''");
        let double = wiki.replace('"', "\\\"");
        let head = format!(
            "---\na: '[[{single}]]'\nb: \"[[{double}]]\"\n---\n[[{wiki}]] [a](my%20notes/{address}.md) [b](<my notes/"
        );
        assert!(new.starts_with(&head), "{new}\n{head}");
        let again = rewritten(&["n.md", &to], &to, "my notes/Old Name.md", "n.md", &new);
        assert_eq!(again.as_deref(), Ok(text), "and back");
    }
}

/// Notes without the name are not parsed at all. So it must be found in each way to write it.
#[test]
fn a_name_is_found_however_it_is_written() {
    let files = ["Fjord kit.md", "n.md"];
    for (text, wanted) in [
        ("[[fJORD KIT]]", "[[New]]"),
        ("[a](Fjord%20kit.md)", "[a](New.md)"),
        ("[a](%46%6Aord%20kit.md)", "[a](New.md)"),
        ("[a](&#70;jord%20k&#x69;t.md)", "[a](New.md)"),
        ("[a](F&#106;ord%20kit.md)", "[a](New.md)"),
        ("[a](<Fjord kit.md>)", "[a](New.md)"),
        ("[[Fjord \u{212a}it]]", "[[New]]"),
        ("[[F\u{2060}jord]] [[kit]]", "[[F\u{2060}jord]] [[kit]]"),
    ] {
        let new = rewritten(&files, "Fjord kit.md", "New.md", "n.md", text).unwrap();
        // In angle brackets the form stays.
        let wanted = if text.contains('<') {
            "[a](<New.md>)"
        } else {
            wanted
        };
        assert_eq!(new, wanted, "{text}");
    }
    for link in [
        "[[\\x46jord kit|a]]",
        "[[Fjo\\\n  rd kit|a]]",
        "\\x5b[F\\u006aord\\x20k\\U00000069t|\\u0061]]",
    ] {
        let text = format!("---\na: \"\\u00e9 {link} \\\"\"\n---\n");
        let new = rewritten(&files, "Fjord kit.md", "New.md", "n.md", &text).unwrap();
        let start = link.find("[F").or(link.find("[\\x46")).unwrap();
        let end = link.find('|').unwrap();
        let wanted = format!("{}[New{}", &link[..start], &link[end..]);
        assert_eq!(new, text.replace(link, &wanted));
    }
    // Without letters from a to z.
    let files = ["日本.md", "n.md"];
    let new = rewritten(&files, "日本.md", "東京.md", "n.md", "[[日本]]").unwrap();
    assert_eq!(new, "[[東京]]");
}

/// With accents in the other form, a hard space and a `/` that is not written as one.
#[test]
fn folders_in_links_keep_their_bytes() {
    let files = ["caf\u{e9} x/a/Foo.md", "n.md", "Foo.md"];
    for folder in [
        "cafe\u{301} x/a/",
        "caf\u{e9}\u{a0}x/a/",
        "./cafe\u{301}\u{a0}x/a/",
    ] {
        for form in [
            "[[{}#h|b]]",
            "---\na: 'see [[{}|b]]'\n---\n",
            "[x](<{}.md#h>)",
        ] {
            let text = |name: &str| form.replace("{}", &format!("{folder}{name}"));
            let to = "caf\u{e9} x/a/New.md";
            let new = rewritten(&files, files[0], to, "n.md", &text("Foo"));
            assert_eq!(new, Ok(text("New")));
            // Another folder: what is the same in both stays, and so does the name.
            if !folder.starts_with('.') {
                let new = rewritten(
                    &files,
                    files[0],
                    "caf\u{e9} x/b/Foo.md",
                    "n.md",
                    &text("Foo"),
                );
                assert_eq!(new, Ok(text("Foo").replace("x/a/", "x/b/")));
            }
        }
    }
    let files = ["a b/Foo.md", "n.md", "Foo.md"];
    for folder in [
        "a%20b/",
        "a%20b&sol;",
        "a&#32;b&#47;",
        "a%20b&#x2F;",
        "&#97;%20b\\/",
        "/a%20b/",
        "&sol;a%20b&sol;",
    ] {
        let text =
            |name: &str| format!("[x]({folder}{name}.md#h \"title\")\n\n[y]: {folder}{name}.md");
        let new = rewritten(&files, files[0], "a b/New.md", "n.md", &text("Foo"));
        assert_eq!(new, Ok(text("New")));
    }
}

/// Such a link cannot say which of them it means, and is not changed. All others are.
#[test]
fn links_by_title_are_named_if_they_lead_elsewhere() {
    let moved = |from: &str, to: &str| Moved {
        from: Some(from.to_string()),
        to: Some(to.to_string()),
    };
    let titles = [
        ("Bar.md", "Alias"),
        ("long/Foo.md", "alias"),
        ("x/One.md", "Only"),
    ];
    let titles = titles.map(|(path, title)| (path.to_string(), title.to_string()));
    for (from, to, text, wanted, is_left) in [
        (
            "Bar.md",
            "longer/Bar.md",
            "[[alias]] [[/Bar]]",
            "[[alias]] [[longer/Bar]]",
            false,
        ),
        (
            "Bar.md",
            "longer/Bar.md",
            "[[ALIAS]] [[/Bar]]",
            "[[ALIAS]] [[longer/Bar]]",
            true,
        ),
        (
            "Bar.md",
            "Baz.md",
            "[[ALIAS]] [[Bar]]",
            "[[ALIAS]] [[Baz]]",
            false,
        ),
        (
            "x/One.md",
            "much/longer/One.md",
            "[[only]]",
            "[[only]]",
            false,
        ),
        // A file with this name comes first.
        (
            "Bar.md",
            "Only.md",
            "[[only]] [[Bar]]",
            "[[only]] [[Only]]",
            true,
        ),
    ] {
        let all = ["Bar.md", "long/Foo.md", "x/One.md", "n.md"];
        let all = all.map(|path| moved(path, if path == from { to } else { path }));
        let new = Move::new(all.to_vec(), &titles, &[])
            .rewrite("n.md", text)
            .unwrap();
        assert_eq!(new.text, wanted, "{from} is {to}");
        assert_eq!(new.left.is_some(), is_left, "{text}: {from} is {to}");
    }
}

/// Obsidian takes an address with a wrong `%` as it is in a property and in a picture, and a link in a text leads nowhere with one.
#[test]
fn addresses_with_a_wrong_percent_sign() {
    for old in ["100%", "a%zz b", "%C3", "x%ff%"] {
        let file = format!("{old}.md");
        let files = [file.as_str(), "n.md", "Foo.md", "pic%.png"];
        for form in [
            "---\na: '[x](<{}.md>)'\n---\n",
            "---\na: '[x [[Foo]]](<{}.md#h>)'\n---\n",
            "![x](<{}.md>)",
        ] {
            let text = |name: &str| form.replace("{}", name);
            let new = rewritten(&files, &file, "New.md", "n.md", &text(old));
            assert_eq!(new, Ok(text("New")));
            // What is in the text of such a link is none.
            let new = rewritten(&files, "Foo.md", "New.md", "n.md", &text(old));
            assert_eq!(new, Ok(text(old)));
        }
        let text = format!("[x](<{file}>)");
        let new = rewritten(&files, &file, "New.md", "n.md", &text);
        assert_eq!(new, Ok(text));
    }
    let text = "---\na: '[x](pic%.png)'\n---\n![](pic%.png)";
    let new = rewritten(&["pic%.png", "n.md"], "pic%.png", "b c.png", "n.md", text);
    assert_eq!(new, Ok(text.replace("pic%", "b%20c")));
}

/// In an address with a wrong `%`, what stands for a space, for one, is read as it is written, and there can be a file with that name.
#[test]
fn a_new_name_in_an_address_with_a_wrong_percent_sign() {
    let names = [
        ("b c", "b%20c"),
        ("b%c", "b%25c"),
        ("b(c", "b%28c"),
        ("b`c", "b%60c"),
        ("b\"c", "b%22c"),
        ("b\\c", "b%5Cc"),
        ("b>c", "b%3Ec"),
        ("b&amp;c", "b&%61mp;c"),
    ];
    for folder in ["100%", "a%zz", "%C3", "%ff/a b"] {
        for (name, code) in names {
            for ending in ["md", "png"] {
                let (from, to) = (
                    format!("{folder}/Foo.{ending}"),
                    format!("{folder}/{name}.{ending}"),
                );
                let literal = format!("{folder}/{code}.{ending}");
                let files = [from.as_str(), "n.md", "Other.md", &literal];
                let moved = |path: &&str| Moved {
                    from: Some(path.to_string()),
                    to: Some(if *path == from { &to } else { *path }.to_string()),
                };
                for with_others in [true, false] {
                    let files = &files[..if with_others { 4 } else { 3 }];
                    let files = Move::new(files.iter().map(moved).collect(), &[], &[]);
                    let property = format!("---\na: '[x](<{from}>)'\nb: '[[{from}]]'\n---\n");
                    let picture = format!("![x](<{from}>) and [[{from}]]");
                    for text in [property, picture] {
                        let new = files.rewrite("n.md", &text).unwrap();
                        // The other link in the same note is updated all the same.
                        let wanted = text.replace(&format!("[[{from}]]"), &format!("[[{to}]]"));
                        if new.left.is_some() {
                            assert_eq!((new.text, new.links), (wanted, 1), "{text}");
                        } else {
                            // Nothing in the name needs a code there.
                            let written = text.replace(&from, &to);
                            assert_eq!((new.text, new.links), (written, 2), "{text}");
                        }
                    }
                }
            }
        }
    }
    let text = "---\na: '[x](100%/Foo.md)'\n---\n![](100%/Foo.md) [[Foo]]";
    for files in [
        &["100%/Foo.md", "n.md", "100%/b%20c.md"][..],
        &["100%/Foo.md", "n.md"],
    ] {
        let moved = |path: &&str| Moved {
            from: Some(path.to_string()),
            to: Some(path.replace("Foo", "b c")),
        };
        let files = Move::new(files.iter().map(moved).collect(), &[], &[]);
        let new = files.rewrite("n.md", text).unwrap();
        assert!(new.left.is_some());
        assert_eq!(new.text, text.replace("[[Foo]]", "[[b c]]"));
    }
}
