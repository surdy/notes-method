//! notesmith-ingest: local drop-folder ingestion worker
//! ([ADR 0022](../../docs/adr/0022-local-drop-folder-ingestion.md), issue #263).
//!
//! A colocated worker scans a per-vault **raw drop folder** for documents an
//! external tool has dropped in, extracts their text (reusing
//! [`notesmith_document`]), and writes a provenance-tracked **sidecar note** for
//! each — while leaving the raw file untouched (keep-in-place invariant, ADR
//! 0022 §2). The sidecar note is the durable processed-state ledger (§4):
//! identity and staleness are derived from `(source_path + source_hash)`, never
//! from tags (§3, §5).
//!
//! What the user writes into a sidecar note is never lost: see [`update`].
//!
//! Per [ADR 0009](../../docs/adr/0009-resilience-to-malformed-content.md) every
//! dropped file is untrusted: extraction is panic-isolated inside
//! `notesmith-document`, and a per-item failure logs a `WARN` and skips without
//! aborting the batch (§9).

#[cfg(test)]
mod ends;
mod lock;
mod update;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};
use notesmith_document::{ChunkOptions, DocumentError, DocumentKind, parse_document};
use notesmith_vault::{
    CreatedNote, NativeVaultEngine, apply_save_pipeline, change_note, change_properties,
    check_move, create_note_at, delete_unchanged, numbered,
};
use sha2::{Digest, Sha256};

use update::{Changed, Document, link_to, note_as_done, properties_of, said, text_of, update_note};

/// Frontmatter `status` for a successfully extracted document.
pub const STATUS_INGESTED: &str = "ingested";
/// Frontmatter `status` for a transient failure that should be retried.
pub const STATUS_FAILED: &str = "failed";
/// Frontmatter `status` for a document that cannot be extracted at all.
pub const STATUS_UNSUPPORTED: &str = "unsupported";

/// The `reason` of a file with an extension that we do not know.
const UNSUPPORTED_TYPE: &str = "unsupported file type";

/// Filename of the per-vault append-only ingestion ledger, written inside the
/// raw drop folder (#264). Purely derived observability: deleting it never
/// affects correctness (identity stays `hash + frontmatter`, ADR 0022 §4).
pub const LEDGER_FILENAME: &str = "log.md";

/// A fatal error that prevents the ingest pass from running at all (as opposed
/// to a per-item failure, which is recorded in the report and never aborts).
#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    /// The vault could not be scanned for existing sidecar notes.
    #[error("failed to scan vault: {0}")]
    Scan(String),
    /// A configured folder is not one inside the vault.
    #[error(transparent)]
    Folder(notesmith_core::NotesmithError),
    /// A generated sidecar note could not be written.
    #[error("failed to write note {path}: {reason}")]
    Write { path: String, reason: String },
    /// Another pass has the lock of the vault.
    #[error("another ingest is at work on this vault; nothing was done, try again later")]
    Busy,
    /// A raw file could not be read.
    #[error("failed to read {path}: {reason}")]
    Read { path: String, reason: String },
}

/// The outcome of processing a single raw file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemOutcome {
    /// A new document was extracted into a fresh sidecar note.
    Ingested,
    /// An existing sidecar note was up to date (hash match); nothing written.
    Unchanged,
    /// The raw file changed (new hash) or previously failed; re-extracted.
    Reingested,
    /// The raw file changed, and so did the user the text of its note. The note
    /// keeps its text, and the new one is in a second note beside it, see
    /// [`IngestItem::new_text_path`].
    Kept,
    /// Same content re-appeared at a new path; the note was moved without
    /// re-extraction (ADR 0022 §3).
    Renamed,
    /// The document could not be read, or its note could not be saved; retried
    /// next tick. Always with the reason, so that none can be reported without.
    Failed(String),
    /// The file type is not extractable; recorded `status: unsupported`, not
    /// retried while its content is unchanged.
    Unsupported,
}

/// A single processed item and where its sidecar note lives.
#[derive(Debug, Clone)]
pub struct IngestItem {
    /// Vault-relative path of the raw file.
    pub source_path: String,
    /// Vault-relative path of the sidecar note. `None` if the document failed, and it is not
    /// known where its note is: it can have been moved, or there can be none.
    pub note_path: Option<String>,
    /// Content hash of the raw file (`sha256:…`), or empty when the file could
    /// not be read. Surfaced in the ingestion ledger (#264).
    pub source_hash: String,
    /// What happened to this item.
    pub outcome: ItemOutcome,
    /// The note with the new text, if the outcome is [`ItemOutcome::Kept`].
    pub new_text_path: Option<String>,
}

/// The result of one ingest pass over a vault.
#[derive(Debug, Clone, Default)]
pub struct IngestReport {
    /// Every raw file processed this pass, in scan order.
    pub items: Vec<IngestItem>,
    /// Sidecar notes whose raw file no longer exists (stale/orphaned). Reported,
    /// never deleted (keep-in-place is about raw files; notes are the user's).
    pub orphaned: Vec<String>,
}

impl IngestReport {
    fn count(&self, outcome: ItemOutcome) -> usize {
        self.items.iter().filter(|i| i.outcome == outcome).count()
    }
    /// The raw files that failed, each with the reason.
    pub fn errors(&self) -> impl Iterator<Item = (&str, &str)> {
        self.items.iter().filter_map(|item| match &item.outcome {
            ItemOutcome::Failed(reason) => Some((item.source_path.as_str(), reason.as_str())),
            _ => None,
        })
    }
    /// Newly extracted documents.
    pub fn ingested(&self) -> usize {
        self.count(ItemOutcome::Ingested)
    }
    /// Up-to-date documents skipped.
    pub fn unchanged(&self) -> usize {
        self.count(ItemOutcome::Unchanged)
    }
    /// Changed/failed documents re-extracted.
    pub fn reingested(&self) -> usize {
        self.count(ItemOutcome::Reingested)
    }
    /// Changed documents whose new text is in a second note, as the user changed the first.
    pub fn kept(&self) -> usize {
        self.count(ItemOutcome::Kept)
    }
    /// Documents whose note was moved to follow a raw-file rename.
    pub fn renamed(&self) -> usize {
        self.count(ItemOutcome::Renamed)
    }
    /// Transient failures (retried next tick).
    pub fn failed(&self) -> usize {
        self.errors().count()
    }
    /// Unextractable file types.
    pub fn unsupported(&self) -> usize {
        self.count(ItemOutcome::Unsupported)
    }
}

/// Existing sidecar-note state discovered by scanning the vault.
#[derive(Debug, Clone)]
struct Sidecar {
    note_path: String,
    source_path: String,
    source_hash: String,
    status: String,
}

/// A note with the new text of a document, beside the one that the user has changed.
#[derive(Debug, Clone)]
struct SecondNote {
    note_path: String,
    /// The raw file that the text is from.
    from: String,
}

/// What became of the note of a renamed document.
enum Followed {
    To(String),
    /// Its properties cannot be changed, or they name another file now. The raw file gets a note
    /// of its own.
    No,
}

/// What became of a second note that was to get a new text.
enum Second {
    Written,
    /// It is not one of this document, or must stay as the user has it.
    Stays,
    /// It is not there any more.
    Gone,
    /// It was saved meanwhile.
    Saved,
}

/// What became of a raw file, and where its note is.
struct Done {
    note_path: String,
    outcome: ItemOutcome,
    new_text_path: Option<String>,
}

/// How often to try a change of a note that is saved by others each time.
const MAX_TRIES: usize = 5;
const SAVED_ALL_THE_TIME: &str = "somebody saves it all the time; the next pass tries again";
const GONE: &str =
    "it is not there any more (renamed, moved or deleted); the next pass looks for it";

/// One raw file found in the drop folder.
struct RawFile {
    /// Vault-relative path, e.g. `raw/talk.pdf`.
    rel_path: String,
    /// Absolute path on disk.
    abs_path: PathBuf,
    /// Inferred document kind, or `None` for unsupported extensions.
    kind: Option<DocumentKind>,
}

/// The drop-folder ingestion worker for a single vault.
pub struct IngestWorker {
    vault_root: PathBuf,
    raw_dir: String,
    notes_dir: String,
    now: DateTime<Utc>,
    /// Where the lock is, and how long to wait for it.
    lock: Option<(PathBuf, Duration)>,
    /// Called before a note is replaced or deleted, as something else can change it just then.
    #[cfg(test)]
    meanwhile: Option<Box<dyn Fn(&VaultPath)>>,
}

impl IngestWorker {
    /// Build a worker for `vault_root` using the given raw/notes folders.
    pub fn new(vault_root: impl Into<PathBuf>, raw_dir: &str, notes_dir: &str) -> Self {
        Self {
            vault_root: vault_root.into(),
            raw_dir: normalize_dir(raw_dir),
            notes_dir: normalize_dir(notes_dir),
            now: Utc::now(),
            lock: lock::default_folder().map(|folder| (folder, lock::PATIENCE)),
            #[cfg(test)]
            meanwhile: None,
        }
    }

    /// Override the ingest timestamp (for deterministic tests).
    pub fn with_now(mut self, now: DateTime<Utc>) -> Self {
        self.now = now;
        self
    }

    /// Keep the lock in another folder than that of the user, and wait for it as long as this.
    pub fn with_lock(mut self, folder: impl Into<PathBuf>, patience: Duration) -> Self {
        self.lock = Some((folder.into(), patience));
        self
    }

    /// Wait until no other pass is at work on this vault. Without a lock, for example in a
    /// read-only folder, the pass goes on alone: it loses nothing of the user then either.
    fn take_lock(&self) -> Result<Option<lock::Lock>, IngestError> {
        let Some((folder, patience)) = &self.lock else {
            return Ok(None);
        };
        let lock = lock::file_for(folder, &self.vault_root);
        match lock.and_then(|path| lock::take(&path, *patience)) {
            Ok(lock::Lock::Busy) => Err(IngestError::Busy),
            Ok(taken) => Ok(Some(taken)),
            Err(error) => {
                tracing::warn!(
                    stage = "lock",
                    reason = %error,
                    "there is no lock here; going on without it"
                );
                Ok(None)
            }
        }
    }

    /// Run one incremental ingest pass. Never panics on bad input; per-item
    /// failures are recorded in the report rather than aborting the batch.
    pub fn run(&self) -> Result<IngestReport, IngestError> {
        for folder in [&self.raw_dir, &self.notes_dir] {
            VaultPath::new(folder.as_str())
                .resolve(&self.vault_root)
                .map_err(IngestError::Folder)?;
        }
        let _lock = self.take_lock()?;
        let engine = NativeVaultEngine;
        let (sidecars, seconds) = self.scan_sidecars(&engine)?;
        let by_source_path: HashMap<&str, &Sidecar> = sidecars
            .iter()
            .map(|s| (s.source_path.as_str(), s))
            .collect();
        let by_hash: HashMap<&str, &Sidecar> = sidecars
            .iter()
            .map(|s| (s.source_hash.as_str(), s))
            .collect();

        let raw_files = self.scan_raw_files();
        let raw_set: HashSet<&str> = raw_files.iter().map(|r| r.rel_path.as_str()).collect();

        let mut report = IngestReport::default();
        // Notes that went along with a renamed raw file in this pass.
        let mut followed = HashSet::new();

        for raw in &raw_files {
            let mut source_hash = String::new();
            let read = std::fs::read(&raw.abs_path).map_err(|error| IngestError::Read {
                path: raw.rel_path.clone(),
                reason: error.to_string(),
            });
            let done = read.and_then(|bytes| {
                source_hash = hash_bytes(&bytes);
                self.process_raw(
                    raw,
                    &bytes,
                    &source_hash,
                    &by_source_path,
                    &by_hash,
                    &seconds,
                    &raw_set,
                    &mut followed,
                )
            });
            // One document that fails must not hold up the others.
            let (note_path, outcome, new_text_path) = match done {
                Ok(done) => (Some(done.note_path), done.outcome, done.new_text_path),
                Err(error) => {
                    let sidecar = by_source_path.get(raw.rel_path.as_str());
                    // A renamed file whose note is still that of the old name.
                    let old = by_hash.get(source_hash.as_str());
                    let old = old.filter(|old| !raw_set.contains(old.source_path.as_str()));
                    let note_path = self.note_after(&error, raw, sidecar.or(old).copied());
                    (note_path, ItemOutcome::Failed(error.to_string()), None)
                }
            };
            if let ItemOutcome::Failed(reason) = &outcome {
                tracing::warn!(
                    item = %raw.rel_path,
                    note = note_path.as_deref().unwrap_or("unknown"),
                    reason,
                    "the document failed; the next pass tries again"
                );
            }
            report.items.push(IngestItem {
                source_path: raw.rel_path.clone(),
                note_path,
                source_hash,
                outcome,
                new_text_path,
            });
        }

        for sidecar in &sidecars {
            let (note_path, source_path) = (&sidecar.note_path, &sidecar.source_path);
            // The note of a renamed file is somewhere else now, or it names the new one.
            let has_followed = || {
                let path = VaultPath::new(note_path.as_str());
                followed.contains(note_path) && !self.is_about(&engine, &path, source_path)
            };
            if !raw_set.contains(source_path.as_str()) && !has_followed() {
                report.orphaned.push(note_path.clone());
            }
        }
        report.orphaned.sort();

        self.append_ledger(&report);

        Ok(report)
    }

    /// Where the note of a document is after it failed, if that is known. To look for one that was
    /// moved would take a scan for each, so the next pass does that.
    fn note_after(
        &self,
        error: &IngestError,
        raw: &RawFile,
        sidecar: Option<&Sidecar>,
    ) -> Option<String> {
        let is_about = |note: &str, source_path: &str| {
            self.is_about(&NativeVaultEngine, &VaultPath::new(note), source_path)
        };
        if let Some(sidecar) = sidecar {
            if is_about(&sidecar.note_path, &sidecar.source_path) {
                return Some(sidecar.note_path.clone());
            }
        }
        // One that the scan did not see.
        let tried = match error {
            IngestError::Write { path, .. } => Some(path.clone()),
            _ => None,
        };
        let mut others = tried.into_iter().chain([self.note_path_for(&raw.rel_path)]);
        others.find(|note| is_about(note, &raw.rel_path))
    }

    /// Vault-relative path of the ingestion ledger, e.g. `raw/log.md`.
    fn ledger_rel_path(&self) -> String {
        format!("{}/{}", self.raw_dir, LEDGER_FILENAME)
    }

    /// An error without the place of the vault: the ledger can be shared with it.
    fn ledger_reason(&self, error: &str) -> String {
        let root = self.vault_root.to_string_lossy();
        match root.as_ref() {
            "" | "/" | "." => error.to_string(),
            root => error.replace(root, "<vault>"),
        }
    }

    /// Append one greppable line per state-changing action to the per-vault
    /// ingestion ledger (#264). Steady-state no-ops (`Unchanged`) are skipped so
    /// the append-only log stays a meaningful audit trail rather than a
    /// per-tick heartbeat. Best-effort: any I/O failure logs a `WARN` and is
    /// swallowed — the ledger is derived observability and must never abort or
    /// affect an ingest pass (ADR 0009, ADR 0022 §4).
    fn append_ledger(&self, report: &IngestReport) {
        use std::io::Write as _;

        let ts = rfc3339(self.now);
        let mut lines = String::new();
        for item in &report.items {
            let Some(status) = ledger_status(&item.outcome) else {
                continue;
            };
            let short = short_hash(&item.source_hash);
            let reason;
            let mut fields = vec![("status", status), ("source", item.source_path.as_str())];
            if !short.is_empty() {
                fields.push(("hash", short.as_str()));
            }
            if let Some(path) = &item.new_text_path {
                fields.push(("new_text", path.as_str()));
            }
            if let ItemOutcome::Failed(error) = &item.outcome {
                reason = self.ledger_reason(error);
                fields.push(("reason", reason.as_str()));
            }
            lines.push_str(&ledger_line(
                &ts,
                item.note_path.as_ref().unwrap_or(&item.source_path),
                &fields,
            ));
        }
        if lines.is_empty() {
            return;
        }

        let path = self.vault_root.join(&self.raw_dir).join(LEDGER_FILENAME);
        if let Some(parent) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                tracing::warn!(
                    stage = "ledger",
                    reason = %error,
                    "failed to ensure ingest ledger directory; skipping"
                );
                return;
            }
        }
        match std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
        {
            Ok(mut file) => {
                // The last pass can have written only a part, for example on a full disk.
                if !ends_with_line_break(&mut file) {
                    lines.insert(0, '\n');
                }
                if let Err(error) = file.write_all(lines.as_bytes()) {
                    tracing::warn!(
                        stage = "ledger",
                        reason = %error,
                        "failed to append ingest ledger; skipping"
                    );
                }
            }
            Err(error) => {
                tracing::warn!(
                    stage = "ledger",
                    reason = %error,
                    "failed to open ingest ledger; skipping"
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn process_raw(
        &self,
        raw: &RawFile,
        bytes: &[u8],
        current_hash: &str,
        by_source_path: &HashMap<&str, &Sidecar>,
        by_hash: &HashMap<&str, &Sidecar>,
        seconds: &[SecondNote],
        raw_set: &HashSet<&str>,
        followed: &mut HashSet<String>,
    ) -> Result<Done, IngestError> {
        let engine = &NativeVaultEngine;
        let done = |note_path: String, outcome, new_text_path| {
            Ok(Done {
                note_path,
                outcome,
                new_text_path,
            })
        };
        let expected_note = self.note_path_for(&raw.rel_path);

        // Case 1: a note already tracks this exact raw path.
        if let Some(sidecar) = by_source_path.get(raw.rel_path.as_str()) {
            let note_path = sidecar.note_path.clone();
            let up_to_date = sidecar.source_hash == current_hash && sidecar.status != STATUS_FAILED;
            if up_to_date {
                return done(note_path, ItemOutcome::Unchanged, None);
            }
            let document = self.extract(raw, bytes, current_hash);
            let (outcome, new_text) = self.update(engine, &note_path, &document, seconds)?;
            return done(note_path, outcome, new_text);
        }

        // Case 2: same content seen before at a path that no longer exists —
        // this is a rename/move; reuse the extracted body, don't re-extract.
        if let Some(sidecar) = by_hash.get(current_hash) {
            // Only the first of several files with this content gets the old note.
            if !raw_set.contains(sidecar.source_path.as_str())
                && followed.insert(sidecar.note_path.clone())
            {
                match self.rename_note(engine, sidecar, raw, current_hash, &expected_note)? {
                    Followed::To(note_path) => {
                        self.take_seconds_along(engine, seconds, sidecar, raw, &note_path);
                        return done(note_path, ItemOutcome::Renamed, None);
                    }
                    Followed::No => {}
                }
            }
        }

        // Case 3: a genuinely new raw file.
        let document = self.extract(raw, bytes, current_hash);
        let content = self.render_note(&document, None);
        let (path, created) = self.create_note(engine, &expected_note, &raw.rel_path, &content)?;
        let (outcome, new_text) = match created {
            Some(_) => (document.outcome.clone(), None),
            // It is in a linked folder, which the scan does not enter. It can have additions as well.
            None => self.update(engine, path.as_str(), &document, seconds)?,
        };
        done(path.to_string(), outcome, new_text)
    }

    /// Extract the text of `raw`, with the base outcome (`Ingested` / `Failed` /
    /// `Unsupported`); callers map `Ingested` to `Reingested` when updating an
    /// existing note.
    fn extract(&self, raw: &RawFile, bytes: &[u8], current_hash: &str) -> Document {
        let filename = file_name(&raw.rel_path);
        let document = |title: &str, source_type: &str, status, outcome| Document {
            title: title.to_string(),
            source_type: source_type.to_string(),
            source_path: raw.rel_path.clone(),
            source_hash: current_hash.to_string(),
            source_mtime: file_mtime(&raw.abs_path).map(rfc3339),
            ingested_at: rfc3339(self.now),
            status,
            count: None,
            reason: None,
            body: String::new(),
            outcome,
        };

        let Some(kind) = raw.kind else {
            // Unsupported extension: record once so it is not retried forever.
            let reason = UNSUPPORTED_TYPE;
            tracing::warn!(
                item = %raw.rel_path,
                stage = "detect",
                reason,
                "recording unsupported raw file"
            );
            let source_type = file_extension(&raw.rel_path);
            return Document {
                reason: Some(reason.to_string()),
                ..document(
                    filename,
                    &source_type,
                    STATUS_UNSUPPORTED,
                    ItemOutcome::Unsupported,
                )
            };
        };

        match parse_document(filename, bytes, &ChunkOptions::default()) {
            Ok(parsed) => {
                let meta = parsed.meta;
                let title = meta.title.as_deref().unwrap_or(stem(filename));
                let outcome = ItemOutcome::Ingested;
                Document {
                    count: Some((format!("{}_count", meta.unit_label), meta.unit_count)),
                    body: parsed.text,
                    ..document(title, &meta.source_type, STATUS_INGESTED, outcome)
                }
            }
            Err(error) => {
                let (status, outcome) = classify_error(&error);
                if outcome == ItemOutcome::Unsupported {
                    tracing::warn!(
                        item = %raw.rel_path,
                        stage = "extract",
                        reason = %error,
                        "recording unsupported document"
                    );
                }
                Document {
                    reason: Some(error.to_string()),
                    ..document(stem(filename), kind.source_type(), status, outcome)
                }
            }
        }
    }

    /// Bring a note to the new state of its document, without losing what the user wrote into it.
    /// Also returns where the new text is, if it is not in this note.
    fn update(
        &self,
        engine: &NativeVaultEngine,
        note_path: &str,
        document: &Document,
        seconds: &[SecondNote],
    ) -> Result<(ItemOutcome, Option<String>), IngestError> {
        let path = VaultPath::new(note_path);
        // Where the new text is must be said also if the note itself cannot be saved.
        let failed = |reason: &str, second: Option<&(String, bool)>| {
            let more = second.map(|(second, _)| format!("; the new text is in {second}"));
            IngestError::Write {
                path: path.to_string(),
                reason: format!("{reason}{}", more.unwrap_or_default()),
            }
        };
        let mut written_beside = None;
        let mut reason = SAVED_ALL_THE_TIME.to_string();
        for _ in 0..MAX_TRIES {
            let old = match engine.read(&self.vault_root, &path) {
                Ok(old) => old,
                Err(NotesmithError::NoteNotFound { .. }) => {
                    return Err(failed(GONE, written_beside.as_ref()));
                }
                Err(error) => return Err(write_error(&path, error)),
            };
            let before = properties_of(&old);
            // The user can have changed that since the scan or since the last try.
            if !is_note_of(&before, &document.source_path) {
                let reason = format!(
                    "it is not the note of {} any more; the next pass makes another one",
                    document.source_path
                );
                return Err(failed(&reason, written_beside.as_ref()));
            }
            if said(&before, "source_hash") == Some(&document.source_hash)
                && said(&before, "status") != Some(STATUS_FAILED)
            {
                return Ok((ItemOutcome::Unchanged, None));
            }
            let (note, keeps_text) = match update_note(&old, document) {
                Ok(Changed {
                    note, keeps_text, ..
                }) => (Some(note), keeps_text),
                Err(reason) => {
                    tracing::warn!(
                        item = %document.source_path,
                        stage = "update",
                        reason = %reason,
                        note = %path,
                        "the properties of the note stay as they are"
                    );
                    // One that failed has to be tried again.
                    let is_done = !matches!(document.outcome, ItemOutcome::Failed(_));
                    let done = is_done.then(|| note_as_done(&old, document));
                    let is_read = document.outcome == ItemOutcome::Ingested;
                    (done.flatten(), is_read)
                }
            };
            let is_done = || self.known_second(engine, document, seconds).is_some();
            let will_write = match &note {
                Some(note) => *note != old,
                None => keeps_text && !is_done(),
            };
            if will_write {
                // Nothing may be written beside a note that must stay as it is.
                let hash = blake3_of(&old);
                match check_move(&self.vault_root, &path, &path, &hash, false) {
                    Ok(None) => {}
                    Ok(Some(_)) => continue,
                    Err(error) => return Err(write_error(&path, error)),
                }
            }
            // First of all, as the note says then that this version of the document is done.
            let second = match keeps_text {
                true => match self.put_beside(engine, note_path, document, seconds)? {
                    Some(second) => Some(second),
                    None => {
                        reason = format!("as for the one with its new text, {SAVED_ALL_THE_TIME}");
                        continue;
                    }
                },
                false => None,
            };
            let is_written = match &note {
                Some(note) if *note == old => true,
                Some(note) => {
                    self.meanwhile(&path);
                    // The hashes in this note say that the new text is there. Nobody would look for
                    // it again.
                    if let Some((second, _)) = &second {
                        let second = VaultPath::new(second.as_str());
                        if !self.has_text_of(engine, &second, document) {
                            return Err(second_is_gone(note_path, &second));
                        }
                    }
                    let written = self.write_unchanged(engine, &path, &old, note);
                    written.map_err(|error| match error {
                        IngestError::Write { reason, .. } => failed(&reason, second.as_ref()),
                        error => error,
                    })?
                }
                // All that can say that it is done is the second note.
                None if matches!(second, Some((_, false))) => {
                    return Ok((ItemOutcome::Unchanged, None));
                }
                None => true,
            };
            if is_written {
                return Ok(match second {
                    Some((second, _)) => (ItemOutcome::Kept, Some(second)),
                    None => (promote_to_reingest(document.outcome.clone()), None),
                });
            }
            written_beside = second;
            reason = SAVED_ALL_THE_TIME.to_string();
        }
        Err(failed(&reason, written_beside.as_ref()))
    }

    /// Put the new text of a document into a note beside the one at `note_path`. Returns where it is, and
    /// whether it was not there already.
    ///
    /// A second note that the user has not changed gets the new text. If there is none, a further
    /// one is made.
    ///
    /// Returns None if the user has just saved one of them: it must be read again then. If one was
    /// just moved, this is an error, or the same text could be in two notes.
    fn put_beside(
        &self,
        engine: &NativeVaultEngine,
        note_path: &str,
        document: &Document,
        seconds: &[SecondNote],
    ) -> Result<Option<(String, bool)>, IngestError> {
        if let Some(path) = self.known_second(engine, document, seconds) {
            return Ok(Some((path.to_string(), false)));
        }
        for path in seconds_of(document, seconds) {
            match self.update_second(engine, &path, note_path, document)? {
                Second::Written => return Ok(Some((path.to_string(), true))),
                Second::Stays => {}
                Second::Gone => return Err(second_is_gone(note_path, &path)),
                Second::Saved => return Ok(None),
            }
        }
        let content = apply_save_pipeline(&self.render_note(document, Some(note_path)));
        const WHAT: &str = " (new text)";
        let stem = stem_with_room(note_path, WHAT.len() + ROOM_FOR_NUMBER);
        let wanted = VaultPath::new(format!("{stem}{WHAT}.md"));
        let mut path = wanted.clone();
        for number in 1.. {
            match create_note_at(&self.vault_root, &path, &content) {
                Ok(_) => return Ok(Some((path.to_string(), true))),
                Err(NotesmithError::AlreadyExists { .. }) => {}
                Err(error) => return Err(write_error(&path, error)),
            }
            // As in `create_note`: the scan did not see it.
            if self.has_text_of(engine, &path, document) {
                return Ok(Some((path.to_string(), false)));
            }
            match self.update_second(engine, &path, note_path, document)? {
                Second::Written => return Ok(Some((path.to_string(), true))),
                // Also a link that leads nowhere has the name.
                Second::Stays | Second::Gone => {}
                Second::Saved => return Ok(None),
            }
            path = numbered(&wanted, number);
        }
        unreachable!("the numbers do not end")
    }

    /// The second note with the text of this version of the document, if the scan has seen one.
    fn known_second(
        &self,
        engine: &NativeVaultEngine,
        document: &Document,
        seconds: &[SecondNote],
    ) -> Option<VaultPath> {
        seconds_of(document, seconds).find(|path| self.has_text_of(engine, path, document))
    }

    /// Whether this is a second note with the text of this version of the document.
    fn has_text_of(
        &self,
        engine: &NativeVaultEngine,
        note: &VaultPath,
        document: &Document,
    ) -> bool {
        engine.read(&self.vault_root, note).is_ok_and(|content| {
            let properties = properties_of(&content);
            said(&properties, "new_text_from") == Some(&document.source_path)
                && said(&properties, "source_hash") == Some(&document.source_hash)
        })
    }

    /// Give a second note the new text, but only if it is one of this document and the user has not
    /// changed its text.
    fn update_second(
        &self,
        engine: &NativeVaultEngine,
        path: &VaultPath,
        note_path: &str,
        document: &Document,
    ) -> Result<Second, IngestError> {
        let old = match engine.read(&self.vault_root, path) {
            Ok(old) => old,
            Err(NotesmithError::NoteNotFound { .. }) => return Ok(Second::Gone),
            Err(_) => return Ok(Second::Stays),
        };
        if said(&properties_of(&old), "new_text_from") != Some(&document.source_path) {
            return Ok(Second::Stays);
        }
        // The user has marked it as read-only. So it stays, as one with another text does.
        let may_write = check_move(&self.vault_root, path, path, &blake3_of(&old), false);
        if matches!(may_write, Err(NotesmithError::ReadOnly { .. })) {
            return Ok(Second::Stays);
        }
        let changed = update_note(&old, document).ok();
        let Some(Changed { note, .. }) = changed.filter(|changed| changed.has_new_text) else {
            return Ok(Second::Stays);
        };
        let linked = change_properties(&note, |properties| {
            properties.set("belongs_to", link_to(note_path));
        });
        self.meanwhile(path);
        let is_written = self.write_unchanged(engine, path, &old, &linked.unwrap_or(note))?;
        Ok(match is_written {
            true => Second::Written,
            false => Second::Saved,
        })
    }

    /// Move a sidecar note to follow a raw-file rename, so the document is not
    /// re-extracted (ADR 0022 §3). Only what is about the raw file changes in it:
    /// the text and all other properties can be those of the user.
    ///
    /// If its properties cannot be changed, it stays as it is.
    fn rename_note(
        &self,
        engine: &NativeVaultEngine,
        sidecar: &Sidecar,
        raw: &RawFile,
        current_hash: &str,
        new_note_path: &str,
    ) -> Result<Followed, IngestError> {
        let old_path = VaultPath::new(sidecar.note_path.clone());
        let (old_name, new_name) = (file_name(&sidecar.source_path), file_name(&raw.rel_path));
        for _ in 0..MAX_TRIES {
            // Read again, because the user can have saved it since the scan.
            let old = match engine.read(&self.vault_root, &old_path) {
                Ok(old) => old,
                Err(NotesmithError::NoteNotFound { .. }) => {
                    return Err(IngestError::Write {
                        path: old_path.to_string(),
                        reason: GONE.to_string(),
                    });
                }
                Err(error) => return Err(write_error(&old_path, error)),
            };
            if !is_note_of(&properties_of(&old), &sidecar.source_path) {
                return Ok(Followed::No);
            }
            let changed = change_properties(&old, |properties| {
                // Another title is that of the document, or of the user.
                match properties.get("title").and_then(|title| title.as_str()) {
                    Some(title) if title == old_name => properties.set("title", new_name),
                    Some(title) if title == stem(old_name) => {
                        properties.set("title", stem(new_name));
                    }
                    _ => {}
                }
                properties.set("source_path", raw.rel_path.as_str());
                properties.set("source_hash", current_hash);
                if let Some(mtime) = file_mtime(&raw.abs_path) {
                    properties.set("source_mtime", rfc3339(mtime));
                }
                properties.set("ingested_at", rfc3339(self.now));
            });
            let note = match changed {
                Ok(note) => note,
                Err(reason) => {
                    tracing::warn!(
                        item = %raw.rel_path,
                        stage = "rename",
                        reason = %reason,
                        note = %old_path,
                        "the note stays as it is; the renamed file gets a new one"
                    );
                    return Ok(Followed::No);
                }
            };
            if sidecar.note_path == new_note_path {
                self.meanwhile(&old_path);
                if self.write_unchanged(engine, &old_path, &old, &note)? {
                    return Ok(Followed::To(new_note_path.to_string()));
                }
                continue;
            }
            let (path, created) = self.create_note(engine, new_note_path, &raw.rel_path, &note)?;
            let Some(created) = created else {
                // There is a note about this file already, which can have additions as well. So
                // both stay.
                return Ok(Followed::To(path.to_string()));
            };
            self.meanwhile(&old_path);
            match delete_unchanged(&self.vault_root, &old_path, &blake3_of(&old)) {
                // It was saved meanwhile, so the new note is without that. Or it has another name,
                // and there would be two.
                Ok(false) | Err(NotesmithError::NoteNotFound { .. }) => {
                    let _ = delete_unchanged(&self.vault_root, &path, &created.hash);
                }
                Ok(true) => {
                    return Ok(Followed::To(path.to_string()));
                }
                Err(error) => {
                    tracing::warn!(
                        item = %raw.rel_path,
                        stage = "rename",
                        reason = %error,
                        note = %old_path,
                        "the old note could not be deleted"
                    );
                    return Ok(Followed::To(path.to_string()));
                }
            }
        }
        Err(IngestError::Write {
            path: old_path.to_string(),
            reason: SAVED_ALL_THE_TIME.to_string(),
        })
    }

    /// The notes with new texts of a renamed document say where it and its note are now. They stay
    /// where they are.
    fn take_seconds_along(
        &self,
        engine: &NativeVaultEngine,
        seconds: &[SecondNote],
        sidecar: &Sidecar,
        raw: &RawFile,
        note_path: &str,
    ) {
        for second in seconds.iter().filter(|s| s.from == sidecar.source_path) {
            let path = VaultPath::new(second.note_path.as_str());
            let to_text = |error: NotesmithError| error.to_string();
            let changed = change_note(engine, &self.vault_root, &path, to_text, |old| {
                if said(&properties_of(old), "new_text_from") != Some(&sidecar.source_path) {
                    return Err("it is about something else now".to_string());
                }
                let changed = change_properties(old, |properties| {
                    properties.set("belongs_to", link_to(note_path));
                    properties.set("new_text_from", raw.rel_path.as_str());
                });
                let changed = changed.map_err(|reason| reason.to_string())?;
                Ok(apply_save_pipeline(&changed))
            });
            let reason = match changed {
                Ok(WriteResult::Written { .. }) => continue,
                Ok(WriteResult::Conflict { .. }) => "it is saved all the time".to_string(),
                Err(reason) => reason,
            };
            tracing::warn!(
                item = %raw.rel_path,
                stage = "rename",
                reason = %reason,
                note = %path,
                "the note with the new text still names the old file"
            );
        }
    }

    /// Save the first note about `source_path`, and return where it is. A note that is about
    /// something else keeps its name and its content; the new one gets a number then. If there is a
    /// note about `source_path` already, which the scan did not see, nothing is saved, and the
    /// second value is None.
    fn create_note(
        &self,
        engine: &NativeVaultEngine,
        wanted: &str,
        source_path: &str,
        content: &str,
    ) -> Result<(VaultPath, Option<CreatedNote>), IngestError> {
        let content = apply_save_pipeline(content);
        let mut path = VaultPath::new(format!("{}.md", stem_with_room(wanted, 0)));
        let wanted = format!("{}.md", stem_with_room(wanted, ROOM_FOR_NUMBER));
        let wanted = VaultPath::new(wanted);
        for number in 1.. {
            match create_note_at(&self.vault_root, &path, &content) {
                Ok(created) => return Ok((path, Some(created))),
                Err(NotesmithError::AlreadyExists { .. }) => {}
                Err(error) => return Err(write_error(&path, error)),
            }
            // Without this, every pass would add one more.
            if self.is_about(engine, &path, source_path) {
                return Ok((path, None));
            }
            path = numbered(&wanted, number);
        }
        unreachable!("the numbers do not end")
    }

    fn is_about(&self, engine: &NativeVaultEngine, note: &VaultPath, source_path: &str) -> bool {
        engine
            .read(&self.vault_root, note)
            .is_ok_and(|content| is_note_of(&properties_of(&content), source_path))
    }

    /// What a test does to a note at the worst moment.
    fn meanwhile(&self, _path: &VaultPath) {
        #[cfg(test)]
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile(_path);
        }
    }

    /// Save `note`, but only if the note still is `old`. Returns whether it was saved.
    fn write_unchanged(
        &self,
        engine: &NativeVaultEngine,
        path: &VaultPath,
        old: &str,
        note: &str,
    ) -> Result<bool, IngestError> {
        let note = apply_save_pipeline(note);
        let written = engine.write(&self.vault_root, path, Some(&blake3_of(old)), &note);
        match written {
            Ok(WriteResult::Written { .. }) => Ok(true),
            Ok(WriteResult::Conflict { .. }) | Err(NotesmithError::NoteNotFound { .. }) => {
                Ok(false)
            }
            Err(error) => Err(write_error(path, error)),
        }
    }

    /// Render a full sidecar note (provenance frontmatter + extracted body), or
    /// the note with the new text that belongs to the note at `beside`.
    fn render_note(&self, document: &Document, beside: Option<&str>) -> String {
        let text = text_of(document);
        let mut fm = serde_yaml::Mapping::new();
        fm_put(&mut fm, "title", document.title.as_str().into());
        fm_put(&mut fm, "source_type", document.source_type.as_str().into());
        let source_path = document.source_path.as_str();
        match beside {
            None => fm_put(&mut fm, "source_path", source_path.into()),
            // Not `source_path`, which says that a note is the one of a document.
            Some(note_path) => {
                fm_put(&mut fm, "belongs_to", link_to(note_path).into());
                fm_put(&mut fm, "new_text_from", source_path.into());
            }
        }
        fm_put(&mut fm, "source_hash", document.source_hash.as_str().into());
        if let Some(mtime) = &document.source_mtime {
            fm_put(&mut fm, "source_mtime", mtime.as_str().into());
        }
        fm_put(&mut fm, "ingested_at", document.ingested_at.as_str().into());
        fm_put(&mut fm, "status", document.status.into());
        if let Some((field, count)) = &document.count {
            fm_put(&mut fm, field, (*count as u64).into());
        }
        if let Some(reason) = &document.reason {
            fm_put(&mut fm, "reason", reason.as_str().into());
            fm_put(&mut fm, "reason_hash", update::hash_text(reason).into());
        }
        fm_put(&mut fm, "text_hash", update::hash_text(&text).into());
        let yaml = serde_yaml::to_string(&serde_yaml::Value::Mapping(fm)).unwrap_or_default();
        format!("---\n{yaml}---\n{text}")
    }

    /// The sidecar note path wanted for a raw file: mirror its path under the
    /// notes folder with the extension replaced by `.md`. [`Self::create_note`] adds a number if it is taken.
    fn note_path_for(&self, raw_rel: &str) -> String {
        let without_prefix = raw_rel
            .strip_prefix(&format!("{}/", self.raw_dir))
            .unwrap_or(raw_rel);
        let base = match without_prefix.rsplit_once('.') {
            Some((stem, _ext)) => stem,
            None => without_prefix,
        };
        format!("{}/{}.md", self.notes_dir, base)
    }

    fn scan_sidecars(
        &self,
        engine: &NativeVaultEngine,
    ) -> Result<(Vec<Sidecar>, Vec<SecondNote>), IngestError> {
        let notes = engine
            .scan(&self.vault_root)
            .map_err(|error| IngestError::Scan(error.to_string()))?;
        let (mut sidecars, mut seconds) = (Vec::new(), Vec::new());
        for note in notes {
            let Some(frontmatter) = &note.frontmatter else {
                continue;
            };
            if let Some(from) = frontmatter.get_str("new_text_from") {
                seconds.push(SecondNote {
                    note_path: note.path.to_string(),
                    from: from.to_string(),
                });
                continue;
            }
            let Some(source_path) = frontmatter.get_str("source_path") else {
                continue;
            };
            // Only treat notes generated by this worker (pointing into raw_dir).
            if !source_path.starts_with(&format!("{}/", self.raw_dir)) {
                continue;
            }
            let source_hash = frontmatter.get_str("source_hash").unwrap_or_default();
            let status = frontmatter
                .get_str("status")
                .unwrap_or(STATUS_INGESTED)
                .to_string();
            sidecars.push(Sidecar {
                note_path: note.path.to_string(),
                source_path: source_path.to_string(),
                source_hash: source_hash.to_string(),
                status,
            });
        }
        seconds.sort_by(|a: &SecondNote, b| a.note_path.cmp(&b.note_path));
        Ok((sidecars, seconds))
    }

    fn scan_raw_files(&self) -> Vec<RawFile> {
        let raw_root = self.vault_root.join(&self.raw_dir);
        if !raw_root.is_dir() {
            return Vec::new();
        }
        let ledger_rel = self.ledger_rel_path();
        let mut files = Vec::new();
        for entry in walkdir::WalkDir::new(&raw_root)
            .into_iter()
            .filter_map(|entry| entry.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if name.starts_with('.') {
                continue; // skip dotfiles (.DS_Store, partial uploads, etc.)
            }
            let Ok(rel) = entry.path().strip_prefix(&self.vault_root) else {
                continue;
            };
            let Some(rel_str) = rel.to_str() else {
                continue; // non-UTF-8 path: skip
            };
            let rel_path = rel_str.replace('\\', "/");
            if rel_path == ledger_rel {
                continue; // never treat the ingestion ledger as an input
            }
            let kind = DocumentKind::from_filename(&rel_path);
            files.push(RawFile {
                rel_path,
                abs_path: entry.path().to_path_buf(),
                kind,
            });
        }
        files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        files
    }
}

fn seconds_of(document: &Document, seconds: &[SecondNote]) -> impl Iterator<Item = VaultPath> {
    let of_document = seconds.iter().filter(|s| s.from == document.source_path);
    of_document.map(|second| VaultPath::new(second.note_path.as_str()))
}

/// Whether a note with these properties is the one of a document, and not a second one.
fn is_note_of(properties: &serde_yaml::Mapping, source_path: &str) -> bool {
    said(properties, "source_path") == Some(source_path)
        && !properties.contains_key("new_text_from")
}

/// To look for it would take a scan for each, so the next pass does that.
fn second_is_gone(note_path: &str, second: &VaultPath) -> IngestError {
    IngestError::Write {
        path: note_path.to_string(),
        reason: format!("as for the one with its new text, {second}, {GONE}"),
    }
}

fn write_error(path: &VaultPath, error: NotesmithError) -> IngestError {
    IngestError::Write {
        path: path.to_string(),
        reason: error.to_string(),
    }
}

fn promote_to_reingest(outcome: ItemOutcome) -> ItemOutcome {
    match outcome {
        ItemOutcome::Ingested => ItemOutcome::Reingested,
        other => other,
    }
}

/// Map a parse error to a `(status, outcome)`. Malformed input is retryable
/// (`failed`); anything unextractable is terminal (`unsupported`).
fn classify_error(error: &DocumentError) -> (&'static str, ItemOutcome) {
    match error {
        DocumentError::Parse { .. } => (STATUS_FAILED, ItemOutcome::Failed(error.to_string())),
        DocumentError::Empty | DocumentError::Encrypted | DocumentError::Unsupported(_) => {
            (STATUS_UNSUPPORTED, ItemOutcome::Unsupported)
        }
    }
}

fn fm_put(fm: &mut serde_yaml::Mapping, key: &str, value: serde_yaml::Value) {
    fm.insert(serde_yaml::Value::from(key), value);
}

/// The hash by which the vault knows the content of a note.
fn blake3_of(content: &str) -> String {
    blake3::hash(content.as_bytes()).to_hex().to_string()
}

fn hash_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

/// Ledger status token for a state-changing outcome, or `None` for the
/// steady-state `Unchanged` no-op (which is deliberately not logged, #264).
fn ledger_status(outcome: &ItemOutcome) -> Option<&'static str> {
    match outcome {
        ItemOutcome::Ingested => Some("ingested"),
        ItemOutcome::Reingested => Some("reingest"),
        ItemOutcome::Kept => Some("kept"),
        ItemOutcome::Renamed => Some("renamed"),
        ItemOutcome::Failed(_) => Some("failed"),
        ItemOutcome::Unsupported => Some("unsupported"),
        ItemOutcome::Unchanged => None,
    }
}

/// One line of the ledger. All values go through here, so that none can add a field or a line:
/// names of files can have nearly any character.
fn ledger_line(time: &str, note_path: &str, fields: &[(&str, &str)]) -> String {
    let value = |value: &str| one_line(&value.replace('\\', r"\\")).replace('|', r"\u{7c}");
    let mut line = format!("## [{time}] ingest | {}", value(note_path));
    for (name, text) in fields {
        line.push_str(&format!(" | {name}={}", value(text)));
    }
    line + "\n"
}

/// The text with `\n`, `\u{7f}` and so on in place of line breaks and other control characters.
pub fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\r' | '\t' => line.extend(c.escape_default()),
            '\u{2028}' | '\u{2029}' => line.extend(c.escape_unicode()),
            c if c.is_control() => line.extend(c.escape_unicode()),
            c => line.push(c),
        }
    }
    line
}

/// Also if it is empty, or if nobody can say.
fn ends_with_line_break(file: &mut std::fs::File) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};

    let mut last = [0];
    let read = file.seek(SeekFrom::End(-1));
    match read.and_then(|_| file.read_exact(&mut last)) {
        Ok(()) => last == *b"\n",
        Err(_) => true,
    }
}

/// Short, greppable form of a `sha256:…` hash for the ledger line (first 12 hex
/// chars); empty when the source could not be hashed.
fn short_hash(hash: &str) -> String {
    hash.strip_prefix("sha256:")
        .unwrap_or(hash)
        .chars()
        .take(12)
        .collect()
}

fn rfc3339(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn file_mtime(path: &Path) -> Option<DateTime<Utc>> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(DateTime::<Utc>::from(modified))
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name)
}

fn file_extension(rel: &str) -> String {
    let name = file_name(rel);
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_else(|| "unknown".to_string())
}

/// For a number behind the name of a note, such as ` (12345)`.
const ROOM_FOR_NUMBER: usize = 8;

/// The path of a note without `.md`, with the name cut if it would be too long with `more` bytes behind it.
fn stem_with_room(note_path: &str, more: usize) -> String {
    /// What nearly all file systems allow, in bytes.
    const MAX_NAME: usize = 255;

    let stem = note_path.strip_suffix(".md").unwrap_or(note_path);
    let name = file_name(stem);
    let max = MAX_NAME - ".md".len() - more;
    if name.len() <= max {
        return stem.to_string();
    }
    let end = (0..=max).rev().find(|end| name.is_char_boundary(*end));
    let cut = name[..end.unwrap_or(0)].trim_end_matches([' ', '.']);
    format!("{}{cut}", &stem[..stem.len() - name.len()])
}

fn normalize_dir(dir: &str) -> String {
    dir.trim_matches('/').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_a_document_is_saved_as_it_came() {
        let dir = tempfile::tempdir().unwrap();
        let worker = IngestWorker::new(dir.path(), "raw", "notes");
        for (text, end) in [
            ("a  \r\n\tb\u{a0} \r\n\r\n\r\n", ""),
            ("---\nupdated: x\n---\n\n\n", ""),
            ("a\rb\r", ""),
            ("```\ncode   \n```", "\n"),
        ] {
            let document = update::tests::document("T", text);
            let note = worker.render_note(&document, None);
            let saved = apply_save_pipeline(&note);
            let (_, body) = saved.split_once("\n# T\n\n").unwrap();
            assert_eq!(body, format!("{text}{end}"));
        }
    }

    #[test]
    fn folders_outside_the_vault_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(dir.path().join("other")).unwrap();
        std::fs::write(dir.path().join("other/a.txt"), "x").unwrap();
        for (raw, notes) in [
            ("../other", "notes"),
            ("raw", "../other"),
            (".notesmith/scripts", "notes"),
            ("raw", ".notesmith/scripts"),
        ] {
            let result = IngestWorker::new(&root, raw, notes).run();
            assert!(matches!(result, Err(IngestError::Folder(_))));
        }
        assert_eq!(
            std::fs::read_dir(dir.path().join("other")).unwrap().count(),
            1
        );
    }

    #[test]
    fn note_path_mirrors_raw_path_under_notes_dir() {
        let worker = IngestWorker::new("/vault", "raw", "ingested");
        assert_eq!(worker.note_path_for("raw/talk.pdf"), "ingested/talk.md");
        assert_eq!(worker.note_path_for("raw/sub/a.epub"), "ingested/sub/a.md");
    }

    #[test]
    fn the_ledger_does_not_say_where_the_vault_is() {
        let reason = |root: &str| {
            let worker = IngestWorker::new(root, "raw", "ingested");
            worker.ledger_reason("no: /a/vault/x.md\nis\r\nread-only")
        };
        assert_eq!(reason("/a/vault"), "no: <vault>/x.md\nis\r\nread-only");
        assert_eq!(reason("."), "no: /a/vault/x.md\nis\r\nread-only");
    }

    #[test]
    fn a_long_name_is_cut_between_letters() {
        assert_eq!(stem_with_room("a/b. .md", 20), "a/b. ");
        let long = format!("a/{}.md", "ä".repeat(126));
        assert_eq!(stem_with_room(&long, 0), long.trim_end_matches(".md"));
        for more in 1..20 {
            let cut = stem_with_room(&long, more);
            assert_eq!(cut, format!("a/{}", "ä".repeat((252 - more) / 2)));
        }
    }

    #[test]
    fn hash_is_sha256_prefixed_and_stable() {
        let a = hash_bytes(b"hello");
        assert!(a.starts_with("sha256:"));
        assert_eq!(a, hash_bytes(b"hello"));
        assert_ne!(a, hash_bytes(b"world"));
    }

    #[test]
    fn parse_error_classification() {
        assert_eq!(
            classify_error(&DocumentError::Parse {
                kind: "pdf",
                reason: "boom".into()
            })
            .1,
            ItemOutcome::Failed("failed to parse pdf document: boom".to_string())
        );
        assert_eq!(
            classify_error(&DocumentError::Empty).1,
            ItemOutcome::Unsupported
        );
        assert_eq!(
            classify_error(&DocumentError::Encrypted).1,
            ItemOutcome::Unsupported
        );
    }

    #[test]
    fn normalize_dir_strips_slashes() {
        assert_eq!(normalize_dir("/raw/"), "raw");
        assert_eq!(normalize_dir("ingested"), "ingested");
    }

    #[test]
    fn ledger_status_skips_only_unchanged() {
        assert_eq!(ledger_status(&ItemOutcome::Ingested), Some("ingested"));
        assert_eq!(ledger_status(&ItemOutcome::Reingested), Some("reingest"));
        assert_eq!(ledger_status(&ItemOutcome::Kept), Some("kept"));
        assert_eq!(ledger_status(&ItemOutcome::Renamed), Some("renamed"));
        assert_eq!(
            ledger_status(&ItemOutcome::Failed(String::new())),
            Some("failed")
        );
        assert_eq!(
            ledger_status(&ItemOutcome::Unsupported),
            Some("unsupported")
        );
        assert_eq!(ledger_status(&ItemOutcome::Unchanged), None);
    }

    #[test]
    fn short_hash_trims_prefix_and_length() {
        assert_eq!(short_hash("sha256:0123456789abcdef00"), "0123456789ab");
        assert_eq!(short_hash(""), "");
        assert_eq!(short_hash("sha256:abc"), "abc");
    }
}
