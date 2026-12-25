//! Whether the folder of a vault is there.
//!
//! A folder can be on a drive that is not connected. A vault is not served then: scanning a
//! missing folder finds no notes, which would empty its index, and whatever writes a note
//! would create the folder where the drive belongs.

use std::{
    collections::BTreeMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use notesmith_index::VaultCache;

/// Why a folder cannot be used as a vault now, as text for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderProblem {
    path: PathBuf,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Missing,
    NoFolder,
    Unreadable(String),
    /// There were notes, and now there is not even a settings folder. The place where a drive
    /// is connected looks like that without the drive.
    Emptied,
}

impl fmt::Display for FolderProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        match &self.kind {
            Kind::Missing => write!(
                f,
                "The folder {path} does not exist. If it is on another drive, connect that."
            ),
            Kind::NoFolder => write!(f, "{path} is not a folder."),
            Kind::Unreadable(reason) => write!(f, "The folder {path} cannot be read: {reason}"),
            Kind::Emptied => write!(
                f,
                "The folder {path} had notes and is empty now. If it is on another drive, connect that. To use it as an empty vault, create a folder named .notesmith in it."
            ),
        }
    }
}

impl std::error::Error for FolderProblem {}

impl FolderProblem {
    /// Whether it makes sense to load the vault again, which takes a while.
    fn may_be_over(&self, path: &Path) -> bool {
        check_vault_folder(path).is_ok()
            && (self.path != path || self.kind != Kind::Emptied || !is_empty(path))
    }
}

/// Whether `path` is a folder that can be read.
pub fn check_vault_folder(path: &Path) -> Result<(), FolderProblem> {
    let is_folder = fs::metadata(path).and_then(|metadata| {
        if metadata.is_dir() {
            // A network drive that is gone can still be mounted.
            fs::read_dir(path)?.next().transpose()?;
        }
        Ok(metadata.is_dir())
    });
    let kind = match is_folder {
        Ok(true) => return Ok(()),
        Ok(false) => Kind::NoFolder,
        // Or a part of the path is a file.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Kind::Missing
        }
        Err(error) => Kind::Unreadable(error.to_string()),
    };
    Err(FolderProblem {
        path: path.to_path_buf(),
        kind,
    })
}

/// [`check_vault_folder`] for a vault whose notes may have been indexed before.
pub fn check_indexed_vault_folder(
    path: &Path,
    vault_name: &str,
    cache: &VaultCache,
) -> Result<(), FolderProblem> {
    check_vault_folder(path)?;
    if is_empty(path) && has_notes(cache, vault_name) {
        return Err(FolderProblem {
            path: path.to_path_buf(),
            kind: Kind::Emptied,
        });
    }
    Ok(())
}

pub(crate) fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none())
}

fn has_notes(cache: &VaultCache, vault_name: &str) -> bool {
    let sql = "SELECT EXISTS (SELECT 1 FROM notes WHERE vault_name = ?1)";
    let found = cache
        .connection()
        .query_row(sql, [vault_name], |row| row.get(0));
    found.unwrap_or(false)
}

/// Why registered vaults are not served, by name.
#[derive(Debug, Clone, Default)]
pub struct VaultProblems(Arc<Mutex<BTreeMap<String, VaultProblem>>>);

#[derive(Debug, Clone)]
struct VaultProblem {
    message: String,
    /// The vault is loaded when this is over.
    folder: Option<FolderProblem>,
}

impl VaultProblems {
    pub(crate) fn record(&self, vault_name: &str, error: &anyhow::Error) {
        let folder = error
            .chain()
            .find_map(|cause| cause.downcast_ref::<FolderProblem>())
            .cloned();
        let message = match &folder {
            Some(problem) => problem.to_string(),
            None => format!("{error:#}"),
        };
        let problem = VaultProblem { message, folder };
        self.lock().insert(vault_name.to_string(), problem);
    }

    pub(crate) fn clear(&self, vault_name: &str) {
        self.lock().remove(vault_name);
    }

    pub(crate) fn message(&self, vault_name: &str) -> Option<String> {
        Some(self.lock().get(vault_name)?.message.clone())
    }

    /// The vaults that wait for their folder.
    pub(crate) fn waiting(&self) -> Vec<String> {
        let problems = self.lock();
        let waiting = problems.iter().filter(|(_, p)| p.folder.is_some());
        waiting.map(|(name, _)| name.clone()).collect()
    }

    pub(crate) fn may_be_over(&self, vault_name: &str, path: &Path) -> bool {
        let problem = self.lock().get(vault_name).cloned();
        problem
            .and_then(|problem| problem.folder)
            .is_some_and(|folder| folder.may_be_over(path))
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, VaultProblem>> {
        self.0.lock().expect("vault problems poisoned")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_needs_a_folder_that_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        assert_eq!(check_vault_folder(dir.path()), Ok(()));
        for (path, text) in [
            (dir.path().join("missing"), "does not exist"),
            (file.join("below"), "does not exist"),
            (file, "is not a folder"),
        ] {
            let problem = check_vault_folder(&path).unwrap_err().to_string();
            assert!(problem.contains(text), "{problem}");
            assert!(problem.contains(path.to_str().unwrap()), "{problem}");
        }
    }

    /// Loading takes a while, so it is not tried again without a reason.
    #[test]
    fn an_emptied_folder_is_waited_for_until_something_is_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let problems = VaultProblems::default();
        let path = dir.path().to_path_buf();
        let kind = Kind::Emptied;
        problems.record("work", &FolderProblem { path, kind }.into());
        assert_eq!(problems.waiting(), ["work"]);
        assert!(!problems.may_be_over("work", dir.path()));
        fs::write(dir.path().join("Note.md"), "").unwrap();
        assert!(problems.may_be_over("work", dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_without_permission_is_a_problem() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("closed");
        fs::create_dir(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&folder).is_ok() {
            eprintln!("NOT TESTED: this user, probably root, may read every folder");
        } else {
            let problem = check_vault_folder(&folder).unwrap_err().to_string();
            assert!(problem.contains("cannot be read"), "{problem}");
        }
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    }
}
