use crate::types::VaultPath;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum NotesmithError {
    #[error("Note not found: {path}")]
    NoteNotFound { path: VaultPath },

    /// Something is in the way of a note that should be created or moved.
    #[error("note already exists: {path}")]
    AlreadyExists { path: VaultPath },

    #[error("Vault not found: {name}")]
    VaultNotFound { name: String },

    #[error("Parse error in {path}: {message}")]
    ParseError { path: VaultPath, message: String },

    #[error("Write conflict on {path}: expected hash {expected}, found {actual}")]
    WriteConflict {
        path: VaultPath,
        expected: String,
        actual: String,
    },

    /// The path was refused for its text alone, whatever is on the disk.
    #[error("Invalid path {path:?}: {reason}")]
    InvalidPath { path: String, reason: &'static str },

    /// The user marked the note as read-only, so its text is not to be changed.
    #[error("nothing was saved: {path} is read-only")]
    ReadOnly { path: VaultPath },

    #[error("{path} may not be read")]
    NotReadable { path: VaultPath },

    /// No file can be created, replaced or removed in the folder of the note.
    #[error("nothing was changed at {path}: its folder may not be written to")]
    FolderReadOnly { path: VaultPath },

    /// A note was moved and changed, but the one at the old place is still there as well.
    #[error(
        "the note is saved at {to}, but {from} could not be removed, so both are there: {reason}"
    )]
    OldNoteLeft {
        from: VaultPath,
        to: VaultPath,
        reason: std::io::Error,
    },

    /// Another request or program moved the folder of a note while the note was written.
    #[error("nothing was saved at {path}: its folder was moved or deleted in the meantime")]
    FolderGone { path: VaultPath },

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Other(String),
}
