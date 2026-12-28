//! `notesmith vault task-changes`, as a user runs it before tasks are read as in Obsidian.

use std::{collections::BTreeMap, fs, path::Path, process::Output, time::SystemTime};

use notesmith_config::{GlobalConfig, VaultRegistration};
use serde_json::{Value, json};
use tempfile::TempDir;

mod common;

const NOTES: [(&str, &str); 6] = [
    ("n.md", "---\na: b\n---\n- [ ] a\n* [x] b\n1. [!] c\n"),
    ("sub/q.md", "> - [ ] a\n> - [ ] b\n\n%%\n- [ ] c\n%%\n"),
    ("same.md", "- [ ] a\n- [x] b [due:: 2026-01-02]\n"),
    ("none.md", "word\n"),
    (".notesmith/templates/t.md", "* [ ] not a note\n"),
    (
        ".notesmith/vault.toml",
        "name = \"work\"\n[task_statuses]\n\"!\" = { label = \"Dropped\", group = \"done\" }\n",
    ),
];

/// A home folder with a vault `work` that is registered.
fn home() -> TempDir {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("vault");
    for (name, text) in NOTES {
        let file = path.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let mut config = GlobalConfig::default();
    config
        .vaults
        .insert("work".to_string(), VaultRegistration { path });
    let file = dir.path().join("config-home/notesmith/config.toml");
    config.save_to(&file).unwrap();
    dir
}

fn run(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    let mut command = common::notesmith(home);
    command.current_dir(cwd).args(["vault", "task-changes"]);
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
fn it_counts_by_reason_and_changes_nothing() {
    let home = home();
    let home = home.path();
    let before = files(home);
    let found = text(run(home, home, &["work", "--notes"]));
    let expected = "\
work: 4 notes
Tasks as Notesmith has counted them so far: 4
Tasks as in Obsidian: 7

New: 4, 2 of them open
      2  in a quote (2 open, in 1 note)
      1  in a numbered list, `1. [ ]` (0 open, in 1 note)
      1  with `*` or `+` instead of `-` (0 open, in 1 note)

Gone: 1, 1 of them open
      1  in a comment (1 open, in 1 note)

In both, but not the same: 0

Another line number: 1 task, because the lines of the properties count too

Notes and lines:
  n.md:5: new, with `*` or `+` instead of `-`
  n.md:6: new, in a numbered list, `1. [ ]`
  sub/q.md:1: new, in a quote
  sub/q.md:2: new, in a quote
  sub/q.md:5: gone, in a comment

Nothing was changed: this command only reads.
";
    assert_eq!(found, expected);
    // Neither in the vault nor in the folders of Notesmith: no index and no daemon.
    assert_eq!(files(home), before);
}

#[test]
fn a_vault_or_a_folder_can_be_named_in_every_way() {
    let home = home();
    let home = home.path();
    let vault = home.join("vault");
    let count = |cwd: &Path, args: &[&str]| -> (u64, u64, bool) {
        let args = [args, &["--format", "json"]].concat();
        let json: Value = serde_json::from_str(&text(run(home, cwd, &args))).unwrap();
        (
            json["tasks_so_far"].as_u64().unwrap(),
            json["tasks_as_in_obsidian"].as_u64().unwrap(),
            json["has_vault_config"].as_bool().unwrap(),
        )
    };
    let all = (4, 7, true);
    assert_eq!(count(home, &["work"]), all);
    assert_eq!(count(home, &["--vault", "work"]), all);
    // The only one there is.
    assert_eq!(count(home, &[]), all);
    assert_eq!(count(home, &["vault"]), all);
    assert_eq!(count(home, &[vault.to_str().unwrap()]), all);
    assert_eq!(count(&vault.join("sub"), &[]), all);
    // A folder in it has the statuses of the vault, too.
    assert_eq!(count(&vault, &["sub"]), (1, 2, true));

    // One that Notesmith does not know yet.
    let other = home.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("n.md"), "* [!] a\n").unwrap();
    assert_eq!(count(home, &["other"]), (0, 1, false));
    assert_eq!(count(home, &["--vault", "other"]), (0, 1, false));
    let found = text(run(home, home, &["other"]));
    assert!(
        found.contains("with `*` or `+` instead of `-` (1 open"),
        "{found}"
    );
    assert!(found.contains("There is no vault.toml"), "{found}");
    assert!(found.contains("add --notes"), "{found}");

    for args in [&["nothing"][..], &["n.md"], &["vault/n.md"]] {
        let output = run(home, home, args);
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty() && !output.stderr.is_empty());
    }
}

#[test]
fn json_has_the_same_numbers() {
    let home = home();
    let home = home.path();
    let found = text(run(home, home, &["work", "--notes", "--format", "json"]));
    let json: Value = serde_json::from_str(&found).unwrap();
    assert_eq!(
        json["gone"],
        json!([{ "reason": "in a comment", "tasks": 1, "open": 1, "notes": 1 }])
    );
    assert_eq!(json["other"], json!([]));
    assert_eq!(json["new"].as_array().unwrap().len(), 3);
    assert_eq!(json["other_line_number"], 1);
    let changes = json["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 5);
    assert_eq!(
        changes[4],
        json!({ "path": "sub/q.md", "line": 5, "change": "gone", "reason": "in a comment", "open": true })
    );
}

/// What cannot be compared is named and not left out in silence.
#[cfg(unix)]
#[test]
fn notes_that_cannot_be_read_are_told() {
    let home = home();
    let home = home.path();
    let vault = home.join("vault");
    fs::write(vault.join("bytes.md"), b"- [ ] a\xff\n").unwrap();
    let long = format!("- [ ] a\n{}", "\n".repeat((1 << 22) + 1));
    fs::write(vault.join("long.md"), long).unwrap();
    fs::write(vault.join("a\u{1b}[2J.md"), "* [ ] a\n").unwrap();
    let found = text(run(home, home, &["work", "--notes"]));
    for line in [
        "Tasks as Notesmith has counted them so far: 5",
        "Tasks as in Obsidian: 8",
        "Too large to be read as Obsidian does, and so without tasks: 1 note",
        // In the count of those that are gone, too, so that the sum is right.
        "Gone: 2, 2 of them open",
        "  long.md:1: gone, in a note that is too large to be read as Obsidian does",
        "Could not be read, and not counted: 1",
        "  bytes.md: could not be read",
        "  a\\u{1b}[2J.md:1: new, with `*` or `+` instead of `-`",
    ] {
        assert!(found.lines().any(|it| it == line), "{line}\n{found}");
    }
    assert!(
        found.contains("  long.md: without tasks, because "),
        "{found}"
    );
    assert!(!found.contains('\u{1b}'));
}

/// The index has other names for these. They are shown as it has them, and read where they are.
#[cfg(target_os = "linux")]
#[test]
fn notes_with_a_rewritten_name_count() {
    use std::os::unix::ffi::OsStrExt;
    let home = home();
    let home = home.path();
    let folder = home.join("names");
    fs::create_dir(&folder).unwrap();
    for name in [&b"back\\slash.md"[..], b"bytes\xff.md"] {
        let name = std::ffi::OsStr::from_bytes(name);
        fs::write(folder.join(name), "* [ ] a\n").unwrap();
    }
    let found = text(run(home, home, &["names", "--notes"]));
    for line in [
        "names: 2 notes",
        "New: 2, 2 of them open",
        "  back/slash.md:1: new, with `*` or `+` instead of `-`",
        "  bytes\u{fffd}.md:1: new, with `*` or `+` instead of `-`",
    ] {
        assert!(found.lines().any(|it| it == line), "{line}\n{found}");
    }
    assert!(!found.contains("\n\n\n"), "{found}");
}
