//! The one place that turns the text of a vault path into a file path.
//!
//! Paths arrive from requests, agents, notes, templates and settings. Joining such text to
//! the vault folder directly would let it name any file of the computer, so every caller
//! goes through [`VaultPath::resolve`] and its variants. They look only at the text: symbolic
//! links that the user made inside the vault go on working.

use crate::{error::NotesmithError, types::VaultPath};
use std::path::{Path, PathBuf};

/// Folders that hold settings and programs of Notesmith, Obsidian and git. The note
/// functions neither read nor write there, at any depth.
const RESERVED_FOLDERS: [&str; 3] = [".notesmith", ".obsidian", ".git"];

impl VaultPath {
    /// The file that this path names in the vault at `root`.
    ///
    /// Refuses everything [`resolve_in_vault`] refuses, and paths into the folders of
    /// Notesmith, Obsidian and git (see [`is_reserved_folder`]).
    pub fn resolve(&self, root: &Path) -> Result<PathBuf, NotesmithError> {
        let resolved = resolve_in_vault(root, self.as_str())?;
        if self.as_str().split('/').any(is_reserved_folder) {
            return Err(refused(
                self.as_str(),
                "the folders .notesmith, .obsidian and .git do not hold notes",
            ));
        }
        Ok(resolved)
    }

    /// Like [`VaultPath::resolve`], for a file to read. The path must end in a name, so
    /// `note.md/.` is refused.
    pub fn resolve_file(&self, root: &Path) -> Result<PathBuf, NotesmithError> {
        let resolved = self.resolve(root)?;
        match self.as_str().rsplit('/').next() {
            Some("" | ".") | None => Err(refused(self.as_str(), "it names no file")),
            Some(_) => Ok(resolved),
        }
    }

    /// Like [`VaultPath::resolve_file`], for the note to create, replace, move or delete.
    /// Code that changes notes without the vault engine must call this itself.
    ///
    /// Notes are Markdown files, and Notesmith runs none: hooks, jobs and template scripts
    /// may lie next to the notes, so touching any other file could change what runs next.
    pub fn resolve_for_writing(&self, root: &Path) -> Result<PathBuf, NotesmithError> {
        let resolved = self.resolve_file(root)?;
        if is_markdown_file_name(&resolved) {
            Ok(resolved)
        } else {
            Err(refused(self.as_str(), "the name of a note must end in .md"))
        }
    }
}

/// The script that a template names as `pre_render_hook`.
///
/// Templates can be notes, written by anyone who may write notes, and the vault holds files
/// from elsewhere, such as images of clips. So the script must lie in `.notesmith/scripts/`,
/// where no request can put one. Links there are the user's and are followed.
pub fn resolve_template_script(root: &Path, path: &str) -> Result<PathBuf, NotesmithError> {
    resolve_script(
        root,
        path,
        &["scripts"],
        "a template can only run scripts in .notesmith/scripts/",
    )
}

/// The script that a request sets for a hook or job. Whoever edits `vault.toml` by hand may
/// name any other.
pub fn resolve_configured_script(root: &Path, path: &str) -> Result<PathBuf, NotesmithError> {
    resolve_script(
        root,
        path,
        &["scripts", "connectors"],
        "a script must be in .notesmith/scripts/ or .notesmith/connectors/; to run another, edit vault.toml",
    )
}

fn resolve_script(
    root: &Path,
    path: &str,
    folders: &[&str],
    reason: &'static str,
) -> Result<PathBuf, NotesmithError> {
    let resolved = resolve_in_vault(root, path)?;
    let mut names = path.split('/').filter(|name| !matches!(*name, "" | "."));
    let in_folder = names.next() == Some(".notesmith")
        && names.next().is_some_and(|name| folders.contains(&name))
        && names.next().is_some();
    if !in_folder {
        return Err(refused(path, reason));
    }
    // A link of the user can lead from here to a folder where requests do store files.
    let file = resolved.canonicalize().unwrap_or_else(|_| resolved.clone());
    if [&resolved, &file]
        .into_iter()
        .any(|file| is_stored_file(file))
    {
        return Err(refused(path, "notes, images and settings are not scripts"));
    }
    Ok(resolved)
}

/// Whether a request can store a file with this ending somewhere in the vault: notes, images
/// of clips and settings.
fn is_stored_file(path: &Path) -> bool {
    const ENDINGS: [&str; 13] = [
        "md", "png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp", "img", "toml", "yaml",
        "yml",
    ];
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| ENDINGS.contains(&extension.to_ascii_lowercase().as_str()))
}

/// Whether the name of a file is that of a note.
pub fn is_markdown_file_name(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// Join vault-relative text to the vault folder. For notes and their folders use
/// [`VaultPath::resolve`], for scripts [`resolve_template_script`].
///
/// Refuses text that leaves the vault or that some system could read that way: `..`, a
/// leading `/`, a backslash, a NUL character, and on Windows drive letters. The answer never
/// depends on what the disk holds. Empty text and `.` are the vault folder itself.
fn resolve_in_vault(root: &Path, path: &str) -> Result<PathBuf, NotesmithError> {
    check(path, cfg!(windows)).map_err(|reason| refused(path, reason))?;
    Ok(root.join(path))
}

/// Whether a file or folder name belongs to Notesmith, Obsidian or git.
///
/// Also true for other spellings that some file systems take for the same name.
pub fn is_reserved_folder(name: &str) -> bool {
    is_reserved(name, cfg!(windows))
}

fn refused(path: &str, reason: &'static str) -> NotesmithError {
    NotesmithError::InvalidPath {
        path: path.to_string(),
        reason,
    }
}

fn check(path: &str, windows: bool) -> Result<(), &'static str> {
    if path.contains('\0') {
        return Err("it contains a NUL character");
    }
    if path.contains('\\') {
        return Err("folders are separated with '/', not with a backslash");
    }
    if path.starts_with('/') {
        return Err("it must be relative to the vault folder");
    }
    if windows && path.contains(':') {
        return Err("it contains ':'");
    }
    // `a//b` and `./a` are harmless, and folders in settings often end in `/`.
    let mut names = path.split('/').filter(|name| !matches!(*name, "" | "."));
    // Windows drops dots and spaces at the end of a name.
    if names.any(|name| name == ".." || (windows && name.trim_end_matches(['.', ' ']).is_empty())) {
        return Err("it must stay inside the vault folder");
    }
    Ok(())
}

fn is_reserved(name: &str, windows: bool) -> bool {
    // HFS+ ignores these characters in names.
    let mut name: String = name
        .chars()
        .filter(|c| {
            !matches!(c, '\u{200C}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{206A}'..='\u{206F}' | '\u{FEFF}')
        })
        .collect();
    // Windows, and network drives of it, drop these at the end of a name.
    name.truncate(name.trim_end_matches(['.', ' ']).len());
    if windows {
        // The short names that Windows gives to these folders.
        if let Some((stem, number)) = name.split_once('~')
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
            && ["GIT", "NOTESM", "OBSIDI"].contains(&stem.to_uppercase().as_str())
        {
            return true;
        }
    }
    // Upper case, because more letters meet there than in lower case, such as `ſ` and `s`.
    let name = name.to_uppercase();
    RESERVED_FOLDERS
        .iter()
        .any(|reserved| reserved.to_uppercase() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(path: &str) -> Result<PathBuf, NotesmithError> {
        VaultPath::new(path).resolve(Path::new("/vault"))
    }

    #[test]
    fn ordinary_paths_resolve_below_the_vault() {
        for path in [
            "note.md",
            "Übung/größe 日本.md",
            "e\u{301}.md",
            ".hidden/.dot.md",
            "with space /a .md",
            "a..b.md",
            "..a.md",
            "x...md",
            "trail./n.md",
            "..../n.md",
            "C: x.md",
            "q?#%2F.md",
            "~/n.md",
            "git/n.md",
            ".github/n.md",
            ".gitignore",
            ".notesmith.md",
            "GIT~1/n.md",
        ] {
            assert_eq!(resolve(path).unwrap(), Path::new("/vault").join(path));
        }
        let long = format!("{}.md", "l".repeat(252));
        assert!(resolve(&long).is_ok());
    }

    #[test]
    fn extra_separators_and_single_dots_are_harmless() {
        for path in ["./n.md", "Inbox//n.md", "Inbox/./n.md", "Inbox/", ".", ""] {
            assert!(resolve(path).unwrap().starts_with("/vault"), "{path}");
        }
    }

    #[test]
    fn paths_that_leave_the_vault_are_refused() {
        for path in [
            "..",
            "../n.md",
            "a/../n.md",
            "a/../../n.md",
            "a/..",
            "/n.md",
            "//n.md",
            "/vault/n.md",
            "..\\n.md",
            "a\\n.md",
            "\\\\server\\share\\n.md",
            "C:\\n.md",
            "a\0.md",
        ] {
            assert!(
                matches!(resolve(path), Err(NotesmithError::InvalidPath { .. })),
                "{path:?}"
            );
        }
    }

    #[test]
    fn reserved_folders_are_refused() {
        for path in [
            ".notesmith/vault.toml",
            ".obsidian/n.md",
            ".git/config",
            ".git",
            "sub/.git/config",
            "./.git/config",
            ".Git/config",
            ".NOTESMITH/n.md",
            ".note\u{17F}mith/n.md",
            ".g\u{200C}it/config",
            ".git /config",
            ".git./config",
            ".notesmith. ./n.md",
        ] {
            assert!(
                matches!(resolve(path), Err(NotesmithError::InvalidPath { .. })),
                "{path:?}"
            );
        }
    }

    #[test]
    fn only_markdown_files_are_written() {
        let write = |path: &str| VaultPath::new(path).resolve_for_writing(Path::new("/vault"));
        for path in ["n.md", "N.MD", "a.sh.md", "scripts/n.md"] {
            assert!(write(path).is_ok(), "{path}");
        }
        for path in [
            "n.sh",
            "scripts/on-create.py",
            "n",
            ".md",
            "n.md.sh",
            "n.md ",
            "../n.md",
        ] {
            assert!(write(path).is_err(), "{path}");
        }
    }

    #[test]
    fn a_file_must_have_a_name() {
        for path in ["", ".", "n.md/", "n.md/.", "a/./"] {
            let result = VaultPath::new(path).resolve_file(Path::new("/vault"));
            assert!(result.is_err(), "{path:?}");
        }
        assert!(
            VaultPath::new("a/n.md")
                .resolve_file(Path::new("/vault"))
                .is_ok()
        );
    }

    #[test]
    fn scripts_lie_in_their_folder_and_are_no_stored_files() {
        let root = Path::new("/vault");
        for path in [".notesmith/scripts/a.sh", "./.notesmith//scripts/sub/b"] {
            assert!(resolve_template_script(root, path).is_ok(), "{path}");
            assert!(resolve_configured_script(root, path).is_ok(), "{path}");
        }
        let connector = ".notesmith/connectors/sync.py";
        assert!(resolve_configured_script(root, connector).is_ok());
        assert!(resolve_template_script(root, connector).is_err());
        for path in [
            "scripts/a.sh",
            "data.txt",
            "attachments/clips/0.png",
            ".notesmith/vault.toml",
            ".notesmith/a.sh",
            ".notesmith/scripts",
            ".notesmith/scripts/",
            ".notesmith/scripts/../a.sh",
            ".notesmith/scripts/a.md",
            ".notesmith/scripts/a.PNG",
            ".notesmith/scripts/a.toml",
            "sub/.notesmith/scripts/a.sh",
            "/vault/.notesmith/scripts/a.sh",
        ] {
            assert!(resolve_template_script(root, path).is_err(), "{path}");
            assert!(resolve_configured_script(root, path).is_err(), "{path}");
        }
    }

    #[test]
    fn windows_forms_are_refused_on_windows() {
        for path in ["C:n.md", "C:/n.md", "n.md:stream", ".. /n.md", "a/.../n.md"] {
            assert!(check(path, true).is_err(), "{path:?}");
            assert!(check(path, false).is_ok(), "{path:?}");
        }
        for name in ["GIT~1", "notesm~2", "OBSIDI~1"] {
            assert!(is_reserved(name, true), "{name:?}");
            assert!(!is_reserved(name, false), "{name:?}");
        }
        assert!(!is_reserved("git~x", true));
    }
}
