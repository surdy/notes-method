//! End-to-end tests for the drop-folder ingest worker (ADR 0022, #263).
//!
//! Fixtures are generated in-memory (no checked-in binaries): `printpdf` builds
//! a text PDF and a hand-assembled zip builds a minimal valid EPUB, mirroring
//! `notesmith-document`'s own fixtures.

#[path = "../../notesmith-vault/tests/any_note/mod.rs"]
mod any_note;
#[path = "../../notesmith-vault/tests/any_value/mod.rs"]
mod any_value;

use any_note::{AnyNote, Dice};
use std::fs;
use std::io::Write;
use std::path::Path;

use chrono::{TimeZone, Utc};
use notesmith_ingest::{IngestWorker, ItemOutcome};

fn sample_pdf(lines: &[&str]) -> Vec<u8> {
    use printpdf::*;
    let (doc, page1, layer1) = PdfDocument::new("Fixture", Mm(210.0), Mm(297.0), "Layer 1");
    let font = doc.add_builtin_font(BuiltinFont::Helvetica).unwrap();
    let layer = doc.get_page(page1).get_layer(layer1);
    let mut y = 280.0;
    for line in lines {
        layer.use_text(*line, 14.0, Mm(20.0), Mm(y), &font);
        y -= 10.0;
    }
    doc.save_to_bytes().unwrap()
}

fn sample_epub(title: &str, author: &str, body_html: &str) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let mut buf = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();

        let opt = SimpleFileOptions::default();
        zip.start_file("META-INF/container.xml", opt).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();

        zip.start_file("OEBPS/content.opf", opt).unwrap();
        let opf = format!(
            r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title><dc:creator>{author}</dc:creator><dc:identifier id="id">urn:uuid:test</dc:identifier></metadata><manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#
        );
        zip.write_all(opf.as_bytes()).unwrap();

        zip.start_file("OEBPS/ch1.xhtml", opt).unwrap();
        let xhtml = format!(
            r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch1</title></head><body>{body_html}</body></html>"#
        );
        zip.write_all(xhtml.as_bytes()).unwrap();
        zip.finish().unwrap();
    }
    buf
}

fn write_raw(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn worker(root: &Path) -> IngestWorker {
    IngestWorker::new(root, "raw", "ingested")
        .with_now(Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap())
        .with_lock(root.join(".locks"), std::time::Duration::from_secs(60))
}

#[test]
fn happy_path_extracts_pdf_and_epub_keeping_raw_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(
        root,
        "raw/talk.pdf",
        &sample_pdf(&["Hello from the drop folder"]),
    );
    write_raw(
        root,
        "raw/book.epub",
        &sample_epub(
            "The Book",
            "An Author",
            "<h1>Chapter</h1><p>Body text here.</p>",
        ),
    );

    let report = worker(root).run().unwrap();

    assert_eq!(report.ingested(), 2, "both documents ingested");
    assert_eq!(report.failed(), 0);
    assert_eq!(report.unsupported(), 0);

    // Raw files kept in place (never moved/deleted).
    assert!(root.join("raw/talk.pdf").exists());
    assert!(root.join("raw/book.epub").exists());

    // Sidecar notes written under the notes dir with provenance frontmatter.
    let pdf_note = fs::read_to_string(root.join("ingested/talk.md")).unwrap();
    assert!(pdf_note.contains("source_path: raw/talk.pdf"));
    assert!(pdf_note.contains("source_type: pdf"));
    assert!(pdf_note.contains("source_hash: sha256:"));
    assert!(pdf_note.contains("status: ingested"));
    assert!(pdf_note.contains("page_count:"));

    let epub_note = fs::read_to_string(root.join("ingested/book.md")).unwrap();
    assert!(epub_note.contains("source_path: raw/book.epub"));
    assert!(epub_note.contains("source_type: epub"));
    assert!(epub_note.contains("status: ingested"));
    assert!(epub_note.contains("chapter_count:"));
    assert!(epub_note.contains("Body text here"));
}

#[test]
fn rerun_is_a_noop_when_content_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["stable content"]));

    worker(root).run().unwrap();
    let before = fs::read_to_string(root.join("ingested/talk.md")).unwrap();

    let report = worker(root).run().unwrap();
    assert_eq!(report.unchanged(), 1);
    assert_eq!(report.ingested(), 0);

    let after = fs::read_to_string(root.join("ingested/talk.md")).unwrap();
    assert_eq!(before, after, "unchanged note is not rewritten differently");
}

#[test]
fn changed_content_is_reingested() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["version one"]));
    worker(root).run().unwrap();

    // Replace the file's content in place.
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["version two changed"]));
    let report = worker(root).run().unwrap();

    assert_eq!(report.reingested(), 1);
    assert_eq!(report.unchanged(), 0);
    let note = fs::read_to_string(root.join("ingested/talk.md")).unwrap();
    assert!(note.contains("version two changed"));
}

#[test]
fn rename_moves_note_without_reextracting() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bytes = sample_pdf(&["portable content"]);
    write_raw(root, "raw/original.pdf", &bytes);
    worker(root).run().unwrap();
    assert!(root.join("ingested/original.md").exists());

    // Simulate a rename: same bytes at a new path, old path gone.
    fs::remove_file(root.join("raw/original.pdf")).unwrap();
    write_raw(root, "raw/renamed.pdf", &bytes);

    let report = worker(root).run().unwrap();
    assert_eq!(report.renamed(), 1);
    assert_eq!(report.ingested(), 0);
    assert_eq!(report.reingested(), 0);

    assert!(
        !root.join("ingested/original.md").exists(),
        "old note removed"
    );
    let note = fs::read_to_string(root.join("ingested/renamed.md")).unwrap();
    assert!(note.contains("source_path: raw/renamed.pdf"));
}

#[test]
fn unsupported_file_type_is_recorded_not_extracted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/notes.xyz", b"some bytes");

    let report = worker(root).run().unwrap();
    assert_eq!(report.unsupported(), 1);
    assert_eq!(report.ingested(), 0);

    let note = fs::read_to_string(root.join("ingested/notes.md")).unwrap();
    assert!(note.contains("status: unsupported"));

    // Re-run: unchanged, not retried.
    let report = worker(root).run().unwrap();
    assert_eq!(report.unchanged(), 1);
    assert_eq!(report.unsupported(), 0);
}

#[test]
fn malformed_document_degrades_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // A .pdf extension but garbage bytes: parser fails, batch continues.
    write_raw(root, "raw/broken.pdf", b"%PDF not really a pdf");
    write_raw(root, "raw/good.pdf", &sample_pdf(&["still works"]));

    let report = worker(root).run().unwrap();
    // The good file still ingests; the broken one is recorded (failed or
    // unsupported depending on how the parser classifies it), never panics.
    assert_eq!(
        report.ingested(),
        1,
        "good doc ingested despite bad sibling"
    );
    assert_eq!(report.failed() + report.unsupported(), 1);
    assert!(root.join("ingested/good.md").exists());
    assert!(root.join("ingested/broken.md").exists());
}

#[test]
fn orphaned_note_is_reported_when_raw_removed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["temporary"]));
    worker(root).run().unwrap();

    fs::remove_file(root.join("raw/talk.pdf")).unwrap();
    let report = worker(root).run().unwrap();

    assert_eq!(report.items.len(), 0, "no raw files to process");
    assert_eq!(report.orphaned, vec!["ingested/talk.md".to_string()]);
    // Note is reported, not deleted.
    assert!(root.join("ingested/talk.md").exists());
}

#[test]
fn missing_raw_dir_yields_empty_report() {
    let dir = tempfile::tempdir().unwrap();
    let report = worker(dir.path()).run().unwrap();
    assert!(report.items.is_empty());
    assert!(report.orphaned.is_empty());
}

#[test]
fn failed_document_is_retried_on_next_pass() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/broken.pdf", b"%PDF broken bytes");

    let first = worker(root).run().unwrap();
    // Only assert retry behavior when the parser classified it as a transient
    // failure (not a terminal "unsupported").
    if first.failed() == 1 {
        let note = fs::read_to_string(root.join("ingested/broken.md")).unwrap();
        assert!(note.contains("status: failed"));
        // Same bytes, same status: re-processed (still Failed), not skipped as
        // Unchanged, because failed notes are always retried.
        let second = worker(root).run().unwrap();
        assert_eq!(second.reingested() + second.failed(), 1);
        assert_eq!(second.unchanged(), 0);
    }
}

// ---------------------------------------------------------------------------
// Ingestion ledger (#264): per-vault append-only `raw/log.md`.
// ---------------------------------------------------------------------------

fn ledger_entries(root: &Path) -> Vec<String> {
    let log = fs::read_to_string(root.join("raw/log.md")).unwrap_or_default();
    log.lines()
        .filter(|l| l.starts_with("## ["))
        .map(str::to_string)
        .collect()
}

#[test]
fn ledger_records_one_entry_per_state_changing_action() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["Hello"]));
    write_raw(root, "raw/notes.xyz", b"some bytes");

    worker(root).run().unwrap();

    let entries = ledger_entries(root);
    assert_eq!(entries.len(), 2, "one greppable entry per processed file");
    let log = fs::read_to_string(root.join("raw/log.md")).unwrap();
    assert!(log.contains("## [2026-07-15T12:00:00Z] ingest"));
    assert!(log.contains("ingested/talk.md"));
    assert!(log.contains("status=ingested"));
    assert!(log.contains("source=raw/talk.pdf"));
    assert!(log.contains("hash="));
    assert!(log.contains("status=unsupported"));
    assert!(log.contains("source=raw/notes.xyz"));
}

#[test]
fn ledger_is_append_only_and_skips_steady_state_noops() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["Hello"]));

    worker(root).run().unwrap();
    let after_first = fs::read_to_string(root.join("raw/log.md")).unwrap();
    assert_eq!(ledger_entries(root).len(), 1);

    // Second pass: file unchanged -> Unchanged (noop) -> nothing appended.
    let report = worker(root).run().unwrap();
    assert_eq!(report.unchanged(), 1);
    let after_second = fs::read_to_string(root.join("raw/log.md")).unwrap();
    assert_eq!(
        after_first, after_second,
        "steady-state noop appends nothing and never rewrites prior entries"
    );
}

#[test]
fn ledger_appends_reingest_without_touching_prior_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["version one"]));
    worker(root).run().unwrap();
    let after_first = fs::read_to_string(root.join("raw/log.md")).unwrap();

    write_raw(root, "raw/talk.pdf", &sample_pdf(&["version two changed"]));
    worker(root).run().unwrap();

    let after_second = fs::read_to_string(root.join("raw/log.md")).unwrap();
    assert!(
        after_second.starts_with(&after_first),
        "prior ledger content preserved verbatim (append-only)"
    );
    assert_eq!(ledger_entries(root).len(), 2);
    assert!(after_second.contains("status=reingest"));
}

#[test]
fn ledger_is_never_ingested_and_delete_then_rerun_is_safe() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.pdf", &sample_pdf(&["Hello"]));
    assert_eq!(worker(root).run().unwrap().ingested(), 1);

    // The ledger itself is never treated as a raw input.
    let second = worker(root).run().unwrap();
    assert_eq!(
        second.items.len(),
        1,
        "only the pdf is processed, not log.md"
    );
    assert_eq!(second.unsupported(), 0);
    assert!(!root.join("ingested/log.md").exists());

    // Deleting the ledger and re-running is safe: already-ingested file is a
    // noop (no crash). A later state change cleanly resumes the ledger.
    fs::remove_file(root.join("raw/log.md")).unwrap();
    assert_eq!(worker(root).run().unwrap().unchanged(), 1);

    write_raw(root, "raw/two.pdf", &sample_pdf(&["second"]));
    worker(root).run().unwrap();
    let log = fs::read_to_string(root.join("raw/log.md")).unwrap();
    assert!(log.contains("ingested/two.md"));
    assert_eq!(
        ledger_entries(root).len(),
        1,
        "ledger resumed after deletion"
    );
}

#[test]
fn ledger_records_failed_or_unsupported_for_broken_input() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/broken.pdf", b"%PDF not a real pdf");

    let report = worker(root).run().unwrap();
    let log = fs::read_to_string(root.join("raw/log.md")).unwrap();
    if report.failed() == 1 {
        assert!(log.contains("status=failed"));
    } else {
        assert!(log.contains("status=unsupported"));
    }
    assert_eq!(ledger_entries(root).len(), 1);
}

fn note(root: &Path, name: &str) -> String {
    fs::read_to_string(root.join("ingested").join(name)).unwrap()
}

fn notes(root: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(root.join("ingested"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn each_document_has_a_note_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "ingested/report.md", b"My own note\n");
    write_raw(root, "raw/report.pdf", &sample_pdf(&["From the PDF"]));
    write_raw(
        root,
        "raw/report.epub",
        &sample_epub("Report", "Someone", "<p>From the EPUB</p>"),
    );

    let report = worker(root).run().unwrap();
    assert_eq!(report.ingested(), 2);
    assert_eq!(note(root, "report.md"), "My own note\n");
    for item in &report.items {
        let content = fs::read_to_string(root.join(item.note_path.as_ref().unwrap())).unwrap();
        assert!(
            content.contains(&format!("source_path: {}\n", item.source_path)),
            "{item:?}"
        );
    }
    let all = ["report (1).md", "report (2).md", "report.md"];
    assert_eq!(notes(root), all);

    // The next pass has nothing to do, and a new version goes into the same note.
    assert_eq!(worker(root).run().unwrap().unchanged(), 2);
    write_raw(root, "raw/report.pdf", &sample_pdf(&["The second version"]));
    let report = worker(root).run().unwrap();
    assert_eq!((report.reingested(), report.unchanged()), (1, 1));
    let item = report
        .items
        .iter()
        .find(|item| item.outcome == ItemOutcome::Reingested)
        .unwrap();
    let content = fs::read_to_string(root.join(item.note_path.as_ref().unwrap())).unwrap();
    assert!(content.contains("The second version"), "{content}");
    assert_eq!(notes(root), all);
    assert_eq!(note(root, "report.md"), "My own note\n");
}

#[test]
fn a_renamed_document_does_not_replace_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pdf = sample_pdf(&["The text"]);
    write_raw(root, "raw/draft.pdf", &pdf);
    worker(root).run().unwrap();
    write_raw(root, "ingested/final.md", b"My own note\n");

    fs::rename(root.join("raw/draft.pdf"), root.join("raw/final.pdf")).unwrap();
    let report = worker(root).run().unwrap();
    assert_eq!(report.renamed(), 1);
    assert_eq!(
        report.items[0].note_path.as_deref(),
        Some("ingested/final (1).md")
    );
    assert_eq!(notes(root), ["final (1).md", "final.md"]);
    assert_eq!(note(root, "final.md"), "My own note\n");
    assert!(note(root, "final (1).md").contains("The text"));

    // Only one of two files with that content can take the note along.
    fs::remove_file(root.join("raw/final.pdf")).unwrap();
    write_raw(root, "raw/a.pdf", &pdf);
    write_raw(root, "raw/final.pdf.pdf", &pdf);
    let report = worker(root).run().unwrap();
    assert_eq!((report.renamed(), report.ingested()), (1, 1));
    assert_eq!(notes(root), ["a.md", "final.md", "final.pdf.md"]);
    assert_eq!(worker(root).run().unwrap().unchanged(), 2);
}

/// As when somebody runs `ingest` while the daemon does.
#[test]
fn passes_at_the_same_time_make_one_note() {
    const PASSES: usize = 4;
    for _ in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for number in 0..5 {
            let text = format!("Talk {number}");
            write_raw(root, &format!("raw/{number}.pdf"), &sample_pdf(&[&text]));
        }
        let start = std::sync::Barrier::new(PASSES);
        std::thread::scope(|scope| {
            for _ in 0..PASSES {
                scope.spawn(|| {
                    start.wait();
                    worker(root).run().unwrap();
                });
            }
        });
        assert_eq!(notes(root), ["0.md", "1.md", "2.md", "3.md", "4.md"]);
    }
}

/// The scan does not enter a linked folder. Its notes must not add up.
#[cfg(unix)]
#[test]
fn a_note_in_a_linked_folder_is_updated() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(dir.path().join("elsewhere")).unwrap();
    write_raw(&root, "raw/talk.pdf", &sample_pdf(&["Hello"]));
    std::os::unix::fs::symlink("../elsewhere", root.join("ingested")).unwrap();
    for _ in 0..3 {
        worker(&root).run().unwrap();
    }
    assert_eq!(notes(&root), ["talk.md"]);
}

#[test]
fn a_note_keeps_what_the_user_added_when_its_document_is_renamed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bytes = sample_pdf(&["portable content"]);
    write_raw(root, "raw/original.pdf", &bytes);
    worker(root).run().unwrap();
    let old = root.join("ingested/original.md");
    let note = fs::read_to_string(&old).unwrap();
    let mine = note.replacen(
        "---\n",
        "---\n# mine\nproject: 'a'   # why\ntags: [x,  y]\n",
        1,
    ) + "\nMy text  \n\n\n";
    fs::write(&old, &mine).unwrap();

    for name in ["renamed", "again"] {
        let from = ["renamed", "original"][usize::from(name == "renamed")];
        let raw = |name: &str| root.join(format!("raw/{name}.pdf"));
        fs::rename(raw(from), raw(name)).unwrap();
        assert_eq!(worker(root).run().unwrap().renamed(), 1);
        assert!(!root.join(format!("ingested/{from}.md")).exists());

        // The title was the name of the file, until the user writes another one.
        let note = root.join(format!("ingested/{name}.md"));
        let text = fs::read_to_string(&note).unwrap();
        let mut lines = text.split_inclusive('\n');
        let title = lines.find(|line| line.starts_with("title:")).unwrap();
        if name == "renamed" {
            assert!(title.contains("renamed"), "{title}");
            fs::write(
                &note,
                text.replacen(title, "title: \"My title\" # own\n", 1),
            )
            .unwrap();
        } else {
            assert_eq!(title, "title: \"My title\" # own\n");
        }
    }

    let found = fs::read_to_string(root.join("ingested/again.md")).unwrap();
    // The same lines, except for those about the file and the time.
    let is_about_file = |line: &&str| {
        let names = [
            "source_path:",
            "source_mtime:",
            "ingested_at:",
            "updated:",
            "title:",
        ];
        names.iter().any(|name| line.starts_with(name))
    };
    let others = |text: &str| -> Vec<String> {
        let lines = text.split('\n').filter(|line| !is_about_file(line));
        lines.map(str::to_string).collect()
    };
    assert_eq!(others(&found), others(&mine));
    assert!(found.contains("\nsource_path: raw/again.pdf\n"));
    assert!(found.contains("\nsource_type: "));
}

#[test]
fn whatever_a_note_has_only_the_lines_about_its_document_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/old.pdf", &sample_pdf(&["portable content"]));
    worker(root).run().unwrap();
    let (old, new) = (root.join("ingested/old.md"), root.join("ingested/new.md"));
    let made = fs::read_to_string(&old).unwrap();
    let line = |name: &str| {
        let mut lines = made.lines();
        format!("{}\n", lines.find(|line| line.starts_with(name)).unwrap())
    };
    let (hash, read_at) = (line("source_hash:"), line("ingested_at:"));
    let own = [
        "source_path: raw/old.pdf # where\n",
        "title: Mine\n",
        "ingested_at: before\n",
        &line("source_mtime:"),
        &hash,
    ];
    let now = || chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let mut dice = Dice(0x1465);
    let mut done = 0;
    for _ in 0..300 {
        let note = AnyNote::new(&mut dice, &own, "");
        fs::write(&old, note.text()).unwrap();
        fs::rename(root.join("raw/old.pdf"), root.join("raw/new.pdf")).unwrap();
        let before = now();
        let report = worker(root).run().unwrap();
        let found = fs::read_to_string(&new).unwrap();
        if report.renamed() == 1 {
            assert!(!old.exists());
            let is_right = [before, now()].iter().any(|time| {
                let saved = note.saved(time);
                let saved = saved.replacen("raw/old.pdf", "raw/new.pdf", 1);
                let read_at = read_at.trim_end();
                found == saved.replacen("ingested_at: before", read_at, 1)
            });
            assert!(is_right, "{:?}\n{found:?}", note.text());
            done += 1;
        } else {
            assert!(!note.is_read_by_all(), "{:?}", note.text());
            assert_eq!(fs::read_to_string(&old).unwrap(), note.text());
        }
        fs::remove_file(&new).unwrap();
        fs::rename(root.join("raw/new.pdf"), root.join("raw/old.pdf")).unwrap();
    }
    assert!(done > 150, "{done}");
}

#[test]
fn whatever_the_value_was_a_note_that_followed_its_document_says_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/old.pdf", &sample_pdf(&["portable content"]));
    worker(root).run().unwrap();
    let (old, new) = (root.join("ingested/old.md"), root.join("ingested/new.md"));
    let made = fs::read_to_string(&old).unwrap();
    let text = |name: &str| any_value::value(&made, name).as_str().unwrap().to_string();
    let hash = text("source_hash");
    for key in ["ingested_at", "source_mtime", "title"] {
        for &(value, said) in any_value::OLD {
            let own = any_value::properties(key, value);
            let note = format!("---\n{own}source_path: raw/old.pdf\nsource_hash: {hash}\n---\nb");
            fs::write(&old, &note).unwrap();
            fs::rename(root.join("raw/old.pdf"), root.join("raw/new.pdf")).unwrap();
            let report = worker(root).run().unwrap();
            let found = fs::read_to_string(&new).unwrap();
            if report.renamed() == 0 {
                assert!(any_value::may_be_refused((value, said)), "{value:?}");
                assert_eq!(fs::read_to_string(&old).unwrap(), note);
            } else {
                assert_eq!(any_value::value(&found, "source_path"), "raw/new.pdf");
                match key {
                    // It is the user's.
                    "title" => assert_eq!(any_value::lines(&found, key), format!("{key}:{value}")),
                    _ => {
                        let wanted = format!("{:?}", text(key));
                        any_value::assert_is(&found, key, (value, said), &wanted);
                    }
                }
            }
            fs::remove_file(&new).unwrap();
            fs::rename(root.join("raw/new.pdf"), root.join("raw/old.pdf")).unwrap();
        }
    }
}

#[test]
fn a_note_that_cannot_follow_its_document_stays() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bytes = sample_pdf(&["portable content"]);
    write_raw(root, "raw/original.pdf", &bytes);
    worker(root).run().unwrap();
    let old = root.join("ingested/original.md");
    let hash = fs::read_to_string(&old).unwrap();
    let hash = hash
        .lines()
        .find(|line| line.starts_with("source_hash"))
        .unwrap();
    let mine = format!("---\n{{source_path: raw/original.pdf, {hash}}}\n---\nmine");
    fs::write(&old, &mine).unwrap();
    fs::rename(root.join("raw/original.pdf"), root.join("raw/new.pdf")).unwrap();

    let report = worker(root).run().unwrap();
    assert_eq!((report.renamed(), report.ingested()), (0, 1));
    assert_eq!(fs::read_to_string(&old).unwrap(), mine);
    let new = fs::read_to_string(root.join("ingested/new.md")).unwrap();
    assert!(new.contains("portable content"));
}

/// Put a new version of `raw/talk.pdf` there, and run a pass.
fn new_version(root: &Path, text: &str) -> notesmith_ingest::IngestReport {
    write_raw(root, "raw/talk.pdf", &sample_pdf(&[text]));
    worker(root).run().unwrap()
}

/// Change a note in `ingested` as the user does in any program.
fn edit(root: &Path, name: &str, change: impl Fn(String) -> String) -> String {
    let changed = change(note(root, name));
    fs::write(root.join("ingested").join(name), &changed).unwrap();
    changed
}

/// The lines without those that say when and from which file.
fn own_lines(note: &str) -> Vec<&str> {
    let names = ["source_hash:", "source_mtime:", "updated:", "text_hash:"];
    let is_ours = |line: &&str| names.iter().any(|name| line.starts_with(name));
    note.split('\n').filter(|line| !is_ours(line)).collect()
}

#[test]
fn a_changed_document_leaves_the_properties_of_the_user_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version one");
    let mine = edit(root, "talk.md", |note| {
        note.replacen("---\n", "---\n# mine\ntags: [a,  'b']   # why\n", 1)
            .replace("status: ingested", "status: 'reading' # now")
    });

    let report = new_version(root, "version two");
    assert_eq!((report.reingested(), report.kept()), (1, 0));
    let found = note(root, "talk.md");
    assert!(found.contains("version two") && !found.contains("version one"));
    let wanted = mine.replace("version one", "version two");
    assert_eq!(own_lines(&found), own_lines(&wanted));
    assert_eq!(notes(root), ["talk.md"]);
    assert_eq!(worker(root).run().unwrap().unchanged(), 1);
}

#[test]
fn a_text_of_the_user_stays_and_the_new_one_goes_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version one");
    let mine = edit(root, "talk.md", |note| note + "\nMy thoughts  \n\n\n");

    let report = new_version(root, "version two");
    assert_eq!((report.kept(), report.reingested()), (1, 0));
    let item = &report.items[0];
    assert_eq!(item.note_path.as_deref(), Some("ingested/talk.md"));
    let second = Some("ingested/talk (new text).md");
    assert_eq!(item.new_text_path.as_deref(), second);
    assert_eq!(own_lines(&note(root, "talk.md")), own_lines(&mine));
    let new = note(root, "talk (new text).md");
    assert!(new.contains("version two"));
    assert!(new.contains("belongs_to: '[[ingested/talk]]'\n"), "{new}");
    assert!(new.contains("new_text_from: raw/talk.pdf\n"), "{new}");
    assert!(!new.contains("source_path"), "{new}");
    let log = fs::read_to_string(root.join("raw/log.md")).unwrap();
    let last = log.lines().last().unwrap();
    assert!(
        last.contains("| ingested/talk.md | status=kept |"),
        "{last}"
    );
    assert!(last.ends_with("| new_text=ingested/talk (new text).md"));

    // Nothing more comes until the document changes, also not if the second note is deleted.
    let both = ["talk (new text).md", "talk.md"];
    assert_eq!(worker(root).run().unwrap().unchanged(), 1);
    assert_eq!(notes(root), both);
    fs::remove_file(root.join("ingested/talk (new text).md")).unwrap();
    let report = worker(root).run().unwrap();
    assert_eq!((report.unchanged(), report.items.len()), (1, 1));
    assert!(report.orphaned.is_empty());
    assert_eq!(notes(root), ["talk.md"]);

    // Nobody has changed the second note, so it gets the next text.
    new_version(root, "version three");
    assert_eq!(new_version(root, "version four").kept(), 1);
    assert_eq!(notes(root), both);
    let new = note(root, "talk (new text).md");
    assert!(new.contains("version four") && !new.contains("version three"));

    // After a change, it stays as well.
    let second = edit(root, "talk (new text).md", |note| note + "mine too\n");
    let report = new_version(root, "version five");
    let third = "talk (new text) (1).md";
    assert_eq!(
        report.items[0].new_text_path,
        Some(format!("ingested/{third}"))
    );
    assert_eq!(note(root, "talk (new text).md"), second);
    assert!(note(root, third).contains("version five"));
    assert_eq!(own_lines(&note(root, "talk.md")), own_lines(&mine));
    assert_eq!(worker(root).run().unwrap().unchanged(), 1);
    assert_eq!(notes(root).len(), 3);
}

#[test]
fn a_second_note_goes_on_belonging_to_a_renamed_document() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version one");
    edit(root, "talk.md", |note| note + "mine\n");
    new_version(root, "version two");

    fs::rename(root.join("raw/talk.pdf"), root.join("raw/new.pdf")).unwrap();
    let report = worker(root).run().unwrap();
    assert_eq!((report.renamed(), report.ingested()), (1, 0));
    assert!(
        report
            .orphaned
            .iter()
            .all(|note| !note.contains("new text"))
    );
    assert_eq!(notes(root), ["new.md", "talk (new text).md"]);
    let second = note(root, "talk (new text).md");
    assert!(second.contains("new_text_from: raw/new.pdf\n"), "{second}");
    assert!(second.contains("[[ingested/new]]"), "{second}");

    write_raw(root, "raw/new.pdf", &sample_pdf(&["version three"]));
    assert_eq!(worker(root).run().unwrap().kept(), 1);
    assert_eq!(notes(root).len(), 2);
    assert!(note(root, "talk (new text).md").contains("version three"));
    assert!(note(root, "new.md").ends_with("mine\n"));
}

#[test]
fn a_note_of_an_older_version_counts_as_changed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version one");
    let old = edit(root, "talk.md", |note| {
        let lines = note.split_inclusive('\n');
        lines.filter(|l| !l.starts_with("text_hash:")).collect()
    });
    assert_eq!(worker(root).run().unwrap().unchanged(), 1);
    assert_eq!(note(root, "talk.md"), old, "nothing to do, nothing saved");

    assert_eq!(new_version(root, "version two").kept(), 1);
    assert_eq!(own_lines(&note(root, "talk.md")), own_lines(&old));
    assert!(note(root, "talk (new text).md").contains("version two"));
}

#[test]
fn a_note_whose_properties_cannot_be_changed_stays_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mine = "---\n{source_path: raw/talk.pdf, source_hash: old}\n---\nmine";
    write_raw(root, "ingested/talk.md", mine.as_bytes());
    let report = new_version(root, "version two");
    assert_eq!(report.kept(), 1);
    // It only says which version is done, so the second note can go.
    let hash = format!("source_hash: {}", report.items[0].source_hash);
    assert_eq!(
        note(root, "talk.md"),
        mine.replace("source_hash: old", &hash)
    );
    let second = root.join("ingested/talk (new text).md");
    assert!(fs::read_to_string(&second).unwrap().contains("version two"));
    fs::remove_file(&second).unwrap();
    assert_eq!(worker(root).run().unwrap().unchanged(), 1);
    assert_eq!(notes(root), ["talk.md"]);

    // Here not even that can be written, as it would change another property.
    let mine = "---\nsource_path: raw/talk.pdf\nsource_hash: &h old\nb: *h\n---\nmine";
    edit(root, "talk.md", |_| mine.to_string());
    assert_eq!(new_version(root, "version three").kept(), 1);
    assert_eq!(note(root, "talk.md"), mine);
    assert_eq!(worker(root).run().unwrap().unchanged(), 1);
    assert_eq!(notes(root).len(), 2);
}

/// Nobody can say then whose note it is.
#[test]
fn a_note_that_does_not_name_its_document_any_more_is_not_touched() {
    for change in ["source_path: raw/other.pdf\n", "", "bad: [unterminated\n"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        new_version(root, "version one");
        let line = "source_path: raw/talk.pdf\n";
        let mine = edit(root, "talk.md", |note| {
            assert!(note.contains(line));
            note.replace(line, change) + "mine\n"
        });
        let report = new_version(root, "version two");
        assert_eq!((report.ingested(), report.kept()), (1, 0));
        assert_eq!(
            report.items[0].note_path.as_deref(),
            Some("ingested/talk (1).md")
        );
        assert_eq!(note(root, "talk.md"), mine);
        assert_eq!(worker(root).run().unwrap().unchanged(), 1);
    }
}

#[test]
fn a_long_name_has_room_for_a_second_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in ["a".repeat(245), "ä".repeat(125), "b".repeat(251)] {
        let raw = format!("raw/{name}.pdf");
        write_raw(root, &raw, &sample_pdf(&["version one"]));
        assert_eq!(worker(root).run().unwrap().ingested(), 1);
        let own = format!("{name}.md");
        edit(root, &own, |note| note + "mine\n");
        write_raw(root, &raw, &sample_pdf(&["version two"]));
        let report = worker(root).run().unwrap();
        assert_eq!(report.kept(), 1, "{report:?}");
        let second = report.items.iter().find_map(|it| it.new_text_path.clone());
        let second = second.unwrap();
        assert!(second.ends_with(" (new text).md"), "{second}");
        let text = fs::read_to_string(root.join(second)).unwrap();
        assert!(text.contains("version two"));
        assert!(note(root, &own).ends_with("mine\n"));
    }
}

#[test]
fn a_note_that_cannot_be_saved_holds_up_no_other_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version one");
    let mine = edit(root, "talk.md", |note| note + "mine\n");
    let path = root.join("ingested/talk.md");
    let set_read_only = |path: &Path, is_read_only| {
        let mut rights = fs::metadata(path).unwrap().permissions();
        rights.set_readonly(is_read_only);
        fs::set_permissions(path, rights).unwrap();
    };
    set_read_only(&path, true);
    write_raw(root, "raw/z.pdf", &sample_pdf(&["another"]));
    let report = new_version(root, "version two");
    assert_eq!((report.failed(), report.ingested()), (1, 1));
    let error = report.errors().next().unwrap().1;
    assert!(error.contains("ingested/talk.md is read-only"), "{error}");
    assert_eq!(note(root, "talk.md"), mine);
    assert_eq!(notes(root), ["talk.md", "z.md"]);
    let log = fs::read_to_string(root.join("raw/log.md")).unwrap();
    let line = log.lines().find(|line| line.contains("status=failed"));
    let line = line.unwrap();
    assert!(line.ends_with(&format!(" | reason={error}")), "{line}");

    // The same if its properties cannot say which version is done.
    set_read_only(&path, false);
    let fixed = "---\nsource_path: raw/talk.pdf\nsource_hash: &h old\nb: *h\n---\nmine";
    edit(root, "talk.md", |_| fixed.to_string());
    set_read_only(&path, true);
    assert_eq!(worker(root).run().unwrap().failed(), 1);
    assert_eq!(notes(root), ["talk.md", "z.md"]);
    // With a second note that is there already, there is nothing to write.
    set_read_only(&path, false);
    assert_eq!(worker(root).run().unwrap().kept(), 1);
    set_read_only(&path, true);
    assert_eq!(worker(root).run().unwrap().unchanged(), 2);

    set_read_only(&path, false);
    fs::remove_file(root.join("ingested/talk (new text).md")).unwrap();
    edit(root, "talk.md", |_| mine.clone());
    assert_eq!(worker(root).run().unwrap().kept(), 1);
    // A second note that is read-only stays, and a further one is made.
    let second = note(root, "talk (new text).md");
    set_read_only(&root.join("ingested/talk (new text).md"), true);
    assert_eq!(new_version(root, "version three").kept(), 1);
    assert_eq!(note(root, "talk (new text).md"), second);
    assert!(note(root, "talk (new text) (1).md").contains("version three"));
}

#[test]
fn a_note_with_the_name_of_the_second_one_is_not_touched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version one");
    edit(root, "talk.md", |note| note + "mine\n");
    write_raw(root, "ingested/talk (new text).md", b"My own note\n");
    let report = new_version(root, "version two");
    let second = Some("ingested/talk (new text) (1).md");
    assert_eq!(report.items[0].new_text_path.as_deref(), second);
    assert_eq!(note(root, "talk (new text).md"), "My own note\n");

    // Nor is one with the text of another document, also if nobody has changed it.
    let other = note(root, "talk (new text) (1).md").replace("raw/talk.pdf", "raw/other.pdf");
    fs::remove_file(root.join("ingested/talk (new text) (1).md")).unwrap();
    edit(root, "talk (new text).md", |_| other.clone());
    let report = new_version(root, "version three");
    assert_eq!(report.items[0].new_text_path.as_deref(), second);
    assert_eq!(note(root, "talk (new text).md"), other);
}

#[test]
fn a_new_document_that_was_broken_leaves_no_reason_behind() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_raw(root, "raw/talk.epub", b"broken epub");
    write_raw(root, "raw/talk2.pdf", b"%PDF broken bytes");
    let report = worker(root).run().unwrap();
    assert_eq!(report.failed() + report.unsupported(), 2);
    assert!(note(root, "talk.md").contains("\nreason: "));

    write_raw(
        root,
        "raw/talk.epub",
        &sample_epub("Talk", "A", "<p>whole</p>"),
    );
    write_raw(root, "raw/talk2.pdf", &sample_pdf(&["whole"]));
    assert_eq!(worker(root).run().unwrap().reingested(), 2);
    for name in ["talk.md", "talk2.md"] {
        let found = note(root, name);
        assert!(found.contains("whole") && found.contains("status: ingested\n"));
        assert!(!found.contains("reason"), "{found}");
    }
}

/// A file that cannot be read is tried in each pass. That must not save the note each time.
#[test]
fn a_document_that_stays_broken_saves_its_note_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version one");
    edit(root, "talk.md", |note| note + "mine\n");
    write_raw(root, "raw/talk.pdf", b"%PDF broken bytes");
    let report = worker(root).run().unwrap();
    assert_eq!(report.failed() + report.unsupported(), 1);
    let first = note(root, "talk.md");
    assert!(first.ends_with("mine\n") && first.contains("version one"));
    let later = Utc.with_ymd_and_hms(2026, 7, 16, 12, 0, 0).unwrap();
    worker(root).with_now(later).run().unwrap();
    assert_eq!(note(root, "talk.md"), first);
    assert_eq!(notes(root), ["talk.md"]);
}

/// The scan does not see such notes, so each pass finds them only when it wants to create one.
#[cfg(unix)]
#[test]
fn a_note_in_a_linked_folder_keeps_its_additions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(dir.path().join("elsewhere")).unwrap();
    fs::create_dir(&root).unwrap();
    std::os::unix::fs::symlink("../elsewhere", root.join("ingested")).unwrap();
    new_version(&root, "version one");
    let mine = edit(&root, "talk.md", |note| note + "mine\n");
    assert_eq!(worker(&root).run().unwrap().unchanged(), 1);
    assert_eq!(note(&root, "talk.md"), mine);
    for text in ["version two", "version three"] {
        assert_eq!(new_version(&root, text).kept(), 1);
        assert_eq!(worker(&root).run().unwrap().unchanged(), 1);
        assert_eq!(own_lines(&note(&root, "talk.md")), own_lines(&mine));
        assert!(note(&root, "talk (new text).md").contains(text));
        assert_eq!(notes(&root).len(), 2);
    }

    // If the note cannot say that this version is done, the second one does.
    let fixed = "---\nsource_path: raw/talk.pdf\nsource_hash: &h old\nb: *h\n---\nmine";
    edit(&root, "talk.md", |_| fixed.to_string());
    for _ in 0..2 {
        assert_eq!(worker(&root).run().unwrap().unchanged(), 1);
    }
    assert_eq!(notes(&root).len(), 2);
}

#[test]
fn passes_at_the_same_time_make_one_second_note() {
    // The second time, there is one already, with a name that nobody can guess.
    for round in 0..60 {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        new_version(root, "version one");
        let mine = edit(root, "talk.md", |note| note + "mine\n");
        let mut second = "talk (new text).md";
        if round % 2 == 1 {
            new_version(root, "version two");
            let path = |name| root.join("ingested").join(name);
            fs::rename(path(second), path("other.md")).unwrap();
            second = "other.md";
        }
        write_raw(root, "raw/talk.pdf", &sample_pdf(&["version three"]));
        let start = std::sync::Barrier::new(4);
        let done = std::sync::atomic::AtomicUsize::new(0);
        let is_moved = round % 4 == 2;
        std::thread::scope(|scope| {
            // The user gives it another name as soon as it is there.
            if is_moved {
                scope.spawn(|| {
                    let path = |name| root.join("ingested").join(name);
                    while done.load(std::sync::atomic::Ordering::Relaxed) < 4 {
                        let _ = fs::rename(path("talk (new text).md"), path("other.md"));
                    }
                });
            }
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    let report = worker(root).run().unwrap();
                    done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    // The one that made the second note can miss it. The next one finds it.
                    let is_known = |why: &str| is_moved && why.contains("not there any more");
                    let mut errors = report.errors();
                    assert!(errors.all(|(_, why)| is_known(why)), "{report:?}");
                });
            }
        });
        if is_moved && notes(root).contains(&"other.md".to_string()) {
            second = "other.md";
        }
        let mut wanted = [second, "talk.md"];
        wanted.sort();
        assert_eq!(notes(root), wanted);
        assert!(note(root, second).contains("version three"));
        assert_eq!(own_lines(&note(root, "talk.md")), own_lines(&mine));
    }
}

/// Somebody saves the note all the time while its document changes and gets other names.
#[test]
fn what_is_saved_during_a_pass_is_never_lost() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    new_version(root, "version 0");
    let done = AtomicBool::new(false);
    let saved = std::thread::scope(|scope| {
        let author = scope.spawn(|| {
            let mut saved = 0;
            while !done.load(Ordering::Relaxed) {
                for name in ["a", "b", "talk"] {
                    let path = format!("ingested/{name}.md").as_str().into();
                    let engine = notesmith_vault::NativeVaultEngine;
                    use notesmith_core::{VaultEngine, WriteResult};
                    let Ok(old) = engine.read(root, &path) else {
                        continue;
                    };
                    let changed = format!("{old}line {saved}.\n");
                    let hash = blake3::hash(old.as_bytes()).to_hex();
                    if let Ok(WriteResult::Written { .. }) =
                        engine.write(root, &path, Some(hash.as_str()), &changed)
                    {
                        saved += 1;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            saved
        });
        let mut raw = "talk";
        for number in 1..60 {
            let name = ["a", "b"][number % 2];
            let path = |name: &str| root.join(format!("raw/{name}.pdf"));
            if number % 3 == 0 {
                let text = format!("version {number}");
                fs::write(path(raw), sample_pdf(&[&text])).unwrap();
            } else if name != raw {
                fs::rename(path(raw), path(name)).unwrap();
                raw = name;
            }
            worker(root).run().unwrap();
        }
        done.store(true, Ordering::Relaxed);
        author.join().unwrap()
    });
    assert!(saved > 10, "{saved}");
    let all: String = notes(root).iter().map(|name| note(root, name)).collect();
    for number in 0..saved {
        assert!(all.contains(&format!("\nline {number}.\n")), "{number}");
    }
}
