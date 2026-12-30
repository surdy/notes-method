//! The links, tags and blocks of a note, as `parse_note` gives them to the index.

use notesmith_core::{LinkType, Note, SourcePosition, VaultName, VaultPath};
use notesmith_vault::{parse_note, syntax::count_from_body};

fn note(text: &str) -> Note {
    parse_note(&VaultName::new("v"), &VaultPath::new("a.md"), text)
}

fn kind(kind: &LinkType) -> &'static str {
    match kind {
        LinkType::WikiLink => "link",
        LinkType::Embed => "embed",
        LinkType::HeadingRef => "heading",
        LinkType::BlockRef => "block",
        LinkType::Anchor => "anchor",
        LinkType::MarkdownLink => "markdown",
        LinkType::ExternalLink => "external",
    }
}

fn links(text: &str) -> Vec<String> {
    let show = |it: &notesmith_core::Link| {
        let shown = it.display_text.as_deref();
        let shown = shown.map(|it| format!("|{it}")).unwrap_or_default();
        format!("{} {}{shown}", kind(&it.link_type), it.target)
    };
    note(text).links.iter().map(show).collect()
}

#[test]
fn each_kind_of_link() {
    for (text, wanted) in [
        ("[[a]]", "link a"),
        ("[[ a | b ]]", "link a|b"),
        ("[[a|]]", "link a|"),
        ("![[a.png|]]", "embed a.png|"),
        ("![](a.png)", "embed a.png|"),
        ("[[a/b.md]]", "link a/b.md"),
        ("[[a#b]]", "heading a"),
        ("[[a#b|c]]", "heading a|c"),
        ("[[a#^b]]", "block a"),
        ("[[#b]]", "anchor b"),
        ("![[a.png|100]]", "embed a.png|100"),
        ("![[a#b]]", "embed a#b"),
        ("![a](b.png)", "embed b.png|a"),
        ("[a](b.md)", "markdown b.md|a"),
        ("[a](b%20c.md#d)", "markdown b c.md#d|a"),
        ("[a](<b c.md> \"d\")", "markdown b c.md|a"),
        ("[*a* b](c.md)", "markdown c.md|*a* b"),
        ("[](a.md)", "markdown a.md|"),
        ("[a](https://b.c)", "external https://b.c|a"),
        ("[a](mailto:b@c.d)", "external mailto:b@c.d|a"),
        // As in a cell of a table, where a `|` alone would end it.
        ("| [[a\\|b]] |\n|---|", "link a|b"),
        ("%%[[a]]%%", "link a"),
        ("> - [[a]]", "link a"),
    ] {
        assert_eq!(links(text), [wanted], "{text}");
    }
    for none in [
        "`[[a]]`",
        "```\n[[a]]\n```",
        "    [[a]]",
        "$[[a]]$",
        "<!-- [[a]] -->",
        "<div>\n[[a]]\n</div>",
        "\\[[a]]",
        "https://b.c",
        "![a](https://b.c/d.png)",
        "[a][b]\n\n[b]: c.md",
        "---\na: \"[[b]]\"\n---",
    ] {
        assert_eq!(links(none), [""; 0], "{none}");
    }
    let several = "[[a]] ![[b]] [c](d.md) [[e]]\n![f](g.png)";
    let wanted = [
        "link a",
        "embed b",
        "markdown d.md|c",
        "link e",
        "embed g.png|f",
    ];
    assert_eq!(links(several), wanted);
}

#[test]
fn tags_are_those_of_the_text() {
    let tags = |text: &str| note(text).text_tags;
    let text = "#a \u{fc} #\u{fc}b/c-d_1 *#2e* %%#f%% ^[#g] #a";
    assert_eq!(tags(text), ["a", "\u{fc}b/c-d_1", "2e", "f", "g", "a"]);
    let none = "---\ntags: [a]\n---\n# b\n`#c` <!-- #d --> \\#e #1 f#g";
    assert_eq!(tags(none), [""; 0]);
    // Nothing else that can be a sign of anything is in it.
    assert_eq!(tags("a #b"), ["b"]);
}

#[test]
fn blocks_are_those_with_an_id() {
    let blocks = |text: &str| -> Vec<String> {
        let show = |it: notesmith_core::Block| {
            let id = it.block_id.unwrap();
            format!("{}:{}={}", it.position.line, id, it.content)
        };
        note(text).blocks.into_iter().map(show).collect()
    };
    let text = "a ^b\n\nc\n\n- d ^e\n- f\n\n> g\n\n^h\n";
    assert_eq!(blocks(text), ["1:b=a", "5:e=- d", "8:h=> g"]);
}

#[test]
fn places_count_from_the_file_or_from_the_text_below_the_properties() {
    let text = "---\na: b\n---\n\u{e9} [[c]] [d:: e]\n\nf ^g\n";
    let mut note = note(text);
    let places = |note: &Note| {
        [
            note.links[0].position,
            note.inline_fields[0].position,
            note.blocks[0].position,
        ]
    };
    let wanted = [(4, 3, 16, 5), (4, 9, 22, 7), (6, 1, 31, 4)];
    let position =
        |(line, column, offset, length)| SourcePosition::new(line, column, offset, length);
    assert_eq!(places(&note), wanted.map(position));
    count_from_body(&mut note, text);
    let wanted =
        wanted.map(|(line, column, offset, length)| (line - 3, column, offset - 13, length));
    assert_eq!(places(&note), wanted.map(position));
}

#[test]
fn a_note_that_is_refused_is_not_one_without_links() {
    let many = "\n".repeat((1 << 22) + 1);
    let refused = note(&format!("[[a]] #b [c:: d]{many}"));
    assert!(refused.links.is_empty() && refused.text_tags.is_empty());
    let reason = refused.links_unknown.as_deref().unwrap();
    assert!(reason.contains("too many lines"), "{reason}");
    assert_eq!(refused.tasks_unknown, refused.links_unknown);
    assert!(refused.body.starts_with("[[a]]"));
    // Nothing in it could be one, so nothing is unknown.
    assert_eq!(note(&many).links_unknown, None);
}

/// Links in links, which only `</a>` makes possible, have all of their text again, and at some point the library gives up. The tasks are known then.
#[test]
fn links_can_be_unknown_where_tasks_are_known() {
    let deep = format!("{}a{}\n\n", "[</a>".repeat(90), "](b)".repeat(90));
    let text = format!("- [ ] task\n\n{}", deep.repeat(1_000));
    let note = note(&text);
    assert_eq!((note.tasks.len(), note.tasks_unknown), (1, None));
    assert!(note.links.is_empty());
    assert!(note.links_unknown.unwrap().contains("too many links"));
}
