use crate::{
    new_folder::create_folders,
    parse_note,
    rename::{ChangeFailed, change_and_move},
    rename_new, same_entry,
    temp_file::{TempFile, file_system_of, lock_changes, lock_move},
};
use notesmith_core::{
    Note, NotesmithError, VaultEngine, VaultName, VaultPath, WriteResult, is_markdown_file_name,
    is_reserved_folder, traits::Result,
};
use notesmith_ofm::normal_path;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use walkdir::{DirEntry, WalkDir};

pub struct NativeVaultEngine;

impl VaultEngine for NativeVaultEngine {
    fn scan(&self, root: &Path) -> Result<Vec<Note>> {
        Ok(read_notes(root, root).found)
    }

    fn read(&self, root: &Path, path: &VaultPath) -> Result<String> {
        read_note_file(&path.resolve_file(root)?, path)
    }

    fn write(
        &self,
        root: &Path,
        path: &VaultPath,
        expected_hash: Option<&str>,
        content: &str,
    ) -> Result<WriteResult> {
        write_with(root, path, expected_hash, content, &|| Ok(()))
    }

    fn delete(&self, root: &Path, path: &VaultPath) -> Result<()> {
        let note = path.resolve_for_writing(root)?;
        let _lock = lock_changes(&note);
        remove_note_file(&note, path)
    }

    fn move_path(&self, root: &Path, from: &VaultPath, to: &VaultPath) -> Result<()> {
        move_path_with(root, from, to, || {})
    }

    fn move_changed(
        &self,
        root: &Path,
        from: &VaultPath,
        to: &VaultPath,
        expected_hash: &str,
        content: &str,
        replace: bool,
    ) -> Result<WriteResult> {
        move_changed_with(root, from, to, expected_hash, content, replace, || {})
    }
}

/// [`VaultEngine::write`], which asks `may_save` when all else is done and only the new file has to take the place of the old one.
/// Nothing is saved if that fails. It must not take long, because others wait for the lock.
pub(crate) fn write_with<E: From<NotesmithError>>(
    root: &Path,
    path: &VaultPath,
    expected_hash: Option<&str>,
    content: &str,
    may_save: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<WriteResult, E> {
    let destination = path.resolve_for_writing(root)?;
    // Before anything is written, as a refused save must not create folders.
    if let Some(conflict) = conflict(&destination, path, expected_hash)? {
        return Ok(conflict);
    }
    refuse_read_only(&destination, path)?;
    if let Some(parent) = destination.parent() {
        create_folders(parent).map_err(|err| write_error(err, path))?;
    }
    let temp =
        TempFile::write(&destination, content.as_bytes()).map_err(|err| write_error(err, path))?;
    {
        // Of several saves with the same hash only one may succeed.
        let _lock = lock_changes(&destination);
        if let Some(conflict) = conflict(&destination, path, expected_hash)? {
            return Ok(conflict);
        }
        may_save()?;
        temp.replace(&destination)
            .map_err(|err| write_error(err, path))?;
    }

    Ok(WriteResult::Written {
        hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
    })
}

/// [`VaultEngine::move_path`], which calls `between` when the folder of the new place is there.
fn move_path_with(
    root: &Path,
    from: &VaultPath,
    to: &VaultPath,
    between: impl FnOnce(),
) -> Result<()> {
    let from_abs = from.resolve_for_writing(root)?;
    let to_abs = to.resolve_for_writing(root)?;
    if from_abs.is_dir() {
        return Err(refused(from, "it is a folder, not a note"));
    }
    let metadata = fs::symlink_metadata(&from_abs).map_err(|err| read_error(err, from))?;
    // The target of a relative link counts from the folder of the link. In another folder
    // the link would lead elsewhere, possibly out of the vault.
    if metadata.is_symlink()
        && from_abs.parent() != to_abs.parent()
        && fs::read_link(&from_abs).is_ok_and(|target| target.is_relative())
    {
        return Err(refused(
            from,
            "it is a relative link, which cannot move to another folder",
        ));
    }
    if let Some(parent) = to_abs.parent() {
        create_folders(parent).map_err(|err| write_error(err, to))?;
    }
    between();
    rename_new(&from_abs, &to_abs).map_err(|err| move_error(err, &from_abs, from, to))
}

/// [`VaultEngine::move_changed`], which calls `between` when the new note is there and the old
/// one is not removed yet.
fn move_changed_with(
    root: &Path,
    from: &VaultPath,
    to: &VaultPath,
    expected_hash: &str,
    content: &str,
    replace: bool,
    between: impl FnOnce(),
) -> Result<WriteResult> {
    // Before a folder is created for a move that is refused.
    if let Some(conflict) = check_move(root, from, to, expected_hash, replace)? {
        return Ok(conflict);
    }
    let from_abs = from.resolve_for_writing(root)?;
    let to_abs = to.resolve_for_writing(root)?;
    if let Some(folder) = to_abs.parent() {
        create_folders(folder).map_err(|err| write_error(err, to))?;
    }
    // All that is slow, or that a full disk stops, comes before anything changes.
    let temp = TempFile::write_like(&from_abs, &to_abs, content.as_bytes())
        .map_err(|err| write_error(err, to))?;
    {
        // Nobody may save the note between the look at it and its removal.
        let _lock = lock_move(&from_abs, &to_abs);
        if let Some(conflict) = conflict(&from_abs, from, Some(expected_hash))? {
            return Ok(conflict);
        }
        change_and_move(temp, &from_abs, expected_hash, &to_abs, replace, between).map_err(
            |failed| match failed {
                ChangeFailed::NotSaved(err) if err.kind() == ErrorKind::AlreadyExists => {
                    NotesmithError::AlreadyExists { path: to.clone() }
                }
                ChangeFailed::NotSaved(err) => write_error(err, to),
                ChangeFailed::NotRemoved(reason) => NotesmithError::OldNoteLeft {
                    from: from.clone(),
                    to: to.clone(),
                    reason,
                },
            },
        )?;
    }
    Ok(WriteResult::Written {
        hash: blake3::hash(content.as_bytes()).to_hex().to_string(),
    })
}

/// Why [`VaultEngine::move_changed`] would refuse, as far as that can be known before: what is at `to` is not looked at without
/// `replace`, and a full disk shows only when something is written. The result is a conflict if the note has another text.
pub fn check_move(
    root: &Path,
    from: &VaultPath,
    to: &VaultPath,
    expected_hash: &str,
    replace: bool,
) -> Result<Option<WriteResult>> {
    let from_abs = from.resolve_for_writing(root)?;
    let to_abs = to.resolve_for_writing(root)?;
    if from_abs.is_dir() {
        return Err(refused(from, "it is a folder, not a note"));
    }
    if let Some(conflict) = conflict(&from_abs, from, Some(expected_hash))? {
        return Ok(Some(conflict));
    }
    refuse_read_only(&from_abs, from)?;
    if replace {
        refuse_read_only(&to_abs, to)?;
        if to_abs.is_dir() {
            return Err(write_error(ErrorKind::IsADirectory.into(), to));
        }
    }
    let (Some(old_folder), Some(new_folder)) = (from_abs.parent(), to_abs.parent()) else {
        return Err(refused(from, "it names no file"));
    };
    // Otherwise each try would leave another copy.
    if !may_change_folder(old_folder) {
        return Err(folder_closed(from));
    }
    // The others are made in this one. A link that leads nowhere is there as well, and no folder.
    let is_there = |it: &&Path| it.symlink_metadata().is_ok();
    let there = new_folder.ancestors().find(is_there);
    let there = there.unwrap_or(new_folder);
    if !there.is_dir() {
        return Err(write_error(ErrorKind::NotADirectory.into(), to));
    }
    if !may_change_folder(there) {
        return Err(folder_closed(to));
    }
    // The lock of a move is only for one of them.
    if file_system_of(old_folder) != file_system_of(there) {
        return Err(refused(to, OTHER_FILE_SYSTEM));
    }
    Ok(None)
}

/// The same for all names of one place: links to folders are followed, and folders that are not there yet are taken as they are
/// written. A link at the place itself is not followed.
pub fn real_place(root: &Path, path: &VaultPath) -> Result<PathBuf> {
    let file = path.resolve_for_writing(root)?;
    let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
        return Err(refused(path, "it names no file"));
    };
    let there = folder.ancestors().find(|it| it.exists());
    let there = there.unwrap_or(folder);
    let mut place = fs::canonicalize(there).unwrap_or_else(|_| there.to_path_buf());
    // Their parts, so without a `.` between them.
    place.extend(folder.strip_prefix(there).into_iter().flatten());
    place.push(name);
    Ok(match folds_names(root) {
        true => folded(&place),
        false => place,
    })
}

/// Whether `a` and `A` are the same file on the disk of this vault.
fn folds_names(root: &Path) -> bool {
    same_entry(&root.join(".notesmith"), &root.join(".NOTESMITH"))
}

fn folded(place: &Path) -> PathBuf {
    normal_path(&place.to_string_lossy()).to_lowercase().into()
}

const OTHER_FILE_SYSTEM: &str =
    "it is on another disk or file system, and notes cannot be moved between them";

/// Whether files in this folder can be created and removed, as far as that can be asked.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn may_change_folder(folder: &Path) -> bool {
    use rustix::fs::{Access, access};

    !matches!(
        access(folder, Access::WRITE_OK | Access::EXEC_OK).map_err(|error| error.kind()),
        Err(ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem)
    )
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn may_change_folder(_: &Path) -> bool {
    true
}

fn folder_closed(path: &VaultPath) -> NotesmithError {
    NotesmithError::FolderReadOnly { path: path.clone() }
}

/// Fails if there is a note that nobody may write to. Replacing it would need no such right.
fn refuse_read_only(note: &Path, path: &VaultPath) -> Result<()> {
    match fs::metadata(note) {
        Ok(file) if file.is_file() && file.permissions().readonly() => {
            Err(NotesmithError::ReadOnly { path: path.clone() })
        }
        _ => Ok(()),
    }
}

/// Delete a note, but only if it still has the text with `expected_hash`. Returns whether it was
/// deleted. Nobody who uses this crate can save another text between the look and the deletion.
///
/// A link to a file is refused: the text is in another folder then, which is not locked here.
pub fn delete_unchanged(root: &Path, path: &VaultPath, expected_hash: &str) -> Result<bool> {
    let note = path.resolve_for_writing(root)?;
    let _lock = lock_changes(&note);
    if note.is_symlink() {
        return Err(refused(path, "it is a link to another file"));
    }
    if conflict(&note, path, Some(expected_hash))?.is_some() {
        return Ok(false);
    }
    remove_note_file(&note, path).map(|()| true)
}

/// Hold [`lock_changes`] for this.
fn remove_note_file(note: &Path, path: &VaultPath) -> Result<()> {
    fs::remove_file(note).map_err(|err| match err.kind() {
        // Some systems also say this of a folder.
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem if !note.is_dir() => {
            folder_closed(path)
        }
        _ => read_error(err, path),
    })
}

/// Whether a change must be refused, as the note is not the one that the caller has read.
fn conflict(
    note: &Path,
    path: &VaultPath,
    expected_hash: Option<&str>,
) -> Result<Option<WriteResult>> {
    let Some(expected) = expected_hash else {
        return Ok(None);
    };
    let actual = match fs::read(note) {
        Ok(existing) => blake3::hash(&existing).to_hex().to_string(),
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        // A note that nobody may read is mostly one that nobody may write either.
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            refuse_read_only(note, path)?;
            return Err(NotesmithError::NotReadable { path: path.clone() });
        }
        Err(err) => return Err(write_error(err, path)),
    };
    Ok((actual != expected).then(|| WriteResult::Conflict {
        expected: expected.to_string(),
        actual,
    }))
}

fn refused(path: &VaultPath, reason: &'static str) -> NotesmithError {
    NotesmithError::InvalidPath {
        path: path.to_string(),
        reason,
    }
}

/// An error of a file that should be there. A folder, or a path below a file, is no note.
fn read_error(err: io::Error, path: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory => {
            NotesmithError::NoteNotFound { path: path.clone() }
        }
        ErrorKind::PermissionDenied => NotesmithError::NotReadable { path: path.clone() },
        _ => name_error(err, path),
    }
}

/// An error of a note that should get another path.
fn move_error(err: io::Error, from_abs: &Path, from: &VaultPath, to: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::AlreadyExists => NotesmithError::AlreadyExists { path: to.clone() },
        // If the note is still there, it is the folder of the new place that is not.
        ErrorKind::NotFound if fs::symlink_metadata(from_abs).is_err() => {
            NotesmithError::NoteNotFound { path: from.clone() }
        }
        ErrorKind::CrossesDevices => refused(to, OTHER_FILE_SYSTEM),
        ErrorKind::PermissionDenied if !from_abs.parent().is_some_and(may_change_folder) => {
            folder_closed(from)
        }
        _ => write_error(err, to),
    }
}

/// An error of a file that should be created or replaced.
pub(crate) fn write_error(err: io::Error, path: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::NotADirectory | ErrorKind::AlreadyExists => {
            refused(path, "one of its folders is a file")
        }
        ErrorKind::IsADirectory => refused(path, "a folder has this name"),
        // The folder was there or was created just before.
        ErrorKind::NotFound => NotesmithError::FolderGone { path: path.clone() },
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => folder_closed(path),
        _ => name_error(err, path),
    }
}

fn name_error(err: io::Error, path: &VaultPath) -> NotesmithError {
    match err.kind() {
        ErrorKind::InvalidFilename => refused(path, "a name in it is too long for this system"),
        _ => err.into(),
    }
}

/// What a look into a folder of the vault found.
#[derive(Debug)]
pub struct InFolder<T> {
    pub found: Vec<T>,
    /// Notes and folders that are there, but cannot be read, relative to the vault. What was
    /// known of them can still be right.
    pub unreadable: Vec<String>,
    /// The paths of files that are no notes, if notes were looked for. Links can lead to them.
    pub others: Vec<String>,
}

impl<T> Default for InFolder<T> {
    fn default() -> Self {
        Self {
            found: Vec::new(),
            unreadable: Vec::new(),
            others: Vec::new(),
        }
    }
}

/// The notes in a folder of the vault and the folders in it, as [`VaultEngine::scan`] would
/// find them there. None if a scan does not go into this folder.
pub fn notes_in_folder(root: &Path, folder: &str) -> InFolder<Note> {
    match real_folder(root, folder) {
        Ok(Some(start)) => read_notes(root, &start),
        Ok(None) => InFolder::default(),
        Err(error) => {
            tracing::warn!("folder {folder} cannot be read: {error}");
            InFolder {
                unreadable: vec![folder.to_string()],
                ..InFolder::default()
            }
        }
    }
}

/// The paths of all files that [`VaultEngine::scan`] would read.
pub fn note_paths(root: &Path) -> InFolder<String> {
    let notes = notes_and_files(root);
    InFolder {
        found: notes.found.into_iter().map(|(path, _)| path).collect(),
        unreadable: notes.unreadable,
        others: notes.others,
    }
}

/// [`note_paths`], each with the file to read. A path is not always enough to find that: a name can have a `\\`, or
/// bytes that are no UTF-8.
pub fn notes_and_files(root: &Path) -> InFolder<(String, PathBuf)> {
    let files = note_files(root, root);
    let found = files.found.into_iter().filter_map(|file| {
        let path = relative_vault_path(root, &file).ok()?;
        Some((path.to_string(), file))
    });
    InFolder {
        found: found.collect(),
        unreadable: files.unreadable,
        others: files.others,
    }
}

/// Tells whether a file was changed since, without reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    size: u64,
    modified: Option<SystemTime>,
    /// Also for a file that was put here with the time that it had elsewhere.
    #[cfg(unix)]
    changed: (i64, i64),
}

impl FileStamp {
    pub fn size(&self) -> u64 {
        self.size
    }

    /// How long ago the file was changed or put here, by the clock of its drive. `None` if that
    /// is still to come.
    pub fn age(&self) -> Option<Duration> {
        let age = self.modified?.elapsed().ok()?;
        #[cfg(unix)]
        let age = {
            let changed = Duration::new(self.changed.0.try_into().ok()?, self.changed.1 as u32);
            age.min((SystemTime::UNIX_EPOCH + changed).elapsed().ok()?)
        };
        Some(age)
    }

    /// `None` if there is no such file, or it cannot be read.
    pub fn of(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        Some(Self {
            size: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            changed: {
                use std::os::unix::fs::MetadataExt;
                (metadata.ctime(), metadata.ctime_nsec())
            },
        })
    }
}

/// The stamps of all files that [`VaultEngine::scan`] would read, by their paths.
pub fn note_stamps(root: &Path) -> HashMap<String, FileStamp> {
    let paths = note_paths(root).found.into_iter();
    paths
        .filter_map(|path| Some((path.clone(), FileStamp::of(&root.join(path))?)))
        .collect()
}

/// The paths of all files of the vault that a note can show or link to, in order. It goes into the
/// same folders as [`VaultEngine::scan`]. Of what is hidden, by its own name or by a folder, there
/// are only the notes, which the index has too.
///
/// Files whose names cannot be written as a vault path are left out: no request could name them.
pub fn file_paths(root: &Path) -> io::Result<InFolder<String>> {
    // A vault whose folder is gone must not look like an empty one.
    fs::read_dir(root)?;
    let mut files = InFolder::default();
    let entries = WalkDir::new(root)
        .into_iter()
        .filter_entry(|entry| !should_skip_entry(entry));
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                if !error.io_error().is_some_and(is_gone) {
                    tracing::warn!("skipping unreadable entry: {error}");
                    let path = error.path().and_then(|path| path_in_vault(root, path));
                    files.unreadable.push(path.unwrap_or_default());
                }
                continue;
            }
        };
        if entry.file_type().is_dir() {
            continue;
        }
        let Some(path) = path_in_vault(root, entry.path()) else {
            continue;
        };
        let is_hidden = path.split('/').any(|name| name.starts_with('.'));
        if is_hidden && !is_markdown_file_name(entry.path()) {
            continue;
        }
        let is_file = entry.file_type().is_file()
            || entry.file_type().is_symlink()
                && fs::metadata(entry.path()).is_ok_and(|target| target.is_file());
        if is_file {
            files.found.push(path);
        }
    }
    files.found.sort_unstable();
    Ok(files)
}

/// The text that names this file in requests, if there is one that leads back to it.
fn path_in_vault(root: &Path, path: &Path) -> Option<String> {
    let mut text = String::new();
    for name in path.strip_prefix(root).ok()?.components() {
        let name = name.as_os_str().to_str()?;
        // On Unix it can be part of a name, and requests with it are refused.
        if name.contains('\\') {
            return None;
        }
        if !text.is_empty() {
            text.push('/');
        }
        text.push_str(name);
    }
    Some(text)
}

/// Where a folder is on the disk, if there is one with exactly this name that a scan of the
/// vault goes into: not a link, and none that belongs to Notesmith, Obsidian or git. An error
/// means that it could not be found out.
pub fn real_folder(root: &Path, folder: &str) -> io::Result<Option<PathBuf>> {
    let mut path = root.to_path_buf();
    for name in folder.split('/').filter(|name| !name.is_empty()) {
        if matches!(name, "." | "..") || is_reserved_folder(name) {
            return Ok(None);
        }
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && has_this_name(&path)? => {}
            Ok(_) => return Ok(None),
            Err(error) if is_gone(&error) => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    Ok(Some(path))
}

/// Whether the error means that there is nothing, and not that it cannot be seen.
pub fn is_gone(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Whether the name is not only another spelling, on a disk where `a` and `A` are the same.
fn has_this_name(path: &Path) -> io::Result<bool> {
    let (Some(name), Some(parent)) = (path.file_name(), path.parent()) else {
        return Ok(false);
    };
    // Faster than to read the whole folder around it.
    if path
        .canonicalize()
        .is_ok_and(|real| real.file_name() == Some(name))
    {
        return Ok(true);
    }
    for entry in fs::read_dir(parent)? {
        if entry?.file_name() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

fn note_files(root: &Path, start: &Path) -> InFolder<PathBuf> {
    let mut files = InFolder::default();
    let mut unreadable = |path: &Path| {
        // Without a path it can be anywhere.
        let path = relative_vault_path(root, path).map_or(String::new(), |path| path.to_string());
        files.unreadable.push(path);
    };
    let entries = WalkDir::new(start)
        .into_iter()
        .filter_entry(|entry| !should_skip_entry(entry));
    for entry in entries {
        match entry {
            Ok(entry) if !is_markdown_file_name(entry.path()) => {
                files.others.extend(other_file(root, &entry));
            }
            Ok(entry) if entry.file_type().is_file() => files.found.push(entry.into_path()),
            Ok(entry) if entry.file_type().is_symlink() => match fs::metadata(entry.path()) {
                Ok(target) if target.is_file() => files.found.push(entry.into_path()),
                Err(error) if !is_gone(&error) => unreadable(entry.path()),
                _ => {}
            },
            Ok(_) => {}
            Err(error) => {
                tracing::warn!("skipping unreadable entry: {error}");
                if !error.io_error().is_some_and(is_gone) {
                    unreadable(error.path().unwrap_or(Path::new("")));
                }
            }
        }
    }
    files
}

/// The files of [`notes_and_files`] that are links on the disk, by their paths in the vault, and the file that each of them leads to. One
/// that leads nowhere is not there. Nothing is read.
pub fn links_on_disk(root: &Path) -> BTreeMap<String, PathBuf> {
    let entries = WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| !should_skip_entry(entry));
    let links = entries
        .flatten()
        .filter(|entry| entry.file_type().is_symlink());
    let links = links.filter_map(|entry| {
        let path = if is_markdown_file_name(entry.path()) {
            relative_vault_path(root, entry.path()).ok()?.to_string()
        } else {
            other_file(root, &entry)?
        };
        let real = fs::canonicalize(entry.path()).ok()?;
        real.is_file().then_some((path, real))
    });
    links.collect()
}

/// The path of a file that is no note, if a link can lead to it.
fn other_file(root: &Path, entry: &DirEntry) -> Option<String> {
    let kind = entry.file_type();
    let is_file = || kind.is_file() || kind.is_symlink() && entry.path().is_file();
    let path = path_in_vault(root, entry.path())?;
    (can_be_other_file(&path) && is_file()).then_some(path)
}

/// Whether a file at this path of the vault is no note, and links can lead to it.
pub fn can_be_other_file(path: &str) -> bool {
    notesmith_ofm::is_seen_file(path)
        && !path.split('/').any(is_reserved_folder)
        && !is_markdown_file_name(Path::new(path))
}

fn read_notes(root: &Path, start: &Path) -> InFolder<Note> {
    let vault_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .map(VaultName::new)
        .unwrap_or_else(|| VaultName::new("vault"));

    let files = note_files(root, start);
    let mut notes = InFolder {
        found: Vec::with_capacity(files.found.len()),
        unreadable: files.unreadable,
        others: files.others,
    };
    for path in files.found {
        // Per ADR 0009, a single unreadable/malformed note (e.g. a non-UTF-8 file) must not
        // abort the whole vault scan. Skip it with a structured warning and keep indexing the
        // rest.
        match load_note(root, &vault_name, &path) {
            Ok(note) => notes.found.push(note),
            Err(NotesmithError::NoteNotFound { .. }) => {}
            Err(err) => {
                tracing::warn!(
                    note = %path.display(),
                    stage = "read",
                    reason = %err,
                    "skipping note that failed to load during scan"
                );
                if let Ok(path) = relative_vault_path(root, &path) {
                    notes.unreadable.push(path.to_string());
                }
            }
        }
    }
    notes
        .found
        .sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));
    notes
}

fn load_note(root: &Path, vault_name: &VaultName, absolute_path: &Path) -> Result<Note> {
    let path = relative_vault_path(root, absolute_path)?;
    let content = read_note_file(absolute_path, &path)?;
    Ok(parse_note(vault_name, &path, &content))
}

fn read_note_file(path: &Path, vault_path: &VaultPath) -> Result<String> {
    fs::read_to_string(path).map_err(|err| read_error(err, vault_path))
}

fn relative_vault_path(root: &Path, absolute_path: &Path) -> Result<VaultPath> {
    absolute_path
        .strip_prefix(root)
        .map(|relative| VaultPath::new(relative.to_string_lossy().replace('\\', "/")))
        .map_err(|err| NotesmithError::Other(err.to_string()))
}

fn should_skip_entry(entry: &DirEntry) -> bool {
    entry.file_type().is_dir()
        && entry.depth() > 0
        && is_reserved_folder(&entry.file_name().to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};
    use std::{fs, path::Path};
    use tempfile::TempDir;
    use walkdir::WalkDir;

    fn write_file(root: &TempDir, relative: &str, content: &str) {
        let path = root.path().join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn find_entry(root: &Path, name: &str) -> DirEntry {
        WalkDir::new(root)
            .into_iter()
            .filter_map(std::result::Result::ok)
            .find(|entry| entry.file_name().to_str() == Some(name))
            .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn all_names_of_a_place_are_the_same_place() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("a")).unwrap();
        std::os::unix::fs::symlink("a", root.path().join("link")).unwrap();
        let place = |path: &str| real_place(root.path(), &VaultPath::new(path)).unwrap();
        for (one, other) in [
            ("a/n.md", "a/./n.md"),
            ("a/n.md", "./a//n.md"),
            ("a/n.md", "link/n.md"),
            ("a/b/c/n.md", "link/b/./c/n.md"),
            ("new/n.md", "new/./n.md"),
        ] {
            assert_eq!(place(one), place(other), "{one} {other}");
        }
        assert_ne!(place("a/n.md"), place("n.md"));
        assert_ne!(place("new/a/n.md"), place("new/b/n.md"));
        // On a disk where the case of letters does not matter.
        assert_ne!(place("a/n.md"), place("a/N.md"));
        assert_eq!(
            folded(Path::new("a/u\u{308}.md")),
            folded(Path::new("A/\u{dc}.md"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_list_has_what_a_note_can_show_and_the_notes_that_are_hidden() {
        use std::os::unix::{ffi::OsStrExt, fs::symlink};

        let outside = tempfile::tempdir().unwrap();
        write_file(&outside, "far.png", "");
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "b.md",
            "a/film.mp4",
            "a/e\u{301}.png",
            "No ending",
            ".dot.md",
            ".dot.png",
            ".hidden/n.md",
            ".hidden/p.png",
            ".hidden/sub/p.png",
            ".git/p.png",
            "a/.obsidian/n.md",
            ".notesmith/p.png",
            "back\\slash.png",
        ] {
            write_file(&dir, path, "");
        }
        let root = dir.path();
        fs::write(root.join(std::ffi::OsStr::from_bytes(b"\xff.png")), "").unwrap();
        symlink(outside.path().join("far.png"), root.join("link.png")).unwrap();
        symlink(outside.path(), root.join("folder")).unwrap();
        symlink("a", root.join("inner")).unwrap();
        symlink("round.png", root.join("round.png")).unwrap();
        symlink("nothing", root.join("broken.png")).unwrap();

        let files = file_paths(root).unwrap();
        assert_eq!(
            files.found,
            [
                ".dot.md",
                ".hidden/n.md",
                "No ending",
                "a/e\u{301}.png",
                "a/film.mp4",
                "b.md",
                "link.png",
            ]
        );
        assert_eq!(files.unreadable, [""; 0]);

        assert!(file_paths(&root.join("gone")).is_err());
        assert!(file_paths(&root.join("b.md")).is_err());
    }

    const NOTE: &str = "old text";

    /// Notes at `from`, and at `to` if `taken`, with one step of a move done when `between` is
    /// called. The process could end there.
    fn move_with(
        root: &Path,
        to: &str,
        replace: bool,
        between: impl FnOnce(),
    ) -> Result<WriteResult> {
        let hash = blake3::hash(NOTE.as_bytes()).to_hex();
        let (from, to) = (VaultPath::new("In/n.md"), VaultPath::new(to));
        move_changed_with(root, &from, &to, &hash, "new text", replace, between)
    }

    #[test]
    fn a_move_that_ends_in_the_middle_loses_nothing() {
        for replace in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::create_dir(root.join("In")).unwrap();
            fs::create_dir(root.join("Out")).unwrap();
            fs::write(root.join("In/n.md"), NOTE).unwrap();
            if replace {
                fs::write(root.join("Out/n.md"), "in the way").unwrap();
            }
            let text = |path: &str| fs::read_to_string(root.join(path)).unwrap();
            let names = || {
                let mut names = Vec::new();
                for folder in ["In", "Out"] {
                    names.extend(
                        fs::read_dir(root.join(folder))
                            .unwrap()
                            .map(|entry| entry.unwrap().file_name()),
                    );
                }
                names
            };
            let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                move_with(root, "Out/n.md", replace, || {
                    assert_eq!(
                        (text("In/n.md").as_str(), text("Out/n.md").as_str()),
                        (NOTE, "new text")
                    );
                    assert_eq!(names(), ["n.md", "n.md"], "no hidden file is left");
                    panic!("ended");
                })
            }));
            assert_eq!(*ended.unwrap_err().downcast::<&str>().unwrap(), "ended");
            assert_eq!(
                (text("In/n.md").as_str(), text("Out/n.md").as_str()),
                (NOTE, "new text")
            );

            // The same request again: it finishes, or says what is in the way.
            let again = move_with(root, "Out/n.md", replace, || {});
            if replace {
                assert!(matches!(again, Ok(WriteResult::Written { .. })));
                assert_eq!(names(), ["n.md"]);
            } else {
                assert!(matches!(again, Err(NotesmithError::AlreadyExists { .. })));
            }
            assert_eq!(text("Out/n.md"), "new text");
        }
    }

    #[test]
    fn an_old_note_that_cannot_be_removed_is_told() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("In")).unwrap();
        let from = dir.path().join("In/n.md");
        fs::write(&from, NOTE).unwrap();
        let error = move_with(dir.path(), "n.md", false, || {
            // Something that is not removed as a file, also if the tests run as root.
            fs::remove_file(&from).unwrap();
            fs::create_dir(&from).unwrap();
        })
        .unwrap_err();
        assert!(
            matches!(&error, NotesmithError::OldNoteLeft { .. }),
            "{error}"
        );
        let error = error.to_string();
        assert!(
            error.contains("In/n.md") && error.contains("both are there"),
            "{error}"
        );
        assert!(from.exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("n.md")).unwrap(),
            "new text"
        );
    }

    #[test]
    fn an_old_note_that_was_saved_again_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("In")).unwrap();
        let from = dir.path().join("In/n.md");
        fs::write(&from, NOTE).unwrap();
        // As an editor does it, which does not know the lock.
        let error = move_with(dir.path(), "n.md", false, || {
            fs::write(&from, "theirs").unwrap()
        });
        let error = error.unwrap_err();
        assert!(
            matches!(&error, NotesmithError::OldNoteLeft { .. }),
            "{error}"
        );
        assert!(
            error
                .to_string()
                .ends_with("it was saved again in the meantime"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&from).unwrap(), "theirs");
        assert_eq!(
            fs::read_to_string(dir.path().join("n.md")).unwrap(),
            "new text"
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_old_note_in_a_folder_that_was_closed_is_told() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("In");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("n.md"), NOTE).unwrap();
        let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        let result = move_with(dir.path(), "n.md", false, || allow(0o555));
        allow(0o755);
        // Root may remove it.
        if folder.join("n.md").exists() {
            assert!(
                matches!(result, Err(NotesmithError::OldNoteLeft { .. })),
                "{result:?}"
            );
        } else {
            result.unwrap();
        }
    }

    /// The old name can be gone before it is removed, which is as good.
    #[test]
    fn an_old_note_that_somebody_else_removed_is_no_error() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("In")).unwrap();
        fs::write(dir.path().join("In/n.md"), NOTE).unwrap();
        move_with(dir.path(), "n.md", false, || {
            fs::remove_file(dir.path().join("In/n.md")).unwrap();
        })
        .unwrap();
    }

    fn vault_with_note() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("In")).unwrap();
        fs::write(dir.path().join("In/n.md"), NOTE).unwrap();
        dir
    }

    /// Runs `change` when `create_folders` finds twice that the folder was renamed.
    fn while_renamed(change: impl FnOnce(&Path)) {
        use crate::new_folder::tests::RENAMED;

        let dir = vault_with_note();
        RENAMED.set(2);
        change(dir.path());
        assert_eq!(
            RENAMED.get(),
            0,
            "the folder was not made by create_folders"
        );
        assert!(dir.path().join("Out/n.md").exists());
    }

    #[test]
    fn a_save_goes_on_if_a_folder_is_renamed() {
        while_renamed(|root| {
            let path = VaultPath::new("Out/n.md");
            NativeVaultEngine.write(root, &path, None, "new").unwrap();
        });
    }

    #[test]
    fn a_new_note_is_created_if_a_folder_is_renamed() {
        while_renamed(|root| {
            crate::create_note(root, &"Out/n.md".into(), "new").unwrap();
        });
    }

    #[test]
    fn a_move_goes_on_if_a_folder_is_renamed() {
        while_renamed(|root| {
            let (from, to) = (VaultPath::new("In/n.md"), VaultPath::new("Out/n.md"));
            NativeVaultEngine.move_path(root, &from, &to).unwrap();
        });
        while_renamed(|root| {
            move_with(root, "Out/n.md", false, || {}).unwrap();
        });
    }

    #[test]
    fn a_move_says_whether_the_note_or_the_new_folder_is_gone() {
        for gone in ["In/n.md", "Out"] {
            let dir = vault_with_note();
            let (from, to) = (VaultPath::new("In/n.md"), VaultPath::new("Out/n.md"));
            let error = move_path_with(dir.path(), &from, &to, || {
                let path = dir.path().join(gone);
                if path.is_dir() {
                    fs::remove_dir(path).unwrap();
                } else {
                    fs::remove_file(path).unwrap();
                }
            })
            .unwrap_err();
            match gone {
                "Out" => {
                    assert!(
                        matches!(&error, NotesmithError::FolderGone { path } if *path == to),
                        "{error}"
                    );
                    assert!(dir.path().join("In/n.md").exists());
                }
                _ => assert!(
                    matches!(&error, NotesmithError::NoteNotFound { path } if *path == from),
                    "{error}"
                ),
            }
        }
    }

    /// With and without a hash, so also whether or not the text has to be read first.
    #[cfg(unix)]
    #[test]
    fn a_note_that_nobody_may_open_is_refused_with_a_reason() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("In")).unwrap();
        let note = root.join("In/n.md");
        fs::write(&note, NOTE).unwrap();
        let hash = blake3::hash(NOTE.as_bytes()).to_hex();
        let allow = |mode| fs::set_permissions(&note, fs::Permissions::from_mode(mode)).unwrap();
        let (path, engine) = (VaultPath::new("In/n.md"), NativeVaultEngine);
        allow(0);
        for result in [
            engine.write(root, &path, None, "new"),
            engine.write(root, &path, Some(&hash), "new"),
            move_with(root, "n.md", false, || {}),
        ] {
            assert!(
                matches!(result, Err(NotesmithError::ReadOnly { .. })),
                "{result:?}"
            );
        }
        let is_root = fs::read(&note).is_ok();
        let read = engine.read(root, &path);
        // One that may be written but not read is not read-only.
        allow(0o200);
        let blind = engine.write(root, &path, Some(&hash), "new");
        if !is_root {
            assert!(
                matches!(read, Err(NotesmithError::NotReadable { .. })),
                "{read:?}"
            );
            assert!(
                matches!(blind, Err(NotesmithError::NotReadable { .. })),
                "{blind:?}"
            );
            allow(0o600);
            assert_eq!(fs::read_to_string(&note).unwrap(), NOTE);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_may_not_be_changed_is_named_as_the_reason() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("In");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("n.md"), NOTE).unwrap();
        let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o555);
        let is_root = fs::write(folder.join("probe"), "").is_ok();
        let write = |path: &str| NativeVaultEngine.write(dir.path(), &path.into(), None, "new");
        let errors = [
            write("In/n.md").err(),
            write("In/new.md").err(),
            write("In/sub/new.md").err(),
            crate::create_note(dir.path(), &"In/new.md".into(), "new").err(),
            move_with(dir.path(), "n.md", false, || {}).err(),
            NativeVaultEngine
                .delete(dir.path(), &"In/n.md".into())
                .err(),
            NativeVaultEngine
                .move_path(dir.path(), &"In/n.md".into(), &"n.md".into())
                .err(),
        ];
        // Named is the folder that is closed, and not always the new one.
        for error in &errors {
            let error = error.as_ref().map(ToString::to_string).unwrap_or_default();
            assert!(is_root || error.contains("at In/"), "{error}");
        }
        allow(0o755);
        if is_root {
            return;
        }
        for error in errors {
            assert!(
                matches!(error, Some(NotesmithError::FolderReadOnly { .. })),
                "{error:?}"
            );
        }
        assert_eq!(fs::read_to_string(folder.join("n.md")).unwrap(), NOTE);
        assert!(
            !dir.path().join("n.md").exists(),
            "no copy that cannot be finished"
        );
    }

    #[test]
    fn scan_skips_unreadable_note_and_keeps_the_rest() {
        // Per ADR 0009, a single unreadable/malformed note must not abort the
        // whole vault scan (which historically propagated up and killed daemon
        // startup). A non-UTF-8 `.md` file makes `read_to_string` fail; scan
        // must skip+warn it and still return the well-formed notes.
        let root = TempDir::new().unwrap();
        write_file(&root, "good.md", "# Good\n");
        let bad = root.path().join("bad.md");
        fs::write(&bad, [0xff, 0xfe, 0x00, 0x9f, 0x92, 0xa9]).unwrap();

        let engine = NativeVaultEngine;
        let notes = engine.scan(root.path()).unwrap();
        let paths: Vec<_> = notes.iter().map(|note| note.path.as_str()).collect();

        assert_eq!(paths, vec!["good.md"]);
    }

    #[test]
    fn scan_finds_markdown_files() {
        let root = TempDir::new().unwrap();
        write_file(&root, "alpha.md", "# Alpha\n");
        write_file(&root, "nested/beta.MD", "# Beta\n");
        write_file(&root, "nested/ignore.txt", "ignore\n");

        let engine = NativeVaultEngine;
        let notes = engine.scan(root.path()).unwrap();
        let paths: Vec<_> = notes.iter().map(|note| note.path.as_str()).collect();

        assert_eq!(paths, vec!["alpha.md", "nested/beta.MD"]);
    }

    #[test]
    fn notes_in_folder_are_those_that_a_scan_finds_there() {
        let root = TempDir::new().unwrap();
        for path in [
            "a.md",
            "f/b.md",
            "f/g/c.md",
            "f/.git/d.md",
            ".hidden/e.md",
            "f.md/h.md",
        ] {
            write_file(&root, path, "x");
        }
        let paths = |notes: &[Note]| -> Vec<String> {
            notes.iter().map(|note| note.path.to_string()).collect()
        };
        let all = paths(&NativeVaultEngine.scan(root.path()).unwrap());
        assert_eq!(paths(&notes_in_folder(root.path(), "").found), all);
        for folder in ["f", "f/g", ".hidden", "f.md"] {
            let mut expected = all.clone();
            expected.retain(|path| path.starts_with(&format!("{folder}/")));
            assert!(!expected.is_empty(), "{folder}");
            assert_eq!(paths(&notes_in_folder(root.path(), folder).found), expected);
        }
        for folder in ["none", "a.md", "f/.git", "F", "../f", "f/../f"] {
            let notes = notes_in_folder(root.path(), folder);
            assert!(notes.found.is_empty(), "{folder}");
            assert!(notes.unreadable.is_empty(), "{folder}");
        }

        let mut listed = note_paths(root.path()).found;
        listed.sort();
        assert_eq!(listed, all);
    }

    #[test]
    fn notes_in_folder_knows_the_other_files() {
        let root = TempDir::new().unwrap();
        for path in [
            "a.md",
            "b.png",
            "f/c d.PDF",
            "f/Makefile",
            "f.d/Makefile",
            "f/no end.",
            "f.png/e.MD",
            ".hidden/g.png",
            "f/.h.png",
            ".obsidian/i.json",
        ] {
            write_file(&root, path, "x");
        }
        let others = |folder: &str| {
            let mut others = notes_in_folder(root.path(), folder).others;
            others.sort();
            others
        };
        assert_eq!(others("f"), ["f/c d.PDF"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(root.path().join("b.png"), root.path().join("link.png")).unwrap();
            symlink(root.path().join("f"), root.path().join("link.f")).unwrap();
            symlink("nowhere", root.path().join("gone.png")).unwrap();
            assert_eq!(others(""), ["b.png", "f/c d.PDF", "link.png"]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_no_folder_of_the_vault() {
        let root = TempDir::new().unwrap();
        write_file(&root, "f/g/a.md", "x");
        std::os::unix::fs::symlink(root.path().join("f"), root.path().join("link")).unwrap();
        assert_eq!(real_folder(root.path(), "link").unwrap(), None);
        assert_eq!(real_folder(root.path(), "link/g").unwrap(), None);
        assert_eq!(
            real_folder(root.path(), "f/g").unwrap(),
            Some(root.path().join("f/g"))
        );
    }

    #[test]
    fn what_cannot_be_read_is_told_apart_from_what_is_not_there() {
        let root = TempDir::new().unwrap();
        write_file(&root, "f/good.md", "x");
        fs::write(root.path().join("f/bad.md"), [0xff, 0xfe]).unwrap();
        let notes = notes_in_folder(root.path(), "f");
        assert_eq!(notes.found.len(), 1);
        assert_eq!(notes.unreadable, ["f/bad.md"]);

        // Too long for the system, which is no answer to whether it is there.
        let folder = "x".repeat(300);
        assert!(real_folder(root.path(), &folder).is_err());
        assert_eq!(notes_in_folder(root.path(), &folder).unreadable, [folder]);
    }

    #[test]
    fn scan_skips_notesmith_and_obsidian_dirs() {
        let root = TempDir::new().unwrap();
        write_file(&root, "visible.md", "# Visible\n");
        write_file(&root, ".notesmith/internal.md", "# Internal\n");
        write_file(&root, ".obsidian/workspace.md", "# Workspace\n");
        write_file(&root, "sub/.git/refs/heads/branch.md", "0\n");

        let engine = NativeVaultEngine;
        let notes = engine.scan(root.path()).unwrap();
        let paths: Vec<_> = notes.iter().map(|note| note.path.as_str()).collect();

        assert_eq!(paths, vec!["visible.md"]);
    }

    #[test]
    fn read_returns_content() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("note.md");
        write_file(&root, path.as_str(), "# Hello\n");

        let engine = NativeVaultEngine;
        let content = engine.read(root.path(), &path).unwrap();

        assert_eq!(content, "# Hello\n");
    }

    #[test]
    fn read_returns_not_found_for_missing() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("missing.md");

        let engine = NativeVaultEngine;
        let err = engine.read(root.path(), &path).unwrap_err();

        assert!(matches!(err, NotesmithError::NoteNotFound { path: missing } if missing == path));
    }

    #[test]
    fn write_creates_file() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("created.md");
        let content = "# Created\n";

        let engine = NativeVaultEngine;
        let result = engine.write(root.path(), &path, None, content).unwrap();

        assert!(
            matches!(result, WriteResult::Written { hash } if hash == blake3::hash(content.as_bytes()).to_hex().to_string())
        );
        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            content
        );
    }

    #[test]
    fn write_creates_parent_dirs() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("sub/dir/note.md");

        let engine = NativeVaultEngine;
        engine.write(root.path(), &path, None, "nested\n").unwrap();

        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            "nested\n"
        );
    }

    #[test]
    fn write_conflict_detection_hash_mismatch() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("conflict.md");
        let existing = "old content\n";
        let expected = blake3::hash(b"different content\n").to_hex().to_string();
        let actual = blake3::hash(existing.as_bytes()).to_hex().to_string();
        write_file(&root, path.as_str(), existing);

        let engine = NativeVaultEngine;
        let result = engine
            .write(root.path(), &path, Some(&expected), "new content\n")
            .unwrap();

        assert_eq!(result, WriteResult::Conflict { expected, actual });
        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            existing
        );
    }

    #[test]
    fn write_conflict_detection_hash_match() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("conflict.md");
        let existing = "old content\n";
        let updated = "new content\n";
        let expected = blake3::hash(existing.as_bytes()).to_hex().to_string();
        write_file(&root, path.as_str(), existing);

        let engine = NativeVaultEngine;
        let result = engine
            .write(root.path(), &path, Some(&expected), updated)
            .unwrap();

        assert_eq!(
            result,
            WriteResult::Written {
                hash: blake3::hash(updated.as_bytes()).to_hex().to_string(),
            }
        );
        assert_eq!(
            fs::read_to_string(root.path().join(path.as_str())).unwrap(),
            updated
        );
    }

    #[test]
    fn write_conflict_detection_file_not_found() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("missing.md");
        let expected = "expected-hash".to_string();

        let engine = NativeVaultEngine;
        let result = engine
            .write(root.path(), &path, Some(&expected), "content\n")
            .unwrap();

        assert_eq!(
            result,
            WriteResult::Conflict {
                expected,
                actual: String::new(),
            }
        );
        assert!(!root.path().join(path.as_str()).exists());
    }

    #[test]
    fn delete_removes_file() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("delete-me.md");
        write_file(&root, path.as_str(), "bye\n");

        let engine = NativeVaultEngine;
        engine.delete(root.path(), &path).unwrap();

        assert!(!root.path().join(path.as_str()).exists());
    }

    #[test]
    fn delete_returns_not_found() {
        let root = TempDir::new().unwrap();
        let path = VaultPath::new("missing.md");

        let engine = NativeVaultEngine;
        let err = engine.delete(root.path(), &path).unwrap_err();

        assert!(matches!(err, NotesmithError::NoteNotFound { path: missing } if missing == path));
    }

    #[test]
    fn move_path_renames_file() {
        let root = TempDir::new().unwrap();
        let from = VaultPath::new("from.md");
        let to = VaultPath::new("to.md");
        write_file(&root, from.as_str(), "moved\n");

        let engine = NativeVaultEngine;
        engine.move_path(root.path(), &from, &to).unwrap();

        assert!(!root.path().join(from.as_str()).exists());
        assert_eq!(
            fs::read_to_string(root.path().join(to.as_str())).unwrap(),
            "moved\n"
        );
    }

    #[test]
    fn move_path_creates_parent_dirs() {
        let root = TempDir::new().unwrap();
        let from = VaultPath::new("from.md");
        let to = VaultPath::new("nested/dir/to.md");
        write_file(&root, from.as_str(), "moved\n");

        let engine = NativeVaultEngine;
        engine.move_path(root.path(), &from, &to).unwrap();

        assert!(!root.path().join(from.as_str()).exists());
        assert_eq!(
            fs::read_to_string(root.path().join(to.as_str())).unwrap(),
            "moved\n"
        );
    }

    #[test]
    fn every_function_refuses_paths_that_leave_the_vault() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("note.md"), "note\n").unwrap();
        fs::write(root.join(".git/n.md"), "git\n").unwrap();
        let outside = dir.path().join("outside.md");
        fs::write(&outside, "outside\n").unwrap();
        let note = VaultPath::new("note.md");
        let engine = NativeVaultEngine;

        let absolute = outside.to_str().unwrap();
        for path in ["../outside.md", "a/../../outside.md", absolute, ".git/n.md"] {
            let path = VaultPath::new(path);
            let results = [
                engine.read(&root, &path).map(drop),
                engine.write(&root, &path, None, "x").map(drop),
                engine.write(&root, &path, Some("hash"), "x").map(drop),
                engine.delete(&root, &path),
                engine.move_path(&root, &path, &VaultPath::new("moved.md")),
                engine.move_path(&root, &note, &path),
            ];
            for (index, result) in results.into_iter().enumerate() {
                assert!(
                    matches!(result, Err(NotesmithError::InvalidPath { .. })),
                    "{path} {index}"
                );
            }
        }
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside\n");
        assert_eq!(fs::read_to_string(root.join(".git/n.md")).unwrap(), "git\n");
        assert!(root.join("note.md").exists());
    }

    #[test]
    fn only_notes_are_written_or_moved() {
        let root = TempDir::new().unwrap();
        write_file(&root, "scripts/hook.sh", "true\n");
        write_file(&root, "Folder/n.md", "n\n");
        let engine = NativeVaultEngine;
        let refused = |result: Result<()>| {
            assert!(matches!(result, Err(NotesmithError::InvalidPath { .. })));
        };

        let script = VaultPath::new("scripts/hook.sh");
        let note = VaultPath::new("Folder/n.md");
        refused(engine.write(root.path(), &script, None, "x").map(drop));
        refused(engine.delete(root.path(), &script));
        refused(engine.read(root.path(), &"Folder/n.md/.".into()).map(drop));
        refused(engine.move_path(root.path(), &script, &"hook.md".into()));
        refused(engine.delete(root.path(), &"Folder/n.md/.".into()));
        refused(engine.move_path(root.path(), &note, &script));
        refused(engine.move_path(root.path(), &"Folder".into(), &"Other.md".into()));
        fs::create_dir(root.path().join("folder.md")).unwrap();
        refused(engine.move_path(root.path(), &"folder.md".into(), &"Other.md".into()));
        // A file in the place of a folder, and a folder in the place of a note.
        refused(
            engine
                .write(root.path(), &"Folder/n.md/x.md".into(), None, "x")
                .map(drop),
        );
        fs::create_dir(root.path().join("dir.md")).unwrap();
        refused(
            engine
                .write(root.path(), &"dir.md".into(), None, "x")
                .map(drop),
        );
        for path in ["dir.md", "Folder/n.md/x.md"] {
            let result = engine.read(root.path(), &path.into());
            assert!(matches!(result, Err(NotesmithError::NoteNotFound { .. })));
        }

        assert_eq!(engine.read(root.path(), &script).unwrap(), "true\n");
    }

    #[test]
    fn names_as_long_as_the_system_allows_can_be_written() {
        let root = TempDir::new().unwrap();
        let engine = NativeVaultEngine;
        let longest = VaultPath::new(format!("{}.md", "l".repeat(252)));
        engine.write(root.path(), &longest, None, "x").unwrap();
        assert_eq!(engine.read(root.path(), &longest).unwrap(), "x");

        let too_long = VaultPath::new(format!("{}.md", "l".repeat(253)));
        for result in [
            engine.write(root.path(), &too_long, None, "x").map(drop),
            engine.read(root.path(), &too_long).map(drop),
        ] {
            assert!(matches!(result, Err(NotesmithError::InvalidPath { .. })));
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_keep_their_target() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
        fs::write(dir.path().join("elsewhere/n.md"), "linked\n").unwrap();
        fs::write(root.join("note.md"), "note\n").unwrap();
        symlink(dir.path().join("elsewhere"), root.join("Linked")).unwrap();
        symlink(dir.path().join("elsewhere/n.md"), root.join("sub/abs.md")).unwrap();
        symlink("../note.md", root.join("sub/rel.md")).unwrap();
        let engine = NativeVaultEngine;
        let read = |path: &str| engine.read(&root, &path.into());

        assert_eq!(read("Linked/n.md").unwrap(), "linked\n");
        engine
            .write(&root, &"Linked/new.md".into(), None, "x")
            .unwrap();
        assert!(dir.path().join("elsewhere/new.md").exists());
        engine
            .move_path(&root, &"sub/abs.md".into(), &"abs.md".into())
            .unwrap();
        assert_eq!(read("abs.md").unwrap(), "linked\n");
        engine
            .move_path(&root, &"sub/rel.md".into(), &"sub/same.md".into())
            .unwrap();
        assert_eq!(read("sub/same.md").unwrap(), "note\n");

        // From here `../note.md` would lead out of the vault.
        let result = engine.move_path(&root, &"sub/same.md".into(), &"same.md".into());
        assert!(matches!(result, Err(NotesmithError::InvalidPath { .. })));
        assert_eq!(read("sub/same.md").unwrap(), "note\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_deleted_for_the_text_of_its_target() {
        use std::os::unix::fs::symlink;
        let root = TempDir::new().unwrap();
        write_file(&root, "actual/a.md", "text");
        fs::create_dir(root.path().join("facts")).unwrap();
        let hash = blake3::hash(b"text").to_hex();
        for target in ["../actual/a.md", "../actual/gone.md"] {
            let link = root.path().join("facts/a.md");
            symlink(target, &link).unwrap();
            let error = delete_unchanged(root.path(), &"facts/a.md".into(), &hash).unwrap_err();
            let error = error.to_string();
            assert!(error.contains("facts/a.md"), "{error}");
            assert!(error.contains("a link to another file"), "{error}");
            assert!(link.is_symlink());
            fs::remove_file(link).unwrap();
        }

        // Whoever saves notes in a linked folder locks the same one.
        symlink("../actual", root.path().join("facts/linked")).unwrap();
        let path = "facts/linked/a.md".into();
        assert!(delete_unchanged(root.path(), &path, &hash).unwrap());
        assert!(!root.path().join("actual/a.md").exists());
    }

    #[test]
    fn should_skip_entry_skips_notesmith_and_obsidian_dirs() {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join(".notesmith")).unwrap();
        fs::create_dir_all(root.path().join(".obsidian")).unwrap();
        fs::create_dir_all(root.path().join("notes")).unwrap();

        let notesmith = find_entry(root.path(), ".notesmith");
        let obsidian = find_entry(root.path(), ".obsidian");
        let notes = find_entry(root.path(), "notes");

        assert!(should_skip_entry(&notesmith));
        assert!(should_skip_entry(&obsidian));
        assert!(!should_skip_entry(&notes));
    }

    #[test]
    fn notes_are_files_with_the_extension_in_any_case() {
        let root = TempDir::new().unwrap();
        let lower = root.path().join("lower.md");
        let upper = root.path().join("upper.MD");
        let text = root.path().join("note.txt");
        let dir = root.path().join("folder.md");
        fs::write(&lower, "lower\n").unwrap();
        fs::write(&upper, "upper\n").unwrap();
        fs::write(&text, "text\n").unwrap();
        fs::create_dir_all(&dir).unwrap();

        let mut files = note_files(root.path(), root.path()).found;
        files.sort();
        assert_eq!(files, [lower, upper]);
    }
}
