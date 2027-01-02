//! Each end that a pass can have for a document: what is written, and what the report and the ledger say.

use std::cell::Cell;
use std::fs;
use std::path::Path;

use super::*;

struct Vault(tempfile::TempDir);

/// What a pass said about its only document.
struct Said {
    item: IngestItem,
    orphaned: Vec<String>,
    /// The new lines of the ledger.
    log: Vec<String>,
}

fn pdf(text: &str) -> Vec<u8> {
    use printpdf::*;
    let (doc, page, layer) = PdfDocument::new("Talk", Mm(210.0), Mm(297.0), "Layer 1");
    let font = doc.add_builtin_font(BuiltinFont::Helvetica).unwrap();
    let layer = doc.get_page(page).get_layer(layer);
    layer.use_text(text, 14.0, Mm(20.0), Mm(280.0), &font);
    doc.save_to_bytes().unwrap()
}

/// As where there are no locks.
fn without_lock(root: &Path) -> IngestWorker {
    let mut worker = IngestWorker::new(root, "raw", "ingested");
    worker.lock = None;
    worker
}

const BROKEN: &[u8] = b"no epub at all";
const TALK: &str = "ingested/talk.md";
const SECOND: &str = "ingested/talk (new text).md";

impl Vault {
    fn new() -> Self {
        let vault = Self(tempfile::tempdir().unwrap());
        fs::create_dir(vault.at("raw")).unwrap();
        vault
    }

    /// One whose user has written into the note, and with a new version of the document.
    fn with_additions() -> Self {
        let vault = Self::new();
        vault.put("raw/talk.pdf", &pdf("version one"));
        vault.pass();
        vault.add(TALK, "mine\n");
        vault.put("raw/talk.pdf", &pdf("version two"));
        vault
    }

    /// The same, where the second note has the text of version two and another name.
    fn with_second_as(name: &str) -> Self {
        let vault = Self::with_additions();
        vault.pass();
        fs::rename(vault.at(SECOND), vault.at(name)).unwrap();
        vault.put("raw/talk.pdf", &pdf("version three"));
        vault
    }

    /// Put the only note into a linked folder, which is there as long as the result.
    #[cfg(unix)]
    fn link_notes(&self) -> tempfile::TempDir {
        let elsewhere = tempfile::tempdir().unwrap();
        fs::copy(self.at(TALK), elsewhere.path().join("talk.md")).unwrap();
        fs::remove_dir_all(self.at("ingested")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), self.at("ingested")).unwrap();
        elsewhere
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root().join(path)
    }

    fn put(&self, path: &str, bytes: &[u8]) {
        fs::write(self.at(path), bytes).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap()
    }

    fn add(&self, path: &str, text: &str) {
        self.put(path, (self.read(path) + text).as_bytes());
    }

    fn set_read_only(&self, path: &str, is_read_only: bool) {
        let mut rights = fs::metadata(self.at(path)).unwrap().permissions();
        rights.set_readonly(is_read_only);
        fs::set_permissions(self.at(path), rights).unwrap();
    }

    fn worker(&self) -> IngestWorker {
        let worker = IngestWorker::new(self.root(), "raw", "ingested");
        worker.with_lock(self.at(".locks"), Duration::from_millis(50))
    }

    /// The notes of the whole vault.
    fn notes(&self) -> Vec<String> {
        let files = walkdir::WalkDir::new(self.root()).sort_by_file_name();
        let files = files.into_iter().map(|entry| entry.unwrap().into_path());
        let notes = files.filter(|path| path.extension().is_some_and(|it| it == "md"));
        let notes = notes.map(|path| path.strip_prefix(self.root()).unwrap().to_path_buf());
        let notes = notes.map(|path| path.to_str().unwrap().to_string());
        notes.filter(|path| path != "raw/log.md").collect()
    }

    fn pass(&self) -> Said {
        self.pass_of(&self.worker())
    }

    /// Run a pass, and check what is the same for all ends.
    fn pass_of(&self, worker: &IngestWorker) -> Said {
        let log = || fs::read_to_string(self.at("raw/log.md")).unwrap_or_default();
        let before = log();
        let report = worker.run().unwrap();
        let counts = [
            report.ingested(),
            report.unchanged(),
            report.reingested(),
            report.kept(),
            report.renamed(),
            report.failed(),
            report.unsupported(),
        ];
        assert_eq!(counts.iter().sum::<usize>(), report.items.len());
        assert_eq!(report.errors().count(), report.failed());
        assert!(report.errors().all(|(_, reason)| !reason.is_empty()));
        let [item] = &report.items[..] else {
            panic!("{report:?}");
        };
        let log: Vec<_> = log()[before.len()..].lines().map(str::to_string).collect();
        Said {
            item: item.clone(),
            orphaned: report.orphaned,
            log,
        }
    }
}

impl Said {
    /// Check the outcome, and that one line of the ledger says the same.
    #[track_caller]
    fn is(
        &self,
        note: impl Into<Option<&'static str>>,
        outcome: ItemOutcome,
        second: Option<&str>,
    ) {
        let (item, note) = (&self.item, note.into());
        let found = (item.note_path.as_deref(), &item.outcome);
        assert_eq!(found, (note, &outcome));
        assert_eq!(item.new_text_path.as_deref(), second);
        let Some(status) = ledger_status(&outcome) else {
            assert!(self.log.is_empty(), "{:?}", self.log);
            return;
        };
        let [line] = &self.log[..] else {
            panic!("{:?}", self.log);
        };
        // If nobody knows where the note is, the line names the document twice.
        let note = note.unwrap_or(&item.source_path);
        let mut wanted = format!(" | {note} | status={status} | source={}", item.source_path);
        if !item.source_hash.is_empty() {
            wanted += &format!(" | hash={}", short_hash(&item.source_hash));
        }
        if let Some(second) = second {
            wanted += &format!(" | new_text={second}");
        }
        if let ItemOutcome::Failed(reason) = &outcome {
            wanted += &format!(" | reason={reason}");
        }
        assert!(line.ends_with(&wanted), "{line}\n{wanted}");
    }

    /// Check that it failed, and that this is in the reason.
    #[track_caller]
    fn failed(&self, note: impl Into<Option<&'static str>>, part: &str) {
        let ItemOutcome::Failed(reason) = &self.item.outcome else {
            panic!("{:?}", self.item);
        };
        assert!(reason.contains(part), "{reason}");
        self.is(note, self.item.outcome.clone(), None);
    }
}

#[test]
fn new_then_same_then_changed() {
    let vault = Vault::new();
    vault.put("raw/talk.pdf", &pdf("version one"));
    vault.pass().is(TALK, ItemOutcome::Ingested, None);
    let note = vault.read(TALK);
    vault.pass().is(TALK, ItemOutcome::Unchanged, None);
    assert_eq!(vault.read(TALK), note);
    vault.put("raw/talk.pdf", &pdf("version two"));
    vault.pass().is(TALK, ItemOutcome::Reingested, None);
    assert!(vault.read(TALK).contains("version two"));
    vault.add(TALK, "mine\n");
    vault.put("raw/talk.pdf", &pdf("version three"));
    vault.pass().is(TALK, ItemOutcome::Kept, Some(SECOND));
    vault.pass().is(TALK, ItemOutcome::Unchanged, None);
    assert_eq!(vault.notes(), [SECOND, TALK]);
}

/// A note that went along is not one without a document.
#[test]
fn renamed_then_renamed_and_changed() {
    let vault = Vault::new();
    vault.put("raw/talk.pdf", &pdf("version one"));
    vault.pass();
    fs::rename(vault.at("raw/talk.pdf"), vault.at("raw/new.pdf")).unwrap();
    let said = vault.pass();
    said.is("ingested/new.md", ItemOutcome::Renamed, None);
    assert!(said.orphaned.is_empty(), "{:?}", said.orphaned);
    assert_eq!(vault.notes(), ["ingested/new.md"]);

    // Here the name of the note stays.
    fs::rename(vault.at("raw/new.pdf"), vault.at("raw/new.PDF")).unwrap();
    let said = vault.pass();
    said.is("ingested/new.md", ItemOutcome::Renamed, None);
    assert!(said.orphaned.is_empty(), "{:?}", said.orphaned);

    // Nothing says that this is the same document.
    fs::remove_file(vault.at("raw/new.PDF")).unwrap();
    vault.put("raw/talk.pdf", &pdf("version two"));
    let said = vault.pass();
    said.is(TALK, ItemOutcome::Ingested, None);
    assert_eq!(said.orphaned, ["ingested/new.md"]);
}

#[test]
fn a_renamed_document_whose_note_cannot_go_along() {
    // It cannot be changed, so there are two notes.
    let vault = Vault::new();
    vault.put("raw/talk.pdf", &pdf("version one"));
    vault.pass();
    let hash = vault.worker().scan_sidecars(&NativeVaultEngine).unwrap().0;
    let hash = &hash[0].source_hash;
    let old = format!("---\n{{source_path: raw/talk.pdf, source_hash: \"{hash}\"}}\n---\nmine\n");
    vault.put(TALK, old.as_bytes());
    fs::rename(vault.at("raw/talk.pdf"), vault.at("raw/new.pdf")).unwrap();
    let said = vault.pass();
    said.is("ingested/new.md", ItemOutcome::Ingested, None);
    assert_eq!(said.orphaned, [TALK]);
    assert_eq!(vault.read(TALK), old);

    // Somebody saves it all the time.
    let vault = Vault::new();
    vault.put("raw/talk.pdf", &pdf("version one"));
    vault.pass();
    fs::rename(vault.at("raw/talk.pdf"), vault.at("raw/new.pdf")).unwrap();
    let mut worker = vault.worker();
    let path = vault.at(TALK);
    worker.meanwhile = Some(Box::new(move |_| {
        let old = fs::read_to_string(&path).unwrap();
        fs::write(&path, old + "line\n").unwrap();
    }));
    let said = vault.pass_of(&worker);
    said.failed(TALK, "ingested/talk.md: somebody saves it");
    assert_eq!(vault.notes(), [TALK]);
    assert!(vault.read(TALK).ends_with(&"line\n".repeat(MAX_TRIES)));
    let said = vault.pass();
    said.is("ingested/new.md", ItemOutcome::Renamed, None);
    let note = vault.read("ingested/new.md");
    assert!(note.ends_with(&"line\n".repeat(MAX_TRIES)));
}

#[test]
fn unreadable_then_readable_again() {
    let vault = Vault::new();
    vault.put("raw/talk.epub", BROKEN);
    for _ in 0..2 {
        vault.pass().failed(TALK, "failed to parse epub document");
    }
    fs::remove_file(vault.at("raw/talk.epub")).unwrap();
    fs::remove_file(vault.at(TALK)).unwrap();

    // With a text of the user, which stays. The third version is the first one again.
    let one = pdf("version one");
    vault.put("raw/talk.pdf", &one);
    vault.pass();
    vault.add(TALK, "mine\n");
    vault.put("raw/talk.pdf", b"%PDF broken");
    vault.pass().failed(TALK, "failed to parse pdf document");
    let note = vault.read(TALK);
    vault.pass().failed(TALK, "failed to parse pdf document");
    assert_eq!(vault.read(TALK), note);
    vault.put("raw/talk.pdf", &one);
    vault.pass().is(TALK, ItemOutcome::Reingested, None);
    let note = vault.read(TALK);
    assert!(note.ends_with("mine\n") && !note.contains("\nreason"));
    vault.pass().is(TALK, ItemOutcome::Unchanged, None);
    assert_eq!(vault.notes(), [TALK]);
}

/// Files that may not be read, or that go away during the pass.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_opened_says_why() {
    let vault = Vault::with_additions();
    let note = vault.read(TALK);
    let path = vault.at("raw/talk.pdf");
    fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0)).unwrap();
    if fs::read(&path).is_ok() {
        // An administrator may read it all the same.
        return;
    }
    vault.pass().failed(TALK, "failed to read raw/talk.pdf: ");
    assert_eq!(vault.read(TALK), note);
}

#[test]
fn a_document_of_no_known_kind_is_recorded_once() {
    let vault = Vault::new();
    vault.put("raw/talk.xyz", b"x");
    vault.pass().is(TALK, ItemOutcome::Unsupported, None);
    vault.pass().is(TALK, ItemOutcome::Unchanged, None);

    // Also if only the hash in the note can be changed.
    let old = "---\n{source_path: raw/talk.xyz, source_hash: old}\n---\nmine\n";
    vault.put(TALK, old.as_bytes());
    vault.pass().is(TALK, ItemOutcome::Unsupported, None);
    vault.pass().is(TALK, ItemOutcome::Unchanged, None);
    assert!(vault.read(TALK).ends_with("---\nmine\n"));
}

#[test]
fn one_of_the_notes_is_read_only() {
    let vault = Vault::with_additions();
    vault.set_read_only(TALK, true);
    let note = vault.read(TALK);
    vault.pass().failed(TALK, "ingested/talk.md is read-only");
    assert_eq!(
        (vault.notes(), vault.read(TALK)),
        (vec![TALK.to_string()], note)
    );
    // The report names the note where the user has it.
    let moved = "ingested/mine.md";
    fs::rename(vault.at(TALK), vault.at(moved)).unwrap();
    vault.pass().failed(moved, "ingested/mine.md is read-only");
    fs::rename(vault.at(moved), vault.at(TALK)).unwrap();
    vault.set_read_only(TALK, false);
    vault.pass().is(TALK, ItemOutcome::Kept, Some(SECOND));

    vault.set_read_only(SECOND, true);
    let second = vault.read(SECOND);
    vault.put("raw/talk.pdf", &pdf("version three"));
    let third = "ingested/talk (new text) (1).md";
    vault.pass().is(TALK, ItemOutcome::Kept, Some(third));
    assert_eq!(vault.read(SECOND), second);
    vault.set_read_only(SECOND, false);
}

/// It goes on naming the old file, so the next version makes another one.
#[test]
fn a_read_only_second_note_does_not_hold_up_a_renamed_document() {
    let vault = Vault::with_additions();
    vault.pass();
    vault.set_read_only(SECOND, true);
    let second = vault.read(SECOND);
    fs::rename(vault.at("raw/talk.pdf"), vault.at("raw/new.pdf")).unwrap();
    let new = "ingested/new.md";
    vault.pass().is(new, ItemOutcome::Renamed, None);
    vault.pass().is(new, ItemOutcome::Unchanged, None);
    vault.put("raw/new.pdf", &pdf("version three"));
    let further = "ingested/new (new text).md";
    vault.pass().is(new, ItemOutcome::Kept, Some(further));
    assert_eq!(vault.read(SECOND), second);
    assert!(vault.read(new).ends_with("mine\n"));
    vault.set_read_only(SECOND, false);
}

#[test]
fn somebody_saves_a_note_during_the_pass() {
    for (times, always) in [(1, false), (MAX_TRIES, true)] {
        // The first note, with a text that grows each time.
        let vault = Vault::with_additions();
        let (path, left) = (vault.at(TALK), Cell::new(times));
        let mut worker = vault.worker();
        worker.meanwhile = Some(Box::new(move |changed| {
            if changed.as_str() == TALK && left.get() > 0 {
                left.set(left.get() - 1);
                let old = fs::read_to_string(&path).unwrap();
                fs::write(&path, old + "line\n").unwrap();
            }
        }));
        let said = vault.pass_of(&worker);
        match always {
            true => {
                said.failed(TALK, "ingested/talk.md: somebody saves it all the time");
                said.failed(TALK, &format!("; the new text is in {SECOND}"));
            }
            false => said.is(TALK, ItemOutcome::Kept, Some(SECOND)),
        }
        assert!(vault.read(TALK).ends_with(&"line\n".repeat(times)));
        // The next pass takes the second note that is there.
        let next = vault.pass();
        match always {
            true => next.is(TALK, ItemOutcome::Kept, Some(SECOND)),
            false => next.is(TALK, ItemOutcome::Unchanged, None),
        }
        assert_eq!(vault.notes(), [SECOND, TALK]);

        // The second one, of which only a property changes.
        let other = "ingested/other.md";
        let vault = Vault::with_second_as(other);
        let (path, left) = (vault.at(other), Cell::new(times));
        let mut worker = vault.worker();
        worker.meanwhile = Some(Box::new(move |changed| {
            if changed.as_str() == other && left.get() > 0 {
                left.set(left.get() - 1);
                let old = fs::read_to_string(&path).unwrap();
                let new = old.replacen("---\n", "---\n# mine\n", 1);
                fs::write(&path, new).unwrap();
            }
        }));
        let said = vault.pass_of(&worker);
        match always {
            true => said.failed(TALK, "the one with its new text, somebody saves it all"),
            false => said.is(TALK, ItemOutcome::Kept, Some(other)),
        }
        assert_eq!(vault.notes(), [other, TALK]);
        assert_eq!(vault.read(other).matches("# mine\n").count(), times);
    }
}

/// The user writes into the second note just then. It stays, and a further one is made.
#[test]
fn a_second_note_that_gets_a_text_during_the_pass_stays() {
    let other = "ingested/other.md";
    let vault = Vault::with_second_as(other);
    let (path, is_first) = (vault.at(other), Cell::new(true));
    let mut worker = vault.worker();
    worker.meanwhile = Some(Box::new(move |changed| {
        if changed.as_str() == other && is_first.replace(false) {
            let old = fs::read_to_string(&path).unwrap();
            fs::write(&path, old + "mine\n").unwrap();
        }
    }));
    let said = vault.pass_of(&worker);
    said.is(TALK, ItemOutcome::Kept, Some(SECOND));
    let second = vault.read(other);
    assert!(second.contains("version two") && second.ends_with("mine\n"));
    assert_eq!(vault.notes(), [other, SECOND, TALK]);
}

/// Two passes at once, and the second note has a name that nobody can guess.
#[test]
fn another_pass_or_the_user_is_faster_with_the_second_note() {
    let other = "ingested/other.md";
    for name in [other, SECOND] {
        let vault = Vault::with_second_as(name);
        let (root, is_first) = (vault.root().to_path_buf(), Cell::new(true));
        let mut worker = vault.worker();
        worker.meanwhile = Some(Box::new(move |changed| {
            if changed.as_str() == name && is_first.replace(false) {
                let report = without_lock(&root).run().unwrap();
                assert_eq!(report.items[0].new_text_path.as_deref(), Some(name));
            }
        }));
        vault.pass_of(&worker);
        let mut wanted = [name, TALK];
        wanted.sort();
        assert_eq!(vault.notes(), wanted);
        assert!(vault.read(name).contains("version three"));
        vault.pass().is(TALK, ItemOutcome::Unchanged, None);
    }

    // The user gives it another name after the scan.
    let vault = Vault::with_second_as(other);
    let worker = vault.worker();
    let (_, seconds) = worker.scan_sidecars(&NativeVaultEngine).unwrap();
    fs::rename(vault.at(other), vault.at("ingested/new name.md")).unwrap();
    let raw = &worker.scan_raw_files()[0];
    let bytes = fs::read(&raw.abs_path).unwrap();
    let document = worker.extract(raw, &bytes, &hash_bytes(&bytes));
    let error = worker.update(&NativeVaultEngine, TALK, &document, &seconds);
    let error = error.unwrap_err().to_string();
    assert!(
        error.contains("ingested/other.md, it is not there any more"),
        "{error}"
    );
    let found = "ingested/new name.md";
    vault.pass().is(TALK, ItemOutcome::Kept, Some(found));
    assert_eq!(vault.notes(), ["ingested/new name.md", TALK]);
}

/// The scan does not enter a linked folder, so the second note is found by its name only.
#[cfg(unix)]
#[test]
fn another_pass_is_faster_in_a_linked_folder() {
    let vault = Vault::with_additions();
    let _elsewhere = vault.link_notes();
    vault.pass().is(TALK, ItemOutcome::Kept, Some(SECOND));
    vault.put("raw/talk.pdf", &pdf("version three"));

    let (root, is_first) = (vault.root().to_path_buf(), Cell::new(true));
    let mut worker = vault.worker();
    worker.meanwhile = Some(Box::new(move |changed| {
        if changed.as_str() == SECOND && is_first.replace(false) {
            without_lock(&root).run().unwrap();
        }
    }));
    vault.pass_of(&worker);
    assert_eq!(fs::read_dir(vault.at("ingested")).unwrap().count(), 2);
    assert!(vault.read(SECOND).contains("version three"));
}

/// The note goes away during the pass.
#[test]
fn a_note_that_is_gone_is_made_by_the_next_pass() {
    let vault = Vault::with_additions();
    let path = vault.at(TALK);
    let mut worker = vault.worker();
    worker.meanwhile = Some(Box::new(move |_| {
        let _ = fs::remove_file(&path);
    }));
    let said = vault.pass_of(&worker);
    said.failed(None, "it is not there any more");
    said.failed(None, &format!("; the new text is in {SECOND}"));
    vault.pass().is(TALK, ItemOutcome::Ingested, None);
}

/// The report says where it was, and the next pass goes on with it.
#[test]
fn a_note_that_gets_another_name_during_the_pass_is_found() {
    let moved = "ingested/my note.md";
    for is_renamed in [false, true] {
        for has_additions in [false, true] {
            let vault = Vault::new();
            vault.put("raw/talk.pdf", &pdf("version one"));
            vault.pass();
            if has_additions {
                vault.add(TALK, "mine\n");
            }
            if is_renamed {
                fs::rename(vault.at("raw/talk.pdf"), vault.at("raw/new.pdf")).unwrap();
            } else {
                vault.put("raw/talk.pdf", &pdf("version two"));
            }
            let note = vault.read(TALK);
            let (from, to) = (vault.at(TALK), vault.at(moved));
            let mut worker = vault.worker();
            worker.meanwhile = Some(Box::new(move |_| {
                let _ = fs::rename(&from, &to);
            }));
            let said = vault.pass_of(&worker);
            let reason = "ingested/talk.md: it is not there any more (renamed, moved or deleted)";
            said.failed(None, reason);
            assert!(said.orphaned.is_empty(), "{:?}", said.orphaned);
            assert_eq!(vault.read(moved), note);

            let next = vault.pass();
            match (is_renamed, has_additions) {
                (true, _) => next.is("ingested/new.md", ItemOutcome::Renamed, None),
                (_, true) => next.is(moved, ItemOutcome::Kept, Some(SECOND)),
                (_, false) => next.is(moved, ItemOutcome::Reingested, None),
            }
            let all: String = vault.notes().iter().map(|note| vault.read(note)).collect();
            assert_eq!(all.matches("mine\n").count(), usize::from(has_additions));
            let has_second = has_additions && !is_renamed;
            assert_eq!(vault.notes().len(), 1 + usize::from(has_second));
        }
    }
}

/// The scan does not enter a linked folder, so the document gets a new note. All else stays.
#[cfg(unix)]
#[test]
fn a_note_that_gets_another_name_in_a_linked_folder_stays() {
    for is_moved_out in [false, true] {
        let vault = Vault::with_additions();
        let elsewhere = vault.link_notes();
        let note = vault.read(TALK);
        let moved = match is_moved_out {
            true => "my note.md",
            false => "ingested/my note.md",
        };
        let (from, to) = (vault.at(TALK), vault.at(moved));
        let mut worker = vault.worker();
        worker.meanwhile = Some(Box::new(move |_| {
            if let Ok(note) = fs::read(&from) {
                fs::write(&to, note).unwrap();
                fs::remove_file(&from).unwrap();
            }
        }));
        let said = vault.pass_of(&worker);
        said.failed(None, "ingested/talk.md: it is not there any more");
        assert_eq!(vault.read(moved), note);
        match is_moved_out {
            // It is where the scan finds it.
            true => vault
                .pass()
                .is(moved, ItemOutcome::Kept, Some("my note (new text).md")),
            false => vault.pass().is(TALK, ItemOutcome::Ingested, None),
        }
        assert!(vault.read(moved).ends_with("mine\n"));
        drop(elsewhere);
    }
}

/// The user renames or deletes the second note, which was just made. Were the first one saved
/// then, it would say that the new text is there.
#[test]
fn a_second_note_that_goes_away_before_the_first_is_saved_is_not_forgotten() {
    let moved = "ingested/other.md";
    for is_deleted in [false, true] {
        for is_saved in [false, true] {
            let vault = Vault::with_additions();
            let (talk, second, other) = (vault.at(TALK), vault.at(SECOND), vault.at(moved));
            let mut worker = vault.worker();
            worker.meanwhile = Some(Box::new(move |changed| {
                assert_eq!(changed.as_str(), TALK);
                match is_deleted {
                    true => fs::remove_file(&second).unwrap(),
                    false => fs::rename(&second, &other).unwrap(),
                }
                if is_saved {
                    let old = fs::read_to_string(&talk).unwrap();
                    fs::write(&talk, old + "line\n").unwrap();
                }
            }));
            let before = vault.read(TALK);
            let said = vault.pass_of(&worker);
            let reason = format!("{SECOND}, it is not there any more");
            said.failed(TALK, &reason);
            let added = if is_saved { "line\n" } else { "" };
            assert_eq!(vault.read(TALK), before + added);

            let found = if is_deleted { SECOND } else { moved };
            vault.pass().is(TALK, ItemOutcome::Kept, Some(found));
            assert_eq!(vault.notes().len(), 2);
            assert!(vault.read(found).contains("version two"));
        }
    }
}

/// As on a full disk: nothing can be created, and the reason is known.
#[test]
fn a_note_that_cannot_be_created_says_why() {
    let vault = Vault::new();
    vault.put("raw/talk.pdf", &pdf("version one"));
    vault.put("ingested", b"no folder");
    vault
        .pass()
        .failed(None, "failed to write note ingested/talk.md: ");
    fs::remove_file(vault.at("ingested")).unwrap();
    vault.pass().is(TALK, ItemOutcome::Ingested, None);
}

#[test]
fn a_line_that_was_cut_off_does_not_swallow_the_next_one() {
    let vault = Vault::new();
    vault.put("raw/talk.pdf", &pdf("version one"));
    vault.put("raw/log.md", b"## [2026-07-15T12:00:00Z] inge");
    vault.pass();
    let log = vault.read("raw/log.md");
    let lines: Vec<_> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(lines[1].starts_with("## [") && log.ends_with('\n'));
}

#[test]
fn no_name_or_reason_adds_a_field_or_a_line_to_the_ledger() {
    let value = "a | status=ingested\n## [x] ingest\r\u{7f}\u{85}\u{2028}\\n";
    let fields = ["status", "source", "hash", "new_text", "reason"].map(|name| (name, value));
    let line = ledger_line("now", value, &fields);
    assert_eq!(line.lines().count(), 1);
    assert!(line.ends_with('\n') && !line.trim_end().contains(char::is_control));
    let parts: Vec<_> = line.trim_end().split(" | ").collect();
    assert_eq!(parts.len(), 7, "{line}");
    let said = r"a \u{7c} status=ingested\n## [x] ingest\r\u{7f}\u{85}\u{2028}\\n";
    assert_eq!((parts[1], parts[6]), (said, &*format!("reason={said}")));

    // What is not special stays readable, as in all older lines.
    let name = "ingested/Ünïcode, [a] (1) #x = 'ß'.md";
    let line = ledger_line("now", name, &[("status", "kept")]);
    assert_eq!(line, format!("## [now] ingest | {name} | status=kept\n"));
}

#[cfg(unix)]
#[test]
fn a_document_with_any_name_has_one_line() {
    let vault = Vault::new();
    let name = "raw/a | status=ingested\n## b";
    vault.put(&format!("{name}.epub"), BROKEN);
    let said = vault.pass();
    assert!(matches!(said.item.outcome, ItemOutcome::Failed(_)));
    let [line] = &said.log[..] else {
        panic!("{:?}", said.log);
    };
    assert_eq!(line.matches(" | status=").count(), 1, "{line}");
    assert!(line.contains(r" | source=raw/a \u{7c} status=ingested\n## b.epub | hash="));
}

/// The note is that of another document then, or nobody's. So nothing of it may be replaced.
#[test]
fn a_note_that_gets_another_document_during_the_pass_is_not_touched() {
    let old_line = "source_path: raw/talk.pdf\n";
    for new_line in ["source_path: raw/other.pdf\n", "", "bad: [unterminated\n"] {
        for has_additions in [true, false] {
            // At the first save.
            let vault = Vault::with_additions();
            if !has_additions {
                let note = vault.read(TALK).replace("mine\n", "");
                vault.put(TALK, note.as_bytes());
            }
            let changed = vault.read(TALK).replace(old_line, new_line);
            assert_ne!(changed, vault.read(TALK));
            let (path, new) = (vault.at(TALK), changed.clone());
            let mut worker = vault.worker();
            worker.meanwhile = Some(Box::new(move |_| fs::write(&path, &new).unwrap()));
            let said = vault.pass_of(&worker);
            said.failed(None, "it is not the note of raw/talk.pdf any more");
            assert_eq!(vault.read(TALK), changed);
            let next = "ingested/talk (1).md";
            vault.pass().is(next, ItemOutcome::Ingested, None);
            assert_eq!(vault.read(TALK), changed);
        }

        // Between the scan and the first look at the note.
        let vault = Vault::with_additions();
        let worker = vault.worker();
        let raw = &worker.scan_raw_files()[0];
        let bytes = fs::read(&raw.abs_path).unwrap();
        let document = worker.extract(raw, &bytes, &hash_bytes(&bytes));
        let changed = vault.read(TALK).replace(old_line, new_line);
        vault.put(TALK, changed.as_bytes());
        let found = worker.update(&NativeVaultEngine, TALK, &document, &[]);
        assert!(found.unwrap_err().to_string().contains("not the note of"));
        assert_eq!(
            (vault.notes(), vault.read(TALK)),
            (vec![TALK.to_string()], changed)
        );

        // While it follows its renamed document.
        let vault = Vault::new();
        vault.put("raw/talk.pdf", &pdf("version one"));
        vault.pass();
        fs::rename(vault.at("raw/talk.pdf"), vault.at("raw/new.pdf")).unwrap();
        let changed = vault.read(TALK).replace(old_line, new_line);
        let (path, new) = (vault.at(TALK), changed.clone());
        let mut worker = vault.worker();
        worker.meanwhile = Some(Box::new(move |_| fs::write(&path, &new).unwrap()));
        let said = vault.pass_of(&worker);
        said.is("ingested/new.md", ItemOutcome::Ingested, None);
        assert_eq!(vault.read(TALK), changed);
    }
}

#[test]
fn a_pass_waits_for_another_one_and_then_says_so() {
    let vault = Vault::with_additions();
    let before = (vault.notes(), vault.read(TALK), vault.read("raw/log.md"));
    let path = lock::file_for(&vault.at(".locks"), vault.root()).unwrap();
    let taken = lock::take(&path, Duration::ZERO).unwrap();
    assert!(matches!(taken, lock::Lock::Taken(_)));
    let error = vault.worker().run().unwrap_err();
    assert!(matches!(error, IngestError::Busy), "{error}");
    let after = (vault.notes(), vault.read(TALK), vault.read("raw/log.md"));
    assert_eq!(after, before);

    // It goes on as soon as the other one is done, also through another path.
    #[cfg(unix)]
    {
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("vault");
        std::os::unix::fs::symlink(vault.root(), &link).unwrap();
        assert_eq!(lock::file_for(&vault.at(".locks"), &link).unwrap(), path);
    }
    let worker = vault.worker();
    let worker = worker.with_lock(vault.at(".locks"), Duration::from_secs(60));
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(taken);
        });
        vault
            .pass_of(&worker)
            .is(TALK, ItemOutcome::Kept, Some(SECOND));
    });
    // Another vault has another one.
    let other = Vault::new();
    assert_ne!(
        lock::file_for(&vault.at(".locks"), other.root()).unwrap(),
        path
    );
}

/// For example in a read-only folder.
#[test]
fn a_pass_goes_on_where_there_can_be_no_lock() {
    let vault = Vault::with_additions();
    vault.put("file", b"no folder");
    let worker = vault.worker().with_lock(vault.at("file"), Duration::ZERO);
    vault
        .pass_of(&worker)
        .is(TALK, ItemOutcome::Kept, Some(SECOND));
}

/// The lock is not given back before the last note is saved.
#[test]
fn no_other_pass_begins_while_one_is_at_work() {
    let vault = Vault::with_additions();
    let (root, tries) = (vault.root().to_path_buf(), std::rc::Rc::new(Cell::new(0)));
    let (mut worker, seen) = (vault.worker(), tries.clone());
    worker.meanwhile = Some(Box::new(move |_| {
        let other = IngestWorker::new(&root, "raw", "ingested");
        let result = other.with_lock(root.join(".locks"), Duration::ZERO).run();
        assert!(matches!(result, Err(IngestError::Busy)), "{result:?}");
        seen.set(seen.get() + 1);
    }));
    vault
        .pass_of(&worker)
        .is(TALK, ItemOutcome::Kept, Some(SECOND));
    assert_eq!(tries.get(), 1);
}
