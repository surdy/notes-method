//! What the index has of the links and tags in the text of a note.

use notesmith_core::{VaultName, VaultPath};
use notesmith_index::VaultCache;
use notesmith_vault::parse_note;

fn index(notes: &[(&str, &str)]) -> VaultCache {
    let vault = VaultName::new("v");
    let notes: Vec<_> = notes
        .iter()
        .map(|(path, text)| parse_note(&vault, &VaultPath::new(*path), text))
        .collect();
    let cache = VaultCache::open_in_memory().unwrap();
    cache.reindex("v", &notes).unwrap();
    cache
}

/// The columns of each row as text, with `-` for NULL.
fn rows(cache: &VaultCache, sql: &str) -> Vec<String> {
    let conn = cache.connection();
    let mut select = conn.prepare(sql).unwrap();
    let columns = select.column_count();
    let rows = select.query_map([], |row| {
        let of = |at| row.get::<_, Option<String>>(at);
        let cells = (0..columns).map(|at| Ok(of(at)?.unwrap_or("-".to_string())));
        Ok(cells.collect::<rusqlite::Result<Vec<_>>>()?.join(" "))
    });
    rows.unwrap().map(Result::unwrap).collect()
}

#[test]
fn links_with_their_targets_and_lines() {
    let text = "---\na: b\n---\n[[b]] [[b#c]] ![[b#c]] [[#d]] ![[#d]]\n[e](b.md) [f](https://g)\n[[h]] <!-- [[i]] -->\n![j](k.png) ![[l.png]]\n";
    let cache = index(&[("a.md", text), ("b.md", "# c")]);
    let links =
        "SELECT kind, target_path, raw_target, CAST(line_number AS TEXT) FROM links ORDER BY rowid";
    let wanted = [
        "wikilink b b 4",
        "heading_ref b b 4",
        "embed b b#c 4",
        "anchor - d 4",
        "embed - #d 4",
        "markdown_link b.md b.md 5",
        "external_link - https://g 5",
        "wikilink h h 6",
        "embed k.png k.png 7",
        "embed l.png l.png 7",
    ];
    assert_eq!(rows(&cache, links), wanted);
    // The embed of a part leads to its note, so it is not one of these. Nor is an image in Markdown,
    // because nobody has looked for its file.
    let dangling = "SELECT raw_target FROM v_dangling_links";
    assert_eq!(rows(&cache, dangling), ["h", "l.png"]);
}

#[test]
fn tags_of_the_text_and_of_the_properties() {
    let text = "---\ntags: [one, two]\n---\n#two #\u{fc}ber #a/b #a/b `#c` <!-- #d -->\n";
    let cache = index(&[("a.md", text)]);
    let tags = rows(&cache, "SELECT tag FROM tags ORDER BY tag");
    assert_eq!(tags, ["a/b", "one", "two", "\u{fc}ber"]);
}

#[test]
fn a_note_that_is_too_large_says_that_its_links_are_unknown() {
    let large = format!("[[b]] #c{}", "\n".repeat((1 << 22) + 1));
    let deep = format!(
        "{}[[x]]{}\n\n[[y]]",
        "[a </a> ".repeat(101),
        "](https://b)".repeat(101)
    );
    let cache = index(&[("a.md", &large), ("b.md", "[[c]]"), ("d.md", &deep)]);
    let unknown = "SELECT path, links_unknown FROM v_notes ORDER BY path";
    let wanted = [
        "a.md the note has too many lines to be parsed",
        "b.md -",
        "d.md a part of the note is nested too deep to be read",
    ];
    assert_eq!(rows(&cache, unknown), wanted);
    // What was found of the last one is there.
    let links = "SELECT source_path, raw_target FROM v_dangling_links ORDER BY source_path";
    assert_eq!(rows(&cache, links), ["b.md c", "d.md y"]);
}
