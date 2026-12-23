//! check-change.sh on real git histories, with changes that try to get around it.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const SCRIPT: &str = "tools/obsidian-parity/check-change.sh";
const RENDERER: &str = "crates/notesmith-html/src/lib.rs";
const KNOWN: &str = "test-fixtures/obsidian-parity/known-failures/current.txt";
const ACKNOWLEDGED: &str = "test-fixtures/obsidian-parity/acknowledged.txt";
const LOCK: &str = r#"
[[package]]
name = "notesmith-html"
version = "0.1.0"

[[package]]
name = "notesmith-parity"
version = "0.1.0"
dependencies = ["notesmith-html"]
"#;
/// Runs the comparison of the folder it is called in: the real one, except that the verdicts
/// are in a file.
const CARGO: &str = r#"#!/bin/sh
while [ "$1" != -- ]; do shift; done
shift
exec ./comparison "$@"
"#;
const COMPARISON: &str =
    "#!/bin/sh\nif [ \"$1\" = cases ]; then exec cat cases; fi\nexec \"$PARITY\" \"$@\"\n";

struct Repo {
    folder: TempDir,
    bin: TempDir,
}

impl Repo {
    fn new() -> Self {
        let repo = Self {
            folder: TempDir::new().unwrap(),
            bin: TempDir::new().unwrap(),
        };
        executable(&repo.bin.path().join("cargo"), CARGO);
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(SCRIPT);
        repo.write(SCRIPT, &fs::read_to_string(script).unwrap());
        repo.write("comparison", COMPARISON);
        repo.write("crates/notesmith-parity/Cargo.toml", "old");
        repo.write("Cargo.lock", LOCK);
        repo.write(RENDERER, "old");
        repo.write(KNOWN, "old");
        repo.write(ACKNOWLEDGED, "# What this is.\n");
        repo.write("cases", "pass x a :: 1\nfail x a :: 2\n");
        repo.run("git", &["init", "--quiet", "--initial-branch=main"]);
        repo.commit();
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let path: PathBuf = self.folder.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        executable(&path, text);
    }

    fn run(&self, program: &str, args: &[&str]) -> (bool, String) {
        let path = std::env::var("PATH").unwrap();
        let output = Command::new(program)
            .args(args)
            .current_dir(self.folder.path())
            .env("PATH", format!("{}:{path}", self.bin.path().display()))
            .env("PARITY", env!("CARGO_BIN_EXE_notesmith-parity"))
            .output()
            .unwrap();
        let text =
            String::from_utf8(output.stdout).unwrap() + &String::from_utf8(output.stderr).unwrap();
        (output.status.success(), text)
    }

    fn commit(&self) {
        let user = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let (ok, text) = self.run("git", &["add", "--all"]);
        assert!(ok, "{text}");
        let commit = ["-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "x"];
        let (ok, text) = self.run("git", &[&user[..], &commit].concat());
        assert!(ok, "{text}");
    }

    fn check(&self) -> (bool, String) {
        self.run(SCRIPT, &["HEAD^"])
    }

    /// As the workflow does it.
    fn check_from_base(&self) -> (bool, String) {
        let work = TempDir::new().unwrap();
        let base = work.path().join("base");
        let base = base.to_str().unwrap();
        let (ok, text) = self.run(
            "git",
            &["worktree", "add", "--quiet", "--detach", base, "HEAD^"],
        );
        assert!(ok, "{text}");
        self.run(&format!("{base}/{SCRIPT}"), &["HEAD^"])
    }
}

fn executable(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_change_cannot_switch_off_what_judges_it() {
    let repo = Repo::new();
    // This guard says yes to everything, and the comparison says that nothing changed.
    repo.write(
        "comparison",
        "#!/bin/sh\nif [ \"$1\" = cases ]; then exec cat cases; fi\n",
    );
    repo.write(RENDERER, "new");
    repo.write(KNOWN, "new");
    repo.commit();
    for (ok, text) in [repo.check(), repo.check_from_base()] {
        assert!(!ok);
        assert!(text.contains(&format!("parser: {RENDERER}")), "{text}");
        assert!(text.contains(&format!("judge: {KNOWN}")), "{text}");
    }

    repo.write(SCRIPT, "#!/bin/sh\n");
    repo.run("git", &["add", "--all"]);
    repo.run(
        "git",
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "--amend",
            "-m",
            "x",
        ],
    );
    assert!(repo.check().0, "nobody asked the state before");
    let (ok, text) = repo.check_from_base();
    assert!(!ok && text.contains(&format!("judge: {SCRIPT}")), "{text}");
}

#[test]
fn a_judge_answers_for_every_verdict_it_changes() {
    for (cases, changed) in [
        ("fail x a :: 1\nfail x a :: 2\n", "x a :: 1"),
        ("fail x a :: 2\n", "x a :: 1"),
        ("pass x a :: 1\npass x a :: 2\n", "x a :: 2"),
    ] {
        for (lines, expected) in [
            (String::new(), false),
            (format!("{changed}\n"), false),
            (format!("\n# Why.\n{changed}\n"), true),
            (format!("\n# Why.\n{changed}\nx a :: 3\n"), false),
        ] {
            let repo = Repo::new();
            repo.write(KNOWN, "new");
            repo.write("cases", cases);
            repo.write(ACKNOWLEDGED, &format!("# What this is.\n{lines}"));
            repo.commit();
            let (ok, text) = repo.check();
            assert_eq!(ok, expected, "{cases}{lines}{text}");
            assert!(text.contains(changed), "{text}");
        }
    }
}

#[test]
fn a_better_parser_needs_no_reason_and_neither_does_the_promotion() {
    let repo = Repo::new();
    repo.write(RENDERER, "new");
    repo.write("cases", "pass x a :: 1\npass x a :: 2\n");
    repo.commit();
    let (ok, text) = repo.check();
    assert!(ok, "{text}");
    repo.write(KNOWN, "new");
    repo.commit();
    let (ok, text) = repo.check();
    assert!(ok, "{text}");

    repo.write(RENDERER, "newer");
    repo.write("cases", "pass x a :: 2\n");
    repo.commit();
    let (ok, text) = repo.check();
    assert!(!ok && text.contains("x a :: 1"), "{text}");
}

#[test]
fn a_change_of_neither_side_is_left_alone() {
    let repo = Repo::new();
    repo.write("README.md", "new");
    repo.commit();
    let (ok, text) = repo.check();
    assert!(ok && text.contains("Neither"), "{text}");
}

#[test]
fn before_the_comparison_there_is_nothing_to_protect() {
    let repo = Repo::new();
    repo.run(
        "git",
        &["rm", "-r", "--quiet", "tools", "crates", "test-fixtures"],
    );
    repo.commit();
    repo.run("git", &["revert", "--no-commit", "HEAD"]);
    repo.commit();
    let (ok, text) = repo.check();
    assert!(ok && text.contains("no comparison before"), "{text}");
}
