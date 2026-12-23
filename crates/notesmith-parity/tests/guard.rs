//! The guard on real git histories.

use notesmith_parity::guard::{PARSER, Touched, touched};
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const RENDERER: &str = "crates/notesmith-html/src/lib.rs";
const ADAPTER: &str = "crates/notesmith-parity/src/candidates/current.rs";
const RULES: &str = "crates/notesmith-parity/src/rules.rs";
const CAPTURE: &str = "test-fixtures/obsidian-parity/captures/v/html/strict-off/a.html";
const KNOWN: &str = "test-fixtures/obsidian-parity/known-failures/current.txt";

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(TempDir::new().unwrap());
        repo.git(&["init", "--quiet", "--initial-branch=main"]);
        for path in [
            RENDERER,
            ADAPTER,
            RULES,
            CAPTURE,
            KNOWN,
            "crates/notesmith-vault/src/parser.rs",
        ] {
            repo.write(path, "old");
        }
        repo.write("Cargo.toml", "comrak = \"0.36\"\ntokio = \"1\"\n");
        repo.write("Cargo.lock", &lock("0.36.0", "1.0.0"));
        repo.commit("base");
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    fn write(&self, path: &str, text: &str) {
        let path: PathBuf = self.0.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn change(&self, paths: &[&str]) -> String {
        for path in paths {
            self.write(path, "new");
        }
        self.commit("change")
    }

    fn touched(&self, base: &str, head: &str) -> Touched {
        touched(self.0.path(), base, head).unwrap()
    }
}

fn lock(comrak: &str, tokio: &str) -> String {
    format!(
        "version = 4\n\n[[package]]\nname = \"comrak\"\nversion = \"{comrak}\"\n\n\
         [[package]]\nname = \"tokio\"\nversion = \"{tokio}\"\n"
    )
}

#[test]
fn either_side_alone_is_allowed() {
    for paths in [
        &[
            RENDERER,
            "crates/notesmith-vault/src/parser.rs",
            ADAPTER,
            "README.md",
        ][..],
        &[RULES, CAPTURE, KNOWN, "README.md"],
        &["README.md"],
    ] {
        let repo = Repo::new();
        repo.change(paths);
        assert!(repo.touched("HEAD^", "HEAD").allowed(), "{paths:?}");
    }
}

#[test]
fn the_parser_with_anything_that_judges_it_is_refused() {
    for parser in [RENDERER, "crates/notesmith-vault/src/parser.rs", ADAPTER] {
        for judge in [
            RULES,
            CAPTURE,
            KNOWN,
            "crates/notesmith-parity/src/known.rs",
        ] {
            let repo = Repo::new();
            repo.change(&[parser, judge]);
            let touched = repo.touched("HEAD^", "HEAD");
            assert!(!touched.allowed());
            assert_eq!(touched.parser, [parser]);
            assert_eq!(touched.judge, [judge]);
        }
    }
}

#[test]
fn a_push_is_one_change_however_many_commits_it_has() {
    let repo = Repo::new();
    let before = repo.git(&["rev-parse", "HEAD"]);
    repo.change(&[RENDERER]);
    let after = repo.change(&[KNOWN]);
    assert!(repo.touched("HEAD^", "HEAD").allowed());
    assert!(!repo.touched(&before, &after).allowed());
}

#[test]
fn a_change_that_is_undone_in_the_same_push_does_not_count() {
    let repo = Repo::new();
    let before = repo.change(&[RENDERER]);
    repo.write(RENDERER, "newer");
    repo.commit("try");
    repo.git(&["revert", "--no-edit", "HEAD"]);
    let after = repo.change(&[KNOWN]);
    assert!(repo.touched(&before, &after).allowed());
}

#[test]
fn a_pull_request_answers_only_for_its_own_commits() {
    let repo = Repo::new();
    repo.git(&["checkout", "--quiet", "-b", "topic"]);
    repo.change(&[RENDERER]);
    repo.git(&["checkout", "--quiet", "main"]);
    let main = repo.change(&[KNOWN]);

    // Before main is merged in, after that, and as the merge commit GitHub makes.
    assert!(repo.touched("main", "topic").allowed());
    repo.git(&["checkout", "--quiet", "topic"]);
    repo.git(&["merge", "--quiet", "--no-edit", "main"]);
    assert_eq!(repo.touched("main", "topic").judge, [""; 0]);
    repo.git(&["checkout", "--quiet", "--detach", "main"]);
    repo.git(&["merge", "--quiet", "--no-ff", "--no-edit", "topic"]);
    assert_eq!(repo.git(&["rev-parse", "HEAD^1"]), main);
    let touched = repo.touched("HEAD^1", "HEAD");
    assert_eq!((touched.parser.len(), touched.judge.len()), (1, 0));

    repo.git(&["checkout", "--quiet", "topic"]);
    repo.change(&[CAPTURE]);
    assert!(!repo.touched("main", "topic").allowed());
}

#[test]
fn moving_a_file_away_counts_on_both_sides() {
    let repo = Repo::new();
    repo.git(&["mv", RENDERER, "crates/elsewhere.rs"]);
    repo.git(&["rm", "--quiet", KNOWN]);
    repo.commit("move");
    let touched = repo.touched("HEAD^", "HEAD");
    assert_eq!(
        (touched.parser, touched.judge),
        (vec![RENDERER.into()], vec![KNOWN.into()])
    );
}

#[test]
fn unusual_file_names_are_not_missed() {
    let repo = Repo::new();
    repo.change(&[
        "crates/notesmith-html/src/é \"x\"\n.rs",
        "test-fixtures/obsidian-parity/captures/ü.html",
    ]);
    assert!(!repo.touched("HEAD^", "HEAD").allowed());
}

#[test]
fn tests_of_the_parser_are_not_the_parser() {
    let repo = Repo::new();
    repo.change(&["crates/notesmith-vault/tests/x.rs", CAPTURE]);
    assert!(repo.touched("HEAD^", "HEAD").allowed());
}

#[test]
fn a_new_candidate_may_come_with_its_known_failures() {
    let repo = Repo::new();
    repo.git(&["rm", "--quiet", "-r", "crates/notesmith-html"]);
    let base = repo.commit("before there was one");
    repo.change(&[RENDERER, KNOWN]);
    assert!(repo.touched(&base, "HEAD").allowed());
    repo.write(RENDERER, "newer");
    repo.write(KNOWN, "newer");
    repo.commit("but only once");
    assert!(!repo.touched("HEAD^", "HEAD").allowed());
}

#[test]
fn another_version_of_a_parsing_dependency_is_a_change_to_the_parser() {
    for (file, text, parser) in [
        ("Cargo.lock", lock("0.37.0", "1.0.0"), true),
        ("Cargo.lock", lock("0.36.0", "1.0.1"), false),
        (
            "Cargo.toml",
            "comrak = { version = \"0.36\", features = [] }\ntokio = \"1\"\n".into(),
            true,
        ),
        (
            "Cargo.toml",
            "comrak = \"0.36\"\ntokio = \"2\"\n".into(),
            false,
        ),
    ] {
        let repo = Repo::new();
        repo.write(file, &text);
        repo.change(&[KNOWN]);
        assert_eq!(
            !repo.touched("HEAD^", "HEAD").allowed(),
            parser,
            "{file}: {text}"
        );
    }
}

#[test]
fn an_unknown_starting_point_is_an_error() {
    let repo = Repo::new();
    for base in [
        "0000000000000000000000000000000000000000",
        "nosuchbranch",
        "",
    ] {
        assert!(touched(repo.0.path(), base, "HEAD").is_err());
    }
    repo.git(&["checkout", "--quiet", "--orphan", "other"]);
    repo.commit("unrelated");
    assert!(touched(repo.0.path(), "main", "other").is_err());
}

#[test]
fn every_path_of_the_parser_exists() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for path in PARSER {
        assert!(repository.join(path).exists(), "{path}");
    }
}
