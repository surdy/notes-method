//! `notesmith vault index-changes`, as a user runs it before notes are read as in Obsidian.

use std::{collections::BTreeMap, fs, path::Path, process::Output, time::SystemTime};

use serde_json::{Value, json};
use tempfile::TempDir;

mod common;

const NOTES: [(&str, &str); 4] = [
    (
        "n.md",
        "---\na: b\ntags: c\ne: '[f](g.md)'\n---\n[[a]] <!-- [[b]] #gone -->\n![c](d.png) #\u{fc}ber [e:: f]\n[g](mailto:h@i.de) [j](k%20l.md)\n",
    ),
    ("sub/same.md", "[[a|b]] ![[c]] #d [e:: f] [g](https://h)\n"),
    ("none.md", "word\n"),
    (".notesmith/templates/t.md", "<!-- [[not a note]] -->\n"),
];

fn home() -> TempDir {
    let dir = TempDir::new().unwrap();
    for (name, text) in NOTES {
        let file = dir.path().join("vault").join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    dir
}

fn run(home: &Path, args: &[&str]) -> Output {
    let mut command = common::notesmith(home);
    command.current_dir(home).args(["vault", "index-changes"]);
    command.args(args).output().unwrap()
}

fn text(output: Output) -> String {
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    String::from_utf8(output.stdout).unwrap()
}

/// Everything below a folder: what is in it, and when it was changed.
fn files(folder: &Path) -> BTreeMap<String, (Option<Vec<u8>>, SystemTime)> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let changed = fs::symlink_metadata(&path).unwrap().modified().unwrap();
        let content = path.is_file().then(|| fs::read(&path).unwrap());
        found.insert(path.display().to_string(), (content, changed));
        if path.is_dir() {
            found.extend(files(&path));
        }
    }
    found
}

#[test]
fn it_tells_what_is_lost_apart_from_what_is_new_and_changes_nothing() {
    let home = home();
    let home = home.path();
    let before = files(home);
    let found = text(run(home, &["vault", "--notes"]));
    let expected = "\
vault: 3 notes

Links, `[[a]]`: 3 so far, 2 as in Obsidian: 1 lost, 0 new, 0 not the same
      1  lost: in HTML (in 1 note)

Embeds, `![[a]]`: 1 so far, 2 as in Obsidian: 0 lost, 1 new, 0 not the same
      1  new: an image of the vault in Markdown, `![a](b.png)` (in 1 note)

Markdown links to files: 2 so far, 1 as in Obsidian: 0 lost, 0 new, 1 not the same
      1  other: says something else (in 1 note)

Links to elsewhere: 1 so far, 2 as in Obsidian: 0 lost, 0 new, 1 not the same
      1  other: of another kind (in 1 note)

Tags, once for each note: 2 so far, 2 as in Obsidian: 1 lost, 1 new, 0 not the same
      1  lost: in HTML (in 1 note)
      1  new: with letters beyond A to Z, or a digit at its start (in 1 note)

Inline fields, `[a:: b]`: 2 so far, 2 as in Obsidian: 0 lost, 0 new, 0 not the same

Properties, `a: b`: 3 so far, 3 as in Obsidian: 0 lost, 0 new, 0 not the same

Links in properties: 0 so far, 1 as in Obsidian: 0 lost, 1 new, 0 not the same
      1  new: written in a way that was not known (in 1 note)

Tags only in properties, once for each note: 0 so far, 1 as in Obsidian: 0 lost, 1 new, 0 not the same
      1  new: tags that are written in another way than as a list called `tags` (in 1 note)

Where they lead: 6 links could lead to a note, 2 otherwise than so far
      2  a link in Markdown to a note that is not there, for which nobody asked (in 1 note)

Another line number: 3 links, because the lines of the properties count too

Notes and lines:
  n.md:1: property link new, written in a way that was not known
  n.md:1: property tag new, tags that are written in another way than as a list called `tags`
  n.md:6: link lost, in HTML
  n.md:6: tag lost, in HTML
  n.md:7: embed new, an image of the vault in Markdown, `![a](b.png)`
  n.md:7: tag new, with letters beyond A to Z, or a digit at its start
  n.md:8: external link other, of another kind
  n.md:8: markdown link other, says something else
  n.md:1: a link in Markdown to a note that is not there, for which nobody asked
  n.md:8: a link in Markdown to a note that is not there, for which nobody asked

Nothing was changed: this command only reads.
";
    assert_eq!(found, expected);
    // Neither in the folder nor in those of Notesmith: no index and no daemon.
    assert_eq!(files(home), before);
}

#[test]
fn json_has_the_same_numbers() {
    let home = home();
    let output = text(run(home.path(), &["vault", "--format", "json", "--notes"]));
    let json: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(json["notes"], 3);
    assert_eq!(json["links"]["so_far"], 3);
    assert_eq!(json["links"]["as_in_obsidian"], 2);
    assert_eq!(
        json["links"]["lost"],
        json!([{ "reason": "in HTML", "count": 1, "notes": 1 }])
    );
    assert_eq!(json["links"]["new"], json!([]));
    assert_eq!(json["other_line_number"], 3);
    let first = json!({ "path": "n.md", "line": 6, "what": "links", "change": "lost", "reason": "in HTML" });
    assert_eq!(json["changes"][2], first);
}

#[test]
fn a_note_that_is_too_large_is_named() {
    let home = home();
    let many = "\n".repeat((1 << 22) + 1);
    fs::write(home.path().join("vault/large.md"), format!("[[a]]{many}")).unwrap();
    let found = text(run(home.path(), &["vault", "--notes"]));
    for line in [
        "      1  lost: in a note that is too large to be read as Obsidian does (in 1 note)",
        "Too large to be read as Obsidian does, and marked as unknown in the index: 1 note",
        "  large.md: unknown, because the note has too many lines to be parsed",
    ] {
        assert!(found.lines().any(|it| it == line), "{line}\n{found}");
    }
}

#[test]
fn a_note_that_is_too_deep_is_named() {
    let home = home();
    let deep = format!(
        "{}[[a]]{}",
        "[b </a> ".repeat(101),
        "](https://c)".repeat(101)
    );
    fs::write(home.path().join("vault/deep.md"), deep).unwrap();
    let found = text(run(home.path(), &["vault", "--notes"]));
    for line in [
        "      1  lost: in a note with a part that is nested too deep to be read (in 1 note)",
        "With a part that is nested too deep to be read, so that some may be missing, as the index says: 1 note",
        "  deep.md: some may be missing",
    ] {
        assert!(found.lines().any(|it| it == line), "{line}\n{found}");
    }
    assert!(!found.contains("is text for Obsidian"), "{found}");
    let output = text(run(home.path(), &["vault", "--format", "json", "--notes"]));
    let json: Value = serde_json::from_str(&output).unwrap();
    let of_deep = (
        &json["too_deep"],
        &json["too_deep_paths"],
        &json["too_large"],
    );
    assert_eq!(of_deep, (&json!(1), &json!(["deep.md"]), &json!(0)));
}

/// The index has them too, so without them the numbers would not be those of the index.
#[cfg(unix)]
#[test]
fn links_out_of_the_folder_are_counted_and_named() {
    use std::os::unix::fs::symlink;
    let home = home();
    let vault = home.path().join("vault");
    fs::write(home.path().join("far.md"), "[[a]]\n- [ ] b\n").unwrap();
    symlink("../far.md", vault.join("out.md")).unwrap();
    symlink("none.md", vault.join("in.md")).unwrap();
    // A folder is not entered.
    fs::create_dir(home.path().join("folder")).unwrap();
    fs::write(home.path().join("folder/b.md"), "[[a]]").unwrap();
    symlink("../folder", vault.join("folder")).unwrap();
    // It does not matter how the vault itself is reached.
    symlink("vault", home.path().join("other")).unwrap();
    for (command, name) in [
        ("index-changes", "vault"),
        ("index-changes", "other"),
        ("task-changes", "vault"),
    ] {
        let run = |args: &[&str]| {
            let mut run = common::notesmith(home.path());
            run.current_dir(home.path())
                .args(["vault", command, name, "--notes"]);
            text(run.args(args).output().unwrap())
        };
        let found = run(&[]);
        assert!(found.contains(": 5 notes\n"), "{found}");
        for line in [
            "Links to files outside of the folder, which are counted as in the index: 1 note",
            "  out.md: a link to a file outside",
        ] {
            assert!(found.lines().any(|it| it == line), "{line}\n{found}");
        }
        let json: Value = serde_json::from_str(&run(&["--format", "json"])).unwrap();
        assert_eq!(
            (&json["outside"], &json["outside_paths"]),
            (&json!(1), &json!(["out.md"]))
        );
    }
}
