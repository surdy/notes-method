//! The guard on real git histories.

use notesmith_parity::candidates;
use notesmith_parity::guard::{self, Side, Touched, side, touched};
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const RENDERER: &str = "crates/notesmith-html/src/lib.rs";
const ADAPTER: &str = "crates/notesmith-parity/src/candidates/current.rs";
const RULES: &str = "crates/notesmith-parity/src/rules.rs";
const CAPTURE: &str = "test-fixtures/obsidian-parity/captures/v/html/strict-off/a.html";
const KNOWN: &str = "test-fixtures/obsidian-parity/known-failures/current.txt";

const PARITY: &str = "crates/notesmith-parity/Cargo.toml";
const REGISTRY: &str = "crates/notesmith-parity/src/candidates/mod.rs";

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
            PARITY,
            REGISTRY,
            "crates/notesmith-vault/src/parser.rs",
        ] {
            repo.write(path, "old");
        }
        repo.write("Cargo.toml", &manifest("\"0.36\"", "\"1\""));
        repo.write("Cargo.lock", &lock("1.0.0", "1.0.0"));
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

/// notesmith-html needs comrak, which needs entities. Only the comparison needs tokio.
fn lock(entities: &str, tokio: &str) -> String {
    let package = |name: &str, version: &str, needs: &str| {
        format!(
            "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n{}dependencies = [{needs}]\n\n",
            if name.starts_with("notesmith") {
                ""
            } else {
                "source = \"registry\"\nchecksum = \"1234\"\n"
            }
        )
    };
    "version = 4\n\n".to_string()
        + &package("comrak", "0.36.0", "\"entities\"")
        + &package("entities", entities, "")
        + &package("notesmith-html", "0.1.0", "\"comrak\"")
        + &package(
            "notesmith-parity",
            "0.1.0",
            "\"notesmith-html\", \"notesmith-vault\", \"tokio\"",
        )
        + &package("notesmith-vault", "0.1.0", "")
        + &package("tokio", tokio, "")
}

/// With another library, once it is there and once the comparison uses it.
fn lock_with_library(is_used: bool) -> String {
    let lock = lock("1.0.0", "1.0.0")
        + "[[package]]\nname = \"notesmith-ofm\"\nversion = \"0.1.0\"\ndependencies = [\"comrak\"]\n";
    if is_used {
        lock.replace(
            "\"notesmith-vault\", ",
            "\"notesmith-ofm\", \"notesmith-vault\", ",
        )
    } else {
        lock
    }
}

fn manifest(comrak: &str, tokio: &str) -> String {
    format!(
        "[workspace]\nmembers = [\"crates/notesmith-html\"]\n\n\
         [workspace.dependencies]\ncomrak = {comrak}\ntokio = {tokio}\n"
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
            "test-fixtures/obsidian-parity/waived.txt",
            "test-fixtures/obsidian-parity/waived/notes/a.md.html",
            "crates/notesmith-parity/src/known.rs",
            "tools/obsidian-parity/partial.py",
            "tools/obsidian-capture/capture.py",
            "tools/obsidian-fuzz/look.py",
            ".github/workflows/ci.yml",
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
    for path in [
        "crates/notesmith-html/src/tests/x.rs",
        "crates/notesmith-html/x/tests/x.rs",
    ] {
        let repo = Repo::new();
        repo.change(&[path, KNOWN]);
        assert!(!repo.touched("HEAD^", "HEAD").allowed(), "{path}");
    }
}

const LIBRARY: &str = "crates/notesmith-ofm/src/lib.rs";
const NEW_ADAPTER: &str = "crates/notesmith-parity/src/candidates/ofm.rs";
const NEW_KNOWN: &str = "test-fixtures/obsidian-parity/known-failures/ofm.txt";

#[test]
fn a_new_candidate_comes_in_two_changes() {
    let repo = Repo::new();
    repo.write("Cargo.lock", &lock_with_library(false));
    repo.change(&[LIBRARY, "README.md"]);
    assert_eq!(repo.touched("HEAD^", "HEAD"), Touched::default());
    repo.write("Cargo.lock", &lock_with_library(true));
    repo.change(&[NEW_ADAPTER, NEW_KNOWN, REGISTRY, PARITY]);
    let touched = repo.touched("HEAD^", "HEAD");
    assert!(touched.allowed());
    // It is still compared with the state before.
    assert_eq!((touched.parser.len(), touched.judge.len()), (1, 3));

    // From now on it is a candidate like any other.
    repo.write(NEW_ADAPTER, "newer");
    repo.write(NEW_KNOWN, "newer");
    repo.commit("both");
    assert!(!repo.touched("HEAD^", "HEAD").allowed());
}

#[test]
fn a_new_candidate_brings_nothing_else() {
    for more in [
        LIBRARY,
        RENDERER,
        ADAPTER,
        RULES,
        KNOWN,
        CAPTURE,
        "test-fixtures/obsidian-parity/known-failures/other.txt",
        "test-fixtures/obsidian-parity/acknowledged.txt",
        "tools/obsidian-parity/check-change.sh",
        "tools/obsidian-fuzz/fuzz.py",
    ] {
        let repo = Repo::new();
        repo.write("Cargo.lock", &lock_with_library(true));
        repo.change(&[NEW_ADAPTER, NEW_KNOWN, REGISTRY, PARITY, more]);
        assert!(!repo.touched("HEAD^", "HEAD").allowed(), "{more}");
    }
}

#[test]
fn a_candidate_goes_as_a_whole() {
    const ACKNOWLEDGED: &str = "test-fixtures/obsidian-parity/acknowledged.txt";
    for (removed, changed, allowed) in [
        (
            &[ADAPTER, KNOWN][..],
            &[REGISTRY, PARITY, ACKNOWLEDGED][..],
            true,
        ),
        (&[ADAPTER], &[REGISTRY, ACKNOWLEDGED], false),
        (&[KNOWN], &[ADAPTER, REGISTRY, ACKNOWLEDGED], false),
        (&[ADAPTER, KNOWN], &[REGISTRY, RULES], false),
        (&[ADAPTER, KNOWN], &[REGISTRY, RENDERER], false),
    ] {
        let repo = Repo::new();
        for path in removed {
            repo.git(&["rm", "--quiet", path]);
        }
        repo.change(changed);
        let touched = repo.touched("HEAD^", "HEAD");
        assert_eq!(touched.allowed(), allowed, "{removed:?} {changed:?}");
    }
}

#[test]
fn nothing_can_be_lost_before_there_is_a_comparison() {
    let repo = Repo::new();
    repo.git(&[
        "rm",
        "--quiet",
        "-r",
        "crates/notesmith-parity",
        "test-fixtures",
    ]);
    repo.commit("before");
    repo.change(&[RENDERER, ADAPTER, PARITY, RULES, CAPTURE, KNOWN]);
    assert!(repo.touched("HEAD^", "HEAD").allowed());
    repo.change(&["README.md"]);
    repo.write(RENDERER, "newer");
    repo.write(KNOWN, "newer");
    repo.commit("both");
    assert!(!repo.touched("HEAD^", "HEAD").allowed());
}

#[test]
fn a_lock_file_is_on_the_side_of_whoever_needs_what_changed() {
    let same = lock("1.0.0", "1.0.0");
    let checksum = |name: &str| {
        let start = same.find(&format!("name = \"{name}\"")).unwrap();
        same[..start].to_string() + &same[start..].replacen("1234", "5678", 1)
    };
    let unused = "[[package]]\nname = \"unused\"\nversion = \"1.0.0\"\nsource = \"registry\"\n";
    for (lock, parser, judge) in [
        (lock("1.0.1", "1.0.0"), 1, 0),
        (lock("1.0.0", "1.0.1"), 0, 1),
        (lock("1.0.1", "1.0.1"), 1, 1),
        (checksum("entities"), 1, 0),
        (checksum("tokio"), 0, 1),
        (same.clone() + unused, 0, 0),
        // Another dependency for the renderer, for the comparison from the parser's, and a
        // new one for the comparison.
        (
            same.replace("[\"comrak\"]", "[\"comrak\", \"tokio\"]"),
            1,
            1,
        ),
        (same.replace("\"tokio\"]", "\"entities\", \"tokio\"]"), 0, 0),
        (
            same.replace("\"tokio\"]", "\"tokio\", \"unused\"]") + unused,
            0,
            1,
        ),
        ("not toml [".into(), 1, 0),
    ] {
        let repo = Repo::new();
        repo.write("Cargo.lock", &lock);
        repo.commit("change");
        let touched = repo.touched("HEAD^", "HEAD");
        assert_eq!(
            (touched.parser.len(), touched.judge.len()),
            (parser, judge),
            "{lock}"
        );
    }
}

#[test]
fn whatever_the_parser_is_built_from_is_the_parser() {
    let (plain, one) = ("\"0.36\"", "\"1\"");
    for (file, text, parser) in [
        ("Cargo.toml", manifest(plain, "\"2\""), false),
        (
            "Cargo.toml",
            manifest(plain, "{ package = \"comrak\", version = \"1\" }"),
            true,
        ),
        (
            "Cargo.toml",
            manifest(plain, one).replace("notesmith-html\"]", "notesmith-html\", \"crates/new\"]"),
            false,
        ),
        (
            "Cargo.toml",
            manifest(plain, one) + "[profile.dev]\nopt-level = 1\n",
            true,
        ),
        (
            "Cargo.toml",
            manifest(plain, one) + "[patch.crates-io]\nentities = { path = \"x\" }\n",
            true,
        ),
        (".cargo/config.toml", "x".into(), true),
        ("rust-toolchain.toml", "x".into(), true),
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
fn every_candidate_and_every_crate_it_is_built_from_is_the_parser() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lock = std::fs::read_to_string(repository.join("Cargo.lock")).unwrap();
    let crates = guard::candidate_crates(&lock).unwrap();
    for name in [
        "notesmith-config",
        "notesmith-html",
        "notesmith-index",
        "notesmith-vault",
    ] {
        assert!(crates.contains(name), "{name}");
    }
    for name in &crates {
        // The guard looks for them there.
        assert!(
            repository.join(format!("crates/{name}/src")).is_dir(),
            "{name}"
        );
        let path = format!("crates/{name}/src/lib.rs");
        assert_eq!(side(&path, &crates), Some(Side::Parser), "{path}");
    }

    let folder = "crates/notesmith-parity/src/candidates";
    let mut files: Vec<_> = std::fs::read_dir(repository.join(folder))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "mod.rs")
        .collect();
    for file in &files {
        let path = format!("{folder}/{file}");
        assert_eq!(side(&path, &crates), Some(Side::Parser), "{path}");
    }
    let mut names: Vec<_> = candidates::all()
        .iter()
        .map(|one| format!("{}.rs", one.name()))
        .collect();
    files.sort();
    names.sort();
    assert_eq!(
        files, names,
        "a candidate lives in a file with its name, and every file is one"
    );
}

#[test]
fn only_new_fixtures_are_summed_up() {
    let repo = Repo::new();
    let capture = "test-fixtures/obsidian-parity/captures/gfm";
    let old: Vec<_> = (0..12)
        .map(|n| format!("{capture}/old-{n:02}.html"))
        .collect();
    for path in &old {
        repo.write(path, "old");
    }
    repo.commit("old");
    repo.git(&["switch", "-c", "topic"]);
    for path in &old[..6] {
        repo.write(path, "edited");
    }
    for path in &old[6..] {
        std::fs::remove_file(repo.0.path().join(path)).unwrap();
    }
    for n in 0..7 {
        repo.write(&format!("{capture}/html/strict-on/a/{n}.html"), "new");
        repo.write(&format!("tools/obsidian-parity/{n}"), "new");
        repo.write(&format!("crates/notesmith-html/src/new/{n}.rs"), "new");
    }
    for n in 0..5 {
        repo.write(
            &format!("test-fixtures/obsidian-parity/corpus/few/{n}.md"),
            "new",
        );
    }
    repo.commit("new");
    let touched = repo.touched("main", "topic");
    let mut lines = vec![format!("{capture}/ (7 new files)")];
    lines.extend(old);
    lines.extend((0..5).map(|n| format!("test-fixtures/obsidian-parity/corpus/few/{n}.md")));
    lines.extend((0..7).map(|n| format!("tools/obsidian-parity/{n}")));
    lines.sort();
    assert_eq!(guard::by_folder(&touched.judge, &touched.added), lines);
    let sources = (0..7).map(|n| format!("crates/notesmith-html/src/new/{n}.rs"));
    assert_eq!(
        guard::by_folder(&touched.parser, &touched.added),
        sources.collect::<Vec<_>>()
    );
}
